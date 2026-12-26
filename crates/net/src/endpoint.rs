use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const ENDPOINT_FILE: &str = "endpoint.json";
pub const TOKEN_FILE: &str = "token";
pub const LOCK_FILE: &str = "instance.lock";
pub const IPC_PROTOCOL: u32 = 1;

const EXIT_POLL: std::time::Duration = std::time::Duration::from_millis(500);
const LOCK_ATTEMPTS: u32 = 10;
const LOCK_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub pid: u32,
    pub version: String,
    pub ipc_protocol: u32,
    pub started_ms: i64,
    pub ipc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_url: Option<String>,
}

impl EndpointInfo {
    pub fn for_current_process(ipc: String, http: Option<String>) -> Self {
        let mcp_url = http.as_ref().map(|h| format!("{}/mcp", h.trim_end_matches('/')));
        Self {
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ipc_protocol: IPC_PROTOCOL,
            started_ms: orbweave_sys::now_ms(),
            ipc,
            http,
            mcp_url,
        }
    }
}

#[derive(Debug)]
pub enum LockError {
    AlreadyRunning,
    Io(io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::AlreadyRunning => f.write_str("another instance holds the instance lock"),
            LockError::Io(e) => write!(f, "instance lock failed: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

impl From<io::Error> for LockError {
    fn from(e: io::Error) -> Self {
        LockError::Io(e)
    }
}

#[derive(Debug)]
pub struct InstanceLock {
    file: File,
    path: PathBuf,
}

impl InstanceLock {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn release(self) -> io::Result<()> {
        self.file.unlock()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDir {
    root: PathBuf,
}

fn valid_token(token: &str) -> bool {
    token.len() >= 32 && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut suffix = [0u8; 6];
    orbweave_sys::random_bytes(&mut suffix);
    let tmp = path.with_extension(format!("tmp-{}", orbweave_sys::hash::hex(&suffix)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&tmp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

const MAX_RUN_FILE: u64 = 64 * 1024;

#[cfg(unix)]
fn is_private(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    Ok(meta.is_file() && meta.uid() == crate::ipc::current_uid() && meta.mode() & 0o077 == 0)
}

#[cfg(not(unix))]
fn is_private(path: &Path) -> io::Result<bool> {
    Ok(std::fs::symlink_metadata(path)?.is_file())
}

fn read_optional(path: &Path) -> io::Result<Option<String>> {
    let mut text = String::new();
    match File::open(path).and_then(|file| file.take(MAX_RUN_FILE).read_to_string(&mut text)) {
        Ok(_) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl RunDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn default_location() -> Self {
        Self::new(orbweave_sys::paths::run_dir())
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn endpoint_file(&self) -> PathBuf {
        self.root.join(ENDPOINT_FILE)
    }

    pub fn token_file(&self) -> PathBuf {
        self.root.join(TOKEN_FILE)
    }

    pub fn lock_file(&self) -> PathBuf {
        self.root.join(LOCK_FILE)
    }

    pub fn ipc_endpoint(&self) -> String {
        crate::ipc::endpoint_name(&self.root)
    }

    #[cfg(unix)]
    pub fn ensure(&self) -> io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.root)?;
        let meta = std::fs::symlink_metadata(&self.root)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the run directory is a symbolic link"));
        }
        if meta.uid() != crate::ipc::current_uid() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the run directory is owned by another user"));
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(&self.root, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn ensure(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.root)
    }

    pub fn write_endpoint(&self, info: &EndpointInfo) -> io::Result<()> {
        self.ensure()?;
        let bytes = serde_json::to_vec_pretty(info).map_err(io::Error::other)?;
        write_private(&self.endpoint_file(), &bytes)
    }

    pub fn read_endpoint(&self) -> io::Result<Option<EndpointInfo>> {
        let Some(text) = read_optional(&self.endpoint_file())? else { return Ok(None) };
        serde_json::from_str(&text).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn live_endpoint(&self) -> io::Result<Option<EndpointInfo>> {
        let info = match self.read_endpoint() {
            Ok(Some(info)) => info,
            Ok(None) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(None),
            Err(e) => return Err(e),
        };
        if process_alive(info.pid) && self.lock_is_held()? { Ok(Some(info)) } else { Ok(None) }
    }

    pub fn remove_endpoint(&self) -> io::Result<()> {
        match std::fs::remove_file(self.endpoint_file()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn read_token(&self) -> io::Result<Option<String>> {
        self.read_secret(TOKEN_FILE)
    }

    fn read_secret(&self, name: &str) -> io::Result<Option<String>> {
        let path = self.root.join(name);
        match is_private(&path) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let text = match read_optional(&path) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(None),
            other => other?,
        };
        Ok(text.map(|t| t.trim().to_owned()).filter(|t| valid_token(t)))
    }

    pub fn load_or_create_token(&self) -> io::Result<String> {
        self.load_or_create_secret(TOKEN_FILE)
    }

    pub fn load_or_create_secret(&self, name: &str) -> io::Result<String> {
        self.ensure()?;
        match self.read_secret(name)? {
            Some(secret) => Ok(secret),
            None => self.create_secret(name),
        }
    }

    pub fn rotate_token(&self) -> io::Result<String> {
        self.ensure()?;
        self.create_secret(TOKEN_FILE)
    }

    fn create_secret(&self, name: &str) -> io::Result<String> {
        let secret = crate::auth::new_token();
        write_private(&self.root.join(name), secret.as_bytes())?;
        Ok(secret)
    }

    fn open_lock_file(&self) -> io::Result<File> {
        OpenOptions::new().read(true).write(true).create(true).truncate(false).open(self.lock_file())
    }

    pub fn acquire_lock(&self) -> Result<InstanceLock, LockError> {
        self.ensure()?;
        let file = self.open_lock_file()?;
        for attempt in 0..LOCK_ATTEMPTS {
            match file.try_lock() {
                Ok(()) => return Ok(InstanceLock { file, path: self.lock_file() }),
                Err(TryLockError::WouldBlock) if attempt + 1 < LOCK_ATTEMPTS => std::thread::sleep(LOCK_RETRY_DELAY),
                Err(TryLockError::WouldBlock) => break,
                Err(TryLockError::Error(e)) => return Err(LockError::Io(e)),
            }
        }
        Err(LockError::AlreadyRunning)
    }

    pub fn lock_is_held(&self) -> io::Result<bool> {
        let file = match OpenOptions::new().read(true).write(true).open(self.lock_file()) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        match file.try_lock() {
            Ok(()) => {
                file.unlock()?;
                Ok(false)
            }
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

#[cfg(target_os = "linux")]
pub fn wait_for_exit(pid: u32) {
    use std::ffi::{c_int, c_long, c_short, c_ulong};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    #[repr(C)]
    struct PollFd {
        fd: RawFd,
        events: c_short,
        revents: c_short,
    }
    unsafe extern "C" {
        fn syscall(number: c_long, ...) -> c_long;
        fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int;
    }
    const PIDFD_OPEN: c_long = 434;
    const POLLIN: c_short = 1;
    let opened = i32::try_from(pid).ok().map(|pid| unsafe { syscall(PIDFD_OPEN, pid, 0) });
    let Some(raw) = opened.and_then(|raw| RawFd::try_from(raw).ok()).filter(|raw| *raw >= 0) else {
        return watch_until_exit(pid);
    };
    let process = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut watched = PollFd { fd: process.as_raw_fd(), events: POLLIN, revents: 0 };
    while watched.revents & POLLIN == 0 {
        if unsafe { poll(&mut watched, 1, -1) } < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return watch_until_exit(pid);
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn wait_for_exit(pid: u32) {
    watch_until_exit(pid);
}

fn watch_until_exit(pid: u32) {
    while process_alive(pid) {
        std::thread::sleep(EXIT_POLL);
    }
}

#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    const EPERM: i32 = 1;
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid <= 0 {
        return false;
    }
    if unsafe { kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(EPERM)
}

#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;
    if pid == 0 {
        return false;
    }
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
    }
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) };
    ok != 0 && code == STILL_ACTIVE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_run_dir(tag: &str) -> RunDir {
        RunDir::new(std::env::temp_dir().join(format!("ow-net-{tag}-{}", orbweave_sys::random_u64())).join("run"))
    }

    fn cleanup(dir: &RunDir) {
        let _ = std::fs::remove_dir_all(dir.path().parent().unwrap());
    }

    #[test]
    fn endpoint_round_trip_and_removal() {
        let dir = temp_run_dir("endpoint");
        assert_eq!(dir.read_endpoint().unwrap(), None);
        let info = EndpointInfo::for_current_process(dir.ipc_endpoint(), Some("http://127.0.0.1:5555".into()));
        assert_eq!(info.mcp_url.as_deref(), Some("http://127.0.0.1:5555/mcp"));
        dir.write_endpoint(&info).unwrap();
        assert_eq!(dir.read_endpoint().unwrap(), Some(info.clone()));
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.endpoint_file()).unwrap()).unwrap();
        assert_eq!(json["ipc_protocol"], 1);
        assert_eq!(json["pid"], std::process::id());
        dir.remove_endpoint().unwrap();
        dir.remove_endpoint().unwrap();
        assert_eq!(dir.read_endpoint().unwrap(), None);
        cleanup(&dir);
    }

    #[test]
    fn endpoint_without_http_omits_urls() {
        let info = EndpointInfo::for_current_process("/tmp/x.sock".into(), None);
        let json = serde_json::to_value(&info).unwrap();
        assert!(json.get("http").is_none());
        assert!(json.get("mcp_url").is_none());
        let parsed: EndpointInfo = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, info);
    }

    #[test]
    fn live_endpoint_requires_running_pid_and_held_lock() {
        let dir = temp_run_dir("live");
        let info = EndpointInfo::for_current_process(dir.ipc_endpoint(), None);
        dir.write_endpoint(&info).unwrap();
        assert_eq!(dir.live_endpoint().unwrap(), None);
        let lock = dir.acquire_lock().unwrap();
        assert_eq!(dir.live_endpoint().unwrap(), Some(info.clone()));
        let stale = EndpointInfo { pid: u32::MAX - 1, ..info };
        dir.write_endpoint(&stale).unwrap();
        assert_eq!(dir.live_endpoint().unwrap(), None);
        std::fs::write(dir.endpoint_file(), b"{not json").unwrap();
        assert_eq!(dir.live_endpoint().unwrap(), None);
        drop(lock);
        cleanup(&dir);
    }

    #[test]
    fn instance_lock_is_exclusive_until_dropped() {
        let dir = temp_run_dir("lock");
        assert!(!dir.lock_is_held().unwrap());
        let lock = dir.acquire_lock().unwrap();
        assert!(dir.lock_is_held().unwrap());
        assert!(matches!(dir.acquire_lock(), Err(LockError::AlreadyRunning)));
        drop(lock);
        assert!(!dir.lock_is_held().unwrap());
        let again = dir.acquire_lock().unwrap();
        again.release().unwrap();
        cleanup(&dir);
    }

    #[test]
    fn liveness_probes_do_not_make_startup_think_another_instance_runs() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = temp_run_dir("probe");
        drop(dir.acquire_lock().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let probe_dir = dir.clone();
        let probe_stop = Arc::clone(&stop);
        let prober = std::thread::spawn(move || {
            while !probe_stop.load(Ordering::SeqCst) {
                let _ = probe_dir.lock_is_held();
            }
        });
        for _ in 0..300 {
            drop(dir.acquire_lock().expect("no other instance is running"));
        }
        stop.store(true, Ordering::SeqCst);
        prober.join().unwrap();
        cleanup(&dir);
    }

    #[test]
    fn token_is_created_once_and_rotates() {
        let dir = temp_run_dir("token");
        assert_eq!(dir.read_token().unwrap(), None);
        let first = dir.load_or_create_token().unwrap();
        assert_eq!(first.len(), 43);
        assert_eq!(dir.load_or_create_token().unwrap(), first);
        let rotated = dir.rotate_token().unwrap();
        assert_ne!(rotated, first);
        assert_eq!(dir.read_token().unwrap(), Some(rotated));
        std::fs::write(dir.token_file(), b"short").unwrap();
        assert_eq!(dir.read_token().unwrap(), None);
        cleanup(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_files_and_dirs_have_owner_only_modes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_run_dir("modes");
        dir.load_or_create_token().unwrap();
        dir.write_endpoint(&EndpointInfo::for_current_process("x".into(), None)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir.path()), 0o700);
        assert_eq!(mode(&dir.token_file()), 0o600);
        assert_eq!(mode(&dir.endpoint_file()), 0o600);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        dir.ensure().unwrap();
        assert_eq!(mode(dir.path()), 0o700);
        cleanup(&dir);
    }

    #[test]
    fn process_liveness() {
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
        assert!(!process_alive(u32::MAX - 1));
    }

    #[cfg(unix)]
    #[test]
    fn waiting_ends_when_the_process_does() {
        let mut child = std::process::Command::new("sleep").arg("0.2").spawn().unwrap();
        let reaper = std::thread::spawn({
            let pid = child.id();
            move || wait_for_exit(pid)
        });
        assert!(child.wait().unwrap().success());
        reaper.join().unwrap();
        wait_for_exit(u32::MAX - 1);
    }
}
