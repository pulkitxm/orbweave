use std::path::{Path, PathBuf};
use std::process::Stdio;

use orbweave_sys::process::command;

use crate::default_apps::{KINDS, default_app, desktop_entry, is_generated, with_defaults, without_app, without_kde_browser};
use crate::default_browser::{APP_ID, Chosen, Handler, Status};

const LIST: &str = "mimeapps.list";
const SNAP_ENTRY: &str = "orbweave_orbweave.desktop";
const FALLBACK_ICON: &str = "web-browser";

struct Places {
    config_home: PathBuf,
    config_dirs: Vec<PathBuf>,
    data_home: PathBuf,
    data_dirs: Vec<PathBuf>,
    desktops: Vec<String>,
    snap: bool,
}

fn folders(variable: &str, fallback: &str) -> Vec<PathBuf> {
    let value = std::env::var(variable).ok().filter(|value| !value.is_empty()).unwrap_or_else(|| fallback.to_string());
    std::env::split_paths(&value).filter(|path| path.is_absolute()).collect()
}

impl Places {
    fn current() -> Self {
        let home = orbweave_sys::paths::home_dir();
        let own = |variable: &str, fallback: &str| folders(variable, "").into_iter().next().unwrap_or_else(|| home.join(fallback));
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Self {
            config_home: own("XDG_CONFIG_HOME", ".config"),
            config_dirs: folders("XDG_CONFIG_DIRS", "/etc/xdg"),
            data_home: own("XDG_DATA_HOME", ".local/share"),
            data_dirs: folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share"),
            desktops: desktops.split(':').filter(|name| !name.is_empty() && !name.contains('/')).map(str::to_ascii_lowercase).collect(),
            snap: std::env::var_os("SNAP_NAME").is_some(),
        }
    }

    fn entry_id(&self) -> String {
        if self.snap { SNAP_ENTRY.to_string() } else { format!("{APP_ID}.desktop") }
    }

    fn own_entry(&self) -> PathBuf {
        self.data_home.join("applications").join(self.entry_id())
    }

    fn data(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.data_home).chain(&self.data_dirs)
    }

    fn installed(&self, id: &str) -> bool {
        self.data().any(|dir| {
            let applications = dir.join("applications");
            applications.join(id).is_file()
                || id.match_indices('-').any(|(at, _)| applications.join(&id[..at]).join(&id[at + 1..]).is_file())
        })
    }

    fn icon(&self) -> &'static str {
        let file = format!("icons/hicolor/scalable/apps/{APP_ID}.svg");
        if self.data().any(|dir| dir.join(&file).is_file()) { APP_ID } else { FALLBACK_ICON }
    }

    fn own_lists(&self) -> Vec<PathBuf> {
        let mut lists: Vec<PathBuf> = self.desktops.iter().map(|name| self.config_home.join(format!("{name}-{LIST}"))).collect();
        lists.retain(|path| path.is_file());
        lists.push(self.config_home.join(LIST));
        lists
    }

    fn lists(&self) -> Vec<String> {
        let configs = std::iter::once(&self.config_home).chain(&self.config_dirs).cloned();
        let folders = configs.chain(self.data().map(|dir| dir.join("applications")));
        let names: Vec<String> = self.desktops.iter().map(|name| format!("{name}-{LIST}")).chain([LIST.to_string()]).collect();
        folders.flat_map(|dir| names.iter().map(move |name| dir.join(name)).collect::<Vec<_>>()).filter_map(|path| read(&path)).collect()
    }

    fn status(&self) -> Status {
        let ours = self.entry_id();
        let lists = self.lists();
        let handlers = KINDS
            .iter()
            .map(|(kind, mime)| {
                let app = default_app(&lists, mime, |id| self.installed(id)).map(str::to_string);
                Handler { kind, ours: app.as_deref() == Some(&ours), app }
            })
            .collect();
        Status { registered: self.installed(&ours), handlers }
    }

    fn write_entry(&self, exe: &Path) -> Result<bool, String> {
        let entry = desktop_entry(&exe.to_string_lossy(), self.icon());
        change(&self.own_entry(), |_| entry)
    }

    fn choose(&self, exe: &Path) -> Result<(), String> {
        let id = self.entry_id();
        if !self.installed(&id) || read(&self.own_entry()).is_some_and(|entry| is_generated(&entry)) {
            self.write_entry(exe)?;
        }
        let before: Vec<(PathBuf, String)> =
            self.own_lists().into_iter().map(|path| (path.clone(), read(&path).unwrap_or_default())).collect();
        let entry = read(&self.own_entry()).unwrap_or_default();
        xdg_settings(&["set", "default-web-browser", &id]);
        change(&self.own_entry(), |_| entry)?;
        for (path, text) in before {
            change(&path, |_| with_defaults(&text, &id))?;
        }
        Ok(())
    }

    fn remove(&self) -> Result<bool, String> {
        let id = self.entry_id();
        let mut changed = false;
        for path in self.own_lists() {
            changed |= change(&path, |text| without_app(text, &id))?;
        }
        changed |= change(&self.config_home.join("kdeglobals"), |text| without_kde_browser(text, &id))?;
        if read(&self.own_entry()).is_some_and(|entry| is_generated(&entry)) {
            changed |= change(&self.own_entry(), |_| String::new())?;
        }
        Ok(changed)
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn change(path: &Path, edit: impl FnOnce(&str) -> String) -> Result<bool, String> {
    let before = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let after = edit(&before);
    if after == before {
        return Ok(false);
    }
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let written = if after.is_empty() {
        std::fs::remove_file(path)
    } else {
        target.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| orbweave_sys::paths::write_atomic(&target, after.as_bytes()))
    };
    written.map(|()| true).map_err(|error| format!("cannot change {}: {error}", path.display()))
}

