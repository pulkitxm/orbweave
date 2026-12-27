#![no_std]

use core::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::panic::PanicInfo;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering};

type Ptr = *mut c_void;

const IDENTIFY: &CStr = c"orbweave.identify";
const PRIVACY: &CStr = c"orbweave.privacy";
const SEND_PRIVACY_SIGNAL: u32 = 1;
const SEPARATE_CACHES: u32 = 2;
const TRIM_REFERRER: u32 = 4;
const REFUSE_PLANTED_SIGN_INS: u32 = 8;
const LONG_AGO: &CStr = c"Thu, 01 Jan 1970 00:00:00 GMT";
const PIDFD_OPEN: c_long = 434;
const TRUE: c_int = 1;
const FALSE: c_int = 0;

static PROTECTIONS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" {
    fn abort() -> !;
    fn getpid() -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn strcspn(text: *const c_char, stops: *const c_char) -> usize;
    fn strstr(text: *const c_char, part: *const c_char) -> *const c_char;
    fn strcmp(left: *const c_char, right: *const c_char) -> c_int;
    fn g_ascii_strncasecmp(left: *const c_char, right: *const c_char, count: usize) -> c_int;
    fn g_free(memory: Ptr);
    fn g_object_unref(object: Ptr);
    fn g_signal_connect_data(instance: Ptr, signal: *const c_char, handler: Ptr, data: Ptr, destroy: Ptr, flags: c_int) -> c_ulong;
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
    fn g_str_has_prefix(text: *const c_char, prefix: *const c_char) -> c_int;
    fn g_unix_fd_list_new_from_array(fds: *const c_int, count: c_int) -> Ptr;
    fn g_uri_split_network(
        uri: *const c_char,
        flags: c_uint,
        scheme: *mut *mut c_char,
        host: *mut *mut c_char,
        port: *mut c_int,
        error: Ptr,
    ) -> c_int;
    fn g_variant_get_uint32(value: Ptr) -> u32;
    fn soup_message_headers_get_one(headers: Ptr, name: *const c_char) -> *const c_char;
    fn soup_message_headers_remove(headers: Ptr, name: *const c_char);
    fn soup_message_headers_replace(headers: Ptr, name: *const c_char, value: *const c_char);
    fn soup_tld_get_base_domain(host: *const c_char, error: Ptr) -> *const c_char;
    fn webkit_uri_request_get_http_headers(request: Ptr) -> Ptr;
    fn webkit_uri_request_get_http_method(request: Ptr) -> *const c_char;
    fn webkit_uri_request_get_uri(request: Ptr) -> *const c_char;
    fn webkit_user_message_get_name(message: Ptr) -> *const c_char;
    fn webkit_user_message_get_parameters(message: Ptr) -> Ptr;
    fn webkit_user_message_new_with_fd_list(name: *const c_char, parameters: Ptr, fds: Ptr) -> Ptr;
    fn webkit_user_message_send_reply(message: Ptr, reply: Ptr);
    fn webkit_web_page_get_uri(page: Ptr) -> *const c_char;
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { abort() }
}

struct Host(*mut c_char);

impl Host {
    unsafe fn of(uri: *const c_char) -> Self {
        let mut host = null_mut();
        if !uri.is_null() {
            unsafe { g_uri_split_network(uri, 0, null_mut(), &mut host, null_mut(), null_mut()) };
        }
        Self(host)
    }

    unsafe fn site(&self) -> *const c_char {
        let domain = unsafe { soup_tld_get_base_domain(self.0, null_mut()) };
        if domain.is_null() { self.0 } else { domain }
    }

    unsafe fn shares_site(&self, other: &Self) -> bool {
        !self.0.is_null() && !other.0.is_null() && unsafe { strcmp(self.site(), other.site()) } == 0
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe { g_free(self.0.cast()) };
    }
}

unsafe fn is(value: *const c_char, expected: &CStr) -> bool {
    !value.is_null() && unsafe { strcmp(value, expected.as_ptr()) } == 0
}

unsafe fn keep_out_of_shared_cache(page: Ptr, request: Ptr, headers: Ptr) {
    unsafe {
        let top = webkit_web_page_get_uri(page);
        if !is(webkit_uri_request_get_http_method(request), c"GET") || is(soup_message_headers_get_one(headers, c"Sec-Fetch-Dest".as_ptr()), c"document") {
            return;
        }
        let own_interface = !top.is_null() && g_str_has_prefix(top, c"http".as_ptr()) == FALSE;
        if !own_interface && Host::of(top).shares_site(&Host::of(webkit_uri_request_get_uri(request))) {
            return;
        }
        if own_interface {
            soup_message_headers_remove(headers, c"If-None-Match".as_ptr());
        }
        soup_message_headers_replace(headers, c"Cache-Control".as_ptr(), c"no-store".as_ptr());
        if own_interface || soup_message_headers_get_one(headers, c"If-Modified-Since".as_ptr()).is_null() {
            soup_message_headers_replace(headers, c"If-Modified-Since".as_ptr(), LONG_AGO.as_ptr());
        }
    }
}

