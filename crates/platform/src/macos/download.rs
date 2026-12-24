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
use crate::files::{downloads_dir, unique_path};
use crate::types::{Event, WebViewId};

struct DownloadRecord {
    id: u32,
    webview: WebViewId,
    download: Retained<WKDownload>,
    destination: Option<PathBuf>,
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
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let delegate = DELEGATE.with_borrow_mut(|slot| slot.get_or_insert_with(|| DownloadDelegate::new(mtm)).clone());
    unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    RECORDS.with_borrow_mut(|records| {
        records.insert(key(download), DownloadRecord { id, webview, download: download.retain(), destination: None, progress: None })
    });
}

fn finish(download: &WKDownload, error: Option<String>) {
    let Some(record) = RECORDS.with_borrow_mut(|records| records.remove(&key(download))) else {
        return;
    };
    if let Some((progress, observer)) = &record.progress {
        unsafe { progress.removeObserver_forKeyPath(observer, ns_string!("completedUnitCount")) };
    }
    let path = if error.is_none() { record.destination.clone() } else { None };
    drop(record.download);
    runtime::emit(Event::DownloadFinished { id: record.id, path, error });
}

fn choose_destination(download: &WKDownload, suggested: &str) -> Option<PathBuf> {
    let webview = RECORDS.with_borrow(|records| records.get(&key(download)).map(|record| record.webview));
    let dir = webview.and_then(|webview| DIRECTORIES.with_borrow(|dirs| dirs.get(&webview).cloned())).unwrap_or_else(downloads_dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let path = unique_path(&dir, suggested, |candidate| candidate.exists());
    let mtm = MainThreadMarker::new()?;
    let progress = download.progress();
    let id = RECORDS.with_borrow(|records| records.get(&key(download)).map(|r| r.id))?;
    let observer = ProgressObserver::new(mtm, id);
    unsafe {
        progress.addObserver_forKeyPath_options_context(
            &observer,
            ns_string!("completedUnitCount"),
            NSKeyValueObservingOptions::New,
            ptr::null_mut(),
        );
    }
    let started = RECORDS.with_borrow_mut(|records| {
        let record = records.get_mut(&key(download))?;
        record.destination = Some(path.clone());
        record.progress = Some((progress, observer));
        let url = unsafe { download.originalRequest() }.map(|request| url_string(request.URL())).unwrap_or_default();
        Some(Event::DownloadStarted { webview: record.webview, id: record.id, url, suggested_name: suggested.to_string() })
    })?;
    runtime::emit(started);
    Some(path)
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
            match choose_destination(download, &suggested.to_string()) {
                Some(path) => {
                    let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
                    completion.call((Retained::as_ptr(&url).cast_mut(),));
                }
                None => {
                    completion.call((ptr::null_mut(),));
                    finish(download, Some("could not choose a download destination".to_string()));
                }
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
