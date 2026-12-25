use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::space_policy::AgentAccess;

pub const EVERY_SPACE: &str = "*";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConfirmLevel {
    Never,
    #[default]
    Sensitive,
    Always,
}

impl ConfirmLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            ConfirmLevel::Never => "never",
            ConfirmLevel::Sensitive => "sensitive",
            ConfirmLevel::Always => "always",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentPolicy {
    pub enabled: bool,
    pub port: u16,
    pub default_access: AgentAccess,
    pub confirm_sensitive: bool,
    pub show_activity: bool,
    pub background_tabs: bool,
    pub space_confirm: BTreeMap<String, ConfirmLevel>,
}

impl Default for AgentPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            port: 0,
            default_access: AgentAccess::Full,
            confirm_sensitive: true,
            show_activity: true,
            background_tabs: true,
            space_confirm: BTreeMap::new(),
        }
    }
}

impl AgentPolicy {
    pub fn confirm_for(&self, space: Option<&str>) -> ConfirmLevel {
        if let Some(level) = space.and_then(|space| self.space_confirm.get(space)).or_else(|| self.space_confirm.get(EVERY_SPACE)) {
            return *level;
        }
        if self.confirm_sensitive { ConfirmLevel::Sensitive } else { ConfirmLevel::Never }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confirm_level_defaults_to_sensitive_and_can_be_set_per_space() {
        let mut policy = AgentPolicy::default();
        assert_eq!(policy.confirm_for(None), ConfirmLevel::Sensitive);
        policy.confirm_sensitive = false;
        assert_eq!(policy.confirm_for(Some("work")), ConfirmLevel::Never);
        policy.space_confirm.insert("work".into(), ConfirmLevel::Always);
        assert_eq!(policy.confirm_for(Some("work")), ConfirmLevel::Always);
        policy.space_confirm.insert(EVERY_SPACE.into(), ConfirmLevel::Never);
        assert_eq!(policy.confirm_for(Some("home")), ConfirmLevel::Never);
        assert_eq!(policy.confirm_for(Some("work")), ConfirmLevel::Always);
        let json = serde_json::to_value(&policy).unwrap();
        assert_eq!(json["space_confirm"]["work"], "always");
        let parsed: AgentPolicy = serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap();
        assert!(parsed.space_confirm.is_empty());
    }
}
