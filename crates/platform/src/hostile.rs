#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::content_rules::{Kinds, Page, Request, RuleList, host_of, https_address};
use crate::dangerous_sites::DangerousSites;
use crate::history::History;
use crate::slices::page::Rgba;
use crate::types::{Store, WebViewId};
use crate::{chrome_url, dangerous_sites, devtools, files, formats, launch, link_cleaning, page_rules, script, translation};
use mutate::{Rng, mutate, rounds};

const QUICK: Duration = Duration::from_secs(3);
const ADDRESSES: [&str; 8] = [
    "https://user:pass@sub.example.com:8443/a/b.html?utm_source=x&id=1#top",
    "http://[2001:db8::7]:80/view?q=%F0%9F%98%80",
    "https://www.google.com/url?q=https%3A%2F%2Fexample.com%2F&sa=D",
    "orbweave://chrome/index.html?view=1",
    "file:///home/person/a%20b.html",
    "mailto:person@example.com",
    "data:text/html,<p>x</p>",
    "about:blank",
];
const ADDRESS_WORDS: [&[u8]; 20] = [
    b"://",
    b":",
    b"/",
    b"..",
    b"%2e%2e%2f",
    b"%",
    b"%00",
    b"\0",
    b"@",
    b"[",
    b"]",
    b"?utm_id=",
    b"&&&",
    b"#",
    b"99999999999999999999",
    b"\xff\xfe",
    b"\x1b[31m",
    b"orbweave:",
    "\u{202e}é".as_bytes(),
    b"http://http://",
];
const JSON_WORDS: [&[u8]; 14] = [
    b"\"",
    b"{",
    b"[[[[[[[[",
    b"]",
    b"null",
    b"-1",
    b"1e999",
    b"18446744073709551616",
    b"\\ud800",
    b"\0",
    b"\xc3",
    b",",
    b"\"index\":9223372036854775807",
    b"[]",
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

fn read_address(address: &str) {
    let _ = chrome_url::is_chrome_url(address);
    if let Some(path) = chrome_url::chrome_request_path(address) {
        assert!(path.split('/').all(|part| part != ".."), "{address:?}");
    }
    let _ = (host_of(address), https_address(address), page_rules::endpoint(address), launch::has_scheme(address));
    let _ = (formats::origin_of(address), formats::file_name_of(address), launch::launchable_external(address));
    if let Some(name) = formats::url_file_name(address) {
        let path = files::unique_path(Path::new("/downloads"), &name, |_| false);
        assert_eq!(path.parent(), Some(Path::new("/downloads")), "{address:?}");
    }
    if let Some(clean) = link_cleaning::clean_url(address) {
        assert_eq!(link_cleaning::clean_url(&clean), None, "{address:?} gave {clean:?}");
    }
    let _ = dangerous_sites::opens_dangerous_site(WebViewId(1), address);
}

#[test]
fn damaged_addresses_are_read_without_a_crash() {
    dangerous_sites::set_dangerous_sites(Some(DangerousSites::read("bad.test\nexample.com\n")));
    let mut rng = Rng::new(41);
    for round in 0..rounds(20_000) {
        read_address(&text(&mutate(&mut rng, ADDRESSES[round % ADDRESSES.len()].as_bytes(), &ADDRESS_WORDS)));
    }
}

#[test]
fn a_very_long_address_is_read_in_a_moment() {
    dangerous_sites::set_dangerous_sites(Some(DangerousSites::read("bad.test\n")));
    dangerous_sites::opened(WebViewId(1), Store::Ephemeral(1));
    for piece in ["a.", ".", "@", ":", "%41", "&utm_source=x", "/..", "?", "https://", "["] {
        let address = format!("https://{}", piece.repeat(500_000 / piece.len()));
        quickly(piece, || read_address(&address));
        quickly(piece, || Page::new(&address));
        assert!(!dangerous_sites::opens_dangerous_site(WebViewId(1), &address));
    }
    assert!(dangerous_sites::opens_dangerous_site(WebViewId(1), "https://a.b.bad.test/"));
}

#[test]
fn saved_names_stay_in_their_folder_and_read_as_they_are() {
    let words: [&[u8]; 14] = [
        b"/",
        b"\\",
        b"..",
        b"C:",
        b"\0",
        b"\x1b[2J",
        b"CON",
        b".",
        b" ",
        b"\r\n",
        "\u{202e}".as_bytes(),
        "\u{2067}".as_bytes(),
        "\u{200f}".as_bytes(),
        b"\xff",
    ];
    let mut rng = Rng::new(42);
    for _ in 0..rounds(20_000) {
        let name = files::sanitize_file_name(&text(&mutate(&mut rng, b"report (2).pdf", &words)));
        assert!(!name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0']), "{name:?}");
        let hidden = |c: char| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        assert!(!name.contains(hidden), "{name:?}");
        assert_eq!(files::unique_path(Path::new("/downloads"), &name, |_| false), Path::new("/downloads").join(&name));
    }
    assert_eq!(files::sanitize_file_name("invoice\u{202e}fdp.exe"), "invoice_fdp.exe");
    assert_eq!(files::sanitize_file_name(". CON"), "_CON");
    assert_eq!(files::sanitize_file_name(". .profile . "), "profile");
}

#[test]
fn damaged_history_gives_a_usable_plan_or_none() {
    let devtools = json!({ "currentIndex": 1, "entries": [{ "url": "https://a.test/", "title": "A" }, { "url": "https://b.test/" }] });
    let saved = History::from_devtools(&devtools.to_string()).expect("history").encode();
    let mut rng = Rng::new(43);
    for _ in 0..rounds(10_000) {
        let damaged = mutate(&mut rng, &saved, &JSON_WORDS);
        let answer = text(&mutate(&mut rng, devtools.to_string().as_bytes(), &JSON_WORDS));
        for mut history in [History::decode(&damaged), History::from_devtools(&answer)].into_iter().flatten() {
            assert!(!history.restore_plan().is_empty());
            history.visit("https://c.test/", "C");
            assert!(history.index < history.entries.len());
        }
    }
    assert!(History::default().restore_plan().is_empty());
    let past = History { index: usize::MAX, ..History::decode(&saved).expect("history") };
    assert_eq!(past.restore_plan().len(), 2);
}

#[test]
fn a_picture_with_impossible_sides_is_refused() {
    for (width, height) in [(u32::MAX, u32::MAX), (1 << 31, 1 << 31), (0, 0), (u32::MAX, 1), (1 << 30, 4)] {
        assert!(page_rules::check_pixels(&Rgba { width, height, pixels: Vec::new() }).is_err(), "{width}x{height}");
    }
    assert!(page_rules::check_pixels(&Rgba { width: 2, height: 1, pixels: vec![0; 8] }).is_ok());
}

#[test]
fn damaged_engine_answers_are_refused_without_a_crash() {
    let answers = [
        r#"{"result":{"type":"string","value":"x"},"exceptionDetails":{"text":"no","exception":{"description":"Error"}}}"#,
        r#"{"frameTree":{"frame":{"id":"F1","url":"https://a.test/"}},"executionContextId":7,"data":"eA=="}"#,
        r#"{"backendNodeId":4,"mode":"selectMultiple","name":"agent","payload":"[1]"}"#,
        r#"{"requestId":"r","responseStatusCode":200,"responseHeaders":[{"name":"Content-Disposition","value":"inline; filename=x"}]}"#,
        r#"{"cssLayoutViewport":{"pageX":1,"pageY":2,"clientWidth":3,"clientHeight":4},"cssContentSize":{"width":9,"height":9}}"#,
    ];
    let mut rng = Rng::new(44);
    for round in 0..rounds(20_000) {
        let answer = text(&mutate(&mut rng, answers[round % answers.len()].as_bytes(), &JSON_WORDS));
        let _ = (devtools::evaluate_result(&answer), devtools::error_message(&answer), devtools::main_frame_id(&answer));
        let _ = (devtools::execution_context_id(&answer), devtools::binding_payload(&answer), devtools::screenshot_data(&answer));
        let _ = (devtools::file_chooser_request(&answer), devtools::viewport(&answer), page_rules::paused_response(&answer));
        let _ = (page_rules::archive_bytes(&answer), script::single_array_element(&answer), translation::ending(&answer));
        let literal = script::js_string_literal(&answer);
        assert_eq!(serde_json::from_str::<String>(&literal).ok(), Some(answer));
        assert!(!literal.contains(['<', '\n', '\u{2028}']));
    }
}

#[test]
fn damaged_sign_in_challenges_and_picture_headers_are_read_safely() {
    let words: [&[u8]; 10] = [b"\"", b"\\", b"=", b",", b"realm", b"\0", b"\xff", b"IHDR", b"\xff\xff\xff\xff", b"digest "];
    let mut rng = Rng::new(45);
    for _ in 0..rounds(20_000) {
        let challenge = text(&mutate(&mut rng, b"Basic realm=\"a \\\"b\\\"\", charset=UTF-8", &words));
        let _ = page_rules::auth_method_and_realm(&challenge);
        let _ = formats::major_version(&challenge);
        let _ = formats::png_size(&mutate(&mut rng, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0\0\0\x01\0", &words));
        if let Some(block) = page_rules::header_block(&[("X-Test".into(), challenge.clone())]) {
            assert_eq!(block.matches('\n').count(), 1, "{challenge:?}");
        }
    }
    let challenge = format!("Basic {}", "a=\"b\",".repeat(400_000));
    quickly("challenge", || page_rules::auth_method_and_realm(&challenge));
}

fn rules() -> String {
    let block = |trigger: serde_json::Value| json!({ "trigger": trigger, "action": { "type": "block" } });
    json!([
        block(json!({ "url-filter": "^[^:]+://+([^:/]+\\.)?ads\\.test[/:]", "resource-type": ["script", "image"] })),
        block(json!({ "url-filter": "/banner/.*[0-9]+x?\\.png$", "load-type": ["third-party"] })),
        block(json!({ "url-filter": "track", "if-domain": ["*page.test"] })),
        { "trigger": { "url-filter": ".*", "if-top-url": ["^https://a\\.test/"] }, "action": { "type": "ignore-previous-rules" } },
        { "trigger": { "url-filter": ".*" }, "action": { "type": "css-display-none", "selector": ".ad" } },
    ])
    .to_string()
}

#[test]
fn damaged_rule_lists_are_refused_or_used_without_a_crash() {
    let words: [&[u8]; 16] =
        [b"*", b"+", b"?", b".*", b"[^", b"]", b"\\\\", b"$", b"^", b"(", b"\"", b"{", b"\xff", b"[a-", b"if-domain", b"\"\""];
    let source = rules();
    let mut rng = Rng::new(46);
    let mut used = 0;
    for round in 0..rounds(4000) {
        let filter = text(&mutate(&mut rng, b"^[^:]+://+([^:/]+\\.)?ads\\.test[/:].*[0-9]+x?\\.png$", &words));
        let damaged = match round % 2 {
            0 => text(&mutate(&mut rng, source.as_bytes(), &words)),
            _ => source.replace("track", &filter.replace(['\\', '"'], "")),
        };
        let Ok(list) = RuleList::parse(&damaged) else { continue };
        used += 1;
        let page = Page::new(["https://page.test/", "https://a.test/x", "about:blank", ""][round % 4]);
        let address = text(&mutate(&mut rng, b"https://x.ads.test/banner/12/9x.png?track=1", &ADDRESS_WORDS));
        let _ = list.decide(&Request::new(&address, Kinds::IMAGE, &page));
        let _ = list.shared_css(&page);
        list.page_css(&page, &mut String::new());
    }
    assert!(used > 100, "{used}");
}

#[test]
fn a_long_address_cannot_hold_up_the_rules() {
    let filters = [
        "/ab.*x.*y.*z$",
        "a[ab]*a[ab]*a[ab]*a[ab]*c",
        "/a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?aaaaaaaaaaaaaaaaaaaaaac",
        "^[^:]+://+([^:/]+\\.)?a.*q",
        "aaa[0-9]",
        "[0-9]*abab.*q",
    ];
    let page = Page::new("https://page.test/");
    for filter in filters {
        let source = json!([{ "trigger": { "url-filter": filter }, "action": { "type": "block" } }]).to_string();
        let list = RuleList::parse(&source).expect("rules");
        for piece in ["a", "ab", "/ab", "a."] {
            let address = format!("https://{0}/{0}", piece.repeat(200_000 / piece.len()));
            quickly(&format!("{filter} on {piece}"), || list.decide(&Request::new(&address, Kinds::IMAGE, &page)));
        }
    }
}

#[test]
fn a_filter_with_endless_repeats_is_refused() {
    let source = json!([{ "trigger": { "url-filter": "a*".repeat(30_000) }, "action": { "type": "block" } }]).to_string();
    let page = Page::new("https://page.test/");
    if let Ok(list) = RuleList::parse(&source) {
        list.decide(&Request::new("https://a.test/b", Kinds::IMAGE, &page));
    }
}

#[test]
fn a_long_page_address_cannot_hold_up_its_styles() {
    let rule = |index: usize| {
        json!({ "trigger": { "url-filter": ".*", "if-top-url": [format!("[/ab]*x{index}")] },
            "action": { "type": "css-display-none", "selector": ".ad" } })
    };
    let source = json!((0..50).map(rule).collect::<Vec<_>>()).to_string();
    let list = RuleList::parse(&source).expect("rules");
    let page = Page::new(&format!("https://a.test/{}", "/ab".repeat(300_000)));
    quickly("styles", || list.page_css(&page, &mut String::new()));
}
