use crate::{storage::Entry, tabs::Tab};

pub const COLORS: [(&str, u32, u32); 7] = [
    ("Бирюзовый", 0x00796d, 0x65dbc8),
    ("Синий", 0x2563c4, 0x89b9ff),
    ("Фиолетовый", 0x7942bc, 0xc3a3ff),
    ("Розовый", 0xb52966, 0xff99c4),
    ("Оранжевый", 0xad5100, 0xffad6a),
    ("Зелёный", 0x39772a, 0x9bd786),
    ("Серый", 0x55667b, 0xaab7c8),
];
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub entry: Entry,
    pub group: Option<i64>,
    pub zoom: f64,
    pub protected: bool,
}
impl Page {
    pub fn new(entry: Entry) -> Self {
        Self {
            entry,
            group: None,
            zoom: 1.,
            protected: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub color: usize,
    pub collapsed: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub group: Group,
    pub pages: std::sync::Arc<[Page]>,
    pub pos: usize,
    pub selected: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    pub page: Page,
    pub pos: usize,
    pub within: usize,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Groups {
    pub open: Vec<Group>,
    pub saved: Vec<Saved>,
    pub closed: Vec<Closed>,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Session {
    pub tabs: Vec<Page>,
    pub active: usize,
    pub groups: Groups,
}

impl Session {
    pub fn capture(tabs: &[Tab], active: usize, groups: &Groups) -> Self {
        Self {
            tabs: tabs.iter().map(Tab::page).collect(),
            active,
            groups: groups.clone(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    At(u64, bool),
    Group(i64),
    Outside,
}
/// Plain tabs and restored groups must never split another group into two runs.
fn boundary(tabs: &[Tab], pos: usize) -> usize {
    let mut i = pos.min(tabs.len());
    while i > 0 && i < tabs.len() && tabs[i].group.is_some() && tabs[i].group == tabs[i - 1].group {
        i += 1
    }
    i
}
impl Groups {
    pub fn get(&self, id: i64) -> Option<&Group> {
        self.open.iter().find(|g| g.id == id)
    }
    pub fn create(&mut self, name: String, color: usize) -> i64 {
        let id = self
            .open
            .iter()
            .map(|g| g.id)
            .chain(self.saved.iter().map(|s| s.group.id))
            .chain(self.closed.iter().filter_map(|s| s.page.group))
            .max()
            .unwrap_or(0)
            + 1;
        self.open.push(Group {
            id,
            name,
            color,
            collapsed: false,
        });
        id
    }
    pub fn prune(&mut self, tabs: &[Tab]) {
        self.open
            .retain(|g| tabs.iter().any(|t| t.group == Some(g.id)));
    }
    pub fn move_tab(&mut self, tabs: &mut Vec<Tab>, id: u64, to: Target) {
        let Some(i) = tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let (group, mut pos) = match to {
            Target::At(other, after) => {
                if other == id {
                    return;
                }
                let Some(j) = tabs.iter().position(|t| t.id == other) else {
                    return;
                };
                (tabs[j].group, j + usize::from(after))
            }
            Target::Group(g) if self.get(g).is_some() => {
                let end = tabs
                    .iter()
                    .rposition(|t| t.group == Some(g))
                    .map(|n| n + 1)
                    .unwrap_or_else(|| boundary(tabs, i));
                (Some(g), end)
            }
            Target::Group(_) => return,
            Target::Outside => (None, tabs.len()),
        };
        let mut tab = tabs.remove(i);
        if i < pos {
            pos -= 1
        }
        tab.group = group;
        tabs.insert(pos, tab);
        self.prune(tabs);
    }
    pub fn ungroup(&mut self, tabs: &mut [Tab], id: i64) {
        for t in tabs.iter_mut().filter(|t| t.group == Some(id)) {
            t.group = None;
        }
        self.prune(tabs);
    }
    pub fn remember(&mut self, tabs: &[Tab], pos: usize) {
        let page = tabs[pos].page();
        let within = tabs[..pos].iter().filter(|t| t.group == page.group).count();
        if self.closed.len() >= 32 {
            self.closed.remove(0);
        }
        self.closed.push(Closed { page, pos, within })
    }
    pub fn reopen(&mut self, tabs: &mut Vec<Tab>, new_id: u64) -> Option<usize> {
        let Closed {
            mut page,
            pos,
            within,
        } = self.closed.pop()?;
        let index = if let Some(g) = page.group
            && let Some(start) = tabs.iter().position(|t| t.group == Some(g))
        {
            start
                + within.min(
                    tabs[start..]
                        .iter()
                        .take_while(|t| t.group == Some(g))
                        .count(),
                )
        } else {
            page.group = None;
            boundary(tabs, pos)
        };
        tabs.insert(index, Tab::restore(new_id, page));
        Some(index)
    }
    pub fn archive(&mut self, tabs: &mut Vec<Tab>, id: i64, active: usize) -> Option<usize> {
        let gi = self.open.iter().position(|g| g.id == id)?;
        let pos = tabs.iter().position(|t| t.group == Some(id))?;
        let pages: Vec<_> = tabs
            .iter()
            .filter(|t| t.group == Some(id))
            .map(Tab::page)
            .collect();
        let selected = active
            .checked_sub(pos)
            .filter(|&n| n < pages.len())
            .unwrap_or(0);
        self.saved.push(Saved {
            group: self.open.remove(gi),
            pages: pages.into(),
            pos,
            selected,
        });
        tabs.retain(|t| t.group != Some(id));
        Some(pos)
    }
    pub fn restore(&mut self, tabs: &mut Vec<Tab>, id: i64, next: &mut u64) -> Option<usize> {
        let i = self
            .saved
            .iter()
            .position(|s| s.group.id == id && !s.pages.is_empty())?;
        let Saved {
            group,
            pages,
            pos,
            selected,
        } = self.saved.remove(i);
        let start = boundary(tabs, pos);
        let index = start + selected.min(pages.len() - 1);
        self.open.push(group);
        tabs.splice(
            start..start,
            pages.iter().cloned().map(|p| {
                let t = Tab::restore(*next, p);
                *next += 1;
                t
            }),
        );
        Some(index)
    }
}
