use std::cell::RefCell;
use std::rc::Rc;

use super::ffi::{
    Ptr, borrowed, cstring, g_bytes_new, g_bytes_unref, g_error_new_literal, g_memory_input_stream_new_from_bytes, g_object_unref,
    soup_message_headers_append, soup_message_headers_new, webkit_network_error_quark,
    webkit_security_manager_register_uri_scheme_as_secure, webkit_uri_scheme_request_finish_error,
    webkit_uri_scheme_request_finish_with_response, webkit_uri_scheme_request_get_uri, webkit_uri_scheme_request_get_web_view,
    webkit_uri_scheme_response_new, webkit_uri_scheme_response_set_content_type, webkit_uri_scheme_response_set_http_headers,
    webkit_uri_scheme_response_set_status, webkit_web_context_get_security_manager, webkit_web_context_register_uri_scheme,
};
use super::registry;
use crate::chrome_url::{CHROME_SCHEME, chrome_request_path};
use crate::types::ChromeResolver;

type Resolver = Rc<dyn Fn(&str) -> Option<(String, Vec<u8>)>>;

const RESPONSE_HEADERS: i32 = 1;
const NETWORK_ERROR_FAILED: i32 = 399;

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

pub(crate) fn register(context: Ptr) {
    let scheme = cstring(CHROME_SCHEME);
    unsafe {
        webkit_web_context_register_uri_scheme(context, scheme.as_ptr(), on_request, std::ptr::null_mut(), std::ptr::null_mut());
        webkit_security_manager_register_uri_scheme_as_secure(webkit_web_context_get_security_manager(context), scheme.as_ptr());
    }
}

fn from_chrome(request: Ptr) -> bool {
    let view = unsafe { webkit_uri_scheme_request_get_web_view(request) };
    registry::id_for(view).is_some_and(registry::is_chrome)
}

unsafe extern "C" fn on_request(request: Ptr, _data: Ptr) {
    if !from_chrome(request) {
        let message = cstring("orbweave:// is only served to the browser chrome");
        let error = unsafe { g_error_new_literal(webkit_network_error_quark(), NETWORK_ERROR_FAILED, message.as_ptr()) };
        unsafe { webkit_uri_scheme_request_finish_error(request, error) };
        return;
    }
    let url = borrowed(unsafe { webkit_uri_scheme_request_get_uri(request) });
    let (status, reason, mime, body) = match resolve(&url) {
        Some((mime, body)) => (200, "OK", mime, body),
        None => (404, "Not Found", "text/plain".to_string(), b"not found".to_vec()),
    };
    let reason = cstring(reason);
    let mime = cstring(&mime);
    let (cache_name, cache_value) = (cstring("Cache-Control"), cstring("no-store"));
    unsafe {
        let bytes = g_bytes_new(body.as_ptr().cast(), body.len());
        let stream = g_memory_input_stream_new_from_bytes(bytes);
        let response = webkit_uri_scheme_response_new(stream, i64::try_from(body.len()).unwrap_or(-1));
        webkit_uri_scheme_response_set_status(response, status, reason.as_ptr());
        webkit_uri_scheme_response_set_content_type(response, mime.as_ptr());
        let headers = soup_message_headers_new(RESPONSE_HEADERS);
        soup_message_headers_append(headers, cache_name.as_ptr(), cache_value.as_ptr());
        webkit_uri_scheme_response_set_http_headers(response, headers);
        webkit_uri_scheme_request_finish_with_response(request, response);
        g_object_unref(response);
        g_object_unref(stream);
        g_bytes_unref(bytes);
    }
}
