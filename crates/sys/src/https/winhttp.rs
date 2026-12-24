use std::ffi::c_void;
use std::time::Duration;

use super::{Exchange, Head, HttpsError, Sink};

type Handle = *mut c_void;

const ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const FLAG_SECURE: u32 = 0x0080_0000;
const OPTION_REDIRECT_POLICY: u32 = 88;
const REDIRECT_POLICY_NEVER: u32 = 0;
const OPTION_SECURE_PROTOCOLS: u32 = 84;
const PROTOCOL_TLS1_2: u32 = 0x0000_0800;
const PROTOCOL_TLS1_3: u32 = 0x0000_2000;
const OPTION_ENABLE_HTTP_PROTOCOL: u32 = 133;
const PROTOCOL_FLAG_HTTP2: u32 = 0x1;
const OPTION_DISABLE_FEATURE: u32 = 63;
const DISABLE_COOKIES: u32 = 0x1;
const DISABLE_REDIRECTS: u32 = 0x2;
const DISABLE_AUTHENTICATION: u32 = 0x4;
const ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
const ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
const QUERY_STATUS_CODE: u32 = 19;
const QUERY_RAW_HEADERS_CRLF: u32 = 22;
const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const ERROR_TIMEOUT: u32 = 12002;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access_type: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetOption(handle: Handle, option: u32, buffer: *const c_void, len: u32) -> i32;
    fn WinHttpSetTimeouts(handle: Handle, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpAddRequestHeaders(request: Handle, headers: *const u16, len: u32, modifiers: u32) -> i32;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(request: Handle, level: u32, name: *const u16, buffer: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpQueryDataAvailable(request: Handle, available: *mut u32) -> i32;
    fn WinHttpReadData(request: Handle, buffer: *mut c_void, len: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

struct Owned(Handle);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn failure(what: &str) -> HttpsError {
    let code = unsafe { GetLastError() };
    if code == ERROR_TIMEOUT { HttpsError::Timeout } else { HttpsError::Network(format!("{what} failed with error {code}")) }
}

fn opened(handle: Handle, what: &str) -> Result<Owned, HttpsError> {
    if handle.is_null() { Err(failure(what)) } else { Ok(Owned(handle)) }
}

fn set_u32(handle: Handle, option: u32, value: u32) -> bool {
    unsafe { WinHttpSetOption(handle, option, (&value as *const u32).cast(), 4) != 0 }
}

fn millis(timeout: Duration) -> i32 {
    i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX).max(1)
}

fn status(request: Handle) -> Result<u16, HttpsError> {
    let mut value = 0u32;
    let mut len = 4u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            QUERY_STATUS_CODE | QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut value as *mut u32).cast(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(failure("WinHttpQueryHeaders(status)"));
    }
    u16::try_from(value).map_err(|_| HttpsError::Network(format!("status {value} is out of range")))
}

fn raw_headers(request: Handle) -> Result<String, HttpsError> {
    let mut len = 0u32;
    unsafe { WinHttpQueryHeaders(request, QUERY_RAW_HEADERS_CRLF, std::ptr::null(), std::ptr::null_mut(), &mut len, std::ptr::null_mut()) };
    if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || len == 0 {
        return Ok(String::new());
    }
    let mut buffer = vec![0u16; (len as usize).div_ceil(2) + 1];
    let ok = unsafe {
        WinHttpQueryHeaders(request, QUERY_RAW_HEADERS_CRLF, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut len, std::ptr::null_mut())
    };
    if ok == 0 {
        return Err(failure("WinHttpQueryHeaders(headers)"));
    }
    buffer.truncate(len as usize / 2);
    Ok(String::from_utf16_lossy(&buffer))
}

pub(crate) fn parse_raw_headers(raw: &str) -> Vec<(String, String)> {
    raw.split("\r\n")
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

pub(crate) fn exchange(exchange: &Exchange<'_>, sink: &mut dyn Sink) -> Result<(), HttpsError> {
    let agent = exchange.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.as_str()).unwrap_or("orbweave");
    let agent = wide(agent);
    let session =
        opened(unsafe { WinHttpOpen(agent.as_ptr(), ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0) }, "WinHttpOpen")?;
    set_u32(session.0, OPTION_SECURE_PROTOCOLS, PROTOCOL_TLS1_2 | PROTOCOL_TLS1_3);
    set_u32(session.0, OPTION_ENABLE_HTTP_PROTOCOL, PROTOCOL_FLAG_HTTP2);
    set_u32(session.0, OPTION_REDIRECT_POLICY, REDIRECT_POLICY_NEVER);
    let wait = millis(exchange.timeout);
    unsafe { WinHttpSetTimeouts(session.0, wait, wait, wait, wait) };
    let host = exchange.url.host.trim_start_matches('[').trim_end_matches(']');
    let host = wide(host);
    let connect = opened(unsafe { WinHttpConnect(session.0, host.as_ptr(), exchange.url.port_or_default(), 0) }, "WinHttpConnect")?;
    let verb = wide("GET");
    let object = wide(&exchange.url.path);
    let request = opened(
        unsafe {
            WinHttpOpenRequest(connect.0, verb.as_ptr(), object.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), FLAG_SECURE)
        },
        "WinHttpOpenRequest",
    )?;
    set_u32(request.0, OPTION_DISABLE_FEATURE, DISABLE_COOKIES | DISABLE_REDIRECTS | DISABLE_AUTHENTICATION);
    set_u32(request.0, OPTION_REDIRECT_POLICY, REDIRECT_POLICY_NEVER);
    for (name, value) in exchange.headers {
        if name.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        let line = wide(&format!("{name}: {value}"));
        let ok = unsafe { WinHttpAddRequestHeaders(request.0, line.as_ptr(), u32::MAX, ADDREQ_FLAG_ADD | ADDREQ_FLAG_REPLACE) };
        if ok == 0 {
            return Err(failure("WinHttpAddRequestHeaders"));
        }
    }
    if exchange.cancelled() {
        return Err(HttpsError::Cancelled);
    }
    if unsafe { WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) } == 0 {
        return Err(failure("WinHttpSendRequest"));
    }
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(failure("WinHttpReceiveResponse"));
    }
    let head = Head { status: status(request.0)?, headers: parse_raw_headers(&raw_headers(request.0)?), final_url: String::new() };
    if !sink.head(&head)? {
        return Ok(());
    }
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if exchange.cancelled() {
            return Err(HttpsError::Cancelled);
        }
        let mut available = 0u32;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            return Err(failure("WinHttpQueryDataAvailable"));
        }
        if available == 0 {
            return Ok(());
        }
        let want = (available as usize).min(buffer.len()) as u32;
        let mut read = 0u32;
        if unsafe { WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), want, &mut read) } == 0 {
            return Err(failure("WinHttpReadData"));
        }
        if read == 0 {
            return Ok(());
        }
        sink.data(&buffer[..read as usize])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_headers_parse_into_lowercase_pairs() {
        let raw = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nETag: \"x\"\r\n\r\n";
        assert_eq!(
            parse_raw_headers(raw),
            vec![("content-type".to_string(), "text/html".to_string()), ("etag".to_string(), "\"x\"".to_string())]
        );
    }
}
