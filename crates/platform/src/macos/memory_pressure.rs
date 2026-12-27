use std::ffi::c_void;

use objc2::runtime::NSObjectProtocol;
use objc2::{msg_send, sel};

use super::page::page_process;
use super::runtime;
use crate::slices::browse::{BrowseEvent, MemoryPressure};
use crate::types::{Event, WebViewId};

#[repr(C)]
struct DispatchObject {
    opaque: [u8; 0],
}

type DispatchFunction = extern "C" fn(*mut c_void);

const PRESSURE_WARN: usize = 0x02;
const PRESSURE_CRITICAL: usize = 0x04;
const SIGKILL: i32 = 9;

unsafe extern "C" {
    static _dispatch_main_q: DispatchObject;
    static _dispatch_source_type_memorypressure: DispatchObject;
    fn dispatch_source_create(kind: *const DispatchObject, handle: usize, mask: usize, queue: *const DispatchObject) -> *mut c_void;
    fn dispatch_source_get_data(source: *mut c_void) -> usize;
    fn dispatch_source_set_event_handler_f(source: *mut c_void, handler: DispatchFunction);
    fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
    fn dispatch_resume(object: *mut c_void);
    fn kill(process: i32, signal: i32) -> i32;
}

fn pressure(level: usize) -> MemoryPressure {
    if level & PRESSURE_CRITICAL != 0 { MemoryPressure::Critical } else { MemoryPressure::Low }
}

extern "C" fn on_pressure(source: *mut c_void) {
    let level = unsafe { dispatch_source_get_data(source) };
    runtime::emit(Event::Browse(BrowseEvent::MemoryPressure(pressure(level))));
}

impl super::App {
    pub fn watch_memory_pressure(&mut self) {
        unsafe {
            let kind = &raw const _dispatch_source_type_memorypressure;
            let source = dispatch_source_create(kind, 0, PRESSURE_WARN | PRESSURE_CRITICAL, &raw const _dispatch_main_q);
            if source.is_null() {
                return;
            }
            dispatch_set_context(source, source);
            dispatch_source_set_event_handler_f(source, on_pressure);
            dispatch_resume(source);
        }
    }

    pub fn end_page_process(&mut self, id: WebViewId, _hung: bool) {
        let Some(view) = self.web_view(id).filter(|view| view.respondsToSelector(sel!(_killWebContentProcessAndResetState))) else {
            return;
        };
        let Some(process) = page_process(&view) else {
            return;
        };
        if !self.other_views(id).any(|other| page_process(other) == Some(process)) {
            unsafe {
                let _: () = msg_send![&*view, _killWebContentProcessAndResetState];
                kill(process, SIGKILL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_critical_flag_wins_over_the_warning() {
        assert_eq!(pressure(PRESSURE_WARN), MemoryPressure::Low);
        assert_eq!(pressure(PRESSURE_WARN | PRESSURE_CRITICAL), MemoryPressure::Critical);
    }
}
