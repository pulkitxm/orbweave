use std::collections::BTreeSet;

use serde_json::{Value, json};

pub const MAX_RULES_PER_LIST: usize = 50_000;
const SELECTORS_PER_RULE: usize = 200;
const SEPARATOR: &str = "[^a-zA-Z0-9_.%-]";
const HOST_START: &str = "^[^:]+://+([^:/]+\\.)?";
const SAFE_PSEUDO: &[&str] = &[
    ":not(",
    ":has(",
    ":is(",
    ":where(",
    ":nth-child(",
    ":nth-of-type(",
    ":nth-last-child(",
    ":first-child",
    ":last-child",
    ":first-of-type",
    ":last-of-type",
    ":only-child",
    ":empty",
    ":root",
];
const ALL_TYPES: &[&str] =
    &["document", "image", "style-sheet", "script", "font", "raw", "svg-document", "media", "popup", "ping", "websocket", "other"];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Conversion {
    pub network: Vec<Value>,
    pub exceptions: Vec<Value>,
    pub cosmetic: Vec<Value>,
    pub total: usize,
    pub skipped: usize,
}

impl Conversion {
    pub fn converted(&self) -> usize {
        self.total - self.skipped
    }

    pub fn network_lists(&self) -> Vec<Vec<Value>> {
        let room = MAX_RULES_PER_LIST.saturating_sub(self.exceptions.len()).max(1);
        self.network
            .chunks(room)
            .map(|chunk| {
                let mut list = chunk.to_vec();
                list.extend(self.exceptions.iter().cloned());
                list
            })
            .collect()
    }

    pub fn cosmetic_lists(&self) -> Vec<Vec<Value>> {
        self.cosmetic.chunks(MAX_RULES_PER_LIST).map(<[Value]>::to_vec).collect()
    }
}

#[derive(Default)]
struct Options {
    types: Vec<&'static str>,
    load: Option<&'static str>,
    if_domain: Vec<String>,
    unless_domain: Vec<String>,
    case: bool,
    child_frame: bool,
    whole_page: bool,
}

fn webkit_type(option: &str) -> Option<&'static [&'static str]> {
    Some(match option {
        "script" => &["script"],
        "image" => &["image"],
        "stylesheet" | "css" => &["style-sheet"],
        "font" => &["font"],
        "media" => &["media"],
        "xmlhttprequest" | "xhr" => &["raw"],
        "subdocument" | "frame" => &["document"],
        "ping" | "beacon" => &["ping"],
        "websocket" => &["websocket"],
        "popup" => &["popup"],
        "object" | "other" => &["other"],
        _ => return None,
    })
}

fn domain_list(value: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut include = Vec::new();
    let mut exclude = Vec::new();
    for part in value.split(['|', ',']).map(str::trim).filter(|part| !part.is_empty()) {
        let (negated, name) = part.strip_prefix('~').map_or((false, part), |rest| (true, rest));
        let name = name.to_ascii_lowercase();
        if !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-') || name.starts_with('.') {
            return None;
        }
        let entry = format!("*{name}");
        if negated {
            exclude.push(entry);
        } else {
            include.push(entry);
        }
    }
    Some((include, exclude))
}

fn parse_options(raw: &str) -> Option<Options> {
    let mut options = Options::default();
    let mut include: BTreeSet<&'static str> = BTreeSet::new();
    let mut exclude: BTreeSet<&'static str> = BTreeSet::new();
    for option in raw.split(',').map(str::trim).filter(|option| !option.is_empty()) {
        let option = option.to_ascii_lowercase();
        match option.as_str() {
            "third-party" | "3p" => options.load = Some("third-party"),
            "~third-party" | "first-party" | "1p" | "~3p" => options.load = Some("first-party"),
            "match-case" => options.case = true,
            "important" | "all" => {}
            "document" | "doc" => options.whole_page = true,
            other => {
                if let Some(value) = other.strip_prefix("domain=") {
                    let (yes, no) = domain_list(value)?;
                    options.if_domain = yes;
                    options.unless_domain = no;
                } else if let Some(name) = other.strip_prefix('~') {
                    exclude.extend(webkit_type(name)?);
                } else {
                    if matches!(other, "subdocument" | "frame") {
                        options.child_frame = true;
                    }
                    include.extend(webkit_type(other)?);
                }
            }
        }
    }
    if !include.is_empty() {
        options.types = include.into_iter().collect();
    } else if !exclude.is_empty() {
        options.types = ALL_TYPES.iter().copied().filter(|kind| !exclude.contains(kind)).collect();
    }
    if !options.if_domain.is_empty() && !options.unless_domain.is_empty() {
        options.unless_domain.clear();
    }
    Some(options)
}

