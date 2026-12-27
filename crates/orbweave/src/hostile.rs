use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::client::bridge;
use crate::commands::browse::context::Target;
use crate::commands::browse::shortcuts::parse_chord;
use crate::commands::browse::util::parse_duration_ms;
use crate::commands::env::netlog::{self, Filter, NetLog};
use crate::commands::env::{jsonpath, macros, util, yaml};
use crate::commands::page::regex::Regex;
use crate::commands::page::{cards, envelope, interact, totp, vault, waits};
use crate::commands::surfaces::{human, jsonfile};
use crate::mutate::{Rng, mutate, rounds};
use crate::server::parse_hello;

const QUICK: Duration = Duration::from_secs(3);
const JSON_WORDS: [&[u8]; 18] = [
    b"\"",
    b"{",
    b"}",
    b"[[[[[[[[",
    b"]",
    b"null",
    b"-1",
    b"1e999",
    b"9223372036854775807",
    b"-9223372036854775808",
    b"18446744073709551616",
    b"\\ud800",
    b"\0",
    b"\xc3",
    b"\x1b[2J",
    b",",
    b":",
    b"\"k\":\"req\",",
];

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn quickly<R>(what: &str, act: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let out = act();
    assert!(start.elapsed() < QUICK, "{what} took {:?}", start.elapsed());
    out
}

fn page_records() -> Vec<String> {
    let first = json!({ "ow": "env", "k": "req", "id": 1, "doc": "d", "type": "fetch", "method": "GET", "t": 1000,
        "url": "https://a.test/api/items/42?page=2", "headers": [["Cookie", "s=1"]], "body": "x" });
    let mut records = vec![first];
    records.push(json!({ "ow": "env", "k": "res", "id": 1, "doc": "d", "status": 200, "mime": "application/json",
        "headers": [["Set-Cookie", "s=1"]], "size": 120, "t": 1034 }));
    records.push(json!({ "ow": "env", "k": "body", "id": 1, "doc": "d", "shape": { "a": ["string"] }, "body": "{}", "size": 2 }));
    records.push(json!({ "ow": "env", "k": "fail", "id": 1, "doc": "d", "error": "offline", "t": 1110 }));
    records.push(json!({ "ow": "env", "k": "timing", "url": "https://a.test/a.png", "status": 200, "size": 9, "start": 5, "duration": 7 }));
    records.push(json!({ "ow": "env", "k": "menu", "link": "https://a.test/", "linkText": "A", "image": "https://a.test/i.png",
        "selection": "words", "editable": true }));
    records.iter().map(Value::to_string).collect()
}

#[test]
fn damaged_page_records_never_crash_the_network_log() {
    let records = page_records();
    let mut rng = Rng::new(51);
    let mut log = NetLog::default();
    for round in 0..rounds(20_000) {
        let damaged = text(&mutate(&mut rng, records[round % records.len()].as_bytes(), &JSON_WORDS));
        let Ok(record) = serde_json::from_str::<Value>(&damaged) else { continue };
        log.record("t1", "s1", None, &record);
        let target = Target::from_record(&record);
        assert!([&target.link, &target.image].into_iter().flatten().all(|url| url.starts_with("http")));
    }
    let entries = log.query(&Filter::default());
    assert!(!entries.is_empty() && entries.len() <= netlog::LIMIT);
    for entry in &entries {
        let _ = (netlog::line(entry), netlog::summary(entry), netlog::detail(entry), netlog::template(&entry.url));
    }
    let _ = (netlog::har(&entries, "1"), netlog::discover(&entries, None));
}

#[test]
fn forged_times_do_not_overflow_the_network_log() {
    let mut log = NetLog::default();
    let extremes = [json!(i64::MIN), json!(i64::MAX), json!(1e300), json!(-1e300), json!(0)];
    for start in &extremes {
        for end in &extremes {
            for kind in ["res", "fail", "ws"] {
                log.record("t1", "s1", None, &json!({ "k": "req", "id": 1, "url": "https://a.test/", "t": start }));
                log.record("t1", "s1", None, &json!({ "k": kind, "id": 1, "status": 200, "t": end }));
            }
        }
        log.record("t1", "s1", None, &json!({ "k": "timing", "url": "https://a.test/", "start": start, "duration": start }));
    }
    let entries = log.query(&Filter::default());
    assert!(entries.iter().filter_map(|entry| entry.duration_ms).all(|ms| ms >= 0 || ms == i64::MIN));
    let _ = netlog::har(&entries, "1");
}

