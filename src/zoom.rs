//! The empty key holds the global default. Never persist full URLs here.
use crate::{App, Tab};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;
use windows::core::Result;

pub const DEFAULT: f64 = 0.9;
pub fn site(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| u.origin().ascii_serialization())
}
pub fn different(a: f64, b: f64) -> bool {
    (a - b).abs() > 1e-6
}

pub fn migrate(db: &Connection, legacy: bool) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS site_zoom(site TEXT PRIMARY KEY NOT NULL,factor REAL NOT NULL);")?;
    if legacy {
        // Old versions stored one factor per tab. First known value wins, active first.
        let mut insert = db.prepare("INSERT OR IGNORE INTO site_zoom(site,factor) VALUES(?,?)")?;
        for sql in [
            "SELECT url,zoom FROM tabs ORDER BY active DESC,pos",
            "SELECT url,zoom FROM saved_pages ORDER BY group_id,pos",
            "SELECT url,zoom FROM recently_closed ORDER BY seq DESC",
        ] {
            let mut stmt = db.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if let (Ok(url), Ok(z)) = (row.get::<_, String>(0), row.get::<_, f64>(1))
                    && (0.25..=4.0).contains(&z)
                    && let Some(key) = site(&url)
                {
                    insert.execute(params![key, z])?;
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Zoom(BTreeMap<String, f64>);
impl Zoom {
    pub fn load(db: &Connection) -> rusqlite::Result<Self> {
        let mut stmt=db.prepare("SELECT site,factor FROM site_zoom WHERE (site='' AND factor BETWEEN 0.5 AND 2.0) OR (site<>'' AND factor BETWEEN 0.25 AND 5.0)")?;
        Ok(Self(
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?,
        ))
    }
    pub fn default_factor(&self) -> f64 {
        self.0.get("").copied().unwrap_or(DEFAULT)
    }
    pub fn factor(&self, url: &str) -> f64 {
        site(url)
            .and_then(|key| self.0.get(&key).copied())
            .unwrap_or_else(|| self.default_factor())
    }
    pub fn set(&mut self, key: &str, z: Option<f64>) {
        if let Some(z) = z {
            self.0.insert(key.to_owned(), z);
        } else {
            self.0.remove(key);
        }
    }
}
impl Tab {
    pub fn apply_zoom(&mut self, z: f64) -> Result<()> {
        self.zoom = z;
        if self.preview {
            return Ok(());
        }
        if let Some(v) = &self.view {
            unsafe {
                let mut actual = 0.;
                v.ctrl.ZoomFactor(&mut actual)?;
                if different(actual, z) {
                    v.ctrl.SetZoomFactor(z)?;
                    v.ctrl.ZoomFactor(&mut actual)?;
                }
                self.zoom = actual;
            }
        }
        Ok(())
    }
}
impl App {
    pub fn sync_zoom(&mut self, id: u64) -> Result<()> {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.apply_zoom(self.store.data.zoom.factor(&t.url))?;
        }
        Ok(())
    }
    fn propagate_zoom(&mut self, key: &str) -> Result<()> {
        let zoom = &self.store.data.zoom;
        for t in &mut self.tabs {
            if key.is_empty() || site(&t.url).as_deref() == Some(key) {
                let z = zoom.factor(&t.url);
                if different(t.zoom, z) {
                    t.apply_zoom(z)?
                }
            }
        }
        self.save_later();
        Ok(())
    }
    pub fn default_zoom(&mut self, percent: u16) -> Result<()> {
        if !(50..=200).contains(&percent) {
            return Ok(());
        }
        self.store
            .set_zoom(String::new(), Some(f64::from(percent) / 100.));
        self.propagate_zoom("")?;
        self.show_zoom()
    }
    pub fn change_zoom(&mut self, delta: i32) -> Result<()> {
        if self.preview.is_some() {
            return self.preview_zoom(delta);
        }
        let t = &self.tabs[self.active];
        let Some(key) = site(&t.url) else {
            return Ok(());
        };
        let next = if delta == 0 {
            None
        } else {
            Some(((t.zoom * 100.).round() + 10. * f64::from(delta)).clamp(25., 400.) / 100.)
        };
        self.store.set_zoom(key.clone(), next);
        self.propagate_zoom(&key)?;
        self.show_zoom()
    }
    pub fn engine_zoom(
        &mut self,
        id: u64,
        ctrl: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    ) -> Result<()> {
        let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.id == id && t.view.as_ref().is_some_and(|v| v.ctrl == ctrl))
        else {
            return Ok(());
        };
        let mut actual = 0.;
        unsafe {
            ctrl.ZoomFactor(&mut actual)?;
        }
        let t = &self.tabs[i];
        if t.preview {
            if different(actual, 1.) {
                unsafe {
                    ctrl.SetZoomFactor(1.)?;
                }
            }
            return Ok(());
        }
        if !different(t.zoom, actual) {
            return Ok(());
        }
        // Navigation can reset a native user zoom. Never turn that reset into a site preference.
        if t.loading || i != self.active {
            return self.sync_zoom(id);
        }
        let Some(key) = site(&t.url) else {
            return Ok(());
        };
        if !(0.25..=5.).contains(&actual) {
            return self.sync_zoom(id);
        }
        self.store.set_zoom(key.clone(), Some(actual));
        self.propagate_zoom(&key)?;
        self.show_zoom()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_values_and_defaults_are_distinct() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::session::migrate(&mut db, None).unwrap();
        db.execute_batch("DROP TABLE site_zoom; PRAGMA user_version=3;
 INSERT INTO tabs(pos,url,title,active,zoom) VALUES(0,'https://a.test/p','','0',1.1),(1,'https://a.test/other','',1,1.35),(2,'https://b.test/','',0,1.0);").unwrap();
        crate::session::migrate(&mut db, None).unwrap();
        let mut z = Zoom::load(&db).unwrap();
        assert_eq!(z.factor("https://a.test/path?q=1"), 1.35);
        assert_eq!(z.factor("https://b.test/"), 1.);
        assert_eq!(z.factor("https://c.test/"), 0.9);
        z.set("", Some(1.25));
        assert_eq!(z.factor("https://c.test/"), 1.25);
        assert_eq!(z.factor("https://b.test/"), 1.);
        z.set("https://b.test", None);
        assert_eq!(z.factor("https://b.test/"), 1.25);
        assert_eq!(site("about:blank"), None);
        assert_eq!(
            site("https://EXAMPLE.test:443/foo?bar=1").as_deref(),
            Some("https://example.test")
        );
    }
}
