mod browse;
mod support;

use std::collections::BTreeSet;
use std::path::Path;

use browse::{Session, eventually};
use orbweave::browser::tabs::CHROME_PAGES;
use orbweave_core::State;
use orbweave_core::state::ArchivedTab;
use orbweave_core::store::Store;
use serde_json::{Value, json};

const REFUSED_SITE: &str = "http://phish.test/";
const OWN_WARNING: bool = cfg!(not(target_os = "macos"));

fn seed(data: &Path) {
    let filters = data.join("filters");
    std::fs::create_dir_all(&filters).expect("filters folder");
    std::fs::write(filters.join("phishing.txt"), "phish.test\n").expect("list");
    let now = orbweave_sys::now_ms();
    let mut state = State::default();
    let space = state.active_space.clone();
    for at in 1..=3 {
        let (url, title) = (format!("https://example.com/{at}"), format!("Page {at}"));
        let saved = state.save_page(&space, &url, &title, now - at * 60_000).expect("a saved page");
        state.mark_saved_page(&saved.id, (at == 1).then_some(now));
        state.add_favorite(&url, &title, None);
        state.archive.push(ArchivedTab {
            id: format!("a{at}"),
            url,
            title,
            space_id: space.clone(),
            archived_ms: now - at * 60_000,
            favicon: None,
        });
    }
    Store::new(data).save_state(&state).expect("seed the state");
    let visit = json!({ "url": "https://example.com/1", "title": "Page 1", "space": space, "at_ms": now });
    std::fs::write(data.join("history.jsonl"), format!("{visit}\n")).expect("seed the history");
}

fn in_page(session: &Session, tab: &str, js: &str) -> Value {
    session.call("evaluate", json!({ "tab": tab, "js": js, "world": "page" })).map(|reply| reply["value"].clone()).unwrap_or_default()
}

fn places() -> Vec<String> {
    let sections: Vec<Value> = serde_json::from_str(orbweave_ui::settings_fields()).expect("settings-fields.js holds JSON");
    let settings = sections.iter().map(|section| format!("settings#{}", section["id"].as_str().expect("a section id")));
    let library = ["history", "downloads", "reading", "archive"].map(|pane| format!("library#{pane}"));
    let rest = CHROME_PAGES.iter().map(|(name, _)| (*name).to_owned()).filter(|name| name != "settings" && name != "library");
    settings.chain(library).chain(rest).collect()
}

fn audit(session: &Session, tab: &str, place: &str, look: &str, wrong: &mut BTreeSet<String>) {
    let report = session.ok("a11y.audit", json!({ "tab": tab }));
    for violation in report["violations"].as_array().expect("a list of violations") {
        let refs = violation["refs"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let nodes: Vec<String> = refs.map(|target| session.ok("html", json!({ "tab": tab, "target": target })).to_string()).collect();
        wrong.insert(format!("{place} in {look}: {violation} {nodes:?}"));
    }
}

#[test]
fn every_built_in_page_passes_the_audit_in_light_and_dark() {
    let session = Session::launch_seeded(seed);
    eventually("the list of dangerous sites", || {
        let status = session.ok("shields.status", json!({}));
        let lists = status["lists"].as_array()?.clone();
        let listed = lists.iter().any(|list| list["name"] == json!("phishing") && list["rules"] == json!(1));
        (listed || !OWN_WARNING).then_some(())
    });
    let mut wrong = BTreeSet::new();
    for (look, dark) in [("light", false), ("dark", true)] {
        session.ok("settings.set", json!({ "key": "appearance.mode", "value": look }));
        let painted = format!("matchMedia('(prefers-color-scheme: dark)').matches === {dark}");
        for place in places() {
            let tab = session.open(&format!("orbweave://{place}"));
            let ready = match place.split_once('#') {
                Some(("library", "downloads")) => "!!document.querySelector('.empty')",
                Some(("library", _)) => "!!document.querySelector('.item')",
                Some(("settings", _)) => "!!document.querySelector('main:not([data-loading])')",
                _ => "!!document.querySelector('h1, h2, input')",
            };
            eventually(&place, || (in_page(&session, &tab, &format!("{painted} && {ready}")) == json!(true)).then_some(()));
            audit(&session, &tab, &place, look, &mut wrong);
            session.ok("tab.close", json!({ "tab": tab }));
        }
        if !OWN_WARNING {
            continue;
        }
        let tab = session.ok("tab.open", json!({ "url": REFUSED_SITE, "background": false, "waitUntil": "none" }))["tab"].clone();
        let tab = tab.as_str().expect("a tab id");
        let warned = format!("{painted} && document.getElementById('host')?.textContent === 'phish.test'");
        eventually("the warning", || (in_page(&session, tab, &warned) == json!(true)).then_some(()));
        audit(&session, tab, "warning", look, &mut wrong);
    }
    assert!(wrong.is_empty(), "{}", wrong.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn the_audit_of_a_built_in_page_finds_a_problem_and_repeats() {
    let session = Session::launch();
    let tab = session.open("orbweave://start");
    eventually("the page", || (in_page(&session, &tab, "!!document.querySelector('input')") == json!(true)).then_some(()));
    let audited = || session.ok("a11y.audit", json!({ "tab": tab }));
    assert_eq!(audited()["violations"], json!([]));
    in_page(
        &session,
        &tab,
        "document.body.append(document.createElement('button')); document.body.lastChild.style.padding = '9px'; return 1;",
    );
    let found = audited();
    assert_eq!(found["violations"][0]["rule"], json!("button-name"), "{found}");
    assert_eq!(found["tab"], json!(tab));
    assert_eq!(audited(), found);
}

#[test]
fn agents_cannot_audit_a_built_in_page() {
    let session = Session::launch();
    let mine = session.agent("tab.open", json!({ "url": "orbweave://start" })).expect("an agent start page")["tab"].clone();
    let shown = session.open("orbweave://settings");
    let shared = session.ok("tab.open", json!({ "url": "orbweave://library", "background": true }))["tab"].clone();
    for tab in [&mine, &json!(shown), &shared] {
        let error = session.agent("a11y.audit", json!({ "tab": tab })).expect_err("the audit is refused");
        assert_eq!(error["code"], json!("denied_by_policy"), "{error}");
        session.ok("a11y.audit", json!({ "tab": shown }));
        let error = session.agent("a11y.audit", json!({ "tab": tab })).expect_err("the audit is still refused");
        assert_eq!(error["code"], json!("denied_by_policy"), "{error}");
    }
}
