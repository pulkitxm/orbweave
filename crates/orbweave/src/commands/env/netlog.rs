use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::util::{iso_time, matches_text};
use crate::commands::browse::util::clipped;

pub const LIMIT: usize = 3000;
const MAX_TEXT: usize = 64 << 10;
const MAX_BODY: usize = 4 << 20;
const MAX_HELD: usize = 64 << 20;
const HEADER_COST: usize = size_of::<(String, String)>();
const REDACTED: &str = "[redacted]";
const SECRET_HEADERS: &[&str] =
    &["authorization", "proxy-authorization", "cookie", "set-cookie", "x-api-key", "x-auth-token", "x-csrf-token"];

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub seq: u64,
    pub tab: String,
    #[serde(skip)]
    pub space: String,
    #[serde(skip)]
    pub owner: Option<String>,
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub started_ms: i64,
    pub duration_ms: Option<i64>,
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub response_body: Option<String>,
    pub truncated: bool,
    pub shape: Option<Value>,
    pub error: Option<String>,
    pub mocked: bool,
}

impl Entry {
    pub fn done(&self) -> bool {
        self.status.is_some() || self.error.is_some()
    }

    fn weight(&self) -> usize {
        let texts = [&self.mime, &self.request_body, &self.response_body, &self.error];
        let headers = self.request_headers.iter().chain(&self.response_headers);
        self.kind.len()
            + self.method.len()
            + self.url.len()
            + texts.into_iter().flatten().map(String::len).sum::<usize>()
            + headers.map(|(name, value)| HEADER_COST + name.len() + value.len()).sum::<usize>()
            + self.shape.as_ref().map_or(0, json_len)
    }
}

#[derive(Debug, Default)]
pub struct NetLog {
    entries: VecDeque<Entry>,
    next: u64,
    held: usize,
    shim: HashMap<(String, String, u64), u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub tab: Option<String>,
    pub spaces: Option<BTreeSet<String>>,
    pub owner: Option<String>,
    pub since: Option<u64>,
    pub pattern: Option<String>,
    pub method: Option<String>,
    pub status: Option<(u16, u16)>,
    pub kind: Option<String>,
    pub limit: usize,
}

pub fn seq_of(id: &str) -> Option<u64> {
    id.strip_prefix('r').or_else(|| id.strip_prefix('c')).unwrap_or(id).parse().ok()
}

pub fn parse_status(text: &str) -> Option<(u16, u16)> {
    let text = text.trim();
    if let Some(class) = text.strip_suffix("xx").or_else(|| text.strip_suffix("XX")) {
        let class = class.parse::<u16>().ok().filter(|class| *class <= 9)?;
        return Some((class * 100, class * 100 + 99));
    }
    if let Some((low, high)) = text.split_once('-') {
        return Some((low.trim().parse().ok()?, high.trim().parse().ok()?));
    }
    if let Some(low) = text.strip_prefix(">=") {
        return Some((low.trim().parse().ok()?, 999));
    }
    let exact: u16 = text.parse().ok()?;
    Some((exact, exact))
}

fn header_pairs(value: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut room = MAX_TEXT;
    items
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            Some((pair.first()?.as_str()?, pair.get(1)?.as_str()?))
        })
        .map_while(|(name, value)| {
            room = room.checked_sub(HEADER_COST + name.len() + value.len())?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

fn text_of(record: &Value, key: &str) -> Option<String> {
    record.get(key).and_then(Value::as_str).map(|text| clipped(text, MAX_TEXT).to_owned())
}

fn body_of(record: &Value) -> Option<(String, bool)> {
    let whole = record.get("body").and_then(Value::as_str)?;
    let body = clipped(whole, MAX_BODY);
    Some((body.to_owned(), body.len() < whole.len()))
}

fn json_len(value: &Value) -> usize {
    let inside = match value {
        Value::Object(map) => map.iter().map(|(key, value)| key.len() + json_len(value)).sum(),
        Value::Array(items) => items.iter().map(json_len).sum(),
        Value::String(text) => text.len(),
        _ => 0,
    };
    size_of::<Value>() + inside
}

fn number_of(record: &Value, key: &str) -> Option<i64> {
    record.get(key).and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|n| n as i64)))
}

