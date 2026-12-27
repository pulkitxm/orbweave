use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
    COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE, COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION,
    COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES, COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS, COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT,
    COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_SCRIPT_DIALOG_KIND, COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD, COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_4, ICoreWebView2_8,
    ICoreWebView2Controller, ICoreWebView2NavigationCompletedEventArgs, ICoreWebView2NavigationCompletedEventArgs2,
    ICoreWebView2NavigationStartingEventArgs, ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2PermissionRequestedEventArgs3,
    ICoreWebView2ScriptDialogOpeningEventArgs,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContentLoadingEventHandler, DOMContentLoadedEventHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, FocusChangedEventHandler, HistoryChangedEventHandler, IsDocumentPlayingAudioChangedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    ProcessFailedEventHandler, ScriptDialogOpeningEventHandler, SourceChangedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
};

use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::core::{BOOL, Interface};

use super::cdp;
use super::document_response;
use super::download;
use super::env;
use super::link_press;
use super::menu;
use super::page_auth;
use super::page_process;
use super::runtime;
use super::scheme;
use super::scripting;
use super::settle::Settle;
use super::shields;
use super::strings::{hstring, read};
use super::upgrade;
use super::webview::Setup;
use crate::certificates;
use crate::chrome_url::is_chrome_url;
use crate::dangerous_sites;
use crate::devtools::{FileChooserRequest, SPARE_ESCAPE, binding_payload, file_chooser_request, file_input_params};
use crate::formats::origin_of;
use crate::https_upgrade::{upgrades, webview2_failure_counts};
use crate::page_question;
use crate::slices::EnvEvent;
use crate::types::{DialogKind, Event, WebViewId};

thread_local! {
    static NAVIGATIONS: RefCell<HashMap<(WebViewId, u64), Navigation>> = RefCell::new(HashMap::new());
}

enum Navigation {
    Loading { url: String, attempt: Option<u64> },
    TakenOver,
}

const PROGRESS_STARTED: f64 = 0.1;
const PROGRESS_COMMITTED: f64 = 0.5;
const PROGRESS_INTERACTIVE: f64 = 0.8;
const PROGRESS_DONE: f64 = 1.0;

pub(crate) fn source(webview: &ICoreWebView2) -> String {
    read(|value| unsafe { webview.Source(value) }).unwrap_or_default()
}

pub(crate) fn attempt_loading(id: WebViewId, address: &str) -> Option<u64> {
    let running = upgrades(|upgrades| upgrades.running(id));
    let loads =
        |navigation: &Navigation| matches!(navigation, Navigation::Loading { url, attempt } if *attempt == running && url == address);
    running
        .filter(|_| NAVIGATIONS.with_borrow(|navigations| navigations.iter().any(|((webview, _), found)| *webview == id && loads(found))))
}

fn is_attempt(id: WebViewId, navigation: u64) -> bool {
    NAVIGATIONS.with_borrow(|navigations| matches!(navigations.get(&(id, navigation)), Some(Navigation::Loading { attempt: Some(_), .. })))
}

fn progress(id: WebViewId, value: f64) {
    runtime::emit(Event::ProgressChanged { webview: id, progress: value });
}

pub(crate) fn web_error_name(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> &'static str {
    match status.0 {
        1 => "certificate common name is incorrect",
        2 => "certificate expired",
        3 => "client certificate contains errors",
        4 => "certificate revoked",
        5 => "certificate is invalid",
        6 => "server unreachable",
        7 => "timeout",
        8 => "invalid server response",
        9 => "connection aborted",
        10 => "connection reset",
        11 => "disconnected",
        12 => "the site cannot be reached, no connection",
        13 => "host name not resolved",
        14 => "operation canceled",
        15 => "redirect failed",
        16 => "unexpected error",
        17 => "authentication credentials required",
        18 => "proxy authentication required",
        _ => "the site cannot be reached",
    }
}

