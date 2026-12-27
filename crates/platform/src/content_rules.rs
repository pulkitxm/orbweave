use std::cell::Cell;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::dangerous_sites::MAX_HOST;

const HOST_START: &str = "^[^:]+://+([^:/]+\\.)?";
const STAR: u8 = 0xFF;
const END: u8 = 0xFE;
const MANY: u8 = 0xFD;
const MAYBE: u8 = 0xFC;
const CLASS: u8 = 0x80;
const MAX_CLASSES: usize = 100;
const MAX_VARIANTS: usize = 16;
const MAX_PREFIX: usize = 24;
const MAX_REPEATS: usize = 1000;
const MAX_STEPS: usize = 1 << 22;
const LONG_GRAM: usize = 5;
const SHORT_GRAM: usize = 3;
const HISTOGRAM_BITS: u32 = 18;
const COMMON_WEIGHT: u32 = 1 << 20;
const COMMON_TEXT: &[&str] =
    &["https://www.", "http://www.", ".com/", ".net/", ".org/", ".html", ".php", "/index.", "/images/", ".js", ".css"];
const SCAN: u16 = u16::MAX;
const NO_CONDITION: u32 = u32::MAX;
const HIDE: &str = "{display:none!important}\n";

const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01B3;
const PREFIX_SEED: u64 = 1;
const LONG_SEED: u64 = 2;
const SHORT_SEED: u64 = 3;
const DOMAIN_SEED: u64 = 4;

