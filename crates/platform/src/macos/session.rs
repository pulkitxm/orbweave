use objc2::ClassType;
use objc2_foundation::{NSData, NSKeyedArchiver, NSKeyedUnarchiver};
use objc2_web_kit::WKWebView;

pub(crate) fn save(view: &WKWebView) -> Option<Vec<u8>> {
    let state = unsafe { view.interactionState() }?;
    let archived = unsafe { NSKeyedArchiver::archivedDataWithRootObject_requiringSecureCoding_error(&state, true) };
    archived.ok().map(|data| data.to_vec())
}

pub(crate) fn restore(view: &WKWebView, bytes: &[u8]) -> bool {
    let data = NSData::with_bytes(bytes);
    let state = unsafe { NSKeyedUnarchiver::unarchivedObjectOfClass_fromData_error(NSData::class(), &data) };
    match state {
        Ok(state) => {
            unsafe { view.setInteractionState(Some(&state)) };
            true
        }
        Err(_) => false,
    }
}
