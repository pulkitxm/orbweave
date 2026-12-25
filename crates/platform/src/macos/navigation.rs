use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSEventModifierFlags;
use objc2_foundation::{
    NSError, NSHTTPURLResponse, NSMutableCopying, NSMutableURLRequest, NSObject, NSString, NSURL, NSURLErrorCancelled, ns_string,
};
use objc2_web_kit::{
    WKDownload, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKNavigationType, WKWebView, WKWebpagePreferences,
};

use super::download;
use super::runtime;
use super::strings::{error_message, url_string};
use crate::chrome_url::is_chrome_url;
use crate::files::is_attachment_disposition;
use crate::types::{Event, WebViewId};

const FRAME_LOAD_INTERRUPTED: isize = 102;
const MIDDLE_BUTTON: isize = 2;

pub(crate) struct NavigationIvars {
    webview: WebViewId,
    chrome: bool,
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
            let policy = self.action_policy(action);
            if policy == WKNavigationActionPolicy::Allow
                && let Some(clean) = cleaned_request(action)
            {
                decision.call((WKNavigationActionPolicy::Cancel, NonNull::from(preferences)));
                unsafe { web_view.loadRequest(&clean) };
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
            super::env::document_response(self.ivars().webview, response);
            let downloadable = !unsafe { response.canShowMIMEType() } || is_attachment(response);
            let policy = if downloadable { WKNavigationResponsePolicy::Download } else { WKNavigationResponsePolicy::Allow };
            decision.call((policy,));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            runtime::emit(Event::NavigationStarted { webview: self.ivars().webview, url: current_url(web_view) });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            runtime::emit(Event::NavigationCommitted { webview: self.ivars().webview, url: current_url(web_view) });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            runtime::emit(Event::LoadFinished { webview: self.ivars().webview, url: current_url(web_view) });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.report_failure(web_view, error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.report_failure(web_view, error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn process_terminated(&self, _web_view: &WKWebView) {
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
);

fn is_attachment(response: &WKNavigationResponse) -> bool {
    unsafe { response.response() }
        .downcast::<NSHTTPURLResponse>()
        .ok()
        .and_then(|http| http.valueForHTTPHeaderField(ns_string!("Content-Disposition")))
        .is_some_and(|disposition| is_attachment_disposition(&disposition.to_string()))
}

fn cleaned_request(action: &WKNavigationAction) -> Option<Retained<NSMutableURLRequest>> {
    let main_frame = unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
    let kind = unsafe { action.navigationType() };
    if !main_frame || kind == WKNavigationType::BackForward || kind == WKNavigationType::Reload {
        return None;
    }
    let request = unsafe { action.request() };
    if request.HTTPMethod().is_some_and(|method| !method.to_string().eq_ignore_ascii_case("GET")) {
        return None;
    }
    let url = action_url(action);
    let clean = if crate::link_cleaning() { crate::clean_url(&url) } else { None };
    let referrer = request
        .valueForHTTPHeaderField(ns_string!("Referer"))
        .filter(|_| clean.is_some() || crate::protections().trim_referrer)
        .and_then(|referrer| crate::protections::trimmed_referrer(&referrer.to_string(), clean.as_deref().unwrap_or(&url)));
    if clean.is_none() && referrer.is_none() {
        return None;
    }
    let copy = request.mutableCopy();
    if let Some(clean) = clean {
        copy.setURL(Some(&*NSURL::URLWithString(&NSString::from_str(&clean))?));
    }
    if let Some(referrer) = referrer {
        copy.setValue_forHTTPHeaderField(Some(&NSString::from_str(&referrer)), ns_string!("Referer"));
    }
    Some(copy)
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
        let this = Self::alloc(mtm).set_ivars(NavigationIvars { webview, chrome });
        unsafe { msg_send![super(this), init] }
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
            runtime::emit(Event::NewWindowRequested { webview: self.ivars().webview, url, user_gesture: true });
            return WKNavigationActionPolicy::Cancel;
        }
        WKNavigationActionPolicy::Allow
    }

    fn report_failure(&self, web_view: &WKWebView, error: &NSError) {
        let domain = error.domain();
        let code = error.code();
        let cancelled = domain.isEqualToString(ns_string!("NSURLErrorDomain")) && code == NSURLErrorCancelled;
        let interrupted = domain.isEqualToString(ns_string!("WebKitErrorDomain")) && code == FRAME_LOAD_INTERRUPTED;
        if cancelled || interrupted {
            return;
        }
        let failing = error
            .userInfo()
            .objectForKey(ns_string!("NSErrorFailingURLStringKey"))
            .and_then(|value| value.downcast::<NSString>().ok())
            .map(|text| text.to_string());
        runtime::emit(Event::LoadFailed {
            webview: self.ivars().webview,
            url: failing.unwrap_or_else(|| current_url(web_view)),
            error: error_message(error),
        });
    }
}
