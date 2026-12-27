#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use mutate::{Rng, mutate, rounds};
#[cfg(not(target_vendor = "apple"))]
use orbweave_sys::crypto;
use orbweave_sys::https::{Url, content_range_start, require_https};
use orbweave_sys::sign::{PUBLIC_KEY_LEN, SIGNATURE_LEN, decode_hex, verify_p256};
use orbweave_sys::{base64, compress, public_suffix};
use std::io::Read;
#[cfg(not(target_vendor = "apple"))]
use std::time::{Duration, Instant};

const PIECES: &[&[u8]] = &[
    b"\0",
    b"\xff\xff\xff\xff",
    b"%00",
    b"://",
    b"//",
    b"@",
    b"[::1]",
    b"]",
    b":99999",
    b":",
    b"\\",
    b"?#",
    b"\r\nHost: x",
    "\u{65e5}".as_bytes(),
    b"\x1b]0;x\x07",
    b"18446744073709551616",
    b"=",
    b" ",
];

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn mutated_addresses_stay_what_they_say() {
    let mut rng = Rng::new(0x0125);
    let seeds: [&[u8]; 3] = [b"https://example.com:8443/a/b?c=d#e", b"https://[2001:db8::1]:443/x", b"https://a.test"];
    let base = Url::parse("https://example.com/a/b?c").unwrap();
    for _ in 0..rounds(20_000) {
        let seed = *rng.pick(&seeds);
        let address = text(mutate(&mut rng, seed, PIECES));
        for url in [Url::parse(&address), base.join(&address)].into_iter().flatten() {
            let shown = url.to_string();
            assert!(!shown.contains(|c: char| c.is_ascii_control() || c == ' '), "{shown:?}");
            assert!(!url.host.is_empty() && !url.host.contains(['/', '@', '?', '#']), "{shown:?}");
            assert_eq!(Url::parse(&shown).unwrap(), url);
        }
        if let Ok(url) = require_https(&address) {
            assert!(url.is_https());
        }
    }
}

#[test]
fn random_base64_and_hex_never_panic_and_stay_small() {
    let mut rng = Rng::new(0xba64);
    for _ in 0..rounds(20_000) {
        let len = rng.below(60);
        let bytes = rng.bytes(len);
        assert_eq!(base64::decode(&base64::encode(&bytes)), Ok(bytes.clone()));
        assert_eq!(base64::decode(&base64::encode_url(&bytes)), Ok(bytes.clone()));
        let damaged = text(mutate(&mut rng, base64::encode(&bytes).as_bytes(), PIECES));
        assert!(base64::decode(&damaged).is_ok_and(|out| out.len() <= damaged.len()) || base64::decode(&damaged).is_err());
        let _ = decode_hex(&damaged);
        let _ = decode_hex(&text(bytes));
    }
}

#[test]
fn hostile_range_headers_are_refused() {
    let mut rng = Rng::new(0x7a9e);
    let pieces: &[&[u8]] = &[b"-", b"/", b"*", b"bytes ", b"18446744073709551616", "\u{65e5}".as_bytes(), b" "];
    for _ in 0..rounds(10_000) {
        let _ = content_range_start(&text(mutate(&mut rng, b"bytes 100-199/200", pieces)));
    }
    assert_eq!(content_range_start("bytes 18446744073709551616-1/2"), None);
    assert_eq!(content_range_start("bytes -1-1/2"), None);
}

#[test]
fn mutated_compressed_data_ends() {
    let mut rng = Rng::new(0x21b);
    let packed = compress::compress(&b"a page of plain words, and more plain words. ".repeat(40)).unwrap();
    for _ in 0..rounds(3_000) {
        if let Ok(out) = compress::decompress(&mutate(&mut rng, &packed, PIECES)) {
            assert!(out.len() < 4 << 20);
        }
    }
}

#[test]
fn a_compressed_flood_is_read_a_little_at_a_time() {
    let packed = compress::compress(&vec![0u8; 64 << 20]).unwrap();
    assert!(packed.len() < 1 << 20);
    let mut head = [0u8; 16];
    let mut decoder = compress::Decoder::new(packed.as_slice()).unwrap();
    decoder.read_exact(&mut head).unwrap();
    assert_eq!(head, [0; 16]);
}

#[cfg(not(target_vendor = "apple"))]
#[test]
fn a_sealed_file_cannot_ask_for_minutes_of_work() {
    let sealed = crypto::seal(b"words", "a password").unwrap();
    assert_eq!(crypto::open(&sealed, "a password").unwrap(), b"words");
    for wanted in [10_000_000u32, u32::MAX, 0] {
        let mut slow = sealed.clone();
        slow[8..12].copy_from_slice(&wanted.to_le_bytes());
        let started = Instant::now();
        assert!(matches!(crypto::open(&slow, "a password"), Err(crypto::CryptoError::Corrupt(_))), "{wanted}");
        assert!(started.elapsed() < Duration::from_secs(1), "{wanted}: {:?}", started.elapsed());
    }
}

#[cfg(not(target_vendor = "apple"))]
#[test]
fn damaged_sealed_files_are_refused() {
    let mut sealed = crypto::seal(b"words", "a password").unwrap();
    sealed[8..12].copy_from_slice(&1u32.to_le_bytes());
    let mut rng = Rng::new(0x5ea1);
    for _ in 0..rounds(2_000) {
        let mut damaged = sealed[..8].to_vec();
        damaged.extend_from_slice(&1u32.to_le_bytes());
        let rest = mutate(&mut rng, &sealed[12..], PIECES);
        damaged.extend_from_slice(&rest);
        assert!(crypto::open(&damaged, "a password").is_err());
    }
}

#[test]
fn random_keys_and_signatures_never_pass() {
    let mut rng = Rng::new(0x9256);
    for _ in 0..rounds(300) {
        let mut key: [u8; PUBLIC_KEY_LEN] = rng.bytes(PUBLIC_KEY_LEN).try_into().unwrap();
        if rng.one_in(2) {
            key[0] = 4;
        }
        let signature: [u8; SIGNATURE_LEN] = match rng.below(3) {
            0 => [0; SIGNATURE_LEN],
            1 => [0xff; SIGNATURE_LEN],
            _ => rng.bytes(SIGNATURE_LEN).try_into().unwrap(),
        };
        assert!(!matches!(verify_p256(&key, b"message", &signature), Ok(true)));
    }
}

#[test]
fn hostile_domains_are_no_trouble_for_the_suffix_list() {
    let mut rng = Rng::new(0xd0a);
    for _ in 0..rounds(3_000) {
        let _ = public_suffix::is_public_suffix(&text(mutate(&mut rng, b"www.example.co.uk", PIECES)));
    }
    let _ = public_suffix::is_public_suffix(&"a.".repeat(100_000));
}
