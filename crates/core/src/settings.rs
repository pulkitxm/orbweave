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
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BackupTarget {
    #[default]
    Local,
    Icloud,
    OneDrive,
    Dropbox,
    GoogleDrive,
    Box,
    Folder {
        path: String,
    },
    Github {
        repo: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedTarget {
    pub id: String,
    pub target: BackupTarget,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct BackupSchedule {
    pub id: String,
    pub cron: String,
    pub target: String,
    pub os_job: Option<String>,
    pub last_run_ms: Option<i64>,
    pub last_backup: Option<String>,
    pub last_error: Option<String>,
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
    pub targets: Vec<NamedTarget>,
    pub schedules: Vec<BackupSchedule>,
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
            targets: Vec::new(),
            schedules: Vec::new(),
        }
    }
}

impl BackupPolicy {
    pub fn named(&self, id: &str) -> Option<&BackupTarget> {
        self.targets.iter().find(|entry| entry.id == id).map(|entry| &entry.target)
    }

    pub fn next_schedule_id(&self) -> String {
        let highest = self.schedules.iter().filter_map(|s| s.id.parse::<u32>().ok()).max().unwrap_or(0);
        (highest + 1).to_string()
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
        let t = BackupTarget::Folder { path: "/tmp/x".into() };
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, r#"{"kind":"folder","path":"/tmp/x"}"#);
        assert_eq!(serde_json::from_str::<BackupTarget>(&json).unwrap(), t);
        assert_eq!(serde_json::to_string(&BackupTarget::Icloud).unwrap(), r#"{"kind":"icloud"}"#);
        assert_eq!(serde_json::to_string(&BackupTarget::OneDrive).unwrap(), r#"{"kind":"one_drive"}"#);
        assert_eq!(serde_json::to_string(&BackupTarget::Box).unwrap(), r#"{"kind":"box"}"#);
        let github = BackupTarget::Github { repo: "ada/orbweave-backup".into() };
        assert_eq!(serde_json::to_string(&github).unwrap(), r#"{"kind":"github","repo":"ada/orbweave-backup"}"#);
    }

    #[test]
    fn backup_defaults_match_the_documented_settings() {
        let json = serde_json::to_value(BackupPolicy::default()).unwrap();
        assert_eq!(json["auto"], false);
        assert_eq!(json["interval_hours"], 24);
        assert_eq!(json["target"], serde_json::json!({ "kind": "local" }));
        assert_eq!(json["keep"], 10);
        assert_eq!(json["include_sessions"], true);
        assert_eq!(json["include_history"], true);
        assert_eq!(json["encrypt"], true);
        assert_eq!(json["sync_settings"], false);
    }

    #[test]
    fn schedule_ids_count_up_and_targets_are_named() {
        let mut policy = BackupPolicy::default();
        assert_eq!(policy.next_schedule_id(), "1");
        policy.schedules.push(BackupSchedule { id: "4".into(), cron: "0 3 * * *".into(), target: "local".into(), ..Default::default() });
        assert_eq!(policy.next_schedule_id(), "5");
        policy.targets.push(NamedTarget { id: "nas".into(), target: BackupTarget::Folder { path: "/nas".into() } });
        assert_eq!(policy.named("nas"), Some(&BackupTarget::Folder { path: "/nas".into() }));
        assert_eq!(policy.named("cloud"), None);
    }
}
