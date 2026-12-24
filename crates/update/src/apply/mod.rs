use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::{Artifact, Kind};
use crate::state::{ErrorInfo, Staged, Store};
use crate::time::Timestamp;

pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod windows;

pub const MAX_UNHEALTHY_LAUNCHES: u32 = 2;
pub const HISTORY_LEN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub from_build: u64,
    pub from_version: String,
    pub to_build: u64,
    pub to_version: String,
    pub layout: Kind,
    pub installed_path: PathBuf,
    pub previous_path: PathBuf,
    pub started_at: Timestamp,
    pub launches: u32,
    pub healthy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guard {
    Continue,
    CountLaunch(Transaction),
    RollBack(Transaction),
}

pub fn guard(transaction: Option<Transaction>) -> Guard {
    let Some(mut transaction) = transaction else { return Guard::Continue };
    if transaction.healthy {
        return Guard::Continue;
    }
    transaction.launches += 1;
    if transaction.launches > MAX_UNHEALTHY_LAUNCHES { Guard::RollBack(transaction) } else { Guard::CountLaunch(transaction) }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "orbweave".into())
}

fn sibling(installed: &Path, name: String) -> PathBuf {
    installed.parent().map(|p| p.join(&name)).unwrap_or_else(|| PathBuf::from(name))
}

pub fn staging_path(kind: Kind, installed: &Path, store: &Store, build: u64) -> PathBuf {
    match kind {
        Kind::AppZip => sibling(installed, format!(".{}.new", file_name(installed))),
        Kind::Msi => store.dir.join("staged").join(format!("{build}.msi")),
        Kind::Exe => sibling(installed, "orbweave.new.exe".into()),
        Kind::Bin => sibling(installed, ".orbweave.new".into()),
    }
}