pub fn pattern_regex(pattern: &str) -> Option<String> {
    if !pattern.is_ascii() || (pattern.starts_with('/') && pattern.ends_with('/') && pattern.len() > 1) {
        return None;
    }
    let (start, body) = if let Some(rest) = pattern.strip_prefix("||") {
        (HOST_START, rest)
    } else if let Some(rest) = pattern.strip_prefix('|') {
        ("^", rest)
    } else {
        ("", pattern)
    };
    let (body, end) = match body.strip_suffix('|') {
        Some(rest) => (rest, "$"),
        None => (body, ""),
    };
    let body = body.trim_end_matches('^').trim_end_matches('*');
    let body = if start.is_empty() { body.trim_start_matches('*') } else { body };
    if body.is_empty() {
        return None;
    }
    let mut out = String::from(start);
    for c in body.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str(SEPARATOR),
            '|' => return None,
            '.' | '?' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' | '$' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_alphanumeric() || "-_/:=&%~,;@!#'".contains(c) => out.push(c),
            _ => return None,
        }
    }
    out.push_str(end);
    Some(out)
}

fn network_rule(line: &str) -> Option<(bool, Value)> {
    let (exception, rest) = line.strip_prefix("@@").map_or((false, line), |rest| (true, rest));
    let (pattern, options) = match rest.rfind('$') {
        Some(at) if !rest[at + 1..].contains('/') => (&rest[..at], parse_options(&rest[at + 1..])?),
        _ => (rest, Options::default()),
    };
    let broad = pattern.is_empty() || pattern == "*";
    let filter = if broad {
        if options.if_domain.is_empty() && !options.whole_page {
            return None;
        }
        ".*".to_owned()
    } else {
        pattern_regex(pattern)?
    };
    let mut trigger = json!({ "url-filter": filter });
    if options.whole_page {
        if !exception {
            return None;
        }
        let host = pattern.strip_prefix("||").map(|rest| rest.trim_end_matches('^').trim_end_matches('/'))?;
        let (yes, _) = domain_list(host)?;
        trigger = json!({ "url-filter": ".*", "if-domain": yes });
        return Some((true, json!({ "trigger": trigger, "action": { "type": "ignore-previous-rules" } })));
    }
    if !options.types.is_empty() {
        trigger["resource-type"] = json!(options.types);
    }
    if options.child_frame && options.types == ["document"] {
        trigger["load-context"] = json!(["child-frame"]);
    }
    if let Some(load) = options.load {
        trigger["load-type"] = json!([load]);
    }
    if !options.if_domain.is_empty() {
        trigger["if-domain"] = json!(options.if_domain);
    } else if !options.unless_domain.is_empty() {
        trigger["unless-domain"] = json!(options.unless_domain);
    }
    if options.case {
        trigger["url-filter-is-case-sensitive"] = json!(true);
    }
    let action = if exception { "ignore-previous-rules" } else { "block" };
    Some((exception, json!({ "trigger": trigger, "action": { "type": action } })))
}

pub fn safe_selector(selector: &str) -> bool {
    if selector.is_empty() || !selector.is_ascii() || selector.contains('{') || selector.contains('}') || selector.starts_with("+js(") {
        return false;
    }
    let mut rest = selector;
    while let Some(at) = rest.find(':') {
        let tail = &rest[at..];
        if tail.starts_with("::") {
            return false;
        }
        if !SAFE_PSEUDO.iter().any(|pseudo| tail.starts_with(pseudo)) {
            return false;
        }
        rest = &tail[1..];
    }
    true
}

