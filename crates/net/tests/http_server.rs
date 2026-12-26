use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use orbweave_net::client::{ClientRequest, HttpClient, connect_websocket, fetch};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use orbweave_net::ws::{self, Message, WsError};
use serde_json::json;

const TOKEN: &str = "test-token-123";

fn start(config: ServerConfig) -> Server {
    let hits = Arc::new(AtomicUsize::new(0));
    let router = Router::new()
        .get("/healthz", |_req: Request, ex: &mut Exchange<'_>| ex.respond(Response::json(200, &json!({ "ok": true }))))
        .post("/echo", |req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", "application/octet-stream").body(req.body))
        })
        .get("/count", move |_req: Request, ex: &mut Exchange<'_>| {
            let n = hits.fetch_add(1, Ordering::SeqCst) + 1;
            ex.respond(Response::text(200, n.to_string()))
        })
        .get("/items/{id}", |req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::text(200, format!("{}|{}", req.param("id").unwrap_or(""), req.query_param("q").unwrap_or_default())))
        })
        .get("/events", |_req: Request, ex: &mut Exchange<'_>| {
            let mut sse = ex.sse(&[])?;
            for i in 0..3 {
                sse.event("tick", &json!({ "n": i }).to_string())?;
                sse.keepalive()?;
            }
            sse.finish()?;
            Ok(())
        })
        .get("/chunks", |_req: Request, ex: &mut Exchange<'_>| {
            let mut body = ex.chunked(200, &[("Content-Type", "text/plain")])?;
            body.chunk(b"hello ")?;
            body.chunk(b"world")?;
            body.finish()?;
            Ok(())
        })
        .get("/silent", |_req: Request, _ex: &mut Exchange<'_>| Ok(()))
        .get("/ws", |req: Request, ex: &mut Exchange<'_>| {
            let protocol = ws::requested_protocols(&req).into_iter().find(|p| p == "orbweave.v1");
            let Ok(mut socket) = ws::accept(&req, ex, protocol.as_deref()) else { return Ok(()) };
            thread::spawn(move || {
                loop {
                    match socket.recv() {
                        Ok(Message::Text(t)) => {
                            let _ = socket.send_text(&format!("echo:{t}"));
                        }
                        Ok(Message::Binary(b)) => {
                            let _ = socket.send_binary(&b);
                        }
                        Ok(Message::Pong(_)) => {}
                        Ok(Message::Close(_)) | Err(_) => return,
                    }
                }
            });
            Ok(())
        });
    Server::bind("127.0.0.1:0", config, router).expect("bind")
}

fn authed() -> ServerConfig {
    ServerConfig { bearer_token: Some(TOKEN.into()), ..ServerConfig::default() }
}

