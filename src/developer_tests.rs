use super::*;
use crate::ui::responsive::Control;
use ram::{begin, finish, js, pause};

fn metrics(a: &mut App, w: i32, h: i32, dpr: f64, layout: &str) {
    pause(a, 350);
    let sample = js(
        a,
        1,
        r#"[innerWidth,innerHeight,devicePixelRatio,getComputedStyle(document.body).getPropertyValue('--mode').trim(),matchMedia('(orientation: landscape)').matches,screen.width,screen.height]"#,
    );
    eprintln!("viewport {sample}");
    let v: serde_json::Value = serde_json::from_str(&sample).unwrap();
    assert_eq!(v[0], w);
    assert_eq!(v[1], h);
    assert!((v[2].as_f64().unwrap() - dpr).abs() < 0.01);
    assert_eq!(v[3], layout);
    assert_eq!(v[4], w > h);
    assert_eq!(v[5], w);
    assert_eq!(v[6], h);
}
fn request_agent(a: &mut App, mobile: bool) {
    js(
        a,
        1,
        r#"window.uaProbe=null;fetch('/lab-ua').then(r=>r.text()).then(s=>window.uaProbe=s);true"#,
    );
    let mut result = String::new();
    for _ in 0..30 {
        pause(a, 50);
        result = js(a, 1, "window.uaProbe");
        if result != "null" {
            break;
        }
    }
    assert_eq!(
        result,
        if mobile {
            r#""mobile""#
        } else {
            r#""desktop""#
        }
    );
}
#[test]
#[ignore = "Run with bench/ram-tests.ps1 -Mode developer"]
fn developer_evergreen() {
    let (mut a, _) = begin();
    let url = "http://127.0.0.1:19348/responsive";
    a.open((url.to_owned(), String::new())).unwrap();
    until(&mut a, |a| {
        a.tabs[1].title == "Aero Layout Lab" && !a.tabs[1].loading
    });
    a.command(Cmd::Zoom(2)).unwrap();
    pause(&mut a, 400);
    check_factor(&a.tabs[1], 1.1);
    let normal = js(
        &mut a,
        1,
        "[innerWidth,innerHeight,devicePixelRatio,navigator.maxTouchPoints]",
    );
    eprintln!("normal {normal}");
    let original_ua = js(&mut a, 1, "navigator.userAgent");
    a.command(Cmd::Responsive).unwrap();
    metrics(&mut a, 375, 812, 2., "phone");
    a.command(Cmd::Device(Control::Size(768, 1024))).unwrap();
    metrics(&mut a, 768, 1024, 2., "tablet");
    a.command(Cmd::Device(Control::Rotate)).unwrap();
    metrics(&mut a, 1024, 768, 2., "tablet");
    let fields = a.preview.as_ref().unwrap().fields;
    for (field, s) in fields.into_iter().zip(["1440", "900", "1.5"]) {
        unsafe {
            SetWindowTextW(field, &HSTRING::from(s)).unwrap();
        }
    }
    a.preview_commit(fields[0]).unwrap();
    metrics(&mut a, 1440, 900, 1.5, "desktop");
    a.command(Cmd::Zoom(-1)).unwrap();
    metrics(&mut a, 1440, 900, 1.5, "desktop");
    a.command(Cmd::Device(Control::Touch)).unwrap();
    a.command(Cmd::Device(Control::MobileAgent)).unwrap();
    pause(&mut a, 200);
    assert_eq!(js(&mut a, 1, "navigator.maxTouchPoints>0"), "true");
    assert!(js(&mut a, 1, "navigator.userAgent").contains("Android"));
    request_agent(&mut a, true);
    let r = a.preview.as_ref().unwrap().bounds;
    assert!(a.preview_start_drag(r.right + 1, r.bottom + 1));
    a.preview_drag(r.right - 30, r.bottom - 30).unwrap();
    assert!(a.preview.as_ref().unwrap().w < 1440 && a.preview.as_ref().unwrap().h < 900);
    a.command(Cmd::Responsive).unwrap();
    pause(&mut a, 500);
    check_factor(&a.tabs[1], 1.1);
    assert_eq!(js(&mut a, 1, "navigator.userAgent"), original_ua);
    request_agent(&mut a, false);
    assert_eq!(
        normal,
        js(
            &mut a,
            1,
            "[innerWidth,innerHeight,devicePixelRatio,navigator.maxTouchPoints]"
        )
    );
    assert_eq!(
        js(&mut a, 1, "document.querySelector('#status').textContent"),
        r#""DOM после JS""#
    );
    eprintln!("requesting source");
    a.command(Cmd::Source).unwrap();
    until(&mut a, |a| a.source_window.is_some());
    let edit = a.source_window.as_ref().unwrap().edit;
    let html = unsafe {
        let mut s = vec![0; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, &mut s);
        String::from_utf16_lossy(&s[..n as usize])
    };
    assert!(html.contains(">Server HTML marker</h1>") && !html.contains("DOM после JS"));
    a.source_window.take();
    a.command(Cmd::Source).unwrap();
    assert_eq!(
        unsafe { GetWindowTextLengthW(a.source_window.as_ref().unwrap().edit) },
        html.encode_utf16().count() as i32
    );
    a.source_window.take();
    eprintln!("source OK");
    let rev = js(&mut a, 1, "window.revision");
    let n = a.store.data.history.len();
    a.command(Cmd::HardReload).unwrap();
    eprintln!("reload started");
    until(&mut a, |a| {
        a.store.data.history.len() > n && !a.tabs[1].loading
    });
    assert_ne!(js(&mut a, 1, "window.revision"), rev);
    a.command(Cmd::Responsive).unwrap();
    metrics(&mut a, 375, 812, 2., "phone");
    a.command(Cmd::Device(Control::Touch)).unwrap();
    a.command(Cmd::Device(Control::MobileAgent)).unwrap();
    pause(&mut a, 250);
    a.select(0).unwrap();
    assert!(a.preview.is_none() && !a.tabs[1].preview);
    a.select(1).unwrap();
    pause(&mut a, 500);
    check_factor(&a.tabs[1], 1.1);
    assert_eq!(
        normal,
        js(
            &mut a,
            1,
            "[innerWidth,innerHeight,devicePixelRatio,navigator.maxTouchPoints]"
        )
    );
    request_agent(&mut a, false);
    finish(a)
}
