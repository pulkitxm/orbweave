mod common;

use std::io::{BufReader, Cursor, ErrorKind, Read};
use std::time::{Duration, Instant};

use common::mutate::{Rng, mutate, rounds};
use orbweave_net::http::sse::{MAX_EVENT_BYTES, SseEvent, SseReader};

const PIECES: [&[u8]; 14] = [
    b"\n",
    b"\n\n",
    b"\r\n",
    b"\r",
    b"data: ",
    b"data",
    b"id: \0",
    b"id",
    b"event:",
    b"retry: 99999999999999999999",
    b"retry: -1",
    b":",
    b"\xff",
    b"\0",
];

fn events(wire: &[u8]) -> Vec<SseEvent> {
    SseReader::new(Cursor::new(wire)).map_while(Result::ok).collect()
}

#[test]
fn events_with_any_text_survive_a_round_trip() {
    let mut rng = Rng::new(81);
    for _ in 0..rounds(5000) {
        let word = |rng: &mut Rng| {
            let len = rng.below(12);
            String::from_utf8_lossy(&rng.bytes(len)).replace(['\r', '\0'], "x")
        };
        let sent = SseEvent {
            event: Some(word(&mut rng).replace('\n', "")).filter(|name| !name.is_empty()),
            data: word(&mut rng),
            id: Some(word(&mut rng).replace('\n', "")),
            retry: Some(rng.next()),
        };
        assert_eq!(events(sent.encode().as_bytes()), [sent]);
    }
}

#[test]
fn damaged_streams_end_without_a_crash() {
    let wire = b"event: message\nid: 7\nretry: 100\ndata: {\"a\":1}\ndata: more\n\n: note\n\ndata: last\n\n";
    let mut rng = Rng::new(82);
    for _ in 0..rounds(20_000) {
        let damaged = mutate(&mut rng, wire, &PIECES);
        let read = events(&damaged);
        assert!(read.iter().map(|event| event.data.len()).sum::<usize>() <= damaged.len() * 3);
        assert!(read.iter().filter_map(|event| event.id.as_ref()).all(|id| !id.contains(['\0', '\n'])));
    }
}

#[test]
fn an_endless_event_stops_at_the_limit() {
    let start = Instant::now();
    for piece in [&b"data: "[..], b"data: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"] {
        let endless = Cursor::new(piece.repeat(MAX_EVENT_BYTES / piece.len() + 2)).chain(std::io::repeat(b'a'));
        let error = SseReader::new(BufReader::new(endless)).next_event().expect_err("an event without an end");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}
