use std::ffi::{CStr, c_char, c_int, c_void};

use super::ffi::{
    GType, Ptr, cstring, g_set_application_name, g_set_prgname, gdk_display_get_default, gtk_window_set_default_icon_name, instance_is,
};
use crate::default_browser::{APP_ID, APP_NAME};

const LIBRARY: &CStr = c"libgtk-4.so.1";
const RTLD_NOW: c_int = 2;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> Ptr;
}

pub(crate) fn before_display() {
    let (id, name) = (cstring(APP_ID), cstring(APP_NAME));
    unsafe {
        g_set_prgname(id.as_ptr());
        g_set_application_name(name.as_ptr());
    }
}

pub(crate) fn after_display() {
    let id = cstring(APP_ID);
    unsafe {
        gtk_window_set_default_icon_name(id.as_ptr());
        name_x11_windows(&id);
    }
}

unsafe fn name_x11_windows(id: &CStr) {
    unsafe {
        let library = dlopen(LIBRARY.as_ptr(), RTLD_NOW);
        if library.is_null() {
            return;
        }
        let kind = dlsym(library, c"gdk_x11_display_get_type".as_ptr());
        let set = dlsym(library, c"gdk_x11_display_set_program_class".as_ptr());
        if kind.is_null() || set.is_null() {
            return;
        }
        let kind = std::mem::transmute::<Ptr, unsafe extern "C" fn() -> GType>(kind);
        let set = std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr, *const c_char)>(set);
        let display = gdk_display_get_default();
        if instance_is(display, kind()) {
            set(display, id.as_ptr());
        }
    }
}
