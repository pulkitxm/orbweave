use crate::ids::{new_id, now_ms};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Theme {
    pub color: String,
    #[serde(default)]
    pub accent: Option<String>,
}

impl Default for Theme {
    fn default() -> Self {
        Self { color: "#7c6cf2".into(), accent: Some("#f26c9c".into()) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tab {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub pinned_url: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "unit_zoom")]
    pub zoom: f64,
    #[serde(default)]
    pub scroll_y: f64,
    pub created_ms: i64,
    pub last_active_ms: i64,
}

fn unit_zoom() -> f64 {
    1.0
}

impl Tab {
    pub fn new(url: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: new_id("t"),
            url: url.into(),
            title: String::new(),
            favicon: None,
            pinned_url: None,
            owner: None,
            background: false,
            muted: false,
            zoom: 1.0,
            scroll_y: 0.0,
            created_ms: now,
            last_active_ms: now,
        }
    }

    pub fn display_title(&self) -> &str {
        if self.title.is_empty() { &self.url } else { &self.title }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Tab(Tab),
    Folder(Folder),
}

impl Node {
    pub fn id(&self) -> &str {
        match self {
            Node::Tab(t) => &t.id,
            Node::Folder(f) => &f.id,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Pinned,
    Today,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(flatten)]
    pub policy: crate::space_policy::SpacePolicy,
    pub store_key: String,
    #[serde(default)]
    pub pinned: Vec<Node>,
    #[serde(default)]
    pub today: Vec<Node>,
    #[serde(default)]
    pub active_tab: Option<String>,
}

impl Space {
    pub fn new(name: impl Into<String>, icon: impl Into<String>) -> Self {
        Self {
            id: new_id("s"),
            name: name.into(),
            icon: icon.into(),
            theme: Theme::default(),
            ephemeral: false,
            policy: crate::space_policy::SpacePolicy::default(),
            store_key: uuid_like(),
            pinned: Vec::new(),
            today: Vec::new(),
            active_tab: None,
        }
    }

    pub fn section(&self, section: Section) -> &Vec<Node> {
        match section {
            Section::Pinned => &self.pinned,
            Section::Today => &self.today,
        }
    }

    pub fn section_mut(&mut self, section: Section) -> &mut Vec<Node> {
        match section {
            Section::Pinned => &mut self.pinned,
            Section::Today => &mut self.today,
        }
    }

    pub fn tabs(&self) -> Vec<&Tab> {
        let mut out = Vec::new();
        collect_tabs(&self.pinned, &mut out);
        collect_tabs(&self.today, &mut out);
        out
    }

    pub fn tab(&self, id: &str) -> Option<&Tab> {
        find_tab(&self.pinned, id).or_else(|| find_tab(&self.today, id))
    }

    pub fn tab_mut(&mut self, id: &str) -> Option<&mut Tab> {
        if find_tab(&self.pinned, id).is_some() { find_tab_mut(&mut self.pinned, id) } else { find_tab_mut(&mut self.today, id) }
    }

    pub fn locate(&self, id: &str) -> Option<(Section, Option<String>)> {
        for section in [Section::Pinned, Section::Today] {
            if let Some(parent) = locate_in(self.section(section), id, None) {
                return Some((section, parent));
            }
        }
        None
    }

    pub fn folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        if find_folder(&self.pinned, id).is_some() { find_folder_mut(&mut self.pinned, id) } else { find_folder_mut(&mut self.today, id) }
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        find_folder(&self.pinned, id).or_else(|| find_folder(&self.today, id))
    }

    pub fn take(&mut self, id: &str) -> Option<Node> {
        take_from(&mut self.pinned, id).or_else(|| take_from(&mut self.today, id))
    }

    pub fn insert(&mut self, node: Node, section: Section, folder: Option<&str>, index: Option<usize>) -> bool {
        let list = match folder {
            Some(fid) => match self.folder_mut(fid) {
                Some(f) => &mut f.children,
                None => return false,
            },
            None => self.section_mut(section),
        };
        let at = index.unwrap_or(list.len()).min(list.len());
        list.insert(at, node);
        true
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        matches!(self.locate(id), Some((Section::Pinned, _)))
    }
}

fn uuid_like() -> String {
    let mut bytes = [0u8; 16];
    orbweave_sys::random_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    orbweave_sys::hash::hex(&bytes)
}

pub fn store_key_bytes(key: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, chunk) in key.as_bytes().chunks(2).take(16).enumerate() {
        let s = std::str::from_utf8(chunk).unwrap_or("00");
        out[i] = u8::from_str_radix(s, 16).unwrap_or(0);
    }
    out
}

