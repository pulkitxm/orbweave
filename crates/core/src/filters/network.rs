use serde_json::{Value, json};

use super::pattern::{address_filters, whole_host};
use super::report::Fate;
use super::sites::{Condition, Sites, inside};

const SCRIPT: u16 = 1;
const IMAGE: u16 = 1 << 1;
const STYLE: u16 = 1 << 2;
const FONT: u16 = 1 << 3;
const MEDIA: u16 = 1 << 4;
const FETCH: u16 = 1 << 5;
const PING: u16 = 1 << 6;
const WEBSOCKET: u16 = 1 << 7;
const OTHER: u16 = 1 << 8;
const FRAME: u16 = 1 << 9;
const PAGE: u16 = 1 << 10;
const POPUP: u16 = 1 << 11;
const REQUESTS: u16 = SCRIPT | IMAGE | STYLE | FONT | MEDIA | FETCH | PING | WEBSOCKET | OTHER;
const USUAL: u16 = REQUESTS | FRAME;
const TRIGGER_WEIGHT: usize = 200;

const ENGINE_TYPES: [(u16, &str); 10] = [
    (SCRIPT, "script"),
    (IMAGE, "image"),
    (STYLE, "style-sheet"),
    (FONT, "font"),
    (MEDIA, "media"),
    (FETCH, "fetch"),
    (PING, "ping"),
    (WEBSOCKET, "websocket"),
    (OTHER, "other"),
    (OTHER, "svg-document"),
];

const SUBDOMAIN: &str = "different on a site and its subdomain";
const BY_PARTY: &str = "content security policy by party";
const OBJECT: &str = "plug-in requests are not told apart";
const RESOURCE: &str = "replacement is a neutral file, or a block where the engine has none";

const UNSUPPORTED: &[(&str, &str)] = &[
    ("permissions", "permissions policy"),
    ("webrtc", "WebRTC requests"),
    ("genericblock", "exception for general blocking rules"),
    ("inline-script", "inline scripts"),
    ("inline-font", "inline fonts"),
    ("popunder", "pop-unders"),
    ("header", "response headers"),
    ("addheader", "response headers"),
    ("removeheader", "response headers"),
    ("method", "request methods"),
    ("denyallow", "denyallow"),
    ("to", "destination sites"),
    ("ipaddress", "server addresses"),
    ("replace", "rewritten responses"),
    ("jsonprune", "rewritten responses"),
    ("uritransform", "rewritten addresses"),
    ("urltransform", "rewritten addresses"),
    ("urlskip", "rewritten addresses"),
    ("cname", "server names"),
    ("strict1p", "strict party"),
    ("strict3p", "strict party"),
    ("sitekey", "site keys"),
    ("cookie", "cookies"),
    ("app", "apps"),
    ("network", "network rules"),
    ("stealth", "stealth"),
    ("extension", "extensions"),
    ("jsinject", "script exceptions"),
    ("content", "content exceptions"),
    ("urlblock", "address exceptions"),
];

const UNDERSTOOD: &[&str] = &[
    "third-party",
    "3p",
    "first-party",
    "1p",
    "match-case",
    "important",
    "badfilter",
    "all",
    "document",
    "doc",
    "domain",
    "from",
    "generichide",
    "ghide",
    "elemhide",
    "ehide",
    "specifichide",
    "shide",
    "rewrite",
    "redirect",
    "redirect-rule",
    "removeparam",
    "queryprune",
    "csp",
    "empty",
    "mp4",
    "object",
    "object-subrequest",
    "popup",
];

