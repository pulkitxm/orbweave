#![cfg(target_os = "linux")]

mod browse;
mod screen;
mod support;

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use browse::{Session, eventually};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, SHIFT, Screen};
use serde_json::{Value, json};

const DELETE: u32 = 119;
const ESCAPE: u32 = 9;
const QUIET: Duration = Duration::from_millis(1200);
const CLICKS_ARE_FOR_THE_PAGE: Duration = Duration::from_millis(500);
const ASKS: &str = "<script>navigator.geolocation.getCurrentPosition(() => { document.title = 'allowed'; }, (error) => { document.title = error.code === 1 ? 'blocked' : 'allowed'; }, { timeout: 1500 });</script>";
const KEEPS: &str =
    "<script>document.cookie = 'signed=synthetic; max-age=3600'; localStorage.setItem('signed', 'synthetic ' + Date.now());</script>";
const KEPT: &str = "[document.cookie.includes('signed=synthetic'), localStorage.getItem('signed') !== null].join()";

static ANSWERS: AtomicU32 = AtomicU32::new(0);

struct Site(Server);

impl Site {
    fn start() -> Site {
        let router = Router::new().get("/{name}", |req: Request, ex: &mut Exchange<'_>| {
            let name = req.param("name").unwrap_or_default().to_owned();
            let frame = |allow: &str| format!("<iframe {allow} src=\"{}\"></iframe>", req.query_param("src").unwrap_or_default());
            let body = match name.as_str() {
                "asks" => ASKS.to_owned(),
                "keeps" => KEEPS.to_owned(),
                "holds" => frame("allow=\"geolocation\""),
                "around" => format!("{}{ASKS}", frame("")),
                _ => String::new(),
            };
            let (title, caching) = if name == "cached" {
                (format!("answer {}", ANSWERS.fetch_add(1, Ordering::Relaxed)), "max-age=3600")
            } else {
                (name, "no-store")
            };
            let html = format!("<!doctype html><meta charset=\"utf-8\"><title>{title}</title><body>{body}</body>");
            let response = Response::new(200).header("Content-Type", "text/html; charset=utf-8").header("Cache-Control", caching);
            ex.respond(response.body(html.into_bytes()))
        });
        Site(Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts"))
    }

    fn url(&self, page: &str) -> String {
        format!("http://{}/{page}", self.0.local_addr())
    }

    fn other_host(&self, page: &str) -> String {
        format!("http://localhost:{}/{page}", self.0.local_addr().port())
    }
}

fn asked(session: &Session) -> usize {
    session.ok("events.read", json!({ "types": ["prompt_opened"] }))["events"].as_array().map_or(0, Vec::len)
}

fn title(session: &Session, tab: &str) -> String {
    let value = session.ok("evaluate", json!({ "tab": tab, "js": "document.title" }))["value"].clone();
    value.as_str().unwrap_or_default().to_owned()
}

fn is_titled(session: &Session, tab: &str, wanted: &str) {
    eventually(&format!("the page to be {wanted}"), || (title(session, tab) == wanted).then_some(()));
}

fn opened_in(session: &Session, url: &str, space: &str) -> String {
    let opened = session.ok("tab.open", json!({ "url": url, "space": space, "background": false }));
    opened["tab"].as_str().expect("a tab id").to_owned()
}

fn answered(session: &Session, url: &str, before: usize, allow: bool, remember: bool) -> String {
    let tab = session.open(url);
    eventually("a question", || (asked(session) == before + 1).then_some(()));
    session.ok("permission.respond", json!({ "allow": allow, "remember": remember }));
    is_titled(session, &tab, if allow { "allowed" } else { "blocked" });
    tab
}

fn kept(session: &Session, site: &str) -> Value {
    session.ok("site.permissions", json!({ "site": site }))["permissions"]["geolocation"].clone()
}

