//! On-demand DevTools Protocol calls. Never expose a port or a bridge to the page.
use super::*;
use serde_json::{Value, json};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};

pub(super) fn call(
    web: &ICoreWebView2,
    method: &str,
    params: Value,
    done: impl FnOnce(Result<String>) + 'static,
) -> Result<()> {
    let mut done = Some(done);
    let callback =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, value| {
            if let Some(done) = done.take() {
                done(hr.map(|_| value))
            }
            Ok(())
        }));
    unsafe {
        web.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params.to_string()),
            &callback,
        )
    }
}
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::{Rc, Weak},
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2WebResourceResponseReceivedEventArgs, ICoreWebView2WebResourceResponseView,
    },
    WebResourceResponseViewGetContentCompletedHandler,
};
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};

const MAX_HTML: u64 = 2 * 1024 * 1024;
const BUDGET: u64 = 8 * 1024 * 1024;
struct Body {
    url: String,
    stream: IStream,
    size: u64,
}
thread_local! {
    static SOURCES:RefCell<VecDeque<Weak<Document>>>=const{RefCell::new(VecDeque::new())};
}
/// GetContent must be requested during the document response on Evergreen.
/// Retain only small document streams. Weak entries never keep a WebView alive.
#[derive(Default)]
pub struct Document {
    wanted: RefCell<Option<String>>,
    pending: RefCell<Option<ICoreWebView2WebResourceResponseView>>,
    version: Cell<u64>,
    body: RefCell<Option<Body>>,
}
impl Document {
    pub fn begin(&self, url: &str) {
        self.version.set(self.version.get().wrapping_add(1));
        self.pending.take();
        self.body.take();
        self.wanted
            .replace(Some(url.split('#').next().unwrap_or_default().to_owned()));
    }
    fn keep(self: &Rc<Self>, body: Body) {
        SOURCES.with_borrow_mut(|cache| {
            let mut used = body.size;
            cache.retain(|entry| {
                let Some(doc) = entry.upgrade() else {
                    return false;
                };
                if Rc::ptr_eq(&doc, self) {
                    return false;
                }
                let Some(size) = doc.body.borrow().as_ref().map(|b| b.size) else {
                    return false;
                };
                if used + size > BUDGET {
                    doc.body.take();
                    return false;
                }
                used += size;
                true
            });
            self.body.replace(Some(body));
            cache.push_front(Rc::downgrade(self));
        });
    }
    pub fn received(
        self: &Rc<Self>,
        a: &ICoreWebView2WebResourceResponseReceivedEventArgs,
    ) -> Result<()> {
        if self.wanted.borrow().is_none() {
            return Ok(());
        }
        unsafe {
            let request = a.Request()?;
            let uri = crate::engine::string(|p| request.Uri(p))?;
            if uri.split('#').next() != self.wanted.borrow().as_deref() {
                return Ok(());
            }
            let dest =
                crate::engine::string(|p| request.Headers()?.GetHeader(w!("Sec-Fetch-Dest"), p))
                    .unwrap_or_default();
            if !dest.is_empty() && dest != "document" {
                return Ok(());
            }
            let response = a.Response()?;
            let mut status = 0;
            response.StatusCode(&mut status)?;
            if (300..400).contains(&status) {
                return Ok(());
            }
            self.wanted.take();
            let headers = response.Headers()?;
            let mime = crate::engine::string(|p| headers.GetHeader(w!("Content-Type"), p))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !(mime.starts_with("text/html") || mime.starts_with("application/xhtml+xml")) {
                return Ok(());
            }
            let size = crate::engine::string(|p| headers.GetHeader(w!("Content-Length"), p))
                .ok()
                .and_then(|s| s.parse::<u64>().ok());
            if size.is_some_and(|s| s > MAX_HTML) {
                return Ok(());
            }
            let weak = Rc::downgrade(self);
            let version = self.version.get();
            self.pending.replace(Some(response.clone()));
            let r =
                response.GetContent(&WebResourceResponseViewGetContentCompletedHandler::create(
                    Box::new(move |hr, stream| {
                        let Some(doc) = weak.upgrade().filter(|d| d.version.get() == version)
                        else {
                            return Ok(());
                        };
                        doc.pending.take();
                        if hr.is_ok()
                            && let Some(stream) = stream
                        {
                            let mut info = STATSTG::default();
                            if stream.Stat(&mut info, STATFLAG_NONAME).is_ok()
                                && info.cbSize <= MAX_HTML
                            {
                                doc.keep(Body {
                                    url: uri.clone(),
                                    stream,
                                    size: info.cbSize,
                                });
                            }
                        }
                        Ok(())
                    }),
                ));
            if r.is_err() {
                self.pending.take();
            }
            r
        }
    }
}
fn read_source(stream: IStream) -> Result<String> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        let mut len = 0;
        unsafe {
            stream
                .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut len))
                .ok()?;
        }
        if len == 0 {
            break;
        }
        if bytes.len() + len as usize > MAX_HTML as usize {
            return Err(Error::new(E_FAIL, "Исходный документ больше 2 МиБ."));
        }
        bytes.extend_from_slice(&buf[..len as usize]);
    }
    String::from_utf8(bytes).map_err(|_| {
        Error::new(
            E_FAIL,
            "Кодировка документа отличается от UTF-8. Откройте ответ в Network.",
        )
    })
}
fn unavailable() -> Error {
    Error::new(
        E_FAIL,
        "Исходный HTML недоступен или превышает 2 МиБ. Проверьте ответ в Network после перезагрузки.",
    )
}
pub struct Source {
    pub h: HWND,
    pub edit: HWND,
    font: HFONT,
}
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.h);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}
impl Source {
    fn new(owner: HWND, url: &str, html: &str) -> Result<Self> {
        let h = panel(
            owner,
            PCWSTR(
                HSTRING::from(format!(
                    "Исходный код — {}",
                    url.chars().take(180).collect::<String>()
                ))
                .as_ptr(),
            ),
            false,
        )?;
        let mut out = Self {
            h,
            edit: HWND::default(),
            font: HFONT::default(),
        };
        unsafe {
            let style = WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WS_HSCROLL
                | WINDOW_STYLE(
                    (ES_READONLY | ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL | ES_NOHIDESEL)
                        as _,
                );
            out.edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                None,
                style,
                0,
                0,
                1,
                1,
                Some(h),
                None,
                None,
                None,
            )?;
            out.font = CreateFontW(
                -15 * GetDpiForWindow(h) as i32 / 96,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Consolas"),
            );
            SendMessageW(
                out.edit,
                WM_SETFONT,
                Some(WPARAM(out.font.0 as usize)),
                None,
            );
            let text = html
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', "\r\n")
                .replace('\0', "\u{fffd}");
            SetWindowTextW(out.edit, &HSTRING::from(text))?;
            out.resize();
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetFocus(Some(out.edit));
        }
        Ok(out)
    }
    fn resize(&self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.h, &mut r);
            let _ = MoveWindow(self.edit, 0, 0, r.right, r.bottom, true);
        }
    }
}
impl App {
    pub fn source_message(&mut self, msg: &MSG) -> bool {
        let Some(s) = &self.source_window else {
            return false;
        };
        if msg.hwnd == s.h && msg.message == REDRAW {
            s.resize();
            return true;
        }
        if msg.hwnd != s.edit && msg.hwnd != s.h {
            return false;
        }
        if msg.message == WM_KEYDOWN {
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            match msg.wParam.0 {
                27 | 87 if ctrl || msg.wParam.0 == 27 => {
                    self.source_window.take();
                    return true;
                }
                65 if ctrl => {
                    unsafe {
                        SendMessageW(s.edit, 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
                    }
                    return true;
                }
                _ => {}
            }
        }
        unsafe {
            let _ = TranslateMessage(msg);
            DispatchMessageW(msg);
        }
        true
    }
    pub fn hard_reload(&mut self) -> Result<()> {
        if let Some(v) = self.view() {
            call(&v.web, "Page.reload", json!({"ignoreCache":true}), |r| {
                if let Err(err) = r {
                    dispatch(move |_| Err(err))
                }
            })?;
        }
        Ok(())
    }
    pub fn view_source(&mut self) -> Result<()> {
        let Some(v) = self.view() else { return Ok(()) };
        let (url, stream) = v
            .document
            .body
            .borrow()
            .as_ref()
            .map(|b| (b.url.clone(), b.stream.clone()))
            .ok_or_else(unavailable)?;
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None)?;
        }
        let html = read_source(stream)?;
        self.source_window = Some(Source::new(self.ui.h, &url, &html)?);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn developer_shortcuts() {
        for (key, ctrl, shift, cmd) in [
            (123, false, false, Cmd::DevTools),
            (73, true, true, Cmd::DevTools),
            (74, true, true, Cmd::DevTools),
            (74, true, false, Cmd::Downloads),
            (85, true, false, Cmd::Source),
            (82, true, true, Cmd::HardReload),
            (82, true, false, Cmd::Reload),
            (77, true, true, Cmd::Responsive),
        ] {
            assert!(shortcut_for(key, ctrl, shift, false) == Some(cmd));
        }
    }
}
