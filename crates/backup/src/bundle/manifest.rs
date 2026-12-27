use serde::{Deserialize, Serialize};

pub const MANIFEST_FORMAT: u32 = 1;
pub const MAX_NAME_LEN: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Settings,
    State,
    History,
    Cookies,
    WebsiteData,
    Sync,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryInfo {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    pub created_ms: i64,
    pub os: String,
    pub compression: Option<String>,
    pub sealing: Option<String>,
    pub entries: Vec<EntryInfo>,
}

impl Manifest {
    pub fn entry(&self, name: &str) -> Option<&EntryInfo> {
        self.entries.iter().find(|e| e.name == name)
    }

    pub fn total_size(&self) -> u64 {
        self.entries.iter().fold(0, |total, entry| total.saturating_add(entry.size))
    }

    pub fn holds_sessions(&self) -> bool {
        self.entries.iter().any(|e| matches!(e.kind, EntryKind::Cookies | EntryKind::WebsiteData))
    }
}

pub fn current_os() -> &'static str {
    std::env::consts::OS
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return Err(format!("entry name has invalid length {}", name.len()));
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err(format!("entry name {name:?} must be relative"));
    }
    if name.chars().any(|c| c == '\\' || c == ':' || c == '\0' || c.is_control()) {
        return Err(format!("entry name {name:?} has a forbidden character"));
    }
    for part in name.split('/') {
        if part.trim_matches(['.', ' ']).is_empty() {
            return Err(format!("entry name {name:?} has an unsafe path component"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_must_be_safe_relative_paths() {
        for ok in ["settings.json", "cookies/s_abc.json", "website-data/s_1/IndexedDB/db.sqlite3"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "/etc/passwd", "a/../b", "..", "a//b", "a/./b", "c:\\x", "a\\b", "dir/", "x\0y", "a\nb"] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
    }
}
