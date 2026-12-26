//! Network and cosmetic rules. One immutable matcher for every controller on the STA.
mod cosmetic;
mod lists;
const COSMETIC: u8 = 8;
pub const STYLE_TIMER: usize = 0x10000;
use crate::{App, engine::string, ui};
use adblock::request::Request;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::Path,
    rc::Rc,
    sync::mpsc,
    time::Instant,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::*,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub mask: u8,
    pub cosmetic: bool,
    pub exceptions: BTreeSet<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            mask: 3,
            cosmetic: true,
            exceptions: BTreeSet::new(),
        }
    }
}
impl Config {
    pub fn load(db: &rusqlite::Connection) -> rusqlite::Result<Self> {
        use rusqlite::OptionalExtension;
        db.execute_batch("CREATE TABLE IF NOT EXISTS protection(id INTEGER PRIMARY KEY,enabled INTEGER NOT NULL,mask INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS protection_sites(host TEXT PRIMARY KEY NOT NULL);")?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('protection') WHERE name='cosmetic')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            db.execute_batch(
                "ALTER TABLE protection ADD COLUMN cosmetic INTEGER NOT NULL DEFAULT 1",
            )?;
        }
        let (enabled, mask, cosmetic) = db
            .query_row(
                "SELECT enabled,mask,cosmetic FROM protection WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get::<_, u8>(1)?, r.get(2)?)),
            )
            .optional()?
            .unwrap_or((true, 3, true));
        let exceptions = db
            .prepare("SELECT host FROM protection_sites")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            enabled,
            mask: mask & 7,
            cosmetic,
            exceptions,
        })
    }
    pub fn save(&self, db: &mut rusqlite::Connection) -> rusqlite::Result<()> {
        let tx = db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO protection(id,enabled,mask,cosmetic) VALUES(1,?,?,?)",
            rusqlite::params![self.enabled, self.mask, self.cosmetic],
        )?;
        tx.execute("DELETE FROM protection_sites", [])?;
        for site in &self.exceptions {
            tx.execute("INSERT INTO protection_sites VALUES(?)", [site])?;
        }
        tx.commit()
    }
    pub fn selected(&self) -> u8 {
        if !self.enabled {
            0
        } else if self.cosmetic && self.mask & 5 != 0 {
            self.mask | COSMETIC
        } else {
            self.mask
        }
    }
}
pub fn host(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    Some(u.host_str()?.trim_end_matches('.').to_ascii_lowercase())
}

