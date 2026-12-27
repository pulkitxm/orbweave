mod cosmetic;
mod network;
mod pattern;
mod report;
mod scriptlet;
mod sites;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use cosmetic::Body;
use network::Rules;
pub use pattern::address_filters;
pub use report::{Fate, Report};
use sites::Sites;

pub const MAX_RULES_PER_LIST: usize = 150_000;
const SELECTORS_PER_RULE: usize = 200;
const ALL_SCRIPTLETS: &str = "+js";
const MAX_WEIGHT: usize = 256 << 20;
const MAX_EXCEPTIONS: usize = MAX_RULES_PER_LIST / 3;
const MAX_REPEATED: usize = MAX_RULES_PER_LIST / 6;
const LIST_FULL: &str = "the list asks for too many rules";

struct Room(Cell<usize>);

impl Room {
    fn new() -> Self {
        Self(Cell::new(MAX_WEIGHT))
    }

    fn take(&self, weight: usize) -> bool {
        let left = self.0.get().checked_sub(weight);
        self.0.set(left.unwrap_or(self.0.get()));
        left.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageRules {
    pub hiding: Vec<Value>,
    pub scripts: Vec<Value>,
    pub neutral: Vec<Value>,
    pub parameters: Vec<Value>,
    pub policies: Vec<Value>,
    pub policies_off: Vec<Value>,
    pub hiding_off: Vec<Value>,
    pub scripts_off: Vec<Value>,
}

impl PageRules {
    pub fn join(&mut self, other: PageRules) {
        self.hiding.extend(other.hiding);
        self.scripts.extend(other.scripts);
        self.neutral.extend(other.neutral);
        self.parameters.extend(other.parameters);
        self.policies.extend(other.policies);
        self.policies_off = other.policies_off;
        self.hiding_off = other.hiding_off;
        self.scripts_off = other.scripts_off;
    }
}

#[derive(Debug, Default)]
pub struct Conversion {
    pub network: Vec<Vec<Value>>,
    pub cosmetic: Vec<Vec<Value>>,
    pub pages: PageRules,
    pub report: Report,
}

#[derive(Default)]
struct Parsed {
    rules: Rules,
    generic: BTreeSet<String>,
    specific: BTreeMap<Sites, BTreeSet<String>>,
    scripted: Vec<cosmetic::Rule>,
    report: Report,
}

#[derive(Default)]
struct Exceptions {
    selectors: HashMap<String, Vec<String>>,
    everywhere: HashSet<String>,
}

impl Exceptions {
    fn sites_for(&self, key: &str, sites: &Sites, room: &Room) -> Option<Sites> {
        if self.everywhere.contains(key) || !room.take(sites.weight()) {
            return None;
        }
        let mut sites = sites.clone();
        if let Some(names) = self.selectors.get(key)
            && !sites.leave_out(names, room)
        {
            return None;
        }
        sites.settled()
    }
}

fn is_rule(line: &str) -> bool {
    let header = line.starts_with('[') && line.ends_with(']') && !line.contains('#');
    !(line.is_empty() || line.starts_with('!') || header || line.starts_with("# ") || line == "#")
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| is_rule(line))
}

fn cancelled(texts: &[&str]) -> HashSet<String> {
    let candidates = texts.iter().flat_map(|text| lines(text)).filter(|line| line.contains("badfilter"));
    candidates.map(network::identity).filter(|(_, cancels)| *cancels).map(|(rule, _)| rule).collect()
}

fn is_exception(line: &str) -> bool {
    line.starts_with("@@") || line.contains("#@")
}

fn read<'a>(lines: impl Iterator<Item = &'a str>, cancelled: &HashSet<String>, by_frame: bool) -> (Parsed, Exceptions) {
    let (mut parsed, mut exceptions) = (Parsed::default(), Exceptions::default());
    parsed.rules.by_frame = by_frame;
    let room = Room::new();
    for line in lines {
        let fate = match cosmetic::parse(line) {
            Some(Ok(rule)) => {
                add_cosmetic(rule, &mut parsed, &mut exceptions);
                Fate::Exact
            }
            Some(Err(reason)) => Fate::Dropped(reason),
            None => add_network(line, cancelled, &mut parsed.rules, &room),
        };
        parsed.report.note(fate);
    }
    (parsed, exceptions)
}

