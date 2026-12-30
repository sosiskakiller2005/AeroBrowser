//! One local message pipe per locked profile. The UI never waits for a client.
use crate::launch::{LIMIT, Launch};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{IO::*, Pipes::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

fn own(h: HANDLE) -> OwnedHandle {
    // Called only for valid handles transferred by Windows.
    unsafe { OwnedHandle::from_raw_handle(h.0) }
}
fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
fn event() -> Result<OwnedHandle> {
    unsafe { CreateEventW(None, true, false, None).map(own) }
}
fn sid(process: HANDLE) -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let token = own(token);
        let mut buf = [0usize; 32]; // aligned TOKEN_USER plus SECURITY_MAX_SID_SIZE
        let mut size = 0;
        GetTokenInformation(
            raw(&token),
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut size,
        )?;
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let value = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(value?)
    }
}
struct Endpoint {
    name: HSTRING,
    user: String,
}
impl Endpoint {
    fn new(dir: &Path) -> Result<Self> {
        let user = sid(unsafe { GetCurrentProcess() })?;
        let mut hash = DefaultHasher::new();
        user.hash(&mut hash);
        dir.canonicalize()?.hash(&mut hash);
        Ok(Self {
            name: HSTRING::from(format!(r"\\.\pipe\AeroBrowser.v1.{:016x}", hash.finish())),
            user,
        })
    }
    fn create(&self) -> Result<OwnedHandle> {
        // Explicit protected DACL. No inherited access for Everyone, anonymous or network clients.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", self.user));
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: BOOL(0),
            };
            let h = CreateNamedPipeW(
                &self.name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                128,
                4096,
                1000,
                Some(&attributes),
            );
            let result = if h.is_invalid() {
                Err(Error::from_thread())
            } else {
                Ok(own(h))
            };
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            result
        }
    }
    fn forward(&self, pipe: OwnedHandle, bytes: &[u8]) -> Result<()> {
        let p = raw(&pipe);
        unsafe {
            let mut pid = 0;
            GetNamedPipeServerProcessId(p, &mut pid)?;
            let server = own(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
            if sid(raw(&server))? != self.user {
                return Err(Error::from(E_ACCESSDENIED));
            }
            let _ = AllowSetForegroundWindow(pid);
        }
        let io = Io::new(pipe, None)?;
        if io.write(bytes)? != bytes.len() {
            return Err(Error::from(E_FAIL));
        }
        let mut ack = [0u8; 1];
        if io.read(&mut ack, 20000)? != 1 || ack[0] != 1 {
            return Err(Error::from(E_FAIL));
        }
        Ok(())
    }
}

// One outstanding operation at a time. On timeout or shutdown, reap the exact
// operation before releasing its OVERLAPPED, its event, or its borrowed buffer.
struct Io {
    pipe: OwnedHandle,
    ready: OwnedHandle,
    stop: Option<Arc<OwnedHandle>>,
}
impl Io {
    fn new(pipe: OwnedHandle, stop: Option<Arc<OwnedHandle>>) -> Result<Self> {
        Ok(Self {
            pipe,
            ready: event()?,
            stop,
        })
    }
    fn op(
        &self,
        timeout: u32,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED, *mut u32) -> Result<()>,
    ) -> Result<usize> {
        unsafe {
            let h = raw(&self.pipe);
            let ready = raw(&self.ready);
            ResetEvent(ready)?;
            let mut ov = OVERLAPPED {
                hEvent: ready,
                ..Default::default()
            };
            let mut n = 0;
            if let Err(e) = start(h, &mut ov, &mut n) {
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(e);
                }
                let wait = match &self.stop {
                    Some(stop) => WaitForMultipleObjects(&[ready, raw(stop)], false, timeout),
                    None => WaitForSingleObject(ready, timeout),
                };
                if wait != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(h, Some(&ov));
                    let _ = GetOverlappedResult(h, &ov, &mut n, true);
                    return Err(Error::from(ERROR_TIMEOUT));
                }
                GetOverlappedResult(h, &ov, &mut n, true)?;
            }
            Ok(n as usize)
        }
    }
    fn read(&self, data: &mut [u8], timeout: u32) -> Result<usize> {
        self.op(timeout, |h, ov, n| unsafe {
            ReadFile(h, Some(data), Some(n), Some(ov))
        })
    }
    fn write(&self, data: &[u8]) -> Result<usize> {
        self.op(5000, |h, ov, n| unsafe {
            WriteFile(h, Some(data), Some(n), Some(ov))
        })
    }
    fn connect(&self) -> Result<()> {
        match self.op(INFINITE, |h, ov, _| unsafe {
            ConnectNamedPipe(h, Some(ov))
        }) {
            Err(e) if e.code() != ERROR_PIPE_CONNECTED.to_hresult() => Err(e),
            _ => Ok(()),
        }
    }
}