fn collect_tabs<'a>(nodes: &'a [Node], out: &mut Vec<&'a Tab>) {
    for n in nodes {
        match n {
            Node::Tab(t) => out.push(t),
            Node::Folder(f) => collect_tabs(&f.children, out),
        }
    }
}

fn find_tab<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Tab> {
    for n in nodes {
        match n {
            Node::Tab(t) if t.id == id => return Some(t),
            Node::Folder(f) => {
                if let Some(t) = find_tab(&f.children, id) {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_tab_mut<'a>(nodes: &'a mut [Node], id: &str) -> Option<&'a mut Tab> {
    for n in nodes {
        match n {
            Node::Tab(t) if t.id == id => return Some(t),
            Node::Folder(f) => {
                if let Some(t) = find_tab_mut(&mut f.children, id) {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_folder<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Folder> {
    for n in nodes {
        if let Node::Folder(f) = n {
            if f.id == id {
                return Some(f);
            }
            if let Some(found) = find_folder(&f.children, id) {
                return Some(found);
            }
        }
    }
    None
}

fn find_folder_mut<'a>(nodes: &'a mut [Node], id: &str) -> Option<&'a mut Folder> {
    for n in nodes {
        if let Node::Folder(f) = n {
            if f.id == id {
                return Some(f);
            }
            if let Some(found) = find_folder_mut(&mut f.children, id) {
                return Some(found);
            }
        }
    }
    None
}

fn locate_in(nodes: &[Node], id: &str, parent: Option<&str>) -> Option<Option<String>> {
    for n in nodes {
        if n.id() == id {
            return Some(parent.map(str::to_owned));
        }
        if let Node::Folder(f) = n
            && let Some(found) = locate_in(&f.children, id, Some(&f.id))
        {
            return Some(found);
        }
    }
    None
}

fn take_from(nodes: &mut Vec<Node>, id: &str) -> Option<Node> {
    if let Some(pos) = nodes.iter().position(|n| n.id() == id) {
        return Some(nodes.remove(pos));
    }
    for n in nodes.iter_mut() {
        if let Node::Folder(f) = n
            && let Some(found) = take_from(&mut f.children, id)
        {
            return Some(found);
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Favorite {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub favicon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchivedTab {
    pub url: String,
    pub title: String,
    pub space_id: String,
    pub archived_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClosedTab {
    pub tab: Tab,
    pub space_id: String,
    pub section: Section,
    pub folder: Option<String>,
    pub closed_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct State {
    pub version: u32,
    pub spaces: Vec<Space>,
    pub active_space: String,
    #[serde(default)]
    pub favorites: Vec<Favorite>,
    #[serde(default)]
    pub archive: Vec<ArchivedTab>,
    #[serde(default, skip_serializing)]
    pub closed: Vec<ClosedTab>,
}

impl Default for State {
    fn default() -> Self {
        let mut personal = Space::new("Personal", "◆");
        personal.theme = Theme { color: "#7c6cf2".into(), accent: Some("#f26c9c".into()) };
        let mut work = Space::new("Work", "●");
        work.theme = Theme { color: "#2f9e8f".into(), accent: Some("#5ab0f0".into()) };
        let active = personal.id.clone();
        Self {
            version: 1,
            spaces: vec![personal, work],
            active_space: active,
            favorites: Vec::new(),
            archive: Vec::new(),
            closed: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabLocation {
    pub space_id: String,
    pub section: Section,
    pub folder: Option<String>,
}

const CLOSED_LIMIT: usize = 50;
const ARCHIVE_LIMIT: usize = 2000;

impl State {
    pub fn space(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id || s.name.eq_ignore_ascii_case(id))
    }

    pub fn space_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id || s.name.eq_ignore_ascii_case(id))
    }

    pub fn active(&self) -> &Space {
        self.space(&self.active_space).unwrap_or(&self.spaces[0])
    }

    pub fn active_mut(&mut self) -> &mut Space {
        let id = self.active_space.clone();
        let idx = self.spaces.iter().position(|s| s.id == id).unwrap_or(0);
        &mut self.spaces[idx]
    }

    pub fn find_tab(&self, tab_id: &str) -> Option<(&Space, &Tab)> {
        self.spaces.iter().find_map(|s| s.tab(tab_id).map(|t| (s, t)))
    }

    pub fn find_tab_mut(&mut self, tab_id: &str) -> Option<&mut Tab> {
        self.spaces.iter_mut().find_map(|s| s.tab_mut(tab_id))
    }

    pub fn space_of(&self, node_id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.locate(node_id).is_some())
    }

    pub fn location(&self, node_id: &str) -> Option<TabLocation> {
        self.spaces.iter().find_map(|s| s.locate(node_id).map(|(section, folder)| TabLocation { space_id: s.id.clone(), section, folder }))
    }

    pub fn all_tabs(&self) -> Vec<(&Space, &Tab)> {
        self.spaces.iter().flat_map(|s| s.tabs().into_iter().map(move |t| (s, t))).collect()
    }

    pub fn add_space(&mut self, name: &str, icon: &str) -> String {
        let mut space = Space::new(name, icon);
        let palette = [
            ("#7c6cf2", "#f26c9c"),
            ("#2f9e8f", "#5ab0f0"),
            ("#e0803a", "#f2c84b"),
            ("#3a7be0", "#8a5cf2"),
            ("#d94c6a", "#f28c5c"),
            ("#4a9e3f", "#b5d94c"),
        ];
        let (c, a) = palette[self.spaces.len() % palette.len()];
        space.theme = Theme { color: c.into(), accent: Some(a.into()) };
        let id = space.id.clone();
        self.spaces.push(space);
        id
    }

    pub fn remove_space(&mut self, id: &str) -> Option<Space> {
        if self.spaces.len() <= 1 {
            return None;
        }
        let pos = self.spaces.iter().position(|s| s.id == id)?;
        let removed = self.spaces.remove(pos);
        if self.active_space == removed.id {
            self.active_space = self.spaces[pos.min(self.spaces.len() - 1)].id.clone();
        }
        Some(removed)
    }

    pub fn open_tab(&mut self, space_id: &str, tab: Tab, section: Section, folder: Option<&str>, index: Option<usize>) -> Option<String> {
        let space = self.space_mut(space_id)?;
        let id = tab.id.clone();
        let mut tab = tab;
        if section == Section::Pinned && tab.pinned_url.is_none() {
            tab.pinned_url = Some(tab.url.clone());
        }
        let index = match (section, folder, index) {
            (Section::Today, None, None) => Some(0),
            (_, _, i) => i,
        };
        if space.insert(Node::Tab(tab), section, folder, index) { Some(id) } else { None }
    }

    pub fn close_tab(&mut self, tab_id: &str) -> Option<ClosedTab> {
        let loc = self.location(tab_id)?;
        let space = self.space_mut(&loc.space_id)?;
        let was_active = space.active_tab.as_deref() == Some(tab_id);
        let ordered: Vec<String> = space.tabs().iter().filter(|t| !t.background).map(|t| t.id.clone()).collect();
        let Node::Tab(tab) = space.take(tab_id)? else { return None };
        if was_active {
            let pos = ordered.iter().position(|id| id == tab_id).unwrap_or(0);
            let next = ordered.iter().skip(pos + 1).chain(ordered.iter().take(pos).rev()).find(|id| *id != tab_id).cloned();
            space.active_tab = next;
        }
        let closed = ClosedTab { tab, space_id: loc.space_id, section: loc.section, folder: loc.folder, closed_ms: now_ms() };
        self.closed.push(closed.clone());
        if self.closed.len() > CLOSED_LIMIT {
            self.closed.remove(0);
        }
        Some(closed)
    }

    pub fn reopen_closed(&mut self) -> Option<String> {
        let closed = self.closed.pop()?;
        let space_id = if self.space(&closed.space_id).is_some() { closed.space_id } else { self.active_space.clone() };
        let folder = closed.folder.filter(|f| self.space(&space_id).and_then(|s| s.folder(f)).is_some());
        let mut tab = closed.tab;
        tab.last_active_ms = now_ms();
        let id = self.open_tab(&space_id, tab, closed.section, folder.as_deref(), None)?;
        let space = self.space_mut(&space_id)?;
        space.active_tab = Some(id.clone());
        Some(id)
    }

    pub fn move_node(&mut self, node_id: &str, space_id: &str, section: Section, folder: Option<&str>, index: Option<usize>) -> bool {
        if let Some(f) = folder
            && (f == node_id || self.space(space_id).and_then(|s| s.folder(node_id)).is_some_and(|n| contains(&n.children, f)))
        {
            return false;
        }
        let Some(target) = self.space(space_id) else { return false };
        if folder.is_some_and(|f| target.folder(f).is_none()) {
            return false;
        }
        let Some(source) = self.location(node_id) else { return false };
        let Some(mut node) = self.space_mut(&source.space_id).and_then(|s| s.take(node_id)) else { return false };
        if let Node::Tab(t) = &mut node {
            match section {
                Section::Pinned if t.pinned_url.is_none() => t.pinned_url = Some(t.url.clone()),
                Section::Today => t.pinned_url = None,
                _ => {}
            }
        }
        if source.space_id != space_id
            && let Some(src) = self.space_mut(&source.space_id)
            && src.active_tab.as_deref() == Some(node_id)
        {
            src.active_tab = None;
        }
        let target = self.space_mut(space_id).expect("checked above");
        target.insert(node, section, folder, index)
    }

    pub fn set_pinned(&mut self, tab_id: &str, pinned: bool) -> bool {
        let Some(loc) = self.location(tab_id) else { return false };
        let section = if pinned { Section::Pinned } else { Section::Today };
        if loc.section == section {
            return true;
        }
        let index = if pinned { None } else { Some(0) };
        self.move_node(tab_id, &loc.space_id, section, None, index)
    }

    pub fn create_folder(&mut self, space_id: &str, name: &str, section: Section, owner: Option<String>) -> Option<String> {
        let space = self.space_mut(space_id)?;
        let folder = Folder { id: new_id("f"), name: name.into(), collapsed: false, owner, color: None, children: Vec::new() };
        let id = folder.id.clone();
        space.insert(Node::Folder(folder), section, None, None);
        Some(id)
    }

    pub fn remove_folder(&mut self, folder_id: &str, keep_children: bool) -> Option<Vec<Tab>> {
        let loc = self.location(folder_id)?;
        let space = self.space_mut(&loc.space_id)?;
        let Node::Folder(folder) = space.take(folder_id)? else { return None };
        let mut dropped = Vec::new();
        if keep_children {
            for (i, child) in folder.children.into_iter().enumerate() {
                space.insert(child, loc.section, loc.folder.as_deref(), Some(i));
            }
        } else {
            let mut tabs = Vec::new();
            collect_tabs(&folder.children, &mut tabs);
            dropped = tabs.into_iter().cloned().collect();
            if dropped.iter().any(|t| space.active_tab.as_deref() == Some(t.id.as_str())) {
                space.active_tab = None;
            }
        }
        Some(dropped)
    }

    pub fn archive_stale(&mut self, max_age_ms: i64, now: i64) -> Vec<String> {
        let mut archived = Vec::new();
        for space in &mut self.spaces {
            let active = space.active_tab.clone();
            let stale: Vec<String> = {
                let mut tabs = Vec::new();
                collect_tabs(&space.today, &mut tabs);
                tabs.into_iter()
                    .filter(|t| t.owner.is_none() && Some(&t.id) != active.as_ref() && now - t.last_active_ms > max_age_ms)
                    .map(|t| t.id.clone())
                    .collect()
            };
            for id in stale {
                if let Some(Node::Tab(t)) = take_from(&mut space.today, &id) {
                    self.archive.push(ArchivedTab { url: t.url, title: t.title, space_id: space.id.clone(), archived_ms: now });
                    archived.push(id);
                }
            }
        }
        if self.archive.len() > ARCHIVE_LIMIT {
            let excess = self.archive.len() - ARCHIVE_LIMIT;
            self.archive.drain(..excess);
        }
        archived
    }

    pub fn prune_archive(&mut self, keep_ms: i64, now: i64) {
        self.archive.retain(|a| now - a.archived_ms <= keep_ms);
    }

    pub fn touch(&mut self, tab_id: &str) {
        let now = now_ms();
        if let Some(t) = self.find_tab_mut(tab_id) {
            t.last_active_ms = now;
        }
    }

    pub fn activate(&mut self, tab_id: &str) -> Option<String> {
        let space_id = self.space_of(tab_id)?.id.clone();
        self.touch(tab_id);
        let space = self.space_mut(&space_id)?;
        if space.tab(tab_id).is_some_and(|t| t.background) {
            return Some(space_id);
        }
        space.active_tab = Some(tab_id.to_owned());
        self.active_space = space_id.clone();
        Some(space_id)
    }

    pub fn reset_pinned(&mut self, tab_id: &str) -> Option<String> {
        let tab = self.find_tab_mut(tab_id)?;
        let home = tab.pinned_url.clone()?;
        tab.url = home.clone();
        Some(home)
    }

    pub fn release_owner(&mut self, owner: &str) -> Vec<String> {
        let mut changed = Vec::new();
        for space in &mut self.spaces {
            release_in(&mut space.pinned, owner, &mut changed);
            release_in(&mut space.today, owner, &mut changed);
        }
        changed
    }

    pub fn sanitize(&mut self) {
        if self.spaces.is_empty() {
            *self = State::default();
            return;
        }
        if self.space(&self.active_space).is_none() {
            self.active_space = self.spaces[0].id.clone();
        }
        for space in &mut self.spaces {
            if let Some(active) = &space.active_tab
                && space.tab(active).is_none()
            {
                space.active_tab = None;
            }
        }
    }
}

fn contains(nodes: &[Node], id: &str) -> bool {
    nodes.iter().any(|n| {
        n.id() == id
            || match n {
                Node::Folder(f) => contains(&f.children, id),
                Node::Tab(_) => false,
            }
    })
}

fn release_in(nodes: &mut [Node], owner: &str, changed: &mut Vec<String>) {
    for n in nodes {
        match n {
            Node::Tab(t) if t.owner.as_deref() == Some(owner) => {
                t.owner = None;
                changed.push(t.id.clone());
            }
            Node::Folder(f) => {
                if f.owner.as_deref() == Some(owner) {
                    f.owner = None;
                }
                release_in(&mut f.children, owner, changed);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_tabs(n: usize) -> (State, String, Vec<String>) {
        let mut s = State::default();
        let space = s.active_space.clone();
        let ids = (0..n).map(|i| s.open_tab(&space, Tab::new(format!("https://e{i}.com")), Section::Today, None, None).unwrap()).collect();
        (s, space, ids)
    }

    #[test]
    fn new_today_tabs_go_on_top() {
        let (s, space, ids) = state_with_tabs(3);
        let order: Vec<&str> = s.space(&space).unwrap().today.iter().map(Node::id).collect();
        assert_eq!(order, vec![ids[2].as_str(), ids[1].as_str(), ids[0].as_str()]);
    }

    #[test]
    fn closing_active_tab_selects_neighbour_and_reopen_restores() {
        let (mut s, space, ids) = state_with_tabs(3);
        s.activate(&ids[1]);
        s.close_tab(&ids[1]).unwrap();
        assert_eq!(s.space(&space).unwrap().active_tab.as_deref(), Some(ids[0].as_str()));
        let reopened = s.reopen_closed().unwrap();
        assert_eq!(reopened, ids[1]);
        assert!(s.find_tab(&ids[1]).is_some());
    }

    #[test]
    fn pin_and_unpin_track_home_url() {
        let (mut s, space, ids) = state_with_tabs(1);
        assert!(s.set_pinned(&ids[0], true));
        assert!(s.space(&space).unwrap().is_pinned(&ids[0]));
        assert_eq!(s.find_tab(&ids[0]).unwrap().1.pinned_url.as_deref(), Some("https://e0.com"));
        s.find_tab_mut(&ids[0]).unwrap().url = "https://e0.com/deep".into();
        assert_eq!(s.reset_pinned(&ids[0]).as_deref(), Some("https://e0.com"));
        assert!(s.set_pinned(&ids[0], false));
        assert!(s.find_tab(&ids[0]).unwrap().1.pinned_url.is_none());
    }

    #[test]
    fn folders_hold_tabs_and_cannot_contain_themselves() {
        let (mut s, space, ids) = state_with_tabs(2);
        let outer = s.create_folder(&space, "Research", Section::Pinned, None).unwrap();
        let inner = s.create_folder(&space, "Deep", Section::Pinned, None).unwrap();
        assert!(s.move_node(&inner, &space, Section::Pinned, Some(&outer), None));
        assert!(!s.move_node(&outer, &space, Section::Pinned, Some(&inner), None));
        assert!(!s.move_node(&outer, &space, Section::Pinned, Some(&outer), None));
        assert!(s.move_node(&ids[0], &space, Section::Pinned, Some(&inner), None));
        let loc = s.location(&ids[0]).unwrap();
        assert_eq!(loc.folder.as_deref(), Some(inner.as_str()));
        assert_eq!(loc.section, Section::Pinned);
        let dropped = s.remove_folder(&outer, false).unwrap();
        assert_eq!(dropped.len(), 1);
        assert!(s.find_tab(&ids[0]).is_none());
        assert!(s.find_tab(&ids[1]).is_some());
    }

    #[test]
    fn removing_folder_can_keep_children() {
        let (mut s, space, ids) = state_with_tabs(1);
        let f = s.create_folder(&space, "Group", Section::Today, None).unwrap();
        s.move_node(&ids[0], &space, Section::Today, Some(&f), None);
        s.remove_folder(&f, true).unwrap();
        assert_eq!(s.location(&ids[0]).unwrap().folder, None);
    }

    #[test]
    fn moving_tab_between_spaces() {
        let (mut s, space, ids) = state_with_tabs(1);
        let other = s.spaces[1].id.clone();
        s.activate(&ids[0]);
        assert!(s.move_node(&ids[0], &other, Section::Today, None, None));
        assert_eq!(s.space_of(&ids[0]).unwrap().id, other);
        assert!(s.space(&space).unwrap().active_tab.is_none());
    }

    #[test]
    fn archive_skips_active_owned_and_pinned() {
        let (mut s, space, ids) = state_with_tabs(4);
        let now = now_ms() + 100_000;
        s.activate(&ids[0]);
        s.find_tab_mut(&ids[1]).unwrap().owner = Some("agent".into());
        s.set_pinned(&ids[2], true);
        for id in &ids[1..] {
            s.find_tab_mut(id).unwrap().last_active_ms = 0;
        }
        let archived = s.archive_stale(1000, now);
        assert_eq!(archived, vec![ids[3].clone()]);
        assert_eq!(s.archive.len(), 1);
        assert_eq!(s.archive[0].space_id, space);
        s.prune_archive(10, now + 1000);
        assert!(s.archive.is_empty());
    }

    #[test]
    fn background_tabs_do_not_steal_focus() {
        let (mut s, space, ids) = state_with_tabs(2);
        s.activate(&ids[0]);
        s.find_tab_mut(&ids[1]).unwrap().background = true;
        s.activate(&ids[1]);
        assert_eq!(s.space(&space).unwrap().active_tab.as_deref(), Some(ids[0].as_str()));
    }

    #[test]
    fn release_owner_clears_agent_claims() {
        let (mut s, space, ids) = state_with_tabs(2);
        let f = s.create_folder(&space, "Agent", Section::Today, Some("a1".into())).unwrap();
        s.find_tab_mut(&ids[0]).unwrap().owner = Some("a1".into());
        assert_eq!(s.release_owner("a1"), vec![ids[0].clone()]);
        assert!(s.space(&space).unwrap().folder(&f).unwrap().owner.is_none());
    }

    #[test]
    fn spaces_lookup_by_name_and_remove_keeps_one() {
        let mut s = State::default();
        assert!(s.space("work").is_some());
        let id = s.add_space("Agents", "✦");
        assert!(s.remove_space(&id).is_some());
        let first = s.spaces[0].id.clone();
        let second = s.spaces[1].id.clone();
        s.remove_space(&second);
        assert!(s.remove_space(&first).is_none());
    }

    #[test]
    fn store_keys_are_stable_16_bytes() {
        let sp = Space::new("x", "");
        let a = store_key_bytes(&sp.store_key);
        assert_eq!(a, store_key_bytes(&sp.store_key));
        assert_eq!(sp.store_key.len(), 32);
        assert_ne!(a, [0u8; 16]);
    }

    #[test]
    fn state_round_trips_json() {
        let (mut s, space, _) = state_with_tabs(2);
        s.create_folder(&space, "F", Section::Pinned, None);
        let json = serde_json::to_string(&s).unwrap();
        let back: State = serde_json::from_str(&json).unwrap();
        assert_eq!(back.spaces, s.spaces);
    }
}
