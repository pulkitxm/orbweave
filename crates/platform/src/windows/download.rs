use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, ICoreWebView2DownloadOperation, ICoreWebView2DownloadStartingEventArgs,
};
use webview2_com::{BytesReceivedChangedEventHandler, StateChangedEventHandler};
use windows::core::Result as WinResult;

use super::runtime;
use super::strings::{hstring, read};
use crate::files::{downloads_dir, without_counter};
use crate::formats::{file_name_of, url_file_name};
use crate::slices::browse::{BrowseEvent, Destination, Landing, ask_where_to_save, route};
use crate::types::{Event, WebViewId};

thread_local! {
    static OPERATIONS: RefCell<HashMap<u32, ICoreWebView2DownloadOperation>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u32> = const { Cell::new(0) };
    static DIRECTORIES: RefCell<HashMap<WebViewId, PathBuf>> = RefCell::new(HashMap::new());
}

pub(crate) fn set_directory(webview: WebViewId, dir: Option<PathBuf>) {
    DIRECTORIES.with_borrow_mut(|dirs| match dir {
        Some(dir) => dirs.insert(webview, dir),
        None => dirs.remove(&webview),
    });
}

pub(crate) fn cancel(id: u32) -> bool {
    let operation = OPERATIONS.with_borrow(|operations| operations.get(&id).cloned());
    operation.is_some_and(|operation| unsafe { operation.Cancel() }.is_ok())
}

fn interrupt_reason(reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) -> String {
    let text = match reason.0 {
        1 => "file failed",
        2 => "access denied",
        3 => "no disk space",
        4 => "file name too long",
        5 => "file too large",
        6 => "file malicious",
        7 => "transient file error",
        8 => "blocked by policy",
        9 => "security check failed",
        10 => "file too short",
        11 => "file hash mismatch",
        12 => "network failed",
        13 => "network timeout",
        14 => "network disconnected",
        15 => "server down",
        16 => "invalid network request",
        17 => "server failed",
        18 => "server range not supported",
        19 => "server bad content",
        20 => "server unauthorized",
        21 => "server certificate problem",
        22 => "server forbidden",
        23 => "unexpected server response",
        24 => "server content length mismatch",
        25 => "server cross origin redirect",
        26 => "canceled",
        27 => "shutdown",
        28 => "paused",
        29 => "crashed",
        _ => "download failed",
    };
    text.to_string()
}

fn received(operation: &ICoreWebView2DownloadOperation) -> (u64, Option<u64>) {
    let mut bytes = 0i64;
    let mut total = 0i64;
    unsafe {
        let _ = operation.BytesReceived(&mut bytes);
        let _ = operation.TotalBytesToReceive(&mut total);
    }
    (u64::try_from(bytes).unwrap_or(0), u64::try_from(total).ok().filter(|total| *total > 0))
}

fn finish(id: u32, path: Option<PathBuf>, error: Option<String>) {
    if OPERATIONS.with_borrow_mut(|operations| operations.remove(&id)).is_some() {
        runtime::emit(Event::DownloadFinished { id, path, error });
    }
}

pub(crate) fn refuse(webview: WebViewId, url: String, error: String) {
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let suggested_name = url_file_name(&url).unwrap_or_else(|| "download".to_string());
    runtime::emit(Event::DownloadStarted { webview, id, url, suggested_name });
    runtime::emit(Event::DownloadFinished { id, path: None, error: Some(error) });
}

pub(crate) fn begin(webview: WebViewId, args: &ICoreWebView2DownloadStartingEventArgs) -> WinResult<()> {
    begin_to(webview, args, None, || {})
}

