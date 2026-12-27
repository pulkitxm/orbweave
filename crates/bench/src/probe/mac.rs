use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

use super::{Proc, Usage};

unsafe extern "C" {
    fn proc_listallpids(buffer: *mut c_void, size: i32) -> i32;
    fn proc_name(pid: i32, buffer: *mut c_void, size: u32) -> i32;
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn getloadavg(loads: *mut f64, count: i32) -> i32;
    fn mach_host_self() -> u32;
    fn host_statistics(host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32;
}

const RUSAGE_INFO_V0: i32 = 0;
const HOST_CPU_LOAD_INFO: i32 = 3;

pub fn pids() -> Vec<u32> {
    let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut buffer = vec![0i32; count as usize + 256];
    let bytes = (buffer.len() * 4) as i32;
    let found = unsafe { proc_listallpids(buffer.as_mut_ptr().cast(), bytes) };
    buffer.truncate(found.max(0) as usize);
    buffer.into_iter().filter(|pid| *pid > 0).map(|pid| pid as u32).collect()
}

pub fn name(pid: u32) -> Option<String> {
    let mut buffer = [0u8; 256];
    let written = unsafe { proc_name(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (written > 0).then(|| String::from_utf8_lossy(&buffer[..written as usize]).into_owned())
}

pub fn processes() -> Vec<Proc> {
    pids()
        .into_iter()
        .filter_map(|pid| {
            let info = orbweave_sys::clock::bsd_info(pid)?;
            let name = name(pid).unwrap_or(info.comm);
            Some(Proc { pid, ppid: info.ppid, name })
        })
        .collect()
}

fn timebase() -> (u64, u64) {
    static BASE: OnceLock<(u64, u64)> = OnceLock::new();
    *BASE.get_or_init(|| {
        let mut info = [0u32; 2];
        if unsafe { mach_timebase_info(&mut info) } != 0 || info[1] == 0 {
            return (1, 1);
        }
        (u64::from(info[0]), u64::from(info[1]))
    })
}

pub fn usage(pid: u32) -> Option<Usage> {
    let mut buffer = [0u64; 64];
    if unsafe { proc_pid_rusage(pid as i32, RUSAGE_INFO_V0, buffer.as_mut_ptr().cast()) } != 0 {
        return None;
    }
    let (numer, denom) = timebase();
    let ticks = buffer[2].saturating_add(buffer[3]);
    let cpu_ns = (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64;
    Some(Usage { resident: buffer[8], cpu_ns, wakeups: Some(buffer[4].saturating_add(buffer[5])) })
}

pub fn handles(_pid: u32) -> Option<(u64, u64)> {
    None
}

pub fn memory(pid: u32) -> Option<u64> {
    let mut buffer = [0u64; 64];
    (unsafe { proc_pid_rusage(pid as i32, RUSAGE_INFO_V0, buffer.as_mut_ptr().cast()) } == 0).then_some(buffer[9])
}

type Responsible = unsafe extern "C" fn(i32) -> i32;

fn responsible_fn() -> Option<Responsible> {
    static FUNCTION: OnceLock<Option<usize>> = OnceLock::new();
    let address = *FUNCTION.get_or_init(|| {
        let default_handle = -2isize as *mut c_void;
        let symbol = unsafe { dlsym(default_handle, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
        (!symbol.is_null()).then_some(symbol as usize)
    });
    address.map(|address| unsafe { std::mem::transmute::<usize, Responsible>(address) })
}

pub fn responsible(pid: u32) -> Option<u32> {
    let function = responsible_fn()?;
    let owner = unsafe { function(pid as i32) };
    (owner > 0).then_some(owner as u32)
}

pub fn claimed(pid: u32, root: u32, _mark: &str) -> bool {
    responsible(pid) == Some(root)
}

pub fn running(pid: u32) -> bool {
    orbweave_sys::process::alive(pid)
}

pub fn load_average() -> Option<[f64; 3]> {
    let mut loads = [0.0f64; 3];
    (unsafe { getloadavg(loads.as_mut_ptr(), 3) } == 3).then_some(loads)
}

pub fn cpu_ticks() -> Option<[u64; 4]> {
    let mut info = [0u32; 4];
    let mut count = 4u32;
    if unsafe { host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, info.as_mut_ptr(), &mut count) } != 0 {
        return None;
    }
    Some(info.map(u64::from))
}
