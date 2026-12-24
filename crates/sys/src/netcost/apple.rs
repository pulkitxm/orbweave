use std::ffi::{c_char, c_void};
use std::sync::mpsc::channel;
use std::time::Duration;

use block2::RcBlock;

const SATISFIED: i32 = 1;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
    fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: &block2::DynBlock<dyn Fn(*mut c_void)>);
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_monitor_cancel(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> i32;
    fn nw_path_is_expensive(path: *mut c_void) -> bool;
    fn nw_path_is_constrained(path: *mut c_void) -> bool;
    fn nw_release(object: *mut c_void);
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *mut c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

pub fn metered() -> Option<bool> {
    let (sender, receiver) = channel::<Option<bool>>();
    unsafe {
        let monitor = nw_path_monitor_create();
        if monitor.is_null() {
            return None;
        }
        let queue = dispatch_queue_create(c"page.pulkit.orbweave.netcost".as_ptr(), std::ptr::null_mut());
        nw_path_monitor_set_queue(monitor, queue);
        let handler = RcBlock::new(move |path: *mut c_void| {
            let answer = if path.is_null() || nw_path_get_status(path) != SATISFIED {
                None
            } else {
                Some(nw_path_is_expensive(path) || nw_path_is_constrained(path))
            };
            let _ = sender.send(answer);
        });
        nw_path_monitor_set_update_handler(monitor, &handler);
        nw_path_monitor_start(monitor);
        let answer = receiver.recv_timeout(Duration::from_secs(2)).ok().flatten();
        nw_path_monitor_cancel(monitor);
        nw_release(monitor);
        dispatch_release(queue);
        answer
    }
}
