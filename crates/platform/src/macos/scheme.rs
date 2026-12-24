use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSURLErrorBadURL, ns_string,
};
use objc2_web_kit::{WKURLSchemeHandler, WKURLSchemeTask, WKWebView};

use super::strings::{ns, url_string};
use crate::chrome_url::chrome_request_path;
use crate::types::ChromeResolver;

type Resolver = Rc<dyn Fn(&str) -> Option<(String, Vec<u8>)>>;

thread_local! {
    static RESOLVER: RefCell<Option<Resolver>> = const { RefCell::new(None) };
}

pub fn set_chrome_resolver(resolver: ChromeResolver) {
    RESOLVER.set(Some(Rc::from(resolver)));
}

fn resolve(url: &str) -> Option<(String, Vec<u8>)> {
    let path = chrome_request_path(url)?;
    let resolver = RESOLVER.with_borrow(Clone::clone)?;
    resolver(&path)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveChromeSchemeHandler"]
    pub(crate) struct SchemeHandler;

    unsafe impl NSObjectProtocol for SchemeHandler {}

    unsafe impl WKURLSchemeHandler for SchemeHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_task(&self, _web_view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            respond(task);
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_task(&self, _web_view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }
);

impl SchemeHandler {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

fn respond(task: &ProtocolObject<dyn WKURLSchemeTask>) {
    let request = unsafe { task.request() };
    let Some(url) = request.URL() else {
        fail(task);
        return;
    };
    let address = url_string(Some(url.clone()));
    let (status, mime, body) = match resolve(&address) {
        Some((mime, body)) => (200, mime, body),
        None => (404, "text/plain".to_string(), b"not found".to_vec()),
    };
    let keys: [&NSString; 3] = [&ns("Content-Type"), &ns("Cache-Control"), &ns("Content-Length")];
    let mime = ns(&mime);
    let cache = ns("no-store");
    let length = ns(&body.len().to_string());
    let headers = NSDictionary::from_slices(&keys, &[&*mime, &*cache, &*length]);
    let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        &url,
        status,
        Some(&ns("HTTP/1.1")),
        Some(&headers),
    );
    let Some(response) = response else {
        fail(task);
        return;
    };
    unsafe {
        task.didReceiveResponse(&response);
        task.didReceiveData(&NSData::with_bytes(&body));
        task.didFinish();
    }
}

fn fail(task: &ProtocolObject<dyn WKURLSchemeTask>) {
    unsafe {
        let error = NSError::errorWithDomain_code_userInfo(ns_string!("NSURLErrorDomain"), NSURLErrorBadURL, None);
        task.didFailWithError(&error);
    }
}
