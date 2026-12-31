use crate::{dispatch, downloads::Download, settings::allowed, ui};
use std::path::Path;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::{Result, *},
};
pub struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = self.deferral.Complete();
        }
    }
}
pub fn string(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut p = PWSTR::null();
    f(&mut p)?;
    Ok(take_pwstr(p))
}
pub fn start(path: &Path) -> Result<()> {
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(path.as_os_str()),
            None,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|hr, env| {
                dispatch(move |app| {
                    hr?;
                    app.env = Some(env.ok_or(E_POINTER)?);
                    app.ensure_views()?;
                    if std::mem::take(&mut app.clear_pending) {
                        app.clear_passwords()?;
                    }
                    Ok(())
                });
                Ok(())
            })),
        )
    }
}
pub fn create(env: &ICoreWebView2Environment, h: HWND, id: u64) -> Result<()> {
    unsafe {
        env.CreateCoreWebView2Controller(
            h,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
                dispatch(move |app| {
                    if let Some(t) = app.find(id) {
                        t.creating = false
                    } else {
                        if let Some(c) = c {
                            c.Close()?
                        }
                        return Ok(());
                    }
                    hr?;
                    let c = c.ok_or(E_POINTER)?;
                    c.SetIsVisible(false)?;
                    let v = View::new(
                        c,
                        id,
                        app.env.as_ref().ok_or(E_POINTER)?,
                        app.shield.shared.clone(),
                        app.tabs
                            .iter()
                            .find(|t| t.id == id)
                            .unwrap()
                            .traffic
                            .clone(),
                    )?;
                    crate::passwords::apply(&v.web, app.store.data.settings.passwords)?;
                    v.theme(app.store.data.settings.dark);
                    let z = app
                        .store
                        .data
                        .zoom
                        .factor(&app.tabs.iter().find(|t| t.id == id).unwrap().url);
                    let t = app.find(id).unwrap();
                    t.zoom = z;
                    v.ctrl.SetZoomFactor(z)?;
                    let url = t.url.clone();
                    t.view = Some(v);
                    // Register the guard before the first navigation. A missing guard blocks discard.
                    t.view
                        .as_ref()
                        .unwrap()
                        .web
                        .AddScriptToExecuteOnDocumentCreated(
                            &HSTRING::from(include_str!("guard.js")),
                            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                                move |_, _| {
                                    dispatch(move |app| {
                                        if let Some(t) = app.find(id)
                                            && t.url == url
                                            && let Some(v) = &t.view
                                        {
                                            if let Some(popup) = t.popup.take() {
                                                popup.args.SetNewWindow(&v.web)?;
                                            } else {
                                                v.web.Navigate(&HSTRING::from(url))?;
                                            }
                                        }
                                        Ok(())
                                    });
                                    Ok(())
                                },
                            )),
                        )?;
                    app.layout();
                    Ok(())
                });
                Ok(())
            })),
        )
    }
}

