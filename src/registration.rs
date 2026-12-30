//! Only our per-user application registration. Windows owns the user's defaults.
use std::path::Path;
use windows::{
    Win32::{
        Foundation::*,
        System::Registry::*,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::*,
};

const NAME: &str = "AeroBrowser";
const PROG_ID: &str = "AeroBrowser.URL";
const CLIENT: &str = r"Software\Clients\StartMenuInternet\AeroBrowser";
const CLASS: &str = r"Software\Classes\AeroBrowser.URL";
const REGISTERED: &str = r"Software\RegisteredApplications";
const CAP: &str = r"Software\Clients\StartMenuInternet\AeroBrowser\Capabilities";
const SETTINGS: &str = "ms-settings:defaultapps?registeredAppUser=AeroBrowser";
const OWNER: &str = "AeroBrowser.Registration.v1";
const TEXT: &str = "Веб-браузер AeroBrowser для Windows";

fn put(path: &str, name: &str, value: &str) -> Result<()> {
    let mut key = HKEY::default();
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
        let status = RegSetValueExW(
            key,
            &HSTRING::from(name),
            None,
            REG_SZ,
            Some(std::slice::from_raw_parts(
                data.as_ptr().cast(),
                std::mem::size_of_val(data.as_slice()),
            )),
        );
        let _ = RegCloseKey(key);
        status.ok()
    }
}
fn read(path: &str, name: &str) -> Result<Option<String>> {
    let path = HSTRING::from(path);
    let name = HSTRING::from(name);
    let mut size = 0;
    unsafe {
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(None);
        }
        status.ok()?;
        if size > 131072 {
            return Err(Error::from(E_INVALIDARG));
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        size = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()?;
        let end = buf.iter().position(|&n| n == 0).unwrap_or(buf.len());
        Ok(Some(String::from_utf16_lossy(&buf[..end])))
    }
}
fn check_owner(path: &str) -> Result<bool> {
    let mut key = HKEY::default();
    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        );
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(false);
        }
        status.ok()?;
        let _ = RegCloseKey(key);
    }
    if read(path, "RegistrationOwner")?.as_deref() != Some(OWNER) {
        return Err(Error::new(
            E_ACCESSDENIED,
            "Обнаружена чужая регистрация с таким же именем.",
        ));
    }
    Ok(true)
}
fn names_available() -> Result<()> {
    if let Some(path) = read(REGISTERED, NAME)?
        && !path.eq_ignore_ascii_case(CAP)
    {
        return Err(Error::new(
            E_ACCESSDENIED,
            "Имя AeroBrowser уже зарегистрировано другой программой.",
        ));
    }
    check_owner(CLIENT)?;
    check_owner(CLASS)?;
    Ok(())
}
fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}
fn command(path: &str) -> String {
    format!(r#""{path}" --open-url "%1""#)
}
fn executable() -> Result<String> {
    let exe = std::env::current_exe()?;
    if !exe
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("AeroBrowser.exe"))
    {
        return Err(Error::new(
            E_INVALIDARG,
            "Для регистрации нужен файл AeroBrowser.exe",
        ));
    }
    exe.into_os_string()
        .into_string()
        .map_err(|_| Error::from(E_INVALIDARG))
}
pub fn register() -> Result<()> {
    let exe = executable()?;
    names_available()?;
    let icon = format!(r#""{exe}",0"#);
    let open = format!(r#""{exe}""#);
    for root in [CLIENT, CLASS] {
        put(root, "RegistrationOwner", OWNER)?;
        put(root, "", NAME)?;
        put(&format!(r"{root}\DefaultIcon"), "", &icon)?;
    }
    put(CLASS, "URL Protocol", "")?;
    put(CLASS, "FriendlyTypeName", NAME)?;
    put(&format!(r"{CLASS}\shell\open\command"), "", &command(&exe))?;
    put(&format!(r"{CLIENT}\shell\open\command"), "", &open)?;
    for key in [CAP, &format!(r"{CLASS}\Application")] {
        put(key, "ApplicationName", NAME)?;
        put(key, "ApplicationDescription", TEXT)?;
        put(key, "ApplicationIcon", &icon)?;
    }
    put(&format!(r"{CAP}\Startmenu"), "StartMenuInternet", NAME)?;
    for scheme in ["http", "https"] {
        put(&format!(r"{CAP}\URLAssociations"), scheme, PROG_ID)?;
    }
    put(CLIENT, "ExecutablePath", &exe)?;
    put(REGISTERED, NAME, CAP)?;
    notify();
    Ok(())
}
pub fn unregister() -> Result<()> {
    names_available()?;
    unsafe {
        let status = RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(REGISTERED),
            &HSTRING::from(NAME),
        );
        if !matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            status.ok()?;
        }
        for key in [CLASS, CLIENT] {
            if check_owner(key)? {
                RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)).ok()?;
            }
        }
    }
    notify();
    Ok(())
}
pub fn repair_moved() -> Result<()> {
    if read(REGISTERED, NAME)?.as_deref() == Some(CAP)
        && let Some(old) = read(CLIENT, "ExecutablePath")?
        && old != executable()?
        && !Path::new(&old).try_exists()?
    {
        register()?;
    }
    Ok(())
}
pub fn settings() -> Result<()> {
    register()?;
    for uri in [SETTINGS, "ms-settings:defaultapps"] {
        let code = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(uri),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if code.0 as isize > 32 {
            return Ok(());
        }
    }
    Err(Error::new(
        E_FAIL,
        "Не удалось открыть «Приложения по умолчанию» в параметрах Windows.",
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Read-only shell check after AeroBrowser.exe --register"]
    fn registered_protocols() {
        use windows::Win32::System::Com::*;
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            let exe = read(CLIENT, "ExecutablePath").unwrap().unwrap();
            assert!(Path::new(&exe).is_file());
            assert_eq!(read(REGISTERED, NAME).unwrap().as_deref(), Some(CAP));
            assert_eq!(
                read(&format!(r"{CLASS}\shell\open\command"), "").unwrap(),
                Some(command(&exe))
            );
            for scheme in ["http", "https"] {
                let items: IEnumAssocHandlers =
                    SHAssocEnumHandlersForProtocolByApplication(&HSTRING::from(scheme)).unwrap();
                let mut found = false;
                loop {
                    let mut row = [None];
                    let mut n = 0;
                    items.Next(&mut row, Some(&mut n)).unwrap();
                    let Some(handler) = row[0].take() else { break };
                    let name = handler
                        .GetUIName()
                        .map(webview2_com::take_pwstr)
                        .unwrap_or_default();
                    let path = handler
                        .GetName()
                        .map(webview2_com::take_pwstr)
                        .unwrap_or_default();
                    if path.eq_ignore_ascii_case(&exe) || name.eq_ignore_ascii_case(NAME) {
                        let mut icon = PWSTR::null();
                        let mut index = 0;
                        handler.GetIconLocation(&mut icon, &mut index).unwrap();
                        let icon = webview2_com::take_pwstr(icon);
                        eprintln!("{scheme} {name} {path}, icon {icon},{index}");
                        assert_eq!(name, NAME);
                        assert_eq!(index, 0);
                        assert!(icon.trim_matches('"').eq_ignore_ascii_case(&exe));
                        found = true;
                        break;
                    }
                }
                assert!(found, "AeroBrowser missing from {scheme} handlers");
            }
            CoUninitialize();
        }
    }
    #[test]
    fn handler_quotes_both_arguments() {
        assert_eq!(
            command(r"C:\Мой браузер\AeroBrowser.exe"),
            r#""C:\Мой браузер\AeroBrowser.exe" --open-url "%1""#
        );
    }
}
