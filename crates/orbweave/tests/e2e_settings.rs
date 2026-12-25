#![cfg(any(target_os = "macos", target_os = "linux"))]

mod browse;
mod support;

use browse::{Pages, Session, eventually, user_tabs};
use serde_json::{Value, json};

fn set(session: &Session, key: &str, value: Value) {
    session.ok("settings.set", json!({ "key": key, "value": value }));
}

fn page_value(session: &Session, tab: &str, code: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": code }))["value"].clone()
}

fn dark(session: &Session, tab: &str) -> bool {
    page_value(session, tab, "matchMedia('(prefers-color-scheme: dark)').matches") == json!(true)
}

#[test]
fn colors_boosts_and_downloads_change_in_open_tabs() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/first"));
    for (mode, wanted) in [("dark", true), ("light", false), ("dark", true)] {
        set(&session, "appearance.mode", json!(mode));
        eventually("the page to change colors", || (dark(&session, &tab) == wanted).then_some(()));
    }

    let boost = json!([{ "id": "x1", "name": "Quiet", "domain": "127.0.0.1", "css": "h1 { display: none }", "js": "", "enabled": true }]);
    let display = "getComputedStyle(document.querySelector('h1')).display";
    set(&session, "boosts", boost);
    eventually("the Boost to apply", || (page_value(&session, &tab, display) == json!("none")).then_some(()));
    session.ok("settings.reset", json!({ "key": "boosts" }));
    eventually("the Boost to go", || (page_value(&session, &tab, display) == json!("block")).then_some(()));

    let folder = session.scratch("picked");
    std::fs::create_dir_all(&folder).expect("create the folder");
    set(&session, "general.downloads_dir", json!("~/picked"));
    page_value(&session, &tab, &format!("location.href = '{}'", pages.url("/report.txt")));
    eventually("the download to land in the chosen folder", || folder.join("report.txt").exists().then_some(()));
}

#[test]
fn the_http_server_follows_the_agent_settings() {
    let session = Session::launch();
    let url = || session.ok("capabilities", json!({}))["http"].as_str().map(str::to_owned);
    let first = url().expect("the HTTP server runs");
    set(&session, "agents.enabled", json!(false));
    assert_eq!(url(), None);
    assert!(std::net::TcpStream::connect(first.trim_start_matches("http://")).is_err(), "{first} still answers");
    set(&session, "agents.enabled", json!(true));
    let again = url().expect("the HTTP server runs again");
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).expect("a free port").port();
    set(&session, "agents.port", json!(port));
    assert_ne!(url(), Some(again));
    assert_eq!(url(), Some(format!("http://127.0.0.1:{port}")));
}

#[test]
fn one_setting_opens_in_the_settings_page() {
    let session = Session::launch();
    session.ok("settings.show", json!({ "setting": "appearance.mode" }));
    let shown = |end: &str| user_tabs(&session).iter().any(|tab| tab["url"].as_str().unwrap_or_default().ends_with(end));
    eventually("the settings page at one setting", || shown("#appearance.mode").then_some(()));
    session.fails("settings.show", json!({ "setting": "appearance.nope" }));
}

#[test]
fn launch_and_quit_settings_are_followed() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let pinned = session.open(&pages.url("/page/pinned"));
    session.ok("tab.pin", json!({ "tab": pinned }));
    let today = session.open(&pages.url("/page/today"));
    let visits = |session: &Session| session.ok("history.search", json!({ "query": "page" }))["entries"].as_array().map_or(0, Vec::len);
    eventually("the visits to be recorded", || (visits(&session) > 0).then_some(()));
    set(&session, "tabs.lazy_restore", json!(false));
    session.relaunch();
    eventually("both tabs to load", || {
        let tabs = user_tabs(&session);
        (tabs.len() >= 2 && tabs.iter().all(|tab| tab["sleeping"] == json!(false))).then_some(())
    });
    set(&session, "general.restore_session", json!(false));
    set(&session, "tabs.lazy_restore", json!(true));
    set(&session, "privacy.clear_history_on_exit", json!(true));
    session.relaunch();
    let ids: Vec<Value> = user_tabs(&session).iter().map(|tab| tab["tab"].clone()).collect();
    assert!(ids.contains(&json!(pinned)) && !ids.contains(&json!(today)), "{ids:?}");
    let kept = session.ok("history.search", json!({ "query": "today" }));
    assert!(!kept.to_string().contains("/page/today"), "{kept}");
}
