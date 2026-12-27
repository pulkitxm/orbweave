use std::collections::BTreeMap;

use crate::ids::{new_id, now_ms};
use serde::{Deserialize, Serialize};

fn is_false(value: &bool) -> bool {
    !*value
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_title: Option<String>,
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
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_awake: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub transient: bool,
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
            pinned_title: None,
            owner: None,
            background: false,
            muted: false,
            zoom: 1.0,
            scroll_y: 0.0,
            created_ms: now,
            last_active_ms: now,
            keep_awake: false,
            transient: false,
        }
    }

    pub fn remember_pin(&mut self) {
        self.pinned_url = Some(self.url.clone());
        self.pinned_title = Some(self.title.clone()).filter(|title| !title.is_empty());
    }

    pub fn forget_pin(&mut self) {
        self.pinned_url = None;
        self.pinned_title = None;
    }

    pub fn is_user_tab(&self) -> bool {
        !self.background && self.owner.is_none() && !self.transient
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SplitLayout {
    #[default]
    Columns,
    Rows,
    Grid,
}

impl SplitLayout {
    pub const NAMES: &'static [&'static str] = &["columns", "rows", "grid"];

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "columns" => Some(SplitLayout::Columns),
            "rows" => Some(SplitLayout::Rows),
            "grid" => Some(SplitLayout::Grid),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            SplitLayout::Columns => "columns",
            SplitLayout::Rows => "rows",
            SplitLayout::Grid => "grid",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Split {
    pub id: String,
    pub tabs: Vec<String>,
    #[serde(default)]
    pub layout: SplitLayout,
    #[serde(default)]
    pub focused: usize,
}

pub const SPLIT_MAX: usize = 4;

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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub zoom: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_after_hours: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<Split>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub site_permissions: BTreeMap<String, BTreeMap<String, bool>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reading: Vec<crate::reading::SavedPage>,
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
            zoom: BTreeMap::new(),
            archive_after_hours: None,
            splits: Vec::new(),
            site_permissions: BTreeMap::new(),
            reading: Vec::new(),
        }
    }

    fn tab_after(&self, tab_id: &str) -> Option<String> {
        let ordered: Vec<&str> = self.tabs().iter().filter(|t| t.is_user_tab()).map(|t| t.id.as_str()).collect();
        let position = ordered.iter().position(|id| *id == tab_id).unwrap_or(0);
        ordered.iter().skip(position + 1).chain(ordered.iter().take(position).rev()).find(|id| **id != tab_id).map(|id| (*id).to_owned())
    }

    pub fn split_of(&self, tab: &str) -> Option<&Split> {
        self.splits.iter().find(|split| split.tabs.iter().any(|id| id == tab))
    }

    pub fn ordered_user_tabs(&self) -> Vec<&Tab> {
        self.tabs().into_iter().filter(|tab| tab.is_user_tab()).collect()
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
    #[serde(default)]
    pub id: String,
    pub url: String,
    pub title: String,
    pub space_id: String,
    pub archived_ms: i64,
    #[serde(default)]
    pub favicon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClosedTab {
    pub tab: Tab,
    pub space_id: String,
    pub section: Section,
    pub folder: Option<String>,
    pub closed_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<ClosedTab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<SavedWindow>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SavedWindow {
    pub active_tab: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        let mut personal = Space::new("Personal", "◆");
        personal.theme = Theme { color: "#7c6cf2".into(), accent: Some("#f26c9c".into()) };
        let mut work = Space::new("Work", "●");
        work.theme = Theme { color: "#2f9e8f".into(), accent: Some("#5ab0f0".into()) };
        let active = personal.id.clone();
        Self {
            version: STATE_VERSION,
            spaces: vec![personal, work],
            active_space: active,
            favorites: Vec::new(),
            archive: Vec::new(),
            closed: Vec::new(),
            windows: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabLocation {
    pub space_id: String,
    pub section: Section,
    pub folder: Option<String>,
}

pub const STATE_VERSION: u32 = 1;
const CLOSED_LIMIT: usize = 50;
const ARCHIVE_LIMIT: usize = 2000;
const MAX_SHORT_ID: u64 = 1 << 53;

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
        if removed.ephemeral {
            self.closed.retain(|entry| entry.space_id != removed.id);
            self.archive.retain(|entry| entry.space_id != removed.id);
        }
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
            tab.remember_pin();
        }
        let index = match (section, folder, index) {
            (Section::Today, None, None) => Some(0),
            (_, _, i) => i,
        };
        if space.insert(Node::Tab(tab), section, folder, index) { Some(id) } else { None }
    }

    pub fn close_tab(&mut self, tab_id: &str) -> Option<ClosedTab> {
        self.remove_tab(tab_id, true)
    }

    pub fn remove_tab(&mut self, tab_id: &str, remember: bool) -> Option<ClosedTab> {
        let loc = self.location(tab_id)?;
        let space = self.space_mut(&loc.space_id)?;
        let was_active = space.active_tab.as_deref() == Some(tab_id);
        let next = space.tab_after(tab_id);
        let siblings = match &loc.folder {
            Some(folder) => &space.folder(folder)?.children,
            None => space.section(loc.section),
        };
        let index = siblings.iter().position(|node| node.id() == tab_id);
        let Node::Tab(tab) = space.take(tab_id)? else { return None };
        if was_active {
            space.active_tab = next;
        }
        let closed = ClosedTab { tab, space_id: loc.space_id, section: loc.section, folder: loc.folder, closed_ms: now_ms(), index };
        self.forget_in_splits(tab_id);
        if remember && closed.tab.is_user_tab() {
            self.closed.push(closed.clone());
            if self.closed.len() > CLOSED_LIMIT {
                self.closed.remove(0);
            }
        }
        Some(closed)
    }

    pub fn reopen_closed(&mut self) -> Option<String> {
        let closed = self.closed.pop()?;
        let closed_space = closed.space_id;
        let space_id = if self.space(&closed_space).is_some() { closed_space.clone() } else { self.active_space.clone() };
        let folder = closed.folder.clone().filter(|f| self.space(&space_id).and_then(|s| s.folder(f)).is_some());
        let same_place = space_id == closed_space && folder == closed.folder;
        let mut tab = closed.tab;
        tab.last_active_ms = now_ms();
        let index = closed.index.filter(|_| same_place);
        let id = self.open_tab(&space_id, tab, closed.section, folder.as_deref(), index)?;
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
                Section::Pinned if t.pinned_url.is_none() => t.remember_pin(),
                Section::Today => t.forget_pin(),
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
        let prefix = if owner.is_some() { "g" } else { "f" };
        let id = self.next_short_id(prefix);
        let space = self.space_mut(space_id)?;
        let folder = Folder { id: id.clone(), name: name.into(), collapsed: false, owner, color: None, children: Vec::new() };
        space.insert(Node::Folder(folder), section, None, if section == Section::Today { Some(0) } else { None });
        Some(id)
    }

    pub fn next_short_id(&self, prefix: &str) -> String {
        let mut highest = 0u64;
        let mut consider = |id: &str| {
            if let Some(n) = id.strip_prefix(prefix).and_then(|rest| rest.parse::<u64>().ok()).filter(|n| *n < MAX_SHORT_ID) {
                highest = highest.max(n);
            }
        };
        for space in &self.spaces {
            visit_ids(&space.pinned, &mut consider);
            visit_ids(&space.today, &mut consider);
            for split in &space.splits {
                consider(&split.id);
            }
            for page in &space.reading {
                consider(&page.id);
            }
        }
        for favorite in &self.favorites {
            consider(&favorite.id);
        }
        for archived in &self.archive {
            consider(&archived.id);
        }
        format!("{prefix}{}", highest + 1)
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

    pub fn stale_tabs(&self, default_hours: u32, now: i64, keep: &[String]) -> Vec<String> {
        let mut stale = Vec::new();
        for space in &self.spaces {
            let hours = space.archive_after_hours.unwrap_or(default_hours);
            if hours == 0 {
                continue;
            }
            let max_age_ms = i64::from(hours) * 3_600_000;
            let active = space.active_tab.clone();
            let mut tabs = Vec::new();
            collect_tabs(&space.today, &mut tabs);
            stale.extend(
                tabs.into_iter()
                    .filter(|t| t.is_user_tab() && !t.keep_awake && Some(&t.id) != active.as_ref() && !keep.contains(&t.id))
                    .filter(|t| space.split_of(&t.id).is_none() && now.saturating_sub(t.last_active_ms) > max_age_ms)
                    .map(|t| t.id.clone()),
            );
        }
        stale
    }

    pub fn archive_tab(&mut self, tab_id: &str, now: i64) -> Option<String> {
        self.archive_with(tab_id, now, false)
    }

    pub fn archive_with(&mut self, tab_id: &str, now: i64, remember: bool) -> Option<String> {
        let space_id = self.space_of(tab_id)?.id.clone();
        let id = self.next_short_id("a");
        let closed = self.remove_tab(tab_id, remember)?;
        self.archive.push(ArchivedTab {
            id: id.clone(),
            url: closed.tab.url,
            title: closed.tab.title,
            space_id,
            archived_ms: now,
            favicon: closed.tab.favicon,
        });
        if self.archive.len() > ARCHIVE_LIMIT {
            let excess = self.archive.len() - ARCHIVE_LIMIT;
            self.archive.drain(..excess);
        }
        Some(id)
    }

    pub fn restore_archived(&mut self, archive_id: &str, new_id: String) -> Option<String> {
        let position = self.archive.iter().position(|entry| entry.id == archive_id)?;
        let entry = self.archive.remove(position);
        let space_id = if self.space(&entry.space_id).is_some() { entry.space_id } else { self.active_space.clone() };
        let mut tab = Tab::new(entry.url);
        tab.id = new_id;
        tab.title = entry.title;
        tab.favicon = entry.favicon;
        self.open_tab(&space_id, tab, Section::Today, None, None)
    }

    pub fn clear_today(&mut self, space_id: &str, now: i64) -> Vec<String> {
        let Some(space) = self.space(space_id) else { return Vec::new() };
        let mut tabs = Vec::new();
        collect_tabs(&space.today, &mut tabs);
        let ids: Vec<String> = tabs.into_iter().filter(|tab| tab.is_user_tab()).map(|tab| tab.id.clone()).collect();
        ids.into_iter().filter(|id| self.archive_tab(id, now).is_some()).collect()
    }

    pub fn search_archive(&self, query: &str, since_ms: Option<i64>) -> Vec<&ArchivedTab> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<&ArchivedTab> = self
            .archive
            .iter()
            .filter(|entry| since_ms.is_none_or(|since| entry.archived_ms >= since))
            .filter(|entry| {
                let haystack = format!("{} {}", entry.title, entry.url).to_lowercase();
                words.iter().all(|word| haystack.contains(word.as_str()))
            })
            .collect();
        found.sort_by_key(|entry| std::cmp::Reverse(entry.archived_ms));
        found
    }

    pub fn forget_closed(&mut self, spaces: Option<&[String]>, since_ms: Option<i64>, urls: &[String]) -> usize {
        let matches = |space: &str, at_ms: i64, url: &str| {
            spaces.is_none_or(|spaces| spaces.iter().any(|id| id == space))
                && since_ms.is_none_or(|since| at_ms >= since)
                && (urls.is_empty() || urls.iter().any(|wanted| wanted == url))
        };
        let before = self.archive.len();
        self.archive.retain(|entry| !matches(&entry.space_id, entry.archived_ms, &entry.url));
        self.closed.retain(|entry| !matches(&entry.space_id, entry.closed_ms, &entry.tab.url));
        before - self.archive.len()
    }

    pub fn add_favorite(&mut self, url: &str, title: &str, favicon: Option<String>) -> String {
        if let Some(existing) = self.favorites.iter().find(|favorite| favorite.url == url) {
            return existing.id.clone();
        }
        let id = self.next_short_id("b");
        self.favorites.push(Favorite { id: id.clone(), url: url.to_owned(), title: title.to_owned(), favicon });
        id
    }

    pub fn remove_favorite(&mut self, key: &str) -> Option<Favorite> {
        let position = self.favorites.iter().position(|favorite| favorite.id == key || favorite.url == key)?;
        Some(self.favorites.remove(position))
    }

    pub fn duplicate_tab(&mut self, tab_id: &str, new_id: String) -> Option<String> {
        let location = self.location(tab_id)?;
        let source = self.find_tab(tab_id)?.1.clone();
        let mut copy = Tab::new(source.url.clone());
        copy.id = new_id;
        copy.title = source.title;
        copy.favicon = source.favicon;
        copy.zoom = source.zoom;
        let space = self.space_mut(&location.space_id)?;
        let list = match &location.folder {
            Some(folder) => &mut space.folder_mut(folder)?.children,
            None => space.section_mut(location.section),
        };
        let at = list.iter().position(|node| node.id() == tab_id).map_or(list.len(), |i| i + 1);
        let id = copy.id.clone();
        list.insert(at, Node::Tab(copy));
        Some(id)
    }

    pub fn create_split(&mut self, tabs: &[String], layout: SplitLayout) -> Result<String, String> {
        if tabs.len() < 2 || tabs.len() > SPLIT_MAX {
            return Err(format!("a split holds 2 to {SPLIT_MAX} tabs"));
        }
        let space_id = self.space_of(&tabs[0]).ok_or_else(|| format!("no tab {}", tabs[0]))?.id.clone();
        for tab in tabs {
            match self.space_of(tab) {
                Some(space) if space.id == space_id => {}
                Some(_) => return Err("panes in a split come from the same Space".into()),
                None => return Err(format!("no tab {tab}")),
            }
        }
        let id = self.next_short_id("v");
        let space = self.space_mut(&space_id).ok_or("the Space is gone")?;
        for split in &mut space.splits {
            split.tabs.retain(|tab| !tabs.contains(tab));
        }
        space.splits.retain(|split| split.tabs.len() >= 2);
        space.splits.push(Split { id: id.clone(), tabs: tabs.to_vec(), layout, focused: 0 });
        Ok(id)
    }

    pub fn split(&self, split_id: &str) -> Option<(&Space, &Split)> {
        self.spaces.iter().find_map(|space| space.splits.iter().find(|split| split.id == split_id).map(|split| (space, split)))
    }

    pub fn split_mut(&mut self, split_id: &str) -> Option<&mut Split> {
        self.spaces.iter_mut().find_map(|space| space.splits.iter_mut().find(|split| split.id == split_id))
    }

    pub fn remove_split(&mut self, split_id: &str) -> Option<Split> {
        for space in &mut self.spaces {
            if let Some(position) = space.splits.iter().position(|split| split.id == split_id) {
                return Some(space.splits.remove(position));
            }
        }
        None
    }

    pub fn forget_in_splits(&mut self, tab_id: &str) {
        for space in &mut self.spaces {
            for split in &mut space.splits {
                split.tabs.retain(|tab| tab != tab_id);
                split.focused = split.focused.min(split.tabs.len().saturating_sub(1));
            }
            space.splits.retain(|split| split.tabs.len() >= 2);
        }
    }

    pub fn drop_transient(&mut self) -> Vec<String> {
        let ids: Vec<String> =
            self.all_tabs().into_iter().filter(|(_, tab)| tab.transient || tab.background).map(|(_, tab)| tab.id.clone()).collect();
        for id in &ids {
            if let Some(space) = self.spaces.iter_mut().find(|space| space.tab(id).is_some()) {
                space.take(id);
                if space.active_tab.as_deref() == Some(id.as_str()) {
                    space.active_tab = None;
                }
            }
        }
        ids
    }

    pub fn prune_archive(&mut self, keep_ms: i64, now: i64) {
        self.archive.retain(|a| now.saturating_sub(a.archived_ms) <= keep_ms);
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
        if tab.url != home {
            tab.url = home.clone();
            tab.title = tab.pinned_title.clone().unwrap_or_default();
        }
        Some(home)
    }

    pub fn rest_pinned(&mut self, tab_id: &str) {
        self.reset_pinned(tab_id);
        self.forget_in_splits(tab_id);
        if let Some(space_id) = self.space_of(tab_id).map(|space| space.id.clone())
            && let Some(space) = self.space_mut(&space_id)
            && space.active_tab.as_deref() == Some(tab_id)
        {
            space.active_tab = space.tab_after(tab_id);
        }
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
            let known: std::collections::HashSet<String> = space.tabs().iter().map(|tab| tab.id.clone()).collect();
            for split in &mut space.splits {
                split.tabs.retain(|tab| known.contains(tab));
                split.focused = split.focused.min(split.tabs.len().saturating_sub(1));
            }
            space.splits.retain(|split| split.tabs.len() >= 2);
        }
    }

    pub fn other_windows(&self) -> Vec<String> {
        let mut shown: Vec<String> = self.active().active_tab.iter().cloned().collect();
        let first = shown.len();
        for tab in self.windows.iter().filter_map(|window| window.active_tab.as_ref()) {
            if !shown.contains(tab) && self.find_tab(tab).is_some_and(|(_, tab)| tab.is_user_tab()) {
                shown.push(tab.clone());
            }
        }
        shown.truncate(self.windows.len().max(first));
        shown.split_off(first)
    }
}

