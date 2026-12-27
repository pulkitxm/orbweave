#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use std::time::{Duration, Instant};

use mutate::{Rng, mutate, rounds};
use orbweave_engine::response::{ConsoleResult, FormsResult, SnapshotResult, mark_of, parse_reply, parse_value};
use serde_json::Value;

const REPLIES: [&str; 4] = [
    r#"{"ok":true,"value":{"text":"- button \"Go \ud83d\ude00\" [ref=e1]","refs":3,"mark":[3,1]}}"#,
    r#"{"ok":false,"error":{"code":"covered","message":"covered by e40","hint":"scroll"}}"#,
    r#"{"ok":true,"value":{"entries":[{"level":"log","message":"\udc00 lone","repeat":2,"time":17}],"cleared":true}}"#,
    r#"{"ok":true,"value":{"forms":[{"name":"login","fields":[{"ref":"e1","type":"email","required":true}]}],"mark":[1,2]}}"#,
];

const WORDS: [&[u8]; 16] = [
    b"\\",
    b"\\u",
    b"\\ud83d",
    b"\\udc00",
    b"\\\\ud800",
    b"\"mark\":[",
    b"]}",
    b"[[[[[[[[",
    b"{\"a\":",
    b"-1",
    b"1e999",
    b"18446744073709551616",
    b"null",
    b"\0",
    b"\xff",
    "\u{202e}é".as_bytes(),
];

#[test]
fn damaged_replies_from_a_page_are_refused_without_a_crash() {
    let mut rng = Rng::new(71);
    for round in 0..rounds(40_000) {
        let damaged = mutate(&mut rng, REPLIES[round % REPLIES.len()].as_bytes(), &WORDS);
        let raw = String::from_utf8_lossy(&damaged);
        let _ = (mark_of(&raw), parse_reply::<SnapshotResult>(&raw), parse_reply::<ConsoleResult>(&raw), parse_reply::<FormsResult>(&raw));
        if let (Ok(_), Ok(reply)) = (parse_value(&raw), serde_json::from_str::<Value>(&raw)) {
            assert_eq!(reply["ok"], true, "{raw}");
        }
    }
}

#[test]
fn long_and_deep_replies_are_read_in_a_moment() {
    let start = Instant::now();
    for piece in ["\\ud800", "\\", "\"mark\":[", "[", "{\"a\":", "é"] {
        let long = piece.repeat(2_000_000 / piece.len());
        for raw in [format!("{{\"ok\":true,\"value\":\"{long}\"}}"), format!("{{\"ok\":true,\"value\":{long}"), long] {
            let _ = (parse_value(&raw), mark_of(&raw));
        }
    }
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}
