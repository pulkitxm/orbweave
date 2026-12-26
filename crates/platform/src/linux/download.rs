use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use std::path::PathBuf;

use super::ffi::{
    GError, Ptr, TRUE, borrowed, connect, cstring, disconnect_data, g_get_user_special_dir, g_object_ref, g_object_unref,
    webkit_download_cancel, webkit_download_get_received_data_length, webkit_download_get_request, webkit_download_get_response,
    webkit_download_get_web_view, webkit_download_set_destination, webkit_uri_request_get_uri, webkit_uri_response_get_content_length,
};
use super::navigation::error_text;
use super::registry;
use super::runtime;
use crate::files::downloads_dir as home_downloads;
use crate::slices::browse::{BrowseEvent, Destination, Landing, route};
use crate::types::{Event, WebViewId};

struct Record {
    id: u32,
    webview: WebViewId,
    decided: Option<Destination>,
    landing: Option<Landing>,
    error: Option<String>,
}

thread_local! {
    static RECORDS: RefCell<HashMap<usize, Record>> = RefCell::new(HashMap::new());
    static DECIDED: RefCell<HashMap<usize, Destination>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u32> = const { Cell::new(0) };
    static DIRECTORIES: RefCell<HashMap<WebViewId, PathBuf>> = RefCell::new(HashMap::new());
}

pub(crate) fn set_directory(webview: WebViewId, dir: Option<PathBuf>) {
    DIRECTORIES.with_borrow_mut(|dirs| match dir {
        Some(dir) => dirs.insert(webview, dir),
        None => dirs.remove(&webview),
    });
}

pub(crate) fn decide(download: Ptr, destination: Destination) {
    let started = RECORDS.with_borrow_mut(|records| match records.get_mut(&key(download)) {
        Some(record) => {
            record.decided = Some(destination.clone());
            true
        }
        None => false,
    });
    if !started {
        DECIDED.with_borrow_mut(|decided| decided.insert(key(download), destination));
    }
}

pub(crate) fn cancel(id: u32) -> bool {
    let download = RECORDS.with_borrow(|records| records.iter().find(|(_, record)| record.id == id).map(|(key, _)| *key));
    let Some(download) = download else {
        return false;
    };
    unsafe { webkit_download_cancel(download as Ptr) };
    true
}

pub(crate) fn connect_session(session: Ptr) {
    connect(session, c"download-started", on_download_started as Ptr, std::ptr::null_mut());
}

const DIRECTORY_DOWNLOAD: c_int = 2;

pub(crate) fn choose_downloads_dir(special: Option<String>, fallback: PathBuf) -> PathBuf {
    special.filter(|dir| dir.starts_with('/')).map_or(fallback, PathBuf::from)
}

fn downloads_dir() -> PathBuf {
    let special = borrowed(unsafe { g_get_user_special_dir(DIRECTORY_DOWNLOAD) });
    choose_downloads_dir(Some(special), home_downloads())
}

fn key(download: Ptr) -> usize {
    download as usize
}

unsafe extern "C" fn on_download_started(_session: Ptr, download: Ptr, _data: Ptr) {
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let webview = registry::id_for(unsafe { webkit_download_get_web_view(download) }).unwrap_or(WebViewId(0));
    unsafe { g_object_ref(download) };
    let decided = DECIDED.with_borrow_mut(|decided| decided.remove(&key(download)));
    RECORDS.with_borrow_mut(|records| records.insert(key(download), Record { id, webview, decided, landing: None, error: None }));
    let data = download;
    connect(download, c"decide-destination", on_decide_destination as Ptr, data);
    connect(download, c"received-data", on_received_data as Ptr, data);
    connect(download, c"failed", on_failed as Ptr, data);
    connect(download, c"finished", on_finished as Ptr, data);
}

fn record_id(download: Ptr) -> Option<u32> {
    RECORDS.with_borrow(|records| records.get(&key(download)).map(|record| record.id))
}

