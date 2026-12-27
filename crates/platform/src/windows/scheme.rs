use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Environment, ICoreWebView2WebResourceRequestedEventArgs};
use windows::Win32::UI::Shell::SHCreateMemStream;

use super::strings::{hstring, read};
use crate::chrome_url::chrome_request_path;
use crate::types::ChromeResolver;

type Resolver = Rc<dyn Fn(&str) -> Option<(String, Vec<u8>)>>;

thread_local! {
    static RESOLVER: RefCell<Option<Resolver>> = const { RefCell::new(None) };
}

pub fn set_chrome_resolver(resolver: ChromeResolver) {
    RESOLVER.set(Some(Rc::from(resolver)));
}

fn resolve(url: &str) -> Option<(String, Vec<u8>)> {
    let path = chrome_request_path(url)?;
    let resolver = RESOLVER.with_borrow(Clone::clone)?;
    resolver(&path)
}

pub(crate) fn respond(
    environment: &ICoreWebView2Environment,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> windows::core::Result<()> {
    let request = unsafe { args.Request()? };
    let Some(url) = read(|value| unsafe { request.Uri(value) }) else {
        return Ok(());
    };
    if chrome_request_path(&url).is_none() {
        return Ok(());
    }
    let (status, reason, mime, body) = match resolve(&url) {
        Some((mime, body)) => (200, "OK", mime, body),
        None => (404, "Not Found", "text/plain".to_string(), b"not found".to_vec()),
    };
    let headers =
        format!("Content-Type: {mime}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}", body.len());
    let stream = unsafe { SHCreateMemStream(Some(&body)) };
    let response = unsafe { environment.CreateWebResourceResponse(stream.as_ref(), status, &hstring(reason), &hstring(&headers))? };
    unsafe { args.SetResponse(&response) }
}
