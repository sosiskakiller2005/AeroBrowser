//! Integration test with a private WebView2 profile. No input simulation or remote pages.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};
use windows::Win32::System::Com::*;

#[path = "developer_tests.rs"]
mod developer_tests;
#[path = "ram_tests.rs"]
mod ram;

fn target(t: &crate::Tab) -> COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL {
    let mut level = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL;
    unsafe {
        t.view
            .as_ref()
            .unwrap()
            .web
            .cast::<ICoreWebView2_19>()
            .unwrap()
            .MemoryUsageTargetLevel(&mut level)
            .unwrap();
    }
    level
}
fn prepare_switch(a: &mut App, mode: &str) {
    // Earlier stages may already have aged other tabs past the sleep deadline.
    // Only the second tab should cross the simulated threshold for this probe.
    for tab in &mut a.tabs {
        tab.since = Instant::now();
    }
    a.memory = Default::default();
    a.store.data.settings.low = mode == "low";
    a.store.data.settings.adaptive = false;
    a.tabs[1].since = Instant::now() - Duration::from_secs(5);
    if mode == "low" {
        a.manage(None);
        assert_eq!(a.tabs[1].state, State::Low);
        assert_eq!(
            target(&a.tabs[1]),
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        );
    } else if mode == "adaptive" {
        a.store.data.settings.adaptive = true;
        a.memory.test_pressure(96);
        a.tabs[1].since = Instant::now() - Duration::from_secs(11);
        a.manage(None);
        until(a, |a| a.tabs[1].state == State::Sleeping);
    }
    // The following two probes use the ordinary manual sleep and discard paths.
    a.memory = Default::default();
    a.store.data.settings.adaptive = false;
    a.store.data.settings.low = false;
}
#[test]
#[ignore = "Use bench/ram-tests.ps1 -Mode safety with localhost only"]
fn ram_safety() {
    use ram::{add, begin, finish, js, pause};
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, DownloadStartingEventHandler};
    let (mut a, dir) = begin();
    add(&mut a, 7);
    // The local test uses no external page, debugging port, or host objects.
    let web = a.tabs[0].view.as_ref().unwrap().web.clone();
    let audio = "window.ctx=new AudioContext();let osc=ctx.createOscillator(),g=ctx.createGain();g.gain.value=0.001;osc.connect(g);g.connect(ctx.destination);osc.start();ctx.resume()";
    unsafe {
        web.CallDevToolsProtocolMethod(
            w!("Runtime.evaluate"),
            &HSTRING::from(serde_json::json!({"expression":audio,"userGesture":true}).to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|hr, _| hr)),
        )
        .unwrap();
    }
    until(&mut a, |a| a.tabs[0].view.as_ref().unwrap().busy());
    a.select(1).unwrap();
    let api = a.tabs[1]
        .view
        .as_ref()
        .unwrap()
        .web
        .cast::<ICoreWebView2_4>()
        .unwrap();
    let file = dir.join("test.bin");
    let mut token = 0;
    unsafe {
        api.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                let args = args.unwrap();
                args.SetResultFilePath(&HSTRING::from(file.as_os_str()))?;
                args.SetHandled(true)
            })),
            &mut token,
        )
        .unwrap();
    }
    js(
        &mut a,
        1,
        "document.querySelector('a[href=\"/file\"]').href='/slow-file';document.querySelector('a[href=\"/slow-file\"]').click()",
    );
    until(&mut a, |a| {
        a.tabs[1]
            .view
            .as_ref()
            .unwrap()
            .downloads
            .iter()
            .any(crate::downloads::Download::active)
    });
    a.select(6).unwrap();
    js(
        &mut a,
        2,
        "document.querySelector('input').value='unfinished'",
    );
    js(
        &mut a,
        3,
        "document.body.appendChild(document.createElement('iframe'));true",
    );
    a.command(Cmd::Protect(4)).unwrap();
    assert!(a.tabs[0].view.as_ref().unwrap().busy());
    assert!(a.tabs[1].view.as_ref().unwrap().busy());
    for t in &mut a.tabs {
        t.since = Instant::now() - Duration::from_secs(60);
    }
    a.memory.test_pressure(96);
    for _ in 0..6 {
        a.manage(None);
    }
    until(&mut a, |a| a.tabs[5].state == State::Sleeping);
    for i in [0, 1, 2, 3, 4, 6] {
        assert!(!suspended(&a.tabs[i]), "unexpected sleep of {i}");
        assert!(a.tabs[i].view.is_some());
    }
    assert_eq!(a.tabs[2].state, State::Protected);
    assert_eq!(a.tabs[3].state, State::Protected);
    assert_eq!(
        js(&mut a, 2, "document.querySelector('input').value"),
        r#""unfinished""#
    );
    eprintln!(
        "Playing audio, active download, changed input, iframe, opt-out and active tab retained"
    );
    js(&mut a, 0, "ctx.close();true");
    drop(web);
    a.select(5).unwrap();
    assert!(!suspended(&a.tabs[5]));
    a.select(6).unwrap();
    a.manage(Some(5));
    until(&mut a, |a| a.tabs[5].state == State::Suspending);
    a.select(5).unwrap();
    until(&mut a, |a| !a.tabs[5].pending_suspend);
    assert!(!suspended(&a.tabs[5]));
    a.select(6).unwrap();
    a.command(Cmd::Adaptive).unwrap();
    a.command(Cmd::Lightweight).unwrap();
    a.tabs[5].since = Instant::now() - Duration::from_secs(80);
    a.manage(None);
    assert_eq!(
        target(&a.tabs[5]),
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    );
    assert_eq!(js(&mut a, 5, "21*2"), "42");
    a.select(5).unwrap();
    assert_eq!(
        target(&a.tabs[5]),
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    );
    a.select(6).unwrap();
    a.tabs[5].since = Instant::now() - Duration::from_secs(80);
    a.manage(None);
    assert_eq!(a.tabs[5].state, State::Low);
    a.manage(Some(5));
    until(&mut a, |a| a.tabs[5].state == State::Sleeping);
    a.select(5).unwrap();
    assert!(!suspended(&a.tabs[5]));
    assert_eq!(
        target(&a.tabs[5]),
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    );
    pause(&mut a, 250);
    until(&mut a, |a| {
        a.tabs[1].view.as_ref().unwrap().downloads.is_empty()
    });
    assert_eq!(dir.join("test.bin").metadata().unwrap().len(), 65536);
    unsafe {
        api.remove_DownloadStarting(token).unwrap();
    }
    drop(api);
    // Discard the older pinned page first and retain its original group for unpin.
    a.command(Cmd::Lightweight).unwrap();
    a.command(Cmd::Zoom(1)).unwrap();
    a.select(6).unwrap();
    let group = a.groups.create("Memory".into(), 1);
    a.command(Cmd::Assign(0, group)).unwrap();
    a.command(Cmd::Assign(5, group)).unwrap();
    a.command(Cmd::Pin(5)).unwrap();
    assert_eq!(a.tabs[0].id, 5);
    for id in [0, 5] {
        a.manage(Some(id));
        until(&mut a, |a| {
            a.tabs
                .iter()
                .any(|t| t.id == id && t.state == State::Sleeping)
        });
    }
    a.find(0).unwrap().since = Instant::now() - Duration::from_secs(901);
    a.find(5).unwrap().since = Instant::now() - Duration::from_secs(950);
    let saved = a.tabs[0].page();
    a.manage(None);
    until(&mut a, |a| a.tabs[0].view.is_none());
    assert_eq!(a.tabs[0].page(), saved);
    assert_eq!(a.tabs[0].pin.unwrap().group, Some(group));
    a.manage(None);
    assert_eq!(a.find(0).unwrap().state, State::Sleeping);
    a.select(0).unwrap();
    until(&mut a, |a| {
        a.tabs[0].view.is_some() && !a.tabs[0].loading && a.store.data.history.len() >= 8
    });
    check_factor(&a.tabs[0], saved.zoom);
    a.command(Cmd::Pin(5)).unwrap();
    assert_eq!(a.find(5).unwrap().group, Some(group));
    a.command(Cmd::Lightweight).unwrap();
    finish(a);
    let db = rusqlite::Connection::open(dir.join("browser.sqlite3")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT adaptive,low FROM memory_policy WHERE id=1",
            [],
            |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?))
        )
        .unwrap(),
        (false, true)
    );
}

