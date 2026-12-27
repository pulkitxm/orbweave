use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::preflight::Preflight;
use super::{EarlyGuard, Ledger, apply_failed, exists, file_failed};
use crate::disk;
use crate::manifest::Kind;
use crate::state::{ErrorInfo, Store};

pub const EXIT_WAIT: Duration = Duration::from_secs(120);
const RETRIES: u32 = 20;
const RETRY_DELAY: Duration = Duration::from_millis(100);

pub fn failed_path(installed: &Path) -> PathBuf {
    installed.with_file_name("orbweave.failed.exe")
}

fn in_use(error: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    error.kind() == io::ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION))
}

fn retry<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match step() {
            Err(e) if in_use(&e) && attempt < RETRIES && cfg!(windows) => {
                attempt += 1;
                std::thread::sleep(RETRY_DELAY);
            }
            other => return other,
        }
    }
}

fn put_back(copy: &Path, installed: &Path) -> io::Result<()> {
    retry(|| std::fs::rename(copy, installed)).or_else(|_| disk::copy(copy, installed))
}

pub fn swap_exe(staging: &Path, installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    let _ = super::remove_path(&failed_path(installed));
    if !exists(staging) {
        return Err(apply_failed("could not move the new build into place", "the staged build is gone"));
    }
    retry(|| std::fs::rename(installed, previous)).map_err(|e| file_failed("could not move the running build aside", &e))?;
    if let Err(e) = retry(|| orbweave_sys::fsx::replace(staging, installed)) {
        put_back(previous, installed).map_err(|e| file_failed("could not put the running build back", &e))?;
        return Err(file_failed("could not move the new build into place", &e));
    }
    Ok(())
}

pub fn restore_exe(installed: &Path, previous: &Path) -> Result<(), ErrorInfo> {
    let failed = failed_path(installed);
    super::remove_path(&failed).map_err(|e| file_failed("could not clear the failed build slot", &e))?;
    if exists(installed) {
        retry(|| std::fs::rename(installed, &failed)).map_err(|e| file_failed("could not move the failed build aside", &e))?;
    }
    if let Err(e) = put_back(previous, installed) {
        let _ = put_back(&failed, installed);
        return Err(file_failed("could not restore the previous build", &e));
    }
    let _ = super::remove_path(&failed);
    Ok(())
}

pub fn helper_path(store: &Store) -> PathBuf {
    store.dir.join("helper").join(if cfg!(windows) { "orbweave.exe" } else { "orbweave" })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub wait_pid: u32,
    pub msi: PathBuf,
    pub sha256: String,
    pub installed: PathBuf,
    pub relaunch: bool,
    pub args: Vec<String>,
}

impl Finish {
    pub fn words(&self) -> Vec<String> {
        let mut words: Vec<String> = ["update", "finish", "--wait-pid"].map(String::from).to_vec();
        words.push(self.wait_pid.to_string());
        words.extend(["--msi".into(), self.msi.to_string_lossy().into_owned()]);
        words.extend(["--sha256".into(), self.sha256.clone()]);
        words.extend(["--installed".into(), self.installed.to_string_lossy().into_owned()]);
        if self.relaunch {
            words.push("--relaunch".into());
        }
        words.push("--".into());
        words.extend(self.args.iter().cloned());
        words
    }

    pub fn parse(words: &[String]) -> Option<Result<Finish, String>> {
        let rest = words.strip_prefix(&["update".to_string(), "finish".to_string()])?;
        Some(Finish::parse_flags(rest))
    }

    fn parse_flags(words: &[String]) -> Result<Finish, String> {
        let (mut wait_pid, mut msi, mut sha256, mut installed, mut relaunch) = (None, None, None, None, false);
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let mut value = || words.next().cloned().ok_or_else(|| format!("{word} expects a value"));
            match word.as_str() {
                "--wait-pid" => wait_pid = value()?.parse::<u32>().ok(),
                "--msi" => msi = Some(PathBuf::from(value()?)),
                "--sha256" => sha256 = Some(value()?),
                "--installed" => installed = Some(PathBuf::from(value()?)),
                "--relaunch" => relaunch = true,
                "--" => break,
                other => return Err(format!("unknown update finish flag {other}")),
            }
        }
        match (wait_pid, msi, sha256, installed) {
            (Some(wait_pid), Some(msi), Some(sha256), Some(installed)) => {
                Ok(Finish { wait_pid, msi, sha256, installed, relaunch, args: words.cloned().collect() })
            }
            _ => Err("update finish expects --wait-pid, --msi, --sha256 and --installed".into()),
        }
    }
}

