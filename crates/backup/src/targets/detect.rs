use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const BOX_LOCATION: &str = "CustomBoxLocation";
const GOOGLE_MOUNT: &str = "DefaultMountPoint";
const REGISTRY: [(&str, &str); 4] = [
    (r"HKLM\SOFTWARE\Box\Box", BOX_LOCATION),
    (r"HKLM\SOFTWARE\Policies\Google\DriveFS", GOOGLE_MOUNT),
    (r"HKCU\SOFTWARE\Google\DriveFS", GOOGLE_MOUNT),
    (r"HKLM\SOFTWARE\Google\DriveFS", GOOGLE_MOUNT),
];
const MY_DRIVE: [&str; 2] = ["My Drive", "マイドライブ"];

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
    pub registry: Vec<(String, PathBuf)>,
}

#[cfg(windows)]
fn read_registry() -> Vec<(String, PathBuf)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    REGISTRY
        .iter()
        .filter_map(|(key, name)| {
            let output =
                std::process::Command::new("reg").args(["query", key, "/v", name]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
            registry_value(&String::from_utf8_lossy(&output.stdout), name).map(|value| ((*name).to_owned(), value))
        })
        .collect()
}

#[cfg(not(windows))]
fn read_registry() -> Vec<(String, PathBuf)> {
    Vec::new()
}

pub fn registry_value(text: &str, name: &str) -> Option<PathBuf> {
    let line = text.lines().find_map(|line| line.trim().strip_prefix(name)?.trim_start().strip_prefix("REG_SZ"))?;
    Some(line.trim()).filter(|value| !value.is_empty()).map(PathBuf::from)
}

impl Env {
    pub fn current() -> Self {
        let os = Os::current();
        let vars = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        let drive_roots = match os {
            Os::Windows => (b'C'..=b'Z').map(|l| PathBuf::from(format!("{}:\\", l as char))).collect(),
            Os::MacOs => vec![PathBuf::from("/Volumes/GoogleDrive")],
            Os::Linux => Vec::new(),
        };
        Env { os, home: orbweave_sys::paths::home_dir(), vars, drive_roots, registry: read_registry() }
    }

    pub fn fake(os: Os, home: PathBuf) -> Self {
        Env { os, home, vars: BTreeMap::new(), drive_roots: Vec::new(), registry: Vec::new() }
    }

    pub fn with_var(mut self, key: &str, value: impl Into<String>) -> Self {
        self.vars.insert(key.to_owned(), value.into());
        self
    }

    pub fn var_path(&self, key: &str) -> Option<PathBuf> {
        self.vars.get(key).filter(|v| !v.is_empty()).map(PathBuf::from)
    }

    fn registered(&self, name: &str) -> impl Iterator<Item = &PathBuf> {
        self.registry.iter().filter(move |(known, _)| known == name).map(|(_, value)| value)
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
            let rest = name.strip_prefix(prefix).filter(|rest| rest.is_empty() || rest.starts_with(['-', ' ']))?;
            Some((e.path(), rest.trim_matches(|c: char| c.is_whitespace() || "-–()".contains(c)).to_owned()))
        })
        .collect();
    found.sort();
    found
}