pub fn convert(text: &str) -> Conversion {
    let mut out = Conversion::default();
    let mut generic: Vec<String> = Vec::new();
    let mut generic_allowed: BTreeSet<String> = BTreeSet::new();
    let mut specific: Vec<Value> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        out.total += 1;
        if let Some((domains, selector)) = line.split_once("#@#") {
            if domains.is_empty() && safe_selector(selector) {
                generic_allowed.insert(selector.to_owned());
            } else {
                out.skipped += 1;
            }
            continue;
        }
        if ["#?#", "#$#", "#%#", "$$", "#@$#", "#@?#"].iter().any(|marker| line.contains(marker)) {
            out.skipped += 1;
            continue;
        }
        if let Some((domains, selector)) = line.split_once("##") {
            if !safe_selector(selector) {
                out.skipped += 1;
                continue;
            }
            if domains.is_empty() {
                generic.push(selector.to_owned());
                continue;
            }
            let Some((yes, no)) = domain_list(domains) else {
                out.skipped += 1;
                continue;
            };
            let mut trigger = json!({ "url-filter": ".*" });
            if !yes.is_empty() {
                trigger["if-domain"] = json!(yes);
            } else {
                trigger["unless-domain"] = json!(no);
            }
            specific.push(json!({ "trigger": trigger, "action": { "type": "css-display-none", "selector": selector } }));
            continue;
        }
        match network_rule(line) {
            Some((true, rule)) => out.exceptions.push(rule),
            Some((false, rule)) => out.network.push(rule),
            None => out.skipped += 1,
        }
    }
    let generic: Vec<String> =
        generic.into_iter().filter(|selector| !generic_allowed.contains(selector)).collect::<BTreeSet<_>>().into_iter().collect();
    for batch in generic.chunks(SELECTORS_PER_RULE) {
        out.cosmetic
            .push(json!({ "trigger": { "url-filter": ".*" }, "action": { "type": "css-display-none", "selector": batch.join(", ") } }));
    }
    out.cosmetic.extend(specific);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Value {
        let converted = convert(line);
        assert_eq!(converted.skipped, 0, "{line} was skipped");
        converted.network.into_iter().chain(converted.exceptions).chain(converted.cosmetic).next().expect("a rule")
    }

    #[test]
    fn host_anchors_become_scheme_and_subdomain_safe_regexes() {
        let rule = one("||ads.example.com^");
        assert_eq!(rule["trigger"]["url-filter"], "^[^:]+://+([^:/]+\\.)?ads\\.example\\.com");
        assert_eq!(rule["action"]["type"], "block");
        assert_eq!(pattern_regex("||a.test/ad^x").as_deref(), Some("^[^:]+://+([^:/]+\\.)?a\\.test/ad[^a-zA-Z0-9_.%-]x"));
        assert_eq!(pattern_regex("|https://a.test/x.js|").as_deref(), Some("^https://a\\.test/x\\.js$"));
        assert_eq!(pattern_regex("/banner/*/img").as_deref(), Some("/banner/.*/img"));
    }

    #[test]
    fn options_map_to_webkit_triggers() {
        let rule = one("||t.test^$script,third-party,domain=a.test|~b.a.test");
        assert_eq!(rule["trigger"]["resource-type"], json!(["script"]));
        assert_eq!(rule["trigger"]["load-type"], json!(["third-party"]));
        assert_eq!(rule["trigger"]["if-domain"], json!(["*a.test"]));
        assert!(rule["trigger"].get("unless-domain").is_none());
        let negated = one("||t.test^$~image,~script");
        let types = negated["trigger"]["resource-type"].as_array().expect("types");
        assert!(!types.contains(&json!("image")) && !types.contains(&json!("script")) && types.contains(&json!("font")));
        let frame = one("||t.test^$subdocument");
        assert_eq!(frame["trigger"]["load-context"], json!(["child-frame"]));
    }

    #[test]
    fn exceptions_come_last_and_ignore_earlier_rules() {
        let converted = convert("@@||good.test^\n||bad.test^\n@@||site.test^$document");
        let lists = converted.network_lists();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].len(), 3);
        assert_eq!(lists[0][0]["action"]["type"], "block");
        assert_eq!(lists[0][1]["action"]["type"], "ignore-previous-rules");
        assert_eq!(lists[0][2]["trigger"]["if-domain"], json!(["*site.test"]));
    }

    #[test]
    fn unsupported_rules_are_skipped_not_guessed() {
        let converted = convert(
            "! comment\n[Adblock Plus 2.0]\n/ads[0-9]+/\n||a.test^$redirect=noop.js\nexample.com#?#div:-abp-has(.ad)\nexample.com##+js(nowebrtc)\n||a.test^$csp=script-src\n*$image\n||ü.test^",
        );
        assert_eq!(converted.total, 7);
        assert_eq!(converted.skipped, 7);
        assert!(converted.network.is_empty() && converted.cosmetic.is_empty());
    }

    #[test]
    fn cosmetic_rules_batch_generic_selectors_and_scope_specific_ones() {
        let converted = convert("##.ad-banner\n###sponsor\n#@##sponsor\nnews.test,~m.news.test##.promo\n~shop.test##.popup\n##div::before");
        assert_eq!(converted.skipped, 1);
        assert_eq!(converted.cosmetic.len(), 3);
        assert_eq!(converted.cosmetic[0]["action"]["selector"], ".ad-banner");
        assert_eq!(converted.cosmetic[1]["trigger"]["if-domain"], json!(["*news.test"]));
        assert_eq!(converted.cosmetic[2]["trigger"]["unless-domain"], json!(["*shop.test"]));
    }

    #[test]
    fn selectors_with_unknown_pseudo_classes_are_rejected() {
        assert!(safe_selector("div.ad:not(.keep) > a:nth-child(2)"));
        assert!(safe_selector("a[href*=\"ads\"]"));
        assert!(!safe_selector("div:hover"));
        assert!(!safe_selector("p::after"));
        assert!(!safe_selector("div { display: none }"));
    }

    #[test]
    fn large_lists_split_and_repeat_exceptions_in_every_chunk() {
        let mut text = String::new();
        for index in 0..(MAX_RULES_PER_LIST + 10) {
            text.push_str(&format!("||ad{index}.test^\n"));
        }
        text.push_str("@@||ok.test^\n");
        let lists = convert(&text).network_lists();
        assert_eq!(lists.len(), 2);
        assert!(lists.iter().all(|list| list.len() <= MAX_RULES_PER_LIST));
        assert!(lists.iter().all(|list| list.last().is_some_and(|rule| rule["action"]["type"] == "ignore-previous-rules")));
    }
}
