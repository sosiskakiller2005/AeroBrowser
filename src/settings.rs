use url::Url;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub passwords: bool,
    pub dark: bool,
    pub search: usize,
    pub adaptive: bool,
    pub low: bool,
    pub sleep: u64,
    pub discard: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            passwords: true,
            dark: false,
            search: 0,
            adaptive: true,
            low: false,
            sleep: 120,
            discard: 900,
        }
    }
}
pub const ENGINES: [(&str, &str); 4] = [
    ("DuckDuckGo", "https://duckduckgo.com/?q="),
    ("Google", "https://www.google.com/search?q="),
    ("Яндекс", "https://yandex.ru/search/?text="),
    ("Bing", "https://www.bing.com/search?q="),
];
pub fn allowed(s: &str) -> bool {
    s == "about:blank"
        || Url::parse(s).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
        })
}
impl Settings {
    pub fn resolve(&self, input: &str) -> Option<String> {
        let s = input.trim();
        if s.is_empty() {
            return None;
        }
        if allowed(s) {
            return Some(Url::parse(s).ok()?.into());
        }
        // Never send rejected credential-bearing URLs to the search provider.
        if s.contains("://")
            || s.split_once(':').is_some_and(|(scheme, _)| {
                ["file", "data", "javascript", "http", "https"]
                    .iter()
                    .any(|v| scheme.eq_ignore_ascii_case(v))
            })
        {
            return None;
        }
        if !s.contains(char::is_whitespace) {
            let host = s.split(['/', '?', '#']).next()?;
            if host.starts_with("localhost:")
                || host == "localhost"
                || host.starts_with('[')
                || host.contains('.')
            {
                let scheme = if host
                    .split(':')
                    .next()
                    .is_some_and(|h| matches!(h, "localhost" | "127.0.0.1"))
                    || host.starts_with("[::1]")
                {
                    "http"
                } else {
                    "https"
                };
                let raw = format!("{scheme}://{s}");
                if allowed(&raw) {
                    return Some(Url::parse(&raw).ok()?.into());
                }
            }
            if host.contains('@') {
                return None;
            }
        }
        let query: String = url::form_urlencoded::byte_serialize(s.as_bytes()).collect();
        Some(format!("{}{query}", ENGINES[self.search].1))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        let s = Settings::default();
        assert_eq!(s.resolve("example.org").unwrap(), "https://example.org/");
        assert_eq!(
            s.resolve("localhost:9000").unwrap(),
            "http://localhost:9000/"
        );
        assert!(s.resolve("a & б").unwrap().ends_with("a+%26+%D0%B1"));
        assert!(s.resolve("https://пример.рф").unwrap().contains("xn--"));
    }
    #[test]
    fn schemes() {
        for s in [
            "file:///C:/test",
            "javascript:alert(1)",
            "data:text/html,test",
            "https://example.org@bad.com/",
            "foo:bar",
        ] {
            assert!(!allowed(s))
        }
    }
}
