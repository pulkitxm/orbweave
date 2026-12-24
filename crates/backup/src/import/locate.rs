use super::Browser;
use crate::targets::detect::{Env, Os};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub browser: Browser,
    pub profile: String,
    pub path: PathBuf,
}

fn chromium_root(browser: Browser, env: &Env) -> Option<PathBuf> {
    let vendor: &[&str] = match (browser, env.os) {
        (Browser::Chrome, Os::Linux) => &["google-chrome"],
        (Browser::Edge, Os::Linux) => &["microsoft-edge"],
        (Browser::Brave, Os::Linux) => &["BraveSoftware", "Brave-Browser"],
        (Browser::Chrome, _) => &["Google", "Chrome"],
        (Browser::Edge, _) => &["Microsoft", "Edge"],
        (Browser::Brave, _) => &["BraveSoftware", "Brave-Browser"],
        _ => return None,
    };
    let mut root = match env.os {
        Os::MacOs => env.home.join("Library").join("Application Support"),
        Os::Windows => env.var_path("LOCALAPPDATA").unwrap_or_else(|| env.home.join("AppData").join("Local")),
        Os::Linux => env.var_path("XDG_CONFIG_HOME").unwrap_or_else(|| env.home.join(".config")),
    };
    root.extend(vendor);
    if env.os == Os::Windows {
        root.push("User Data");
    }
    Some(root)
}

fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn chromium_sources(browser: Browser, env: &Env) -> Vec<Source> {
    let Some(root) = chromium_root(browser, env) else { return Vec::new() };
    sorted_dirs(&root)
        .into_iter()
        .filter(|dir| {
            let name = file_name(dir);
            name == "Default" || name.starts_with("Profile ")
        })
        .map(|dir| (file_name(&dir), dir.join("Bookmarks")))
        .filter(|(_, path)| path.is_file())
        .map(|(profile, path)| Source { browser, profile, path })
        .collect()
}

fn firefox_roots(env: &Env) -> Vec<PathBuf> {
    match env.os {
        Os::MacOs => vec![env.home.join("Library/Application Support/Firefox/Profiles")],
        Os::Windows => {
            vec![
                env.var_path("APPDATA")
                    .unwrap_or_else(|| env.home.join("AppData").join("Roaming"))
                    .join("Mozilla")
                    .join("Firefox")
                    .join("Profiles"),
            ]
        }
        Os::Linux => vec![env.home.join(".mozilla/firefox"), env.home.join("snap/firefox/common/.mozilla/firefox")],
    }
}

pub fn latest_firefox_backup(profile: &Path) -> Option<PathBuf> {
    let dir = profile.join("bookmarkbackups");
    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = file_name(p);
            name.starts_with("bookmarks-") && (name.ends_with(".jsonlz4") || name.ends_with(".json"))
        })
        .collect();
    backups.sort_by_key(|p| file_name(p));
    backups.pop()
}

fn firefox_sources(env: &Env) -> Vec<Source> {
    firefox_roots(env)
        .iter()
        .flat_map(|root| sorted_dirs(root))
        .filter_map(|profile| {
            Some(Source { browser: Browser::Firefox, path: latest_firefox_backup(&profile)?, profile: file_name(&profile) })
        })
        .collect()
}

fn single(browser: Browser, path: PathBuf) -> Vec<Source> {
    if path.is_file() { vec![Source { browser, profile: "Default".into(), path }] } else { Vec::new() }
}

pub fn sources(browser: Browser, env: &Env) -> Vec<Source> {
    match browser {
        Browser::Chrome | Browser::Edge | Browser::Brave => chromium_sources(browser, env),
        Browser::Firefox => firefox_sources(env),
        Browser::Safari if env.os == Os::MacOs => single(browser, env.home.join("Library/Safari/Bookmarks.plist")),
        Browser::Arc if env.os == Os::MacOs => single(browser, env.home.join("Library/Application Support/Arc/StorableSidebar.json")),
        Browser::Safari | Browser::Arc => Vec::new(),
    }
}

pub fn all_sources(env: &Env) -> Vec<Source> {
    Browser::ALL.into_iter().flat_map(|b| sources(b, env)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"{}").unwrap();
    }

    #[test]
    fn finds_profiles_on_each_os() {
        let home = std::env::temp_dir().join(format!("ow-locate-{}", orbweave_sys::random_u64()));
        touch(&home.join("Library/Application Support/Google/Chrome/Default/Bookmarks"));
        touch(&home.join("Library/Application Support/Google/Chrome/Profile 2/Bookmarks"));
        touch(&home.join("Library/Application Support/Google/Chrome/System Profile/Bookmarks"));
        touch(&home.join("Library/Application Support/Arc/StorableSidebar.json"));
        let ff = home.join("Library/Application Support/Firefox/Profiles/abc.default-release/bookmarkbackups");
        touch(&ff.join("bookmarks-2026-12-01_10_x.jsonlz4"));
        touch(&ff.join("bookmarks-2026-12-20_12_y.jsonlz4"));
        touch(&ff.join("notes.txt"));
        let mac = Env::fake(Os::MacOs, home.clone());
        let chrome: Vec<String> = sources(Browser::Chrome, &mac).into_iter().map(|s| s.profile).collect();
        assert_eq!(chrome, vec!["Default", "Profile 2"]);
        let firefox = sources(Browser::Firefox, &mac);
        assert_eq!(firefox.len(), 1);
        assert!(firefox[0].path.ends_with("bookmarks-2026-12-20_12_y.jsonlz4"));
        assert_eq!(sources(Browser::Arc, &mac).len(), 1);
        assert!(sources(Browser::Safari, &mac).is_empty());
        assert_eq!(all_sources(&mac).len(), 4);

        touch(&home.join("Local/Microsoft/Edge/User Data/Default/Bookmarks"));
        let windows = Env::fake(Os::Windows, home.clone()).with_var("LOCALAPPDATA", home.join("Local").to_string_lossy());
        assert_eq!(sources(Browser::Edge, &windows).len(), 1);
        assert!(sources(Browser::Arc, &windows).is_empty());

        touch(&home.join(".config/BraveSoftware/Brave-Browser/Default/Bookmarks"));
        assert_eq!(sources(Browser::Brave, &Env::fake(Os::Linux, home.clone())).len(), 1);
        std::fs::remove_dir_all(home).unwrap();
    }
}
