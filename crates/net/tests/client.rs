use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use orbweave_net::client::{ClientRequest, HttpClient, WebSocketConnectError, connect_websocket};

const PATIENCE: Duration = Duration::from_secs(30);
const GIVES_UP: Duration = Duration::from_millis(300);

fn serve(mut answer: impl FnMut(&mut std::net::TcpStream) + Send + 'static) -> (SocketAddr, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (sender, seen) = channel();
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                request.push(byte[0]);
            }
            let _ = sender.send(String::from_utf8_lossy(&request).into_owned());
            answer(&mut stream);
        }
    });
    (addr, seen)
}

fn client(addr: SocketAddr) -> HttpClient {
    let client = HttpClient::connect(addr).unwrap();
    client.set_read_timeout(Some(PATIENCE)).unwrap();
    client
}

#[test]
fn redirects_are_reported_and_never_followed() {
    let (other, contacted) = serve(|_| {});
    for location in [format!("http://{other}/"), "https://example.com/".into(), "file:///etc/passwd".into(), "//example.com/".into()] {
        let (addr, _) = serve(move |stream| {
            let _ = write!(stream, "HTTP/1.1 307 Go\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n");
        });
        let answer = client(addr).with_bearer("secret").send(&ClientRequest::get("/")).unwrap();
        assert_eq!(answer.status, 307);
    }
    assert!(contacted.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn compression_is_neither_requested_nor_expanded() {
    let (addr, seen) = serve(|stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 4\r\n\r\n\x1f\x8b\x08\0");
    });
    let answer = client(addr).send(&ClientRequest::get("/")).unwrap();
    assert_eq!(answer.body, b"\x1f\x8b\x08\0");
    assert!(!seen.recv().unwrap().to_ascii_lowercase().contains("accept-encoding"));
}

#[test]
fn a_server_that_trickles_forever_hits_the_total_deadline() {
    let heads: [&[u8]; 3] = [b"", b"HTTP/1.1 200 OK\r\nX: ", b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n"];
    for head in heads {
        let (addr, _) = serve(move |stream| {
            let _ = stream.write_all(head);
            for _ in 0..1000 {
                if stream.write_all(b"H").is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(30));
            }
        });
        let mut client = client(addr);
        client.set_read_timeout(Some(GIVES_UP)).unwrap();
        let error = client.send(&ClientRequest::get("/")).unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock), "{error:?}");
    }
}

#[test]
fn a_server_that_never_ends_hits_the_size_limit() {
    let framings: [&[u8]; 3] = [
        b"HTTP/1.1 200 OK\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n",
    ];
    for framing in framings {
        let chunked = framing.windows(7).any(|w| w == b"chunked");
        let (addr, _) = serve(move |stream| {
            let _ = stream.write_all(framing);
            let piece = if chunked { [b"1000\r\n".as_slice(), &[b'a'; 4096], b"\r\n"].concat() } else { vec![b'a'; 4096] };
            while stream.write_all(&piece).is_ok() {}
        });
        let mut client = client(addr).with_max_response(100_000);
        assert_eq!(client.send(&ClientRequest::get("/")).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(!client.is_reusable());
    }
}

#[test]
fn endless_interim_answers_are_refused() {
    let (addr, _) = serve(|stream| while stream.write_all(b"HTTP/1.1 103 Early Hints\r\n\r\n").is_ok() {});
    assert_eq!(client(addr).send(&ClientRequest::get("/")).unwrap_err().kind(), ErrorKind::InvalidData);
}

#[test]
fn a_planted_second_answer_is_not_taken_for_the_next_one() {
    let (addr, _) = serve(|stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nevil");
        let _ = stream.read(&mut [0]);
    });
    let mut client = client(addr);
    assert_eq!(client.send(&ClientRequest::get("/")).unwrap().body, b"ok");
    assert!(client.send(&ClientRequest::get("/")).is_err());
}

#[test]
fn a_failed_answer_makes_the_connection_unusable() {
    let (given_up, late) = channel();
    let (addr, _) = serve(move |stream| {
        let _ = late.recv();
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nlate");
        let _ = stream.read(&mut [0]);
    });
    let mut client = client(addr);
    client.set_read_timeout(Some(GIVES_UP)).unwrap();
    assert!(client.send(&ClientRequest::get("/first")).is_err());
    given_up.send(()).unwrap();
    assert_eq!(client.send(&ClientRequest::get("/second")).unwrap_err().kind(), ErrorKind::NotConnected);
}

#[test]
fn an_http_1_0_answer_ends_the_connection() {
    let (addr, _) = serve(|stream| {
        let _ = stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok");
    });
    let mut client = client(addr);
    assert_eq!(client.send(&ClientRequest::get("/")).unwrap().body, b"ok");
    assert!(!client.is_reusable());
}

#[test]
fn line_breaks_cannot_be_injected_into_a_request() {
    let (addr, seen) = serve(|stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    });
    let bad = [
        ClientRequest::get("/a HTTP/1.1\r\nX: y"),
        ClientRequest::get("/a b"),
        ClientRequest::get("no-slash"),
        ClientRequest::new("GET /x HTTP/1.1\r\n\r\nGET", "/"),
        ClientRequest::get("/").header("X", "a\r\nY: b"),
        ClientRequest::get("/").header("X\r\nY", "a"),
        ClientRequest::get("/").header("X", "a\nb"),
        ClientRequest::get("/").bearer("token\r\nX: y"),
    ];
    for request in bad {
        assert_eq!(client(addr).send(&request).unwrap_err().kind(), ErrorKind::InvalidInput, "{request:?}");
    }
    while let Ok(raw) = seen.recv_timeout(Duration::from_millis(100)) {
        assert!(raw.is_empty(), "{raw}");
    }
}

#[test]
fn a_refused_websocket_does_not_read_an_endless_body() {
    let (addr, _) = serve(|stream| {
        let _ = stream.write_all(b"HTTP/1.1 403 No\r\nContent-Length: 999999999999999\r\n\r\n");
        while stream.write_all(&[b'a'; 4096]).is_ok() {}
    });
    let (sender, done) = channel();
    thread::spawn(move || sender.send(connect_websocket(addr, "/ws", &[]).err()));
    let error = done.recv_timeout(PATIENCE).expect("still reading the refused body").unwrap();
    let WebSocketConnectError::Rejected(refusal) = error else { panic!("{error}") };
    assert!(refusal.body.len() <= 64 * 1024, "kept {} bytes", refusal.body.len());
}
