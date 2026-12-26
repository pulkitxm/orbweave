use serde_json::Value;

use super::ffi::{GError, Ptr, cstring, g_object_unref, take_error};
use super::ffi_filters::{
    g_tls_certificate_new_from_file, webkit_network_proxy_settings_free, webkit_network_proxy_settings_new,
    webkit_network_session_allow_tls_certificate_for_host, webkit_network_session_set_proxy_settings,
};

const VARIABLE: &str = "ORBWEAVE_TEST_NETWORK";
const PROXY_CUSTOM: i32 = 2;

fn trust(session: Ptr, host: &str, path: &str) {
    let mut error: *mut GError = std::ptr::null_mut();
    let certificate = unsafe { g_tls_certificate_new_from_file(cstring(path).as_ptr(), &mut error) };
    if certificate.is_null() {
        eprintln!("orbweave-platform: {VARIABLE}: {path}: {}", take_error(error));
        return;
    }
    unsafe {
        webkit_network_session_allow_tls_certificate_for_host(session, certificate, cstring(host).as_ptr());
        g_object_unref(certificate);
    }
}

pub(crate) fn apply(session: Ptr) {
    let Some(value) = std::env::var(VARIABLE).ok().filter(|_| cfg!(debug_assertions)) else {
        return;
    };
    let plan: Value = serde_json::from_str(&value).unwrap_or_default();
    if let Some(proxy) = plan["proxy"].as_str() {
        unsafe {
            let settings = webkit_network_proxy_settings_new(cstring(proxy).as_ptr(), std::ptr::null());
            webkit_network_session_set_proxy_settings(session, PROXY_CUSTOM, settings);
            webkit_network_proxy_settings_free(settings);
        }
    }
    for (host, path) in plan["trust"].as_object().into_iter().flatten() {
        trust(session, host, path.as_str().unwrap_or_default());
    }
}
