use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};

use super::strings::{error_text, hstring, take};
use crate::devtools::error_message;

pub(crate) type Done = Box<dyn FnOnce(Result<String, String>)>;

pub(crate) fn call(webview: &ICoreWebView2, method: &str, params: &Value, done: impl FnOnce(Result<String, String>) + 'static) {
    let slot: Rc<RefCell<Option<Done>>> = Rc::new(RefCell::new(Some(Box::new(done))));
    let callback_slot = Rc::clone(&slot);
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
        let outcome = match result {
            Ok(()) => Ok(json),
            Err(error) => Err(if json.is_empty() { error_text(&error) } else { error_message(&json) }),
        };
        if let Some(done) = callback_slot.borrow_mut().take() {
            done(outcome);
        }
        Ok(())
    }));
    let method = hstring(method);
    let params = hstring(&params.to_string());
    if let Err(error) = unsafe { webview.CallDevToolsProtocolMethod(&method, &params, &handler) }
        && let Some(done) = slot.borrow_mut().take()
    {
        done(Err(error_text(&error)));
    }
}

pub(crate) fn fire(webview: &ICoreWebView2, method: &str, params: &Value) {
    call(webview, method, params, |_| {});
}

pub(crate) fn subscribe(webview: &ICoreWebView2, event: &str, mut handle: impl FnMut(String) + 'static) -> windows::core::Result<()> {
    let receiver = unsafe { webview.GetDevToolsProtocolEventReceiver(&hstring(event))? };
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut value = windows::core::PWSTR::null();
            if unsafe { args.ParameterObjectAsJson(&mut value) }.is_ok() {
                handle(take(value));
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut token) }
}

pub(crate) struct Countdown {
    remaining: Cell<usize>,
    done: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Countdown {
    pub(crate) fn new(done: impl FnOnce() + 'static) -> Rc<Self> {
        Rc::new(Self { remaining: Cell::new(1), done: RefCell::new(Some(Box::new(done))) })
    }

    pub(crate) fn add(&self) {
        self.remaining.set(self.remaining.get() + 1);
    }

    pub(crate) fn tick(&self) {
        let left = self.remaining.get().saturating_sub(1);
        self.remaining.set(left);
        if left == 0
            && let Some(done) = self.done.borrow_mut().take()
        {
            done();
        }
    }
}
