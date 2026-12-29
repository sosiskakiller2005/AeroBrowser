use super::*;
use crate::{favicon, storage::Entry};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
const READY: u32 = WM_APP + 22;
const TIMER: usize = 4;
const MAX: usize = 7;
const ROW: i32 = 50;
pub fn notify(window: usize) {
    if window != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(window as _)), READY, WPARAM(0), LPARAM(0));
        }
    }
}
pub struct Query {
    text: String,
    open: Vec<(u64, Entry)>,
    epoch: Arc<AtomicU64>,
    id: u64,
}
pub struct Reply {
    id: u64,
    hits: Vec<Hit>,
}
struct Hit {
    url: String,
    title: String,
    kind: &'static str,
    tab: Option<u64>,
    score: i64,
    recent: i64,
    pixels: Option<Vec<u8>>,
}
fn quality(s: &str, needle: &str) -> i64 {
    let lower = s.to_lowercase();
    let plain = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    if lower == needle || plain == needle {
        100
    } else if plain.starts_with(needle) || lower.starts_with(needle) {
        65
    } else if lower.contains(needle) {
        30
    } else {
        0
    }
}
impl Query {
    fn valid(&self) -> bool {
        self.epoch.load(Ordering::Relaxed) == self.id
    }
    fn rank(&self, db: &rusqlite::Connection) -> rusqlite::Result<Vec<Hit>> {
        let mut hits = Vec::with_capacity(MAX + 1);
        let latest: i64 =
            db.query_row("SELECT coalesce(max(id),0) FROM visits", [], |r| r.get(0))?;
        let mut add = |url: &str, title: &str, bookmark: bool, n: i64, recent: i64| {
            let relevance = quality(url, &self.text).max(quality(title, &self.text));
            if relevance == 0 || url.is_empty() {
                return;
            }
            let tab = self.open.iter().find(|(_, e)| e.0 == url).map(|x| x.0);
            let kind = if tab.is_some() {
                "Вкладка"
            } else if bookmark {
                "Закладка"
            } else {
                "История"
            };
            let visits = if n > 0 {
                (n.ilog2() as i64 * 4).min(24) + 16 / (1 + latest.saturating_sub(recent) / 10)
            } else {
                0
            };
            let score = relevance
                + visits
                + if tab.is_some() {
                    35
                } else if bookmark {
                    24
                } else {
                    0
                };
            if let Some(i) = hits.iter().position(|h: &Hit| h.url == url) {
                if hits[i].score >= score {
                    return;
                }
                hits.remove(i);
            }
            if hits.len() == MAX
                && hits
                    .last()
                    .is_some_and(|h| (h.score, h.recent) >= (score, recent))
            {
                return;
            }
            let at = hits.partition_point(|h| (h.score, h.recent) >= (score, recent));
            hits.insert(
                at,
                Hit {
                    url: url.into(),
                    title: title.into(),
                    kind,
                    tab,
                    score,
                    recent,
                    pixels: None,
                },
            );
            hits.truncate(MAX);
        };
        for (_, e) in &self.open {
            add(&e.0, &e.1, false, 0, 0)
        }
        // MAX(id) selects the title of the most recent visit to a URL in SQLite.
        let mut stmt = db.prepare_cached("SELECT url,coalesce(title,'') FROM bookmarks")?;
        let mut rows = stmt.query([])?;
        while self.valid()
            && let Some(r) = rows.next()?
        {
            add(r.get_ref(0)?.as_str()?, r.get_ref(1)?.as_str()?, true, 0, 0)
        }
        let mut stmt=db.prepare_cached("SELECT v.url,coalesce(v.title,''),count(*),max(v.id),b.url IS NOT NULL FROM visits v LEFT JOIN bookmarks b ON b.url=v.url GROUP BY v.url")?;
        let mut rows = stmt.query([])?;
        while self.valid()
            && let Some(r) = rows.next()?
        {
            add(
                r.get_ref(0)?.as_str()?,
                r.get_ref(1)?.as_str()?,
                r.get(4)?,
                r.get(2)?,
                r.get(3)?,
            );
        }
        Ok(hits)
    }
    pub fn search(self, db: &rusqlite::Connection, worker: &favicon::Worker) -> Option<Reply> {
        if !self.valid() {
            return None;
        }
        let mut hits = self.rank(db).unwrap_or_default();
        for h in &mut hits {
            h.pixels = worker.lookup(&h.url)
        }
        self.valid().then_some(Reply { id: self.id, hits })
    }
}
#[derive(Default)]
pub struct Suggestions {
    epoch: Arc<AtomicU64>,
    popup: Option<HWND>,
    rows: Vec<(Hit, Option<favicon::Icon>)>,
    selected: Option<usize>,
    pending: bool,
}
impl App {
    pub fn dismiss(&mut self) {
        let s = &mut self.suggest;
        if s.pending {
            unsafe {
                let _ = KillTimer(Some(self.ui.h), TIMER);
            }
            s.pending = false;
        }
        s.epoch.fetch_add(1, Ordering::Relaxed);
        if let Some(h) = s.popup.take() {
            self.ui.motion.forget(h);
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
        s.rows.clear();
        s.selected = None;
    }
    pub fn input_changed(&mut self, typing: bool) {
        self.hide_zoom();
        self.dismiss();
        unsafe {
            if typing && GetFocus() == self.ui.edit && !self.ui.input().trim().is_empty() {
                self.suggest.pending = SetTimer(Some(self.ui.h), TIMER, 160, None) != 0;
            }
        }
    }
    fn show_results(&mut self, reply: Reply) -> Result<()> {
        unsafe {
            if reply.id != self.suggest.epoch.load(Ordering::Relaxed)
                || GetFocus() != self.ui.edit
                || reply.hits.is_empty()
            {
                return Ok(());
            }
            let mut r = RECT::default();
            GetWindowRect(self.ui.edit, &mut r)?;
            let mut area = RECT::default();
            GetClientRect(self.ui.h, &mut area)?;
            let limit = ((self.ui.dip(area.bottom) - 100) / ROW).max(1) as usize;
            let h = panel(self.ui.h, w!("Подсказки"), true)?;
            let s = &mut self.suggest;
            s.rows = reply
                .hits
                .into_iter()
                .take(limit)
                .map(|mut hit| {
                    let icon = hit
                        .pixels
                        .take()
                        .and_then(|b| favicon::Icon::from_pixels(&b));
                    (hit, icon)
                })
                .collect();
            s.popup = Some(h);
            self.ui.motion.appear(self.ui.h, h);
            let pad = self.ui.px(12);
            SetWindowPos(
                h,
                Some(HWND_TOP),
                r.left - pad,
                r.bottom + pad,
                r.right - r.left + 2 * pad,
                self.ui.px(ROW * s.rows.len() as i32) + 2,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )?;
            self.draw_results();
            Ok(())
        }
    }
    fn draw_results(&self) {
        let s = &self.suggest;
        let Some(h) = s.popup else { return };
        draw_panel(h, |c, p, w, _| {
            for (i, (hit, icon)) in s.rows.iter().enumerate() {
                let y = i as i32 * ROW;
                if s.selected == Some(i) {
                    c.fill(rect(3, y + 1, w - 6, ROW - 2), p.tint, 7)
                }
                let img = hit
                    .tab
                    .and_then(|id| self.tabs.iter().find(|t| t.id == id && t.url == hit.url))
                    .and_then(|t| t.site.image.as_ref())
                    .or(icon.as_ref());
                let origin = c.scaled(rect(12, y + 17, 16, 16));
                let size = (16 * c.dpi + 48) / 96;
                if !img.is_some_and(|icon| unsafe {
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
                    c.text(rect(8, y, 24, ROW), "\u{e774}", p.sub, 16, 400, false)
                }
                let title = if hit.title.is_empty() {
                    &hit.url
                } else {
                    &hit.title
                };
                c.text(rect(40, y + 3, w - 135, 23), title, p.text, 13, 600, true);
                c.text(rect(40, y + 24, w - 50, 21), &hit.url, p.sub, 12, 400, true);
                c.text(
                    rect(w - 92, y + 3, 88, 23),
                    hit.kind,
                    p.accent,
                    12,
                    600,
                    false,
                );
            }
        })
    }
    #[cfg(test)]
    pub(crate) fn has_results(&self) -> bool {
        !self.suggest.rows.is_empty()
    }
    fn choose(&mut self, index: usize) -> Result<()> {
        let Some((hit, _)) = self.suggest.rows.get(index) else {
            return Ok(());
        };
        let url = hit.url.clone();
        let tab = self
            .tabs
            .iter()
            .position(|t| Some(t.id) == hit.tab && t.url == url)
            .or_else(|| self.tabs.iter().position(|t| t.url == url));
        self.dismiss();
        if let Some(i) = tab {
            self.select(i)
        } else {
            self.navigate(url)
        }
    }
    pub fn suggestion_key(&mut self, key: u32) -> Result<bool> {
        let s = &mut self.suggest;
        let n = s.rows.len();
        match key {
            38 | 40 if n > 0 => {
                s.selected = Some(if key == 40 {
                    s.selected.map_or(0, |i| (i + 1) % n)
                } else {
                    s.selected.map_or(n - 1, |i| (i + n - 1) % n)
                });
                self.draw_results();
            }
            13 if let Some(i) = s.selected => self.choose(i)?,
            13 | 27 => {
                self.dismiss();
                return Ok(false);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn suggestion_message(&mut self, msg: &MSG) -> Result<bool> {
        if msg.hwnd == self.ui.h && msg.message == WM_TIMER && msg.wParam.0 == TIMER {
            unsafe {
                let _ = KillTimer(Some(self.ui.h), TIMER);
            }
            if std::mem::take(&mut self.suggest.pending) && unsafe { GetFocus() } == self.ui.edit {
                let text = self.ui.input().trim().to_lowercase();
                let epoch = self.suggest.epoch.clone();
                if !text.is_empty() {
                    self.store.search(Query {
                        text,
                        open: self.tabs.iter().map(|t| (t.id, t.entry())).collect(),
                        id: epoch.load(Ordering::Relaxed),
                        epoch,
                    })
                }
            }
        } else if msg.hwnd == self.ui.h && msg.message == READY {
            while let Ok(reply) = self.store.replies.try_recv() {
                self.show_results(reply)?
            }
        } else if self.suggest.popup == Some(msg.hwnd) {
            match msg.message {
                REDRAW => self.draw_results(),
                WM_LBUTTONDOWN => {
                    let y = (msg.lParam.0 >> 16) as i16 as i32;
                    self.choose((self.ui.dip(y) / ROW) as usize)?;
                }
                _ => return Ok(false),
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_priority_deduplication_frequency_recency_and_limit() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::session::migrate(&mut db, None).unwrap();
        db.execute_batch("INSERT INTO bookmarks VALUES ('https://open.test/','Пример'),('https://book.test/','Пример');
  INSERT INTO visits(url,title) VALUES('https://open.test/','Пример'),('https://old.test/','Пример'),('https://often.test/','Пример'),('https://often.test/','Пример'),('https://new.test/','Пример');").unwrap();
        let mut q = Query {
            text: "пример".into(),
            open: vec![(7, ("https://open.test/".into(), "ПРИМЕР".into()))],
            epoch: Default::default(),
            id: 0,
        };
        let hits = q.rank(&db).unwrap();
        assert_eq!(hits.len(), 5);
        assert_eq!(hits[0].tab, Some(7));
        assert_eq!(hits[1].kind, "Закладка");
        assert_eq!(hits[2].url, "https://often.test/");
        assert_eq!(hits[3].url, "https://new.test/");
        q.text = "missing".into();
        assert!(q.rank(&db).unwrap().is_empty());
        q.text = "test".into();
        for i in 0..50 {
            db.execute(
                "INSERT INTO visits(url,title) VALUES(?, '')",
                [format!("https://test/{i}")],
            )
            .unwrap();
        }
        assert_eq!(q.rank(&db).unwrap().len(), MAX);
        q.epoch.fetch_add(1, Ordering::Relaxed);
        assert!(!q.valid());
    }
}
