use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use orbweave_registry::CommandSpec;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::browser::Browser;
use crate::command::Caller;
use crate::error::CommandError;

pub const AUDIT_LIMIT: usize = 500;
pub const REDACTED: &str = "[redacted]";
const SECRET_KEYS: &[&str] = &["password", "secret", "token", "otp", "passcode", "cookie", "credentialvalue", "card"];
const SECRET_TARGETS: &[&str] = &[
    "password",
    "passwd",
    "passcode",
    "secret",
    "token",
    "otp",
    "onetime",
    "cvv",
    "cvc",
    "cardnumber",
    "securitycode",
    "verificationcode",
    "2fa",
];
const URL_SECRET_KEYS: &[&str] = &["auth", "code", "key", "sig", "session", "credential", "jwt"];
const TARGET_KEYS: &[&str] = &["target", "label", "field", "name", "selector"];
const VALUE_KEYS: &[&str] = &["value", "text", "html", "values", "keys"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub t: String,
    pub at_ms: i64,
    pub agent: String,
    pub tool: String,
    pub params: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    pub prev: String,
}

#[derive(Debug, Default)]
pub struct Log {
    pub entries: VecDeque<Entry>,
    dir: Option<PathBuf>,
    last_hash: String,
    next_seq: u64,
    unwritten: Vec<String>,
}

pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn rfc3339(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

pub fn day_of(ms: i64) -> String {
    rfc3339(ms)[..10].to_owned()
}

fn normalized(key: &str) -> String {
    key.to_ascii_lowercase().replace(['_', '-', ' '], "")
}

fn is_secret(key: &str) -> bool {
    let key = normalized(key);
    SECRET_KEYS.iter().any(|secret| key.contains(secret))
}

fn names_secret_field(target: &str) -> bool {
    let target = normalized(target);
    SECRET_TARGETS.iter().any(|secret| target.contains(secret))
}

fn is_url_secret(key: &str) -> bool {
    let key = normalized(key);
    is_secret(&key) || URL_SECRET_KEYS.iter().any(|secret| key.contains(secret))
}

pub fn redact_url(url: &str) -> String {
    if !url.contains("://") {
        return url.to_owned();
    }
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (url, None),
    };
    let Some((base, query)) = rest.split_once('?') else {
        return url.to_owned();
    };
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) if is_url_secret(key) && !value.is_empty() => format!("{key}={REDACTED}"),
            _ => pair.to_owned(),
        })
        .collect();
    let mut out = format!("{base}?{}", pairs.join("&"));
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let secret_field = TARGET_KEYS.iter().any(|key| map.get(*key).and_then(Value::as_str).is_some_and(names_secret_field));
            let mut out = Map::new();
            for (key, inner) in map {
                let hidden = is_secret(key) || (secret_field && VALUE_KEYS.contains(&key.as_str()));
                let shown = if hidden { Value::String(REDACTED.into()) } else { redact(inner) };
                out.insert(key.clone(), shown);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        Value::String(text) => Value::String(redact_url(text)),
        other => other.clone(),
    }
}

