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
pub const RULES_READY: u32 = WM_APP + 13;
pub const ICONS_READY: u32 = WM_APP + 12;
const APP_ICON: PCWSTR = PCWSTR(101 as *const u16);
pub const WAKE: u32 = WM_APP + 10;
pub const DB_ERROR: u32 = WM_APP + 11;
thread_local! {static DARK:Cell<bool>=const{Cell::new(false)};}
pub fn shortcut(key: u32) -> Option<Cmd> {
    use Cmd::*;
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    let shift = down(VK_SHIFT);
    Some(match (down(VK_CONTROL), key) {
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
        (true, 48) => Zoom(0),
        (false, 37) if down(VK_MENU) => Back,
        (false, 39) if down(VK_MENU) => Forward,
        _ => return None,
    })
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                BeginPaint(h, &mut p);
                let _ = EndPaint(h, &p);
                dispatch(|_| Ok(()));
            }
            WM_SIZE => dispatch(|a| {
                a.layout();
                Ok(())
            }),
            WM_MOVE => dispatch(|a| {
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
                    app.ui.track(x, y);
                    Ok(())
                })
            }
            WM_CAPTURECHANGED => dispatch(|app| {
                app.ui.drag = None;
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
                dispatch(move |app| {
                    if pt.y >= 0 && pt.y < app.ui.px(42) {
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
            WM_TIMER if w.0 == 1 => {
                let _ = KillTimer(Some(h), 1);
                dispatch(|a| {
                    a.manage();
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
    icons: [Option<crate::favicon::Icon>; 2],
    pub h: HWND,
    pub edit: HWND,
    dpi: i32,
    pub(crate) font: HFONT,
    drag: Option<Drag>,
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
            let mut ui = Self {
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
            let _ = SetWindowTextW(self.edit, &HSTRING::from(text));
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
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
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
                (r.right - px(375)).max(1),
                px(23),
                true,
            );
            r.top = px(91);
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
        use Cmd::*;
        unsafe {
            let h = self.ui.h;
            if IsIconic(h).as_bool() {
                return;
            }
            let t = &self.tabs[self.active];
            let _ = SetWindowTextW(h, &HSTRING::from(format!("{} — AeroBrowser", t.label())));
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            if r.right <= 0 || r.bottom <= 0 {
                return;
            }
            let full = t.view.is_none();
            let height = if full { r.bottom } else { self.ui.px(91) };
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
            let count = strip.len();
            let visible = count.min(((w - 90) / 115).max(1) as usize);
            let start = self
                .ui
                .scroll
                .unwrap_or_else(|| (selected_slot + 1).saturating_sub(visible))
                .min(count - visible);
            self.ui.start = start;
            let tw = ((w - 90) / visible as i32).min(225);
            let color = |group: &crate::groups::Group| {
                let (_, light, dark) = crate::groups::COLORS[group.color];
                rgb(if self.store.data.settings.dark {
                    dark
                } else {
                    light
                })
            };
            for (j, (index, header)) in strip.into_iter().enumerate().skip(start).take(visible) {
                let x = 8 + (j - start) as i32 * tw;
                let tab = &self.tabs[index];
                if let Some(g) = header {
                    let pill = rect(x + 3, 10, tw - 9, 28);
                    hit(rect(x, 6, tw - 2, 36), ToggleGroup(g.id));
                    c.fill(pill, color(g), 9);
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
                c.text(close, "\u{e711}", p.sub, 10, 400, false);
                hit(close, Remove(tab.id));
                if let Some(g) = tab.group.and_then(|id| self.groups.get(id)) {
                    c.fill(rect(x + 2, 40, tw - 5, 2), color(g), 0)
                }
            }
            if let Some((_, x)) = self.ui.drag.as_ref().and_then(|d| d.target) {
                c.fill(rect(x * 96 / self.ui.dpi - 1, 5, 3, 36), p.accent, 1);
            }
            let plus = rect(12 + tw * visible as i32, 6, 34, 36);
            c.text(plus, "\u{e710}", p.text, 15, 400, false);
            hit(plus, New);
            let list = rect(w - 42, 6, 34, 36);
            c.text(list, "\u{e70d}", p.text, 14, 400, false);
            hit(list, TabList);
            let field = rect(151, 49, w - 313, 34);
            c.fill(field, p.field, 16);
            hit(field, Focus);
            let shield = rect(w - 198, 48, 34, 36);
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
            let _ = BitBlt(screen, 0, 0, r.right, height, Some(dc), 0, 0, SRCCOPY);
            SelectObject(dc, old);
            let _ = DeleteObject(bm.into());
            let _ = DeleteDC(dc);
            ReleaseDC(Some(h), screen);
        }
    }
}
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
