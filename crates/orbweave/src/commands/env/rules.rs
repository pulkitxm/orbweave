use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const LISTS: &[&str] = &["ads", "trackers", "fonts", "media"];
pub const TYPES: &[&str] =
    &["document", "image", "style-sheet", "script", "font", "raw", "svg-document", "media", "popup", "ping", "fetch", "websocket", "other"];

const ADS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "adnxs.com",
    "adsrvr.org",
    "amazon-adsystem.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "moatads.com",
    "advertising.com",
];

const TRACKERS: &[&str] = &[
    "google-analytics.com",
    "googletagmanager.com",
    "analytics.google.com",
    "connect.facebook.net",
    "hotjar.com",
    "segment.io",
    "segment.com",
    "mixpanel.com",
    "amplitude.com",
    "fullstory.com",
    "clarity.ms",
    "scorecardresearch.com",
    "quantserve.com",
    "newrelic.com",
    "nr-data.net",
    "bat.bing.com",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "id")]
pub enum Scope {
    Tab(String),
    Space(String),
    Agent(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRule {
    pub id: String,
    pub scope: Scope,
    pub agent: Option<String>,
    pub patterns: Vec<String>,
    pub types: Vec<String>,
    pub lists: Vec<String>,
}

impl BlockRule {
    pub fn applies(&self, tab: &str, space: &str, owner: Option<&str>) -> bool {
        if self.agent.is_some() && self.agent.as_deref() != owner {
            return false;
        }
        match &self.scope {
            Scope::Tab(id) => id == tab,
            Scope::Space(id) => id == space,
            Scope::Agent(id) => owner == Some(id.as_str()),
        }
    }
}

pub fn glob_to_regex(glob: &str) -> String {
    let mut out = String::from("^");
    let anchored = glob.contains("://") || glob.starts_with('*');
    if !anchored {
        out.push_str(".*");
    }
    for ch in glob.chars() {
        match ch {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            '.' | '+' | '(' | ')' | '[' | ']' | '\\' | '^' | '$' | '|' | '{' | '}' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    if !anchored && !glob.ends_with('*') {
        out.push_str(".*");
    }
    out
}

fn webkit_type(kind: &str) -> &str {
    match kind {
        "fetch" | "xhr" => "raw",
        "stylesheet" | "css" => "style-sheet",
        other => other,
    }
}

fn domain_filter(domain: &str) -> String {
    format!("^[^:]+://+([^:/]+\\.)?{}[:/]", domain.replace('.', "\\."))
}

fn block(trigger: Value) -> Value {
    json!({ "trigger": trigger, "action": { "type": "block" } })
}

pub fn list_rules(list: &str) -> Vec<Value> {
    match list {
        "fonts" => vec![block(json!({ "url-filter": ".*", "resource-type": ["font"] }))],
        "media" => vec![block(json!({ "url-filter": ".*", "resource-type": ["media"] }))],
        "ads" => ADS.iter().map(|domain| block(json!({ "url-filter": domain_filter(domain) }))).collect(),
        "trackers" => TRACKERS.iter().map(|domain| block(json!({ "url-filter": domain_filter(domain) }))).collect(),
        _ => Vec::new(),
    }
}

pub fn rule_json(rule: &BlockRule) -> Vec<Value> {
    let mut out = Vec::new();
    let types: Vec<&str> = rule.types.iter().map(|kind| webkit_type(kind)).collect();
    if rule.patterns.is_empty() && !types.is_empty() {
        out.push(block(json!({ "url-filter": ".*", "resource-type": types })));
    }
    for pattern in &rule.patterns {
        let mut trigger = json!({ "url-filter": glob_to_regex(pattern) });
        if !types.is_empty() {
            trigger["resource-type"] = json!(types);
        }
        out.push(block(trigger));
    }
    for list in &rule.lists {
        out.extend(list_rules(list));
    }
    out
}

pub fn offline_rules() -> Vec<Value> {
    vec![block(json!({ "url-filter": "^https?://" })), block(json!({ "url-filter": "^wss?://" }))]
}

pub fn encode(rules: &[Value]) -> (String, String) {
    let json = serde_json::to_string(rules).unwrap_or_else(|_| "[]".into());
    let digest = orbweave_sys::sha256(json.as_bytes());
    let id: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    (format!("orbweave-{id}"), json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_become_webkit_regexes() {
        assert_eq!(glob_to_regex("*/api/flags"), "^.*/api/flags");
        assert_eq!(glob_to_regex("https://a.test/*.js"), "^https://a\\.test/.*\\.js");
        assert_eq!(glob_to_regex("tracker.js"), "^.*tracker\\.js.*");
    }

    #[test]
    fn rules_cover_patterns_types_and_lists() {
        let rule = BlockRule {
            id: "b1".into(),
            scope: Scope::Tab("t1".into()),
            agent: None,
            patterns: vec!["*.woff2".into()],
            types: vec!["font".into()],
            lists: vec!["media".into()],
        };
        let json = rule_json(&rule);
        assert_eq!(json.len(), 2);
        assert_eq!(json[0]["trigger"]["resource-type"][0], "font");
        assert_eq!(json[1]["trigger"]["resource-type"][0], "media");
        assert!(list_rules("ads").len() > 10);
        assert!(list_rules("unknown").is_empty());
        assert!(rule.applies("t1", "s", None));
        assert!(!rule.applies("t2", "s", None));
    }

    #[test]
    fn encoded_ids_are_stable_digests() {
        let (first, json) = encode(&offline_rules());
        let (second, _) = encode(&offline_rules());
        assert_eq!(first, second);
        assert!(first.starts_with("orbweave-"));
        assert!(json.contains("block"));
    }

    #[test]
    fn domain_filters_match_subdomains() {
        assert_eq!(domain_filter("ads.test"), "^[^:]+://+([^:/]+\\.)?ads\\.test[:/]");
    }
}