unsafe fn origin_length(address: *const c_char) -> usize {
    unsafe {
        let start = strstr(address, c"://".as_ptr());
        if start.is_null() {
            return 0;
        }
        let start = start.offset_from(address) as usize + 3;
        start + strcspn(address.add(start), c"/?#".as_ptr())
    }
}

unsafe fn trim_referrer(request: Ptr, headers: Ptr) {
    unsafe {
        let referrer = soup_message_headers_get_one(headers, c"Referer".as_ptr());
        let destination = webkit_uri_request_get_uri(request);
        if referrer.is_null() || destination.is_null() {
            return;
        }
        let length = origin_length(referrer);
        let same = length == origin_length(destination) && g_ascii_strncasecmp(referrer, destination, length) == 0;
        if length == 0 || same || strcmp(referrer.add(length), c"/".as_ptr()) == 0 {
            return;
        }
        let trimmed = g_strdup_printf(c"%.*s/".as_ptr(), length as c_int, referrer);
        soup_message_headers_replace(headers, c"Referer".as_ptr(), trimmed);
        g_free(trimmed.cast());
    }
}

unsafe fn names_a_person(address: *const c_char) -> bool {
    !address.is_null() && unsafe { (0..origin_length(address)).any(|at| *address.add(at) == b'@' as c_char) }
}

unsafe fn plants_a_sign_in(page: Ptr, request: Ptr, headers: Ptr) -> bool {
    unsafe {
        let address = webkit_uri_request_get_uri(request);
        names_a_person(address)
            && !is(soup_message_headers_get_one(headers, c"Sec-Fetch-Dest".as_ptr()), c"document")
            && !Host::of(webkit_web_page_get_uri(page)).shares_site(&Host::of(address))
    }
}

unsafe extern "C" fn on_request(page: Ptr, request: Ptr, _redirected: Ptr, _data: Ptr) -> c_int {
    let protections = PROTECTIONS.load(Ordering::Relaxed);
    unsafe {
        let headers = webkit_uri_request_get_http_headers(request);
        if headers.is_null() {
            return FALSE;
        }
        if !soup_message_headers_get_one(headers, c"Ping-To".as_ptr()).is_null() {
            return TRUE;
        }
        if protections & REFUSE_PLANTED_SIGN_INS != 0 && plants_a_sign_in(page, request, headers) {
            return TRUE;
        }
        if protections & SEND_PRIVACY_SIGNAL != 0 {
            soup_message_headers_replace(headers, c"Sec-GPC".as_ptr(), c"1".as_ptr());
        }
        if protections & TRIM_REFERRER != 0 {
            trim_referrer(request, headers);
        }
        if protections & SEPARATE_CACHES != 0 {
            keep_out_of_shared_cache(page, request, headers);
        }
    }
    FALSE
}

unsafe extern "C" fn on_message(_page: Ptr, message: Ptr, _data: Ptr) -> c_int {
    if unsafe { !is(webkit_user_message_get_name(message), IDENTIFY) } {
        return FALSE;
    }
    let process = unsafe { syscall(PIDFD_OPEN, getpid(), 0) } as c_int;
    if process < 0 {
        return FALSE;
    }
    unsafe {
        let fds = g_unix_fd_list_new_from_array(&process, 1);
        webkit_user_message_send_reply(message, webkit_user_message_new_with_fd_list(IDENTIFY.as_ptr(), null_mut(), fds));
        g_object_unref(fds);
    }
    TRUE
}

unsafe fn protect(value: Ptr) {
    if !value.is_null() {
        PROTECTIONS.store(unsafe { g_variant_get_uint32(value) }, Ordering::Relaxed);
    }
}

unsafe extern "C" fn on_privacy(_extension: Ptr, message: Ptr, _data: Ptr) {
    unsafe {
        if is(webkit_user_message_get_name(message), PRIVACY) {
            protect(webkit_user_message_get_parameters(message));
        }
    }
}

unsafe fn connect(instance: Ptr, signal: &CStr, handler: Ptr) {
    unsafe { g_signal_connect_data(instance, signal.as_ptr(), handler, null_mut(), null_mut(), 0) };
}

unsafe extern "C" fn on_page(_extension: Ptr, page: Ptr, _data: Ptr) {
    unsafe {
        connect(page, c"user-message-received", on_message as Ptr);
        connect(page, c"send-request", on_request as Ptr);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn webkit_web_process_extension_initialize_with_user_data(extension: Ptr, protections: Ptr) {
    unsafe {
        protect(protections);
        connect(extension, c"page-created", on_page as Ptr);
        connect(extension, c"user-message-received", on_privacy as Ptr);
    }
}

#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}