fn raw_exchange(addr: SocketAddr, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.write_all(raw).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn status_line(response: &str) -> &str {
    response.lines().next().unwrap_or("")
}

#[test]
fn health_check_is_public_and_others_need_the_token() {
    let server = start(authed());
    let addr = server.local_addr();
    let health = fetch(addr, &ClientRequest::get("/healthz")).unwrap();
    assert_eq!(health.status, 200);
    assert_eq!(health.json().unwrap(), json!({ "ok": true }));
    let denied = fetch(addr, &ClientRequest::get("/count")).unwrap();
    assert_eq!(denied.status, 401);
    assert_eq!(denied.header("www-authenticate"), Some("Bearer realm=\"orbweave\""));
    let wrong = fetch(addr, &ClientRequest::get("/count").bearer("nope")).unwrap();
    assert_eq!(wrong.status, 401);
    let ok = fetch(addr, &ClientRequest::get("/count").bearer(TOKEN)).unwrap();
    assert_eq!(ok.status, 200);
}

#[test]
fn token_rotation_takes_effect() {
    let server = start(authed());
    let addr = server.local_addr();
    server.set_token(Some("rotated".into()));
    assert_eq!(fetch(addr, &ClientRequest::get("/count").bearer(TOKEN)).unwrap().status, 401);
    assert_eq!(fetch(addr, &ClientRequest::get("/count").bearer("rotated")).unwrap().status, 200);
}

#[test]
fn repeated_auth_failures_are_throttled() {
    let config = ServerConfig { max_auth_failures: 3, ..authed() };
    let server = start(config);
    let addr = server.local_addr();
    for _ in 0..3 {
        assert_eq!(fetch(addr, &ClientRequest::get("/count").bearer("bad")).unwrap().status, 401);
    }
    let locked = fetch(addr, &ClientRequest::get("/count").bearer("bad")).unwrap();
    assert_eq!(locked.status, 429);
    assert!(locked.header("retry-after").is_some());
    let anonymous = fetch(addr, &ClientRequest::get("/count")).unwrap();
    assert_eq!(anonymous.status, 429);
}

#[test]
fn a_locked_out_peer_cannot_lock_out_the_valid_token() {
    let config = ServerConfig { max_auth_failures: 3, ..authed() };
    let server = start(config);
    let addr = server.local_addr();
    for _ in 0..5 {
        let _ = fetch(addr, &ClientRequest::get("/count"));
    }
    assert_eq!(fetch(addr, &ClientRequest::get("/count").bearer(TOKEN)).unwrap().status, 200);
    assert_eq!(fetch(addr, &ClientRequest::get("/count").bearer("bad")).unwrap().status, 429);
}

#[test]
fn rejected_requests_with_unread_bodies_still_deliver_the_response() {
    let server = start(authed());
    let addr = server.local_addr();
    let auth = format!("Authorization: Bearer {TOKEN}\r\n");
    for (extra, declared, expected) in [("", 512 * 1024, "401"), (auth.as_str(), 40 * 1024 * 1024, "413")] {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let body = vec![b'x'; 512 * 1024];
        let head = format!("POST /echo HTTP/1.1\r\nHost: {addr}\r\n{extra}Content-Length: {declared}\r\n\r\n");
        let mut writer = stream.try_clone().unwrap();
        let sender = thread::spawn(move || {
            let _ = writer.write_all(head.as_bytes());
            let _ = writer.write_all(&body);
        });
        let mut out = Vec::new();
        let read = stream.read_to_end(&mut out);
        let _ = sender.join();
        let text = String::from_utf8_lossy(&out);
        assert!(status_line(&text).contains(expected), "read {read:?}, got {text:?}");
    }
}

#[test]
fn shutdown_refuses_further_requests_on_idle_keep_alive_connections() {
    let mut server = start(authed());
    let addr = server.local_addr();
    let mut client = HttpClient::connect(addr).unwrap().with_bearer(TOKEN);
    assert_eq!(client.send(&ClientRequest::get("/count")).unwrap().status, 200);
    assert!(client.is_reusable());
    server.shutdown();
    if let Ok(response) = client.send(&ClientRequest::get("/count")) {
        assert_eq!(response.status, 503);
    }
}

#[test]
fn origin_and_host_checks_reject_browser_style_requests() {
    let server = start(authed());
    let addr = server.local_addr();
    let origin = fetch(addr, &ClientRequest::get("/count").bearer(TOKEN).header("Origin", "https://evil.example")).unwrap();
    assert_eq!(origin.status, 403);
    let null_origin = fetch(addr, &ClientRequest::post("/mcp").bearer(TOKEN).header("Origin", "null").body("{}")).unwrap();
    assert_eq!(null_origin.status, 403);
    let body = null_origin.json().unwrap();
    assert_eq!(body["jsonrpc"], "2.0");
    assert!(body.get("id").is_none());
    let host = fetch(addr, &ClientRequest::get("/count").bearer(TOKEN).header("Host", "attacker.example")).unwrap();
    assert_eq!(host.status, 421);
    let localhost = fetch(addr, &ClientRequest::get("/healthz").header("Host", &format!("localhost:{}", addr.port()))).unwrap();
    assert_eq!(localhost.status, 200);
    let options = fetch(addr, &ClientRequest::new("OPTIONS", "/count").bearer(TOKEN)).unwrap();
    assert_eq!(options.status, 405);
    assert!(options.header("access-control-allow-origin").is_none());
}

#[test]
fn allowed_origins_pass() {
    let config = ServerConfig { allowed_origins: vec!["https://ui.example".into()], ..ServerConfig::default() };
    let server = start(config);
    let ok = fetch(server.local_addr(), &ClientRequest::get("/count").header("Origin", "https://ui.example")).unwrap();
    assert_eq!(ok.status, 200);
}

#[test]
fn keep_alive_serves_many_requests_on_one_connection() {
    let server = start(ServerConfig::default());
    let mut client = HttpClient::connect(server.local_addr()).unwrap();
    for expected in 1..=5 {
        let r = client.send(&ClientRequest::get("/count")).unwrap();
        assert_eq!(r.text(), expected.to_string());
        assert!(client.is_reusable());
    }
    let closing = client.send(&ClientRequest::get("/count").header("Connection", "close")).unwrap();
    assert_eq!(closing.header("connection"), Some("close"));
    assert!(!client.is_reusable());
}

#[test]
fn pipelined_requests_are_answered_in_order() {
    let server = start(ServerConfig::default());
    let host = format!("Host: {}\r\n", server.local_addr());
    let raw = format!("GET /count HTTP/1.1\r\n{host}\r\nGET /count HTTP/1.1\r\n{host}Connection: close\r\n\r\n");
    let response = raw_exchange(server.local_addr(), raw.as_bytes());
    assert_eq!(response.matches("HTTP/1.1 200 OK").count(), 2);
    assert!(response.find("\r\n\r\n1").unwrap() < response.find("\r\n\r\n2").unwrap());
}

#[test]
fn chunked_and_large_bodies_are_read() {
    let server = start(ServerConfig::default());
    let addr = server.local_addr();
    let payload: Vec<u8> = (0..200_000).map(|i| (i % 253) as u8).collect();
    let chunked = fetch(addr, &ClientRequest::post("/echo").body(payload.clone()).chunked(true)).unwrap();
    assert_eq!(chunked.body, payload);
    let plain = fetch(addr, &ClientRequest::post("/echo").body(payload.clone())).unwrap();
    assert_eq!(plain.body, payload);
}

#[test]
fn expect_continue_is_honored() {
    let server = start(ServerConfig::default());
    let addr = server.local_addr();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(stream, "POST /echo HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 5\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "HTTP/1.1 100 Continue\r\n");
    stream.write_all(b"hello").unwrap();
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert!(rest.contains("200 OK"));
    assert!(rest.ends_with("hello"));
}

#[test]
fn body_limits_are_enforced() {
    let config = ServerConfig { limits: orbweave_net::http::Limits { max_body_bytes: 1024, ..Default::default() }, ..Default::default() };
    let server = start(config);
    let addr = server.local_addr();
    let big = fetch(addr, &ClientRequest::post("/echo").body(vec![b'x'; 2048])).unwrap();
    assert_eq!(big.status, 413);
    let big_chunked = fetch(addr, &ClientRequest::post("/echo").body(vec![b'x'; 2048]).chunked(true)).unwrap();
    assert_eq!(big_chunked.status, 413);
}

#[test]
fn malformed_requests_get_errors_not_crashes() {
    let server = start(ServerConfig::default());
    let addr = server.local_addr();
    let host = format!("Host: {addr}\r\nConnection: close\r\n");
    let cases: Vec<(String, &str)> = vec![
        ("GARBAGE\r\n\r\n".into(), "400"),
        ("GET / HTTP/3.0\r\n\r\n".into(), "505"),
        (format!("GET / HTTP/1.1\r\n{host}Bad Header\r\n\r\n"), "400"),
        (format!("POST /echo HTTP/1.1\r\n{host}Content-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n"), "400"),
        (format!("POST /echo HTTP/1.1\r\n{host}Transfer-Encoding: gzip\r\n\r\n"), "501"),
        (format!("POST /echo HTTP/1.1\r\n{host}Content-Length: abc\r\n\r\n"), "400"),
        (format!("POST /echo HTTP/1.1\r\n{host}Transfer-Encoding: chunked\r\n\r\nzz\r\n"), "400"),
        (format!("GET / HTTP/1.1\r\n{host}X: {}\r\n\r\n", "a".repeat(20_000)), "431"),
        ("GET / HTTP/1.1\r\n\r\n".into(), "400"),
        (format!("GET /nowhere HTTP/1.1\r\n{host}\r\n"), "404"),
        (format!("DELETE /echo HTTP/1.1\r\n{host}\r\n"), "405"),
        (format!("GET /silent HTTP/1.1\r\n{host}\r\n"), "500"),
    ];
    for (raw, code) in cases {
        let response = raw_exchange(addr, raw.as_bytes());
        assert!(status_line(&response).contains(code), "{raw:?} gave {:?}", status_line(&response));
    }
    let mut seed = 0x1234_5678_9abc_def0u64;
    for _ in 0..50 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let noise: Vec<u8> = (0..(seed % 300)).map(|i| (seed.rotate_left(i as u32) & 0xff) as u8).collect();
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let _ = stream.write_all(&noise);
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut sink = Vec::new();
        let _ = stream.read_to_end(&mut sink);
    }
    assert_eq!(fetch(addr, &ClientRequest::get("/healthz")).unwrap().status, 200);
}

#[test]
fn route_params_and_query_strings() {
    let server = start(ServerConfig::default());
    let r = fetch(server.local_addr(), &ClientRequest::get("/items/tab%20one?q=a%26b")).unwrap();
    assert_eq!(r.text(), "tab one|a&b");
}

#[test]
fn sse_streams_events_in_order() {
    let server = start(ServerConfig::default());
    let client = HttpClient::connect(server.local_addr()).unwrap();
    let response = client.stream(&ClientRequest::get("/events")).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(response.header("x-accel-buffering"), Some("no"));
    let events: Vec<_> = response.events().map(Result::unwrap).collect();
    assert_eq!(events.len(), 3);
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.event.as_deref(), Some("tick"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&e.data).unwrap(), json!({ "n": i }));
    }
}

