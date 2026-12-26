use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, COREWEBVIEW2_WEB_ERROR_STATUS, ICoreWebView2, ICoreWebView2_2,
    ICoreWebView2_4, ICoreWebView2_10, ICoreWebView2Controller, ICoreWebView2DownloadStartingEventArgs, ICoreWebView2Settings2,
};
use webview2_com::{
    BasicAuthenticationRequestedEventHandler, DownloadStartingEventHandler, NavigationCompletedEventHandler, ProcessFailedEventHandler,
    StateChangedEventHandler,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
use windows::core::{BOOL, Interface, Result as WinResult};

use super::cdp;
use super::dispatch;
use super::download;
use super::events::web_error_name;
use super::runtime;
use super::strings::{error_text, hstring, read};
use super::webview::create_controller;
use super::window::{build_host, build_view};
use crate::page_rules::{Verdict, paused_response};
use crate::slices::browse::Destination;
use crate::types::{Rect, Store, WebViewId};

const START_TIMEOUT: Duration = Duration::from_secs(60);
const HOST_SIZE: f64 = 16.0;

struct Transfer {
    page: WebViewId,
    url: String,
    user_agent: Option<String>,
    host: HWND,
    controller: Option<ICoreWebView2Controller>,
    answered: bool,
    started: bool,
    decided: Option<Destination>,
}

thread_local! {
    static TRANSFERS: RefCell<HashMap<u64, Transfer>> = RefCell::new(HashMap::new());
    static NEXT_TRANSFER: Cell<u64> = const { Cell::new(0) };
}

fn update(key: u64, change: impl FnOnce(&mut Transfer)) {
    TRANSFERS.with_borrow_mut(|transfers| transfers.get_mut(&key).map(change));
}

fn pending(key: u64, check: impl FnOnce(&Transfer) -> bool) -> bool {
    TRANSFERS.with_borrow(|transfers| transfers.get(&key).is_some_and(check))
}

fn finish(key: u64) -> Option<Transfer> {
    let mut transfer = TRANSFERS.with_borrow_mut(|transfers| transfers.remove(&key))?;
    let (controller, host) = (transfer.controller.take(), transfer.host);
    dispatch::after(Duration::ZERO, move || unsafe {
        if let Some(controller) = controller {
            let _ = controller.Close();
        }
        let _ = DestroyWindow(host);
    });
    Some(transfer)
}

fn fail(key: u64, error: &str) {
    if let Some(transfer) = finish(key).filter(|transfer| !transfer.started) {
        download::refuse(transfer.page, transfer.url, error.to_string());
    }
}

fn follow(key: u64, page: WebViewId, args: &ICoreWebView2DownloadStartingEventArgs) -> WinResult<()> {
    let decided = TRANSFERS.with_borrow_mut(|transfers| transfers.get_mut(&key)?.decided.take());
    download::begin_to(page, args, decided, move || {
        finish(key);
    })?;
    let watcher = StateChangedEventHandler::create(Box::new(move |sender, _| {
        let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
        if let Some(sender) = sender {
            unsafe { sender.State(&mut state)? };
        }
        if state != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
            finish(key);
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { args.DownloadOperation()?.add_StateChanged(&watcher, &mut token) }
}

fn download_starting(key: u64, page: WebViewId, args: &ICoreWebView2DownloadStartingEventArgs) -> WinResult<()> {
    update(key, |transfer| transfer.started = true);
    let followed = follow(key, page, args);
    if followed.is_err() {
        finish(key);
    }
    followed
}

fn attach(key: u64, page: WebViewId, webview: &ICoreWebView2) -> WinResult<()> {
    let mut token = 0i64;
    unsafe {
        webview.Settings()?.SetAreDefaultScriptDialogsEnabled(false)?;
        webview.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => download_starting(key, page, &args),
                None => Ok(()),
            })),
            &mut token,
        )?;
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let mut success = BOOL::default();
                let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                if let Some(args) = args {
                    args.IsSuccess(&mut success)?;
                    args.WebErrorStatus(&mut status)?;
                }
                if pending(key, |transfer| !transfer.answered && !transfer.started) {
                    fail(key, if success.as_bool() { "the address did not give a file" } else { web_error_name(status) });
                }
                Ok(())
            })),
            &mut token,
        )?;
        webview.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(
            &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| match args {
                Some(args) => args.SetCancel(true),
                None => Ok(()),
            })),
            &mut token,
        )?;
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                fail(key, "the web process stopped");
                Ok(())
            })),
            &mut token,
        )?;
    }
    let target = webview.clone();
    cdp::subscribe(webview, "Fetch.requestPaused", move |event| {
        let Some(paused) = paused_response(&event) else {
            return;
        };
        if paused.verdict == Verdict::Download {
            update(key, |transfer| transfer.answered = true);
        }
        cdp::fire(&target, paused.method, &paused.params);
        if let Verdict::Refused(error) = paused.verdict {
            fail(key, &error);
        }
    })
}

