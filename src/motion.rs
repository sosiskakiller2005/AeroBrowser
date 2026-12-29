//! Transitions are driven by one temporary Win32 timer. No WebView pixels are copied.
use super::*;
use std::time::Instant;

const FRAME: usize = 6;
const DURATION: u128 = 150;
fn progress(ms: u128) -> f32 {
    let x = ms.min(DURATION) as f32 / DURATION as f32;
    1. - (1. - x).powi(3)
}
pub(super) fn allowed(setting: SYSTEM_PARAMETERS_INFO_ACTION) -> bool {
    let mut value = BOOL::default();
    unsafe {
        SystemParametersInfoW(
            setting,
            0,
            Some(&mut value as *mut _ as _),
            Default::default(),
        )
        .is_ok()
            && value.as_bool()
    }
}
struct Strip {
    start: Instant,
    dc: HDC,
    image: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}
impl Drop for Strip {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.image.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
impl Strip {
    fn capture(hwnd: HWND, h: i32) -> Option<Self> {
        unsafe {
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r).ok()?;
            if r.right <= 0
                || r.bottom < h
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
            {
                return None;
            }
            let w = r.right;
            let src = GetDC(Some(hwnd));
            let dc = CreateCompatibleDC(Some(src));
            let image = CreateCompatibleBitmap(src, w, h);
            let old = SelectObject(dc, image.into());
            let ok =
                !image.is_invalid() && BitBlt(dc, 0, 0, w, h, Some(src), 0, 0, SRCCOPY).is_ok();
            ReleaseDC(Some(hwnd), src);
            ok.then_some(Self {
                dc,
                image,
                old,
                start: Instant::now(),
                w,
                h,
            })
        }
    }
}
#[derive(Default)]
pub(super) struct Motion {
    pub enabled: bool,
    #[cfg(test)]
    pub frames: u32,
    running: bool,
    strip: Option<Strip>,
    popup: Option<(HWND, Instant)>,
    hot: Option<(Cmd, bool)>,
    previous: Option<(Cmd, bool)>,
    hover_start: Option<Instant>,
    tracking: Option<HWND>,
}
impl Motion {
    fn home(&self) -> bool {
        self.hot.as_ref().is_some_and(|h| h.1) || self.previous.as_ref().is_some_and(|h| h.1)
    }
    pub fn clear_strip(&mut self) {
        self.strip = None;
    }
    pub fn new() -> Self {
        Self {
            enabled: allowed(SPI_GETCLIENTAREAANIMATION),
            ..Default::default()
        }
    }
    fn arm(&mut self, owner: HWND) -> bool {
        if !self.running && self.enabled {
            self.running = unsafe { SetTimer(Some(owner), FRAME, 16, None) } != 0;
        }
        self.running
    }
    pub fn forget(&mut self, h: HWND) {
        if self.popup.is_some_and(|(p, _)| p == h) {
            self.popup = None
        }
        if self.tracking == Some(h) {
            self.tracking = None;
            self.hot = None;
            self.previous = None;
            self.hover_start = None
        }
    }
    pub fn appear(&mut self, owner: HWND, h: HWND) {
        if self.enabled && self.arm(owner) {
            unsafe {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 12, LWA_ALPHA);
            }
            self.popup = Some((h, Instant::now()));
        } else {
            unsafe {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            }
        }
    }
    pub fn blend_strip(&self, dc: HDC) {
        if let Some(s) = &self.strip {
            let opacity = ((1. - progress(s.start.elapsed().as_millis())) * 255.) as u8;
            unsafe {
                let _ = AlphaBlend(
                    dc,
                    0,
                    0,
                    s.w,
                    s.h,
                    s.dc,
                    0,
                    0,
                    s.w,
                    s.h,
                    BLENDFUNCTION {
                        SourceConstantAlpha: opacity,
                        ..Default::default()
                    },
                );
            }
        }
    }
    pub fn hover(&self, c: &Canvas, r: RECT, cmd: &Cmd, base: COLORREF, tint: COLORREF) {
        let matches = |v: &(Cmd, bool)| v.0 == *cmd && v.1 == (r.top >= 91);
        let on = self.hot.as_ref().is_some_and(matches);
        if !on && !self.previous.as_ref().is_some_and(matches) {
            return;
        }
        let p = self
            .hover_start
            .map_or(1., |start| progress(start.elapsed().as_millis()));
        let weight = if on { p } else { 1. - p };
        let channel = |shift: u32| {
            let a = ((base.0 >> shift) & 255) as f32;
            let b = ((tint.0 >> shift) & 255) as f32;
            ((a + (b - a) * weight).round() as u32) << shift
        };
        c.fill(r, COLORREF(channel(0) | channel(8) | channel(16)), 8)
    }
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        !self.running && self.strip.is_none() && self.popup.is_none() && self.hover_start.is_none()
    }
}
impl Ui {
    pub fn transition(&mut self) {
        if self.motion.enabled {
            let strip = Strip::capture(self.h, self.px(42));
            if strip.is_some() && self.motion.arm(self.h) {
                self.motion.strip = strip;
            }
        }
    }
}
impl App {
    pub fn motion_setting(&mut self) {
        self.ui.motion.enabled = allowed(SPI_GETCLIENTAREAANIMATION);
        if !self.ui.motion.enabled {
            self.frame();
        }
    }
    fn frame(&mut self) {
        #[cfg(test)]
        {
            self.ui.motion.frames += 1;
        }
        let m = &mut self.ui.motion;
        let active = |t: Instant| m.enabled && t.elapsed().as_millis() < DURATION;
        let home = m.home();
        let repaint = m.hover_start.is_some() || m.strip.is_some();
        if let Some((h, start)) = m.popup {
            let opacity = if active(start) {
                (255. * progress(start.elapsed().as_millis())) as u8
            } else {
                m.popup = None;
                255
            };
            unsafe {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), opacity, LWA_ALPHA);
            }
        }
        if m.strip.as_ref().is_some_and(|s| !active(s.start)) {
            m.strip = None
        }
        if m.hover_start.is_some_and(|t| !active(t)) {
            m.hover_start = None;
            m.previous = None;
        }
        if m.popup.is_none() && m.strip.is_none() && m.hover_start.is_none() && m.running {
            unsafe {
                let _ = KillTimer(Some(self.ui.h), FRAME);
            }
            m.running = false;
        }
        if repaint {
            if home {
                self.paint()
            } else {
                self.paint_frame()
            }
            self.draw_zoom();
        }
    }
    pub fn motion_message(&mut self, msg: &MSG) -> bool {
        if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == FRAME {
            self.frame();
            return true;
        }
        if msg.hwnd != self.ui.h && self.ui.zoom_popup != Some(msg.hwnd) {
            return false;
        }
        let cmd = match msg.message {
            WM_MOUSEMOVE if msg.wParam.0 & 1 == 0 => {
                if self.ui.motion.tracking != Some(msg.hwnd) {
                    self.ui.motion.tracking = Some(msg.hwnd);
                    unsafe {
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                            dwFlags: TME_LEAVE,
                            hwndTrack: msg.hwnd,
                            ..Default::default()
                        });
                    }
                }
                let x = msg.lParam.0 as i16 as i32;
                let y = (msg.lParam.0 >> 16) as i16 as i32;
                if msg.hwnd == self.ui.h {
                    self.ui
                        .hit(x, y)
                        .filter(|(_, cmd)| *cmd != Cmd::Focus)
                        .map(|(r, cmd)| (cmd, r.top >= self.ui.px(91)))
                } else {
                    self.ui.zoom_hit(x, y).map(|cmd| (cmd, false))
                }
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE
                if self.ui.motion.tracking == Some(msg.hwnd) =>
            {
                self.ui.motion.tracking = None;
                None
            }
            _ => return false,
        };
        let m = &mut self.ui.motion;
        if cmd != m.hot {
            m.previous = m.hot.take();
            m.hot = cmd;
            if m.arm(self.ui.h) {
                m.hover_start = Some(Instant::now())
            } else {
                let home = m.home();
                m.previous = None;
                if home {
                    self.paint()
                } else {
                    self.paint_frame()
                }
                self.draw_zoom();
            }
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ease_out_stops() {
        assert_eq!(progress(0), 0.);
        assert!(progress(75) > 0.5);
        assert_eq!(progress(150), 1.);
        assert_eq!(progress(900), 1.);
    }
}
