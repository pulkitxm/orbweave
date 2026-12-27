mod browse;
mod support;

use std::io::Write;
use std::time::Duration;

use browse::{Pages, Session, downloaded, eventually, ids, user_tabs};
use orbweave::catalogue::{Catalogue, Slice};
use orbweave_core::{AgentAccess, ArchivedTab, Section, State, Tab};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

const REDIRECT_LANDS_AT: &str = if cfg!(windows) { "/page/landed?id=1&utm_source=x" } else { "/page/landed?id=1" };
const COMPILED_LISTS_ARE_FILES: bool = cfg!(not(windows));
const REFUSED: &str = if cfg!(target_os = "macos") {
    "Could not connect to the server"
} else if cfg!(windows) {
    "the site cannot be reached"
} else {
    "Connection refused"
};

fn url_of(session: &Session, tab: &str) -> String {
    user_tabs(session).iter().find(|t| t["tab"] == json!(tab)).and_then(|t| t["url"].as_str()).unwrap_or_default().to_owned()
}

#[test]
fn every_browse_command_is_in_the_catalogue_and_the_registry() {
    let catalogue = Catalogue::load();
    let browse: Vec<&str> = catalogue.owners.iter().filter(|(_, slice)| **slice == Slice::Browse).map(|(id, _)| *id).collect();
    assert_eq!(browse.len(), 92);
    for id in browse {
        assert!(catalogue.registry.get(id).is_some(), "{id} has no handler");
    }
}

#[test]
fn tabs_pin_move_duplicate_archive_and_come_back() {
    let pages = Pages::start();
    let session = Session::launch();
    let alpha = session.open(&pages.url("/page/alpha"));
    let beta = session.open(&pages.url("/page/beta"));
    let gamma = session.open(&pages.url("/page/gamma"));

    assert_eq!(session.ok("tab.pin", json!({ "tab": alpha }))["pinned"], json!(true));
    assert_eq!(session.ok("tab.unpin", json!({ "tab": alpha }))["pinned"], json!(false));
    session.ok("tab.pin", json!({ "tab": alpha }));
    assert_eq!(session.ok("tab.goto", json!({ "index": 1 }))["tab"], json!(alpha));
    let next = session.ok("tab.next", json!({}));
    assert_ne!(next["tab"], json!(alpha));
    assert_eq!(session.ok("tab.previous", json!({}))["tab"], json!(alpha));

    let copy = session.ok("tab.duplicate", json!({ "tab": beta }));
    assert_ne!(copy["tab"], json!(beta));
    assert!(copy["url"].as_str().unwrap_or_default().ends_with("/page/beta"), "{copy}");

    let moved = session.ok("tab.move", json!({ "tab": gamma, "section": "today", "index": 0 }));
    assert_eq!(moved["index"], json!(0));
    assert_eq!(moved["section"], json!("today"));

    assert_eq!(session.ok("mute", json!({ "tab": beta }))["muted"], json!(true));
    assert_eq!(session.ok("mute", json!({ "tab": beta, "muted": false }))["muted"], json!(false));

    let archived = session.ok("tab.archive", json!({ "tab": gamma }));
    let entry = archived["entry"].as_str().expect("archive entry").to_owned();
    assert!(!user_tabs(&session).iter().any(|t| t["tab"] == json!(gamma)), "the archived tab left the sidebar");
    let found = session.ok("archive.search", json!({ "query": "gamma" }));
    assert!(ids(&found, "entries", "entry").contains(&entry), "{found}");
    let restored = session.ok("archive.restore", json!({ "entry": entry }));
    assert!(restored["url"].as_str().unwrap_or_default().ends_with("/page/gamma"), "{restored}");

    let cleared = session.ok("today.clear", json!({}));
    assert!(cleared["count"].as_u64().unwrap_or(0) >= 2, "{cleared}");
    let left: Vec<String> = user_tabs(&session).iter().filter_map(|t| t["tab"].as_str().map(str::to_owned)).collect();
    assert!(left.contains(&alpha), "the pinned tab stays: {left:?}");

    let reopened = session.ok("tab.reopen", json!({}));
    assert!(reopened["tab"].is_string(), "{reopened}");

    assert!(session.ok("tab.reset", json!({ "tab": alpha }))["url"].as_str().unwrap_or_default().ends_with("/page/alpha"));
    session.ok("tab.stop", json!({ "tab": alpha }));
}

#[test]
fn closing_a_pinned_tab_goes_home_and_shows_the_next_tab() {
    let pages = Pages::start();
    let session = Session::launch();
    let pinned = session.open(&pages.url("/page/home"));
    let other = session.open(&pages.url("/page/other"));
    session.ok("tab.pin", json!({ "tab": pinned }));
    session.ok("tab.show", json!({ "tab": pinned }));
    session.ok("navigate", json!({ "tab": pinned, "url": pages.url("/page/away"), "snapshot": false }));
    session.ok("tab.close", json!({ "tabs": [pinned] }));
    let tabs = user_tabs(&session);
    let entry = tabs.iter().find(|tab| tab["tab"] == json!(pinned)).expect("the pinned tab stays");
    assert_eq!((entry["title"].as_str(), entry["sleeping"].as_bool()), (Some("home"), Some(true)), "{entry}");
    let before = session.ok("tab.previous", json!({}));
    assert_eq!(before["tab"], json!(pinned), "{other} is showing, so the pinned tab comes before it");
}

#[test]
fn closing_a_second_window_leaves_the_tab_of_the_first_one_selected() {
    let pages = Pages::start();
    let session = Session::launch();
    let selected = || -> String {
        let saved = std::fs::read_to_string(session.data_file("state.json")).unwrap_or_default();
        let state: Value = serde_json::from_str(&saved).unwrap_or_default();
        state["spaces"][0]["active_tab"].as_str().unwrap_or_default().to_owned()
    };
    let tab = session.open(&pages.url("/page/kept"));
    let kept = eventually("the open tab to be saved as selected", || Some(selected()).filter(|id| *id == tab));
    let second = session.ok("window.new", json!({}))["window"].as_u64().expect("second window");
    eventually("the tab of the second window to be selected", || (selected() != kept).then_some(()));
    session.ok("window.close", json!({ "window": second }));
    eventually("the tab of the first window to be selected again", || (selected() == kept).then_some(()));
}

fn page_text(session: &Session, tab: &str) -> String {
    let seen = session.ok("evaluate", json!({ "tab": tab, "js": "document.body ? document.body.innerText : ''" }));
    seen["value"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn an_address_opened_right_after_a_failure_is_waited_for() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/start"));
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address");
    for round in 0..8 {
        let bad = if round % 2 == 0 { "http://127.0.0.1:1/".to_owned() } else { format!("http://{closed}/") };
        session.fails("navigate", json!({ "tab": tab, "url": bad, "snapshot": false }));
        let name = format!("round{round}");
        let opened = session.ok("navigate", json!({ "tab": tab, "url": pages.url(&format!("/page/{name}")), "snapshot": false }));
        assert_eq!(opened["title"], json!(name), "{opened}");
    }
}

#[test]
fn a_page_that_cannot_open_is_a_failed_load_and_says_why() {
    let pages = Pages::start();
    let session = Session::launch();
    let refused = "http://127.0.0.1:1/";
    let error = session.fails("tab.open", json!({ "url": refused }));
    assert_eq!(error["code"], "navigation_failed", "{error}");
    let tab = session.open(&pages.url("/page/before"));
    let error = session.fails("navigate", json!({ "tab": tab, "url": refused }));
    assert_eq!(error["code"], "navigation_failed", "{error}");
    let shows = |text: &str| page_text(&session, &tab).contains(text);
    eventually("the reason to show in the page", || {
        (shows("This page did not open") && shows("The port in this address is blocked")).then_some(())
    });
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address");
    let error = session.fails("navigate", json!({ "tab": tab, "url": format!("http://{closed}/gone") }));
    assert!(error["message"].as_str().is_some_and(|message| message.contains(REFUSED)), "{error}");
    eventually("the failed address and the reason to show", || (shows(&closed.to_string()) && shows(REFUSED)).then_some(()));
    assert!(shows("The site refused the connection."));
    assert_eq!(url_of(&session, &tab), format!("http://{closed}/gone"));
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/after") }));
    assert!(url_of(&session, &tab).ends_with("/page/after"));
}

#[test]
fn trying_again_on_a_failure_page_opens_the_site_once_it_is_back() {
    let session = Session::launch();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address");
    for address in [format!("http://{closed}/back?a=1&b=2"), format!("http://{closed}/back#part")] {
        session.fails("tab.open", json!({ "url": address }));
        let tab =
            user_tabs(&session).iter().find(|tab| tab["url"] == address).expect("the tab")["tab"].as_str().expect("its id").to_owned();
        let press = || {
            let js = "const retry = document.getElementById('retry'); if (retry) retry.click(); return !!retry;";
            session.call("evaluate", json!({ "tab": tab, "js": js, "world": "page" })).ok().filter(|pressed| pressed["value"] == true)
        };
        eventually("a button to try again", press);
        eventually("the site to be asked again and fail", || {
            page_text(&session, &tab).contains("The site refused the connection.").then_some(())
        });
        let back = Router::new().get("/back", served);
        let site = Server::bind(closed.to_string(), ServerConfig::default(), back).expect("the site starts");
        eventually("a button to try again", press);
        eventually("the site", || page_text(&session, &tab).contains("here again").then_some(()));
        assert_eq!(url_of(&session, &tab), address);
        session.ok("tab.close", json!({ "tabs": [tab] }));
        drop(site);
    }
}

#[test]
fn a_tab_whose_site_was_away_keeps_its_address_across_a_restart() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let away = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address");
    let (first, second) = (format!("http://{away}/first"), format!("http://{away}/second"));
    session.fails("tab.open", json!({ "url": first, "background": false }));
    let visited = session.open(&pages.url("/page/before"));
    session.fails("navigate", json!({ "tab": visited, "url": second }));
    let tab_at = |session: &Session, address: &str| {
        let tabs = user_tabs(session);
        let tab = tabs.iter().find(|tab| tab["url"] == address).unwrap_or_else(|| panic!("no tab at {address}: {tabs:?}"));
        tab["tab"].as_str().expect("its id").to_owned()
    };
    for _ in 0..2 {
        session.relaunch();
        for address in [&first, &second] {
            let tab = tab_at(&session, address);
            session.ok("tab.show", json!({ "tab": tab }));
            eventually("the tab to wake and say what happened", || {
                let tabs = user_tabs(&session);
                let shown = tabs.iter().find(|entry| entry["tab"] == tab.as_str()).expect("the tab stays");
                assert_eq!(shown["url"], json!(address));
                let said = session.call("evaluate", json!({ "tab": tab, "js": "document.body.innerText" })).ok()?;
                let said = said["value"].as_str()?;
                (said.contains(address.as_str()) && said.contains("The site refused the connection.")).then_some(())
            });
        }
    }
    let back = Router::new().get("/first", served).get("/second", served);
    let _site = Server::bind(away.to_string(), ServerConfig::default(), back).expect("the site starts");
    for address in [&first, &second] {
        let tab = tab_at(&session, address);
        session.ok("tab.show", json!({ "tab": tab }));
        session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        eventually("the site", || page_text(&session, &tab).contains("here again").then_some(()));
        assert_eq!(url_of(&session, &tab), **address);
    }
}

fn served(_req: Request, ex: &mut Exchange<'_>) -> std::io::Result<()> {
    ex.close_after_response();
    ex.respond(Response::new(200).header("Content-Type", "text/html").body(b"<title>back</title><p>here again</p>".to_vec()))
}

fn save_at_home(session: &Session) {
    if cfg!(windows) {
        session.ok("settings.set", json!({ "key": "general.downloads_dir", "value": "~/Downloads" }));
    }
}

#[test]
fn an_address_that_is_a_file_downloads_without_waiting_for_a_page() {
    let pages = Pages::start();
    let session = Session::launch();
    save_at_home(&session);
    let file = pages.url("/report.txt");
    let opened = session.ok("tab.open", json!({ "url": file, "background": false, "timeout": 5000 }));
    assert_eq!(opened["download"], json!("d1"), "{opened}");
    downloaded(&session, "report.txt");
    let tab = session.open(&pages.url("/page/stays"));
    let moved = session.ok("navigate", json!({ "tab": tab, "url": file, "timeout": 5000, "snapshot": false }));
    assert_eq!(moved["download"], json!("d2"), "{moved}");
    assert!(page_text(&session, &tab).contains("stays"));
}