fn starting(
    id: WebViewId,
    chrome: bool,
    webview: &ICoreWebView2,
    args: &ICoreWebView2NavigationStartingEventArgs,
) -> windows::core::Result<()> {
    let url = read(|value| unsafe { args.Uri(value) }).unwrap_or_default();
    if chrome && !is_chrome_url(&url) && !url.starts_with("about:") {
        unsafe { args.SetCancel(true)? };
        runtime::emit(Event::NewWindowRequested { webview: id, url, user_gesture: true, behind: false });
        return Ok(());
    }
    if !chrome && is_chrome_url(&url) {
        unsafe { args.SetCancel(true)? };
        runtime::emit(Event::LoadFailed { webview: id, url, error: "unsupported URL".to_string() });
        return Ok(());
    }
    let mut navigation = 0u64;
    let numbered = unsafe { args.NavigationId(&mut navigation) }.is_ok();
    let dangerous = !chrome && dangerous_sites::opens_dangerous_site(id, &url);
    let taken_over = dangerous || !chrome && upgrade::takes_over(id, webview, args, &url);
    if numbered {
        let attempt = upgrades(|upgrades| upgrades.running(id));
        let entry = if taken_over { Navigation::TakenOver } else { Navigation::Loading { url: url.clone(), attempt } };
        NAVIGATIONS.with_borrow_mut(|navigations| navigations.insert((id, navigation), entry));
    }
    if dangerous {
        upgrade::warn(id, &url);
    }
    if taken_over {
        return unsafe { args.SetCancel(true) };
    }
    if !chrome {
        shields::navigation_starting(id, &url);
        document_response::expect(id, &url);
    }
    runtime::schedule(move |app| app.navigation_starting(id));
    runtime::emit(Event::NavigationStarted { webview: id, url });
    progress(id, PROGRESS_STARTED);
    Ok(())
}

fn upgrade_ended(id: WebViewId, webview: &ICoreWebView2, requested: Option<&str>, attempt: Option<u64>, counts: bool) -> bool {
    let Some(number) = attempt else {
        if counts {
            upgrades(|upgrades| upgrades.failed(id, None));
        }
        return false;
    };
    if upgrades(|upgrades| upgrades.running(id)) != Some(number) {
        return upgrades(|upgrades| upgrades.superseded(id));
    }
    if !counts {
        upgrades(|upgrades| upgrades.cancelled(id, number));
        return false;
    }
    if let Some(plain) = upgrades(|upgrades| upgrades.failed(id, attempt)) {
        upgrade::fall_back(id, webview, requested.unwrap_or_default().to_string(), plain);
    }
    true
}

fn completed(id: WebViewId, webview: &ICoreWebView2, args: &ICoreWebView2NavigationCompletedEventArgs) -> windows::core::Result<()> {
    let mut success = BOOL::default();
    unsafe { args.IsSuccess(&mut success)? };
    let mut navigation = 0u64;
    let found = unsafe { args.NavigationId(&mut navigation) }
        .ok()
        .and_then(|()| NAVIGATIONS.with_borrow_mut(|navigations| navigations.remove(&(id, navigation))));
    let (requested, attempt) = match found {
        Some(Navigation::TakenOver) => return Ok(()),
        Some(Navigation::Loading { url, attempt }) => (Some(url), attempt),
        None => (None, None),
    };
    let distrusted = requested.as_deref().and_then(|url| upgrade::distrusted(id, url));
    let current = source(webview);
    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    unsafe { args.WebErrorStatus(&mut status)? };
    let mut http = 0;
    if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
        let _ = unsafe { args.HttpStatusCode(&mut http) };
    }
    if !success.as_bool() && upgrade_ended(id, webview, requested.as_deref(), attempt, webview2_failure_counts(status.0, http)) {
        return Ok(());
    }
    progress(id, PROGRESS_DONE);
    page_process::refresh(id, webview);
    page_auth::navigation_settled(id, success.as_bool(), http);
    let error_page = status == COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN && http >= 400;
    if success.as_bool() || error_page {
        let url = if current.is_empty() { requested.unwrap_or_default() } else { current.clone() };
        if current.is_empty() && !url.is_empty() {
            runtime::emit(Event::UrlChanged { webview: id, url: url.clone() });
        }
        runtime::schedule(move |app| {
            if !app.replays_history(id) {
                runtime::emit(Event::LoadFinished { webview: id, url: url.clone() });
            }
            app.navigation_settled(id, Some(url));
        });
        return Ok(());
    }
    let url = requested.clone().unwrap_or_else(|| current.clone());
    if let Some(fault) = distrusted.or_else(|| certificates::from_webview2(status.0, None, 0.0)) {
        runtime::schedule(move |app| {
            if !app.navigation_settled(id, None) {
                runtime::emit(Event::Env(EnvEvent::BadCertificate { webview: id, url, faults: vec![fault] }));
            }
        });
        return Ok(());
    }
    let error = web_error_name(status).to_string();
    let stayed = requested.as_deref().is_some_and(|requested| requested != current);
    let aborted_response = status == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED && ((200..300).contains(&http) || stayed);
    let canceled = status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
    let sign_in_pending = status == COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED
        || status == COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED;
    runtime::schedule(move |app| {
        let quiet = app.navigation_settled(id, None) || canceled || aborted_response || sign_in_pending;
        if !quiet {
            app.emit_load_failed(id, url.clone(), error.clone());
            if requested.is_some() {
                app.show_failure(id, url, status.0, error);
            }
        }
    });
    Ok(())
}

