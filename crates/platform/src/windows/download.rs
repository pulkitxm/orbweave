use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, ICoreWebView2DownloadOperation, ICoreWebView2DownloadStartingEventArgs,
};
use webview2_com::{BytesReceivedChangedEventHandler, StateChangedEventHandler};

use super::runtime;
use super::strings::{hstring, read};
use crate::files::{downloads_dir, unique_path};
use crate::formats::{file_name_of, url_file_name};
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
    OPERATIONS.with_borrow_mut(|operations| operations.remove(&id));
    runtime::emit(Event::DownloadFinished { id, path, error });
}

pub(crate) fn refuse(webview: WebViewId, url: String, error: String) {
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let suggested_name = url_file_name(&url).unwrap_or_else(|| "download".to_string());
    runtime::emit(Event::DownloadStarted { webview, id, url, suggested_name });
    runtime::emit(Event::DownloadFinished { id, path: None, error: Some(error) });
}

pub(crate) fn begin(webview: WebViewId, args: &ICoreWebView2DownloadStartingEventArgs) -> windows::core::Result<()> {
    let operation = unsafe { args.DownloadOperation()? };
    let url = read(|value| unsafe { operation.Uri(value) }).unwrap_or_default();
    let proposed = read(|value| unsafe { args.ResultFilePath(value) }).unwrap_or_default();
    let suggested = file_name_of(&proposed).or_else(|| url_file_name(&url)).unwrap_or_else(|| "download".to_string());
    let chosen = DIRECTORIES.with_borrow(|dirs| dirs.get(&webview).cloned());
    let dir = chosen
        .or_else(|| std::path::Path::new(&proposed).parent().filter(|dir| dir.is_absolute()).map(std::path::Path::to_path_buf))
        .unwrap_or_else(downloads_dir);
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    runtime::schedule(move |app| app.mark_downloading(webview));
    if std::fs::create_dir_all(&dir).is_err() {
        unsafe { args.SetCancel(true)? };
        runtime::emit(Event::DownloadFinished { id, path: None, error: Some("could not choose a download destination".to_string()) });
        return Ok(());
    }
    let path = unique_path(&dir, &suggested, |candidate| candidate.exists());
    unsafe {
        args.SetResultFilePath(&hstring(&path.to_string_lossy()))?;
        args.SetHandled(true)?;
    }
    let mut token = 0i64;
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
            &StateChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(sender) = sender else {
                    return Ok(());
                };
                let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                sender.State(&mut state)?;
                if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                    let (received, total) = received(&sender);
                    runtime::emit(Event::DownloadProgress { id, received, total });
                    let final_path = read(|value| sender.ResultFilePath(value)).map(PathBuf::from).unwrap_or_else(|| path.clone());
                    finish(id, Some(final_path), None);
                } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                    let _ = sender.InterruptReason(&mut reason);
                    finish(id, None, Some(interrupt_reason(reason)));
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    OPERATIONS.with_borrow_mut(|operations| operations.insert(id, operation));
    runtime::emit(Event::DownloadStarted { webview, id, url, suggested_name: suggested });
    Ok(())
}