#[test]
fn saving_a_tab_without_a_page_never_ends_the_browser() {
    let session = Session::launch();
    session.fails("tab.open", json!({ "url": "not a url", "background": false }));
    let tab = user_tabs(&session)[0]["tab"].as_str().expect("the tab that did not open").to_owned();
    if let Err(error) = session.call("tab.save", json!({ "tab": tab })) {
        assert!(error["message"].as_str().is_some_and(|message| message.contains("has not loaded")), "{error}");
    }
    assert_eq!(user_tabs(&session)[0]["tab"], json!(tab));
}

#[test]
fn a_folder_for_tabs_is_made_in_the_space_of_those_tabs() {
    let session = Session::launch();
    let work = session.ok("space.create", json!({ "name": "Desk" }))["space"].as_str().expect("a Space id").to_owned();
    let opened = |space: &str| session.ok("tab.open", json!({ "url": "about:blank", "space": space, "background": false }))["tab"].clone();
    let (inside, outside) = (opened(&work), opened("Personal"));
    session.ok("space.switch", json!({ "space": "Personal" }));
    let folder = session.ok("folder.create", json!({ "name": "Papers", "tabs": [inside] }));
    assert_eq!(folder["tabs"], json!([inside]), "{folder}");
    let error = session.fails("folder.create", json!({ "name": "Mixed", "tabs": [inside, outside] }));
    assert!(error["message"].as_str().is_some_and(|message| message.contains("another Space")), "{error}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_remembered_answer_is_listed_and_can_be_taken_back() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/map"));
    let ask = || session.ok("evaluate", json!({ "tab": tab, "js": "navigator.geolocation.getCurrentPosition(() => {}, () => {}); 1" }));
    let answer = |remember: bool| session.call("permission.respond", json!({ "allow": false, "remember": remember })).ok();
    let site = pages.url("/page/map");
    let decision = || session.ok("site.permissions", json!({ "site": site }))["permissions"]["geolocation"].clone();
    ask();
    eventually("the location prompt", || answer(true));
    assert_eq!(decision(), json!("block"));
    assert_eq!(session.ok("site.permissions.reset", json!({ "site": site }))["removed"], json!(1));
    assert_eq!(decision(), json!("ask"));
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/map2"), "snapshot": false }));
    ask();
    eventually("the site to ask again", || answer(false));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_question_leaves_with_the_page_that_asked() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/map"));
    session.ok("evaluate", json!({ "tab": tab, "js": "navigator.geolocation.getCurrentPosition(() => {}, () => {}); 1" }));
    eventually("the location prompt", || {
        let read = session.ok("events.read", json!({ "types": ["prompt_opened"] }));
        read["events"].as_array().is_some_and(|events| !events.is_empty()).then_some(())
    });
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/other"), "snapshot": false }));
    let error = session.fails("permission.respond", json!({ "allow": true }));
    assert!(error["message"].as_str().is_some_and(|message| message.contains("prompt")), "{error}");
}

#[test]
fn a_page_asked_for_while_the_old_one_moves_away_by_itself_arrives() {
    let pages = Pages::start();
    let session = Session::launch();
    let wanted = pages.url("/page/wanted");
    let other = std::net::TcpListener::bind("127.0.0.1:0").expect("another server");
    let elsewhere = format!("http://localhost:{}/", other.local_addr().expect("its address").port());
    let tab = session.open(&wanted);
    for round in 0..12 {
        session.ok("evaluate", json!({ "tab": tab, "js": format!("setTimeout(() => location.href = '{elsewhere}'); 0"), "world": "page" }));
        let (mut asked, _) = other.accept().expect("the page asks for the other address");
        let answer = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 4\r\nConnection: close\r\n\r\nelse";
        asked.write_all(answer.as_bytes()).expect("the answer");
        std::thread::sleep(Duration::from_millis(round));
        let address = format!("{wanted}?{round}");
        let arrived = session.ok("navigate", json!({ "tab": tab, "url": address, "snapshot": false }));
        assert_eq!(arrived["url"], json!(address));
    }
}

#[test]
fn navigation_history_find_zoom_source_and_pdf() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let tab = session.open(&pages.url("/hop"));
    eventually("the hop page to forward", || url_of(&session, &tab).ends_with("/page/landed").then_some(()));
    session.open(&pages.url("/page/cover"));
    assert_eq!(session.ok("tab.sleep", json!({ "tab": tab }))["state"], json!("asleep"));
    session.ok("tab.wake", json!({ "tab": tab }));
    eventually("the woken tab to keep its back history", || {
        let listed = session.ok("tabs.list", json!({ "scope": "user" }));
        let live = listed["tabs"].as_array().and_then(|tabs| tabs.iter().find(|t| t["tab"] == json!(tab)).cloned());
        live.filter(|t| t["sleeping"] == json!(false) && t["url"].as_str().unwrap_or_default().ends_with("/page/landed")).map(|_| ())
    });
    eventually("the woken page to load", || {
        let state = session.call("evaluate", json!({ "tab": tab, "js": "document.readyState + ' ' + location.pathname" })).ok()?;
        (state["value"] == json!("complete /page/landed")).then_some(())
    });

    let back = session.ok("history.nav", json!({ "action": "back", "tab": tab }));
    assert!(back["url"].as_str().unwrap_or_default().ends_with("/hop"), "{back}");
    assert!(url_of(&session, &tab).ends_with("/hop"));
    match session.call("history.nav", json!({ "action": "forward", "tab": tab })) {
        Ok(forward) => assert!(forward["url"].as_str().unwrap_or_default().ends_with("/page/landed"), "{forward}"),
        Err(error) => assert_eq!(error["code"], json!("not_actionable"), "{error}"),
    }
    let fresh = session.open(&pages.url("/page/fresh"));
    assert_eq!(session.fails("history.nav", json!({ "action": "forward", "tab": fresh }))["code"], json!("not_actionable"));
    assert_eq!(session.fails("history.nav", json!({ "action": "back", "tab": fresh }))["code"], json!("not_actionable"));
    session.ok("history.nav", json!({ "action": "reload", "tab": fresh }));
    session.ok("history.nav", json!({ "action": "hard_reload", "tab": fresh }));

    let hits = eventually("history to record the visit", || {
        let found = session.ok("history.search", json!({ "query": "landed" }));
        (!ids(&found, "entries", "url").is_empty()).then_some(found)
    });
    assert!(ids(&hits, "entries", "url").iter().any(|url| url.ends_with("/page/landed")), "{hits}");
    let from_cli = session.cli(&["history", "search", "landed"]);
    assert!(from_cli["entries"].is_array(), "{from_cli}");

    let found = session.ok("find.in.page", json!({ "tab": fresh, "text": "orb" }));
    assert_eq!(found["matches"], json!(3), "{found}");
    assert_eq!(found["current"], json!(1));
    assert_eq!(session.ok("find.next", json!({ "tab": fresh }))["current"], json!(2));
    assert_eq!(session.ok("find.previous", json!({ "tab": fresh }))["current"], json!(1));
    assert_eq!(session.ok("find.close", json!({ "tab": fresh }))["closed"], json!(true));

    let zoomed = session.ok("zoom.in", json!({ "tab": fresh }));
    assert!(zoomed["zoom"].as_f64().unwrap_or(1.0) > 1.0, "{zoomed}");
    let out = session.ok("zoom.out", json!({ "tab": fresh }));
    assert!((out["zoom"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-9, "{out}");
    session.ok("zoom.in", json!({ "tab": fresh }));
    assert_eq!(session.ok("zoom.reset", json!({ "tab": fresh }))["zoom"], json!(1.0));

    let source = session.ok("tab.view.source", json!({ "tab": fresh, "maxChars": 40 }));
    assert_eq!(source["truncated"], json!(true), "{source}");
    assert!(
        source["source"].as_str().unwrap_or_default().to_lowercase().contains("<html")
            || source["source"].as_str().unwrap_or_default().starts_with('<')
    );

    let pdf = session.scratch("fresh.pdf");
    let saved = session.ok("tab.save", json!({ "tab": fresh, "output": pdf.display().to_string() }));
    assert!(saved["bytes"].as_u64().unwrap_or(0) > 0, "{saved}");
    let bytes = std::fs::read(&pdf).expect("the PDF was written");
    assert!(bytes.starts_with(b"%PDF"), "not a PDF");

    let print = session.fails("tab.print", json!({ "tab": fresh }));
    assert!(print.to_string().contains("hidden") || print.to_string().contains("window"), "{print}");

    let closed = session.open(&pages.url("/page/closed"));
    session.ok("tab.close", json!({ "tab": closed }));
    let archived = || ids(&session.ok("archive.search", json!({ "query": "closed" })), "entries", "url");
    let removed = session.ok("history.clear", json!({}));
    assert!(removed["removed"].as_u64().unwrap_or(0) >= 1, "{removed}");
    assert!(ids(&session.ok("history.search", json!({ "query": "landed" })), "entries", "url").is_empty());
    assert_eq!((removed["archived"].as_u64(), archived().len()), (Some(0), 1), "closed tabs stay unless they are named");
    let removed = session.ok("history.clear", json!({ "archive": true }));
    assert!(removed["archived"].as_u64() >= Some(1), "{removed}");
    assert!(archived().is_empty());
    eventually("no address to stay on disk", || {
        let kept = |name: &str| std::fs::read_to_string(session.data_file(name)).unwrap_or_default().contains("/page/closed");
        (!kept("state.json") && !kept("state.previous.json")).then_some(())
    });

    session.ok("app.quit", json!({}));
    assert!(session.exited(Duration::from_secs(20)), "app.quit did not end the process");
}

#[test]
fn going_back_during_a_load_reports_where_it_went() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/slow-return"));
    session.ok("navigate", json!({ "url": pages.url("/busy"), "tab": tab, "waitUntil": "commit", "snapshot": false }));
    let back = session.ok("history.nav", json!({ "action": "back", "tab": tab }));
    assert!(back["url"].as_str().unwrap_or_default().ends_with("/slow-return"), "{back}");
    assert_eq!(back["title"], json!("slow return"), "{back}");
    assert_eq!(back["loaded"], json!(true), "{back}");
}

#[test]
fn shown_tabs_become_current_and_back_history_survives_a_restart() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let first = session.open(&pages.url("/page/first"));
    session.ok("navigate", json!({ "tab": first, "url": pages.url("/page/second") }));
    let other = session.open(&pages.url("/page/other"));
    assert_eq!(session.ok("session.info", json!({}))["tab"], json!(other));
    session.ok("tab.show", json!({ "tab": first }));
    assert_eq!(session.ok("session.info", json!({}))["tab"], json!(first));
    session.ok("tab.show", json!({ "tab": other }));
    assert_eq!(session.ok("session.info", json!({}))["tab"], json!(other));

    session.relaunch();
    session.ok("tab.show", json!({ "tab": first }));
    eventually("the restored tab to wake", || {
        let listed = user_tabs(&session);
        let live = listed.iter().find(|t| t["tab"] == json!(first)).cloned();
        live.filter(|t| t["sleeping"] == json!(false) && t["url"].as_str().unwrap_or_default().ends_with("/page/second")).map(|_| ())
    });
    eventually("the way back", || session.call("history.nav", json!({ "action": "back", "tab": first })).ok());
    eventually("the restored tab to go back to the first page", || url_of(&session, &first).ends_with("/page/first").then_some(()));
    assert!(session.data_file("tab-history.json").exists());
}

