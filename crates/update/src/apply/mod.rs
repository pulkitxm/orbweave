use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::disk;
use crate::manifest::{Artifact, Kind};
use crate::state::{ErrorInfo, Lock, LockError, Staged, Store};
use crate::time::Timestamp;

pub mod bundle;
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod preflight;
pub mod watch;
pub mod windows;

pub const MAX_UNHEALTHY_LAUNCHES: u32 = 2;
pub const HISTORY_LEN: usize = 10;
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub from_build: u64,
    pub from_version: String,
    pub to_build: u64,
    pub to_version: String,
    pub layout: Kind,
    pub installed_path: PathBuf,
    pub staging_path: PathBuf,
    pub previous_path: PathBuf,
    pub started_at: Timestamp,
    pub launches: u32,
    pub running: BTreeMap<PathBuf, u32>,
    pub healthy: bool,
    pub asked: bool,
}

impl Transaction {
    fn unhealthy_launches(&self) -> u32 {
        self.launches.saturating_sub(self.running.len() as u32)
    }

    fn without_ended(mut self) -> Self {
        let here = orbweave_sys::paths::data_dir();
        self.running.retain(|home, pid| *home != here && orbweave_sys::process::alive(*pid));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    pub installed: PathBuf,
}

impl Ledger {
    pub fn new(installed: impl Into<PathBuf>) -> Self {
        Ledger { installed: installed.into() }
    }

    pub fn running() -> Option<Self> {
        let exe = orbweave_sys::paths::current_exe().and_then(std::fs::canonicalize).ok()?;
        Some(Ledger::new(crate::source::app_bundle(&exe).unwrap_or(exe)))
    }

    fn beside(&self, what: &str) -> PathBuf {
        sibling(&self.installed, format!(".{}.{what}", file_name(&self.installed)))
    }

    pub fn transaction_path(&self) -> PathBuf {
        self.beside("transaction.json")
    }

    pub fn history_path(&self) -> PathBuf {
        self.beside("history.json")
    }

    pub fn starting_path(&self) -> PathBuf {
        self.beside("starting")
    }

    pub fn quit_path(&self) -> PathBuf {
        self.beside("quit")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.beside("lock")
    }

