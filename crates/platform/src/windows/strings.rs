use windows::core::{HSTRING, PWSTR};

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn hstring(text: &str) -> HSTRING {
    HSTRING::from(text)
}

pub(crate) fn take(value: PWSTR) -> String {
    webview2_com::take_pwstr(value)
}

pub(crate) fn read(getter: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> Option<String> {
    let mut value = PWSTR::null();
    getter(&mut value).ok()?;
    Some(take(value))
}

pub(crate) fn error_text(error: &windows::core::Error) -> String {
    let message = error.message();
    if message.is_empty() { format!("{:?}", error.code()) } else { format!("{message} ({:?})", error.code()) }
}