#[test]
fn favorites_folders_groups_splits_and_peek() {
    let pages = Pages::start();
    let session = Session::launch();
    let alpha = session.open(&pages.url("/page/alpha"));
    let beta = session.open(&pages.url("/page/beta"));
    let gamma = session.open(&pages.url("/page/gamma"));

    let favorite = session.ok("favorite.add", json!({ "url": pages.url("/page/kept"), "title": "Kept" }));
    let favorite_id = favorite["favorite"].as_str().expect("favorite id").to_owned();
    assert!(favorite_id.starts_with('b'), "{favorite}");
    session.ok("favorite.add", json!({ "tab": alpha }));
    let listed = session.ok("favorites.list", json!({}));
    assert_eq!(ids(&listed, "favorites", "favorite").len(), 2, "{listed}");
    session.ok("favorite.remove", json!({ "favorite": favorite_id }));
    assert_eq!(ids(&session.ok("favorites.list", json!({})), "favorites", "favorite").len(), 1);

    let folder = session.ok("folder.create", json!({ "name": "Reading", "tabs": [alpha] }));
    let folder_id = folder["folder"].as_str().expect("folder id").to_owned();
    assert!(folder["tabs"].as_array().is_some_and(|tabs| tabs.contains(&json!(alpha))), "{folder}");
    assert_eq!(session.ok("folder.rename", json!({ "folder": folder_id, "name": "Later" }))["name"], json!("Later"));
    assert_eq!(session.ok("folder.color", json!({ "folder": folder_id, "color": "blue" }))["color"], json!("blue"));
    assert_eq!(session.ok("folder.collapse", json!({ "folder": folder_id }))["collapsed"], json!(true));
    let deleted = session.ok("folder.delete", json!({ "folder": folder_id, "keepTabs": true }));
    assert_eq!(deleted["closed"], json!([]));
    assert!(user_tabs(&session).iter().any(|t| t["tab"] == json!(alpha)));

    let group = session.ok("group.create", json!({ "name": "Compare prices", "tabs": [beta] }));
    let group_id = group["folder"].as_str().expect("group id").to_owned();
    assert!(group_id.starts_with('g'), "{group}");
    let closed = session.ok("group.close", json!({ "group": group_id, "archive": true }));
    assert!(closed["closed"].as_array().is_some_and(|tabs| tabs.contains(&json!(beta))), "{closed}");

    let split = session.ok("split.create", json!({ "tabs": [alpha, gamma], "layout": "columns" }));
    let split_id = split["split"].as_str().expect("split id").to_owned();
    assert_eq!(split["layout"], json!("columns"));
    let delta = session.open(&pages.url("/page/delta"));
    let grown = session.ok("split.add", json!({ "split": split_id, "tab": delta }));
    assert_eq!(grown["tabs"].as_array().map(Vec::len), Some(3), "{grown}");
    let first = grown["focused"].clone();
    let moved = session.ok("split.focus.next", json!({}));
    assert_ne!(moved["focused"], first, "{moved}");
    assert_eq!(session.ok("split.focus.previous", json!({}))["focused"], first);
    let shrunk = session.ok("split.remove", json!({ "split": split_id, "tab": delta }));
    assert_eq!(shrunk["tabs"].as_array().map(Vec::len), Some(2), "{shrunk}");
    let separated = session.ok("split.close", json!({ "split": split_id }));
    assert_eq!(separated["tabs"].as_array().map(Vec::len), Some(2), "{separated}");

    session.ok("tab.goto", json!({ "index": 1 }));
    let paired = session.ok("split.add", json!({}));
    assert_eq!(paired["tabs"].as_array().map(Vec::len), Some(2), "the shortcut form pairs the current tab with a new one: {paired}");
    let paired_id = paired["split"].as_str().expect("split id").to_owned();
    let widened = session.ok("split.add", json!({}));
    assert_eq!(widened["split"], json!(paired_id), "{widened}");
    assert_eq!(widened["tabs"].as_array().map(Vec::len), Some(3), "{widened}");
    let narrowed = session.ok("split.remove", json!({}));
    assert_eq!(narrowed["tabs"].as_array().map(Vec::len), Some(2), "the focused pane leaves: {narrowed}");
    session.ok("split.close", json!({ "split": paired_id }));

    let peeked = session.ok("peek", json!({ "url": pages.url("/page/peeked") }));
    assert_eq!(peeked["mode"], json!("panel"));
    let peek_tab = peeked["tab"].as_str().expect("peek tab").to_owned();
    assert_eq!(session.ok("peek.close", json!({}))["closed"], json!(peek_tab));
    session.ok("peek", json!({ "url": pages.url("/page/kept-open"), "mode": "pip" }));
    let expanded = session.ok("peek.expand", json!({}));
    let kept = expanded["tab"].as_str().expect("expanded tab").to_owned();
    assert!(user_tabs(&session).iter().any(|t| t["tab"] == json!(kept)), "the expanded peek joins Today");
}

#[test]
fn engines_boosts_and_shortcuts_round_trip() {
    let session = Session::launch();
    let engines = session.ok("engines.list", json!({}));
    let original = engines["engines"]
        .as_array()
        .and_then(|list| list.iter().find(|e| e["default"] == json!(true)))
        .and_then(|e| e["keyword"].as_str())
        .expect("a default engine")
        .to_owned();
    session.ok("engine.add", json!({ "keyword": "fx", "name": "Fixture", "url": "http://127.0.0.1/search?q=%s" }));
    let changed = session.ok("engine.set", json!({ "keyword": "fx", "newKeyword": "fy", "default": true }));
    assert_eq!(changed["keyword"], json!("fy"));
    assert_eq!(changed["default"], json!(true));
    session.ok("engine.set", json!({ "keyword": original, "default": true }));
    session.ok("engine.remove", json!({ "keyword": "fy" }));
    assert!(!ids(&session.ok("engines.list", json!({})), "engines", "keyword").contains(&"fy".to_owned()));
    let from_cli = session.cli(&["engines", "list"]);
    assert!(ids(&from_cli, "engines", "keyword").contains(&original), "{from_cli}");

    let boost = session.ok("boost.add", json!({ "name": "Calm", "domain": "127.0.0.1", "css": "body { background: #eeeeee; }" }));
    let boost_id = boost["boost"].as_str().expect("boost id").to_owned();
    assert_eq!(session.ok("boost.off", json!({ "boost": boost_id }))["enabled"], json!(false));
    assert_eq!(session.ok("boost.on", json!({ "boost": "Calm" }))["enabled"], json!(true));
    assert!(ids(&session.ok("boosts.list", json!({})), "boosts", "boost").contains(&boost_id));

    let shortcuts = session.ok("shortcuts.list", json!({}));
    assert!(ids(&shortcuts, "shortcuts", "key").contains(&"tab.reopen".to_owned()), "{shortcuts}");
    let set = session.ok("shortcuts.set", json!({ "key": "tab.reset", "shortcut": "Cmd+Shift+Y" }));
    assert_eq!(set["shortcut"], json!("Cmd+Shift+Y"));
    session.ok("shortcuts.unset", json!({ "key": "tab.reset" }));
    let reset = session.ok("shortcuts.reset", json!({ "all": true }));
    assert!(reset["reset"].as_array().is_some_and(|keys| keys.contains(&json!("tab.reset"))), "{reset}");

    let replies = session.mcp(
        &["--profile", "full"],
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "engines_list", "arguments": {} } }),
        ],
    );
    let names: Vec<&str> = replies[1]["result"]["tools"].as_array().expect("tools").iter().filter_map(|t| t["name"].as_str()).collect();
    for name in ["history_search", "split_create", "peek", "tab_pin", "zoom_in", "find_in_page", "shortcuts_list"] {
        assert!(names.contains(&name), "{name} missing from {names:?}");
    }
    assert_ne!(replies[2]["result"]["isError"], json!(true), "{}", replies[2]);
}

#[cfg(unix)]
#[test]
fn a_sleeping_tab_ends_its_page_process() {
    let pages = Pages::start();
    let session = Session::launch();
    let process = |tab: &str| {
        eventually("the process of the page", || session.call("perf.metrics", json!({ "tab": tab })).ok()?["process"].as_u64()).to_string()
    };
    let runs = |process: &str| {
        let asked = std::process::Command::new("/bin/kill").args(["-0", process]).stderr(std::process::Stdio::null()).status();
        asked.expect("ask for a process").success()
    };
    let sleepy = session.open(&pages.url("/page/sleepy"));
    let cover = session.open(&pages.url("/page/cover"));
    let (asleep, awake) = (process(&sleepy), process(&cover));
    assert_ne!(asleep, awake);
    assert_eq!(session.ok("tab.sleep", json!({ "tab": sleepy }))["state"], json!("asleep"));
    eventually("the page process to end", || (!runs(&asleep)).then_some(()));
    assert!(runs(&awake), "the tab in use keeps its process");
    session.ok("tab.wake", json!({ "tab": sleepy }));
    eventually("the woken tab to load", || url_of(&session, &sleepy).ends_with("/page/sleepy").then_some(()));
    assert_ne!(process(&sleepy), asleep, "a new page process");
}

#[cfg(target_os = "linux")]
#[test]
fn a_sleeping_tab_leaves_the_tabs_alone_that_share_its_page_process() {
    let pages = Pages::start();
    let session = Session::launch();
    let process =
        |tab: &str| eventually("the process of the page", || session.call("perf.metrics", json!({ "tab": tab })).ok()?["process"].as_u64());
    let moved = session.open(&pages.url("/page/moved"));
    session.ok("navigate", json!({ "tab": moved, "url": pages.url("/page/elsewhere").replace("127.0.0.1", "localhost") }));
    let sleepy = session.open(&pages.url("/page/sleepy"));
    let shown = session.open(&pages.url("/page/shown"));
    assert_eq!(process(&sleepy), process(&shown), "the engine gives both tabs the process that the first page left");
    session.ok("evaluate", json!({ "tab": shown, "js": "document.body.dataset.kept = 'yes'; 0" }));
    assert_eq!(session.ok("tab.sleep", json!({ "tab": sleepy }))["state"], json!("asleep"));
    std::thread::sleep(Duration::from_secs(1));
    let kept = session.ok("evaluate", json!({ "tab": shown, "js": "document.body.dataset.kept" }));
    assert_eq!(kept["value"], json!("yes"), "the shown page went on running");
}

#[test]
fn a_page_holds_input_only_after_a_field_changed() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/form"));
    let holds = |change: &str, undo: &str| {
        let run = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
        run(change);
        let held = run(orbweave::commands::browse::lifecycle::HOLDS_INPUT);
        run(undo);
        held
    };
    assert_eq!(holds("return 0", "return 0"), json!(false));
    let field = |id: &str| format!("const field = document.getElementById(\"{id}\");");
    for (id, change, undo) in [
        ("text", "field.value = \"typed\"", "field.value = \"set\""),
        ("box", "field.checked = false", "field.checked = true"),
        ("area", "field.value = \"\"", "field.value = \"kept\""),
        ("first", "field.selectedIndex = 1", "field.selectedIndex = 0"),
        ("preset", "field.selectedIndex = 0", "field.selectedIndex = 1"),
        ("editor", "field.textContent = \"draft\"", "field.textContent = \"\""),
        (
            "frame",
            "field.contentDocument.getElementById(\"inner\").value = \"typed\"",
            "field.contentDocument.getElementById(\"inner\").value = \"\"",
        ),
    ] {
        assert_eq!(holds(&format!("{} {change}", field(id)), &format!("{} {undo}", field(id))), json!(true), "{id}");
    }
    assert_eq!(holds(&format!("{} field.value = \"token\"", field("hidden")), "return 0"), json!(false));
}

fn fell_asleep(session: &Session, tab: &str) -> bool {
    let slept = session.ok("events.read", json!({ "types": ["tab_slept"] }));
    slept["events"].as_array().is_some_and(|events| events.iter().any(|event| event["data"]["tab"] == json!(tab)))
}

#[test]
fn typed_text_keeps_a_tab_awake_until_it_is_gone() {
    let pages = Pages::start();
    let log = support::TempDir::new("sleep-log");
    let log = log.path().join("bench.jsonl").display().to_string();
    let session = Session::launch_with(&[("ORBWEAVE_BENCH_LOG", &log), ("ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S", "2")], |_| {});
    let typed = session.open(&pages.url("/form"));
    let write = |text: &str| {
        let js = format!("document.getElementById(\"text\").value = \"{text}\"; return 0");
        session.ok("evaluate", json!({ "tab": typed, "js": js }));
    };
    write("half a letter");
    let plain = session.open(&pages.url("/page/plain"));
    session.open(&pages.url("/page/cover"));
    eventually("the untouched tab to sleep on the timer", || fell_asleep(&session, &plain).then_some(()));
    std::thread::sleep(Duration::from_secs(4));
    assert!(!fell_asleep(&session, &typed), "the timer spares a tab with typed text");
    assert_eq!(session.ok("tabs.sleep.others", json!({}))["slept"], json!([]));
    write("set");
    eventually("the tab to sleep once the text is gone", || fell_asleep(&session, &typed).then_some(()));
}

