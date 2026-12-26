mod common;

use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::wait_until;
use orbweave_net::CancelFlag;
use orbweave_net::client::{ClientRequest, connect_websocket, fetch};
use orbweave_net::http::pool::PoolConfig;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use orbweave_net::ws::{self, WsError};

const TOKEN: &str = "attack-token-0123456789";

fn start(config: ServerConfig) -> (Server, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&hits);
    let router = Router::new()
        .get("/healthz", |_: Request, ex: &mut Exchange<'_>| ex.respond(Response::text(200, "ok")))
        .post("/healthz", |_: Request, ex: &mut Exchange<'_>| ex.respond(Response::text(200, "ok")))
        .any("/hit", move |_: Request, ex: &mut Exchange<'_>| {
            counted.fetch_add(1, Ordering::SeqCst);
            ex.respond(Response::text(200, "hit"))
        })
        .get("/watched", |_: Request, ex: &mut Exchange<'_>| {
            let watch = ex.watch_disconnect(&CancelFlag::new())?;
            drop(watch);
            ex.respond(Response::text(200, "seen"))
        })
        .get("/events", |_: Request, ex: &mut Exchange<'_>| {
            let mut sse = ex.sse(&[])?;
            while sse.event("tick", "1").is_ok() {
                thread::sleep(Duration::from_millis(20));
            }
            Ok(())
        })
        .get("/ws", |request: Request, ex: &mut Exchange<'_>| {
            let Ok(mut socket) = ws::accept(&request, ex, None) else { return Ok(()) };
            while socket.recv().is_ok() {}
            Ok(())
        });
    let config = ServerConfig { bearer_token: Some(TOKEN.into()), ..config };
    (Server::bind("127.0.0.1:0", config, router).unwrap(), hits)
}