#[test]
fn allow_counts_once_and_a_kept_answer_until_it_is_reset() {
    let site = Site::start();
    let mut session = Session::launch();
    let page = site.url("asks");

    answered(&session, &page, 0, true, false);
    assert_eq!(kept(&session, &page), "ask");
    answered(&session, &page, 1, true, true);
    assert_eq!(kept(&session, &page), "allow");
    let tab = session.open(&page);
    is_titled(&session, &tab, "allowed");
    assert_eq!(asked(&session), 2, "a kept answer was asked for again");

    session.relaunch();
    assert_eq!(kept(&session, &page), "allow");
    let tab = session.open(&page);
    is_titled(&session, &tab, "allowed");
    assert_eq!(asked(&session), 0, "the answer was lost with the restart");

    session.ok("site.permissions.set", json!({ "site": page, "permission": "geolocation", "answer": "block" }));
    let tab = session.open(&page);
    is_titled(&session, &tab, "blocked");
    assert_eq!(asked(&session), 0);

    session.ok("site.permissions.reset", json!({ "site": page }));
    answered(&session, &page, 0, false, true);
    assert_eq!(kept(&session, &page), "block");
}

#[test]
fn a_kept_answer_serves_one_origin_in_one_space() {
    let (site, neighbour) = (Site::start(), Site::start());
    let session = Session::launch();
    session.ok("site.permissions.set", json!({ "site": site.url(""), "permission": "geolocation", "answer": "allow" }));
    let work = session.ok("space.create", json!({ "name": "Desk" }))["space"].as_str().expect("a Space id").to_owned();

    let elsewhere = [
        (neighbour.url("asks"), "Personal", "another port"),
        (site.other_host("asks"), "Personal", "another host"),
        (site.url("asks"), work.as_str(), "another Space"),
    ];
    for (at, (url, space, what)) in elsewhere.iter().enumerate() {
        let tab = opened_in(&session, url, space);
        eventually(&format!("a question in {what}"), || (asked(&session) == at + 1).then_some(()));
        session.ok("permission.respond", json!({ "allow": false }));
        is_titled(&session, &tab, "blocked");
    }
    let tab = opened_in(&session, &site.url("asks"), "Personal");
    is_titled(&session, &tab, "allowed");
    assert_eq!(asked(&session), elsewhere.len());
}

#[test]
fn a_page_of_another_site_inside_a_page_is_always_asked_about() {
    let site = Site::start();
    let session = Session::launch();
    for origin in [site.url(""), site.other_host("")] {
        session.ok("site.permissions.set", json!({ "site": origin, "permission": "geolocation", "answer": "allow" }));
    }
    let tab = session.open(&site.url(&format!("holds?src={}", site.other_host("asks"))));
    eventually("a question about the page inside", || (asked(&session) == 1).then_some(()));
    session.ok("permission.respond", json!({ "allow": true, "remember": true }));
    session.ok("site.permissions.reset", json!({ "site": site.url("") }));
    session.ok("tab.close", json!({ "tab": tab }));
    session.open(&site.url(&format!("holds?src={}", site.other_host("asks"))));
    eventually("a new question", || (asked(&session) == 2).then_some(()));
    session.ok("permission.respond", json!({ "allow": true, "remember": true }));
    assert_eq!(kept(&session, &site.url("")), "ask", "an answer about a page inside was kept for the page around it");

    session.ok("site.permissions.set", json!({ "site": site.url(""), "permission": "geolocation", "answer": "allow" }));
    let around = session.open(&site.url(&format!("around?src={}", site.other_host("plain"))));
    is_titled(&session, &around, "allowed");
    assert_eq!(asked(&session), 2, "a page around another that may not ask lost its own answer");
}

