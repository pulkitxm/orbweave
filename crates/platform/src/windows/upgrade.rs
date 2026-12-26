use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_NAVIGATION_KIND, COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD, COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT,
    COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW, COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL,
    COREWEBVIEW2_WEB_ERROR_STATUS, ICoreWebView2, ICoreWebView2_14, ICoreWebView2NavigationStartingEventArgs,
    ICoreWebView2NavigationStartingEventArgs3, ICoreWebView2ServerCertificateErrorDetectedEventArgs,
};
use webview2_com::ServerCertificateErrorDetectedEventHandler;
use windows::core::{BOOL, Interface};

use super::cdp;
use super::dispatch::{self, Pending};
use super::events;
use super::runtime;
use super::scripting;
use super::strings::{error_text, hstring, read};
use super::test_network;
use crate::certificates::{self, CertificateFault};
use crate::https_upgrade::{ANSWER_LIMIT, Entry, Load, Secure, upgrades};
use crate::slices::EnvEvent;
use crate::types::{Event, Reply, WebViewId, World};

thread_local! {
    static DISTRUSTED: RefCell<HashMap<WebViewId, (String, CertificateFault)>> = RefCell::new(HashMap::new());
}

const OTHER: i32 = 5;
const PAGE_LIMIT: Duration = Duration::from_millis(500);
const POST_HEADERS: [&str; 2] = ["Content-Type", "Origin"];

fn enabled() -> bool {
    crate::protections().https_upgrade
}

fn load(webview: &ICoreWebView2, id: WebViewId, load: &Load) {
    if load.entry == Entry::Replace {
        cdp::fire(webview, "Runtime.evaluate", &json!({ "expression": format!("location.replace({})", json!(load.address)) }));
        return;
    }
    if let Err(error) = unsafe { webview.Navigate(&hstring(&load.address)) } {
        runtime::emit(Event::LoadFailed { webview: id, url: load.address.clone(), error: error_text(&error) });
    }
}

fn watch(webview: &ICoreWebView2, id: WebViewId, number: u64) {
    let webview = webview.clone();
    dispatch::after(ANSWER_LIMIT, move || {
        if let Some(plain) = upgrades(|upgrades| upgrades.timed_out(id, number)) {
            load(&webview, id, &plain);
        }
    });
}

pub(crate) fn open(webview: &ICoreWebView2, id: WebViewId, address: &str) {
    match upgrades(|upgrades| upgrades.open(id, address, enabled())) {
        Some(secure) => {
            load(webview, id, &secure.load);
            watch(webview, id, secure.number);
        }
        None => load(webview, id, &Load { address: address.to_owned(), ..Load::default() }),
    }
}

fn flag(value: impl FnOnce(*mut BOOL) -> windows::core::Result<()>) -> bool {
    let mut set = BOOL::default();
    value(&mut set).is_ok() && set.as_bool()
}

fn sends_data(args: &ICoreWebView2NavigationStartingEventArgs) -> bool {
    let Ok(headers) = (unsafe { args.RequestHeaders() }) else {
        return true;
    };
    POST_HEADERS.iter().any(|name| {
        let mut found = BOOL::default();
        unsafe { headers.Contains(&hstring(name), &mut found) }.is_err() || found.as_bool()
    })
}

fn kind_of(args: &ICoreWebView2NavigationStartingEventArgs) -> Option<COREWEBVIEW2_NAVIGATION_KIND> {
    let mut kind = COREWEBVIEW2_NAVIGATION_KIND::default();
    let args = args.cast::<ICoreWebView2NavigationStartingEventArgs3>().ok()?;
    unsafe { args.NavigationKind(&mut kind) }.ok()?;
    Some(kind)
}

fn secure_address(id: WebViewId, args: &ICoreWebView2NavigationStartingEventArgs, url: &str, redirected: bool) -> Option<Secure> {
    let kind = kind_of(args);
    let by_user = flag(|value| unsafe { args.IsUserInitiated(value) }) || kind == Some(COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD);
    if by_user && !redirected {
        upgrades(|upgrades| upgrades.user_acted(id));
    }
    if !upgrades(|upgrades| upgrades.applies_to(url, enabled()))
        || kind != Some(COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT)
        || sends_data(args)
    {
        return None;
    }
    let load = Load { address: url.to_owned(), ..Load::default() };
    upgrades(|upgrades| if redirected { upgrades.redirect(id, load, enabled()) } else { upgrades.follow(id, load, enabled()) })
}

