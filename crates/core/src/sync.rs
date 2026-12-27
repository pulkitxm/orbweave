use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::settings::Settings;
use crate::settings_browse::{Boost, SearchEngine};
use crate::state::{Favorite, Folder, Node, Space, State, Tab, Theme};

pub const FORMAT: u32 = 1;
pub const DAY_MS: i64 = 86_400_000;
pub const KEEP_DELETED_MS: i64 = 90 * DAY_MS;
pub const MAX_AHEAD_MS: i64 = DAY_MS;
pub const MAX_FILE: usize = 4 << 20;
pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_KEY: usize = 256;
pub const MAX_VALUE: usize = 256 << 10;
pub const MAX_URL: usize = 4096;
pub const MAX_TITLE: usize = 200;
pub const MAX_DEPTH: usize = 8;
const MAX_NAME: usize = 80;
const MAX_ICON: usize = 32;

pub const SHARED_SETTINGS: &[&str] = &[
    "general.default_search",
    "general.restore_session",
    "general.new_tab_url",
    "general.ask_where_to_save",
    "general.auto_peek",
    "general.system_context_menu",
    "general.spell_check",
    "general.translate_to",
    "tabs.sleep_enabled",
    "tabs.sleep_after_minutes",
    "tabs.max_awake_tabs",
    "tabs.never_sleep_audible",
    "tabs.never_sleep_pinned",
    "tabs.archive_enabled",
    "tabs.archive_after_hours",
    "tabs.archive_keep_days",
    "tabs.lazy_restore",
    "appearance.mode",
    "appearance.sidebar_side",
    "appearance.show_url_bar",
    "appearance.page_frame",
    "appearance.motion",
    "privacy.https_upgrade",
    "privacy.block_trackers",
    "privacy.global_privacy_control",
    "privacy.clean_links",
    "privacy.fingerprint_protection",
    "privacy.record_history",
    "privacy.clear_history_on_exit",
    "privacy.filter_lists",
    "privacy.cosmetic_filtering",
    "privacy.filter_update_hours",
    "privacy.block_third_party_cookies",
    "privacy.safe_browsing",
    "privacy.trim_referrer",
    "privacy.separate_caches",
    "privacy.block_cookie_notices",
    "privacy.webrtc",
    "privacy.autoplay",
    "page.save_passwords",
    "page.autofill_passwords",
    "page.autofill_addresses",
    "page.autofill_cards",
];

const SECRET_NAMES: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "auth",
    "auth_token",
    "authorization",
    "key",
    "apikey",
    "api_key",
    "api-key",
    "secret",
    "client_secret",
    "password",
    "passwd",
    "pwd",
    "session",
    "sessionid",
    "session_id",
    "sid",
    "sig",
    "signature",
    "jwt",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Stamp {
    pub wall: i64,
    pub count: u32,
    pub device: String,
}

impl Stamp {
    pub fn time(&self) -> Clock {
        Clock { wall: self.wall, count: self.count }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(default)]
pub struct Clock {
    pub wall: i64,
    pub count: u32,
}

impl Clock {
    pub fn tick(&mut self, now_ms: i64, device: &str) -> Stamp {
        if now_ms > self.wall {
            *self = Clock { wall: now_ms, count: 0 };
        } else if self.count == u32::MAX {
            *self = Clock { wall: self.wall.saturating_add(1), count: 0 };
        } else {
            self.count += 1;
        }
        Stamp { wall: self.wall, count: self.count, device: device.to_owned() }
    }

    pub fn observe(&mut self, stamp: &Stamp) {
        *self = (*self).max(stamp.time());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub stamp: Stamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

impl Entry {
    fn rank(&self) -> (&Stamp, Option<String>) {
        (&self.stamp, self.value.as_ref().map(Value::to_string))
    }
}

pub type Entries = BTreeMap<String, Entry>;

pub fn merge(into: &mut Entries, other: &Entries) {
    for (key, theirs) in other {
        match into.get_mut(key) {
            Some(ours) if theirs.stamp < ours.stamp || theirs.rank() <= ours.rank() => {}
            Some(ours) => *ours = theirs.clone(),
            None => {
                into.insert(key.clone(), theirs.clone());
            }
        }
    }
}

pub fn prune(entries: &mut Entries, defaults: &Snapshot, now_ms: i64) {
    let oldest = now_ms - KEEP_DELETED_MS - 2 * MAX_AHEAD_MS;
    entries.retain(|key, entry| entry.value.is_some() || entry.stamp.wall >= oldest || defaults.values.contains_key(key));
}

pub fn restamp_ahead(entries: &mut Entries, clock: &mut Clock, now_ms: i64, device: &str) {
    if clock.wall > now_ms + MAX_AHEAD_MS {
        *clock = Clock::default();
    }
    for entry in entries.values_mut().filter(|entry| entry.stamp.wall > now_ms + MAX_AHEAD_MS) {
        entry.stamp = clock.tick(now_ms, device);
    }
}

pub fn live<'a>(entries: &'a Entries, key: &str) -> Option<&'a Value> {
    entries.get(key)?.value.as_ref()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Document {
    pub format: u32,
    pub device: String,
    pub os: String,
    pub written_ms: i64,
    pub entries: Entries,
    #[serde(default)]
    pub heard: Heard,
}

pub const CLOCK_AHEAD: &str = "its clock is ahead of this machine; check the date on both";

#[derive(Deserialize)]
struct Header {
    format: u32,
}

impl Document {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_FILE || self.entries.len() > MAX_ENTRIES {
            return Err("there is too much to sync; remove some pinned tabs or Boosts".into());
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8], device: &str, now_ms: i64) -> Result<Self, String> {
        if bytes.len() > MAX_FILE {
            return Err("the file is too large".into());
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| "the file is damaged".to_owned())?;
        if header.format > FORMAT {
            return Err("it was written by a newer orbweave; update this one".into());
        }
        let document: Document = serde_json::from_slice(bytes).map_err(|_| "the file is damaged".to_owned())?;
        if document.device != device {
            return Err("the file belongs to another machine".into());
        }
        if document.entries.len() > MAX_ENTRIES {
            return Err("the file holds too many settings".into());
        }
        let limit = now_ms + MAX_AHEAD_MS;
        if document.written_ms > limit || document.entries.values().any(|entry| entry.stamp.wall > limit) {
            return Err(CLOCK_AHEAD.into());
        }
        Ok(document)
    }

    pub fn into_shared(self) -> Shared {
        Shared { device: self.device, entries: self.entries, heard: self.heard }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub values: BTreeMap<String, Value>,
    pub withheld: BTreeSet<String>,
}

pub type SpaceIds = BTreeMap<String, String>;

pub fn sync_id<'a>(ids: &'a SpaceIds, local: &'a str) -> &'a str {
    ids.get(local).map_or(local, String::as_str)
}

pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn digest(text: &str) -> String {
    orbweave_sys::hash::hex(&orbweave_sys::hash::sha256(text.as_bytes())[..12])
}

pub fn url_id(url: &str) -> String {
    digest(url)
}

pub fn folder_id(parent: Option<&str>, name: &str) -> String {
    digest(&format!("{}\n{name}", parent.unwrap_or_default()))
}

pub fn boost_key(name: &str) -> String {
    format!("boost/{}", digest(&name.to_lowercase()))
}

fn matches_id(id: &str, wanted: &str) -> bool {
    id == wanted || id.strip_prefix(wanted).and_then(|rest| rest.strip_prefix('.')).is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n > 1))
}

pub fn shareable_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let secret = |part: &str| {
        let name = part.split('=').next().unwrap_or_default().to_ascii_lowercase();
        part.contains('=') && SECRET_NAMES.contains(&name.as_str())
    };
    url.len() <= MAX_URL
        && !host.is_empty()
        && !host.contains('@')
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && !rest.split(['?', '#', '&', ';']).skip(1).any(secret)
}

pub fn clean_title(title: &str) -> String {
    title.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect()
}

fn shareable(value: &Value) -> bool {
    match value {
        Value::String(text) if text.contains("://") || text.starts_with('/') || text.contains('\\') => shareable_url(text),
        Value::Array(items) => items.iter().all(shareable),
        Value::Object(fields) => fields.values().all(shareable),
        _ => true,
    }
}

fn label(value: &Value, longest: usize) -> bool {
    value.as_str().is_some_and(|text| text.chars().count() <= longest && !text.chars().any(char::is_control))
}

fn named(value: &Value, longest: usize) -> bool {
    label(value, longest) && value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn color(value: &Value) -> bool {
    value.as_str().and_then(|text| text.strip_prefix('#')).is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn id_list(value: &Value) -> bool {
    value.as_array().is_some_and(|ids| ids.len() <= MAX_ENTRIES && ids.iter().all(|id| id.as_str().is_some_and(valid_id)))
}

fn only(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        required.iter().all(|name| fields.contains_key(*name))
            && fields
                .iter()
                .all(|(name, field)| field.is_string() && (required.contains(&name.as_str()) || optional.contains(&name.as_str())))
    })
}

fn page(value: &Value) -> bool {
    value["url"].as_str().is_some_and(shareable_url) && label(&value["title"], MAX_TITLE)
}

fn valid_space(id: &str, rest: &[&str], value: &Value) -> bool {
    let parent = value["folder"].as_str();
    match rest {
        ["name"] => named(value, MAX_NAME),
        ["icon"] => label(value, MAX_ICON),
        ["theme"] => only(value, &["color"], &["accent"]) && color(&value["color"]) && value.get("accent").is_none_or(color),
        ["archive"] => value.as_u64().is_some_and(|hours| u32::try_from(hours).is_ok()),
        ["order"] => id_list(value),
        ["same"] => value.as_str().is_some_and(|other| valid_id(other) && other < id),
        ["pin", key] => {
            only(value, &["url", "title"], &["folder"])
                && page(value)
                && parent.is_none_or(valid_id)
                && value["url"].as_str().is_some_and(|url| matches_id(key, &url_id(url)))
        }
        ["folder", key] => {
            only(value, &["name"], &["color", "folder"])
                && named(&value["name"], MAX_NAME)
                && value.get("color").is_none_or(|text| label(text, MAX_NAME))
                && parent.is_none_or(valid_id)
                && value["name"].as_str().is_some_and(|name| matches_id(key, &folder_id(parent, name)))
        }
        _ => false,
    }
}

