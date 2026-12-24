use serde::{Deserialize, Serialize};

use crate::space_policy::AgentAccess;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentPolicy {
    pub enabled: bool,
    pub port: u16,
    pub default_access: AgentAccess,
    pub confirm_sensitive: bool,
    pub show_activity: bool,
    pub background_tabs: bool,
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
        }
    }
}
