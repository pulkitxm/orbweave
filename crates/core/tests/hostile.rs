#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mutate::{Rng, mutate, rounds};
use orbweave_core::filters::{self, Conversion, Converter, address_filters};
use orbweave_core::history::{History, Query, Visit};
use orbweave_core::store::{SETTINGS_FILE, STATE_FILE, Store};
use orbweave_core::sync::{self, Clock, Document, Entries, Entry, FORMAT, Replica, Shared, Stamp};
use orbweave_core::{Settings, State};
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000_000;
const SOON: Duration = Duration::from_secs(8);

const LINES: &[&str] = &[
    "||ads.example.com^$third-party,script,domain=a.test|~b.a.test",
    "@@||cdn.example.com/lib.js$script,~third-party",
    "|https://example.com/ad*banner|$image,match-case,important",
    "/^https?:\\/\\/[a-z]{3,8}\\.(?:com|net)\\/ad[0-9]+/$xhr",
    "@@||shop.test^$document,elemhide",
    "||example.com^$removeparam=utm_source",
    "||example.com^$csp=script-src 'self'",
    "||example.com/a.js$redirect=noop.js",
    "||example.com^$badfilter",
    "example.com,~www.example.com##.banner[data-ad=\"1\"]:not(.x):has(> a)",
    "shop.*#@#.banner",
    "example.com#?#div:has-text(Sponsored):upward(2)",
    "example.com##+js(set-constant, a.b, 'x, y', \"z\")",
    "example.com#$#hide-if-contains 'ad' div span; abort-on-property-read x",
    "example.com#$#body { overflow: auto !important; }",
    "! comment",
    "[Adblock Plus 2.0]",
];

const PIECES: &[&[u8]] = &[
    b"##",
    b"#@#",
    b"#?#",
    b"#$#",
    b"$$",
    b"$",
    b"||",
    b"@@",
    b"^",
    b"*",
    b"~",
    b",",
    b"|",
    b"\\",
    b"\"",
    b"'",
    b"(",
    b")",
    b"[",
    b"]",
    b"{",
    b"}",
    b":has(",
    b":not(",
    b"{200}",
    b"{0,99999999999999999999}",
    b"(?:a|b|c|d)",
    b".*",
    b"domain=",
    b"\0",
    b"\xff",
    b"\xf0\x9f\x98\x80",
    b"\x1b[2J",
    b"\n",
];

const JSON_PIECES: &[&[u8]] = &[
    b"null",
    b"-9223372036854775808",
    b"9223372036854775807",
    b"18446744073709551615",
    b"1e999",
    b"\"f18446744073709551615\"",
    b"\"\"",
    b"[]",
    b"{}",
    b"[[[[[[[[",
    b"\\ud800",
    b"\\u0000",
    b"\xff",
    b",",
    b"\"",
    b"\n",
];

fn weight(conversion: &Conversion) -> usize {
    let rules = conversion.network.iter().chain(&conversion.cosmetic).flatten();
    let pages = &conversion.pages;
    let listed = [
        &pages.hiding,
        &pages.scripts,
        &pages.neutral,
        &pages.parameters,
        &pages.policies,
        &pages.policies_off,
        &pages.hiding_off,
        &pages.scripts_off,
    ];
    rules.chain(listed.into_iter().flatten()).map(|rule| rule.to_string().len()).sum()
}

fn soon<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let out = work();
    assert!(started.elapsed() < SOON, "{name} took {:?}", started.elapsed());
    out
}

