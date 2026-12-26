use crate::settings::Settings;
use crate::state::{STATE_VERSION, State};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

pub const STATE_FILE: &str = "state.json";
pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    LastGood,
    Newer,
    Nothing,
}

#[derive(Debug)]
pub enum Loaded<T> {
    Fresh(T),
    Existing(T),
    Recovered { value: T, kept: Option<PathBuf>, source: Source },
}

impl<T> Loaded<T> {
    pub fn into_inner(self) -> T {
        match self {
            Loaded::Fresh(v) | Loaded::Existing(v) => v,
            Loaded::Recovered { value, .. } => value,
        }
    }

    pub fn trouble(&self, what: &str) -> Option<String> {
        let Loaded::Recovered { kept, source, .. } = self else {
            return None;
        };
        Some(trouble(what, kept.as_deref(), *source))
    }
}

pub fn trouble(what: &str, kept: Option<&Path>, source: Source) -> String {
    let kept = kept.and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned());
    let what = format!("The file with your {what}");
    let (happened, copy) = match source {
        Source::LastGood => (format!("{what} was damaged, so orbweave went back to its last good copy."), "The damaged file is kept as"),
        Source::Newer => (format!("{what} comes from a newer orbweave. This version uses the parts it knows."), "The original is kept as"),
        Source::Nothing => {
            (format!("{what} was damaged and had no good copy, so orbweave starts without it."), "The damaged file is kept as")
        }
    };
    match kept {
        Some(name) => format!("{happened} {copy} {name}."),
        None => happened,
    }
}

pub fn previous_path(path: &Path) -> PathBuf {
    path.with_extension(format!("previous.{}", extension(path)))
}

fn extension(path: &Path) -> String {
    path.extension().map(|extension| extension.to_string_lossy().into_owned()).unwrap_or_default()
}

fn aside(path: &Path, label: &str) -> PathBuf {
    path.with_extension(format!("{label}-{}.{}", orbweave_sys::now_ms(), extension(path)))
}

pub(crate) fn set_aside(path: &Path, label: &str) -> Option<PathBuf> {
    let aside = aside(path, label);
    std::fs::rename(path, &aside).ok().map(|()| aside)
}