fn add_network(line: &str, cancelled: &HashSet<String>, rules: &mut Rules, room: &Room) -> Fate {
    if !cancelled.is_empty() {
        let (rule, cancels) = network::identity(line);
        if cancels || cancelled.contains(&rule) {
            return Fate::Exact;
        }
    }
    match network::parse(line) {
        Ok(rule) if room.take(rule.weight()) => rule.add_to(rules),
        Ok(_) => Fate::Dropped(LIST_FULL),
        Err(reason) => Fate::Dropped(reason),
    }
}

fn add_cosmetic(rule: cosmetic::Rule, parsed: &mut Parsed, exceptions: &mut Exceptions) {
    if rule.exception {
        if rule.sites.inside.is_empty() {
            exceptions.everywhere.insert(rule.key);
        } else {
            exceptions.selectors.entry(rule.key).or_default().extend(rule.sites.inside);
        }
        return;
    }
    match rule.body {
        Body::Hide(selector) if rule.sites.is_empty() => {
            parsed.generic.insert(selector);
        }
        Body::Hide(selector) => {
            parsed.specific.entry(rule.sites).or_default().insert(selector);
        }
        Body::Scripted(_) | Body::Script(_) => parsed.scripted.push(rule),
    }
}

fn hide(filter: &str, condition: &sites::Condition, selectors: &[&str]) -> Value {
    let mut trigger = json!({ "url-filter": filter });
    condition.add_to(&mut trigger);
    json!({ "trigger": trigger, "action": { "type": "css-display-none", "selector": selectors.join(", ") } })
}

fn hiding_rules(groups: &BTreeMap<Sites, Vec<&str>>) -> Vec<Value> {
    let mut out = Vec::new();
    for (sites, selectors) in groups {
        for (filter, condition) in sites.documents() {
            out.extend(selectors.chunks(SELECTORS_PER_RULE).map(|batch| hide(&filter, &condition, batch)));
        }
    }
    out
}

fn first(rules: &[Value], most: usize) -> &[Value] {
    &rules[..rules.len().min(most)]
}

fn chunks(rules: Vec<Value>, tail: &[Value]) -> Vec<Vec<Value>> {
    let room = MAX_RULES_PER_LIST.saturating_sub(tail.len()).max(1);
    rules.chunks(room).map(|chunk| [chunk, tail].concat()).collect()
}

fn page_guard() -> [Value; 2] {
    let ignore = json!({ "type": "ignore-previous-rules" });
    [
        json!({ "trigger": { "url-filter": ".*", "resource-type": ["document"], "load-context": ["top-frame"] }, "action": ignore }),
        json!({ "trigger": { "url-filter": ".*", "resource-type": ["popup"] }, "action": ignore }),
    ]
}

fn network_lists(rules: Rules, shared: &Rules) -> Vec<Vec<Value>> {
    let Rules { uneven, blocks, important, page_blocks, .. } = rules;
    let mut out = Vec::new();
    let requests = [uneven, blocks].concat();
    if !requests.is_empty() || !important.is_empty() {
        let mut tail = first(&shared.exceptions, MAX_EXCEPTIONS).to_vec();
        tail.extend_from_slice(first(&important, MAX_REPEATED));
        tail.extend(page_guard());
        tail.extend_from_slice(first(&shared.allowed_pages, MAX_REPEATED));
        out = chunks(requests, &tail);
        if out.is_empty() {
            out.push(tail);
        }
    }
    if !page_blocks.is_empty() {
        let tail = [first(&shared.page_exceptions, MAX_EXCEPTIONS), first(&shared.allowed_pages, MAX_REPEATED)].concat();
        out.extend(chunks(page_blocks, &tail));
    }
    out
}

fn off_pages(lists: &[&[Value]]) -> Vec<Value> {
    lists
        .iter()
        .flat_map(|list| list.iter())
        .map(|rule| json!({ "sites": rule["trigger"]["if-domain"], "filters": rule["trigger"]["if-top-url"] }))
        .collect()
}

