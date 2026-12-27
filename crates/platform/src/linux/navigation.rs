use std::ffi::{CStr, c_char, c_int};
use std::time::Duration;

use super::app::App;
use super::asked;
use super::dispatch;
use super::ffi::{
    FALSE, GError, Ptr, TRUE, borrowed, connect, cstring, error_matches, g_quark_to_string, soup_message_headers_get_one,
    webkit_navigation_action_get_modifiers, webkit_navigation_action_get_mouse_button, webkit_navigation_action_get_navigation_type,
    webkit_navigation_action_get_request, webkit_navigation_action_is_user_gesture,
    webkit_navigation_policy_decision_get_navigation_action, webkit_network_error_quark, webkit_policy_decision_download,
    webkit_policy_decision_ignore, webkit_policy_error_quark, webkit_response_policy_decision_get_response,
    webkit_response_policy_decision_is_mime_type_supported, webkit_uri_request_get_uri, webkit_uri_response_get_http_headers,
    webkit_web_view_get_estimated_load_progress, webkit_web_view_get_is_web_process_responsive, webkit_web_view_get_title,
    webkit_web_view_get_uri, webkit_web_view_is_playing_audio, webkit_web_view_load_alternate_html,
};
use super::ffi_env::{g_network_monitor_get_default, g_network_monitor_get_network_available, webkit_uri_response_get_uri};
use super::ffi_filters::{
    webkit_navigation_action_is_redirect, webkit_response_policy_decision_is_main_frame_main_resource, webkit_uri_request_get_http_method,
    webkit_uri_response_get_status_code, webkit_web_view_is_loading,
};
use super::menu::{CONTROL_MASK, SHIFT_MASK};
use super::presented::once_presented;
use super::registry::{self, FailurePage, id_from};
use super::upgrade;
use super::webview::{open_address, trim_document_referrer, warned};
use super::{layout, runtime, theme};
use crate::certificates;
use crate::chrome_url::is_chrome_url;
use crate::failure::{Failure, failure_html};
use crate::files::is_attachment_disposition;
use crate::https_upgrade::{answer_counts_as_failure, upgrades, webkit_failure_counts};
use crate::slices::EnvEvent;
use crate::types::{Event, WebViewId, World};

const LOAD_STARTED: c_int = 0;
const LOAD_REDIRECTED: c_int = 1;
const LOAD_COMMITTED: c_int = 2;
const LOAD_FINISHED: c_int = 3;
const DECISION_NAVIGATION: c_int = 0;
const DECISION_RESPONSE: c_int = 2;
const LINK_CLICKED: c_int = 0;
const SUPER_MASK: u32 = 1 << 26;
const META_MASK: u32 = 1 << 28;
const MIDDLE_BUTTON: u32 = 2;
const NETWORK_CANCELLED: c_int = 302;
const FRAME_LOAD_INTERRUPTED: c_int = 102;
const PLUGIN_HANDLES_LOAD: c_int = 204;
const IO_ERRORS: &str = "g-io-error-quark";
const IO_CANCELLED: c_int = 19;
const REPEAT_AFTER: Duration = Duration::from_millis(50);
const DRAWN: &str = "await new Promise((drawn) => {
    const look = () => {
        const begun = document.body || document.readyState !== \"loading\";
        requestAnimationFrame(begun ? () => requestAnimationFrame(drawn) : look);
    };
    look();
});";

pub(crate) fn current_url(view: Ptr) -> String {
    borrowed(unsafe { webkit_web_view_get_uri(view) })
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"load-changed", on_load_changed as Ptr, data);
    connect(view, c"load-failed", on_load_failed as Ptr, data);
    connect(view, c"load-failed-with-tls-errors", on_bad_certificate as Ptr, data);
    connect(view, c"decide-policy", on_decide_policy as Ptr, data);
    connect(view, c"authenticate", on_challenge as Ptr, data);
    connect(view, c"create", on_create as Ptr, data);
    connect(view, c"notify::title", on_title as Ptr, data);
    connect(view, c"notify::uri", on_uri as Ptr, data);
    connect(view, c"notify::estimated-load-progress", on_progress as Ptr, data);
    connect(view, c"notify::is-playing-audio", on_audio as Ptr, data);
    connect(view, c"web-process-terminated", on_terminated as Ptr, data);
    connect(view, c"notify::is-web-process-responsive", on_responsive as Ptr, data);
}

fn color_once_drawn(webview: WebViewId, loaded: bool) {
    if registry::tinted_page(webview).is_none() {
        return;
    }
    let shown = move |_: &mut App, drawn: Result<String, String>| {
        if (drawn.is_ok() || loaded)
            && let Some(view) = registry::tinted_page(webview)
        {
            once_presented(view, move || {
                registry::stops_being_blank(webview);
                if let Some(view) = registry::tinted_page(webview) {
                    theme::color_shown(view);
                }
            });
        }
    };
    runtime::schedule(move |app| app.eval(webview, World::Agent, DRAWN, Box::new(shown)));
}

