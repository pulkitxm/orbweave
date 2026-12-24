use std::io;
use std::path::{Path, PathBuf};

use crate::state::{ErrorInfo, Store};

pub const MSIEXEC_OK: [i32; 2] = [0, 3010];

fn failed(what: &str, error: impl std::fmt::Display) -> ErrorInfo {
    ErrorInfo::new("apply_failed", format!("{what}: {error}"))
}

pub fn swap_exe(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    std::fs::rename(installed, previous).map_err(|e| failed("could not move the running build aside", e))?;
    if let Err(e) = orbweave_sys::fsx::replace(staging, installed) {
        let _ = std::fs::rename(previous, installed);
        return Err(failed("could not move the new build into place", e));
    }
    Ok(())
}

pub fn helper_path(store: &Store) -> PathBuf {
    store.dir.join("helper").join(if cfg!(windows) { "orbweave.exe" } else { "orbweave" })
}

pub fn current_msi(store: &Store) -> PathBuf {
    store.dir.join("current.msi")
}

pub fn helper_args(wait_pid: u32, msi: &Path, relaunch: bool) -> Vec<String> {
    let mut args = vec![
        "update".into(),
        "finish".into(),
        "--wait-pid".into(),
        wait_pid.to_string(),
        "--msi".into(),
        msi.to_string_lossy().into_owned(),
    ];
    if relaunch {
        args.push("--relaunch".into());
    }
    args
}

pub fn msiexec_args(msi: &Path) -> Vec<String> {
    vec!["/i".into(), msi.to_string_lossy().into_owned(), "/qn".into(), "/norestart".into()]
}

pub fn rotate_msi(store: &Store, staged: &Path) -> io::Result<PathBuf> {
    let current = current_msi(store);
    let previous = store.dir.join("previous.msi");
    if current.exists() {
        orbweave_sys::fsx::replace(&current, &previous)?;
    }
    std::fs::copy(staged, &current)?;
    Ok(current)
}

pub fn spawn_msi_helper(store: &Store, msi: &Path, relaunch: bool) -> Result<(), ErrorInfo> {
    let own = std::env::current_exe().map_err(|e| failed("could not find the running executable", e))?;
    let helper = helper_path(store);
    if let Some(dir) = helper.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed("could not create the helper folder", e))?;
    }
    std::fs::copy(&own, &helper).map_err(|e| failed("could not copy the update helper", e))?;
    let mut command = std::process::Command::new(&helper);
    command.args(helper_args(orbweave_sys::process::current_pid(), msi, relaunch));
    detach(&mut command);
    command.spawn().map(|_| ()).map_err(|e| failed("could not start the update helper", e))
}

#[cfg(windows)]
fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(windows))]
fn detach(command: &mut std::process::Command) {
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
}

#[cfg(windows)]
pub fn relaunch(installed: &Path, args: &[String]) -> Result<(), ErrorInfo> {
    let mut command = std::process::Command::new(installed);
    command.args(args);
    detach(&mut command);
    command.spawn().map(|_| ()).map_err(|e| failed("could not relaunch", e))
}

pub fn wait_for_exit(pid: u32, timeout: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    while orbweave_sys::process::alive(pid) {
        if started.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    true
}

pub fn finish_msi(wait_pid: u32, msi: &Path) -> Result<(), ErrorInfo> {
    if !wait_for_exit(wait_pid, std::time::Duration::from_secs(120)) {
        return Err(failed("msi", format!("process {wait_pid} did not exit")));
    }
    let status = std::process::Command::new("msiexec").args(msiexec_args(msi)).status().map_err(|e| failed("could not run msiexec", e))?;
    match status.code() {
        Some(code) if MSIEXEC_OK.contains(&code) => Ok(()),
        other => Err(failed("msiexec", format!("exited with {other:?}"))),
    }
}