fn convert_soon(lists: &[(&str, String)]) {
    for (name, list) in lists {
        let conversion = soon(name, || filters::convert(list));
        assert!(weight(&conversion) < 512 << 20, "{name}");
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow-hostile-{name}-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn mutated_filter_lists_convert_without_a_crash() {
    let mut rng = Rng::new(21);
    for _ in 0..rounds(1500) {
        let lines: Vec<Vec<u8>> = (0..12)
            .map(|_| {
                let line = *rng.pick(LINES);
                mutate(&mut rng, line.as_bytes(), PIECES)
            })
            .collect();
        let text = String::from_utf8_lossy(&lines.join(&b'\n')).into_owned();
        let conversion = filters::convert(&text);
        assert!(weight(&conversion) < 4 << 20, "{text}");
        for line in text.lines() {
            let _ = address_filters(line);
        }
    }
}

#[test]
fn long_filter_lines_take_time_in_step_with_their_length() {
    let many = |piece: &str, count: usize| piece.repeat(count);
    convert_soon(&[
        ("late marker", format!("{}#a{}", many("a", 200_000), many("##", 100_000))),
        ("dollars", many("$", 300_000)),
        ("options", many("$a,", 100_000)),
        ("quotes", format!("example.com##+js(set,{})", many("\"x,", 100_000))),
        ("commas", format!("example.com##{}", many("a,", 100_000))),
        ("brackets", format!("example.com##{}", many("a()", 100_000))),
        ("open brackets", format!("example.com##{}", many(":not(", 100_000))),
        ("snippets", format!("example.com#$#{}", many("a ' ;", 100_000))),
    ]);
}

#[test]
fn long_site_lists_take_time_in_step_with_their_length() {
    let numbered = |count: usize, make: &dyn Fn(usize) -> String| (0..count).map(make).collect::<String>();
    convert_soon(&[
        (
            "sites",
            format!("||x.test^$domain={}{}", numbered(12_000, &|n| format!("a{n}.test|")), numbered(12_000, &|n| format!("~b{n}.test|"))),
        ),
        ("site pairs", format!("{}{}##.x", numbered(12_000, &|n| format!("a{n}.*,")), numbered(12_000, &|n| format!("~b{n}.test,")))),
        ("steps", format!("{}x.test##{}p", numbered(20_000, &|n| format!("a{n}.test,")), "p:has-text(a),".repeat(20_000))),
    ]);
}

#[test]
fn many_exceptions_for_one_selector_stay_within_the_work_limit() {
    let list: String = (0..20_000).map(|n| format!("a{n}.test,b.test##.x\nc{n}.b.test#@#.x\n")).collect();
    let conversion = filters::convert(&list);
    let worked = conversion.cosmetic.iter().flatten().filter(|rule| rule["action"]["type"] == "css-display-none").count();
    assert!((1..1000).contains(&worked), "{worked}");
    assert!(weight(&conversion) < 512 << 20);
}

#[test]
fn many_exceptions_for_one_script_stay_within_the_work_limit() {
    let list: String = (0..20_000).map(|n| format!("a{n}.test,b.test##+js(nowoif)\nc{n}.b.test#@#+js(nowoif)\n")).collect();
    let conversion = filters::convert(&list);
    let worked = conversion.pages.scripts.len();
    assert!((1..1000).contains(&worked), "{worked}");
    assert!(weight(&conversion) < 512 << 20);
}

#[test]
fn small_filter_lists_do_not_grow_into_huge_ones() {
    let letters: Vec<String> = (0..32).map(|n| format!("{n:02}")).collect();
    let class: String = (0..4000).map(|n| char::from(b'a' + (n % 26) as u8)).collect();
    let wide = format!("/(?:{})[{class}]{{190}}/$script,popup,document,subdocument", letters.join("|"));
    let entities: String = (0..4000).map(|n| format!("a{n}.*|")).collect();
    let pairs = format!("/(?:{})/$script,popup,document,subdocument,domain={entities}", letters.join("|"));
    for (name, list) in [("classes", vec![wide; 40].join("\n")), ("pairs", vec![pairs; 40].join("\n"))] {
        let conversion = soon(name, || filters::convert(&list));
        assert!(weight(&conversion) < 512 << 20, "{name}: {}", weight(&conversion));
    }
}

#[test]
fn a_flood_of_exceptions_is_not_copied_beside_every_rule() {
    let exceptions: String = (0..filters::MAX_RULES_PER_LIST + 10).map(|n| format!("@@||a{n}.test^\n")).collect();
    let blocks: String = (0..40).map(|n| format!("||b{n}.test^\n")).collect();
    let converter = Converter::new(&[&exceptions, &blocks]);
    let lists = converter.convert(&blocks).network;
    assert_eq!(lists.len(), 1);
    assert!(lists[0].len() <= filters::MAX_RULES_PER_LIST);
    let blocked = lists[0].iter().filter(|rule| rule["action"]["type"] == "block").count();
    assert_eq!(blocked, 40);
}

fn sample_state() -> Value {
    let mut state = State::default();
    let space = state.spaces[0].id.clone();
    for n in 0..3 {
        let mut tab = orbweave_core::Tab::new(format!("https://example.com/{n}"));
        tab.id = format!("t{n}");
        state.open_tab(&space, tab, orbweave_core::Section::Today, None, None);
    }
    state.create_folder(&space, "Docs", orbweave_core::Section::Pinned, None);
    state.add_favorite("https://example.com/", "Example", None);
    state.archive_tab("t1", NOW);
    serde_json::to_value(&state).unwrap()
}

fn use_state(mut state: State) {
    for hours in [1, u32::MAX] {
        state.stale_tabs(hours, NOW, &[]);
    }
    state.prune_archive(sync::DAY_MS, NOW);
    state.search_archive("example docs", Some(NOW));
    state.search_reading("example");
    for prefix in ["t", "f", "b", "a", "s", "r"] {
        let id = state.next_short_id(prefix);
        assert_ne!(id, format!("{prefix}0"));
    }
    state.other_windows();
    let ids: Vec<String> = state.all_tabs().into_iter().map(|(_, tab)| tab.id.clone()).collect();
    for id in ids {
        state.location(&id);
        state.activate(&id);
        state.archive_tab(&id, NOW);
    }
}

#[test]
fn damaged_state_and_settings_files_load_and_work() {
    let mut rng = Rng::new(22);
    let dir = scratch("store");
    let store = Store::new(&dir);
    let state = sample_state().to_string().into_bytes();
    let settings = serde_json::to_vec(&Settings::default()).unwrap();
    for _ in 0..rounds(400) {
        std::fs::write(dir.join(STATE_FILE), mutate(&mut rng, &state, JSON_PIECES)).unwrap();
        use_state(store.load_state().into_inner());
        std::fs::write(dir.join(SETTINGS_FILE), mutate(&mut rng, &settings, JSON_PIECES)).unwrap();
        store.load_settings();
        for file in std::fs::read_dir(&dir).unwrap() {
            std::fs::remove_file(file.unwrap().path()).unwrap();
        }
    }
    std::fs::write(dir.join(STATE_FILE), "[".repeat(1_000_000)).unwrap();
    assert!(!store.load_state().into_inner().spaces.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_state_with_extreme_numbers_still_works() {
    let edit = |change: &dyn Fn(&mut Value)| {
        let mut value = sample_state();
        change(&mut value);
        serde_json::from_value::<State>(value).unwrap()
    };
    for extreme in [i64::MIN, i64::MAX] {
        use_state(edit(&|value| value["spaces"][0]["today"][0]["last_active_ms"] = json!(extreme)));
        use_state(edit(&|value| value["archive"][0]["archived_ms"] = json!(extreme)));
    }
    let biggest = edit(&|value| value["spaces"][0]["pinned"][0]["id"] = json!(format!("f{}", u64::MAX)));
    use_state(biggest.clone());
    let mut state = biggest;
    let entries: Entries = [("name", json!("Far")), ("icon", json!(""))]
        .into_iter()
        .map(|(field, value)| (format!("space/s_far/{field}"), entry(value)))
        .chain((0..2).map(|n| {
            let name = format!("Folder {n}");
            (format!("space/s_far/folder/{}", sync::folder_id(None, &name)), entry(json!({ "name": name })))
        }))
        .collect();
    sync::rebuild_state(&mut state, &BTreeMap::new(), &entries, &mut || "t9".into(), &|_| false);
    assert_eq!(state.spaces.iter().find(|space| space.name == "Far").unwrap().pinned.len(), 2);
}

#[test]
fn damaged_history_opens_and_answers() {
    let mut rng = Rng::new(23);
    let dir = scratch("history");
    let line = |url: &str, at: i64| json!({ "url": url, "title": "Docs", "space": "s1", "at_ms": at }).to_string();
    let file =
        [line("https://a.test/", NOW), line("https://a.test/", i64::MIN), line("https://a.test/", i64::MAX), String::new()].join("\n");
    for round in 0..rounds(300) {
        let path = dir.join(format!("history{round}.jsonl"));
        let bytes = if round == 0 { file.clone().into_bytes() } else { mutate(&mut rng, file.as_bytes(), JSON_PIECES) };
        std::fs::write(&path, bytes).unwrap();
        let (mut history, _) = History::open(path);
        history.record(Visit { url: "https://a.test/".into(), title: "Docs".into(), space: "s1".into(), at_ms: NOW }).unwrap();
        for text in ["", "docs", "\u{0}", "\u{130}\u{1f600} a"] {
            let query = Query { text, spaces: None, since_ms: Some(i64::MIN), limit: usize::MAX };
            assert!(history.search(&query, NOW).iter().all(|hit| hit.score.is_finite()));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_search_text_is_answered_soon() {
    let mut history = History::in_memory();
    for n in 0..500 {
        let title = "a".repeat(2000);
        history.record(Visit { url: format!("https://a{n}.test/"), title, space: "s1".into(), at_ms: NOW }).unwrap();
    }
    let text = format!("{}{}", "a ".repeat(200_000), "a".repeat(200_000));
    soon("search", || history.search(&Query { text: &text, ..Query::default() }, NOW));
}

fn entry(value: Value) -> Entry {
    Entry { stamp: Stamp { wall: NOW, count: 0, device: "other".into() }, value: Some(value) }
}

#[test]
fn mutated_sync_files_are_refused_or_absorbed() {
    let mut rng = Rng::new(24);
    let mut entries = Entries::new();
    let url = "https://example.com/";
    entries.insert(format!("favorite/{}", sync::url_id(url)), entry(json!({ "url": url, "title": "Example" })));
    entries.insert("space/s_a/name".into(), entry(json!("Work")));
    entries.insert("space/s_a/same".into(), entry(json!("s_0")));
    entries.insert(format!("space/s_a/pin/{}", sync::url_id(url)), entry(json!({ "url": url, "title": "Pin" })));
    entries.insert("order/spaces".into(), entry(json!(["s_a", "s_a"])));
    entries.insert("setting/general.new_tab_url".into(), entry(json!(url)));
    let heard = [("d2".to_owned(), Clock { wall: NOW, count: 1 })].into();
    let document = Document { format: FORMAT, device: "d1".into(), os: "linux".into(), written_ms: NOW, entries, heard };
    let bytes = document.encode().unwrap();
    let mut absorbed = 0;
    for _ in 0..rounds(3000) {
        let raw = mutate(&mut rng, &bytes, JSON_PIECES);
        let Ok(document) = Document::decode(&raw, "d1", NOW) else { continue };
        absorbed += 1;
        let known: Entries = document
            .entries
            .into_iter()
            .filter(|(key, entry)| sync::known_key(key) && entry.value.as_ref().is_none_or(|value| sync::valid(key, value)))
            .collect();
        let (settings, mut state, mut replica) = (Settings::default(), State::default(), Replica::default());
        let shared = Shared { device: document.device, entries: known, heard: document.heard };
        replica.clashes(&settings, &state, std::slice::from_ref(&shared), "me");
        replica.absorb(&settings, &state, &[shared], NOW, "me");
        sync::rebuild_state(&mut state, &replica.spaces, &replica.entries, &mut || "t9".into(), &|_| false);
        let _ = sync::rebuild_settings(&settings, &replica.spaces, &replica.entries);
        assert!(!state.spaces.is_empty());
    }
    assert!(absorbed > 0);
}

#[test]
fn a_full_sync_file_of_joined_and_deleted_spaces_is_absorbed_soon() {
    let space = |n: usize, field: &str| format!("space/s_{n:05}/{field}");
    let count = sync::MAX_ENTRIES / 2;
    let joined: Entries = (1..count)
        .flat_map(|n| [(space(n, "same"), entry(json!(format!("s_{:05}", n - 1)))), (space(n, "name"), entry(json!(format!("n{n}"))))])
        .collect();
    let deleted: Entries = (0..count)
        .flat_map(|n| {
            let gone = |count| Entry { stamp: Stamp { wall: NOW, count, device: "other".into() }, value: None };
            [(space(n, "name"), gone(0)), (space(n, "icon"), gone(1))]
        })
        .collect();
    for (what, entries) in [("joined Spaces", joined), ("deleted Spaces", deleted)] {
        let file = Shared { device: "other".into(), entries, ..Shared::default() };
        let mut replica = Replica::default();
        soon(what, || {
            replica.clashes(&Settings::default(), &State::default(), std::slice::from_ref(&file), "me");
            replica.absorb(&Settings::default(), &State::default(), &[file], NOW, "me");
        });
    }
}

#[test]
fn a_damaged_sync_clock_starts_again() {
    let mut settings = Settings::default();
    settings.tabs.max_awake_tabs = 9;
    for joined in [false, true] {
        let replica = json!({ "joined": joined, "clock": { "wall": i64::MAX, "count": u32::MAX } });
        let mut replica: Replica = serde_json::from_value(replica).unwrap();
        replica.absorb(&settings, &State::default(), &[], NOW, "me");
        assert!(replica.clock.wall <= NOW + sync::MAX_AHEAD_MS, "{joined}");
    }
}

#[test]
fn a_full_sync_file_is_rebuilt_soon() {
    let mut entries = Entries::new();
    for n in 0..sync::MAX_ENTRIES / 2 {
        let url = format!("https://example.com/{n}");
        entries.insert(format!("favorite/{}", sync::url_id(&url)), entry(json!({ "url": url, "title": "a" })));
    }
    let boost =
        |n: usize| (sync::boost_key(&format!("b{n}")), entry(json!({ "name": format!("b{n}"), "domain": "a.test", "css": "a", "js": "" })));
    entries.extend((0..sync::MAX_ENTRIES / 2).map(boost));
    let mut state = State::default();
    soon("favorites", || sync::rebuild_state(&mut state, &BTreeMap::new(), &entries, &mut || "t9".into(), &|_| false));
    assert_eq!(state.favorites.len(), sync::MAX_ENTRIES / 2);
    let ids: std::collections::HashSet<&String> = state.favorites.iter().map(|favorite| &favorite.id).collect();
    assert_eq!(ids.len(), state.favorites.len());
    let (rebuilt, _) = soon("boosts", || sync::rebuild_settings(&Settings::default(), &BTreeMap::new(), &entries)).unwrap();
    assert_eq!(rebuilt.boosts.len(), sync::MAX_ENTRIES / 2);
}
