mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use common::mutate::{Rng, mutate, rounds};
use orbweave_net::ws::{CloseFrame, Message, Role, WebSocket, WsError};

const MAX: usize = 100_000;

fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (far, _) = listener.accept().unwrap();
    near.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    far.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    (near, far)
}

fn frame(fin: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = vec![(u8::from(fin) << 7) | opcode];
    let bit = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(bit | n as u8),
        n if n < 65536 => {
            out.push(bit | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(bit | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let key = mask.unwrap_or_default();
    if mask.is_some() {
        out.extend_from_slice(&key);
    }
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
    out
}

struct Outcome {
    messages: Vec<Message>,
    end: WsError,
    replies: Vec<u8>,
}

fn receive(raw: &[u8], role: Role) -> Outcome {
    let (mut near, far) = pair();
    let raw = raw.to_vec();
    let writer = thread::spawn(move || {
        let _ = near.write_all(&raw);
        let _ = near.shutdown(Shutdown::Write);
        let mut replies = Vec::new();
        let _ = near.read_to_end(&mut replies);
        replies
    });
    let mut socket = WebSocket::from_stream(far, role).unwrap();
    socket.set_max_message(MAX);
    let mut messages = Vec::new();
    let end = loop {
        match socket.recv() {
            Ok(message) => messages.push(message),
            Err(end) => break end,
        }
    };
    drop(socket);
    Outcome { messages, end, replies: writer.join().unwrap() }
}

fn conversation(rng: &mut Rng) -> (Vec<u8>, Vec<Message>) {
    let mut raw = Vec::new();
    let mut messages = Vec::new();
    for _ in 0..1 + rng.below(4) {
        let text = rng.one_in(2);
        let size = *rng.pick(&[0, 1, 5, 125, 126, 127, 300]);
        let size = if rng.one_in(60) { 66_000 } else { size };
        let payload = if text { "h\u{e9}\u{1f980}".repeat(size / 6 + 1).into_bytes() } else { rng.bytes(size) };
        let mut opcode = if text { 1 } else { 2 };
        let mut rest = payload.as_slice();
        loop {
            let (piece, left) = if rng.one_in(2) { (rest, &rest[..0]) } else { rest.split_at(rng.below(rest.len() + 1)) };
            let mask = rng.bytes(4).try_into().unwrap();
            raw.extend(frame(left.is_empty(), opcode, piece, Some(mask)));
            opcode = 0;
            rest = left;
            if rest.is_empty() {
                break;
            }
            if rng.one_in(3) {
                raw.extend(frame(true, 9, b"beat", Some(mask)));
            }
        }
        messages.push(if text { Message::Text(String::from_utf8(payload).unwrap()) } else { Message::Binary(payload) });
    }
    raw.extend(frame(true, 8, &[0x03, 0xe8, b'b', b'y', b'e'], Some([1, 2, 3, 4])));
    messages.push(Message::Close(Some(CloseFrame { code: 1000, reason: "bye".into() })));
    (raw, messages)
}

#[test]
fn fragmented_conversations_are_reassembled() {
    let mut rng = Rng::new(5);
    for round in 0..rounds(1500) {
        let (raw, expected) = conversation(&mut rng);
        let outcome = receive(&raw, Role::Server);
        assert_eq!(outcome.messages.len(), expected.len(), "round {round}: {}", outcome.end);
        assert_eq!(outcome.messages, expected, "round {round}");
        assert!(matches!(outcome.end, WsError::Closed));
        assert!(outcome.replies.ends_with(&[0x88, 2, 0x03, 0xe8]), "round {round}");
    }
}

#[test]
fn mutated_frames_end_the_connection_cleanly() {
    let mut rng = Rng::new(6);
    let pieces: &[&[u8]] = &[
        b"\x81\x80\0\0\0\0",
        b"\x01\x80\0\0\0\0",
        b"\x80\x80\0\0\0\0",
        b"\x89\xfe\x00\x7e",
        b"\x88\x81\0\0\0\0x",
        b"\x82\xff\x7f\xff\xff\xff\xff\xff\xff\xff",
        b"\x82\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        b"\x81\x05hello",
        b"\xc1\x80\0\0\0\0",
        b"\x81\x81\0\0\0\0\xff",
    ];
    for round in 0..rounds(4000) {
        let (valid, _) = conversation(&mut rng);
        let raw = mutate(&mut rng, &valid, pieces);
        let outcome = receive(&raw, if rng.one_in(8) { Role::Client } else { Role::Server });
        for message in &outcome.messages {
            let size = match message {
                Message::Text(text) => text.len(),
                Message::Binary(data) | Message::Pong(data) => data.len(),
                Message::Close(_) => 0,
            };
            assert!(size <= MAX, "round {round}");
        }
        if let WsError::Io(error) = &outcome.end {
            let timed_out = matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock);
            assert!(!timed_out, "round {round}");
        }
    }
}

#[test]
fn every_kind_of_bad_frame_gets_its_close_code() {
    let mask = Some([9, 8, 7, 6]);
    let masked = |fin, opcode, payload: &[u8]| frame(fin, opcode, payload, mask);
    let raw_length = |marker: u8, length: &[u8]| [&[0x82, 0x80 | marker], length, &[0; 4]].concat();
    let cases: Vec<(&str, Vec<u8>, u16)> = vec![
        ("unmasked", frame(true, 1, b"x", None), 1002),
        ("reserved opcode", masked(true, 3, b""), 1002),
        ("reserved control opcode", masked(true, 11, b""), 1002),
        ("fragmented ping", masked(false, 9, b""), 1002),
        ("long ping", masked(true, 9, &[0; 126]), 1002),
        ("stray continuation", masked(true, 0, b""), 1002),
        ("text inside text", [masked(false, 1, b"a"), masked(true, 1, b"b")].concat(), 1002),
        ("bad text", masked(true, 1, b"\xff"), 1007),
        ("text cut inside a character", [masked(false, 1, b"\xc3"), masked(true, 0, b"")].concat(), 1007),
        ("one byte close", masked(true, 8, b"x"), 1002),
        ("reserved close code", masked(true, 8, &1005u16.to_be_bytes()), 1002),
        ("bad close reason", masked(true, 8, b"\x03\xe8\xff"), 1007),
        ("huge", raw_length(127, &(1u64 << 40).to_be_bytes()), 1009),
        ("high bit", raw_length(127, &u64::MAX.to_be_bytes()), 1002),
        ("two byte length for 5", raw_length(126, &5u16.to_be_bytes()), 1002),
        ("eight byte length for 300", raw_length(127, &300u64.to_be_bytes()), 1002),
        ("too many fragments", [masked(false, 2, &[0; 60_000]), masked(true, 0, &[0; 60_000])].concat(), 1009),
    ];
    for (name, raw, expected) in cases {
        let outcome = receive(&raw, Role::Server);
        assert!(outcome.messages.is_empty(), "{name}: {:?}", outcome.messages);
        assert!(matches!(outcome.end, WsError::Protocol { code, .. } if code == expected), "{name}: {}", outcome.end);
        assert_eq!(outcome.replies[0], 0x88, "{name}");
        assert_eq!(outcome.replies[2..4], expected.to_be_bytes(), "{name}");
    }
    let outcome = receive(&frame(true, 1, b"x", mask), Role::Client);
    assert!(matches!(outcome.end, WsError::Protocol { code: 1002, .. }));
}