pub fn known_key(key: &str) -> bool {
    let parts: Vec<&str> = key.split('/').collect();
    key.len() <= MAX_KEY
        && match parts.as_slice() {
            ["setting", name] => SHARED_SETTINGS.contains(name),
            ["engine" | "shortcut", name] => !name.is_empty(),
            ["boost" | "favorite", id] => valid_id(id),
            ["order", "favorites" | "spaces"] => true,
            ["space", id, "name" | "icon" | "theme" | "archive" | "order" | "same"] => valid_id(id),
            ["space", id, "pin" | "folder", key] => valid_id(id) && !key.is_empty(),
            _ => false,
        }
}

pub fn valid(key: &str, value: &Value) -> bool {
    let parts: Vec<&str> = key.split('/').collect();
    known_key(key)
        && value.to_string().len() <= MAX_VALUE
        && match parts.as_slice() {
            ["setting", "general.new_tab_url"] => value.as_str().is_some_and(|url| url.is_empty() || shareable_url(url)),
            ["setting", _] => shareable(value),
            ["engine", _] => {
                only(value, &["name", "url"], &["suggest_url", "space"]) && named(&value["name"], MAX_NAME) && shareable(value)
            }
            ["shortcut", _] => label(value, MAX_NAME),
            ["boost", _] => {
                only(value, &["name", "domain", "css", "js"], &[])
                    && named(&value["name"], MAX_NAME)
                    && named(&value["domain"], 253)
                    && value["name"].as_str().is_some_and(|name| boost_key(name) == key)
            }
            ["favorite", id] => {
                only(value, &["url", "title"], &[]) && page(value) && value["url"].as_str().is_some_and(|url| url_id(url) == *id)
            }
            ["order", _] => id_list(value),
            ["space", id, rest @ ..] => valid_space(id, rest, value),
            _ => false,
        }
}