fn proceed(webview: &ICoreWebView2, id: WebViewId, secure: Secure) {
    let entry = secure.load.entry;
    if upgrades(|upgrades| upgrades.waiting(id, secure.number).map(|plain| plain.entry = entry).is_some()) {
        load(webview, id, &secure.load);
        watch(webview, id, secure.number);
    }
}

fn ask(webview: ICoreWebView2, id: WebViewId, mut secure: Secure, url: &str) {
    let Some(world) = scripting::world_name(id) else {
        return proceed(&webview, id, secure);
    };
    let question = format!("return orbweaveMoving({OTHER}, {})", json!(url));
    let target = webview.clone();
    let reply: Reply<String> = Box::new(move |_, answer| {
        secure.load.entry = answer.ok().and_then(|answer| Entry::parse(&answer)).unwrap_or_default();
        proceed(&webview, id, secure);
    });
    scripting::evaluate(&target, World::Agent, &world, &question, Pending::new(reply, PAGE_LIMIT));
}

pub(crate) fn warn(id: WebViewId, url: &str) {
    upgrades(|upgrades| {
        if let Some(number) = upgrades.running(id) {
            upgrades.cancelled(id, number);
        }
    });
    runtime::emit(Event::Env(EnvEvent::DangerousSite { webview: id, url: url.to_owned() }));
}

pub(crate) fn takes_over(id: WebViewId, webview: &ICoreWebView2, args: &ICoreWebView2NavigationStartingEventArgs, url: &str) -> bool {
    let redirected = flag(|value| unsafe { args.IsRedirected(value) });
    if let Some(secure) = secure_address(id, args, url, redirected) {
        let (webview, url) = (webview.clone(), url.to_owned());
        dispatch::after(Duration::ZERO, move || if redirected { proceed(&webview, id, secure) } else { ask(webview, id, secure, &url) });
        return true;
    }
    upgrades(|upgrades| if redirected { upgrades.answered(id) } else { upgrades.started(id) });
    false
}

pub(crate) fn fall_back(id: WebViewId, webview: &ICoreWebView2, failed: String, mut plain: Load) {
    let webview = webview.clone();
    dispatch::after(Duration::ZERO, move || {
        if !upgrades(|upgrades| upgrades.falling_back(id)) {
            return;
        }
        if events::source(&webview) == failed {
            plain.entry = Entry::Replace;
        }
        load(&webview, id, &plain);
    });
}

fn distrust(id: WebViewId, url: String, args: &ICoreWebView2ServerCertificateErrorDetectedEventArgs) {
    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    if unsafe { args.ErrorStatus(&mut status) }.is_err() {
        return;
    }
    let mut valid_from = 0.0;
    let dated = unsafe { args.ServerCertificate().and_then(|certificate| certificate.ValidFrom(&mut valid_from)) }.is_ok();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_secs_f64()).unwrap_or_default();
    if let Some(fault) = certificates::from_webview2(status.0, dated.then_some(valid_from), now) {
        DISTRUSTED.with_borrow_mut(|distrusted| distrusted.insert(id, (url, fault)));
    }
}

pub(crate) fn distrusted(id: WebViewId, url: &str) -> Option<CertificateFault> {
    DISTRUSTED.with_borrow_mut(|distrusted| distrusted.remove(&id)).filter(|(address, _)| address == url).map(|(_, fault)| fault)
}

pub(crate) fn forget_distrusted(id: WebViewId) {
    DISTRUSTED.with_borrow_mut(|distrusted| distrusted.remove(&id));
}

pub(crate) fn attach(id: WebViewId, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    let Ok(webview) = webview.cast::<ICoreWebView2_14>() else {
        return Ok(());
    };
    let handler = ServerCertificateErrorDetectedEventHandler::create(Box::new(move |sender, args| {
        let (Some(sender), Some(args)) = (sender, args) else {
            return Ok(());
        };
        let url = read(|value| unsafe { args.RequestUri(value) }).unwrap_or_default();
        if test_network::trusts(&url) {
            return unsafe { args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW) };
        }
        unsafe { args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)? };
        let attempt = events::attempt_loading(id, &url);
        match attempt.and_then(|number| upgrades(|upgrades| upgrades.failed(id, Some(number)))) {
            Some(plain) => fall_back(id, &sender, url, plain),
            None if attempt.is_none() => distrust(id, url, &args),
            None => {}
        }
        Ok(())
    }));
    unsafe { webview.add_ServerCertificateErrorDetected(&handler, token) }
}
