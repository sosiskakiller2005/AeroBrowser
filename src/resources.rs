use crate::{App, dispatch, settings::Settings};
use std::time::{Duration, Instant};
use webview2_com::{
    ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*, TrySuspendCompletedHandler,
};
use windows::{
    Win32::UI::WindowsAndMessaging::*,
    core::{Interface, w},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Awake,
    Low,
    Rechecking,
    Checking,
    Suspending,
    Sleeping,
    Protected,
}
fn delay(state: State, settings: Settings, elapsed: Duration) -> Option<Duration> {
    let secs = match state {
        State::Awake | State::Low => settings.sleep,
        State::Sleeping => settings.discard,
        _ => return None,
    };
    Some(Duration::from_secs(secs).saturating_sub(elapsed))
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Level {
    #[default]
    Normal,
    Elevated,
    Critical,
}
impl Level {
    fn next(self, used: u32) -> Self {
        if used >= 93 || (self == Self::Critical && used >= 88) {
            Self::Critical
        } else if used >= 85 || (self != Self::Normal && used >= 80) {
            Self::Elevated
        } else {
            Self::Normal
        }
    }
}
fn load() -> Option<u32> {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some(m.dwMemoryLoad)
}
const SEC: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Policy {
    level: Level,
    probe: Option<Instant>,
    critical_since: Option<Instant>,
    last_drop: Option<Instant>,
    // Only the isolated loopback benchmark can supply synthetic samples.
    simulated: Option<usize>,
}
fn local(t: &crate::Tab) -> bool {
    t.url.starts_with("http://127.0.0.1:") && t.url.ends_with("?bench")
}
impl Policy {
    #[cfg(test)]
    pub fn test_pressure(&mut self, used: u32) {
        self.sample(Instant::now(), Some(used));
    }
    pub fn new(tabs: &[crate::Tab], cfg: &mut Settings, measuring: bool) -> Self {
        let mut p = Self::default();
        if measuring && !tabs.is_empty() && tabs.iter().all(local) {
            match std::env::var("AEROBROWSER_BENCH_RAM").as_deref() {
                Ok("adaptive") => p.simulated = Some(tabs.len() / 2),
                Ok("low") => {
                    cfg.adaptive = false;
                    cfg.low = true
                }
                Ok("normal") => cfg.adaptive = false,
                _ => {}
            }
        }
        p
    }
    pub fn label(&self, cfg: Settings) -> &'static str {
        if !cfg.adaptive {
            return "По таймеру";
        }
        match self.level {
            Level::Normal => "Память в норме",
            Level::Elevated => "Мало памяти",
            Level::Critical => "Дефицит памяти",
        }
    }
    pub fn reset(&mut self) {
        self.level = Level::Normal;
        self.probe = None;
        self.critical_since = None;
        self.simulated = None;
    }
    fn sample(&mut self, now: Instant, used: Option<u32>) {
        self.level = used.map_or(Level::Normal, |u| self.level.next(u));
        if self.level == Level::Critical {
            self.critical_since.get_or_insert(now);
        } else {
            self.critical_since = None;
        }
        let interval = match self.level {
            Level::Normal => 30,
            Level::Elevated => 15,
            Level::Critical => 5,
        };
        self.probe = Some(
            now + if self.simulated.is_some() && self.level == Level::Critical {
                Duration::from_millis(300)
            } else {
                SEC * interval
            },
        );
    }
    fn refresh(&mut self, tabs: &[crate::Tab], now: Instant) {
        if self.simulated.is_some() && !tabs.iter().all(local) {
            self.reset();
        }
        if self.probe.is_some_and(|p| now < p) {
            return;
        }
        let used = match self.simulated {
            Some(limit) => Some(
                if tabs
                    .iter()
                    .filter(|t| t.view.is_none() && !t.creating && !t.requested)
                    .count()
                    < limit
                {
                    96
                } else {
                    86
                },
            ),
            None => load(),
        };
        self.sample(now, used);
    }
    fn delay(&self, t: &crate::Tab, cfg: Settings, now: Instant) -> Option<Duration> {
        let age = now.saturating_duration_since(t.since);
        let mut wait = delay(t.state, cfg, age)?;
        if t.state != State::Sleeping {
            if cfg.low
                && self.level == Level::Normal
                && t.state == State::Awake
                && !t.low_unavailable
            {
                wait = wait.min((SEC * 2).saturating_sub(age));
            }
            if self.level != Level::Normal {
                let grace = if self.simulated.is_some() {
                    SEC
                } else if self.level == Level::Critical {
                    SEC * 10
                } else {
                    SEC * 45
                };
                wait = wait.min(grace.saturating_sub(age));
            }
            return Some(wait);
        }
        let (grace, spacing) = if self.simulated.is_some() {
            (SEC * 2, Duration::from_millis(150))
        } else {
            (SEC * 20, SEC * 10)
        };
        if let Some(start) = self.critical_since {
            wait = wait.min(
                (start + grace)
                    .saturating_duration_since(now)
                    .max(grace.saturating_sub(age)),
            );
        }
        if let Some(last) = self.last_drop {
            wait = wait.max((last + spacing).saturating_duration_since(now));
        }
        Some(wait)
    }
}
impl crate::Tab {
    fn set_target(&self, target: COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL) -> bool {
        let Some(view) = &self.view else { return false };
        unsafe {
            view.web
                .cast::<ICoreWebView2_19>()
                .and_then(|api| api.SetMemoryUsageTargetLevel(target))
                .is_ok()
        }
    }
    pub fn normal_target(&mut self) -> bool {
        if self.state == State::Low {
            if !self.set_target(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL) {
                return false;
            }
            self.state = State::Awake;
        }
        true
    }
}
impl App {
    fn next_memory(&self, now: Instant) -> Option<(Duration, usize)> {
        let checking = self.tabs.iter().any(|t| t.state == State::Rechecking);
        let cfg = self.store.data.settings;
        self.tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                *i != self.active
                    && t.view.is_some()
                    && !t.protected
                    && !t.loading
                    && !t.pending_suspend
                    && !(checking && t.state == State::Sleeping)
            })
            .filter_map(|(i, t)| self.memory.delay(t, cfg, now).map(|d| (d, i)))
            .min_by_key(|&(d, i)| (d, self.tabs[i].state == State::Sleeping, self.tabs[i].since))
    }
    pub fn schedule(&mut self) {
        let now = Instant::now();
        let mut next = self.next_memory(now).map(|(d, _)| d);
        if next.is_none()
            && !self.tabs.iter().any(|t| {
                matches!(
                    t.state,
                    State::Checking | State::Rechecking | State::Suspending
                )
            })
        {
            self.memory.level = Level::Normal;
            self.memory.probe = None;
            self.memory.critical_since = None;
        }
        if self.store.data.settings.adaptive
            && let Some(d) = next
        {
            next = Some(
                d.min(
                    self.memory
                        .probe
                        .unwrap_or(now)
                        .saturating_duration_since(now),
                ),
            );
        }
        unsafe {
            let _ = KillTimer(Some(self.ui.h), 1);
            if let Some(d) = next {
                SetTimer(
                    Some(self.ui.h),
                    1,
                    d.as_millis().clamp(20, u32::MAX as u128) as u32,
                    None,
                );
            }
        }
    }
    pub fn manage(&mut self, manual: Option<u64>) {
        let cfg = self.store.data.settings;
        let now = Instant::now();
        let i = if let Some(id) = manual {
            let Some(i) = self.tabs.iter().position(|t| {
                t.id == id && matches!(t.state, State::Awake | State::Low | State::Protected)
            }) else {
                return;
            };
            i
        } else {
            if cfg.adaptive {
                self.memory.refresh(&self.tabs, now);
            }
            let Some((Duration::ZERO, i)) = self.next_memory(now) else {
                return;
            };
            i
        };
        let t = &mut self.tabs[i];
        if i == self.active || t.protected || t.loading || t.pending_suspend {
            return;
        }
        let Some(v) = &t.view else { return };
        if v.busy() {
            t.reset();
            if t.state != State::Low {
                t.state = State::Protected;
            }
            return;
        }
        if manual.is_none()
            && cfg.low
            && !t.low_unavailable
            && t.state == State::Awake
            && t.since.elapsed() < Duration::from_secs(cfg.sleep)
            && self.memory.level == Level::Normal
        {
            if t.set_target(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW) {
                t.state = State::Low;
            } else {
                t.low_unavailable = true;
            }
            return;
        }
        if !t.normal_target() {
            t.since = now;
            return;
        }
        let v = t.view.as_ref().unwrap();
        if manual.is_some() {
            t.since = now;
        }
        let discard = t.state == State::Sleeping;
        if discard {
            v.resume();
        }
        let (id, gen_id) = (t.id, t.generation);
        let checking = if discard {
            State::Rechecking
        } else {
            State::Checking
        };
        t.state = checking;
        let cb = ExecuteScriptCompletedHandler::create(Box::new(move |hr, value| {
            let safe = hr.is_ok() && value == "true";
            dispatch(move |app| {
                let selected = app.tabs[app.active].id;
                let Some(t) = app.find(id) else { return Ok(()) };
                if selected == id || t.generation != gen_id || t.state != checking {
                    return Ok(());
                }
                t.state = State::Protected;
                let Some(view) = &t.view else { return Ok(()) };
                if !safe || view.busy() || t.protected || t.loading {
                    return Ok(());
                }
                if discard {
                    t.site.invalidate_requests();
                    t.view.take();
                    t.state = State::Awake;
                    t.generation += 1;
                    t.since = Instant::now();
                    app.memory.last_drop = Some(t.since);
                    if app.memory.simulated.is_some() {
                        app.memory.probe = None;
                    }
                } else {
                    let api = view.web.cast::<ICoreWebView2_3>()?;
                    let done = TrySuspendCompletedHandler::create(Box::new(move |hr, ok| {
                        let success = hr.is_ok() && ok;
                        dispatch(move |app| {
                            let selected = app.tabs[app.active].id;
                            if let Some(t) = app.find(id) {
                                t.pending_suspend = false;
                                let current =
                                    t.generation == gen_id && t.state == State::Suspending;
                                let safe = current
                                    && id != selected
                                    && !t.loading
                                    && !t.protected
                                    && t.view.as_ref().is_some_and(|v| !v.busy());
                                if success
                                    && !safe
                                    && let Some(view) = &t.view
                                {
                                    view.resume()
                                }
                                if current {
                                    t.state = if success && safe {
                                        State::Sleeping
                                    } else {
                                        State::Protected
                                    };
                                }
                            }
                            Ok(())
                        });
                        Ok(())
                    }));
                    if unsafe { api.TrySuspend(&done) }.is_ok() {
                        t.pending_suspend = true;
                        t.state = State::Suspending
                    }
                }
                Ok(())
            });
            Ok(())
        }));
        if unsafe {
            v.web
                .ExecuteScript(w!("window.__aeroCanDiscard === true"), &cb)
        }
        .is_err()
        {
            t.state = State::Protected
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hysteresis_and_failure() {
        let mut p = Policy::default();
        let now = Instant::now();
        use Level::*;
        for (used, level) in [
            (84, Normal),
            (85, Elevated),
            (81, Elevated),
            (93, Critical),
            (88, Critical),
            (87, Elevated),
            (79, Normal),
        ] {
            p.sample(now, Some(used));
            assert_eq!(p.level, level);
        }
        p.sample(now, Some(98));
        p.sample(now, None);
        assert_eq!(p.level, Normal);
        assert_eq!(p.critical_since, None);
        assert!(load().is_some_and(|x| x <= 100));
    }
    #[test]
    fn pressure_requires_persistence_and_cooldown() {
        let mut p = Policy::default();
        let mut t = crate::Tab::new(0, Default::default());
        let cfg = Settings::default();
        let now = t.since;
        p.sample(now, Some(95));
        assert_eq!(p.delay(&t, cfg, now), Some(SEC * 10));
        t.state = State::Sleeping;
        p.sample(now + SEC * 10, Some(94));
        assert_eq!(p.delay(&t, cfg, now + SEC * 10), Some(SEC * 10));
        p.last_drop = Some(now + SEC * 20);
        assert_eq!(p.delay(&t, cfg, now + SEC * 21), Some(SEC * 9));
        p.sample(now + SEC * 22, Some(72));
        assert_eq!(p.delay(&t, cfg, now + SEC * 22), Some(SEC * 878));
    }
    #[test]
    fn deadlines() {
        let cfg = Settings::default();
        let elapsed = Duration::from_secs(130);
        assert_eq!(delay(State::Awake, cfg, elapsed), Some(Duration::ZERO));
        assert_eq!(
            delay(State::Sleeping, cfg, elapsed),
            Some(Duration::from_secs(770))
        );
        assert_eq!(delay(State::Protected, cfg, elapsed), None);
    }
}
