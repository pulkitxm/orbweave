use crate::bundle::{EntryKind, FROM_NEWER, Manifest, made_by_newer, open_bundle};
use crate::contents::{COOKIES_DIR, CookieRecord, HISTORY_ENTRY, SETTINGS_ENTRY, STATE_ENTRY, SpaceCookies, WEBSITE_DATA_DIR};
use crate::error::{Error, Result};
use orbweave_core::state::STATE_VERSION;
use orbweave_core::{Settings, State};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_RECORDS: u64 = 256 << 20;

#[derive(Debug, Clone)]
pub struct Restored {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub settings: Option<Settings>,
    pub state: Option<State>,
    pub history: Option<serde_json::Value>,
    pub cookies: Vec<SpaceCookies>,
    pub website_data: Vec<(String, PathBuf)>,
}

fn staging_is_usable(staging: &Path) -> Result<()> {
    match std::fs::read_dir(staging) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(Error::Target(format!("staging folder {} is not empty", staging.display())));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn entry_path(root: &Path, name: &str) -> PathBuf {
    name.split('/').fold(root.to_path_buf(), |path, part| path.join(part))
}

fn space_of(name: &str, dir: &str) -> Option<String> {
    name.strip_prefix(dir)?.strip_prefix('/')?.split('/').next().map(|s| s.trim_end_matches(".json").to_owned())
}

pub fn restore(bundle: &Path, password: Option<&str>, staging: &Path) -> Result<Restored> {
    staging_is_usable(staging)?;
    let reader = open_bundle(bundle, password)?;
    let parent = staging.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let work = parent.join(format!(".restore-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&work)?;
    let outcome = extract(reader, &work).and_then(|manifest| {
        let newer = made_by_newer(&manifest.app_version);
        load(manifest, &work).map_err(|error| if newer { Error::Unsupported(FROM_NEWER.into()) } else { error })
    });
    match outcome {
        Ok(mut restored) => {
            if staging.exists() {
                std::fs::remove_dir(staging)?;
            }
            std::fs::rename(&work, staging)?;
            restored.dir = staging.to_path_buf();
            restored.website_data =
                restored.website_data.into_iter().map(|(space, _)| (space.clone(), staging.join(WEBSITE_DATA_DIR).join(space))).collect();
            Ok(restored)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

fn extract(reader: crate::bundle::BundleReader, work: &Path) -> Result<Manifest> {
    reader.read_entries(|info, source| {
        if info.kind != EntryKind::WebsiteData && info.size > MAX_RECORDS {
            return Err(Error::Format(format!("entry {} is too large", info.name)));
        }
        let path = entry_path(work, &info.name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut file = orbweave_sys::paths::create_private(&path)?;
        std::io::copy(source, &mut file)?;
        file.flush()?;
        Ok(())
    })
}

fn read_json<T: serde::de::DeserializeOwned>(work: &Path, name: &str) -> Result<T> {
    let bytes = std::fs::read(entry_path(work, name))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Format(format!("{name}: {e}")))
}

fn load(manifest: Manifest, work: &Path) -> Result<Restored> {
    let mut restored = Restored {
        manifest: manifest.clone(),
        dir: work.to_path_buf(),
        settings: None,
        state: None,
        history: None,
        cookies: Vec::new(),
        website_data: Vec::new(),
    };
    let mut data_spaces = BTreeSet::new();
    for entry in &manifest.entries {
        match entry.kind {
            EntryKind::Settings if entry.name == SETTINGS_ENTRY => restored.settings = Some(read_json(work, &entry.name)?),
            EntryKind::State if entry.name == STATE_ENTRY => {
                let mut state: State = read_json(work, &entry.name)?;
                if state.version > STATE_VERSION {
                    return Err(Error::Unsupported(FROM_NEWER.into()));
                }
                state.sanitize();
                restored.state = Some(state);
            }
            EntryKind::History if entry.name == HISTORY_ENTRY => restored.history = Some(read_json(work, &entry.name)?),
            EntryKind::Cookies => {
                let space_id =
                    space_of(&entry.name, COOKIES_DIR).ok_or_else(|| Error::Format(format!("unexpected cookie entry {}", entry.name)))?;
                let cookies: Vec<CookieRecord> = read_json(work, &entry.name)?;
                restored.cookies.push(SpaceCookies { space_id, cookies });
            }
            EntryKind::WebsiteData => {
                let space_id = space_of(&entry.name, WEBSITE_DATA_DIR)
                    .ok_or_else(|| Error::Format(format!("unexpected website data entry {}", entry.name)))?;
                data_spaces.insert(space_id);
            }
            _ => return Err(Error::Format(format!("entry {} does not match its kind", entry.name))),
        }
    }
    restored.website_data = data_spaces.into_iter().map(|space| (space.clone(), work.join(WEBSITE_DATA_DIR).join(space))).collect();
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::{PlannedEntry, WriteOptions, write_bundle};

    fn temp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ow-restore-{tag}-{}", orbweave_sys::random_u64()))
    }

    #[test]
    fn refuses_non_empty_staging_and_cleans_up_on_failure() {
        let dir = temp("fail");
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = dir.join("x.owbk");
        let entries = vec![PlannedEntry::bytes("state.json", EntryKind::State, b"not json".to_vec())];
        write_bundle(&bundle, &entries, &WriteOptions::default()).unwrap();
        let staging = dir.join("staging");
        assert!(matches!(restore(&bundle, None, &staging), Err(Error::Format(_))));
        assert!(!staging.exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".restore-"))
            .collect();
        assert!(leftovers.is_empty());
        std::fs::create_dir_all(staging.join("occupied")).unwrap();
        assert!(matches!(restore(&bundle, None, &staging), Err(Error::Target(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kind_and_name_must_agree() {
        let dir = temp("kind");
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = dir.join("k.owbk");
        let entries = vec![PlannedEntry::bytes("other.json", EntryKind::Settings, b"{}".to_vec())];
        write_bundle(&bundle, &entries, &WriteOptions::default()).unwrap();
        assert!(matches!(restore(&bundle, None, &dir.join("s")), Err(Error::Format(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn space_ids_come_from_entry_names() {
        assert_eq!(space_of("cookies/s_abc.json", COOKIES_DIR).as_deref(), Some("s_abc"));
        assert_eq!(space_of("website-data/s_1/IndexedDB/x", WEBSITE_DATA_DIR).as_deref(), Some("s_1"));
        assert_eq!(space_of("cookiesX/s.json", COOKIES_DIR), None);
    }
}
