use std::cell::Cell;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::parse::{
    BodyFraming, ChunkedReader, HttpError, Limits, is_token, message_framing, read_body, read_headers, read_status_line, valid_header_value,
};
use crate::http::request::loggable;
use crate::http::{Headers, SseReader};
use crate::timed::TimedStream;
use crate::ws::{Role, WebSocket, accept_key};

pub const MAX_RESPONSE_BYTES: usize = 128 * 1024 * 1024;
const MAX_REJECTION_BYTES: usize = 64 * 1024;
const MAX_INTERIM_RESPONSES: usize = 16;

#[derive(Clone, PartialEq, Eq)]
pub struct ClientRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub chunked: bool,
}

impl fmt::Debug for ClientRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self.headers.iter().map(|(name, value)| (name.as_str(), loggable(name, value))).collect();
        f.debug_struct("ClientRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("headers", &headers)
            .field("body_bytes", &self.body.len())
            .field("chunked", &self.chunked)
            .finish()
    }
}

impl ClientRequest {
    pub fn new(method: &str, path: &str) -> Self {
        Self { method: method.to_owned(), path: path.to_owned(), headers: Vec::new(), body: Vec::new(), chunked: false }
    }

    pub fn get(path: &str) -> Self {
        Self::new("GET", path)
    }

    pub fn post(path: &str) -> Self {
        Self::new("POST", path)
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn bearer(self, token: &str) -> Self {
        self.header("Authorization", &format!("Bearer {token}"))
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn json(self, value: &Value) -> Self {
        self.header("Content-Type", "application/json").body(serde_json::to_vec(value).unwrap_or_default())
    }

    pub fn chunked(mut self, chunked: bool) -> Self {
        self.chunked = chunked;
        self
    }

    fn has_header(&self, name: &str) -> bool {
        self.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
    }

    fn check(&self) -> io::Result<()> {
        let refuse = |message: &str| Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        if !is_token(&self.method) {
            return refuse("the method is not valid");
        }
        if !self.path.starts_with('/') || !self.path.bytes().all(|b| b.is_ascii_graphic()) {
            return refuse("the path is not valid");
        }
        if !self.headers.iter().all(|(name, value)| is_token(name) && valid_header_value(value)) {
            return refuse("a header is not valid");
        }
        Ok(())
    }

    fn encode(&self, host: &str) -> io::Result<Vec<u8>> {
        self.check()?;
        let mut head = format!("{} {} HTTP/1.1\r\n", self.method, self.path);
        if !self.has_header("host") {
            head.push_str(&format!("Host: {host}\r\n"));
        }
        for (k, v) in &self.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        let sends_body = !self.body.is_empty() || matches!(self.method.as_str(), "POST" | "PUT" | "PATCH");
        if self.chunked {
            head.push_str("Transfer-Encoding: chunked\r\n");
        } else if sends_body && !self.has_header("content-length") {
            head.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        if self.chunked {
            for piece in self.body.chunks(4096) {
                out.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
                out.extend_from_slice(piece);
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(b"0\r\n\r\n");
        } else {
            out.extend_from_slice(&self.body);
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientResponse {
    pub status: u16,
    pub reason: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl ClientResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> serde_json::Result<Value> {
        serde_json::from_slice(&self.body)
    }
}

fn http_to_io(e: HttpError) -> io::Error {
    match e {
        HttpError::Io(e) => e,
        HttpError::Status(_, message) => io::Error::new(io::ErrorKind::InvalidData, message),
    }
}

pub enum BodyReader {
    Empty,
    Length { inner: BufReader<TimedStream>, remaining: usize },
    Chunked(ChunkedReader<BufReader<TimedStream>>),
    UntilClose(BufReader<TimedStream>),
}

impl Read for BodyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            BodyReader::Empty => Ok(0),
            BodyReader::Length { inner, remaining } => {
                if *remaining == 0 {
                    return Ok(0);
                }
                let want = buf.len().min(*remaining);
                let n = inner.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "body ended early"));
                }
                *remaining -= n;
                Ok(n)
            }
            BodyReader::Chunked(reader) => reader.read(buf),
            BodyReader::UntilClose(inner) => inner.read(buf),
        }
    }
}

pub struct StreamingResponse {
    pub status: u16,
    pub reason: String,
    pub headers: Headers,
    pub body: BodyReader,
}

impl StreamingResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    pub fn events(self) -> SseReader<BufReader<BodyReader>> {
        SseReader::new(BufReader::new(self.body))
    }

    pub fn read_all(self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.body.take(MAX_RESPONSE_BYTES as u64 + 1).read_to_end(&mut out)?;
        if out.len() > MAX_RESPONSE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the response is too large"));
        }
        Ok(out)
    }
}