pub fn line_hash(line: &str) -> String {
    orbweave_sys::sha256(line.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn verify_chain(lines: &[&str]) -> Result<(), usize> {
    for (index, pair) in lines.windows(2).enumerate() {
        let next: Entry = serde_json::from_str(pair[1]).map_err(|_| index + 1)?;
        if next.prev != line_hash(pair[0]) {
            return Err(index + 1);
        }
    }
    Ok(())
}

fn parsed(line: &[u8]) -> Option<Entry> {
    serde_json::from_slice(line).ok()
}

fn last_line(dir: &Path) -> Option<(String, u64)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    files.iter().rev().find_map(|file| {
        let _ = orbweave_sys::paths::mend_last_line(file, |line| parsed(line).is_some());
        let bytes = std::fs::read(file).ok()?;
        let mut lines = bytes.split(|byte| *byte == b'\n').rev().filter(|line| !line.trim_ascii().is_empty());
        lines.find_map(|line| Some((String::from_utf8(line.to_vec()).ok()?, parsed(line)?.seq)))
    })
}

impl Log {
    pub fn open(dir: PathBuf) -> Log {
        let (last_hash, next_seq) = last_line(&dir).map(|(line, seq)| (line_hash(&line), seq)).unwrap_or_default();
        Log { last_hash, next_seq, dir: Some(dir), ..Log::default() }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn file_for(&self, ms: i64) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join(format!("{}.jsonl", day_of(ms))))
    }

    pub fn append(&mut self, mut entry: Entry) -> Entry {
        self.next_seq += 1;
        entry.seq = self.next_seq;
        entry.prev = self.last_hash.clone();
        let line = serde_json::to_string(&entry).unwrap_or_default();
        self.last_hash = line_hash(&line);
        if let Some(path) = self.file_for(entry.at_ms) {
            self.unwritten.push(line);
            match orbweave_sys::paths::append_line(&path, &self.unwritten.join("\n")) {
                Ok(()) => self.unwritten.clear(),
                Err(error) => eprintln!("orbweave: cannot write the audit log: {error}"),
            }
        }
        self.entries.push_back(entry.clone());
        while self.entries.len() > AUDIT_LIMIT {
            self.entries.pop_front();
        }
        entry
    }

    pub fn push(&mut self, entry: Entry) {
        self.append(entry);
    }

    pub fn for_agent(&self, agent: Option<&str>, since: u64, limit: usize) -> Vec<Entry> {
        let matching: Vec<&Entry> =
            self.entries.iter().filter(|entry| entry.seq > since && agent.is_none_or(|agent| entry.agent == agent)).collect();
        let skip = matching.len().saturating_sub(limit);
        matching.into_iter().skip(skip).cloned().collect()
    }
}

pub fn approval_id(error: &CommandError) -> Option<String> {
    let start = error.message.find("(approval ")? + "(approval ".len();
    let rest = &error.message[start..];
    let end = rest.find(')')?;
    Some(rest[..end].to_owned())
}