fn dialog_kind(kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND) -> DialogKind {
    match kind {
        COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => DialogKind::Alert,
        COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => DialogKind::Confirm,
        COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => DialogKind::BeforeUnload,
        _ => DialogKind::Prompt,
    }
}

fn dialog(id: WebViewId, args: ICoreWebView2ScriptDialogOpeningEventArgs) -> windows::core::Result<()> {
    let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
    unsafe { args.Kind(&mut kind)? };
    let kind = dialog_kind(kind);
    let message = read(|value| unsafe { args.Message(value) }).unwrap_or_default();
    let default = match kind {
        DialogKind::Prompt => read(|value| unsafe { args.DefaultText(value) }),
        _ => None,
    };
    let deferral = unsafe { args.GetDeferral()? };
    let fallback = if kind == DialogKind::BeforeUnload { Some(String::new()) } else { None };
    let settle = Settle::new(
        move |answer: Option<String>| unsafe {
            if let Some(text) = answer {
                if kind == DialogKind::Prompt {
                    let _ = args.SetResultText(&hstring(&text));
                }
                let _ = args.Accept();
            }
            let _ = deferral.Complete();
        },
        fallback,
    );
    let reply = page_question::ask(id, kind, &message, default.as_deref(), Box::new(move |answer| settle.finish(answer)));
    runtime::emit(Event::Dialog { webview: id, kind, message, default, reply });
    Ok(())
}

pub(crate) fn permission_name(kind: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    match kind {
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microphone",
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "geolocation",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notifications",
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => "sensors",
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard-read",
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => "file-system",
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => "autoplay",
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => "local-fonts",
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => "midi-sysex",
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => "window-management",
        _ => "unknown",
    }
}

fn permission(id: WebViewId, args: ICoreWebView2PermissionRequestedEventArgs) -> windows::core::Result<()> {
    if let Ok(args) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
        unsafe { args.SetSavesInProfile(false)? };
    }
    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
    unsafe { args.PermissionKind(&mut kind)? };
    if kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS {
        return unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW) };
    }
    let origin = origin_of(&read(|value| unsafe { args.Uri(value) }).unwrap_or_default());
    let deferral = unsafe { args.GetDeferral()? };
    let settle = Settle::new(
        move |granted: bool| unsafe {
            let state = if granted { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
            let _ = args.SetState(state);
            let _ = deferral.Complete();
        },
        false,
    );
    runtime::emit(Event::PermissionRequested {
        webview: id,
        origin,
        kind: permission_name(kind).to_string(),
        reply: Box::new(move |granted| settle.finish(granted)),
    });
    Ok(())
}

fn page_arrived(id: WebViewId, webview: &ICoreWebView2) {
    let url = source(webview);
    runtime::schedule(move |app| app.page_arrived(id, &url));
}

