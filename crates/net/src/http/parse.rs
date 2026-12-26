use std::fmt;
use std::io::{self, BufRead, Read};

use super::request::{Headers, Request};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_head_bytes: usize,
    pub max_headers: usize,
    pub max_body_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_head_bytes: 16 * 1024, max_headers: 100, max_body_bytes: 32 * 1024 * 1024 }
    }
}

#[derive(Debug)]
pub enum HttpError {
    Io(io::Error),
    Status(u16, &'static str),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Io(e) => write!(f, "io error: {e}"),
            HttpError::Status(code, message) => write!(f, "{code} {message}"),
        }
    }
}

impl std::error::Error for HttpError {}

impl From<io::Error> for HttpError {
    fn from(e: io::Error) -> Self {
        HttpError::Io(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyFraming {
    Empty,
    Length(usize),
    Chunked,
    UntilClose,
}

pub(crate) fn read_line_limited(r: &mut impl BufRead, budget: &mut usize) -> Result<Option<String>, HttpError> {
    Ok(read_line(r, budget)?.map(|(line, _)| line))
}

fn read_line(r: &mut impl BufRead, budget: &mut usize) -> Result<Option<(String, bool)>, HttpError> {
    let mut line = Vec::new();
    let n = r.by_ref().take(*budget as u64 + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if n > *budget {
        return Err(HttpError::Status(431, "request head too large"));
    }
    *budget -= n;
    if line.last() != Some(&b'\n') {
        return Err(HttpError::Status(400, "truncated line"));
    }
    line.pop();
    let has_cr = line.last() == Some(&b'\r');
    if has_cr {
        line.pop();
    }
    if line.iter().any(|&b| b == b'\r' || b == 0) {
        return Err(HttpError::Status(400, "stray control character"));
    }
    String::from_utf8(line).map(|line| Some((line, has_cr))).map_err(|_| HttpError::Status(400, "header is not UTF-8"))
}

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

pub fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(is_tchar)
}

pub(crate) fn valid_header_value(v: &str) -> bool {
    v.bytes().all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f))
}

pub(crate) fn read_headers(r: &mut impl BufRead, budget: &mut usize, max_headers: usize) -> Result<Headers, HttpError> {
    let mut headers = Headers::new();
    loop {
        let line = read_line_limited(r, budget)?.ok_or(HttpError::Status(400, "connection closed inside headers"))?;
        if line.is_empty() {
            return Ok(headers);
        }
        if line.starts_with([' ', '\t']) {
            return Err(HttpError::Status(400, "obsolete line folding"));
        }
        let (name, value) = line.split_once(':').ok_or(HttpError::Status(400, "malformed header"))?;
        if !is_token(name) {
            return Err(HttpError::Status(400, "invalid header name"));
        }
        let value = value.trim_matches([' ', '\t']);
        if !valid_header_value(value) {
            return Err(HttpError::Status(400, "invalid header value"));
        }
        if headers.len() >= max_headers {
            return Err(HttpError::Status(431, "too many headers"));
        }
        headers.push(name, value);
    }
}

pub fn read_head(r: &mut impl BufRead, limits: &Limits) -> Result<Option<Request>, HttpError> {
    let mut budget = limits.max_head_bytes;
    let mut start = None;
    for _ in 0..4 {
        match read_line_limited(r, &mut budget)? {
            None => return Ok(None),
            Some(line) if line.is_empty() => continue,
            Some(line) => {
                start = Some(line);
                break;
            }
        }
    }
    let start = start.ok_or(HttpError::Status(400, "missing request line"))?;
    let mut parts = start.split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(HttpError::Status(400, "malformed request line"));
    };
    if !is_token(method) {
        return Err(HttpError::Status(400, "invalid method"));
    }
    let minor_version = match version {
        "HTTP/1.1" => 1,
        "HTTP/1.0" => 0,
        v if v.starts_with("HTTP/") => return Err(HttpError::Status(505, "HTTP version not supported")),
        _ => return Err(HttpError::Status(400, "malformed request line")),
    };
    if !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(HttpError::Status(400, "request target must be an absolute path"));
    }
    let headers = read_headers(r, &mut budget, limits.max_headers)?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (target.to_owned(), String::new()),
    };
    Ok(Some(Request { method: method.to_owned(), target: target.to_owned(), path, query, minor_version, headers, ..Request::default() }))
}

