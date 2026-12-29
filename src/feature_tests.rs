//! Integration test with a private WebView2 profile. No input simulation or remote pages.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};
use windows::Win32::System::Com::*;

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
        vec![
            "--group=Test".into(),
            format!("{base}/main"),
            format!("{base}/clean"),
            format!("{base}/draft"),
        ],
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
    let mut second = crate::prepare(&dir, vec![]).unwrap();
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