#[test]
fn chunked_responses_are_reassembled() {
    let server = start(ServerConfig::default());
    let r = fetch(server.local_addr(), &ClientRequest::get("/chunks")).unwrap();
    assert_eq!(r.header("transfer-encoding"), Some("chunked"));
    assert_eq!(r.text(), "hello world");
}

#[test]
fn websocket_round_trips_text_binary_ping_and_close() {
    let server = start(authed());
    let addr = server.local_addr();
    let auth = format!("Bearer {TOKEN}");
    let mut socket = connect_websocket(addr, "/ws", &[("Authorization", &auth), ("Sec-WebSocket-Protocol", "orbweave.v1")]).unwrap();
    socket.send_text("hello").unwrap();
    assert_eq!(socket.recv().unwrap(), Message::Text("echo:hello".into()));
    let big = "x".repeat(100_000);
    socket.send_text(&big).unwrap();
    assert_eq!(socket.recv().unwrap(), Message::Text(format!("echo:{big}")));
    socket.send_binary(&[0, 1, 2, 255]).unwrap();
    assert_eq!(socket.recv().unwrap(), Message::Binary(vec![0, 1, 2, 255]));
    socket.sender().ping(b"are you there").unwrap();
    assert_eq!(socket.recv().unwrap(), Message::Pong(b"are you there".to_vec()));
    socket.close(1000, "bye").unwrap();
    match socket.recv().unwrap() {
        Message::Close(Some(frame)) => assert_eq!(frame.code, 1000),
        other => panic!("expected close, got {other:?}"),
    }
    assert!(matches!(socket.recv(), Err(WsError::Closed)));
}

