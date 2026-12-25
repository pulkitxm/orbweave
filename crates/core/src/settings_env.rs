use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EnvSettings {
    pub block_agent_ads: bool,
    pub cookie_value_spaces: Vec<String>,
    pub downloads_dir: Option<String>,
    pub max_download_mb: u64,
    pub watch_commands: BTreeMap<String, Vec<String>>,
    pub recordings_dir: Option<String>,
}

impl Default for EnvSettings {
    fn default() -> Self {
        Self {
            block_agent_ads: true,
            cookie_value_spaces: Vec::new(),
            downloads_dir: None,
            max_download_mb: 500,
            watch_commands: BTreeMap::new(),
            recordings_dir: None,
        }
    }
}

impl EnvSettings {
    pub fn cookie_values_allowed(&self, space: &str, ephemeral: bool) -> bool {
        ephemeral || self.cookie_value_spaces.iter().any(|allowed| allowed == space)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_block_agent_ads_and_hold_large_downloads() {
        let settings = EnvSettings::default();
        assert!(settings.block_agent_ads);
        assert_eq!(settings.max_download_mb, 500);
        assert!(settings.cookie_values_allowed("s9", true));
        assert!(!settings.cookie_values_allowed("s1", false));
    }

    #[test]
    fn partial_json_keeps_defaults() {
        let settings: EnvSettings =
            serde_json::from_str(r#"{"cookie_value_spaces":["s1"],"watch_commands":{"say":["say","fired"]}}"#).unwrap();
        assert!(settings.block_agent_ads);
        assert!(settings.cookie_values_allowed("s1", false));
        assert_eq!(settings.watch_commands["say"], vec!["say".to_string(), "fired".to_string()]);
    }
}
