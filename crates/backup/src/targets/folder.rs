use super::{Destination, RemoteBundle, check_bundle_name, sort_newest_first};
use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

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
}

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
    let partial = to.with_file_name(format!(".{name}.partial"));
    let copied = std::fs::copy(from, &partial)
        .and_then(|_| std::fs::OpenOptions::new().write(true).open(&partial)?.sync_all())
        .and_then(|_| std::fs::rename(&partial, to));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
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
        let target = self.dir.join(&name);
        if bundle != target {
            copy_atomically(bundle, &target)?;
        }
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
        if !source.is_file() {
            return Err(Error::Target(format!("{name} is not in {}", self.dir.display())));
        }
        std::fs::create_dir_all(into_dir)?;
        let target = into_dir.join(name);
        if source != target {
            copy_atomically(&source, &target)?;
        }
        Ok(target)
    }

    fn remove(&self, name: &str) -> Result<()> {
        check_bundle_name(name)?;
        std::fs::remove_file(self.dir.join(name))?;
        Ok(())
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
            let path = staging.join(bundle_file_name(day * 86_400_000));
            std::fs::write(&path, format!("bundle {day}")).unwrap();
            dest.upload(&path).unwrap();
        }
        std::fs::write(dest.dir().join("unrelated.txt"), "x").unwrap();
        let listed = dest.list().unwrap();
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[0].name, bundle_file_name(4 * 86_400_000));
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