fn attach_navigation(id: WebViewId, chrome: bool, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    unsafe {
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |sender, args| match (sender, args) {
                (Some(sender), Some(args)) => starting(id, chrome, &sender, &args),
                _ => Ok(()),
            })),
            token,
        )?;
        webview.add_ContentLoading(
            &ContentLoadingEventHandler::create(Box::new(move |sender, args| {
                let mut error_page = BOOL::default();
                let mut navigation = 0u64;
                if let Some(args) = args {
                    args.IsErrorPage(&mut error_page)?;
                    args.NavigationId(&mut navigation)?;
                }
                if error_page.as_bool() && is_attempt(id, navigation) {
                    return Ok(());
                }
                if !error_page.as_bool() {
                    upgrades(|upgrades| upgrades.arrived(id));
                }
                if let Some(sender) = sender {
                    if !chrome {
                        shields::navigation_committed(id, &sender);
                    }
                    page_arrived(id, &sender);
                    runtime::emit(Event::NavigationCommitted { webview: id, url: source(&sender) });
                    progress(id, PROGRESS_COMMITTED);
                }
                Ok(())
            })),
            token,
        )?;
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |sender, args| match (sender, args) {
                (Some(sender), Some(args)) => completed(id, &sender, &args),
                _ => Ok(()),
            })),
            token,
        )?;
        webview.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                let url = sender.map(|sender| source(&sender)).unwrap_or_default();
                if !url.is_empty() {
                    runtime::emit(Event::UrlChanged { webview: id, url });
                }
                Ok(())
            })),
            token,
        )?;
        webview.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let title = read(|value| sender.DocumentTitle(value)).unwrap_or_default();
                    runtime::emit(Event::TitleChanged { webview: id, title });
                }
                Ok(())
            })),
            token,
        )?;
        webview.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                runtime::schedule(move |app| app.refresh_history(id));
                Ok(())
            })),
            token,
        )?;
        if let Ok(webview) = webview.cast::<ICoreWebView2_2>() {
            webview.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(sender) = sender {
                        page_arrived(id, &sender);
                    }
                    progress(id, PROGRESS_INTERACTIVE);
                    Ok(())
                })),
                token,
            )?;
        }
    }
    Ok(())
}

fn attach_ui(id: WebViewId, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    unsafe {
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |sender, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                    let url = read(|value| args.Uri(value)).unwrap_or_default();
                    if sender.is_some_and(|sender| shields::popup_blocked(id, &sender, &url)) {
                        return Ok(());
                    }
                    if link_press::opened_behind(id, &args, &url) {
                        return Ok(());
                    }
                    let mut gesture = BOOL::default();
                    let _ = args.IsUserInitiated(&mut gesture);
                    runtime::emit(Event::NewWindowRequested { webview: id, url, user_gesture: gesture.as_bool(), behind: false });
                }
                Ok(())
            })),
            token,
        )?;
        webview.add_ScriptDialogOpening(
            &ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => dialog(id, args),
                None => Ok(()),
            })),
            token,
        )?;
        webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => permission(id, args),
                None => Ok(()),
            })),
            token,
        )?;
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                        scripting::forget(id);
                        runtime::schedule(|app| app.browser_exited());
                    }
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                        || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                    {
                        runtime::emit(Event::WebProcessTerminated { webview: id });
                    }
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                        runtime::emit(Event::WebProcessUnresponsive { webview: id });
                    }
                }
                Ok(())
            })),
            token,
        )?;
        if let Ok(webview) = webview.cast::<ICoreWebView2_4>() {
            webview.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| match args {
                    Some(args) => download::begin(id, &args),
                    None => Ok(()),
                })),
                token,
            )?;
        }
        if let Ok(webview) = webview.cast::<ICoreWebView2_8>() {
            webview.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(sender) = sender.and_then(|sender| sender.cast::<ICoreWebView2_8>().ok()) {
                        let mut playing = BOOL::default();
                        sender.IsDocumentPlayingAudio(&mut playing)?;
                        let playing = playing.as_bool();
                        runtime::schedule(move |app| app.update_audio(id, playing));
                    }
                    Ok(())
                })),
                token,
            )?;
        }
    }
    Ok(())
}