pub(crate) fn begin_to(
    webview: WebViewId,
    args: &ICoreWebView2DownloadStartingEventArgs,
    decided: Option<Destination>,
    refused: impl FnOnce() + 'static,
) -> WinResult<()> {
    let operation = unsafe { args.DownloadOperation()? };
    let url = read(|value| unsafe { operation.Uri(value) }).unwrap_or_default();
    let proposed = read(|value| unsafe { args.ResultFilePath(value) }).unwrap_or_default();
    let named = url_file_name(&url);
    let taken = |name: &str| Path::new(&proposed).with_file_name(name).exists();
    let suggested = file_name_of(&proposed)
        .map(|name| if named.as_ref() == Some(&name) { name } else { without_counter(&name, taken) })
        .or(named)
        .unwrap_or_else(|| "download".to_string());
    let chosen = DIRECTORIES.with_borrow(|dirs| dirs.get(&webview).cloned());
    let dir = chosen
        .or_else(|| Path::new(&proposed).parent().filter(|dir| dir.is_absolute()).map(Path::to_path_buf))
        .unwrap_or_else(downloads_dir);
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    runtime::schedule(move |app| app.mark_downloading(webview));
    let deferral = if decided.is_none() && ask_where_to_save() { Some(unsafe { args.GetDeferral()? }) } else { None };
    if deferral.is_some() {
        unsafe { args.SetHandled(true)? };
    }
    let transfer = Transfer { id, webview, url: url.clone(), name: suggested.clone(), dir: dir.clone(), args: args.clone(), operation };
    let request = route(decided, webview, url, &dir, &suggested, move |destination| {
        let placed = place(transfer, destination);
        if let Some(deferral) = deferral {
            let _ = unsafe { deferral.Complete() };
        }
        if !matches!(placed, Ok(true)) {
            refused();
        }
    });
    if let Some(event) = request {
        runtime::emit(event);
    }
    Ok(())
}

struct Transfer {
    id: u32,
    webview: WebViewId,
    url: String,
    name: String,
    dir: PathBuf,
    args: ICoreWebView2DownloadStartingEventArgs,
    operation: ICoreWebView2DownloadOperation,
}

fn place(transfer: Transfer, destination: Destination) -> WinResult<bool> {
    let Transfer { id, webview, url, name, dir, args, operation } = transfer;
    let (path, chosen, refusal) = match destination {
        Destination::Usual => (Landing::usual(&dir, &name).map(|landing| landing.file), false, "could not choose a download destination"),
        Destination::Chosen(path) => (Some(path), true, ""),
        Destination::Cancelled => (None, false, "cancelled"),
    };
    let Some(path) = path else {
        unsafe { args.SetCancel(true)? };
        runtime::emit(Event::DownloadFinished { id, path: None, error: Some(refusal.to_string()) });
        return Ok(false);
    };
    unsafe {
        args.SetResultFilePath(&hstring(&path.to_string_lossy()))?;
        args.SetHandled(true)?;
    }
    let mut token = 0i64;
    let target = path.clone();
    unsafe {
        operation.add_BytesReceivedChanged(
            &BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let (received, total) = received(&sender);
                    runtime::emit(Event::DownloadProgress { id, received, total });
                }
                Ok(())
            })),
            &mut token,
        )?;
        operation.add_StateChanged(
            &StateChangedEventHandler::create(Box::new(move |sender, _| match sender {
                Some(sender) => settle(id, &sender, &target),
                None => Ok(()),
            })),
            &mut token,
        )?;
    }
    OPERATIONS.with_borrow_mut(|operations| operations.insert(id, operation.clone()));
    runtime::emit(Event::DownloadStarted { webview, id, url, suggested_name: name });
    if chosen {
        runtime::emit(Event::Browse(BrowseEvent::SaveChosen { id, path: path.clone() }));
    }
    settle(id, &operation, &path)?;
    Ok(true)
}

fn settle(id: u32, operation: &ICoreWebView2DownloadOperation, path: &Path) -> WinResult<()> {
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    unsafe { operation.State(&mut state)? };
    if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
        let (received, total) = received(operation);
        runtime::emit(Event::DownloadProgress { id, received, total });
        let final_path = read(|value| unsafe { operation.ResultFilePath(value) }).map(PathBuf::from).unwrap_or_else(|| path.to_path_buf());
        finish(id, Some(final_path), None);
    } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
        let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
        let _ = unsafe { operation.InterruptReason(&mut reason) };
        finish(id, None, Some(interrupt_reason(reason)));
    }
    Ok(())
}