pub fn record(browser: &mut Browser, caller: &Caller, spec: &CommandSpec, args: &Value, denied: Option<&CommandError>) {
    let Some(agent) = caller.agent_id() else {
        return;
    };
    let tab = args
        .get("tab")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| browser.agents.get(agent).and_then(|session| session.current_tab.clone()));
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| tab.as_deref().and_then(|tab| browser.state.find_tab(tab)).map(|(_, entry)| entry.url.clone()))
        .map(|url| redact_url(&url));
    let at_ms = orbweave_sys::now_ms();
    browser.surfaces.audit.append(Entry {
        seq: 0,
        t: rfc3339(at_ms),
        at_ms,
        agent: agent.to_owned(),
        tool: spec.tool_name(),
        params: redact(args),
        tab,
        url,
        result: denied.map_or_else(|| "ok".to_owned(), |error| error.code.as_str().to_owned()),
        approval: denied.and_then(approval_id),
        prev: String::new(),
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;

    fn entry(agent: &str, tool: &str) -> Entry {
        Entry {
            seq: 0,
            t: String::new(),
            at_ms: 1_766_570_000_000,
            agent: agent.into(),
            tool: tool.into(),
            params: json!({}),
            tab: None,
            url: None,
            result: "ok".into(),
            approval: None,
            prev: String::new(),
        }
    }

    #[test]
    fn the_log_keeps_only_recent_entries() {
        let mut log = Log::default();
        for _ in 0..AUDIT_LIMIT + 3 {
            log.push(entry("codex", "tabs_list"));
        }
        assert_eq!(log.entries.len(), AUDIT_LIMIT);
        assert_eq!(log.entries.front().map(|e| e.seq), Some(4));
    }

    #[test]
    fn timestamps_are_utc_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_766_570_723_000), "2025-12-24T10:05:23Z");
        assert_eq!(day_of(951_782_400_000), "2000-02-29");
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn secrets_are_redacted_at_any_depth() {
        let params = json!({ "target": "label:Email", "password": "hunter2", "nested": [{ "apiToken": "x" }], "value": "ada" });
        assert_eq!(
            redact(&params),
            json!({ "target": "label:Email", "password": REDACTED, "nested": [{ "apiToken": REDACTED }], "value": "ada" })
        );
    }

    #[test]
    fn values_typed_into_secret_fields_are_redacted() {
        let fill = json!({ "target": "label:Password", "value": "hunter2" });
        assert_eq!(redact(&fill), json!({ "target": "label:Password", "value": REDACTED }));
        let otp =
            json!({ "fields": [{ "target": "label:One-time code", "value": "123456" }, { "target": "label:Email", "value": "ada" }] });
        assert_eq!(
            redact(&otp),
            json!({ "fields": [{ "target": "label:One-time code", "value": REDACTED }, { "target": "label:Email", "value": "ada" }] })
        );
        let typed = json!({ "target": "css:input[type=password]", "text": "x" });
        assert_eq!(redact(&typed)["text"], REDACTED);
        assert_eq!(redact(&json!({ "target": "label:Password", "html": "<b>x</b>" }))["html"], REDACTED);
    }

    #[test]
    fn secret_query_values_are_redacted_from_urls() {
        assert_eq!(
            redact_url("https://a.test/cb?code=abc&state=1&access_token=t#frag"),
            format!("https://a.test/cb?code={REDACTED}&state=1&access_token={REDACTED}#frag")
        );
        assert_eq!(redact_url("https://a.test/search?q=shoes"), "https://a.test/search?q=shoes");
        assert_eq!(redact_url("not a url?token=x"), "not a url?token=x");
        assert_eq!(redact(&json!({ "url": "https://a.test/?apiKey=k" })), json!({ "url": format!("https://a.test/?apiKey={REDACTED}") }));
    }

    #[test]
    fn files_form_a_hash_chain_across_restarts() {
        let dir = std::env::temp_dir().join(format!("ow-audit-{}", orbweave_sys::random_u64()));
        let mut log = Log::open(dir.clone());
        log.append(entry("codex", "tab_open"));
        log.append(entry("codex", "click"));
        let mut reopened = Log::open(dir.clone());
        let third = reopened.append(entry("claude", "read"));
        assert_eq!(third.seq, 3);
        let text = std::fs::read_to_string(reopened.file_for(third.at_ms).unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(verify_chain(&lines), Ok(()));
        let tampered = lines[1].replace("click", "press");
        assert_eq!(verify_chain(&[lines[0], &tampered, lines[2]]), Err(2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_chain_goes_on_after_a_crash_or_a_full_disk() {
        let endings: [&[u8]; 4] = [b"", b"{\"seq\":3,\"t\":\"20", b"\xff\xfe\n", b"\0\0\0\0"];
        for ending in endings {
            let dir = std::env::temp_dir().join(format!("ow-audit-{}", orbweave_sys::random_u64()));
            let mut log = Log::open(dir.clone());
            log.append(entry("codex", "tab_open"));
            let last = log.append(entry("codex", "click"));
            let file = log.file_for(last.at_ms).unwrap();
            let line = std::fs::read_to_string(&file).unwrap().lines().last().unwrap().to_owned();
            let mut bytes = std::fs::read(&file).unwrap();
            bytes.extend_from_slice(ending);
            std::fs::write(&file, bytes).unwrap();
            std::fs::write(dir.join("9999-01-01.jsonl"), b"").unwrap();
            let mut reopened = Log::open(dir.clone());
            std::fs::rename(&dir, dir.with_extension("away")).unwrap();
            std::fs::write(&dir, b"in the way").unwrap();
            let missed = reopened.append(entry("codex", "read"));
            assert_eq!((missed.seq, missed.prev.as_str()), (3, line_hash(&line).as_str()), "{ending:?}");
            std::fs::remove_file(&dir).unwrap();
            std::fs::rename(dir.with_extension("away"), &dir).unwrap();
            reopened.append(entry("codex", "read"));
            let bytes = std::fs::read(&file).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().filter(|line| line.starts_with('{')).collect();
            assert_eq!((lines.len(), verify_chain(&lines)), (4, Ok(())), "{ending:?}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn agents_read_only_their_own_entries() {
        let mut log = Log::default();
        log.push(entry("codex", "tabs_list"));
        log.push(entry("claude", "tabs_list"));
        log.push(entry("codex", "tab_open"));
        let own = log.for_agent(Some("codex"), 0, 10);
        assert_eq!(own.iter().map(|e| e.tool.as_str()).collect::<Vec<_>>(), vec!["tabs_list", "tab_open"]);
        assert_eq!(log.for_agent(Some("codex"), 1, 10).len(), 1);
        assert_eq!(log.for_agent(None, 0, 2).len(), 2);
    }

    #[test]
    fn approval_ids_come_from_the_error_message() {
        let error = CommandError::new(ErrorCode::ApprovalRequired, "open tab https://a.test (approval a7)");
        assert_eq!(approval_id(&error).as_deref(), Some("a7"));
        assert_eq!(approval_id(&CommandError::denied("no")), None);
    }
}