pub fn redact(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            if SECRET_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
                (name.clone(), REDACTED.to_owned())
            } else {
                (name.clone(), value.clone())
            }
        })
        .collect()
}

impl NetLog {
    fn push(&mut self, mut entry: Entry) -> u64 {
        self.next += 1;
        entry.seq = self.next;
        entry.id = format!("r{}", self.next);
        self.held += entry.weight();
        self.entries.push_back(entry);
        self.make_room();
        self.next
    }

    fn make_room(&mut self) {
        while self.entries.len() > LIMIT || self.held > MAX_HELD {
            let Some(old) = self.entries.pop_front() else { return };
            self.held = self.held.saturating_sub(old.weight());
            self.shim.retain(|_, seq| *seq != old.seq);
        }
    }

    fn find_mut(&mut self, seq: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().rev().find(|entry| entry.seq == seq)
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        let seq = seq_of(id)?;
        self.entries.iter().rev().find(|entry| entry.seq == seq)
    }

    pub fn last_seq(&self) -> u64 {
        self.next
    }

    pub fn record(&mut self, tab: &str, space: &str, owner: Option<&str>, record: &Value) {
        let kind = record.get("k").and_then(Value::as_str).unwrap_or_default();
        let doc = text_of(record, "doc").unwrap_or_default();
        let shim_id = record.get("id").and_then(Value::as_u64).unwrap_or(0);
        let key = (tab.to_owned(), doc, shim_id);
        match kind {
            "req" => {
                let entry = Entry {
                    tab: tab.to_owned(),
                    space: space.to_owned(),
                    owner: owner.map(str::to_owned),
                    source: "page".into(),
                    kind: text_of(record, "type").unwrap_or_else(|| "fetch".into()),
                    method: text_of(record, "method").unwrap_or_else(|| "GET".into()),
                    url: text_of(record, "url").unwrap_or_default(),
                    started_ms: number_of(record, "t").unwrap_or_else(orbweave_sys::now_ms),
                    request_headers: header_pairs(record.get("headers")),
                    request_body: body_of(record).map(|(body, _)| body),
                    ..Entry::default()
                };
                let seq = self.push(entry);
                self.shim.insert(key, seq);
            }
            "res" | "fail" | "body" | "ws" => {
                let Some(seq) = self.shim.get(&key).copied() else {
                    return;
                };
                let Some(entry) = self.find_mut(seq) else {
                    return;
                };
                let before = entry.weight();
                let took = number_of(record, "t").map_or(0, |at| at.saturating_sub(entry.started_ms).max(0));
                match kind {
                    "res" => {
                        entry.status = record.get("status").and_then(Value::as_u64).and_then(|status| u16::try_from(status).ok());
                        entry.mime = text_of(record, "mime");
                        entry.response_headers = header_pairs(record.get("headers"));
                        entry.size = record.get("size").and_then(Value::as_u64);
                        entry.duration_ms = Some(took);
                        entry.mocked |= record.get("mocked").and_then(Value::as_bool).unwrap_or(false);
                        if entry.mocked {
                            entry.source = "route".into();
                        }
                    }
                    "fail" => {
                        entry.error = Some(text_of(record, "error").unwrap_or_else(|| "failed".into()));
                        entry.duration_ms = Some(took);
                        entry.mocked |= record.get("mocked").and_then(Value::as_bool).unwrap_or(false);
                    }
                    "body" => {
                        if let Some(shape) = record.get("shape").filter(|shape| !shape.is_null() && json_len(shape) <= MAX_BODY) {
                            entry.shape = Some(shape.clone());
                        }
                        if let Some((body, cut)) = body_of(record) {
                            entry.response_body = Some(body);
                            entry.truncated = cut || record.get("truncated").and_then(Value::as_bool).unwrap_or(false);
                        }
                        if entry.size.is_none() {
                            entry.size = record.get("size").and_then(Value::as_u64);
                        }
                    }
                    _ => {
                        entry.duration_ms = Some(took);
                    }
                }
                let after = entry.weight();
                self.held = (self.held + after).saturating_sub(before);
                self.make_room();
            }
            "timing" => {
                let entry = Entry {
                    tab: tab.to_owned(),
                    space: space.to_owned(),
                    owner: owner.map(str::to_owned),
                    source: "timing".into(),
                    kind: text_of(record, "type").unwrap_or_else(|| "other".into()),
                    method: "GET".into(),
                    url: text_of(record, "url").unwrap_or_default(),
                    status: record.get("status").and_then(Value::as_u64).and_then(|status| u16::try_from(status).ok()).filter(|s| *s > 0),
                    size: record.get("size").and_then(Value::as_u64),
                    started_ms: number_of(record, "start").unwrap_or_else(orbweave_sys::now_ms),
                    duration_ms: number_of(record, "duration"),
                    ..Entry::default()
                };
                self.push(entry);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn document(
        &mut self,
        tab: &str,
        space: &str,
        owner: Option<&str>,
        url: &str,
        status: u16,
        mime: &str,
        headers: Vec<(String, String)>,
        length: Option<i64>,
    ) {
        let entry = Entry {
            tab: tab.to_owned(),
            space: space.to_owned(),
            owner: owner.map(str::to_owned),
            source: "document".into(),
            kind: "document".into(),
            method: "GET".into(),
            url: url.to_owned(),
            status: (status > 0).then_some(status),
            mime: (!mime.is_empty()).then(|| mime.to_owned()),
            size: length.and_then(|length| u64::try_from(length).ok()),
            started_ms: orbweave_sys::now_ms(),
            response_headers: headers,
            ..Entry::default()
        };
        self.push(entry);
    }

    pub fn query(&self, filter: &Filter) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| filter.tab.as_deref().is_none_or(|tab| entry.tab == tab))
            .filter(|entry| filter.spaces.as_ref().is_none_or(|spaces| spaces.contains(&entry.space)))
            .filter(|entry| filter.owner.is_none() || entry.owner == filter.owner)
            .filter(|entry| filter.since.is_none_or(|since| entry.seq > since))
            .filter(|entry| filter.pattern.as_deref().is_none_or(|pattern| matches_text(pattern, &entry.url)))
            .filter(|entry| filter.method.as_deref().is_none_or(|method| entry.method.eq_ignore_ascii_case(method)))
            .filter(|entry| filter.kind.as_deref().is_none_or(|kind| entry.kind.eq_ignore_ascii_case(kind)))
            .filter(|entry| filter.status.is_none_or(|(low, high)| entry.status.is_some_and(|status| (low..=high).contains(&status))))
            .collect();
        if filter.limit > 0 && out.len() > filter.limit {
            out.drain(..out.len() - filter.limit);
        }
        out
    }

    pub fn forget_tab(&mut self, tab: &str) {
        self.shim.retain(|(owner, _, _), _| owner != tab);
    }
}

pub fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("/", |at| &rest[at..]);
    let mut short: String = path.chars().take(80).collect();
    if path.chars().count() > 80 {
        short.push_str("...");
    }
    short
}

