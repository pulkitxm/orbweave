use std::ffi::{CStr, c_char, c_int};

use super::ffi::{
    FALSE, GError, Ptr, TRUE, borrowed, connect, error_matches, g_quark_to_string, soup_message_headers_get_one,
    webkit_navigation_action_get_modifiers, webkit_navigation_action_get_mouse_button, webkit_navigation_action_get_navigation_type,
    webkit_navigation_action_get_request, webkit_navigation_action_is_user_gesture,
    webkit_navigation_policy_decision_get_navigation_action, webkit_network_error_quark, webkit_policy_decision_download,
    webkit_policy_decision_ignore, webkit_policy_error_quark, webkit_response_policy_decision_get_response,
    webkit_response_policy_decision_is_mime_type_supported, webkit_uri_request_get_uri, webkit_uri_response_get_http_headers,
    webkit_web_view_get_estimated_load_progress, webkit_web_view_get_title, webkit_web_view_get_uri, webkit_web_view_is_playing_audio,
};
use super::ffi_env::webkit_uri_response_get_uri;
use super::ffi_filters::{webkit_response_policy_decision_is_main_frame_main_resource, webkit_uri_response_get_status_code};
use super::registry::{self, id_from};
use super::runtime;
use super::upgrade;
use super::webview::{trim_document_referrer, warned};
use crate::chrome_url::is_chrome_url;
use crate::files::is_attachment_disposition;
use crate::https_upgrade::{answer_counts_as_failure, upgrades, webkit_failure_counts};
use crate::types::{Event, WebViewId};

const LOAD_STARTED: c_int = 0;
const LOAD_REDIRECTED: c_int = 1;
const LOAD_COMMITTED: c_int = 2;
const LOAD_FINISHED: c_int = 3;
const DECISION_NAVIGATION: c_int = 0;
const DECISION_RESPONSE: c_int = 2;
const LINK_CLICKED: c_int = 0;
const CONTROL_MASK: u32 = 1 << 2;
const SUPER_MASK: u32 = 1 << 26;
const META_MASK: u32 = 1 << 28;
const MIDDLE_BUTTON: u32 = 2;
const NETWORK_CANCELLED: c_int = 302;
const FRAME_LOAD_INTERRUPTED: c_int = 102;

pub(crate) fn current_url(view: Ptr) -> String {
    borrowed(unsafe { webkit_web_view_get_uri(view) })
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"load-changed", on_load_changed as Ptr, data);
    connect(view, c"load-failed", on_load_failed as Ptr, data);
    connect(view, c"decide-policy", on_decide_policy as Ptr, data);
    connect(view, c"authenticate", on_challenge as Ptr, data);
    connect(view, c"create", on_create as Ptr, data);
    connect(view, c"notify::title", on_title as Ptr, data);
    connect(view, c"notify::uri", on_uri as Ptr, data);
    connect(view, c"notify::estimated-load-progress", on_progress as Ptr, data);
    connect(view, c"notify::is-playing-audio", on_audio as Ptr, data);
    connect(view, c"web-process-terminated", on_terminated as Ptr, data);
}

unsafe extern "C" fn on_load_changed(view: Ptr, event: c_int, data: Ptr) {
    let webview = id_from(data);
    let url = current_url(view);
    match event {
        LOAD_STARTED => {
            registry::set_load_failed(webview, false);
            upgrades(|upgrades| upgrades.started(webview));
            runtime::emit(Event::NavigationStarted { webview, url });
        }
        LOAD_REDIRECTED => upgrades(|upgrades| upgrades.answered(webview)),
        LOAD_COMMITTED => {
            upgrades(|upgrades| upgrades.arrived(webview));
            runtime::emit(Event::NavigationCommitted { webview, url });
        }
        LOAD_FINISHED if !registry::take_load_failed(webview) => runtime::emit(Event::LoadFinished { webview, url }),
        _ => {}
    }
}

