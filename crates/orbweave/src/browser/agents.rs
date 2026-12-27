use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;

pub const DEFAULT_LEASE_MS: i64 = 60_000;

const COLORS: &[&str] = &["#3b82f6", "#22a06b", "#e5484d", "#f5a524", "#8e4ec6", "#12a594", "#d6409f", "#6e56cf"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSession {
    pub current_tab: Option<String>,
    pub tabs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentRecord {
    pub id: String,
    pub client: String,
    pub label: String,
    pub color: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub last_command: Option<String>,
    pub status: Option<String>,
    pub progress: Option<f64>,
    pub paused: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LeaseMode {
    Read,
    Write,
}

impl LeaseMode {
    pub fn parse(text: &str) -> LeaseMode {
        if text == "read" { LeaseMode::Read } else { LeaseMode::Write }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lease {
    pub id: String,
    pub tab: String,
    pub agent: String,
    pub mode: LeaseMode,
    pub ttl_ms: i64,
    pub expires_ms: i64,
}

const DEPARTED_KEPT: usize = 32;

#[derive(Debug, Default)]
pub struct Agents {
    sessions: HashMap<String, AgentSession>,
    records: BTreeMap<String, AgentRecord>,
    departed: Vec<String>,
    pub paused_all: bool,
    pub killed: bool,
    pub leases: Vec<Lease>,
    pub released: BTreeSet<String>,
    pub takeovers: BTreeMap<String, String>,
    next_lease: u64,
}

pub fn label_for(id: &str) -> String {
    let base = id.split('#').next().unwrap_or(id);
    let known = match base {
        "claude-code" => Some("Claude Code"),
        "claude-desktop" => Some("Claude Desktop"),
        "codex" => Some("Codex"),
        "cursor" => Some("Cursor"),
        "gemini" => Some("Gemini"),
        "cli" => Some("CLI"),
        "http" => Some("HTTP"),
        "vscode" => Some("VS Code"),
        "zed" => Some("Zed"),
        _ => None,
    };
    let name = known.map(str::to_owned).unwrap_or_else(|| {
        let mut chars = base.chars();
        chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
    });
    match id.split_once('#') {
        Some((_, number)) => format!("{name} #{number}"),
        None => name,
    }
}

pub fn color_for(id: &str) -> String {
    let digest = orbweave_sys::sha256(id.as_bytes());
    COLORS[usize::from(digest[0]) % COLORS.len()].to_owned()
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_owned();
    if out.is_empty() { "mcp".to_owned() } else { out }
}

impl Agents {
    pub fn session(&mut self, agent: &str) -> &mut AgentSession {
        self.sessions.entry(agent.to_owned()).or_default()
    }

    pub fn get(&self, agent: &str) -> Option<&AgentSession> {
        self.sessions.get(agent)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.records.keys().map(String::as_str)
    }

    pub fn adopt_tab(&mut self, agent: &str, tab: &str) {
        let session = self.session(agent);
        if !session.tabs.iter().any(|known| known == tab) {
            session.tabs.push(tab.to_owned());
        }
        session.current_tab = Some(tab.to_owned());
    }

    pub fn leave(&mut self, agent: &str, tab_owners: &HashSet<&str>) {
        self.sessions.remove(agent);
        self.leases.retain(|lease| lease.agent != agent);
        if self.records.contains_key(agent) {
            self.departed.push(agent.to_owned());
        }
        let mut surplus = self.departed.len().saturating_sub(DEPARTED_KEPT);
        let records = &mut self.records;
        self.departed.retain(|gone| {
            let forget = surplus > 0 && !tab_owners.contains(gone.as_str());
            if forget {
                surplus -= 1;
                records.remove(gone);
            }
            !forget
        });
    }

    pub fn drop_tab(&mut self, agent: &str, tab: &str) {
        if let Some(session) = self.sessions.get_mut(agent) {
            session.tabs.retain(|known| known != tab);
            if session.current_tab.as_deref() == Some(tab) {
                session.current_tab = session.tabs.last().cloned();
            }
        }
    }

    pub fn forget_tab(&mut self, tab: &str) {
        for session in self.sessions.values_mut() {
            session.tabs.retain(|known| known != tab);
            if session.current_tab.as_deref() == Some(tab) {
                session.current_tab = session.tabs.last().cloned();
            }
        }
        self.leases.retain(|lease| lease.tab != tab);
        self.released.remove(tab);
        self.takeovers.remove(tab);
    }

    pub fn touch(&mut self, id: &str, client: &str, command: &str, now: i64) -> &mut AgentRecord {
        let record = self.records.entry(id.to_owned()).or_insert_with(|| AgentRecord {
            id: id.to_owned(),
            client: client.to_owned(),
            label: label_for(id),
            color: color_for(id),
            first_seen_ms: now,
            last_seen_ms: now,
            last_command: None,
            status: None,
            progress: None,
            paused: false,
            stopped: false,
        });
        record.last_seen_ms = now;
        record.last_command = Some(command.to_owned());
        record
    }

    pub fn record(&self, id: &str) -> Option<&AgentRecord> {
        self.records.get(id)
    }

    pub fn record_mut(&mut self, id: &str) -> Option<&mut AgentRecord> {
        self.records.get_mut(id)
    }

    pub fn records(&self) -> impl Iterator<Item = &AgentRecord> {
        self.records.values()
    }

    pub fn records_mut(&mut self) -> impl Iterator<Item = &mut AgentRecord> {
        self.records.values_mut()
    }

    pub fn is_stopped(&self, id: &str) -> bool {
        self.killed || self.records.get(id).is_some_and(|record| record.stopped)
    }

    pub fn takeover_of(&self, agent: &str) -> Option<&str> {
        self.takeovers.iter().find(|(_, owner)| owner.as_str() == agent).map(|(tab, _)| tab.as_str())
    }

    pub fn is_held(&self, id: &str) -> bool {
        self.paused_all || self.records.get(id).is_some_and(|record| record.paused)
    }

    pub fn is_paused(&self, id: &str) -> bool {
        self.is_held(id) || self.takeover_of(id).is_some()
    }

    fn holder(&self, tab: &str, agent: &str) -> Option<&Lease> {
        self.leases.iter().find(|lease| lease.tab == tab && lease.agent == agent)
    }

    pub fn may_write(&self, tab: &str, agent: &str, owner: Option<&str>) -> Result<(), String> {
        if let Some(other) = self.leases.iter().find(|lease| lease.tab == tab && lease.agent != agent && lease.mode == LeaseMode::Write) {
            return Err(format!("{} holds a write lease on {tab}", other.agent));
        }
        if self.holder(tab, agent).is_some_and(|lease| lease.mode == LeaseMode::Write) {
            return Ok(());
        }
        match owner {
            Some(owner) if owner != agent && !self.released.contains(tab) => Err(format!("{tab} belongs to {owner}")),
            _ => Ok(()),
        }
    }

    pub fn claim(&mut self, tab: &str, agent: &str, owner: Option<&str>, mode: LeaseMode, ttl_ms: i64, now: i64) -> Result<Lease, String> {
        for lease in &self.leases {
            if lease.tab == tab && lease.agent != agent && (lease.mode == LeaseMode::Write || mode == LeaseMode::Write) {
                return Err(format!(
                    "{} holds a {} lease on {tab}",
                    lease.agent,
                    if lease.mode == LeaseMode::Write { "write" } else { "read" }
                ));
            }
        }
        if mode == LeaseMode::Write
            && let Some(owner) = owner.filter(|owner| *owner != agent && !self.released.contains(tab))
        {
            return Err(format!("{tab} belongs to {owner}"));
        }
        self.leases.retain(|lease| !(lease.tab == tab && lease.agent == agent));
        self.next_lease += 1;
        let lease = Lease {
            id: format!("l{}", self.next_lease),
            tab: tab.to_owned(),
            agent: agent.to_owned(),
            mode,
            ttl_ms,
            expires_ms: now + ttl_ms,
        };
        self.leases.push(lease.clone());
        Ok(lease)
    }

    pub fn release(&mut self, tab: &str, agent: &str, owner: Option<&str>) -> bool {
        let before = self.leases.len();
        self.leases.retain(|lease| !(lease.tab == tab && lease.agent == agent));
        let mut released = before != self.leases.len();
        if owner == Some(agent) {
            released |= self.released.insert(tab.to_owned());
        }
        released
    }

    pub fn transfer(&mut self, tab: &str, from: &str, to: &str) {
        self.leases.retain(|lease| lease.tab != tab);
        self.released.remove(tab);
        self.drop_tab(from, tab);
        self.adopt_tab(to, tab);
    }

    pub fn renew(&mut self, tab: &str, agent: &str, now: i64) -> Option<Lease> {
        let lease = self.leases.iter_mut().find(|lease| lease.tab == tab && lease.agent == agent)?;
        lease.expires_ms = now + lease.ttl_ms;
        Some(lease.clone())
    }

    pub fn expire(&mut self, now: i64) -> Vec<Lease> {
        let (expired, kept): (Vec<Lease>, Vec<Lease>) =
            std::mem::take(&mut self.leases).into_iter().partition(|lease| lease.expires_ms <= now);
        self.leases = kept;
        expired
    }

    pub fn revoke_all(&mut self, agent: Option<&str>) -> usize {
        let before = self.leases.len();
        self.leases.retain(|lease| agent.is_some_and(|agent| lease.agent != agent));
        before - self.leases.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopted_tabs_become_current_and_forgetting_falls_back() {
        let mut agents = Agents::default();
        agents.adopt_tab("codex#1", "t1");
        agents.adopt_tab("codex#1", "t2");
        assert_eq!(agents.get("codex#1").unwrap().current_tab.as_deref(), Some("t2"));
        agents.forget_tab("t2");
        assert_eq!(agents.get("codex#1").unwrap().current_tab.as_deref(), Some("t1"));
        assert!(agents.get("claude#1").is_none());
    }

    #[test]
    fn agents_that_left_long_ago_are_forgotten_unless_they_own_a_tab() {
        let mut agents = Agents::default();
        agents.touch("codex", "cli", "tabs.list", 0);
        for number in 0..1000 {
            let id = format!("mcp#{number}");
            agents.touch(&id, "mcp", "tabs.list", number);
            agents.leave(&id, &HashSet::from(["mcp#3"]));
        }
        let known: Vec<&str> = agents.ids().collect();
        assert_eq!(known.len(), DEPARTED_KEPT + 1);
        assert!(["codex", "mcp#3", "mcp#999"].iter().all(|id| known.contains(id)));
        assert!(!known.contains(&"mcp#4"));
    }

    #[test]
    fn labels_and_colors_come_from_the_identity() {
        assert_eq!(label_for("claude-code#2"), "Claude Code #2");
        assert_eq!(label_for("codex"), "Codex");
        assert_eq!(label_for("my-script"), "My-script");
        assert_eq!(color_for("codex"), color_for("codex"));
        assert!(color_for("codex").starts_with('#'));
        assert_eq!(slug("Claude Code"), "claude-code");
        assert_eq!(slug("  "), "mcp");
    }

    #[test]
    fn records_track_calls_and_pauses() {
        let mut agents = Agents::default();
        agents.touch("codex", "cli", "tabs.list", 5);
        agents.touch("codex", "cli", "tab.open", 9);
        let record = agents.record("codex").unwrap();
        assert_eq!((record.first_seen_ms, record.last_seen_ms), (5, 9));
        assert_eq!(record.last_command.as_deref(), Some("tab.open"));
        assert!(!agents.is_paused("codex"));
        agents.record_mut("codex").unwrap().paused = true;
        assert!(agents.is_paused("codex"));
        agents.record_mut("codex").unwrap().paused = false;
        agents.takeovers.insert("t3".into(), "codex".into());
        assert!(agents.is_paused("codex"));
        assert!(!agents.is_stopped("codex"));
        agents.killed = true;
        assert!(agents.is_stopped("codex"));
    }

    #[test]
    fn owners_hold_their_tabs_until_they_release_them() {
        let mut agents = Agents::default();
        assert!(agents.may_write("t1", "codex", Some("codex")).is_ok());
        assert_eq!(agents.may_write("t1", "claude", Some("codex")).unwrap_err(), "t1 belongs to codex");
        assert!(agents.claim("t1", "claude", Some("codex"), LeaseMode::Write, 1000, 0).is_err());
        assert!(agents.claim("t1", "claude", Some("codex"), LeaseMode::Read, 1000, 0).is_ok());
        assert!(agents.release("t1", "codex", Some("codex")));
        let lease = agents.claim("t1", "claude", Some("codex"), LeaseMode::Write, 1000, 0).unwrap();
        assert_eq!(lease.id, "l2");
        assert!(agents.may_write("t1", "claude", Some("codex")).is_ok());
        assert_eq!(agents.may_write("t1", "codex", Some("codex")).unwrap_err(), "claude holds a write lease on t1");
    }

    #[test]
    fn write_leases_are_exclusive_and_read_leases_shared() {
        let mut agents = Agents::default();
        agents.claim("t5", "a", None, LeaseMode::Read, 1000, 0).unwrap();
        agents.claim("t5", "b", None, LeaseMode::Read, 1000, 0).unwrap();
        assert!(agents.claim("t5", "c", None, LeaseMode::Write, 1000, 0).is_err());
        agents.revoke_all(None);
        agents.claim("t5", "c", None, LeaseMode::Write, 1000, 0).unwrap();
        assert!(agents.claim("t5", "a", None, LeaseMode::Read, 1000, 0).is_err());
    }

    #[test]
    fn leases_renew_and_expire() {
        let mut agents = Agents::default();
        agents.claim("t2", "a", None, LeaseMode::Write, 1000, 0).unwrap();
        assert_eq!(agents.renew("t2", "a", 500).unwrap().expires_ms, 1500);
        assert!(agents.expire(1000).is_empty());
        let expired = agents.expire(1500);
        assert_eq!(expired.len(), 1);
        assert!(agents.leases.is_empty());
    }

    #[test]
    fn transfers_move_the_tab_between_sessions() {
        let mut agents = Agents::default();
        agents.adopt_tab("a", "t4");
        agents.claim("t4", "a", Some("a"), LeaseMode::Write, 1000, 0).unwrap();
        agents.transfer("t4", "a", "b");
        assert!(agents.get("a").unwrap().tabs.is_empty());
        assert_eq!(agents.get("b").unwrap().current_tab.as_deref(), Some("t4"));
        assert!(agents.leases.is_empty());
    }
}
