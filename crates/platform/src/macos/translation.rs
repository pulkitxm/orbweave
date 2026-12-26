use std::ffi::{CStr, CString, c_char, c_void};

use serde_json::json;

use crate::translation::{Translated, TranslationJob, ending};

type Listener = Box<dyn FnMut(Translated) -> bool + Send>;

const STARTED: i32 = -1;
const ENDED: i32 = -2;

unsafe extern "C" {
    fn orbweave_translate(
        request: *const c_char,
        context: *mut c_void,
        answer: unsafe extern "C" fn(*mut c_void, i32, *const c_char) -> bool,
    );
}

unsafe extern "C" fn answer(context: *mut c_void, index: i32, text: *const c_char) -> bool {
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
    if index == ENDED {
        let mut listener = unsafe { Box::from_raw(context.cast::<Listener>()) };
        return listener(Translated::Ended(ending(&text)));
    }
    let listener = unsafe { &mut *context.cast::<Listener>() };
    if index == STARTED {
        let (from, to) = text.split_once(' ').unwrap_or((&text, ""));
        return listener(Translated::Started { from: from.to_owned(), to: to.to_owned() });
    }
    usize::try_from(index).is_ok_and(|index| listener(Translated::Text { index, text }))
}

pub(crate) fn translate(job: &TranslationJob, listener: Listener) {
    let request = json!({ "from": job.from, "to": job.to, "page": job.page, "sample": job.sample, "texts": job.texts }).to_string();
    let request = CString::new(request).unwrap_or_default();
    unsafe { orbweave_translate(request.as_ptr(), Box::into_raw(Box::new(listener)).cast(), answer) };
}
