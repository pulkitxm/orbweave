use std::ffi::{CStr, c_char, c_int, c_void};

use super::ffi::{
    GType, Ptr, connect, cstring, g_set_application_name, g_set_prgname, gdk_display_get_default, gtk_native_get_surface,
    gtk_window_set_default_icon_name, instance_is,
};
use crate::default_browser::{APP_ID, APP_NAME};

const LIBRARY: &CStr = c"libgtk-4.so.1";
const RTLD_NOW: c_int = 2;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> Ptr;
}

fn lookup(symbol: &CStr) -> Option<Ptr> {
    unsafe {
        let library = dlopen(LIBRARY.as_ptr(), RTLD_NOW);
        let found = if library.is_null() { library } else { dlsym(library, symbol.as_ptr()) };
        (!found.is_null()).then_some(found)
    }
}

fn is_a(instance: Ptr, kind: &CStr) -> bool {
    lookup(kind).is_some_and(|kind| unsafe {
        let kind = std::mem::transmute::<Ptr, unsafe extern "C" fn() -> GType>(kind);
        instance_is(instance, kind())
    })
}

fn give_id(instance: Ptr, kind: &CStr, setter: &CStr) {
    if is_a(instance, kind)
        && let Some(set) = lookup(setter)
    {
        unsafe {
            let set = std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr, *const c_char)>(set);
            set(instance, cstring(APP_ID).as_ptr());
        }
    }
}

fn call_program(name: &str) {
    unsafe { g_set_prgname(cstring(name).as_ptr()) };
}

pub(crate) fn before_display() {
    call_program(APP_NAME);
    unsafe { g_set_application_name(cstring(APP_NAME).as_ptr()) };
}

pub(crate) fn after_display() {
    unsafe { gtk_window_set_default_icon_name(cstring(APP_ID).as_ptr()) };
    give_id(unsafe { gdk_display_get_default() }, c"gdk_x11_display_get_type", c"gdk_x11_display_set_program_class");
}

unsafe extern "C" fn on_realize(_window: Ptr, _data: Ptr) {
    call_program(APP_ID);
}

unsafe extern "C" fn on_map(window: Ptr, _data: Ptr) {
    call_program(APP_NAME);
    let surface = unsafe { gtk_native_get_surface(window) };
    give_id(surface, c"gdk_wayland_toplevel_get_type", c"gdk_wayland_toplevel_set_application_id");
}

pub(crate) fn mark(window: Ptr) {
    connect(window, c"realize", on_realize as Ptr, std::ptr::null_mut());
    connect(window, c"map", on_map as Ptr, std::ptr::null_mut());
}
