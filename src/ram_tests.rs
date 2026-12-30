//! Run via bench/ram-tests.ps1. This file is also compiled against the frozen baseline.
use super::*;
use std::path::PathBuf;
use webview2_com::ExecuteScriptCompletedHandler;

pub(super) fn pause(a: &mut App, ms: u64) {
    let start = Instant::now();
    until(a, |_| start.elapsed() >= Duration::from_millis(ms));
}
pub(super) fn begin() -> (App, PathBuf) {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
    }
    let root = PathBuf::from(std::env::var_os("AERO_TEST_DIR").unwrap());
    let dir = root.join(format!(
        "profile-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    std::fs::create_dir(&dir).unwrap();
    let mut a = crate::prepare(&dir, crate::launch::Launch::parse(vec![url(1)]).unwrap()).unwrap();
    unsafe {
        let _ = ShowWindow(a.ui.h, SW_SHOWMAXIMIZED);
    }
    a.select(0).unwrap();
    ready(&mut a);
    (a, dir)
}
pub(super) fn finish(mut a: App) {
    a.quit().unwrap();
    drop(a);
    crate::WINDOW.set(HWND::default());
    crate::QUEUE.with_borrow_mut(|q| q.clear());
    unsafe {
        CoUninitialize();
    }
}
fn url(i: usize) -> String {
    format!("http://127.0.0.1:19348/page/{i}?icon=sun")
}
fn ready(a: &mut App) {
    until(a, |a| {
        a.tabs
            .iter()
            .all(|t| t.view.is_some() && !t.loading && t.title.starts_with("Arctic"))
    });
    pause(a, 350);
}
pub(super) fn add(a: &mut App, n: usize) {
    let first = a.tabs.len() + 1;
    a.receive_launch(crate::launch::Launch::parse((first..=n).map(url).collect()).unwrap())
        .unwrap();
    ready(a);
    a.select(0).unwrap();
}
pub(super) fn js(a: &mut App, i: usize, script: &str) -> String {
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = result.clone();
    let cb = ExecuteScriptCompletedHandler::create(Box::new(move |hr, text| {
        hr?;
        *out.borrow_mut() = Some(text);
        Ok(())
    }));
    unsafe {
        a.tabs[i]
            .view
            .as_ref()
            .unwrap()
            .web
            .ExecuteScript(&HSTRING::from(script), &cb)
            .unwrap();
    }
    until(a, |_| result.borrow().is_some());
    result.take().unwrap()
}
fn activate(a: &mut App, reload: bool) -> f64 {
    let old = a.store.data.history.len();
    let start = Instant::now();
    a.select(1).unwrap();
    if reload {
        until(a, |a| {
            a.store.data.history.len() > old && !a.tabs[1].loading
        });
    }
    assert_eq!(js(a, 1, "document.visibilityState"), r#""visible""#);
    start.elapsed().as_secs_f64() * 1000.
}
fn record(obj: serde_json::Value) {
    use std::fs::OpenOptions;
    let path = PathBuf::from(std::env::var_os("AERO_TEST_DIR").unwrap()).join("results.jsonl");
    writeln!(
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap(),
        "{obj}"
    )
    .unwrap();
    eprintln!("{obj}");
}
#[test]
#[ignore = "local Release timing test"]
fn ram_latency() {
    let mode = std::env::var("AERO_MODE").unwrap();
    let (mut a, _) = begin();
    for n in [5, 10, 20, 30] {
        add(&mut a, n);
        prepare_switch(&mut a, &mode);
        let switch = activate(&mut a, false);
        a.select(0).unwrap();
        let id = a.tabs[1].id;
        a.manage(Some(id));
        until(&mut a, |a| a.tabs[1].state == State::Sleeping);
        assert!(suspended(&a.tabs[1]));
        let wake = activate(&mut a, false);
        assert!(!suspended(&a.tabs[1]));
        a.select(0).unwrap();
        a.manage(Some(id));
        until(&mut a, |a| a.tabs[1].state == State::Sleeping);
        a.tabs[1].since = Instant::now() - Duration::from_secs(901);
        a.manage(None);
        until(&mut a, |a| a.tabs[1].view.is_none());
        let reload = activate(&mut a, true);
        record(serde_json::json!({"n":n,"mode":mode,"switch":switch,"wake":wake,"reload":reload}));
    }
    finish(a)
}

fn snapshot(a: &App, cycle: usize, stage: &str) {
    let mut ws = 0;
    let mut private = 0;
    let mut host = 0;
    let mut count = 0;
    unsafe {
        for pid in roles(a.env.as_ref()).keys() {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) else {
                continue;
            };
            let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of_val(&m) as u32;
            let ok = GetProcessMemoryInfo(h, (&raw mut m).cast(), size);
            let _ = CloseHandle(h);
            if ok.is_err() {
                continue;
            }
            count += 1;
            ws += m.WorkingSetSize;
            private += m.PrivateUsage;
            if *pid == std::process::id() {
                host = m.PrivateUsage;
            }
        }
        let h = GetCurrentProcess();
        assert!(count >= 4 && host > 0);
        record(
            serde_json::json!({"cycle":cycle,"stage":stage,"ws":ws,"private":private,"host":host,"count":count,"gdi":GetGuiResources(h,GR_GDIOBJECTS),"user":GetGuiResources(h,GR_USEROBJECTS)}),
        );
    }
}
#[test]
#[ignore = "local WebView2 lifecycle stress"]
fn ram_cycles() {
    let (mut a, _) = begin();
    pause(&mut a, 5000);
    snapshot(&a, 0, "start");
    for cycle in 1..=5 {
        add(&mut a, 21);
        pause(&mut a, 1200);
        snapshot(&a, cycle, "open");
        let refs: Vec<_> = a
            .tabs
            .iter()
            .skip(1)
            .map(|t| std::rc::Rc::downgrade(&t.traffic))
            .collect();
        while a.tabs.len() > 1 {
            a.close(a.tabs.last().unwrap().id).unwrap();
        }
        snapshot(&a, cycle, "closed");
        pause(&mut a, 6000);
        snapshot(&a, cycle, "idle");
        assert!(refs.iter().all(|r| r.upgrade().is_none()));
    }
    finish(a);
}
