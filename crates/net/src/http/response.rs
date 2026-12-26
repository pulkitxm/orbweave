use std::io::{self, Write};

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16) -> Self {
        Self { status, headers: Vec::new(), body: Vec::new() }
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self::new(status).header("Content-Type", "text/plain; charset=utf-8").body(body.into().into_bytes())
    }

    pub fn json(status: u16, value: &Value) -> Self {
        Self::new(status).header("Content-Type", "application/json").body(serde_json::to_vec(value).unwrap_or_default())
    }

    pub fn error(status: u16, kind: &str, message: &str) -> Self {
        Self::json(status, &json!({ "error": { "kind": kind, "message": message } }))
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    pub fn get_header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Unknown",
    }
}

fn sanitize(value: &str) -> String {
    value.chars().map(|c| if c == '\r' || c == '\n' || c == '\0' { ' ' } else { c }).collect()
}

fn push_header(head: &mut String, name: &str, value: &str) {
    if !super::parse::is_token(name) {
        return;
    }
    head.push_str(name);
    head.push_str(": ");
    head.push_str(&sanitize(value));
    head.push_str("\r\n");
}

fn status_line(status: u16) -> String {
    format!("HTTP/1.1 {status} {}\r\n", reason_phrase(status))
}

fn reserved(name: &str) -> bool {
    ["content-length", "transfer-encoding", "connection"].iter().any(|r| name.eq_ignore_ascii_case(r))
}

pub fn write_response(w: &mut impl Write, response: &Response, keep_alive: bool) -> io::Result<()> {
    write_for(w, "GET", response, keep_alive)
}

pub(crate) fn write_for(w: &mut impl Write, method: &str, response: &Response, keep_alive: bool) -> io::Result<()> {
    let mut head = status_line(response.status);
    let bodiless = response.status == 204 || response.status == 304 || response.status < 200;
    if !bodiless {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    for (name, value) in &response.headers {
        if !reserved(name) {
            push_header(&mut head, name, value);
        }
    }
    if !keep_alive {
        head.push_str("Connection: close\r\n");
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes())?;
    if !bodiless && method != "HEAD" {
        w.write_all(&response.body)?;
    }
    w.flush()
}

pub fn write_continue(w: &mut impl Write) -> io::Result<()> {
    w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    w.flush()
}

pub struct ChunkedWriter<W: Write> {
    inner: W,
    finished: bool,
}

impl<W: Write> ChunkedWriter<W> {
    pub fn start(mut inner: W, status: u16, headers: &[(&str, &str)]) -> io::Result<Self> {
        let mut head = status_line(status);
        head.push_str("Transfer-Encoding: chunked\r\n");
        for (name, value) in headers {
            if !reserved(name) {
                push_header(&mut head, name, value);
            }
        }
        head.push_str("Connection: close\r\n\r\n");
        inner.write_all(head.as_bytes())?;
        inner.flush()?;
        Ok(Self { inner, finished: false })
    }

    pub fn chunk(&mut self, data: &[u8]) -> io::Result<()> {
        if self.finished {
            return Err(io::Error::other("chunked body already finished"));
        }
        if data.is_empty() {
            return Ok(());
        }
        let mut frame = Vec::with_capacity(data.len() + 20);
        frame.extend_from_slice(format!("{:x}\r\n", data.len()).as_bytes());
        frame.extend_from_slice(data);
        frame.extend_from_slice(b"\r\n");
        self.inner.write_all(&frame)?;
        self.inner.flush()
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.end()?;
        Ok(self.inner)
    }

    fn end(&mut self) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.inner.write_all(b"0\r\n\r\n")?;
        self.inner.flush()
    }
}

impl<W: Write> Write for ChunkedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.chunk(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_content_length_and_headers() {
        let mut out = Vec::new();
        let response = Response::text(200, "hi").header("X-Evil", "a\r\nInjected: 1").header("Content-Length", "999");
        write_response(&mut out, &response, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n"));
        assert!(text.contains("X-Evil: a  Injected: 1\r\n"));
        assert!(!text.contains("999"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.ends_with("\r\n\r\nhi"));
    }

    #[test]
    fn no_content_has_no_length() {
        let mut out = Vec::new();
        write_response(&mut out, &Response::new(204), true).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "HTTP/1.1 204 No Content\r\n\r\n");
    }

    #[test]
    fn chunked_writer_frames_data() {
        let mut out = Vec::new();
        let mut w = ChunkedWriter::start(&mut out, 200, &[("Content-Type", "text/plain")]).unwrap();
        w.chunk(b"hello").unwrap();
        w.chunk(b"").unwrap();
        w.write_all(&[b'x'; 17]).unwrap();
        w.finish().unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Transfer-Encoding: chunked\r\n"));
        assert!(text.ends_with(&format!("\r\n\r\n5\r\nhello\r\n11\r\n{}\r\n0\r\n\r\n", "x".repeat(17))));
    }

    #[test]
    fn json_and_error_bodies() {
        let r = Response::error(404, "not_found", "nope");
        assert_eq!(r.get_header("content-type"), Some("application/json"));
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v["error"]["kind"], "not_found");
    }
}