#[test]
fn websocket_requires_auth_and_valid_handshake() {
    let server = start(authed());
    let addr = server.local_addr();
    match connect_websocket(addr, "/ws", &[]) {
        Err(orbweave_net::client::WebSocketConnectError::Rejected(r)) => assert_eq!(r.status, 401),
        other => panic!("expected 401, got {:?}", other.err()),
    }
    match connect_websocket(addr, "/ws", &[("Authorization", &format!("Bearer {TOKEN}")), ("Origin", "https://evil.example")]) {
        Err(orbweave_net::client::WebSocketConnectError::Rejected(r)) => assert_eq!(r.status, 403),
        other => panic!("expected 403, got {:?}", other.err()),
    }
    let raw = format!(
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 8\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    let response = raw_exchange(addr, raw.as_bytes());
    assert!(status_line(&response).contains("426"));
    assert!(response.contains("Sec-WebSocket-Version: 13"));
}

#[test]
fn websocket_fragmented_messages_and_unmasked_frames() {
    let server = start(ServerConfig::default());
    let addr = server.local_addr();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(
        stream,
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut head = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        head.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    assert!(head.contains("101 Switching Protocols"));
    assert!(head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
    let mask = [7u8, 1, 9, 3];
    let masked = |first: u8, payload: &[u8]| {
        let mut f = vec![first, 0x80 | payload.len() as u8];
        f.extend_from_slice(&mask);
        f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        f
    };
    stream.write_all(&masked(0x01, b"frag")).unwrap();
    stream.write_all(&masked(0x89, b"p")).unwrap();
    stream.write_all(&masked(0x80, b"mented")).unwrap();
    let mut frame = [0u8; 2];
    reader.read_exact(&mut frame).unwrap();
    assert_eq!(frame, [0x8a, 1]);
    let mut pong = [0u8; 1];
    reader.read_exact(&mut pong).unwrap();
    assert_eq!(&pong, b"p");
    reader.read_exact(&mut frame).unwrap();
    assert_eq!(frame[0], 0x81);
    let mut text = vec![0u8; frame[1] as usize];
    reader.read_exact(&mut text).unwrap();
    assert_eq!(text, b"echo:fragmented");
    stream.write_all(&[0x81, 0x02, b'h', b'i']).unwrap();
    reader.read_exact(&mut frame).unwrap();
    assert_eq!(frame[0], 0x88);
    let mut close = vec![0u8; frame[1] as usize];
    reader.read_exact(&mut close).unwrap();
    assert_eq!(u16::from_be_bytes([close[0], close[1]]), 1002);
}

#[test]
fn shutdown_stops_accepting() {
    let mut server = start(ServerConfig::default());
    let addr = server.local_addr();
    assert_eq!(fetch(addr, &ClientRequest::get("/healthz")).unwrap().status, 200);
    server.shutdown();
    assert!(fetch(addr, &ClientRequest::get("/healthz")).is_err());
}