pub fn previous_path(kind: Kind, installed: &Path, store: &Store) -> PathBuf {
    match kind {
        Kind::AppZip => sibling(installed, format!(".{}.previous", file_name(installed))),
        Kind::Msi => store.dir.join("previous.msi"),
        Kind::Exe => sibling(installed, "orbweave.previous.exe".into()),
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
    remove_path(&staging).map_err(|e| apply_failed("could not clear the staging slot", e))?;
    if let Some(parent) = staging.parent() {
        std::fs::create_dir_all(parent).map_err(|e| apply_failed("could not create the staging folder", e))?;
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
            linux::make_executable(&staging).map_err(|e| apply_failed("could not mark the new build executable", e))?;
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
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let temp = to.with_extension("copying");
    std::fs::copy(from, &temp).map_err(|e| apply_failed("could not copy the download", e))?;
    std::fs::File::open(&temp).and_then(|f| f.sync_all()).map_err(|e| apply_failed("could not flush the copy", e))?;
    std::fs::rename(&temp, to).map_err(|e| apply_failed("could not move the copy into place", e))?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

pub fn swap(kind: Kind, staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    remove_path(previous).map_err(|e| apply_failed("could not remove the older previous copy", e))?;
    match kind {
        Kind::AppZip => {
            #[cfg(target_os = "macos")]
            {
                macos::swap_bundle(staging, installed, previous)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(apply_failed("app bundles", "only macOS installs app bundles"))
            }
        }
        Kind::Exe => windows::swap_exe(staging, installed, previous),
        Kind::Bin => linux::swap_bin(staging, installed, previous),
        Kind::Msi => Err(apply_failed("msi", "MSI installs are applied by the helper process")),
    }
}

pub fn restore(kind: Kind, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    if std::fs::symlink_metadata(previous).is_err() {
        return Err(apply_failed("rollback", "the previous copy is gone"));
    }
    match kind {
        Kind::AppZip => {
            #[cfg(target_os = "macos")]
            {
                macos::restore_bundle(installed, previous)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(apply_failed("app bundles", "only macOS installs app bundles"))
            }
        }
        Kind::Exe => windows::restore_exe(installed, previous),
        Kind::Bin => orbweave_sys::fsx::replace(previous, installed).map_err(|e| apply_failed("could not restore the previous build", e)),
        Kind::Msi => Err(apply_failed("msi", "MSI rollbacks are applied by the helper process")),
    }
}

pub fn read_transaction(store: &Store) -> Option<Transaction> {
    let bytes = std::fs::read(store.transaction_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_transaction(store: &Store, transaction: &Transaction) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(transaction).map_err(io::Error::other)?;
    orbweave_sys::paths::write_atomic(&store.transaction_path(), &bytes)
}

pub fn read_history(store: &Store) -> Vec<Transaction> {
    std::fs::read(store.history_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn finish_transaction(store: &Store, mut transaction: Transaction, healthy: bool) -> io::Result<()> {
    transaction.healthy = healthy;
    let mut history = read_history(store);
    history.push(transaction);
    if history.len() > HISTORY_LEN {
        let extra = history.len() - HISTORY_LEN;
        history.drain(..extra);
    }
    let bytes = serde_json::to_vec_pretty(&history).map_err(io::Error::other)?;
    orbweave_sys::paths::write_atomic(&store.history_path(), &bytes)?;
    match std::fs::remove_file(store.transaction_path()) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn mark_healthy(store: &Store) -> io::Result<bool> {
    match read_transaction(store) {
        Some(transaction) if !transaction.healthy => finish_transaction(store, transaction, true).map(|_| true),
        _ => Ok(false),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EarlyGuard {
    Continue,
    RolledBack { to_version: String, to_build: u64, blocked: u64 },
    RollbackFailed(ErrorInfo),
}

pub fn early_guard(store: &Store) -> EarlyGuard {
    match guard(read_transaction(store)) {
        Guard::Continue => EarlyGuard::Continue,
        Guard::CountLaunch(transaction) => {
            let _ = write_transaction(store, &transaction);
            EarlyGuard::Continue
        }
        Guard::RollBack(transaction) => roll_back(store, transaction),
    }
}

pub fn roll_back(store: &Store, transaction: Transaction) -> EarlyGuard {
    let result = match transaction.layout {
        Kind::Msi => windows::spawn_msi_helper(store, &transaction.previous_path, true),
        layout => restore(layout, &transaction.installed_path, &transaction.previous_path),
    };
    if let Err(e) = result {
        return EarlyGuard::RollbackFailed(e);
    }
    let mut state = store.load();
    state.block(transaction.to_build);
    if state.staged.as_ref().is_some_and(|s| s.build == transaction.to_build) {
        state.staged = None;
    }
    let _ = store.save(&state);
    let blocked = transaction.to_build;
    let to_version = transaction.from_version.clone();
    let to_build = transaction.from_build;
    let _ = finish_transaction(store, transaction, false);
    EarlyGuard::RolledBack { to_version, to_build, blocked }
}

pub fn relaunch(installed: &Path, kind: Kind, after_pid: u32, rolled_back: bool) -> Result<(), ErrorInfo> {
    let mut args: Vec<String> = vec!["--after-update".into(), after_pid.to_string()];
    if rolled_back {
        args.push("--update-rolled-back".into());
    }
    #[cfg(target_os = "macos")]
    if kind == Kind::AppZip {
        return macos::relaunch(installed, &args);
    }
    #[cfg(windows)]
    {
        let _ = kind;
        windows::relaunch(installed, &args)
    }
    #[cfg(unix)]
    {
        let _ = kind;
        linux::relaunch(installed, &args)
    }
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

    fn transaction(store: &Store, installed: &Path, kind: Kind) -> Transaction {
        Transaction {
            from_build: 41,
            from_version: "0.4.1".into(),
            to_build: 42,
            to_version: "0.4.2".into(),
            layout: kind,
            installed_path: installed.to_path_buf(),
            previous_path: previous_path(kind, installed, store),
            started_at: Timestamp(1_798_106_400),
            launches: 0,
            healthy: false,
        }
    }

    #[test]
    fn the_guard_counts_launches_then_rolls_back() {
        let dir = temp("guard");
        let store = Store::new(dir.join("state"));
        let fresh = transaction(&store, &dir.join("orbweave"), Kind::Bin);
        assert_eq!(guard(None), Guard::Continue);
        assert_eq!(guard(Some(Transaction { healthy: true, ..fresh.clone() })), Guard::Continue);
        let Guard::CountLaunch(first) = guard(Some(fresh.clone())) else { panic!() };
        assert_eq!(first.launches, 1);
        let Guard::CountLaunch(second) = guard(Some(first)) else { panic!() };
        assert_eq!(second.launches, 2);
        assert!(matches!(guard(Some(second)), Guard::RollBack(t) if t.launches == 3));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn slots_sit_next_to_the_install() {
        let store = Store::new("/data/orbweave/update");
        let app = Path::new("/Applications/Orbweave.app");
        assert_eq!(staging_path(Kind::AppZip, app, &store, 42), PathBuf::from("/Applications/.Orbweave.app.new"));
        assert_eq!(previous_path(Kind::AppZip, app, &store), PathBuf::from("/Applications/.Orbweave.app.previous"));
        let bin = Path::new("/home/me/.local/bin/orbweave");
        assert_eq!(staging_path(Kind::Bin, bin, &store, 42), PathBuf::from("/home/me/.local/bin/.orbweave.new"));
        assert_eq!(previous_path(Kind::Bin, bin, &store), PathBuf::from("/home/me/.local/bin/.orbweave.previous"));
        assert_eq!(staging_path(Kind::Msi, bin, &store, 42), PathBuf::from("/data/orbweave/update/staged/42.msi"));
        assert_eq!(previous_path(Kind::Msi, bin, &store), PathBuf::from("/data/orbweave/update/previous.msi"));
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
        let previous = previous_path(Kind::Bin, &installed, &store);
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
        let previous = previous_path(Kind::Exe, &installed, &store);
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
    fn msi_files_rotate_and_the_helper_gets_its_arguments() {
        let dir = temp("msi");
        let store = Store::new(dir.join("state"));
        std::fs::create_dir_all(&store.dir).unwrap();
        let first = dir.join("41.msi");
        std::fs::write(&first, b"msi 41").unwrap();
        let current = windows::rotate_msi(&store, &first).unwrap();
        assert_eq!(current, windows::current_msi(&store));
        let second = dir.join("42.msi");
        std::fs::write(&second, b"msi 42").unwrap();
        windows::rotate_msi(&store, &second).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"msi 42");
        assert_eq!(std::fs::read(previous_path(Kind::Msi, &current, &store)).unwrap(), b"msi 41");
        let msi = Path::new("C:/data/current.msi");
        assert_eq!(
            windows::helper_args(7, msi, true),
            ["update", "finish", "--wait-pid", "7", "--msi", "C:/data/current.msi", "--relaunch"]
        );
        assert_eq!(windows::helper_args(7, msi, false).len(), 6);
        assert_eq!(windows::msiexec_args(msi), ["/i", "C:/data/current.msi", "/qn", "/norestart"]);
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
        let store = Store::new(dir.join("state"));
        let installed = dir.join("orbweave.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &installed).unwrap();
        let previous = previous_path(Kind::Exe, &installed, &store);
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

    #[test]
    fn history_keeps_the_last_ten() {
        let dir = temp("history");
        let store = Store::new(dir.join("state"));
        std::fs::create_dir_all(&store.dir).unwrap();
        let base = transaction(&store, &dir.join("orbweave"), Kind::Bin);
        for build in 0..12 {
            let t = Transaction { to_build: build, ..base.clone() };
            write_transaction(&store, &t).unwrap();
            assert_eq!(read_transaction(&store), Some(t.clone()));
            finish_transaction(&store, t, build % 2 == 0).unwrap();
            assert_eq!(read_transaction(&store), None);
        }
        let history = read_history(&store);
        assert_eq!(history.len(), HISTORY_LEN);
        assert_eq!(history.first().unwrap().to_build, 2);
        assert_eq!(history.last().unwrap().to_build, 11);
        assert!(history[0].healthy && !history[1].healthy);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mark_healthy_closes_an_open_transaction_once() {
        let dir = temp("healthy");
        let store = Store::new(dir.join("state"));
        std::fs::create_dir_all(&store.dir).unwrap();
        assert!(!mark_healthy(&store).unwrap());
        write_transaction(&store, &transaction(&store, &dir.join("orbweave"), Kind::Bin)).unwrap();
        assert!(mark_healthy(&store).unwrap());
        assert!(!mark_healthy(&store).unwrap());
        assert!(read_history(&store)[0].healthy);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_early_guard_rolls_back_after_three_bad_launches() {
        let dir = temp("early");
        let store = Store::new(dir.join("state"));
        std::fs::create_dir_all(&store.dir).unwrap();
        let installed = dir.join("orbweave");
        std::fs::write(&installed, b"broken new build").unwrap();
        let t = transaction(&store, &installed, Kind::Bin);
        std::fs::write(&t.previous_path, b"good old build").unwrap();
        let mut state = store.load();
        state.staged = Some(crate::state::Staged {
            build: 42,
            version: "0.4.2".into(),
            kind: Kind::Bin,
            path: dir.join(".orbweave.new"),
            ready_since: Timestamp(0),
            sha256: String::new(),
            signer: None,
        });
        store.save(&state).unwrap();
        write_transaction(&store, &t).unwrap();
        assert_eq!(early_guard(&store), EarlyGuard::Continue);
        assert_eq!(early_guard(&store), EarlyGuard::Continue);
        assert_eq!(read_transaction(&store).unwrap().launches, 2);
        assert_eq!(early_guard(&store), EarlyGuard::RolledBack { to_version: "0.4.1".into(), to_build: 41, blocked: 42 });
        assert_eq!(std::fs::read(&installed).unwrap(), b"good old build");
        assert_eq!(read_transaction(&store), None);
        let state = store.load();
        assert_eq!(state.blocked_builds, vec![42]);
        assert_eq!(state.staged, None);
        assert!(!read_history(&store)[0].healthy);
        assert_eq!(early_guard(&store), EarlyGuard::Continue);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_previous_copy_fails_the_rollback() {
        let dir = temp("nofallback");
        let store = Store::new(dir.join("state"));
        std::fs::create_dir_all(&store.dir).unwrap();
        let t = Transaction { launches: 2, ..transaction(&store, &dir.join("orbweave"), Kind::Bin) };
        write_transaction(&store, &t).unwrap();
        assert!(matches!(early_guard(&store), EarlyGuard::RollbackFailed(e) if e.code == "apply_failed"));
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
        let previous = previous_path(Kind::AppZip, &installed, &store);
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