#[test]
fn sleep_dialogs_downloads_windows_and_pages() {
    let pages = Pages::start();
    let session = Session::launch();
    save_at_home(&session);
    let sleepy = session.open(&pages.url("/page/sleepy"));
    session.open(&pages.url("/page/awake"));
    assert_eq!(session.ok("tab.sleep", json!({ "tab": sleepy }))["state"], json!("asleep"));
    assert_ne!(session.ok("tab.wake", json!({ "tab": sleepy }))["state"], json!("asleep"));
    assert_eq!(session.ok("tab.keep.awake", json!({ "tab": sleepy, "state": "on" }))["keepAwake"], json!(true));
    let slept = session.ok("tabs.sleep.others", json!({}));
    let slept_ids: Vec<String> =
        slept["slept"].as_array().map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    assert!(!slept_ids.contains(&sleepy), "a kept awake tab never sleeps: {slept}");

    session.open(&pages.url("/alert"));
    let answered = eventually("the alert to reach the user", || session.call("permission.respond", json!({ "allow": true })).ok());
    assert_eq!(answered["kind"], json!("alert"), "{answered}");

    let before = user_tabs(&session).len();
    session.open(&pages.url("/popup"));
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(user_tabs(&session).len(), before + 1, "a pop-up without a click is blocked");

    session.ok("tab.open", json!({ "url": pages.url("/report.txt"), "background": false, "waitUntil": "none" }));
    let done = downloaded(&session, "report.txt");
    let file = std::path::PathBuf::from(done["path"].as_str().expect("where the download landed"));
    assert_eq!(file.parent().and_then(|dir| dir.file_name()), Some("Downloads".as_ref()), "{done}");
    if !cfg!(windows) {
        assert!(file.starts_with(session.home()), "{done}");
    }
    assert_eq!(std::fs::read_to_string(&file).expect("the download landed in Downloads"), "synthetic report for the download test\n");
    let download_id = done["download"].as_str().expect("download id").to_owned();
    let finished = eventually("the download_done event", || {
        let events = session.ok("events.read", json!({ "types": ["download_done"] }));
        events["events"].as_array().filter(|list| !list.is_empty()).cloned()
    });
    assert_eq!(finished[0]["data"]["download"], json!(download_id), "{finished:?}");
    session.ok("download.retry", json!({ "download": download_id }));
    let cleared = eventually("the retried download to finish", || {
        let listed = session.ok("downloads.show", json!({}));
        let busy = listed["downloads"].as_array().is_some_and(|list| list.iter().any(|d| d["state"] == json!("in_progress")));
        (!busy).then(|| session.ok("downloads.clear", json!({})))
    });
    assert!(cleared["cleared"].as_array().is_some_and(|list| list.contains(&json!(download_id))), "{cleared}");

    let window = session.ok("window.new", json!({}));
    assert!(window["window"].as_u64().unwrap_or(0) >= 2, "{window}");
    let quick = session.ok("window.quick", json!({ "url": pages.url("/page/quick") }));
    let quick_window = quick["window"].as_u64().expect("quick window");
    session.ok("window.close", json!({ "window": quick_window }));

    assert_eq!(session.ok("sidebar.toggle", json!({}))["hidden"], json!(true));
    assert_eq!(session.ok("sidebar.toggle", json!({ "hidden": false }))["hidden"], json!(false));
    session.ok("sidebar.focus", json!({}));
    session.ok("palette.open", json!({ "mode": "current" }));

    let settings = session.ok("settings.show", json!({ "section": "search" }));
    assert!(settings["url"].as_str().unwrap_or_default().contains("settings"), "{settings}");
    let library = session.ok("library.show", json!({}));
    let history = session.ok("history.show", json!({}));
    assert_eq!(library["tab"], history["tab"], "the library opens once");
}

#[test]
fn a_dialog_in_a_users_tab_answers_page_tools_at_once() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/confirm"));
    let asked = support::OwnTime::of(session.process());
    let clicked = session.ok("click", json!({ "tab": tab, "target": "text:Ask" }));
    assert!(asked.elapsed() < Duration::from_secs(10), "the click waited for the dialog: {clicked}");
    let events = clicked["events"].as_array().cloned().unwrap_or_default();
    assert!(events.iter().any(|line| line.as_str().is_some_and(|line| line.starts_with("dialog confirm"))), "{clicked}");
    let blocked = session.fails("evaluate", json!({ "tab": tab, "js": "document.title" }));
    assert_eq!(blocked["code"], json!("dialog_open"), "{blocked}");
    assert!(blocked["hint"].as_str().is_some_and(|hint| hint.starts_with("permission_respond")), "{blocked}");
    let answered = session.ok("permission.respond", json!({ "allow": true }));
    assert_eq!(answered["kind"], json!("confirm"), "{answered}");
    let title = eventually("the page to see the answer", || {
        session.call("evaluate", json!({ "tab": tab, "js": "document.title" })).ok().filter(|value| value["value"] == json!("true"))
    });
    assert_eq!(title["value"], json!("true"));
}

#[test]
fn addresses_and_files_given_at_launch_open_once() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let file = session.scratch("fern care.html");
    std::fs::write(&file, "<title>Fern care</title><p>Water them.").expect("a page");
    let file = file.to_str().expect("a path").to_owned();
    let open = |session: &Session, part: &str| {
        let list = session.ok("tabs.list", json!({}));
        list["tabs"].as_array().into_iter().flatten().filter(|tab| tab["url"].as_str().is_some_and(|url| url.contains(part))).count()
    };
    let (first, second, third) = (pages.url("/page/first"), pages.url("/page/second"), pages.url("/page/third"));

    session.relaunch_at(&[&first, &file]);
    eventually("both to open", || (open(&session, "/page/first") > 0 && open(&session, "fern%20care.html") > 0).then_some(()));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((open(&session, "/page/first"), open(&session, "fern%20care.html")), (1, 1));

    session.launch_again(&[&second]);
    session.launch_again(&["--new-window", &third]);
    eventually("the later addresses", || (open(&session, "/page/second") == 1 && open(&session, "/page/third") == 1).then_some(()));
}

#[test]
fn a_dialog_that_holds_up_a_load_ends_the_wait() {
    let pages = Pages::start();
    let session = Session::launch();
    let url = pages.url("/early-alert");
    let answered = |tab: &str| {
        session.ok("permission.respond", json!({ "allow": true }));
        eventually("the page to finish after the answer", || {
            session.call("evaluate", json!({ "tab": tab, "js": "document.title" })).ok().filter(|value| value["value"] == json!("answered"))
        });
    };

    let opened = session.ok("tab.open", json!({ "url": url, "background": false, "timeout": 60000 }));
    assert_eq!(opened["dialog"], json!("alert \"hold on\""), "{opened}");
    let tab = opened["tab"].as_str().expect("tab id").to_owned();
    answered(&tab);

    let moved = session.ok("navigate", json!({ "tab": tab, "url": url, "timeout": 60000 }));
    assert_eq!(moved["dialog"], json!("alert \"hold on\""), "{moved}");
    answered(&tab);

    session.open(&pages.url("/page/front"));
    assert_eq!(session.ok("tab.sleep", json!({ "tab": tab }))["state"], json!("asleep"));
    let woken = session.fails("evaluate", json!({ "tab": tab, "js": "document.title" }));
    assert_eq!(woken["code"], json!("dialog_open"), "{woken}");
    answered(&tab);

    let plain = session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/plain") }));
    assert!(plain.get("dialog").is_none(), "{plain}");
}

#[test]
fn navigate_never_reports_the_page_it_is_leaving() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/start"));
    for round in 0..40u64 {
        session.ok("navigate", json!({ "tab": tab, "url": pages.url(&format!("/page/left{round}")), "waitUntil": "none" }));
        std::thread::sleep(Duration::from_millis(round * 2));
        let target = pages.url(&format!("/page/kept{round}"));
        let moved = session.ok("navigate", json!({ "tab": tab, "url": target, "snapshot": false }));
        let seen = session.ok("evaluate", json!({ "tab": tab, "js": "location.href + ' ' + document.readyState" }));
        assert_eq!(seen["value"], json!(format!("{target} complete")), "round {round}: {moved}");
    }
}

#[test]
fn boosts_follow_their_switch_across_reloads() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/boosted"));
    let color = |session: &Session| {
        session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        session.ok("evaluate", json!({ "tab": tab, "js": "getComputedStyle(document.querySelector('h1')).color" }))["value"].clone()
    };
    let plain = color(&session);
    let boost = session.ok("boost.add", json!({ "name": "Red", "domain": "127.0.0.1", "css": "h1 { color: rgb(255, 0, 0); }" }));
    assert_eq!(color(&session), json!("rgb(255, 0, 0)"), "a new Boost stays on after a reload");
    session.ok("boost.off", json!({ "boost": boost["boost"] }));
    assert_eq!(color(&session), plain, "a Boost that is off stays off after a reload");
    session.ok("boost.on", json!({ "boost": "Red" }));
    assert_eq!(color(&session), json!("rgb(255, 0, 0)"), "a Boost turned back on applies after a reload");
}

fn seed_vault(data: &std::path::Path, secret_url: &str) {
    let mut state = State::default();
    let vault = state.add_space("Vault", "v");
    state.space_mut(&vault).expect("vault").policy.agent_access = Some(AgentAccess::Off);
    let tab = Tab { id: "t1".into(), title: "secret".into(), ..Tab::new(secret_url) };
    state.open_tab(&vault, tab, Section::Today, None, None).expect("vault tab");
    state.create_folder(&vault, "Private", Section::Pinned, None).expect("vault folder");
    state.archive.push(ArchivedTab {
        id: "a1".into(),
        url: secret_url.to_owned(),
        title: "secret archived".into(),
        space_id: vault,
        archived_ms: orbweave_sys::now_ms(),
        favicon: None,
    });
    orbweave_core::store::Store::new(data).save_state(&state).expect("seed the state");
}

fn denied(result: Result<serde_json::Value, serde_json::Value>) -> serde_json::Value {
    match result {
        Ok(value) => panic!("an agent got into the Vault: {value}"),
        Err(error) => {
            assert_eq!(error["code"], json!("denied_by_policy"), "{error}");
            error
        }
    }
}

#[test]
fn agents_stay_out_of_spaces_they_cannot_use() {
    let pages = Pages::start();
    let secret = pages.url("/page/secret");
    let session = Session::launch_seeded(|data| seed_vault(data, &secret));
    let user = session.open(&pages.url("/page/shared"));
    let listed = user_tabs(&session);
    assert!(listed.iter().any(|t| t["tab"] == json!("t1")), "the user sees the Vault tab: {listed:?}");
    let home = listed.iter().find(|t| t["tab"] == json!(user)).and_then(|t| t["space"].as_str()).expect("home Space").to_owned();

    assert!(ids(&session.ok("archive.search", json!({ "query": "secret" })), "entries", "entry").contains(&"a1".to_owned()));
    let hidden = session.agent("archive.search", json!({ "query": "secret" })).expect("archive search");
    assert!(ids(&hidden, "entries", "entry").is_empty(), "the agent read the Vault archive: {hidden}");
    denied(session.agent("archive.restore", json!({ "entry": "a1" })));
    let vault = listed.iter().find(|t| t["tab"] == json!("t1")).and_then(|t| t["space"].as_str()).expect("the Vault").to_owned();
    let saved = session.ok("reading.add", json!({ "tab": "t1" }));
    assert_eq!(saved["space"], json!(vault), "a page is saved in its tab's Space: {saved}");
    let hidden = session.agent("reading.list", json!({})).expect("reading list");
    assert!(ids(&hidden, "entries", "item").is_empty(), "the agent read the Vault reading list: {hidden}");
    denied(session.agent("reading.add", json!({ "tab": "t1" })));
    for (id, args) in [("reading.list", json!({ "space": vault })), ("reading.add", json!({ "url": secret, "space": vault }))] {
        let error = session.agent(id, args).expect_err("the Vault is hidden from agents");
        assert_eq!(error["code"], json!("not_found"), "{id}: {error}");
    }
    denied(session.agent("reading.mark", json!({ "item": saved["item"] })));
    denied(session.agent("reading.remove", json!({ "item": saved["item"] })));
    denied(session.agent("tab.move", json!({ "tab": "t1", "space": home })));
    denied(session.agent("tab.duplicate", json!({ "tab": "t1" })));
    denied(session.agent("folder.rename", json!({ "folder": "f1", "name": "Open" })));
    denied(session.agent("split.create", json!({ "tabs": [user, "t1"] })));
    denied(session.agent("tab.view.source", json!({ "tab": user })));
    denied(session.agent("find.in.page", json!({ "tab": user, "text": "orb" })));
    let held = session.agent("tab.duplicate", json!({ "tab": user })).expect_err("duplicating a user tab needs approval");
    assert_eq!(held["code"], json!("approval_required"), "a user tab raises Manage to Sensitive: {held}");
    let approval = held["hint"].as_str().and_then(|hint| hint.strip_prefix("approval_wait id=")).expect("approval id").to_owned();
    session.ok("approval.respond", json!({ "id": approval, "decision": "allow_once" }));
    let copy = session.agent("tab.duplicate", json!({ "tab": user })).expect("duplicate a tab of a Space the agent may use");
    let copy_id = copy["tab"].as_str().expect("copy id").to_owned();
    assert!(!user_tabs(&session).iter().any(|t| t["tab"] == json!(copy_id)), "an agent copy stays out of the user's sidebar");

    let found = eventually("the agent copy to load", || {
        session.agent("find.in.page", json!({ "tab": copy_id, "text": "orb" })).ok().filter(|found| found["matches"] == json!(3))
    });
    assert_eq!(found["current"], json!(1));
    assert_eq!(session.agent("find.next", json!({ "tab": copy_id })).expect("find next")["current"], json!(2));
    assert_eq!(session.fails("find.next", json!({ "tab": copy_id }))["code"], json!("not_found"), "the user has no search open there");
    assert_eq!(session.agent("find.close", json!({ "tab": copy_id })).expect("find close")["closed"], json!(true));
}