fn folder(webview: WebViewId) -> PathBuf {
    DIRECTORIES.with_borrow(|dirs| dirs.get(&webview).cloned()).unwrap_or_else(downloads_dir)
}

unsafe extern "C" fn on_decide_destination(download: Ptr, suggested: *const c_char, _data: Ptr) -> c_int {
    let suggested = borrowed(suggested);
    let known =
        RECORDS.with_borrow_mut(|records| records.get_mut(&key(download)).map(|record| (record.id, record.webview, record.decided.take())));
    let Some((id, webview, decided)) = known else {
        return TRUE;
    };
    let url = request_url(download);
    let name = suggested.clone();
    let request = route(decided, webview, url, &folder(webview), &suggested, move |destination| place(download, id, &name, destination));
    if let Some(event) = request {
        runtime::emit(event);
    }
    TRUE
}

fn request_url(download: Ptr) -> String {
    borrowed(unsafe { webkit_uri_request_get_uri(webkit_download_get_request(download)) })
}

fn place(download: Ptr, id: u32, suggested: &str, destination: Destination) {
    if record_id(download) != Some(id) {
        return;
    }
    let webview = RECORDS.with_borrow(|records| records.get(&key(download)).map_or(WebViewId(0), |record| record.webview));
    let (landing, chosen, refusal) = match destination {
        Destination::Usual => (Landing::usual(&folder(webview), suggested), None, "could not choose a download destination"),
        Destination::Chosen(path) => (Landing::chosen(path.clone()), Some(path), "could not choose a download destination"),
        Destination::Cancelled => (None, None, "cancelled"),
    };
    let Some(landing) = landing else {
        RECORDS.with_borrow_mut(|records| {
            if let Some(record) = records.get_mut(&key(download)) {
                record.error = Some(refusal.to_string());
            }
        });
        unsafe { webkit_download_cancel(download) };
        return;
    };
    let target = cstring(&landing.file.to_string_lossy());
    unsafe { webkit_download_set_destination(download, target.as_ptr()) };
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&key(download)) {
            record.landing = Some(landing);
        }
    });
    runtime::emit(Event::DownloadStarted { webview, id, url: request_url(download), suggested_name: suggested.to_string() });
    if let Some(path) = chosen {
        runtime::emit(Event::Browse(BrowseEvent::SaveChosen { id, path }));
    }
}

unsafe extern "C" fn on_received_data(download: Ptr, _length: u64, _data: Ptr) {
    let Some(id) = record_id(download) else {
        return;
    };
    let received = unsafe { webkit_download_get_received_data_length(download) };
    let response = unsafe { webkit_download_get_response(download) };
    let length = if response.is_null() { 0 } else { unsafe { webkit_uri_response_get_content_length(response) } };
    runtime::emit(Event::DownloadProgress { id, received, total: (length > 0).then_some(length) });
}

unsafe extern "C" fn on_failed(download: Ptr, error: *mut GError, _data: Ptr) {
    let message = error_text(error);
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&key(download)) {
            record.error.get_or_insert(message);
        }
    });
}

unsafe extern "C" fn on_finished(download: Ptr, data: Ptr) {
    let Some(record) = RECORDS.with_borrow_mut(|records| records.remove(&key(download))) else {
        return;
    };
    disconnect_data(download, data);
    unsafe { g_object_unref(download) };
    let path = if record.error.is_none() { record.landing.map(Landing::settle) } else { None };
    runtime::emit(Event::DownloadFinished { id: record.id, path, error: record.error });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_follow_the_xdg_folder_when_it_is_set() {
        let fallback = PathBuf::from("/home/ada/Downloads");
        assert_eq!(
            choose_downloads_dir(Some("/home/ada/Telechargements".into()), fallback.clone()),
            PathBuf::from("/home/ada/Telechargements")
        );
        assert_eq!(choose_downloads_dir(Some(String::new()), fallback.clone()), fallback);
        assert_eq!(choose_downloads_dir(Some("relative".into()), fallback.clone()), fallback);
        assert_eq!(choose_downloads_dir(None, fallback.clone()), fallback);
    }
}
