use std::fmt;
use std::io::{self, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http::{Exchange, Request, Response};
use crate::sync::lock;
use crate::timed::TimedStream;

pub const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub const DEFAULT_MAX_MESSAGE: usize = 16 * 1024 * 1024;

pub fn accept_key(client_key: &str) -> String {
    let mut input = String::with_capacity(client_key.len() + GUID.len());
    input.push_str(client_key.trim());
    input.push_str(GUID);
    orbweave_sys::base64::encode(&orbweave_sys::sha1(input.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeError {
    NotGet,
    MissingUpgrade,
    MissingConnectionUpgrade,
    UnsupportedVersion,
    BadKey,
}

impl HandshakeError {
    pub fn message(self) -> &'static str {
        match self {
            HandshakeError::NotGet => "websocket requires GET",
            HandshakeError::MissingUpgrade => "missing Upgrade: websocket",
            HandshakeError::MissingConnectionUpgrade => "missing Connection: Upgrade",
            HandshakeError::UnsupportedVersion => "unsupported Sec-WebSocket-Version",
            HandshakeError::BadKey => "invalid Sec-WebSocket-Key",
        }
    }

    pub fn response(self) -> Response {
        match self {
            HandshakeError::UnsupportedVersion => {
                Response::error(426, "upgrade_required", self.message()).header("Sec-WebSocket-Version", "13")
            }
            _ => Response::error(400, "bad_request", self.message()),
        }
    }
}

impl fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for HandshakeError {}

pub fn validate_handshake(request: &Request) -> Result<String, HandshakeError> {
    if request.method != "GET" || request.minor_version < 1 {
        return Err(HandshakeError::NotGet);
    }
    if !request.has_token("upgrade", "websocket") {
        return Err(HandshakeError::MissingUpgrade);
    }
    if !request.has_token("connection", "upgrade") {
        return Err(HandshakeError::MissingConnectionUpgrade);
    }
    if single_header(request, "sec-websocket-version") != Some("13") {
        return Err(HandshakeError::UnsupportedVersion);
    }
    let key = single_header(request, "sec-websocket-key").ok_or(HandshakeError::BadKey)?;
    match orbweave_sys::base64::decode(key) {
        Ok(raw) if raw.len() == 16 && orbweave_sys::base64::encode(&raw) == key => Ok(key.to_owned()),
        _ => Err(HandshakeError::BadKey),
    }
}

fn single_header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.header(name).filter(|_| request.headers.count(name) == 1)
}

pub fn requested_protocols(request: &Request) -> Vec<String> {
    request
        .headers
        .get_all("sec-websocket-protocol")
        .flat_map(|v| v.split(','))
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

pub fn accept(request: &Request, exchange: &mut Exchange<'_>, protocol: Option<&str>) -> io::Result<WebSocket> {
    let key = match validate_handshake(request) {
        Ok(key) => key,
        Err(e) => {
            exchange.close_after_response();
            exchange.respond(e.response())?;
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
    };
    let mut stream = exchange.detach()?;
    let mut head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n",
        accept_key(&key)
    );
    if let Some(p) = protocol.filter(|p| crate::http::parse::is_token(p)) {
        head.push_str(&format!("Sec-WebSocket-Protocol: {p}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.flush()?;
    stream.set_read_timeout(None)?;
    WebSocket::from_stream(stream, Role::Server)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Server,
    Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opcode {
    Continuation = 0,
    Text = 1,
    Binary = 2,
    Close = 8,
    Ping = 9,
    Pong = 10,
}

impl Opcode {
    fn from_bits(bits: u8) -> Option<Opcode> {
        Some(match bits {
            0 => Opcode::Continuation,
            1 => Opcode::Text,
            2 => Opcode::Binary,
            8 => Opcode::Close,
            9 => Opcode::Ping,
            10 => Opcode::Pong,
            _ => return None,
        })
    }

    fn is_control(self) -> bool {
        matches!(self, Opcode::Close | Opcode::Ping | Opcode::Pong)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFrame {
    pub code: u16,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Pong(Vec<u8>),
    Close(Option<CloseFrame>),
}

#[derive(Debug)]
pub enum WsError {
    Io(io::Error),
    Protocol { code: u16, reason: &'static str },
    Closed,
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WsError::Io(e) => write!(f, "websocket io error: {e}"),
            WsError::Protocol { code, reason } => write!(f, "websocket protocol error {code}: {reason}"),
            WsError::Closed => f.write_str("websocket is closed"),
        }
    }
}

impl std::error::Error for WsError {}

impl From<io::Error> for WsError {
    fn from(e: io::Error) -> Self {
        WsError::Io(e)
    }
}

fn protocol(code: u16, reason: &'static str) -> WsError {
    WsError::Protocol { code, reason }
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub fin: bool,
    pub opcode: Opcode,
    pub payload: Vec<u8>,
}

pub(crate) fn read_frame(r: &mut impl Read, role: Role, max_payload: usize) -> Result<Frame, WsError> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h)?;
    let fin = h[0] & 0x80 != 0;
    if h[0] & 0x70 != 0 {
        return Err(protocol(1002, "reserved bits set"));
    }
    let opcode = Opcode::from_bits(h[0] & 0x0f).ok_or_else(|| protocol(1002, "unknown opcode"))?;
    let masked = h[1] & 0x80 != 0;
    match role {
        Role::Server if !masked => return Err(protocol(1002, "client frames must be masked")),
        Role::Client if masked => return Err(protocol(1002, "server frames must not be masked")),
        _ => {}
    }
    let len = match h[1] & 0x7f {
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            shortest(u64::from(u16::from_be_bytes(b)), 126)?
        }
        127 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            let v = u64::from_be_bytes(b);
            if v >> 63 != 0 {
                return Err(protocol(1002, "length high bit set"));
            }
            shortest(v, 1 << 16)?
        }
        n => u64::from(n),
    };
    if opcode.is_control() && (len > 125 || !fin) {
        return Err(protocol(1002, "invalid control frame"));
    }
    if len > max_payload as u64 {
        return Err(protocol(1009, "frame too large"));
    }
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;
    if masked {
        apply_mask(&mut payload, mask);
    }
    Ok(Frame { fin, opcode, payload })
}

fn shortest(len: u64, least: u64) -> Result<u64, WsError> {
    if len < least { Err(protocol(1002, "length is not in its shortest form")) } else { Ok(len) }
}

fn apply_mask(payload: &mut [u8], mask: [u8; 4]) {
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= mask[i & 3];
    }
}

pub(crate) fn encode_frame(opcode: Opcode, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode as u8);
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(mask_bit | n as u8),
        n if n <= u16::MAX as usize => {
            out.push(mask_bit | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(mask_bit | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(key) => {
            out.extend_from_slice(&key);
            let start = out.len();
            out.extend_from_slice(payload);
            apply_mask(&mut out[start..], key);
        }
        None => out.extend_from_slice(payload),
    }
    out
}

fn valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

fn parse_close(payload: &[u8]) -> Result<Option<CloseFrame>, WsError> {
    match payload.len() {
        0 => Ok(None),
        1 => Err(protocol(1002, "close payload of one byte")),
        _ => {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            if !valid_close_code(code) {
                return Err(protocol(1002, "invalid close code"));
            }
            let reason = String::from_utf8(payload[2..].to_vec()).map_err(|_| protocol(1007, "close reason is not UTF-8"))?;
            Ok(Some(CloseFrame { code, reason }))
        }
    }
}

struct SenderState {
    stream: TcpStream,
    close_sent: bool,
}

#[derive(Clone)]
pub struct WsSender {
    state: Arc<Mutex<SenderState>>,
    role: Role,
}

impl WsSender {
    fn send_frame(&self, opcode: Opcode, payload: &[u8]) -> io::Result<()> {
        let mut state = lock(&self.state);
        if state.close_sent {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "close frame already sent"));
        }
        let mask = match self.role {
            Role::Client => {
                let mut key = [0u8; 4];
                orbweave_sys::random_bytes(&mut key);
                Some(key)
            }
            Role::Server => None,
        };
        if opcode == Opcode::Close {
            state.close_sent = true;
        }
        let frame = encode_frame(opcode, payload, mask);
        let written = state.stream.write_all(&frame).and_then(|()| state.stream.flush());
        if written.is_err() {
            state.close_sent = true;
            let _ = state.stream.shutdown(Shutdown::Both);
        }
        written
    }

    pub fn send_text(&self, text: &str) -> io::Result<()> {
        self.send_frame(Opcode::Text, text.as_bytes())
    }

    pub fn send_binary(&self, data: &[u8]) -> io::Result<()> {
        self.send_frame(Opcode::Binary, data)
    }

    pub fn ping(&self, data: &[u8]) -> io::Result<()> {
        if data.len() > 125 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "ping payload over 125 bytes"));
        }
        self.send_frame(Opcode::Ping, data)
    }

    pub fn close(&self, code: u16, reason: &str) -> io::Result<()> {
        let mut payload = code.to_be_bytes().to_vec();
        let mut end = reason.len().min(123);
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        payload.extend_from_slice(&reason.as_bytes()[..end]);
        self.send_frame(Opcode::Close, &payload)
    }

    pub fn close_sent(&self) -> bool {
        lock(&self.state).close_sent
    }

    fn pong(&self, data: &[u8]) -> io::Result<()> {
        self.send_frame(Opcode::Pong, data)
    }

    fn echo_close(&self, frame: Option<&CloseFrame>) -> io::Result<()> {
        if self.close_sent() {
            return Ok(());
        }
        match frame {
            Some(f) => self.close(f.code, ""),
            None => self.send_frame(Opcode::Close, &[]),
        }
    }

    pub fn shutdown(&self) {
        let _ = lock(&self.state).stream.shutdown(Shutdown::Both);
    }
}

