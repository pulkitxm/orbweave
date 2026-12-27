use std::ffi::{CStr, c_char, c_int, c_uint};
use std::sync::OnceLock;

use super::ffi::{AsyncReady, GError, GList, Ptr};

pub(crate) type HeaderFunc = unsafe extern "C" fn(*const c_char, *const c_char, Ptr);
pub(crate) type UnixFdFunc = unsafe extern "C" fn(c_int, c_uint, Ptr) -> c_int;

const RTLD_NOW: c_int = 2;
const LIBRARIES: [&CStr; 2] = [c"libwebkitgtk-6.0.so.4", c"libwebkitgtk-6.0.so"];

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, symbol: *const c_char) -> Ptr;
}

fn symbol(name: &'static str) -> Ptr {
    let library = LIBRARIES.iter().map(|library| unsafe { dlopen(library.as_ptr(), RTLD_NOW) }).find(|handle| !handle.is_null());
    let pointer = library.map_or(std::ptr::null_mut(), |handle| unsafe { dlsym(handle, name.as_ptr().cast()) });
    if pointer.is_null() {
        eprintln!("orbweave-platform: the installed WebKitGTK has no symbol {}", name.trim_end_matches('\0'));
        std::process::abort()
    }
    pointer
}

macro_rules! api {
    ($(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)?;)*) => {
        $(
            pub(crate) unsafe fn $name($($arg: $kind),*) $(-> $ret)? {
                type Function = unsafe extern "C" fn($($kind),*) $(-> $ret)?;
                static FUNCTION: OnceLock<Function> = OnceLock::new();
                let function = FUNCTION
                    .get_or_init(|| unsafe { std::mem::transmute::<Ptr, Function>(symbol(concat!(stringify!($name), "\0"))) });
                unsafe { function($($arg),*) }
            }
        )*
    };
}

api! {
    fn g_list_prepend(list: *mut GList, data: Ptr) -> *mut GList;
    fn g_network_monitor_get_default() -> Ptr;
    fn g_network_monitor_get_network_available(monitor: Ptr) -> c_int;
    fn g_variant_new_int32(value: i32) -> Ptr;
    fn g_variant_new_uint32(value: u32) -> Ptr;
    fn g_variant_new_array(kind: *const c_char, children: *const Ptr, count: usize) -> Ptr;
    fn webkit_web_view_get_settings(view: Ptr) -> Ptr;
    fn webkit_settings_set_enable_javascript_markup(settings: Ptr, enabled: c_int);
    fn webkit_cookie_manager_delete_cookie(manager: Ptr, cookie: Ptr, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_delete_cookie_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> c_int;
    fn webkit_website_data_manager_fetch(manager: Ptr, types: c_uint, cancellable: Ptr, callback: Option<AsyncReady>, data: Ptr);
    fn webkit_website_data_manager_fetch_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> *mut GList;
    fn webkit_website_data_manager_remove(
        manager: Ptr,
        types: c_uint,
        records: *mut GList,
        cancellable: Ptr,
        callback: Option<AsyncReady>,
        data: Ptr,
    );
    fn webkit_website_data_manager_remove_finish(manager: Ptr, result: Ptr, error: *mut *mut GError) -> c_int;
    fn webkit_website_data_get_name(record: Ptr) -> *const c_char;
    fn webkit_website_data_unref(record: Ptr);
    fn webkit_uri_response_get_uri(response: Ptr) -> *const c_char;
    fn webkit_uri_response_get_status_code(response: Ptr) -> c_uint;
    fn webkit_uri_response_get_mime_type(response: Ptr) -> *const c_char;
    fn g_unix_fd_add_full(priority: c_int, fd: c_int, condition: c_uint, function: UnixFdFunc, data: Ptr, notify: Ptr) -> c_uint;
    fn g_memory_monitor_dup_default() -> Ptr;
    fn webkit_web_view_terminate_web_process(view: Ptr);
    fn soup_message_headers_foreach(headers: Ptr, function: HeaderFunc, data: Ptr);
}
