use std::cell::RefCell;
use std::collections::HashMap;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2_2, ICoreWebView2HttpResponseHeaders, ICoreWebView2WebResourceResponseReceivedEventArgs,
};
use webview2_com::WebResourceResponseReceivedEventHandler;
use windows::core::{BOOL, Interface, PWSTR};

use super::runtime;
use super::strings::{read, take};
use crate::slices::env::{DocumentResponse, EnvEvent};
use crate::types::{Event, WebViewId};

thread_local! {
    static EXPECTED: RefCell<HashMap<WebViewId, String>> = RefCell::new(HashMap::new());
}

fn bare(url: &str) -> &str {
    url.split('#').next().unwrap_or_default()
}

pub(crate) fn expect(id: WebViewId, url: &str) {
    EXPECTED.with_borrow_mut(|expected| expected.insert(id, bare(url).to_string()));
}

pub(crate) fn forget(id: WebViewId) {
    EXPECTED.with_borrow_mut(|expected| expected.remove(&id));
}

fn is_document(id: WebViewId, url: &str) -> bool {
    EXPECTED.with_borrow_mut(|expected| {
        let found = expected.get(&id).is_some_and(|wanted| wanted == bare(url));
        if found {
            expected.remove(&id);
        }
        found
    })
}

fn pairs(headers: &ICoreWebView2HttpResponseHeaders) -> windows::core::Result<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    let mut more = BOOL::default();
    unsafe {
        let iterator = headers.GetIterator()?;
        iterator.HasCurrentHeader(&mut more)?;
        while more.as_bool() {
            let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
            iterator.GetCurrentHeader(&mut name, &mut value)?;
            pairs.push((take(name), take(value)));
            iterator.MoveNext(&mut more)?;
        }
    }
    Ok(pairs)
}

fn received(id: WebViewId, args: &ICoreWebView2WebResourceResponseReceivedEventArgs) -> windows::core::Result<()> {
    if !EXPECTED.with_borrow(|expected| expected.contains_key(&id)) {
        return Ok(());
    }
    let request = unsafe { args.Request()? };
    let url = read(|value| unsafe { request.Uri(value) }).unwrap_or_default();
    if !is_document(id, &url) {
        return Ok(());
    }
    let response = unsafe { args.Response()? };
    let mut status = 0;
    unsafe { response.StatusCode(&mut status)? };
    let headers = pairs(&unsafe { response.Headers()? })?;
    let header = |wanted: &str| headers.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.trim());
    let mime = header("content-type").and_then(|value| value.split(';').next()).unwrap_or_default().trim().to_string();
    let length = header("content-length").and_then(|value| value.parse().ok());
    let response = DocumentResponse { url, status: u16::try_from(status).unwrap_or(0), mime, headers, length };
    runtime::emit(Event::Env(EnvEvent::DocumentResponse { webview: id, response }));
    Ok(())
}

pub(crate) fn attach(id: WebViewId, webview: &ICoreWebView2, token: &mut i64) -> windows::core::Result<()> {
    let handler = WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| args.map_or(Ok(()), |args| received(id, &args))));
    unsafe { webview.cast::<ICoreWebView2_2>()?.add_WebResourceResponseReceived(&handler, token) }
}
