use std::collections::VecDeque;
use std::io::Write;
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

fn is_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace(['_', '-'], "");
    SECRET_KEYS.iter().any(|secret| key.contains(secret))
}

pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, inner) in map {
                let shown = if is_secret(key) { Value::String(REDACTED.into()) } else { redact(inner) };
                out.insert(key.clone(), shown);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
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

fn last_line(dir: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    let text = std::fs::read_to_string(files.last()?).ok()?;
    text.lines().rev().find(|line| !line.trim().is_empty()).map(str::to_owned)
}

impl Log {
    pub fn open(dir: PathBuf) -> Log {
        let last = last_line(&dir);
        let next_seq = last.as_deref().and_then(|line| serde_json::from_str::<Entry>(line).ok()).map_or(0, |entry| entry.seq);
        Log { entries: VecDeque::new(), last_hash: last.as_deref().map(line_hash).unwrap_or_default(), dir: Some(dir), next_seq }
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
            let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
                let mut options = std::fs::OpenOptions::new();
                options.create(true).append(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(&path)?;
                file.write_all(format!("{line}\n").as_bytes())
            });
            if let Err(error) = written {
                eprintln!("orbweave: cannot write the audit log: {error}");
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
        .or_else(|| tab.as_deref().and_then(|tab| browser.state.find_tab(tab)).map(|(_, entry)| entry.url.clone()));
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
