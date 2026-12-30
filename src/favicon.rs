//! The STA owns all window handles. Only encoded bytes and normalized pixels
//! cross the thread boundary. No COM pointer to a tab survives in a request.
use crate::{App, Tab, dispatch, engine, storage, ui};
use rusqlite::{Connection, params};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::mpsc::Sender,
};
use webview2_com::{GetFaviconCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Gdi::*, Imaging::*},
        System::Com::*,
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, Result},
};

const SIDE: u32 = 32;
const BYTES: usize = (SIDE * SIDE * 4) as usize;
const MAX_PNG: usize = 128 * 1024;
const CAPACITY: i64 = 256;

pub struct Icon(pub HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}
impl Icon {
    pub(crate) fn from_pixels(pixels: &[u8]) -> Option<Self> {
        if pixels.len() != BYTES {
            return None;
        }
        unsafe {
            let n = SIDE as i32;
            let color = CreateBitmap(n, n, 1, 32, Some(pixels.as_ptr().cast()));
            let mask = CreateBitmap(n, n, 1, 1, Some([0u8; BYTES / 32].as_ptr().cast()));
            let icon = if mask.is_invalid() || color.is_invalid() {
                None
            } else {
                CreateIconIndirect(&ICONINFO {
                    fIcon: true.into(),
                    hbmColor: color,
                    hbmMask: mask,
                    ..Default::default()
                })
                .ok()
                .map(Self)
            };
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            icon
        }
    }
}
fn page_key(url: &str) -> Option<i64> {
    let (clean, _) = storage::for_disk((url.to_owned(), String::new()));
    let mut u = url::Url::parse(&clean).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    let mut h = DefaultHasher::new();
    u.as_str().hash(&mut h);
    Some(h.finish() as i64)
}
#[derive(Default)]
pub struct Site {
    pub image: Option<Icon>,
    initialized: bool,
    key: Option<i64>,
    generation: u64,
    busy: bool,
    again: bool,
}
impl Site {
    // A discarded controller may never deliver its pending completion.
    // Keep the previously rendered icon valid until its replacement arrives.
    pub fn invalidate_requests(&mut self) {
        self.generation += 1;
        self.busy = false;
        self.again = false;
    }
}
#[derive(Clone, Copy)]
struct Ticket {
    id: u64,
    generation: u64,
    key: i64,
}
impl Ticket {
    fn current(self, app: &mut App) -> Option<&mut Tab> {
        app.find(self.id)
            .filter(|t| t.site.generation == self.generation && t.site.key == Some(self.key))
    }
}
enum Action {
    Lookup,
    Replace(Vec<u8>),
    Remove,
}
pub struct Request {
    ticket: Ticket,
    action: Action,
}
pub struct Reply {
    ticket: Ticket,
    fresh: bool,
    pixels: Option<Vec<u8>>,
}

