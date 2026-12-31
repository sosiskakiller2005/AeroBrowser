//! Native controls and a real CDP viewport on the currently selected controller.
use super::developer::call;
use super::*;
use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

pub const PRESETS: [(i32, i32); 6] = [
    (375, 812),
    (390, 844),
    (430, 932),
    (768, 1024),
    (1024, 768),
    (1440, 900),
];
#[derive(Clone, Copy, PartialEq)]
pub enum Control {
    Presets,
    Size(i32, i32),
    Rotate,
    Fit,
    Touch,
    MobileAgent,
}
#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    w: i32,
    h: i32,
    dpr: f64,
    scale: f64,
}
impl Metrics {
    fn payload(self) -> serde_json::Value {
        let landscape = self.w > self.h;
        json!({"width":self.w,"height":self.h,"deviceScaleFactor":self.dpr,
            "screenWidth":self.w,"screenHeight":self.h,"mobile":false,
            "dontSetVisibleSize":true,"scale":self.scale,
            "screenOrientation":{"type":if landscape{"landscapePrimary"}else{"portraitPrimary"},"angle":if landscape{90}else{0}}})
    }
}
pub(super) struct Resize {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dx: i32,
    dy: i32,
    ratio: f64,
}
pub struct Preview {
    pub id: u64,
    pub fields: [HWND; 3],
    pub bounds: RECT,
    pub(super) drag: Option<Resize>,
    pub w: i32,
    pub h: i32,
    pub dpr: f64,
    touch: bool,
    mobile_agent: bool,
    zoom: Option<f64>,
    visible_scale: f64,
    sent: Option<Metrics>,
    busy: bool,
    token: std::rc::Rc<()>,
}
impl Drop for Preview {
    fn drop(&mut self) {
        for h in self.fields {
            if !h.is_invalid() {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
}
const INPUTS: [(i32, i32); 3] = [(88, 54), (160, 54), (254, 45)];
fn start(width: i32) -> i32 {
    ((width - 530) / 2).max(0)
}
impl Preview {
    fn new(owner: HWND, id: u64) -> Result<Self> {
        let mut p = Self {
            id,
            fields: [HWND::default(); 3],
            bounds: RECT::default(),
            drag: None,
            w: 375,
            h: 812,
            dpr: 2.,
            touch: false,
            mobile_agent: false,
            zoom: None,
            visible_scale: 1.,
            sent: None,
            busy: false,
            token: Default::default(),
        };
        unsafe {
            for h in &mut p.fields {
                *h = CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    None,
                    WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_CENTER as _),
                    0,
                    0,
                    1,
                    1,
                    Some(owner),
                    None,
                    None,
                    None,
                )?;
                SendMessageW(*h, 0xc5, Some(WPARAM(6)), None);
            }
        }
        p.write();
        Ok(p)
    }
    fn write(&self) {
        SETTING.set(true);
        for (h, s) in self.fields.into_iter().zip([
            self.w.to_string(),
            self.h.to_string(),
            self.dpr.to_string(),
        ]) {
            unsafe {
                let _ = SetWindowTextW(h, &HSTRING::from(s));
            }
        }
        SETTING.set(false);
    }
    fn read(&mut self) {
        let [w, h, dpr] = self.fields.map(|h| {
            let mut s = [0u16; 16];
            let n = unsafe { GetWindowTextW(h, &mut s) };
            String::from_utf16_lossy(&s[..n as usize]).replace(',', ".")
        });
        if let Ok(n @ 1..=8192) = w.parse() {
            self.w = n
        }
        if let Ok(n @ 1..=8192) = h.parse() {
            self.h = n
        }
        if let Ok(n) = dpr.parse::<f64>()
            && (0.5..=5.).contains(&n)
        {
            self.dpr = n;
        }
        self.write()
    }
    fn command(
        &self,
        web: &ICoreWebView2,
        method: &str,
        params: serde_json::Value,
        metrics: bool,
    ) -> Result<()> {
        let token = self.token.clone();
        call(web, method, params, move |r| {
            dispatch(move |a| {
                let Some(p) = a
                    .preview
                    .as_mut()
                    .filter(|p| std::rc::Rc::ptr_eq(&p.token, &token))
                else {
                    return Ok(());
                };
                if r.is_err() {
                    a.stop_preview()?;
                    a.layout();
                    return Err(Error::new(
                        E_FAIL,
                        "WebView2 отклонил параметры эмуляции. Обычный режим восстановлен.",
                    ));
                }
                if metrics {
                    p.busy = false;
                    a.layout();
                }
                Ok(())
            })
        })
    }
    pub(super) fn layout(&mut self, ui: &Ui, client: RECT, view: &crate::engine::View) -> RECT {
        let web = &view.web;
        let left = start(ui.dip(client.right) + 1);
        for (h, (x, w)) in self.fields.into_iter().zip(INPUTS) {
            unsafe {
                SendMessageW(h, WM_SETFONT, Some(WPARAM(ui.font.0 as usize)), None);
                let _ = SetWindowPos(
                    h,
                    None,
                    ui.px(left + x + 2),
                    ui.px(102),
                    ui.px(w - 4),
                    ui.px(23),
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        let dpi = ui.dpi as f64 / 96.;
        // WebView2 also incorporates the accessibility text scale. Win32
        // positions controls at monitor DPI, CDP scales the rasterized page.
        let mut raster = dpi;
        if let Ok(c) = view.ctrl.cast::<crate::ICoreWebView2Controller3>() {
            unsafe {
                let _ = c.RasterizationScale(&mut raster);
            }
        }
        let space_w = (client.right - ui.px(36)).max(1);
        let space_h = (client.bottom - ui.px(166)).max(1);
        let fit = (space_w as f64 / self.w as f64).min(space_h as f64 / self.h as f64) / dpi;
        let scale = self.zoom.unwrap_or(1.).min(fit).max(0.001);
        self.visible_scale = scale;
        let width = (self.w as f64 * scale * dpi).round().max(1.) as i32;
        let height = (self.h as f64 * scale * dpi).round().max(1.) as i32;
        self.bounds = rect(
            (client.right - width) / 2,
            ui.px(146) + (space_h - height) / 2,
            width,
            height,
        );
        let next = Metrics {
            w: self.w,
            h: self.h,
            dpr: self.dpr,
            scale: scale * dpi / raster.max(0.1),
        };
        if !self.busy && self.sent != Some(next) {
            self.sent = Some(next);
            self.busy = true;
            if let Err(e) = self.command(
                web,
                "Emulation.setDeviceMetricsOverride",
                next.payload(),
                true,
            ) {
                dispatch(move |a| {
                    a.stop_preview()?;
                    a.layout();
                    Err(e)
                });
            }
        }
        self.bounds
    }
    pub(super) fn draw(
        &self,
        c: &Canvas,
        p: &Palette,
        width: i32,
        hit: &mut impl FnMut(RECT, Cmd),
    ) {
        c.fill(rect(0, 91, width, 43), p.bar, 0);
        let x = start(width);
        let mut button = |offset, w, text: &str, cmd, selected| {
            let r = rect(x + offset, 98, w, 29);
            c.fill(r, if selected { p.tint } else { p.field }, 7);
            c.text(
                r,
                text,
                if selected { p.accent } else { p.text },
                13,
                500,
                false,
            );
            hit(r, cmd)
        };
        use Control::*;
        button(
            4,
            77,
            if self.mobile_agent {
                "Android ▾"
            } else {
                "Размер ▾"
            },
            Cmd::Device(Presets),
            self.mobile_agent,
        );
        for (left, w) in INPUTS {
            c.fill(rect(x + left, 98, w, 29), p.field, 6);
        }
        c.text(rect(x + 142, 98, 18, 29), "×", p.sub, 14, 500, false);
        c.text(rect(x + 214, 98, 40, 29), "DPR", p.sub, 12, 500, false);
        button(306, 33, "↻", Cmd::Device(Rotate), false);
        let pct = (self.bounds.right - self.bounds.left) as f64 * 9600. / (self.w * c.dpi) as f64;
        button(
            345,
            88,
            &if self.zoom.is_none() {
                format!("Авто {pct:.0}%")
            } else {
                format!("Вписать {pct:.0}%")
            },
            Cmd::Device(Fit),
            self.zoom.is_none(),
        );
        button(439, 53, "Touch", Cmd::Device(Touch), self.touch);
        button(498, 28, "×", Cmd::Responsive, false);
        let dip = |n| n * 96 / c.dpi;
        let r = self.bounds;
        let (mx, my) = (dip((r.left + r.right) / 2), dip((r.top + r.bottom) / 2));
        for x in [dip(r.left) - 9, dip(r.right) + 5] {
            c.fill(rect(x, my - 18, 4, 36), p.sub, 2);
        }
        c.fill(rect(mx - 18, dip(r.bottom) + 5, 36, 4), p.sub, 2);
    }
}
impl App {
    pub fn toggle_preview(&mut self) -> Result<()> {
        if self.preview.is_some() {
            self.stop_preview()?;
        } else {
            self.dismiss();
            self.hide_zoom();
            let t = &mut self.tabs[self.active];
            let Some(v) = &t.view else { return Ok(()) };
            let preview = Preview::new(self.ui.h, t.id)?;
            unsafe {
                let settings = v.web.Settings()?;
                v.ctrl.SetZoomFactor(1.)?;
                if let Err(e) = settings.SetIsZoomControlEnabled(false) {
                    let _ = v.ctrl.SetZoomFactor(t.zoom);
                    return Err(e);
                }
            }
            t.preview = true;
            self.preview = Some(preview);
        }
        self.layout();
        Ok(())
    }
    pub fn stop_preview(&mut self) -> Result<()> {
        let Some(p) = self.preview.take() else {
            return Ok(());
        };
        let Some(t) = self.find(p.id) else {
            return Ok(());
        };
        t.preview = false;
        if let Some(v) = &t.view {
            let clear = call(
                &v.web,
                "Emulation.clearDeviceMetricsOverride",
                json!({}),
                report_error,
            );
            let agent = if p.mobile_agent {
                call(
                    &v.web,
                    "Emulation.setUserAgentOverride",
                    json!({"userAgent":""}),
                    report_error,
                )
            } else {
                Ok(())
            };
            let touch = if p.touch {
                set_touch(&v.web, false)
            } else {
                Ok(())
            };
            let zoom = unsafe {
                v.web
                    .Settings()
                    .and_then(|settings| settings.SetIsZoomControlEnabled(true))
            };
            t.apply_zoom(t.zoom)?;
            zoom?;
            touch?;
            agent?;
            clear?;
        }
        Ok(())
    }
    pub fn preview_commit(&mut self, h: HWND) -> Result<()> {
        if let Some(p) = &mut self.preview
            && p.fields.contains(&h)
        {
            p.read();
            self.layout()
        }
        Ok(())
    }
    pub fn preview_key(&mut self, msg: &MSG) -> Result<bool> {
        if msg.message != WM_KEYDOWN {
            return Ok(false);
        }
        let Some(p) = &mut self.preview else {
            return Ok(false);
        };
        let Some(i) = p.fields.iter().position(|&h| h == msg.hwnd) else {
            return Ok(false);
        };
        match msg.wParam.0 {
            13 => {
                p.read();
                self.layout();
            }
            27 => p.write(),
            9 if unsafe { GetKeyState(VK_CONTROL.0 as i32) } >= 0 => unsafe {
                let next = (i + if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                    2
                } else {
                    1
                }) % 3;
                let _ = SetFocus(Some(p.fields[next]));
                SendMessageW(p.fields[next], 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
            },
            65 if unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 => unsafe {
                SendMessageW(msg.hwnd, 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
            },
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn device_action(&mut self, action: Control) -> Result<()> {
        let Some(p) = &mut self.preview else {
            return Ok(());
        };
        use Control::*;
        p.read();
        match action {
            Presets => {
                let mut list = PRESETS
                    .into_iter()
                    .map(|(w, h)| (format!("{w} × {h}"), Cmd::Device(Size(w, h))))
                    .collect::<Vec<_>>();
                list.push((String::new(), Cmd::Empty));
                let label = if p.mobile_agent {
                    "Вернуть обычный User-Agent"
                } else {
                    "Мобильный User-Agent (Android)"
                };
                list.push((label.into(), Cmd::Device(MobileAgent)));
                return self.popup(list);
            }
            MobileAgent => {
                if let Some(v) = &self.tabs[self.active].view {
                    let agent = if p.mobile_agent {
                        String::new()
                    } else {
                        let settings =
                            unsafe { v.web.Settings()? }.cast::<crate::ICoreWebView2Settings2>()?;
                        let default =
                            crate::engine::string(|out| unsafe { settings.UserAgent(out) })?;
                        let major = default
                            .split_once("Chrome/")
                            .and_then(|(_, s)| s.split('.').next())
                            .and_then(|v| v.parse::<u32>().ok())
                            .ok_or_else(|| {
                                Error::new(E_FAIL, "Не удалось определить версию Chromium.")
                            })?;
                        format!(
                            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Mobile Safari/537.36"
                        )
                    };
                    p.command(
                        &v.web,
                        "Emulation.setUserAgentOverride",
                        json!({"userAgent":agent}),
                        false,
                    )?;
                    p.mobile_agent = !p.mobile_agent;
                }
            }
            Size(w, h) => {
                p.w = w;
                p.h = h;
                p.zoom = None;
            }
            Rotate => std::mem::swap(&mut p.w, &mut p.h),
            Fit => p.zoom = None,
            Touch => {
                if let Some(v) = &self.tabs[self.active].view {
                    set_touch(&v.web, !p.touch)?;
                    p.touch = !p.touch;
                }
            }
        }
        p.write();
        self.layout();
        Ok(())
    }
    pub fn preview_zoom(&mut self, delta: i32) -> Result<()> {
        if let Some(p) = &mut self.preview {
            p.zoom = if delta == 0 {
                None
            } else {
                Some((p.visible_scale + delta as f64 * 0.1).clamp(0.05, 2.))
            };
            self.layout()
        }
        Ok(())
    }
    pub fn preview_start_drag(&mut self, x: i32, y: i32) -> bool {
        let Some(p) = &mut self.preview else {
            return false;
        };
        let r = p.bounds;
        let gap = self.ui.px(14);
        if x < r.left - gap || x > r.right + gap || y < r.top || y > r.bottom + gap {
            return false;
        }
        let dx = if x >= r.right {
            2
        } else if x <= r.left {
            -2
        } else {
            0
        };
        let dy = if y >= r.bottom { 2 } else { 0 };
        if dx == 0 && dy == 0 {
            return false;
        }
        p.drag = Some(Resize {
            x,
            y,
            w: p.w,
            h: p.h,
            dx,
            dy,
            ratio: p.w as f64 / (r.right - r.left).max(1) as f64,
        });
        true
    }
    pub fn preview_drag(&mut self, x: i32, y: i32) -> Result<bool> {
        let Some(p) = &mut self.preview else {
            return Ok(false);
        };
        let Some(d) = &p.drag else { return Ok(false) };
        p.w = (d.w + ((x - d.x) as f64 * d.ratio * d.dx as f64).round() as i32).clamp(1, 8192);
        p.h = (d.h + ((y - d.y) as f64 * d.ratio * d.dy as f64).round() as i32).clamp(1, 8192);
        p.write();
        self.layout();
        Ok(true)
    }
}
fn report_error(r: Result<String>) {
    if let Err(err) = r {
        dispatch(move |_| Err(err))
    }
}
fn set_touch(web: &ICoreWebView2, on: bool) -> Result<()> {
    call(
        web,
        "Emulation.setTouchEmulationEnabled",
        json!({"enabled":on}),
        report_error,
    )?;
    let mouse = call(
        web,
        "Emulation.setEmitTouchEventsForMouse",
        json!({"enabled":on,"configuration":"mobile"}),
        report_error,
    );
    if mouse.is_err() && on {
        let _ = call(
            web,
            "Emulation.setTouchEmulationEnabled",
            json!({"enabled":false}),
            report_error,
        );
    }
    mouse
}