fn push_dir(out: &mut Vec<CloudFolder>, provider: Provider, path: PathBuf, account: Option<String>) {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if path.is_dir() && !out.iter().any(|f| real(&f.path) == real(&path)) {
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
            let mut found = subdirs_with_prefix(&env.cloud_storage(), "OneDrive");
            found.retain(|(_, account)| !account.starts_with("SharedLibraries"));
            found.sort_by_key(|(_, account)| !matches!(account.as_str(), "" | "Personal"));
            for (path, account) in found {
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
    for (path, account) in subdirs_with_prefix(&env.home, "Dropbox") {
        push_dir(out, Provider::Dropbox, path, Some(account));
    }
}

fn google_drive(env: &Env, out: &mut Vec<CloudFolder>) {
    if env.os == Os::Linux {
        return;
    }
    let mut push = |root: &Path, account: Option<String>| {
        for name in MY_DRIVE {
            push_dir(out, Provider::GoogleDrive, root.join(name), account.clone());
        }
    };
    if env.os == Os::MacOs {
        for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "GoogleDrive") {
            push(&path, Some(account));
        }
    }
    for root in env.registered(GOOGLE_MOUNT).chain(&env.drive_roots).chain([&env.home]) {
        push(root, None);
    }
    push_dir(out, Provider::GoogleDrive, env.home.join("Google Drive"), None);
}

fn box_drive(env: &Env, out: &mut Vec<CloudFolder>) {
    if env.os == Os::Linux {
        return;
    }
    if env.os == Os::MacOs {
        for (path, account) in subdirs_with_prefix(&env.cloud_storage(), "Box") {
            push_dir(out, Provider::Box, path, Some(account));
        }
    }
    for parent in env.registered(BOX_LOCATION).chain([&env.home]) {
        push_dir(out, Provider::Box, parent.join("Box"), None);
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

    fn found(provider: Provider, env: &Env) -> Vec<PathBuf> {
        detect(provider, env).into_iter().map(|folder| folder.path).collect()
    }

    #[test]
    fn macos_accounts_are_told_apart_and_other_products_are_left_out() {
        let h = home("mac-many");
        let cloud = h.join("Library/CloudStorage");
        let work = mkdir(cloud.join("OneDrive-Contoso"));
        let personal = mkdir(cloud.join("OneDrive-Personal"));
        mkdir(cloud.join("OneDrive-SharedLibraries-Contoso"));
        let boxed = mkdir(cloud.join("Box-Box"));
        mkdir(cloud.join("Boxcryptor"));
        let dropbox = mkdir(cloud.join("Dropbox"));
        let team = mkdir(cloud.join("Dropbox-Example Team"));
        let drives = ["a@example.com", "b@example.com"].map(|who| mkdir(cloud.join(format!("GoogleDrive-{who}/My Drive"))));
        mkdir(cloud.join("GoogleDrive-a@example.com/Shared drives"));
        let translated = mkdir(cloud.join("GoogleDrive-c@example.com/マイドライブ"));
        let volume = h.join("Volumes/GoogleDrive");
        let old = mkdir(volume.join("My Drive"));
        let mut env = Env::fake(Os::MacOs, h.clone());
        env.drive_roots = vec![volume];
        assert_eq!(found(Provider::OneDrive, &env), [personal, work]);
        assert_eq!(found(Provider::Box, &env), [boxed]);
        assert_eq!(found(Provider::Dropbox, &env), [dropbox, team]);
        assert_eq!(detect(Provider::Dropbox, &env)[1].account.as_deref(), Some("Example Team"));
        let [first, second] = drives;
        assert_eq!(found(Provider::GoogleDrive, &env), [first, second, translated, old]);
        std::fs::remove_dir_all(h).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_home_folder_is_not_a_second_drive() {
        let h = home("mac-link");
        for (name, provider) in [("OneDrive", Provider::OneDrive), ("Box", Provider::Box), ("Dropbox", Provider::Dropbox)] {
            let real = mkdir(h.join("Library/CloudStorage").join(format!("{name}-Personal")));
            std::os::unix::fs::symlink(&real, h.join(name)).unwrap();
            assert_eq!(found(provider, &Env::fake(Os::MacOs, h.clone())), [real]);
        }
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn windows_folders_moved_by_the_administrator_are_found() {
        let h = home("win-moved");
        let user = mkdir(h.join("Users/ada"));
        let standard = mkdir(user.join("Box"));
        let moved = mkdir(h.join("Data/Box"));
        let mount = mkdir(h.join("Mounts/Google/My Drive"));
        let mirror = mkdir(user.join("My Drive"));
        let work = mkdir(user.join("OneDrive - Contoso"));
        let personal = mkdir(user.join("OneDrive"));
        let mut env = Env::fake(Os::Windows, user.clone())
            .with_var("OneDrive", work.to_string_lossy())
            .with_var("OneDriveCommercial", work.to_string_lossy())
            .with_var("OneDriveConsumer", h.join("gone").to_string_lossy());
        env.registry = vec![
            (BOX_LOCATION.into(), h.join("Data")),
            (GOOGLE_MOUNT.into(), h.join("Mounts/Google")),
            (GOOGLE_MOUNT.into(), PathBuf::from("Q")),
        ];
        assert_eq!(found(Provider::Box, &env), [moved, standard]);
        assert_eq!(found(Provider::GoogleDrive, &env), [mount, mirror]);
        assert_eq!(found(Provider::OneDrive, &env), [work, personal]);
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn registry_answers_are_read() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Box\\Box\r\n    CustomBoxLocation    REG_SZ    D:\\My Files\r\n\r\n";
        assert_eq!(registry_value(text, BOX_LOCATION), Some(PathBuf::from("D:\\My Files")));
        assert_eq!(registry_value(text, GOOGLE_MOUNT), None);
        assert_eq!(registry_value("", BOX_LOCATION), None);
        assert!(REGISTRY.iter().all(|(key, _)| key.starts_with("HK")));
    }

    #[test]
    fn linux_finds_dropbox_and_leaves_out_drives_without_a_client() {
        let h = home("linux-dropbox");
        let env = Env::fake(Os::Linux, h.clone());
        for name in ["Box", "Google Drive", "My Drive", "Dropboxes"] {
            mkdir(h.join(name));
        }
        assert!(detect_all(&env).is_empty());
        let team = mkdir(h.join("Dropbox (Example Team)"));
        assert_eq!(detect(Provider::Dropbox, &env)[0].account.as_deref(), Some("Example Team"));
        let elsewhere = mkdir(h.join("data/Dropbox"));
        mkdir(h.join(".dropbox"));
        let info = serde_json::json!({ "personal": { "path": elsewhere, "host": 1, "is_team": false, "subscription_type": "Basic" } });
        std::fs::write(h.join(".dropbox/info.json"), info.to_string()).unwrap();
        assert_eq!(found(Provider::Dropbox, &env), [elsewhere, team]);
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn dropbox_info_parsing_tolerates_garbage() {
        assert!(dropbox_paths_from_info("not json").is_empty());
        let both = dropbox_paths_from_info(r#"{"personal":{"path":"/p"},"business":{"path":"/b"},"other":{}}"#);
        assert_eq!(both, vec![(PathBuf::from("/p"), "personal".into()), (PathBuf::from("/b"), "business".into())]);
    }
}
