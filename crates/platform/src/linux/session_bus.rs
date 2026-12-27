use std::ffi::c_int;

use super::ffi::{GError, Ptr, g_bus_get, g_bus_get_finish, g_error_free, g_object_unref};

const SESSION_BUS: c_int = 2;

type Then = Box<dyn FnOnce(Ptr)>;

unsafe extern "C" fn on_bus(_source: Ptr, result: Ptr, data: Ptr) {
    let then = unsafe { Box::from_raw(data.cast::<Then>()) };
    let mut error: *mut GError = std::ptr::null_mut();
    let bus = unsafe { g_bus_get_finish(result, &mut error) };
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    then(bus);
    if !bus.is_null() {
        unsafe { g_object_unref(bus) };
    }
}

pub(crate) fn with(then: impl FnOnce(Ptr) + 'static) {
    let then: Then = Box::new(then);
    unsafe { g_bus_get(SESSION_BUS, std::ptr::null_mut(), Some(on_bus), Box::into_raw(Box::new(then)).cast()) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_here_waits_for_the_bus() {
        for text in [include_str!("ffi.rs"), include_str!("ffi_page.rs"), include_str!("ffi_env.rs"), include_str!("ffi_filters.rs")] {
            assert!(!text.contains("_sync("), "a call that waits belongs on a worker thread");
        }
    }
}
