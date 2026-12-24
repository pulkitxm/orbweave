use serde::{Deserialize, Serialize};

use crate::settings_agents::AgentPolicy;
use crate::settings_browse::{Appearance, Boost, General, Privacy, SearchEngine, TabPolicy};
use crate::settings_env::EnvSettings;
use crate::settings_page::PageSettings;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub tabs: TabPolicy,
    pub appearance: Appearance,
    pub privacy: Privacy,
    pub agents: AgentPolicy,
    pub backup: BackupPolicy,
    pub search_engines: Vec<SearchEngine>,
    pub boosts: Vec<Boost>,
    pub page: PageSettings,
    pub env: EnvSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            general: General::default(),
            tabs: TabPolicy::default(),
            appearance: Appearance::default(),
            privacy: Privacy::default(),
            agents: AgentPolicy::default(),
            backup: BackupPolicy::default(),
            search_engines: SearchEngine::defaults(),
            boosts: Vec::new(),
            page: PageSettings::default(),
            env: EnvSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "kind", content = "path", rename_all = "snake_case")]
pub enum BackupTarget {
    #[default]
    Local,
    Icloud,
    OneDrive,
    Dropbox,
    GoogleDrive,
    Folder(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackupPolicy {
    pub auto: bool,
    pub interval_hours: u32,
    pub target: BackupTarget,
    pub keep: u32,
    pub include_sessions: bool,
    pub include_history: bool,
    pub encrypt: bool,
    pub sync_settings: bool,
    pub last_backup_ms: Option<i64>,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            auto: false,
            interval_hours: 24,
            target: BackupTarget::Local,
            keep: 10,
            include_sessions: true,
            include_history: true,
            encrypt: true,
            sync_settings: false,
            last_backup_ms: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"tabs":{"sleep_after_minutes":5}}"#).unwrap();
        assert_eq!(s.tabs.sleep_after_minutes, 5);
        assert_eq!(s.tabs.archive_after_hours, 12);
        assert_eq!(s.general.default_search, "ddg");
        assert!(!s.search_engines.is_empty());
    }

    #[test]
    fn backup_target_round_trips() {
        let t = BackupTarget::Folder("/tmp/x".into());
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, r#"{"kind":"folder","path":"/tmp/x"}"#);
        assert_eq!(serde_json::from_str::<BackupTarget>(&json).unwrap(), t);
        assert_eq!(serde_json::to_string(&BackupTarget::Icloud).unwrap(), r#"{"kind":"icloud"}"#);
    }
}