#[test]
fn private_spaces_and_tabs_of_agents_neither_use_nor_keep_an_answer() {
    let site = Site::start();
    let session = Session::launch();
    let page = site.url("asks");
    session.ok("site.permissions.set", json!({ "site": page, "permission": "geolocation", "answer": "allow" }));

    let behind = session.ok("tab.open", json!({ "url": page, "background": true }))["tab"].as_str().expect("a tab id").to_owned();
    is_titled(&session, &behind, "blocked");
    let owned = session.agent("tab.open", json!({ "url": page })).expect("an agent opens a tab");
    is_titled(&session, owned["tab"].as_str().expect("a tab id"), "blocked");
    assert_eq!(asked(&session), 0, "a tab nobody looks at asked");

    let private =
        session.ok("space.create", json!({ "name": "Private", "ephemeral": true }))["space"].as_str().expect("a Space").to_owned();
    let tab = opened_in(&session, &page, &private);
    eventually("a question in the private Space", || (asked(&session) == 1).then_some(()));
    session.ok("permission.respond", json!({ "allow": true, "remember": true }));
    is_titled(&session, &tab, "allowed");
    let shown = session.ok("site.permissions", json!({ "site": page, "space": private }));
    assert_eq!(shown["permissions"]["geolocation"], "ask", "{shown}");
    let refused =
        session.fails("site.permissions.set", json!({ "site": page, "permission": "camera", "answer": "allow", "space": private }));
    assert_eq!(refused["code"], "denied_by_policy", "{refused}");
}

fn signed(session: &Session, page: &str, space: &str) -> Value {
    let tab = opened_in(session, page, space);
    eventually("the page", || (title(session, &tab) == "plain").then_some(()));
    let found = session.ok("evaluate", json!({ "tab": tab, "js": KEPT, "world": "page" }))["value"].clone();
    session.ok("tab.close", json!({ "tab": tab }));
    found
}

fn sign_in(session: &Session, site: &Site, space: &str) {
    let tab = opened_in(session, &site.url("keeps"), space);
    eventually("the page to keep its data", || {
        let read = session.ok("evaluate", json!({ "tab": tab, "js": KEPT, "world": "page" }));
        (read["value"] == "true,true").then_some(())
    });
    std::thread::sleep(QUIET);
    session.ok("tab.close", json!({ "tab": tab }));
}

fn cached(session: &Session, site: &Site) -> String {
    let tab = session.open(&site.url("cached"));
    let shown = eventually("the cached page", || Some(title(session, &tab)).filter(|title| title.starts_with("answer")));
    std::thread::sleep(QUIET);
    session.ok("tab.close", json!({ "tab": tab }));
    shown
}

#[test]
fn a_time_span_clears_what_it_names_and_refuses_what_it_cannot_limit() {
    let site = Site::start();
    let session = Session::launch();
    let plain = site.url("plain");
    sign_in(&session, &site, "Personal");
    let first = cached(&session, &site);
    assert_eq!(cached(&session, &site), first, "the page was not cached");

    for types in [json!(["cookies"]), json!(["history", "storage"]), json!(["permissions"])] {
        let refused = session.fails("data.clear", json!({ "types": types, "since": "1h" }));
        assert_eq!(refused["code"], "unsupported_on_platform", "{refused}");
    }
    let cleared = session.ok("data.clear", json!({ "types": ["cache"], "since": "1h" }));
    assert_eq!((&cleared["types"], &cleared["older"]), (&json!(["cache"]), &json!([])), "{cleared}");
    assert_ne!(cached(&session, &site), first, "the cache of the last hour stayed");
    assert_eq!(signed(&session, &plain, "Personal"), "true,true", "something nobody chose was cleared");

    session.open(&plain);
    let whole = session.ok("data.clear", json!({ "types": ["history", "cookies", "storage"], "since": "1h", "evenOlder": true }));
    assert_eq!(whole["older"], json!(["cookies", "storage"]), "{whole}");
    assert!(whole["visits"].as_u64().is_some_and(|visits| visits > 0), "{whole}");
    assert_eq!(signed(&session, &plain, "Personal"), "false,false");
}

