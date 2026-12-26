//! This worker never receives navigation data, only a bit mask or a refresh command.
mod https;
use adblock::{
    Engine,
    lists::{FilterSet, ParseOptions, RuleTypes},
};
use rusqlite::{Connection, params};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const DAY: u64 = 86400;
const LISTS: [(&str, &str, &str); 3] = [
    ("EasyList", "easylist.to", "/easylist/easylist.txt"),
    ("EasyPrivacy", "easylist.to", "/easylist/easyprivacy.txt"),
    (
        "RU, UA, UZ, KZ",
        "easylist-downloads.adblockplus.org",
        "/ruadlist.txt",
    ),
];
const SEED: [&str; 3] = [
    include_str!("../../filters/easylist.txt"),
    include_str!("../../filters/easyprivacy.txt"),
    include_str!("../../filters/ruadlist.txt"),
];
pub struct Rules {
    pub engine: Engine,
    // adblock 0.14 recognizes generichide but not ABP's elemhide exemptions.
    pub elemhide: String,
}
impl std::ops::Deref for Rules {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.engine
    }
}
pub enum Job {
    Select(u8),
    Refresh,
}
pub struct Update {
    pub mask: u8,
    pub engine: Option<Rules>,
    pub status: &'static str,
}
fn version(i: usize, text: &str) -> Option<u64> {
    let mut lines = text.lines();
    if !lines.next()?.starts_with("[Adblock Plus ") {
        return None;
    }
    let mut ver = None;
    let mut title = false;
    for line in lines.take(8) {
        if let Some(value) = line.strip_prefix("! Version: ") {
            ver = value.trim().parse().ok();
        }
        if let Some(value) = line.strip_prefix("! Title: ") {
            title = value.trim() == LISTS[i].0;
        }
    }
    ver.filter(|_| title)
}
fn selected(mask: u8) -> impl Iterator<Item = usize> {
    (0..3).filter(move |i| mask & (1 << i) != 0)
}
pub(super) fn compile(texts: &[String; 3], mask: u8) -> Rules {
    let mut elemhide = String::new();
    let mut set = FilterSet::new(false);
    for (i, text) in texts.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
        let cosmetic = mask & super::COSMETIC != 0 && i != 1;
        if cosmetic {
            for line in text.lines() {
                if let Some(body) = line
                    .strip_prefix("@@||")
                    .and_then(|v| v.strip_suffix("$elemhide"))
                {
                    elemhide.push_str(body);
                    elemhide.push('\n');
                }
            }
        }
        set.add_filter_list(
            text.clone(),
            ParseOptions {
                rule_types: if cosmetic {
                    RuleTypes::All
                } else {
                    RuleTypes::NetworkOnly
                },
                ..Default::default()
            },
        );
    }
    Rules {
        engine: Engine::new_with_filter_set(set),
        elemhide,
    }
}
fn open(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA cache_size=-512;
        CREATE TABLE IF NOT EXISTS sources(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS checks(id INTEGER PRIMARY KEY, attempted INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS hide_exceptions(id INTEGER PRIMARY KEY,patterns TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS compiled(id INTEGER PRIMARY KEY, tag TEXT NOT NULL, data BLOB NOT NULL);")?;
    Ok(db)
}
fn sources(db: Option<&Connection>, mask: u8) -> [String; 3] {
    let mut texts: [String; 3] = Default::default();
    for i in selected(mask) {
        let s: Option<String> = db.and_then(|db| {
            db.query_row(
                "SELECT body FROM sources WHERE id=? AND length(body)<=8388608",
                [i as i64],
                |r| r.get(0),
            )
            .ok()
        });
        texts[i] = s
            .filter(|s| version(i, s).is_some_and(|v| Some(v) >= version(i, SEED[i])))
            .unwrap_or_else(|| SEED[i].into());
    }
    texts
}
fn cache_key(mask: u8) -> String {
    format!(
        "adblock-0.14.0-cosmetic-v2-{mask}-{:?}",
        SEED.map(|s| s
            .lines()
            .take(6)
            .find(|line| line.starts_with("! Version:")))
    )
}
fn store(
    db: &mut Connection,
    texts: &[String; 3],
    mask: u8,
    changed: u8,
    engine: &Rules,
) -> rusqlite::Result<()> {
    let serialized = engine.serialize();
    let tx = db.transaction()?;
    for i in selected(changed) {
        tx.execute(
            "REPLACE INTO sources VALUES(?,?)",
            params![i as i64, &texts[i]],
        )?;
    }
    tx.execute(
        "REPLACE INTO compiled VALUES(1,?,?)",
        params![cache_key(mask), serialized],
    )?;
    tx.execute(
        "REPLACE INTO hide_exceptions VALUES(1,?)",
        [&engine.elemhide],
    )?;
    tx.commit()
}
fn load(mut db: Option<&mut Connection>, mask: u8) -> Rules {
    // Cache and sources are replaced in a single transaction.
    // On cache hits do not fault the multi-megabyte embedded text into memory.
    let key = cache_key(mask);
    if let Some(conn) = db.as_deref_mut() {
        let data: rusqlite::Result<(Vec<u8>,String)> = conn.query_row(
            "SELECT data,patterns FROM compiled JOIN hide_exceptions USING(id) WHERE id=1 AND tag=? AND length(data)<=67108864",
            [key],
            |r| Ok((r.get(0)?,r.get(1)?)),
        );
        if let Ok((bytes, elemhide)) = data {
            let mut engine = Engine::default();
            if engine.deserialize(&bytes).is_ok() {
                return Rules { engine, elemhide };
            }
        }
    }
    let texts = sources(db.as_deref(), mask);
    let engine = compile(&texts, mask);
    if let Some(db) = db {
        let _ = store(db, &texts, mask, 0, &engine);
    }
    engine
}
fn reserve(db: &Connection, i: usize, now: u64) -> rusqlite::Result<bool> {
    Ok(db.execute("INSERT INTO checks VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET attempted=?2 WHERE attempted<=?3",
        params![i as i64,now as i64,now.saturating_sub(DAY) as i64])?==1)
}
fn refresh(db: &mut Connection, mask: u8) -> rusqlite::Result<Update> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut texts = None;
    let mut changed = 0;
    let mut attempted = false;
    let mut failed = false;
    for i in selected(mask) {
        if !reserve(db, i, now)? {
            continue;
        }
        attempted = true;
        let (_, host, path) = LISTS[i];
        let Ok(next) = https::fetch(host, path) else {
            failed = true;
            continue;
        };
        let Some(v) = version(i, &next) else {
            failed = true;
            continue;
        };
        let texts = texts.get_or_insert_with(|| sources(Some(db), mask));
        let prev = version(i, &texts[i]).unwrap_or_default();
        if v < prev
            || next.len() < texts[i].len() * 9 / 10
            || next.lines().count() < texts[i].lines().count() * 9 / 10
        {
            failed = true;
            continue;
        }
        if v > prev {
            texts[i] = next;
            changed |= 1 << i;
        }
    }
    let engine = if let Some(texts) = texts
        && changed != 0
    {
        let engine = compile(&texts, mask);
        store(db, &texts, mask, changed, &engine)?;
        Some(engine)
    } else {
        None
    };
    let status = if failed {
        "Ошибка обновления · сохранены рабочие правила"
    } else if changed != 0 {
        "Списки обновлены"
    } else if !attempted {
        "Проверка уже выполнялась за последние 24 ч"
    } else {
        "Установлены актуальные версии"
    };
    Ok(Update {
        mask,
        engine,
        status,
    })
}
pub fn run(path: PathBuf, rx: Receiver<Job>, measure: bool, send: impl Fn(Update)) {
    let mut mask = 0;
    let mut cache = None;
    loop {
        let job = match rx.recv_timeout(Duration::from_secs(DAY)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => Job::Refresh,
        };
        if let Job::Select(value) = job {
            mask = value;
            if mask == 0 {
                cache = None;
                continue;
            }
            if cache.is_none() {
                cache = open(&path).ok()
            }
            let engine = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load(cache.as_mut(), mask)
            }))
            .ok();
            let status = if engine.is_some() {
                "Правила загружены"
            } else {
                "Не удалось подготовить правила"
            };
            send(Update {
                mask,
                engine,
                status,
            });
        }
        if mask == 0 || measure {
            continue;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cache.as_mut().and_then(|db| refresh(db, mask).ok())
        }))
        .ok()
        .flatten();
        send(result.unwrap_or(Update {
            mask,
            engine: None,
            status: "Ошибка обновления · сохранены рабочие правила",
        }));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use adblock::request::Request;
    #[test]
    fn production_rules_and_cache() {
        let mut db = open(std::path::Path::new(":memory:")).unwrap();
        for (i, s) in SEED.iter().enumerate() {
            assert!(version(i, s).is_some());
        }
        let engine = load(Some(&mut db), 7);
        let matches = |e: &Engine, url: &str, kind: &str| {
            e.check_network_request(
                &Request::new(url, "https://news.example/", kind, "GET").unwrap(),
            )
            .should_block()
        };
        assert!(matches(
            &engine,
            "https://example.com/bottomads.js",
            "script"
        ));
        assert!(!matches(
            &engine,
            "https://example.com/bottomads.js",
            "image"
        ));
        assert!(matches(
            &engine,
            "https://example.com/track.gif?data=a",
            "image"
        ));
        assert!(matches(
            &engine,
            "https://example.com/banner_ads/banner.png",
            "image"
        ));
        assert!(!matches(
            &engine,
            "https://example.com/article.js",
            "script"
        ));
        let cached = load(Some(&mut db), 7);
        assert!(matches(
            &cached,
            "https://example.com/bottomads.js",
            "script"
        ));
        db.execute("UPDATE compiled SET data=X'0000'", []).unwrap();
        assert!(matches(
            &load(Some(&mut db), 7),
            "https://example.com/bottomads.js",
            "script"
        ));
    }
    #[test]
    fn filter_exceptions_and_domains() {
        let engine = compile(
            &[
                "||ads.example^$script,third-party\n@@||ads.example^$script,domain=allowed.org"
                    .into(),
                String::new(),
                String::new(),
            ],
            1,
        );
        let blocked = |source| {
            engine
                .check_network_request(
                    &Request::new("https://ads.example/ad.js", source, "script", "GET").unwrap(),
                )
                .should_block()
        };
        assert!(blocked("https://other.com"));
        assert!(!blocked("https://allowed.org"));
        assert!(!blocked("https://ads.example"));
    }
    #[test]
    #[ignore = "Contacts the three public subscription servers over HTTPS"]
    fn check_https_subscriptions() {
        for (i, (_, host, path)) in LISTS.iter().enumerate() {
            let body = https::fetch(host, path).unwrap();
            assert!(version(i, &body).is_some());
            println!("{host}{path} {} bytes {:?}", body.len(), version(i, &body));
        }
    }
    #[test]
    fn throttle_survives_failed_download() {
        let db = open(std::path::Path::new(":memory:")).unwrap();
        assert!(reserve(&db, 0, 2 * DAY).unwrap());
        assert!(!reserve(&db, 0, 3 * DAY - 1).unwrap());
        assert!(reserve(&db, 1, 3 * DAY - 1).unwrap());
        assert!(reserve(&db, 0, 3 * DAY).unwrap());
        assert!(version(0, SEED[1]).is_none());
        assert!(version(1, "<html>error").is_none());
    }
}
