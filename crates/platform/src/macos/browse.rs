use std::path::Path;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSURL, NSURLRequest};
use objc2_web_kit::WKDownload;

use super::dispatch;
use super::download;
use super::strings::{ns, parse_url};
use crate::slices::browse::Destination;
use crate::types::{Reply, WebViewId, WindowId};

impl super::App {
    pub fn open_path(&mut self, path: &Path) -> bool {
        let url = NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().openURL(&url)
    }

    pub fn hard_reload(&mut self, id: WebViewId) {
        if let Some(view) = self.web_view(id) {
            unsafe { view.reloadFromOrigin() };
        }
    }

    pub fn print(&mut self, id: WebViewId, window: Option<WindowId>, reply: Reply<()>) {
        if crate::hidden::is_hidden() {
            dispatch::fail_later(reply, "printing needs a visible window");
            return;
        }
        let Some(view) = self.web_view(id) else {
            dispatch::fail_later(reply, "unknown web view");
            return;
        };
        let Some(info_class) = AnyClass::get(c"NSPrintInfo") else {
            dispatch::fail_later(reply, "printing is not available");
            return;
        };
        let target = window.and_then(|window| self.ns_window(window)).or_else(|| view.window());
        unsafe {
            let info: *mut AnyObject = msg_send![info_class, sharedPrintInfo];
            let operation: *mut AnyObject = msg_send![&*view, printOperationWithPrintInfo: info];
            let Some(operation) = operation.as_ref() else {
                dispatch::fail_later(reply, "the page cannot be printed");
                return;
            };
            let _: () = msg_send![operation, setShowsPrintPanel: Bool::YES];
            let _: () = msg_send![operation, setShowsProgressPanel: Bool::YES];
            match target {
                Some(window) => {
                    let null: *mut AnyObject = ptr::null_mut();
                    let _: () = msg_send![
                        operation,
                        runOperationModalForWindow: &*window,
                        delegate: null,
                        didRunSelector: Option::<objc2::runtime::Sel>::None,
                        contextInfo: ptr::null_mut::<std::ffi::c_void>()
                    ];
                }
                None => {
                    let _: Bool = msg_send![operation, runOperation];
                }
            }
        }
        super::runtime::schedule(move |app| reply(app, Ok(())));
    }

    pub fn start_download(&mut self, id: WebViewId, url: &str) -> bool {
        self.start_download_to(id, url, None)
    }

    pub fn start_download_to(&mut self, id: WebViewId, url: &str, decided: Option<Destination>) -> bool {
        let Some(view) = self.web_view(id) else {
            return false;
        };
        let Some(address) = parse_url(url) else {
            return false;
        };
        let mtm = self.main_thread();
        let request = NSURLRequest::requestWithURL(&address);
        let block = RcBlock::new(move |started: NonNull<WKDownload>| {
            download::begin_to(mtm, id, unsafe { started.as_ref() }, decided.clone());
        });
        unsafe { view.startDownloadUsingRequest_completionHandler(&request, &block) };
        true
    }
}
