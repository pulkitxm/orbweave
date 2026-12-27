use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::NSEventModifierFlags;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSHTTPURLResponse, NSMutableCopying, NSMutableURLRequest, NSObject, NSString, NSURL,
    NSURLErrorCancelled, NSURLRequest, ns_string,
};
use objc2_web_kit::{
    WKContentWorld, WKDownload, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKNavigationType, WKWebView, WKWebpagePreferences,
};

use super::app::App;
use super::download;
use super::page_script::{Cause, run_script};
use super::runtime;
use super::strings::{error_message, ns, url_string};
use super::waiting;
use crate::certificates::{self, FailedChecks};
use crate::chrome_url::is_chrome_url;
use crate::failure::{Failure, failure_html};
use crate::files::is_attachment_disposition;
use crate::link_cleaning::cleaned_moves;
use crate::slices::EnvEvent;
use crate::types::{Event, WebViewId};

const FRAME_LOAD_INTERRUPTED: isize = 102;
const MIDDLE_BUTTON: isize = 1 << 2;
const BLANK: &str = "about:blank";
const NOT_ALLOWED: &str = "The browser does not allow this address";

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecTrustSetNetworkFetchAllowed(trust: &AnyObject, allowed: u8) -> i32;
    fn SecTrustEvaluateWithError(trust: &AnyObject, error: *mut *mut NSError) -> bool;
    fn SecTrustCopyResult(trust: &AnyObject) -> *mut NSDictionary;
    fn SecTrustCopyCertificateChain(trust: &AnyObject) -> *mut NSArray;
    fn SecCertificateCopyNotValidBeforeDate(certificate: &AnyObject) -> *mut NSDate;
}

pub(crate) struct NavigationIvars {
    webview: WebViewId,
    chrome: bool,
    started: RefCell<String>,
    failure: RefCell<Option<FailurePage>>,
    asked: RefCell<Option<Asked>>,
    held_scripts: RefCell<Vec<Script>>,
}

type Script = Box<dyn FnOnce(&mut App)>;

struct Asked {
    navigation: Retained<WKNavigation>,
    request: Retained<NSURLRequest>,
    decided: bool,
    overtaken: bool,
}

struct FailurePage {
    url: String,
    navigation: Option<Retained<WKNavigation>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveNavigationDelegate"]
    #[ivars = NavigationIvars]
    pub(crate) struct NavigationDelegate;

    unsafe impl NSObjectProtocol for NavigationDelegate {}

