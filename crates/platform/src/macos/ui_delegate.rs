use std::path::PathBuf;
use std::ptr;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigationAction, WKOpenPanelParameters, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate,
    WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};

use super::navigation::{action_url, action_user_gesture};
use super::runtime;
use super::settle::Settle;
use super::strings::ns;
use crate::page_question;
use crate::types::{DialogKind, Event, WebViewId};

pub(crate) struct UiIvars {
    webview: WebViewId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveUiDelegate"]
    #[ivars = UiIvars]
    pub(crate) struct UiDelegate;

    unsafe impl NSObjectProtocol for UiDelegate {}

    unsafe impl WKUIDelegate for UiDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            runtime::emit(Event::NewWindowRequested {
                webview: self.ivars().webview,
                url: action_url(action),
                user_gesture: action_user_gesture(action),
                behind: false,
            });
            None
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let completion = completion.copy();
            let settle = Settle::new(move |_: Option<String>| completion.call(()), None);
            self.dialog(DialogKind::Alert, message, None, settle);
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(Bool)>,
        ) {
            let completion = completion.copy();
            let settle = Settle::new(
                move |answer: Option<String>| completion.call((Bool::new(answer.is_some()),)),
                None,
            );
            self.dialog(DialogKind::Confirm, message, None, settle);
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _web_view: &WKWebView,
            prompt: &NSString,
            default_text: Option<&NSString>,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(*mut NSString)>,
        ) {
            let completion = completion.copy();
            let settle = Settle::new(
                move |answer: Option<String>| match answer {
                    Some(text) => {
                        let text = ns(&text);
                        completion.call((Retained::as_ptr(&text).cast_mut(),));
                    }
                    None => completion.call((ptr::null_mut(),)),
                },
                None,
            );
            let default = default_text.map(|text| text.to_string());
            self.dialog(DialogKind::Prompt, prompt, default, settle);
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            _web_view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            let completion = completion.copy();
            let settle = Settle::new(move |paths: Vec<PathBuf>| finish_open_panel(&completion, paths), Vec::new());
            runtime::emit(Event::FileChooser {
                webview: self.ivars().webview,
                multiple: unsafe { parameters.allowsMultipleSelection() },
                reply: Box::new(move |paths| settle.finish(paths)),
            });
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_permission(
            &self,
            _web_view: &WKWebView,
            origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            kind: WKMediaCaptureType,
            decision: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            let decision = decision.copy();
            let settle = Settle::new(
                move |granted: bool| {
                    let answer = if granted {
                        WKPermissionDecision::Grant
                    } else {
                        WKPermissionDecision::Deny
                    };
                    decision.call((answer,));
                },
                false,
            );
            runtime::emit(Event::PermissionRequested {
                webview: self.ivars().webview,
                origin: origin_string(origin),
                kind: capture_kind(kind).to_string(),
                reply: Box::new(move |granted| settle.finish(granted)),
            });
        }
    }

    impl UiDelegate {
        #[unsafe(method(_webView:runBeforeUnloadConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn before_unload(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(Bool)>,
        ) {
            let completion = completion.copy();
            let settle = Settle::new(
                move |answer: Option<String>| completion.call((Bool::new(answer.is_some()),)),
                Some(String::new()),
            );
            self.dialog(DialogKind::BeforeUnload, message, None, settle);
        }
    }
);

fn finish_open_panel(completion: &RcBlock<dyn Fn(*mut NSArray<NSURL>)>, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        completion.call((ptr::null_mut(),));
        return;
    }
    let urls: Vec<Retained<NSURL>> = paths.iter().map(|path| NSURL::fileURLWithPath(&ns(&path.to_string_lossy()))).collect();
    let array = NSArray::from_retained_slice(&urls);
    completion.call((Retained::as_ptr(&array).cast_mut(),));
}

fn capture_kind(kind: WKMediaCaptureType) -> &'static str {
    match kind {
        WKMediaCaptureType::Camera => "camera",
        WKMediaCaptureType::Microphone => "microphone",
        _ => "camera_and_microphone",
    }
}

fn origin_string(origin: &WKSecurityOrigin) -> String {
    let (protocol, host, port) = unsafe { (origin.protocol().to_string(), origin.host().to_string(), origin.port()) };
    if port > 0 { format!("{protocol}://{host}:{port}") } else { format!("{protocol}://{host}") }
}

impl UiDelegate {
    pub(crate) fn new(mtm: MainThreadMarker, webview: WebViewId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(UiIvars { webview });
        unsafe { msg_send![super(this), init] }
    }

    fn dialog(&self, kind: DialogKind, message: &NSString, default: Option<String>, settle: Settle<Option<String>>) {
        let (webview, message) = (self.ivars().webview, message.to_string());
        let reply = page_question::ask(webview, kind, &message, default.as_deref(), Box::new(move |answer| settle.finish(answer)));
        runtime::emit(Event::Dialog { webview, kind, message, default, reply });
    }
}
