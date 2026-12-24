use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Provider {
    ICloud,
    OneDrive,
    Dropbox,
    GoogleDrive,
    Box,
}

impl Provider {
    pub const ALL: [Provider; 5] = [Provider::ICloud, Provider::OneDrive, Provider::Dropbox, Provider::GoogleDrive, Provider::Box];

    pub fn name(self) -> &'static str {
        match self {
            Provider::ICloud => "icloud",
            Provider::OneDrive => "onedrive",
            Provider::Dropbox => "dropbox",
            Provider::GoogleDrive => "google-drive",
            Provider::Box => "box",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::ICloud => "iCloud Drive",
            Provider::OneDrive => "OneDrive",
            Provider::Dropbox => "Dropbox",
            Provider::GoogleDrive => "Google Drive",
            Provider::Box => "Box",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "icloud" | "icloud-drive" => Some(Provider::ICloud),
            "onedrive" | "one-drive" => Some(Provider::OneDrive),
            "dropbox" => Some(Provider::Dropbox),
            "google-drive" | "googledrive" | "gdrive" => Some(Provider::GoogleDrive),
            "box" => Some(Provider::Box),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudFolder {
    pub provider: Provider,
    pub path: PathBuf,
    pub account: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Env {
    pub os: Os,
    pub home: PathBuf,
    pub vars: BTreeMap<String, String>,
    pub drive_roots: Vec<PathBuf>,
}

impl Env {
    pub fn current() -> Self {
        let os = Os::current();
        let vars = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        let drive_roots =
            if os == Os::Windows { (b'C'..=b'Z').map(|l| PathBuf::from(format!("{}:\\", l as char))).collect() } else { Vec::new() };
        Env { os, home: orbweave_sys::paths::home_dir(), vars, drive_roots }
    }

    pub fn fake(os: Os, home: PathBuf) -> Self {
        Env { os, home, vars: BTreeMap::new(), drive_roots: Vec::new() }
    }

    pub fn with_var(mut self, key: &str, value: impl Into<String>) -> Self {
        self.vars.insert(key.to_owned(), value.into());
        self
    }

    pub fn var_path(&self, key: &str) -> Option<PathBuf> {
        self.vars.get(key).filter(|v| !v.is_empty()).map(PathBuf::from)
    }

    fn cloud_storage(&self) -> PathBuf {
        self.home.join("Library").join("CloudStorage")
    }
}

fn subdirs_with_prefix(dir: &Path, prefix: &str) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(PathBuf, String)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix(prefix).map(|rest| (e.path(), rest.trim_start_matches('-').to_owned()))
        })
        .collect();
    found.sort();
    found
}

fn push_dir(out: &mut Vec<CloudFolder>, provider: Provider, path: PathBuf, account: Option<String>) {
    if path.is_dir() && !out.iter().any(|f| f.path == path) {
        out.push(CloudFolder { provider, path, account: account.filter(|a| !a.is_empty()) });
    }
}

fn icloud(env: &Env, out: &mut Vec<CloudFolder>) {
    match env.os {
        Os::MacOs => push_dir(out, Provider::ICloud, env.home.join("Library").join("Mobile Documents").join("com~apple~CloudDocs"), None),
        Os::Windows => {
            push_dir(out, Provider::ICloud, env.home.join("iCloud Drive"), None);
            push_dir(out, Provider::ICloud, env.home.join("iCloudDrive"), None);
        }
        Os::Linux => {}
    }
}

fn onedrive(env: &Env, out: &mut Vec<CloudFolder>) {
    match env.os {
        Os::MacOs => {
            for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "OneDrive") {
                push_dir(out, Provider::OneDrive, path, Some(account));
            }
        }
        Os::Windows => {
            for key in ["OneDriveConsumer", "OneDriveCommercial", "OneDrive"] {
                if let Some(path) = env.var_path(key) {
                    push_dir(out, Provider::OneDrive, path, None);
                }
            }
        }
        Os::Linux => {}
    }
    push_dir(out, Provider::OneDrive, env.home.join("OneDrive"), None);
}

pub fn dropbox_paths_from_info(json: &str) -> Vec<(PathBuf, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    ["personal", "business"]
        .iter()
        .filter_map(|kind| value.get(kind)?.get("path")?.as_str().map(|p| (PathBuf::from(p), (*kind).to_owned())))
        .collect()
}

fn dropbox(env: &Env, out: &mut Vec<CloudFolder>) {
    let infos: Vec<PathBuf> = match env.os {
        Os::Windows => {
            ["APPDATA", "LOCALAPPDATA"].iter().filter_map(|k| env.var_path(k)).map(|p| p.join("Dropbox").join("info.json")).collect()
        }
        _ => vec![env.home.join(".dropbox").join("info.json")],
    };
    for info in infos {
        if let Ok(text) = std::fs::read_to_string(&info) {
            for (path, account) in dropbox_paths_from_info(&text) {
                push_dir(out, Provider::Dropbox, path, Some(account));
            }
        }
    }
    if env.os == Os::MacOs {
        for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "Dropbox") {
            push_dir(out, Provider::Dropbox, path, Some(account));
        }
    }
    push_dir(out, Provider::Dropbox, env.home.join("Dropbox"), None);
}

