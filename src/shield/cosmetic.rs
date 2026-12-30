use super::{COSMETIC, STYLE_TIMER, host, lists::Rules};
use crate::{App, Tab, dispatch, resources::State};
use webview2_com::ExecuteScriptCompletedHandler;
use windows::{Win32::UI::WindowsAndMessaging::SetTimer, core::HSTRING};

fn exempt(patterns: &str, url: &str) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let Ok(u) = url::Url::parse(url) else {
        return true;
    };
    let Some(domain) = u.host_str() else {
        return true;
    };
    // ABP @@||host^, @@||host/path and @@||host/path| forms in RuAdList.
    patterns.lines().any(|pattern| {
        let (name, tail) = pattern.split_once('/').unwrap_or((pattern, ""));
        let name = name.trim_end_matches('^');
        if !domain.eq_ignore_ascii_case(name)
            && !domain.strip_suffix(name).is_some_and(|s| s.ends_with('.'))
        {
            return false;
        }
        let path = u[url::Position::BeforePath..].trim_start_matches('/');
        if let Some(exact) = tail.strip_suffix('|') {
            path == exact
        } else {
            path.starts_with(tail)
        }
    })
}

fn safe(selector: &str) -> bool {
    !selector.is_empty()
        && selector.len() <= 512
        && !selector.contains(['{', '}', '@', ';', '\\'])
        && !selector.contains("/*")
        && !selector.chars().any(char::is_control)
        && !selector.to_ascii_lowercase().contains(":has(")
        && !selector.to_ascii_lowercase().contains("url(")
}
fn stylesheet(rules: &Rules, url: &str, classes: &[String], ids: &[String]) -> String {
    if exempt(&rules.elemhide, url) {
        return String::new();
    }
    let mut res = rules.url_cosmetic_resources(url);
    if !res.generichide {
        res.hide_selectors
            .extend(rules.hidden_class_id_selectors(classes, ids, &res.exceptions));
    }
    // Never use procedural_actions, injected_script, or CSS declarations from lists.
    let mut css = String::new();
    let mut selectors = res.hide_selectors.into_iter().collect::<Vec<_>>();
    selectors.sort_unstable();
    for selector in selectors {
        if !safe(&selector) || res.exceptions.contains(&selector) {
            continue;
        }
        if css.len() + selector.len() + 32 > 128 * 1024 {
            break;
        }
        css.push_str(&selector);
        css.push_str("{display:none!important}\n");
    }
    css
}
fn install(t: &mut Tab, css: &str) {
    let Some(view) = &t.view else { return };
    use std::hash::{DefaultHasher, Hasher};
    let mut digest = DefaultHasher::new();
    digest.write(css.as_bytes());
    let args = serde_json::to_string(&(&t.url, css, digest.finish().to_string())).unwrap();
    let script = format!("{}(...{})", include_str!("style.js").trim(), args);
    let epoch = t.style_epoch;
    let id = t.id;
    t.styled = !css.is_empty();
    let done = ExecuteScriptCompletedHandler::create(Box::new(move |hr, result| {
        if hr.is_ok()
            && let Ok(count) = result.parse::<u32>()
        {
            dispatch(move |app| {
                if let Some(tab) = app.find(id)
                    && tab.style_epoch == epoch
                {
                    tab.traffic.css_rules.set(count);
                }
                Ok(())
            });
        }
        Ok(())
    }));
    unsafe {
        let _ = view.web.ExecuteScript(&HSTRING::from(script), &done);
    }
}
impl App {
    pub(super) fn refresh_styles(&mut self) {
        let ids = self
            .tabs
            .iter()
            .filter(|t| t.view.is_some())
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in ids {
            self.apply_style(id)
        }
    }
    pub fn schedule_style(&self, id: u64) {
        if self.store.data.protection.selected() & COSMETIC != 0 {
            // Coalesce history updates. The window kills this one-shot timer before dispatch.
            unsafe {
                SetTimer(Some(self.ui.h), STYLE_TIMER + id as usize, 1500, None);
            }
        }
    }
    pub fn apply_style(&mut self, id: u64) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let Some(view) = &t.view else { return };
        t.style_epoch += 1;
        if matches!(
            t.state,
            State::Sleeping | State::Suspending | State::Checking | State::Rechecking
        ) {
            t.style_dirty = true;
            return;
        }
        t.style_dirty = false;
        if self.store.data.protection.selected() & COSMETIC == 0
            || !host(&t.url).is_some_and(|h| self.shield.shared.active(&h))
        {
            if t.styled {
                install(t, "");
            }
            return;
        }
        let epoch = t.style_epoch;
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |hr, result| {
            if hr.is_err() || result.len() > 128 * 1024 || result == "null" {
                return Ok(());
            }
            dispatch(move |app| {
                let Some(t) = app
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == id && t.style_epoch == epoch && t.view.is_some())
                else {
                    return Ok(());
                };
                if matches!(
                    t.state,
                    State::Sleeping | State::Suspending | State::Checking | State::Rechecking
                ) {
                    t.style_dirty = true;
                    return Ok(());
                }
                let Ok((classes, ids)) =
                    serde_json::from_str::<(Vec<String>, Vec<String>)>(&result)
                else {
                    return Ok(());
                };
                if classes.len() > 2048 || ids.len() > 2048 {
                    return Ok(());
                }
                let css = {
                    let engine = app.shield.shared.engine.borrow();
                    let Some(rules) = engine.as_ref() else {
                        return Ok(());
                    };
                    stylesheet(rules, &t.url, &classes, &ids)
                };
                if !css.is_empty() || t.styled {
                    install(t, &css);
                }
                Ok(())
            });
            Ok(())
        }));
        unsafe {
            let _ = view
                .web
                .ExecuteScript(&HSTRING::from(include_str!("scan.js")), &done);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::shield::lists::compile;
    #[test]
    fn cosmetic_scope_and_exceptions() {
        let rules=compile(&["##.promo\nnews.example##.slot\nnews.example#@#.promo\n@@||clear.example^$generichide\n@@||blank.example/path$elemhide\nblank.example##.ad\nnews.example##+js(noop)".into(),String::new(),String::new()],9);
        let css = |url| stylesheet(&rules, url, &["promo".into()], &[]);
        assert!(css("https://other.example/").contains(".promo{"));
        let news = css("https://news.example/");
        assert!(news.contains(".slot{"));
        assert!(!news.contains(".promo") && !news.contains("+js"));
        assert!(css("https://clear.example/").is_empty());
        assert!(css("https://blank.example/path").is_empty());
        assert!(css("https://notblank.example/path").contains(".promo"));
        assert!(!css("https://blank.example/other").is_empty());
    }
    #[test]
    fn bundled_lists_and_exceptions() {
        let lists = [
            include_str!("../../filters/easylist.txt").to_owned(),
            String::new(),
            include_str!("../../filters/ruadlist.txt").to_owned(),
        ];
        let rules = compile(&lists, 5 | COSMETIC);
        let css = |url| {
            stylesheet(
                &rules,
                url,
                &["ad-slot".into(), "bottom_serial_reklama".into()],
                &["ad_banner".into()],
            )
        };
        let local = css("http://127.0.0.2:18985/test");
        assert!(
            local.contains(".ad-slot{")
                && local.contains("#ad_banner{")
                && local.contains(".bottom_serial_reklama{")
        );
        assert!(!css("http://127.0.0.1:18985/test").contains(".ad-slot{"));
        assert!(css("https://ivbt.ru/").is_empty());
    }
    #[test]
    fn reject_declarations_and_expensive_selectors() {
        for value in [
            "div{color:red}",
            ".x;@import 'bad'",
            ".x/*",
            "body:has(.x)",
            ".x\\7b",
            "url(http://example.com)",
        ] {
            assert!(!safe(value));
        }
        assert!(safe("article > [data-kind='sponsor']:empty"));
    }
}
