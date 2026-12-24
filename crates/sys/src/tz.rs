#[cfg(unix)]
mod unix {
    use std::ffi::{c_char, c_int, c_long};

    #[repr(C)]
    #[allow(dead_code)]
    struct Tm {
        sec: c_int,
        min: c_int,
        hour: c_int,
        mday: c_int,
        mon: c_int,
        year: c_int,
        wday: c_int,
        yday: c_int,
        isdst: c_int,
        gmtoff: c_long,
        zone: *const c_char,
    }

    #[cfg(target_pointer_width = "64")]
    type TimeT = i64;
    #[cfg(not(target_pointer_width = "64"))]
    type TimeT = c_long;

    unsafe extern "C" {
        fn tzset();
        fn localtime_r(time: *const TimeT, result: *mut Tm) -> *mut Tm;
    }

    pub fn offset_at(utc_secs: i64) -> i32 {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| unsafe { tzset() });
        let time = utc_secs as TimeT;
        let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
        let result = unsafe { localtime_r(&time, tm.as_mut_ptr()) };
        if result.is_null() {
            return 0;
        }
        let tm = unsafe { tm.assume_init() };
        i32::try_from(tm.gmtoff).unwrap_or(0)
    }
}

#[cfg(windows)]
mod windows {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SystemTime {
        fields: [u16; 8],
    }

    const UNIX_EPOCH_IN_FILETIME_SECS: i64 = 11_644_473_600;
    const TICKS_PER_SEC: i64 = 10_000_000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(file_time: *const FileTime, system_time: *mut SystemTime) -> i32;
        fn SystemTimeToFileTime(system_time: *const SystemTime, file_time: *mut FileTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(zone: *const std::ffi::c_void, universal: *const SystemTime, local: *mut SystemTime) -> i32;
    }

    fn ticks(time: FileTime) -> i64 {
        ((u64::from(time.high) << 32) | u64::from(time.low)) as i64
    }

    pub fn offset_at(utc_secs: i64) -> i32 {
        let Some(utc_ticks) =
            utc_secs.checked_add(UNIX_EPOCH_IN_FILETIME_SECS).filter(|s| *s >= 0).and_then(|s| s.checked_mul(TICKS_PER_SEC))
        else {
            return 0;
        };
        let utc_file = FileTime { low: utc_ticks as u32, high: (utc_ticks >> 32) as u32 };
        let mut utc_system = SystemTime::default();
        let mut local_system = SystemTime::default();
        let mut local_file = FileTime::default();
        let converted = unsafe {
            FileTimeToSystemTime(&utc_file, &mut utc_system) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_system, &mut local_system) != 0
                && SystemTimeToFileTime(&local_system, &mut local_file) != 0
        };
        if !converted {
            return 0;
        }
        i32::try_from((ticks(local_file) - utc_ticks) / TICKS_PER_SEC).unwrap_or(0)
    }
}

pub fn local_offset_secs(utc_secs: i64) -> i32 {
    #[cfg(unix)]
    return unix::offset_at(utc_secs);
    #[cfg(windows)]
    return windows::offset_at(utc_secs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_is_within_real_world_bounds() {
        let now = crate::now_secs();
        let offset = local_offset_secs(now);
        assert!((-14 * 3600..=14 * 3600).contains(&offset), "offset {offset}");
        assert_eq!(offset % 60, 0);
    }

    #[test]
    fn offsets_hold_across_the_year() {
        let now = crate::now_secs();
        for step in 0..12 {
            let offset = local_offset_secs(now + step * 30 * 86_400);
            assert!((-14 * 3600..=14 * 3600).contains(&offset), "offset {offset}");
            assert_eq!(offset % 60, 0);
        }
    }
}