pub(crate) fn error_text(error: *const GError) -> String {
    if error.is_null() {
        return "unknown error".to_string();
    }
    let (domain, code, message) = unsafe { ((*error).domain, (*error).code, borrowed((*error).message)) };
    let domain = borrowed(unsafe { g_quark_to_string(domain) });
    format!("{message} ({domain} {code})")
}

fn is_quiet_failure(error: *const GError) -> bool {
    let network = unsafe { webkit_network_error_quark() };
    let policy = unsafe { webkit_policy_error_quark() };
    error_matches(error, network, NETWORK_CANCELLED) || error_matches(error, policy, FRAME_LOAD_INTERRUPTED)
}

fn failure_counts(error: *const GError) -> bool {
    !error.is_null() && unsafe { webkit_failure_counts(&borrowed(g_quark_to_string((*error).domain)), (*error).code) }
}

unsafe extern "C" fn on_load_failed(view: Ptr, _event: c_int, failing: *const c_char, error: *mut GError, data: Ptr) -> c_int {
    let webview = id_from(data);
    registry::set_load_failed(webview, true);
    if is_quiet_failure(error) {
        upgrade::stopped(webview);
        return TRUE;
    }
    if failure_counts(error) && upgrade::fell_back(view, webview) {
        return TRUE;
    }
    let url = if failing.is_null() { current_url(view) } else { borrowed(failing) };
    runtime::emit(Event::LoadFailed { webview, url, error: error_text(error) });
    TRUE
}

unsafe extern "C" fn on_decide_policy(view: Ptr, decision: Ptr, kind: c_int, data: Ptr) -> c_int {
    match kind {
        DECISION_NAVIGATION => navigation_policy(view, id_from(data), decision),
        DECISION_RESPONSE => response_policy(view, id_from(data), decision),
        _ => FALSE,
    }
}

fn request_url(action: Ptr) -> String {
    borrowed(unsafe { webkit_uri_request_get_uri(webkit_navigation_action_get_request(action)) })
}

pub(crate) fn wants_new_tab(link: bool, modifiers: u32, button: u32) -> bool {
    link && (modifiers & (CONTROL_MASK | SUPER_MASK | META_MASK) != 0 || button == MIDDLE_BUTTON)
}

pub(crate) fn leaves_chrome(chrome: bool, url: &str) -> bool {
    chrome && !is_chrome_url(url) && !url.starts_with("about:")
}

fn navigation_policy(view: Ptr, webview: WebViewId, decision: Ptr) -> c_int {
    let action = unsafe { webkit_navigation_policy_decision_get_navigation_action(decision) };
    if action.is_null() {
        return FALSE;
    }
    let url = request_url(action);
    let chrome = registry::is_chrome(webview);
    let link = unsafe { webkit_navigation_action_get_navigation_type(action) } == LINK_CLICKED;
    let modifiers = unsafe { webkit_navigation_action_get_modifiers(action) };
    let button = unsafe { webkit_navigation_action_get_mouse_button(action) };
    if wants_new_tab(link, modifiers, button) || leaves_chrome(chrome, &url) {
        runtime::emit(Event::NewWindowRequested { webview, url, user_gesture: true });
        unsafe { webkit_policy_decision_ignore(decision) };
        return TRUE;
    }
    if !chrome && is_chrome_url(&url) {
        unsafe { webkit_policy_decision_ignore(decision) };
        return TRUE;
    }
    if chrome {
        return FALSE;
    }
    upgrade::decide(view, webview, decision, action, url);
    TRUE
}

fn response_header(decision: Ptr, name: &CStr) -> Option<String> {
    let response = unsafe { webkit_response_policy_decision_get_response(decision) };
    if response.is_null() {
        return None;
    }
    let headers = unsafe { webkit_uri_response_get_http_headers(response) };
    if headers.is_null() {
        return None;
    }
    let value = unsafe { soup_message_headers_get_one(headers, name.as_ptr()) };
    (!value.is_null()).then(|| borrowed(value))
}

fn response_status(decision: Ptr) -> u32 {
    let response = unsafe { webkit_response_policy_decision_get_response(decision) };
    if response.is_null() { 0 } else { unsafe { webkit_uri_response_get_status_code(response) } }
}