#[test]
fn read_only_spaces_let_agents_open_read_clone_and_close_but_not_act() {
    let pages = Pages::start();
    let session = Session::launch();
    let space =
        session.ok("space.create", json!({ "name": "Research", "ephemeral": false }))["space"].as_str().expect("space id").to_owned();
    session.ok("space.access", json!({ "space": space, "level": "read_only" }));
    let user = session.ok("tab.open", json!({ "url": pages.url("/page/user"), "space": space, "background": false }))["tab"]
        .as_str()
        .expect("user tab")
        .to_owned();

    let opened = session.agent("tab.open", json!({ "url": pages.url("/page/agent"), "space": space })).expect("open a background tab");
    let tab = opened["tab"].as_str().expect("agent tab").to_owned();
    let text = eventually("the agent tab to load", || session.agent("text", json!({ "tab": tab })).ok());
    assert!(text["text"].as_str().unwrap_or_default().contains("orb weaver"), "{text}");
    let read = session.agent("read", json!({ "url": pages.url("/page/read"), "space": space })).expect("read a page");
    assert!(read["content"].as_str().unwrap_or_default().contains("orb weaver"), "{read}");
    let clone = session.agent("tab.clone", json!({ "tab": user })).expect("clone the user's tab to read it");
    assert!(clone["tab"].as_str().is_some_and(|id| id != user), "{clone}");

    let click = denied(session.agent("click", json!({ "tab": tab, "target": "text:agent" })));
    assert!(click["message"].as_str().unwrap_or_default().contains("read only"), "{click}");
    denied(session.agent("navigate", json!({ "tab": tab, "url": pages.url("/page/elsewhere") })));
    denied(session.agent("tab.close", json!({ "tab": user })));
    session.agent("tab.close", json!({ "tab": tab })).expect("close its own tab");
    let closed = session.ok("events.read", json!({ "types": ["tab.closed"], "tabs": [tab] }));
    assert_eq!(closed["events"].as_array().map(Vec::len), Some(1), "one tab.closed per close: {closed}");
    assert!(
        session.ok("tabs.list", json!({ "scope": "all" }))["tabs"]
            .as_array()
            .is_some_and(|tabs| !tabs.iter().any(|t| t["tab"] == json!(tab)))
    );
}

#[test]
fn shields_block_filter_list_matches_until_the_site_is_allowed() {
    let pages = Pages::start();
    let session = Session::launch_seeded(|data| {
        let filters = data.join("filters");
        std::fs::create_dir_all(&filters).expect("filters folder");
        std::fs::write(filters.join("easylist.txt"), "! synthetic list\n/ad-asset.js\n##.sponsor-box\n").expect("list");
        std::fs::write(filters.join("easyprivacy.txt"), "||tracker.invalid^\n").expect("list");
    });
    let ready = eventually("the filter lists to be applied", || {
        let status = session.ok("shields.status", json!({}));
        (status["ready"] == json!(true)).then_some(status)
    });
    let easylist = ready["lists"]
        .as_array()
        .and_then(|lists| lists.iter().find(|list| list["name"] == json!("easylist")).cloned())
        .unwrap_or_default();
    assert_eq!((easylist["rules"].clone(), easylist["converted"].clone()), (json!(2), json!(2)), "{ready}");

    let tab = session.open(&pages.url("/shielded"));
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    assert_eq!(probe("document.documentElement.dataset.ad === 'loaded'"), json!(false), "the matching script is blocked");
    assert_eq!(probe("getComputedStyle(document.querySelector('.sponsor-box')).display"), json!("none"), "the element is hidden");

    let site = session.ok("shields.site", json!({ "tab": tab, "state": "down" }));
    assert_eq!(site["siteEnabled"], json!(false), "{site}");
    session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
    eventually("the script to load with Shields down", || {
        (probe("document.documentElement.dataset.ad === 'loaded'") == json!(true)).then_some(true)
    });
    assert_eq!(probe("getComputedStyle(document.querySelector('.sponsor-box')).display"), json!("block"));
    assert_eq!(session.ok("shields.status", json!({ "tab": tab }))["sitesOff"], json!([site["site"].clone()]));
}

#[test]
fn links_lose_tracking_parameters_and_pages_see_global_privacy_control() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/shielded?id=7&utm_source=mail&fbclid=abc#top"));
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    let clean = pages.url("/shielded?id=7#top");
    eventually("the cleaned address", || (probe("location.href") == json!(clean)).then_some(true));
    let page = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone();
    assert_eq!(page("navigator.globalPrivacyControl === true"), json!(true));

    session.ok("settings.set", json!({ "key": "privacy.clean_links", "value": false }));
    session.ok("settings.set", json!({ "key": "privacy.global_privacy_control", "value": false }));
    let tracked = pages.url("/shielded?utm_campaign=spring");
    session.ok("navigate", json!({ "tab": tab, "url": tracked }));
    eventually("the untouched address", || (probe("location.href") == json!(tracked)).then_some(true));
    assert_eq!(page("navigator.globalPrivacyControl === true"), json!(false));
}

#[test]
fn clicked_links_lose_tracking_parameters_and_frames_keep_theirs() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/tagged"));
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    let framed = "document.getElementById('frame').contentWindow.location.href";
    eventually("the tagged frame", || (probe(framed) == json!(pages.url("/page/framed?utm_source=ad"))).then_some(true));
    assert_eq!(probe("location.href"), json!(pages.url("/tagged")), "a tagged frame never moves the page");

    probe("document.getElementById('out').click()");
    let clean = pages.url("/page/linked?id=1#part");
    eventually("the cleaned link", || (probe("location.href") == json!(clean)).then_some(true));
}

