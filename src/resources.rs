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
    Checking,
    Suspending,
    Sleeping,
    Protected,
}
fn delay(state: State, settings: Settings, elapsed: Duration) -> Option<Duration> {
    let secs = match state {
        State::Awake => settings.sleep,
        State::Sleeping => settings.discard,
        _ => return None,
    };
    Some(Duration::from_secs(secs).saturating_sub(elapsed))
}
impl App {
    pub fn schedule(&self) {
        unsafe {
            let _ = KillTimer(Some(self.ui.h), 1);
            let next = self
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    *i != self.active && t.view.is_some() && !t.protected && !t.loading
                })
                .filter_map(|(_, t)| delay(t.state, self.store.data.settings, t.since.elapsed()))
                .min();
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
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if i == self.active
                || t.protected
                || t.loading
                || match manual {
                    Some(id) => t.id != id || !matches!(t.state, State::Awake | State::Protected),
                    None => delay(t.state, cfg, t.since.elapsed()) != Some(Duration::ZERO),
                }
            {
                continue;
            }
            let Some(v) = &t.view else { continue };
            if v.busy() {
                t.state = State::Protected;
                continue;
            }
            if manual.is_some() {
                t.since = Instant::now();
            }
            let discard = t.state == State::Sleeping;
            if discard {
                v.resume()
            }
            let (id, gen_id) = (t.id, t.generation);
            t.state = State::Checking;
            let cb = ExecuteScriptCompletedHandler::create(Box::new(move |hr, value| {
                let safe = hr.is_ok() && value == "true";
                dispatch(move |app| {
                    let selected = app.tabs[app.active].id;
                    let Some(t) = app.find(id) else { return Ok(()) };
                    if selected == id || t.generation != gen_id || t.state != State::Checking {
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
                        t.since = Instant::now();
                    } else {
                        let api = view.web.cast::<ICoreWebView2_3>()?;
                        let done = TrySuspendCompletedHandler::create(Box::new(move |hr, ok| {
                            let success = hr.is_ok() && ok;
                            dispatch(move |app| {
                                if let Some(t) = app.find(id) {
                                    let current =
                                        t.generation == gen_id && t.state == State::Suspending;
                                    let safe = current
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
}
#[cfg(test)]
mod tests {
    use super::*;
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