unsafe extern "C" fn on_load_changed(view: Ptr, event: c_int, data: Ptr) {
    let webview = id_from(data);
    let url = current_url(view);
    registry::set_printable(webview, event >= LOAD_COMMITTED);
    if event >= LOAD_COMMITTED {
        layout::set_painted(view, true);
    }
    if event >= LOAD_COMMITTED && url != "about:blank" && !registry::is_chrome(webview) {
        color_once_drawn(webview, event == LOAD_FINISHED);
    }
    if loads_failure_page(webview, event) {
        if event == LOAD_FINISHED
            && let Some(address) = registry::take_held_address(webview)
        {
            open_address(view, webview, &address);
        }
        return;
    }
    match event {
        LOAD_STARTED => {
            registry::load_started(webview, &url);
            upgrades(|upgrades| upgrades.started(webview));
            runtime::emit(Event::NavigationStarted { webview, url });
        }
        LOAD_REDIRECTED => upgrades(|upgrades| upgrades.answered(webview)),
        LOAD_COMMITTED if refused(&registry::loading(webview), &url) => {
            asked::forget(webview);
            registry::set_load_failed(webview, true);
            let url = registry::loading(webview);
            let error = "WebKit refuses this address or its port";
            runtime::emit(Event::LoadFailed { webview, url: url.clone(), error: error.to_string() });
            show_failure(view, webview, &url, Failure::of_refused_address(&url), error);
        }
        LOAD_COMMITTED => {
            upgrades(|upgrades| upgrades.arrived(webview));
            registry::load_settled(webview);
            asked::arrived(view, webview);
            runtime::emit(Event::NavigationCommitted { webview, url });
        }
        LOAD_FINISHED if !registry::take_load_failed(webview) && !asked::holds_finish(webview, &url) => {
            runtime::emit(Event::LoadFinished { webview, url });
        }
        _ => {}
    }
}

fn refused(asked: &str, shown: &str) -> bool {
    shown == "about:blank" && (asked.starts_with("http://") || asked.starts_with("https://"))
}

fn loads_failure_page(webview: WebViewId, event: c_int) -> bool {
    match (registry::failure_page(webview), event) {
        (FailurePage::Asked, LOAD_STARTED) => {
            registry::set_load_failed(webview, false);
            registry::set_failure_page(webview, FailurePage::Loading);
            true
        }
        (FailurePage::Loading, LOAD_STARTED) => {
            registry::set_failure_page(webview, FailurePage::None);
            registry::take_held_address(webview);
            false
        }
        (FailurePage::Loading, LOAD_FINISHED) => {
            registry::set_failure_page(webview, FailurePage::None);
            true
        }
        (FailurePage::Loading, _) => true,
        _ => false,
    }
}

fn plays_media(error: *const GError) -> bool {
    unsafe { (*error).code == PLUGIN_HANDLES_LOAD }
}

fn show_failure(view: Ptr, webview: WebViewId, url: &str, failure: Failure, detail: &str) {
    if registry::is_chrome(webview) {
        return;
    }
    registry::set_failure_page(webview, FailurePage::Asked);
    let (html, address) = (cstring(&failure_html(url, failure, detail)), cstring(url));
    let base = if url.starts_with("file:") { address.as_ptr() } else { std::ptr::null() };
    unsafe { webkit_web_view_load_alternate_html(view, html.as_ptr(), address.as_ptr(), base) };
}

