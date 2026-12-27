mod browse;
mod secure;
mod support;

use browse::{Pages, Session, eventually, user_tabs};
use secure::SelfSigned;
use serde_json::{Value, json};

const NOW: (&str, &str) = ("200101000000Z", "20990101000000Z");
const PAST: (&str, &str) = ("200101000000Z", "200201000000Z");
const FUTURE: (&str, &str) = ("20900101000000Z", "20990101000000Z");
const UNTRUSTED: &str = "The certificate does not come from anyone this computer trusts.";
const OTHER_SITE: &str = "The certificate is for another site, not for this address.";
const EXPIRED: &str = "The certificate of this site has expired";
const NOT_YET_VALID: &str = "so the clock of this computer is probably wrong";
const FAULTS_ARE_TOLD_APART: bool = cfg!(not(windows));
const OWN_FAILURE_PAGE: bool = cfg!(not(windows));

fn listed(session: &Session, tab: &str) -> Value {
    user_tabs(session).into_iter().find(|listed| listed["tab"] == json!(tab)).expect("the tab")
}

fn seen(session: &Session, tab: &str, js: &str) -> String {
    let seen = session.call("evaluate", json!({ "tab": tab, "js": js, "world": "page" })).unwrap_or_default();
    seen["value"].as_str().unwrap_or_default().to_owned()
}

fn text(session: &Session, tab: &str) -> String {
    seen(session, tab, "document.body ? document.body.innerText : ''")
}

fn press(session: &Session, tab: &str, name: &str) {
    eventually("the whole page", || (seen(session, tab, "document.readyState") == "complete").then_some(()));
    session.ok("evaluate", json!({ "tab": tab, "js": format!("document.getElementById('{name}').click()"), "world": "page" }));
}

#[test]
fn a_page_says_what_is_wrong_with_a_certificate_and_offers_no_way_past_it() {
    let pages = Pages::start();
    let session = Session::launch();
    let before = pages.url("/page/before");
    let tab = session.open(&before);
    let faults =
        [("127.0.0.1", NOW, UNTRUSTED), ("192.0.2.1", NOW, OTHER_SITE), ("127.0.0.1", PAST, EXPIRED), ("127.0.0.1", FUTURE, NOT_YET_VALID)];
    for (host, valid, said) in faults {
        let said = if FAULTS_ARE_TOLD_APART { said } else { UNTRUSTED };
        let server = SelfSigned::start_with(host, valid);
        let error = session.fails("navigate", json!({ "tab": tab, "url": server.url() }));
        assert_eq!(error["code"], "navigation_failed", "{error}");
        assert!(error["message"].as_str().is_some_and(|message| message.contains("certificate")), "{error}");
        let shown = eventually("the reason", || Some(text(&session, &tab)).filter(|text| text.contains(said)));
        assert!(shown.contains("This page did not open") && shown.contains(&server.url()), "{shown}");
        let choices =
            seen(&session, &tab, "Array.from(document.querySelectorAll('a, button, input'), (choice) => choice.textContent).join()");
        assert_eq!(choices, "Go back,Try again");
        assert_eq!(listed(&session, &tab)["url"], server.url());
        press(&session, &tab, "back");
        eventually("the page before", || (listed(&session, &tab)["url"] == before).then_some(()));
        eventually("its text", || text(&session, &tab).contains("before").then_some(()));
        assert!(!server.asked(), "the site was asked for its page");
    }
}

#[test]
fn trying_again_asks_the_site_again() {
    let session = Session::launch();
    let server = SelfSigned::start();
    let address = server.url();
    session.fails("tab.open", json!({ "url": address }));
    let tab = user_tabs(&session).iter().find(|tab| tab["url"] == address).expect("the tab")["tab"].as_str().expect("its id").to_owned();
    let explained = || eventually("the reason", || text(&session, &tab).contains(UNTRUSTED).then_some(()));
    explained();
    let error = session.fails("history.nav", json!({ "tab": tab, "action": "reload" }));
    assert!(error["message"].as_str().is_some_and(|message| message.contains("certificate")), "{error}");
    explained();
    drop(server);
    press(&session, &tab, "retry");
    eventually("the site to be gone", || {
        let shown = text(&session, &tab);
        let gone = if OWN_FAILURE_PAGE { shown.contains("The site refused the connection.") } else { !shown.contains(UNTRUSTED) };
        gone.then_some(())
    });
    assert_eq!(listed(&session, &tab)["url"], address);
}

#[test]
fn an_agent_is_told_about_the_certificate_and_goes_on() {
    let pages = Pages::start();
    let session = Session::launch();
    let server = SelfSigned::start();
    let opened = session.agent("tab.open", json!({ "url": pages.url("/page/own") })).expect("its own tab");
    let tab = opened["tab"].as_str().expect("a tab id").to_owned();
    for (command, args) in
        [("navigate", json!({ "tab": tab, "url": server.url() })), ("evaluate", json!({ "tab": tab, "js": "document.title" }))]
    {
        let error = session.agent(command, args).expect_err("a bad certificate");
        let error = error.get("error").unwrap_or(&error);
        assert_eq!(error["code"], "navigation_failed", "{error}");
        assert!(error["message"].as_str().is_some_and(|message| message.contains("is not trusted")), "{error}");
    }
    session.agent("navigate", json!({ "tab": tab, "url": pages.url("/page/next") })).expect("another page");
}

#[test]
fn every_try_ends_with_the_reason_and_not_with_a_dropped_connection() {
    let pages = Pages::start();
    let session = Session::launch();
    let before = pages.url("/page/before");
    let tab = session.open(&before);
    let server = SelfSigned::start();
    for round in 0..16 {
        let error = session.fails("navigate", json!({ "tab": tab, "url": server.url() }));
        assert!(error["message"].as_str().is_some_and(|message| message.contains("is not trusted")), "round {round}: {error}");
        session.ok("history.nav", json!({ "tab": tab, "action": "back" }));
        assert_eq!(listed(&session, &tab)["url"], before);
    }
}