pub struct WebSocket {
    reader: BufReader<TimedStream>,
    sender: WsSender,
    role: Role,
    max_message: usize,
    closed: bool,
}

impl WebSocket {
    pub fn from_stream(stream: TcpStream, role: Role) -> io::Result<WebSocket> {
        Self::from_parts(BufReader::new(TimedStream::new(stream)), role)
    }

    pub(crate) fn from_parts(reader: BufReader<TimedStream>, role: Role) -> io::Result<WebSocket> {
        let writer = reader.get_ref().get_ref().try_clone()?;
        Ok(WebSocket {
            reader,
            sender: WsSender { state: Arc::new(Mutex::new(SenderState { stream: writer, close_sent: false })), role },
            role,
            max_message: DEFAULT_MAX_MESSAGE,
            closed: false,
        })
    }

    pub fn set_max_message(&mut self, bytes: usize) {
        self.max_message = bytes;
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.reader.get_ref().get_ref().set_read_timeout(timeout)
    }

    pub fn sender(&self) -> WsSender {
        self.sender.clone()
    }

    pub fn send_text(&self, text: &str) -> io::Result<()> {
        self.sender.send_text(text)
    }

    pub fn send_binary(&self, data: &[u8]) -> io::Result<()> {
        self.sender.send_binary(data)
    }

