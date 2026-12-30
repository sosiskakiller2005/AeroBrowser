use super::*;
use std::{collections::BTreeMap, time::Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::System::{Diagnostics::ToolHelp::*, ProcessStatus::*, Threading::*};

type Roles = BTreeMap<u32, &'static str>;
fn roles(env: Option<&ICoreWebView2Environment>) -> Roles {
    let mut map = Roles::from([(std::process::id(), "AeroBrowser")]);
    unsafe {
        if let Some(env) = env
            && let Ok(items) = env
                .cast::<ICoreWebView2Environment8>()
                .and_then(|e| e.GetProcessInfos())
        {
            let mut len = 0;
            let _ = items.Count(&mut len);
            for i in 0..len {
                let Ok(info) = items.GetValueAtIndex(i) else {
                    continue;
                };
                let mut pid = 0;
                let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
                if info.ProcessId(&mut pid).is_err() || pid <= 0 || info.Kind(&mut kind).is_err() {
                    continue;
                }
                map.insert(
                    pid as u32,
                    match kind {
                        COREWEBVIEW2_PROCESS_KIND_BROWSER => "WebView2 · браузер",
                        COREWEBVIEW2_PROCESS_KIND_RENDERER => "WebView2 · рендерер",
                        COREWEBVIEW2_PROCESS_KIND_GPU => "WebView2 · GPU",
                        COREWEBVIEW2_PROCESS_KIND_UTILITY => "WebView2 · служба",
                        COREWEBVIEW2_PROCESS_KIND_SANDBOX_HELPER => "WebView2 · изоляция",
                        _ => "WebView2 · модуль",
                    },
                );
            }
        }
        // WebView2 may omit helpers (e.g. crash reporting). Only follow our own tree.
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as _,
                ..Default::default()
            };
            let mut edges = Vec::new();
            let mut ok = Process32FirstW(snapshot, &mut e);
            while ok.is_ok() {
                let name = &e.szExeFile[..e
                    .szExeFile
                    .iter()
                    .position(|&x| x == 0)
                    .unwrap_or(e.szExeFile.len())];
                if name.len() == "msedgewebview2.exe".len()
                    && String::from_utf16_lossy(name).eq_ignore_ascii_case("msedgewebview2.exe")
                {
                    edges.push((e.th32ProcessID, e.th32ParentProcessID));
                }
                ok = Process32NextW(snapshot, &mut e);
            }
            let _ = CloseHandle(snapshot);
            loop {
                let n = map.len();
                for &(id, parent) in &edges {
                    if map.contains_key(&parent) {
                        map.entry(id).or_insert("WebView2 · помощник");
                    }
                }
                if n == map.len() {
                    break;
                }
            }
        }
    }
    map
}
#[derive(Clone, Copy)]
struct Times {
    birth: u64,
    ticks: u64,
    at: Instant,
}
fn cpu(prev: Times, next: Times, cores: usize) -> Option<f64> {
    if prev.birth != next.birth {
        return None;
    }
    let elapsed = next.at.checked_duration_since(prev.at)?.as_secs_f64();
    let delta = next.ticks.checked_sub(prev.ticks)?;
    (elapsed > 0.).then_some(delta as f64 / 100_000. / elapsed / cores as f64)
}
fn measure(pid: u32) -> (Option<usize>, Option<Times>) {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (None, None);
        };
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        let bytes =
            GetProcessMemoryInfo(handle, &mut mem, size_of::<PROCESS_MEMORY_COUNTERS>() as _)
                .ok()
                .map(|_| mem.WorkingSetSize);
        let [mut birth, mut exit, mut k, mut u] = [FILETIME::default(); 4];
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        let times = GetProcessTimes(handle, &mut birth, &mut exit, &mut k, &mut u)
            .ok()
            .map(|_| Times {
                birth: ticks(birth),
                ticks: ticks(k) + ticks(u),
                at: Instant::now(),
            });
        let _ = CloseHandle(handle);
        (bytes, times)
    }
}
struct Row {
    pid: u32,
    role: &'static str,
    mem: Option<usize>,
    load: Option<f64>,
}
#[derive(Default)]
pub struct Manager {
    pub h: HWND,
    prev: BTreeMap<u32, Times>,
    rows: Vec<Row>,
    scroll: [usize; 2],
    split: i32,
    actions: Vec<(RECT, u64, Action)>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Sleep,
    Wake,
    Load,
}
fn status(t: &crate::Tab, active: bool) -> (&'static str, Option<Action>) {
    if active {
        return ("Активная", None);
    }
    if t.creating || t.loading {
        return ("Загружается", None);
    }
    let Some(v) = &t.view else {
        return if t.url.is_empty() {
            ("Пустая", None)
        } else {
            ("Выгружена", Some(Action::Load))
        };
    };
    if t.protected || v.busy() {
        return ("Защищена", None);
    }
    match t.state {
        State::Low => ("Фоновая · LOW", Some(Action::Sleep)),
        State::Awake => ("Фоновая", Some(Action::Sleep)),
        State::Sleeping => ("Спящая", Some(Action::Wake)),
        State::Protected => ("Защищена", Some(Action::Sleep)),
        State::Checking | State::Rechecking | State::Suspending => ("Проверка…", None),
    }
}
fn percent(load: Option<f64>) -> String {
    load.map_or_else(|| "—".into(), |v| format!("{v:.2} %"))
}
fn mib(bytes: Option<usize>) -> String {
    bytes.map_or_else(|| "—".into(), |v| format!("{:.1} МиБ", v as f64 / 1048576.))
}
impl Manager {
    fn sample(&mut self, env: Option<&ICoreWebView2Environment>) {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let prev = std::mem::take(&mut self.prev);
        self.rows.clear();
        for (pid, role) in roles(env) {
            let (mem, times) = measure(pid);
            let load = times.and_then(|now| {
                self.prev.insert(pid, now);
                cpu(*prev.get(&pid)?, now, cores)
            });
            self.rows.push(Row {
                pid,
                role,
                mem,
                load,
            });
        }
    }
    fn draw(&mut self, tabs: &[crate::Tab], active: usize, pressure: &str) {
        self.actions.clear();
        draw_panel(self.h, |c, p, w, h| {
            let mem: Option<usize> = self.rows.iter().map(|r| r.mem).sum();
            let load: Option<f64> = self.rows.iter().map(|r| r.load).sum();
            let label =
                |x, y, width, s: &str| c.text(rect(x, y, width, 30), s, p.text, 13, 400, true);
            c.fill(rect(0, 0, w + 1, 60), p.bg, 0);
            c.text(
                rect(20, 0, w - 40, 60),
                &format!(
                    "RAM   {}       CPU   {}       {pressure}",
                    mib(mem),
                    percent(load)
                ),
                p.text,
                19,
                600,
                true,
            );
            let split = 60 + (h - 60) / 2;
            self.split = split * c.dpi / 96;
            let max_tabs = ((split - 100) / 34).max(0) as usize;
            let max_proc = ((h - split - 46) / 30).max(0) as usize;
            self.scroll[0] = self.scroll[0].min(tabs.len().saturating_sub(max_tabs));
            self.scroll[1] = self.scroll[1].min(self.rows.len().saturating_sub(max_proc));
            let heading =
                |x, y, width, s: &str| c.text(rect(x, y, width, 38), s, p.accent, 13, 600, true);
            let range = |s: usize, n: usize, len: usize| {
                format!("{}–{} из {}", s + 1, (s + n).min(len), len)
            };
            heading(
                20,
                60,
                w - 325,
                &format!("Вкладки    {}", range(self.scroll[0], max_tabs, tabs.len())),
            );
            heading(w - 298, 60, 146, "Состояние");
            for (i, t) in tabs.iter().enumerate().skip(self.scroll[0]).take(max_tabs) {
                let y = 98 + (i - self.scroll[0]) as i32 * 34;
                let (state, action) = status(t, i == active);
                label(20, y, w - 335, t.label());
                label(w - 298, y, 145, state);
                if let Some(action) = action {
                    let r = rect(w - 145, y, 125, 29);
                    c.fill(r, p.tint, 7);
                    let text = match action {
                        Action::Load => "Загрузить",
                        Action::Wake => "Пробудить",
                        Action::Sleep if t.state == State::Protected => "Перепроверить",
                        Action::Sleep => "Усыпить",
                    };
                    c.text(r, text, p.accent, 13, 600, false);
                    self.actions.push((c.scaled(r), t.id, action));
                }
            }
            c.fill(rect(0, split, w + 1, 38), p.bg, 0);
            heading(20, split, 70, "PID");
            heading(
                96,
                split,
                w - 340,
                &format!(
                    "Процессы    {}",
                    range(self.scroll[1], max_proc, self.rows.len())
                ),
            );
            heading(w - 232, split, 126, "Рабочий набор");
            heading(w - 95, split, 80, "CPU");
            for (i, r) in self
                .rows
                .iter()
                .skip(self.scroll[1])
                .take(max_proc)
                .enumerate()
            {
                let y = split + 40 + i as i32 * 30;
                label(20, y, 70, &r.pid.to_string());
                label(96, y, w - 340, r.role);
                label(w - 232, y, 126, &mib(r.mem));
                label(w - 95, y, 85, &percent(r.load));
            }
        });
    }
}
impl App {
    pub fn open_manager(&mut self) -> Result<()> {
        self.dismiss();
        unsafe {
            if let Some(m) = &self.manager {
                if IsIconic(m.h).as_bool() {
                    let _ = ShowWindow(m.h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(m.h);
                return Ok(());
            }
            let h = panel(self.ui.h, w!("Диспетчер ресурсов — AeroBrowser"), false)?;
            let dark = BOOL::from(DARK.get());
            let _ = DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as _,
                size_of::<BOOL>() as _,
            );
            let mut m = Manager {
                h,
                ..Default::default()
            };
            m.sample(self.env.as_ref());
            self.manager = Some(m);
            SetTimer(Some(h), 1, 1500, None);
            let _ = ShowWindow(h, SW_SHOW);
        }
        Ok(())
    }
    pub fn close_manager(&mut self) {
        if let Some(m) = self.manager.take() {
            unsafe {
                let _ = KillTimer(Some(m.h), 1);
                let _ = DestroyWindow(m.h);
            }
        }
    }
    pub fn manager_message(&mut self, msg: &MSG) -> Result<bool> {
        let Some(m) = self.manager.as_mut().filter(|m| m.h == msg.hwnd) else {
            return Ok(false);
        };
        match msg.message {
            WM_TIMER if msg.wParam.0 == 1 => {
                if unsafe { IsIconic(m.h).as_bool() } {
                    return Ok(true);
                }
                m.sample(self.env.as_ref())
            }
            WM_KEYDOWN if msg.wParam.0 == 27 => {
                self.close_manager();
                return Ok(true);
            }
            WM_MOUSEWHEEL => {
                let mut pt = msg.pt;
                unsafe {
                    let _ = ScreenToClient(m.h, &mut pt);
                }
                let offset = &mut m.scroll[usize::from(pt.y >= m.split)];
                *offset = offset.saturating_add_signed(if (msg.wParam.0 >> 16) as i16 > 0 {
                    -3
                } else {
                    3
                });
            }
            WM_LBUTTONUP => {
                let mut pt = msg.pt;
                unsafe {
                    let _ = ScreenToClient(m.h, &mut pt);
                }
                if let Some(&(_, id, action)) = m
                    .actions
                    .iter()
                    .find(|(r, ..)| unsafe { PtInRect(r, pt).as_bool() })
                    && let Some(i) = self.tabs.iter().position(|t| t.id == id)
                    && status(&self.tabs[i], i == self.active).1 == Some(action)
                {
                    match action {
                        Action::Sleep => self.manage(Some(id)),
                        Action::Wake => self.tabs[i].reset(),
                        Action::Load => self.select(i)?,
                    }
                    self.schedule();
                    self.paint();
                }
            }
            REDRAW => {}
            _ => return Ok(false),
        }
        if let Some(m) = &mut self.manager {
            m.draw(
                &self.tabs,
                self.active,
                self.memory.label(self.store.data.settings),
            )
        }
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_cpu_normalized_and_reused_pid() {
        let prev = Times {
            birth: 4,
            ticks: 20,
            at: Instant::now(),
        };
        let next = Times {
            ticks: 10_000_020,
            at: prev.at + std::time::Duration::from_secs(2),
            ..prev
        };
        assert_eq!(cpu(prev, next, 4), Some(12.5));
        assert_eq!(cpu(prev, Times { birth: 5, ..next }, 4), None);
    }
    #[test]
    fn manager_reads_current_process() {
        let (mem, times) = measure(std::process::id());
        assert!(mem.unwrap() > 0 && times.is_some());
        let tab = crate::Tab::new(1, ("https://a.test/".into(), "A".into()));
        assert_eq!(status(&tab, false).1, Some(Action::Load));
        assert_eq!(status(&tab, true).1, None);
    }
}
#[cfg(test)]
#[path = "feature_tests.rs"]
mod feature_tests;