pub struct View {
    pub document: std::rc::Rc<crate::ui::developer::Document>,
    pub ctrl: ICoreWebView2Controller,
    pub web: ICoreWebView2,
    pub downloads: Vec<Download>,
    filtering: bool,
    remove: Vec<Box<dyn FnOnce()>>,
}
impl Drop for View {
    fn drop(&mut self) {
        let _ = self.filter(false);
        for remove in self.remove.drain(..) {
            remove()
        }
        self.downloads.clear();
        unsafe {
            let _ = self.ctrl.Close();
        }
    }
}
impl View {
    pub fn filter(&mut self, enabled: bool) -> Result<()> {
        if self.filtering == enabled {
            return Ok(());
        }
        // Shared/service workers are profile-wide. Only document-owned requests
        // can reliably be attributed to this tab and its site exception.
        let api = self.web.cast::<ICoreWebView2_22>()?;
        let source = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT;
        let ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
        unsafe {
            if enabled {
                api.AddWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), ctx, source)?
            } else {
                api.RemoveWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), ctx, source)?
            }
        }
        self.filtering = enabled;
        Ok(())
    }
    pub fn busy(&self) -> bool {
        let mut audio = BOOL(1);
        unsafe {
            self.web
                .cast::<ICoreWebView2_8>()
                .and_then(|v| v.IsDocumentPlayingAudio(&mut audio))
                .is_err()
                || audio.as_bool()
                || self.downloads.iter().any(Download::active)
        }
    }
    pub fn resume(&self) {
        if let Ok(api) = self.web.cast::<ICoreWebView2_3>() {
            unsafe {
                let _ = api.Resume();
            }
        }
    }
    pub fn theme(&self, dark: bool) {
        unsafe {
            if let Ok(p) = self
                .web
                .cast::<ICoreWebView2_13>()
                .and_then(|v| v.Profile())
            {
                let _ = p.SetPreferredColorScheme(if dark {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
                } else {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
                });
            }
        }
    }
    fn new(
        ctrl: ICoreWebView2Controller,
        id: u64,
        env: &ICoreWebView2Environment,
        shield: std::rc::Rc<crate::shield::Shared>,
        traffic: std::rc::Rc<crate::shield::Traffic>,
    ) -> Result<Self> {
        unsafe {
            let web = ctrl.CoreWebView2()?;
            let mut view = Self {
                document: Default::default(),
                ctrl: ctrl.clone(),
                web: web.clone(),
                downloads: Vec::new(),
                filtering: false,
                remove: Vec::new(),
            };
            let s = web.Settings()?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetIsWebMessageEnabled(false)?;
            s.SetAreDefaultContextMenusEnabled(true)?;
            // Keep Chromium's native context command with its exact frame and node.
            s.SetAreDevToolsEnabled(true)?;
            s.SetIsScriptEnabled(true)?;
            s.SetIsZoomControlEnabled(true)?;
            macro_rules! listen {
                ($obj:expr,$add:ident,$remove:ident,$handler:ident,$cb:expr) => {{
                    let obj = $obj.clone();
                    let mut token = 0;
                    obj.$add(&$handler::create(Box::new($cb)), &mut token)?;
                    view.remove.push(Box::new(move || {
                        let _ = obj.$remove(token);
                    }));
                }};
            }
            view.filter(shield.config.borrow().selected() != 0)?;
            if shield.measure {
                let receiver =
                    web.GetDevToolsProtocolEventReceiver(w!("Network.requestWillBeSentExtraInfo"))?;
                let count = traffic.clone();
                listen!(
                    receiver,
                    add_DevToolsProtocolEventReceived,
                    remove_DevToolsProtocolEventReceived,
                    DevToolsProtocolEventReceivedEventHandler,
                    move |_, _| {
                        count.network.set(count.network.get() + 1);
                        Ok(())
                    }
                );
                web.CallDevToolsProtocolMethod(
                    w!("Network.enable"),
                    w!("{}"),
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )?;
            }
            let environment = env.clone();
            let counts = traffic.clone();
            listen!(
                web,
                add_WebResourceRequested,
                remove_WebResourceRequested,
                WebResourceRequestedEventHandler,
                move |_, args| {
                    if let Some(args) = args {
                        // Fail open for an unavailable header or an unsupported request.
                        let _ = shield.intercept(&environment, &counts, &args);
                    }
                    Ok(())
                }
            );
            listen!(
                ctrl,
                add_ZoomFactorChanged,
                remove_ZoomFactorChanged,
                ZoomFactorChangedEventHandler,
                move |sender, _| {
                    if let Some(c) = sender {
                        dispatch(move |app| app.engine_zoom(id, c));
                    }
                    Ok(())
                }
            );
            let menu_env = env.cast::<ICoreWebView2Environment9>()?;
            listen!(
                web.cast::<ICoreWebView2_11>()?,
                add_ContextMenuRequested,
                remove_ContextMenuRequested,
                ContextMenuRequestedEventHandler,
                move |_, a| {
                    if let Some(a) = a {
                        let target = a.ContextMenuTarget()?;
                        let mut link = BOOL(0);
                        target.HasLinkUri(&mut link)?;
                        if link.as_bool() {
                            let u = string(|p| target.LinkUri(p))?;
                            if allowed(&u) {
                                let item = menu_env.CreateContextMenuItem(
                                    w!("Открыть ссылку в новой вкладке"),
                                    None,
                                    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                                )?;
                                let mut token = 0;
                                item.add_CustomItemSelected(
                                    &CustomItemSelectedEventHandler::create(Box::new(
                                        move |_, _| {
                                            let url = u.clone();
                                            dispatch(move |app| app.open((url, String::new())));
                                            Ok(())
                                        },
                                    )),
                                    &mut token,
                                )?;
                                a.MenuItems()?.InsertValueAtIndex(0, &item)?;
                            }
                        }
                        // On failure leave the original Chromium menu untouched.
                        let _ = ui::page_menu::show(id, a);
                    }
                    Ok(())
                }
            );
            listen!(
                web.cast::<ICoreWebView2_18>()?,
                add_LaunchingExternalUriScheme,
                remove_LaunchingExternalUriScheme,
                LaunchingExternalUriSchemeEventHandler,
                |_, args| {
                    if let Some(a) = args {
                        a.SetCancel(true)?
                    }
                    Ok(())
                }
            );
            listen!(
                ctrl,
                add_AcceleratorKeyPressed,
                remove_AcceleratorKeyPressed,
                AcceleratorKeyPressedEventHandler,
                move |_, a| {
                    if let Some(a) = a {
                        let mut k = 0;
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                        a.KeyEventKind(&mut kind)?;
                        a.VirtualKey(&mut k)?;
                        if (kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                            || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN)
                            && let Some(cmd) = ui::shortcut(k)
                        {
                            a.SetHandled(true)?;
                            dispatch(move |app| app.command(cmd));
                        }
                    }
                    Ok(())
                }
            );
            let navigation = traffic.clone();
            let resource = view.document.clone();
            listen!(
                web.cast::<ICoreWebView2_2>()?,
                add_WebResourceResponseReceived,
                remove_WebResourceResponseReceived,
                WebResourceResponseReceivedEventHandler,
                move |_, args| {
                    if let Some(args) = args {
                        let _ = resource.received(&args);
                    }
                    Ok(())
                }
            );
            let document = view.document.clone();
            listen!(
                web,
                add_NavigationStarting,
                remove_NavigationStarting,
                NavigationStartingEventHandler,
                move |_, args| {
                    if let Some(a) = args {
                        let u = string(|p| a.Uri(p))?;
                        if !allowed(&u) {
                            a.SetCancel(true)?;
                            return Ok(());
                        }
                        navigation.begin(&u);
                        document.begin(&u);
                        dispatch(move |app| {
                            if let Some(t) = app.find(id) {
                                t.style_epoch += 1;
                                t.loading = true;
                                t.reset()
                            }
                            Ok(())
                        });
                    }
                    Ok(())
                }
            );
            listen!(
                web.cast::<ICoreWebView2_2>()?,
                add_DOMContentLoaded,
                remove_DOMContentLoaded,
                DOMContentLoadedEventHandler,
                move |_, _| {
                    dispatch(move |app| {
                        app.apply_style(id);
                        Ok(())
                    });
                    Ok(())
                }
            );
            let source = traffic.clone();
            listen!(
                web,
                add_SourceChanged,
                remove_SourceChanged,
                SourceChangedEventHandler,
                move |sender, args| {
                    let mut new_doc = BOOL(1);
                    if let Some(args) = args {
                        args.IsNewDocument(&mut new_doc)?;
                    }
                    if let Some(w) = sender {
                        let u = string(|p| w.Source(p))?;
                        if allowed(&u) {
                            source.source(&u);
                            dispatch(move |app| {
                                app.source(id, u);
                                app.sync_zoom(id)?;
                                // pushState and replaceState may change the cache key
                                // without a subsequent NavigationCompleted.
                                if !new_doc.as_bool() {
                                    app.refresh_icon(id);
                                    app.schedule_style(id);
                                }
                                Ok(())
                            });
                        }
                    }
                    Ok(())
                }
            );
            listen!(
                web,
                add_DocumentTitleChanged,
                remove_DocumentTitleChanged,
                DocumentTitleChangedEventHandler,
                move |sender, _| {
                    if let Some(w) = sender {
                        let title = string(|p| w.DocumentTitle(p))?.chars().take(1024).collect();
                        dispatch(move |app| {
                            if let Some(t) = app.find(id) {
                                t.title = title;
                            }
                            app.save_later();
                            Ok(())
                        });
                    }
                    Ok(())
                }
            );
            if let Ok(api) = web.cast::<ICoreWebView2_15>() {
                listen!(
                    api,
                    add_FaviconChanged,
                    remove_FaviconChanged,
                    FaviconChangedEventHandler,
                    move |_, _| {
                        dispatch(move |app| {
                            app.refresh_icon(id);
                            Ok(())
                        });
                        Ok(())
                    }
                );
            }
            listen!(
                web,
                add_NavigationCompleted,
                remove_NavigationCompleted,
                NavigationCompletedEventHandler,
                move |sender, a| {
                    if let (Some(w), Some(a)) = (sender, a) {
                        let mut success = BOOL(0);
                        a.IsSuccess(&mut success)?;
                        if let Some(start) = traffic.started.take() {
                            traffic.load_ms.set(start.elapsed().as_millis() as u64);
                        }
                        if let Ok(api) = a.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                            let mut code = 0;
                            let _ = api.HttpStatusCode(&mut code);
                            traffic.status.set(code);
                        }
                        let u = string(|p| w.Source(p))?;
                        traffic.source(&u);
                        dispatch(move |app| {
                            if let Some(t) = app.find(id) {
                                t.loading = false;
                                if success.as_bool() && allowed(&u) && u != "about:blank" {
                                    let e = (u, t.title.clone());
                                    app.store.visit(e);
                                    app.refresh_icon(id);
                                    app.schedule_style(id);
                                }
                            }
                            app.sync_zoom(id)?;
                            app.save_later();
                            Ok(())
                        });
                    }
                    Ok(())
                }
            );
            listen!(
                web,
                add_NewWindowRequested,
                remove_NewWindowRequested,
                NewWindowRequestedEventHandler,
                move |_, a| {
                    if let Some(a) = a {
                        a.SetHandled(true)?;
                        let mut user = BOOL(0);
                        a.IsUserInitiated(&mut user)?;
                        let u = string(|p| a.Uri(p))?;
                        if user.as_bool() && allowed(&u) {
                            let popup = Popup {
                                deferral: a.GetDeferral()?,
                                args: a,
                            };
                            dispatch(move |app| {
                                if app.find(id).is_some() {
                                    app.open((u, String::new()))?;
                                    app.tabs[app.active].popup = Some(popup);
                                }
                                Ok(())
                            })
                        }
                    }
                    Ok(())
                }
            );
            listen!(
                web,
                add_WindowCloseRequested,
                remove_WindowCloseRequested,
                WindowCloseRequestedEventHandler,
                move |_, _| {
                    dispatch(move |app| app.close(id));
                    Ok(())
                }
            );
            listen!(
                web.cast::<ICoreWebView2_8>()?,
                add_IsDocumentPlayingAudioChanged,
                remove_IsDocumentPlayingAudioChanged,
                IsDocumentPlayingAudioChangedEventHandler,
                move |_, _| {
                    dispatch(move |app| {
                        if let Some(t) = app.find(id) {
                            t.reset()
                        }
                        Ok(())
                    });
                    Ok(())
                }
            );
            listen!(
                web.cast::<ICoreWebView2_4>()?,
                add_DownloadStarting,
                remove_DownloadStarting,
                DownloadStartingEventHandler,
                move |_, a| {
                    if let Some(a) = a {
                        let op = a.DownloadOperation()?;
                        let d = Download::watch(op, id)?;
                        dispatch(move |app| {
                            if let Some(t) = app.find(id)
                                && let Some(v) = &mut t.view
                            {
                                if d.active() {
                                    v.downloads.push(d)
                                }
                                t.reset()
                            }
                            Ok(())
                        });
                    }
                    Ok(())
                }
            );
            listen!(
                web,
                add_PermissionRequested,
                remove_PermissionRequested,
                PermissionRequestedEventHandler,
                move |_, a| {
                    if let Some(a) = a {
                        let mut kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
                        a.PermissionKind(&mut kind)?;
                        let what = match kind {
                            COREWEBVIEW2_PERMISSION_KIND_CAMERA => "камере",
                            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "микрофону",
                            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "геопозиции",
                            _ => return a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY),
                        };
                        let origin = url::Url::parse(&string(|p| a.Uri(p))?)
                            .map(|u| u.origin().ascii_serialization())
                            .unwrap_or_default();
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        if origin.is_empty() || origin == "null" {
                            return Ok(());
                        }
                        if let Ok(a3) = a.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                            a3.SetSavesInProfile(false)?;
                        }
                        let deferral = a.GetDeferral()?;
                        dispatch(move |app| {
                            if app.tabs[app.active].id == id
                                && MessageBoxW(
                                    Some(app.ui.h),
                                    &HSTRING::from(format!(
                                        "Разрешить сайту {origin} доступ к {what}?"
                                    )),
                                    w!("AeroBrowser · Разрешение"),
                                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                                ) == IDYES
                            {
                                let _ = a.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
                            }
                            deferral.Complete()
                        });
                    }
                    Ok(())
                }
            );
            Ok(view)
        }
    }
}
