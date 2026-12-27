use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Writable,
    ReadOnly,
    Denied,
    Missing,
}

#[cfg(unix)]
const EROFS: i32 = 30;
#[cfg(unix)]
const EACCES: i32 = 13;
#[cfg(unix)]
const EPERM: i32 = 1;
#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;
#[cfg(windows)]
const ERROR_WRITE_PROTECT: i32 = 19;

fn classify(error: &io::Error) -> Access {
    let code = error.raw_os_error();
    #[cfg(unix)]
    {
        if code == Some(EROFS) {
            return Access::ReadOnly;
        }
        if code == Some(EACCES) || code == Some(EPERM) {
            return Access::Denied;
        }
    }
    #[cfg(windows)]
    {
        if code == Some(ERROR_WRITE_PROTECT) {
            return Access::ReadOnly;
        }
        if code == Some(ERROR_ACCESS_DENIED) {
            return Access::Denied;
        }
    }
    if error.kind() == io::ErrorKind::NotFound {
        return Access::Missing;
    }
    match error.kind() {
        io::ErrorKind::ReadOnlyFilesystem => Access::ReadOnly,
        io::ErrorKind::PermissionDenied => Access::Denied,
        _ => Access::Denied,
    }
}

pub fn probe_dir(dir: &Path) -> Access {
    let probe = dir.join(format!(".orbweave-write-probe-{}", crate::hash::hex(&crate::random_u64().to_le_bytes())));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            Access::Writable
        }
        Err(e) => classify(&e),
    }
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(windows)]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path has a NUL byte"))
}

#[cfg(target_vendor = "apple")]
pub fn swap(a: &Path, b: &Path) -> io::Result<()> {
    unsafe extern "C" {
        fn renamex_np(from: *const std::ffi::c_char, to: *const std::ffi::c_char, flags: u32) -> i32;
    }
    const RENAME_SWAP: u32 = 0x2;
    let (a, b) = (c_path(a)?, c_path(b)?);
    if unsafe { renamex_np(a.as_ptr(), b.as_ptr(), RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn swap(a: &Path, b: &Path) -> io::Result<()> {
    unsafe extern "C" {
        fn renameat2(olddirfd: i32, old: *const std::ffi::c_char, newdirfd: i32, new: *const std::ffi::c_char, flags: u32) -> i32;
    }
    const AT_FDCWD: i32 = -100;
    const RENAME_EXCHANGE: u32 = 2;
    let (a, b) = (c_path(a)?, c_path(b)?);
    if unsafe { renameat2(AT_FDCWD, a.as_ptr(), AT_FDCWD, b.as_ptr(), RENAME_EXCHANGE) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
pub fn swap(_a: &Path, _b: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Windows has no atomic exchange of two paths"))
}

#[cfg(unix)]
pub fn replace(src: &Path, dst: &Path) -> io::Result<()> {
    std::fs::rename(src, dst)
}

pub fn once_free<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    const RETRIES: u32 = 20;
    let in_use = |error: &io::Error| {
        error.kind() == io::ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION))
    };
    let mut attempt = 0;
    loop {
        match step() {
            Err(error) if cfg!(windows) && in_use(&error) && attempt < RETRIES => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

#[cfg(windows)]
pub fn replace(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (src, dst) = (wide(src), wide(dst));
    once_free(|| {
        if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })
}

#[cfg(target_vendor = "apple")]
pub fn strip_quarantine(path: &Path) -> io::Result<()> {
    unsafe extern "C" {
        fn removexattr(path: *const std::ffi::c_char, name: *const std::ffi::c_char, options: i32) -> i32;
    }
    const XATTR_NOFOLLOW: i32 = 0x1;
    const ENOATTR: i32 = 93;
    let target = c_path(path)?;
    if unsafe { removexattr(target.as_ptr(), c"com.apple.quarantine".as_ptr(), XATTR_NOFOLLOW) } != 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ENOATTR) {
            return Err(err);
        }
    }
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            strip_quarantine(&entry?.path())?;
        }
    }
    Ok(())
}

#[cfg(not(target_vendor = "apple"))]
pub fn strip_quarantine(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-fsx-{}-{name}", crate::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn probe_reports_writable_and_missing() {
        let dir = temp("probe");
        assert_eq!(probe_dir(&dir), Access::Writable);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert_eq!(probe_dir(&dir.join("nope")), Access::Missing);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replace_overwrites_the_destination() {
        let dir = temp("replace");
        std::fs::write(dir.join("a"), b"new").unwrap();
        std::fs::write(dir.join("b"), b"old").unwrap();
        replace(&dir.join("a"), &dir.join("b")).unwrap();
        assert_eq!(std::fs::read(dir.join("b")).unwrap(), b"new");
        assert!(!dir.join("a").exists());
        sync_dir(&dir).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn swap_exchanges_directories() {
        let dir = temp("swap");
        std::fs::create_dir(dir.join("one")).unwrap();
        std::fs::create_dir(dir.join("two")).unwrap();
        std::fs::write(dir.join("one").join("f"), b"1").unwrap();
        std::fs::write(dir.join("two").join("f"), b"2").unwrap();
        swap(&dir.join("one"), &dir.join("two")).unwrap();
        assert_eq!(std::fs::read(dir.join("one").join("f")).unwrap(), b"2");
        assert_eq!(std::fs::read(dir.join("two").join("f")).unwrap(), b"1");
        assert!(swap(&dir.join("one"), &dir.join("missing")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn quarantine_is_removed_recursively() {
        let dir = temp("quarantine");
        std::fs::create_dir(dir.join("inner")).unwrap();
        std::fs::write(dir.join("inner").join("f"), b"x").unwrap();
        let tagged = std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", "0081;00000000;test;"])
            .arg(dir.join("inner").join("f"))
            .status()
            .unwrap();
        assert!(tagged.success());
        strip_quarantine(&dir).unwrap();
        let listed = std::process::Command::new("/usr/bin/xattr").arg(dir.join("inner").join("f")).output().unwrap();
        assert!(!String::from_utf8_lossy(&listed.stdout).contains("com.apple.quarantine"));
        strip_quarantine(&dir).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
