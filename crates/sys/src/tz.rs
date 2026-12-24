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
    #[allow(dead_code)]
    struct SystemTime {
        fields: [u16; 8],
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTime,
        daylight_bias: i32,
    }

    const TIME_ZONE_ID_STANDARD: u32 = 1;
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    const TIME_ZONE_ID_INVALID: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }

    pub fn offset_at(_utc_secs: i64) -> i32 {
        let mut info = std::mem::MaybeUninit::<TimeZoneInformation>::zeroed();
        let id = unsafe { GetTimeZoneInformation(info.as_mut_ptr()) };
        if id == TIME_ZONE_ID_INVALID {
            return 0;
        }
        let info = unsafe { info.assume_init() };
        let extra = match id {
            TIME_ZONE_ID_STANDARD => info.standard_bias,
            TIME_ZONE_ID_DAYLIGHT => info.daylight_bias,
            _ => 0,
        };
        -(info.bias + extra) * 60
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
}
