use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentAccess {
    #[default]
    Full,
    ReadOnly,
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SpacePolicy {
    #[serde(default)]
    pub agent_access: Option<AgentAccess>,
}