pub fn line(entry: &Entry) -> String {
    let status = match (&entry.status, &entry.error) {
        (Some(status), _) => status.to_string(),
        (None, Some(_)) => "ERR".into(),
        (None, None) => "...".into(),
    };
    let size = entry.size.map(super::util::human_size).unwrap_or_else(|| "-".into());
    let ms = entry.duration_ms.map(|ms| format!("{ms}ms")).unwrap_or_else(|| "-".into());
    let mut out = format!("{} {} {} {} {} {} {}", entry.id, entry.method, status, entry.kind, short_url(&entry.url), size, ms);
    if entry.mocked {
        out.push_str(" mocked");
    }
    if let Some(error) = &entry.error {
        out.push_str(&format!(" ({error})"));
    }
    out
}

pub fn summary(entry: &Entry) -> Value {
    json!({
        "id": entry.id,
        "tab": entry.tab,
        "method": entry.method,
        "status": entry.status,
        "type": entry.kind,
        "url": entry.url,
        "size": entry.size,
        "ms": entry.duration_ms,
        "source": entry.source,
        "mocked": entry.mocked,
        "error": entry.error,
    })
}

fn pairs_value(pairs: &[(String, String)]) -> Value {
    Value::Array(pairs.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect())
}

pub fn detail(entry: &Entry) -> Value {
    json!({
        "id": entry.id,
        "tab": entry.tab,
        "method": entry.method,
        "url": entry.url,
        "status": entry.status,
        "type": entry.kind,
        "source": entry.source,
        "mime": entry.mime,
        "size": entry.size,
        "startedAt": iso_time(entry.started_ms),
        "ms": entry.duration_ms,
        "mocked": entry.mocked,
        "error": entry.error,
        "requestHeaders": pairs_value(&redact(&entry.request_headers)),
        "responseHeaders": pairs_value(&redact(&entry.response_headers)),
        "shape": entry.shape,
    })
}

