use crate::bundle::{Manifest, WriteOptions, write_bundle};
use crate::contents::{BackupInput, Skipped, plan};
use crate::error::{Error, Result};
use crate::restore::{Restored, restore};
use crate::retention::bundle_file_name;
use crate::targets::Destination;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupOptions {
    pub password: Option<String>,
    pub compress: bool,
}

#[derive(Debug, Clone)]
pub struct Created {
    pub path: PathBuf,
    pub manifest: Manifest,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub name: String,
    pub destination: String,
    pub manifest: Manifest,
    pub skipped: Vec<Skipped>,
    pub pruned: Vec<String>,
    pub prune_problem: Option<String>,
}

pub fn create_backup(input: &BackupInput, out_dir: &Path, options: &BackupOptions) -> Result<Created> {
    let password = options.password.clone().filter(|p| !p.is_empty());
    if input.holds_sessions() && password.is_none() {
        return Err(Error::PasswordRequired);
    }
    let plan = plan(input)?;
    let path = out_dir.join(bundle_file_name(orbweave_sys::now_ms()));
    let manifest = write_bundle(&path, &plan.entries, &WriteOptions { compress: options.compress, password })?;
    Ok(Created { path, manifest, skipped: plan.skipped })
}

pub fn run_backup(input: &BackupInput, destination: &dyn Destination, options: &BackupOptions, keep: usize) -> Result<RunReport> {
    let scratch = std::env::temp_dir().join(format!("orbweave-backup-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&scratch)?;
    let outcome = create_backup(input, &scratch, options).and_then(|created| {
        let name = destination.upload(&created.path)?;
        let (pruned, prune_problem) = match destination.prune(keep) {
            Ok(pruned) => (pruned, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let destination = destination.describe();
        Ok(RunReport { name, destination, manifest: created.manifest, skipped: created.skipped, pruned, prune_problem })
    });
    let _ = std::fs::remove_dir_all(&scratch);
    outcome
}

pub fn restore_latest(destination: &dyn Destination, password: Option<&str>, staging: &Path) -> Result<Restored> {
    let latest = destination.latest()?.ok_or_else(|| Error::Target(format!("no backups found in {}", destination.describe())))?;
    restore_named(destination, &latest.name, password, staging)
}

pub fn restore_named(destination: &dyn Destination, name: &str, password: Option<&str>, staging: &Path) -> Result<Restored> {
    let scratch = std::env::temp_dir().join(format!("orbweave-restore-{}", orbweave_sys::random_u64()));
    let outcome = destination.download(name, &scratch).and_then(|path| restore(&path, password, staging));
    let _ = std::fs::remove_dir_all(&scratch);
    outcome
}