#[cfg(target_os = "linux")]
#[test]
fn redirects_and_scripted_moves_lose_tracking_parameters() {
    let pages = Pages::start();
    let session = Session::launch();
    let start = pages.url("/page/start");
    let tab = session.open(&start);
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    let arrives = |path: &str| {
        let url = pages.url(path);
        eventually(&url, || (probe("document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(()));
    };
    let run = |js: &str| probe(&format!("setTimeout(() => {{ {js} }}, 50); 0"));
    let back = || session.ok("history.nav", json!({ "tab": tab, "action": "back" }));

    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/redirect") }));
    arrives("/page/landed?id=1");
    back();
    arrives("/page/start");
    run("location.href = '/page/pushed?id=2&utm_source=x'");
    arrives("/page/pushed?id=2");
    run("location.replace('/page/replaced?utm_source=x')");
    arrives("/page/replaced");
    back();
    arrives("/page/start");
    run("location.href = '/redirect'");
    arrives("/page/landed?id=1");
    probe("window.old = true");
    run("location.replace('/redirect?again=1')");
    eventually("the page to be replaced", || (probe("window.old === undefined") == json!(true)).then_some(()));
    arrives("/page/landed?id=1");
    back();
    arrives("/page/start");
    session.fails("history.nav", json!({ "tab": tab, "action": "back" }));

    session.ok("settings.set", json!({ "key": "privacy.clean_links", "value": false }));
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/redirect") }));
    arrives("/page/landed?id=1&utm_source=x");
}

#[test]
fn a_redirect_ends_at_a_clean_address_where_the_system_lets_it() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/page/start"));
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/redirect") }));
    let landed = pages.url(REDIRECT_LANDS_AT);
    eventually(&landed, || {
        let at = session.call("evaluate", json!({ "tab": tab, "js": "document.readyState + ' ' + location.href" })).ok()?;
        (at["value"] == json!(format!("complete {landed}"))).then_some(())
    });
}

#[test]
fn a_page_that_insists_on_tracking_parameters_still_works() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/insists"));
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    let shows = |url: &str| {
        eventually(url, || (probe("document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(()));
    };
    let insisted = pages.url("/insists?utm_source=x");
    shows(&insisted);
    std::thread::sleep(Duration::from_millis(500));
    shows(&insisted);

    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/scripted") }));
    let scripted = pages.url("/scripted?utm_source=x");
    shows(&scripted);
    std::thread::sleep(Duration::from_millis(500));
    shows(&scripted);
}

#[test]
fn compiled_filter_lists_are_cached_replaced_and_switched_off() {
    let pages = Pages::start();
    let mut session = Session::launch_seeded(|data| {
        std::fs::create_dir_all(data.join("filters")).expect("filters folder");
        std::fs::write(data.join("filters/easylist.txt"), "/ad-asset.js\n").expect("list");
    });
    let cached = |session: &Session| -> Vec<String> {
        let files = std::fs::read_dir(session.data_file("content-rules")).into_iter().flatten().flatten();
        files.map(|file| file.file_name().to_string_lossy().into_owned()).filter(|name| name.contains("easylist")).collect()
    };
    let ready = |session: &Session| {
        eventually("the filter lists", || (session.ok("shields.status", json!({}))["ready"] == json!(true)).then_some(()));
    };
    let loaded = |session: &Session| {
        let tab = session.open(&pages.url("/shielded"));
        session.ok("evaluate", json!({ "tab": tab, "js": "document.documentElement.dataset.ad === 'loaded'" }))["value"].clone()
    };
    ready(&session);
    let first = cached(&session);
    assert_eq!(first.len(), usize::from(COMPILED_LISTS_ARE_FILES), "{first:?}");

    session.relaunch();
    ready(&session);
    assert_eq!(cached(&session), first, "an unchanged list keeps its compiled file");
    assert_eq!(loaded(&session), json!(false), "the cached list still blocks");

    std::fs::write(session.data_file("filters/easylist.txt"), "/ad-asset.js\n||tracker.invalid^\n").expect("list");
    session.relaunch();
    ready(&session);
    if COMPILED_LISTS_ARE_FILES {
        let changed = || cached(&session).len() == 1 && cached(&session) != first;
        eventually("the new compiled list in place of the old one", || changed().then_some(()));
    }
    assert_eq!(loaded(&session), json!(false), "the new list blocks");

    session.ok("settings.set", json!({ "key": "privacy.block_trackers", "value": false }));
    assert_eq!(loaded(&session), json!(true), "nothing is blocked once the setting is off");
}

#[test]
fn fingerprinting_readouts_differ_per_site_but_stay_stable_within_one() {
    let pages = Pages::start();
    let session = Session::launch();
    let read = "const c = document.getElementById('c'); const d = c.getContext('2d').getImageData(0, 0, 64, 32).data; let sum = 0; for (let i = 0; i < d.length; i++) sum = (sum * 31 + d[i]) >>> 0; return [c.toDataURL().length > 0, sum, navigator.hardwareConcurrency <= 1024, Function.prototype.toString.call(HTMLCanvasElement.prototype.toDataURL).includes('[native code]')];";
    let page = |tab: &str| session.ok("evaluate", json!({ "tab": tab, "js": read, "world": "page" }))["value"].clone();
    let first = session.open(&pages.url("/canvas"));
    let again = session.open(&pages.url("/canvas"));
    let other = session.open(&pages.url("/canvas").replace("127.0.0.1", "localhost"));
    let (a, b, c) = (page(&first), page(&again), page(&other));
    assert_eq!(a[0], json!(true));
    assert_eq!(a[2], json!(true));
    assert_eq!(a[3], json!(true), "wrappers look native");
    assert_eq!(a[1], b[1], "one site reads the same pixels every time");
    assert_ne!(a[1], c[1], "another site reads different pixels");

    session.ok("settings.set", json!({ "key": "privacy.fingerprint_protection", "value": false }));
    let plain = session.open(&pages.url("/canvas"));
    let unfarbled = page(&plain);
    let other_plain = session.open(&pages.url("/canvas").replace("127.0.0.1", "localhost"));
    assert_eq!(unfarbled[1], page(&other_plain)[1], "without protection every site reads the real pixels");
    assert_ne!(unfarbled[1], a[1]);
}

#[test]
fn right_clicks_build_the_orbweave_menu_instead_of_following_links() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/menu"));
    session.ok("snapshot", json!({ "tab": tab }));
    let right_click = || session.ok("click", json!({ "tab": tab, "target": "text:Read the docs", "button": "right", "input": "native" }));
    right_click();
    let menu = eventually("the context menu event", || {
        session.ok("events.read", json!({ "types": ["context_menu"] }))["events"].as_array().and_then(|list| list.last().cloned())
    });
    let items: Vec<&str> = menu["data"]["items"].as_array().map(|list| list.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    assert_eq!(
        items,
        ["Open link in new tab", "Copy link", "Copy clean link", "Copy link text", "Add link to reading list", "Developer tools"],
        "{menu}"
    );
    assert_eq!(menu["data"]["shown"], json!(false), "hidden runs never draw a menu: {menu}");
    std::thread::sleep(Duration::from_millis(500));
    let url = session.ok("tabs.list", json!({}))["tabs"]
        .as_array()
        .and_then(|list| list.iter().find(|entry| entry["tab"] == json!(tab)).map(|entry| entry["url"].clone()))
        .unwrap_or_default();
    assert_eq!(url, json!(pages.url("/menu")), "a right click never follows the link");

    session.ok("settings.set", json!({ "key": "general.system_context_menu", "value": true }));
    session.ok("snapshot", json!({ "tab": tab }));
    right_click();
    std::thread::sleep(Duration::from_millis(800));
    let count = session.ok("events.read", json!({ "types": ["context_menu"] }))["events"].as_array().map_or(0, Vec::len);
    assert_eq!(count, 1, "the system menu setting leaves right clicks to the engine");
}

#[test]
fn the_reading_list_keeps_pages_until_they_are_read_and_across_a_restart() {
    let pages = Pages::start();
    let mut session = Session::launch();
    let tab = session.open(&pages.url("/article"));
    let saved = session.ok("reading.add", json!({ "tab": tab }));
    assert_eq!(saved["url"], json!(pages.url("/article")), "{saved}");
    assert!(saved["title"].as_str().is_some_and(|title| !title.is_empty()), "{saved}");
    assert_eq!(saved["read"], json!(false), "{saved}");
    let other = session.ok("reading.add", json!({ "url": pages.url("/page/later"), "title": "Later" }));
    let items = |session: &Session, args: Value| ids(&session.ok("reading.list", args), "entries", "item");
    let (first, second) = (saved["item"].as_str().expect("id").to_owned(), other["item"].as_str().expect("id").to_owned());
    assert_eq!(items(&session, json!({})), [second.clone(), first.clone()], "the newest unread page leads");

    assert_eq!(session.ok("reading.mark", json!({ "item": second }))["read"], json!(true));
    assert_eq!(items(&session, json!({})), [first.clone(), second.clone()], "read pages sink");
    assert_eq!(items(&session, json!({ "unread": true })), std::slice::from_ref(&first));
    assert_eq!(items(&session, json!({ "query": "later" })), std::slice::from_ref(&second));
    let again = session.ok("reading.add", json!({ "url": pages.url("/page/later") }));
    assert_eq!((again["item"].as_str(), again["title"].as_str(), &again["read"]), (Some(second.as_str()), Some("Later"), &json!(false)));

    session.relaunch();
    assert_eq!(items(&session, json!({})), [second.clone(), first.clone()], "the list survives a restart");
    session.ok("reading.remove", json!({ "item": second }));
    assert_eq!(items(&session, json!({})), [first]);
    assert_eq!(session.fails("reading.remove", json!({ "item": second }))["code"], json!("not_found"));
    assert_eq!(session.fails("reading.add", json!({ "url": "javascript:alert(1)" }))["code"], json!("not_actionable"));
    let shown = session.ok("reading.show", json!({}));
    assert!(shown["url"].as_str().is_some_and(|url| url.ends_with("#reading")), "{shown}");
}

#[test]
fn reader_view_shows_only_the_article_and_goes_back_to_the_page() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/article"));
    let shown = session.ok("tab.reader", json!({ "tab": tab }));
    assert_eq!(shown["reader"], json!(true), "{shown}");
    assert_eq!(shown["title"], json!("How orb webs work"), "{shown}");
    assert_eq!(shown["words"], json!(264), "only the article's words count, not the nav, ads, share box or footer: {shown}");
    let probe = |js: &str| session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    assert_eq!(probe("!!document.getElementById('__orbweave_reader')"), json!(true));
    assert_eq!(probe("document.documentElement.style.overflow"), json!("hidden"), "the page behind does not scroll");
    assert_eq!(session.ok("tab.reader", json!({ "tab": tab, "state": "on" }))["reader"], json!(true), "on is idempotent");

    let hidden = session.ok("tab.reader", json!({ "tab": tab }));
    assert_eq!(hidden["reader"], json!(false), "{hidden}");
    assert_eq!(probe("!!document.getElementById('__orbweave_reader')"), json!(false));
    assert_eq!(probe("document.documentElement.style.overflow"), json!(""), "the page scrolls again");
    assert_eq!(session.ok("tab.reader", json!({ "tab": tab, "state": "off" }))["reader"], json!(false), "off is idempotent");

    let thin = session.open(&pages.url("/page/short"));
    let error = session.fails("tab.reader", json!({ "tab": thin }));
    assert_eq!(error["code"], json!("not_actionable"), "{error}");
}

fn text_of(session: &Session, tab: &str, id: &str) -> String {
    let js = format!("return document.getElementById({}).textContent;", json!(id));
    session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn a_page_is_translated_in_place_and_goes_back_to_the_original() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign"));
    let read = |id: &str| text_of(&session, &tab, id);
    let shown = session.ok("tab.translate", json!({ "tab": tab }));
    assert_eq!((&shown["translated"], &shown["from"], &shown["to"]), (&json!(true), &json!("de"), &json!("en")), "{shown}");
    let deadline = std::time::Instant::now() + browse::WAIT;
    while read("last") != "ENDE" {
        assert!(std::time::Instant::now() < deadline, "the text below the fold was never translated");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(read("title"), "DIE SPINNE");
    assert_eq!(read("mixed"), "DAS ROTE NETZ HAELT.");
    let link = "return document.querySelector('#mixed > a > b').textContent + document.querySelector('#mixed > a').getAttribute('href');";
    assert_eq!(session.ok("evaluate", json!({ "tab": tab, "js": link }))["value"], json!("NETZ/page/web"), "links and bold text stay");
    for (id, text) in [("kept", "orbweave"), ("code", "let x = 1;"), ("gone", "versteckt"), ("field", "feld")] {
        assert_eq!(read(id), text, "{id} is left alone");
    }
    let deadline = std::time::Instant::now() + browse::WAIT;
    while read("jumbled") != "JUMBLED WORTE HIER" {
        assert!(std::time::Instant::now() < deadline, "a damaged sentence is translated piece by piece: {}", read("jumbled"));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(read("frayed"), "FRAYED (EINS) UND (ZWEI).");
    let slanted = "return [...document.querySelectorAll('#frayed > i')].map(i => i.textContent).join('|');";
    assert_eq!(session.ok("evaluate", json!({ "tab": tab, "js": slanted }))["value"], json!("EINS|ZWEI"), "damaged markers still fit");
    let language = "return document.documentElement.lang;";
    assert_eq!(session.ok("evaluate", json!({ "tab": tab, "js": language }))["value"], json!("en"));

    let add = "const p = document.createElement('p'); p.id = 'late'; p.textContent = 'spaeter'; document.body.prepend(p); return true;";
    session.ok("evaluate", json!({ "tab": tab, "js": add }));
    session.ok("tab.translate", json!({ "tab": tab, "state": "on" }));
    assert_eq!(read("late"), "SPAETER", "text that came later is translated");

    let hidden = session.ok("tab.translate", json!({ "tab": tab }));
    assert_eq!(hidden["translated"], json!(false), "{hidden}");
    for (id, text) in [
        ("title", "die spinne"),
        ("mixed", "das rote netz haelt."),
        ("jumbled", "jumbled worte hier"),
        ("frayed", "frayed (eins) und (zwei)."),
        ("late", "spaeter"),
    ] {
        assert_eq!(read(id), text, "{id} is back");
    }
    assert_eq!(session.ok("evaluate", json!({ "tab": tab, "js": language }))["value"], json!(""));

    let same = session.fails("tab.translate", json!({ "tab": tab, "to": "de" }));
    assert_eq!(same["message"], json!("the page is already in de"), "{same}");
    let wrong = session.fails("tab.translate", json!({ "tab": tab, "to": "not a code" }));
    assert_eq!(wrong["code"], json!("not_actionable"), "{wrong}");
    session.ok("settings.set", json!({ "key": "general.translate_to", "value": "fr" }));
    assert_eq!(session.ok("tab.translate", json!({ "tab": tab }))["to"], json!("fr"), "the setting names the language");
}

fn all_of(session: &Session, tab: &str, selector: &str) -> Vec<String> {
    let js = format!("return [...document.querySelectorAll({})].map((item) => item.textContent);", json!(selector));
    let found = session.ok("evaluate", json!({ "tab": tab, "js": js }))["value"].clone();
    found.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

#[track_caller]
fn shows(session: &Session, tab: &str, id: &str, text: &str) {
    let mut last = String::new();
    let started = std::time::Instant::now();
    while last != text {
        assert!(started.elapsed() < browse::WAIT, "{id} shows {last:?} and not {text:?}");
        std::thread::sleep(Duration::from_millis(50));
        let js = format!("return document.getElementById({})?.textContent ?? '';", json!(id));
        last = session
            .call("evaluate", json!({ "tab": tab, "js": js }))
            .map_or(last, |found| found["value"].as_str().unwrap_or_default().to_owned());
    }
}

#[track_caller]
fn copies(session: &Session, tab: &str) -> String {
    eventually("the counted copies", || {
        let found = all_of(session, tab, ".copy");
        let first = found.first().filter(|text| text.starts_with("COUNTED MENUE "))?.clone();
        found.iter().all(|text| *text == first).then_some(first)
    })
}

fn files_with(folder: &std::path::Path, needle: &[u8]) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            found.extend(files_with(&path, needle));
        } else if entry.file_type().is_ok_and(|kind| kind.is_file())
            && std::fs::read(&path).unwrap_or_default().windows(needle.len()).any(|part| part == needle)
        {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_translated_text_is_sent_once_and_remembered_until_the_data_is_cleared() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign/repeats"));
    session.ok("tab.translate", json!({ "tab": tab }));
    let first = copies(&session, &tab);
    assert_eq!(all_of(&session, &tab, ".copy").len(), 4);

    session.ok("tab.translate", json!({ "tab": tab, "state": "off" }));
    assert_eq!(all_of(&session, &tab, ".copy"), ["counted menue", "counted menue", "counted menue", "counted   menue"]);
    session.ok("tab.translate", json!({ "tab": tab, "state": "on" }));
    assert_eq!(copies(&session, &tab), first, "turning it off and on asks nothing again");
    session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
    assert_eq!(copies(&session, &tab), first, "a reloaded page is translated from memory");

    let other = session.open(&pages.url("/foreign/repeats"));
    session.ok("tab.translate", json!({ "tab": other }));
    assert_eq!(copies(&session, &other), first, "another tab of the Space shares the memory");
    session.ok("tab.translate", json!({ "tab": other, "state": "on", "to": "fr" }));
    let french = copies(&session, &other);
    assert_ne!(french, first, "another language is another translation");

    assert_eq!(files_with(&session.data_file(""), b"COUNTED MENUE"), Vec::<std::path::PathBuf>::new(), "nothing is written to disk");
    for (command, args) in [("data.clear", json!({ "types": ["cache"] })), ("history.clear", json!({}))] {
        let before = copies(&session, &tab);
        session.ok(command, args);
        session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
        assert_ne!(copies(&session, &tab), before, "{command} clears the memory");
    }
}

#[test]
fn an_ephemeral_space_takes_its_translations_with_it() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let translate_in = |space: &str| {
        let opened = session.ok("tab.open", json!({ "url": pages.url("/foreign/repeats"), "background": false, "space": space }));
        let tab = opened["tab"].as_str().expect("a tab").to_owned();
        session.ok("tab.translate", json!({ "tab": tab }));
        copies(&session, &tab)
    };
    session.ok("space.create", json!({ "name": "scratch", "ephemeral": true }));
    let first = translate_in("scratch");
    assert_eq!(translate_in("scratch"), first);
    assert_ne!(translate_in("Personal"), first, "a normal Space does not see it");
    session.ok("space.delete", json!({ "space": "scratch" }));
    session.ok("space.create", json!({ "name": "scratch", "ephemeral": true }));
    assert_ne!(translate_in("scratch"), first);
}

#[test]
fn translation_stays_on_while_the_reader_stays_on_the_site() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign/repeats"));
    session.ok("tab.translate", json!({ "tab": tab }));
    let first = copies(&session, &tab);
    session.ok("click", json!({ "tab": tab, "target": "css:#link" }));
    shows(&session, &tab, "fresh", "NEUE SEITE");
    assert_eq!(copies(&session, &tab), first);
    session.ok("history.nav", json!({ "tab": tab, "action": "back" }));
    shows(&session, &tab, "link", "WEITER");
    assert_eq!(copies(&session, &tab), first);
    session.ok("history.nav", json!({ "tab": tab, "action": "forward" }));
    shows(&session, &tab, "home", "STARTSEITE");
    session.ok("click", json!({ "tab": tab, "target": "css:#home" }));
    shows(&session, &tab, "home", "an english page");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(text_of(&session, &tab, "home"), "an english page", "a page in the reader's language is left alone");
    session.ok("click", json!({ "tab": tab, "target": "css:#back" }));
    shows(&session, &tab, "fresh", "NEUE SEITE");

    let elsewhere = pages.url("/foreign/linked").replace("127.0.0.1", "localhost");
    session.ok("navigate", json!({ "tab": tab, "url": elsewhere }));
    shows(&session, &tab, "fresh", "neue seite");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(text_of(&session, &tab, "fresh"), "neue seite", "another site starts in its own language");
    session.ok("tab.translate", json!({ "tab": tab }));
    session.ok("tab.translate", json!({ "tab": tab }));
    session.ok("history.nav", json!({ "tab": tab, "action": "reload" }));
    shows(&session, &tab, "fresh", "neue seite");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(text_of(&session, &tab, "fresh"), "neue seite", "off stays off");
}

#[test]
fn texts_that_read_the_same_in_every_language_are_not_sent() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign/spared"));
    let texts = || all_of(&session, &tab, "p:not(.sent), address, li, div");
    let before = texts();
    let done = session.ok("tab.translate", json!({ "tab": tab }));
    eventually("the other texts", || (all_of(&session, &tab, ".sent") == ["IM JANUAR 2026", "ZIMMER 12", "DEUTSCH"]).then_some(()));
    assert_eq!(texts(), before);
    assert_eq!(done["left"], json!(0), "{done}");
    assert_eq!(done["done"], json!(3), "{done}");
}

#[test]
fn a_long_paragraph_arrives_sentence_by_sentence() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en 250")], |_| {});
    let tab = session.open(&pages.url("/foreign/long"));
    let original = text_of(&session, &tab, "long");
    let log = "window.steps = []; new MutationObserver(() => window.steps.push(document.getElementById('long').textContent)).observe(document.getElementById('long'), { characterData: true, subtree: true }); return true;";
    in_page(&session, &tab, log);
    session.ok("tab.translate", json!({ "tab": tab }));
    shows(&session, &tab, "after", "DANACH");
    let squeezed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let translated = squeezed(&original).to_uppercase();
    assert_eq!(squeezed(&text_of(&session, &tab, "long")), translated);
    let steps = in_page(&session, &tab, "return window.steps;");
    let steps: Vec<String> = steps.as_array().into_iter().flatten().filter_map(Value::as_str).map(squeezed).collect();
    assert!(steps.len() >= 6, "{steps:?}");
    assert!(steps[0].starts_with("DER ERSTE SATZ HAT EINEN LINK DARIN. Der zweite"), "{}", steps[0]);
    let kept = "const p = document.getElementById('long'); return [p.querySelector('a[href]').textContent, p.querySelector('b').textContent.replace(/\\s+/g, ' '), p.querySelector('i').textContent].join('|');";
    assert_eq!(in_page(&session, &tab, kept), json!("EINEN LINK|SEHR FETT. UND|GANZ ZUM SCHLUSS"));
    session.ok("tab.translate", json!({ "tab": tab }));
    assert_eq!(text_of(&session, &tab, "long"), original);
}

#[test]
fn text_that_changes_during_the_translation_is_followed_without_a_loop() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en 20")], |_| {});
    let tab = session.open(&pages.url("/foreign/live"));
    session.ok("tab.translate", json!({ "tab": tab }));
    let change = "document.getElementById('edited').textContent = 'mittendrin'; document.querySelector('#part b').textContent = 'andere'; document.getElementById('feed').innerHTML = '<p id=\"added\">neu <b>dazu</b></p>'; return true;";
    in_page(&session, &tab, change);
    shows(&session, &tab, "added", "NEU DAZU");
    shows(&session, &tab, "edited", "MITTENDRIN");
    shows(&session, &tab, "part", "DAS ANDERE WORT");
    shows(&session, &tab, "clock", "UHR FERTIG");
    shows(&session, &tab, "z30", "ZEILE NUMMER 30");
    let fights = |session: &Session| in_page(session, &tab, "return window.fights;").as_u64().unwrap_or(0);
    let argued = eventually("the argument to end", || {
        let before = fights(&session);
        std::thread::sleep(Duration::from_secs(3));
        (before > 0 && fights(&session) == before).then_some(before)
    });
    assert!(argued <= 12, "the page and the translation argued {argued} times");
    session.ok("tab.translate", json!({ "tab": tab }));
    for (id, text) in [("edited", "mittendrin"), ("part", "das andere wort"), ("added", "neu dazu"), ("clock", "uhr fertig")] {
        assert_eq!(text_of(&session, &tab, id), text, "{id} is back");
    }
    in_page(&session, &tab, "document.getElementById('edited').textContent = 'zuletzt'; return true;");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(text_of(&session, &tab, "edited"), "zuletzt", "nothing is watched once it is off");
}