fn send(addr: SocketAddr, raw: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn request(addr: SocketAddr, line: &str, headers: &str, rest: &str) -> String {
    let raw = format!("{line} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n{headers}\r\n{rest}");
    send(addr, &raw)
}

fn status(response: &str) -> &str {
    response.split(' ').nth(1).unwrap_or("none")
}

fn closes_within(stream: &mut TcpStream, limit: Duration) -> bool {
    stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let deadline = Instant::now() + limit;
    let mut sink = [0u8; 4096];
    while Instant::now() < deadline {
        match stream.read(&mut sink) {
            Ok(0) => return true,
            Err(e) if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return true,
            _ => {}
        }
    }
    false
}

#[test]
fn smuggled_requests_never_reach_the_handler() {
    let (server, hits) = start(ServerConfig::default());
    let addr = server.local_addr();
    let hidden = format!("GET /hit HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n");
    let framings = [
        "Content-Length: 4\r\nTransfer-Encoding: chunked\r\n",
        "Transfer-Encoding: chunked\r\nContent-Length: 4\r\n",
        "Content-Length: 0\r\nContent-Length: 4\r\n",
        "Content-Length: 0, 4\r\n",
        "Content-Length: +0\r\n",
        "Content-Length: 0x0\r\n",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: identity\r\n",
        "Transfer-Encoding: chunked\u{a0}\r\n",
        "Transfer-Encoding: \u{b}chunked\r\n",
        "Transfer-Encoding: chunked, chunked\r\n",
        "Transfer-Encoding : chunked\r\n",
        "X: a\r\n Transfer-Encoding: chunked\r\n",
        "X: a\rTransfer-Encoding: chunked\r\n",
    ];
    for framing in framings {
        let answer = request(addr, "POST /hit", framing, &format!("0\r\n\r\n{hidden}"));
        assert!(matches!(status(&answer), "400" | "501"), "{framing:?}: {answer}");
        assert_eq!(answer.matches("HTTP/1.1 ").count(), 1, "{framing:?}: {answer}");
    }
    for body in ["0\n\r\n", " 0\r\n\r\n", "0 \r\n\r\n", "0x0\r\n\r\n", "1\r\nab\r\n0\r\n\r\n", "2\r\na\r\n0\r\n\r\n"] {
        let answer = request(addr, "POST /hit", "Transfer-Encoding: chunked\r\n", &format!("{body}{hidden}"));
        assert_eq!((status(&answer), answer.matches("HTTP/1.1 ").count()), ("400", 1), "{body:?}: {answer}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn a_page_on_the_web_gets_nothing() {
    let (server, hits) = start(ServerConfig { allowed_origins: vec!["https://ok.example.com".into()], ..ServerConfig::default() });
    let addr = server.local_addr();
    let auth = format!("Authorization: Bearer {TOKEN}\r\n");
    let rebound = [
        ("Host: evil.example.com\r\n".to_owned(), "421"),
        (format!("Host: evil.example.com:{}\r\n", addr.port()), "421"),
        (format!("Host: {addr}\r\nHost: evil.example.com\r\n"), "400"),
        (format!("Host: {addr}.evil.example.com\r\n"), "421"),
        (String::new(), "400"),
        (format!("Host: {addr}\r\nOrigin: https://evil.example.com\r\n"), "403"),
        (format!("Host: {addr}\r\nOrigin: null\r\n"), "403"),
        (format!("Host: {addr}\r\nOrigin: http://{addr}\r\n"), "403"),
        (format!("Host: {addr}\r\nOrigin: https://ok.example.com\r\nOrigin: https://evil.example.com\r\n"), "403"),
        (format!("Host: {addr}\r\nOrigin: https://ok.example.com\r\n"), "200"),
    ];
    for (headers, expected) in rebound {
        let answer = send(addr, &format!("GET /hit HTTP/1.1\r\n{headers}{auth}Connection: close\r\n\r\n"));
        assert_eq!(status(&answer), expected, "{headers:?}");
        assert!(!answer.to_ascii_lowercase().contains("access-control-"), "{answer}");
    }
    let preflight = send(addr, &format!("OPTIONS /hit HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://ok.example.com\r\n\r\n"));
    assert_eq!(status(&preflight), "405");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn a_repeated_authorization_header_is_no_authorization() {
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    assert_eq!(status(&request(addr, "GET /hit", "Authorization: Bearer other\r\nConnection: close\r\n", "")), "401");
    assert_eq!(status(&request(addr, "GET /hit", "Connection: close\r\n", "")), "200");
}

#[test]
fn a_head_that_trickles_in_is_cut_off() {
    let (server, _) = start(ServerConfig { head_timeout: Duration::from_millis(300), ..ServerConfig::default() });
    let mut stream = TcpStream::connect(server.local_addr()).unwrap();
    let mut trickle = stream.try_clone().unwrap();
    let writer = thread::spawn(move || {
        for byte in b"GET /healthz HTTP/1.1\r\nX: ".iter().chain(std::iter::repeat_n(&b'a', 80)) {
            if trickle.write_all(&[*byte]).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    });
    let mut answer = Vec::new();
    stream.set_read_timeout(Some(Duration::from_millis(1200))).unwrap();
    let started = Instant::now();
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).unwrap_or(0);
    answer.extend_from_slice(&buf[..n]);
    assert!(started.elapsed() < Duration::from_millis(1100));
    assert_eq!(status(&String::from_utf8_lossy(&answer)), "408");
    drop(stream);
    writer.join().unwrap();
}

#[test]
fn a_thousand_idle_connections_do_not_lock_out_the_owner() {
    let pool = PoolConfig::default();
    let (server, _) = start(ServerConfig { pool, ..ServerConfig::default() });
    let addr = server.local_addr();
    let mut idle: Vec<TcpStream> = Vec::new();
    for _ in 0..1000 {
        if let Ok(stream) = TcpStream::connect(addr) {
            idle.push(stream);
        }
        if idle.len() % 32 == 0 {
            thread::sleep(Duration::from_millis(5));
        }
    }
    for _ in 0..5 {
        let answer = fetch(addr, &ClientRequest::get("/hit").bearer(TOKEN)).unwrap();
        assert_eq!(answer.status, 200);
    }
    drop(idle);
}

#[test]
fn an_anonymous_body_is_never_read() {
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let started = Instant::now();
    let answer = send(addr, &format!("POST /healthz HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 1000000\r\n\r\n"));
    assert_eq!(status(&answer), "413");
    let answer = send(addr, &format!("POST /hit HTTP/1.1\r\nHost: {addr}\r\nExpect: 100-continue\r\nContent-Length: 1000000\r\n\r\n"));
    assert_eq!(status(&answer), "401");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn head_answers_carry_no_body() {
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let answer = request(addr, "HEAD /hit", "Connection: close\r\n", "");
    assert_eq!(status(&answer), "200");
    assert!(answer.to_ascii_lowercase().contains("content-length: 3\r\n"), "{answer}");
    assert!(answer.ends_with("\r\n\r\n"), "{answer}");
    let denied = send(addr, &format!("HEAD /hit HTTP/1.1\r\nHost: {addr}\r\n\r\n"));
    assert_eq!(status(&denied), "401");
    assert!(denied.ends_with("\r\n\r\n"), "{denied}");
}

#[test]
fn a_new_token_ends_the_streams_opened_with_the_old_one() {
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let mut events = TcpStream::connect(addr).unwrap();
    write!(events, "GET /events HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n").unwrap();
    let mut first = [0u8; 16];
    events.read_exact(&mut first).unwrap();
    let mut socket = connect_websocket(addr, "/ws", &[("Authorization", &format!("Bearer {TOKEN}"))]).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    server.set_token(Some(TOKEN.into()));
    assert!(!closes_within(&mut events, Duration::from_millis(200)));
    server.set_token(Some("another-token".into()));
    assert!(closes_within(&mut events, Duration::from_secs(3)));
    match socket.recv() {
        Err(WsError::Io(error)) => assert!(!matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)),
        other => panic!("the socket stayed open: {other:?}"),
    }
}

#[test]
fn shutting_down_ends_open_streams() {
    let (mut server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let mut events = TcpStream::connect(addr).unwrap();
    write!(events, "GET /events HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n").unwrap();
    let mut first = [0u8; 16];
    events.read_exact(&mut first).unwrap();
    server.shutdown();
    assert!(closes_within(&mut events, Duration::from_secs(3)));
}

#[test]
fn early_disconnects_leave_the_server_working() {
    let (server, hits) = start(ServerConfig::default());
    let addr = server.local_addr();
    let full = format!("POST /hit HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 5\r\n\r\nhello");
    for cut in 0..full.len() {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(&full.as_bytes()[..cut]).unwrap();
        if cut % 2 == 0 {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
    assert_eq!(fetch(addr, &ClientRequest::get("/hit").bearer(TOKEN)).unwrap().status, 200);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn the_last_allowed_request_says_the_connection_closes() {
    let (server, _) = start(ServerConfig { max_requests_per_connection: 2, ..ServerConfig::default() });
    let addr = server.local_addr();
    let one = format!("GET /hit HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n");
    let answer = send(addr, &one.repeat(2));
    assert_eq!(answer.matches("HTTP/1.1 200").count(), 2);
    assert_eq!(answer.to_ascii_lowercase().matches("connection: close").count(), 1, "{answer}");
}

#[cfg(target_os = "linux")]
#[test]
fn disconnect_watchers_do_not_pile_up() {
    let watchers = || {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .filter(|name| name.starts_with("http-disconnect"))
            .count()
    };
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    for _ in 0..20 {
        write!(stream, "GET /watched HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n").unwrap();
        let mut seen = Vec::new();
        while !seen.ends_with(b"\r\n\r\nseen") {
            let mut byte = [0u8; 1];
            reader.read_exact(&mut byte).unwrap();
            seen.push(byte[0]);
        }
    }
    wait_until(|| watchers() <= 1);
}

#[test]
fn a_repeated_websocket_key_is_refused() {
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let upgrade = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n";
    let key = "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    assert_eq!(status(&request(addr, "GET /ws", &format!("{upgrade}{key}{key}"), "")), "400");
    assert_eq!(status(&request(addr, "GET /ws", &format!("{upgrade}Sec-WebSocket-Key: AAAA\r\n"), "")), "400");
}

#[test]
fn tokens_stay_out_of_debug_output() {
    let config = ServerConfig { bearer_token: Some(TOKEN.into()), ..ServerConfig::default() };
    let mut request = Request::default();
    request.headers.push("Authorization", format!("Bearer {TOKEN}"));
    let sent = ClientRequest::get("/").bearer(TOKEN);
    let shown = format!("{config:?} {request:?} {sent:?}");
    assert!(!shown.contains(TOKEN), "{shown}");
    let (server, _) = start(ServerConfig::default());
    let addr = server.local_addr();
    let answer = send(addr, &format!("GET /hit HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer guess-123\r\n\r\n"));
    assert_eq!(status(&answer), "401");
    assert!(!answer.contains("guess-123") && !answer.contains(TOKEN));
}
