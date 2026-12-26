use std::ffi::{CStr, c_int};

use serde_json::json;

use super::dispatch;
use super::ffi::{
    AsyncReady, FALSE, GError, Ptr, borrowed, cstring, g_error_free, g_object_ref, g_object_unref, jsc_value_to_string, owned,
    soup_message_headers_get_one, webkit_navigation_action_get_navigation_type, webkit_navigation_action_get_request,
    webkit_navigation_action_is_user_gesture, webkit_policy_decision_ignore, webkit_web_view_evaluate_javascript, webkit_web_view_load_uri,
};
use super::ffi_filters::{
    webkit_navigation_action_is_redirect, webkit_uri_request_get_http_method, webkit_web_view_evaluate_javascript_finish,
    webkit_web_view_is_loading,
};
use super::ffi_page::{
    soup_message_headers_replace, webkit_uri_request_get_http_headers, webkit_uri_request_new, webkit_web_view_load_request,
};
use super::filters::allow_navigation;
use super::navigation::current_url;
use super::registry;
use super::webview::{world_name, world_ptr};
use crate::https_upgrade::{ANSWER_LIMIT, Entry, Load, SCRIPT, Secure, upgrades};
use crate::types::{UserScript, WebViewId, World};

const LINK_CLICKED: c_int = 0;
const FORM_SUBMITTED: c_int = 1;
const BACK_FORWARD: c_int = 2;
const OTHER: c_int = 5;

struct Asked {
    view: Ptr,
    webview: WebViewId,
    decision: Ptr,
    load: Load,
}

pub(crate) fn script() -> UserScript {
    UserScript { source: SCRIPT.to_owned(), world: World::Agent, all_frames: false }
}

fn enabled() -> bool {
    crate::protections().https_upgrade
}

fn run(view: Ptr, source: &str, done: Option<AsyncReady>, data: Ptr) {
    let source = cstring(source);
    let world = world_name(World::Agent);
    let null = std::ptr::null_mut();
    unsafe { webkit_web_view_evaluate_javascript(view, source.as_ptr(), -1, world_ptr(&world), std::ptr::null(), null, done, data) };
}

fn load(view: Ptr, load: &Load) {
    let address = cstring(&load.address);
    match (&load.entry, &load.referrer) {
        (Entry::Replace, _) => run(view, &format!("location.replace({})", json!(load.address)), None, std::ptr::null_mut()),
        (Entry::New, None) => unsafe { webkit_web_view_load_uri(view, address.as_ptr()) },
        (Entry::New, Some(referrer)) => unsafe {
            let referrer = cstring(referrer);
            let request = webkit_uri_request_new(address.as_ptr());
            soup_message_headers_replace(webkit_uri_request_get_http_headers(request), c"Referer".as_ptr(), referrer.as_ptr());
            webkit_web_view_load_request(view, request);
            g_object_unref(request);
        },
    }
}

fn load_later(view: Ptr, webview: WebViewId, plain: Load) {
    dispatch::idle(move || {
        if registry::id_for(view) == Some(webview) && upgrades(|upgrades| upgrades.falling_back(webview)) {
            load(view, &plain);
        }
    });
}

fn attempt(view: Ptr, webview: WebViewId, secure: Secure) {
    load(view, &secure.load);
    dispatch::after(ANSWER_LIMIT, move || {
        if registry::id_for(view) != Some(webview) {
            return;
        }
        if unsafe { webkit_web_view_is_loading(view) } == FALSE {
            upgrades(|upgrades| upgrades.cancelled(webview, secure.number));
        } else if let Some(plain) = upgrades(|upgrades| upgrades.timed_out(webview, secure.number)) {
            load(view, &plain);
        }
    });
}

pub(crate) fn open(view: Ptr, address: &str) {
    let webview = registry::id_for(view);
    let secure = webview.and_then(|webview| Some((webview, upgrades(|upgrades| upgrades.open(webview, address, enabled()))?)));
    match secure {
        Some((webview, secure)) => attempt(view, webview, secure),
        None => load(view, &Load { address: address.to_owned(), ..Load::default() }),
    }
}