fn until(a: &mut App, predicate: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !predicate(a) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timeout, tab states: {:?}",
            a.tabs
                .iter()
                .map(|t| (&t.title, t.state, t.loading))
                .collect::<Vec<_>>()
        );
        let mut msg = MSG::default();
        if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            a.process(&msg).unwrap();
            while let Some(job) = crate::QUEUE.with_borrow_mut(|q| q.pop_front()) {
                job(a).unwrap();
            }
        } else {
            std::thread::sleep(Duration::from_millis(5))
        }
    }
}
fn suspended(t: &crate::Tab) -> bool {
    let v = t.view.as_ref().unwrap();
    let mut flag = BOOL::default();
    unsafe {
        v.web
            .cast::<ICoreWebView2_3>()
            .unwrap()
            .IsSuspended(&mut flag)
            .unwrap();
    }
    flag.as_bool()
}
fn check_factor(t: &crate::Tab, expected: f64) {
    let mut actual = 0.;
    unsafe {
        t.view
            .as_ref()
            .unwrap()
            .ctrl
            .ZoomFactor(&mut actual)
            .unwrap();
    }
    assert!(
        !crate::zoom::different(expected, actual),
        "expected {expected}, WebView2 {actual}"
    );
    assert!(!crate::zoom::different(actual, t.zoom));
}
#[test]
#[ignore = "Requires WebView2 Evergreen and a local loopback listener"]
fn evergreen_features() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    server.set_nonblocking(true).unwrap();
    let (stop, rx) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        while rx.recv_timeout(Duration::from_millis(5))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            if let Ok((mut stream, _)) = server.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0; 4096];
                let Ok(len) = stream.read(&mut buf) else {
                    continue;
                };
                let path = String::from_utf8_lossy(&buf[..len])
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let draft = if path == "/draft" {
                    "<input><script>document.querySelector('input').value='unfinished'</script>"
                } else {
                    ""
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<title>Arctic {path}</title>{draft}"
                );
            }
        }
    });
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
    }
    let dir = std::env::temp_dir().join(format!(
        "aero-features-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("browser.sqlite3");
    {
        let mut db = rusqlite::Connection::open(&path).unwrap();
        crate::session::migrate(&mut db, Some(&path)).unwrap();
        let mut config = crate::shield::Config::load(&db).unwrap();
        config.enabled = false;
        config.save(&mut db).unwrap();
    }
    let mut app = crate::prepare(
        &dir,
        crate::launch::Launch::parse(vec![
            "--group=Test".into(),
            format!("{base}/main"),
            format!("{base}/clean"),
            format!("{base}/draft"),
        ])
        .unwrap(),
    )
    .unwrap();
    unsafe {
        let _ = ShowWindow(app.ui.h, SW_SHOWNOACTIVATE);
    }
    app.select(0).unwrap();
    until(&mut app, |a| {
        a.store.data.history.len() >= 3
            && a.tabs
                .iter()
                .all(|t| t.title.starts_with("Arctic") && !t.loading)
    });
    for t in &app.tabs {
        check_factor(t, 0.9);
    }
    for n in [50, 97, 200, 90] {
        app.command(Cmd::DefaultZoom(n)).unwrap();
        check_factor(&app.tabs[0], f64::from(n) / 100.);
    }
    app.command(Cmd::Zoom(1)).unwrap();
    check_factor(&app.tabs[0], 1.0);
    check_factor(&app.tabs[1], 1.0);
    assert!(app.ui.zoom_popup.is_some());
    app.command(Cmd::DefaultZoom(125)).unwrap();
    check_factor(&app.tabs[0], 1.0);
    app.command(Cmd::Zoom(0)).unwrap();
    check_factor(&app.tabs[0], 1.25);
    app.command(Cmd::Zoom(-1)).unwrap();
    check_factor(&app.tabs[0], 1.15);
    let g = app.tabs[0].group.unwrap();
    app.command(Cmd::ToggleGroup(g)).unwrap();
    app.paint();
    until(&mut app, |a| a.ui.motion.idle());
    app.command(Cmd::ToggleGroup(g)).unwrap();
    app.paint();
    until(&mut app, |a| a.ui.motion.idle());
    app.command(Cmd::Menu).unwrap();
    assert!(app.ui.menu_panel.is_some());
    until(&mut app, |a| a.ui.motion.idle());
    app.close_menu();
    let enabled = app.ui.motion.enabled;
    app.command(Cmd::New).unwrap();
    until(&mut app, |a| a.ui.motion.idle());
    app.command(Cmd::Close).unwrap();
    until(&mut app, |a| a.ui.motion.idle());
    app.select(0).unwrap();
    app.ui.motion.enabled = false;
    app.ui.transition();
    assert!(app.ui.motion.idle());
    app.ui.motion.enabled = enabled;
    app.command(Cmd::Manager).unwrap();
    until(&mut app, |a| {
        a.manager
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .any(|r| r.role.contains("рендерер") && r.load.is_some())
    });
    let manager = app.manager.as_ref().unwrap();
    assert!(manager.rows.iter().all(|r| r.mem.is_some()));
    eprintln!("{} processes including WebView2", manager.rows.len());
    app.manage(Some(0));
    assert_eq!(app.tabs[0].state, State::Awake);
    app.command(Cmd::Protect(1)).unwrap();
    app.manage(Some(1));
    assert_eq!(app.tabs[1].state, State::Awake);
    app.command(Cmd::Protect(1)).unwrap();
    app.manage(Some(1));
    app.manage(Some(2));
    until(&mut app, |a| {
        a.tabs[1..]
            .iter()
            .all(|t| matches!(t.state, State::Sleeping | State::Protected))
    });
    assert_eq!(app.tabs[1].state, State::Sleeping);
    assert!(suspended(&app.tabs[1]));
    assert_eq!(app.tabs[2].state, State::Protected);
    assert!(!suspended(&app.tabs[2]));
    app.tabs[1].reset();
    assert!(!suspended(&app.tabs[1]));
    app.close_manager();
    assert!(app.manager.is_none());
    app.command(Cmd::Pin(1)).unwrap();
    app.command(Cmd::Pin(2)).unwrap();
    app.move_tab(2, crate::Target::At(1, false));
    app.paint();
    assert_eq!(app.ui.tools.len(), 2);
    assert!(!app.ui.tip.is_invalid());
    assert_eq!(
        unsafe {
            SendMessageW(
                app.ui.tip,
                windows::Win32::UI::Controls::TTM_GETTOOLCOUNT,
                None,
                None,
            )
        }
        .0,
        2
    );
    app.ui.focus();
    app.ui.address("draft");
    app.input_changed(true);
    until(&mut app, App::has_results);
    assert!(app.suggestion_key(38).unwrap());
    assert!(!app.suggestion_key(27).unwrap());
    assert!(!app.has_results());
    app.ui.address("arctic /clean");
    app.input_changed(true);
    until(&mut app, App::has_results);
    assert!(app.suggestion_key(40).unwrap());
    assert!(app.suggestion_key(13).unwrap());
    assert_eq!(app.tabs[app.active].id, 1);
    assert_eq!(app.tabs.len(), 3);
    app.command(Cmd::ZoomPanel).unwrap();
    assert!(matches!(
        app.ui.zoom_hit(app.ui.px(20), app.ui.px(16)),
        Some(Cmd::Zoom(-1))
    ));
    assert!(matches!(
        app.ui.zoom_hit(app.ui.px(130), app.ui.px(16)),
        Some(Cmd::Zoom(1))
    ));
    assert!(matches!(
        app.ui.zoom_hit(app.ui.px(180), app.ui.px(16)),
        Some(Cmd::Zoom(0))
    ));
    until(&mut app, |a| a.ui.motion.idle());
    let frames = app.ui.motion.frames;
    until(&mut app, |a| {
        a.ui.zoom_popup.is_none() && a.ui.motion.idle()
    });
    assert_eq!(frames, app.ui.motion.frames);
    eprintln!("Animation frames before idle: {frames}, additional frames before popup timeout: 0");
    check_factor(&app.tabs[app.active], 1.15);
    app.quit().unwrap();
    drop(app);
    crate::WINDOW.set(HWND::default());
    crate::QUEUE.with_borrow_mut(|q| q.clear());
    let db = rusqlite::Connection::open(&path).unwrap();
    let s = crate::session::load(&db).unwrap();
    assert_eq!(s.active, 1);
    assert_eq!(s.tabs[0].entry.0, format!("{base}/draft"));
    assert!(s.tabs[0].pin.is_some() && s.tabs[1].pin.is_some());
    drop(db);
    let mut second = crate::prepare(&dir, Default::default()).unwrap();
    second.select(second.active).unwrap();
    until(&mut second, |a| a.store.data.history.len() == 4);
    assert_eq!(
        second
            .tabs
            .iter()
            .filter(|t| t.view.is_some() || t.creating)
            .count(),
        1
    );
    assert_eq!(second.active, 1);
    assert_eq!(status(&second.tabs[0], false).1, Some(Action::Load));
    check_factor(&second.tabs[1], 1.15);
    assert_eq!(second.store.data.zoom.default_factor(), 1.25);
    let other = base.replace("127.0.0.1", "localhost");
    second
        .open((format!("{other}/other"), String::new()))
        .unwrap();
    until(&mut second, |a| a.store.data.history.len() == 5);
    check_factor(&second.tabs[3], 1.25);
    second.select(1).unwrap();
    check_factor(&second.tabs[1], 1.15);
    second.select(3).unwrap();
    check_factor(&second.tabs[3], 1.25);
    second.navigate(format!("{base}/again")).unwrap();
    until(&mut second, |a| a.store.data.history.len() == 6);
    check_factor(&second.tabs[3], 1.15);
    let ctrl = second.tabs[3].view.as_ref().unwrap().ctrl.clone();
    unsafe {
        ctrl.SetZoomFactor(1.5).unwrap();
    }
    second.engine_zoom(3, ctrl).unwrap();
    check_factor(&second.tabs[3], 1.5);
    check_factor(&second.tabs[1], 1.5);
    second.command(Cmd::Zoom(0)).unwrap();
    check_factor(&second.tabs[3], 1.25);
    check_factor(&second.tabs[1], 1.25);
    second.close(3).unwrap();
    second.command(Cmd::Pin(1)).unwrap();
    assert!(second.tabs[2].group.is_some());
    second.quit().unwrap();
    drop(second);
    crate::WINDOW.set(HWND::default());
    crate::QUEUE.with_borrow_mut(|q| q.clear());
    unsafe {
        CoUninitialize();
    }
    drop(stop);
    worker.join().unwrap();
    // Only remove this test's newly created directory after the runtime releases it.
    for _ in 0..20 {
        if std::fs::remove_dir_all(&dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
