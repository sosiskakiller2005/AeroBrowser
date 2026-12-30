use crate::{App, Groups, Page, Tab};
use windows::{Win32::UI::WindowsAndMessaging::*, core::*};

pub const LIMIT: usize = 128 * 1024;
#[derive(Debug, Default, PartialEq)]
pub struct Launch {
    pub urls: Vec<String>,
    group: Option<String>,
    collapsed: bool,
}
fn valid_url(s: &str) -> bool {
    s.len() <= 32768
        && !s.chars().any(|c| c.is_control() || matches!(c, '"' | '\\'))
        && s.trim() == s
        && s.split_once("://").is_some_and(|(scheme, tail)| {
            (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
                && !tail.starts_with(['/', '?', '#'])
                && !tail
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .contains('@')
        })
        && crate::settings::allowed(s)
}
impl Launch {
    pub fn parse(args: Vec<String>) -> Option<Self> {
        if args.first().is_some_and(|a| a == "--open-url") {
            if args.len() != 2 {
                return None;
            }
            return Self::checked(vec![args[1].clone()], None, false);
        }
        let mut req = Self::default();
        for arg in args {
            if let Some(name) = arg.strip_prefix("--group=") {
                if req.group.is_some() {
                    return None;
                }
                req.group = Some(name.trim().chars().take(48).collect());
            } else if arg == "--collapsed" {
                req.collapsed = true
            } else {
                req.urls.push(arg)
            }
        }
        Self::checked(req.urls, req.group, req.collapsed)
    }
    fn checked(urls: Vec<String>, group: Option<String>, collapsed: bool) -> Option<Self> {
        if urls.len() > 128
            || !urls.iter().all(|u| valid_url(u))
            || group.as_ref().is_some_and(|s| {
                urls.is_empty()
                    || s.trim().is_empty()
                    || s.chars().count() > 48
                    || s.chars().any(char::is_control)
            })
            || (collapsed && group.is_none())
        {
            return None;
        }
        Some(Self {
            urls,
            group,
            collapsed,
        })
    }
    // Only structured link data crosses the pipe. No command-line parser on receipt.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let bytes = serde_json::to_vec(&(&self.urls, &self.group, self.collapsed)).ok()?;
        (bytes.len() <= LIMIT).then_some(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > LIMIT {
            return None;
        }
        let (urls, group, collapsed) = serde_json::from_slice(bytes).ok()?;
        Self::checked(urls, group, collapsed)
    }
    pub fn pages(self, groups: &mut Groups) -> Vec<Page> {
        let id = self.group.map(|name| {
            let g = groups.create(name, 0);
            groups.open.last_mut().unwrap().collapsed = self.collapsed;
            g
        });
        self.urls
            .into_iter()
            .map(|u| {
                let mut p = Page::new((u, String::new()));
                p.group = id;
                p
            })
            .collect()
    }
}
impl App {
    pub fn receive_launch(&mut self, launch: Launch) -> Result<()> {
        self.close_menu();
        self.hide_zoom();
        self.dismiss();
        let h = self.ui.h;
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            if !SetForegroundWindow(h).as_bool() && GetForegroundWindow() != h {
                let _ = FlashWindow(h, true);
            }
        }
        if launch.urls.is_empty() {
            return Ok(());
        }
        let first = self.tabs.len();
        self.ui.transition();
        for mut page in launch.pages(&mut self.groups) {
            page.zoom = self.store.data.zoom.factor(&page.entry.0);
            self.tabs.push(Tab::restore(self.next_id, page));
            self.next_id += 1;
        }
        self.select(first)?;
        for i in first + 1..self.tabs.len() {
            self.ensure(i)?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheme_and_argument_boundaries() {
        for value in [
            "javascript:alert(1)",
            "file:///test",
            "--register",
            "--unregister",
            "about:blank",
            "http://name:pw@test.test/",
            "https://@a.test",
            "https:///example.org",
            "https://a.test/\" --register",
            "http://a\\b",
            "https://a.test/\n",
        ] {
            assert!(Launch::parse(vec!["--open-url".into(), value.into()]).is_none());
            let bytes = serde_json::to_vec(&(vec![value], None::<String>, false)).unwrap();
            assert!(Launch::decode(&bytes).is_none());
        }
        assert!(
            Launch::parse(vec![
                "--open-url".into(),
                "https://a.test/".into(),
                "--unregister".into()
            ])
            .is_none()
        );
        assert!(Launch::decode(&vec![0; LIMIT + 1]).is_none());
        assert!(Launch::decode(b"{}").is_none());
    }
    #[test]
    fn ordered_unicode_urls() {
        let req = Launch::parse(vec![
            "--group=Тест".into(),
            "--collapsed".into(),
            "HTTPS://пример.рф/a?x=1&b=2#q".into(),
            "http://127.0.0.1:8000/x%20y".into(),
        ])
        .unwrap();
        assert_eq!(Launch::decode(&req.encode().unwrap()).unwrap(), req);
        let mut groups = Groups::default();
        let pages = req.pages(&mut groups);
        assert!(groups.open[0].collapsed);
        assert_eq!(pages[0].group, pages[1].group);
        assert!(pages[0].entry.0.contains("пример"));
        assert!(Launch::parse(vec![]).unwrap().urls.is_empty());
    }
}