pub fn msiexec_path(system_root: Option<&str>) -> PathBuf {
    let root = system_root.filter(|r| Path::new(r).is_absolute()).unwrap_or("C:\\Windows");
    Path::new(root).join("System32").join("msiexec.exe")
}

pub fn msiexec_args(msi: &Path) -> Vec<String> {
    vec!["/i".into(), msi.to_string_lossy().into_owned(), "/qn".into(), "/norestart".into()]
}

pub fn run_msiexec(msi: &Path) -> io::Result<Option<i32>> {
    let program = msiexec_path(std::env::var("SystemRoot").ok().as_deref());
    std::process::Command::new(program).args(msiexec_args(msi)).status().map(|status| status.code())
}

pub fn spawn_msi_helper(store: &Store, finish: &Finish, previous: &Path) -> Result<(), ErrorInfo> {
    disk::copy(&finish.installed, previous).map_err(|e| file_failed("could not keep the previous build", &e))?;
    start_msi_helper(store, finish).inspect_err(|_| {
        let _ = super::remove_path(previous);
    })
}

fn start_msi_helper(store: &Store, finish: &Finish) -> Result<(), ErrorInfo> {
    let helper = helper_path(store);
    if let Some(dir) = helper.parent() {
        std::fs::create_dir_all(dir).map_err(|e| file_failed("could not create the helper folder", &e))?;
    }
    disk::copy(&finish.installed, &helper).map_err(|e| file_failed("could not copy the update helper", &e))?;
    let mut command = std::process::Command::new(&helper);
    command.args(finish.words());
    super::detach(&mut command);
    command.spawn().map(|_| ()).map_err(|e| file_failed("could not start the update helper", &e))
}

#[cfg(windows)]
pub fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    let started = std::time::Instant::now();
    while orbweave_sys::process::alive(pid) {
        if started.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsiResult {
    Installed,
    TryLater,
    Failed,
}

pub fn msi_result(code: Option<i32>) -> MsiResult {
    match code {
        Some(0 | 3010) => MsiResult::Installed,
        Some(1618) | None => MsiResult::TryLater,
        Some(_) => MsiResult::Failed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Finished {
    pub start: bool,
    pub rolled_back: bool,
}

pub fn start_after_failure(finish: &Finish) -> bool {
    finish.relaunch && exists(&finish.installed) && !orbweave_sys::process::alive(finish.wait_pid)
}

pub fn finish_msi(
    finish: &Finish,
    wait: Duration,
    install: &dyn Fn(&Path) -> io::Result<Option<i32>>,
    starts: Preflight,
) -> Result<Finished, ErrorInfo> {
    let ledger = Ledger::new(&finish.installed);
    let _lock = ledger.lock(super::LOCK_WAIT).map_err(|e| apply_failed("msi", e))?;
    let _ = super::remove_path(&ledger.relaunch_path());
    let transaction = super::read_transaction(&ledger).ok_or_else(|| apply_failed("msi", "no update was started"))?;
    if !wait_for_exit(finish.wait_pid, wait) {
        super::drop_transaction(&ledger, &transaction);
        return Err(apply_failed("msi", format!("process {} did not exit", finish.wait_pid)));
    }
    let intact = orbweave_sys::hash::sha256_file(&finish.msi).is_ok_and(|digest| orbweave_sys::hash::hex(&digest) == finish.sha256);
    let result = if intact { install(&finish.msi).map_or(MsiResult::TryLater, msi_result) } else { MsiResult::TryLater };
    if !exists(&finish.installed) && exists(&transaction.previous_path) {
        put_back(&transaction.previous_path, &finish.installed).map_err(|e| file_failed("could not put the previous build back", &e))?;
    }
    let mut rolled_back = false;
    match result {
        MsiResult::Installed => {
            if starts(Kind::Exe, &finish.installed, &finish.args).is_err_and(|e| e.code == "wont_start") {
                rolled_back = matches!(super::roll_back(&ledger, transaction), EarlyGuard::RolledBack { .. });
            }
        }
        MsiResult::TryLater => super::drop_transaction(&ledger, &transaction),
        MsiResult::Failed => {
            let _ = super::finish_transaction(&ledger, transaction, false);
        }
    }
    let _ = super::remove_path(&finish.msi);
    let asked = exists(&ledger.relaunch_path());
    let _ = super::remove_path(&ledger.relaunch_path());
    Ok(Finished { start: finish.relaunch || asked, rolled_back })
}