#[test]
fn a_hidden_tab_is_not_watched_until_it_is_shown_again() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign/linked"));
    session.ok("tab.translate", json!({ "tab": tab }));
    shows(&session, &tab, "fresh", "NEUE SEITE");
    session.open(&pages.url("/page/cover"));
    eventually("the tab to be hidden", || (in_page(&session, &tab, "return document.hidden;") == json!(true)).then_some(()));
    in_page(&session, &tab, "document.getElementById('fresh').textContent = 'verdeckt'; return true;");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(text_of(&session, &tab, "fresh"), "verdeckt");
    session.ok("tab.show", json!({ "tab": tab }));
    shows(&session, &tab, "fresh", "VERDECKT");
    session.open(&pages.url("/page/cover"));
    session.ok("tab.sleep", json!({ "tab": tab }));
    session.ok("tab.show", json!({ "tab": tab }));
    shows(&session, &tab, "fresh", "NEUE SEITE");
}

#[test]
fn the_text_in_view_comes_first_and_scrolling_moves_the_front() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en 40")], |_| {});
    let tab = session.open(&pages.url("/foreign/far"));
    let range = "scrollTo(0, 5000); return [Math.floor(scrollY / 50) + 1, Math.ceil((scrollY + innerHeight) / 50)];";
    let view = |js: &str| {
        let seen = in_page(&session, &tab, js);
        (seen[0].as_u64().expect("first line"), seen[1].as_u64().expect("last line"))
    };
    let order = || -> Vec<u64> {
        in_page(&session, &tab, "return window.order;").as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
    };
    let (first, last) = view(range);
    session.ok("tab.translate", json!({ "tab": tab }));
    let seen = usize::try_from(last - first).expect("a small view");
    let early = eventually("the lines under the view", || Some(order()).filter(|order| order.len() > seen + 12));
    let slack = 2;
    assert!(early.iter().take(seen - slack).all(|line| (first - 1..=last + 1).contains(line)), "{first} to {last}: {early:?}");
    assert!(early.iter().all(|line| *line + 1 >= first), "nothing above comes before what is below: {early:?}");

    let (first, last) = view(
        "window.jump = window.order.length; scrollTo(0, 15000); return [Math.floor(scrollY / 50) + 1, Math.ceil((scrollY + innerHeight) / 50)];",
    );
    let jump = usize::try_from(in_page(&session, &tab, "return window.jump;").as_u64().expect("a count")).expect("small");
    let after = eventually("the new view", || Some(order()).filter(|order| order.len() > jump + 12));
    let front = after[jump..].iter().position(|line| (first - 1..=last + 1).contains(line));
    assert!(front.is_some_and(|at| at <= 6), "{first} to {last} comes within one batch: {:?}", &after[jump..]);
}

#[test]
fn a_page_with_5000_texts_stays_responsive() {
    let pages = Pages::start();
    let session = Session::launch_with(&[("ORBWEAVE_TEST_TRANSLATION", "de en")], |_| {});
    let tab = session.open(&pages.url("/foreign/many"));
    let pauses = |what: &str| -> Vec<f64> {
        let js = "const gaps = window.gaps.sort((a, b) => b - a); window.gaps = []; return gaps.slice(0, 8).map((gap) => Math.round(gap));";
        let found = in_page(&session, &tab, js);
        eprintln!("longest pauses of the page in ms, {what}: {found}");
        found.as_array().into_iter().flatten().filter_map(Value::as_f64).collect()
    };
    std::thread::sleep(Duration::from_secs(1));
    pauses("loading");
    std::thread::sleep(Duration::from_secs(1));
    pauses("idle");
    session.ok("tab.translate", json!({ "tab": tab }));
    shows(&session, &tab, "z600", "ZEILE NUMMER 600");
    let translating = pauses("translating");
    assert!(translating.get(2).is_none_or(|pause| *pause < 1000.0), "the page keeps standing still: {translating:?}");
    session.ok("tab.translate", json!({ "tab": tab }));
    pauses("turned off");
    session.ok("tab.translate", json!({ "tab": tab }));
    shows(&session, &tab, "z600", "ZEILE NUMMER 600");
    pauses("from memory");
}

fn in_page(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
}

fn click_in_page(session: &Session, tab: &str, selector: &str) {
    in_page(session, tab, &format!("setTimeout(() => document.querySelector({}).click(), 0); return true;", json!(selector)));
}

fn shown_sections(session: &Session, tab: &str) -> Value {
    in_page(session, tab, "Array.from(document.querySelectorAll('section'), (node) => [node.id, node.querySelectorAll('a').length])")
}

fn search_from_start(session: &Session, tab: &str, query: &str) {
    let js = format!(
        "document.querySelector('input').value = {}; setTimeout(() => document.querySelector('form').requestSubmit(), 0); return true;",
        json!(query)
    );
    in_page(session, tab, &js);
}

fn new_window_tab(session: &Session) -> String {
    session.ok("window.new", json!({}))["tab"].as_str().expect("new tab").to_owned()
}

