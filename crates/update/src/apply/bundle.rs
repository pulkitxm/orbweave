use std::io;
use std::path::Path;

use super::{Transaction, exists, file_failed, remove_path};
use crate::manifest::Kind;
use crate::state::ErrorInfo;

pub fn sync_tree(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            sync_tree(&entry?.path())?;
        }
        return orbweave_sys::fsx::sync_dir(path);
    }
    if meta.is_file() { std::fs::File::open(path)?.sync_all() } else { Ok(()) }
}

pub fn swap_bundle(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    orbweave_sys::fsx::swap(staging, installed).map_err(|e| file_failed("could not swap the app bundle", &e))?;
    if let Err(e) = std::fs::rename(staging, previous) {
        let _ = orbweave_sys::fsx::swap(staging, installed);
        return Err(file_failed("could not keep the previous build", &e));
    }
    if let Some(dir) = installed.parent() {
        let _ = orbweave_sys::fsx::sync_dir(dir);
    }
    Ok(())
}

pub fn restore_bundle(installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    orbweave_sys::fsx::swap(previous, installed).map_err(|e| file_failed("could not swap the previous bundle back", &e))?;
    let _ = remove_path(previous);
    Ok(())
}

pub fn old_bundle_is_in_staging(layout: Kind, previous_exists: bool, staging_exists: bool) -> bool {
    layout == Kind::AppZip && !previous_exists && staging_exists
}

pub fn settle(transaction: &Transaction) {
    if old_bundle_is_in_staging(transaction.layout, exists(&transaction.previous_path), exists(&transaction.staging_path)) {
        let _ = std::fs::rename(&transaction.staging_path, &transaction.previous_path);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_whole_bundle_is_saved_and_links_are_not_followed() {
        let root = std::env::temp_dir().join(format!("ow-sync-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(root.join("Contents/MacOS")).unwrap();
        std::fs::write(root.join("Contents/MacOS/orbweave"), b"x").unwrap();
        std::os::unix::fs::symlink("nowhere", root.join("link")).unwrap();
        sync_tree(&root).unwrap();
        assert!(sync_tree(&root.join("missing")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
