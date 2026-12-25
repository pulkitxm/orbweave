use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0)
}

#[cfg(target_vendor = "apple")]
pub fn monotonic_ns() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    const CLOCK_UPTIME_RAW: u32 = 8;
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn clock_ns(clock: i32) -> u64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
    }
    let mut ts = Timespec { sec: 0, nsec: 0 };
    if unsafe { clock_gettime(clock, &mut ts) } != 0 {
        return 0;
    }
    (ts.sec as u64).saturating_mul(1_000_000_000).saturating_add(ts.nsec as u64)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn monotonic_ns() -> u64 {
    const CLOCK_MONOTONIC: i32 = 1;
    clock_ns(CLOCK_MONOTONIC)
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
}

#[cfg(windows)]
pub fn monotonic_ns() -> u64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut frequency);
    }
    if frequency <= 0 {
        return 0;
    }
    (count as u128 * 1_000_000_000 / frequency as u128) as u64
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
pub fn process_start_ns() -> Option<u64> {
    let started_us = bsd_info(std::process::id()).map(|info| info.start_us)?;
    let (mono, wall) = (monotonic_ns(), now_us());
    Some(mono.saturating_sub(wall.saturating_sub(started_us).saturating_mul(1000)))
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn process_start_ns() -> Option<u64> {
    unsafe extern "C" {
        fn sysconf(name: i32) -> i64;
    }
    const SC_CLK_TCK: i32 = 2;
    const CLOCK_BOOTTIME: i32 = 7;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let after_name = &stat[stat.rfind(')')? + 2..];
    let ticks: u64 = after_name.split_whitespace().nth(19)?.parse().ok()?;
    let hz = match unsafe { sysconf(SC_CLK_TCK) } {
        hz if hz > 0 => hz as u64,
        _ => 100,
    };
    let started_since_boot = ticks.saturating_mul(1_000_000_000) / hz;
    let (mono, boot) = (monotonic_ns(), clock_ns(CLOCK_BOOTTIME));
    Some(mono.saturating_sub(boot.saturating_sub(started_since_boot)))
}

#[cfg(windows)]
pub fn process_start_ns() -> Option<u64> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(process: *mut c_void, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn GetSystemTimePreciseAsFileTime(now: *mut u64);
    }
    let (mut creation, mut exit, mut kernel, mut user, mut now) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
    let mono = monotonic_ns();
    Some(mono.saturating_sub(now.saturating_sub(creation).saturating_mul(100)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monotonic_clock_moves_forward() {
        let first = monotonic_ns();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = monotonic_ns();
        assert!(first > 0);
        assert!(second >= first + 1_000_000, "{first} {second}");
    }

    #[test]
    fn the_process_started_before_now() {
        let started = process_start_ns().expect("the OS reports the process start");
        let now = monotonic_ns();
        assert!(started <= now);
        assert!(now - started < 3_600_000_000_000, "{started} {now}");
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn bsd_info_describes_this_process() {
        let info = bsd_info(std::process::id()).expect("own process info");
        assert_eq!(info.pid, std::process::id());
        assert!(info.ppid > 0);
        assert!(info.start_us > 0 && info.start_us <= now_us());
    }
}
