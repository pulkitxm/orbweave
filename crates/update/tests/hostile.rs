mod common;
#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use common::{test_keys, vector};
use mutate::{Rng, mutate, rounds};
use orbweave_update::apply::{Start, Transaction, judge_start};
use orbweave_update::manifest::{Kind, MAX_ARTIFACT_BYTES, canonical, is_release_download, parse_payload, verify};
use orbweave_update::schedule::retry_after_secs;
use orbweave_update::state::Persisted;
use orbweave_update::time::Timestamp;
use orbweave_update::version::Version;
use std::collections::BTreeMap;

const PIECES: &[&[u8]] = &[
    b"\0",
    b"\xff",
    b"[[[[",
    b"{\"a\":",
    b"18446744073709551616",
    b"-1",
    b"1e400",
    b"null",
    b"\"build\":1,",
    b"\"size\":99999999999,",
    b"../",
    b"\\u0000",
    b"\\ud800",
    b"9999-12-31T23:59:59Z",
    "\u{65e5}".as_bytes(),
];

fn payload() -> Vec<u8> {
    verify(&vector("valid.json"), &test_keys()).unwrap().payload_bytes
}

#[test]
fn a_mutated_manifest_only_passes_with_the_signed_bytes() {
    let signed = payload();
    let envelope = vector("valid.json");
    let mut rng = Rng::new(0x51f);
    for _ in 0..rounds(2_000) {
        if let Ok(verified) = verify(&mutate(&mut rng, &envelope, PIECES), &test_keys()) {
            assert_eq!(verified.payload_bytes, signed);
        }
    }
}

#[test]
fn a_mutated_payload_keeps_every_limit() {
    let signed = payload();
    let mut rng = Rng::new(0xfa1);
    let mut read = 0;
    for _ in 0..rounds(5_000) {
        let Ok(payload) = parse_payload(&mutate(&mut rng, &signed, PIECES)) else { continue };
        read += 1;
        assert!(payload.rollout_percent <= 100 && payload.issued_at < payload.expires_at);
        for artifact in &payload.artifacts {
            assert!(is_release_download(&artifact.url) && (1..=MAX_ARTIFACT_BYTES).contains(&artifact.size), "{artifact:?}");
        }
        assert!(canonical(&serde_json::to_value(&payload).unwrap()).is_ok());
    }
    assert!(read > 0);
}

#[test]
fn release_addresses_cannot_leave_the_release_folder() {
    let good = "https://github.com/pulkitxm/orbweave/releases/download/v1/orbweave.zip";
    assert!(is_release_download(good));
    let mut rng = Rng::new(0x4e1);
    let pieces: &[&[u8]] = &[b"/", b"..", b"%2e%2e", b"@", b"?", b"#", b"\\", b"\r\n", b"\0", "\u{65e5}".as_bytes()];
    for _ in 0..rounds(10_000) {
        let address = String::from_utf8_lossy(&mutate(&mut rng, good.as_bytes(), pieces)).into_owned();
        if is_release_download(&address) {
            let rest = &address["https://github.com/pulkitxm/orbweave/releases/download/".len()..];
            assert!(!rest.contains(['%', '@', '?', '#', '\\', '\r', '\n', '\0']) && !rest.split('/').any(|part| part.starts_with('.')));
        }
    }
}

#[test]
fn hostile_versions_and_dates_never_panic() {
    let mut rng = Rng::new(0x7e5);
    let pieces: &[&[u8]] = &["\u{65e5}".as_bytes(), b".", b"-", b"+", b"99999999999999999999", b"0", b"GMT", b"\0", b" "];
    for _ in 0..rounds(10_000) {
        let version = String::from_utf8_lossy(&mutate(&mut rng, b"1.20.3-beta.4+build.5", pieces)).into_owned();
        if let Some(parsed) = Version::parse(&version) {
            assert_eq!(Version::parse(&parsed.to_string()), Some(parsed));
        }
        let stamp = String::from_utf8_lossy(&mutate(&mut rng, b"2026-02-28T23:59:59Z", pieces)).into_owned();
        if let Some(parsed) = Timestamp::parse(&stamp) {
            assert_eq!(parsed.to_string(), stamp);
        }
        for now in [0, 1_767_225_600] {
            let _ = retry_after_secs(&String::from_utf8_lossy(&mutate(&mut rng, b"Sun, 06 Nov 1994 08:49:37 GMT", pieces)), now);
        }
    }
}

#[test]
fn damaged_update_state_is_read_or_refused() {
    let state = br#"{"schema":1,"settings":{"channel":"stable","automatic":true},"bucket":7,"channels":{"stable":{"highest_build":3}},"failures":4294967295,"blocked_builds":[1,2],"staged":null}"#;
    let mut rng = Rng::new(0x57a);
    for _ in 0..rounds(5_000) {
        let _ = serde_json::from_slice::<Persisted>(&mutate(&mut rng, state, PIECES));
    }
}

#[test]
fn a_damaged_launch_count_still_rolls_back() {
    let transaction = Transaction {
        from_build: 1,
        from_version: "0.1.0".into(),
        to_build: 2,
        to_version: "0.2.0".into(),
        layout: Kind::Bin,
        installed_path: "/a".into(),
        staging_path: "/b".into(),
        previous_path: "/c".into(),
        started_at: Timestamp(0),
        launches: u32::MAX,
        running: BTreeMap::new(),
        healthy: false,
        asked: false,
    };
    assert!(matches!(judge_start(Some(transaction), 2), Start::RollBack(_)));
}
