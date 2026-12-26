use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSObject, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSProgress, NSProgressReporting, NSString, NSURL, NSURLResponse, ns_string,
};
use objc2_web_kit::{WKDownload, WKDownloadDelegate};

use super::runtime;
use super::strings::{error_message, ns, url_string};
use crate::files::downloads_dir;
use crate::slices::browse::{BrowseEvent, Destination, Landing, route};
use crate::types::{Event, WebViewId};

struct DownloadRecord {
    id: u32,
    webview: WebViewId,
    download: Retained<WKDownload>,
    decided: Option<Destination>,
    landing: Option<Landing>,
    progress: Option<(Retained<NSProgress>, Retained<ProgressObserver>)>,
}

thread_local! {
    static DELEGATE: RefCell<Option<Retained<DownloadDelegate>>> = const { RefCell::new(None) };
    static RECORDS: RefCell<HashMap<usize, DownloadRecord>> = RefCell::new(HashMap::new());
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
    let download = RECORDS.with_borrow(|records| records.values().find(|record| record.id == id).map(|record| record.download.clone()));
    let Some(download) = download else {
        return false;
    };
    let block = block2::RcBlock::new(|_resume: *mut NSData| {});
    unsafe { download.cancel(Some(&block)) };
    true
}

fn key(download: &WKDownload) -> usize {
    ptr::from_ref(download) as usize
}

pub(crate) fn begin(mtm: MainThreadMarker, webview: WebViewId, download: &WKDownload) {
    begin_to(mtm, webview, download, None);
}

pub(crate) fn begin_to(mtm: MainThreadMarker, webview: WebViewId, download: &WKDownload, decided: Option<Destination>) {
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let delegate = DELEGATE.with_borrow_mut(|slot| slot.get_or_insert_with(|| DownloadDelegate::new(mtm)).clone());
    unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    RECORDS.with_borrow_mut(|records| {
        let record = DownloadRecord { id, webview, download: download.retain(), decided, landing: None, progress: None };
        records.insert(key(download), record)
    });
}

fn finish(download: &WKDownload, error: Option<String>) {
    let Some(record) = RECORDS.with_borrow_mut(|records| records.remove(&key(download))) else {
        return;
    };
    if let Some((progress, observer)) = &record.progress {
        unsafe { progress.removeObserver_forKeyPath(observer, ns_string!("completedUnitCount")) };
    }
    let path = if error.is_none() { record.landing.map(Landing::settle) } else { None };
    drop(record.download);
    runtime::emit(Event::DownloadFinished { id: record.id, path, error });
}

fn folder(webview: WebViewId) -> PathBuf {
    DIRECTORIES.with_borrow(|dirs| dirs.get(&webview).cloned()).unwrap_or_else(downloads_dir)
}

fn request_url(download: &WKDownload) -> String {
    unsafe { download.originalRequest() }.map(|request| url_string(request.URL())).unwrap_or_default()
}

fn record_id(download: &WKDownload) -> Option<u32> {
    RECORDS.with_borrow(|records| records.get(&key(download)).map(|record| record.id))
}

fn place(download: &WKDownload, id: u32, suggested: &str, destination: Destination) -> Result<PathBuf, &'static str> {
    const NO_DESTINATION: &str = "could not choose a download destination";
    if record_id(download) != Some(id) {
        return Err("cancelled");
    }
    let webview = RECORDS.with_borrow(|records| records.get(&key(download)).map(|record| record.webview)).ok_or(NO_DESTINATION)?;
    let (landing, chosen) = match destination {
        Destination::Usual => (Landing::usual(&folder(webview), suggested), None),
        Destination::Chosen(path) => (Landing::chosen(path.clone()), Some(path)),
        Destination::Cancelled => return Err("cancelled"),
    };
    let landing = landing.ok_or(NO_DESTINATION)?;
    let path = landing.file.clone();
    let mtm = MainThreadMarker::new().ok_or(NO_DESTINATION)?;
    let progress = download.progress();
    let observer = ProgressObserver::new(mtm, id);
    unsafe {
        progress.addObserver_forKeyPath_options_context(
            &observer,
            ns_string!("completedUnitCount"),
            NSKeyValueObservingOptions::New,
            ptr::null_mut(),
        );
    }
    RECORDS.with_borrow_mut(|records| {
        if let Some(record) = records.get_mut(&key(download)) {
            record.landing = Some(landing);
            record.progress = Some((progress, observer));
        }
    });
    runtime::emit(Event::DownloadStarted { webview, id, url: request_url(download), suggested_name: suggested.to_string() });
    if let Some(path) = chosen {
        runtime::emit(Event::Browse(BrowseEvent::SaveChosen { id, path }));
    }
    Ok(path)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveDownloadDelegate"]
    pub(crate) struct DownloadDelegate;

    unsafe impl NSObjectProtocol for DownloadDelegate {}

    unsafe impl WKDownloadDelegate for DownloadDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            _response: &NSURLResponse,
            suggested: &NSString,
            completion: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let known = RECORDS.with_borrow_mut(|records| {
                records.get_mut(&key(download)).map(|record| (record.id, record.webview, record.decided.take()))
            });
            let Some((id, webview, decided)) = known else {
                completion.call((ptr::null_mut(),));
                return;
            };
            let suggested = suggested.to_string();
            let name = suggested.clone();
            let held = download.retain();
            let completion = completion.copy();
            let request = route(decided, webview, request_url(download), &folder(webview), &suggested, move |destination| {
                match place(&held, id, &name, destination) {
                    Ok(path) => {
                        let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
                        completion.call((Retained::as_ptr(&url).cast_mut(),));
                    }
                    Err(refusal) => {
                        completion.call((ptr::null_mut(),));
                        if record_id(&held) == Some(id) {
                            finish(&held, Some(refusal.to_string()));
                        }
                    }
                }
            });
            if let Some(event) = request {
                runtime::emit(event);
            }
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            finish(download, None);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            finish(download, Some(error_message(error)));
        }
    }
);

impl DownloadDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

pub(crate) struct ProgressIvars {
    id: u32,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveDownloadProgressObserver"]
    #[ivars = ProgressIvars]
    pub(crate) struct ProgressObserver;

    unsafe impl NSObjectProtocol for ProgressObserver {}

    impl ProgressObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            if MainThreadMarker::new().is_none() {
                return;
            }
            let Some(progress) = object.and_then(|object| object.downcast_ref::<NSProgress>()) else {
                return;
            };
            let received = u64::try_from(progress.completedUnitCount()).unwrap_or(0);
            let total = u64::try_from(progress.totalUnitCount()).ok();
            runtime::emit(Event::DownloadProgress {
                id: self.ivars().id,
                received,
                total,
            });
        }
    }
);

impl ProgressObserver {
    fn new(mtm: MainThreadMarker, id: u32) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ProgressIvars { id });
        unsafe { msg_send![super(this), init] }
    }
}
