use super::{Destination, RemoteBundle, check_bundle_name, sort_newest_first};
use crate::bundle::read_header;
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const INDEX_FILE: &str = "index.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub name: String,
    pub created_ms: i64,
    pub size: u64,
    pub sha256: String,
}

impl IndexEntry {
    fn matches(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|found| found.len() == self.size)
            && orbweave_sys::hash::sha256_file(path).is_ok_and(|sha256| orbweave_sys::hash::hex(&sha256) == self.sha256)
    }
}

pub fn read_index(dir: &Path) -> Option<Vec<IndexEntry>> {
    std::fs::read(dir.join(INDEX_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderDestination {
    dir: PathBuf,
}

impl FolderDestination {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FolderDestination { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn write_index(&self, replaced: Option<&str>) -> Result<()> {
        let known = read_index(&self.dir).unwrap_or_default();
        let mut entries = Vec::new();
        for bundle in self.list()? {
            let entry = match known.iter().find(|entry| entry.name == bundle.name && Some(entry.name.as_str()) != replaced) {
                Some(entry) => entry.clone(),
                None => {
                    let sha256 = orbweave_sys::hash::hex(&orbweave_sys::hash::sha256_file(&self.dir.join(&bundle.name))?);
                    IndexEntry { name: bundle.name, created_ms: bundle.created_ms, size: bundle.size.unwrap_or(0), sha256 }
                }
            };
            entries.push(entry);
        }
        let bytes = serde_json::to_vec_pretty(&entries).map_err(|e| Error::Format(e.to_string()))?;
        orbweave_sys::paths::write_atomic(&self.dir.join(INDEX_FILE), &bytes)?;
        Ok(())
    }

    fn clear_partial_copies(&self) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let bundle = name.strip_prefix('.').and_then(|name| name.strip_suffix(PARTIAL));
            if bundle.is_some_and(|bundle| check_bundle_name(bundle).is_ok()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        orbweave_sys::paths::clear_unfinished(&self.dir);
    }
}

const PARTIAL: &str = ".partial";

fn file_name(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| Error::Target(format!("{} has no file name", path.display())))?;
    check_bundle_name(&name)?;
    Ok(name)
}

fn copy_atomically(from: &Path, to: &Path) -> Result<()> {
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let partial = to.with_file_name(format!(".{name}{PARTIAL}"));
    let copied = std::fs::copy(from, &partial)
        .and_then(|_| std::fs::OpenOptions::new().write(true).open(&partial)?.sync_all())
        .and_then(|_| orbweave_sys::fsx::replace(&partial, to));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    if let Some(dir) = to.parent() {
        let _ = orbweave_sys::fsx::sync_dir(dir);
    }
    Ok(())
}

impl Destination for FolderDestination {
    fn describe(&self) -> String {
        self.dir.display().to_string()
    }

    fn upload(&self, bundle: &Path) -> Result<String> {
        let name = file_name(bundle)?;
        std::fs::create_dir_all(&self.dir)?;
        self.clear_partial_copies();
        let target = self.dir.join(&name);
        if bundle != target {
            copy_atomically(bundle, &target)?;
        }
        self.write_index(Some(&name))?;
        Ok(name)
    }

    fn list(&self) -> Result<Vec<RemoteBundle>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut bundles = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(created_ms) = check_bundle_name(&name) else { continue };
            let size = entry.metadata().ok().filter(|m| m.is_file()).map(|m| m.len());
            if size.is_some() {
                bundles.push(RemoteBundle { name, created_ms, size });
            }
        }
        sort_newest_first(&mut bundles);
        Ok(bundles)
    }

    fn download(&self, name: &str, into_dir: &Path) -> Result<PathBuf> {
        check_bundle_name(name)?;
        let source = self.dir.join(name);
        let listed = read_index(&self.dir).unwrap_or_default().into_iter().find(|entry| entry.name == name);
        if !source.is_file() {
            return Err(Error::Target(match listed {
                Some(_) => format!("{name} has not arrived in this folder yet; let the app that syncs it finish and try again"),
                None => format!("{name} is not in {}", self.dir.display()),
            }));
        }
        std::fs::create_dir_all(into_dir)?;
        let target = into_dir.join(name);
        if source != target {
            copy_atomically(&source, &target)?;
        }
        if listed.is_some_and(|entry| !entry.matches(&target)) {
            if source != target {
                let _ = std::fs::remove_file(&target);
            }
            return Err(Error::Target(format!(
                "{name} has not arrived completely or was damaged; let the app that syncs the folder finish and try again, or choose another backup"
            )));
        }
        Ok(target)
    }

    fn remove(&self, name: &str) -> Result<()> {
        check_bundle_name(name)?;
        std::fs::remove_file(self.dir.join(name))?;
        self.write_index(None)
    }

    fn damaged(&self, listed: &[RemoteBundle]) -> Vec<String> {
        let index = read_index(&self.dir).unwrap_or_default();
        let known = |name: &str| index.iter().find(|entry| entry.name == name);
        let short = |bundle: &&RemoteBundle| match known(&bundle.name) {
            Some(entry) => bundle.size != Some(entry.size),
            None => read_header(&self.dir.join(&bundle.name)).is_err(),
        };
        let mut damaged: Vec<String> = listed.iter().filter(short).map(|bundle| bundle.name.clone()).collect();
        for bundle in listed {
            if damaged.contains(&bundle.name) {
                continue;
            }
            if known(&bundle.name).is_none_or(|entry| entry.matches(&self.dir.join(&bundle.name))) {
                break;
            }
            damaged.push(bundle.name.clone());
        }
        damaged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retention::bundle_file_name;

    #[test]
    fn upload_list_download_prune() {
        let root = std::env::temp_dir().join(format!("ow-folder-{}", orbweave_sys::random_u64()));
        let staging = root.join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let dest = FolderDestination::new(root.join("cloud/orbweave"));
        assert!(dest.list().unwrap().is_empty());
        for day in 1..=4 {
            let path = staging.join(bundle_file_name(day * 3_600_000));
            std::fs::write(&path, format!("bundle {day}")).unwrap();
            dest.upload(&path).unwrap();
        }
        std::fs::write(dest.dir().join("unrelated.txt"), "x").unwrap();
        let listed = dest.list().unwrap();
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[0].name, bundle_file_name(4 * 3_600_000));
        assert_eq!(listed[0].size, Some(8));
        let got = dest.download(&listed[1].name, &root.join("down")).unwrap();
        assert_eq!(std::fs::read_to_string(got).unwrap(), "bundle 3");
        let pruned = dest.prune(2).unwrap();
        assert_eq!(pruned.len(), 2);
        assert_eq!(dest.list().unwrap().len(), 2);
        assert!(dest.dir().join("unrelated.txt").exists());
        assert!(dest.download("../escape.owbk", &root).is_err());
        assert!(dest.upload(&root.join("unrelated.txt")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
