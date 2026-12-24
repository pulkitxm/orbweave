use serde::{Deserialize, Serialize};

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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    pub default_search: String,
    pub restore_session: bool,
    pub new_tab_url: String,
    pub downloads_dir: Option<String>,
    pub user_agent: Option<String>,
    pub ask_where_to_save: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            default_search: "ddg".into(),
            restore_session: true,
            new_tab_url: String::new(),
            downloads_dir: None,
            user_agent: None,
            ask_where_to_save: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TabPolicy {
    pub sleep_enabled: bool,
    pub sleep_after_minutes: u32,
    pub max_awake_tabs: u32,
    pub never_sleep_audible: bool,
    pub never_sleep_pinned: bool,
    pub archive_enabled: bool,
    pub archive_after_hours: u32,
    pub archive_keep_days: u32,
    pub lazy_restore: bool,
}

impl Default for TabPolicy {
    fn default() -> Self {
        Self {
            sleep_enabled: true,
            sleep_after_minutes: 15,
            max_awake_tabs: 10,
            never_sleep_audible: true,
            never_sleep_pinned: false,
            archive_enabled: true,
            archive_after_hours: 12,
            archive_keep_days: 30,
            lazy_restore: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SidebarSide {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub mode: ThemeMode,
    pub sidebar_side: SidebarSide,
    pub sidebar_width: u32,
    pub sidebar_hidden: bool,
    pub show_url_bar: bool,
    pub page_inset: u32,
    pub reduce_motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: ThemeMode::System,
            sidebar_side: SidebarSide::Left,
            sidebar_width: 260,
            sidebar_hidden: false,
            show_url_bar: true,
            page_inset: 8,
            reduce_motion: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    pub https_upgrade: bool,
    pub block_trackers: bool,
    pub send_do_not_track: bool,
    pub record_history: bool,
    pub clear_history_on_exit: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self { https_upgrade: true, block_trackers: true, send_do_not_track: false, record_history: true, clear_history_on_exit: false }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentAccess {
    #[default]
    Full,
    ReadOnly,
    Off,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchEngine {
    pub keyword: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub suggest_url: Option<String>,
}

impl SearchEngine {
    pub fn defaults() -> Vec<Self> {
        let engine =
            |keyword: &str, name: &str, url: &str| Self { keyword: keyword.into(), name: name.into(), url: url.into(), suggest_url: None };
        vec![
            engine("ddg", "DuckDuckGo", "https://duckduckgo.com/?q=%s"),
            engine("g", "Google", "https://www.google.com/search?q=%s"),
            engine("b", "Bing", "https://www.bing.com/search?q=%s"),
            engine("k", "Kagi", "https://kagi.com/search?q=%s"),
            engine("br", "Brave", "https://search.brave.com/search?q=%s"),
            engine("pp", "Perplexity", "https://www.perplexity.ai/search?q=%s"),
            engine("w", "Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s"),
            engine("gh", "GitHub", "https://github.com/search?q=%s"),
            engine("yt", "YouTube", "https://www.youtube.com/results?search_query=%s"),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Boost {
    pub id: String,
    pub name: String,
    pub domain: String,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub js: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl Settings {
    pub fn engine(&self, keyword: &str) -> Option<&SearchEngine> {
        self.search_engines.iter().find(|e| e.keyword == keyword)
    }

    pub fn default_engine(&self) -> &SearchEngine {
        self.engine(&self.general.default_search).or_else(|| self.search_engines.first()).expect("at least one search engine")
    }

    pub fn boosts_for_host(&self, host: &str) -> impl Iterator<Item = &Boost> {
        let host = host.trim_start_matches("www.").to_ascii_lowercase();
        self.boosts.iter().filter(move |b| {
            let domain = b.domain.trim_start_matches("www.").to_ascii_lowercase();
            b.enabled && (host == domain || host.ends_with(&format!(".{domain}")))
        })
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

    #[test]
    fn boosts_match_subdomains() {
        let mut s = Settings::default();
        s.boosts.push(Boost {
            id: "b".into(),
            name: "x".into(),
            domain: "example.com".into(),
            css: "body{}".into(),
            js: String::new(),
            enabled: true,
        });
        assert_eq!(s.boosts_for_host("www.example.com").count(), 1);
        assert_eq!(s.boosts_for_host("docs.example.com").count(), 1);
        assert_eq!(s.boosts_for_host("notexample.com").count(), 0);
    }
}