pub fn request_framing(request: &Request, limits: &Limits) -> Result<BodyFraming, HttpError> {
    let framing = message_framing(&request.headers)?;
    match framing {
        BodyFraming::UntilClose => Ok(BodyFraming::Empty),
        BodyFraming::Length(n) if n > limits.max_body_bytes => Err(HttpError::Status(413, "body too large")),
        other => Ok(other),
    }
}

pub(crate) fn message_framing(headers: &Headers) -> Result<BodyFraming, HttpError> {
    let transfer_encoding = headers.get("transfer-encoding");
    let lengths: Vec<&str> = headers.get_all("content-length").collect();
    if let Some(te) = transfer_encoding {
        if !lengths.is_empty() {
            return Err(HttpError::Status(400, "both content-length and transfer-encoding"));
        }
        if headers.count("transfer-encoding") > 1 || !te.trim().eq_ignore_ascii_case("chunked") {
            return Err(HttpError::Status(501, "unsupported transfer-encoding"));
        }
        return Ok(BodyFraming::Chunked);
    }
    let Some(first) = lengths.first() else { return Ok(BodyFraming::UntilClose) };
    if lengths.iter().any(|l| l != first) {
        return Err(HttpError::Status(400, "conflicting content-length"));
    }
    if first.is_empty() || first.len() > 19 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HttpError::Status(400, "invalid content-length"));
    }
    let n: usize = first.parse().map_err(|_| HttpError::Status(400, "invalid content-length"))?;
    Ok(if n == 0 { BodyFraming::Empty } else { BodyFraming::Length(n) })
}

pub fn read_body(r: &mut impl BufRead, framing: BodyFraming, limits: &Limits) -> Result<Vec<u8>, HttpError> {
    match framing {
        BodyFraming::Empty => Ok(Vec::new()),
        BodyFraming::Length(n) => {
            if n > limits.max_body_bytes {
                return Err(HttpError::Status(413, "body too large"));
            }
            let mut body = vec![0; n];
            r.read_exact(&mut body)?;
            Ok(body)
        }
        BodyFraming::Chunked => {
            let mut reader = ChunkedReader::new(r);
            let mut body = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = reader.read_chunk_data(&mut buf)?;
                if n == 0 {
                    return Ok(body);
                }
                if body.len() + n > limits.max_body_bytes {
                    return Err(HttpError::Status(413, "body too large"));
                }
                body.extend_from_slice(&buf[..n]);
            }
        }
        BodyFraming::UntilClose => {
            let mut body = Vec::new();
            r.take(limits.max_body_bytes as u64 + 1).read_to_end(&mut body)?;
            if body.len() > limits.max_body_bytes {
                return Err(HttpError::Status(413, "body too large"));
            }
            Ok(body)
        }
    }
}

pub struct ChunkedReader<R> {
    inner: R,
    remaining: usize,
    finished: bool,
    extension_budget: usize,
}

const MAX_CHUNK_LINE: usize = 1024;
const MAX_CHUNK_EXTENSIONS: usize = 16 * 1024;

impl<R: BufRead> ChunkedReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, remaining: 0, finished: false, extension_budget: MAX_CHUNK_EXTENSIONS }
    }

    pub fn into_inner(self) -> R {
        self.inner
    }

    fn next_chunk_size(&mut self) -> Result<usize, HttpError> {
        let mut budget = MAX_CHUNK_LINE;
        let (line, has_cr) = read_line(&mut self.inner, &mut budget)?.ok_or(HttpError::Status(400, "connection closed inside chunk"))?;
        if !has_cr {
            return Err(HttpError::Status(400, "chunk size line must end with CRLF"));
        }
        let digits = match line.split_once(';') {
            Some((digits, extensions)) => {
                self.extension_budget =
                    self.extension_budget.checked_sub(extensions.len()).ok_or(HttpError::Status(400, "too many chunk extensions"))?;
                digits.trim_end_matches([' ', '\t'])
            }
            None => line.as_str(),
        };
        if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(HttpError::Status(400, "invalid chunk size"));
        }
        usize::from_str_radix(digits, 16).map_err(|_| HttpError::Status(400, "invalid chunk size"))
    }

    fn skip_trailers(&mut self) -> Result<(), HttpError> {
        let mut budget = 16 * 1024;
        read_headers(&mut self.inner, &mut budget, 100).map(|_| ())
    }

    pub fn read_chunk_data(&mut self, buf: &mut [u8]) -> Result<usize, HttpError> {
        if self.finished || buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let size = self.next_chunk_size()?;
            if size == 0 {
                self.skip_trailers()?;
                self.finished = true;
                return Ok(0);
            }
            self.remaining = size;
        }
        let want = buf.len().min(self.remaining);
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(HttpError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed inside chunk")));
        }
        self.remaining -= n;
        if self.remaining == 0 {
            let mut crlf = [0u8; 2];
            self.inner.read_exact(&mut crlf)?;
            if &crlf != b"\r\n" {
                return Err(HttpError::Status(400, "invalid chunk terminator"));
            }
        }
        Ok(n)
    }
}

