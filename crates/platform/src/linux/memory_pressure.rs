use std::ffi::{c_int, c_uint};
use std::io::Write;
use std::os::fd::{AsRawFd, IntoRawFd};

use super::ffi::{FALSE, Ptr, TRUE, connect};
use super::ffi_env::{g_memory_monitor_dup_default, g_unix_fd_add_full, webkit_web_view_terminate_web_process};
use super::ffi_filters::webkit_web_view_is_loading;
use super::{page_process, runtime};
use crate::slices::browse::{BrowseEvent, MemoryPressure};
use crate::types::{Event, WebViewId};

const PRESSURE_FILE: &str = "/proc/pressure/memory";
const MEMORY_FILE: &str = "/proc/meminfo";
const PLENTY_SHARE: u64 = 4;
const SOME_TASKS_STALL: &[u8] = b"some 200000 2000000\0";
const ALL_TASKS_STALL: &[u8] = b"full 200000 2000000\0";
const PRIORITY_DEFAULT: c_int = 0;
const IO_PRIORITY: c_uint = 2;
const IO_ERROR: c_uint = 8;
const WARNING_CRITICAL: c_uint = 255;

fn emit(pressure: MemoryPressure) {
    runtime::emit(Event::Browse(BrowseEvent::MemoryPressure(pressure)));
}

unsafe extern "C" fn on_stall(_fd: c_int, condition: c_uint, data: Ptr) -> c_int {
    if condition & IO_ERROR != 0 {
        return FALSE;
    }
    if !std::fs::read_to_string(MEMORY_FILE).is_ok_and(|memory| plenty_available(&memory)) {
        emit(if data.is_null() { MemoryPressure::Low } else { MemoryPressure::Critical });
    }
    TRUE
}

fn plenty_available(memory: &str) -> bool {
    let kilobytes = |name: &str| -> Option<u64> {
        let line = memory.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
        line.trim().strip_suffix(" kB")?.parse().ok()
    };
    kilobytes("MemAvailable").zip(kilobytes("MemTotal")).is_some_and(|(available, total)| available > total / PLENTY_SHARE)
}

fn watch_stalls(trigger: &[u8], pressure: MemoryPressure) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(PRESSURE_FILE)?;
    file.write_all(trigger)?;
    let critical = usize::from(pressure == MemoryPressure::Critical) as Ptr;
    unsafe { g_unix_fd_add_full(PRIORITY_DEFAULT, file.as_raw_fd(), IO_PRIORITY, on_stall, critical, std::ptr::null_mut()) };
    let _ = file.into_raw_fd();
    Ok(())
}

fn warned(level: c_uint) -> MemoryPressure {
    if level >= WARNING_CRITICAL { MemoryPressure::Critical } else { MemoryPressure::Low }
}

unsafe extern "C" fn on_warning(_monitor: Ptr, level: c_uint, _data: Ptr) {
    emit(warned(level));
}

impl super::App {
    pub fn watch_memory_pressure(&mut self) {
        let watched =
            watch_stalls(SOME_TASKS_STALL, MemoryPressure::Low).and_then(|()| watch_stalls(ALL_TASKS_STALL, MemoryPressure::Critical));
        if watched.is_err() {
            let monitor = unsafe { g_memory_monitor_dup_default() };
            connect(monitor, c"low-memory-warning", on_warning as Ptr, std::ptr::null_mut());
        }
    }

    pub fn end_page_process(&mut self, id: WebViewId, hung: bool) {
        let Some(view) = self.view(id) else {
            return;
        };
        let loading = |other: Ptr| unsafe { webkit_web_view_is_loading(other) } != FALSE;
        if hung || !self.other_views(id).any(|(other, view)| loading(view) || page_process::may_share(id, other)) {
            unsafe { webkit_web_view_terminate_web_process(view) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_counts_only_when_little_memory_is_left() {
        let memory = |available: u64| format!("MemTotal:       16000000 kB\nMemFree:          200000 kB\nMemAvailable:   {available} kB\n");
        assert!(plenty_available(&memory(10_000_000)));
        assert!(!plenty_available(&memory(4_000_000)) && !plenty_available(&memory(100)));
        assert!(!plenty_available("MemTotal: 16000000 kB\n") && !plenty_available(""));
    }

    #[test]
    fn only_the_last_warning_level_is_critical() {
        assert_eq!([50, 100, 255].map(warned), [MemoryPressure::Low, MemoryPressure::Low, MemoryPressure::Critical]);
    }
}
