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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SpacePolicy {
    #[serde(default)]
    pub agent_access: Option<AgentAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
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
    fn empty_policies_serialize_compactly() {
        let json = serde_json::to_value(SpacePolicy::default()).unwrap();
        assert_eq!(json, serde_json::json!({ "agent_access": null }));
        let policy: SpacePolicy =
            serde_json::from_value(serde_json::json!({ "agent_access": "read_only", "created_by": "codex" })).unwrap();
        assert_eq!(policy.agent_access, Some(AgentAccess::ReadOnly));
        assert_eq!(policy.created_by.as_deref(), Some("codex"));
    }
}