impl<R: BufRead> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_chunk_data(buf).map_err(|e| match e {
            HttpError::Io(e) => e,
            HttpError::Status(_, message) => io::Error::new(io::ErrorKind::InvalidData, message),
        })
    }
}

#[derive(Debug, Clone)]
pub struct StatusLine {
    pub minor_version: u8,
    pub status: u16,
    pub reason: String,
}

pub(crate) fn read_status_line(r: &mut impl BufRead, budget: &mut usize) -> Result<StatusLine, HttpError> {
    let line = read_line_limited(r, budget)?
        .ok_or_else(|| HttpError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed before response")))?;
    let mut parts = line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let minor_version = match version {
        "HTTP/1.1" => 1,
        "HTTP/1.0" => 0,
        _ => return Err(HttpError::Status(502, "invalid status line")),
    };
    let code = parts.next().unwrap_or("");
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HttpError::Status(502, "invalid status code"));
    }
    let status = code.parse().map_err(|_| HttpError::Status(502, "invalid status code"))?;
    Ok(StatusLine { minor_version, status, reason: parts.next().unwrap_or("").to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    fn head(raw: &str) -> Result<Option<Request>, HttpError> {
        read_head(&mut Cursor::new(raw.as_bytes().to_vec()), &Limits::default())
    }

    fn status_of(raw: &str) -> u16 {
        match head(raw) {
            Err(HttpError::Status(code, _)) => code,
            other => panic!("expected status error for {raw:?}, got {other:?}"),
        }
    }

    #[test]
    fn parses_request_head() {
        let r = head("GET /mcp?x=1 HTTP/1.1\r\nHost: 127.0.0.1:1\r\nX-Two:  spaced  \r\n\r\n").unwrap().unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/mcp");
        assert_eq!(r.query, "x=1");
        assert_eq!(r.minor_version, 1);
        assert_eq!(r.header("x-two"), Some("spaced"));
    }

    #[test]
    fn accepts_bare_lf_and_leading_blank_lines() {
        let r = head("\r\nPOST / HTTP/1.0\nHost: a\n\n").unwrap().unwrap();
        assert_eq!(r.minor_version, 0);
    }

    #[test]
    fn empty_input_is_clean_eof() {
        assert!(head("").unwrap().is_none());
    }

    #[test]
    fn rejects_malformed_heads() {
        assert_eq!(status_of("GET /\r\n\r\n"), 400);
        assert_eq!(status_of("GET  / HTTP/1.1\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/2.0\r\n\r\n"), 505);
        assert_eq!(status_of("GET / FTP/1.0\r\n\r\n"), 400);
        assert_eq!(status_of("GET http://x/ HTTP/1.1\r\n\r\n"), 400);
        assert_eq!(status_of("G(T / HTTP/1.1\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nBad Name: x\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nName : x\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nA: b\r\n folded\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nNoColon\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nA: b\rc\r\n\r\n"), 400);
        assert_eq!(status_of("GET / HTTP/1.1\r\nHost: a"), 400);
    }

    #[test]
    fn enforces_head_limits() {
        let big = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20 * 1024));
        assert_eq!(status_of(&big), 431);
        let mut many = String::from("GET / HTTP/1.1\r\n");
        for i in 0..101 {
            many.push_str(&format!("H{i}: v\r\n"));
        }
        many.push_str("\r\n");
        assert_eq!(status_of(&many), 431);
    }

    fn framing(headers: &[(&str, &str)]) -> Result<BodyFraming, HttpError> {
        let mut h = Headers::new();
        for (k, v) in headers {
            h.push(*k, *v);
        }
        request_framing(&Request { headers: h, ..Request::default() }, &Limits::default())
    }

    #[test]
    fn framing_rules() {
        assert_eq!(framing(&[]).unwrap(), BodyFraming::Empty);
        assert_eq!(framing(&[("Content-Length", "0")]).unwrap(), BodyFraming::Empty);
        assert_eq!(framing(&[("Content-Length", "5")]).unwrap(), BodyFraming::Length(5));
        assert_eq!(framing(&[("Content-Length", "5"), ("Content-Length", "5")]).unwrap(), BodyFraming::Length(5));
        assert_eq!(framing(&[("Transfer-Encoding", "chunked")]).unwrap(), BodyFraming::Chunked);
        assert!(matches!(framing(&[("Content-Length", "5"), ("Content-Length", "6")]), Err(HttpError::Status(400, _))));
        assert!(matches!(framing(&[("Content-Length", "+5")]), Err(HttpError::Status(400, _))));
        assert!(matches!(framing(&[("Content-Length", "-1")]), Err(HttpError::Status(400, _))));
        assert!(matches!(framing(&[("Content-Length", "5"), ("Transfer-Encoding", "chunked")]), Err(HttpError::Status(400, _))));
        assert!(matches!(framing(&[("Transfer-Encoding", "gzip, chunked")]), Err(HttpError::Status(501, _))));
        assert!(matches!(framing(&[("Content-Length", "99999999999")]), Err(HttpError::Status(413, _))));
    }

    fn chunked(raw: &str, limits: &Limits) -> Result<Vec<u8>, HttpError> {
        read_body(&mut Cursor::new(raw.as_bytes().to_vec()), BodyFraming::Chunked, limits)
    }

    #[test]
    fn reads_chunked_bodies_with_extensions_and_trailers() {
        let body = chunked("5;ext=1\r\nhello\r\n1\r\n \r\n5\r\nworld\r\n0\r\nTrailer: x\r\n\r\n", &Limits::default()).unwrap();
        assert_eq!(body, b"hello world");
    }

    #[test]
    fn rejects_bad_chunks() {
        let limits = Limits::default();
        assert!(matches!(chunked("zz\r\nhello\r\n0\r\n\r\n", &limits), Err(HttpError::Status(400, _))));
        assert!(matches!(chunked("5\r\nhelloXX0\r\n\r\n", &limits), Err(HttpError::Status(400, _))));
        assert!(matches!(chunked("ffffffffffffffffff\r\n", &limits), Err(HttpError::Status(400, _))));
        assert!(matches!(chunked("5\r\nhel", &limits), Err(HttpError::Io(_))));
        let small = Limits { max_body_bytes: 4, ..Limits::default() };
        assert!(matches!(chunked("5\r\nhello\r\n0\r\n\r\n", &small), Err(HttpError::Status(413, _))));
    }

    #[test]
    fn chunked_reader_streams_incrementally() {
        let raw = b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\nNEXT".to_vec();
        let mut reader = ChunkedReader::new(BufReader::new(Cursor::new(raw)));
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "abcde");
        let mut rest = String::new();
        reader.into_inner().read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "NEXT");
    }

    #[test]
    fn parses_status_lines() {
        let mut budget = 1024;
        let line = read_status_line(&mut Cursor::new(b"HTTP/1.1 404 Not Found\r\n".to_vec()), &mut budget).unwrap();
        assert_eq!((line.status, line.reason.as_str()), (404, "Not Found"));
        let mut budget = 1024;
        assert!(read_status_line(&mut Cursor::new(b"HTTP/1.1 4x4 Nope\r\n".to_vec()), &mut budget).is_err());
    }

    #[test]
    fn fuzz_like_heads_never_panic() {
        let pieces = ["GET", " ", "/", "HTTP/1.1", "\r\n", ":", "Host", "a", "\n", "\t", "Content-Length", "5", "%", "?"];
        let mut seed = 0x2545f4914f6cdd1du64;
        for _ in 0..3000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut raw = String::new();
            for i in 0..(seed % 24) {
                raw.push_str(pieces[((seed >> (i * 2)) as usize + i as usize) % pieces.len()]);
            }
            let _ = head(&raw);
        }
    }
}