    pub fn lock(&self, wait: Duration) -> Result<Lock, LockError> {
        Lock::acquire(&self.lock_path(), wait)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Normal,
    NeverSwapped(Transaction),
    AlreadyRolledBack(Transaction),
    Count(Transaction),
    RollBack(Transaction),
}

pub fn judge_start(transaction: Option<Transaction>, running_build: u64) -> Start {
    let Some(mut transaction) = transaction else { return Start::Normal };
    if transaction.healthy {
        return Start::Normal;
    }
    if running_build != transaction.to_build {
        let came_back = running_build == transaction.from_build && transaction.launches > 0;
        return if came_back { Start::AlreadyRolledBack(transaction) } else { Start::NeverSwapped(transaction) };
    }
    transaction.launches = transaction.launches.saturating_add(1);
    if transaction.unhealthy_launches() > MAX_UNHEALTHY_LAUNCHES { Start::RollBack(transaction) } else { Start::Count(transaction) }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "orbweave".into())
}

fn sibling(installed: &Path, name: String) -> PathBuf {
    installed.parent().map(|p| p.join(&name)).unwrap_or_else(|| PathBuf::from(name))
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub fn staging_path(kind: Kind, installed: &Path, store: &Store, build: u64) -> PathBuf {
    match kind {
        Kind::AppZip => sibling(installed, format!(".{}.new", file_name(installed))),
        Kind::Msi => store.dir.join("staged").join(format!("{build}.msi")),
        Kind::Exe => sibling(installed, "orbweave.new.exe".into()),
        Kind::Bin => sibling(installed, ".orbweave.new".into()),
    }
}

pub fn previous_path(kind: Kind, installed: &Path) -> PathBuf {
    match kind {
        Kind::AppZip => sibling(installed, format!(".{}.previous", file_name(installed))),
        Kind::Msi | Kind::Exe => sibling(installed, "orbweave.previous.exe".into()),
        Kind::Bin => sibling(installed, ".orbweave.previous".into()),
    }
}

pub fn remove_path(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn apply_failed(what: &str, error: impl std::fmt::Display) -> ErrorInfo {
    ErrorInfo::new("apply_failed", format!("{what}: {error}"))
}

fn file_failed(what: &str, error: &io::Error) -> ErrorInfo {
    ErrorInfo::from_io("apply_failed", what, error)
}

#[cfg(windows)]
fn code_signature(error: impl std::fmt::Display) -> ErrorInfo {
    ErrorInfo::new("code_signature", error.to_string())
}

pub fn stage(
    kind: Kind,
    downloaded: &Path,
    artifact: &Artifact,
    installed: &Path,
    store: &Store,
    build: u64,
) -> Result<PathBuf, ErrorInfo> {
    crate::download::verify_file(downloaded, artifact)?;
    let staging = staging_path(kind, installed, store, build);
    remove_path(&staging).map_err(|e| file_failed("could not clear the staging slot", &e))?;
    if let Some(parent) = staging.parent() {
        std::fs::create_dir_all(parent).map_err(|e| file_failed("could not create the staging folder", &e))?;
    }
    match kind {
        Kind::AppZip => {
            #[cfg(target_os = "macos")]
            {
                macos::stage_bundle(downloaded, &staging, artifact.signer.as_deref())?;
            }
            #[cfg(not(target_os = "macos"))]
            {
                return Err(apply_failed("app bundles", "only macOS installs app bundles"));
            }
        }
        Kind::Exe | Kind::Msi => {
            move_or_copy(downloaded, &staging)?;
            #[cfg(windows)]
            if let Err(e) = orbweave_sys::codesign::verify_same_signer(&staging, artifact.signer.as_deref()) {
                let _ = remove_path(&staging);
                return Err(code_signature(e));
            }
        }
        Kind::Bin => {
            move_or_copy(downloaded, &staging)?;
            linux::make_executable(&staging).map_err(|e| file_failed("could not mark the new build executable", &e))?;
        }
    }
    Ok(staging)
}

pub fn reverify(staged: &Staged) -> Result<(), ErrorInfo> {
    if std::fs::symlink_metadata(&staged.path).is_err() {
        return Err(apply_failed("the staged build", "it is no longer on disk"));
    }
    match staged.kind {
        Kind::AppZip => {
            #[cfg(target_os = "macos")]
            {
                orbweave_sys::codesign::verify_same_signer(&staged.path, staged.signer.as_deref())
                    .map(|_| ())
                    .map_err(|e| ErrorInfo::new("code_signature", e.to_string()))
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(apply_failed("app bundles", "only macOS installs app bundles"))
            }
        }
        Kind::Exe | Kind::Msi | Kind::Bin => {
            let digest = orbweave_sys::hash::sha256_file(&staged.path)
                .map_err(|e| ErrorInfo::new("hash_mismatch", format!("could not hash the staged build: {e}")))?;
            if orbweave_sys::hash::hex(&digest) != staged.sha256 {
                return Err(ErrorInfo::new("hash_mismatch", "the staged build changed after it was verified"));
            }
            Ok(())
        }
    }
}

pub fn move_or_copy(from: &Path, to: &Path) -> Result<(), ErrorInfo> {
    if disk::rename(from, to).is_ok() {
        return Ok(());
    }
    disk::copy(from, to).map_err(|e| file_failed("could not copy the download into place", &e))?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

pub fn swap(kind: Kind, staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    remove_path(previous).map_err(|e| file_failed("could not remove the older previous copy", &e))?;
    match kind {
        Kind::AppZip => bundle::swap_bundle(staging, installed, previous),
        Kind::Exe => windows::swap_exe(staging, installed, previous),
        Kind::Bin => linux::swap_bin(staging, installed, previous),
        Kind::Msi => Err(apply_failed("msi", "MSI installs are applied by the helper process")),
    }
}

pub fn restore(kind: Kind, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    if !exists(previous) {
        return Err(apply_failed("rollback", "the previous copy is gone"));
    }
    match kind {
        Kind::AppZip => bundle::restore_bundle(installed, previous),
        Kind::Exe | Kind::Msi => windows::restore_exe(installed, previous),
        Kind::Bin => {
            orbweave_sys::fsx::replace(previous, installed).map_err(|e| file_failed("could not restore the previous build", &e))?;
            if let Some(dir) = installed.parent() {
                let _ = orbweave_sys::fsx::sync_dir(dir);
            }
            Ok(())
        }
    }
}

pub fn read_transaction(ledger: &Ledger) -> Option<Transaction> {
    let bytes = std::fs::read(ledger.transaction_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_transaction(ledger: &Ledger, transaction: &Transaction) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(transaction).map_err(io::Error::other)?;
    let path = ledger.transaction_path();
    disk::save(&path, &bytes)?;
    path.parent().map_or(Ok(()), orbweave_sys::fsx::sync_dir)
}

pub fn read_history(ledger: &Ledger) -> Vec<Transaction> {
    std::fs::read(ledger.history_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_history(ledger: &Ledger, transaction: Transaction) -> io::Result<()> {
    let mut history = read_history(ledger);
    history.push(transaction);
    if history.len() > HISTORY_LEN {
        let extra = history.len() - HISTORY_LEN;
        history.drain(..extra);
    }
    let bytes = serde_json::to_vec_pretty(&history).map_err(io::Error::other)?;
    disk::save(&ledger.history_path(), &bytes)
}

fn close(ledger: &Ledger) -> io::Result<()> {
    remove_path(&ledger.transaction_path())
}

pub fn drop_transaction(ledger: &Ledger, transaction: &Transaction) {
    let _ = remove_path(&transaction.previous_path);
    let _ = close(ledger);
}

pub fn finish_transaction(ledger: &Ledger, mut transaction: Transaction, healthy: bool) -> io::Result<()> {
    transaction.healthy = healthy;
    let previous = transaction.previous_path.clone();
    let written = write_history(ledger, transaction);
    if healthy {
        close(ledger)?;
        return written;
    }
    let _ = remove_path(&previous);
    written?;
    close(ledger)
}

pub fn mark_healthy(ledger: &Ledger, running_build: u64) -> io::Result<bool> {
    match read_transaction(ledger) {
        Some(transaction) if !transaction.healthy && transaction.to_build == running_build => {
            finish_transaction(ledger, transaction, true).map(|_| true)
        }
        _ => Ok(false),
    }
}

pub fn failed_builds(ledger: &Ledger, running_build: u64) -> Vec<u64> {
    let mut builds: Vec<u64> = read_history(ledger).iter().filter(|t| !t.healthy).map(|t| t.to_build).collect();
    builds.extend(read_transaction(ledger).filter(|t| t.launches > 0 && t.to_build != running_build).map(|t| t.to_build));
    builds
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EarlyGuard {
    Continue,
    Watch(Transaction),
    Installing,
}

pub fn unproven(ledger: &Ledger, build: u64) -> Option<Transaction> {
    read_transaction(ledger).filter(|transaction| !transaction.healthy && transaction.to_build == build)
}

pub fn note_start(ledger: &Ledger) {
    if exists(&ledger.starting_path()) {
        let _ = std::fs::write(ledger.starting_path(), std::process::id().to_string());
    }
}

pub fn note_window(ledger: &Ledger) {
    let _ = remove_path(&ledger.starting_path());
}

pub fn note_quit(ledger: &Ledger, build: u64) {
    if unproven(ledger, build).is_some() {
        let _ = std::fs::write(ledger.quit_path(), b"");
    }
}

pub fn early_guard(ledger: &Ledger, running_build: u64) -> EarlyGuard {
    let Some(seen) = read_transaction(ledger) else { return EarlyGuard::Continue };
    let wait = if seen.layout == Kind::Msi { Duration::ZERO } else { LOCK_WAIT };
    let _lock = match ledger.lock(wait) {
        Ok(lock) => lock,
        Err(LockError::Held) if seen.layout == Kind::Msi => return EarlyGuard::Installing,
        Err(_) => return EarlyGuard::Continue,
    };
    match judge_start(read_transaction(ledger).map(Transaction::without_ended), running_build) {
        Start::Normal => EarlyGuard::Continue,
        Start::NeverSwapped(transaction) => {
            drop_transaction(ledger, &transaction);
            EarlyGuard::Continue
        }
        Start::AlreadyRolledBack(transaction) => {
            let _ = finish_transaction(ledger, transaction, false);
            EarlyGuard::Continue
        }
        Start::Count(transaction) | Start::RollBack(transaction) => EarlyGuard::Watch(transaction),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Counted {
    Nothing,
    Start(Transaction),
    RolledBack(Transaction),
    Failed(ErrorInfo),
}

pub fn count_start(ledger: &Ledger) -> Counted {
    let _lock = match ledger.lock(LOCK_WAIT) {
        Ok(lock) => lock,
        Err(e) => return Counted::Failed(apply_failed("could not count the start", e)),
    };
    let Some(open) = read_transaction(ledger).map(Transaction::without_ended) else { return Counted::Nothing };
    let build = open.to_build;
    match judge_start(Some(open), build) {
        Start::Count(mut transaction) => {
            transaction.running.insert(orbweave_sys::paths::data_dir(), std::process::id());
            bundle::settle(&transaction);
            let _ = write_transaction(ledger, &transaction);
            Counted::Start(transaction)
        }
        Start::RollBack(transaction) => match roll_back(ledger, transaction.clone()) {
            Ok(()) => Counted::RolledBack(transaction),
            Err(error) => Counted::Failed(error),
        },
        _ => Counted::Nothing,
    }
}

pub fn give_up(ledger: &Ledger, transaction: &Transaction) -> Result<bool, ErrorInfo> {
    let _lock = ledger.lock(LOCK_WAIT).map_err(|e| apply_failed("could not go back", e))?;
    match unproven(ledger, transaction.to_build) {
        Some(open) => roll_back(ledger, open).map(|()| true),
        None => Ok(false),
    }
}

pub fn roll_back(ledger: &Ledger, mut transaction: Transaction) -> Result<(), ErrorInfo> {
    transaction.healthy = false;
    transaction.launches = transaction.launches.max(1);
    let _ = write_transaction(ledger, &transaction);
    restore(transaction.layout, &transaction.installed_path, &transaction.previous_path)?;
    let _ = finish_transaction(ledger, transaction, false);
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relaunch {
    pub after_pid: Option<u32>,
    pub rolled_back: bool,
    pub args: Vec<String>,
}

impl Relaunch {
    pub fn words(&self) -> Vec<String> {
        let mut words = Vec::new();
        if let Some(pid) = self.after_pid {
            words.extend(["--after-update".to_string(), pid.to_string()]);
        }
        if self.rolled_back {
            words.push("--update-rolled-back".into());
        }
        words.extend(self.args.iter().cloned());
        words
    }
}

pub fn relaunch(installed: &Path, kind: Kind, how: &Relaunch) -> Result<(), ErrorInfo> {
    #[cfg(target_os = "macos")]
    if kind == Kind::AppZip {
        return macos::relaunch(installed, &how.words());
    }
    start(installed, kind, how, false).map(|_| ())
}

pub fn start(installed: &Path, kind: Kind, how: &Relaunch, attached: bool) -> Result<std::process::Child, ErrorInfo> {
    let program = preflight::program(kind, installed).unwrap_or_else(|| installed.to_path_buf());
    let mut command = orbweave_sys::process::command(program);
    #[cfg(target_os = "macos")]
    if kind == Kind::AppZip && !attached {
        command = macos::open_and_wait(installed);
    }
    command.args(how.words());
    if !attached {
        detach(&mut command);
    }
    command.spawn().map_err(|e| file_failed("could not relaunch", &e))
}

#[cfg(unix)]
pub fn detach(command: &mut std::process::Command) {
    linux::detach(command);
}

#[cfg(windows)]
pub fn detach(command: &mut std::process::Command) {
    windows::detach(command);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-apply-{}-{name}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    #[cfg(unix)]
    fn artifact(kind: Kind, bytes: &[u8]) -> Artifact {
        Artifact {
            target: crate::manifest::Target::LinuxX64,
            kind,
            url: format!("{}v1/x", crate::manifest::ARTIFACT_URL_PREFIX),
            size: bytes.len() as u64,
            sha256: orbweave_sys::hash::hex(&orbweave_sys::sha256(bytes)),
            signer: None,
        }
    }

    #[test]
    fn slots_sit_next_to_the_install() {
        let store = Store::new("/data/orbweave/update");
        let app = Path::new("/Applications/Orbweave.app");
        assert_eq!(staging_path(Kind::AppZip, app, &store, 42), PathBuf::from("/Applications/.Orbweave.app.new"));
        assert_eq!(previous_path(Kind::AppZip, app), PathBuf::from("/Applications/.Orbweave.app.previous"));
        let bin = Path::new("/home/me/.local/bin/orbweave");
        assert_eq!(staging_path(Kind::Bin, bin, &store, 42), PathBuf::from("/home/me/.local/bin/.orbweave.new"));
        assert_eq!(previous_path(Kind::Bin, bin), PathBuf::from("/home/me/.local/bin/.orbweave.previous"));
        assert_eq!(staging_path(Kind::Msi, bin, &store, 42), PathBuf::from("/data/orbweave/update/staged/42.msi"));
        assert_eq!(previous_path(Kind::Msi, bin), PathBuf::from("/home/me/.local/bin/orbweave.previous.exe"));
    }

    #[cfg(unix)]
    #[test]
    fn a_bin_is_staged_swapped_and_restored() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("bin");
        let store = Store::new(dir.join("state"));
        let installed = dir.join("orbweave");
        std::fs::write(&installed, b"old build").unwrap();
        let download = dir.join("42.bin");
        std::fs::write(&download, b"new build").unwrap();
        let staging = stage(Kind::Bin, &download, &artifact(Kind::Bin, b"new build"), &installed, &store, 42).unwrap();
        assert_eq!(staging, dir.join(".orbweave.new"));
        assert!(!download.exists());
        assert_eq!(std::fs::metadata(&staging).unwrap().permissions().mode() & 0o777, 0o755);
        let previous = previous_path(Kind::Bin, &installed);
        std::fs::write(&previous, b"stale").unwrap();
        swap(Kind::Bin, &staging, &installed, &previous).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), b"new build");
        assert_eq!(std::fs::read(&previous).unwrap(), b"old build");
        assert!(!staging.exists());
        restore(Kind::Bin, &installed, &previous).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), b"old build");
        assert!(restore(Kind::Bin, &installed, &previous).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_changed_download_is_refused_before_the_ready_slot_is_touched() {
        let dir = temp("restage");
        let store = Store::new(dir.join("state"));
        let installed = dir.join("orbweave");
        std::fs::write(&installed, b"old build").unwrap();
        let ready = dir.join(".orbweave.new");
        std::fs::write(&ready, b"ready build").unwrap();
        let download = dir.join("43.bin");
        std::fs::write(&download, b"other build").unwrap();
        let error = stage(Kind::Bin, &download, &artifact(Kind::Bin, b"newer build"), &installed, &store, 43).unwrap_err();
        assert_eq!(error.code, "hash_mismatch");
        assert_eq!(std::fs::read(&ready).unwrap(), b"ready build");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reverify_catches_a_staged_build_that_changed_or_vanished() {
        let dir = temp("reverify");
        let path = dir.join(".orbweave.new");
        std::fs::write(&path, b"verified build").unwrap();
        let mut staged = crate::state::Staged {
            build: 42,
            version: "0.4.2".into(),
            kind: Kind::Bin,
            path: path.clone(),
            ready_since: Timestamp(0),
            sha256: orbweave_sys::hash::hex(&orbweave_sys::sha256(b"verified build")),
            signer: None,
            at_start: false,
        };
        assert_eq!(reverify(&staged), Ok(()));
        std::fs::write(&path, b"replaced build").unwrap();
        assert_eq!(reverify(&staged).unwrap_err().code, "hash_mismatch");
        staged.path = dir.join("gone");
        assert_eq!(reverify(&staged).unwrap_err().code, "apply_failed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_exe_is_swapped_by_renaming_the_running_file_aside() {
        let dir = temp("exe");
        let store = Store::new(dir.join("state"));
        let installed = dir.join("orbweave.exe");
        std::fs::write(&installed, b"old exe").unwrap();
        let staging = staging_path(Kind::Exe, &installed, &store, 42);
        assert_eq!(staging, dir.join("orbweave.new.exe"));
        std::fs::write(&staging, b"new exe").unwrap();
        let previous = previous_path(Kind::Exe, &installed);
        std::fs::write(&previous, b"stale").unwrap();
        swap(Kind::Exe, &staging, &installed, &previous).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), b"new exe");
        assert_eq!(std::fs::read(&previous).unwrap(), b"old exe");
        restore(Kind::Exe, &installed, &previous).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), b"old exe");
        let missing = dir.join("missing.new.exe");
        assert!(swap(Kind::Exe, &missing, &installed, &previous).is_err());
        assert_eq!(std::fs::read(&installed).unwrap(), b"old exe");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn msiexec_runs_from_system32_by_full_path() {
        let fallback = windows::msiexec_path(None);
        assert!(fallback.ends_with(Path::new("System32").join("msiexec.exe")));
        assert!(fallback.to_string_lossy().starts_with("C:\\Windows"));
        assert_eq!(windows::msiexec_path(Some("relative")), fallback);
        let root = if cfg!(windows) { "D:\\Win" } else { "/sysroot" };
        assert_eq!(windows::msiexec_path(Some(root)), Path::new(root).join("System32").join("msiexec.exe"));
    }

    #[test]
    fn a_held_process_for_the_running_exe_test() {
        if std::env::var_os("ORBWEAVE_TEST_HOLD").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_running_exe_is_rolled_back_by_moving_it_aside() {
        let dir = temp("running");
        let installed = dir.join("orbweave.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &installed).unwrap();
        let previous = previous_path(Kind::Exe, &installed);
        std::fs::write(&previous, b"old exe").unwrap();
        let mut child = std::process::Command::new(&installed)
            .args(["--exact", "apply::tests::a_held_process_for_the_running_exe_test", "--nocapture"])
            .env("ORBWEAVE_TEST_HOLD", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let restored = restore(Kind::Exe, &installed, &previous);
        child.kill().unwrap();
        child.wait().unwrap();
        restored.unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), b"old exe");
        assert!(!previous.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn move_or_copy_replaces_the_target() {
        let dir = temp("move");
        std::fs::write(dir.join("a"), b"one").unwrap();
        std::fs::write(dir.join("b"), b"two").unwrap();
        move_or_copy(&dir.join("a"), &dir.join("b")).unwrap();
        assert_eq!(std::fs::read(dir.join("b")).unwrap(), b"one");
        assert!(!dir.join("a").exists());
        assert!(move_or_copy(&dir.join("missing"), &dir.join("c")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_zip_is_staged_checked_and_swapped() {
        use std::process::Command;
        let dir = temp("bundle");
        let store = Store::new(dir.join("state"));
        let make_bundle = |root: &Path, marker: &str| -> PathBuf {
            let app = root.join("Orbweave.app");
            let macos = app.join("Contents").join("MacOS");
            std::fs::create_dir_all(&macos).unwrap();
            std::fs::write(
                app.join("Contents").join("Info.plist"),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>orbweave</string><key>CFBundleIdentifier</key><string>page.pulkit.orbweave.test</string><key>CFBundleShortVersionString</key><string>{marker}</string></dict></plist>\n"
                ),
            )
            .unwrap();
            std::fs::copy("/usr/bin/true", macos.join("orbweave")).unwrap();
            let signed = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap();
            assert!(signed.status.success(), "{}", String::from_utf8_lossy(&signed.stderr));
            app
        };
        let installed_root = dir.join("Applications");
        std::fs::create_dir_all(&installed_root).unwrap();
        let installed = make_bundle(&installed_root, "0.4.1");
        let build_root = dir.join("build");
        std::fs::create_dir_all(&build_root).unwrap();
        let fresh = make_bundle(&build_root, "0.4.2");
        let zip = dir.join("42.app_zip");
        let zipped = Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&fresh).arg(&zip).output().unwrap();
        assert!(zipped.status.success());
        let bytes = std::fs::read(&zip).unwrap();
        let staging = stage(Kind::AppZip, &zip, &artifact(Kind::AppZip, &bytes), &installed, &store, 42).unwrap();
        assert_eq!(staging, installed_root.join(".Orbweave.app.new"));
        let previous = previous_path(Kind::AppZip, &installed);
        swap(Kind::AppZip, &staging, &installed, &previous).unwrap();
        let plist = |app: &Path| std::fs::read_to_string(app.join("Contents").join("Info.plist")).unwrap();
        assert!(plist(&installed).contains("0.4.2"));
        assert!(plist(&previous).contains("0.4.1"));
        assert!(!staging.exists());
        restore(Kind::AppZip, &installed, &previous).unwrap();
        assert!(plist(&installed).contains("0.4.1"));
        assert!(!previous.exists());

        let staging = stage(Kind::AppZip, &zip, &artifact(Kind::AppZip, &bytes), &installed, &store, 42).unwrap();
        let staged = crate::state::Staged {
            build: 42,
            version: "0.4.2".into(),
            kind: Kind::AppZip,
            path: staging.clone(),
            ready_since: Timestamp(0),
            sha256: String::new(),
            signer: None,
            at_start: false,
        };
        assert_eq!(reverify(&staged), Ok(()));
        std::fs::write(staging.join("Contents").join("MacOS").join("orbweave"), b"#!/bin/sh\n").unwrap();
        assert_eq!(reverify(&staged).unwrap_err().code, "code_signature");
        remove_path(&staging).unwrap();

        let tampered_root = dir.join("tampered");
        std::fs::create_dir_all(&tampered_root).unwrap();
        let tampered = make_bundle(&tampered_root, "0.4.3");
        std::fs::write(tampered.join("Contents").join("MacOS").join("orbweave"), b"#!/bin/sh\n").unwrap();
        let bad_zip = dir.join("43.app_zip");
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&tampered).arg(&bad_zip).status().unwrap().success());
        let bytes = std::fs::read(&bad_zip).unwrap();
        let error = stage(Kind::AppZip, &bad_zip, &artifact(Kind::AppZip, &bytes), &installed, &store, 43).unwrap_err();
        assert_eq!(error.code, "code_signature");
        assert!(!staging_path(Kind::AppZip, &installed, &store, 43).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