#[test]
fn a_page_cannot_fill_memory_through_the_network_log() {
    let long = "x".repeat(1 << 20);
    let mut log = NetLog::default();
    for id in 0..300 {
        let headers = json!([[long, long]]);
        log.record(
            "t1",
            "s1",
            None,
            &json!({ "k": "req", "id": id, "doc": long, "url": long, "method": long, "type": long, "headers": headers, "body": long }),
        );
        log.record("t1", "s1", None, &json!({ "k": "body", "id": id, "doc": long, "body": long, "shape": { "a": long } }));
        log.record("t1", "s1", None, &json!({ "k": "fail", "id": id, "doc": long, "error": long }));
        log.record("t1", "s1", None, &json!({ "k": "timing", "url": long, "type": long }));
    }
    let entries = log.query(&Filter::default());
    let held: usize = entries.iter().map(|entry| serde_json::to_string(entry).map_or(0, |text| text.len())).sum();
    assert!(held < 80 << 20, "{held} bytes held in {} entries", entries.len());
    assert!(entries.len() > 20, "{} entries", entries.len());
    let last = entries.iter().rev().find(|entry| entry.source == "page").expect("a page entry");
    assert_eq!(last.request_body.as_deref(), Some(long.as_str()));
}

#[test]
fn status_filters_with_huge_classes_are_refused() {
    assert_eq!(netlog::parse_status("4xx"), Some((400, 499)));
    for filter in ["656xx", "65535xx", "99999xx", "-", ">=", "xx", "1-99999999"] {
        assert_eq!(netlog::parse_status(filter), None, "{filter}");
    }
}

#[test]
fn damaged_macro_files_are_refused_without_a_crash() {
    let sources = [
        "steps:\n  - tool: click\n    locators: [\"css:#a\"]\n  - tool: fill\n    value: |\n      two\n      lines\nname: 'it''s'\n",
        "- tool: extract\n  fields:\n    title: css:h1@text\n  as: pr # note\n- tool: page.info\n-\n  tool: x\n  n: -1.5e3\n",
    ];
    let words: [&[u8]; 16] =
        [b"- ", b"-\n", b": ", b":\n", b"\"", b"'", b"#", b" ", b"\n", b"\t", b"|", b"[", b"{\"a\":", b"---", b"\xc3\xa9", b"\xff\0"];
    let mut rng = Rng::new(52);
    for round in 0..rounds(20_000) {
        let source = text(&mutate(&mut rng, sources[round % 2].as_bytes(), &words));
        if let Ok(value) = yaml::parse(&source) {
            let _ = yaml::to_string(&value);
        }
        let _ = macros::parse_steps(&Value::String(source), Path::new("/nowhere"));
    }
}

#[test]
fn long_macro_files_are_read_in_a_moment() {
    let steps = "- tool: click\n  as: a\n".repeat(60_000);
    let parsed = quickly("steps", || yaml::parse(&steps)).expect("steps");
    assert_eq!(parsed.as_array().map(Vec::len), Some(60_000));
    for piece in ["- a:\n", "a: b\n", "- - - ", "\"", "- \"\\\"", "a:\n- b:\n", "#", "a: |\n b\n"] {
        let _ = quickly(piece, || yaml::parse(&piece.repeat(200_000 / piece.len())));
    }
    let nested: String = (0..1500).map(|depth| format!("{}a:\n", " ".repeat(depth))).collect();
    let _ = quickly("nested", || yaml::parse(&nested));
}

#[test]
fn json_paths_over_nested_data_stay_bounded() {
    let mut value = json!(1);
    for _ in 0..60 {
        value = json!({ "a": value, "b": [1] });
    }
    for path in ["$..a..a..a..a..a..a", "$..a..a..a..a..a..a[*]..a", "$.a.a.a.a"] {
        let _ = quickly(path, || jsonpath::select(&value, path));
    }
    let wide = json!({ "items": vec![json!({ "id": "x".repeat(100) }); 20_000] });
    assert_eq!(quickly("wide", || jsonpath::select(&wide, "$..id")).map(|found| found.len()), Ok(20_000));
    let mut rng = Rng::new(53);
    let words: [&[u8]; 12] =
        [b"..", b"[", b"]", b"*", b"'", b"\"", b"-1", b"$", b"[-9223372036854775808]", b"99999999999999999999", b"\xff", b".a"];
    let document = json!({ "items": [{ "id": 1, "tags": ["a"] }], "meta": { "id": 9 } });
    for _ in 0..rounds(20_000) {
        let _ = jsonpath::prune(&document, &text(&mutate(&mut rng, b"$.items[0]['id']..tags[*]", &words)));
    }
}

#[test]
fn patterns_that_repeat_nothing_do_not_hang() {
    for pattern in
        ["((((((){100}){100}){100}){100}){100}){100}", "(((((|){100}){100}){100}){100}){100}", "((((){0,100}){0,100}){0,100}){0,100}"]
    {
        let _ = quickly(pattern, || Regex::new(pattern, false));
    }
    let regex = Regex::new("(a|b)(){3}c", false).expect("a pattern");
    assert!(regex.is_match("xbc") && !regex.is_match("xb"));
}

