use crate::settings::{ENGINES, Settings};
use crate::{
    favicon,
    ui::suggest::{Query, Reply},
};
use crate::{groups::Session, session};
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::{
    path::Path,
    sync::mpsc::{Sender, channel},
    thread,
};

pub type Entry = (String, String);
/// Some legacy sites put credential fields in a GET request. Drop the whole
/// query, fragment and title in this case, including encoded parameter names.
pub fn for_disk(mut e: Entry) -> Entry {
    if (e.0.contains('?') || e.0.contains('#'))
        && let Ok(mut url) = url::Url::parse(&e.0)
    {
        let secret = |k: &str| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "password"
                    | "passwd"
                    | "pwd"
                    | "pass"
                    | "current-password"
                    | "new-password"
                    | "access_token"
                    | "id_token"
                    | "refresh_token"
            )
        };
        if url.query_pairs().any(|(k, _)| secret(&k))
            || url
                .fragment()
                .is_some_and(|f| url::form_urlencoded::parse(f.as_bytes()).any(|(k, _)| secret(&k)))
        {
            url.set_fragment(None);
            url.set_query(None);
            e = (url.into(), String::new());
        }
    }
    e
}
#[derive(Default)]
pub struct Data {
    pub zoom: crate::zoom::Zoom,
    pub protection: crate::shield::Config,
    pub settings: Settings,
    pub bookmarks: Vec<Entry>,
    pub history: Vec<Entry>,
    pub session: Session,
}
enum Work {
    Search(Query),
    Database(Write),
    Icon(favicon::Request),
}
enum Write {
    Zoom(String, Option<f64>),
    Protection(crate::shield::Config),
    Visit(Entry),
    Mark(Entry, bool),
    Options(Settings),
    Session(Session),
    Clear,
}
fn read(db: &Connection) -> Result<Data> {
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS memory_policy(id INTEGER PRIMARY KEY, adaptive INTEGER NOT NULL, low INTEGER NOT NULL);")?;
    let list = |sql: &str| -> Result<Vec<Entry>> {
        let mut q = db.prepare(sql)?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    };
    let mut settings = db
        .query_row(
            "SELECT dark,engine,sleep,discard,passwords FROM options WHERE id=1",
            [],
            |r| {
                Ok(Settings {
                    dark: r.get(0)?,
                    passwords: r.get(4)?,
                    search: r.get::<_, i64>(1)? as usize,
                    sleep: r.get::<_, i64>(2)? as u64,
                    discard: r.get::<_, i64>(3)? as u64,
                    ..Settings::default()
                })
            },
        )
        .optional()?
        .unwrap_or_default();
    if settings.search >= ENGINES.len()
        || settings.sleep == 0
        || settings.discard <= settings.sleep
        || settings.discard > 604800
    {
        settings = Settings::default()
    }
    if let Some((adaptive, low)) = db
        .query_row(
            "SELECT adaptive,low FROM memory_policy WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    {
        settings.adaptive = adaptive;
        settings.low = low;
    }
    Ok(Data {
        zoom: crate::zoom::Zoom::load(db)?,
        protection: crate::shield::Config::load(db)?,
        settings,
        bookmarks: list("SELECT url,title FROM bookmarks ORDER BY rowid DESC")?,
        history: list("SELECT url,title FROM visits ORDER BY id DESC LIMIT 1000")?,
        session: session::load(db)?,
    })
}
fn write(db: &mut Connection, cmd: Write) -> Result<()> {
    match cmd {
        Write::Zoom(key, value) => {
            if let Some(z) = value {
                db.execute("INSERT INTO site_zoom(site,factor) VALUES(?,?) ON CONFLICT(site) DO UPDATE SET factor=excluded.factor",params![key,z])?;
            } else {
                db.execute("DELETE FROM site_zoom WHERE site=?", [key])?;
            }
        }
        Write::Protection(cfg) => cfg.save(db)?,
        Write::Visit((u, t)) => {
            db.execute("INSERT INTO visits(url,title) VALUES(?,?)", params![u, t])?;
        }
        Write::Mark((u, t), add) => {
            if add {
                db.execute(
                    "INSERT OR REPLACE INTO bookmarks VALUES(?,?)",
                    params![u, t],
                )?;
            } else {
                db.execute("DELETE FROM bookmarks WHERE url=?", [u])?;
            }
        }
        Write::Options(s) => {
            let tx = db.transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO memory_policy(id,adaptive,low) VALUES(1,?,?)",
                params![s.adaptive, s.low],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO options(id,dark,engine,sleep,discard,passwords) VALUES(1,?,?,?,?,?)",
                params![s.dark, s.search as i64, s.sleep as i64, s.discard as i64,s.passwords],
            )?;
            tx.commit()?;
        }
        Write::Session(s) => {
            let tx = db.transaction()?;
            session::persist(&tx, &s)?;
            tx.commit()?;
        }
        Write::Clear => {
            db.execute("DELETE FROM visits", [])?;
        }
    }
    Ok(())
}
pub struct Store {
    pub data: Data,
    pub replies: std::sync::mpsc::Receiver<Reply>,
    pub icons: std::sync::mpsc::Receiver<favicon::Reply>,
    tx: Option<Sender<Work>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Store {
    pub fn open(
        path: &Path,
        window: usize,
        report: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let mut db = Connection::open(path)?;
        session::migrate(&mut db, Some(path))?;
        let data = read(&db)?;
        let (tx, rx) = channel();
        let (results, replies) = channel();
        let (sender, icons) = channel();
        let cache = path.with_file_name("favicons.sqlite3");
        let worker = thread::spawn(move || {
            let mut worker = favicon::Worker::new(&cache, window, sender);
            for job in rx {
                let op = match job {
                    Work::Search(query) => {
                        if let Some(reply) = query.search(&db, &worker) {
                            let _ = results.send(reply);
                            crate::ui::suggest::notify(window);
                        }
                        continue;
                    }
                    Work::Icon(req) => {
                        worker.process(req);
                        continue;
                    }
                    Work::Database(op) => op,
                };
                if matches!(op, Write::Clear) {
                    worker.clear()
                }
                if let Err(err) = write(&mut db, op) {
                    report(err.to_string())
                }
            }
        });
        Ok(Self {
            data,
            icons,
            replies,
            tx: Some(tx),
            worker: Some(worker),
        })
    }
    fn send(&self, m: Write) {
        self.enqueue(Work::Database(m))
    }
    pub fn search(&self, query: Query) {
        self.enqueue(Work::Search(query))
    }
    pub fn icon(&self, m: favicon::Request) {
        self.enqueue(Work::Icon(m))
    }
    fn enqueue(&self, m: Work) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(m);
        }
    }
    pub fn save(&self, s: Session) {
        self.send(Write::Session(s))
    }
    pub fn protection(&self, config: crate::shield::Config) {
        self.send(Write::Protection(config))
    }
    pub fn set_zoom(&mut self, key: String, factor: Option<f64>) {
        self.data.zoom.set(&key, factor);
        self.send(Write::Zoom(key, factor))
    }
    pub fn options(&self) {
        self.send(Write::Options(self.data.settings))
    }
    pub fn visit(&mut self, e: Entry) {
        let e = for_disk(e);
        self.data.history.insert(0, e.clone());
        self.data.history.truncate(1000);
        self.send(Write::Visit(e))
    }
    pub fn clear(&mut self) {
        self.data.history.clear();
        self.send(Write::Clear)
    }
    pub fn marked(&self, u: &str) -> bool {
        if self.data.bookmarks.is_empty() {
            return false;
        }
        let key = for_disk((u.to_owned(), String::new())).0;
        self.data.bookmarks.iter().any(|e| e.0 == key)
    }
    pub fn toggle(&mut self, e: Entry) {
        let e = for_disk(e);
        let add = !self.marked(&e.0);
        if add {
            self.data.bookmarks.insert(0, e.clone())
        } else {
            self.data.bookmarks.retain(|b| b.0 != e.0)
        }
        self.send(Write::Mark(e, add))
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redact_credential_parameters() {
        for key in ["password", "PaSsWoRd", "p%61ssword", "access_token"] {
            let e = for_disk((
                format!("https://example.test/x?{key}=abc#section"),
                "echo".into(),
            ));
            assert_eq!(e, ("https://example.test/x".into(), String::new()));
        }
        assert!(
            Settings::default()
                .resolve("https://name:secret@example.test")
                .is_none()
        );
    }
    #[test]
    fn roundtrip() {
        let mut db = Connection::open_in_memory().unwrap();
        session::migrate(&mut db, None).unwrap();
        read(&db).unwrap();
        let e = ("https://example.org/".to_string(), "Example".to_string());
        write(&mut db, Write::Visit(e.clone())).unwrap();
        write(&mut db, Write::Mark(e.clone(), true)).unwrap();
        write(
            &mut db,
            Write::Session(Session {
                tabs: vec![
                    crate::groups::Page::new(Entry::default()),
                    crate::groups::Page::new(e.clone()),
                ],
                active: 1,
                ..Default::default()
            }),
        )
        .unwrap();
        let d = read(&db).unwrap();
        assert_eq!(d.session.tabs[1].entry, e);
        assert_eq!(d.session.active, 1);
        assert_eq!(d.history, d.bookmarks);
        write(&mut db, Write::Mark(e, false)).unwrap();
        write(&mut db, Write::Clear).unwrap();
        let d = read(&db).unwrap();
        assert!(d.history.is_empty() && d.bookmarks.is_empty());
    }
}