fn open(key: u64, controller: ICoreWebView2Controller) -> WinResult<()> {
    let Some((page, url, user_agent)) = TRANSFERS.with_borrow_mut(|transfers| {
        let transfer = transfers.get_mut(&key)?;
        transfer.controller = Some(controller.clone());
        Some((transfer.page, transfer.url.clone(), transfer.user_agent.take()))
    }) else {
        return unsafe { controller.Close() };
    };
    let webview = unsafe { controller.CoreWebView2()? };
    attach(key, page, &webview)?;
    if let Some(user_agent) = user_agent {
        unsafe { webview.Settings()?.cast::<ICoreWebView2Settings2>()?.SetUserAgent(&hstring(&user_agent))? };
    }
    let target = webview.clone();
    let patterns = json!({ "patterns": [{ "urlPattern": "*", "requestStage": "Response" }] });
    cdp::call(&webview, "Fetch.enable", &patterns, move |response| {
        let sent = response.and_then(|_| unsafe { target.Navigate(&hstring(&url)) }.map_err(|error| error_text(&error)));
        if let Err(error) = sent {
            fail(key, &error);
        }
    });
    Ok(())
}

fn user_agent(webview: &ICoreWebView2) -> Option<String> {
    let settings = unsafe { webview.Settings() }.ok()?.cast::<ICoreWebView2Settings2>().ok()?;
    read(|value| unsafe { settings.UserAgent(value) })
}

pub(crate) fn begin(webview: &ICoreWebView2, store: Store, page: WebViewId, url: &str, decided: Option<Destination>) -> bool {
    let environment = webview.cast::<ICoreWebView2_2>().and_then(|webview| unsafe { webview.Environment() });
    let Ok(environment) = environment else {
        return false;
    };
    let Ok(host) = build_host(HOST_SIZE, HOST_SIZE) else {
        return false;
    };
    let Ok(view) = build_view(host, Rect::new(0.0, 0.0, HOST_SIZE, HOST_SIZE)) else {
        let _ = unsafe { DestroyWindow(host) };
        return false;
    };
    let key = NEXT_TRANSFER.get() + 1;
    NEXT_TRANSFER.set(key);
    let transfer = Transfer {
        page,
        url: url.to_string(),
        user_agent: user_agent(webview),
        host,
        controller: None,
        answered: false,
        started: false,
        decided,
    };
    TRANSFERS.with_borrow_mut(|transfers| transfers.insert(key, transfer));
    create_controller(&environment, view, store, move |result| {
        runtime::schedule(move |_| {
            if let Err(error) = result.and_then(|controller| open(key, controller).map_err(|error| error_text(&error))) {
                fail(key, &error);
            }
        });
    });
    dispatch::after(START_TIMEOUT, move || {
        if pending(key, |transfer| !transfer.started) {
            fail(key, "the download did not start in time");
        }
    });
    true
}
