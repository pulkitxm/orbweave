use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    pub default_search: String,
    pub restore_session: bool,
    pub new_tab_url: String,
    pub downloads_dir: Option<String>,
    pub user_agent: Option<String>,
    pub ask_where_to_save: bool,
    pub auto_peek: bool,
    pub system_context_menu: bool,
    pub spell_check: bool,
    pub translate_to: String,
    pub shortcuts: BTreeMap<String, Option<String>>,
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
            auto_peek: true,
            system_context_menu: false,
            spell_check: true,
            translate_to: String::new(),
            shortcuts: BTreeMap::new(),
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
pub enum Motion {
    #[default]
    System,
    Full,
    Reduced,
    Off,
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
    pub page_frame: bool,
    pub motion: Motion,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: ThemeMode::System,
            sidebar_side: SidebarSide::Left,
            sidebar_width: 260,
            sidebar_hidden: false,
            show_url_bar: true,
            page_frame: true,
            motion: Motion::System,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WebRtc {
    #[default]
    Default,
    ProxiedOnly,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Autoplay {
    Allow,
    #[default]
    BlockAudible,
    Block,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    pub https_upgrade: bool,
    pub block_trackers: bool,
    pub global_privacy_control: bool,
    pub clean_links: bool,
    pub fingerprint_protection: bool,
    pub record_history: bool,
    pub clear_history_on_exit: bool,
    pub filter_lists: Vec<FilterList>,
    pub cosmetic_filtering: bool,
    pub filter_update_hours: u32,
    pub shields_off: Vec<String>,
    pub block_third_party_cookies: bool,
    pub safe_browsing: bool,
    pub trim_referrer: bool,
    pub separate_caches: bool,
    pub block_cookie_notices: bool,
    pub webrtc: WebRtc,
    pub autoplay: Autoplay,
    pub forget_on_close: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FilterList {
    pub name: String,
    pub url: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

pub fn default_filter_lists() -> Vec<FilterList> {
    [("easylist", "https://easylist.to/easylist/easylist.txt"), ("easyprivacy", "https://easylist.to/easylist/easyprivacy.txt")]
        .into_iter()
        .map(|(name, url)| FilterList { name: name.into(), url: url.into(), enabled: true })
        .collect()
}

pub const COOKIE_NOTICES: &str = "cookie-notices";
const COOKIE_NOTICES_URL: &str = "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt";

impl Privacy {
    pub fn active_lists(&self) -> Vec<FilterList> {
        let mut lists = if self.block_trackers { self.filter_lists.clone() } else { Vec::new() };
        lists.retain(|list| list.enabled && list.name != COOKIE_NOTICES);
        if self.block_cookie_notices {
            lists.push(FilterList { name: COOKIE_NOTICES.into(), url: COOKIE_NOTICES_URL.into(), enabled: true });
        }
        lists
    }
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            https_upgrade: true,
            block_trackers: true,
            global_privacy_control: true,
            clean_links: true,
            fingerprint_protection: true,
            record_history: true,
            clear_history_on_exit: false,
            filter_lists: default_filter_lists(),
            cosmetic_filtering: true,
            filter_update_hours: 24,
            shields_off: Vec::new(),
            block_third_party_cookies: true,
            safe_browsing: true,
            trim_referrer: true,
            separate_caches: false,
            block_cookie_notices: false,
            webrtc: WebRtc::Default,
            autoplay: Autoplay::BlockAudible,
            forget_on_close: Vec::new(),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

impl SearchEngine {
    pub fn defaults() -> Vec<Self> {
        let engine = |keyword: &str, name: &str, url: &str| Self {
            keyword: keyword.into(),
            name: name.into(),
            url: url.into(),
            suggest_url: None,
            space: None,
        };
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

impl crate::settings::Settings {
    pub fn engine(&self, keyword: &str) -> Option<&SearchEngine> {
        self.search_engines.iter().find(|e| e.keyword == keyword)
    }

    pub fn default_engine(&self) -> &SearchEngine {
        self.engine(&self.general.default_search).or_else(|| self.search_engines.first()).expect("at least one search engine")
    }

    pub fn engines_for_space<'a>(&'a self, space: &'a str) -> impl Iterator<Item = &'a SearchEngine> + 'a {
        self.search_engines.iter().filter(move |engine| engine.space.as_deref().is_none_or(|only| only == space))
    }

    pub fn shortcut_for<'a>(&'a self, command: &str, default: Option<&'a str>) -> Option<&'a str> {
        match self.general.shortcuts.get(command) {
            Some(binding) => binding.as_deref(),
            None => default,
        }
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
    use crate::settings::Settings;

    use super::*;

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

    #[test]
    fn engines_can_be_limited_to_one_space() {
        let mut s = Settings::default();
        let count = s.search_engines.len();
        s.search_engines.push(SearchEngine {
            keyword: "docs".into(),
            name: "Docs".into(),
            url: "https://docs.test/?q=%s".into(),
            suggest_url: None,
            space: Some("s_work".into()),
        });
        assert_eq!(s.engines_for_space("s_home").count(), count);
        assert_eq!(s.engines_for_space("s_work").count(), count + 1);
    }

    #[test]
    fn shortcut_overrides_replace_or_remove_defaults() {
        let mut s = Settings::default();
        assert_eq!(s.shortcut_for("mute", Some("Mod+Shift+M")), Some("Mod+Shift+M"));
        s.general.shortcuts.insert("mute".into(), None);
        assert_eq!(s.shortcut_for("mute", Some("Mod+Shift+M")), None);
        s.general.shortcuts.insert("tab.reset".into(), Some("Mod+Shift+H".into()));
        assert_eq!(s.shortcut_for("tab.reset", None), Some("Mod+Shift+H"));
    }

    #[test]
    fn page_protections_are_on_unless_turned_off() {
        let s: Settings = serde_json::from_str(r#"{"privacy":{"trim_referrer":false},"general":{}}"#).unwrap();
        assert!(!s.privacy.trim_referrer);
        assert!(s.privacy.block_third_party_cookies && s.privacy.safe_browsing && s.general.spell_check);
    }

    #[test]
    fn the_cookie_notice_list_is_separate_from_tracker_blocking() {
        let names = |privacy: &Privacy| privacy.active_lists().into_iter().map(|list| list.name).collect::<Vec<_>>();
        let mut privacy = Privacy::default();
        assert_eq!(names(&privacy), ["easylist", "easyprivacy"]);
        privacy.block_cookie_notices = true;
        assert_eq!(names(&privacy), ["easylist", "easyprivacy", COOKIE_NOTICES]);
        privacy.filter_lists[0].enabled = false;
        privacy.filter_lists[1].name = COOKIE_NOTICES.into();
        assert_eq!(names(&privacy), [COOKIE_NOTICES]);
        assert_eq!(privacy.active_lists()[0].url, COOKIE_NOTICES_URL);
        privacy.block_trackers = false;
        assert_eq!(names(&privacy), [COOKIE_NOTICES]);
        privacy.block_cookie_notices = false;
        assert!(names(&privacy).is_empty());
    }

    #[test]
    fn webrtc_and_autoplay_have_named_values() {
        let s: Settings = serde_json::from_str(r#"{"privacy":{"webrtc":"proxied_only","autoplay":"block"}}"#).unwrap();
        assert_eq!((s.privacy.webrtc, s.privacy.autoplay), (WebRtc::ProxiedOnly, Autoplay::Block));
        let defaults = Privacy::default();
        assert_eq!((defaults.webrtc, defaults.autoplay), (WebRtc::Default, Autoplay::BlockAudible));
        assert!(serde_json::from_str::<Settings>(r#"{"privacy":{"autoplay":"sometimes"}}"#).is_err());
    }

    #[test]
    fn default_engine_falls_back_to_the_first() {
        let mut s = Settings::default();
        s.general.default_search = "missing".into();
        assert_eq!(s.default_engine().keyword, s.search_engines[0].keyword);
    }
}
