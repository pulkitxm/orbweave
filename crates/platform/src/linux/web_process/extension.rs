#![no_std]

use core::ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void};
use core::panic::PanicInfo;
use core::ptr::null_mut;

type Ptr = *mut c_void;

const IDENTIFY: &CStr = c"orbweave.identify";
const PIDFD_OPEN: c_long = 434;
const TRUE: c_int = 1;
const FALSE: c_int = 0;

unsafe extern "C" {
    fn abort() -> !;
    fn getpid() -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn g_signal_connect_data(instance: Ptr, signal: *const c_char, handler: Ptr, data: Ptr, destroy: Ptr, flags: c_int) -> c_ulong;
    fn g_object_unref(object: Ptr);
    fn g_unix_fd_list_new_from_array(fds: *const c_int, count: c_int) -> Ptr;
    fn webkit_user_message_get_name(message: Ptr) -> *const c_char;
    fn webkit_user_message_new_with_fd_list(name: *const c_char, parameters: Ptr, fds: Ptr) -> Ptr;
    fn webkit_user_message_send_reply(message: Ptr, reply: Ptr);
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { abort() }
}

unsafe extern "C" fn on_message(_page: Ptr, message: Ptr, _data: Ptr) -> c_int {
    if unsafe { CStr::from_ptr(webkit_user_message_get_name(message)) } != IDENTIFY {
        return FALSE;
    }
    let process = unsafe { syscall(PIDFD_OPEN, getpid(), 0) } as c_int;
    if process < 0 {
        return FALSE;
    }
    unsafe {
        let fds = g_unix_fd_list_new_from_array(&process, 1);
        webkit_user_message_send_reply(message, webkit_user_message_new_with_fd_list(IDENTIFY.as_ptr(), null_mut(), fds));
        g_object_unref(fds);
    }
    TRUE
}

unsafe extern "C" fn on_page(_extension: Ptr, page: Ptr, _data: Ptr) {
    unsafe { g_signal_connect_data(page, c"user-message-received".as_ptr(), on_message as Ptr, null_mut(), null_mut(), 0) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn webkit_web_process_extension_initialize(extension: Ptr) {
    unsafe { g_signal_connect_data(extension, c"page-created".as_ptr(), on_page as Ptr, null_mut(), null_mut(), 0) };
}
