use std::mem::MaybeUninit;

use crate::slices::page::PageUsage;

const RUSAGE_INFO_V0: i32 = 0;

#[repr(C)]
struct ProcessUsage {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    package_idle_wakeups: u64,
    interrupt_wakeups: u64,
    page_ins: u64,
    wired_size: u64,
    resident_size: u64,
    physical_footprint: u64,
    start_time: u64,
    exit_time: u64,
}

#[repr(C)]
struct Timebase {
    numerator: u32,
    denominator: u32,
}

unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut ProcessUsage) -> i32;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

fn ticks_to_ms(ticks: u64, timebase: &Timebase) -> u64 {
    let nanoseconds = u128::from(ticks) * u128::from(timebase.numerator) / u128::from(timebase.denominator.max(1));
    u64::try_from(nanoseconds / 1_000_000).unwrap_or(u64::MAX)
}

pub(crate) fn of_process(pid: i32) -> Option<PageUsage> {
    if pid <= 0 {
        return None;
    }
    let mut buffer = MaybeUninit::<ProcessUsage>::zeroed();
    if unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V0, buffer.as_mut_ptr()) } != 0 {
        return None;
    }
    let usage = unsafe { buffer.assume_init() };
    let mut timebase = Timebase { numerator: 1, denominator: 1 };
    unsafe { mach_timebase_info(&raw mut timebase) };
    Some(PageUsage {
        process: pid.cast_unsigned(),
        memory_bytes: usage.physical_footprint,
        cpu_ms: ticks_to_ms(usage.user_time.saturating_add(usage.system_time), &timebase),
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_busy_process_reports_its_memory_and_cpu_time() {
        let pid = i32::try_from(std::process::id()).unwrap();
        let before = of_process(pid).unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(300) {
            std::hint::black_box(started);
        }
        let after = of_process(pid).unwrap();
        assert!(after.memory_bytes > 100_000);
        assert!(after.cpu_ms > before.cpu_ms + 20, "{before:?} {after:?}");
    }

    #[test]
    fn a_missing_process_reports_nothing() {
        assert_eq!(of_process(0), None);
        assert_eq!(of_process(i32::MAX), None);
    }

    #[test]
    fn ticks_follow_the_timebase() {
        assert_eq!(ticks_to_ms(24_000_000, &Timebase { numerator: 125, denominator: 3 }), 1000);
        assert_eq!(ticks_to_ms(5_000_000, &Timebase { numerator: 1, denominator: 1 }), 5);
    }
}