fn query_pairs(url: &str) -> Vec<(String, String)> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split('#').next().unwrap_or_default();
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((name, value)) => (name.to_owned(), value.to_owned()),
            None => (part.to_owned(), String::new()),
        })
        .collect()
}

fn header_size(pairs: &[(String, String)]) -> i64 {
    pairs.iter().map(|(name, value)| (name.len() + value.len() + 4) as i64).sum()
}

pub fn har(entries: &[&Entry], creator_version: &str) -> Value {
    let items: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let request_headers = redact(&entry.request_headers);
            let response_headers = redact(&entry.response_headers);
            let mut post = Map::new();
            if let Some(body) = &entry.request_body {
                let mime = request_headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                    .map(|(_, value)| value.clone())
                    .unwrap_or_else(|| "text/plain".into());
                post.insert("mimeType".into(), json!(mime));
                post.insert("text".into(), json!(body));
            }
            let mut content = Map::new();
            content.insert("size".into(), json!(entry.size.unwrap_or(0)));
            content.insert("mimeType".into(), json!(entry.mime.clone().unwrap_or_default()));
            if let Some(body) = &entry.response_body {
                content.insert("text".into(), json!(body));
            }
            let mut request = json!({
                "method": entry.method,
                "url": entry.url,
                "httpVersion": "HTTP/1.1",
                "cookies": [],
                "headers": pairs_value(&request_headers),
                "queryString": pairs_value(&query_pairs(&entry.url)),
                "headersSize": header_size(&request_headers),
                "bodySize": entry.request_body.as_ref().map_or(0, |body| body.len() as i64),
            });
            if !post.is_empty()
                && let Some(object) = request.as_object_mut()
            {
                object.insert("postData".into(), Value::Object(post));
            }
            let wait = entry.duration_ms.unwrap_or(0);
            json!({
                "startedDateTime": iso_time(entry.started_ms),
                "time": wait,
                "request": request,
                "response": {
                    "status": entry.status.unwrap_or(0),
                    "statusText": entry.error.clone().unwrap_or_default(),
                    "httpVersion": "HTTP/1.1",
                    "cookies": [],
                    "headers": pairs_value(&response_headers),
                    "content": Value::Object(content),
                    "redirectURL": "",
                    "headersSize": header_size(&response_headers),
                    "bodySize": entry.size.map_or(-1, |size| size as i64),
                },
                "cache": {},
                "timings": { "send": 0, "wait": wait, "receive": 0 },
                "comment": format!("{} {} from {}", entry.id, entry.kind, entry.source),
            })
        })
        .collect();
    json!({
        "log": {
            "version": "1.2",
            "creator": { "name": "orbweave", "version": creator_version },
            "pages": [],
            "entries": items,
        }
    })
}

