use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSModalResponse, NSTextField, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::strings::ns;
use crate::page_question::{self, Question};
use crate::types::{DialogKind, WebViewId};

const FIELD: NSRect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(260.0, 24.0));

fn show(mtm: MainThreadMarker, window: &NSWindow, title: &str, question: Question) {
    let Question { kind, message, default, answer } = question;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(&message));
    let (accept, refuse) = match kind {
        DialogKind::Alert => ("OK", None),
        DialogKind::BeforeUnload => ("Leave", Some("Stay")),
        DialogKind::Confirm | DialogKind::Prompt => ("OK", Some("Cancel")),
    };
    alert.addButtonWithTitle(&ns(accept));
    if let Some(refuse) = refuse {
        alert.addButtonWithTitle(&ns(refuse));
    }
    let field = (kind == DialogKind::Prompt).then(|| NSTextField::initWithFrame(NSTextField::alloc(mtm), FIELD));
    if let Some(field) = &field {
        field.setStringValue(&ns(&default));
        alert.setAccessoryView(Some(field));
        alert.layout();
        alert.window().setInitialFirstResponder(Some(field));
    }
    let answer = RefCell::new(Some(answer));
    let held: Retained<NSAlert> = alert.clone();
    let block = RcBlock::new(move |response: NSModalResponse| {
        let _alert = &held;
        let typed = field.as_ref().map(|field| field.stringValue().to_string()).unwrap_or_default();
        let answer = answer.borrow_mut().take();
        if let Some(answer) = answer {
            answer((response == NSAlertFirstButtonReturn).then_some(typed));
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&block));
}

impl super::App {
    pub fn show_dialog_in_page(&mut self, page: WebViewId) -> bool {
        let Some(window) = self.window_showing(page).filter(|_| !crate::hidden::is_hidden()) else {
            return false;
        };
        let Some(question) = page_question::take(page) else {
            return false;
        };
        let title = page_question::title(question.kind, &self.url(page).unwrap_or_default());
        show(self.main_thread(), &window, &title, question);
        true
    }
}
