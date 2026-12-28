use crate::{
    groups::{Groups, Session, Target},
    session::{load, migrate, persist},
    tabs::Tab,
};
use rusqlite::Connection;

fn tabs() -> Vec<Tab> {
    (1..=5)
        .map(|id| {
            Tab::new(
                id,
                (format!("https://example.test/{id}"), format!("Пример {id}")),
            )
        })
        .collect()
}
fn ids(t: &[Tab]) -> Vec<u64> {
    t.iter().map(|t| t.id).collect()
}

#[test]
fn two_groups_drag_archive_restart_and_reopen() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None).unwrap();
    let mut live = tabs();
    let mut g = Groups::default();
    let a = g.create("Первая".into(), 2);
    g.move_tab(&mut live, 1, Target::Group(a));
    g.move_tab(&mut live, 2, Target::Group(a));
    let b = g.create("Вторая".into(), 3);
    g.move_tab(&mut live, 3, Target::Group(b));
    g.move_tab(&mut live, 4, Target::Group(b));
    g.move_tab(&mut live, 2, Target::At(4, false));
    assert_eq!(ids(&live), [1, 3, 2, 4, 5]);
    g.move_tab(&mut live, 4, Target::At(3, false));
    assert_eq!(ids(&live), [1, 4, 3, 2, 5]);
    g.open[1].name = "Задачи".into();
    g.open[1].collapsed = true;
    live[2].zoom = 1.6;
    live[2].protected = true;
    live[1].zoom = 0.8;
    g.remember(&live, 2);
    live.remove(2);
    g.archive(&mut live, a, 0).unwrap();
    let before = Session::capture(&live, 1, &g);
    let tx = db.transaction().unwrap();
    persist(&tx, &before).unwrap();
    tx.commit().unwrap();
    let state = load(&db).unwrap();
    assert_eq!(state, before);
    let mut g = state.groups;
    let mut live: Vec<_> = state
        .tabs
        .into_iter()
        .enumerate()
        .map(|(i, p)| Tab::restore(i as u64, p))
        .collect();
    assert_eq!(live[state.active].title, "Пример 2");
    assert_eq!(g.reopen(&mut live, 6), Some(1));
    assert_eq!(live[1].title, "Пример 3");
    assert_eq!(live[1].zoom, 1.6);
    assert!(live[1].protected);
    assert_eq!(live[1].group, Some(b));
    let mut next = 7;
    assert_eq!(g.restore(&mut live, a, &mut next), Some(0));
    assert_eq!(live[0].group, Some(a));
    assert_eq!(live[1].zoom, 0.8);
    assert!(g.get(b).unwrap().collapsed);
    assert!(g.saved.is_empty() && g.closed.is_empty());
    assert!(live.iter().all(|t| t.view.is_none() && !t.creating));
    g.ungroup(&mut live, b);
    assert!(live[1..].iter().all(|t| t.group.is_none()));
    assert_eq!(live.len(), 5);
}
#[test]
fn missing_group_does_not_get_reassigned_or_split_existing_group() {
    let mut live = tabs();
    let mut g = Groups::default();
    let a = g.create("A".into(), 0);
    g.move_tab(&mut live, 2, Target::Group(a));
    g.remember(&live, 1);
    live.remove(1);
    g.prune(&live);
    let b = g.create("B".into(), 1);
    assert_ne!(a, b);
    for id in [1, 3, 4] {
        g.move_tab(&mut live, id, Target::Group(b))
    }
    assert_eq!(g.reopen(&mut live, 9), Some(3));
    assert_eq!(live[3].group, None);
    assert!(live[..3].iter().all(|t| t.group == Some(b)));
}
#[test]
fn restore_collapsed_saved_group_preserves_order_and_selected_page() {
    let mut live = tabs();
    let mut g = Groups::default();
    let a = g.create("A".into(), 4);
    for i in [1, 2, 3] {
        g.move_tab(&mut live, i, Target::Group(a))
    }
    g.open[0].collapsed = true;
    g.archive(&mut live, a, 2).unwrap();
    assert_eq!(ids(&live), [4, 5]);
    let mut next = 6;
    assert_eq!(g.restore(&mut live, a, &mut next), Some(2));
    assert!(g.open[0].collapsed);
    assert_eq!(live[2].title, "Пример 3");
    assert_eq!(live[1].title, "Пример 2")
}
#[test]
fn migrate_legacy_database_and_verify_backup() {
    let path = std::env::temp_dir().join(format!(
        "aero-test-{}-{}.sqlite3",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let backup = path.with_extension("before-0.2.sqlite3");
    let mut db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;
 CREATE TABLE visits(id INTEGER PRIMARY KEY,url TEXT NOT NULL,title TEXT,at INTEGER DEFAULT(unixepoch()));
 CREATE TABLE bookmarks(url TEXT PRIMARY KEY,title TEXT);
 CREATE TABLE tabs(pos INTEGER PRIMARY KEY,url TEXT,title TEXT,active INTEGER);
 CREATE TABLE options(id INTEGER PRIMARY KEY,dark INTEGER,engine INTEGER,sleep INTEGER,discard INTEGER);
 INSERT INTO visits VALUES(1,'https://a.test/','A',2345);
 INSERT INTO bookmarks VALUES('https://b.test/','Б');
 INSERT INTO tabs VALUES(0,'','',0),(1,'https://a.test/','A',1);
 INSERT INTO options VALUES(1,1,2,300,1800);").unwrap();
    migrate(&mut db, Some(&path)).unwrap();
    migrate(&mut db, Some(&path)).unwrap();
    let s = load(&db).unwrap();
    assert_eq!(s.active, 1);
    assert_eq!(s.tabs[1].zoom, 1.);
    assert_eq!(s.tabs[1].group, None);
    let old = Connection::open(&backup).unwrap();
    for sql in [
        "SELECT title FROM bookmarks",
        "SELECT url FROM visits",
        "SELECT printf('%d,%d,%d,%d',dark,engine,sleep,discard) FROM options",
    ] {
        let get = |db: &Connection| db.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(get(&old), get(&db))
    }
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop(old);
    drop(db);
    std::fs::remove_file(backup).unwrap();
    std::fs::remove_file(path).unwrap();
}
#[test]
fn migration_rollback_and_newer_schema_are_safe() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tab_groups(dummy TEXT);")
        .unwrap();
    assert!(migrate(&mut db, None).is_err());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='tabs'",
            [],
            |r| r.get::<_, i32>(0)
        )
        .unwrap(),
        0
    );
    db.execute_batch("PRAGMA user_version=9").unwrap();
    assert!(migrate(&mut db, None).is_err());
}
#[test]
fn pins_survive_reordering_closing_and_restart() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None).unwrap();
    let mut live = tabs();
    let mut g = Groups::default();
    let group = g.create("Чтение".into(), 1);
    for id in 2..=4 {
        g.move_tab(&mut live, id, Target::Group(group))
    }
    g.open[0].collapsed = true;
    for id in [3, 1, 4] {
        g.toggle_pin(&mut live, id)
    }
    assert_eq!(ids(&live), [3, 1, 4, 2, 5]);
    g.move_tab(&mut live, 4, Target::At(3, false));
    g.move_tab(&mut live, 1, Target::Group(group));
    assert_eq!(ids(&live), [4, 3, 1, 2, 5]);
    g.remember(&live, 1);
    live.remove(1);
    let before = Session::capture(&live, 2, &g);
    let tx = db.transaction().unwrap();
    persist(&tx, &before).unwrap();
    tx.commit().unwrap();
    let after = load(&db).unwrap();
    assert_eq!(before, after);
    let mut g = after.groups;
    let mut live = after
        .tabs
        .into_iter()
        .map(|p| Tab::restore(p.entry.0.rsplit('/').next().unwrap().parse().unwrap(), p))
        .collect::<Vec<_>>();
    assert_eq!(g.reopen(&mut live, 3), Some(1));
    assert_eq!(ids(&live), [4, 3, 1, 2, 5]);
    assert!(live.iter().all(|t| t.view.is_none() && !t.creating));
    for id in [4, 1, 3] {
        g.toggle_pin(&mut live, id)
    }
    assert_eq!(ids(&live), [1, 2, 3, 4, 5]);
    assert!(live[1..4].iter().all(|t| t.group == Some(group)));
    assert!(g.open[0].collapsed);
}
#[test]
fn all_pinned_and_group_removed() {
    let mut live = tabs();
    let mut g = Groups::default();
    let id = g.create("A".into(), 0);
    g.move_tab(&mut live, 2, Target::Group(id));
    for id in [2, 3, 5, 4, 1] {
        g.toggle_pin(&mut live, id)
    }
    assert_eq!(crate::groups::pinned(&live), 5);
    g.ungroup(&mut live, id);
    for id in [5, 1, 2, 3, 4] {
        g.toggle_pin(&mut live, id)
    }
    assert_eq!(ids(&live), [1, 2, 3, 4, 5]);
    assert!(live.iter().all(|t| t.group.is_none()));
}
#[test]
fn upgrade_v2_preserves_group_history_and_closed() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None).unwrap();
    let mut live = tabs();
    let mut g = Groups::default();
    let id = g.create("Old".into(), 3);
    g.move_tab(&mut live, 3, Target::Group(id));
    g.remember(&live, 4);
    live.pop();
    let before = Session::capture(&live, 2, &g);
    let tx = db.transaction().unwrap();
    persist(&tx, &before).unwrap();
    tx.commit().unwrap();
    db.execute_batch(
        "ALTER TABLE tabs DROP COLUMN pin_pos;ALTER TABLE tabs DROP COLUMN pin_group;
 ALTER TABLE recently_closed DROP COLUMN pin_pos;ALTER TABLE recently_closed DROP COLUMN pin_group;
 DROP INDEX visits_by_url;
 INSERT INTO visits(url,title) VALUES('https://old.test/','old');
 INSERT INTO bookmarks SELECT url,title FROM visits; PRAGMA user_version=2;",
    )
    .unwrap();
    migrate(&mut db, None).unwrap();
    migrate(&mut db, None).unwrap();
    assert_eq!(load(&db).unwrap(), before);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM bookmarks JOIN visits USING(url,title)",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}
