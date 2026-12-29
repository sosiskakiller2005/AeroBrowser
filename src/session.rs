use crate::{
    groups::{COLORS, Closed, Group, Groups, Page, Saved, Session},
    settings::allowed,
};
use rusqlite::{Connection, Result, Row, Transaction, params};
use std::path::Path;

pub fn migrate(db: &mut Connection, path: Option<&Path>) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 4 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    if version == 4 {
        return Ok(());
    }
    // VACUUM INTO copies a consistent snapshot including committed WAL pages.
    if let Some(path) = path
        && db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table'",
            [],
            |r| r.get::<_, i64>(0),
        )? > 0
    {
        let prefix = if version == 3 {
            "before-zoom"
        } else if version == 2 {
            "before-pins"
        } else {
            "before-0.2"
        };
        let mut copy = path.with_extension(format!("{prefix}.sqlite3"));
        let mut n = 1;
        while copy.exists() {
            copy = path.with_extension(format!("{prefix}-{n}.sqlite3"));
            n += 1;
        }
        db.execute("VACUUM INTO ?1", [copy.to_string_lossy().as_ref()])?;
    }
    let tx = db.transaction()?;
    if version < 2 {
        tx.execute_batch("
 CREATE TABLE IF NOT EXISTS visits(id INTEGER PRIMARY KEY,url TEXT NOT NULL,title TEXT,at INTEGER DEFAULT(unixepoch()));
 CREATE TABLE IF NOT EXISTS bookmarks(url TEXT PRIMARY KEY,title TEXT);
 CREATE TABLE IF NOT EXISTS tabs(pos INTEGER PRIMARY KEY,url TEXT,title TEXT,active INTEGER);
 CREATE TABLE IF NOT EXISTS options(id INTEGER PRIMARY KEY,dark INTEGER,engine INTEGER,sleep INTEGER,discard INTEGER);
 ALTER TABLE tabs ADD COLUMN group_id INTEGER;
 ALTER TABLE tabs ADD COLUMN zoom REAL NOT NULL DEFAULT 1;
 ALTER TABLE tabs ADD COLUMN protected INTEGER NOT NULL DEFAULT 0;
 ALTER TABLE options ADD COLUMN passwords INTEGER NOT NULL DEFAULT 1;
 CREATE TABLE tab_groups(id INTEGER PRIMARY KEY,name TEXT NOT NULL,color INTEGER NOT NULL,collapsed INTEGER NOT NULL,saved_pos INTEGER,selected INTEGER,ordinal INTEGER);
 CREATE TABLE saved_pages(group_id INTEGER,pos INTEGER,url TEXT,title TEXT,zoom REAL,protected INTEGER,PRIMARY KEY(group_id,pos));
 CREATE TABLE recently_closed(seq INTEGER PRIMARY KEY,url TEXT,title TEXT,group_id INTEGER,zoom REAL,protected INTEGER,pos INTEGER,within_group INTEGER);
 ")?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE tabs ADD COLUMN pin_pos INTEGER;
        ALTER TABLE tabs ADD COLUMN pin_group INTEGER;
        ALTER TABLE recently_closed ADD COLUMN pin_pos INTEGER;
        ALTER TABLE recently_closed ADD COLUMN pin_group INTEGER;
        CREATE INDEX IF NOT EXISTS visits_by_url ON visits(url);
        ",
        )?;
    }
    crate::zoom::migrate(&tx, version >= 2)?;
    tx.execute_batch("PRAGMA user_version=4;")?;
    tx.commit()
}
fn page(r: &Row<'_>) -> Result<Page> {
    let url: String = r.get(0)?;
    let zoom: f64 = r.get(3)?;
    Ok(Page {
        entry: (url, r.get(1)?),
        group: r.get(2)?,
        zoom: if zoom.is_finite() {
            zoom.clamp(0.25, 5.0)
        } else {
            1.
        },
        protected: r.get(4)?,
        pin: match r.get::<_, Option<i64>>(5)? {
            Some(slot) => Some(crate::groups::Pin {
                slot: slot.max(0) as usize,
                group: r.get(6)?,
            }),
            None => None,
        },
    })
}
fn valid(p: &Page) -> bool {
    p.entry.0.is_empty() || allowed(&p.entry.0)
}
pub fn load(db: &Connection) -> Result<Session> {
    let mut groups = Groups::default();
    let mut q = db.prepare(
        "SELECT id,name,color,collapsed,saved_pos,selected FROM tab_groups ORDER BY ordinal",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let group = Group {
            id: r.get(0)?,
            name: r.get(1)?,
            color: (r.get::<_, i64>(2)? as usize) % COLORS.len(),
            collapsed: r.get(3)?,
        };
        if let Some(pos) = r.get::<_, Option<i64>>(4)? {
            let mut p=db.prepare_cached("SELECT url,title,group_id,zoom,protected,NULL,NULL FROM saved_pages WHERE group_id=? ORDER BY pos")?;
            let pages = p
                .query_map([group.id], page)?
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .filter(valid)
                .collect::<Vec<_>>();
            if !pages.is_empty() {
                groups.saved.push(Saved {
                    group,
                    pages: pages.into(),
                    pos: pos as usize,
                    selected: r.get::<_, i64>(5)? as usize,
                })
            }
        } else {
            groups.open.push(group)
        }
    }
    let mut q=db.prepare("SELECT url,title,group_id,zoom,protected,pin_pos,pin_group,pos,within_group FROM recently_closed ORDER BY seq")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let page = page(r)?;
        if valid(&page) {
            groups.closed.push(Closed {
                page,
                pos: r.get::<_, i64>(7)? as usize,
                within: r.get::<_, i64>(8)? as usize,
            })
        }
    }
    let mut tabs = Vec::new();
    let mut active = 0;
    let mut q = db.prepare(
        "SELECT url,title,group_id,zoom,protected,pin_pos,pin_group,active FROM tabs ORDER BY pos",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let mut p = page(r)?;
        if !valid(&p) {
            continue;
        }
        if p.group.is_some_and(|id| groups.get(id).is_none()) {
            p.group = None
        }
        if r.get::<_, bool>(7)? {
            active = tabs.len()
        }
        tabs.push(p)
    }
    Ok(Session {
        tabs,
        active,
        groups,
    })
}
pub fn persist(tx: &Transaction<'_>, s: &Session) -> Result<()> {
    tx.execute_batch("DELETE FROM tabs; DELETE FROM recently_closed; DELETE FROM saved_pages; DELETE FROM tab_groups;")?;
    let mut t = tx.prepare_cached(
        "INSERT INTO tabs(pos,url,title,active,group_id,zoom,protected,pin_pos,pin_group) VALUES(?,?,?,?,?,?,?,?,?)",
    )?;
    for (i, p) in s.tabs.iter().enumerate() {
        t.execute(params![
            i as i64,
            p.entry.0,
            p.entry.1,
            i == s.active,
            p.group,
            p.zoom,
            p.protected,
            p.pin.map(|pin| pin.slot as i64),
            p.pin.and_then(|pin| pin.group)
        ])?;
    }
    let mut g = tx.prepare_cached("INSERT INTO tab_groups VALUES(?,?,?,?,?,?,?)")?;
    for (i, a) in s.groups.open.iter().enumerate() {
        g.execute(params![
            a.id,
            a.name,
            a.color as i64,
            a.collapsed,
            None::<i64>,
            0,
            i as i64
        ])?;
    }
    let mut saved = tx.prepare_cached("INSERT INTO saved_pages VALUES(?,?,?,?,?,?)")?;
    for (i, a) in s.groups.saved.iter().enumerate() {
        let gr = &a.group;
        g.execute(params![
            gr.id,
            gr.name,
            gr.color as i64,
            gr.collapsed,
            a.pos as i64,
            a.selected as i64,
            i as i64
        ])?;
        for (j, p) in a.pages.iter().enumerate() {
            saved.execute(params![
                gr.id,
                j as i64,
                p.entry.0,
                p.entry.1,
                p.zoom,
                p.protected
            ])?;
        }
    }
    let mut recent = tx.prepare_cached("INSERT INTO recently_closed(seq,url,title,group_id,zoom,protected,pos,within_group,pin_pos,pin_group) VALUES(?,?,?,?,?,?,?,?,?,?)")?;
    for (i, c) in s.groups.closed.iter().enumerate() {
        let p = &c.page;
        recent.execute(params![
            i as i64,
            p.entry.0,
            p.entry.1,
            p.group,
            p.zoom,
            p.protected,
            c.pos as i64,
            c.within as i64,
            p.pin.map(|pin| pin.slot as i64),
            p.pin.and_then(|pin| pin.group)
        ])?;
    }
    Ok(())
}
