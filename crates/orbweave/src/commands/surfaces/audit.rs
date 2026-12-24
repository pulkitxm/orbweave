use std::collections::VecDeque;

use orbweave_registry::CommandSpec;
use serde::Serialize;
use serde_json::Value;

use crate::browser::Browser;
use crate::command::Caller;
use crate::error::CommandError;

pub const AUDIT_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub at_ms: i64,
    pub agent: String,
    pub command: String,
    pub denied: Option<String>,
}

#[derive(Debug, Default)]
pub struct Log {
    pub entries: VecDeque<Entry>,
}

impl Log {
    pub fn push(&mut self, entry: Entry) {
        self.entries.push_back(entry);
        while self.entries.len() > AUDIT_LIMIT {
            self.entries.pop_front();
        }
    }
}

pub fn record(browser: &mut Browser, caller: &Caller, spec: &CommandSpec, _args: &Value, denied: Option<&CommandError>) {
    let Some(agent) = caller.agent_id() else {
        return;
    };
    browser.surfaces.audit.push(Entry {
        at_ms: orbweave_sys::now_ms(),
        agent: agent.to_owned(),
        command: spec.id.to_owned(),
        denied: denied.map(|error| error.code.as_str().to_owned()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_only_recent_entries() {
        let mut log = Log::default();
        for n in 0..AUDIT_LIMIT + 3 {
            log.push(Entry { at_ms: n as i64, agent: "codex".into(), command: "tabs.list".into(), denied: None });
        }
        assert_eq!(log.entries.len(), AUDIT_LIMIT);
        assert_eq!(log.entries.front().map(|e| e.at_ms), Some(3));
    }
}