fn header(request: Ptr, name: &CStr) -> Option<String> {
    let headers = unsafe { webkit_uri_request_get_http_headers(request) };
    if headers.is_null() {
        return None;
    }
    let value = unsafe { soup_message_headers_get_one(headers, name.as_ptr()) };
    (!value.is_null()).then(|| borrowed(value))
}

pub(crate) fn decide(view: Ptr, webview: WebViewId, decision: Ptr, action: Ptr, url: String) {
    let request = unsafe { webkit_navigation_action_get_request(action) };
    let redirected = unsafe { webkit_navigation_action_is_redirect(action) } != FALSE;
    let kind = unsafe { webkit_navigation_action_get_navigation_type(action) };
    if !redirected && (kind == BACK_FORWARD || unsafe { webkit_navigation_action_is_user_gesture(action) } != FALSE) {
        upgrades(|upgrades| upgrades.user_acted(webview));
    }
    let method = borrowed(unsafe { webkit_uri_request_get_http_method(request) });
    let moves = matches!(kind, LINK_CLICKED | FORM_SUBMITTED | OTHER) && method.eq_ignore_ascii_case("GET");
    if !moves || !upgrades(|upgrades| upgrades.applies_to(&url, enabled())) {
        allow_navigation(decision, &url);
        return;
    }
    let load = Load { address: url, referrer: header(request, c"Referer"), entry: Entry::New };
    if redirected {
        let address = load.address.clone();
        let main = current_url(view) == address && upgrades(|upgrades| upgrades.moving(webview));
        let secure = if main { upgrades(|upgrades| upgrades.redirect(webview, load, enabled())) } else { None };
        settle(view, webview, decision, &address, secure);
        return;
    }
    let question = format!("orbweaveMoving({kind}, {})", json!(load.address));
    let (view, decision) = unsafe { (g_object_ref(view), g_object_ref(decision)) };
    run(view, &question, Some(on_answer), Box::into_raw(Box::new(Asked { view, webview, decision, load })).cast());
}

fn settle(view: Ptr, webview: WebViewId, decision: Ptr, url: &str, secure: Option<Secure>) {
    match secure {
        Some(secure) => {
            unsafe { webkit_policy_decision_ignore(decision) };
            attempt(view, webview, secure);
        }
        None => allow_navigation(decision, url),
    }
}

fn answer(view: Ptr, result: Ptr) -> String {
    let mut error: *mut GError = std::ptr::null_mut();
    let value = unsafe { webkit_web_view_evaluate_javascript_finish(view, result, &mut error) };
    if value.is_null() {
        if !error.is_null() {
            unsafe { g_error_free(error) };
        }
        return String::new();
    }
    let text = owned(unsafe { jsc_value_to_string(value) }).unwrap_or_default();
    unsafe { g_object_unref(value) };
    text
}

unsafe extern "C" fn on_answer(_view: Ptr, result: Ptr, data: Ptr) {
    let Asked { view, webview, decision, mut load } = *unsafe { Box::from_raw(data.cast::<Asked>()) };
    let entry = Entry::parse(&answer(view, result));
    if registry::id_for(view) == Some(webview) {
        let address = load.address.clone();
        let secure = entry.and_then(|entry| {
            load.entry = entry;
            upgrades(|upgrades| upgrades.follow(webview, load, enabled()))
        });
        settle(view, webview, decision, &address, secure);
    } else {
        unsafe { webkit_policy_decision_ignore(decision) };
    }
    unsafe {
        g_object_unref(decision);
        g_object_unref(view);
    }
}

pub(crate) fn fell_back(view: Ptr, webview: WebViewId) -> bool {
    let plain = upgrades(|upgrades| {
        let number = upgrades.running(webview);
        upgrades.failed(webview, number)
    });
    plain.map(|plain| load_later(view, webview, plain)).is_some()
}

pub(crate) fn stopped(webview: WebViewId) {
    upgrades(|upgrades| {
        if let Some(number) = upgrades.running(webview) {
            upgrades.cancelled(webview, number);
        }
    });
}
