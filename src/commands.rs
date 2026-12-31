use crate::{App, settings::ENGINES, storage::Entry};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Interface, Result};
#[derive(Clone, PartialEq)]
pub enum Cmd {
    New,
    Close,
    Reopen,
    Next(bool),
    Focus,
    Reload,
    DevTools,
    PageCommand(i32),
    PageSubmenu(Vec<(String, Cmd)>),
    Source,
    HardReload,
    Responsive,
    Device(crate::ui::responsive::Control),
    Back,
    Forward,
    Home,
    Zoom(i32),
    ZoomPanel,
    ZoomDefaults,
    CustomZoom,
    DefaultZoom(u16),
    Menu,
    DefaultBrowser,
    Theme,
    Star,
    History,
    Bookmarks,
    Downloads,
    Search,
    Timers,
    Adaptive,
    Lightweight,
    Engine(usize),
    Timeout(u64, u64),
    TabList,
    GroupMenu(i64),
    CreateGroup(u64),
    EditGroup(i64),
    Assign(u64, i64),
    Ungroup(i64),
    Detach(u64),
    ToggleGroup(i64),
    SaveGroup(i64),
    RestoreGroup(i64),
    SavedGroups,
    ManageGroups,
    Shield,
    Filters,
    SwitchProtection,
    ToggleSite(String),
    ToggleList(u8),
    ToggleCosmetic,
    Exceptions,
    UpdateLists,
    Passwords,
    TogglePasswords,
    DeletePasswords,
    Select(u64),
    Remove(u64),
    Protect(u64),
    Pin(u64),
    Manager,
    Visit(String),
    More(bool, usize),
    Clear,
    Empty,
}
use Cmd::*;
fn item(label: &str, cmd: Cmd) -> (String, Cmd) {
    (label.into(), cmd)
}
fn entry_label((url, title): &Entry) -> String {
    let text = if title.is_empty() {
        url.clone()
    } else {
        format!("{title}   ·   {url}")
    };
    text.replace(['\n', '\t', '\r'], " ")
        .chars()
        .take(100)
        .collect()
}
impl App {
    pub fn popup(&mut self, list: Vec<(String, Cmd)>) -> Result<()> {
        if let Some(cmd) = self.ui.menu(list) {
            self.command(cmd)?
        }
        Ok(())
    }
    pub fn tab_menu(&mut self, id: u64) -> Result<()> {
        let protected = self.find(id).is_some_and(|t| t.protected);
        let current = self.find(id).and_then(|t| t.group);
        let mut menu = vec![
            item("Новая вкладка\tCtrl+T", New),
            item("Вернуть закрытую\tCtrl+Shift+T", Reopen),
            item("", Empty),
        ];
        let pinned = self.find(id).is_some_and(|t| t.pin.is_some());
        menu.push(item(
            if pinned {
                "Открепить"
            } else {
                "Закрепить"
            },
            Pin(id),
        ));
        if !pinned {
            menu.push(item("Создать группу…", CreateGroup(id)));
            if let Some(g) = current {
                menu.push(item("Настроить группу  ›", GroupMenu(g)));
                menu.push(item("Убрать из группы", Detach(id)));
            }
            for g in &self.groups.open {
                if current != Some(g.id) {
                    menu.push((format!("В группу «{}»", g.name), Assign(id, g.id)))
                }
            }
        }
        menu.extend([
            item("Сохранённые группы  ›", SavedGroups),
            item("", Empty),
            item(
                if protected {
                    "Разрешить усыпление"
                } else {
                    "Не усыплять вкладку"
                },
                Protect(id),
            ),
            item("Закрыть", Remove(id)),
        ]);
        self.popup(menu)
    }
    fn list(&mut self, history: bool, start: usize) -> Result<()> {
        let entries = if history {
            &self.store.data.history
        } else {
            &self.store.data.bookmarks
        };
        let mut list = entries
            .iter()
            .skip(start)
            .take(16)
            .map(|e| (entry_label(e), Visit(e.0.clone())))
            .collect::<Vec<_>>();
        if list.is_empty() {
            list.push(item(
                if history {
                    "История пуста"
                } else {
                    "Нет закладок   ·   Ctrl+D"
                },
                Empty,
            ))
        }
        if entries.len() > start + 16 {
            list.push(item("Далее  ›", More(history, start + 16)))
        }
        if history && !entries.is_empty() {
            list.push(item("", Empty));
            list.push(item("Очистить историю…", Clear))
        }
        self.popup(list)
    }
    pub fn command(&mut self, cmd: Cmd) -> Result<()> {
        if !matches!(cmd, Zoom(_) | ZoomPanel) {
            self.hide_zoom();
        }
        let idx = self.active;
        let cfg = self.store.data.settings;
        match cmd {
            Empty | PageCommand(_) | PageSubmenu(_) => (),
            DevTools => {
                if let Some(v) = self.view() {
                    unsafe { v.web.OpenDevToolsWindow()? }
                }
            }
            Source => self.view_source()?,
            HardReload => self.hard_reload()?,
            Responsive => self.toggle_preview()?,
            Device(action) => self.device_action(action)?,
            New => self.open(Entry::default())?,
            Close => self.close(self.tabs[idx].id)?,
            Reopen => self.reopen()?,
            CreateGroup(id) => {
                if let Some((name, color)) = self.ui.group_editor(
                    "Новая группа",
                    self.groups.open.len() % crate::groups::COLORS.len(),
                )? {
                    let g = self.groups.create(name, color);
                    self.move_tab(id, crate::Target::Group(g));
                }
            }
            EditGroup(id) => {
                if let Some(g) = self.groups.open.iter_mut().find(|g| g.id == id)
                    && let Some((name, color)) = self.ui.group_editor(&g.name, g.color)?
                {
                    g.name = name;
                    g.color = color;
                    self.save()
                }
            }
            Assign(id, g) => self.move_tab(id, crate::Target::Group(g)),
            Detach(id) => self.move_tab(id, crate::Target::Outside),
            ToggleGroup(id) => {
                if let Some(g) = self.groups.open.iter_mut().find(|g| g.id == id) {
                    self.ui.transition();
                    g.collapsed = !g.collapsed;
                    self.save()
                }
            }
            Ungroup(id) => {
                self.groups.ungroup(&mut self.tabs, id);
                self.save()
            }
            SaveGroup(id) => self.archive_group(id)?,
            RestoreGroup(id) => self.restore_group(id)?,
            SavedGroups => {
                let mut menu = self
                    .groups
                    .saved
                    .iter()
                    .map(|g| {
                        let label = format!("{}   ·   {}", g.group.name, g.pages.len());
                        (label, RestoreGroup(g.group.id))
                    })
                    .collect::<Vec<_>>();
                if menu.is_empty() {
                    menu.push(item("Нет сохранённых групп", Empty))
                }
                self.popup(menu)?
            }
            ManageGroups => {
                let mut menu = self
                    .groups
                    .open
                    .iter()
                    .map(|g| (format!("{}  ›", g.name), GroupMenu(g.id)))
                    .collect::<Vec<_>>();
                menu.extend([
                    item("Создать группу…", CreateGroup(self.tabs[idx].id)),
                    item("Сохранённые группы  ›", SavedGroups),
                ]);
                self.popup(menu)?
            }
            GroupMenu(id) => {
                if let Some(g) = self.groups.get(id) {
                    self.popup(vec![
                        item(
                            if g.collapsed {
                                "Развернуть группу"
                            } else {
                                "Свернуть группу"
                            },
                            ToggleGroup(id),
                        ),
                        item("Название и цвет…", EditGroup(id)),
                        item("Сохранить и закрыть группу…", SaveGroup(id)),
                        item("Удалить группу, оставить вкладки", Ungroup(id)),
                    ])?
                }
            }
            Shield => {
                let tab = &self.tabs[idx];
                let host = crate::shield::host(&tab.url);
                let mut entries = vec![(
                    format!(
                        "Заблокировано на странице   ·   {}",
                        tab.traffic.blocked.get()
                    ),
                    Empty,
                )];
                let cfg = &self.store.data.protection;
                if let Some(host) = host {
                    let action = if cfg.exceptions.contains(&host) {
                        "Убрать из исключений"
                    } else {
                        "Не блокировать на сайте"
                    };
                    entries.push((format!("{action}   ·   {host}"), ToggleSite(host)));
                }
                entries.push(item(
                    if cfg.enabled {
                        "Выключить во всём браузере"
                    } else {
                        "Включить во всём браузере"
                    },
                    SwitchProtection,
                ));
                entries.push(item("Обновить страницу   F5", Reload));
                entries.push(item("", Empty));
                entries.push(item(&self.shield.status, Empty));
                entries.push(item("Настройки защиты  ›", Filters));
                self.popup(entries)?
            }
            Filters => {
                let cfg = &self.store.data.protection;
                let mark = |on| if on { "✓  " } else { "     " };
                let mut entries = vec![
                    (
                        format!("{}Защита во всём браузере", mark(cfg.enabled)),
                        SwitchProtection,
                    ),
                    item("", Empty),
                ];
                for (bit, name) in [
                    (1, "EasyList   ·   реклама"),
                    (2, "EasyPrivacy   ·   трекеры"),
                    (4, "RuAdList   ·   региональный"),
                ] {
                    entries.push((
                        format!("{}{name}", mark(cfg.mask & bit != 0)),
                        ToggleList(bit),
                    ))
                }
                entries.push(item("", Empty));
                entries.push((
                    format!("{}Скрывать рекламные блоки", mark(cfg.cosmetic)),
                    ToggleCosmetic,
                ));
                entries.push((
                    format!("Исключения   ·   {}  ›", cfg.exceptions.len()),
                    Exceptions,
                ));
                if cfg.enabled && cfg.mask != 0 {
                    entries.push(item("Обновить списки", UpdateLists));
                }
                entries.push(item(&self.shield.status, Empty));
                self.popup(entries)?
            }
            Exceptions => {
                let mut list = vec![item("Добавление сайта через щит у адреса", Empty)];
                for host in &self.store.data.protection.exceptions {
                    list.push((format!("Убрать   ·   {host}"), ToggleSite(host.clone())));
                }
                self.popup(list)?
            }
            ToggleSite(host) => {
                let sites = &mut self.store.data.protection.exceptions;
                if !sites.remove(&host) {
                    sites.insert(host);
                }
                self.change_protection(false)?;
            }
            SwitchProtection => {
                self.store.data.protection.enabled = !self.store.data.protection.enabled;
                self.change_protection(true)?;
            }
            ToggleCosmetic => {
                self.store.data.protection.cosmetic = !self.store.data.protection.cosmetic;
                self.change_protection(true)?;
            }
            ToggleList(bit) => {
                self.store.data.protection.mask ^= bit;
                self.change_protection(true)?;
            }
            UpdateLists => self.shield.update(),
            Passwords => self.popup(vec![
                (
                    format!(
                        "{}Предлагать сохранять и обновлять пароли",
                        if cfg.passwords { "✓ " } else { "" }
                    ),
                    TogglePasswords,
                ),
                item("Удалить все сохранённые пароли…", DeletePasswords),
                item("", Empty),
                item(
                    "Автозаполнение сохранённых паролей выполняет WebView2",
                    Empty,
                ),
            ])?,
            TogglePasswords => self.passwords(!cfg.passwords)?,
            DeletePasswords => {
                let question = concat!(
                    "Удалить все пароли профиля AeroBrowser? ",
                    "Отменить удаление нельзя. Cookies и история сохранятся."
                );
                if self.confirm(question) {
                    self.clear_passwords()?
                }
            }
            Next(prev) => {
                let n = self.tabs.len();
                self.select((idx + if prev { n - 1 } else { 1 }) % n)?
            }
            Focus => self.ui.focus(),
            Home => {
                if !self.tabs[idx].url.is_empty() {
                    self.open(Entry::default())?
                } else {
                    self.ui.focus()
                }
            }
            Back | Forward | Reload => {
                if let Some(v) = self.view() {
                    unsafe {
                        match cmd {
                            Back => {
                                let _ = v.web.GoBack();
                            }
                            Forward => {
                                let _ = v.web.GoForward();
                            }
                            _ => v.web.Reload()?,
                        }
                    }
                } else if cmd == Reload {
                    self.ensure(idx)?
                }
            }
            Zoom(delta) => self.change_zoom(delta)?,
            ZoomPanel => self.show_zoom()?,
            ZoomDefaults => {
                let current = (self.store.data.zoom.default_factor() * 100.).round() as u16;
                self.popup(
                    [
                        50, 60, 67, 75, 80, 85, 90, 95, 100, 110, 125, 133, 150, 175, 200,
                    ]
                    .into_iter()
                    .map(|n| {
                        (
                            format!("{}{}%", if n == current { "✓  " } else { "     " }, n),
                            DefaultZoom(n),
                        )
                    })
                    .chain([item("Своё значение…", CustomZoom)])
                    .collect(),
                )?
            }
            CustomZoom => {
                let current = (self.store.data.zoom.default_factor() * 100.).round() as u16;
                if let Some(percent) = self.ui.zoom_editor(current)? {
                    self.default_zoom(percent)?
                }
            }
            DefaultZoom(n) => self.default_zoom(n)?,
            Downloads => {
                if self.view().is_none()
                    && let Some(i) = self.tabs.iter().position(|t| t.view.is_some())
                {
                    self.select(i)?;
                }
                if let Some(v) = self.view() {
                    unsafe {
                        let api = v.web.cast::<ICoreWebView2_9>()?;
                        let mut open = windows::core::BOOL(0);
                        api.IsDefaultDownloadDialogOpen(&mut open)?;
                        if open.as_bool() {
                            api.CloseDefaultDownloadDialog()?
                        } else {
                            api.OpenDefaultDownloadDialog()?
                        }
                    }
                } else {
                    self.popup(vec![item("Пока нет загрузок", Empty)])?
                }
            }
            Theme => {
                self.store.data.settings.dark = !cfg.dark;
                self.ui.theme(!cfg.dark);
                if let Some(v) = self.tabs.iter().find_map(|t| t.view.as_ref()) {
                    v.theme(!cfg.dark)
                }
                self.store.options();
            }
            DefaultBrowser => crate::registration::settings()?,
            Menu => self.main_menu(vec![
                item("Новая вкладка\tCtrl+T", New),
                item("Вернуть закрытую\tCtrl+Shift+T", Reopen),
                item("Группы вкладок  ›", ManageGroups),
                item("Сохранённые группы  ›", SavedGroups),
                item("", Empty),
                item("Закладки\tCtrl+B", Bookmarks),
                item("История\tCtrl+H", History),
                item("Загрузки\tCtrl+J", Downloads),
                item("Инструменты разработчика\tF12", DevTools),
                item("Просмотреть код страницы\tCtrl+U", Source),
                item("Адаптивная вёрстка\tCtrl+Shift+M", Responsive),
                item("", Empty),
                item("Увеличить\tCtrl++", Zoom(1)),
                item("Уменьшить\tCtrl+−", Zoom(-1)),
                item("Сбросить масштаб\tCtrl+0", Zoom(0)),
                (
                    format!(
                        "Масштаб по умолчанию   {:.0}%  ›",
                        self.store.data.zoom.default_factor() * 100.
                    ),
                    ZoomDefaults,
                ),
                item("", Empty),
                item(
                    if cfg.dark {
                        "Светлая тема"
                    } else {
                        "Тёмная тема"
                    },
                    Theme,
                ),
                item("Сделать браузером по умолчанию", DefaultBrowser),
                item("Поисковая система  ›", Search),
                item("Защита от рекламы  ›", Filters),
                item("Пароли  ›", Passwords),
                item("Диспетчер ресурсов\tShift+Esc", Manager),
                item("Экономия памяти  ›", Timers),
            ])?,
            Search => self.popup(
                ENGINES
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        (
                            format!("{} {}", if i == cfg.search { "✓" } else { "  " }, e.0),
                            Engine(i),
                        )
                    })
                    .collect(),
            )?,
            Engine(i) => {
                self.store.data.settings.search = i;
                self.store.options()
            }
            Adaptive | Lightweight => {
                let s = &mut self.store.data.settings;
                if matches!(cmd, Adaptive) {
                    s.adaptive = !s.adaptive;
                } else {
                    s.low = !s.low;
                    if !s.low {
                        for t in &mut self.tabs {
                            t.normal_target();
                        }
                    }
                }
                self.memory.reset();
                self.store.options();
                self.schedule();
            }
            Timers => self.popup(
                [
                    (
                        format!("{} Адаптивный режим", if cfg.adaptive { "✓" } else { "  " }),
                        Adaptive,
                    ),
                    (
                        format!(
                            "{} Фоновый LOW (эксперимент)",
                            if cfg.low { "✓" } else { "  " }
                        ),
                        Lightweight,
                    ),
                ]
                .into_iter()
                .chain(
                    [
                        (10, 30, "10 с / 30 с"),
                        (60, 300, "1 мин / 5 мин"),
                        (120, 900, "2 мин / 15 мин"),
                        (300, 1800, "5 мин / 30 мин"),
                        (600, 3600, "10 мин / 1 ч"),
                    ]
                    .into_iter()
                    .map(|(s, d, label)| {
                        (
                            format!(
                                "{} Сон / выгрузка   ·   {label}",
                                if s == cfg.sleep { "✓" } else { "  " }
                            ),
                            Timeout(s, d),
                        )
                    }),
                )
                .collect(),
            )?,
            Timeout(s, d) => {
                self.store.data.settings.sleep = s;
                self.store.data.settings.discard = d;
                self.store.options()
            }
            Star => {
                let t = &self.tabs[idx];
                if !t.url.is_empty() {
                    self.store.toggle(t.entry())
                } else {
                    self.list(false, 0)?
                }
            }
            History => self.list(true, 0)?,
            Bookmarks => self.list(false, 0)?,
            More(h, i) => self.list(h, i)?,
            Clear => {
                if self.confirm("Удалить всю историю посещений?") {
                    self.store.clear()
                }
            }
            TabList => self.popup(
                self.tabs
                    .iter()
                    .map(|t| (t.label().chars().take(80).collect(), Select(t.id)))
                    .collect(),
            )?,
            Select(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.select(i)?
                }
            }
            Remove(id) => self.close(id)?,
            Pin(id) => {
                let active = self.tabs[idx].id;
                self.groups.toggle_pin(&mut self.tabs, id);
                self.active = self.tabs.iter().position(|t| t.id == active).unwrap();
                self.ui.scroll = None;
                self.save();
            }
            Manager => self.open_manager()?,
            Protect(id) => {
                if let Some(t) = self.find(id) {
                    t.protected = !t.protected;
                    t.reset()
                }
                self.save()
            }
            Visit(url) => self.navigate(url)?,
        }
        Ok(())
    }
}