#[test]
fn damaged_patterns_are_refused_or_match_without_a_crash() {
    let words: [&[u8]; 18] = [
        b"(",
        b")",
        b"(?:",
        b"[",
        b"[^",
        b"]",
        b"\\",
        b"\\d",
        b"{2,3}",
        b"{100}",
        b"{99999999999}",
        b"*",
        b"+",
        b"|",
        b"^",
        b"$",
        b"a-",
        "\u{130}".as_bytes(),
    ];
    let mut rng = Rng::new(54);
    for round in 0..rounds(4000) {
        let pattern = text(&mutate(&mut rng, b"^(In|Out)box\\s[(a-f\\d]{1,3}.+?$", &words));
        if let Ok(regex) = Regex::new(&pattern, round % 2 == 0) {
            let _ = regex.is_match("Inbox (12) \u{131}\u{df}\n");
        }
    }
    let heavy = Regex::new("(a?){100}(a*)*b", false).expect("a pattern");
    quickly("a long title", || heavy.is_match(&"a".repeat(2000)));
}

#[test]
fn damaged_settings_files_of_other_apps_are_refused_without_a_crash() {
    let source = br#"{ "zeta": 1, "mcpServers": { "a": { "command": "x", "args": [true, null, "a\"b"] } }, "n": -1.5e3 }"#;
    let mut rng = Rng::new(55);
    for _ in 0..rounds(20_000) {
        let Ok(mut parsed) = jsonfile::parse(&text(&mutate(&mut rng, source, &JSON_WORDS))) else { continue };
        let rendered = parsed.render();
        assert_eq!(jsonfile::parse(&rendered).as_ref(), Ok(&parsed));
        if let Some(servers) = parsed.object_mut("mcpServers") {
            servers.insert("orbweave", jsonfile::Json::Bool(true));
        }
    }
    for piece in ["[", "{\"a\":", "[{\"a\":["] {
        assert!(jsonfile::parse(&piece.repeat(200_000)).is_err(), "{piece}");
    }
}

#[test]
fn damaged_words_and_references_are_refused_without_a_crash() {
    let sources = [
        "Cmd+Shift+K",
        "12h",
        "url:https://a.test/*",
        "vault:example.com/password",
        "4111 1111 1111 1111",
        "12/2031",
        "otpauth://totp/Example:ada?secret=GEZDGNBVGY3TQOJQ&digits=6&period=30",
        "text:\"done\"",
    ];
    let words: [&[u8]; 16] = [
        b"+",
        b"++",
        b"\"",
        b"%",
        b"%zz",
        b"&",
        b"=",
        b"/",
        b"99999999999999999999",
        b"-1",
        b"\0",
        b"\xff",
        b"\x1b",
        b"period=0",
        b"digits=99",
        "\u{e9}\u{202e}".as_bytes(),
    ];
    let mut rng = Rng::new(56);
    for round in 0..rounds(40_000) {
        let word = text(&mutate(&mut rng, sources[round % sources.len()].as_bytes(), &words));
        let _ = (parse_chord(&word), parse_duration_ms(&word), util::parse_duration(&word), human::parse_until(&word));
        let _ = (vault::parse_reference(&word), cards::parse_number(&word), cards::parse_expiry(&word), interact::parse_combo(&word));
        let _ = (envelope::parse_settle(Some(&word)), waits::parse_condition(&json!(word)), util::safe_name(&word));
        let _ = (netlog::parse_status(&word), netlog::seq_of(&word), util::glob_match(&word, "https://a.test/x"));
        if let Some(totp) = totp::Totp::parse(&word) {
            for at in [0, 1_700_000_000, u64::MAX] {
                assert!(totp.code_at(at).len() < 20, "{word:?}");
            }
        }
    }
}

#[test]
fn damaged_lines_from_an_agent_are_answered_without_a_crash() {
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        r#"{"jsonrpc":"2.0","method":"orbweave/hello","params":{"client":"cli","agent":"a"}}"#,
        "[1]",
        "\"text\"",
    ];
    let mut rng = Rng::new(57);
    for round in 0..rounds(20_000) {
        let damaged = mutate(&mut rng, lines[round % lines.len()].as_bytes(), &JSON_WORDS);
        let line = text(&damaged);
        let _ = (parse_hello(&damaged), bridge::replayed_initialize(&line));
        if let bridge::Line::Request { id, .. } | bridge::Line::Response { id } = bridge::classify(&line) {
            assert!(serde_json::from_str::<Value>(&bridge::lost_error(&id, "gone")).is_ok());
        }
    }
}
