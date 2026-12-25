use std::ffi::{CStr, c_int};
use std::path::{Path, PathBuf};

use super::ffi::{
    GError, Ptr, cstring, g_bus_get_sync, g_dbus_connection_call, g_error_free, g_object_unref, g_variant_new_string, g_variant_new_tuple,
    gbool, webkit_network_session_get_cookie_manager, webkit_settings_set_user_agent,
};
use super::ffi_env::{
    g_variant_new_array, g_variant_new_int32, g_variant_new_uint32, webkit_settings_set_enable_javascript_markup,
    webkit_web_view_get_settings,
};
use super::{UNSUPPORTED, cookies, download, filters, webview};
use crate::slices::env::{CookieKey, NativeEmulation, Overlay, RecorderOptions, RecordingSummary};
use crate::types::{Reply, Store, UserScript, WebViewId};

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

    pub fn env_pdf_text(&mut self, _path: &Path) -> Option<String> {
        None
    }

    pub fn env_delete_cookies(&mut self, store: Store, keys: Vec<CookieKey>, reply: Reply<usize>) {
        let session = self.session(store);
        cookies::delete(unsafe { webkit_network_session_get_cookie_manager(session) }, keys, reply);
    }

    pub fn env_jpeg(&mut self, _webview: WebViewId, _max_width: u32, _quality: f64, reply: Reply<Vec<u8>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_start(&mut self, options: RecorderOptions) -> Result<u32, String> {
        drop(options);
        Err(UNSUPPORTED.to_string())
    }

    pub fn env_record_frame(
        &mut self,
        _id: u32,
        _webview: WebViewId,
        overlay: Overlay,
        _pts_ms: u64,
        _skip_unchanged: bool,
        reply: Reply<bool>,
    ) {
        drop(overlay);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_finish(&mut self, _id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        drop(poster);
        reply(self, Err(UNSUPPORTED.to_string()));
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
