use std::ffi::{CStr, c_char, c_int};
use std::path::{Path, PathBuf};

use super::ffi::{
    FALSE, GError, Ptr, borrowed, connect, cstring, g_bus_get_sync, g_dbus_connection_call, g_error_free, g_object_unref,
    g_variant_new_string, g_variant_new_tuple, gbool, webkit_network_session_get_cookie_manager,
    webkit_response_policy_decision_get_response, webkit_settings_set_user_agent, webkit_uri_response_get_content_length,
    webkit_uri_response_get_http_headers,
};
use super::ffi_env::{
    g_variant_new_array, g_variant_new_int32, g_variant_new_uint32, soup_message_headers_foreach,
    webkit_settings_set_enable_javascript_markup, webkit_uri_response_get_mime_type, webkit_uri_response_get_status_code,
    webkit_uri_response_get_uri, webkit_web_view_get_settings,
};
use super::ffi_filters::webkit_response_policy_decision_is_main_frame_main_resource;
use super::registry::id_from;
use super::{cookies, download, filters, runtime, webview};
use crate::slices::env::{CookieKey, DocumentResponse, EnvEvent, NativeEmulation};
use crate::types::{Event, Reply, Store, UserScript, WebViewId};

const DECISION_RESPONSE: c_int = 2;
const SESSION_BUS: c_int = 2;
const NOTIFY_TIMEOUT_MS: c_int = 3000;
const SERVER_CHOOSES_EXPIRY: i32 = -1;
const NOTIFICATIONS_NAME: &CStr = c"org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &CStr = c"/org/freedesktop/Notifications";
const DESKTOP_ID: &CStr = c"page.pulkit.orbweave";

pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn send_notification(title: &str, body: &str) -> bool {
    let mut error: *mut GError = std::ptr::null_mut();
    let null = std::ptr::null_mut();
    let bus = unsafe { g_bus_get_sync(SESSION_BUS, null, &mut error) };
    if !error.is_null() {
        unsafe { g_error_free(error) };
    }
    if bus.is_null() {
        return false;
    }
    let (title, body) = (cstring(title), cstring(&escape_markup(body)));
    unsafe {
        let arguments: [Ptr; 8] = [
            g_variant_new_string(c"orbweave".as_ptr()),
            g_variant_new_uint32(0),
            g_variant_new_string(DESKTOP_ID.as_ptr()),
            g_variant_new_string(title.as_ptr()),
            g_variant_new_string(body.as_ptr()),
            g_variant_new_array(c"s".as_ptr(), std::ptr::null(), 0),
            g_variant_new_array(c"{sv}".as_ptr(), std::ptr::null(), 0),
            g_variant_new_int32(SERVER_CHOOSES_EXPIRY),
        ];
        g_dbus_connection_call(
            bus,
            NOTIFICATIONS_NAME.as_ptr(),
            NOTIFICATIONS_PATH.as_ptr(),
            NOTIFICATIONS_NAME.as_ptr(),
            c"Notify".as_ptr(),
            g_variant_new_tuple(arguments.as_ptr(), arguments.len()),
            null,
            0,
            NOTIFY_TIMEOUT_MS,
            null,
            None,
            null,
        );
        g_object_unref(bus);
    }
    true
}

unsafe extern "C" fn on_header(name: *const c_char, value: *const c_char, data: Ptr) {
    let headers = unsafe { &mut *data.cast::<Vec<(String, String)>>() };
    headers.push((borrowed(name), borrowed(value)));
}

fn header_pairs(response: Ptr) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let headers = unsafe { webkit_uri_response_get_http_headers(response) };
    if !headers.is_null() {
        unsafe { soup_message_headers_foreach(headers, on_header, (&raw mut pairs).cast()) };
    }
    pairs
}

fn document_response(response: Ptr) -> DocumentResponse {
    unsafe {
        DocumentResponse {
            url: borrowed(webkit_uri_response_get_uri(response)),
            status: u16::try_from(webkit_uri_response_get_status_code(response)).unwrap_or(0),
            mime: borrowed(webkit_uri_response_get_mime_type(response)),
            headers: header_pairs(response),
            length: i64::try_from(webkit_uri_response_get_content_length(response)).ok(),
        }
    }
}

unsafe extern "C" fn on_response(_view: Ptr, decision: Ptr, kind: c_int, data: Ptr) -> c_int {
    if kind == DECISION_RESPONSE && unsafe { webkit_response_policy_decision_is_main_frame_main_resource(decision) } != FALSE {
        let response = unsafe { webkit_response_policy_decision_get_response(decision) };
        if !response.is_null() {
            let response = document_response(response);
            runtime::emit(Event::Env(EnvEvent::DocumentResponse { webview: id_from(data), response }));
        }
    }
    FALSE
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"decide-policy", on_response as Ptr, data);
}

impl super::App {
    pub fn env_replace_scripts(&mut self, webview: WebViewId, scripts: Vec<UserScript>) {
        if let Some(manager) = filters::manager(webview) {
            webview::replace_scripts(manager, &scripts);
        }
    }

    pub fn env_prepare_rules(&mut self, lists: Vec<(String, String)>, reply: Reply<()>) {
        filters::prepare(lists, reply);
    }

    pub fn env_apply_rules(&mut self, webview: WebViewId, lists: Vec<(String, String)>, reply: Reply<()>) {
        filters::apply(webview, lists, reply);
    }

    pub fn env_protect(&mut self, webview: WebViewId) {
        if let Some(session) = filters::session(webview) {
            webview::protect(session);
        }
    }

    pub fn env_emulate(&mut self, webview: WebViewId, emulation: &NativeEmulation) -> Vec<&'static str> {
        let Some(view) = self.view(webview) else {
            return vec!["tab"];
        };
        let settings = unsafe { webkit_web_view_get_settings(view) };
        if let Some(agent) = &emulation.user_agent {
            let agent = cstring(agent);
            unsafe { webkit_settings_set_user_agent(settings, agent.as_ptr()) };
        }
        if let Some(enabled) = emulation.javascript {
            unsafe { webkit_settings_set_enable_javascript_markup(settings, gbool(enabled)) };
        }
        let mut unsupported = Vec::new();
        if emulation.dark.is_some() {
            unsupported.push("colorScheme");
        }
        if emulation.print == Some(true) {
            unsupported.push("media");
        }
        if emulation.device_scale.is_some() {
            unsupported.push("dpr");
        }
        unsupported
    }

    pub fn env_set_download_directory(&mut self, webview: WebViewId, dir: Option<PathBuf>) {
        download::set_directory(webview, dir);
    }

    pub fn env_cancel_download(&mut self, id: u32) -> bool {
        download::cancel(id)
    }

    pub fn env_quarantine(&mut self, _path: &Path) -> bool {
        false
    }

    pub fn env_notify(&mut self, title: &str, body: &str) -> bool {
        !crate::hidden::is_hidden() && send_notification(title, body)
    }

    pub fn env_delete_cookies(&mut self, store: Store, keys: Vec<CookieKey>, reply: Reply<usize>) {
        let session = self.session(store);
        cookies::delete(unsafe { webkit_network_session_get_cookie_manager(session) }, keys, reply);
    }
}

#[cfg(test)]
mod tests {
    use super::escape_markup;

    #[test]
    fn notification_bodies_carry_no_markup() {
        assert_eq!(escape_markup("a & <b>bold</b>"), "a &amp; &lt;b&gt;bold&lt;/b&gt;");
        assert_eq!(escape_markup("plain"), "plain");
    }
}
