use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_ulong};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::ffi::{Ptr, g_main_context_set_poll_func};

unsafe extern "C" {
    fn poll(files: Ptr, count: c_ulong, timeout: c_int) -> c_int;
}

static REPORT: OnceLock<fn(Duration)> = OnceLock::new();

thread_local! {
    static WOKE: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(crate) fn watch(report: fn(Duration)) {
    if REPORT.set(report).is_ok() {
        unsafe { g_main_context_set_poll_func(std::ptr::null_mut(), watched_poll as Ptr) };
    }
}

unsafe extern "C" fn watched_poll(files: Ptr, count: c_uint, timeout: c_int) -> c_int {
    if let (Some(woke), Some(report)) = (WOKE.take(), REPORT.get()) {
        report(woke.elapsed());
    }
    let ready = unsafe { poll(files, c_ulong::from(count), timeout) };
    WOKE.set(Some(Instant::now()));
    ready
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static LONGEST_US: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn the_time_between_two_polls_is_reported() {
        assert!(REPORT.set(|held| _ = LONGEST_US.fetch_max(held.as_micros() as u64, Ordering::SeqCst)).is_ok());
        unsafe { watched_poll(std::ptr::null_mut(), 0, 0) };
        std::thread::sleep(Duration::from_millis(20));
        unsafe { watched_poll(std::ptr::null_mut(), 0, 60) };
        let held = LONGEST_US.load(Ordering::SeqCst);
        assert!(held >= 20_000, "{held}");
        unsafe { watched_poll(std::ptr::null_mut(), 0, 0) };
        assert_eq!(LONGEST_US.load(Ordering::SeqCst), held, "waiting for work is not holding the loop");
    }
}