const SHARED_SUFFIXES: &[&str] = &[
    "appspot.com",
    "azurewebsites.net",
    "blogspot.com",
    "cloudfront.net",
    "firebaseapp.com",
    "github.io",
    "gitlab.io",
    "herokuapp.com",
    "netlify.app",
    "pages.dev",
    "vercel.app",
    "web.app",
    "workers.dev",
];
const COUNTRY_CATEGORIES: &[&str] =
    &["ac", "co", "com", "edu", "go", "gob", "gov", "gv", "ltd", "me", "mil", "ne", "net", "nom", "or", "org", "plc", "sch"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kinds(u16);

impl Kinds {
    pub(crate) const PAGE: Kinds = Kinds(1);
    pub(crate) const FRAME: Kinds = Kinds(1 << 1);
    pub(crate) const IMAGE: Kinds = Kinds(1 << 2);
    pub(crate) const STYLE: Kinds = Kinds(1 << 3);
    pub(crate) const SCRIPT: Kinds = Kinds(1 << 4);
    pub(crate) const FONT: Kinds = Kinds(1 << 5);
    pub(crate) const FETCH: Kinds = Kinds(1 << 6);
    pub(crate) const WEBSOCKET: Kinds = Kinds(1 << 7);
    pub(crate) const PING: Kinds = Kinds(1 << 8);
    pub(crate) const MEDIA: Kinds = Kinds(1 << 9);
    pub(crate) const REPORT: Kinds = Kinds(1 << 10);
    pub(crate) const POPUP: Kinds = Kinds(1 << 11);
    pub(crate) const OTHER: Kinds = Kinds(1 << 12);
    const SVG: Kinds = Kinds(1 << 13);
    const EVERY: Kinds = Kinds(u16::MAX);
    const NAMED_ONLY: Kinds = Kinds(Self::PAGE.0 | Self::POPUP.0);

    const fn with(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }

    const fn meets(self, other: Kinds) -> bool {
        self.0 & other.0 != 0
    }

    fn named(name: &str) -> Option<Kinds> {
        Some(match name {
            "document" => Self::PAGE.with(Self::FRAME),
            "top-document" => Self::PAGE,
            "child-document" => Self::FRAME,
            "image" => Self::IMAGE,
            "style-sheet" => Self::STYLE,
            "script" => Self::SCRIPT,
            "font" => Self::FONT,
            "raw" => Self::FETCH.with(Self::WEBSOCKET).with(Self::PING).with(Self::OTHER),
            "fetch" => Self::FETCH,
            "websocket" => Self::WEBSOCKET,
            "ping" => Self::PING,
            "media" => Self::MEDIA,
            "csp-report" => Self::REPORT,
            "popup" => Self::POPUP,
            "other" => Self::OTHER,
            "svg-document" => Self::SVG,
            _ => return None,
        })
    }

    pub(crate) fn of_context(context: i32, frame: bool) -> Kinds {
        match context {
            1 if frame => Self::FRAME,
            1 => Self::PAGE,
            2 => Self::STYLE,
            3 => Self::IMAGE,
            4 | 9 => Self::MEDIA,
            5 => Self::FONT,
            6 => Self::SCRIPT,
            7 | 8 | 10 => Self::FETCH,
            11 => Self::WEBSOCKET,
            14 => Self::PING,
            15 => Self::REPORT,
            _ => Self::OTHER,
        }
    }
}

fn mix(value: u64, seed: u64) -> u64 {
    let mut hash = (value ^ seed.wrapping_mul(FNV_START)).wrapping_mul(MIX);
    hash ^= hash >> 32;
    hash = hash.wrapping_mul(MIX);
    hash ^ (hash >> 29)
}

fn extend(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
}

fn text_hash(text: &[u8]) -> u64 {
    text.iter().fold(FNV_START, |hash, byte| extend(hash, *byte))
}

fn gram(window: &[u8]) -> u64 {
    let packed = window.iter().fold(0, |packed, byte| packed << 8 | u64::from(*byte));
    mix(packed, if window.len() == LONG_GRAM { LONG_SEED } else { SHORT_SEED })
}

fn slot(hash: u64) -> usize {
    (hash >> (64 - HISTOGRAM_BITS)) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Class {
    ascii: u128,
    rest: bool,
}

impl Class {
    const ANY: Class = Class { ascii: u128::MAX, rest: true };

    fn holds(self, byte: u8) -> bool {
        if byte < 128 { self.ascii >> byte & 1 == 1 } else { self.rest }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    None,
    Start,
    Host,
}

struct Pattern {
    anchor: Anchor,
    ops: Vec<u8>,
}

fn class_op(classes: &mut Vec<Class>, class: Class) -> Result<u8, String> {
    let index = match classes.iter().position(|known| *known == class) {
        Some(index) => index,
        None if classes.len() < MAX_CLASSES => {
            classes.push(class);
            classes.len() - 1
        }
        None => return Err("too many character classes".to_string()),
    };
    Ok(CLASS + index as u8)
}

fn parse_class(source: &[u8], at: &mut usize, exact_case: bool) -> Option<Class> {
    let negated = source.get(*at) == Some(&b'^');
    *at += usize::from(negated);
    let mut ascii = 0u128;
    let first = *at;
    loop {
        let mut low = *source.get(*at)?;
        *at += 1;
        if low == b']' && *at > first + 1 {
            break;
        }
        if low == b'\\' {
            low = *source.get(*at).filter(|byte| !byte.is_ascii_alphanumeric())?;
            *at += 1;
        }
        let mut high = low;
        if source.get(*at) == Some(&b'-') && source.get(*at + 1).is_some_and(|byte| *byte != b']') {
            high = source[*at + 1];
            *at += 2;
        }
        if low > high || high >= 128 {
            return None;
        }
        for byte in low..=high {
            ascii |= 1 << byte;
            if !exact_case {
                ascii |= 1 << byte.to_ascii_lowercase() | 1 << byte.to_ascii_uppercase();
            }
        }
    }
    Some(Class { ascii: if negated { !ascii } else { ascii }, rest: negated })
}

fn parse_pattern(filter: &str, exact_case: bool, classes: &mut Vec<Class>) -> Result<Vec<Pattern>, String> {
    let refuse = || format!("unsupported url-filter {filter}");
    let (mut anchor, body) = match (filter.strip_prefix(HOST_START), filter.strip_prefix('^')) {
        (Some(rest), _) => (Anchor::Host, rest),
        (None, Some(rest)) => (Anchor::Start, rest),
        (None, None) => (Anchor::None, filter),
    };
    if !body.is_ascii() {
        return Err(refuse());
    }
    let source = body.as_bytes();
    let mut variants: Vec<Vec<u8>> = vec![Vec::new()];
    let mut at = 0;
    while at < source.len() {
        let byte = source[at];
        at += 1;
        let op = match byte {
            b'\\' => {
                let escaped = *source.get(at).filter(|byte| !byte.is_ascii_alphanumeric()).ok_or_else(refuse)?;
                at += 1;
                escaped
            }
            b'$' if at == source.len() => {
                variants.iter_mut().for_each(|ops| ops.push(END));
                break;
            }
            b'.' => class_op(classes, Class::ANY)?,
            b'[' => {
                let class = parse_class(source, &mut at, exact_case).ok_or_else(refuse)?;
                class_op(classes, class)?
            }
            b'(' | b')' | b'|' | b'{' | b'}' | b'^' | b'$' | b'*' | b'+' | b'?' | b']' => return Err(refuse()),
            byte if exact_case => byte,
            byte => byte.to_ascii_lowercase(),
        };
        let mut repeated = |ops: &[u8]| -> Result<Vec<u8>, String> {
            let class = if op < CLASS { class_op(classes, Class { ascii: 1 << op, rest: false })? } else { op };
            Ok([ops, &[class]].concat())
        };
        match source.get(at) {
            Some(b'*') if byte == b'.' => {
                at += 1;
                variants.iter_mut().filter(|ops| ops.last() != Some(&STAR)).for_each(|ops| ops.push(STAR));
            }
            Some(b'?') if variants.len() * 2 > MAX_VARIANTS => {
                at += 1;
                let more = repeated(&[MAYBE])?;
                variants.iter_mut().for_each(|ops| ops.extend(&more));
            }
            Some(b'?') => {
                at += 1;
                let without = variants.clone();
                variants.iter_mut().for_each(|ops| ops.push(op));
                variants.extend(without);
            }
            Some(sign @ (b'*' | b'+')) => {
                at += 1;
                let mut more = repeated(&[MANY])?;
                if *sign == b'+' {
                    more.insert(0, op);
                }
                variants.iter_mut().for_each(|ops| ops.extend(&more));
            }
            _ => variants.iter_mut().for_each(|ops| ops.push(op)),
        }
    }
    if anchor == Anchor::Start && variants.iter().all(|ops| ops.first() == Some(&STAR)) {
        anchor = Anchor::None;
    }
    if variants.iter().any(|ops| ops.iter().filter(|op| matches!(**op, MANY | MAYBE)).count() > MAX_REPEATS) {
        return Err(refuse());
    }
    let patterns = variants.into_iter().map(|mut ops| {
        if anchor == Anchor::None && ops.first() == Some(&STAR) {
            ops.remove(0);
        }
        if ops.last() == Some(&STAR) {
            ops.pop();
        }
        Pattern { anchor, ops }
    });
    Ok(patterns.collect())
}

struct Steps(Cell<usize>);

impl Steps {
    fn new() -> Self {
        Self(Cell::new(MAX_STEPS))
    }

    fn spend(&self, steps: usize) -> bool {
        let left = self.0.get().saturating_sub(steps);
        self.0.set(left);
        left > 0
    }
}

fn run(ops: &[u8], classes: &[Class], text: &[u8], start: usize, floating: bool, steps: &Steps) -> bool {
    let (mut op, mut at) = (0, start);
    let mut retry = floating.then_some((0, start));
    while let Some(&code) = ops.get(op) {
        if !steps.spend(1) {
            return false;
        }
        if code == STAR {
            op += 1;
            retry = Some((op, at));
            continue;
        }
        if matches!(code, MANY | MAYBE) {
            let class = classes[usize::from(ops[op + 1] - CLASS)];
            let most = if code == MAYBE { 1 } else { text.len() };
            let count = text.get(at..).unwrap_or_default().iter().take(most).take_while(|byte| class.holds(**byte)).count();
            if steps.spend(count) && (0..=count).any(|count| run(&ops[op + 2..], classes, text, at + count, false, steps)) {
                return true;
            }
        }
        let matched = match text.get(at) {
            _ if matches!(code, MANY | MAYBE) => false,
            None => code == END,
            Some(_) if code == END => false,
            Some(&byte) if code < CLASS => byte == code,
            Some(&byte) => classes[usize::from(code - CLASS)].holds(byte),
        };
        if matched {
            op += 1;
            at += 1;
            continue;
        }
        match &mut retry {
            Some((from, tried)) if *tried < text.len() => {
                *tried += 1;
                (op, at) = (*from, *tried);
            }
            _ => return false,
        }
    }
    true
}

pub(crate) fn bare_address(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if host.starts_with('[') { host.split_inclusive(']').next()? } else { host.split(':').next()? };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn registrable(host: &str) -> &str {
    let numeric = host.starts_with('[') || host.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.');
    if numeric {
        return host;
    }
    let tail = |labels: usize| host.rmatch_indices('.').nth(labels - 1).map_or(host, |(dot, _)| &host[dot + 1..]);
    let pair = tail(2);
    let country = pair.split_once('.').is_some_and(|(category, zone)| zone.len() == 2 && COUNTRY_CATEGORIES.contains(&category));
    if country || SHARED_SUFFIXES.contains(&pair) { tail(3) } else { pair }
}

fn domain_key(domain: &str) -> u64 {
    mix(text_hash(domain.as_bytes()), DOMAIN_SEED)
}

pub(crate) struct Page {
    url: String,
    lower: String,
    host: String,
    labels: Vec<usize>,
    domains: Vec<u64>,
}

impl Page {
    pub(crate) fn new(url: &str) -> Self {
        let url = bare_address(url).to_string();
        let host = host_of(&url).unwrap_or_default();
        let mut domains = Vec::new();
        if !host.is_empty() {
            domains.push(domain_key(&host));
            let starts = std::iter::once(0).chain(host.match_indices('.').map(|(dot, _)| dot + 1));
            let names = starts.map(|start| &host[start..]).filter(|name| name.len() <= MAX_HOST);
            domains.extend(names.map(|name| domain_key(&format!("*{name}"))));
        }
        Self { lower: url.to_ascii_lowercase(), labels: label_starts(url.as_bytes()), host, url, domains }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn framing(&self, frame: &str) -> Self {
        let mut domains = Page::new(frame).domains;
        domains.extend(&self.domains);
        Self { url: self.url.clone(), lower: self.lower.clone(), labels: self.labels.clone(), host: self.host.clone(), domains }
    }

    pub(crate) fn host(&self) -> Option<&str> {
        (!self.host.is_empty()).then_some(self.host.as_str())
    }
}

pub(crate) struct Request<'a> {
    url: &'a str,
    lower: String,
    kinds: Kinds,
    third_party: bool,
    page: &'a Page,
    labels: Vec<usize>,
    steps: Steps,
}

impl<'a> Request<'a> {
    pub(crate) fn new(url: &'a str, kinds: Kinds, page: &'a Page) -> Self {
        let url = bare_address(url);
        let host = host_of(url).unwrap_or_default();
        let third_party = registrable(&host) != registrable(&page.host);
        let labels = label_starts(url.as_bytes());
        Self { url, lower: url.to_ascii_lowercase(), kinds, third_party, page, labels, steps: Steps::new() }
    }

    fn text(&self, exact_case: bool) -> &[u8] {
        if exact_case { self.url.as_bytes() } else { self.lower.as_bytes() }
    }
}

fn label_starts(url: &[u8]) -> Vec<usize> {
    let Some(colon) = url.iter().position(|byte| *byte == b':').filter(|colon| *colon > 0 && url[*colon..].starts_with(b"://")) else {
        return Vec::new();
    };
    let start = colon + 1 + url[colon + 1..].iter().take_while(|byte| **byte == b'/').count();
    let host = url[start..].iter().take_while(|byte| !matches!(byte, b':' | b'/')).enumerate();
    let after_dots = host.filter(|(index, byte)| *index > 0 && **byte == b'.').map(|(index, _)| start + index + 1);
    std::iter::once(start).chain(after_dots).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Block,
    Ignore,
    Https,
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Neutral {
    Script,
    Style,
    Page,
    Text,
    Image,
}

impl Neutral {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "js" => Self::Script,
            "css" => Self::Style,
            "html" => Self::Page,
            "text" => Self::Text,
            "image" => Self::Image,
            _ => return None,
        })
    }

    pub(crate) fn file(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Script => ("text/javascript", b"(function () {})();"),
            Self::Style => ("text/css", b""),
            Self::Page => ("text/html", b"<!doctype html><title></title>"),
            Self::Text => ("text/plain", b""),
            Self::Image => (
                "image/gif",
                b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;",
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct Rule {
    ops: u32,
    order: u32,
    condition: u32,
    length: u16,
    offset: u16,
    kinds: Kinds,
    anchor: Anchor,
    action: Action,
    exact_case: bool,
    third_party: Option<bool>,
    in_frame: Option<bool>,
    named: bool,
    neutral: Option<Neutral>,
}

enum Condition {
    Domains { hosts: Box<[u64]>, inside: bool },
    Address { patterns: Vec<Pattern>, exact_case: bool, inside: bool },
}

impl Condition {
    fn holds(&self, page: &Page, classes: &[Class], steps: &Steps) -> bool {
        match self {
            Condition::Domains { hosts, inside } => page.domains.iter().any(|domain| hosts.binary_search(domain).is_ok()) == *inside,
            Condition::Address { patterns, exact_case, inside } => {
                let text = if *exact_case { page.url.as_bytes() } else { page.lower.as_bytes() };
                patterns.iter().any(|pattern| matches_somewhere(pattern.anchor, &pattern.ops, classes, text, &page.labels, steps))
                    == *inside
            }
        }
    }
}

fn matches_somewhere(anchor: Anchor, ops: &[u8], classes: &[Class], text: &[u8], labels: &[usize], steps: &Steps) -> bool {
    match anchor {
        Anchor::None => run(ops, classes, text, 0, true, steps),
        Anchor::Start => run(ops, classes, text, 0, false, steps),
        Anchor::Host => labels.iter().any(|label| run(ops, classes, text, *label, false, steps)),
    }
}

#[derive(Default)]
struct Table {
    present: Vec<u64>,
    starts: Vec<u32>,
    items: Vec<u32>,
    shift: u32,
}

impl Table {
    fn build(entries: &[(u64, u32)]) -> Self {
        if entries.is_empty() {
            return Self::default();
        }
        let bits = entries.len().next_power_of_two().trailing_zeros().max(1);
        let shift = 64 - bits;
        let mut present = vec![0u64; (1 << bits) / 4 + 1];
        let mask = present.len() as u64;
        let mut starts = vec![0u32; (1 << bits) + 1];
        for (key, _) in entries {
            present[(key % mask) as usize] |= 1 << (key >> 20 & 63);
            starts[(key >> shift) as usize + 1] += 1;
        }
        for index in 1..starts.len() {
            starts[index] += starts[index - 1];
        }
        let mut next = starts.clone();
        let mut items = vec![0u32; entries.len()];
        for (key, item) in entries {
            let bucket = (key >> shift) as usize;
            items[next[bucket] as usize] = *item;
            next[bucket] += 1;
        }
        Self { present, starts, items, shift }
    }

    fn find(&self, key: u64) -> &[u32] {
        if self.present.is_empty() || self.present[(key % self.present.len() as u64) as usize] >> (key >> 20 & 63) & 1 == 0 {
            return &[];
        }
        let bucket = (key >> self.shift) as usize;
        &self.items[self.starts[bucket] as usize..self.starts[bucket + 1] as usize]
    }
}

#[derive(Default)]
struct Section {
    rules: Vec<Rule>,
    prefixes: Table,
    long: Table,
    short: Table,
    domains: Table,
    unindexed: Vec<u32>,
    prefix_lengths: u32,
}

impl Section {
    fn build(mut rules: Vec<Rule>, ops: &[u8], conditions: &[Condition], weights: &[u32]) -> Self {
        let mut section = Section::default();
        let (mut prefixes, mut long, mut short, mut domains) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (index, rule) in rules.iter_mut().enumerate() {
            let item = index as u32;
            let body = &ops[rule.ops as usize..][..usize::from(rule.length)];
            let literal = body.iter().take_while(|op| **op < CLASS).count().min(MAX_PREFIX);
            if rule.anchor == Anchor::Host && literal > 0 {
                let hash = body[..literal].iter().fold(FNV_START, |hash, byte| extend(hash, byte.to_ascii_lowercase()));
                prefixes.push((mix(hash, PREFIX_SEED), item));
                section.prefix_lengths |= 1 << literal;
                rule.offset = 0;
                continue;
            }
            let inside = match conditions.get(rule.condition as usize) {
                Some(Condition::Domains { hosts, inside: true }) => Some(hosts),
                _ => None,
            };
            match (rarest_gram(body, weights), inside) {
                (Some(choice), None) | (Some(choice @ Choice { weight: 0..COMMON_WEIGHT, .. }), Some(_)) => {
                    let first_segment = !body[..choice.at].iter().any(|op| matches!(*op, STAR | MANY | MAYBE));
                    if rule.anchor != Anchor::Host && first_segment {
                        rule.offset = u16::try_from(choice.at).unwrap_or(SCAN);
                    }
                    if choice.length == LONG_GRAM { long.push((choice.key, item)) } else { short.push((choice.key, item)) }
                }
                (_, Some(hosts)) => domains.extend(hosts.iter().map(|host| (*host, item))),
                (None, None) => section.unindexed.push(item),
            }
        }
        rules.shrink_to_fit();
        section.rules = rules;
        section.prefixes = Table::build(&prefixes);
        section.long = Table::build(&long);
        section.short = Table::build(&short);
        section.domains = Table::build(&domains);
        section
    }

    fn candidates(&self, request: &Request<'_>, mut visit: impl FnMut(usize, &Rule, Option<usize>)) {
        let mut offer = |items: &[u32], at: Option<usize>| {
            items.iter().map(|item| *item as usize).for_each(|item| visit(item, &self.rules[item], at));
        };
        let text = request.lower.as_bytes();
        for label in &request.labels {
            let mut hash = FNV_START;
            for (index, byte) in text[*label..].iter().take(MAX_PREFIX).enumerate() {
                hash = extend(hash, *byte);
                if self.prefix_lengths >> (index + 1) & 1 == 1 {
                    offer(self.prefixes.find(mix(hash, PREFIX_SEED)), Some(*label));
                }
            }
        }
        for (at, window) in text.windows(SHORT_GRAM).enumerate() {
            offer(self.short.find(gram(window)), Some(at));
        }
        for (at, window) in text.windows(LONG_GRAM).enumerate() {
            offer(self.long.find(gram(window)), Some(at));
        }
        for domain in &request.page.domains {
            offer(self.domains.find(*domain), None);
        }
        offer(&self.unindexed, None);
    }
}

struct Choice {
    key: u64,
    weight: u32,
    at: usize,
    length: usize,
}

fn grams(ops: &[u8], length: usize) -> impl Iterator<Item = (usize, u64)> + '_ {
    ops.windows(length).enumerate().filter(|(_, window)| window.iter().all(|op| *op < CLASS)).map(move |(at, window)| {
        let mut lower = [0u8; LONG_GRAM];
        lower[..length].copy_from_slice(window);
        lower.make_ascii_lowercase();
        (at, gram(&lower[..length]))
    })
}

fn rarest_gram(ops: &[u8], weights: &[u32]) -> Option<Choice> {
    let rarest = |length: usize| {
        let choices = grams(ops, length).map(|(at, key)| Choice { key, weight: weights[slot(key)], at, length });
        choices.min_by_key(|choice| choice.weight)
    };
    rarest(LONG_GRAM).or_else(|| rarest(SHORT_GRAM))
}

fn gram_weights(ops: &[u8]) -> Vec<u32> {
    let mut weights = vec![0u32; 1 << HISTOGRAM_BITS];
    for length in [SHORT_GRAM, LONG_GRAM] {
        for (_, key) in grams(ops, length) {
            weights[slot(key)] += 1;
        }
        for (_, key) in COMMON_TEXT.iter().flat_map(|text| grams(text.as_bytes(), length)) {
            weights[slot(key)] += COMMON_WEIGHT;
        }
    }
    weights
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Verdict {
    pub block: bool,
    pub https: bool,
    pub neutral: Option<Neutral>,
}

pub(crate) struct RuleList {
    ops: Vec<u8>,
    classes: Vec<Class>,
    conditions: Vec<Condition>,
    network: Section,
    cosmetic: Section,
    selectors: String,
    spans: Vec<(u32, u32)>,
    shared_css: String,
    shared_order: u32,
}

#[derive(Default)]
struct Trigger {
    patterns: Vec<Pattern>,
    kinds: Option<Kinds>,
    exact_case: bool,
    third_party: Option<bool>,
    in_frame: Option<bool>,
    condition: Option<Condition>,
}

fn strings(value: &Value) -> Result<Vec<&str>, String> {
    let items = value.as_array().filter(|items| !items.is_empty()).ok_or("a trigger list is empty or not a list")?;
    items.iter().map(|item| item.as_str().ok_or_else(|| "a trigger list holds something other than text".to_string())).collect()
}

fn either(value: &Value, no: &str, yes: &str) -> Result<Option<bool>, String> {
    let names = strings(value)?;
    if let Some(unknown) = names.iter().find(|name| **name != no && **name != yes) {
        return Err(format!("unknown trigger value {unknown}"));
    }
    Ok(match (names.contains(&no), names.contains(&yes)) {
        (true, true) => None,
        (_, yes) => Some(yes),
    })
}

fn parse_trigger(trigger: &Value, classes: &mut Vec<Class>) -> Result<Trigger, String> {
    let fields = trigger.as_object().ok_or("a rule has no trigger")?;
    let flag = |name: &str| trigger[name].as_bool().unwrap_or(false);
    let mut out = Trigger { exact_case: flag("url-filter-is-case-sensitive"), ..Trigger::default() };
    for (name, value) in fields {
        let condition = match name.as_str() {
            "url-filter" => {
                out.patterns = parse_pattern(value.as_str().unwrap_or_default(), out.exact_case, classes)?;
                continue;
            }
            "url-filter-is-case-sensitive" | "top-url-filter-is-case-sensitive" => continue,
            "resource-type" => {
                let kinds =
                    strings(value)?.into_iter().map(|kind| Kinds::named(kind).ok_or_else(|| format!("unknown resource type {kind}")));
                out.kinds = Some(kinds.collect::<Result<Vec<_>, _>>()?.into_iter().fold(Kinds(0), Kinds::with));
                continue;
            }
            "load-type" => {
                out.third_party = either(value, "first-party", "third-party")?;
                continue;
            }
            "load-context" => {
                out.in_frame = either(value, "top-frame", "child-frame")?;
                continue;
            }
            "if-domain" | "unless-domain" => {
                let mut hosts: Vec<u64> = strings(value)?.into_iter().map(|domain| domain_key(&domain.to_ascii_lowercase())).collect();
                hosts.sort_unstable();
                hosts.dedup();
                Condition::Domains { hosts: hosts.into_boxed_slice(), inside: name == "if-domain" }
            }
            "if-top-url" | "unless-top-url" => {
                let exact_case = flag("top-url-filter-is-case-sensitive");
                let mut patterns = Vec::new();
                for filter in strings(value)? {
                    patterns.extend(parse_pattern(filter, exact_case, classes)?);
                }
                Condition::Address { patterns, exact_case, inside: name == "if-top-url" }
            }
            _ => return Err(format!("unknown trigger {name}")),
        };
        if out.condition.replace(condition).is_some() {
            return Err("a rule has more than one page condition".to_string());
        }
    }
    if trigger["url-filter"].as_str().is_none_or(str::is_empty) {
        return Err("a rule has no url-filter".to_string());
    }
    Ok(out)
}

fn each_rule(json: &str, mut take: impl FnMut(Value) -> Result<(), String>) -> Result<(), String> {
    let mut rest = json.trim_start().strip_prefix('[').ok_or("the rule list is not a list")?.trim_start();
    while !rest.starts_with(']') {
        let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        let value = values.next().ok_or("the rule list ends early")?.map_err(|error| error.to_string())?;
        rest = rest[values.byte_offset()..].trim_start();
        take(value)?;
        match rest.strip_prefix(',') {
            Some(after) => rest = after.trim_start(),
            None if rest.starts_with(']') => {}
            None => return Err("the rule list is malformed".to_string()),
        }
    }
    Ok(())
}

impl RuleList {
    pub(crate) fn parse(json: &str) -> Result<Self, String> {
        let mut classes = Vec::new();
        let mut ops: Vec<u8> = Vec::new();
        let mut conditions = Vec::new();
        let (mut network, mut cosmetic) = (Vec::new(), Vec::new());
        let mut selectors = String::new();
        let mut spans = Vec::new();
        let mut order = 0u32;
        each_rule(json, |rule| {
            let trigger = parse_trigger(&rule["trigger"], &mut classes)?;
            let action = match rule["action"]["type"].as_str().unwrap_or_default() {
                "block" => Action::Block,
                "ignore-previous-rules" => Action::Ignore,
                "make-https" => Action::Https,
                "css-display-none" => Action::Hide,
                other => return Err(format!("unsupported action {other}")),
            };
            let rule_neutral = rule["action"]["neutral"].as_str().and_then(Neutral::named);
            let mut span = (0, 0);
            if action == Action::Hide {
                let selector =
                    rule["action"]["selector"].as_str().filter(|selector| !selector.is_empty()).ok_or("a rule has no selector")?;
                span.0 = selectors.len() as u32;
                selectors.push_str(selector);
                span.1 = selectors.len() as u32;
            }
            let condition = match trigger.condition {
                Some(condition) => {
                    conditions.push(condition);
                    conditions.len() as u32 - 1
                }
                None => NO_CONDITION,
            };
            for pattern in trigger.patterns {
                let rule = Rule {
                    ops: ops.len() as u32,
                    order,
                    condition,
                    length: u16::try_from(pattern.ops.len()).map_err(|_| "a url-filter is too long")?,
                    offset: SCAN,
                    kinds: trigger.kinds.unwrap_or(Kinds::EVERY),
                    anchor: pattern.anchor,
                    action,
                    exact_case: trigger.exact_case,
                    third_party: trigger.third_party,
                    in_frame: trigger.in_frame,
                    named: trigger.kinds.is_some(),
                    neutral: rule_neutral,
                };
                ops.extend(pattern.ops);
                if action != Action::Hide {
                    network.push(rule);
                }
                if matches!(action, Action::Hide | Action::Ignore) {
                    cosmetic.push(rule);
                    spans.push(span);
                }
            }
            order += 1;
            Ok(())
        })?;
        if selectors.is_empty() {
            cosmetic = Vec::new();
            spans = Vec::new();
        }
        let (shared_css, shared_order) = split_shared(&mut cosmetic, &mut spans, &mut selectors);
        let weights = gram_weights(&ops);
        let network = Section::build(network, &ops, &conditions, &weights);
        let cosmetic = Section::build(cosmetic, &ops, &conditions, &weights);
        ops.shrink_to_fit();
        conditions.shrink_to_fit();
        spans.shrink_to_fit();
        Ok(Self { ops, classes, conditions, network, cosmetic, selectors, spans, shared_css, shared_order })
    }

    fn applies(&self, rule: &Rule, request: &Request<'_>, found: Option<usize>) -> bool {
        let kind_allowed =
            rule.kinds.meets(request.kinds) && (rule.named || rule.action != Action::Block || !Kinds::NAMED_ONLY.meets(request.kinds));
        kind_allowed
            && rule.third_party.is_none_or(|third_party| third_party == request.third_party)
            && rule.in_frame.is_none_or(|in_frame| in_frame == (request.kinds == Kinds::FRAME))
            && self.address_matches(rule, request, found)
            && self
                .conditions
                .get(rule.condition as usize)
                .is_none_or(|condition| condition.holds(request.page, &self.classes, &request.steps))
    }

    fn address_matches(&self, rule: &Rule, request: &Request<'_>, found: Option<usize>) -> bool {
        let ops = &self.ops[rule.ops as usize..][..usize::from(rule.length)];
        let text = request.text(rule.exact_case);
        match found.filter(|_| rule.offset != SCAN) {
            Some(at) => at.checked_sub(usize::from(rule.offset)).is_some_and(|start| {
                (rule.anchor != Anchor::Start || start == 0) && run(ops, &self.classes, text, start, false, &request.steps)
            }),
            None => matches_somewhere(rule.anchor, ops, &self.classes, text, &request.labels, &request.steps),
        }
    }

    pub(crate) fn decide(&self, request: &Request<'_>) -> Verdict {
        let (mut block, mut https, mut ignore) = (0, 0, 0);
        let mut neutral = (0, None);
        self.network.candidates(request, |_, rule, found| {
            let last = match rule.action {
                Action::Block => &mut block,
                Action::Https => &mut https,
                Action::Ignore | Action::Hide => &mut ignore,
            };
            let newer = rule.neutral.is_some() && rule.order + 1 > neutral.0;
            if (newer || rule.order + 1 > *last) && self.applies(rule, request, found) {
                *last = (rule.order + 1).max(*last);
                if newer {
                    neutral = (rule.order + 1, rule.neutral);
                }
            }
        });
        Verdict { block: block > ignore, https: https > ignore, neutral: neutral.1.filter(|_| neutral.0 > ignore) }
    }

    pub(crate) fn shared_css(&self, page: &Page) -> &str {
        if self.shared_css.is_empty() {
            return "";
        }
        let request = Request::new(&page.url, Kinds::PAGE, page);
        let mut ignored = false;
        self.cosmetic.candidates(&request, |_, rule, found| {
            ignored = ignored || (rule.action == Action::Ignore && rule.order > self.shared_order && self.applies(rule, &request, found));
        });
        if ignored { "" } else { &self.shared_css }
    }

    pub(crate) fn page_css(&self, page: &Page, out: &mut String) {
        let request = Request::new(&page.url, Kinds::PAGE, page);
        let mut hits: Vec<(u32, usize)> = Vec::new();
        let mut ignore = 0;
        self.cosmetic.candidates(&request, |index, rule, found| {
            if !self.applies(rule, &request, found) {
                return;
            }
            if rule.action == Action::Ignore {
                ignore = ignore.max(rule.order + 1);
            } else {
                hits.push((rule.order + 1, index));
            }
        });
        hits.sort_unstable();
        hits.dedup_by_key(|hit| hit.0);
        for (_, index) in hits.into_iter().filter(|(order, _)| *order > ignore) {
            let (start, end) = self.spans[index];
            out.push_str(&self.selectors[start as usize..end as usize]);
            out.push_str(HIDE);
        }
    }
}

fn split_shared(rules: &mut Vec<Rule>, spans: &mut Vec<(u32, u32)>, selectors: &mut String) -> (String, u32) {
    let mut shared = String::new();
    let mut shared_order = 0;
    let first_ignore = rules.iter().filter(|rule| rule.action == Action::Ignore).map(|rule| rule.order).min().unwrap_or(u32::MAX);
    let everywhere = |rule: &Rule| {
        rule.length == 0
            && rule.anchor == Anchor::None
            && rule.condition == NO_CONDITION
            && rule.third_party.is_none()
            && rule.in_frame.is_none()
            && rule.kinds == Kinds::EVERY
            && rule.order < first_ignore
    };
    let mut kept = String::new();
    let mut kept_rules = Vec::new();
    let mut kept_spans = Vec::new();
    for (rule, (start, end)) in rules.iter().zip(spans.iter()) {
        let selector = &selectors[*start as usize..*end as usize];
        if everywhere(rule) {
            shared.push_str(selector);
            shared.push_str(HIDE);
            shared_order = rule.order;
        } else {
            kept_spans.push((kept.len() as u32, (kept.len() + selector.len()) as u32));
            kept.push_str(selector);
            kept_rules.push(*rule);
        }
    }
    kept.shrink_to_fit();
    shared.shrink_to_fit();
    (*rules, *spans, *selectors) = (kept_rules, kept_spans, kept);
    (shared, shared_order)
}

pub(crate) fn decide(lists: &[Arc<RuleList>], request: &Request<'_>) -> Verdict {
    lists.iter().map(|list| list.decide(request)).fold(Verdict::default(), |all, one| Verdict {
        block: all.block || one.block,
        https: all.https || one.https,
        neutral: all.neutral.or(one.neutral),
    })
}

pub(crate) fn https_address(url: &str) -> Option<String> {
    let start = url.get(..7)?;
    start.eq_ignore_ascii_case("http://").then(|| format!("https://{}", &url[7..]))
}

pub(crate) fn style_script(name: &str, host: Option<&str>, css: &str) -> String {
    let config = json!({ "name": name, "host": host, "css": css });
    format!(
        r#"((config) => {{
if (config.host !== null && globalThis.top === globalThis && location.hostname !== config.host) return;
const sheets = globalThis.orbweaveSheets ??= new Map();
const known = sheets.get(config.name);
if (known ? known.css === config.css : !config.css) return;
const sheet = known ? known.sheet : new CSSStyleSheet();
sheets.set(config.name, {{ css: config.css, sheet }});
sheet.replaceSync(config.css);
if (known) return;
const attach = () => {{
  if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}};
attach();
document.addEventListener("DOMContentLoaded", attach, {{ once: true }});
addEventListener("load", attach, {{ once: true }});
}})({config});"#
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn block(trigger: Value) -> Value {
        json!({ "trigger": trigger, "action": { "type": "block" } })
    }

    fn ignore(trigger: Value) -> Value {
        json!({ "trigger": trigger, "action": { "type": "ignore-previous-rules" } })
    }

    fn hide(trigger: Value, selector: &str) -> Value {
        json!({ "trigger": trigger, "action": { "type": "css-display-none", "selector": selector } })
    }

    fn list(rules: &[Value]) -> RuleList {
        RuleList::parse(&serde_json::to_string(rules).expect("json")).expect("rules")
    }

    fn blocked(list: &RuleList, url: &str, kinds: Kinds, page: &str) -> bool {
        list.decide(&Request::new(url, kinds, &Page::new(page))).block
    }

    fn filter_matches(filter: &str, url: &str) -> bool {
        blocked(&list(&[block(json!({ "url-filter": filter }))]), url, Kinds::IMAGE, "https://page.test/")
    }

    fn page_css(list: &RuleList, url: &str) -> String {
        let mut css = String::new();
        list.page_css(&Page::new(url), &mut css);
        css
    }

    #[test]
    fn host_filters_match_the_host_and_its_subdomains() {
        let filter = "^[^:]+://+([^:/]+\\.)?ads\\.example\\.com";
        for url in
            ["https://ads.example.com/x.js", "http://a.b.ADS.example.com:8080/", "wss://ads.example.com/s", "https://ads.example.com"]
        {
            assert!(filter_matches(filter, url), "{url}");
        }
        for url in ["https://badads.example.com/", "https://example.com/ads.example.com", "https://example.com/?u=https://ads.example.com/"]
        {
            assert!(!filter_matches(filter, url), "{url}");
        }
        let bounded = "^[^:]+://+([^:/]+\\.)?ads\\.test[:/]";
        assert!(filter_matches(bounded, "https://x.ads.test/a"));
        assert!(filter_matches(bounded, "https://ads.test:1/a"));
        assert!(!filter_matches(bounded, "https://ads.testing/a"));
    }

    #[test]
    fn separators_wildcards_anchors_and_optional_characters_match() {
        let separator = "/ad[^a-zA-Z0-9_.%-]x";
        assert!(filter_matches(separator, "https://a.test/ad/x"));
        assert!(filter_matches(separator, "https://a.test/ad?x"));
        assert!(!filter_matches(separator, "https://a.test/ad-x"));
        assert!(filter_matches("/banner/.*/img", "https://a.test/banner/1/2/img.png"));
        assert!(!filter_matches("/banner/.*/img", "https://a.test/banner/img.png"));
        assert!(filter_matches("^https://a\\.test/x\\.js$", "https://a.test/x.js"));
        assert!(!filter_matches("^https://a\\.test/x\\.js$", "https://a.test/x.js?1"));
        assert!(filter_matches("\\.js$", "https://a.test/a.js/b.js"));
        assert!(filter_matches("^https?://", "http://a.test/") && filter_matches("^https?://", "https://a.test/"));
        assert!(!filter_matches("^wss?://", "https://a.test/"));
        assert!(filter_matches("^.*tracker\\.js.*", "https://a.test/tracker.js?v=1"));
        assert!(filter_matches("^.*/a.c/.*\\.gif$", "https://a.test/abc/x/y.gif"));
        assert!(filter_matches("ad", "https://a.test/ad") && filter_matches(".*", "https://a.test/"));
        assert!(filter_matches("/x[a-c]\\.png", "https://a.test/xb.png") && !filter_matches("/x[a-c]\\.png", "https://a.test/xd.png"));
    }

    #[test]
    fn repeated_and_optional_characters_match() {
        let digits = "^https?://a\\.test/[0-9]+/x*y$";
        for url in ["https://a.test/1/y", "http://a.test/123/xxy"] {
            assert!(filter_matches(digits, url), "{url}");
        }
        for url in ["https://a.test//y", "https://a.test/12a/y", "https://a.test/1/xy/"] {
            assert!(!filter_matches(digits, url), "{url}");
        }
        let hex = "/[0-9a-f][0-9a-f][0-9a-f]*/go\\.js";
        assert!(filter_matches(hex, "https://a.test/zz/0af9/go.js") && !filter_matches(hex, "https://a.test/a/go.js"));
        let several = "/[a-z][a-z]?[a-z]?[a-z]?[a-z]?[a-z]?[a-z]?\\.js";
        assert!(filter_matches(several, "https://a.test/abcdefg.js") && !filter_matches(several, "https://a.test/abcdefgh.js"));
        assert!(filter_matches("/ab*[/:]", "https://a.test/abbb/") && filter_matches("/ab*[/:]", "https://a.test/a/"));
    }

    #[test]
    fn neutral_files_answer_only_for_rules_that_ask() {
        let mut rule = block(json!({ "url-filter": "/x\\.js" }));
        rule["action"]["neutral"] = json!("js");
        let rules = list(&[rule, block(json!({ "url-filter": "\\.js" })), ignore(json!({ "url-filter": "\\?ok" }))]);
        let page = Page::new("https://p.test/");
        let verdict = |url: &str| rules.decide(&Request::new(url, Kinds::SCRIPT, &page));
        assert_eq!(verdict("https://a.test/x.js"), Verdict { block: true, neutral: Some(Neutral::Script), ..Verdict::default() });
        assert_eq!(verdict("https://a.test/y.js"), Verdict { block: true, ..Verdict::default() });
        assert_eq!(verdict("https://a.test/x.js?ok"), Verdict::default());
        assert_eq!(Neutral::Image.file().1.len(), 43);
    }

    #[test]
    fn letter_case_counts_only_when_the_rule_says_so() {
        assert!(filter_matches("/AdServe", "https://a.test/adserve"));
        let exact = list(&[block(json!({ "url-filter": "/AdServe[A-B]", "url-filter-is-case-sensitive": true }))]);
        assert!(blocked(&exact, "https://a.test/AdServeA", Kinds::IMAGE, "https://p.test/"));
        assert!(!blocked(&exact, "https://a.test/adserveA", Kinds::IMAGE, "https://p.test/"));
        assert!(!blocked(&exact, "https://a.test/AdServea", Kinds::IMAGE, "https://p.test/"));
    }

    #[test]
    fn fragments_are_not_part_of_the_address() {
        assert!(!filter_matches("tracker", "https://a.test/#tracker"));
    }

    #[test]
    fn resource_types_limit_rules_and_raw_covers_untyped_loads() {
        let rules = list(&[block(json!({ "url-filter": "/t/", "resource-type": ["script", "raw"] }))]);
        for kinds in [Kinds::SCRIPT, Kinds::FETCH, Kinds::PING, Kinds::WEBSOCKET, Kinds::OTHER] {
            assert!(blocked(&rules, "https://a.test/t/", kinds, "https://p.test/"));
        }
        for kinds in [Kinds::IMAGE, Kinds::FONT, Kinds::STYLE, Kinds::MEDIA, Kinds::FRAME] {
            assert!(!blocked(&rules, "https://a.test/t/", kinds, "https://p.test/"));
        }
        assert_eq!(Kinds::of_context(1, false), Kinds::PAGE);
        assert_eq!(Kinds::of_context(1, true), Kinds::FRAME);
        assert_eq!(Kinds::of_context(8, false), Kinds::FETCH);
        assert_eq!(Kinds::of_context(0, false), Kinds::OTHER);
    }

    #[test]
    fn the_page_itself_and_popups_need_a_rule_that_names_them() {
        let url = "https://a.test/t/";
        let broad = list(&[block(json!({ "url-filter": "/t/" }))]);
        assert!(!blocked(&broad, url, Kinds::PAGE, url));
        assert!(!blocked(&broad, url, Kinds::POPUP, "https://p.test/"));
        assert!(blocked(&broad, url, Kinds::FRAME, "https://p.test/"));
        let named = list(&[block(json!({ "url-filter": "/t/", "resource-type": ["document", "popup"] }))]);
        assert!(blocked(&named, url, Kinds::PAGE, url) && blocked(&named, url, Kinds::POPUP, "https://p.test/"));
        let frames = list(&[block(json!({ "url-filter": "/t/", "resource-type": ["document"], "load-context": ["child-frame"] }))]);
        assert!(!blocked(&frames, url, Kinds::PAGE, url));
        assert!(blocked(&frames, url, Kinds::FRAME, "https://p.test/"));
        let allowed =
            list(&[block(json!({ "url-filter": "/t/", "resource-type": ["document"] })), ignore(json!({ "url-filter": "a\\.test" }))]);
        assert!(!blocked(&allowed, url, Kinds::PAGE, url));
    }

    #[test]
    fn load_types_compare_registrable_domains() {
        let third = list(&[block(json!({ "url-filter": "/t/", "load-type": ["third-party"] }))]);
        assert!(!blocked(&third, "https://cdn.a.test/t/", Kinds::IMAGE, "https://www.a.test/"));
        assert!(blocked(&third, "https://b.test/t/", Kinds::IMAGE, "https://a.test/"));
        assert!(blocked(&third, "https://b.co.uk/t/", Kinds::IMAGE, "https://a.co.uk/"));
        assert!(!blocked(&third, "https://x.b.co.uk/t/", Kinds::IMAGE, "https://b.co.uk/"));
        assert!(blocked(&third, "https://one.github.io/t/", Kinds::IMAGE, "https://two.github.io/"));
        assert!(blocked(&third, "http://127.0.0.1:81/t/", Kinds::IMAGE, "http://10.0.0.1/"));
        let first = list(&[block(json!({ "url-filter": "/t/", "load-type": ["first-party"] }))]);
        assert!(blocked(&first, "http://127.0.0.1:81/t/", Kinds::IMAGE, "http://127.0.0.1:82/"));
        assert!(!blocked(&first, "https://b.test/t/", Kinds::IMAGE, "https://a.test/"));
    }

    #[test]
    fn domain_conditions_look_at_the_page() {
        let only = list(&[block(json!({ "url-filter": ".*", "resource-type": ["script"], "if-domain": ["*news.test", "exact.test"] }))]);
        let hit = |page: &str| blocked(&only, "https://cdn.test/a.js", Kinds::SCRIPT, page);
        assert!(hit("https://news.test/") && hit("https://m.news.test/x") && hit("https://exact.test/"));
        assert!(!hit("https://oldnews.test/") && !hit("https://www.exact.test/") && !hit("about:blank"));
        let except = list(&[block(json!({ "url-filter": "/a\\.js", "unless-domain": ["*news.test"] }))]);
        assert!(!blocked(&except, "https://cdn.test/a.js", Kinds::SCRIPT, "https://m.news.test/"));
        assert!(blocked(&except, "https://cdn.test/a.js", Kinds::SCRIPT, "https://other.test/"));
        let framed = Page::new("https://shop.test/").framing("https://news.test/frame");
        let in_frame = |list: &RuleList| list.decide(&Request::new("https://cdn.test/a.js", Kinds::SCRIPT, &framed)).block;
        let outer = list(&[block(json!({ "url-filter": "/a\\.js", "if-domain": ["*shop.test"] }))]);
        assert!(in_frame(&only) && in_frame(&outer), "a rule for the frame or for its page counts in the frame");
        let common = list(&[block(json!({ "url-filter": "^https://", "if-domain": ["*news.test"] }))]);
        assert!(blocked(&common, "https://cdn.test/", Kinds::SCRIPT, "https://news.test/"));
        assert!(!blocked(&common, "https://cdn.test/", Kinds::SCRIPT, "https://other.test/"));
    }

    #[test]
    fn top_address_conditions_match_the_page_address() {
        let only = list(&[block(json!({ "url-filter": "/a\\.js", "if-top-url": ["^https://p\\.test/shop", "/deals$"] }))]);
        let hit = |page: &str| blocked(&only, "https://cdn.test/a.js", Kinds::SCRIPT, page);
        assert!(hit("https://p.test/SHOP/1") && hit("https://q.test/deals"));
        assert!(!hit("https://p.test/") && !hit("https://q.test/deals/1"));
        let except =
            list(&[block(json!({ "url-filter": "/a\\.js", "unless-top-url": ["/Shop"], "top-url-filter-is-case-sensitive": true }))]);
        assert!(!blocked(&except, "https://cdn.test/a.js", Kinds::SCRIPT, "https://p.test/Shop"));
        assert!(blocked(&except, "https://cdn.test/a.js", Kinds::SCRIPT, "https://p.test/shop"));
    }

    #[test]
    fn exceptions_undo_earlier_rules_of_their_own_list_only() {
        let rule = block(json!({ "url-filter": "/ads/" }));
        let exception = ignore(json!({ "url-filter": "/ads/ok" }));
        let url = "https://a.test/ads/ok.js";
        let undone = list(&[rule.clone(), exception.clone()]);
        assert!(!blocked(&undone, url, Kinds::SCRIPT, "https://p.test/"));
        assert!(blocked(&undone, "https://a.test/ads/no.js", Kinds::SCRIPT, "https://p.test/"));
        let later = list(&[exception, rule.clone()]);
        assert!(blocked(&later, url, Kinds::SCRIPT, "https://p.test/"));
        let page = Page::new("https://p.test/");
        let request = Request::new(url, Kinds::SCRIPT, &page);
        assert!(!decide(&[Arc::new(undone)], &request).block);
        let both = [Arc::new(list(&[rule.clone(), ignore(json!({ "url-filter": ".*" }))])), Arc::new(list(&[rule]))];
        assert!(decide(&both, &request).block);
    }

    #[test]
    fn https_rules_are_reported_and_addresses_upgraded() {
        let rules = list(&[json!({ "trigger": { "url-filter": "^http://a\\.test/" }, "action": { "type": "make-https" } })]);
        let page = Page::new("https://p.test/");
        assert_eq!(rules.decide(&Request::new("http://a.test/", Kinds::IMAGE, &page)), Verdict { https: true, ..Verdict::default() });
        assert_eq!(rules.decide(&Request::new("http://b.test/", Kinds::IMAGE, &page)), Verdict::default());
        assert_eq!(https_address("HTTP://a.test/x").as_deref(), Some("https://a.test/x"));
        assert_eq!(https_address("https://a.test/x"), None);
    }

    #[test]
    fn hiding_rules_split_into_shared_and_page_styles() {
        let rules = list(&[
            hide(json!({ "url-filter": ".*" }), ".ad, #sponsor"),
            hide(json!({ "url-filter": ".*", "if-domain": ["*news.test"] }), ".promo"),
            hide(json!({ "url-filter": ".*", "unless-domain": ["*shop.test"] }), ".popup"),
        ]);
        assert_eq!(rules.shared_css(&Page::new("https://a.test/")), ".ad, #sponsor{display:none!important}\n");
        assert_eq!(page_css(&rules, "https://m.news.test/"), ".promo{display:none!important}\n.popup{display:none!important}\n");
        assert_eq!(page_css(&rules, "https://shop.test/"), "");
        let allowed = list(&[hide(json!({ "url-filter": ".*" }), ".ad"), ignore(json!({ "url-filter": ".*", "if-domain": ["*ok.test"] }))]);
        assert_eq!(allowed.shared_css(&Page::new("https://ok.test/")), "");
        assert_eq!(allowed.shared_css(&Page::new("https://other.test/")), ".ad{display:none!important}\n");
        assert_eq!(page_css(&allowed, "https://ok.test/") + &page_css(&allowed, "https://other.test/"), "");
    }

    #[test]
    fn style_scripts_quote_their_styles_and_check_the_host() {
        let script = style_script("page", Some("a.test"), "a[title=\"x\"]{display:none!important}\n");
        assert!(script.contains(r#""host":"a.test""#) && script.contains(r#"a[title=\"x\"]{display:none!important}\n"#));
        assert!(style_script("shared", None, "").contains(r#""host":null"#));
    }

    #[test]
    fn hosts_are_read_without_credentials_ports_or_case() {
        assert_eq!(host_of("https://u:p@WWW.a.test.:81/x@y").as_deref(), Some("www.a.test"));
        assert_eq!(host_of("http://[::1]:80/").as_deref(), Some("[::1]"));
        assert_eq!(host_of("about:blank"), None);
        assert_eq!(Page::new("https://a.test/#x").host(), Some("a.test"));
        assert_eq!(Page::new("about:blank").host(), None);
        assert_eq!(host_of("file:///tmp/a"), None);
        assert_eq!(registrable("a.b.example.com"), "example.com");
        assert_eq!(registrable("localhost"), "localhost");
        assert_eq!(registrable("127.0.0.1"), "127.0.0.1");
    }

    #[test]
    fn broken_lists_are_refused_with_a_reason() {
        let refused = |json: &str| RuleList::parse(json).err().unwrap_or_default();
        assert!(refused("{}").contains("not a list"));
        assert!(refused("[{}").contains("no trigger"));
        assert!(refused(r#"[{"trigger":{"url-filter":"a"},"action":{"type":"block"}}"#).contains("malformed"));
        assert!(refused(r#"[{"trigger":{"url-filter":"a"},"action":{"type":"redirect"}}]"#).contains("redirect"));
        assert!(
            refused(r#"[{"trigger":{"url-filter":"a","if-domain":["b"],"unless-domain":["c"]},"action":{"type":"block"}}]"#)
                .contains("more than one")
        );
        assert!(refused(r#"[{"trigger":{"url-filter":"a","resource-type":["thing"]},"action":{"type":"block"}}]"#).contains("thing"));
        assert!(refused(r#"[{"trigger":{},"action":{"type":"block"}}]"#).contains("no url-filter"));
        for filter in ["(a|b)", "a{2}", "[a", "a+?", "\\\\d", "*a"] {
            assert!(
                refused(&format!(r#"[{{"trigger":{{"url-filter":"{filter}"}},"action":{{"type":"block"}}}}]"#)).contains("url-filter"),
                "{filter}"
            );
        }
        assert!(RuleList::parse(" [ ] ").is_ok());
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % limit as u64) as usize
        }

        fn pick<'a>(&mut self, words: &[&'a str]) -> &'a str {
            words[self.below(words.len())]
        }

        fn word(&mut self) -> String {
            const PARTS: &[&str] = &[
                "ad", "ban", "ner", "track", "pix", "el", "count", "er", "sta", "ts", "pro", "mo", "click", "zon", "met", "ric", "ka",
                "vi", "lo", "qu",
            ];
            (0..2 + self.below(3)).map(|_| self.pick(PARTS)).collect()
        }

        fn host(&mut self) -> String {
            let zone = self.pick(&["com", "net", "org", "io", "co.uk", "test"]);
            let number = self.below(400);
            if self.below(3) == 0 {
                format!("{}.{}{number}.{zone}", self.word(), self.word())
            } else {
                format!("{}{number}.{zone}", self.word())
            }
        }
    }

    fn synthetic_rule(random: &mut Random) -> Value {
        let host = random.host();
        let escaped = host.replace('.', "\\.");
        let word = random.word();
        let mut trigger = match random.below(20) {
            0..=11 => json!({ "url-filter": format!("^[^:]+://+([^:/]+\\.)?{escaped}") }),
            12 => json!({ "url-filter": format!("^[^:]+://+([^:/]+\\.)?{escaped}/{word}/.*/{}", random.word()) }),
            13 => json!({ "url-filter": format!("/{word}[^a-zA-Z0-9_.%-]") }),
            14 => json!({ "url-filter": format!("/{word}/.*\\.gif") }),
            15 => json!({ "url-filter": format!("&{word}={}", random.below(100)) }),
            16 => json!({ "url-filter": format!("-{word}\\.js") }),
            17 => json!({ "url-filter": format!("/{word}-{}/", random.below(1000)) }),
            18 => json!({ "url-filter": format!("^https://{escaped}/{word}\\.js$") }),
            _ => json!({ "url-filter": ".*", "resource-type": ["script"], "if-domain": [format!("*{host}")] }),
        };
        if random.below(3) == 0 {
            trigger["load-type"] = json!(["third-party"]);
        }
        if random.below(5) == 0 && trigger.get("resource-type").is_none() {
            trigger["resource-type"] = json!([random.pick(&["script", "image", "raw", "document"])]);
        }
        if random.below(12) == 0 && trigger.get("if-domain").is_none() {
            trigger["unless-domain"] = json!([format!("*{}", random.host())]);
        }
        trigger
    }

    fn synthetic_rules(random: &mut Random, count: usize) -> Vec<Value> {
        let blocks = count - count / 25;
        (0..count).map(|index| if index < blocks { block(synthetic_rule(random)) } else { ignore(synthetic_rule(random)) }).collect()
    }

    fn synthetic_url(random: &mut Random) -> String {
        let host = random.host();
        let (first, second) = (random.word(), random.word());
        match random.below(5) {
            0 => format!("https://{host}/{first}.js"),
            1 => format!("https://cdn.{host}/{first}/{}/{second}?v={}&{first}={}", random.word(), random.below(1000), random.below(100)),
            2 => format!("https://{host}/assets/{first}/{second}-{}/pixel.gif", random.below(1000)),
            3 => format!("http://{host}:8080/{first}-{second}.js?session={}&id={}", random.below(1 << 40), random.below(100_000)),
            _ => format!(
                "https://{host}/a/b/c/{first}?{second}={}&next=https%3A%2F%2Fexample.com%2F{first}&k={}",
                random.below(100),
                random.0
            ),
        }
    }

    fn scan_every_rule(list: &RuleList, request: &Request<'_>) -> bool {
        let last = |action: Action| {
            let hits = list.network.rules.iter().filter(|rule| rule.action == action && list.applies(rule, request, None));
            hits.map(|rule| rule.order + 1).max().unwrap_or(0)
        };
        last(Action::Block) > last(Action::Ignore)
    }

    #[test]
    fn the_index_agrees_with_scanning_every_rule() {
        let mut random = Random(0x5EED);
        let rules = synthetic_rules(&mut random, 4_000);
        let list = list(&rules);
        let kinds = [Kinds::SCRIPT, Kinds::IMAGE, Kinds::FETCH, Kinds::FRAME, Kinds::FONT];
        let mut hits = 0;
        for round in 0..400 {
            let url = if round % 2 == 0 {
                synthetic_url(&mut random)
            } else {
                let rule = &rules[random.below(rules.len())]["trigger"]["url-filter"];
                let text = rule.as_str().unwrap_or_default().replace(HOST_START, "https://sub.");
                let text = text.trim_matches(['^', '$']).replace("[^a-zA-Z0-9_.%-]", "?").replace(".*", "x1").replace('\\', "");
                if text.starts_with("https://") { text } else { format!("https://{}/p{text}", random.host()) }
            };
            let page = Page::new(&synthetic_url(&mut random));
            let request = Request::new(&url, kinds[random.below(kinds.len())], &page);
            let expected = scan_every_rule(&list, &request);
            assert_eq!(list.decide(&request).block, expected, "{url}");
            hits += usize::from(expected);
        }
        assert!((50..350).contains(&hits), "{hits} of 400 requests were blocked");
    }

    impl Table {
        fn bytes(&self) -> usize {
            self.present.capacity() * 8 + (self.starts.capacity() + self.items.capacity()) * 4
        }
    }

    impl RuleList {
        fn bytes(&self) -> usize {
            let sections = [&self.network, &self.cosmetic].map(|section| {
                let tables = [&section.prefixes, &section.long, &section.short, &section.domains].map(Table::bytes);
                section.rules.capacity() * size_of::<Rule>() + section.unindexed.capacity() * 4 + tables.iter().sum::<usize>()
            });
            let conditions = self.conditions.iter().map(|condition| match condition {
                Condition::Domains { hosts, .. } => size_of_val(&**hosts),
                Condition::Address { patterns, .. } => patterns.iter().map(|pattern| size_of::<Pattern>() + pattern.ops.capacity()).sum(),
            });
            sections.iter().sum::<usize>()
                + conditions.sum::<usize>()
                + self.conditions.capacity() * size_of::<Condition>()
                + self.ops.capacity()
                + self.selectors.capacity()
                + self.shared_css.capacity()
                + self.spans.capacity() * 8
        }
    }

    #[test]
    fn full_size_lists_look_at_few_rules_per_request() {
        const RULES: usize = 130_000;
        const PER_LIST: usize = 50_000;
        const REQUESTS: usize = 4_000;
        const BATCH: usize = 100;
        const LOOKED_AT: usize = 130;
        let mut random = Random(0xF11735);
        let json: Vec<String> = [PER_LIST, PER_LIST, RULES - 2 * PER_LIST]
            .into_iter()
            .map(|count| serde_json::to_string(&synthetic_rules(&mut random, count)).expect("json"))
            .collect();
        let mut hiding: Vec<Value> = (0..100)
            .map(|_| hide(json!({ "url-filter": ".*" }), &(0..200).map(|_| format!(".{}", random.word())).collect::<Vec<_>>().join(", ")))
            .collect();
        hiding.extend((0..20_000).map(|_| {
            let host = format!("*{}", random.host());
            hide(json!({ "url-filter": ".*", "if-domain": [host] }), &format!("#{}", random.word()))
        }));
        let hiding = serde_json::to_string(&hiding).expect("json");
        let started = Instant::now();
        let mut lists: Vec<Arc<RuleList>> = json.iter().map(|json| Arc::new(RuleList::parse(json).expect("rules"))).collect();
        lists.push(Arc::new(RuleList::parse(&hiding).expect("hiding rules")));
        let built = started.elapsed();
        let bytes: usize = lists.iter().map(|list| list.bytes()).sum();
        let urls: Vec<(String, String)> = (0..REQUESTS).map(|_| (synthetic_url(&mut random), synthetic_url(&mut random))).collect();
        let mut hits = 0;
        let mut average = Duration::MAX;
        for batch in urls.chunks(BATCH) {
            let started = Instant::now();
            hits += batch.iter().filter(|(url, page)| decide(&lists, &Request::new(url, Kinds::SCRIPT, &Page::new(page))).block).count();
            average = average.min(started.elapsed() / BATCH as u32);
        }
        let started = Instant::now();
        let styled = urls.iter().filter(|(_, page)| !page_css(&lists[3], page).is_empty()).count();
        let style = started.elapsed() / REQUESTS as u32;
        let looked_at = |(url, page): &(String, String)| {
            let page = Page::new(page);
            let request = Request::new(url, Kinds::SCRIPT, &page);
            let mut rules = 0;
            lists.iter().for_each(|list| list.network.candidates(&request, |_, _, _| rules += 1));
            rules
        };
        let looked_at = urls.iter().map(looked_at).sum::<usize>() / REQUESTS;
        println!(
            "{RULES} network and 20100 hiding rules: built in {built:?}, {} KiB, {looked_at} rules looked at and {average:?} per request in the fastest batch, {style:?} per page style, {hits} blocked, {styled} styled",
            bytes / 1024
        );
        assert!(hits > 0 && hits < REQUESTS, "{hits} blocked");
        assert!(looked_at < LOOKED_AT, "{looked_at} of {RULES} rules looked at per request");
        assert!(bytes < 32 * 1024 * 1024, "{bytes} bytes");
    }

    #[test]
    #[ignore = "set ORBWEAVE_RULE_LISTS to a folder written by the filters example with --windows"]
    fn converted_lists_are_read_and_matched_quickly() {
        let folder = std::env::var("ORBWEAVE_RULE_LISTS").expect("ORBWEAVE_RULE_LISTS");
        let mut files: Vec<_> = std::fs::read_dir(folder).expect("a folder").flatten().map(|entry| entry.path()).collect();
        files.retain(|path| path.extension().is_some_and(|extension| extension == "json"));
        files.sort();
        let texts: Vec<String> = files.iter().map(|path| std::fs::read_to_string(path).expect("a list")).collect();
        let started = Instant::now();
        let lists: Vec<Arc<RuleList>> = texts.iter().map(|text| Arc::new(RuleList::parse(text).expect("rules"))).collect();
        let built = started.elapsed();
        let bytes: usize = lists.iter().map(|list| list.bytes()).sum();
        let mut random = Random(0x5EED);
        let urls: Vec<(String, String)> = (0..20_000).map(|_| (synthetic_url(&mut random), synthetic_url(&mut random))).collect();
        let started = Instant::now();
        let hits = urls.iter().filter(|(url, page)| decide(&lists, &Request::new(url, Kinds::SCRIPT, &Page::new(page))).block).count();
        println!(
            "{} lists: built in {built:?}, {} KiB, {:?} per request, {hits} of {} blocked",
            lists.len(),
            bytes / 1024,
            started.elapsed() / urls.len() as u32,
            urls.len()
        );
    }
}
