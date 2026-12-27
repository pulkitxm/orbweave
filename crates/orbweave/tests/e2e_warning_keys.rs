mod browse;
mod secure;
mod support;

use browse::{Pages, Session, eventually, user_tabs};
use secure::SelfSigned;
use serde_json::{Value, json};

const PRESSED_KEYS_ARE_TRUSTED: bool = cfg!(not(target_os = "linux"));
const TAB_KEY_REACHES_BUTTONS: bool = cfg!(windows);
const LEAVING: &[&str] = if PRESSED_KEYS_ARE_TRUSTED { &["Enter", "Space", "Escape"] } else { &["Escape"] };
const FOCUSED: &str = "document.readyState === 'complete' ? document.activeElement.textContent.trim() : ''";
#[cfg(not(target_os = "macos"))]
const RING: &str = "(({ outlineStyle, outlineWidth }) => outlineStyle + ' ' + outlineWidth)(getComputedStyle(document.activeElement))";

fn seen(session: &Session, tab: &str, js: &str) -> Value {
    session.call("evaluate", json!({ "tab": tab, "js": js, "world": "page" })).unwrap_or_default()["value"].clone()
}

fn address(session: &Session, tab: &str) -> Value {
    user_tabs(session).into_iter().find(|listed| listed["tab"] == json!(tab)).expect("the tab")["url"].clone()
}

fn press(session: &Session, tab: &str, keys: &str) {
    let _ = session.call("press", json!({ "tab": tab, "keys": keys, "input": "native" }));
}

fn holds(session: &Session, tab: &str, button: &str) {
    eventually(&format!("the keyboard on {button}"), || (seen(session, tab, FOCUSED) == button).then_some(()));
}

fn every_leaving_key_goes_back(session: &Session, tab: &str, before: &str, refuse: impl Fn()) {
    for key in LEAVING {
        refuse();
        holds(session, tab, "Go back");
        press(session, tab, key);
        eventually(&format!("the page before, after {key}"), || (address(session, tab) == before).then_some(()));
    }
}

#[test]
fn a_site_with_a_bad_certificate_cannot_be_reached_with_the_keyboard() {
    let pages = Pages::start();
    let server = SelfSigned::start();
    let session = Session::launch();
    let before = pages.url("/page/before");
    let tab = session.open(&before);
    let refuse = || {
        let error = session.fails("navigate", json!({ "tab": tab, "url": server.url() }));
        assert!(error["message"].as_str().is_some_and(|message| message.contains("certificate")), "{error}");
    };
    every_leaving_key_goes_back(&session, &tab, &before, refuse);
    refuse();
    holds(&session, &tab, "Go back");
    if TAB_KEY_REACHES_BUTTONS {
        press(&session, &tab, "Tab");
        holds(&session, &tab, "Try again");
        press(&session, &tab, "Enter");
        holds(&session, &tab, "Go back");
        assert_eq!(address(&session, &tab), server.url(), "a new try left the address");
    }
    assert!(!server.asked(), "the site was asked for its page");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn the_warning_about_a_dangerous_site_is_safe_with_the_keyboard_alone() {
    let pages = Pages::start();
    let before = pages.url("/page/before");
    let danger = "http://danger.test/";
    let session = Session::launch_seeded(|data| {
        let filters = data.join("filters");
        std::fs::create_dir_all(&filters).expect("a folder for the lists");
        for (name, list) in [
            ("phishing", "danger.test\n"),
            ("urlhaus-malware", "||harm.test^\n"),
            ("easylist", "/ad.js\n"),
            ("easyprivacy", "||tracker.invalid^\n"),
        ] {
            std::fs::write(filters.join(format!("{name}.txt")), list).expect("a list");
        }
    });
    eventually("the list of dangerous sites", || {
        let status = session.ok("shields.status", json!({}));
        status["lists"].as_array()?.iter().find(|list| list["name"] == "phishing" && list["rules"] == 1).map(|_| ())
    });
    let tab = session.open(&before);
    let refuse = || assert_eq!(session.fails("navigate", json!({ "tab": tab, "url": danger }))["code"], "denied_by_policy");
    every_leaving_key_goes_back(&session, &tab, &before, refuse);
    refuse();
    holds(&session, &tab, "Go back");
    if TAB_KEY_REACHES_BUTTONS {
        assert_eq!(seen(&session, &tab, RING), "solid 2px", "the button with the keyboard has a visible ring");
        press(&session, &tab, "Tab");
        holds(&session, &tab, "Open anyway");
        press(&session, &tab, "Enter");
        press(&session, &tab, "Shift+Tab");
        holds(&session, &tab, "Go back");
        press(&session, &tab, "Tab");
        holds(&session, &tab, "Open anyway");
        press(&session, &tab, "Space");
        eventually("the warning to go", || (seen(&session, &tab, FOCUSED) != "Open anyway").then_some(()));
        assert_eq!(address(&session, &tab), danger);
    }
}