    unsafe impl WKNavigationDelegate for NavigationDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:preferences:decisionHandler:))]
        fn decide_action(
            &self,
            web_view: &WKWebView,
            action: &WKNavigationAction,
            preferences: &WKWebpagePreferences,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>)>,
        ) {
            super::env::webpage_preferences(self.ivars().webview, preferences);
            if self.shows_failure_of(&action_url(action)) {
                decision.call((WKNavigationActionPolicy::Allow, NonNull::from(preferences)));
                return;
            }
            let policy = self.action_policy(action);
            self.asked_is_decided(action, policy);
            if policy == WKNavigationActionPolicy::Allow
                && let Some(clean) = cleaned_request(self.ivars().webview, &current_url(web_view), action)
            {
                decision.call((WKNavigationActionPolicy::Cancel, NonNull::from(preferences)));
                self.open(web_view, &clean);
                return;
            }
            decision.call((policy, NonNull::from(preferences)));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _web_view: &WKWebView,
            response: &WKNavigationResponse,
            decision: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            if self.shows_failure_of(&url_string(unsafe { response.response() }.URL())) {
                decision.call((WKNavigationResponsePolicy::Allow,));
                return;
            }
            super::env::document_response(self.ivars().webview, response);
            let downloadable = !unsafe { response.canShowMIMEType() } || is_attachment(response);
            let policy = if downloadable { WKNavigationResponsePolicy::Download } else { WKNavigationResponsePolicy::Allow };
            decision.call((policy,));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            if self.is_failure_page(navigation) {
                return;
            }
            self.failure_page_ends();
            if let Some(navigation) = navigation {
                self.take_asked(navigation);
            }
            let url = current_url(web_view);
            self.ivars().started.replace(url.clone());
            runtime::emit(Event::NavigationStarted { webview: self.ivars().webview, url });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            if self.is_failure_page(navigation) {
                return;
            }
            self.asked_is_overtaken();
            let url = current_url(web_view);
            let asked = self.ivars().started.borrow().clone();
            if url == BLANK && asked.starts_with("http") {
                runtime::emit(Event::LoadFailed { webview: self.ivars().webview, url: asked.clone(), error: NOT_ALLOWED.to_owned() });
                let failure = Failure::of_refused_address(&asked);
                self.show_failure(web_view, asked, failure, NOT_ALLOWED);
                return;
            }
            let (webview, blank) = (self.ivars().webview, url == BLANK);
            runtime::schedule(move |app| app.page_arrived(webview, blank));
            runtime::emit(Event::NavigationCommitted { webview: self.ivars().webview, url });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>) {
            if current_url(web_view) != BLANK {
                waiting::finished(self.mtm(), web_view);
            }
            if self.is_failure_page(navigation) {
                self.failure_page_ends();
                return;
            }
            if self.awaits_failure_page() || self.asks_again_if_lost(web_view) {
                return;
            }
            runtime::emit(Event::LoadFinished { webview: self.ivars().webview, url: current_url(web_view) });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(&self, web_view: &WKWebView, navigation: Option<&WKNavigation>, error: &NSError) {
            if let Some(navigation) = navigation {
                self.take_asked(navigation);
            }
            if self.is_failure_page(navigation) {
                self.failure_page_ends();
                return;
            }
            if let Some(url) = self.report_failure(error) {
                let failure = Failure::from_foundation(&error.domain().to_string(), error.code());
                self.show_failure(web_view, url, failure, &error_message(error));
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _web_view: &WKWebView, navigation: Option<&WKNavigation>, error: &NSError) {
            if self.is_failure_page(navigation) {
                self.failure_page_ends();
                return;
            }
            self.report_failure(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn process_terminated(&self, web_view: &WKWebView) {
            waiting::uncover(web_view);
            self.failure_page_ends();
            runtime::emit(Event::WebProcessTerminated { webview: self.ivars().webview });
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, _web_view: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            download::begin(self.mtm(), self.ivars().webview, download);
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn auth_challenge(&self, _web_view: &WKWebView, challenge: &AnyObject, handler: &block2::DynBlock<dyn Fn(isize, *mut AnyObject)>) {
            super::page::http_challenge(self.mtm(), self.ivars().webview, challenge, handler);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, web_view: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            download::begin(self.mtm(), self.ivars().webview, download);
            runtime::emit(Event::LoadFinished { webview: self.ivars().webview, url: current_url(web_view) });
        }
    }

    impl NavigationDelegate {
        #[unsafe(method(_webViewWebProcessDidBecomeUnresponsive:))]
        fn process_unresponsive(&self, _web_view: &WKWebView) {
            runtime::emit(Event::WebProcessUnresponsive { webview: self.ivars().webview });
        }
    }
);

fn is_attachment(response: &WKNavigationResponse) -> bool {
    unsafe { response.response() }
        .downcast::<NSHTTPURLResponse>()
        .ok()
        .and_then(|http| http.valueForHTTPHeaderField(ns_string!("Content-Disposition")))
        .is_some_and(|disposition| is_attachment_disposition(&disposition.to_string()))
}

fn is_redirect(action: &WKNavigationAction) -> bool {
    action.respondsToSelector(sel!(_isRedirect)) && unsafe { msg_send![action, _isRedirect] }
}

fn cleaned_request(webview: WebViewId, page: &str, action: &WKNavigationAction) -> Option<Retained<NSMutableURLRequest>> {
    let main_frame = unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
    let kind = unsafe { action.navigationType() };
    if main_frame && !is_redirect(action) && (kind == WKNavigationType::BackForward || action_user_gesture(action)) {
        cleaned_moves(|moves| moves.forget(webview));
    }
    if !main_frame || kind == WKNavigationType::BackForward || kind == WKNavigationType::Reload {
        return None;
    }
    let request = unsafe { action.request() };
    if request.HTTPMethod().is_some_and(|method| !method.to_string().eq_ignore_ascii_case("GET")) {
        return None;
    }
    let url = action_url(action);
    let clean = if crate::link_cleaning() { cleaned_moves(|moves| moves.clean(webview, &url, page)) } else { None };
    let referrer = request
        .valueForHTTPHeaderField(ns_string!("Referer"))
        .filter(|_| clean.is_some() || crate::protections().trim_referrer)
        .and_then(|referrer| crate::protections::trimmed_referrer(&referrer.to_string(), clean.as_deref().unwrap_or(&url)));
    if clean.is_none() && referrer.is_none() {
        return None;
    }
    let copy = request.mutableCopy();
    if let Some(clean) = clean {
        cleaned_moves(|moves| moves.took(webview, &clean));
        copy.setURL(Some(&*NSURL::URLWithString(&NSString::from_str(&clean))?));
    }
    if let Some(referrer) = referrer {
        copy.setValue_forHTTPHeaderField(Some(&NSString::from_str(&referrer)), ns_string!("Referer"));
    }
    Some(copy)
}

fn failed_checks(error: &NSError) -> FailedChecks {
    let mut failed = FailedChecks::default();
    let Some(trust) = error.userInfo().objectForKey(ns_string!("NSURLErrorFailingURLPeerTrustErrorKey")) else {
        return failed;
    };
    let (result, chain) = unsafe {
        SecTrustSetNetworkFetchAllowed(&trust, 0);
        SecTrustEvaluateWithError(&trust, std::ptr::null_mut());
        (Retained::from_raw(SecTrustCopyResult(&trust)), Retained::from_raw(SecTrustCopyCertificateChain(&trust)))
    };
    let details = result.and_then(|result| result.objectForKey(ns_string!("TrustResultDetails")));
    let details = details.and_then(|details| details.downcast::<NSArray>().ok());
    let certificates = details.iter().flat_map(|details| details.iter()).filter_map(|found| found.downcast::<NSDictionary>().ok());
    for name in certificates.flat_map(|found| found.allKeys()).filter_map(|name| name.downcast::<NSString>().ok()) {
        match name.to_string().as_str() {
            "StatusCodes" => {}
            "TemporalValidity" => failed.dates = true,
            "SSLHostname" => failed.name = true,
            _ => failed.others = true,
        }
    }
    let begins = chain.and_then(|chain| chain.firstObject());
    let begins = begins.and_then(|certificate| unsafe { Retained::from_raw(SecCertificateCopyNotValidBeforeDate(&certificate)) });
    failed.begins_later = begins.is_some_and(|begins| begins.timeIntervalSinceNow() > 0.0);
    failed
}

fn current_url(web_view: &WKWebView) -> String {
    url_string(unsafe { web_view.URL() })
}

pub(crate) fn action_url(action: &WKNavigationAction) -> String {
    url_string(unsafe { action.request() }.URL())
}

pub(crate) fn action_user_gesture(action: &WKNavigationAction) -> bool {
    if action.respondsToSelector(sel!(_isUserInitiated)) {
        return unsafe { msg_send![action, _isUserInitiated] };
    }
    unsafe { action.navigationType() == WKNavigationType::LinkActivated }
}

impl NavigationDelegate {
    pub(crate) fn new(mtm: MainThreadMarker, webview: WebViewId, chrome: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(NavigationIvars {
            webview,
            chrome,
            started: RefCell::default(),
            failure: RefCell::default(),
            asked: RefCell::default(),
            held_scripts: RefCell::default(),
        });
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn open(&self, view: &WKWebView, request: &NSURLRequest) {
        let navigation = unsafe { view.loadRequest(request) };
        let asked = navigation.map(|navigation| Asked { navigation, request: request.retain(), decided: false, overtaken: false });
        self.ivars().asked.replace(asked.filter(|_| !self.ivars().chrome));
    }

    pub(crate) fn forget_asked(&self) {
        self.ivars().asked.take();
    }

    fn asked_is_decided(&self, action: &WKNavigationAction, policy: WKNavigationActionPolicy) {
        if !unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() }) {
            return;
        }
        let mut asked = self.ivars().asked.borrow_mut();
        asked.take_if(|asked| {
            if url_string(asked.request.URL()) != action_url(action) {
                return asked.decided && !asked.overtaken;
            }
            (asked.decided, asked.overtaken) = (true, false);
            policy != WKNavigationActionPolicy::Allow
        });
    }

    fn asked_is_overtaken(&self) {
        if let Some(asked) = self.ivars().asked.borrow_mut().as_mut() {
            asked.overtaken = true;
        }
    }

    fn asks_again_if_lost(&self, view: &WKWebView) -> bool {
        let asked = self.ivars().asked.borrow();
        let Some(asked) = asked.as_ref().filter(|asked| asked.overtaken) else {
            return false;
        };
        let (webview, navigation, shown, url) = (self.ivars().webview, asked.navigation.clone(), view.retain(), current_url(view));
        let answered = RcBlock::new(move |_: *mut AnyObject, error: *mut NSError| {
            let (navigation, shown, url, alive) = (navigation.clone(), shown.clone(), url.clone(), error.is_null());
            runtime::schedule(move |app| app.page_answered(webview, &shown, &navigation, url, alive));
        });
        let world = unsafe { WKContentWorld::pageWorld(self.mtm()) };
        run_script(view, "return 0;", &world, Cause::Browser, &answered);
        true
    }

    fn take_asked(&self, navigation: &WKNavigation) -> Option<Retained<NSURLRequest>> {
        let asked = self.ivars().asked.borrow_mut().take_if(|asked| std::ptr::eq(&*asked.navigation, navigation));
        asked.map(|asked| asked.request)
    }

    pub(crate) fn awaits_failure_page(&self) -> bool {
        self.ivars().failure.borrow().is_some()
    }

    pub(crate) fn hold_script(&self, script: Script) {
        self.ivars().held_scripts.borrow_mut().push(script);
    }

    pub(crate) fn failure_page_ends(&self) {
        self.ivars().failure.take();
        self.ivars().held_scripts.take().into_iter().for_each(runtime::schedule);
    }

    fn is_failure_page(&self, navigation: Option<&WKNavigation>) -> bool {
        let failure = self.ivars().failure.borrow();
        let shown = failure.as_ref().and_then(|failure| failure.navigation.as_deref());
        shown.zip(navigation).is_some_and(|(shown, navigation)| std::ptr::eq(shown, navigation))
    }

    fn shows_failure_of(&self, url: &str) -> bool {
        self.ivars().failure.borrow().as_ref().is_some_and(|failure| failure.url == url)
    }

    fn show_failure(&self, web_view: &WKWebView, url: String, failure: Failure, detail: &str) {
        let Some(address) = NSURL::URLWithString(&ns(&url)).filter(|_| !self.ivars().chrome) else {
            return;
        };
        let html = ns(&failure_html(&url, failure, detail));
        self.ivars().failure.replace(Some(FailurePage { url: url_string(Some(address.clone())), navigation: None }));
        let navigation = unsafe { web_view.loadSimulatedRequest_responseHTMLString(&NSURLRequest::requestWithURL(&address), &html) };
        if let Some(failure) = self.ivars().failure.borrow_mut().as_mut() {
            failure.navigation = Some(navigation);
        }
    }

    fn action_policy(&self, action: &WKNavigationAction) -> WKNavigationActionPolicy {
        if unsafe { action.shouldPerformDownload() } {
            return WKNavigationActionPolicy::Download;
        }
        let url = action_url(action);
        let main_frame = unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
        let link = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
        let wants_new_tab = link
            && (unsafe { action.modifierFlags() }.contains(NSEventModifierFlags::Command)
                || unsafe { action.buttonNumber() } == MIDDLE_BUTTON);
        let leaves_chrome = self.ivars().chrome && main_frame && !is_chrome_url(&url) && !url.starts_with("about:");
        if wants_new_tab || leaves_chrome {
            let behind = wants_new_tab && !self.ivars().chrome && !unsafe { action.modifierFlags() }.contains(NSEventModifierFlags::Shift);
            runtime::emit(Event::NewWindowRequested { webview: self.ivars().webview, url, user_gesture: true, behind });
            return WKNavigationActionPolicy::Cancel;
        }
        if !self.ivars().chrome && is_chrome_url(&url) {
            return WKNavigationActionPolicy::Cancel;
        }
        WKNavigationActionPolicy::Allow
    }

    fn report_failure(&self, error: &NSError) -> Option<String> {
        let domain = error.domain();
        let code = error.code();
        let cancelled = domain.isEqualToString(ns_string!("NSURLErrorDomain")) && code == NSURLErrorCancelled;
        let interrupted = domain.isEqualToString(ns_string!("WebKitErrorDomain")) && code == FRAME_LOAD_INTERRUPTED;
        if cancelled || interrupted {
            return None;
        }
        let loading = domain.isEqualToString(ns_string!("NSURLErrorDomain"));
        let faults = if loading { certificates::from_foundation(code, failed_checks(error)) } else { Vec::new() };
        let failing = error
            .userInfo()
            .objectForKey(ns_string!("NSErrorFailingURLKey"))
            .and_then(|value| value.downcast::<NSURL>().ok())
            .map(|url| url_string(Some(url)));
        let webview = self.ivars().webview;
        let url = failing.unwrap_or_else(|| self.ivars().started.borrow().clone());
        if !faults.is_empty() {
            runtime::emit(Event::Env(EnvEvent::BadCertificate { webview, url, faults }));
            return None;
        }
        runtime::emit(Event::LoadFailed { webview, url: url.clone(), error: error_message(error) });
        Some(url)
    }
}

impl App {
    fn page_answered(&mut self, id: WebViewId, view: &WKWebView, asked: &WKNavigation, url: String, alive: bool) {
        let Some(entry) = self.entry(id) else {
            return;
        };
        match entry.navigation.take_asked(asked) {
            Some(request) if alive => drop(unsafe { view.loadRequest(&request) }),
            Some(_) => runtime::emit(Event::LoadFinished { webview: id, url }),
            None => {}
        }
    }
}
