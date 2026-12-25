use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSModalResponse, NSSecureTextField, NSTextField, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::strings::ns;

const WIDTH: f64 = 260.0;
const FIELD_HEIGHT: f64 = 24.0;
const GAP: f64 = 8.0;

fn field_frame(row: f64) -> NSRect {
    NSRect::new(NSPoint::new(0.0, row * (FIELD_HEIGHT + GAP)), NSSize::new(WIDTH, FIELD_HEIGHT))
}

fn label(field: &NSTextField, text: &str) {
    field.setPlaceholderString(Some(&ns(text)));
    if field.respondsToSelector(objc2::sel!(setAccessibilityLabel:)) {
        let _: () = unsafe { objc2::msg_send![field, setAccessibilityLabel: &*ns(text)] };
    }
}

pub(crate) fn ask(
    mtm: MainThreadMarker,
    window: &NSWindow,
    message: &str,
    detail: &str,
    done: impl FnOnce(Option<(String, String)>) + 'static,
) {
    let user = NSTextField::initWithFrame(NSTextField::alloc(mtm), field_frame(1.0));
    let password = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), field_frame(0.0));
    label(&user, "User name");
    label(&password, "Password");
    unsafe { user.setNextKeyView(Some(&password)) };
    let fields =
        NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, 2.0 * FIELD_HEIGHT + GAP)));
    fields.addSubview(&user);
    fields.addSubview(&password);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(message));
    alert.setInformativeText(&ns(detail));
    alert.addButtonWithTitle(&ns("Sign in"));
    alert.addButtonWithTitle(&ns("Cancel"));
    alert.setAccessoryView(Some(&fields));
    alert.layout();
    alert.window().setInitialFirstResponder(Some(&user));
    let done = RefCell::new(Some(done));
    let held: Retained<NSAlert> = alert.clone();
    let block = RcBlock::new(move |response: NSModalResponse| {
        let _alert = &held;
        let typed = (response == NSAlertFirstButtonReturn).then(|| (user.stringValue().to_string(), password.stringValue().to_string()));
        password.setStringValue(&ns(""));
        if let Some(done) = done.borrow_mut().take() {
            done(typed);
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&block));
}