#[derive(Default)]
pub struct Traffic {
    page: RefCell<(String, String)>,
    pub blocked: Cell<u64>,
    seen: Cell<u64>,
    pub network: Cell<u64>,
    pub started: Cell<Option<Instant>>,
    pub load_ms: Cell<u64>,
    pub status: Cell<i32>,
    pub css_rules: Cell<u32>,
}
impl Traffic {
    pub fn begin(&self, url: &str) {
        self.blocked.set(0);
        self.load_ms.set(0);
        self.css_rules.set(0);
        self.started.set(Some(Instant::now()));
        self.source(url)
    }
    pub fn source(&self, url: &str) {
        self.page
            .replace((url.into(), host(url).unwrap_or_default()));
    }
    pub fn record(&self, dir: &Path, id: u64) {
        let data = format!(
            r#"{{"seen":{},"blocked":{},"network":{},"load_ms":{},"status":{},"css_rules":{}}}"#,
            self.seen.get(),
            self.blocked.get(),
            self.network.get(),
            self.load_ms.get(),
            self.status.get(),
            self.css_rules.get()
        );
        let _ = std::fs::write(dir.join(format!("traffic-{id}.json")), data);
    }
}
pub struct Shared {
    pub config: RefCell<Config>,
    engine: RefCell<Option<lists::Rules>>,
    pub measure: bool,
}
fn kind(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match ctx {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => {
            "media"
        }
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
        _ => "other",
    }
}
impl Shared {
    pub fn active(&self, host: &str) -> bool {
        let cfg = self.config.borrow();
        cfg.selected() != 0 && !cfg.exceptions.contains(host) && self.engine.borrow().is_some()
    }
    pub fn intercept(
        &self,
        env: &ICoreWebView2Environment,
        traffic: &Traffic,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
    ) -> Result<()> {
        traffic.seen.set(traffic.seen.get() + 1);
        let page = traffic.page.borrow();
        if page.1.is_empty() || !self.active(&page.1) {
            return Ok(());
        }
        unsafe {
            let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            args.ResourceContext(&mut ctx)?;
            let req = args.Request()?;
            let headers = req.Headers()?;
            let header = |name: PCWSTR| string(|p| headers.GetHeader(name, p)).unwrap_or_default();
            // The context DOCUMENT also covers top-level navigations and downloads.
            if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                && !matches!(header(w!("Sec-Fetch-Dest")).as_str(), "iframe" | "frame")
            {
                return Ok(());
            }
            let url = string(|p| req.Uri(p))?;
            let mut source = header(w!("Referer"));
            if source.is_empty() {
                source = header(w!("Origin"));
            }
            let origin = if source.starts_with("https://") || source.starts_with("http://") {
                &source
            } else {
                &page.0
            };
            let Ok(request) = Request::new(&url, origin, kind(ctx), &string(|p| req.Method(p))?)
            else {
                return Ok(());
            };
            let block = self
                .engine
                .borrow()
                .as_ref()
                .is_some_and(|e| e.check_network_request(&request).should_block());
            drop(page);
            if block {
                let response = env.CreateWebResourceResponse(
                    None,
                    403,
                    w!("Blocked by AeroBrowser"),
                    w!("Cache-Control: no-store\r\nContent-Length: 0\r\n"),
                )?;
                args.SetResponse(&response)?;
                traffic.blocked.set(traffic.blocked.get() + 1);
            }
        }
        Ok(())
    }
}
pub struct Shield {
    pub shared: Rc<Shared>,
    tx: mpsc::Sender<lists::Job>,
    rx: mpsc::Receiver<lists::Update>,
    pub pending: bool,
    pub status: String,
}
impl Shield {
    pub fn new(dir: &Path, window: usize, cfg: Config) -> Self {
        let measure = std::env::var_os("AEROBROWSER_DATA").is_some()
            && std::env::var_os("AEROBROWSER_MEASURE").is_some();
        let (tx, work) = mpsc::channel();
        let (out, rx) = mpsc::channel();
        let path = dir.join("filters.sqlite3");
        std::thread::spawn(move || {
            lists::run(path, work, measure, |msg| {
                if out.send(msg).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(window as _)),
                            ui::RULES_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        });
        let mut shield = Self {
            shared: Rc::new(Shared {
                config: RefCell::new(cfg),
                engine: RefCell::new(None),
                measure,
            }),
            tx,
            rx,
            pending: false,
            status: String::new(),
        };
        shield.configure();
        shield
    }
    pub fn configure(&mut self) {
        let mask = self.shared.config.borrow().selected();
        self.pending = mask != 0 && self.shared.engine.borrow().is_none();
        if mask == 0 {
            self.shared.engine.take();
            self.status = "Фильтрация выключена".into();
        } else {
            self.status = "Подготовка правил…".into();
        }
        let _ = self.tx.send(lists::Job::Select(mask));
    }
    pub fn update(&mut self) {
        self.status = "Проверка обновлений…".into();
        let _ = self.tx.send(lists::Job::Refresh);
    }
    fn receive(&mut self) -> bool {
        let mut changed = false;
        for update in self.rx.try_iter() {
            if self.shared.config.borrow().selected() != update.mask {
                continue;
            }
            if let Some(engine) = update.engine {
                self.shared.engine.replace(Some(engine));
                changed = true;
            }
            self.pending = false;
            self.status = update.status.into();
        }
        changed
    }
}
impl App {
    pub fn change_protection(&mut self, rebuild: bool) -> Result<()> {
        let cfg = self.store.data.protection.clone();
        self.shield.shared.config.replace(cfg.clone());
        self.store.protection(cfg);
        if rebuild {
            self.shield.configure();
            for tab in &mut self.tabs {
                if let Some(view) = &mut tab.view {
                    view.filter(self.store.data.protection.selected() != 0)?;
                }
            }
            self.ensure_views()?;
        }
        self.refresh_styles();
        Ok(())
    }
    pub fn rules_ready(&mut self) -> Result<()> {
        if self.shield.receive() {
            self.refresh_styles();
        }
        self.ensure_views()
    }
    pub fn ensure_views(&mut self) -> Result<()> {
        if self.env.is_none() || self.shield.pending {
            return Ok(());
        }
        for i in 0..self.tabs.len() {
            if i == self.active || (self.eager && i >= self.active) {
                self.ensure(i)?
            }
        }
        self.eager = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_sites_persist() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        let mut config = Config::load(&db).unwrap();
        assert_eq!(config.selected(), 3 | COSMETIC);
        config.cosmetic = false;
        assert_eq!(config.selected(), 3);
        config
            .exceptions
            .insert(host("https://EXAMPLE.com.:443/a").unwrap());
        assert!(!config.exceptions.contains("notexample.com"));
        config.mask = 5;
        config.enabled = false;
        config.save(&mut db).unwrap();
        assert_eq!(Config::load(&db).unwrap(), config);
    }
}
