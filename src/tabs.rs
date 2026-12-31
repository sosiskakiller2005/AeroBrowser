use crate::{engine::View, resources::State, storage::Entry};
use std::time::Instant;

pub struct Tab {
    pub preview: bool,
    pub pin: Option<crate::groups::Pin>,
    pub style_epoch: u64,
    pub style_dirty: bool,
    pub styled: bool,
    pub traffic: std::rc::Rc<crate::shield::Traffic>,
    pub site: crate::favicon::Site,
    pub group: Option<i64>,
    pub popup: Option<crate::engine::Popup>,
    pub id: u64,
    pub url: String,
    pub title: String,
    pub view: Option<View>,
    pub creating: bool,
    pub requested: bool,
    pub since: Instant,
    pub state: State,
    pub low_unavailable: bool,
    pub pending_suspend: bool,
    pub generation: u64,
    pub loading: bool,
    pub protected: bool,
    pub zoom: f64,
}
impl Tab {
    pub fn restore(id: u64, page: crate::groups::Page) -> Self {
        let mut tab = Self::new(id, page.entry);
        tab.pin = page.pin;
        tab.group = page.group;
        tab.zoom = page.zoom;
        tab.protected = page.protected;
        tab
    }
    pub fn page(&self) -> crate::groups::Page {
        crate::groups::Page {
            entry: crate::storage::for_disk(self.entry()),
            group: self.group,
            pin: self.pin,
            zoom: self.zoom,
            protected: self.protected,
        }
    }
    pub fn new(id: u64, (url, title): Entry) -> Self {
        Self {
            preview: false,
            style_epoch: 0,
            style_dirty: false,
            styled: false,
            traffic: Default::default(),
            site: Default::default(),
            group: None,
            pin: None,
            popup: None,
            id,
            url,
            title,
            view: None,
            creating: false,
            requested: false,
            since: Instant::now(),
            state: State::Awake,
            low_unavailable: false,
            pending_suspend: false,
            generation: 0,
            loading: false,
            protected: false,
            zoom: crate::zoom::DEFAULT,
        }
    }
    pub fn entry(&self) -> Entry {
        (self.url.clone(), self.title.clone())
    }
    pub fn label(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if self.url.is_empty() {
            "Новая вкладка"
        } else {
            &self.url
        }
    }
    pub fn reset(&mut self) {
        self.generation += 1;
        self.since = Instant::now();
        if !self.normal_target() {
            return;
        }
        if matches!(self.state, State::Sleeping | State::Suspending)
            && let Some(v) = &self.view
        {
            v.resume()
        }
        self.state = State::Awake;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_is_lazy() {
        let mut t = Tab::new(1, ("https://example.org".into(), "Example".into()));
        assert!(t.view.is_none() && !t.creating);
        t.state = State::Sleeping;
        t.reset();
        assert_eq!(t.state, State::Awake);
        assert_eq!(t.generation, 1);
    }
}