impl Tab {
    pub fn lookup_icon(&mut self, store: &storage::Store) {
        self.site.initialized = true;
        let key = page_key(&self.url);
        if key == self.site.key {
            return;
        }
        self.site = Site {
            initialized: true,
            key,
            generation: self.site.generation + 1,
            ..Default::default()
        };
        if let Some(key) = key {
            store.icon(Request {
                ticket: Ticket {
                    id: self.id,
                    generation: self.site.generation,
                    key,
                },
                action: Action::Lookup,
            });
        }
    }
}
impl App {
    pub fn restore_icons(&mut self) {
        for t in self.tabs.iter_mut().filter(|t| !t.site.initialized) {
            t.lookup_icon(&self.store);
        }
    }
    pub fn receive_icons(&mut self) {
        while let Ok(Reply {
            ticket,
            fresh,
            pixels,
        }) = self.store.icons.try_recv()
        {
            if let Some(tab) = ticket.current(self) {
                if let Some(data) = pixels {
                    tab.site.image = Icon::from_pixels(&data);
                }
                if fresh {
                    self.icon_done(ticket);
                }
            }
        }
    }
    fn icon_done(&mut self, ticket: Ticket) {
        if let Some(tab) = ticket.current(self) {
            tab.site.busy = false;
            if std::mem::take(&mut tab.site.again) {
                self.refresh_icon(ticket.id)
            }
        }
    }
    pub fn refresh_icon(&mut self, id: u64) {
        let Some(t) = self.find(id) else { return };
        let (Some(key), Some(view)) = (t.site.key, &t.view) else {
            return;
        };
        if t.site.busy {
            t.site.again = true;
            return;
        }
        let Ok(api) = view.web.cast::<ICoreWebView2_15>() else {
            return;
        };
        let ticket = Ticket {
            id,
            key,
            generation: t.site.generation,
        };
        t.site.busy = true;
        unsafe {
            if engine::string(|p| api.FaviconUri(p)).is_ok_and(|uri| uri.is_empty()) {
                if t.loading {
                    t.site.busy = false;
                    return;
                }
                self.store.icon(Request {
                    ticket,
                    action: Action::Remove,
                });
                return;
            }
            let handler = GetFaviconCompletedHandler::create(Box::new(move |hr, stream| {
                let action = hr.ok().and_then(|_| match stream {
                    Some(s) => read_png(&s),
                    None => Some(Action::Remove),
                });
                dispatch(move |app| {
                    if ticket.current(app).is_some() {
                        if let Some(action) = action {
                            app.store.icon(Request { ticket, action })
                        } else {
                            app.icon_done(ticket)
                        }
                    }
                    Ok(())
                });
                Ok(())
            }));
            if api
                .GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler)
                .is_err()
            {
                t.site.busy = false;
            }
        }
    }
}

