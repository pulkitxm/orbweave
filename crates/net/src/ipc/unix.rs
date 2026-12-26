use std::ffi::c_int;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

unsafe extern "C" {
    fn geteuid() -> u32;
}

#[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
unsafe extern "C" {
    fn getpeereid(fd: c_int, euid: *mut u32, egid: *mut u32) -> c_int;
}

#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe extern "C" {
    fn getsockopt(fd: c_int, level: c_int, name: c_int, value: *mut std::ffi::c_void, len: *mut u32) -> c_int;
}

pub fn current_uid() -> u32 {
    unsafe { geteuid() }
}

pub struct IpcListener {
    inner: UnixListener,
    path: PathBuf,
}

impl IpcListener {
    pub fn bind(name: &str) -> io::Result<IpcListener> {
        let path = PathBuf::from(name);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a non-socket file is in the way of the IPC endpoint"));
            }
            if UnixStream::connect(&path).is_ok() {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "another process is serving this IPC endpoint"));
            }
            std::fs::remove_file(&path)?;
        }
        let inner = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(IpcListener { inner, path })
    }

    pub fn accept(&self) -> io::Result<IpcStream> {
        let (stream, _) = self.inner.accept()?;
        Ok(IpcStream { inner: stream })
    }

    pub fn name(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for IpcListener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Debug)]
pub struct IpcStream {
    inner: UnixStream,
}

impl IpcStream {
    pub fn connect(name: &str) -> io::Result<IpcStream> {
        let stream = IpcStream { inner: UnixStream::connect(name)? };
        if !stream.peer_is_current_user()? {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "another user serves this IPC endpoint"));
        }
        Ok(stream)
    }

    pub fn try_clone(&self) -> io::Result<IpcStream> {
        Ok(IpcStream { inner: self.inner.try_clone()? })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.inner.set_read_timeout(timeout)
    }

    pub fn shutdown_write(&self) -> io::Result<()> {
        self.inner.shutdown(Shutdown::Write)
    }

    pub fn shutdown(&self) -> io::Result<()> {
        self.inner.shutdown(Shutdown::Both)
    }

    pub fn peer_uid(&self) -> io::Result<u32> {
        peer_uid(self.inner.as_raw_fd())
    }

    pub fn peer_is_current_user(&self) -> io::Result<bool> {
        Ok(self.peer_uid()? == current_uid())
    }
}

#[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
fn peer_uid(fd: c_int) -> io::Result<u32> {
    let mut uid = 0u32;
    let mut gid = 0u32;
    let rc = unsafe { getpeereid(fd, &mut uid, &mut gid) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(fd: c_int) -> io::Result<u32> {
    #[repr(C)]
    struct Credentials {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    const SOL_SOCKET: c_int = if cfg!(any(target_arch = "mips", target_arch = "mips64", target_arch = "sparc64")) { 0xffff } else { 1 };
    const SO_PEERCRED: c_int = if cfg!(any(target_arch = "mips", target_arch = "mips64")) {
        18
    } else if cfg!(any(target_arch = "powerpc", target_arch = "powerpc64")) {
        21
    } else if cfg!(target_arch = "sparc64") {
        0x40
    } else {
        17
    };
    let mut credentials = Credentials { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<Credentials>() as u32;
    let rc = unsafe { getsockopt(fd, SOL_SOCKET, SO_PEERCRED, (&raw mut credentials).cast(), &mut len) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(credentials.uid)
}

#[cfg(not(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "linux",
    target_os = "android"
)))]
fn peer_uid(_fd: c_int) -> io::Result<u32> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "peer credentials are not available on this platform"))
}

impl Read for IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Write for IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Read for &IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&self.inner).read(buf)
    }
}

impl Write for &IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.inner).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.inner).flush()
    }
}