#[test]
fn every_space_is_cleared_only_for_a_person_who_asks_for_it() {
    let site = Site::start();
    let session = Session::launch();
    let work = session.ok("space.create", json!({ "name": "Desk" }))["space"].as_str().expect("a Space id").to_owned();
    let plain = site.url("plain");
    for space in ["Personal", work.as_str()] {
        sign_in(&session, &site, space);
    }
    let types = json!(["cookies", "storage"]);
    let refused = session.agent("data.clear", json!({ "types": types, "everySpace": true })).expect_err("only a person");
    assert!(["approval_required", "denied_by_policy"].iter().any(|code| refused["code"] == *code), "{refused}");
    session.ok("data.clear", json!({ "types": types, "space": work }));
    assert_eq!(signed(&session, &plain, &work), "false,false");
    assert_eq!(signed(&session, &plain, "Personal"), "true,true", "another Space was cleared too");
    let both = session.ok("data.clear", json!({ "types": types, "everySpace": true }));
    assert_eq!(both["spaces"].as_array().map(Vec::len), Some(3), "{both}");
    assert_eq!(signed(&session, &plain, "Personal"), "false,false");
    let visits = || session.ok("history.search", json!({ "query": "" }))["entries"].as_array().map_or(0, Vec::len);
    session.ok("space.delete", json!({ "space": work }));
    assert!(visits() > 0, "the visits of a deleted Space");
    session.ok("data.clear", json!({ "types": ["history"], "everySpace": true }));
    assert_eq!(visits(), 0, "visits of a deleted Space stayed");
    let closed = || session.ok("archive.search", json!({ "query": "" }))["entries"].as_array().map_or(0, Vec::len);
    let kept = closed();
    assert!(kept > 0, "closed tabs went although nobody chose them");
    let emptied = session.ok("data.clear", json!({ "types": ["archive"], "since": "1h", "everySpace": true }));
    assert_eq!((&emptied["archived"], &emptied["visits"], closed()), (&json!(kept), &json!(0), 0), "{emptied}");
}

#[test]
fn a_person_clears_the_last_hour_with_the_keyboard() {
    let site = Site::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&site.url("plain"));
    let visits = || screen.person("history.search", json!({ "query": "" }))["entries"].as_array().map_or(0, Vec::len);
    screen.wait("the visit", || (visits() == 1).then_some(()));
    screen.click(800, 400);
    let open = || {
        screen.key(&[CONTROL, SHIFT], DELETE);
        screen.wait("the dialog with the keyboard in it", || screen.focused().filter(|node| node.role == "combo box"));
        screen.see("dialog", "Clear browsing data");
    };
    open();
    screen.key(&[], ESCAPE);
    screen.wait("the dialog to close", || (!screen.tree().iter().any(|node| node.at("dialog", "Clear browsing data"))).then_some(()));
    assert_eq!(visits(), 1, "a closed dialog cleared something");
    open();
    let button = screen.see("push button", "Clear data");
    let (x, y) = screen.middle(&button);
    screen.click(x, y);
    screen.wait("the history to be empty", || (visits() == 0).then_some(()));
    screen.hear("Cleared history from the last hour in Personal");
    let refused = screen.agent("data.clear.show", json!({})).expect_err("the dialog belongs to a person");
    assert_eq!(refused["error"]["code"], "denied_by_policy", "{refused}");
}

#[test]
fn a_person_allows_a_site_every_time_and_ends_it_in_the_site_panel() {
    let site = Site::start();
    let Some(screen) = Screen::open() else { return };
    let page = site.url("asks");
    let answer = || screen.person("site.permissions", json!({ "site": page }))["permissions"]["geolocation"].clone();
    let press = |role: &str, name: &str| {
        let node = screen.see(role, name);
        let (x, y) = screen.middle(&node);
        screen.click(x, y);
    };
    let tab = screen.open_tab(&page);
    for name in ["Block", "Allow"] {
        screen.see("push button", name);
    }
    std::thread::sleep(CLICKS_ARE_FOR_THE_PAGE);
    press("push button", "Allow every time");
    screen.titled(&tab, "allowed");
    assert_eq!(answer(), "allow");
    press("push button", "Shields up on 127.0.0.1");
    press("menu item", "Location: allow every time");
    press("radio menu item", "Block");
    screen.wait("the new answer", || (answer() == "block").then_some(()));
    press("push button", "Shields up on 127.0.0.1");
    press("menu item", "Reset permissions");
    screen.wait("the answer to be gone", || (answer() == "ask").then_some(()));
}