struct Head {
    minor_version: u8,
    status: u16,
    reason: String,
    headers: Headers,
}

fn read_response_head(reader: &mut impl BufRead) -> io::Result<Head> {
    for _ in 0..=MAX_INTERIM_RESPONSES {
        let mut budget = Limits::default().max_head_bytes;
        let line = read_status_line(reader, &mut budget).map_err(http_to_io)?;
        let headers = read_headers(reader, &mut budget, 200).map_err(http_to_io)?;
        if (100..200).contains(&line.status) && line.status != 101 {
            continue;
        }
        return Ok(Head { minor_version: line.minor_version, status: line.status, reason: line.reason, headers });
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "too many interim responses"))
}

fn response_framing(method: &str, head: &Head) -> io::Result<BodyFraming> {
    if method == "HEAD" || head.status == 204 || head.status == 304 || head.status == 101 {
        return Ok(BodyFraming::Empty);
    }
    message_framing(&head.headers).map_err(http_to_io)
}

pub struct HttpClient {
    reader: BufReader<TimedStream>,
    writer: TcpStream,
    host: String,
    default_headers: Vec<(String, String)>,
    reusable: bool,
    timeout: Cell<Option<Duration>>,
    max_response: usize,
}

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

impl HttpClient {
    pub fn connect(addr: SocketAddr) -> io::Result<Self> {
        Self::connect_timeout(addr, Duration::from_secs(10))
    }

    pub fn connect_timeout(addr: SocketAddr, timeout: Duration) -> io::Result<Self> {
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(DEFAULT_TIMEOUT))?;
        stream.set_write_timeout(Some(DEFAULT_TIMEOUT))?;
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(TimedStream::new(stream)),
            writer,
            host: addr.to_string(),
            default_headers: Vec::new(),
            reusable: true,
            timeout: Cell::new(Some(DEFAULT_TIMEOUT)),
            max_response: MAX_RESPONSE_BYTES,
        })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.writer.set_read_timeout(timeout)?;
        self.timeout.set(timeout);
        Ok(())
    }

    pub fn with_max_response(mut self, bytes: usize) -> Self {
        self.max_response = bytes;
        self
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.default_headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn with_bearer(self, token: &str) -> Self {
        self.with_header("Authorization", &format!("Bearer {token}"))
    }

    pub fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()
    }

    pub fn is_reusable(&self) -> bool {
        self.reusable
    }

    fn write_request(&mut self, request: &ClientRequest) -> io::Result<()> {
        let mut full = request.clone();
        for (k, v) in &self.default_headers {
            if !full.has_header(k) {
                full.headers.push((k.clone(), v.clone()));
            }
        }
        let bytes = full.encode(&self.host)?;
        self.write_raw(&bytes)
    }

    pub fn send(&mut self, request: &ClientRequest) -> io::Result<ClientResponse> {
        if !self.reusable {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "connection was closed by the server"));
        }
        self.reusable = false;
        if !self.reader.buffer().is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the server sent data nobody asked for"));
        }
        self.write_request(request)?;
        self.reader.get_mut().set_deadline(self.timeout.get().map(|timeout| Instant::now() + timeout));
        let answer = self.read_answer(&request.method);
        self.reader.get_mut().set_deadline(None);
        self.writer.set_read_timeout(self.timeout.get())?;
        answer
    }

    fn read_answer(&mut self, method: &str) -> io::Result<ClientResponse> {
        let head = read_response_head(&mut self.reader)?;
        let framing = response_framing(method, &head)?;
        let limits = Limits { max_body_bytes: self.max_response, ..Limits::default() };
        let body = read_body(&mut self.reader, framing, &limits).map_err(http_to_io)?;
        self.reusable = framing != BodyFraming::UntilClose && head.minor_version >= 1 && !head.headers.has_token("connection", "close");
        Ok(ClientResponse { status: head.status, reason: head.reason, headers: head.headers, body })
    }

    pub fn stream(mut self, request: &ClientRequest) -> io::Result<StreamingResponse> {
        self.write_request(request)?;
        let head = read_response_head(&mut self.reader)?;
        let body = match response_framing(&request.method, &head)? {
            BodyFraming::Empty => BodyReader::Empty,
            BodyFraming::Length(n) => BodyReader::Length { inner: self.reader, remaining: n },
            BodyFraming::Chunked => BodyReader::Chunked(ChunkedReader::new(self.reader)),
            BodyFraming::UntilClose => BodyReader::UntilClose(self.reader),
        };
        Ok(StreamingResponse { status: head.status, reason: head.reason, headers: head.headers, body })
    }

    pub fn close(self) {
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

pub fn fetch(addr: SocketAddr, request: &ClientRequest) -> io::Result<ClientResponse> {
    let mut client = HttpClient::connect(addr)?;
    let response = client.send(request);
    client.close();
    response
}

#[derive(Debug)]
pub enum WebSocketConnectError {
    Io(io::Error),
    Rejected(ClientResponse),
    BadAccept,
    MissingUpgrade,
}

impl std::fmt::Display for WebSocketConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WebSocketConnectError::Io(e) => write!(f, "websocket connect failed: {e}"),
            WebSocketConnectError::Rejected(r) => write!(f, "websocket upgrade rejected with status {}", r.status),
            WebSocketConnectError::BadAccept => f.write_str("server sent a wrong Sec-WebSocket-Accept"),
            WebSocketConnectError::MissingUpgrade => f.write_str("server answered 101 without Upgrade: websocket and Connection: Upgrade"),
        }
    }
}

