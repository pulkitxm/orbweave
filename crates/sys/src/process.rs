use std::ffi::OsStr;
use std::io;
use std::process::Command;

pub fn current_pid() -> u32 {
    std::process::id()
}

#[cfg(target_os = "linux")]
pub fn command(program: impl AsRef<OsStr>) -> Command {
    use std::ffi::{c_long, c_uint};
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn syscall(number: c_long, ...) -> c_long;
    }
    const CLOSE_RANGE: c_long = 436;
    const CLOSE_ON_EXEC: c_uint = 4;
    const AFTER_STANDARD_STREAMS: c_uint = 3;
    let mut command = Command::new(program);
    unsafe {
        command.pre_exec(|| {
            syscall(CLOSE_RANGE, AFTER_STANDARD_STREAMS, c_uint::MAX, CLOSE_ON_EXEC);
            Ok(())
        });
    }
    command
}

#[cfg(not(target_os = "linux"))]
pub fn command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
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
pub fn alive(pid: u32) -> bool {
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

#[cfg(target_vendor = "apple")]
pub fn os_version() -> Option<String> {
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const std::ffi::c_char,
            old: *mut std::ffi::c_void,
            old_len: *mut usize,
            new: *mut std::ffi::c_void,
            new_len: usize,
        ) -> i32;
    }
    let mut buffer = [0u8; 64];
    let mut len = buffer.len();
    let status = unsafe { sysctlbyname(c"kern.osproductversion".as_ptr(), buffer.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if status != 0 || len == 0 {
        return None;
    }
    let text = std::str::from_utf8(&buffer[..len]).ok()?.trim_end_matches('\0');
    Some(text.to_string())
}

#[cfg(windows)]
pub fn os_version() -> Option<String> {
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    let mut info =
        VersionInfo { size: std::mem::size_of::<VersionInfo>() as u32, major: 0, minor: 0, build: 0, platform: 0, service_pack: [0; 128] };
    if unsafe { RtlGetVersion(&mut info) } != 0 {
        return None;
    }
    Some(format!("{}.{}.{}", info.major, info.minor, info.build))
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn os_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_is_alive_and_zero_is_not() {
        assert!(alive(current_pid()));
        assert!(!alive(0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_started_program_holds_no_pipe_that_was_open_at_the_time() {
        unsafe extern "C" {
            fn pipe(ends: *mut i32) -> i32;
            fn close(end: i32) -> i32;
        }
        let mut ends = [0; 2];
        assert_eq!(unsafe { pipe(ends.as_mut_ptr()) }, 0);
        let held = |mut command: Command| {
            let listed = command.args(["-c", "ls -l /proc/self/fd"]).output().unwrap();
            let pipe = std::fs::read_link(format!("/proc/self/fd/{}", ends[1])).unwrap();
            String::from_utf8_lossy(&listed.stdout).contains(&*pipe.to_string_lossy())
        };
        assert!(held(Command::new("sh")), "the pipe is one that programs inherit");
        assert!(!held(command("sh")));
        assert_eq!(command("/nonexistent/program").spawn().unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(ends.map(|end| unsafe { close(end) }), [0, 0]);
    }

    #[cfg(any(target_vendor = "apple", windows))]
    #[test]
    fn os_version_is_dotted_numbers() {
        let version = os_version().expect("the OS reports a version");
        assert!(version.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())), "{version}");
    }
}
