use block2::{DynBlock, RcBlock};
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel};
use objc2_foundation::{NSDictionary, NSError, NSObjectProtocol, NSString, NSURL};
use objc2_web_kit::{WKContentWorld, WKFrameInfo, WKWebView};

use super::strings::ns;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    Browser,
    Click,
}

type Answered = dyn Fn(*mut AnyObject, *mut NSError);

pub(crate) fn run_script(view: &WKWebView, body: &str, world: &WKContentWorld, cause: Cause, answered: &RcBlock<Answered>) {
    let body = ns(body);
    let quietly = sel!(_evaluateJavaScript:asAsyncFunction:withSourceURL:withArguments:forceUserGesture:inFrame:inWorld:completionHandler:);
    if cause == Cause::Browser && view.respondsToSelector(quietly) {
        let answered: &DynBlock<Answered> = answered;
        let _: () = unsafe {
            msg_send![
                view,
                _evaluateJavaScript: &*body,
                asAsyncFunction: true,
                withSourceURL: None::<&NSURL>,
                withArguments: None::<&NSDictionary<NSString, AnyObject>>,
                forceUserGesture: false,
                inFrame: None::<&WKFrameInfo>,
                inWorld: world,
                completionHandler: answered
            ]
        };
        return;
    }
    unsafe { view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(&body, None, None, world, Some(answered)) };
}