pub enum Instance {
    Primary {
        _lock: std::fs::File,
        pipe: OwnedHandle,
    },
    Forwarded,
}
pub fn acquire(dir: &Path, request: &Launch) -> Result<Instance> {
    let ep = Endpoint::new(dir)?;
    let file = crate::profiles::lock_file(dir)?;
    let bytes = request.encode().ok_or(E_INVALIDARG)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => {
                return Ok(Instance::Primary {
                    _lock: file,
                    pipe: ep.create()?,
                });
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            Err(std::fs::TryLockError::WouldBlock) => {}
        }
        let result = unsafe {
            CreateFileW(
                &ep.name,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match result {
            Ok(pipe) => {
                // Never re-send after a successful connection. A lost ACK is ambiguous.
                ep.forward(own(pipe), &bytes)?;
                return Ok(Instance::Forwarded);
            }
            Err(e)
                if e.code() == ERROR_PIPE_BUSY.to_hresult()
                    || e.code() == ERROR_FILE_NOT_FOUND.to_hresult() =>
            {
                if start.elapsed() >= Duration::from_secs(15) {
                    return Err(Error::new(
                        E_FAIL,
                        "Профиль занят, но окно AeroBrowser не отвечает.",
                    ));
                }
                if e.code() == ERROR_PIPE_BUSY.to_hresult() {
                    unsafe {
                        let _ = WaitNamedPipeW(&ep.name, 150);
                    }
                } else {
                    thread::sleep(Duration::from_millis(20))
                }
            }
            Err(e) => return Err(e),
        }
    }
}

struct Pending {
    request: Launch,
    ack: SyncSender<bool>,
}
pub struct Listener {
    stop: Arc<OwnedHandle>,
    thread: Option<thread::JoinHandle<()>>,
    rx: Option<Receiver<Pending>>,
}
impl Listener {
    pub fn start(pipe: OwnedHandle, hwnd: HWND) -> Result<Self> {
        let stop = Arc::new(event()?);
        let io = Io::new(pipe, Some(stop.clone()))?;
        let (tx, rx) = mpsc::sync_channel(1);
        let window = hwnd.0 as usize;
        let quit = stop.clone();
        let thread = thread::Builder::new()
            .name("AeroBrowser links".into())
            .spawn(move || {
                while unsafe { WaitForSingleObject(raw(&quit), 0) } == WAIT_TIMEOUT {
                    if let Err(e) = io.connect() {
                        if e.code() == ERROR_NO_DATA.to_hresult() {
                            unsafe {
                                let _ = DisconnectNamedPipe(raw(&io.pipe));
                            }
                            continue;
                        }
                        break;
                    }
                    let _ = serve(&io, &tx, HWND(window as _));
                    unsafe {
                        let _ = DisconnectNamedPipe(raw(&io.pipe));
                    }
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            rx: Some(rx),
        })
    }
    pub fn deliver(&self, app: &mut crate::App) -> Result<bool> {
        let Ok(p) = self.rx.as_ref().unwrap().try_recv() else {
            return Ok(false);
        };
        let result = app.receive_launch(p.request);
        let _ = p.ack.send(result.is_ok());
        result.map(|_| true)
    }
}
fn serve(io: &Io, tx: &SyncSender<Pending>, window: HWND) -> Result<()> {
    let mut buf = vec![0; LIMIT];
    let len = io.read(&mut buf, 3000)?;
    let request = Launch::decode(&buf[..len]).ok_or(E_INVALIDARG)?;
    let (ack, rx) = mpsc::sync_channel(1);
    tx.try_send(Pending { request, ack })
        .map_err(|_| Error::from(E_FAIL))?;
    unsafe {
        PostMessageW(Some(window), crate::ui::WAKE, WPARAM(0), LPARAM(0))?;
    }
    let ok = rx.recv_timeout(Duration::from_secs(15)).unwrap_or(false);
    io.write(&[u8::from(ok)])?;
    // DisconnectNamedPipe would discard an unread ACK. Wait for the client to
    // close, bounded even if an uncooperative local client keeps the pipe open.
    let _ = io.read(&mut [0], 1000);
    Ok(())
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.rx.take();
        unsafe {
            let _ = SetEvent(raw(&self.stop));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_requests_share_one_local_pipe() {
        let folder = std::env::temp_dir().join(format!(
            "AeroBrowser-pipe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let Instance::Primary { _lock, pipe } = acquire(&folder, &Launch::default()).unwrap()
        else {
            panic!("missing primary")
        };
        let listener = Listener::start(pipe, HWND::default()).unwrap();
        let handles = (0..8)
            .map(|id| {
                let dir = folder.clone();
                thread::spawn(move || {
                    let req = Launch::parse(vec![format!("https://example.test/{id}")]).unwrap();
                    assert!(matches!(acquire(&dir, &req).unwrap(), Instance::Forwarded));
                })
            })
            .collect::<Vec<_>>();
        let mut urls = std::collections::BTreeSet::new();
        for _ in 0..8 {
            let pending = listener
                .rx
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert!(urls.insert(pending.request.urls[0].clone()));
            pending.ack.send(true).unwrap();
        }
        for h in handles {
            h.join().unwrap()
        }
        drop(listener);
        drop(_lock);
        assert!(matches!(
            acquire(&folder, &Launch::default()).unwrap(),
            Instance::Primary { .. }
        ));
        std::fs::remove_file(folder.join("session.lock")).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
}