fn page_rules(parsed: &mut Parsed, exceptions: &Exceptions, shared: &Rules, room: &Room) -> PageRules {
    let mut pages = PageRules {
        neutral: std::mem::take(&mut parsed.rules.neutral),
        parameters: std::mem::take(&mut parsed.rules.parameters),
        policies: std::mem::take(&mut parsed.rules.policies),
        policies_off: shared.policy_exceptions.clone(),
        hiding_off: off_pages(&[&shared.allowed_pages, &shared.no_specific_hiding]),
        scripts_off: off_pages(&[&shared.allowed_pages]),
        ..PageRules::default()
    };
    for rule in std::mem::take(&mut parsed.scripted) {
        let Some(mut sites) = exceptions.sites_for(&rule.key, &rule.sites, room) else {
            continue;
        };
        match rule.body {
            Body::Scripted(entries) if !room.take(sites.weight() * entries.len()) => {}
            Body::Scripted(entries) => {
                for mut entry in entries {
                    sites.describe(&mut entry);
                    pages.hiding.push(entry);
                }
            }
            Body::Script(calls) => {
                if exceptions.everywhere.contains(ALL_SCRIPTLETS) {
                    continue;
                }
                if let Some(names) = exceptions.selectors.get(ALL_SCRIPTLETS)
                    && !sites.leave_out(names, room)
                {
                    continue;
                }
                let Some(sites) = sites.settled().filter(|sites| room.take(sites.weight() * calls.len())) else {
                    continue;
                };
                for call in calls {
                    let mut entry = json!({ "call": call });
                    sites.describe(&mut entry);
                    pages.scripts.push(entry);
                }
            }
            Body::Hide(_) => {}
        }
    }
    pages
}

fn cosmetic_lists(parsed: &Parsed, exceptions: &Exceptions, shared: &Rules, room: &Room) -> Vec<Vec<Value>> {
    let sites_for = |selector: &str, sites: &Sites| {
        let sites = exceptions.sites_for(selector, sites, room)?;
        room.take(sites.documents_weight()).then_some(sites)
    };
    let mut generic: BTreeMap<Sites, Vec<&str>> = BTreeMap::new();
    for selector in &parsed.generic {
        if let Some(sites) = sites_for(selector, &Sites::default()) {
            generic.entry(sites).or_default().push(selector);
        }
    }
    let mut specific: BTreeMap<Sites, Vec<&str>> = BTreeMap::new();
    for (sites, selectors) in &parsed.specific {
        for selector in selectors {
            if let Some(sites) = sites_for(selector, sites) {
                specific.entry(sites).or_default().push(selector);
            }
        }
    }
    let lists = [(generic, &shared.no_generic_hiding), (specific, &shared.no_specific_hiding)];
    let tail = |off: &[Value]| [first(off, MAX_EXCEPTIONS), first(&shared.allowed_pages, MAX_REPEATED)].concat();
    lists.iter().flat_map(|(groups, off)| chunks(hiding_rules(groups), &tail(off))).collect()
}

pub struct Converter {
    cancelled: HashSet<String>,
    exceptions: Exceptions,
    shared: Rules,
}

impl Converter {
    pub fn new(texts: &[&str]) -> Self {
        Self::matching(texts, cfg!(not(windows)))
    }

    pub fn matching(texts: &[&str], by_frame: bool) -> Self {
        let cancelled = cancelled(texts);
        let lines = texts.iter().flat_map(|text| lines(text)).filter(|line| is_exception(line));
        let (parsed, exceptions) = read(lines, &cancelled, by_frame);
        Self { cancelled, exceptions, shared: parsed.rules }
    }

    pub fn convert(&self, text: &str) -> Conversion {
        let (mut parsed, _) = read(lines(text), &self.cancelled, self.shared.by_frame);
        let room = Room::new();
        let pages = page_rules(&mut parsed, &self.exceptions, &self.shared, &room);
        let cosmetic = cosmetic_lists(&parsed, &self.exceptions, &self.shared, &room);
        Conversion { network: network_lists(parsed.rules, &self.shared), cosmetic, pages, report: parsed.report }
    }
}

pub fn convert(text: &str) -> Conversion {
    Converter::new(&[text]).convert(text)
}

#[cfg(test)]
mod tests;
