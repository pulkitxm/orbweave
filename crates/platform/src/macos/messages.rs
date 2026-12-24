use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKUserContentController};

use super::runtime;
use super::strings::object_to_json;
use crate::types::{Event, WebViewId};

pub(crate) struct HandlerIvars {
    webview: WebViewId,
}

fn message_json(message: &WKScriptMessage) -> String {
    let body = unsafe { message.body() };
    object_to_json(Some(&body))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveChromeMessageHandler"]
    #[ivars = HandlerIvars]
    pub(crate) struct ChromeMessageHandler;

    unsafe impl NSObjectProtocol for ChromeMessageHandler {}

    unsafe impl WKScriptMessageHandler for ChromeMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            runtime::emit(Event::ChromeMessage { webview: self.ivars().webview, json: message_json(message) });
        }
    }
);

impl ChromeMessageHandler {
    pub(crate) fn new(mtm: MainThreadMarker, webview: WebViewId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HandlerIvars { webview });
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveAgentMessageHandler"]
    #[ivars = HandlerIvars]
    pub(crate) struct AgentMessageHandler;

    unsafe impl NSObjectProtocol for AgentMessageHandler {}

    unsafe impl WKScriptMessageHandlerWithReply for AgentMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn did_receive(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
            reply: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
        ) {
            let json = message_json(message);
            reply.call((ptr::null_mut(), ptr::null_mut()));
            runtime::emit(Event::AgentMessage { webview: self.ivars().webview, json });
        }
    }
);

impl AgentMessageHandler {
    pub(crate) fn new(mtm: MainThreadMarker, webview: WebViewId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HandlerIvars { webview });
        unsafe { msg_send![super(this), init] }
    }
}
