use std::ffi::{CStr, c_int};

use super::ffi::{
    FALSE, GError, Ptr, borrowed, cstring, g_dbus_connection_call, g_dbus_connection_call_finish, g_dbus_connection_new_for_address,
    g_dbus_connection_new_for_address_finish, g_error_free, g_variant_get_child_value, g_variant_get_string, g_variant_is_of_type,
    g_variant_new_string, g_variant_new_tuple, g_variant_unref,
};
use super::ffi_env::g_variant_new_array;
use super::session_bus;

const ADDRESS_VARIABLE: &str = "AT_SPI_BUS_ADDRESS";
const CLIENT_OF_A_BUS: c_int = 1 | 8;
const TIMEOUT_MS: c_int = 3000;
const BUS_NAME: &CStr = c"org.a11y.Bus";
const BUS_PATH: &CStr = c"/org/a11y/bus";
const REGISTRY: &CStr = c"org.a11y.atspi.Registry";
const REGISTRY_PATH: &CStr = c"/org/a11y/atspi/registry";
const FOLLOWED: [&CStr; 4] =
    [c"object:state-changed:focused", c"object:text-caret-moved", c"object:selection-changed", c"object:active-descendant-changed"];

fn unless_failed(finish: impl FnOnce(*mut *mut GError) -> Ptr) -> Option<Ptr> {
    let mut error: *mut GError = std::ptr::null_mut();
    let value = finish(&mut error);
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    (!value.is_null()).then_some(value)
}

unsafe extern "C" fn on_accessibility_bus(_source: Ptr, result: Ptr, _data: Ptr) {
    let Some(bus) = unless_failed(|error| unsafe { g_dbus_connection_new_for_address_finish(result, error) }) else { return };
    let null = std::ptr::null_mut();
    for event in FOLLOWED {
        unsafe {
            let arguments = [
                g_variant_new_string(event.as_ptr()),
                g_variant_new_array(c"s".as_ptr(), std::ptr::null(), 0),
                g_variant_new_string(c"".as_ptr()),
            ];
            g_dbus_connection_call(
                bus,
                REGISTRY.as_ptr(),
                REGISTRY_PATH.as_ptr(),
                REGISTRY.as_ptr(),
                c"RegisterEvent".as_ptr(),
                g_variant_new_tuple(arguments.as_ptr(), arguments.len()),
                null,
                0,
                TIMEOUT_MS,
                null,
                None,
                null,
            );
        }
    }
}

fn register_at(address: &str) {
    let null = std::ptr::null_mut();
    let address = cstring(address);
    unsafe { g_dbus_connection_new_for_address(address.as_ptr(), CLIENT_OF_A_BUS, null, null, Some(on_accessibility_bus), null) };
}

unsafe extern "C" fn on_address(source: Ptr, result: Ptr, _data: Ptr) {
    let Some(reply) = unless_failed(|error| unsafe { g_dbus_connection_call_finish(source, result, error) }) else { return };
    if unsafe { g_variant_is_of_type(reply, c"(s)".as_ptr()) } != FALSE {
        let address = unsafe { g_variant_get_child_value(reply, 0) };
        register_at(&borrowed(unsafe { g_variant_get_string(address, std::ptr::null_mut()) }));
        unsafe { g_variant_unref(address) };
    }
    unsafe { g_variant_unref(reply) };
}

pub(crate) fn expect_one_later() {
    if let Ok(address) = std::env::var(ADDRESS_VARIABLE) {
        return register_at(&address);
    }
    session_bus::with(|bus| {
        if bus.is_null() {
            return;
        }
        let null = std::ptr::null_mut();
        unsafe {
            g_dbus_connection_call(
                bus,
                BUS_NAME.as_ptr(),
                BUS_PATH.as_ptr(),
                BUS_NAME.as_ptr(),
                c"GetAddress".as_ptr(),
                null,
                null,
                0,
                TIMEOUT_MS,
                null,
                Some(on_address),
                null,
            );
        }
    });
}
