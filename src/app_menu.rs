//! The main menu uses the same transient surface as the address suggestions.
use super::page_menu::Context;
use super::*;

pub(super) struct Menu {
    h: HWND,
    entries: Vec<(String, Cmd)>,
    selected: Option<usize>,
    prior_focus: HWND,
    context: Option<Context>,
}
fn height(title: &str) -> i32 {
    if title.is_empty() { 9 } else { 26 }
}
impl Menu {
    fn draw(&self) {
        draw_panel(self.h, |c, p, w, _| {
            let mut y = 5;
            for (i, (entry, cmd)) in self.entries.iter().enumerate() {
                let row = height(entry);
                if entry.is_empty() {
                    c.fill(rect(10, y + 4, w - 20, 1), p.bg, 0);
                } else {
                    if self.selected == Some(i) {
                        c.fill(rect(4, y, w - 8, row), p.tint, 6);
                    }
                    let (name, key) = entry.split_once('\t').unwrap_or((entry, ""));
                    c.text(
                        rect(15, y, if key.is_empty() { w - 30 } else { w - 131 }, row),
                        name,
                        if *cmd == Cmd::Empty { p.sub } else { p.text },
                        13,
                        400,
                        true,
                    );
                    c.text(rect(w - 108, y, 100, row), key, p.sub, 12, 400, false);
                }
                y += row;
            }
        });
    }
    fn hit(&self, point: POINT) -> Option<usize> {
        let mut r = RECT::default();
        unsafe {
            GetWindowRect(self.h, &mut r).ok()?;
        }
        if !unsafe { PtInRect(&r, point).as_bool() } {
            return None;
        }
        let mut y = (point.y - r.top - 1) * 96 / unsafe { GetDpiForWindow(self.h) } as i32 - 5;
        for (i, (entry, _)) in self.entries.iter().enumerate() {
            if y < 0 {
                return None;
            }
            y -= height(entry);
            if y < 0 && !entry.is_empty() {
                return Some(i);
            }
        }
        None
    }
}
impl App {
    pub fn main_menu(&mut self, entries: Vec<(String, Cmd)>) -> Result<()> {
        self.menu_at(entries, None)
    }
    pub(super) fn menu_at(
        &mut self,
        entries: Vec<(String, Cmd)>,
        context: Option<Context>,
    ) -> Result<()> {
        self.dismiss();
        self.close_menu();
        let owner = self.ui.h;
        unsafe {
            let mut client = RECT::default();
            GetClientRect(owner, &mut client)?;
            let width = self.ui.px(if context.is_some() { 350 } else { 304 }) + 2;
            let height = self
                .ui
                .px(10 + entries.iter().map(|(s, _)| height(s)).sum::<i32>())
                + 2;
            let mut pt = POINT {
                x: client.right - width - self.ui.px(8),
                y: self.ui.px(86),
            };
            let _ = ClientToScreen(owner, &mut pt);
            if let Some(ctx) = &context {
                pt = ctx.point;
            }
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            if !GetMonitorInfoW(
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
                || height > monitor.rcWork.bottom - monitor.rcWork.top
                || width > monitor.rcWork.right - monitor.rcWork.left
            {
                if let Some(cmd) = self.ui.menu(entries) {
                    if let Some(ctx) = context {
                        return ctx.select(self, cmd);
                    }
                    self.command(cmd)?
                }
                return Ok(());
            }
            let area = monitor.rcWork;
            let h = panel(owner, w!("Меню AeroBrowser"), true)?;
            let prior_focus = GetFocus();
            self.ui.menu_panel = Some(Menu {
                h,
                entries,
                selected: None,
                prior_focus,
                context,
            });
            if motion::allowed(SPI_GETMENUANIMATION) {
                self.ui.motion.appear(owner, h);
            } else {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            }
            let _ = SetFocus(Some(owner));
            SetWindowPos(
                h,
                Some(HWND_TOP),
                pt.x.clamp(area.left, area.right - width),
                pt.y.clamp(area.top, area.bottom - height),
                width,
                height,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )?;
            let _ = SetCapture(owner);
            self.ui.menu_panel.as_ref().unwrap().draw();
        }
        Ok(())
    }
    pub fn close_menu(&mut self) {
        if let Some(menu) = self.ui.menu_panel.take() {
            self.ui.motion.forget(menu.h);
            unsafe {
                if GetCapture() == self.ui.h {
                    let _ = ReleaseCapture();
                }
                let _ = DestroyWindow(menu.h);
                if GetFocus() == self.ui.h && IsWindow(Some(menu.prior_focus)).as_bool() {
                    let _ = SetFocus(Some(menu.prior_focus));
                }
            }
        }
    }
    pub fn menu_message(&mut self, msg: &MSG) -> Result<bool> {
        let Some(menu) = self.ui.menu_panel.as_mut() else {
            return Ok(false);
        };
        if msg.hwnd == menu.h && msg.message == REDRAW {
            menu.draw();
            return Ok(true);
        }
        if unsafe { GetCapture() } != self.ui.h {
            self.close_menu();
            return Ok(false);
        }
        let mut pick = None;
        let old = menu.selected;
        match msg.message {
            WM_MOUSEMOVE => menu.selected = menu.hit(msg.pt),
            WM_LBUTTONUP => {
                pick = menu.hit(msg.pt);
                if pick.is_none() {
                    self.close_menu();
                    return Ok(true);
                }
            }
            WM_LBUTTONDOWN => return Ok(true),
            WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                self.close_menu();
                return Ok(true);
            }
            WM_KEYDOWN if matches!(msg.wParam.0, 38 | 40 | 35 | 36) => {
                let n = menu.entries.len();
                let down = matches!(msg.wParam.0, 36 | 40);
                let mut index = if matches!(msg.wParam.0, 35 | 36) {
                    None
                } else {
                    old
                }
                .unwrap_or(if down { n - 1 } else { 0 });
                for _ in 0..n {
                    index = (index + if down { 1 } else { n - 1 }) % n;
                    if menu.entries[index].1 != Cmd::Empty {
                        menu.selected = Some(index);
                        break;
                    }
                }
            }
            WM_KEYDOWN if msg.wParam.0 == 13 => pick = menu.selected,
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                self.close_menu();
                return Ok(msg.wParam.0 == 27);
            }
            _ => return Ok(false),
        }
        if let Some(i) = pick {
            let command = menu.entries[i].1.clone();
            if command == Cmd::Empty {
                return Ok(true);
            }
            let context = menu.context.take();
            self.close_menu();
            if let Some(ctx) = context {
                return ctx.select(self, command).map(|_| true);
            }
            self.command(command)?;
            if !self.exiting {
                self.schedule();
                self.paint();
            }
        } else if menu.selected != old {
            menu.draw()
        }
        Ok(true)
    }
}
