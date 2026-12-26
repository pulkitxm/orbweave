pub const CORE: &[&str] = &[
    "session_info",
    "tabs_list",
    "tab_open",
    "tab_close",
    "navigate",
    "read",
    "snapshot",
    "find",
    "act",
    "form_fill",
    "auth_login",
    "screenshot",
    "wait_for",
    "run",
    "parallel",
    "ask_human",
    "handoff",
    "events_wait",
    "evaluate",
    "tools_enable",
];

pub const PACKS: &[(&str, &[&str])] = &[
    (
        "forms",
        &[
            "form_describe",
            "form_submit",
            "form_errors",
            "profiles_list",
            "profile_set",
            "profile_remove",
            "fill",
            "select",
            "set_checked",
            "upload",
        ],
    ),
    ("network", &["network_log", "network_get", "network_capture", "fetch", "api_discover", "route", "har_export", "throttle", "block"]),
    ("recording", &["record_start", "record_stop", "caption", "demo_mode", "marker"]),
    ("macros", &["macro_record_start", "macro_record_stop", "macro_run", "macro_save"]),
    ("watchers", &["watch_create", "events_read"]),
    (
        "storage",
        &[
            "cookies_get",
            "cookies_set",
            "cookies_delete",
            "storage_get",
            "storage_set",
            "storage_state_export",
            "storage_state_import",
            "session_fork",
            "indexeddb_dump",
            "site_data_clear",
        ],
    ),
    (
        "dev",
        &["console_read", "errors_read", "devtools_open", "init_script", "perf_metrics", "a11y_audit", "html", "ax_native", "frames_list"],
    ),
    ("multiagent", &["tab_claim", "tab_release", "tab_transfer", "agents_list"]),
    (
        "vault",
        &[
            "vault_list",
            "vault_fill",
            "vault_request",
            "vault_save",
            "cards_list",
            "card_fill",
            "auth_status",
            "http_auth",
            "passkey_agent",
        ],
    ),
];

pub const PACK_NAMES: &[&str] = &["forms", "network", "recording", "macros", "watchers", "storage", "dev", "multiagent", "vault"];

pub fn pack_names() -> impl Iterator<Item = &'static str> {
    PACKS.iter().map(|(name, _)| *name)
}

pub fn enabled(profile: &str, packs: &[String], tool: &str) -> bool {
    if profile == "full" || CORE.contains(&tool) {
        return true;
    }
    packs.iter().any(|pack| PACKS.iter().any(|(name, tools)| name == pack && tools.contains(&tool)))
}

pub fn unlisted(tool: &str) -> String {
    let pack = PACKS.iter().find(|(_, tools)| tools.contains(&tool)).map(|(name, _)| *name);
    let list = pack.map_or_else(String::new, |pack| format!(", or add it to your tools with tools_enable {{\"packs\":[\"{pack}\"]}}"));
    format!("{tool} is not in your tool list; call it as a step of run: {{\"steps\":[{{\"tool\":\"{tool}\"}}]}}{list}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_profile_has_twenty_tools() {
        assert_eq!(CORE.len(), 20);
    }

    #[test]
    fn unlisted_tools_say_how_to_reach_them() {
        assert_eq!(
            unlisted("record_start"),
            r#"record_start is not in your tool list; call it as a step of run: {"steps":[{"tool":"record_start"}]}, or add it to your tools with tools_enable {"packs":["recording"]}"#
        );
        assert!(!unlisted("extract").contains("tools_enable"));
    }

    #[test]
    fn packs_extend_the_core_profile() {
        assert!(enabled("core", &[], "tab_open"));
        assert!(!enabled("core", &[], "network_log"));
        assert!(enabled("core", &["network".into()], "network_log"));
        assert!(enabled("full", &[], "network_log"));
        assert_eq!(pack_names().collect::<Vec<_>>(), PACK_NAMES.to_vec());
    }
}
