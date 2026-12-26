//! Only profile-level switches and deletion. No credential data crosses the COM boundary.
use crate::{App, dispatch};
use webview2_com::{
    ClearBrowsingDataCompletedHandler, CreateCoreWebView2ControllerCompletedHandler,
    Microsoft::Web::WebView2::Win32::*,
};
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::*,
};

fn profile(web: &ICoreWebView2) -> Result<ICoreWebView2Profile> {
    unsafe { web.cast::<ICoreWebView2_13>()?.Profile() }
}
#[test]
#[ignore = "Requires Evergreen and an interactive Windows session, always uses a new isolated profile"]
fn evergreen_password_switch_and_purge() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::sync::mpsc::channel;
    use webview2_com::CreateCoreWebView2EnvironmentCompletedHandler;
    use windows::Win32::System::Com::*;
    let dir = std::env::current_dir()?
        .join("bench")
        .join("runs")
        .join(format!(
            "profile-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
    std::fs::create_dir_all(dir.parent().unwrap())?;
    std::fs::create_dir(&dir)?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        {
            let ui = crate::ui::Ui::create()?;
            let h = ui.h;
            let (tx, rx) = channel();
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(move |cb| {
                    CreateCoreWebView2EnvironmentWithOptions(
                        PCWSTR::null(),
                        &HSTRING::from(dir.as_os_str()),
                        None,
                        &cb,
                    )
                    .map_err(Into::into)
                }),
                Box::new(move |hr, env| {
                    tx.send(hr.and_then(|_| env.ok_or(E_POINTER.into())))
                        .unwrap();
                    Ok(())
                }),
            )?;
            let env = rx.recv()??;
            let (tx, rx) = channel();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |cb| env.CreateCoreWebView2Controller(h, &cb).map_err(Into::into)),
                Box::new(move |hr, ctrl| {
                    tx.send(hr.and_then(|_| ctrl.ok_or(E_POINTER.into())))
                        .unwrap();
                    Ok(())
                }),
            )?;
            let ctrl = rx.recv()??;
            let web = ctrl.CoreWebView2()?;
            let p = profile(&web)?.cast::<ICoreWebView2Profile2>()?;
            for enabled in [true, false, true] {
                apply(&web, enabled)?;
                let mut value = BOOL::default();
                web.Settings()?
                    .cast::<ICoreWebView2Settings4>()?
                    .IsPasswordAutosaveEnabled(&mut value)?;
                assert_eq!(enabled, value.as_bool());
            }
            ClearBrowsingDataCompletedHandler::wait_for_async_operation(
                Box::new(move |cb| {
                    p.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE, &cb)
                        .map_err(Into::into)
                }),
                Box::new(|hr| hr),
            )?;
            ctrl.Close()?;
            DestroyWindow(h)?;
        }
        CoUninitialize();
    }
    Ok(())
}
pub fn apply(web: &ICoreWebView2, enabled: bool) -> Result<()> {
    unsafe {
        let mut value = BOOL::default();
        if let Ok(p) = profile(web)?.cast::<ICoreWebView2Profile6>() {
            p.SetIsPasswordAutosaveEnabled(enabled)?;
            p.IsPasswordAutosaveEnabled(&mut value)?;
        } else {
            let settings = web.Settings()?.cast::<ICoreWebView2Settings4>()?;
            settings.SetIsPasswordAutosaveEnabled(enabled)?;
            settings.IsPasswordAutosaveEnabled(&mut value)?;
        }
        if value.as_bool() != enabled {
            return Err(Error::new(
                E_ACCESSDENIED,
                "WebView2 не применил настройку сохранения паролей",
            ));
        }
        Ok(())
    }
}
fn clear(web: &ICoreWebView2, transient: Option<ICoreWebView2Controller>) -> Result<()> {
    let api = profile(web)?.cast::<ICoreWebView2Profile2>()?;
    unsafe {
        api.ClearBrowsingData(
            COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE,
            &ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
                dispatch(move |app| {
                    if let Some(ctrl) = transient {
                        let _ = ctrl.Close();
                    }
                    result?;
                    MessageBoxW(
                        Some(app.ui.h),
                        w!("Сохранённые пароли этого профиля удалены."),
                        w!("AeroBrowser · Пароли"),
                        MB_OK | MB_ICONINFORMATION,
                    );
                    Ok(())
                });
                Ok(())
            })),
        )
    }
}
impl App {
    pub fn passwords(&mut self, enable: bool) -> Result<()> {
        if let Some(v) = self.tabs.iter().find_map(|t| t.view.as_ref()) {
            apply(&v.web, enable)?
        }
        self.store.data.settings.passwords = enable;
        self.store.options();
        Ok(())
    }
    pub fn clear_passwords(&mut self) -> Result<()> {
        if let Some(v) = self.tabs.iter().find_map(|t| t.view.as_ref()) {
            return clear(&v.web, None);
        }
        // From the native home page there may be no controller or environment yet.
        if let Some(path) = &self.engine_path {
            crate::engine::start(path)?;
            self.engine_path = None;
        }
        if let Some(env) = &self.env {
            unsafe {
                env.CreateCoreWebView2Controller(
                    self.ui.h,
                    &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(|hr, c| {
                        dispatch(move |_| {
                            hr?;
                            let c = c.ok_or(E_POINTER)?;
                            c.SetIsVisible(false)?;
                            if let Err(e) = clear(&c.CoreWebView2()?, Some(c.clone())) {
                                let _ = c.Close();
                                return Err(e);
                            }
                            Ok(())
                        });
                        Ok(())
                    })),
                )?;
            }
        } else {
            self.clear_pending = true;
        }
        Ok(())
    }
}
