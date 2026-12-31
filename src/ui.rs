use crate::{App, Cmd, dispatch, resources::State};
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
#[path = "app_menu.rs"]
mod app_menu;
#[path = "developer.rs"]
pub mod developer;
#[path = "manager.rs"]
pub mod manager;
#[path = "motion.rs"]
mod motion;
#[path = "page_menu.rs"]
pub mod page_menu;
#[path = "responsive.rs"]
pub mod responsive;
#[path = "suggest.rs"]
pub mod suggest;
#[path = "zoom_panel.rs"]
mod zoom_panel;
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TTTOOLINFOW,
};
thread_local! {static SETTING:Cell<bool>=const{Cell::new(false)};}
pub const RULES_READY: u32 = WM_APP + 13;
pub const ICONS_READY: u32 = WM_APP + 12;
const APP_ICON: PCWSTR = PCWSTR(101 as *const u16);
pub const WAKE: u32 = WM_APP + 10;
pub const DB_ERROR: u32 = WM_APP + 11;
thread_local! {static DARK:Cell<bool>=const{Cell::new(false)};}
pub fn shortcut(key: u32) -> Option<Cmd> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    shortcut_for(key, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU))
}
fn shortcut_for(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Cmd> {
    use Cmd::*;
    Some(match (ctrl, key) {
        (false, 123) if !alt && !shift => DevTools,
        (true, 73 | 74) if shift && !alt => DevTools,
        (true, 85) if !shift && !alt => Source,
        (true, 82) if shift && !alt => HardReload,
        (true, 77) if shift && !alt => Responsive,
        (false, 27) if shift => Manager,
        (true, 84) if shift => Reopen,
        (true, 84) => New,
        (true, 87) => Close,
        (true, 76) => Focus,
        (true, 9) => Next(shift),
        (true, 82) | (_, 116) => Reload,
        (true, 72) => History,
        (true, 74) => Downloads,
        (true, 68) => Star,
        (true, 66) => Bookmarks,
        (true, 187 | 107) => Zoom(1),
        (true, 189 | 109) => Zoom(-1),
        (true, 48 | 96) => Zoom(0),
        (false, 37) if alt => Back,
        (false, 39) if alt => Forward,
        _ => return None,
    })
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND if l.0 != 0 && !SETTING.get() => {
                let event = (w.0 >> 16) as u32;
                if event == EN_CHANGE || event == EN_KILLFOCUS {
                    dispatch(move |a| {
                        if l.0 == a.ui.edit.0 as isize {
                            a.input_changed(event == EN_CHANGE);
                        } else if event == EN_KILLFOCUS {
                            a.preview_commit(HWND(l.0 as _))?;
                        }
                        Ok(())
                    });
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                BeginPaint(h, &mut p);
                let _ = EndPaint(h, &p);
                dispatch(|_| Ok(()));
            }
            WM_SETTINGCHANGE => dispatch(|a| {
                a.motion_setting();
                Ok(())
            }),
            WM_ACTIVATEAPP if w.0 == 0 => dispatch(|a| {
                a.close_menu();
                a.hide_zoom();
                Ok(())
            }),
            WM_SIZE => dispatch(|a| {
                a.close_menu();
                a.hide_zoom();
                a.ui.motion.clear_strip();
                a.dismiss();
                a.layout();
                Ok(())
            }),
            WM_MOVE => dispatch(|a| {
                a.close_menu();
                a.hide_zoom();
                a.dismiss();
                if let Some(v) = a.view() {
                    let _ = v.ctrl.NotifyParentWindowPositionChanged();
                }
                Ok(())
            }),
            WM_DPICHANGED => {
                let r = *(l.0 as *const RECT);
                let _ = SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                dispatch(|a| {
                    a.ui.scale();
                    a.layout();
                    Ok(())
                })
            }
            WM_GETMINMAXINFO => {
                let min = &mut *(l.0 as *mut MINMAXINFO);
                min.ptMinTrackSize = POINT {
                    x: 540 * GetDpiForWindow(h) as i32 / 96,
                    y: 360,
                };
            }
            WM_CTLCOLOREDIT => {
                let dc = HDC(w.0 as _);
                let p = Palette::new(DARK.get());
                SetTextColor(dc, p.text);
                SetBkColor(dc, p.field);
                SetDCBrushColor(dc, p.field);
                return LRESULT(GetStockObject(DC_BRUSH).0 as _);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
                let _ = SetCapture(h);
                dispatch(move |app| {
                    if app.preview_start_drag(x, y) {
                        return Ok(());
                    }
                    app.ui.drag = if let Some((_, Cmd::Select(id))) = app.ui.hit(x, y) {
                        Some(Drag {
                            id,
                            x,
                            y,
                            target: None,
                        })
                    } else {
                        None
                    };
                    Ok(())
                })
            }
            WM_MOUSEMOVE if GetCapture() == h && w.0 & 1 != 0 => {
                let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
                dispatch(move |app| {
                    if app.preview_drag(x, y)? {
                        return Ok(());
                    }
                    app.ui.track(x, y);
                    Ok(())
                })
            }
            WM_CAPTURECHANGED => dispatch(|app| {
                app.ui.drag = None;
                if let Some(p) = &mut app.preview {
                    p.drag = None;
                }
                Ok(())
            }),
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
                let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
                dispatch(move |a| a.click(x, y, msg));
                if msg == WM_LBUTTONUP {
                    let _ = ReleaseCapture();
                }
            }
            WM_MOUSEWHEEL => {
                let mut pt = POINT {
                    x: l.0 as i16 as i32,
                    y: (l.0 >> 16) as i16 as i32,
                };
                let _ = ScreenToClient(h, &mut pt);
                let d = (w.0 >> 16) as i16;
                if w.0 & 8 != 0 {
                    dispatch(move |a| {
                        a.ui.wheel += i32::from(d);
                        let steps = a.ui.wheel / 120;
                        a.ui.wheel %= 120;
                        if steps != 0 {
                            a.change_zoom(steps)?
                        }
                        Ok(())
                    });
                    return LRESULT(0);
                }
                dispatch(move |app| {
                    if pt.y >= 0 && pt.y < app.ui.px(42) {
                        if pt.x < app.ui.px(app.ui.pin_width + 8)
                            && crate::groups::pinned(&app.tabs) > (app.ui.pin_width / 40) as usize
                        {
                            app.ui.pin_start =
                                app.ui
                                    .pin_start
                                    .saturating_add_signed(if d > 0 { -1 } else { 1 });
                            app.ui.scroll = Some(app.ui.start);
                            return Ok(());
                        }
                        let start = app.ui.start;
                        app.ui.scroll = Some(if d > 0 {
                            start.saturating_sub(1)
                        } else {
                            start + 1
                        });
                    }
                    Ok(())
                })
            }
            WM_TIMER if w.0 >= crate::shield::STYLE_TIMER => {
                let _ = KillTimer(Some(h), w.0);
                let id = (w.0 - crate::shield::STYLE_TIMER) as u64;
                dispatch(move |app| {
                    app.apply_style(id);
                    Ok(())
                })
            }
            WM_CLOSE => dispatch(|a| a.quit()),
            RULES_READY => dispatch(|app| app.rules_ready()),
            ICONS_READY => dispatch(|app| {
                app.receive_icons();
                Ok(())
            }),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, msg, w, l),
        }
        LRESULT(0)
    }
}
struct Drag {
    id: u64,
    x: i32,
    y: i32,
    target: Option<(crate::Target, i32)>,
}
pub struct Ui {
    motion: motion::Motion,
    menu_panel: Option<app_menu::Menu>,
    zoom_popup: Option<HWND>,
    wheel: i32,
    icons: [Option<crate::favicon::Icon>; 2],
    pub h: HWND,
    pub edit: HWND,
    dpi: i32,
    pub(crate) font: HFONT,
    drag: Option<Drag>,
    tip: HWND,
    tools: Vec<(RECT, HSTRING)>,
    pin_start: usize,
    pin_width: i32,
    start: usize,
    pub scroll: Option<usize>,
    pub hits: Vec<(RECT, Cmd)>,
    pub focus_requested: bool,
}
impl Drop for Ui {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}
impl Ui {
    fn tooltips(&mut self, tools: Vec<(RECT, HSTRING)>) {
        if self.tip.is_invalid() || self.tools == tools {
            return;
        }
        unsafe {
            let send = |msg, id, rect, text: &HSTRING| {
                let info = TTTOOLINFOW {
                    // TTTOOLINFO_V2_SIZE works with both system and manifest v6 controls.
                    cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as _,
                    uFlags: TTF_SUBCLASS,
                    hwnd: self.h,
                    uId: id,
                    rect,
                    lpszText: PWSTR(text.as_ptr() as _),
                    ..Default::default()
                };
                SendMessageW(self.tip, msg, None, Some(LPARAM(&info as *const _ as _)));
            };
            for (i, (r, t)) in self.tools.iter().enumerate() {
                send(TTM_DELTOOLW, i + 1, *r, t)
            }
            SendMessageW(
                self.tip,
                TTM_SETMAXTIPWIDTH,
                None,
                Some(LPARAM(self.px(450) as _)),
            );
            for (i, (r, t)) in tools.iter().enumerate() {
                send(TTM_ADDTOOLW, i + 1, *r, t)
            }
            self.tools = tools;
        }
    }
    fn hit(&self, x: i32, y: i32) -> Option<(RECT, Cmd)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .cloned()
    }
    fn track(&mut self, x: i32, y: i32) {
        let Some(drag) = &self.drag else { return };
        if (x - drag.x).abs() + (y - drag.y).abs() < self.px(5) {
            self.drag.as_mut().unwrap().target = None;
            return;
        }
        let target = match self.hit(x, y) {
            Some((r, Cmd::ToggleGroup(g))) => Some((crate::Target::Group(g), r.right)),
            Some((_, Cmd::Select(t) | Cmd::Remove(t))) => self
                .hits
                .iter()
                .find(|(_, cmd)| *cmd == Cmd::Select(t))
                .map(|(r, _)| {
                    let after = x > (r.left + r.right) / 2;
                    (
                        crate::Target::At(t, after),
                        if after { r.right } else { r.left },
                    )
                }),
            _ if y >= 0 && y < self.px(42) => Some((crate::Target::Outside, x)),
            _ => None,
        };
        self.drag.as_mut().unwrap().target = target;
    }
    pub fn create() -> Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let inst = HINSTANCE(GetModuleHandleW(None)?.0);
            let name = w!("AeroBrowser");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: name,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: LoadIconW(Some(inst), APP_ICON)?,
                ..Default::default()
            });
            let h = CreateWindowExW(
                Default::default(),
                name,
                name,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1152,
                760,
                None,
                None,
                Some(inst),
                None,
            )?;
            let edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                None,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as _),
                0,
                0,
                1,
                1,
                Some(h),
                None,
                Some(inst),
                None,
            )?;
            use windows::Win32::UI::Controls::{
                ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
            };
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            });
            let tip = CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                None,
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                0,
                0,
                0,
                0,
                Some(h),
                None,
                Some(inst),
                None,
            )
            .unwrap_or_default();
            let mut ui = Self {
                motion: motion::Motion::new(),
                menu_panel: None,
                zoom_popup: None,
                wheel: 0,
                tip,
                tools: vec![],
                pin_start: 0,
                pin_width: 0,
                h,
                edit,
                icons: [None, None],
                dpi: 96,
                font: HFONT::default(),
                hits: vec![],
                drag: None,
                start: 0,
                scroll: None,
                focus_requested: false,
            };
            ui.scale();
            Ok(ui)
        }
    }
    fn scale(&mut self) {
        unsafe {
            self.dpi = GetDpiForWindow(self.h).max(96) as i32;
            if let Ok(module) = GetModuleHandleW(None) {
                for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
                    let n = GetSystemMetricsForDpi(metric, self.dpi as u32);
                    if let Ok(img) = LoadImageW(
                        Some(HINSTANCE(module.0)),
                        APP_ICON,
                        IMAGE_ICON,
                        n,
                        n,
                        LR_DEFAULTCOLOR,
                    ) {
                        SendMessageW(
                            self.h,
                            WM_SETICON,
                            Some(WPARAM(kind as usize)),
                            Some(LPARAM(img.0 as _)),
                        );
                        self.icons[kind as usize] = Some(crate::favicon::Icon(HICON(img.0)));
                    }
                }
            }
            let old = self.font;
            self.font = font(self.px(15), 400, false);
            SendMessageW(
                self.edit,
                WM_SETFONT,
                Some(WPARAM(self.font.0 as _)),
                Some(LPARAM(1)),
            );
            if !old.is_invalid() {
                let _ = DeleteObject(old.into());
            }
        }
    }
    pub(crate) fn px(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }
    fn dip(&self, n: i32) -> i32 {
        n * 96 / self.dpi
    }
    pub fn theme(&self, dark: bool) {
        DARK.set(dark);
        unsafe {
            let flag = BOOL::from(dark);
            let _ = DwmSetWindowAttribute(
                self.h,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &flag as *const _ as _,
                4,
            );
            let _ = InvalidateRect(Some(self.edit), None, true);
        }
    }
    pub fn focus(&mut self) {
        unsafe {
            let _ = SetFocus(Some(self.edit));
            SendMessageW(self.edit, 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
        self.focus_requested = true;
    }
    pub fn address(&self, text: &str) {
        unsafe {
            SETTING.set(true);
            let _ = SetWindowTextW(self.edit, &HSTRING::from(text));
            SETTING.set(false);
        }
    }
    pub fn input(&self) -> String {
        unsafe {
            let mut buf = vec![0; GetWindowTextLengthW(self.edit) as usize + 1];
            let n = GetWindowTextW(self.edit, &mut buf);
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }
    pub fn menu(&self, list: Vec<(String, Cmd)>) -> Option<Cmd> {
        unsafe {
            let m = CreatePopupMenu().ok()?;
            for (i, (s, _)) in list.iter().enumerate() {
                let flags = if s.is_empty() {
                    MF_SEPARATOR
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(m, flags, i + 1, &HSTRING::from(s.replace('&', "&&")));
            }
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let id = TrackPopupMenu(
                m,
                TPM_RETURNCMD
                    | TPM_RIGHTBUTTON
                    | if self.motion.enabled && motion::allowed(SPI_GETMENUANIMATION) {
                        TPM_VERPOSANIMATION
                    } else {
                        TPM_NOANIMATION
                    },
                point.x,
                point.y,
                None,
                self.h,
                None,
            )
            .0;
            let _ = DestroyMenu(m);
            if id > 0 {
                list.into_iter().nth(id as usize - 1).map(|p| p.1)
            } else {
                None
            }
        }
    }
}
fn rgb(v: u32) -> COLORREF {
    COLORREF(v.swap_bytes() >> 8)
}
struct Palette {
    bg: COLORREF,
    field: COLORREF,
    bar: COLORREF,
    text: COLORREF,
    sub: COLORREF,
    accent: COLORREF,
    tint: COLORREF,
}
impl Palette {
    fn new(dark: bool) -> Self {
        let [bg, field, bar, text, sub, accent, tint] = if dark {
            [
                0x13181f, 0x29323e, 0x1c242d, 0xeaf0f6, 0xaab7c8, 0x66dbc7, 0x163f40,
            ]
        } else {
            [
                0xeff4f7, 0xeff3f6, 0xffffff, 0x192f44, 0x566a7b, 0x00796d, 0xd4f2eb,
            ]
        }
        .map(rgb);
        Self {
            bg,
            field,
            bar,
            text,
            sub,
            accent,
            tint,
        }
    }
}
fn font(size: i32, weight: i32, icons: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            if icons {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe UI")
            },
        )
    }
}
struct Canvas {
    dc: HDC,
    dpi: i32,
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
impl Canvas {
    fn scaled(&self, r: RECT) -> RECT {
        let [left, top, right, bottom] =
            [r.left, r.top, r.right, r.bottom].map(|n| n * self.dpi / 96);
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }
    fn fill(&self, r: RECT, color: COLORREF, radius: i32) {
        unsafe {
            let r = self.scaled(r);
            SetDCBrushColor(self.dc, color);
            if radius == 0 {
                FillRect(self.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            } else {
                let d = radius * 2 * self.dpi / 96;
                let _ = RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
            }
        }
    }
    fn text(&self, r: RECT, s: &str, color: COLORREF, size: i32, weight: i32, left: bool) {
        // Never pass the dangling sentinel of an empty UTF-16 slice into GDI.
        if s.is_empty() {
            return;
        }
        unsafe {
            let f = font(
                size * self.dpi / 96,
                weight,
                s.starts_with(|c: char| ('\u{e000}'..='\u{f8ff}').contains(&c)),
            );
            let old = SelectObject(self.dc, f.into());
            SetTextColor(self.dc, color);
            let flags = DT_SINGLELINE
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | DT_NOPREFIX
                | if left { DT_LEFT } else { DT_CENTER };
            DrawTextW(
                self.dc,
                &mut s.encode_utf16().collect::<Vec<_>>(),
                &mut self.scaled(r),
                flags,
            );
            SelectObject(self.dc, old);
            let _ = DeleteObject(f.into());
        }
    }
}
impl App {
    pub fn layout(&mut self) {
        unsafe {
            let mut r = RECT::default();
            let h = self.ui.h;
            let _ = GetClientRect(h, &mut r);
            let px = |n| self.ui.px(n);
            let _ = MoveWindow(
                self.ui.edit,
                px(171),
                px(55),
                (r.right
                    - px(if self.tabs[self.active].url.is_empty() {
                        375
                    } else {
                        425
                    }))
                .max(1),
                px(23),
                true,
            );
            r.top = px(91);
            if let Some(p) = &mut self.preview
                && let Some(v) = &self.tabs[self.active].view
                && !IsIconic(h).as_bool()
            {
                r = p.layout(&self.ui, r, v);
            }
            if let Some(v) = self.view() {
                let show = !IsIconic(h).as_bool() && r.bottom > r.top;
                if show {
                    let _ = v.ctrl.SetBounds(r);
                }
                let _ = v.ctrl.SetIsVisible(show);
                if show && self.ui.focus_requested && GetFocus() != self.ui.edit {
                    let _ = v
                        .ctrl
                        .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    self.ui.focus_requested = false;
                }
            }
            self.paint()
        }
    }
    pub fn click(&mut self, x: i32, y: i32, msg: u32) -> Result<()> {
        if msg == WM_LBUTTONUP {
            if self.preview_drag(x, y)? {
                return Ok(());
            }
            self.ui.track(x, y);
            if let Some(d) = self.ui.drag.take() {
                if let Some((to, _)) = d.target {
                    self.move_tab(d.id, to);
                    return Ok(());
                }
                if (d.x - x).abs() + (d.y - y).abs() >= self.ui.px(5) {
                    return Ok(());
                }
            }
        }
        let cmd = self
            .ui
            .hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|(_, cmd)| cmd.clone());
        match (msg, cmd) {
            (WM_RBUTTONUP, Some(Cmd::ToggleGroup(g))) => self.command(Cmd::GroupMenu(g)),
            (WM_MBUTTONUP, Some(Cmd::Select(id) | Cmd::Remove(id))) => self.close(id),
            (WM_RBUTTONUP, Some(Cmd::Select(id) | Cmd::Remove(id))) => self.tab_menu(id),
            (WM_LBUTTONUP, Some(cmd)) => self.command(cmd),
            _ => Ok(()),
        }
    }
    pub fn paint(&mut self) {
        self.render(false)
    }
    pub fn paint_frame(&mut self) {
        self.render(true)
    }
    fn render(&mut self, frame: bool) {
        use Cmd::*;
        unsafe {
            let h = self.ui.h;
            if IsIconic(h).as_bool() {
                return;
            }
            let t = &self.tabs[self.active];
            if !frame {
                let _ = SetWindowTextW(h, &HSTRING::from(format!("{} — AeroBrowser", t.label())));
            }
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            if r.right <= 0 || r.bottom <= 0 {
                return;
            }
            let full = t.view.is_none();
            let height = if (full || self.preview.is_some()) && !frame {
                r.bottom
            } else {
                self.ui.px(91)
            };
            let screen = GetDC(Some(h));
            let dc = CreateCompatibleDC(Some(screen));
            let bm = CreateCompatibleBitmap(screen, r.right, height);
            let old = SelectObject(dc, bm.into());
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetBkMode(dc, TRANSPARENT);
            let c = Canvas {
                dc,
                dpi: self.ui.dpi,
            };
            let p = Palette::new(self.store.data.settings.dark);
            let w = self.ui.dip(r.right) + 1;
            let ht = self.ui.dip(r.bottom) + 1;
            self.ui.hits.clear();
            let mut hit = |r, cmd| self.ui.hits.push((c.scaled(r), cmd));
            c.fill(rect(0, 0, w, ht), p.bg, 0);
            c.fill(rect(0, 42, w, 48), p.bar, 0);
            let mut strip = Vec::with_capacity(self.tabs.len() + self.groups.open.len());
            let mut selected_slot = 0;
            for (i, t) in self.tabs.iter().enumerate() {
                if let Some(g) = t.group.and_then(|id| self.groups.get(id)) {
                    if i == 0 || self.tabs[i - 1].group != t.group {
                        strip.push((i, Some(g)))
                    }
                    if g.collapsed {
                        if i == self.active {
                            selected_slot = strip.len() - 1
                        }
                        continue;
                    }
                }
                if i == self.active {
                    selected_slot = strip.len()
                }
                strip.push((i, None));
            }
            let pins = crate::groups::pinned(&self.tabs);
            let count = strip.len() - pins;
            let shown = pins.min(((w - 90 - if count > 0 { 115 } else { 0 }) / 40).max(1) as usize);
            let pin_width = 40 * shown as i32;
            self.ui.pin_width = pin_width;
            let available = w - 90 - pin_width;
            let visible = count.min((available / 115).max(1) as usize);
            let start = self
                .ui
                .scroll
                .unwrap_or_else(|| (selected_slot + 1).saturating_sub(pins + visible))
                .min(count - visible);
            self.ui.start = start;
            if self.ui.scroll.is_none() && self.active < pins {
                self.ui.pin_start = self
                    .ui
                    .pin_start
                    .clamp((self.active + 1).saturating_sub(shown), self.active);
            }
            let first = self.ui.pin_start.min(pins - shown);
            self.ui.pin_start = first;
            let tw = (available / visible.max(1) as i32).min(225);
            let mut tools = Vec::with_capacity(shown);
            let color = |group: &crate::groups::Group| {
                let (_, light, dark) = crate::groups::COLORS[group.color];
                rgb(if self.store.data.settings.dark {
                    dark
                } else {
                    light
                })
            };
            for (j, (index, header)) in strip[first..first + shown]
                .iter()
                .chain(&strip[pins + start..pins + start + visible])
                .copied()
                .enumerate()
            {
                let x = 8 + if j < shown {
                    40 * j as i32
                } else {
                    pin_width + (j - shown) as i32 * tw
                };
                let tw = if j < shown { 40 } else { tw };
                let tab = &self.tabs[index];
                if let Some(g) = header {
                    let pill = rect(x + 3, 10, tw - 9, 28);
                    hit(rect(x, 6, tw - 2, 36), ToggleGroup(g.id));
                    c.fill(pill, color(g), 9);
                    self.ui
                        .motion
                        .hover(&c, pill, &ToggleGroup(g.id), color(g), p.accent);
                    let fg = if self.store.data.settings.dark {
                        rgb(0x142333)
                    } else {
                        rgb(0xffffff)
                    };
                    let n = self.tabs[index..]
                        .iter()
                        .take_while(|t| t.group == Some(g.id))
                        .count();
                    c.text(
                        rect(x + 6, 10, 21, 28),
                        if g.collapsed { "\u{e76c}" } else { "\u{e70d}" },
                        fg,
                        11,
                        400,
                        false,
                    );
                    c.text(rect(x + 30, 10, tw - 68, 28), &g.name, fg, 13, 600, true);
                    c.text(
                        rect(x + tw - 36, 10, 28, 28),
                        &n.to_string(),
                        fg,
                        12,
                        600,
                        false,
                    );
                    if g.collapsed && t.group == Some(g.id) {
                        c.fill(rect(x + 9, 40, tw - 22, 2), color(g), 0)
                    }
                    continue;
                }
                let selected = index == self.active;
                let area = rect(x, 6, tw - 2, 36);
                hit(area, Select(tab.id));
                if selected {
                    c.fill(area, p.bar, 9);
                    c.fill(rect(x, 30, tw - 2, 13), p.bar, 0);
                }
                self.ui.motion.hover(
                    &c,
                    area,
                    &Select(tab.id),
                    if selected { p.bar } else { p.bg },
                    p.tint,
                );
                let size = (16 * c.dpi + 48) / 96;
                let origin = c.scaled(rect(x + 10, 16, 16, 16));
                if !tab.site.image.as_ref().is_some_and(|icon| {
                    DrawIconEx(
                        c.dc,
                        origin.left,
                        origin.top,
                        icon.0,
                        size,
                        size,
                        0,
                        None,
                        DI_NORMAL,
                    )
                    .is_ok()
                }) {
                    c.text(rect(x + 6, 7, 24, 34), "\u{e774}", p.sub, 16, 400, false);
                }
                if tab.pin.is_some() {
                    tools.push((c.scaled(area), HSTRING::from(tab.label())));
                    continue;
                }
                let glyph = if tab.protected {
                    "\u{e718}"
                } else if tab.loading {
                    "\u{e895}"
                } else if tab.state == State::Sleeping
                    || (tab.view.is_none() && !tab.url.is_empty())
                {
                    "\u{e708}"
                } else {
                    ""
                };
                let reserve = if glyph.is_empty() {
                    0
                } else {
                    c.text(
                        rect(x + tw - 49, 7, 18, 34),
                        glyph,
                        if selected { p.accent } else { p.sub },
                        12,
                        400,
                        false,
                    );
                    19
                };
                c.text(
                    rect(x + 34, 6, tw - 65 - reserve, 36),
                    tab.label(),
                    if selected { p.text } else { p.sub },
                    13,
                    if selected { 600 } else { 400 },
                    true,
                );
                let close = rect(x + tw - 31, 10, 26, 28);
                self.ui.motion.hover(
                    &c,
                    close,
                    &Remove(tab.id),
                    if selected { p.bar } else { p.bg },
                    p.tint,
                );
                c.text(close, "\u{e711}", p.sub, 10, 400, false);
                hit(close, Remove(tab.id));
                if let Some(g) = tab.group.and_then(|id| self.groups.get(id)) {
                    c.fill(rect(x + 2, 40, tw - 5, 2), color(g), 0)
                }
            }
            if let Some((_, x)) = self.ui.drag.as_ref().and_then(|d| d.target) {
                c.fill(rect(x * 96 / self.ui.dpi - 1, 5, 3, 36), p.accent, 1);
            }
            let plus = rect(12 + pin_width + tw * visible as i32, 6, 34, 36);
            self.ui.motion.hover(&c, plus, &New, p.bg, p.tint);
            c.text(plus, "\u{e710}", p.text, 15, 400, false);
            hit(plus, New);
            let list = rect(w - 42, 6, 34, 36);
            self.ui.motion.hover(&c, list, &TabList, p.bg, p.tint);
            c.text(list, "\u{e70d}", p.text, 14, 400, false);
            hit(list, TabList);
            let field = rect(151, 49, w - 313, 34);
            c.fill(field, p.field, 16);
            hit(field, Focus);
            let shield = rect(w - 198, 48, 34, 36);
            if !t.url.is_empty() {
                let badge = rect(w - 249, 53, 49, 26);
                let custom = t.preview
                    || crate::zoom::different(t.zoom, self.store.data.zoom.default_factor());
                let bg = if custom { p.tint } else { p.field };
                c.fill(badge, bg, 8);
                self.ui.motion.hover(&c, badge, &ZoomPanel, bg, p.bg);
                c.text(
                    badge,
                    &format!("{:.0}%", 100. * if t.preview { 1. } else { t.zoom }),
                    if custom { p.accent } else { p.sub },
                    12,
                    600,
                    false,
                );
                if !t.preview {
                    hit(badge, ZoomPanel);
                }
            }
            self.ui.motion.hover(&c, shield, &Shield, p.field, p.tint);
            let host = crate::shield::host(&t.url).unwrap_or_default();
            let active = self.shield.shared.active(&host);
            c.text(
                shield,
                "\u{ea18}",
                if active { p.accent } else { p.sub },
                17,
                400,
                false,
            );
            if active && t.traffic.blocked.get() > 0 {
                c.fill(rect(w - 177, 68, 6, 6), p.accent, 3);
            }
            hit(shield, Shield);
            let marked = self.store.marked(&t.url);
            for (x, glyph, cmd) in [
                (7, "\u{e72b}", Back),
                (42, "\u{e72a}", Forward),
                (77, "\u{e72c}", Reload),
                (112, "\u{e80f}", Home),
                (w - 161, if marked { "\u{e735}" } else { "\u{e734}" }, Star),
                (w - 119, "\u{e896}", Downloads),
                (w - 80, "\u{e81c}", History),
                (w - 41, "\u{e712}", Menu),
            ] {
                let b = rect(x, 48, 34, 36);
                self.ui.motion.hover(&c, b, &cmd, p.bar, p.tint);
                c.text(
                    b,
                    glyph,
                    if marked && cmd == Star {
                        p.accent
                    } else {
                        p.text
                    },
                    16,
                    400,
                    false,
                );
                hit(b, cmd);
            }
            if let Some(preview) = &self.preview {
                preview.draw(&c, &p, w, &mut hit);
            }
            if full {
                let y = (ht / 2 - 65).max(104);
                if t.url.is_empty() {
                    c.fill(rect(w / 2 - 26, y, 52, 52), p.tint, 16);
                    c.text(
                        rect(w / 2 - 26, y, 52, 52),
                        "\u{e709}",
                        p.accent,
                        26,
                        400,
                        false,
                    );
                    c.text(
                        rect(0, y + 60, w, 47),
                        "AeroBrowser",
                        p.text,
                        32,
                        600,
                        false,
                    );
                    c.text(
                        rect(0, y + 108, w, 30),
                        "Введите адрес или запрос в верхней строке",
                        p.sub,
                        15,
                        400,
                        false,
                    );
                    for (i, (title, cmd)) in [
                        ("Закладки", Bookmarks),
                        ("История", History),
                        ("Загрузки", Downloads),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let b = rect(w / 2 - 192 + i as i32 * 132, y + 161, 120, 40);
                        c.fill(b, p.bar, 10);
                        self.ui.motion.hover(&c, b, &cmd, p.bar, p.tint);
                        c.text(b, title, p.text, 14, 500, false);
                        hit(b, cmd);
                    }
                } else {
                    c.text(
                        rect(0, y, w, 42),
                        if t.creating {
                            "Загрузка…"
                        } else {
                            "Обновить страницу   ·   F5"
                        },
                        p.sub,
                        16,
                        400,
                        false,
                    );
                }
            }
            if !frame {
                self.ui.tooltips(tools);
            }
            self.ui.motion.blend_strip(dc);
            let _ = BitBlt(screen, 0, 0, r.right, height, Some(dc), 0, 0, SRCCOPY);
            SelectObject(dc, old);
            let _ = DeleteObject(bm.into());
            let _ = DeleteDC(dc);
            ReleaseDC(Some(h), screen);
        }
    }
}
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
const REDRAW: u32 = WM_APP + 21;
unsafe extern "system" fn panel_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CTLCOLORSTATIC => {
                let dc = HDC(w.0 as _);
                let p = Palette::new(DARK.get());
                SetTextColor(dc, p.text);
                SetBkColor(dc, p.bar);
                SetDCBrushColor(dc, p.bar);
                return LRESULT(GetStockObject(DC_BRUSH).0 as _);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0 => {
                return LRESULT(MA_NOACTIVATE as _);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                let _ = EndPaint(h, &ps);
                let _ = PostMessageW(Some(h), REDRAW, WPARAM(0), LPARAM(0));
            }
            WM_SIZE => {
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_CLOSE => dispatch(move |a| {
                if a.source_window.as_ref().is_some_and(|s| s.h == h) {
                    a.source_window.take();
                } else if a.manager.as_ref().is_some_and(|m| m.h == h) {
                    a.close_manager()
                } else if a.ui.menu_panel.is_some() {
                    a.close_menu()
                } else if a.ui.zoom_popup == Some(h) {
                    a.hide_zoom()
                } else {
                    a.dismiss()
                }
                Ok(())
            }),
            WM_GETMINMAXINFO => {
                if GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 {
                    let dpi = GetDpiForWindow(h) as i32;
                    (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                        x: 630 * dpi / 96,
                        y: 420 * dpi / 96,
                    };
                }
            }
            WM_DPICHANGED => {
                let r = *(l.0 as *const RECT);
                let _ = SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            _ => return DefWindowProcW(h, msg, w, l),
        }
        LRESULT(0)
    }
}
fn panel(owner: HWND, title: PCWSTR, popup: bool) -> Result<HWND> {
    unsafe {
        let name = w!("AeroBrowser.Panel");
        let inst = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            hInstance: inst,
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(inst), APP_ICON)?,
            ..Default::default()
        });
        let dpi = GetDpiForWindow(owner) as i32;
        let (ex, style) = if popup {
            (
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                WS_POPUP | WS_BORDER,
            )
        } else {
            (WINDOW_EX_STYLE::default(), WS_OVERLAPPEDWINDOW)
        };
        let mut r = RECT::default();
        GetWindowRect(owner, &mut r)?;
        let w = (820 * dpi / 96).min(r.right - r.left);
        let h = (640 * dpi / 96).min(r.bottom - r.top);
        CreateWindowExW(
            ex,
            name,
            title,
            style,
            (r.left + r.right - w) / 2,
            (r.top + r.bottom - h) / 2,
            w,
            h,
            Some(owner),
            None,
            Some(inst),
            None,
        )
    }
}
fn draw_panel(h: HWND, paint: impl FnOnce(&Canvas, &Palette, i32, i32)) {
    unsafe {
        let mut r = RECT::default();
        if !IsWindowVisible(h).as_bool()
            || IsIconic(h).as_bool()
            || GetClientRect(h, &mut r).is_err()
            || r.right == 0
            || r.bottom == 0
        {
            return;
        }
        let screen = GetDC(Some(h));
        let dc = CreateCompatibleDC(Some(screen));
        let bm = CreateCompatibleBitmap(screen, r.right, r.bottom);
        let old = SelectObject(dc, bm.into());
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT);
        let dpi = GetDpiForWindow(h) as i32;
        let c = Canvas { dc, dpi };
        let p = Palette::new(DARK.get());
        let (w, hgt) = (r.right * 96 / dpi, r.bottom * 96 / dpi);
        c.fill(rect(0, 0, w + 2, hgt + 2), p.bar, 0);
        paint(&c, &p, w, hgt);
        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bm.into());
        let _ = DeleteDC(dc);
        ReleaseDC(Some(h), screen);
    }
}
