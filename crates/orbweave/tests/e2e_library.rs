mod browse;
mod support;

use std::collections::BTreeSet;
use std::path::Path;

use browse::{Session, eventually, ids};
use orbweave_core::State;
use orbweave_core::reading::SavedPage;
use orbweave_core::state::ArchivedTab;
use orbweave_core::store::Store;
use serde_json::{Value, json};

const ENTRIES: i64 = 5000;
const PAGE: usize = 500;
const LISTS: [(&str, &str, &str); 2] = [("reading", "reading.list", "item"), ("archive", "archive.search", "entry")];

fn seed(data: &Path) {
    let newest = orbweave_sys::now_ms();
    let mut state = State::default();
    let space = state.active_space.clone();
    for at in (1..=ENTRIES).rev() {
        let (url, title, when) = (format!("https://example.com/{at}"), format!("Entry number{at}"), newest - at * 1000);
        let tab = ArchivedTab {
            id: format!("a{at}"),
            url: url.clone(),
            title: title.clone(),
            space_id: space.clone(),
            archived_ms: when,
            favicon: None,
        };
        state.archive.push(tab);
        let page = SavedPage { id: format!("r{at}"), url, title, added_ms: when, read_ms: (at % 2 == 0).then_some(when) };
        state.space_mut(&space).expect("the Space").reading.push(page);
    }
    Store::new(data).save_state(&state).expect("seed the state");
}

fn in_page(session: &Session, tab: &str, js: &str) -> Value {
    session
        .call("evaluate", json!({ "tab": tab, "js": js, "world": "page", "maxBytes": 1_048_576 }))
        .map(|reply| reply["value"].clone())
        .unwrap_or_default()
}

fn shows(session: &Session, tab: &str, what: &str, js: &str) {
    eventually(what, || (in_page(session, tab, js) == json!(true)).then_some(()));
}

fn press(session: &Session, tab: &str, button: &str) {
    let label = json!(format!("[aria-label=\"{button}\"]"));
    in_page(session, tab, &format!("const button = document.querySelector({label}); button.focus(); button.click(); return true;"));
}

#[test]
fn saved_and_archived_lists_are_read_page_by_page() {
    let session = Session::launch_seeded(seed);
    for (_, command, id) in LISTS {
        let page = |offset: usize, query: &str| {
            ids(&session.ok(command, json!({ "query": query, "limit": PAGE, "offset": offset })), "entries", id)
        };
        let all: Vec<String> = (0..ENTRIES as usize).step_by(PAGE).flat_map(|offset| page(offset, "")).collect();
        assert_eq!(all.len(), ENTRIES as usize, "{command}");
        assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), all.len(), "{command} repeats an entry");
        assert_eq!(page(ENTRIES as usize, ""), Vec::<String>::new(), "{command}");
        assert_eq!(page(1, "")[0], all[1], "{command}");
        assert_eq!(page(0, "entry number4998").len(), 1, "{command} searches every entry");
        let found: Vec<usize> = [0, PAGE, 2 * PAGE].map(|offset| page(offset, "number4").len()).into();
        assert_eq!(found, [500, 500, 111], "{command} pages through a search");
    }
}

#[test]
fn the_library_scrolls_through_every_saved_and_archived_entry() {
    let session = Session::launch_seeded(seed);
    for (pane, _, _) in LISTS {
        let tab = session.open(&format!("orbweave://library#{pane}"));
        shows(&session, &tab, "the first page", "document.querySelectorAll('.item').length > 0");
        let first = in_page(&session, &tab, "OrbLibraryPage.view.log.count");
        assert!(first.as_i64().is_some_and(|count| count < ENTRIES), "{pane} loaded everything at once");
        shows(
            &session,
            &tab,
            "the end of the list",
            &format!("scrollTo(0, document.documentElement.scrollHeight); return OrbLibraryPage.view.log.count === {ENTRIES};"),
        );
        shows(
            &session,
            &tab,
            "the last entry",
            "scrollTo(0, 1e9); return !!document.querySelector('[aria-posinset=\"5000\"][aria-setsize=\"5000\"]');",
        );
        let drawn = in_page(&session, &tab, "document.querySelectorAll('.item').length");
        assert!(drawn.as_i64().is_some_and(|rows| rows < 500), "{pane} keeps {drawn} rows in the page");

        let last = "Entry number5000";
        press(&session, &tab, &if pane == "reading" { format!("Remove {last} from the reading list") } else { format!("Restore {last}") });
        shows(&session, &tab, "the entry to go", &format!("OrbLibraryPage.view.log.count === {}", ENTRIES - 1));
        let place =
            in_page(&session, &tab, "[scrollY > innerHeight * 50, document.activeElement.closest('.item')?.getAttribute('aria-posinset')]");
        assert_eq!(place, json!([true, "4999"]), "{pane} keeps its place");

        in_page(
            &session,
            &tab,
            "const field = document.querySelector('input[type=search]'); field.value = 'number4321'; field.dispatchEvent(new Event('input')); return 1;",
        );
        shows(
            &session,
            &tab,
            "the entry deep in the list",
            "[...document.querySelectorAll('.item-title')].map((title) => title.textContent).join() === 'Entry number4321'",
        );
    }
}