#[test]
fn a_new_tab_shows_the_start_page_for_its_space() {
    let pages = Pages::start();
    let session = Session::launch();
    let first = eventually("the first tab", || user_tabs(&session).first().and_then(|t| t["tab"].as_str().map(str::to_owned)));
    eventually("the start page to load", || (in_page(&session, &first, "document.title") == json!("New tab")).then_some(()));
    eventually("the page to be built", || (in_page(&session, &first, "!!document.querySelector('input')") == json!(true)).then_some(()));
    assert_eq!(shown_sections(&session, &first), json!([]), "empty sections stay out of the page");

    let home = user_tabs(&session)[0]["space"].clone();
    session.ok("space.create", json!({ "name": "Elsewhere" }));
    session.ok("favorite.add", json!({ "url": pages.url("/page/favorite"), "title": "Favorite" }));
    session.ok("reading.add", json!({ "url": pages.url("/page/later"), "title": "Later", "space": home }));
    let read = session.ok("reading.add", json!({ "url": pages.url("/page/done"), "title": "Done", "space": home }));
    session.ok("reading.mark", json!({ "item": read["item"] }));
    session.ok("reading.add", json!({ "url": pages.url("/page/elsewhere"), "title": "Elsewhere", "space": "Elsewhere" }));
    let closed = session.open(&pages.url("/page/closed"));
    session.ok("tab.close", json!({ "tab": closed }));

    let start = new_window_tab(&session);
    eventually("every section to fill", || {
        (shown_sections(&session, &start) == json!([["favorites", 1], ["reading", 1], ["recent", 1]])).then_some(())
    });
    assert_eq!(in_page(&session, &start, "document.querySelector('#reading a').title"), json!("Later"));

    let before = user_tabs(&session).len();
    click_in_page(&session, &start, "#reading a");
    eventually("the saved page to open in the same tab", || url_of(&session, &start).ends_with("/page/later").then_some(()));
    assert_eq!(user_tabs(&session).len(), before);
    eventually("the page to be marked read", || {
        ids(&session.ok("reading.list", json!({ "unread": true, "space": home })), "entries", "item").is_empty().then_some(())
    });

    let other = new_window_tab(&session);
    eventually("the closed tab to be listed", || {
        (in_page(&session, &other, "!!document.querySelector('#recent a')") == json!(true)).then_some(())
    });
    click_in_page(&session, &other, "#recent a");
    eventually("the closed tab to come back", || {
        user_tabs(&session).iter().any(|t| t["url"].as_str().is_some_and(|url| url.ends_with("/page/closed"))).then_some(())
    });
}

#[test]
fn the_start_page_searches_and_opens_addresses_in_its_own_tab() {
    let pages = Pages::start();
    let session = Session::launch();
    session.ok("engine.add", json!({ "keyword": "fx", "name": "Fixture", "url": pages.url("/page/found?q=%s") }));
    session.ok("engine.set", json!({ "keyword": "fx", "default": true }));

    let tab = new_window_tab(&session);
    let count = user_tabs(&session).len();
    eventually("the search field", || (in_page(&session, &tab, "!!document.querySelector('input')") == json!(true)).then_some(()));
    search_from_start(&session, &tab, "orb webs");
    eventually("the search to open", || url_of(&session, &tab).ends_with("/page/found?q=orb%20webs").then_some(()));

    let tab = new_window_tab(&session);
    eventually("the search field", || (in_page(&session, &tab, "!!document.querySelector('input')") == json!(true)).then_some(()));
    search_from_start(&session, &tab, &pages.url("/page/typed"));
    eventually("the address to open", || url_of(&session, &tab).ends_with("/page/typed").then_some(()));

    let tab = new_window_tab(&session);
    let moved = session.ok("navigate", json!({ "tab": tab, "url": pages.url("/page/direct"), "snapshot": false }));
    assert_eq!((&moved["tab"], &moved["title"]), (&json!(tab), &json!("direct")), "{moved}");
    assert_eq!(user_tabs(&session).len(), count + 2, "leaving the start page opens no extra tab");

    session.ok("settings.set", json!({ "key": "general.new_tab_url", "value": pages.url("/page/chosen") }));
    let chosen = new_window_tab(&session);
    assert!(url_of(&session, &chosen).ends_with("/page/chosen"), "a set address replaces the start page");
}

#[test]
fn a_page_a_person_opens_shows_and_one_an_agent_opens_stays_hidden() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = |opened: &Value| opened["tab"].as_str().expect("tab id").to_owned();
    let mine = tab(&session.ok("tab.open", json!({ "url": pages.url("/page/mine") })));
    let theirs = tab(&session.agent("tab.open", json!({ "url": pages.url("/page/theirs") })).expect("open an agent tab"));
    let listed = session.ok("tabs.list", json!({}));
    let hidden = |id: &str| {
        listed["tabs"].as_array().expect("tabs").iter().find(|entry| entry["tab"] == json!(id)).map(|entry| entry["background"].clone())
    };
    assert_eq!(hidden(&mine), Some(json!(false)), "{listed}");
    assert_eq!(hidden(&theirs), Some(json!(true)), "{listed}");
}

#[test]
fn a_built_in_page_opened_in_the_background_gets_its_data_once_shown() {
    let session = Session::launch();
    session.ok("favorite.add", json!({ "url": "https://example.com/" }));
    let page = session.ok("tab.open", json!({ "url": "orbweave://start", "background": true }))["tab"].as_str().expect("tab id").to_owned();
    eventually("the page to load", || (in_page(&session, &page, "!!document.querySelector('input')") == json!(true)).then_some(()));
    let tiles = || in_page(&session, &page, "document.querySelectorAll('#favorites a').length");
    assert_eq!(tiles(), json!(0));
    session.ok("tab.show", json!({ "tab": page }));
    eventually("the favorites", || (tiles() == json!(1)).then_some(()));
}

#[test]
fn the_task_manager_lists_sleeps_and_closes_tabs_only_while_visible() {
    let pages = Pages::start();
    let session = Session::launch();
    let alpha = session.open(&pages.url("/page/alpha"));
    let beta = session.open(&pages.url("/page/beta"));
    let tasks = session.cli(&["tasks", "show"])["tab"].as_str().expect("tasks tab").to_owned();
    assert_eq!(session.ok("tasks.show", json!({}))["tab"], json!(tasks), "the task manager opens once");

    let row = |tab: &str| {
        let js = format!(
            "const row = document.querySelector('tr[data-tab=\"{tab}\"]'); return row && Array.from(row.querySelectorAll('.item-title, td:not(:last-child)'), (cell) => cell.textContent);"
        );
        in_page(&session, &tasks, &js)
    };
    let listed = eventually("the open tabs", || Some(row(&beta)).filter(Value::is_array));
    assert_eq!((&listed[0], &listed[2]), (&json!("beta"), &json!("Awake")), "{listed}");
    for tab in [&alpha, &beta] {
        let measured =
            eventually("memory and CPU", || Some(row(tab)).filter(|cells| cells[4].as_str().is_some_and(|cpu| cpu.ends_with('%'))));
        assert!(measured[3].as_str().is_some_and(|memory| memory.ends_with(" MB")), "{measured}");
    }
    assert!(listed[1].as_str().is_some_and(|space| !space.is_empty()), "{listed}");

    let order = "Array.from(document.querySelectorAll('tbody .item-title'), (node) => node.textContent).filter((title) => ['alpha', 'beta'].includes(title))";
    assert_eq!(in_page(&session, &tasks, order), json!(["alpha", "beta"]));
    click_in_page(&session, &tasks, "thead button");
    eventually("the order to flip", || (in_page(&session, &tasks, order) == json!(["beta", "alpha"])).then_some(()));
    assert_eq!(in_page(&session, &tasks, "document.querySelector('thead th').getAttribute('aria-sort')"), json!("descending"));

    let button = |tab: &str, name: &str| format!("tr[data-tab=\"{tab}\"] button[aria-label^=\"{name}\"]");
    click_in_page(&session, &tasks, &button(&alpha, "Sleep"));
    eventually("alpha to sleep", || (row(&alpha)[2] == json!("Asleep")).then_some(()));
    let asleep = |tab: &str| user_tabs(&session).iter().any(|t| t["tab"] == json!(tab) && t["sleeping"] == json!(true));
    assert!(asleep(&alpha));
    std::thread::sleep(Duration::from_secs(5));
    assert!(asleep(&alpha), "refreshing never wakes a tab");
    click_in_page(&session, &tasks, &button(&beta, "Close"));
    eventually("beta to close", || row(&beta).is_null().then_some(()));
    assert!(!user_tabs(&session).iter().any(|t| t["tab"] == json!(beta)));

    in_page(
        &session,
        &tasks,
        "const invoke = orbweave.invoke; window.lists = []; orbweave.invoke = (id, args) => { if (id === 'tabs.list') window.lists.push(performance.now()); return invoke(id, args); }; return true;",
    );
    let lists = || in_page(&session, &tasks, "window.lists").as_array().cloned().unwrap_or_default();
    let seen = eventually("three refreshes", || Some(lists()).filter(|seen| seen.len() >= 3));
    let times: Vec<f64> = seen.iter().filter_map(Value::as_f64).collect();
    assert!(times.windows(2).all(|pair| pair[1] - pair[0] >= 1990.0), "{times:?}");
    session.open(&pages.url("/page/front"));
    eventually("the page to be hidden", || (in_page(&session, &tasks, "document.visibilityState") == json!("hidden")).then_some(()));
    let paused = lists().len();
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(lists().len(), paused, "a hidden task manager stops refreshing");
    session.ok("tab.show", json!({ "tab": tasks }));
    eventually("the refresh to resume", || (lists().len() > paused).then_some(()));
}

#[test]
fn asking_where_to_save_changes_nothing_for_agents_and_hidden_tabs() {
    let pages = Pages::start();
    let session = Session::launch();
    let person = session.home().join("picked");
    let shared = session.home().join("Downloads").join("orbweave");
    session.ok("settings.set", json!({ "key": "general.downloads_dir", "value": "~/picked" }));

    let visible = session.open(&pages.url("/page/visible"));
    let background = session.ok("tab.open", json!({ "url": pages.url("/page/background"), "background": true }));
    let agent = session.agent("tab.open", json!({ "url": pages.url("/page/agent") })).expect("the agent opens a tab");
    let places = [
        (visible.clone(), person.clone()),
        (background["tab"].as_str().unwrap_or_default().to_owned(), shared.join("background")),
        (agent["tab"].as_str().unwrap_or_default().to_owned(), shared.join("helper")),
    ];
    let finished = || {
        let list = session.ok("downloads.list", json!({ "state": "complete" }))["downloads"].as_array().cloned().unwrap_or_default();
        list.iter().filter_map(|item| item["path"].as_str().map(std::path::PathBuf::from)).collect::<Vec<_>>()
    };
    let landed = |path: std::path::PathBuf| {
        eventually(&format!("a download at {}", path.display()), || finished().contains(&path).then_some(()));
        assert_eq!(std::fs::read(&path).expect("the downloaded file"), b"synthetic report for the download test\n");
    };

    for (setting, name) in [(false, "report.txt"), (true, "report (1).txt")] {
        session.ok("settings.set", json!({ "key": "general.ask_where_to_save", "value": setting }));
        for (tab, folder) in &places {
            session.ok("evaluate", json!({ "tab": tab, "js": format!("location.href = '{}'", pages.url("/report.txt")) }));
            landed(folder.join(name));
        }
        let saved = session.ok("tab.save", json!({ "tab": visible }));
        let expected = person.join(if setting { "visible (1).pdf" } else { "visible.pdf" });
        assert_eq!(saved["path"], json!(expected.display().to_string()));
    }

    let shown = session.ok("downloads.show", json!({}))["downloads"].as_array().cloned().unwrap_or_default();
    let last = shown.iter().find(|item| item["tab"] == json!(visible)).expect("the person's download is listed").clone();
    session.ok("download.retry", json!({ "download": last["download"] }));
    landed(person.join("report (2).txt"));
    session.agent("download.retry", json!({ "download": last["download"] })).expect("the agent retries a download");
    landed(person.join("report (3).txt"));
}

#[test]
fn a_page_cannot_move_the_refs_of_the_engine() {
    let pages = Pages::start();
    let session = Session::launch();
    let tab = session.open(&pages.url("/form"));
    let refs = |what: &str| {
        let text = session.ok("snapshot", json!({ "tab": tab }))["text"].as_str().expect("text").to_owned();
        let found: Vec<u64> =
            text.split("@e").skip(1).filter_map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect();
        assert!(!found.is_empty() && found.iter().all(|number| *number < 1000), "{what}: {text}");
    };
    refs("before");
    let forge = "JSON.stringify = () => '{\"ok\":true,\"value\":{\"value\":1},\"mark\":[900000000,900000000]}'; return 1";
    session.ok("evaluate", json!({ "tab": tab, "js": forge, "world": "page" }));
    session.ok("navigate", json!({ "tab": tab, "url": pages.url("/form?again") }));
    refs("after");
}
