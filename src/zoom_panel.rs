use super::*;
const HIDE: usize = 5;
fn controls() -> [(RECT, &'static str, i32); 3] {
    [
        (rect(6, 6, 36, 32), "−", -1),
        (rect(114, 6, 36, 32), "+", 1),
        (rect(156, 6, 84, 32), "Сбросить", 0),
    ]
}
impl Ui {
    pub fn zoom_hit(&self, x: i32, y: i32) -> Option<Cmd> {
        let pt = POINT {
            x: self.dip(x),
            y: self.dip(y),
        };
        controls()
            .iter()
            .find(|(r, ..)| unsafe { PtInRect(r, pt).as_bool() })
            .map(|&(_, _, step)| Cmd::Zoom(step))
    }
}
impl App {
    pub fn hide_zoom(&mut self) {
        if let Some(h) = self.ui.zoom_popup.take() {
            self.ui.motion.forget(h);
            unsafe {
                let _ = KillTimer(Some(self.ui.h), HIDE);
                let _ = DestroyWindow(h);
            }
        }
    }
    pub fn show_zoom(&mut self) -> Result<()> {
        if crate::zoom::site(&self.tabs[self.active].url).is_none() {
            return Ok(());
        }
        self.close_menu();
        self.dismiss();
        unsafe {
            if self.ui.zoom_popup.is_none() {
                let mut r = RECT::default();
                GetClientRect(self.ui.h, &mut r)?;
                let mut pt = POINT {
                    x: r.right - self.ui.px(442),
                    y: self.ui.px(86),
                };
                let _ = ClientToScreen(self.ui.h, &mut pt);
                let h = panel(self.ui.h, w!("Масштаб страницы"), true)?;
                self.ui.zoom_popup = Some(h);
                self.ui.motion.appear(self.ui.h, h);
                SetWindowPos(
                    h,
                    Some(HWND_TOP),
                    pt.x,
                    pt.y,
                    self.ui.px(246) + 2,
                    self.ui.px(44) + 2,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )?;
            }
            self.draw_zoom();
            if SetTimer(Some(self.ui.h), HIDE, 3000, None) == 0 {
                self.hide_zoom()
            }
        }
        Ok(())
    }
    pub fn draw_zoom(&self) {
        if let Some(h) = self.ui.zoom_popup {
            draw_panel(h, |c, p, _, _| {
                c.text(
                    rect(43, 6, 70, 32),
                    &format!("{:.0}%", self.tabs[self.active].zoom * 100.),
                    p.text,
                    15,
                    600,
                    false,
                );
                for (r, label, step) in controls() {
                    c.fill(r, p.field, 8);
                    self.ui
                        .motion
                        .hover(c, r, &Cmd::Zoom(step), p.field, p.tint);
                    c.text(
                        r,
                        label,
                        p.accent,
                        if step == 0 { 13 } else { 20 },
                        600,
                        false,
                    );
                }
            });
        }
    }
    pub fn zoom_message(&mut self, msg: &MSG) -> Result<bool> {
        if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == HIDE {
            self.hide_zoom();
            return Ok(true);
        }
        if self.ui.zoom_popup == Some(msg.hwnd) {
            match msg.message {
                REDRAW => self.draw_zoom(),
                WM_LBUTTONUP => {
                    if let Some(cmd) = self.ui.zoom_hit(
                        msg.lParam.0 as i16 as i32,
                        (msg.lParam.0 >> 16) as i16 as i32,
                    ) {
                        self.command(cmd)?;
                        self.paint_frame();
                    }
                }
                _ => return Ok(false),
            }
            return Ok(true);
        }
        if self.ui.zoom_popup.is_some()
            && (matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
            ) || (msg.message == WM_KEYDOWN && msg.wParam.0 == 27))
        {
            self.hide_zoom();
        }
        Ok(false)
    }
}