#[test]
fn marking_a_page_read_moves_it_without_losing_others() {
    let session = Session::launch_seeded(seed);
    let tab = session.open("orbweave://library#reading");
    shows(&session, &tab, "the first page", "!!document.querySelector('.item')");
    press(&session, &tab, "Mark read: Entry number3");
    shows(
        &session,
        &tab,
        "the next page to lead",
        "![...document.querySelectorAll('.item-title')].some((title) => title.textContent === 'Entry number3')",
    );
    shows(
        &session,
        &tab,
        "every entry",
        &format!("scrollTo(0, document.documentElement.scrollHeight); return OrbLibraryPage.view.log.count === {ENTRIES};"),
    );
    let order = "OrbLibraryPage.allBlocks(OrbLibraryPage.view.log).flatMap((block) => block.entries).map((entry) => entry.item)";
    let shown: Vec<String> = serde_json::from_value(in_page(&session, &tab, order)).expect("the order");
    let stored: Vec<String> = (0..ENTRIES as usize)
        .step_by(PAGE)
        .flat_map(|offset| ids(&session.ok("reading.list", json!({ "limit": PAGE, "offset": offset })), "entries", "item"))
        .collect();
    assert_eq!(shown, stored);
}

#[test]
fn a_removed_visit_leaves_the_rest_of_the_day_counted_right() {
    let session = Session::launch_seeded(|data| {
        let noon = 1_735_732_800_000_i64;
        let state = State::default();
        let space = state.active_space.clone();
        Store::new(data).save_state(&state).expect("seed the state");
        let line = |at: i64| json!({ "url": format!("https://example.com/{at}"), "title": format!("Visit {at}"), "space": space, "at_ms": noon - at * 1000 });
        let lines: Vec<String> = (0..120).rev().map(|at| line(at).to_string()).collect();
        std::fs::write(data.join("history.jsonl"), lines.join("\n") + "\n").expect("seed the history");
    });
    let tab = session.open("orbweave://library#history");
    let miscounted = "const all = OrbLibraryPage.allBlocks(OrbLibraryPage.view.log).flatMap((block) => block.entries); \
        return [...document.querySelectorAll('.item')].filter((item) => { const at = all.findIndex((entry) => OrbLibraryPage.view.log.source.key(entry) === item.dataset.key); \
        return item.getAttribute('aria-posinset') !== String(at + 1) || item.getAttribute('aria-setsize') !== String(all.length); }).length;";
    shows(&session, &tab, "the history", "scrollTo(0, 1e9); return OrbLibraryPage.view.log.count === 120;");
    shows(&session, &tab, "the last visit", "scrollTo(0, 1e9); return !!document.querySelector('[aria-posinset=\"120\"]');");
    shows(&session, &tab, "the first visit", "scrollTo(0, 0); return !!document.querySelector('[aria-posinset=\"1\"]');");
    assert_eq!(in_page(&session, &tab, miscounted), json!(0));
    press(&session, &tab, "Remove Visit 3 from history");
    shows(&session, &tab, "the visit to go", "return OrbLibraryPage.view.log.count === 119;");
    assert_eq!(in_page(&session, &tab, miscounted), json!(0));
}

#[test]
fn restoring_a_second_tab_is_announced_like_the_first() {
    let session = Session::launch_seeded(seed);
    let tab = session.open("orbweave://library#archive");
    for round in 1..=2 {
        shows(&session, &tab, "the archive", "return !!document.querySelector('.item .btn');");
        in_page(
            &session,
            &tab,
            "window.said = 0; const status = [...document.querySelectorAll('[aria-live], [role=status]')]; for (const node of status) new MutationObserver(() => { if (node.textContent === 'Tab restored') window.said += 1; }).observe(node, { childList: true }); document.querySelector('.item .btn').click(); return true;",
        );
        shows(&session, &tab, &format!("restore {round} to be announced"), "return window.said > 0;");
    }
}
