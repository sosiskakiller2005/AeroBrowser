#![windows_subsystem = "windows"]
mod commands;
mod editor;
mod groups;
mod instance;
mod launch;
mod passwords;
mod registration;
mod session;
#[cfg(test)]
mod session_tests;
use groups::{Groups, Page, Session, Target};
mod downloads;
mod engine;
mod favicon;
mod profiles;
mod resources;
mod settings;
mod shield;
mod storage;
mod tabs;
mod ui;
mod zoom;
use commands::Cmd;
use engine::View;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};
use storage::{Entry, Store};
use tabs::Tab;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        System::Com::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

type Job = Box<dyn FnOnce(&mut App) -> Result<()>>;
thread_local! {
 static QUEUE:RefCell<VecDeque<Job>>=const{RefCell::new(VecDeque::new())};
 static WINDOW:Cell<HWND>=const{Cell::new(HWND(std::ptr::null_mut()))};
}
/// All callbacks run on the STA. Defer mutation until outside WebView and
/// Win32 callbacks, including nested message loops from menus and dialogs.
fn dispatch(job: impl FnOnce(&mut App) -> Result<()> + 'static) {
    QUEUE.with_borrow_mut(|q| q.push_back(Box::new(job)));
    let h = WINDOW.get();
    if !h.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(h), ui::WAKE, WPARAM(0), LPARAM(0));
        }
    }
}
struct App {
    preview: Option<ui::responsive::Preview>,
    source_window: Option<ui::developer::Source>,
    memory: resources::Policy,
    manager: Option<ui::manager::Manager>,
    suggest: ui::suggest::Suggestions,
    shield: shield::Shield,
    ui: ui::Ui,
    store: Store,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    groups: Groups,
    env: Option<ICoreWebView2Environment>,
    engine_path: Option<std::path::PathBuf>,
    bench_tabs: Vec<(u64, String)>,
    clear_pending: bool,
    exiting: bool,
}
impl App {
    fn view(&self) -> Option<&View> {
        self.tabs[self.active].view.as_ref()
    }
    fn find(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    fn save(&self) {
        unsafe {
            let _ = KillTimer(Some(self.ui.h), 3);
        }
        self.store
            .save(Session::capture(&self.tabs, self.active, &self.groups))
    }
    // A redirect and its source/title/zoom callbacks often arrive together.
    fn save_later(&self) {
        if unsafe { SetTimer(Some(self.ui.h), 3, 350, None) } == 0 {
            self.save()
        }
    }
    fn source(&mut self, id: u64, url: String) {
        let current = self.tabs[self.active].id == id;
        if current && self.tabs[self.active].url != url {
            self.hide_zoom();
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.url = url.clone();
            t.lookup_icon(&self.store);
            if current && unsafe { GetFocus() } != self.ui.edit {
                self.ui.address(&url)
            }
            self.save_later();
        }
    }
    fn ensure(&mut self, i: usize) -> Result<()> {
        let t = &mut self.tabs[i];
        t.requested = !t.url.is_empty() && t.view.is_none() && !t.creating;
        if !t.url.is_empty()
            && let Some(path) = &self.engine_path
        {
            engine::start(path)?;
            self.engine_path = None;
        }
        if let Some(env) = &self.env
            && t.view.is_none()
            && !self.shield.pending
            && !t.creating
            && !t.url.is_empty()
        {
            engine::create(env, self.ui.h, t.id)?;
            t.creating = true;
            t.requested = false;
        }
        Ok(())
    }
    fn select(&mut self, i: usize) -> Result<()> {
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.id != self.tabs[i].id)
        {
            self.stop_preview()?;
        }
        self.hide_zoom();
        self.dismiss();
        self.restore_icons();
        self.ui.scroll = None;
        if i != self.active {
            let old = &mut self.tabs[self.active];
            if let Some(v) = &old.view {
                unsafe {
                    v.ctrl.SetIsVisible(false)?;
                }
            }
            old.reset();
            self.active = i;
        }
        let t = &mut self.tabs[i];
        t.reset();
        t.apply_zoom(self.store.data.zoom.factor(&t.url))?;
        self.ui.address(&t.url);
        if t.url.is_empty() {
            self.ui.focus()
        } else {
            unsafe {
                let _ = SetFocus(Some(self.ui.h));
            }
            self.ui.focus_requested = true;
        }
        self.ensure(i)?;
        if self.tabs[i].style_dirty {
            self.apply_style(self.tabs[i].id);
        }
        self.layout();
        self.save();
        Ok(())
    }
    fn open(&mut self, e: Entry) -> Result<()> {
        if !e.0.is_empty() && !settings::allowed(&e.0) {
            return Ok(());
        }
        self.ui.transition();
        self.tabs.push(Tab::new(self.next_id, e));
        self.next_id += 1;
        self.select(self.tabs.len() - 1)
    }
    fn close(&mut self, id: u64) -> Result<()> {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        if self.tabs.len() == 1 {
            return self.quit();
        }
        if self.tabs[i]
            .view
            .as_ref()
            .is_some_and(|v| v.downloads.iter().any(downloads::Download::active))
            && !self.confirm("Закрыть вкладку с активной загрузкой?")
        {
            return Ok(());
        }
        let selected = i == self.active;
        self.ui.transition();
        self.groups.remember(&self.tabs, i);
        self.tabs.remove(i);
        self.groups.prune(&self.tabs);
        if i < self.active {
            self.active -= 1;
        }
        if selected {
            self.active = self.active.min(self.tabs.len() - 1);
            self.select(self.active)?;
        } else {
            self.save()
        }
        Ok(())
    }
    fn move_tab(&mut self, id: u64, target: Target) {
        let selected = self.tabs[self.active].id;
        self.groups.move_tab(&mut self.tabs, id, target);
        self.active = self.tabs.iter().position(|t| t.id == selected).unwrap();
        self.save();
    }
    fn reopen(&mut self) -> Result<()> {
        let selected = self.tabs[self.active].id;
        if !self.groups.closed.is_empty() {
            self.ui.transition();
        }
        if let Some(i) = self.groups.reopen(&mut self.tabs, self.next_id) {
            self.next_id += 1;
            self.active = self.tabs.iter().position(|t| t.id == selected).unwrap();
            self.select(i)?;
        }
        Ok(())
    }
    fn archive_group(&mut self, id: i64) -> Result<()> {
        let selected = self.tabs[self.active].id;
        if !self.confirm("Сохранить адреса и закрыть группу? Черновики, содержимое форм и текущие загрузки могут быть потеряны."){return Ok(())}
        self.ui.transition();
        if let Some(pos) = self.groups.archive(&mut self.tabs, id, self.active) {
            if self.tabs.is_empty() {
                self.tabs.push(Tab::new(self.next_id, Entry::default()));
                self.next_id += 1;
            }
            if let Some(i) = self.tabs.iter().position(|t| t.id == selected) {
                self.active = i;
                self.save()
            } else {
                self.active = pos.min(self.tabs.len() - 1);
                self.select(self.active)?;
            }
        }
        Ok(())
    }
    fn restore_group(&mut self, id: i64) -> Result<()> {
        let selected = self.tabs[self.active].id;
        self.ui.transition();
        if let Some(i) = self.groups.restore(&mut self.tabs, id, &mut self.next_id) {
            self.active = self.tabs.iter().position(|t| t.id == selected).unwrap();
            self.select(i)?;
        }
        Ok(())
    }
    fn navigate(&mut self, url: String) -> Result<()> {
        self.hide_zoom();
        self.dismiss();
        if !settings::allowed(&url) {
            return Ok(());
        }
        let t = &mut self.tabs[self.active];
        self.ui.address(&url);
        unsafe {
            let _ = SetFocus(Some(self.ui.h));
        }
        self.ui.focus_requested = true;
        if let Some(v) = &t.view {
            unsafe {
                v.web.Navigate(&HSTRING::from(url))?;
            }
        } else {
            t.zoom = self.store.data.zoom.factor(&url);
            t.url = url;
            t.lookup_icon(&self.store);
            t.title.clear();
            self.ensure(self.active)?;
        }
        self.layout();
        Ok(())
    }
    fn confirm(&self, s: &str) -> bool {
        unsafe {
            MessageBoxW(
                Some(self.ui.h),
                &HSTRING::from(s),
                w!("AeroBrowser"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) == IDYES
        }
    }
    fn quit(&mut self) -> Result<()> {
        if self.tabs.iter().any(|t| {
            t.view
                .as_ref()
                .is_some_and(|v| v.downloads.iter().any(downloads::Download::active))
        }) && !self.confirm("Завершить работу во время загрузки файлов?")
        {
            return Ok(());
        }
        self.close_menu();
        self.hide_zoom();
        self.dismiss();
        self.close_manager();
        self.source_window.take();
        self.preview.take();
        self.exiting = true;
        self.save();
        if self.shield.shared.measure
            && let Some(dir) = std::env::var_os("AEROBROWSER_DATA")
        {
            if std::env::var_os("AEROBROWSER_BENCH_RAM").is_some() {
                let count = |state| {
                    self.tabs
                        .iter()
                        .filter(|t| t.view.is_some() && t.state == state)
                        .count()
                };
                let sample = serde_json::json!({"low":count(resources::State::Low),"sleep":count(resources::State::Sleeping),"unloaded":self.tabs.iter().filter(|t|t.view.is_none()).count()});
                let _ = std::fs::write(
                    std::path::Path::new(&dir).join("memory.json"),
                    sample.to_string(),
                );
            }
            for tab in &self.tabs {
                tab.traffic.record(std::path::Path::new(&dir), tab.id);
            }
        }
        self.tabs.clear();
        self.env.take();
        unsafe { DestroyWindow(self.ui.h) }
    }
    fn process(&mut self, msg: &MSG) -> Result<()> {
        unsafe {
            if self.source_message(msg)
                || self.preview_key(msg)?
                || self.menu_message(msg)?
                || self.motion_message(msg)
                || self.zoom_message(msg)?
                || self.manager_message(msg)?
                || self.suggestion_message(msg)?
            {
                return Ok(());
            }
            if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == 1 {
                // A pressure sample alone does not require repainting the window.
                self.manage(None);
                self.schedule();
                return Ok(());
            }
            if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == 3 {
                self.save();
                return Ok(());
            }
            if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == 2 {
                let _ = KillTimer(Some(self.ui.h), 2);
                for (id, url) in std::mem::take(&mut self.bench_tabs).into_iter().rev() {
                    if self.tabs.len() > 1 && self.tabs.iter().any(|t| t.id == id && t.url == url) {
                        self.close(id)?;
                    }
                }
                self.paint();
                return Ok(());
            }
            if msg.message == ui::DB_ERROR {
                error("Сбой записи SQLite. Проверьте доступ и свободное место в папке профиля.");
                return Ok(());
            }
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let k = msg.wParam.0 as u32;
                if let Some(cmd) = ui::shortcut(k) {
                    return self.command(cmd);
                }
                if msg.hwnd == self.ui.edit {
                    if self.suggestion_key(k)? {
                        return Ok(());
                    }
                    if k == 13 {
                        if let Some(url) = self.store.data.settings.resolve(&self.ui.input()) {
                            self.navigate(url)?
                        }
                        return Ok(());
                    }
                    if k == 27 {
                        self.ui.address(&self.tabs[self.active].url);
                        return Ok(());
                    }
                }
            }
            if msg.message != ui::WAKE {
                let _ = TranslateMessage(msg);
                DispatchMessageW(msg);
            }
        }
        Ok(())
    }
}
fn error(msg: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(msg),
            w!("AeroBrowser"),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn prepare(
    dir: &std::path::Path,
    launch: launch::Launch,
) -> std::result::Result<App, Box<dyn std::error::Error>> {
    let ui = ui::Ui::create()?;
    WINDOW.set(ui.h);
    let handle = ui.h.0 as usize;
    let mut store = Store::open(&dir.join("browser.sqlite3"), handle, move |_| unsafe {
        let _ = PostMessageW(Some(HWND(handle as _)), ui::DB_ERROR, WPARAM(0), LPARAM(0));
    })?;
    let mut session = std::mem::take(&mut store.data.session);

    let first_new = session.tabs.len();
    let entries = launch.pages(&mut session.groups);
    if !entries.is_empty() {
        session.active = first_new;
        session.tabs.extend(entries);
    }
    if session.tabs.is_empty() {
        session.tabs.push(Page::new(Entry::default()))
    }
    let active = session.active.min(session.tabs.len() - 1);
    let tabs: Vec<Tab> = session
        .tabs
        .into_iter()
        .enumerate()
        .map(|(i, mut p)| {
            p.zoom = store.data.zoom.factor(&p.entry.0);
            let mut t = Tab::restore(i as u64, p);
            t.requested = i >= first_new && !t.url.is_empty();
            t
        })
        .collect();
    let shield = shield::Shield::new(dir, handle, store.data.protection.clone());
    let memory = resources::Policy::new(
        &tabs,
        &mut store.data.settings,
        shield.shared.measure && first_new == 0,
    );
    let app = App {
        preview: None,
        source_window: None,
        memory,
        manager: None,
        suggest: Default::default(),
        shield,
        ui,
        store,
        next_id: tabs.len() as u64,
        tabs,
        active,
        groups: session.groups,
        env: None,
        engine_path: Some(dir.join("WebView2")),
        bench_tabs: vec![],
        clear_pending: false,
        exiting: false,
    };
    app.ui.theme(app.store.data.settings.dark);
    Ok(app)
}
fn run(args: Vec<String>) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if let [option] = args.as_slice() {
        match option.as_str() {
            "--register" => return Ok(registration::register()?),
            "--unregister" => return Ok(registration::unregister()?),
            "--default-apps" => return Ok(registration::settings()?),
            _ => {}
        }
    }
    let launch = launch::Launch::parse(args).ok_or("Недопустимый адрес или параметры запуска.")?;
    let eager = !launch.urls.is_empty();
    let dir = profiles::directory()?;
    let instance::Instance::Primary { _lock, pipe } = instance::acquire(&dir, &launch)? else {
        return Ok(());
    };
    if std::env::var_os("AEROBROWSER_DATA").is_none()
        && let Err(e) = registration::repair_moved()
    {
        error(&format!("Не удалось обновить регистрацию AeroBrowser. {e}"))
    }
    let mut app = prepare(&dir, launch)?;
    let listener = instance::Listener::start(pipe, app.ui.h)?;
    let active = app.active;
    unsafe {
        let _ = ShowWindow(app.ui.h, SW_SHOWMAXIMIZED);
        // The launcher may override the first ShowWindow call via STARTUPINFO.
        if !IsZoomed(app.ui.h).as_bool() {
            let _ = ShowWindow(app.ui.h, SW_SHOWMAXIMIZED);
        }
    }
    app.select(active)?;
    // Isolated benchmark only. No page messages, scripting interface or remote port.
    if eager
        && std::env::var_os("AEROBROWSER_DATA").is_some()
        && let Ok(ms) = std::env::var("AEROBROWSER_BENCH_CLOSE_MS")
            .unwrap_or_default()
            .parse::<u32>()
        && ms >= 15000
        && app
            .tabs
            .iter()
            .all(|t| t.url.starts_with("http://127.0.0.1:") && t.url.ends_with("?bench"))
    {
        app.bench_tabs = app
            .tabs
            .iter()
            .skip(1)
            .map(|t| (t.id, t.url.clone()))
            .collect();
        unsafe {
            SetTimer(Some(app.ui.h), 2, ms, None);
        }
    }
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if app.exiting {
            break;
        }
        if let Err(e) = app.process(&msg) {
            error(&e.to_string())
        }
        let mut changed = false;
        if !app.exiting {
            match listener.deliver(&mut app) {
                Ok(delivered) => changed = delivered,
                Err(e) => error(&e.to_string()),
            }
        }
        while !app.exiting {
            let Some(job) = QUEUE.with_borrow_mut(VecDeque::pop_front) else {
                break;
            };
            if let Err(e) = job(&mut app) {
                error(&e.to_string())
            }
            changed = true;
        }
        if app.exiting {
            break;
        }
        if changed || msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
            app.schedule();
            app.paint()
        }
    }
    WINDOW.set(HWND::default());
    QUEUE.with_borrow_mut(VecDeque::clear);
    Ok(())
}
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    let Ok(args) = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string())
        .collect::<std::result::Result<Vec<_>, _>>()
    else {
        return ExitCode::FAILURE;
    };
    let interactive = args.is_empty();
    unsafe {
        if let Err(e) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
            if interactive {
                error(&e.to_string());
            }
            return ExitCode::FAILURE;
        }
        let result = run(args);
        CoUninitialize();
        if let Err(e) = result {
            if interactive {
                error(&e.to_string())
            }
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