fn request_type(name: &str) -> Option<u16> {
    Some(match name {
        "script" => SCRIPT,
        "image" | "background" => IMAGE,
        "stylesheet" | "css" => STYLE,
        "font" => FONT,
        "media" => MEDIA,
        "xmlhttprequest" | "xhr" => FETCH,
        "ping" | "beacon" => PING,
        "websocket" => WEBSOCKET,
        "other" => OTHER,
        "subdocument" | "frame" => FRAME,
        "popup" => POPUP,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Purpose {
    Requests,
    Neutral { resource: &'static str, only_when_blocked: bool },
    Parameter(String),
    Policy(String),
}

#[derive(Clone, Debug)]
pub(super) struct Rule {
    exception: bool,
    filters: Vec<String>,
    host: Option<String>,
    types: u16,
    third_party: Option<bool>,
    sites: Sites,
    exact_case: bool,
    important: bool,
    whole_page: bool,
    generic_hiding: bool,
    specific_hiding: bool,
    purpose: Purpose,
    approximation: Option<&'static str>,
}

#[derive(Debug, Default)]
pub(super) struct Rules {
    pub by_frame: bool,
    pub uneven: Vec<Value>,
    pub blocks: Vec<Value>,
    pub exceptions: Vec<Value>,
    pub important: Vec<Value>,
    pub page_blocks: Vec<Value>,
    pub page_exceptions: Vec<Value>,
    pub allowed_pages: Vec<Value>,
    pub no_generic_hiding: Vec<Value>,
    pub no_specific_hiding: Vec<Value>,
    pub neutral: Vec<Value>,
    pub parameters: Vec<Value>,
    pub policies: Vec<Value>,
    pub policy_exceptions: Vec<Value>,
}

fn option_name(option: &str) -> &str {
    let option = option.trim().trim_start_matches('~');
    option.split_once('=').map_or(option, |(name, _)| name)
}

fn known(option: &str) -> bool {
    let name = option_name(option);
    let name = name.to_ascii_lowercase();
    let filler = !name.is_empty() && name.bytes().all(|byte| byte == b'_');
    filler
        || UNDERSTOOD.contains(&name.as_str())
        || request_type(&name).is_some()
        || UNSUPPORTED.iter().any(|(unsupported, _)| *unsupported == name)
}

pub(super) fn split(rule: &str) -> (&str, &str) {
    let ends = rule.rmatch_indices('$').map(|(at, _)| at);
    ends.into_iter()
        .find(|at| {
            let option = &rule[at + 1..];
            let end = option.find([',', '=', '$']).unwrap_or(option.len());
            !option[end..].starts_with('$') && known(&option[..end])
        })
        .map_or((rule, ""), |at| (&rule[..at], &rule[at + 1..]))
}

fn canonical(option: &str) -> String {
    let (negated, bare) = option.trim().strip_prefix('~').map_or((false, option.trim()), |rest| (true, rest));
    let (name, value) = bare.split_once('=').map_or((bare, None), |(name, value)| (name, Some(value)));
    let name = name.to_ascii_lowercase();
    let (negated, name) = match name.as_str() {
        "3p" => (negated, "third-party"),
        "first-party" | "1p" => (!negated, "third-party"),
        "xhr" => (negated, "xmlhttprequest"),
        "css" => (negated, "stylesheet"),
        "frame" => (negated, "subdocument"),
        "doc" => (negated, "document"),
        "from" => (negated, "domain"),
        "ghide" => (negated, "generichide"),
        "ehide" => (negated, "elemhide"),
        "shide" => (negated, "specifichide"),
        "beacon" => (negated, "ping"),
        "queryprune" => (negated, "removeparam"),
        name => (negated, name),
    };
    let sign = if negated { "~" } else { "" };
    match value {
        Some(value) if name == "domain" => {
            let mut parts: Vec<&str> = value.split('|').collect();
            parts.sort_unstable();
            format!("{sign}{name}={}", parts.join("|"))
        }
        Some(value) => format!("{sign}{name}={value}"),
        None => format!("{sign}{name}"),
    }
}

pub(super) fn identity(rule: &str) -> (String, bool) {
    let (pattern, options) = split(rule);
    let mut parts: Vec<String> = options.split(',').filter(|option| !option.trim().is_empty()).map(canonical).collect();
    let before = parts.len();
    parts.retain(|option| option != "badfilter");
    let cancels = parts.len() != before;
    parts.sort_unstable();
    (format!("{pattern}${}", parts.join(",")), cancels)
}

fn neutral_resource(name: &str) -> Option<&'static str> {
    let name = name.split(':').next().unwrap_or(name);
    Some(match name {
        "blank-js" | "noopjs" | "noop.js" | "noop-0.1s.js" => "js",
        "blank-css" | "noopcss" | "noop.css" => "css",
        "blank-html" | "noopframe" | "noop.html" => "html",
        "blank-text" | "nooptext" | "noop.txt" | "empty" => "text",
        "1x1-transparent-gif"
        | "2x2-transparent-png"
        | "3x2-transparent-png"
        | "32x32-transparent-png"
        | "1x1.gif"
        | "2x2.png"
        | "3x2.png"
        | "32x32.png" => "image",
        _ => return None,
    })
}

fn parse_purpose(name: &str, value: &str) -> Purpose {
    if matches!(name, "removeparam" | "queryprune") {
        return Purpose::Parameter(value.to_owned());
    }
    let resource = neutral_resource(value.strip_prefix("abp-resource:").unwrap_or(value)).unwrap_or("none");
    Purpose::Neutral { resource, only_when_blocked: name == "redirect-rule" }
}

pub(super) fn parse(line: &str) -> Result<Rule, &'static str> {
    let (exception, rest) = line.strip_prefix("@@").map_or((false, line), |rest| (true, rest));
    let (pattern, options) = split(rest);
    let mut rule = Rule {
        exception,
        filters: Vec::new(),
        host: whole_host(pattern).map(str::to_ascii_lowercase),
        types: 0,
        third_party: None,
        sites: Sites::default(),
        exact_case: false,
        important: false,
        whole_page: false,
        generic_hiding: false,
        specific_hiding: false,
        purpose: Purpose::Requests,
        approximation: None,
    };
    let (mut named, mut left_out, mut object) = (0u16, 0u16, false);
    for option in options.split(',').map(str::trim).filter(|option| !option.is_empty()) {
        let (negated, option) = option.strip_prefix('~').map_or((false, option), |rest| (true, rest));
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        let name = name.to_ascii_lowercase();
        if let Some(kind) = request_type(&name) {
            *(if negated { &mut left_out } else { &mut named }) |= kind;
            continue;
        }
        match name.as_str() {
            "third-party" | "3p" => rule.third_party = Some(!negated),
            "first-party" | "1p" => rule.third_party = Some(negated),
            "match-case" => rule.exact_case = !negated,
            "important" => rule.important = true,
            "all" => named |= USUAL | PAGE | POPUP,
            "document" | "doc" if negated => {}
            "document" | "doc" if exception => rule.whole_page = true,
            "document" | "doc" => named |= PAGE,
            "generichide" | "ghide" if exception => rule.generic_hiding = true,
            "specifichide" | "shide" if exception => rule.specific_hiding = true,
            "elemhide" | "ehide" if exception => (rule.generic_hiding, rule.specific_hiding) = (true, true),
            "generichide" | "ghide" | "specifichide" | "shide" | "elemhide" | "ehide" => return Err("hiding option on a blocking rule"),
            "domain" | "from" => rule.sites = Sites::parse(value, '|')?,
            "object" | "object-subrequest" => object |= !negated,
            "rewrite" | "redirect" | "redirect-rule" | "removeparam" | "queryprune" if !exception => {
                rule.purpose = parse_purpose(&name, value);
            }
            "rewrite" | "redirect" | "redirect-rule" | "removeparam" | "queryprune" => return Err("exception for one replacement"),
            "csp" if value.is_empty() && !exception => return Err("content security policy without a value"),
            "csp" => rule.purpose = Purpose::Policy(value.to_owned()),
            "empty" | "mp4" => rule.purpose = parse_purpose("redirect", if name == "empty" { "nooptext" } else { "noopmp4" }),
            filler if filler.bytes().all(|byte| byte == b'_') => {}
            other => {
                let reason = UNSUPPORTED.iter().find(|(unsupported, _)| *unsupported == other);
                return Err(reason.map_or("unknown option", |(_, reason)| reason));
            }
        }
    }
    if object {
        rule.approximation = Some(OBJECT);
        if named == 0 {
            return Err("plug-in requests");
        }
    }
    let hides = rule.whole_page || rule.generic_hiding || rule.specific_hiding;
    rule.types = match (named, left_out) {
        (0, 0) => 0,
        (0, left_out) => USUAL & !left_out,
        (named, left_out) => named & !left_out,
    };
    if rule.types == 0 && (named | left_out) != 0 {
        return Err("no request type is left");
    }
    if hides && named == 0 {
        rule.types = 0;
    }
    let everything = matches!(pattern, "" | "*" | "|" | "||");
    let narrowed = rule.types != 0 || rule.third_party.is_some() || !rule.sites.is_empty() || matches!(rule.purpose, Purpose::Parameter(_));
    if everything && !narrowed {
        return Err("matches every address");
    }
    rule.filters = if everything { vec![".*".to_owned()] } else { address_filters(pattern)? };
    if let Purpose::Parameter(name) = &rule.purpose
        && (name.starts_with('~') || (name.is_empty() && everything))
    {
        return Err("address parameters left in place");
    }
    if matches!(rule.purpose, Purpose::Policy(_)) && rule.third_party.is_some() {
        if !exception {
            return Err(BY_PARTY);
        }
        rule.third_party = None;
        rule.approximation = Some(BY_PARTY);
    }
    rule.sites = rule.sites.settled().ok_or("its sites leave each other out")?;
    Ok(rule)
}

impl Rule {
    fn triggers(&self, types: u16, condition: &Condition) -> Vec<Value> {
        let mut out = Vec::new();
        for filter in &self.filters {
            let mut base = json!({ "url-filter": filter });
            if self.exact_case {
                base["url-filter-is-case-sensitive"] = json!(true);
            }
            if let Some(third_party) = self.third_party {
                base["load-type"] = json!([if third_party { "third-party" } else { "first-party" }]);
            }
            condition.add_to(&mut base);
            if types == USUAL {
                out.push(base);
                continue;
            }
            let requests: Vec<&str> = ENGINE_TYPES.iter().filter(|(kind, _)| types & kind != 0).map(|(_, name)| *name).collect();
            if !requests.is_empty() {
                let mut trigger = base.clone();
                trigger["resource-type"] = json!(requests);
                out.push(trigger);
            }
            if types & POPUP != 0 {
                let mut trigger = base.clone();
                trigger["resource-type"] = json!(["popup"]);
                out.push(trigger);
            }
            for (kind, context) in [(FRAME, "child-frame"), (PAGE, "top-frame")] {
                if types & kind != 0 {
                    let mut trigger = base.clone();
                    trigger["resource-type"] = json!(["document"]);
                    trigger["load-context"] = json!([context]);
                    out.push(trigger);
                }
            }
        }
        out
    }

    pub(super) fn weight(&self) -> usize {
        let kinds = if matches!(self.types, 0 | USUAL) { 1 } else { 4 };
        let sides = if self.sites.is_empty() { 1 } else { 4 };
        let sites = self.sites.weight();
        kinds * sides * self.filters.iter().map(|filter| filter.len() + TRIGGER_WEIGHT + sites).sum::<usize>()
    }

    fn page_conditions(&self) -> Vec<Condition> {
        self.host.as_ref().map_or_else(|| vec![Condition::on_page(&self.filters)], |host| inside(std::slice::from_ref(host)))
    }

    fn neutral_entry(&self, resource: &str) -> Option<Value> {
        let tags: Vec<&str> = [(SCRIPT, "SCRIPT"), (IMAGE, "IMG"), (STYLE, "LINK")]
            .into_iter()
            .filter(|(kind, _)| self.types == 0 || self.types & kind != 0)
            .map(|(_, tag)| tag)
            .filter(|tag| matches!((resource, *tag), ("js", "SCRIPT") | ("image", "IMG") | ("css", "LINK")))
            .collect();
        (!tags.is_empty()).then(|| {
            let mut value = json!({ "filters": self.filters, "tags": tags });
            self.describe(&mut value);
            value
        })
    }

    fn describe(&self, value: &mut Value) {
        if self.exact_case {
            value["exact"] = json!(true);
        }
        if let Some(third_party) = self.third_party {
            value["third"] = json!(third_party);
        }
        self.sites.describe(value);
    }

    pub(super) fn add_to(&self, rules: &mut Rules) -> Fate {
        let mut fate = self.approximation.map_or(Fate::Exact, Fate::Approximate);
        let mut action = json!({ "type": "block" });
        match &self.purpose {
            Purpose::Requests => {}
            Purpose::Parameter(name) => {
                let mut value = json!({ "name": name, "filters": self.filters });
                self.describe(&mut value);
                rules.parameters.push(value);
                return fate;
            }
            Purpose::Policy(policy) => {
                let mut value = json!({ "policy": policy, "filters": self.filters });
                self.describe(&mut value);
                if self.important {
                    value["important"] = json!(true);
                }
                if self.exception { &mut rules.policy_exceptions } else { &mut rules.policies }.push(value);
                return fate;
            }
            Purpose::Neutral { resource, only_when_blocked } => {
                rules.neutral.extend(self.neutral_entry(resource));
                if *only_when_blocked {
                    return if self.neutral_entry(resource).is_some() { Fate::Exact } else { Fate::Dropped("replacement file") };
                }
                if *resource != "none" {
                    action["neutral"] = json!(resource);
                }
                fate = Fate::Approximate(RESOURCE);
            }
        }
        let ignore = json!({ "type": "ignore-previous-rules" });
        if self.exception && (self.whole_page || self.generic_hiding || self.specific_hiding) {
            for condition in self.page_conditions() {
                let mut trigger = json!({ "url-filter": ".*" });
                condition.add_to(&mut trigger);
                let entry = json!({ "trigger": trigger, "action": ignore });
                if self.whole_page {
                    rules.allowed_pages.push(entry.clone());
                }
                if self.generic_hiding {
                    rules.no_generic_hiding.push(entry.clone());
                }
                if self.specific_hiding {
                    rules.no_specific_hiding.push(entry);
                }
            }
            if self.types == 0 {
                return fate;
            }
        }
        let types = if self.types == 0 { USUAL } else { self.types };
        let uneven = !self.sites.inside.is_empty() && !self.sites.outside.is_empty();
        if uneven {
            fate = Fate::Approximate(SUBDOMAIN);
        }
        let entry = |trigger: Value, action: &Value| json!({ "trigger": trigger, "action": action });
        let framed = |names: &[String]| {
            let conditions = (rules.by_frame && !names.is_empty()).then(|| Condition::in_frame(names));
            conditions.map_or_else(Vec::new, |condition| self.triggers(types & REQUESTS, &condition))
        };
        let (own_frames, other_frames) = (framed(&self.sites.inside), framed(&self.sites.outside));
        let undone = !self.exception && (uneven || (!self.important && !other_frames.is_empty()));
        for (types, normal) in [(types & USUAL, true), (types & (PAGE | POPUP), false)] {
            if types == 0 {
                continue;
            }
            let target = match (self.exception, normal) {
                (true, true) => &mut rules.exceptions,
                (true, false) => &mut rules.page_exceptions,
                (false, true) if undone => &mut rules.uneven,
                (false, true) if self.important => &mut rules.important,
                (false, true) => &mut rules.blocks,
                (false, false) => &mut rules.page_blocks,
            };
            let action = if self.exception { &ignore } else { &action };
            for condition in self.sites.conditions() {
                target.extend(self.triggers(types, &condition).into_iter().map(|trigger| entry(trigger, action)));
            }
            if normal {
                target.extend(own_frames.iter().map(|trigger| entry(trigger.clone(), action)));
            }
            if normal && undone {
                target.extend(other_frames.iter().map(|trigger| entry(trigger.clone(), &ignore)));
            }
            if uneven && !self.exception {
                for condition in inside(&self.sites.outside) {
                    target.extend(self.triggers(types, &condition).into_iter().map(|trigger| entry(trigger, &ignore)));
                }
            }
        }
        fate
    }
}
