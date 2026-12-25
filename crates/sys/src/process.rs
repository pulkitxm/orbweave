use std::io;

pub fn current_pid() -> u32 {
    std::process::id()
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BsdInfo {
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub comm: String,
    pub start_us: u64,
}

#[cfg(target_vendor = "apple")]
pub fn bsd_info(pid: u32) -> Option<BsdInfo> {
    unsafe extern "C" {
        fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut std::ffi::c_void, size: i32) -> i32;
    }
    const PROC_PIDTBSDINFO: i32 = 3;
    const SIZE: usize = 136;
    let mut buffer = [0u8; SIZE];
    let pid = i32::try_from(pid).ok()?;
    let written = unsafe { proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, buffer.as_mut_ptr().cast(), SIZE as i32) };
    if written as usize != SIZE {
        return None;
    }
    let u32_at = |offset: usize| u32::from_ne_bytes(buffer[offset..offset + 4].try_into().unwrap_or([0; 4]));
    let u64_at = |offset: usize| u64::from_ne_bytes(buffer[offset..offset + 8].try_into().unwrap_or([0; 8]));
    let comm = &buffer[48..64];
    let comm = String::from_utf8_lossy(&comm[..comm.iter().position(|b| *b == 0).unwrap_or(comm.len())]).into_owned();
    Some(BsdInfo { pid: u32_at(12), ppid: u32_at(16), uid: u32_at(20), comm, start_us: u64_at(120) * 1_000_000 + u64_at(128) })
}

#[cfg(target_vendor = "apple")]
pub fn start_wall_us(pid: u32) -> Option<u64> {
    bsd_info(pid).map(|info| info.start_us)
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

    #[cfg(target_vendor = "apple")]
    #[test]
    fn bsd_info_describes_this_process() {
        let info = bsd_info(current_pid()).expect("own process info");
        assert_eq!(info.pid, current_pid());
        assert!(info.ppid > 0);
        assert!(info.start_us > 0 && info.start_us <= crate::time::now_us());
    }

    #[cfg(any(target_vendor = "apple", windows))]
    #[test]
    fn os_version_is_dotted_numbers() {
        let version = os_version().expect("the OS reports a version");
        assert!(version.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())), "{version}");
    }
}
