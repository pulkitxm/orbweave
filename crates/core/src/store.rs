use crate::settings::Settings;
use crate::state::State;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

pub const STATE_FILE: &str = "state.json";
pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

#[derive(Debug)]
pub enum Loaded<T> {
    Fresh(T),
    Existing(T),
    Recovered { value: T, quarantined: PathBuf },
}

impl<T> Loaded<T> {
    pub fn into_inner(self) -> T {
        match self {
            Loaded::Fresh(v) | Loaded::Existing(v) => v,
            Loaded::Recovered { value, .. } => value,
        }
    }
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn load_state(&self) -> Loaded<State> {
        match self.load::<State>(STATE_FILE) {
            Loaded::Fresh(s) => Loaded::Fresh(s),
            Loaded::Existing(mut s) => {
                s.sanitize();
                Loaded::Existing(s)
            }
            Loaded::Recovered { mut value, quarantined } => {
                value.sanitize();
                Loaded::Recovered { value, quarantined }
            }
        }
    }

    pub fn save_state(&self, state: &State) -> std::io::Result<()> {
        self.save(STATE_FILE, state)
    }

    pub fn load_settings(&self) -> Loaded<Settings> {
        self.load(SETTINGS_FILE)
    }

    pub fn save_settings(&self, settings: &Settings) -> std::io::Result<()> {
        self.save(SETTINGS_FILE, settings)
    }

    fn load<T: DeserializeOwned + Default>(&self, name: &str) -> Loaded<T> {
        let path = self.dir.join(name);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => return Loaded::Fresh(T::default()),
        };
        match serde_json::from_slice(&bytes) {
            Ok(v) => Loaded::Existing(v),
            Err(_) => {
                let quarantined = path.with_extension(format!("corrupt-{}.json", orbweave_sys::now_ms()));
                let _ = std::fs::rename(&path, &quarantined);
                Loaded::Recovered { value: T::default(), quarantined }
            }
        }
    }

    fn save<T: Serialize>(&self, name: &str, value: &T) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
        orbweave_sys::paths::write_atomic(&self.dir.join(name), &bytes)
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

    #[test]
    fn corrupt_files_are_quarantined_not_lost() {
        let store = temp_store();
        std::fs::create_dir_all(store.dir()).unwrap();
        std::fs::write(store.dir().join(STATE_FILE), b"{not json").unwrap();
        let Loaded::Recovered { quarantined, value } = store.load_state() else { panic!("expected recovery") };
        assert!(quarantined.exists());
        assert!(!value.spaces.is_empty());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}