fn google_drive(env: &Env, out: &mut Vec<CloudFolder>) {
    match env.os {
        Os::MacOs => {
            for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "GoogleDrive") {
                push_dir(out, Provider::GoogleDrive, path.join("My Drive"), Some(account));
            }
        }
        Os::Windows => {
            for root in &env.drive_roots {
                push_dir(out, Provider::GoogleDrive, root.join("My Drive"), None);
            }
        }
        Os::Linux => {}
    }
    push_dir(out, Provider::GoogleDrive, env.home.join("Google Drive"), None);
}

fn box_drive(env: &Env, out: &mut Vec<CloudFolder>) {
    match env.os {
        Os::MacOs => {
            for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "Box") {
                push_dir(out, Provider::Box, path, Some(account));
            }
        }
        Os::Windows => push_dir(out, Provider::Box, env.home.join("Box"), None),
        Os::Linux => {}
    }
}

pub fn detect(provider: Provider, env: &Env) -> Vec<CloudFolder> {
    let mut out = Vec::new();
    match provider {
        Provider::ICloud => icloud(env, &mut out),
        Provider::OneDrive => onedrive(env, &mut out),
        Provider::Dropbox => dropbox(env, &mut out),
        Provider::GoogleDrive => google_drive(env, &mut out),
        Provider::Box => box_drive(env, &mut out),
    }
    out
}

pub fn detect_all(env: &Env) -> Vec<CloudFolder> {
    Provider::ALL.iter().flat_map(|p| detect(*p, env)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-detect-{tag}-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mkdir(path: PathBuf) -> PathBuf {
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn macos_layout_is_found() {
        let h = home("mac");
        let icloud = mkdir(h.join("Library/Mobile Documents/com~apple~CloudDocs"));
        let onedrive = mkdir(h.join("Library/CloudStorage/OneDrive-Personal"));
        let gdrive = mkdir(h.join("Library/CloudStorage/GoogleDrive-me@example.com/My Drive"));
        let boxed = mkdir(h.join("Library/CloudStorage/Box-Box"));
        let dropbox = mkdir(h.join("Dropbox (Personal)"));
        std::fs::create_dir_all(h.join(".dropbox")).unwrap();
        let info = serde_json::json!({ "personal": { "path": dropbox, "host": 1 } });
        std::fs::write(h.join(".dropbox/info.json"), info.to_string()).unwrap();
        let env = Env::fake(Os::MacOs, h.clone());
        assert_eq!(detect(Provider::ICloud, &env)[0].path, icloud);
        let od = &detect(Provider::OneDrive, &env)[0];
        assert_eq!((od.path.clone(), od.account.as_deref()), (onedrive, Some("Personal")));
        let gd = &detect(Provider::GoogleDrive, &env)[0];
        assert_eq!((gd.path.clone(), gd.account.as_deref()), (gdrive, Some("me@example.com")));
        assert_eq!(detect(Provider::Box, &env)[0].path, boxed);
        let db = &detect(Provider::Dropbox, &env)[0];
        assert_eq!((db.path.clone(), db.account.as_deref()), (dropbox, Some("personal")));
        assert_eq!(detect_all(&env).len(), 5);
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn windows_layout_uses_env_and_drive_roots() {
        let h = home("win");
        let consumer = mkdir(h.join("OneDrive - Personal"));
        let icloud = mkdir(h.join("iCloudDrive"));
        let appdata = mkdir(h.join("AppData/Roaming"));
        let team = mkdir(h.join("Dropbox (Team)"));
        std::fs::create_dir_all(appdata.join("Dropbox")).unwrap();
        let info = serde_json::json!({ "business": { "path": team } });
        std::fs::write(appdata.join("Dropbox/info.json"), info.to_string()).unwrap();
        let g = mkdir(h.join("G"));
        mkdir(g.join("My Drive"));
        let mut env = Env::fake(Os::Windows, h.clone())
            .with_var("OneDriveConsumer", consumer.to_string_lossy())
            .with_var("APPDATA", appdata.to_string_lossy());
        env.drive_roots = vec![h.join("F"), g.clone()];
        assert_eq!(detect(Provider::OneDrive, &env)[0].path, consumer);
        assert_eq!(detect(Provider::ICloud, &env)[0].path, icloud);
        assert_eq!(detect(Provider::Dropbox, &env)[0].account.as_deref(), Some("business"));
        assert_eq!(detect(Provider::GoogleDrive, &env)[0].path, g.join("My Drive"));
        assert!(detect(Provider::Box, &env).is_empty());
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn linux_has_no_icloud_and_missing_folders_are_skipped() {
        let h = home("linux");
        let env = Env::fake(Os::Linux, h.clone());
        assert!(detect_all(&env).is_empty());
        let od = mkdir(h.join("OneDrive"));
        assert_eq!(detect(Provider::OneDrive, &env)[0].path, od);
        mkdir(h.join("Library/Mobile Documents/com~apple~CloudDocs"));
        assert!(detect(Provider::ICloud, &env).is_empty());
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn dropbox_info_parsing_tolerates_garbage() {
        assert!(dropbox_paths_from_info("not json").is_empty());
        let both = dropbox_paths_from_info(r#"{"personal":{"path":"/p"},"business":{"path":"/b"},"other":{}}"#);
        assert_eq!(both, vec![(PathBuf::from("/p"), "personal".into()), (PathBuf::from("/b"), "business".into())]);
    }
}