    pub fn close(&self, code: u16, reason: &str) -> io::Result<()> {
        self.sender.close(code, reason)
    }

    pub fn recv(&mut self) -> Result<Message, WsError> {
        if self.closed {
            return Err(WsError::Closed);
        }
        match self.recv_inner() {
            Err(WsError::Protocol { code, reason }) => {
                let _ = self.sender.close(code, reason);
                self.closed = true;
                self.sender.shutdown();
                Err(WsError::Protocol { code, reason })
            }
            other => other,
        }
    }

    fn recv_inner(&mut self) -> Result<Message, WsError> {
        let mut buffer: Vec<u8> = Vec::new();
        let mut kind: Option<Opcode> = None;
        loop {
            let frame = read_frame(&mut self.reader, self.role, self.max_message)?;
            match frame.opcode {
                Opcode::Ping => {
                    if let Err(e) = self.sender.pong(&frame.payload)
                        && !self.sender.close_sent()
                    {
                        return Err(e.into());
                    }
                    continue;
                }
                Opcode::Pong => {
                    if kind.is_none() {
                        return Ok(Message::Pong(frame.payload));
                    }
                    continue;
                }
                Opcode::Close => {
                    let close = parse_close(&frame.payload)?;
                    let _ = self.sender.echo_close(close.as_ref());
                    self.closed = true;
                    if self.role == Role::Server {
                        self.sender.shutdown();
                    }
                    return Ok(Message::Close(close));
                }
                Opcode::Text | Opcode::Binary if kind.is_none() => {
                    kind = Some(frame.opcode);
                    buffer = frame.payload;
                }
                Opcode::Continuation if kind.is_some() => {
                    if buffer.len() + frame.payload.len() > self.max_message {
                        return Err(protocol(1009, "message too large"));
                    }
                    buffer.extend_from_slice(&frame.payload);
                }
                _ => return Err(protocol(1002, "unexpected frame")),
            }
            if frame.fin {
                return match kind {
                    Some(Opcode::Text) => String::from_utf8(buffer).map(Message::Text).map_err(|_| protocol(1007, "text is not UTF-8")),
                    _ => Ok(Message::Binary(buffer)),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rfc6455_accept_vector() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    fn handshake_request(headers: &[(&str, &str)]) -> Request {
        let mut h = crate::http::Headers::new();
        for (k, v) in headers {
            h.push(*k, *v);
        }
        Request { method: "GET".into(), path: "/ws".into(), minor_version: 1, headers: h, ..Request::default() }
    }

    #[test]
    fn validates_handshake_headers() {
        let good = [
            ("Upgrade", "websocket"),
            ("Connection", "keep-alive, Upgrade"),
            ("Sec-WebSocket-Version", "13"),
            ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
            ("Sec-WebSocket-Protocol", "orbweave.v1, other"),
        ];
        assert!(validate_handshake(&handshake_request(&good)).is_ok());
        assert_eq!(requested_protocols(&handshake_request(&good)), vec!["orbweave.v1", "other"]);
        let mut bad_version = good;
        bad_version[2] = ("Sec-WebSocket-Version", "8");
        assert_eq!(validate_handshake(&handshake_request(&bad_version)), Err(HandshakeError::UnsupportedVersion));
        assert_eq!(HandshakeError::UnsupportedVersion.response().status, 426);
        let mut bad_key = good;
        bad_key[3] = ("Sec-WebSocket-Key", "c2hvcnQ=");
        assert_eq!(validate_handshake(&handshake_request(&bad_key)), Err(HandshakeError::BadKey));
        assert_eq!(validate_handshake(&handshake_request(&good[1..])), Err(HandshakeError::MissingUpgrade));
        let mut post = handshake_request(&good);
        post.method = "POST".into();
        assert_eq!(validate_handshake(&post), Err(HandshakeError::NotGet));
    }

    fn read_one(bytes: Vec<u8>, role: Role) -> Result<Frame, WsError> {
        read_frame(&mut Cursor::new(bytes), role, DEFAULT_MAX_MESSAGE)
    }

    #[test]
    fn frames_round_trip_all_length_forms() {
        for len in [0usize, 5, 125, 126, 65535, 65536, 70000] {
            let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let masked = encode_frame(Opcode::Binary, &payload, Some([1, 2, 3, 4]));
            let frame = read_one(masked, Role::Server).unwrap();
            assert_eq!(frame.payload, payload);
            assert!(frame.fin);
            let plain = encode_frame(Opcode::Binary, &payload, None);
            assert_eq!(read_one(plain, Role::Client).unwrap().payload, payload);
        }
    }

    fn code_of(result: Result<Frame, WsError>) -> u16 {
        match result {
            Err(WsError::Protocol { code, .. }) => code,
            other => panic!("expected protocol error, got {other:?}"),
        }
    }

    #[test]
    fn enforces_masking_rules() {
        assert_eq!(code_of(read_one(encode_frame(Opcode::Text, b"hi", None), Role::Server)), 1002);
        assert_eq!(code_of(read_one(encode_frame(Opcode::Text, b"hi", Some([9; 4])), Role::Client)), 1002);
    }

    #[test]
    fn rejects_bad_frames() {
        let mut rsv = encode_frame(Opcode::Text, b"x", Some([0; 4]));
        rsv[0] |= 0x40;
        assert_eq!(code_of(read_one(rsv, Role::Server)), 1002);
        let mut unknown = encode_frame(Opcode::Text, b"x", Some([0; 4]));
        unknown[0] = 0x83;
        assert_eq!(code_of(read_one(unknown, Role::Server)), 1002);
        let long_ping = encode_frame(Opcode::Ping, &[0u8; 126], Some([0; 4]));
        assert_eq!(code_of(read_one(long_ping, Role::Server)), 1002);
        let mut fragmented_ping = encode_frame(Opcode::Ping, b"x", Some([0; 4]));
        fragmented_ping[0] &= 0x7f;
        assert_eq!(code_of(read_one(fragmented_ping, Role::Server)), 1002);
        let mut huge = vec![0x82, 0xff];
        huge.extend_from_slice(&u64::MAX.to_be_bytes());
        assert_eq!(code_of(read_one(huge, Role::Server)), 1002);
        let mut big = vec![0x82, 0xff];
        big.extend_from_slice(&(DEFAULT_MAX_MESSAGE as u64 + 1).to_be_bytes());
        assert_eq!(code_of(read_one(big, Role::Server)), 1009);
    }

    #[test]
    fn close_payload_validation() {
        assert_eq!(parse_close(&[]).unwrap(), None);
        assert!(parse_close(&[3]).is_err());
        assert_eq!(parse_close(&[0x03, 0xe8, b'o', b'k']).unwrap(), Some(CloseFrame { code: 1000, reason: "ok".into() }));
        assert!(matches!(parse_close(&1005u16.to_be_bytes()), Err(WsError::Protocol { code: 1002, .. })));
        assert!(matches!(parse_close(&999u16.to_be_bytes()), Err(WsError::Protocol { code: 1002, .. })));
        assert!(matches!(parse_close(&[0x03, 0xe8, 0xff]), Err(WsError::Protocol { code: 1007, .. })));
        assert!(parse_close(&4000u16.to_be_bytes()).is_ok());
    }

    #[test]
    fn server_close_handshake_tolerates_pings_and_closes_the_socket() {
        use std::net::TcpListener;
        use std::sync::mpsc;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (outcome_tx, outcome_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut socket = WebSocket::from_stream(accepted, Role::Server).unwrap();
            let held_sender = socket.sender();
            socket.close(1000, "bye").unwrap();
            outcome_tx.send(socket.recv().map_err(|e| e.to_string())).unwrap();
            let _ = release_rx.recv();
            drop(held_sender);
        });
        client.write_all(&encode_frame(Opcode::Ping, b"p", Some([1, 2, 3, 4]))).unwrap();
        client.write_all(&encode_frame(Opcode::Close, &1000u16.to_be_bytes(), Some([5, 6, 7, 8]))).unwrap();
        let outcome = outcome_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(outcome, Ok(Message::Close(Some(CloseFrame { code: 1000, reason: String::new() }))));
        let mut received = Vec::new();
        client.read_to_end(&mut received).expect("the server closes the socket after the close handshake");
        let close = read_frame(&mut Cursor::new(received), Role::Client, 1024).unwrap();
        assert_eq!(close.opcode, Opcode::Close);
        release_tx.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn fuzz_like_frames_never_panic() {
        let mut seed = 0xdeadbeefcafef00du64;
        for _ in 0..3000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = (seed % 20) as usize;
            let bytes: Vec<u8> = (0..len).map(|i| (seed >> ((i % 8) * 8)) as u8 ^ i as u8).collect();
            let _ = read_frame(&mut Cursor::new(bytes), Role::Server, 1024);
        }
    }
}
