use crate::bundle::{EntryKind, PlannedEntry, validate_name};
use crate::error::{Error, Result};
use orbweave_core::{Settings, State};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SETTINGS_ENTRY: &str = "settings.json";
pub const STATE_ENTRY: &str = "state.json";
pub const HISTORY_ENTRY: &str = "history.json";
pub const COOKIES_DIR: &str = "cookies";
pub const WEBSITE_DATA_DIR: &str = "website-data";

const CACHE_DIRS: [&str; 22] = [
    "NetworkCache",
    "MediaCache",
    "CacheStorage",
    "JavaScriptCoreDebug",
    "AlternativeServices",
    "ResourceMonitorThrottler",
    "ResourceLoadStatistics",
    "SearchHistory",
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
    "ScriptCache",
    "Crashpad",
    "Safe Browsing",
    "component_crx_cache",
    "WebKitCache",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CookieRecord {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    #[serde(default)]
    pub expires: Option<f64>,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    #[serde(default)]
    pub same_site: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpaceCookies {
    pub space_id: String,
    pub cookies: Vec<CookieRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebsiteData {
    pub space_id: String,
    pub dir: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct BackupInput {
    pub settings: Option<Settings>,
    pub state: Option<State>,
    pub history: Option<serde_json::Value>,
    pub cookies: Vec<SpaceCookies>,
    pub website_data: Vec<WebsiteData>,
}

impl BackupInput {
    pub fn holds_sessions(&self) -> bool {
        !self.cookies.is_empty() || !self.website_data.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub entries: Vec<PlannedEntry>,
    pub skipped: Vec<Skipped>,
}

pub fn is_cache_component(name: &str) -> bool {
    CACHE_DIRS.iter().any(|c| c.eq_ignore_ascii_case(name)) || name.starts_with("MediaKeys") || name.starts_with("BrowserMetrics")
}

pub fn is_excluded_file(name: &str) -> bool {
    name.ends_with("-shm") || name.ends_with(".lock") || name == "LOCK" || name == "SingletonLock" || name == ".DS_Store"
}

pub fn cookies_entry(space_id: &str) -> String {
    format!("{COOKIES_DIR}/{space_id}.json")
}

pub fn website_data_prefix(space_id: &str) -> String {
    format!("{WEBSITE_DATA_DIR}/{space_id}/")
}

fn check_space_id(space_id: &str) -> Result<()> {
    if space_id.is_empty() || space_id.contains('/') || validate_name(space_id).is_err() {
        return Err(Error::Format(format!("space id {space_id:?} cannot be used in a bundle")));
    }
    Ok(())
}

fn walk(root: &Path, dir: &Path, prefix: &str, plan: &mut Plan) -> Result<()> {
    let mut children: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    children.sort_by_key(|e| e.file_name());
    for child in children {
        let path = child.path();
        let name = child.file_name().to_string_lossy().into_owned();
        let kind = child.file_type()?;
        if kind.is_symlink() {
            plan.skipped.push(Skipped { path, reason: "symbolic link".into() });
            continue;
        }
        if kind.is_dir() {
            if is_cache_component(&name) {
                plan.skipped.push(Skipped { path, reason: "cache".into() });
            } else {
                walk(root, &path, prefix, plan)?;
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        if is_excluded_file(&name) {
            plan.skipped.push(Skipped { path, reason: "transient file".into() });
            continue;
        }
        let rel: Vec<String> = path
            .strip_prefix(root)
            .map_err(|_| Error::Format("walked outside the website data folder".into()))?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let entry_name = format!("{prefix}{}", rel.join("/"));
        match validate_name(&entry_name) {
            Ok(()) => plan.entries.push(PlannedEntry::file(entry_name, EntryKind::WebsiteData, path)),
            Err(reason) => plan.skipped.push(Skipped { path, reason }),
        }
    }
    Ok(())
}

pub fn plan(input: &BackupInput) -> Result<Plan> {
    let mut plan = Plan::default();
    if let Some(settings) = &input.settings {
        plan.entries.push(PlannedEntry::bytes(SETTINGS_ENTRY, EntryKind::Settings, serde_json::to_vec_pretty(settings)?));
    }
    if let Some(state) = &input.state {
        plan.entries.push(PlannedEntry::bytes(STATE_ENTRY, EntryKind::State, serde_json::to_vec_pretty(state)?));
    }
    if let Some(history) = &input.history {
        plan.entries.push(PlannedEntry::bytes(HISTORY_ENTRY, EntryKind::History, serde_json::to_vec(history)?));
    }
    for space in &input.cookies {
        check_space_id(&space.space_id)?;
        plan.entries.push(PlannedEntry::bytes(cookies_entry(&space.space_id), EntryKind::Cookies, serde_json::to_vec(&space.cookies)?));
    }
    for data in &input.website_data {
        check_space_id(&data.space_id)?;
        if !data.dir.is_dir() {
            return Err(Error::Format(format!("website data folder {} does not exist", data.dir.display())));
        }
        walk(&data.dir, &data.dir, &website_data_prefix(&data.space_id), &mut plan)?;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn cache_components_are_recognised() {
        for name in ["NetworkCache", "CacheStorage", "Code Cache", "GPUCache", "MediaKeysHashSalts", "WebKitCache", "cache"] {
            assert!(is_cache_component(name), "{name}");
        }
        for name in ["LocalStorage", "IndexedDB", "Origins", "Cookies", "HSTS", "Local Storage"] {
            assert!(!is_cache_component(name), "{name}");
        }
        assert!(is_excluded_file("db.sqlite3-shm"));
        assert!(!is_excluded_file("db.sqlite3-wal"));
    }

    #[test]
    fn website_data_walk_skips_caches_and_orders_entries() {
        let root = std::env::temp_dir().join(format!("ow-walk-{}", orbweave_sys::random_u64()));
        touch(&root.join("Cookies/Cookies.binarycookies"), b"c");
        touch(&root.join("IndexedDB/v1/db.sqlite3"), b"db");
        touch(&root.join("IndexedDB/v1/db.sqlite3-wal"), b"wal");
        touch(&root.join("IndexedDB/v1/db.sqlite3-shm"), b"shm");
        touch(&root.join("NetworkCache/Version 17/blob"), b"big");
        touch(&root.join("Origins/salt"), b"s");
        touch(&root.join("Origins/abc/def/CacheStorage/x"), b"x");
        touch(&root.join("Origins/abc/def/LocalStorage/localstorage.sqlite3"), b"ls");
        let input = BackupInput { website_data: vec![WebsiteData { space_id: "s_1".into(), dir: root.clone() }], ..Default::default() };
        let plan = plan(&input).unwrap();
        let names: Vec<&str> = plan.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "website-data/s_1/Cookies/Cookies.binarycookies",
                "website-data/s_1/IndexedDB/v1/db.sqlite3",
                "website-data/s_1/IndexedDB/v1/db.sqlite3-wal",
                "website-data/s_1/Origins/abc/def/LocalStorage/localstorage.sqlite3",
                "website-data/s_1/Origins/salt",
            ]
        );
        assert_eq!(plan.skipped.len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plan_names_core_entries() {
        let input = BackupInput {
            settings: Some(Settings::default()),
            state: Some(State::default()),
            history: Some(serde_json::json!([])),
            cookies: vec![SpaceCookies { space_id: "s_a".into(), cookies: vec![] }],
            website_data: vec![],
        };
        assert!(input.holds_sessions());
        let names: Vec<String> = plan(&input).unwrap().entries.into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["settings.json", "state.json", "history.json", "cookies/s_a.json"]);
    }

    #[test]
    fn unsafe_space_ids_are_rejected() {
        let input = BackupInput { cookies: vec![SpaceCookies { space_id: "../x".into(), cookies: vec![] }], ..Default::default() };
        assert!(plan(&input).is_err());
    }
}
