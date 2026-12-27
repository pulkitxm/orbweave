use serde_json::{Value, json};

use super::Room;
use super::pattern::{HOST_END, HOST_START, NOT_ASCII, escaped, is_host};

const ENTITY_ENDINGS: [&str; 5] = ["[a-z]+", "com\\.[a-z][a-z]", "co\\.[a-z][a-z]", "org\\.[a-z][a-z]", "net\\.[a-z][a-z]"];
const UNKNOWN_SITE: &str = "site the engine cannot name";
const TOO_MANY: &str = "too many sites in one rule";
const MAX_PAIRS: usize = 1 << 18;
const NAME_WEIGHT: usize = 64;
const PAIR_WEIGHT: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Sites {
    pub inside: Vec<String>,
    pub outside: Vec<String>,
}

fn covers(wide: &str, narrow: &str) -> bool {
    let below = |wide: &str, narrow: &str| narrow == wide || narrow.strip_suffix(wide).is_some_and(|rest| rest.ends_with('.'));
    match (wide.strip_suffix(".*"), narrow.strip_suffix(".*")) {
        (Some(wide), Some(narrow)) => below(wide, narrow),
        (Some(wide), None) => {
            let starts = std::iter::once(0).chain(narrow.match_indices('.').map(|(dot, _)| dot + 1));
            starts.map(|start| &narrow[start..]).any(|tail| tail.strip_prefix(wide).is_some_and(|rest| rest.starts_with('.')))
        }
        (None, Some(_)) => false,
        (None, None) => below(wide, narrow),
    }
}

fn address_filters(name: &str) -> Vec<String> {
    match name.strip_suffix(".*") {
        Some(entity) => ENTITY_ENDINGS.iter().map(|ending| format!("{HOST_START}{}\\.{ending}{HOST_END}", escaped(entity))).collect(),
        None => vec![format!("{HOST_START}{}{HOST_END}", escaped(name))],
    }
}

impl Sites {
    pub(super) fn parse(text: &str, separator: char) -> Result<Self, &'static str> {
        let mut sites = Sites::default();
        for part in text.split(separator).map(str::trim).filter(|part| !part.is_empty()) {
            let (names, name) = part.strip_prefix('~').map_or((&mut sites.inside, part), |rest| (&mut sites.outside, rest));
            if !name.is_ascii() {
                return Err(NOT_ASCII);
            }
            let name = name.to_ascii_lowercase();
            if !is_host(name.strip_suffix(".*").unwrap_or(&name)) {
                return Err(UNKNOWN_SITE);
            }
            names.push(name);
        }
        for names in [&mut sites.inside, &mut sites.outside] {
            names.sort_unstable();
            names.dedup();
        }
        if sites.inside.len() * sites.outside.len() > MAX_PAIRS {
            return Err(TOO_MANY);
        }
        Ok(sites)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.inside.is_empty() && self.outside.is_empty()
    }

    pub(super) fn weight(&self) -> usize {
        let names = || self.inside.iter().chain(&self.outside);
        let copies = if names().any(|name| name.ends_with(".*")) { ENTITY_ENDINGS.len() } else { 1 };
        names().map(|name| (name.len() + NAME_WEIGHT) * copies).sum()
    }

    pub(super) fn documents_weight(&self) -> usize {
        if self.inside.is_empty() || self.outside.is_empty() { self.weight() } else { self.weight() * self.inside.len() }
    }

    pub(super) fn leave_out(&mut self, names: &[String], room: &Room) -> bool {
        if !room.take(names.len() * self.inside.len().max(1) * PAIR_WEIGHT) {
            return false;
        }
        let near = |out: &&String| {
            self.inside.is_empty() || self.inside.iter().any(|name| covers(out, name) || covers(name, out) || name.ends_with(".*"))
        };
        let near: Vec<String> = names.iter().filter(near).cloned().collect();
        self.outside.extend(near);
        self.outside.sort_unstable();
        self.outside.dedup();
        true
    }

    pub(super) fn settled(mut self) -> Option<Self> {
        if self.inside.is_empty() {
            return Some(self);
        }
        self.inside.retain(|name| !self.outside.iter().any(|out| covers(out, name)));
        self.outside.retain(|out| self.inside.iter().any(|name| covers(name, out) || name.ends_with(".*")));
        (!self.inside.is_empty()).then_some(self)
    }

    pub(super) fn conditions(&self) -> Vec<Condition> {
        match (self.inside.is_empty(), self.outside.is_empty()) {
            (true, true) => vec![Condition::default()],
            (true, false) => vec![outside(&self.outside)],
            (false, _) => inside(&self.inside),
        }
    }

    pub(super) fn documents(&self) -> Vec<(String, Condition)> {
        if self.inside.is_empty() || self.outside.is_empty() {
            return self.conditions().into_iter().map(|condition| (".*".to_owned(), condition)).collect();
        }
        let filters = self.inside.iter().flat_map(|name| address_filters(name));
        filters.map(|filter| (filter, outside(&self.outside))).collect()
    }

    pub(super) fn describe(&self, value: &mut Value) {
        if !self.inside.is_empty() {
            value["in"] = json!(self.inside);
        }
        if !self.outside.is_empty() {
            value["out"] = json!(self.outside);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Condition(Option<(&'static str, Value)>);

impl Condition {
    pub(super) fn on_page(filters: &[String]) -> Self {
        Condition(Some(("if-top-url", json!(filters))))
    }

    pub(super) fn in_frame(names: &[String]) -> Self {
        Condition(Some(("if-frame-url", json!(names.iter().flat_map(|name| address_filters(name)).collect::<Vec<_>>()))))
    }

    pub(super) fn add_to(&self, trigger: &mut Value) {
        if let Some((name, value)) = &self.0 {
            trigger[*name] = value.clone();
        }
    }
}

fn starred<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    names.map(|name| format!("*{name}")).collect()
}

pub(super) fn inside(names: &[String]) -> Vec<Condition> {
    let (entities, plain): (Vec<&String>, Vec<&String>) = names.iter().partition(|name| name.ends_with(".*"));
    let mut out = Vec::new();
    if !plain.is_empty() {
        out.push(Condition(Some(("if-domain", json!(starred(plain.into_iter()))))));
    }
    if !entities.is_empty() {
        let filters: Vec<String> = entities.into_iter().flat_map(|name| address_filters(name)).collect();
        out.push(Condition::on_page(&filters));
    }
    out
}

fn outside(names: &[String]) -> Condition {
    Condition(Some(if names.iter().any(|name| name.ends_with(".*")) {
        ("unless-top-url", json!(names.iter().flat_map(|name| address_filters(name)).collect::<Vec<_>>()))
    } else {
        ("unless-domain", json!(starred(names.iter())))
    }))
}