impl std::error::Error for WebSocketConnectError {}

impl From<io::Error> for WebSocketConnectError {
    fn from(e: io::Error) -> Self {
        WebSocketConnectError::Io(e)
    }
}

pub fn connect_websocket(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> Result<WebSocket, WebSocketConnectError> {
    let mut nonce = [0u8; 16];
    orbweave_sys::random_bytes(&mut nonce);
    let key = orbweave_sys::base64::encode(&nonce);
    let mut request = ClientRequest::get(path)
        .header("Upgrade", "websocket")
        .header("Connection", "Upgrade")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", &key);
    for (k, v) in headers {
        request = request.header(k, v);
    }
    let mut client = HttpClient::connect(addr)?;
    client.write_request(&request)?;
    client.reader.get_mut().set_deadline(Some(Instant::now() + DEFAULT_TIMEOUT));
    let head = read_response_head(&mut client.reader)?;
    if head.status != 101 {
        let mut body = Vec::new();
        if let Ok(BodyFraming::Length(n)) = message_framing(&head.headers) {
            let _ = (&mut client.reader).take(n.min(MAX_REJECTION_BYTES) as u64).read_to_end(&mut body);
        }
        return Err(WebSocketConnectError::Rejected(ClientResponse {
            status: head.status,
            reason: head.reason,
            headers: head.headers,
            body,
        }));
    }
    if !head.headers.has_token("upgrade", "websocket") || !head.headers.has_token("connection", "upgrade") {
        return Err(WebSocketConnectError::MissingUpgrade);
    }
    if head.headers.get("sec-websocket-accept") != Some(accept_key(&key).as_str()) {
        return Err(WebSocketConnectError::BadAccept);
    }
    client.reader.get_mut().set_deadline(None);
    client.writer.set_read_timeout(None)?;
    Ok(WebSocket::from_parts(client.reader, Role::Client)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_requests_with_host_and_length() {
        let bytes = ClientRequest::post("/mcp").header("X-A", "1").body("hello").encode("127.0.0.1:9").unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:9\r\nX-A: 1\r\nContent-Length: 5\r\n\r\nhello");
    }

    #[test]
    fn encodes_chunked_requests() {
        let bytes = ClientRequest::post("/x").body("abc").chunked(true).encode("h").unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("Transfer-Encoding: chunked\r\n"));
        assert!(text.ends_with("\r\n\r\n3\r\nabc\r\n0\r\n\r\n"));
        assert!(!text.contains("Content-Length"));
    }

    fn one_shot_server(reply: impl FnOnce(&str) -> Vec<u8> + Send + 'static) -> SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let _ = stream.write_all(&reply(&head));
        });
        addr
    }

    #[test]
    fn absurd_content_length_is_an_error_not_an_abort() {
        let addr = one_shot_server(|_| b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999\r\n\r\nabc".to_vec());
        let error = fetch(addr, &ClientRequest::get("/")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let addr = one_shot_server(|_| b"HTTP/1.1 400 Bad Request\r\nContent-Length: 99999999999999\r\n\r\nno".to_vec());
        match connect_websocket(addr, "/ws", &[]) {
            Err(WebSocketConnectError::Rejected(response)) => assert_eq!((response.status, response.body.as_slice()), (400, &b"no"[..])),
            other => panic!("expected a rejection, got {:?}", other.err()),
        }
    }

    #[test]
    fn websocket_client_requires_upgrade_headers_in_the_answer() {
        let addr = one_shot_server(|head| {
            let key = head.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap_or("").trim().to_owned();
            format!("HTTP/1.1 101 Switching Protocols\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_key(&key)).into_bytes()
        });
        assert!(matches!(connect_websocket(addr, "/ws", &[]), Err(WebSocketConnectError::MissingUpgrade)));
    }

    #[test]
    fn get_requests_have_no_body_headers() {
        let text = String::from_utf8(ClientRequest::get("/").encode("h").unwrap()).unwrap();
        assert_eq!(text, "GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    }
}
