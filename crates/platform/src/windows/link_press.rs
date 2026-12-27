use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2NewWindowRequestedEventArgs};
use windows::core::BOOL;

use super::cdp;
use super::runtime;
use crate::link_plan::{Press, pressed_link};
use crate::types::{Event, WebViewId};

thread_local! {
    static PRESSES: RefCell<HashMap<WebViewId, Press>> = RefCell::new(HashMap::new());
}

pub(crate) fn attach(id: WebViewId, webview: &ICoreWebView2) -> windows::core::Result<()> {
    cdp::subscribe(webview, "Runtime.bindingCalled", move |event| {
        if let Some(link) = pressed_link(&event) {
            PRESSES.with_borrow_mut(|presses| presses.insert(id, Press::new(link, Instant::now())));
        }
    })
}

pub(crate) fn opened_behind(id: WebViewId, args: &ICoreWebView2NewWindowRequestedEventArgs, url: &str) -> bool {
    let mut gesture = BOOL::default();
    let started = unsafe { args.IsUserInitiated(&mut gesture) }.is_ok() && gesture.as_bool();
    let press = PRESSES.with_borrow_mut(|presses| presses.remove(&id));
    let behind = started && press.is_some_and(|press| press.opens(url, Instant::now(), crate::link_cleaning()));
    if behind {
        runtime::emit(Event::NewWindowRequested { webview: id, url: url.to_string(), user_gesture: true, behind: true });
    }
    behind
}

pub(crate) fn forget(id: WebViewId) {
    PRESSES.with_borrow_mut(|presses| presses.remove(&id));
}