fn looks_like_id(segment: &str) -> bool {
    if segment.is_empty() {
        return false;
    }
    if segment.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let hex = segment.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').count() == segment.len();
    if hex && segment.len() >= 16 {
        return true;
    }
    let digits = segment.chars().filter(char::is_ascii_digit).count();
    segment.len() >= 12 && digits >= 3 && segment.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn template(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let without_query = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = match without_query.find('/') {
        Some(at) => (&without_query[..at], &without_query[at..]),
        None => (without_query, "/"),
    };
    let segments: Vec<String> =
        path.split('/').map(|segment| if looks_like_id(segment) { "{id}".to_owned() } else { segment.to_owned() }).collect();
    let scheme = url.split_once("://").map_or("https", |(scheme, _)| scheme);
    format!("{scheme}://{host}{}", segments.join("/"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Endpoint {
    pub method: String,
    pub template: String,
    pub count: usize,
    #[serde(rename = "queryKeys")]
    pub query_keys: Vec<String>,
    pub statuses: Vec<u16>,
    pub shape: Option<Value>,
    pub example: String,
}

fn is_json(entry: &Entry) -> bool {
    entry.mime.as_deref().is_some_and(|mime| mime.to_ascii_lowercase().contains("json")) || entry.shape.is_some()
}

type Group = (usize, BTreeSet<String>, BTreeSet<u16>, Option<Value>, String);

pub fn discover(entries: &[&Entry], pattern: Option<&str>) -> Vec<Endpoint> {
    let mut groups: BTreeMap<(String, String), Group> = BTreeMap::new();
    for entry in entries {
        if !is_json(entry) || entry.kind == "document" {
            continue;
        }
        if pattern.is_some_and(|pattern| !matches_text(pattern, &entry.url)) {
            continue;
        }
        let key = (entry.method.clone(), template(&entry.url));
        let group = groups.entry(key).or_insert_with(|| (0, BTreeSet::new(), BTreeSet::new(), None, entry.url.clone()));
        group.0 += 1;
        for (name, _) in query_pairs(&entry.url) {
            group.1.insert(name);
        }
        if let Some(status) = entry.status {
            group.2.insert(status);
        }
        if group.3.is_none() {
            group.3.clone_from(&entry.shape);
        }
    }
    let mut endpoints: Vec<Endpoint> = groups
        .into_iter()
        .map(|((method, template), (count, keys, statuses, shape, example))| Endpoint {
            method,
            template,
            count,
            query_keys: keys.into_iter().collect(),
            statuses: statuses.into_iter().collect(),
            shape,
            example,
        })
        .collect();
    endpoints.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.template.cmp(&b.template)));
    endpoints
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_with_requests() -> NetLog {
        let mut log = NetLog::default();
        log.record("t1", "s1", None, &json!({ "k": "req", "id": 1, "doc": "d", "type": "fetch", "method": "GET", "url": "https://a.test/api/items/42?page=2", "t": 1000 }));
        log.record("t1", "s1", None, &json!({ "k": "res", "id": 1, "doc": "d", "status": 200, "mime": "application/json", "headers": [["Set-Cookie", "s=1"]], "size": 120, "t": 1034 }));
        log.record("t1", "s1", None, &json!({ "k": "body", "id": 1, "doc": "d", "shape": { "items": [{ "id": "number" }] }, "t": 1040 }));
        log.record(
            "t1",
            "s1",
            None,
            &json!({ "k": "req", "id": 2, "doc": "d", "type": "xhr", "method": "POST", "url": "https://a.test/api/items/43", "t": 1100 }),
        );
        log.record("t1", "s1", None, &json!({ "k": "fail", "id": 2, "doc": "d", "error": "offline", "t": 1110 }));
        log.document("t2", "s2", None, "https://b.test/", 200, "text/html", Vec::new(), Some(512));
        log
    }

    #[test]
    fn queries_keep_only_entries_of_allowed_spaces() {
        let log = log_with_requests();
        let only_s1 = Filter { spaces: Some(BTreeSet::from(["s1".to_string()])), ..Filter::default() };
        assert!(log.query(&only_s1).iter().all(|entry| entry.space == "s1"));
        assert_eq!(log.query(&only_s1).len(), 2);
        let none = Filter { spaces: Some(BTreeSet::new()), ..Filter::default() };
        assert!(log.query(&none).is_empty());
        assert_eq!(log.query(&Filter::default()).len(), 3);
    }

    #[test]
    fn records_pair_requests_with_their_responses() {
        let log = log_with_requests();
        let first = log.get("r1").expect("r1");
        assert_eq!(first.status, Some(200));
        assert_eq!(first.duration_ms, Some(34));
        assert!(first.shape.is_some());
        let second = log.get("r2").expect("r2");
        assert_eq!(second.error.as_deref(), Some("offline"));
        assert_eq!(line(first), "r1 GET 200 fetch /api/items/42?page=2 120 B 34ms");
        assert!(line(second).ends_with("(offline)"));
    }

    #[test]
    fn filters_narrow_by_tab_url_method_status_and_since() {
        let log = log_with_requests();
        let base = Filter { limit: 30, ..Filter::default() };
        assert_eq!(log.query(&base).len(), 3);
        assert_eq!(log.query(&Filter { tab: Some("t1".into()), ..base.clone() }).len(), 2);
        assert_eq!(log.query(&Filter { pattern: Some("/api/".into()), ..base.clone() }).len(), 2);
        assert_eq!(log.query(&Filter { method: Some("post".into()), ..base.clone() }).len(), 1);
        assert_eq!(log.query(&Filter { status: parse_status("2xx"), ..base.clone() }).len(), 2);
        assert_eq!(log.query(&Filter { since: seq_of("r2"), ..base.clone() }).len(), 1);
        assert_eq!(log.query(&Filter { limit: 1, ..base }).len(), 1);
    }

    #[test]
    fn status_ranges_parse() {
        assert_eq!(parse_status("4xx"), Some((400, 499)));
        assert_eq!(parse_status("400-599"), Some((400, 599)));
        assert_eq!(parse_status(">=500"), Some((500, 999)));
        assert_eq!(parse_status("404"), Some((404, 404)));
        assert_eq!(parse_status("bad"), None);
    }

    #[test]
    fn details_and_har_redact_credentials() {
        let log = log_with_requests();
        let entry = log.get("r1").expect("r1");
        assert_eq!(detail(entry)["responseHeaders"][0]["value"], "[redacted]");
        let har = har(&[entry], "0.1.0");
        assert_eq!(har["log"]["version"], "1.2");
        assert_eq!(har["log"]["entries"][0]["response"]["status"], 200);
        assert_eq!(har["log"]["entries"][0]["request"]["queryString"][0]["name"], "page");
        assert_eq!(har["log"]["entries"][0]["response"]["headers"][0]["value"], "[redacted]");
    }

    #[test]
    fn templates_fold_ids_and_discovery_groups_json_endpoints() {
        assert_eq!(template("https://a.test/api/items/42?x=1"), "https://a.test/api/items/{id}");
        assert_eq!(template("https://a.test/u/3f2a9c4e-1b2d-4c5e-9f00-112233445566/edit"), "https://a.test/u/{id}/edit");
        assert_eq!(template("https://a.test/docs/getting-started"), "https://a.test/docs/getting-started");
        let log = log_with_requests();
        let all = log.query(&Filter::default());
        let endpoints = discover(&all, None);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].template, "https://a.test/api/items/{id}");
        assert_eq!(endpoints[0].query_keys, vec!["page".to_string()]);
        assert!(discover(&all, Some("/nothing/")).is_empty());
    }
}