fn response_url(decision: Ptr) -> String {
    let response = unsafe { webkit_response_policy_decision_get_response(decision) };
    if response.is_null() { String::new() } else { borrowed(unsafe { webkit_uri_response_get_uri(response) }) }
}

fn is_attachment(decision: Ptr) -> bool {
    response_header(decision, c"Content-Disposition").is_some_and(|value| is_attachment_disposition(&value))
}

fn response_policy(view: Ptr, webview: WebViewId, decision: Ptr) -> c_int {
    let supported = unsafe { webkit_response_policy_decision_is_mime_type_supported(decision) } != FALSE;
    if unsafe { webkit_response_policy_decision_is_main_frame_main_resource(decision) } != FALSE {
        if warned(webview, &response_url(decision)) {
            unsafe { webkit_policy_decision_ignore(decision) };
            return TRUE;
        }
        let started = upgrades(|upgrades| upgrades.running(webview)).is_some();
        if started && answer_counts_as_failure(response_status(decision), supported) && upgrade::fell_back(view, webview) {
            unsafe { webkit_policy_decision_ignore(decision) };
            return TRUE;
        }
        upgrades(|upgrades| upgrades.arrived(webview));
        trim_document_referrer(webview, &response_header(decision, c"Referrer-Policy").unwrap_or_default());
    }
    if supported && !is_attachment(decision) {
        return FALSE;
    }
    unsafe { webkit_policy_decision_download(decision) };
    TRUE
}

unsafe extern "C" fn on_challenge(_view: Ptr, _request: Ptr, data: Ptr) -> c_int {
    upgrades(|upgrades| upgrades.answered(id_from(data)));
    FALSE
}

unsafe extern "C" fn on_create(_view: Ptr, action: Ptr, data: Ptr) -> Ptr {
    if !action.is_null() {
        let user_gesture = unsafe { webkit_navigation_action_is_user_gesture(action) } != FALSE;
        runtime::emit(Event::NewWindowRequested { webview: id_from(data), url: request_url(action), user_gesture });
    }
    std::ptr::null_mut()
}

unsafe extern "C" fn on_title(view: Ptr, _spec: Ptr, data: Ptr) {
    let title = borrowed(unsafe { webkit_web_view_get_title(view) });
    runtime::emit(Event::TitleChanged { webview: id_from(data), title });
}

unsafe extern "C" fn on_uri(view: Ptr, _spec: Ptr, data: Ptr) {
    runtime::emit(Event::UrlChanged { webview: id_from(data), url: current_url(view) });
}

unsafe extern "C" fn on_progress(view: Ptr, _spec: Ptr, data: Ptr) {
    let progress = unsafe { webkit_web_view_get_estimated_load_progress(view) };
    runtime::emit(Event::ProgressChanged { webview: id_from(data), progress });
}

unsafe extern "C" fn on_audio(view: Ptr, _spec: Ptr, data: Ptr) {
    let playing = unsafe { webkit_web_view_is_playing_audio(view) } != FALSE;
    runtime::emit(Event::AudioChanged { webview: id_from(data), playing });
}

unsafe extern "C" fn on_terminated(_view: Ptr, _reason: c_int, data: Ptr) {
    runtime::emit(Event::WebProcessTerminated { webview: id_from(data) });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_or_middle_clicks_open_new_tabs() {
        assert!(wants_new_tab(true, CONTROL_MASK, 1));
        assert!(wants_new_tab(true, 0, MIDDLE_BUTTON));
        assert!(!wants_new_tab(true, 0, 1));
        assert!(!wants_new_tab(false, CONTROL_MASK, 1));
        assert!(!wants_new_tab(true, 1, 1));
    }

    #[test]
    fn chrome_navigation_away_opens_a_tab() {
        assert!(leaves_chrome(true, "https://example.com/"));
        assert!(!leaves_chrome(true, "orbweave://chrome/index.html"));
        assert!(!leaves_chrome(true, "about:blank"));
        assert!(!leaves_chrome(false, "https://example.com/"));
    }
}