fn attach_channels(setup: &Setup, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    let id = setup.id;
    if setup.chrome {
        let environment = setup.environment.clone();
        unsafe {
            webview.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args
                        && read(|value| args.Source(value)).is_some_and(|source| is_chrome_url(&source))
                    {
                        let json = read(|value| args.TryGetWebMessageAsString(value))
                            .or_else(|| read(|value| args.WebMessageAsJson(value)))
                            .unwrap_or_else(|| "null".to_string());
                        runtime::emit(Event::ChromeMessage { webview: id, json });
                    }
                    Ok(())
                })),
                token,
            )?;
            webview.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| match args {
                    Some(args) => scheme::respond(&environment, &args),
                    None => Ok(()),
                })),
                token,
            )?;
        }
        return Ok(());
    }
    page_auth::attach(id, webview, token)?;
    upgrade::attach(id, webview, token)?;
    shields::attach(setup, webview, token)?;
    document_response::attach(id, webview, token)?;
    link_press::attach(id, webview)?;
    cdp::subscribe(webview, "Runtime.bindingCalled", move |event| match binding_payload(&event) {
        Some(message) if message == SPARE_ESCAPE => {
            if let Some(action) = menu::find(VK_ESCAPE.0, false, false, false) {
                runtime::schedule(move |app| app.perform_for_webview(id, action));
            }
        }
        Some(json) => runtime::emit(Event::AgentMessage { webview: id, json }),
        None => {}
    })?;
    let target = webview.clone();
    cdp::subscribe(webview, "Page.fileChooserOpened", move |event| {
        if let Some(request) = file_chooser_request(&event) {
            file_chooser(id, &target, request);
        }
    })
}

fn file_chooser(id: WebViewId, webview: &ICoreWebView2, request: FileChooserRequest) {
    let webview = webview.clone();
    let settle = Settle::new(
        move |paths: Vec<PathBuf>| {
            if !paths.is_empty() {
                let paths: Vec<String> = paths.iter().map(|path| path.to_string_lossy().into_owned()).collect();
                cdp::fire(&webview, "DOM.setFileInputFiles", &file_input_params(request.backend_node, &paths));
            }
        },
        Vec::new(),
    );
    runtime::emit(Event::FileChooser { webview: id, multiple: request.multiple, reply: Box::new(move |paths| settle.finish(paths)) });
}

fn key_down(kind: COREWEBVIEW2_KEY_EVENT_KIND) -> bool {
    kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
}

fn attach_controller(id: WebViewId, controller: &ICoreWebView2Controller, token: &mut i64) -> windows::core::Result<()> {
    unsafe {
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if !key_down(kind) {
                    return Ok(());
                }
                let mut key = 0u32;
                args.VirtualKey(&mut key)?;
                if let Some(action) = u16::try_from(key).ok().and_then(menu::find_before_page) {
                    args.SetHandled(true)?;
                    runtime::schedule(move |app| app.perform_for_webview(id, action));
                }
                Ok(())
            })),
            token,
        )?;
        controller.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                runtime::schedule(move |app| app.got_focus(id));
                Ok(())
            })),
            token,
        )?;
        controller.add_LostFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                runtime::schedule(move |app| app.note_blur(id));
                Ok(())
            })),
            token,
        )?;
    }
    Ok(())
}

pub(crate) fn forget(id: WebViewId) {
    page_auth::forget(id);
    page_process::forget(id);
    NAVIGATIONS.with_borrow_mut(|navigations| navigations.retain(|(webview, _), _| *webview != id));
    upgrades(|upgrades| upgrades.forget(id));
    upgrade::forget_distrusted(id);
    dangerous_sites::closed(id);
    env::forget(id);
    link_press::forget(id);
    scripting::forget(id);
    shields::forget(id);
    document_response::forget(id);
}

pub(crate) fn attach(setup: &Setup, controller: &ICoreWebView2Controller, webview: &ICoreWebView2) -> windows::core::Result<()> {
    let mut token = 0i64;
    attach_navigation(setup.id, setup.chrome, webview, &mut token)?;
    attach_ui(setup.id, webview, &mut token)?;
    attach_channels(setup, webview, &mut token)?;
    attach_controller(setup.id, controller, &mut token)?;
    env::sync_emulation(setup.id, webview);
    Ok(())
}