fn xdg_settings(args: &[&str]) -> Option<String> {
    let output = command("xdg-settings").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn executable() -> Result<PathBuf, String> {
    orbweave_sys::paths::current_exe().map_err(|error| format!("cannot find the orbweave program: {error}"))
}

fn snap_status() -> Status {
    let ours = xdg_settings(&["check", "default-web-browser", SNAP_ENTRY]).as_deref() == Some("yes");
    let handler = |kind| Handler { kind, app: ours.then(|| SNAP_ENTRY.to_string()), ours };
    Status { registered: true, handlers: vec![handler("http"), handler("https")] }
}

pub fn status() -> Result<Status, String> {
    let places = Places::current();
    Ok(if places.snap { snap_status() } else { places.status() })
}

pub fn choose() -> Result<Chosen, String> {
    let places = Places::current();
    if places.snap {
        return xdg_settings(&["set", "default-web-browser", SNAP_ENTRY])
            .map(|_| Chosen::Applied)
            .ok_or_else(|| "the system did not let the snap become the default browser; choose it in the system settings".to_string());
    }
    places.choose(&executable()?).map(|()| Chosen::Applied)
}

pub fn refresh() -> Result<bool, String> {
    let places = Places::current();
    if places.snap || !read(&places.own_entry()).is_some_and(|entry| is_generated(&entry)) {
        return Ok(false);
    }
    places.write_entry(&executable()?)
}

pub fn remove() -> Result<bool, String> {
    let places = Places::current();
    if places.snap { Ok(false) } else { places.remove() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str) -> (PathBuf, Places) {
        let root = std::env::temp_dir().join(format!("ow-default-{name}-{}", orbweave_sys::random_u64()));
        let places = Places {
            config_home: root.join("config"),
            config_dirs: vec![root.join("etc")],
            data_home: root.join("data"),
            data_dirs: vec![root.join("usr")],
            desktops: vec!["gnome".to_string()],
            snap: false,
        };
        (root, places)
    }

    fn put(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(path, text).expect("written");
    }

    #[test]
    fn removing_undoes_everything_choosing_wrote() {
        let (root, places) = places("undo");
        put(root.join("usr/applications/fox.desktop"), "[Desktop Entry]\n");
        put(root.join("config/mimeapps.list"), "[Default Applications]\ntext/html=fox.desktop;\n");
        put(root.join("config/gnome-mimeapps.list"), "[Default Applications]\nx-scheme-handler/https=fox.desktop;\n");
        assert!(!places.status().registered && !places.status().is_default());
        let id = places.entry_id();
        places.write_entry(Path::new("/opt/orbweave")).expect("entry");
        for path in places.own_lists() {
            change(&path, |text| with_defaults(text, &id)).expect("list");
        }
        assert!(places.status().registered && places.status().handlers.iter().all(|handler| handler.ours));
        assert!(places.remove().expect("removed"));
        assert!(!places.own_entry().exists());
        assert_eq!(read(&root.join("config/mimeapps.list")).as_deref(), Some("[Default Applications]\ntext/html=fox.desktop;\n"));
        let html = places.status().handlers.into_iter().find(|handler| handler.kind == "html").expect("html");
        assert_eq!((html.app.as_deref(), html.ours), (Some("fox.desktop"), false));
        assert!(!places.remove().expect("nothing left"));
        std::fs::remove_dir_all(root).expect("cleaned");
    }

    #[test]
    fn entries_in_vendor_folders_count_as_installed() {
        let (root, places) = places("vendor");
        put(root.join("usr/applications/kde/fox.desktop"), "[Desktop Entry]\n");
        assert!(places.installed("kde-fox.desktop"));
        assert!(!places.installed("fox.desktop"));
        std::fs::remove_dir_all(root).expect("cleaned");
    }
}
