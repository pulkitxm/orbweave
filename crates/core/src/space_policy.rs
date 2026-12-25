use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    #[default]
    Full,
    ReadOnly,
    Off,
}

impl AgentAccess {
    pub const NAMES: &'static [&'static str] = &["full", "read_only", "off"];

    pub fn as_str(self) -> &'static str {
        match self {
            AgentAccess::Full => "full",
            AgentAccess::ReadOnly => "read_only",
            AgentAccess::Off => "off",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "full" => Some(AgentAccess::Full),
            "read_only" => Some(AgentAccess::ReadOnly),
            "off" => Some(AgentAccess::Off),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Block,
}

impl PermissionDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionDecision::Allow => "allow",
            PermissionDecision::Block => "block",
        }
    }
}

pub type SitePermissions = BTreeMap<String, BTreeMap<String, PermissionDecision>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SpacePolicy {
    #[serde(default)]
    pub agent_access: Option<AgentAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub site_permissions: SitePermissions,
}

pub fn site_key(site: &str) -> String {
    let trimmed = site.trim();
    let without_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);
    let host = without_scheme.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

impl SpacePolicy {
    pub fn remember(&mut self, site: &str, kind: &str, decision: PermissionDecision) {
        self.site_permissions.entry(site_key(site)).or_default().insert(kind.to_owned(), decision);
    }

    pub fn decision(&self, site: &str, kind: &str) -> Option<PermissionDecision> {
        self.site_permissions.get(&site_key(site))?.get(kind).copied()
    }

    pub fn forget(&mut self, site: &str) -> usize {
        self.site_permissions.remove(&site_key(site)).map_or(0, |kinds| kinds.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_levels_serialize_in_the_documented_words() {
        for (access, word) in [(AgentAccess::Full, "full"), (AgentAccess::ReadOnly, "read_only"), (AgentAccess::Off, "off")] {
            assert_eq!(serde_json::to_string(&access).unwrap(), format!("\"{word}\""));
            assert_eq!(AgentAccess::parse(word), Some(access));
            assert_eq!(access.as_str(), word);
        }
        assert!(serde_json::from_str::<AgentAccess>("\"readonly\"").is_err());
        assert_eq!(AgentAccess::NAMES, &["full", "read_only", "off"]);
    }

    #[test]
    fn site_keys_are_lowercase_hosts() {
        assert_eq!(site_key("https://Meet.Example.com:8443/room?x=1"), "meet.example.com");
        assert_eq!(site_key("meet.example.com"), "meet.example.com");
        assert_eq!(site_key("http://user@[::1]:80/"), "::1");
        assert_eq!(site_key("Example.COM."), "example.com");
    }

    #[test]
    fn permission_decisions_are_remembered_per_site() {
        let mut policy = SpacePolicy::default();
        policy.remember("https://meet.example.com/a", "camera", PermissionDecision::Allow);
        policy.remember("meet.example.com", "microphone", PermissionDecision::Block);
        assert_eq!(policy.decision("MEET.example.com", "camera"), Some(PermissionDecision::Allow));
        assert_eq!(policy.decision("meet.example.com", "location"), None);
        assert_eq!(policy.forget("https://meet.example.com"), 2);
        assert!(policy.site_permissions.is_empty());
    }

    #[test]
    fn empty_policies_serialize_compactly() {
        let json = serde_json::to_value(SpacePolicy::default()).unwrap();
        assert_eq!(json, serde_json::json!({ "agent_access": null }));
        let policy: SpacePolicy =
            serde_json::from_value(serde_json::json!({ "agent_access": "read_only", "created_by": "codex" })).unwrap();
        assert_eq!(policy.agent_access, Some(AgentAccess::ReadOnly));
        assert_eq!(policy.created_by.as_deref(), Some("codex"));
    }
}