fn read<T: DeserializeOwned>(path: &Path, usable: &impl Fn(&T) -> bool) -> Result<T, bool> {
    let bytes = std::fs::read(path).map_err(|error| error.kind() == std::io::ErrorKind::NotFound)?;
    serde_json::from_slice(&bytes).ok().filter(usable).ok_or(false)
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn load_state(&self) -> Loaded<State> {
        let mut loaded = self.load(STATE_FILE, |state: &State| !state.spaces.is_empty());
        if let Loaded::Existing(state) = &mut loaded
            && state.version > STATE_VERSION
        {
            let kept = set_aside(&self.dir.join(STATE_FILE), "newer");
            let value = std::mem::take(state);
            loaded = Loaded::Recovered { value, kept, source: Source::Newer };
        }
        match &mut loaded {
            Loaded::Fresh(state) | Loaded::Existing(state) | Loaded::Recovered { value: state, .. } => {
                state.version = STATE_VERSION;
                state.sanitize();
            }
        }
        loaded
    }

    pub fn save_state(&self, state: &State) -> std::io::Result<()> {
        self.save(STATE_FILE, state)
    }

    pub fn copy_aside(&self, name: &str, label: &str) -> std::io::Result<()> {
        let path = self.dir.join(name);
        match std::fs::read(&path) {
            Ok(bytes) => orbweave_sys::paths::write_atomic(&aside(&path, label), &bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn renew_copy(&self, name: &str) -> std::io::Result<()> {
        let path = self.dir.join(name);
        match std::fs::read(&path) {
            Ok(bytes) => orbweave_sys::paths::write_atomic(&previous_path(&path), &bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn load_settings(&self) -> Loaded<Settings> {
        self.load(SETTINGS_FILE, |_| true)
    }

    pub fn save_settings(&self, settings: &Settings) -> std::io::Result<()> {
        self.save(SETTINGS_FILE, settings)
    }

    pub fn load<T: DeserializeOwned + Default>(&self, name: &str, usable: impl Fn(&T) -> bool) -> Loaded<T> {
        let path = self.dir.join(name);
        let missing = match read(&path, &usable) {
            Ok(value) => return Loaded::Existing(value),
            Err(missing) => missing,
        };
        let kept = if missing { None } else { set_aside(&path, "corrupt") };
        match (read(&previous_path(&path), &usable), missing) {
            (Ok(value), true) => Loaded::Existing(value),
            (Ok(value), false) => Loaded::Recovered { value, kept, source: Source::LastGood },
            (Err(true), true) => Loaded::Fresh(T::default()),
            (Err(_), _) => Loaded::Recovered { value: T::default(), kept, source: Source::Nothing },
        }
    }

    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
        let path = self.dir.join(name);
        if std::fs::read(&path).is_ok_and(|saved| saved == bytes) {
            return Ok(());
        }
        orbweave_sys::paths::write_atomic_keeping(&path, &bytes, Some(&previous_path(&path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Section, Tab};

    fn temp_store() -> Store {
        Store::new(std::env::temp_dir().join(format!("ow-store-{}", orbweave_sys::random_u64())))
    }

    #[test]
    fn missing_files_load_fresh_defaults() {
        let store = temp_store();
        assert!(matches!(store.load_state(), Loaded::Fresh(_)));
        assert!(matches!(store.load_settings(), Loaded::Fresh(_)));
    }

    #[test]
    fn state_round_trips_through_disk() {
        let store = temp_store();
        let mut state = State::default();
        let space = state.active_space.clone();
        state.open_tab(&space, Tab::new("https://example.com"), Section::Today, None, None);
        store.save_state(&state).unwrap();
        let loaded = store.load_state().into_inner();
        assert_eq!(loaded.spaces, state.spaces);
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    fn state_with(url: &str) -> State {
        let mut state = State::default();
        let space = state.active_space.clone();
        state.open_tab(&space, Tab::new(url), Section::Today, None, None);
        state
    }

    fn urls(state: &State) -> Vec<String> {
        state.all_tabs().iter().map(|(_, tab)| tab.url.clone()).collect()
    }

    #[test]
    fn a_damaged_file_is_kept_and_the_last_good_copy_is_used() {
        for damage in [&b""[..], b"{not json", b"\0\0\0\0", b"\xff\xfe", b"[]", br#"{"version":1,"spaces":[],"active_space":""}"#] {
            let store = temp_store();
            store.save_state(&state_with("https://a.test/")).unwrap();
            store.save_state(&state_with("https://b.test/")).unwrap();
            std::fs::write(store.dir().join(STATE_FILE), damage).unwrap();
            let loaded = store.load_state();
            let told = loaded.trouble("tabs").unwrap();
            let Loaded::Recovered { value, kept: Some(kept), source: Source::LastGood } = loaded else { panic!("{damage:?}: {told}") };
            assert_eq!(urls(&value), ["https://a.test/"]);
            assert_eq!(std::fs::read(&kept).unwrap(), damage);
            assert!(told.contains(&*kept.file_name().unwrap().to_string_lossy()), "{told}");
            store.save_state(&value).unwrap();
            assert!(store.load_state().trouble("tabs").is_none(), "the person is told once");
            std::fs::remove_dir_all(store.dir()).unwrap();
        }
    }

    #[test]
    fn a_state_file_cut_at_any_point_falls_back() {
        let store = temp_store();
        store.save_state(&state_with("https://a.test/")).unwrap();
        store.save_state(&state_with("https://b.test/")).unwrap();
        let whole = std::fs::read(store.dir().join(STATE_FILE)).unwrap();
        for length in (0..whole.len()).step_by(97) {
            std::fs::write(store.dir().join(STATE_FILE), &whole[..length]).unwrap();
            assert_eq!(urls(&store.load_state().into_inner()), ["https://a.test/"], "cut at {length}");
        }
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn a_damaged_file_without_a_copy_starts_fresh() {
        let store = temp_store();
        std::fs::create_dir_all(store.dir()).unwrap();
        std::fs::write(store.dir().join(STATE_FILE), b"{not json").unwrap();
        let Loaded::Recovered { kept: Some(kept), value, source: Source::Nothing } = store.load_state() else {
            panic!("expected recovery")
        };
        assert!(kept.exists());
        assert!(!value.spaces.is_empty());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn a_process_that_died_between_the_two_renames_loses_nothing() {
        let store = temp_store();
        store.save_state(&state_with("https://a.test/")).unwrap();
        std::fs::rename(store.dir().join(STATE_FILE), previous_path(&store.dir().join(STATE_FILE))).unwrap();
        let loaded = store.load_state();
        assert!(matches!(loaded, Loaded::Existing(_)));
        assert_eq!(urls(&loaded.into_inner()), ["https://a.test/"]);
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn a_newer_state_file_is_kept_and_its_tabs_open() {
        let store = temp_store();
        let mut value = serde_json::to_value(state_with("https://a.test/")).unwrap();
        value["version"] = serde_json::json!(STATE_VERSION + 1);
        value["constellations"] = serde_json::json!(["later"]);
        let bytes = value.to_string();
        std::fs::create_dir_all(store.dir()).unwrap();
        std::fs::write(store.dir().join(STATE_FILE), &bytes).unwrap();
        let Loaded::Recovered { value, kept: Some(kept), source: Source::Newer } = store.load_state() else { panic!("expected a copy") };
        assert_eq!(urls(&value), ["https://a.test/"]);
        assert_eq!(value.version, STATE_VERSION);
        assert_eq!(std::fs::read_to_string(kept).unwrap(), bytes);
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn saving_the_same_state_twice_keeps_the_older_copy() {
        let store = temp_store();
        let state = state_with("https://b.test/");
        store.save_state(&state_with("https://a.test/")).unwrap();
        store.save_state(&state).unwrap();
        store.save_state(&state).unwrap();
        let previous = std::fs::read_to_string(previous_path(&store.dir().join(STATE_FILE))).unwrap();
        assert!(previous.contains("https://a.test/"));
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}