pub fn native_chord(chord: &str) -> String {
    swap_modifier(chord, &["Mod"], if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" })
}

fn shared_chord(chord: &str) -> String {
    swap_modifier(chord, if cfg!(target_os = "macos") { &["Cmd", "Command", "Meta"] } else { &["Ctrl", "Control"] }, "Mod")
}

fn swap_modifier(chord: &str, from: &[&str], to: &str) -> String {
    chord.split('+').map(|part| if from.contains(&part.trim()) { to } else { part }).collect::<Vec<_>>().join("+")
}

impl Snapshot {
    pub fn defaults() -> Self {
        Self::of_settings(&serde_json::to_value(Settings::default()).unwrap_or_default(), &SpaceIds::new())
    }

    fn put(&mut self, key: String, value: Value) {
        if valid(&key, &value) {
            self.values.insert(key, value);
        } else {
            self.withheld.insert(key);
        }
    }

    pub fn of_settings(settings: &Value, ids: &SpaceIds) -> Self {
        let mut snapshot = Self::default();
        for key in SHARED_SETTINGS {
            if let Some(value) = settings.pointer(&format!("/{}", key.replace('.', "/"))) {
                snapshot.put(format!("setting/{key}"), value.clone());
            }
        }
        let text = |value: &Value, name: &str| value[name].as_str().unwrap_or_default().to_owned();
        for engine in settings["search_engines"].as_array().into_iter().flatten() {
            let mut value = json!({ "name": engine["name"], "url": engine["url"] });
            if engine["suggest_url"].is_string() {
                value["suggest_url"] = engine["suggest_url"].clone();
            }
            if let Some(space) = engine["space"].as_str() {
                value["space"] = json!(sync_id(ids, space));
            }
            snapshot.put(format!("engine/{}", text(engine, "keyword")), value);
        }
        for boost in settings["boosts"].as_array().into_iter().flatten() {
            let value = json!({ "name": boost["name"], "domain": boost["domain"], "css": boost["css"], "js": boost["js"] });
            snapshot.put(boost_key(&text(boost, "name")), value);
        }
        for (command, keys) in settings["general"]["shortcuts"].as_object().into_iter().flatten() {
            snapshot.put(format!("shortcut/{command}"), json!(shared_chord(keys.as_str().unwrap_or_default())));
        }
        snapshot
    }

    pub fn of(settings: &Settings, state: &State, ids: &SpaceIds, entries: &Entries) -> Self {
        let mut snapshot = Self::of_settings(&serde_json::to_value(settings).unwrap_or_default(), ids);
        for (command, keys) in &settings.general.shortcuts {
            let key = format!("shortcut/{command}");
            if let Some(known) =
                live(entries, &key).filter(|known| known.as_str().map(native_chord) == Some(keys.clone().unwrap_or_default()))
            {
                snapshot.put(key, known.clone());
            }
        }
        snapshot.add_layout(state, ids, entries);
        snapshot
    }

    pub fn add_layout(&mut self, state: &State, ids: &SpaceIds, entries: &Entries) {
        let mut favorites = Vec::new();
        for favorite in state.favorites.iter().filter(|favorite| shareable_url(&favorite.url)) {
            let id = url_id(&favorite.url);
            self.put(format!("favorite/{id}"), json!({ "url": favorite.url, "title": clean_title(&favorite.title) }));
            favorites.push(json!(id));
        }
        self.put_order("order/favorites", favorites);
        let mut spaces = Vec::new();
        for space in state.spaces.iter().filter(|space| shared_space(space, ids, entries)) {
            let id = sync_id(ids, &space.id);
            spaces.push(json!(id));
            self.put(format!("space/{id}/name"), json!(space.name));
            self.put(format!("space/{id}/icon"), json!(space.icon));
            self.put(format!("space/{id}/theme"), theme_value(&space.theme));
            if let Some(hours) = space.archive_after_hours {
                self.put(format!("space/{id}/archive"), json!(hours));
            }
            let mut order = Vec::new();
            for (key, item) in layout(space) {
                order.push(json!(key));
                let (kind, value) = match item {
                    Item::Folder(folder, parent) => ("folder", folder_value(folder, parent.as_deref())),
                    Item::Pin(tab, url, parent) => ("pin", pin_value(url, &tab.title, parent.as_deref())),
                };
                self.put(format!("space/{id}/{kind}/{key}"), value);
            }
            self.put_order(&format!("space/{id}/order"), order);
        }
        self.put_order("order/spaces", spaces);
    }

    fn put_order(&mut self, key: &str, order: Vec<Value>) {
        if !order.is_empty() {
            self.put(key.to_owned(), Value::Array(order));
        }
    }
}

fn shared_space(space: &Space, ids: &SpaceIds, entries: &Entries) -> bool {
    let id = sync_id(ids, &space.id);
    !space.ephemeral
        && alias_of(entries, id).is_none()
        && valid(&format!("space/{id}/name"), &json!(space.name))
        && (live(entries, &format!("space/{id}/name")).is_some() || !untouched(space))
}

fn untouched(space: &Space) -> bool {
    let fresh = |known: &Space| known.name == space.name && known.icon == space.icon && known.theme == space.theme;
    space.pinned.is_empty() && space.archive_after_hours.is_none() && State::default().spaces.iter().any(fresh)
}

fn theme_value(theme: &Theme) -> Value {
    let mut value = json!({ "color": theme.color });
    if let Some(accent) = &theme.accent {
        value["accent"] = json!(accent);
    }
    value
}

fn shared_folder_name(name: &str) -> String {
    let short: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if short.trim().is_empty() { "Folder".into() } else { short }
}

fn folder_value(folder: &Folder, parent: Option<&str>) -> Value {
    let mut value = Map::new();
    value.insert("name".into(), json!(shared_folder_name(&folder.name)));
    if let Some(color) = &folder.color {
        value.insert("color".into(), json!(color));
    }
    if let Some(parent) = parent {
        value.insert("folder".into(), json!(parent));
    }
    Value::Object(value)
}

fn pin_value(url: &str, title: &str, parent: Option<&str>) -> Value {
    let mut value = Map::new();
    value.insert("url".into(), json!(url));
    value.insert("title".into(), json!(clean_title(title)));
    if let Some(parent) = parent {
        value.insert("folder".into(), json!(parent));
    }
    Value::Object(value)
}

enum Item<'a> {
    Folder(&'a Folder, Option<String>),
    Pin(&'a Tab, &'a str, Option<String>),
}

fn shared_url(tab: &Tab) -> Option<&str> {
    let url = tab.pinned_url.as_deref().unwrap_or(&tab.url);
    (tab.is_user_tab() && shareable_url(url)).then_some(url)
}

fn numbered(seen: &mut HashMap<String, usize>, id: String) -> String {
    let count = seen.entry(id.clone()).or_default();
    *count += 1;
    if *count == 1 { id } else { format!("{id}.{count}") }
}

fn layout(space: &Space) -> Vec<(String, Item<'_>)> {
    fn walk<'a>(
        nodes: &'a [Node],
        parent: Option<&str>,
        depth: usize,
        seen: &mut HashMap<String, usize>,
        out: &mut Vec<(String, Item<'a>)>,
    ) {
        for node in nodes {
            match node {
                Node::Tab(tab) => {
                    if let Some(url) = shared_url(tab) {
                        out.push((numbered(seen, url_id(url)), Item::Pin(tab, url, parent.map(str::to_owned))));
                    }
                }
                Node::Folder(folder) if folder.owner.is_none() && depth < MAX_DEPTH => {
                    let id = numbered(seen, folder_id(parent, &shared_folder_name(&folder.name)));
                    out.push((id.clone(), Item::Folder(folder, parent.map(str::to_owned))));
                    walk(&folder.children, Some(&id), depth + 1, seen, out);
                }
                Node::Folder(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&space.pinned, None, 0, &mut HashMap::new(), &mut out);
    out
}

fn without_title(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(fields) = value.as_object_mut() {
        fields.remove("title");
    }
    value
}

fn same(key: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if key.starts_with("favorite/") || key.contains("/pin/") => without_title(a) == without_title(b),
        _ => a == b,
    }
}

fn is_alias(key: &str) -> bool {
    key.starts_with("space/") && key.ends_with("/same")
}

pub fn changes(entries: &Entries, now: &Snapshot, defaults: &Snapshot) -> Vec<(String, Option<Value>)> {
    let known = |key: &str| match entries.get(key) {
        Some(entry) => entry.value.as_ref(),
        None => defaults.values.get(key),
    };
    let mut keys: BTreeSet<&String> = now.values.keys().collect();
    keys.extend(entries.iter().filter(|(key, entry)| entry.value.is_some() && !is_alias(key)).map(|(key, _)| key));
    keys.extend(defaults.values.keys());
    keys.into_iter()
        .filter(|key| !now.withheld.contains(*key) && !same(key, known(key), now.values.get(*key)))
        .map(|key| (key.clone(), now.values.get(key).cloned()))
        .collect()
}

pub fn record(entries: &mut Entries, changes: Vec<(String, Option<Value>)>, stamp: &Stamp) {
    for (key, value) in changes {
        entries.insert(key, Entry { stamp: stamp.clone(), value });
    }
}

fn space_names(entries: &Entries) -> Vec<(String, String)> {
    entries
        .iter()
        .filter_map(|(key, entry)| {
            let id = key.strip_prefix("space/")?.strip_suffix("/name")?;
            let name = entry.value.as_ref()?.as_str()?;
            live(entries, &format!("space/{id}/same")).is_none().then(|| (id.to_owned(), name.to_owned()))
        })
        .collect()
}

fn alias_of(entries: &Entries, id: &str) -> Option<String> {
    let mut at = id.to_owned();
    while let Some(next) = live(entries, &format!("space/{at}/same")).and_then(Value::as_str) {
        if next >= at.as_str() {
            break;
        }
        at = next.to_owned();
    }
    (at != id).then_some(at)
}

fn alias_ends(entries: &Entries) -> BTreeMap<&str, &str> {
    let nexts = below(entries, "space/").filter_map(|(key, entry)| {
        let id = key.strip_prefix("space/")?.strip_suffix("/same")?;
        entry.value.as_ref()?.as_str().filter(|next| *next < id).map(|next| (id, next))
    });
    let nexts: BTreeMap<&str, &str> = nexts.collect();
    let mut ends = BTreeMap::new();
    for (id, next) in nexts {
        let end = ends.get(next).copied().unwrap_or(next);
        ends.insert(id, end);
    }
    ends
}

fn follow_aliases(entries: &mut Entries, ends: &BTreeMap<&str, &str>) {
    let moved = |key: &String| {
        let (id, rest) = key.strip_prefix("space/")?.split_once('/')?;
        ends.get(id).filter(|_| rest != "same").map(|target| (key.clone(), format!("space/{target}/{rest}")))
    };
    let moves: Vec<(String, String)> = entries.keys().filter_map(moved).collect();
    for (from, to) in moves {
        if let Some(entry) = entries.remove(&from) {
            merge(entries, &[(to, entry)].into());
        }
    }
}

fn local_space(state: &State, ids: &SpaceIds, id: &str) -> Option<String> {
    state.spaces.iter().find(|space| !space.ephemeral && sync_id(ids, &space.id) == id).map(|space| space.id.clone())
}

pub fn match_spaces(state: &State, ids: &mut SpaceIds, ours: &mut Entries, theirs: &Entries, stamp: &Stamp) {
    let mut all = ours.clone();
    merge(&mut all, theirs);
    for space in state.spaces.iter().filter(|space| !space.ephemeral) {
        if let Some(target) = alias_of(&all, sync_id(ids, &space.id)).filter(|target| local_space(state, ids, target).is_none()) {
            ids.insert(space.id.clone(), target);
        }
    }
    for (id, name) in space_names(theirs) {
        if live(&all, &format!("space/{id}/name")).is_none()
            || live(&all, &format!("space/{id}/same")).is_some()
            || local_space(state, ids, &id).is_some()
        {
            continue;
        }
        let Some(space) = state.spaces.iter().find(|space| !space.ephemeral && space.name.eq_ignore_ascii_case(&name)) else {
            continue;
        };
        let own = sync_id(ids, &space.id).to_owned();
        if live(ours, &format!("space/{own}/name")).is_none() {
            ids.insert(space.id.clone(), id);
            continue;
        }
        let (from, to) = if id < own { (own, id) } else { (id, own) };
        ours.insert(format!("space/{from}/same"), Entry { stamp: stamp.clone(), value: Some(json!(to)) });
        ids.insert(space.id.clone(), to);
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Rebuilt {
    pub changed: bool,
    pub dropped_tabs: Vec<String>,
    pub removed_spaces: Vec<String>,
}

fn positions<'a>(entries: &'a Entries, order_key: &str) -> HashMap<&'a str, usize> {
    live(entries, order_key)
        .and_then(Value::as_array)
        .map(|list| list.iter().enumerate().filter_map(|(at, id)| Some((id.as_str()?, at))).collect())
        .unwrap_or_default()
}

fn below<'a, T>(map: &'a BTreeMap<String, T>, prefix: &'a str) -> impl Iterator<Item = (&'a String, &'a T)> {
    map.range::<str, _>((Bound::Included(prefix), Bound::Unbounded)).take_while(move |(key, _)| key.starts_with(prefix))
}

fn ordered(entries: &Entries, order_key: &str, prefix: &str) -> Vec<(String, Value)> {
    let order = positions(entries, order_key);
    let mut found: Vec<(String, Value)> = below(entries, prefix)
        .filter_map(|(key, entry)| Some((key.strip_prefix(prefix)?.to_owned(), entry.value.clone()?)))
        .filter(|(id, _)| !id.contains('/'))
        .collect();
    found.sort_by_key(|(id, _)| order.get(id.as_str()).copied().unwrap_or(usize::MAX));
    found
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

fn rebuild_favorites(state: &mut State, entries: &Entries) {
    let mut old = std::mem::take(&mut state.favorites);
    let used: BTreeSet<String> = old.iter().map(|favorite| favorite.id.clone()).collect();
    let mut fresh = (1..).map(|n| format!("b{n}")).filter(|id| !used.contains(id));
    for (_, value) in ordered(entries, "order/favorites", "favorite/") {
        let url = text(&value, "url");
        let favorite = match old.iter().position(|favorite| favorite.url == url) {
            Some(at) => old.remove(at),
            None => Favorite { id: fresh.next().unwrap_or_default(), url, title: text(&value, "title"), favicon: None },
        };
        state.favorites.push(favorite);
    }
    state.favorites.extend(old.into_iter().filter(|favorite| !shareable_url(&favorite.url)));
}

#[derive(Default)]
struct Parts {
    folders: HashMap<String, Folder>,
    tabs: HashMap<String, Tab>,
    private: Vec<(Option<String>, Node)>,
}

fn take_apart(nodes: Vec<Node>, parent: Option<&str>, depth: usize, seen: &mut HashMap<String, usize>, parts: &mut Parts) {
    for node in nodes {
        match node {
            Node::Tab(tab) => match shared_url(&tab).map(url_id) {
                Some(id) => {
                    parts.tabs.insert(numbered(seen, id), tab);
                }
                None => parts.private.push((parent.map(str::to_owned), Node::Tab(tab))),
            },
            Node::Folder(mut folder) if folder.owner.is_none() && depth < MAX_DEPTH => {
                let id = numbered(seen, folder_id(parent, &shared_folder_name(&folder.name)));
                let children = std::mem::take(&mut folder.children);
                parts.folders.insert(id.clone(), folder);
                take_apart(children, Some(&id), depth + 1, seen, parts);
            }
            folder => parts.private.push((parent.map(str::to_owned), folder)),
        }
    }
}

fn assemble(parent: Option<&str>, depth: usize, children: &mut HashMap<Option<String>, Vec<(String, Node)>>) -> Vec<Node> {
    let mut nodes = Vec::new();
    for (id, node) in children.remove(&parent.map(str::to_owned)).unwrap_or_default() {
        match node {
            Node::Folder(mut folder) if !id.is_empty() => {
                if depth < MAX_DEPTH {
                    folder.children = assemble(Some(&id), depth + 1, children);
                    nodes.push(Node::Folder(folder));
                }
            }
            other => nodes.push(other),
        }
    }
    nodes
}

fn rebuild_pins(
    space: &mut Space,
    entries: &Entries,
    id: &str,
    next_tab: &mut dyn FnMut() -> String,
    next_folder: &mut dyn FnMut() -> String,
    in_use: &dyn Fn(&str) -> bool,
    dropped: &mut Vec<String>,
) {
    let mut parts = Parts::default();
    take_apart(std::mem::take(&mut space.pinned), None, 0, &mut HashMap::new(), &mut parts);
    let order_key = format!("space/{id}/order");
    let mut items = ordered(entries, &order_key, &format!("space/{id}/folder/"));
    let folders: BTreeSet<String> = items.iter().map(|(key, _)| key.clone()).collect();
    items.extend(ordered(entries, &order_key, &format!("space/{id}/pin/")));
    let order = positions(entries, &order_key);
    items.sort_by_key(|(key, _)| order.get(key.as_str()).copied().unwrap_or(usize::MAX));
    let mut children: HashMap<Option<String>, Vec<(String, Node)>> = HashMap::new();
    for (key, value) in items {
        let parent = value["folder"].as_str().filter(|parent| folders.contains(*parent)).map(str::to_owned);
        let node = if folders.contains(&key) {
            let mut folder = parts.folders.remove(&key).unwrap_or_else(|| Folder {
                id: next_folder(),
                name: String::new(),
                collapsed: false,
                owner: None,
                color: None,
                children: Vec::new(),
            });
            let name = text(&value, "name");
            if folder.name.is_empty() || shared_folder_name(&folder.name) != name {
                folder.name = name;
            }
            folder.color = value["color"].as_str().map(str::to_owned);
            Node::Folder(folder)
        } else {
            Node::Tab(parts.tabs.remove(&key).unwrap_or_else(|| {
                let mut tab = Tab::new(text(&value, "url"));
                tab.id = next_tab();
                tab.title = text(&value, "title");
                tab.remember_pin();
                tab
            }))
        };
        children.entry(parent).or_default().push((key, node));
    }
    for (parent, node) in parts.private {
        let parent = parent.filter(|parent| folders.contains(parent));
        children.entry(parent).or_default().push((String::new(), node));
    }
    space.pinned = assemble(None, 0, &mut children);
    for (_, mut tab) in parts.tabs {
        if in_use(&tab.id) {
            tab.pinned_url = None;
            space.today.insert(0, Node::Tab(tab));
        } else {
            dropped.push(tab.id);
        }
    }
}

fn differs(entries: &Entries, now: &Snapshot, prefix: &str) -> bool {
    let changed = |(key, entry): (&String, &Entry)| {
        !is_alias(key) && !now.withheld.contains(key) && !same(key, entry.value.as_ref(), now.values.get(key))
    };
    below(entries, prefix).any(changed) || below(&now.values, prefix).any(|(key, _)| !is_alias(key) && !entries.contains_key(key))
}

pub fn rebuild_state(
    state: &mut State,
    ids: &SpaceIds,
    entries: &Entries,
    next_tab: &mut dyn FnMut() -> String,
    in_use: &dyn Fn(&str) -> bool,
) -> Rebuilt {
    let mut rebuilt = Rebuilt::default();
    let mut folders = state.next_short_id("f").trim_start_matches('f').parse::<u64>().unwrap_or(1)..;
    let mut next_folder = move || format!("f{}", folders.next().unwrap_or_default());
    let mut now = Snapshot::default();
    now.add_layout(state, ids, entries);
    if differs(entries, &now, "favorite/") || differs(entries, &now, "order/favorites") {
        rebuild_favorites(state, entries);
        rebuilt.changed = true;
    }
    for (id, name) in space_names(entries) {
        if !differs(entries, &now, &format!("space/{id}/")) {
            continue;
        }
        rebuilt.changed = true;
        let local = local_space(state, ids, &id).unwrap_or_else(|| {
            let mut space = Space::new(name.clone(), "");
            space.id = id.clone();
            state.spaces.push(space);
            id.clone()
        });
        let Some(space) = state.spaces.iter_mut().find(|space| space.id == local) else { continue };
        space.name = name;
        if let Some(icon) = live(entries, &format!("space/{id}/icon")).and_then(Value::as_str) {
            space.icon = icon.to_owned();
        }
        if let Some(theme) = live(entries, &format!("space/{id}/theme")) {
            space.theme = Theme { color: text(theme, "color"), accent: theme["accent"].as_str().map(str::to_owned) };
        }
        space.archive_after_hours =
            live(entries, &format!("space/{id}/archive")).and_then(Value::as_u64).and_then(|hours| u32::try_from(hours).ok());
        rebuild_pins(space, entries, &id, next_tab, &mut next_folder, in_use, &mut rebuilt.dropped_tabs);
        if space.active_tab.as_ref().is_some_and(|tab| rebuilt.dropped_tabs.contains(tab)) {
            space.active_tab = None;
        }
    }
    for space in state.spaces.iter().filter(|space| !space.ephemeral) {
        let id = sync_id(ids, &space.id);
        let gone = entries.get(&format!("space/{id}/name")).is_some_and(|entry| entry.value.is_none());
        if gone || alias_of(entries, id).is_some() {
            rebuilt.removed_spaces.push(space.id.clone());
        }
    }
    rebuilt.changed |= order_spaces(state, ids, entries);
    rebuilt
}

fn order_spaces(state: &mut State, ids: &SpaceIds, entries: &Entries) -> bool {
    let Some(order) = live(entries, "order/spaces").and_then(Value::as_array) else {
        return false;
    };
    let rank = |space: &Space| order.iter().position(|id| id.as_str() == Some(sync_id(ids, &space.id)));
    let slots: Vec<usize> = state.spaces.iter().enumerate().filter(|(_, space)| rank(space).is_some()).map(|(at, _)| at).collect();
    let mut sorted: Vec<Space> = slots.iter().map(|at| state.spaces[*at].clone()).collect();
    sorted.sort_by_key(|space| rank(space));
    let moved = slots.iter().zip(&sorted).any(|(at, space)| state.spaces[*at].id != space.id);
    for (at, space) in slots.into_iter().zip(sorted) {
        state.spaces[at] = space;
    }
    moved
}

fn is_boost_changed(old: Option<&Boost>, value: &Value) -> bool {
    old.is_none_or(|old| old.domain != text(value, "domain") || old.css != text(value, "css") || old.js != text(value, "js"))
}

fn rebuild_engines(settings: &mut Settings, ids: &SpaceIds, entries: &Entries) {
    let ends = alias_ends(entries);
    let local = |shared: &str| {
        let shared = ends.get(shared).copied().unwrap_or(shared);
        ids.iter().find(|(_, id)| *id == shared).map_or(shared, |(local, _)| local).to_owned()
    };
    for (key, entry) in entries {
        let Some(keyword) = key.strip_prefix("engine/") else { continue };
        let at = settings.search_engines.iter().position(|engine| engine.keyword == keyword);
        match (&entry.value, at) {
            (Some(value), at) => {
                let engine = SearchEngine {
                    keyword: keyword.to_owned(),
                    name: text(value, "name"),
                    url: text(value, "url"),
                    suggest_url: value["suggest_url"].as_str().map(str::to_owned),
                    space: value["space"].as_str().map(local),
                };
                match at {
                    Some(at) => settings.search_engines[at] = engine,
                    None => settings.search_engines.push(engine),
                }
            }
            (None, Some(at)) if settings.search_engines.len() > 1 => {
                settings.search_engines.remove(at);
            }
            (None, _) => {}
        }
    }
}

fn rebuild_boosts(settings: &mut Settings, entries: &Entries) -> Vec<String> {
    let mut arrived = Vec::new();
    let mut keys: Vec<String> = settings.boosts.iter().map(|boost| boost_key(&boost.name)).collect();
    let used: BTreeSet<String> = settings.boosts.iter().map(|boost| boost.id.clone()).collect();
    let mut fresh = (1..).map(|n| format!("x{n}")).filter(|id| !used.contains(id));
    for (key, entry) in below(entries, "boost/") {
        let at = keys.iter().position(|known| known == key);
        match (&entry.value, at) {
            (Some(value), at) => {
                let old = at.map(|at| &settings.boosts[at]);
                if !is_boost_changed(old, value) {
                    continue;
                }
                let id = old.map(|old| old.id.clone()).or_else(|| fresh.next()).unwrap_or_default();
                let field = |name| text(value, name);
                let boost = Boost { id, name: field("name"), domain: field("domain"), css: field("css"), js: field("js"), enabled: false };
                arrived.push(boost.name.clone());
                match at {
                    Some(at) => settings.boosts[at] = boost,
                    None => {
                        settings.boosts.push(boost);
                        keys.push(key.clone());
                    }
                }
            }
            (None, Some(at)) => {
                settings.boosts.remove(at);
                keys.remove(at);
            }
            (None, None) => {}
        }
    }
    arrived
}

pub fn rebuild_settings(settings: &Settings, ids: &SpaceIds, entries: &Entries) -> Result<(Settings, Vec<String>), String> {
    let now = Snapshot::of_settings(&serde_json::to_value(settings).map_err(|error| error.to_string())?, ids);
    let mut all = serde_json::to_value(settings).map_err(|error| error.to_string())?;
    for (key, entry) in entries {
        let Some(name) = key.strip_prefix("setting/") else { continue };
        if let (Some(value), Some(slot)) = (&entry.value, all.pointer_mut(&format!("/{}", name.replace('.', "/"))))
            && !now.withheld.contains(key)
        {
            *slot = value.clone();
        }
    }
    let mut rebuilt: Settings = serde_json::from_value(all).map_err(|error| error.to_string())?;
    let open: Entries =
        entries.iter().filter(|(key, _)| !now.withheld.contains(*key)).map(|(key, entry)| (key.clone(), entry.clone())).collect();
    rebuild_engines(&mut rebuilt, ids, &open);
    let arrived = rebuild_boosts(&mut rebuilt, &open);
    for (key, entry) in &open {
        let Some(command) = key.strip_prefix("shortcut/") else { continue };
        match entry.value.as_ref().and_then(Value::as_str) {
            Some(chord) => {
                rebuilt.general.shortcuts.insert(command.to_owned(), (!chord.is_empty()).then(|| native_chord(chord)));
            }
            None => {
                rebuilt.general.shortcuts.remove(command);
            }
        }
    }
    Ok((rebuilt, arrived))
}

fn bring_back_spaces(entries: &mut Entries, sources: &[Entries], stamp: &Stamp) {
    let mut deleted: BTreeSet<(String, Stamp)> = BTreeSet::new();
    for source in sources {
        let gone = source.iter().filter(|(_, entry)| entry.value.is_none());
        deleted.extend(gone.filter_map(|(key, entry)| {
            let id = key.strip_prefix("space/")?.strip_suffix("/name")?;
            Some((format!("space/{id}/"), entry.stamp.clone()))
        }));
    }
    for (space, at) in deleted {
        let later =
            |(key, entry): (&String, &Entry)| entry.value.is_some() && entry.stamp > at && !is_alias(key) && !key.ends_with("/order");
        if live(entries, &format!("{space}same")).is_some() || !below(entries, &space).any(later) {
            continue;
        }
        let gone: Vec<String> = below(entries, &space)
            .filter(|(key, entry)| !is_alias(key) && entry.value.is_none() && entry.stamp == at)
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            let last =
                sources.iter().filter_map(|source| source.get(&key)).filter(|entry| entry.value.is_some()).max_by_key(|entry| entry.rank());
            if let Some(last) = last {
                entries.insert(key, Entry { stamp: stamp.clone(), value: last.value.clone() });
            }
        }
    }
}

fn label_of(key: &str, value_of: &dyn Fn(&str) -> Option<Value>) -> Option<String> {
    let field = |key: &str, name: &str| value_of(key).map(|value| text(&value, name)).filter(|text| !text.is_empty());
    let space = |id: &str| value_of(&format!("space/{id}/name")).and_then(|name| name.as_str().map(str::to_owned));
    let parts: Vec<&str> = key.split('/').collect();
    match parts.as_slice() {
        ["setting", name] => Some(name.rsplit('.').next().unwrap_or_default().replace('_', " ")),
        ["shortcut", command] => Some(format!("shortcut {command}")),
        ["engine", keyword] => Some(format!("search engine {keyword}")),
        ["boost", _] => Some(format!("Boost {}", field(key, "name")?)),
        ["space", id, "name"] => Some(format!("name of the Space {}", space(id)?)),
        ["space", id, "icon" | "theme" | "archive"] => Some(format!("look of the Space {}", space(id)?)),
        ["space", _, "folder", _] => Some(format!("folder {}", field(key, "name")?)),
        ["space", _, "pin", _] => Some(format!("pinned tab {}", field(key, "title").or_else(|| field(key, "url"))?)),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Replica {
    pub joined: bool,
    pub clock: Clock,
    pub spaces: SpaceIds,
    pub seen: BTreeSet<String>,
    pub entries: Entries,
    pub heard: Heard,
    #[serde(skip)]
    away: Entries,
}

pub type Heard = BTreeMap<String, Clock>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shared {
    pub device: String,
    pub entries: Entries,
    pub heard: Heard,
}

impl Replica {
    pub fn leave(&mut self) {
        self.joined = false;
        self.entries.clear();
        self.heard.clear();
        self.away.clear();
    }

    pub fn leave_all_but_own_since(&mut self, last_ms: i64, device: &str) {
        let (own, before) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|(_, entry)| entry.value.is_none() || (entry.stamp.device == device && entry.stamp.wall > last_ms));
        self.leave();
        self.entries = own;
        self.away = before;
    }

    fn deleted_while_away(&mut self, others: &[&Shared]) -> (Entries, Entries) {
        let away = std::mem::take(&mut self.away);
        let gone = |(key, entry): &(&String, &Entry)| {
            let by = &entry.stamp.device;
            let knew = |file: &Shared| file.device == *by || file.heard.get(by).is_some_and(|heard| *heard >= entry.stamp.time());
            entry.value.is_some()
                && (key.starts_with("space/") || key.starts_with("favorite/"))
                && !is_alias(key)
                && !others.iter().any(|file| file.entries.contains_key(*key))
                && others.iter().any(|file| knew(file))
        };
        let last = away.values().map(|entry| entry.stamp.clone()).max().unwrap_or_default();
        let stamp = Stamp { count: last.count.saturating_add(1), ..last };
        let deleted = away.iter().filter(gone).map(|(key, _)| (key.clone(), Entry { stamp: stamp.clone(), value: None })).collect();
        (away, deleted)
    }

    pub fn clashes(&self, settings: &Settings, state: &State, files: &[Shared], device: &str) -> Vec<String> {
        let mut theirs = Entries::new();
        for file in files {
            merge(&mut theirs, &file.entries);
        }
        let defaults = Snapshot::defaults();
        let here = Snapshot::of(settings, state, &self.spaces, &self.entries);
        let unheard = |stamp: &Stamp, own: &Stamp| {
            stamp.time() > self.heard.get(&stamp.device).copied().unwrap_or_default()
                && files
                    .iter()
                    .find(|file| file.device == stamp.device)
                    .is_some_and(|file| file.heard.get(device).copied().unwrap_or_default() < own.time())
        };
        let clash = |key: &str, entry: &Entry| {
            if entry.stamp.device == device {
                return false;
            }
            match self.entries.get(key) {
                Some(own) => {
                    own.stamp.device == device && !same(key, own.value.as_ref(), entry.value.as_ref()) && unheard(&entry.stamp, &own.stamp)
                }
                None if self.joined => false,
                None => here.values.get(key).is_some_and(|value| {
                    !same(key, Some(value), defaults.values.get(key)) && !same(key, Some(value), entry.value.as_ref())
                }),
            }
        };
        let names = |key: &str| {
            let live = |entries: &Entries| live(entries, key).cloned();
            live(&self.entries).or_else(|| here.values.get(key).cloned()).or_else(|| live(&theirs))
        };
        let written = files.iter().filter(|file| file.device != device).flat_map(|file| &file.entries);
        let found = written.filter(|(key, entry)| clash(key, entry)).filter_map(|(key, _)| label_of(key, &names));
        let found: BTreeSet<String> = found.collect();
        found.into_iter().collect()
    }

    pub fn deleted(&self, space: &str) -> bool {
        self.entries.get(&format!("space/{}/name", sync_id(&self.spaces, space))).is_some_and(|entry| entry.value.is_none())
    }

    pub fn lost(&self, state: &State) -> bool {
        !self.seen.is_empty() && !state.spaces.iter().any(|space| self.seen.contains(&space.id))
    }

    pub fn observe(&mut self, settings: &Settings, state: &State, now_ms: i64, device: &str) -> bool {
        if self.lost(state) {
            self.leave();
        }
        self.seen = state.spaces.iter().map(|space| space.id.clone()).collect();
        self.spaces.retain(|local, _| self.seen.contains(local));
        if !self.joined {
            return false;
        }
        let changes = changes(&self.entries, &Snapshot::of(settings, state, &self.spaces, &self.entries), &Snapshot::defaults());
        let changed = !changes.is_empty();
        if changed {
            let stamp = self.clock.tick(now_ms, device);
            record(&mut self.entries, changes, &stamp);
        }
        changed
    }

    pub fn absorb(&mut self, settings: &Settings, state: &State, others: &[Shared], now_ms: i64, device: &str) {
        self.observe(settings, state, now_ms, device);
        restamp_ahead(&mut self.entries, &mut self.clock, now_ms, device);
        let defaults = Snapshot::defaults();
        let returning = !self.away.is_empty();
        let others: Vec<&Shared> = others.iter().filter(|other| !(returning && other.device == device)).collect();
        let (away, deleted) = self.deleted_while_away(&others);
        let mut sources: Vec<Entries> = others.iter().map(|other| other.entries.clone()).collect();
        let mut theirs = Entries::new();
        for source in &mut sources {
            prune(source, &defaults, now_ms);
            merge(&mut theirs, source);
        }
        if !returning {
            prune(&mut self.entries, &defaults, now_ms);
        }
        merge(&mut theirs, &deleted);
        for (by, time) in others.iter().flat_map(|other| &other.heard) {
            let heard = self.heard.entry(by.clone()).or_default();
            *heard = (*heard).max(*time);
        }
        for entry in theirs.values() {
            self.clock.observe(&entry.stamp);
            let heard = self.heard.entry(entry.stamp.device.clone()).or_default();
            *heard = (*heard).max(entry.stamp.time());
        }
        let stamp = self.clock.tick(now_ms, device);
        let known = self.spaces.clone();
        match_spaces(state, &mut self.spaces, &mut self.entries, &theirs, &stamp);
        let mut aliases: Entries =
            self.entries.iter().filter(|(key, _)| is_alias(key)).map(|(key, entry)| (key.clone(), entry.clone())).collect();
        merge(&mut aliases, &theirs.into_iter().filter(|(key, _)| is_alias(key)).collect());
        let ends = alias_ends(&aliases);
        sources.extend([std::mem::take(&mut self.entries), deleted]);
        for source in &mut sources {
            follow_aliases(source, &ends);
            merge(&mut self.entries, source);
        }
        sources.push(away);
        bring_back_spaces(&mut self.entries, &sources, &stamp);
        let joining = !std::mem::replace(&mut self.joined, true);
        let matched: Vec<String> =
            self.spaces.iter().filter(|(local, id)| known.get(*local) != Some(id)).map(|(_, id)| format!("space/{id}/")).collect();
        let snapshot = Snapshot::of(settings, state, &self.spaces, &self.entries);
        let mut added = changes(&self.entries, &snapshot, &defaults);
        added.retain(|(key, value)| {
            value.is_some() && !self.entries.contains_key(key) && (joining || matched.iter().any(|space| key.starts_with(space)))
        });
        record(&mut self.entries, added, &stamp);
    }
}

#[cfg(test)]
mod tests {
    use crate::state::Section;

    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    struct Machine {
        id: String,
        settings: Settings,
        state: State,
        replica: Replica,
        tabs: u64,
    }

    type Folder = BTreeMap<String, Shared>;

    impl Machine {
        fn new(id: &str) -> Self {
            Self { id: id.into(), settings: Settings::default(), state: State::default(), replica: Replica::default(), tabs: 0 }
        }

        fn space(&self, name: &str) -> Option<&Space> {
            self.state.spaces.iter().find(|space| space.name == name)
        }

        fn pin(&mut self, space: &str, url: &str, folder: Option<&str>) -> String {
            self.tabs += 1;
            let mut tab = Tab::new(url);
            tab.id = format!("t{}", self.tabs);
            let id = self.space(space).unwrap().id.clone();
            self.state.open_tab(&id, tab, Section::Pinned, folder, None).unwrap()
        }

        fn pins(&self, space: &str) -> Vec<String> {
            fn walk(nodes: &[Node], at: &str, out: &mut Vec<String>) {
                for node in nodes {
                    match node {
                        Node::Tab(tab) => out.push(format!("{at}{}", tab.pinned_url.clone().unwrap_or_default())),
                        Node::Folder(folder) => walk(&folder.children, &format!("{at}{}/", folder.name), out),
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.space(space).unwrap().pinned, "", &mut out);
            out
        }

        fn observe(&mut self, now: i64) {
            self.replica.observe(&self.settings, &self.state, now, &self.id);
        }

        fn sync(&mut self, folder: &mut Folder, now: i64) -> Vec<String> {
            let others: Vec<Shared> =
                folder.iter().filter(|(id, _)| !self.replica.joined || **id != self.id).map(|(_, file)| file.clone()).collect();
            self.replica.absorb(&self.settings, &self.state, &others, now, &self.id);
            let (settings, arrived) = rebuild_settings(&self.settings, &self.replica.spaces, &self.replica.entries).unwrap();
            self.settings = settings;
            let tabs = &mut self.tabs;
            let mut next = || {
                *tabs += 1;
                format!("t{tabs}")
            };
            let rebuilt = rebuild_state(&mut self.state, &self.replica.spaces, &self.replica.entries, &mut next, &|_| false);
            for id in rebuilt.removed_spaces {
                self.state.remove_space(&id);
            }
            self.replica.observe(&self.settings, &self.state, now, &self.id);
            folder.insert(self.id.clone(), file_of(self));
            arrived
        }
    }

    fn settle(machines: &mut [&mut Machine], folder: &mut Folder, now: i64) {
        for round in 0..3 {
            for machine in machines.iter_mut() {
                machine.sync(folder, now + round);
            }
        }
        let first = &machines[0].replica.entries;
        for machine in machines.iter() {
            assert_eq!(&machine.replica.entries, first, "{} did not settle", machine.id);
        }
    }

    fn entry(wall: i64, count: u32, device: &str, value: Option<Value>) -> Entry {
        Entry { stamp: Stamp { wall, count, device: device.into() }, value }
    }

    fn sample(seed: u64) -> Entries {
        let mut at = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |below: u64| {
            at ^= at << 13;
            at ^= at >> 7;
            at ^= at << 17;
            at % below
        };
        (0..12)
            .map(|_| {
                let value = (next(4) != 0).then(|| json!(next(3)));
                let device = ["a", "b", "c"][next(3) as usize];
                (format!("k{}", next(8)), entry(NOW + next(3) as i64, next(2) as u32, device, value))
            })
            .collect()
    }

    fn joined(a: &Entries, b: &Entries) -> Entries {
        let mut out = a.clone();
        merge(&mut out, b);
        out
    }

    #[test]
    fn merging_is_commutative_associative_and_idempotent() {
        for seed in 1..400 {
            let (a, b, c) = (sample(seed), sample(seed + 1000), sample(seed + 2000));
            assert_eq!(joined(&a, &b), joined(&b, &a));
            assert_eq!(joined(&joined(&a, &b), &c), joined(&a, &joined(&b, &c)));
            assert_eq!(joined(&a, &a), a);
            assert_eq!(joined(&joined(&a, &b), &b), joined(&a, &b));
        }
    }

    #[test]
    fn the_newest_change_wins_and_deletes_count_as_changes() {
        let old: Entries = [("k".to_owned(), entry(NOW, 0, "a", Some(json!(1))))].into();
        let gone: Entries = [("k".to_owned(), entry(NOW, 1, "b", None))].into();
        assert_eq!(live(&joined(&old, &gone), "k"), None);
        let back: Entries = [("k".to_owned(), entry(NOW + 1, 0, "a", Some(json!(2))))].into();
        assert_eq!(live(&joined(&gone, &back), "k"), Some(&json!(2)));
    }

    #[test]
    fn a_slow_clock_still_orders_changes_after_the_ones_it_has_seen() {
        let mut clock = Clock::default();
        let seen = Stamp { wall: NOW + 60_000, count: 4, device: "fast".into() };
        clock.observe(&seen);
        let own = clock.tick(NOW, "slow");
        assert!(own > seen);
        assert!(clock.tick(NOW, "slow") > own);
        let later = clock.tick(NOW + 120_000, "slow");
        assert_eq!((later.wall, later.count), (NOW + 120_000, 0));
        clock.count = u32::MAX;
        let before = Stamp { wall: clock.wall, count: clock.count, device: "slow".into() };
        assert!(clock.tick(NOW, "slow") > before);
    }

    #[test]
    fn own_stamps_from_a_wrong_clock_are_repaired() {
        let mut entries: Entries = [("setting/tabs.lazy_restore".to_owned(), entry(NOW + 400 * DAY_MS, 0, "a", Some(json!(false))))].into();
        let mut clock = Clock { wall: NOW + 400 * DAY_MS, count: 0 };
        restamp_ahead(&mut entries, &mut clock, NOW, "a");
        assert!(entries.values().all(|entry| entry.stamp.wall == NOW));
        assert_eq!(clock.wall, NOW);
    }

    #[test]
    fn deletes_outlive_every_file_that_is_still_read_by_the_most_two_clocks_may_differ() {
        let oldest = NOW - KEEP_DELETED_MS - 2 * MAX_AHEAD_MS;
        let mut entries: Entries = [
            ("favorite/old".to_owned(), entry(oldest - 1, 0, "a", None)),
            ("favorite/new".to_owned(), entry(oldest, 0, "a", None)),
            ("favorite/live".to_owned(), entry(1, 0, "a", Some(json!({})))),
            ("engine/pp".to_owned(), entry(1, 0, "a", None)),
        ]
        .into();
        prune(&mut entries, &Snapshot::defaults(), NOW);
        assert_eq!(entries.keys().collect::<Vec<_>>(), ["engine/pp", "favorite/live", "favorite/new"]);
    }

    fn leaves(prefix: &str, value: &Value, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(fields) if !fields.is_empty() => {
                for (name, field) in fields {
                    leaves(&if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") }, field, out);
                }
            }
            _ => {
                out.insert(prefix.to_owned());
            }
        }
    }

    #[test]
    fn a_setting_is_shared_only_when_it_is_on_the_list() {
        let kept_here = [
            "general.downloads_dir",
            "general.user_agent",
            "general.shortcuts",
            "appearance.sidebar_width",
            "appearance.sidebar_hidden",
            "privacy.shields_off",
            "privacy.forget_on_close",
            "page.vault",
            "page.passkeys",
            "page.cards",
            "page.never_save",
            "page.profiles",
            "page.page_world_eval",
            "page.upload_roots",
            "page.max_parallel",
        ];
        let mut all = BTreeSet::new();
        leaves("", &serde_json::to_value(Settings::default()).unwrap(), &mut all);
        let shared: BTreeSet<String> = SHARED_SETTINGS.iter().map(|key| (*key).to_owned()).collect();
        assert_eq!(shared.len(), SHARED_SETTINGS.len());
        assert!(shared.is_subset(&all), "{:?}", shared.difference(&all));
        let undecided: Vec<&String> = all
            .iter()
            .filter(|key| ["general.", "tabs.", "appearance.", "privacy.", "page."].iter().any(|section| key.starts_with(section)))
            .filter(|key| !shared.contains(*key) && !kept_here.iter().any(|kept| *key == kept || key.starts_with(&format!("{kept}."))))
            .collect();
        assert!(undecided.is_empty(), "decide whether these are shared: {undecided:?}");
        assert!(shared.iter().all(|key| !["agents.", "backup.", "env."].iter().any(|section| key.starts_with(section))));
        let mut settings = serde_json::to_value(Settings::default()).unwrap();
        settings["general"]["brand_new"] = json!("https://example.com/");
        settings["brand_new"] = json!(true);
        assert_eq!(Snapshot::of_settings(&settings, &SpaceIds::new()), Snapshot::defaults());
    }

    #[test]
    fn private_state_never_reaches_the_document() {
        let mut machine = Machine::new("laptop-01");
        machine.settings.general.downloads_dir = Some("/home/ada/SECRET".into());
        machine.settings.general.user_agent = Some("SECRET".into());
        machine.settings.general.new_tab_url = "file:///home/ada/SECRET.html".into();
        machine.settings.privacy.shields_off = vec!["SECRET.test".into()];
        machine.settings.privacy.filter_lists[0].url = "/home/ada/SECRET.txt".into();
        machine.settings.page.never_save = vec!["SECRET.test".into()];
        machine.settings.search_engines.push(SearchEngine {
            keyword: "in".into(),
            name: "Intranet".into(),
            url: "https://example.com/?api_key=SECRET&q=%s".into(),
            suggest_url: None,
            space: None,
        });
        machine.pin("Work", "https://ada:SECRET@example.com/", None);
        machine.pin("Work", "https://example.com/?token=SECRET", None);
        machine.pin("Work", "https://example.com/#access_token=SECRET", None);
        machine.pin("Work", "file:///home/ada/SECRET", None);
        machine.pin("Work", "https://example.com/open", None);
        let agent = machine.pin("Work", "https://agent.test/SECRET", None);
        machine.state.find_tab_mut(&agent).unwrap().owner = Some("SECRET".into());
        let work = machine.space("Work").unwrap().id.clone();
        machine.state.open_tab(&work, Tab::new("https://today.test/SECRET"), Section::Today, None, None).unwrap();
        machine.state.space_mut(&work).unwrap().remember_permission("https://SECRET.test", "camera", true);
        let hidden = machine.state.add_space("SECRET", "x");
        machine.state.space_mut(&hidden).unwrap().ephemeral = true;
        machine.state.add_favorite("https://ada:SECRET@example.com/", "x", None);
        machine.sync(&mut Folder::new(), NOW);
        let text = serde_json::to_string(&machine.replica.entries).unwrap();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(text.contains("https://example.com/open"));
        let store_key = &machine.space("Work").unwrap().store_key;
        assert!(!text.contains(store_key.as_str()));
        for (key, entry) in &machine.replica.entries {
            assert!(entry.value.as_ref().is_none_or(|value| valid(key, value)), "{key}");
        }
    }

    #[test]
    fn values_that_stay_here_are_neither_changed_nor_deleted_elsewhere() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.settings.general.new_tab_url = "https://example.com/".into();
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        b.settings.general.new_tab_url = "file:///b.html".into();
        settle(&mut [&mut b, &mut a], &mut folder, NOW + 10);
        assert_eq!(a.settings.general.new_tab_url, "https://example.com/");
        assert_eq!(b.settings.general.new_tab_url, "file:///b.html");
    }

    #[test]
    fn two_machines_end_up_with_the_same_layout() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.settings.tabs.max_awake_tabs = 4;
        a.settings.general.shortcuts.insert("mute".into(), Some("Ctrl+Shift+Y".into()));
        a.settings.general.shortcuts.insert("tab.reset".into(), None);
        a.settings.search_engines.retain(|engine| engine.keyword != "pp");
        a.state.add_favorite("https://fav.test/", "Fav", None);
        let work = a.space("Work").unwrap().id.clone();
        let docs = a.state.create_folder(&work, "Docs", Section::Pinned, None).unwrap();
        a.pin("Work", "https://one.test/", None);
        a.pin("Work", "https://two.test/", Some(&docs));
        b.pin("Work", "https://three.test/", None);
        let home = a.state.add_space("Home", "h");
        a.settings.search_engines.push(SearchEngine {
            keyword: "h".into(),
            name: "Home".into(),
            url: "https://home.test/?q=%s".into(),
            suggest_url: None,
            space: Some(home),
        });
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        assert_eq!(b.settings, a.settings);
        assert_eq!(b.settings.tabs.max_awake_tabs, 4);
        assert_eq!(b.settings.general.shortcuts["tab.reset"], None);
        assert_eq!(b.state.favorites[0].url, "https://fav.test/");
        assert_eq!(b.pins("Work"), a.pins("Work"));
        assert_eq!(b.pins("Work"), ["Docs/https://two.test/", "https://one.test/", "https://three.test/"]);
        assert!(b.space("Home").is_some());
        assert_eq!(b.state.spaces.len(), 3, "Work is matched by name");
        assert_ne!(b.space("Work").unwrap().store_key, a.space("Work").unwrap().store_key);

        let kept = b.space("Work").unwrap().tabs().iter().find(|tab| tab.url == "https://two.test/").unwrap().id.clone();
        let work = b.space("Work").unwrap().id.clone();
        b.state.space_mut(&work).unwrap().name = "Office".into();
        let folder_id = b.space("Office").unwrap().pinned.iter().find(|node| matches!(node, Node::Folder(_))).unwrap().id().to_owned();
        b.state.space_mut(&work).unwrap().folder_mut(&folder_id).unwrap().name = "Papers".into();
        settle(&mut [&mut b, &mut a], &mut folder, NOW + 100);
        assert_eq!(a.pins("Office"), ["Papers/https://two.test/", "https://one.test/", "https://three.test/"]);
        assert_eq!(b.space("Office").unwrap().tab(&kept).unwrap().url, "https://two.test/");
    }

    #[test]
    fn deletes_travel_and_an_older_machine_does_not_undo_them() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.pin("Work", "https://one.test/", None);
        let two = a.pin("Work", "https://two.test/", None);
        a.state.add_space("Trips", "t");
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        a.state.remove_tab(&two, false);
        let trips = a.space("Trips").unwrap().id.clone();
        a.state.remove_space(&trips);
        a.sync(&mut folder, NOW + 10);
        settle(&mut [&mut b, &mut a], &mut folder, NOW + 20);
        for machine in [&a, &b] {
            assert_eq!(machine.pins("Work"), ["https://one.test/"]);
            assert!(machine.space("Trips").is_none());
        }
    }

    #[test]
    fn deleting_the_only_shared_space_is_not_taken_for_lost_state() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.pin("Work", "https://one.test/", None);
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        let work = a.space("Work").unwrap().id.clone();
        a.state.remove_space(&work);
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 10);
        assert!(a.space("Work").is_none() && b.space("Work").is_none());
    }

    #[test]
    fn a_machine_that_lost_its_layout_takes_the_shared_one_back() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.pin("Work", "https://one.test/", None);
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        a.state = State::default();
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 10);
        assert_eq!(a.pins("Work"), ["https://one.test/"]);
        assert_eq!(b.pins("Work"), ["https://one.test/"]);
    }

    #[test]
    fn joining_takes_shared_values_and_adds_what_is_only_here() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.settings.tabs.max_awake_tabs = 4;
        settle(&mut [&mut a], &mut folder, NOW);
        b.settings.tabs.max_awake_tabs = 7;
        b.settings.appearance.show_url_bar = false;
        settle(&mut [&mut b, &mut a], &mut folder, NOW + 50);
        assert_eq!((a.settings.tabs.max_awake_tabs, b.settings.tabs.max_awake_tabs), (4, 4));
        assert!(!a.settings.appearance.show_url_bar && !b.settings.appearance.show_url_bar);
    }

    #[test]
    fn spaces_made_apart_with_one_name_become_one() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        a.state.add_space("Trips", "a");
        b.state.add_space("trips", "b");
        a.pin("Trips", "https://one.test/", None);
        b.pin("trips", "https://two.test/", None);
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 10);
        for machine in [&a, &b] {
            let trips: Vec<&Space> = machine.state.spaces.iter().filter(|space| space.name.eq_ignore_ascii_case("trips")).collect();
            assert_eq!(trips.len(), 1);
            assert_eq!(trips[0].tabs().len(), 2);
        }
    }

    #[test]
    fn a_boost_from_another_machine_arrives_off_and_stays_the_persons_choice() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        let boost = Boost {
            id: "x1".into(),
            name: "Quiet".into(),
            domain: "example.com".into(),
            css: "a{}".into(),
            js: String::new(),
            enabled: true,
        };
        a.settings.boosts.push(boost);
        a.sync(&mut folder, NOW);
        assert_eq!(b.sync(&mut folder, NOW + 1), ["Quiet"]);
        assert!(!b.settings.boosts[0].enabled && a.settings.boosts[0].enabled);
        b.settings.boosts[0].enabled = true;
        assert!(b.sync(&mut folder, NOW + 2).is_empty());
        a.sync(&mut folder, NOW + 3);
        assert!(a.settings.boosts[0].enabled && b.settings.boosts[0].enabled);
        a.settings.boosts[0].js = "1".into();
        a.sync(&mut folder, NOW + 4);
        assert_eq!(b.sync(&mut folder, NOW + 5), ["Quiet"]);
        assert!(!b.settings.boosts[0].enabled && a.settings.boosts[0].enabled);
        a.settings.boosts.clear();
        a.sync(&mut folder, NOW + 6);
        b.sync(&mut folder, NOW + 7);
        assert!(b.settings.boosts.is_empty());
    }

    #[test]
    fn a_pinned_tab_removed_elsewhere_stays_open_in_today_while_in_use() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        let one = a.pin("Work", "https://one.test/", None);
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        b.state.spaces.iter_mut().find(|space| space.name == "Work").unwrap().pinned.clear();
        b.sync(&mut folder, NOW + 10);
        a.replica.absorb(&a.settings, &a.state, &[folder["machine-b"].clone()], NOW + 11, "machine-a");
        let rebuilt = rebuild_state(&mut a.state, &a.replica.spaces, &a.replica.entries, &mut String::new, &|id| id == one);
        assert!(rebuilt.dropped_tabs.is_empty());
        assert_eq!(a.state.location(&one).unwrap().section, Section::Today);
    }

    #[test]
    fn work_done_in_a_space_after_it_was_deleted_elsewhere_brings_the_whole_space_back() {
        for rename in [false, true] {
            let mut machines = ["machine-a", "machine-b", "machine-c"].map(Machine::new);
            let mut folder = Folder::new();
            let [a, b, c] = &mut machines;
            a.state.add_space("Trips", "t");
            a.pin("Trips", "https://one.test/", None);
            a.pin("Trips", "https://two.test/", None);
            settle(&mut [a, b, c], &mut folder, NOW);
            let trips = a.space("Trips").unwrap().id.clone();
            a.state.remove_space(&trips);
            a.sync(&mut folder, NOW + 10);
            c.sync(&mut folder, NOW + 11);
            assert!(c.space("Trips").is_none());
            if rename {
                b.state.spaces.iter_mut().find(|space| space.name == "Trips").unwrap().name = "Journeys".into();
            } else {
                b.pin("Trips", "https://three.test/", None);
            }
            settle(&mut [b, a, c], &mut folder, NOW + 20);
            let (name, count) = if rename { ("Journeys", 2) } else { ("Trips", 3) };
            for machine in [a, b, c] {
                assert_eq!(machine.pins(name).len(), count, "{} {:?}", machine.id, machine.pins(name));
                assert_eq!(machine.state.spaces.iter().filter(|space| space.name == name).count(), 1);
            }
        }
    }

    #[test]
    fn a_space_deleted_after_the_last_edit_stays_deleted_on_three_machines() {
        let mut machines = ["machine-a", "machine-b", "machine-c"].map(Machine::new);
        let mut folder = Folder::new();
        let [a, b, c] = &mut machines;
        a.state.add_space("Trips", "t");
        a.pin("Trips", "https://one.test/", None);
        settle(&mut [a, b, c], &mut folder, NOW);
        b.pin("Trips", "https://two.test/", None);
        b.observe(NOW + 10);
        let trips = a.space("Trips").unwrap().id.clone();
        a.state.remove_space(&trips);
        a.sync(&mut folder, NOW + 20);
        settle(&mut [c, b, a], &mut folder, NOW + 30);
        assert!([a, b, c].iter().all(|machine| machine.space("Trips").is_none()));
    }

    #[test]
    fn a_clock_that_fell_back_for_a_while_does_not_age_the_changes_made_here() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        b.settings.tabs.max_awake_tabs = 5;
        b.sync(&mut folder, NOW + 10);
        a.settings.tabs.max_awake_tabs = 9;
        a.observe(NOW + 20);
        a.settings.appearance.show_url_bar = false;
        a.observe(1_000);
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 30);
        for machine in [&a, &b] {
            assert_eq!((machine.settings.tabs.max_awake_tabs, machine.settings.appearance.show_url_bar), (9, false));
        }
    }

    #[test]
    fn folders_with_names_too_long_to_share_keep_their_name_and_tabs_here() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        let long = "Papers and notes ".repeat(9);
        let work = a.space("Work").unwrap().id.clone();
        let papers = a.state.create_folder(&work, &long, Section::Pinned, None).unwrap();
        a.pin("Work", "https://one.test/", Some(&papers));
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        b.pin("Work", "https://two.test/", None);
        settle(&mut [&mut b, &mut a], &mut folder, NOW + 10);
        assert_eq!(a.pins("Work"), [format!("{long}/https://one.test/"), "https://two.test/".into()]);
        let short: String = long.chars().take(MAX_NAME).collect();
        assert_eq!(b.pins("Work")[0], format!("{short}/https://one.test/"));
    }

    #[test]
    fn a_tab_removed_from_a_space_that_was_joined_with_another_meanwhile_stays_removed() {
        for _ in 0..8 {
            let mut machines = ["machine-a", "machine-b", "machine-c"].map(Machine::new);
            let mut folder = Folder::new();
            let [a, b, c] = &mut machines;
            settle(&mut [a, b, c], &mut folder, NOW);
            a.pin("Work", "https://one.test/", None);
            settle(&mut [a, c], &mut folder, NOW + 10);
            b.pin("Work", "https://two.test/", None);
            b.sync(&mut folder, NOW + 20);
            a.sync(&mut folder, NOW + 30);
            let one = c.space("Work").unwrap().pinned[0].id().to_owned();
            c.state.remove_tab(&one, false);
            c.observe(NOW + 25);
            settle(&mut [c, b, a], &mut folder, NOW + 40);
            for machine in [a, b, c] {
                assert_eq!(machine.pins("Work"), ["https://two.test/"], "{}", machine.id);
            }
        }
    }

    #[test]
    fn three_machines_at_random_agree_lose_nothing_and_double_nothing() {
        for seed in 1..40u64 {
            let mut at = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |below: usize| {
                at ^= at << 13;
                at ^= at >> 7;
                at ^= at << 17;
                (at % below as u64) as usize
            };
            let mut machines = ["machine-a", "machine-b", "machine-c"].map(Machine::new);
            let skew = [0, 5 * 3_600_000, -7 * 3_600_000];
            let mut folder = Folder::new();
            let (mut added, mut removed, mut lost_spaces) = (BTreeMap::new(), BTreeSet::new(), BTreeSet::new());
            for step in 0..60i64 {
                let which = next(3);
                let now = NOW + step * 60_000 + skew[which];
                let machine = &mut machines[which];
                let spaces: Vec<(String, String)> =
                    machine.state.spaces.iter().map(|space| (space.id.clone(), space.name.clone())).collect();
                let (id, name) = spaces[next(spaces.len())].clone();
                match next(8) {
                    0..3 => {
                        let url = format!("https://p{step}.test/");
                        machine.pin(&name, &url, None);
                        added.insert(url, name);
                    }
                    3 => {
                        let pinned = machine.space(&name).unwrap().pinned.iter().find_map(|node| match node {
                            Node::Tab(tab) => Some((tab.id.clone(), tab.pinned_url.clone().unwrap())),
                            Node::Folder(_) => None,
                        });
                        if let Some((tab, url)) = pinned {
                            machine.state.remove_tab(&tab, false);
                            removed.insert(url);
                        }
                    }
                    4 => {
                        machine.state.add_space(&format!("Space {step}"), "x");
                    }
                    5 if spaces.len() > 2 && next(3) == 0 => {
                        machine.state.remove_space(&id);
                        lost_spaces.insert(name);
                    }
                    _ => {
                        machine.sync(&mut folder, now);
                    }
                }
                machines[which].observe(now);
            }
            let [a, b, c] = &mut machines;
            settle(&mut [a, b, c], &mut folder, NOW + DAY_MS);
            let layout = |machine: &Machine| -> BTreeMap<String, BTreeSet<String>> {
                let spaces = machine.state.spaces.iter();
                let named: Vec<&String> = spaces.clone().map(|space| &space.name).collect();
                assert_eq!(named.iter().collect::<BTreeSet<_>>().len(), named.len(), "seed {seed}: doubled Spaces {named:?}");
                spaces
                    .map(|space| {
                        let pins = machine.pins(&space.name);
                        let unique: BTreeSet<String> = pins.iter().cloned().collect();
                        assert_eq!(unique.len(), pins.len(), "seed {seed}: doubled tabs {pins:?}");
                        (space.name.clone(), unique)
                    })
                    .filter(|(name, pins)| !(pins.is_empty() && ["Personal", "Work"].contains(&name.as_str())))
                    .collect()
            };
            let end = layout(a);
            assert_eq!((layout(b), layout(c)), (end.clone(), end.clone()), "seed {seed}");
            for (url, space) in added.iter().filter(|(_, space)| !lost_spaces.contains(*space)) {
                let here = end.get(space).is_some_and(|pins| pins.contains(url));
                assert_eq!(here, !removed.contains(url), "seed {seed}: {url} in {space}");
            }
        }
    }

    fn file_of(machine: &Machine) -> Shared {
        Shared { device: machine.id.clone(), entries: machine.replica.entries.clone(), heard: machine.replica.heard.clone() }
    }

    fn told(machine: &Machine, files: &[Shared]) -> Vec<String> {
        machine.replica.clashes(&machine.settings, &machine.state, files, &machine.id)
    }

    #[test]
    fn both_machines_are_told_when_one_change_replaced_another_made_apart() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        a.settings.tabs.max_awake_tabs = 5;
        a.observe(NOW + 10);
        b.settings.tabs.max_awake_tabs = 9;
        b.settings.tabs.lazy_restore = !b.settings.tabs.lazy_restore;
        b.observe(NOW + 20);
        let files = [file_of(&a), file_of(&b)];
        for machine in [&a, &b] {
            assert_eq!(told(machine, &files), ["max awake tabs"], "{}", machine.id);
        }
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 30);
        assert_eq!((a.settings.tabs.max_awake_tabs, b.settings.tabs.max_awake_tabs), (9, 9));
        let files = [file_of(&a), file_of(&b)];
        assert!(told(&a, &files).is_empty() && told(&b, &files).is_empty(), "it is said once");
        a.settings.tabs.max_awake_tabs = 6;
        a.observe(NOW + 40);
        let files = [file_of(&a), file_of(&b)];
        assert!(told(&a, &files).is_empty() && told(&b, &files).is_empty(), "a change made after seeing the other is no clash");
    }

    #[test]
    fn joining_names_what_the_shared_values_replace() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        let boost = |css: &str| Boost {
            id: "x1".into(),
            name: "Quiet".into(),
            domain: "example.com".into(),
            css: css.into(),
            js: String::new(),
            enabled: true,
        };
        a.settings.boosts.push(boost("a{}"));
        a.settings.tabs.max_awake_tabs = 4;
        a.sync(&mut folder, NOW);
        b.settings.boosts.push(boost("b{}"));
        assert_eq!(told(&b, &[file_of(&a)]), ["Boost Quiet"]);
    }

    #[test]
    fn changes_made_while_sync_failed_for_months_are_not_replaced_by_older_ones() {
        let (mut a, mut b, mut folder) = (Machine::new("machine-a"), Machine::new("machine-b"), Folder::new());
        a.pin("Work", "https://one.test/", None);
        let two = a.pin("Work", "https://two.test/", None);
        settle(&mut [&mut a, &mut b], &mut folder, NOW);
        a.settings.tabs.max_awake_tabs = 9;
        a.state.remove_tab(&two, false);
        a.observe(NOW + 80 * DAY_MS);
        a.replica.leave_all_but_own_since(NOW + 10, "machine-a");
        settle(&mut [&mut a, &mut b], &mut folder, NOW + 100 * DAY_MS);
        assert_eq!((a.settings.tabs.max_awake_tabs, b.settings.tabs.max_awake_tabs), (9, 9));
        assert_eq!((a.pins("Work"), b.pins("Work")), (vec!["https://one.test/".to_owned()], vec!["https://one.test/".to_owned()]));
    }

    #[test]
    fn what_was_deleted_while_a_machine_was_off_for_months_does_not_come_back() {
        for edited in [false, true] {
            let mut machines = ["machine-a", "machine-b", "machine-c"].map(Machine::new);
            let mut folder = Folder::new();
            let [a, b, c] = &mut machines;
            a.state.add_favorite("https://fav.test/", "Fav", None);
            a.state.add_space("Trips", "t");
            b.state.add_space("Ideas", "i");
            settle(&mut [a, b, c], &mut folder, NOW);
            b.pin("Trips", "https://trip.test/", None);
            let two = a.pin("Work", "https://two.test/", None);
            a.pin("Work", "https://one.test/", None);
            settle(&mut [a, b, c], &mut folder, NOW + 10);
            let trips = a.space("Trips").unwrap().id.clone();
            a.state.remove_space(&trips);
            a.state.remove_tab(&two, false);
            a.state.favorites.clear();
            a.sync(&mut folder, NOW + DAY_MS);
            folder.retain(|id, _| id == "machine-a");
            a.sync(&mut folder, NOW + 120 * DAY_MS);
            if edited {
                b.pin("Trips", "https://new.test/", None);
                b.pin("Ideas", "https://idea.test/", None);
                b.observe(NOW + 100 * DAY_MS);
            }
            b.replica.leave_all_but_own_since(NOW + 12, "machine-b");
            settle(&mut [b, a], &mut folder, NOW + 121 * DAY_MS);
            for machine in [&*a, &*b] {
                assert_eq!(machine.pins("Work"), ["https://one.test/"], "{}", machine.id);
                assert!(machine.state.favorites.is_empty() && machine.space("Ideas").is_some());
                let trips = machine.space("Trips").map(|_| machine.pins("Trips"));
                let whole = vec!["https://trip.test/".to_owned(), "https://new.test/".to_owned()];
                assert_eq!(trips, edited.then_some(whole), "{}", machine.id);
            }
        }
    }

    #[test]
    fn untouched_starting_spaces_are_not_shared() {
        let mut machine = Machine::new("machine-a");
        machine.sync(&mut Folder::new(), NOW);
        assert!(machine.replica.entries.is_empty(), "{:?}", machine.replica.entries);
    }

    #[test]
    fn values_from_other_machines_are_checked() {
        let url = "https://example.com/";
        let good = json!({ "url": url, "title": "x" });
        assert!(valid(&format!("favorite/{}", url_id(url)), &good));
        assert!(valid(&format!("space/s_1/pin/{}.2", url_id(url)), &good));
        for (key, value) in [
            (format!("favorite/{}", url_id("https://other.test/")), good.clone()),
            (format!("space/s_1/pin/{}.1", url_id(url)), good.clone()),
            (format!("favorite/{}", url_id("javascript:alert(1)")), json!({ "url": "javascript:alert(1)", "title": "x" })),
            (format!("favorite/{}", url_id(url)), json!({ "url": url, "title": "x", "cookie": "y" })),
            ("space/s_1/name".into(), json!("  ")),
            ("space/s_1/name".into(), json!("a\nb")),
            ("space/s_1/theme".into(), json!({ "color": "red" })),
            ("space/s_1/same".into(), json!("s_2")),
            ("space/s_1/store_key".into(), json!("x")),
            ("space/../name".into(), json!(1)),
            ("setting/agents.enabled".into(), json!(true)),
            ("setting/backup.target".into(), json!("local")),
            ("setting/general.new_tab_url".into(), json!("javascript:alert(1)")),
            ("order/spaces".into(), json!([1])),
            (boost_key("a"), json!({ "name": "b", "domain": "example.com", "css": "", "js": "" })),
        ] {
            assert!(!valid(&key, &value), "{key} {value}");
        }
    }

    #[test]
    fn documents_are_checked_before_they_are_used() {
        let mut document = Document {
            format: FORMAT,
            device: "machine-a".into(),
            os: "linux".into(),
            written_ms: NOW,
            entries: sample(3),
            heard: Heard::new(),
        };
        let bytes = document.encode().unwrap();
        assert_eq!(Document::decode(&bytes, "machine-a", NOW).unwrap(), document);
        let refused = |bytes: &[u8], device: &str| Document::decode(bytes, device, NOW).unwrap_err();
        assert!(refused(&bytes, "machine-b").contains("another machine"));
        assert!(refused(&bytes[..bytes.len() - 3], "machine-a").contains("damaged"));
        assert!(refused(&vec![b' '; MAX_FILE + 1], "machine-a").contains("too large"));
        assert!(refused(br#"{"format":2,"other":[]}"#, "machine-a").contains("newer"));
        document.entries.insert("k".into(), entry(NOW + MAX_AHEAD_MS + 1, 0, "a", None));
        assert!(refused(&document.encode().unwrap(), "machine-a").contains("clock"));
    }
}