// WebView2 returns an already populated memory stream on the STA.
fn read_png(stream: &IStream) -> Option<Action> {
    let mut png = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut n = 0;
        unsafe {
            stream
                .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                .ok()
                .ok()?;
        }
        if n == 0 {
            break;
        }
        if png.len() + n as usize > MAX_PNG {
            return None;
        }
        png.extend_from_slice(&buf[..n as usize]);
    }
    Some(if png.is_empty() {
        Action::Remove
    } else {
        Action::Replace(png)
    })
}
fn decode(factory: &IWICImagingFactory, png: &[u8]) -> Result<Vec<u8>> {
    if png.len() > MAX_PNG
        || png.len() < 24
        || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        || png[16..24]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|s| !(1..=1024).contains(&u32::from_be_bytes(*s)))
    {
        return Err(E_INVALIDARG.into());
    }
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(png)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, SIDE, SIDE, WICBitmapInterpolationModeFant)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; BYTES];
        converter.CopyPixels(std::ptr::null(), SIDE * 4, &mut pixels)?;
        Ok(pixels)
    }
}
fn open_cache(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    db.execute_batch("PRAGMA cache_size=-128; PRAGMA synchronous=NORMAL;
      CREATE TABLE IF NOT EXISTS icons(page INTEGER UNIQUE, pixels BLOB NOT NULL CHECK(length(pixels)=4096));")?;
    Ok(db)
}
fn save(db: &mut Connection, key: i64, data: &[u8]) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO icons(page,pixels)
         SELECT ?1,?2 WHERE NOT EXISTS (SELECT 1 FROM icons WHERE page=?1 AND pixels=?2)",
        params![key, data],
    )?;
    tx.execute("DELETE FROM icons WHERE rowid IN (SELECT rowid FROM icons ORDER BY rowid DESC LIMIT -1 OFFSET ?)",[CAPACITY])?;
    tx.commit()
}
pub struct Worker {
    cache: Option<Connection>,
    com: bool,
    factory: Option<IWICImagingFactory>,
    tx: Sender<Reply>,
    window: usize,
}
impl Worker {
    pub fn new(path: &Path, window: usize, tx: Sender<Reply>) -> Self {
        Self {
            cache: open_cache(path).ok(),
            com: unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() },
            factory: None,
            tx,
            window,
        }
    }
    pub fn lookup(&self, url: &str) -> Option<Vec<u8>> {
        self.pixels(page_key(url)?)
    }
    fn pixels(&self, key: i64) -> Option<Vec<u8>> {
        self.cache
            .as_ref()?
            .query_row(
                "SELECT pixels FROM icons WHERE page=? AND length(pixels)=4096",
                [key],
                |r| r.get(0),
            )
            .ok()
    }
    pub fn clear(&self) {
        if let Some(db) = &self.cache {
            let _ = db.execute("DELETE FROM icons", []);
        }
    }
    pub fn process(&mut self, Request { ticket, action }: Request) {
        let key = ticket.key;
        let fresh = !matches!(action, Action::Lookup);
        let pixels = match action {
            Action::Lookup => self.pixels(key),
            Action::Remove => {
                if let Some(db) = &self.cache {
                    let _ = db.execute("DELETE FROM icons WHERE page=?", [key]);
                }
                Some(Vec::new())
            }
            Action::Replace(png) => {
                if self.com && self.factory.is_none() {
                    self.factory = unsafe {
                        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
                    }
                }
                let data = self.factory.as_ref().and_then(|f| decode(f, &png).ok());
                if let (Some(db), Some(buf)) = (&mut self.cache, &data) {
                    let _ = save(db, key, buf);
                }
                data
            }
        };
        if (fresh || pixels.is_some())
            && self
                .tx
                .send(Reply {
                    ticket,
                    fresh,
                    pixels,
                })
                .is_ok()
        {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.window as _)),
                    ui::ICONS_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.factory.take();
        if self.com {
            unsafe { CoUninitialize() }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::*;
    #[test]
    fn bounded_and_isolated() {
        let mut db = open_cache(Path::new(":memory:")).unwrap();
        for i in 0..=CAPACITY {
            save(&mut db, i, &[1; BYTES]).unwrap();
        }
        save(&mut db, 1, &[3; BYTES]).unwrap();
        let stats = db
            .query_row(
                "SELECT count(*),min(page),sum(length(pixels)) FROM icons",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(stats, (CAPACITY, 1, CAPACITY * BYTES as i64));
        assert!(save(&mut db, 0, &[1; 4]).is_err());
        assert_eq!(
            page_key("https://a.com/?password=x"),
            page_key("https://a.com/#login")
        );
        assert_ne!(page_key("https://a.com/x"), page_key("https://a.com/y"));
        assert_ne!(page_key("https://a.com/x"), page_key("http://a.com/x"));
        assert!(page_key("file:///C:/test").is_none());
    }
    #[test]
    fn png_and_icon_lifetime() {
        // GetGuiResources counts all threads. Other tests create and release
        // COM helper windows, so keep the strict equality check in isolation.
        const CHILD: &str = "AERO_ICON_TEST_PROCESS";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "favicon::tests::png_and_icon_lifetime",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(result.success());
            return;
        }
        let (tx, _) = std::sync::mpsc::channel();
        let worker = Worker::new(Path::new(":memory:"), 0, tx);
        assert!(worker.com);
        let factory: IWICImagingFactory = unsafe {
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        let mut png = include_bytes!("../assets/AeroBrowser.png").to_vec();
        let pixels = decode(&factory, &png).unwrap();
        assert_eq!(pixels.len(), BYTES);
        assert_eq!(pixels[3], 0);
        assert_eq!(pixels[(16 * 32 + 16) * 4 + 3], 255);
        png[16] = 1;
        assert!(decode(&factory, &png).is_err());
        assert!(decode(&factory, &png[..8]).is_err());
        assert!(Icon::from_pixels(&[]).is_none());
        let counts = || unsafe {
            [GR_USEROBJECTS, GR_GDIOBJECTS].map(|kind| GetGuiResources(GetCurrentProcess(), kind))
        };
        let owned = Icon::from_pixels(&pixels).unwrap();
        let before = counts();
        for _ in 0..1000 {
            drop(Icon::from_pixels(&pixels).unwrap())
        }
        assert_eq!(before, counts());
        drop(owned);
        assert!(counts()[0] < before[0]);
    }
}