fn failure_of(error: *const GError) -> Failure {
    let online = unsafe { g_network_monitor_get_network_available(g_network_monitor_get_default()) } != FALSE;
    Failure::from_glib(&borrowed(unsafe { g_quark_to_string((*error).domain) }), unsafe { (*error).code }, online)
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

fn dropped_by_the_engine(error: *const GError) -> bool {
    !error.is_null() && unsafe { borrowed(g_quark_to_string((*error).domain)) == IO_ERRORS && (*error).code == IO_CANCELLED }
}

fn load_once_more(view: Ptr, webview: WebViewId, url: String) {
    dispatch::after(REPEAT_AFTER, move || {
        if registry::id_for(view) == Some(webview) && unsafe { webkit_web_view_is_loading(view) } == FALSE {
            open_address(view, webview, &url);
        }
    });
}

fn failure_counts(error: *const GError) -> bool {
    !error.is_null() && unsafe { webkit_failure_counts(&borrowed(g_quark_to_string((*error).domain)), (*error).code) }
}

unsafe extern "C" fn on_load_failed(view: Ptr, _event: c_int, failing: *const c_char, error: *mut GError, data: Ptr) -> c_int {
    let webview = id_from(data);
    registry::set_load_failed(webview, true);
    if is_quiet_failure(error) {
        asked::answered(webview, &borrowed(failing));
        upgrade::stopped(webview);
        return TRUE;
    }
    asked::forget(webview);
    if failure_counts(error) && upgrade::fell_back(view, webview) {
        return TRUE;
    }
    let url = if failing.is_null() { current_url(view) } else { borrowed(failing) };
    if dropped_by_the_engine(error) && registry::may_repeat(webview, &url) {
        load_once_more(view, webview, url);
        return TRUE;
    }
    registry::load_settled(webview);
    runtime::emit(Event::LoadFailed { webview, url: url.clone(), error: error_text(error) });
    if !error.is_null() && !plays_media(error) {
        show_failure(view, webview, &url, failure_of(error), &error_text(error));
    }
    TRUE
}

unsafe extern "C" fn on_bad_certificate(view: Ptr, failing: *const c_char, _certificate: Ptr, flags: u32, data: Ptr) -> c_int {
    let webview = id_from(data);
    registry::set_load_failed(webview, true);
    asked::forget(webview);
    if !upgrade::fell_back(view, webview) {
        let (url, faults) = (borrowed(failing), certificates::from_glib(flags));
        registry::load_settled(webview);
        runtime::emit(Event::Env(EnvEvent::BadCertificate { webview, url, faults }));
    }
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
    let new_tab = wants_new_tab(link, modifiers, button);
    if new_tab || leaves_chrome(chrome, &url) {
        let behind = new_tab && !chrome && modifiers & SHIFT_MASK == 0;
        runtime::emit(Event::NewWindowRequested { webview, url, user_gesture: true, behind });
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
    let method = borrowed(unsafe { webkit_uri_request_get_http_method(webkit_navigation_action_get_request(action)) });
    registry::asked_for(webview, &url, !method.eq_ignore_ascii_case("GET"));
    asked::decided(webview, &url, unsafe { webkit_navigation_action_is_redirect(action) } != FALSE);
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
        asked::answered(webview, &response_url(decision));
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
        runtime::emit(Event::NewWindowRequested { webview: id_from(data), url: request_url(action), user_gesture, behind: false });
    }
    std::ptr::null_mut()
}

unsafe extern "C" fn on_title(view: Ptr, _spec: Ptr, data: Ptr) {
    let title = borrowed(unsafe { webkit_web_view_get_title(view) });
    runtime::emit(Event::TitleChanged { webview: id_from(data), title });
}

unsafe extern "C" fn on_uri(view: Ptr, _spec: Ptr, data: Ptr) {
    let (webview, url) = (id_from(data), current_url(view));
    if !refused(&registry::loading(webview), &url) {
        runtime::emit(Event::UrlChanged { webview, url });
    }
}

unsafe extern "C" fn on_progress(view: Ptr, _spec: Ptr, data: Ptr) {
    let progress = unsafe { webkit_web_view_get_estimated_load_progress(view) };
    runtime::emit(Event::ProgressChanged { webview: id_from(data), progress });
}

unsafe extern "C" fn on_audio(view: Ptr, _spec: Ptr, data: Ptr) {
    let playing = unsafe { webkit_web_view_is_playing_audio(view) } != FALSE;
    runtime::emit(Event::AudioChanged { webview: id_from(data), playing });
}

unsafe extern "C" fn on_terminated(view: Ptr, _reason: c_int, data: Ptr) {
    let webview = id_from(data);
    layout::set_painted(view, !registry::is_hosted(webview));
    registry::set_printable(webview, false);
    registry::set_failure_page(webview, FailurePage::None);
    registry::take_held_address(webview);
    runtime::emit(Event::WebProcessTerminated { webview });
}

unsafe extern "C" fn on_responsive(view: Ptr, _spec: Ptr, data: Ptr) {
    if unsafe { webkit_web_view_get_is_web_process_responsive(view) } == FALSE {
        runtime::emit(Event::WebProcessUnresponsive { webview: id_from(data) });
    }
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
    fn a_blank_page_in_place_of_a_web_address_is_a_refusal() {
        assert!(refused("http://127.0.0.1:1/", "about:blank"));
        assert!(!refused("http://127.0.0.1:8080/", "http://127.0.0.1:8080/"));
        assert!(!refused("about:blank", "about:blank"));
        assert!(!refused("", "about:blank"));
    }

    #[test]
    fn chrome_navigation_away_opens_a_tab() {
        assert!(leaves_chrome(true, "https://example.com/"));
        assert!(!leaves_chrome(true, "orbweave://chrome/index.html"));
        assert!(!leaves_chrome(true, "about:blank"));
        assert!(!leaves_chrome(false, "https://example.com/"));
    }
}
