use windows::{
    Win32::{Foundation::E_FAIL, Networking::WinHttp::*},
    core::*,
};
struct Handle(*mut std::ffi::c_void);
impl Handle {
    fn new(h: *mut std::ffi::c_void) -> Result<Self> {
        if h.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
pub(super) fn fetch(host: &str, path: &str) -> Result<String> {
    unsafe {
        let null = PCWSTR::null();
        let session = Handle::new(WinHttpOpen(
            w!("AeroBrowser filter updater"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            null,
            null,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 10000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let req = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            null,
            null,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())?;
        let query = |field: u32| -> Result<u32> {
            let mut value = 0u32;
            let mut size = 4;
            WinHttpQueryHeaders(
                req.0,
                field | WINHTTP_QUERY_FLAG_NUMBER,
                null,
                Some((&mut value as *mut u32).cast()),
                &mut size,
                std::ptr::null_mut(),
            )?;
            Ok(value)
        };
        if query(WINHTTP_QUERY_STATUS_CODE)? != 200 {
            return Err(E_FAIL.into());
        }
        let length = query(WINHTTP_QUERY_CONTENT_LENGTH).ok();
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n as usize > 8 * 1024 * 1024 {
                return Err(E_FAIL.into());
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
        if length.is_some_and(|n| n as usize != bytes.len()) {
            return Err(E_FAIL.into());
        }
        String::from_utf8(bytes).map_err(|_| E_FAIL.into())
    }
}