fn visit_ids(nodes: &[Node], visit: &mut impl FnMut(&str)) {
    for node in nodes {
        visit(node.id());
        if let Node::Folder(folder) = node {
            visit_ids(&folder.children, visit);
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
    fn a_reopened_tab_returns_to_its_place() {
        let (mut s, space, ids) = state_with_tabs(4);
        s.set_pinned(&ids[0], true);
        s.set_pinned(&ids[1], true);
        let order = |s: &State| {
            let space = s.space(&space).unwrap();
            space.pinned.iter().chain(&space.today).map(|node| node.id().to_owned()).collect::<Vec<_>>()
        };
        let before = order(&s);
        let first = [before[0].clone(), before[3].clone(), before[2].clone()];
        first.iter().for_each(|id| assert!(s.close_tab(id).is_some()));
        first.iter().for_each(|_| assert!(s.reopen_closed().is_some()));
        assert_eq!(order(&s), before);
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
        assert_eq!(s.stale_tabs(1, now, &[]), vec![ids[3].clone()]);
        s.archive_tab(&ids[3], now).unwrap();
        assert_eq!(s.archive.len(), 1);
        assert_eq!(s.archive[0].space_id, space);
        s.prune_archive(10, now + 1000);
        assert!(s.archive.is_empty());
    }

    #[test]
    fn closed_tabs_are_forgotten_by_space_time_and_address() {
        let (mut s, space, ids) = state_with_tabs(3);
        for (id, at) in ids.iter().zip([10, 20, 30]) {
            s.archive_with(id, at, true).unwrap();
        }
        for closed in &mut s.closed {
            closed.closed_ms = 20;
        }
        let elsewhere = vec!["other".to_owned()];
        assert_eq!(s.forget_closed(Some(&elsewhere), None, &[]), 0);
        assert_eq!(s.forget_closed(None, None, &["https://nowhere.test/".to_owned()]), 0);
        assert_eq!((s.archive.len(), s.closed.len()), (3, 3));
        assert_eq!(s.forget_closed(Some(&[space]), Some(25), &[]), 1);
        assert_eq!((s.archive.len(), s.closed.len()), (2, 3));
        assert_eq!(s.forget_closed(None, None, &[]), 2);
        assert_eq!((s.archive.len(), s.closed.len()), (0, 0));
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

    #[test]
    fn remembered_site_permissions_survive_a_round_trip() {
        let mut s = State::default();
        let space = s.spaces[0].id.clone();
        s.space_mut(&space).unwrap().remember_permission("https://meet.test", "camera", true);
        s.space_mut(&space).unwrap().remember_permission("https://meet.test", "microphone", false);
        let back: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let restored = back.space(&space).unwrap();
        assert_eq!(restored.site_permission("https://meet.test", "camera"), Some(true));
        assert_eq!(restored.site_permission("https://meet.test", "microphone"), Some(false));
        assert_eq!(restored.site_permission("https://other.test", "camera"), None);
    }

    #[test]
    fn short_ids_count_up_per_prefix() {
        let (mut s, space, _) = state_with_tabs(1);
        let first = s.create_folder(&space, "One", Section::Pinned, None).unwrap();
        let second = s.create_folder(&space, "Two", Section::Pinned, None).unwrap();
        let group = s.create_folder(&space, "Task", Section::Today, Some("helper".into())).unwrap();
        assert_eq!((first.as_str(), second.as_str(), group.as_str()), ("f1", "f2", "g1"));
        assert_eq!(s.add_favorite("https://m.test/", "Mail", None), "b1");
        assert_eq!(s.add_favorite("https://m.test/", "Mail again", None), "b1");
        assert_eq!(s.favorites.len(), 1);
        assert!(s.remove_favorite("https://m.test/").is_some());
    }

    #[test]
    fn archiving_and_restoring_a_tab_keeps_its_space() {
        let (mut s, space, ids) = state_with_tabs(2);
        s.find_tab_mut(&ids[0]).unwrap().title = "Invoice".into();
        let archived = s.archive_tab(&ids[0], 50).unwrap();
        assert_eq!(archived, "a1");
        assert!(s.find_tab(&ids[0]).is_none());
        assert!(s.closed.is_empty());
        assert_eq!(s.search_archive("invoice", None).len(), 1);
        assert!(s.search_archive("invoice", Some(51)).is_empty());
        let restored = s.restore_archived(&archived, "t50".into()).unwrap();
        assert_eq!(s.space_of(&restored).unwrap().id, space);
        assert_eq!(s.find_tab(&restored).unwrap().1.title, "Invoice");
        assert!(s.archive.is_empty());
    }

    #[test]
    fn clear_today_archives_only_user_tabs() {
        let (mut s, space, ids) = state_with_tabs(3);
        s.find_tab_mut(&ids[0]).unwrap().owner = Some("helper".into());
        s.set_pinned(&ids[1], true);
        let cleared = s.clear_today(&space, 10);
        assert_eq!(cleared, vec![ids[2].clone()]);
        assert!(s.find_tab(&ids[0]).is_some());
        assert!(s.find_tab(&ids[1]).is_some());
    }

    #[test]
    fn stale_tabs_respect_space_overrides_and_kept_tabs() {
        let (mut s, space, ids) = state_with_tabs(3);
        for id in &ids {
            s.find_tab_mut(id).unwrap().last_active_ms = 0;
        }
        s.find_tab_mut(&ids[0]).unwrap().keep_awake = true;
        let now = 5 * 3_600_000;
        assert_eq!(s.stale_tabs(4, now, &[ids[1].clone()]), vec![ids[2].clone()]);
        s.space_mut(&space).unwrap().archive_after_hours = Some(0);
        assert!(s.stale_tabs(4, now, &[]).is_empty());
    }

    #[test]
    fn closing_agent_tabs_is_not_remembered_for_reopen() {
        let (mut s, _, ids) = state_with_tabs(2);
        s.find_tab_mut(&ids[0]).unwrap().owner = Some("helper".into());
        s.close_tab(&ids[0]);
        assert!(s.closed.is_empty());
        s.close_tab(&ids[1]);
        assert_eq!(s.reopen_closed().as_deref(), Some(ids[1].as_str()));
    }

    #[test]
    fn duplicates_sit_right_after_the_source() {
        let (mut s, space, ids) = state_with_tabs(2);
        let copy = s.duplicate_tab(&ids[1], "t99".into()).unwrap();
        let order: Vec<&str> = s.space(&space).unwrap().today.iter().map(Node::id).collect();
        assert_eq!(order, vec![ids[1].as_str(), copy.as_str(), ids[0].as_str()]);
    }

    #[test]
    fn splits_group_tabs_of_one_space_and_dissolve_below_two() {
        let (mut s, _, ids) = state_with_tabs(3);
        assert!(s.create_split(&ids[..1], SplitLayout::Columns).is_err());
        let split = s.create_split(&ids, SplitLayout::Grid).unwrap();
        assert_eq!(s.split(&split).unwrap().1.tabs.len(), 3);
        s.close_tab(&ids[0]);
        assert_eq!(s.split(&split).unwrap().1.tabs.len(), 2);
        s.close_tab(&ids[1]);
        assert!(s.split(&split).is_none());
        let other = s.spaces[1].id.clone();
        let foreign = s.open_tab(&other, Tab::new("https://x.test"), Section::Today, None, None).unwrap();
        assert!(s.create_split(&[ids[2].clone(), foreign], SplitLayout::Columns).is_err());
    }

    #[test]
    fn transient_and_background_tabs_are_dropped() {
        let (mut s, space, ids) = state_with_tabs(3);
        s.find_tab_mut(&ids[0]).unwrap().transient = true;
        s.find_tab_mut(&ids[1]).unwrap().background = true;
        s.space_mut(&space).unwrap().active_tab = Some(ids[0].clone());
        let dropped = s.drop_transient();
        assert_eq!(dropped.len(), 2);
        assert_eq!(s.all_tabs().len(), 1);
        assert!(s.space(&space).unwrap().active_tab.is_none());
    }

    #[test]
    fn closed_tabs_splits_and_windows_come_back_from_disk() {
        let (mut s, space, ids) = state_with_tabs(4);
        s.create_split(&ids[..2], SplitLayout::Rows).unwrap();
        s.space_mut(&space).unwrap().active_tab = Some(ids[1].clone());
        s.windows = [&ids[2], &ids[1]].map(|tab| SavedWindow { active_tab: Some(tab.clone()) }).to_vec();
        s.close_tab(&ids[3]);
        let mut read: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        read.sanitize();
        assert_eq!(read, s);
        assert_eq!(read.other_windows(), [ids[2].clone()]);
        assert_eq!(read.reopen_closed(), Some(ids[3].clone()));
    }

    #[test]
    fn a_split_forgets_tabs_that_were_not_saved() {
        let (mut s, space, ids) = state_with_tabs(3);
        s.create_split(&ids, SplitLayout::Columns).unwrap();
        s.space_mut(&space).unwrap().splits[0].focused = 2;
        s.space_mut(&space).unwrap().take(&ids[2]);
        s.sanitize();
        let split = &s.space(&space).unwrap().splits[0];
        assert_eq!((split.tabs.len(), split.focused), (2, 1));
        s.space_mut(&space).unwrap().take(&ids[1]);
        s.sanitize();
        assert!(s.space(&space).unwrap().splits.is_empty());
    }

    #[test]
    fn an_ephemeral_space_leaves_no_trace_when_it_goes() {
        let (mut s, _, _) = state_with_tabs(1);
        let scratch = s.add_space("Scratch", "x");
        s.space_mut(&scratch).unwrap().ephemeral = true;
        let tab = s.open_tab(&scratch, Tab::new("https://private.test/"), Section::Today, None, None).unwrap();
        s.archive_with(&tab, 1, true).unwrap();
        s.remove_space(&scratch).unwrap();
        assert!(s.closed.is_empty() && s.archive.is_empty());
    }
}
