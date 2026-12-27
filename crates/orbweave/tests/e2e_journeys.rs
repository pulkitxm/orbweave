mod journeys;
mod page;
mod support;

use std::collections::HashSet;
use std::sync::Barrier;
use std::time::{Duration, Instant};

use journeys::{Agent, Shell, Sites, person};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use page::{App, EMAIL, PASSWORD, TOTP_SECRET, default_settings};
use serde_json::{Value, json};

fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "{wanted:?} is missing from: {text}");
}

fn lacks(text: &str, unwanted: &str) {
    assert!(!text.contains(unwanted), "{unwanted:?} is in: {text}");
}

fn ref_in(text: &str, line: &str) -> String {
    let found = text.lines().find(|candidate| candidate.contains(line)).unwrap_or_else(|| panic!("no {line:?} in: {text}"));
    found.split_whitespace().find(|word| word.starts_with("@e")).unwrap_or_else(|| panic!("no ref in {found:?}")).to_owned()
}

fn address() -> Value {
    json!({
        "Full name": "Ada Lovelace",
        "Email": "ada@example.com",
        "Street address": "1 Mill Lane",
        "Postcode": "12",
        "Country": "India",
        "Delivery": "Express, next day",
        "I agree to the terms": "yes"
    })
}

fn with_harbor(sites: &Sites) -> App {
    let mut settings = default_settings();
    settings["page"] = json!({ "vault": [{ "id": "harbor", "origin": sites.origin(), "username": EMAIL, "totp": true }] });
    App::launch_with(settings, Some(json!({ "harbor:password": PASSWORD, "harbor:totp": TOTP_SECRET })))
}

fn tabs(app: &App) -> Vec<Value> {
    person(app, "tabs.list", json!({}))["tabs"].as_array().cloned().unwrap_or_default()
}

fn eventually<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn check_order(sites: &Sites) {
    let orders = sites.ledger.lock().expect("ledger").orders.clone();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0]["items"], json!(["Watering can"]));
    assert_eq!(orders[0]["delivery"], "express");
}

#[test]
fn shop_order_through_mcp() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "buyer", &[]);
    has(&agent.open(&sites.url("/shop")), "h2 \"Watering can\"");
    let unclear = agent.fails("act", json!({ "action": "click", "target": "role:button \"Add to cart\"" }));
    has(&unclear, "ambiguous");
    has(&unclear, "in listitem \"Watering can\"");
    has(&unclear, "within \"text nearby\"");
    agent.act("click", "role:button \"Add to cart\" within \"Watering can\"");
    has(&agent.act("click", "Cart (1)"), "h1 \"Your cart\"");
    has(&agent.act("click", "Go to checkout"), "textbox \"Postcode\"");
    let refused = agent.says("form_fill", json!({ "values": address(), "submit": true }));
    has(&refused, "error=\"Enter a 6 digit postcode\"");
    has(&refused, "alert \"Check the form and try again\"");
    agent.says("form_fill", json!({ "values": { "Postcode": "560001" }, "submit": true }));
    has(&agent.says("wait_for", json!({ "text": "Order 1 placed" })), "fired text");
    check_order(&sites);
}

#[test]
fn a_click_that_asks_the_server_first_shows_the_page_it_leads_to() {
    let page = |html: &'static str| {
        move |_: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", "text/html").body(html.as_bytes().to_vec()))
        }
    };
    let first = "<h1>First</h1><button onclick=\"fetch('/check').then(() => { location.href = '/next'; })\">Go on</button>";
    let check = |_: Request, ex: &mut Exchange<'_>| {
        std::thread::sleep(Duration::from_millis(400));
        ex.respond(Response::new(200).body(b"fine".to_vec()))
    };
    let router = Router::new().get("/", page(first)).get("/check", check).get("/next", page("<h1>Second</h1>"));
    let site = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site");
    let app = App::launch();
    let mut agent = Agent::join(&app, "reader", &[]);
    agent.open(&format!("http://{}/", site.local_addr()));
    has(&agent.act("click", "Go on"), "h1 \"Second\"");
}

#[test]
fn shop_order_through_the_cli() {
    let sites = Sites::start();
    let app = App::launch();
    let shell = Shell::new(&app, "buyer");
    shell.ok(&["tab", "open", &sites.url("/shop")]);
    shell.ok(&["fill", "label:Search products", "can"]);
    shell.ok(&["click", "role:button \"Add to cart\""]);
    shell.ok(&["click", "Cart (1)"]);
    shell.ok(&["click", "Go to checkout"]);
    let mut values = address();
    values["Postcode"] = json!("560001");
    shell.ok(&["form", "fill", "--values", &values.to_string(), "--submit"]);
    has(&shell.ok(&["wait", "for", "--text", "Order 1 placed"]), "fired text");
    check_order(&sites);
}

#[test]
fn sign_in_with_a_second_step() {
    let sites = Sites::start();
    let app = with_harbor(&sites);
    let mut agent = Agent::join(&app, "sailor", &[]);
    agent.open(&sites.url("/signin"));
    let done = agent.says("auth_login", json!({ "credential": "harbor" }));
    has(&done, "h1 \"Your moorings\"");
    assert_eq!(done.matches("state logged_in").count(), 1, "{done}");
    lacks(&done, PASSWORD);
    agent.act("click", "Sign out");
    let shell = Shell::new(&app, "deckhand");
    shell.ok(&["tab", "open", &sites.url("/signin")]);
    has(&shell.ok(&["auth", "login", "--credential", "harbor"]), "state logged_in");
}

#[test]
fn booking_with_suggestions_and_a_date_picker() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "guest", &[]);
    agent.open(&sites.url("/booking"));
    has(&agent.fill("label:Destination", "Lis"), "option \"Lisburn\"");
    has(&agent.act("click", "role:option \"Lisbon\""), "=\"Lisbon\"");
    let readonly = agent.fails("act", json!({ "action": "fill", "target": "label:Check-in", "value": "2031-03-14" }));
    has(&readonly, "read-only");
    has(&readonly, "use the picker it opens");
    has(&agent.act("click", "label:Check-in"), "dialog \"Choose a date\"");
    agent.act("click", "Next month");
    agent.act("click", "Next month");
    has(&agent.act("click", "14 March 2031"), "=\"14 March 2031\"");
    has(&agent.act("click", "More guests"), "status \"2\"");
    agent.act("click", "Search rooms");
    agent.says("wait_for", json!({ "text": "Rooms in Lisbon from 14 March 2031 for 2" }));
    has(&agent.act("click", "Book within \"Lake room\""), "Booked the Lake room");

    let shell = Shell::new(&app, "caller");
    shell.ok(&["tab", "open", &sites.url("/booking")]);
    has(&shell.ok(&["select", "label:Destination", "Lisbon"]), "=\"Lisbon\"");
    shell.ok(&["click", "label:Check-in"]);
    shell.ok(&["click", "14 January 2031"]);
    shell.ok(&["click", "Search rooms"]);
    has(&shell.ok(&["click", "role:button \"Book\" within \"Garden room\""]), "Booked the Garden room");
}

#[test]
fn table_with_pages_editing_and_a_lazy_list() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "clerk", &[]);
    has(&agent.open(&sites.url("/table")), "row \"Item 1 1\"");
    has(&agent.act("click", "Next"), "row \"Item 9 9\"");
    let editing = agent.says("act", json!({ "action": "click", "target": "text:\"11\"", "count": 2 }));
    has(&editing, "textbox \"Quantity of Item 11\"");
    let saved = agent.says("act", json!({ "action": "fill", "target": "label:Quantity of Item 11", "value": "40", "submit": true }));
    has(&saved, "status \"Saved Item 11\"");
    let end = agent.says("act", json!({ "action": "scroll", "target": "role:log", "until": "text:End of activity" }));
    has(&end, "found @e");

    let shell = Shell::new(&app, "auditor");
    shell.ok(&["tab", "open", &sites.url("/table")]);
    shell.ok(&["click", "Next"]);
    shell.ok(&["click", "--count", "2", "text:\"12\""]);
    has(&shell.ok(&["fill", "label:Quantity of Item 12", "50", "--submit"]), "row \"Item 12 50\"");
    has(&shell.ok(&["scroll", "role:log", "--until", "text:End of activity"]), "found @e");
    let stock = sites.ledger.lock().expect("ledger").stock.clone();
    assert_eq!((stock[10], stock[11]), (40, 50));
}

#[test]
fn files_go_up_and_come_down() {
    let sites = Sites::start();
    let app = App::launch();
    let path = app.file("notes.txt");
    std::fs::write(&path, "twelve bytes").expect("write the upload");
    let path = path.to_string_lossy().into_owned();
    let mut agent = Agent::join(&app, "archivist", &[]);
    agent.open(&sites.url("/files"));
    let sent = agent.says("act", json!({ "action": "upload", "target": "Choose a file", "files": [path] }));
    has(&sent, "attached notes.txt");
    agent.says("wait_for", json!({ "text": "Uploaded notes.txt, 12 bytes" }));
    agent.act("click", "Download the report");
    has(&agent.says("wait_for", json!({ "event": "download" })), "fired event download");
    has(&agent.step(json!({ "tool": "downloads_list" })), "report.csv");

    let shell = Shell::new(&app, "courier");
    shell.ok(&["tab", "open", &sites.url("/files")]);
    has(&shell.ok(&["upload", "Drop files here", &path]), "attached notes.txt");
    shell.ok(&["wait", "for", "--text", "Uploaded notes.txt, 12 bytes"]);
    let uploads = sites.ledger.lock().expect("ledger").uploads.clone();
    assert_eq!(uploads, vec![("notes.txt".to_owned(), b"twelve bytes".to_vec()); 2]);
}

#[test]
fn an_editor_keeps_paragraphs_and_formatting() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "writer", &[]);
    agent.open(&sites.url("/editor"));
    has(&agent.fill("label:Title", "Moss notes"), "=\"Moss notes\"");
    agent.fill("label:Story", "First line\nSecond line");
    agent.says("act", json!({ "action": "type", "target": "label:Story", "text": " and more" }));
    has(&agent.act("click", "Publish"), "h2 \"Published Moss notes\"");
    let html = agent.says("evaluate", json!({ "js": "document.querySelector('#out div').innerHTML" }));
    has(&html, "First line</p>");
    has(&html, "Second line and more");

    let shell = Shell::new(&app, "editor");
    shell.ok(&["tab", "open", &sites.url("/editor")]);
    shell.ok(&["fill", "label:Story", "Short"]);
    shell.ok(&["type", "--target", "label:Story", " story"]);
    has(&shell.ok(&["click", "Publish"]), "text \"Short story\"");
}

#[test]
fn shadow_roots_and_nested_frames_read_as_one_page() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "member", &[]);
    has(&agent.open(&sites.url("/nested")), "textbox \"Tax number\"");
    agent.fill("label:Nickname", "Ada");
    has(&agent.act("click", "Save profile"), "status \"Saved nickname Ada\"");
    has(&agent.says("wait_for", json!({ "text": "Saved nickname Ada" })), "fired");
    agent.says("form_fill", json!({ "values": { "Company": "Moss Ltd", "Tax number": "77" }, "submit": true }));
    has(&agent.says("wait_for", json!({ "text": "Saved address for Moss Ltd" })), "fired");

    let shell = Shell::new(&app, "partner");
    shell.ok(&["tab", "open", &sites.url("/nested")]);
    shell.ok(&["fill", "label:Company", "Acme"]);
    has(&shell.ok(&["click", "Save address"]), "Saved address for Acme");
}

#[test]
fn refs_survive_a_page_that_replaces_its_nodes() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "planner", &[]);
    let page = agent.open(&sites.url("/spa"));
    let remove = ref_in(&page, "Remove Book venue");
    agent.says("evaluate", json!({ "js": "const first = document.querySelector('h1'); while (first.isConnected) await new Promise(requestAnimationFrame); return 1" }));
    lacks(&agent.act("click", &remove), "+ checkbox");
    agent.act("check", "label:Write brief");
    has(&agent.act("click", "role:link \"Done\""), "h1 \"Done tasks\"");
    let stale = agent.fails("act", json!({ "action": "click", "target": remove, "timeout": 500 }));
    has(&stale, "stale_ref");
    has(&stale, "button \"Remove Book venue\"");

    let shell = Shell::new(&app, "helper");
    shell.ok(&["tab", "open", &sites.url("/spa")]);
    has(&shell.ok(&["fill", "label:New task", "Order moss", "--submit"]), "checkbox \"Order moss\"");
    shell.ok(&["set", "checked", "label:Order moss"]);
    has(&shell.ok(&["click", "role:link \"Done\""]), "h1 \"Done tasks\"");
}

#[test]
fn walls_are_named_and_closed() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "reader", &[]);
    agent.open(&sites.url("/wall"));
    let covered = agent.fails("act", json!({ "action": "click", "target": "Read the full story", "timeout": 500 }));
    has(&covered, "We value your privacy");
    has(&covered, "dismiss_overlays");
    let unlisted = agent.fails("dismiss_overlays", json!({}));
    has(&unlisted, r#"{"steps":[{"tool":"dismiss_overlays"}]}"#);
    has(&agent.step(json!({ "tool": "dismiss_overlays" })), "closed cookies (rejected)");
    has(&agent.act("click", "Read the full story"), "The gardeners say");

    let shell = Shell::new(&app, "visitor");
    shell.ok(&["tab", "open", &sites.url("/wall")]);
    shell.ok(&["dismiss", "overlays"]);
    has(&shell.ok(&["click", "Read the full story"]), "The gardeners say");
}

#[test]
fn slow_and_failing_pages_say_what_happened() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "operator", &[]);
    agent.open(&sites.url("/flaky"));
    has(&agent.act("click", "Save settings"), "alert \"Saving failed, try again\"");
    has(&agent.act("click", "Save settings"), "status \"Settings saved\"");
    agent.act("click", "Build report");
    has(&agent.says("wait_for", json!({ "text": "Report ready" })), "fired text");
    has(&agent.act("click", "Slow page"), "h1 \"Worth the wait\"");
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|probe| probe.local_addr()).expect("a free port").port();
    let refused = agent.fails("navigate", json!({ "url": format!("http://127.0.0.1:{port}/") }));
    has(&refused, "navigation_failed");
    let threw = agent.says("evaluate", json!({ "js": "nothing.here" }));
    has(&threw, "the script threw");
    has(&agent.says("evaluate", json!({ "js": "const x = 1; x + 1" })), "use return");

    let shell = Shell::new(&app, "watcher");
    shell.ok(&["tab", "open", &sites.url("/flaky")]);
    shell.ok(&["click", "Slow page"]);
    has(&shell.ok(&["snapshot"]), "h1 \"Worth the wait\"");
    has(&shell.fails(&["wait", "for", "--text", "never", "--timeout", "200"]), "did not happen within 200 ms");
}

#[test]
fn a_script_right_after_a_refused_page_is_answered() {
    let app = App::launch();
    let mut agent = Agent::join(&app, "hasty", &[]);
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|probe| probe.local_addr()).expect("a free port").port();
    agent.ok("tab_open", json!({ "url": "about:blank" }));
    for round in 0..40 {
        agent.fails("navigate", json!({ "url": format!("http://127.0.0.1:{port}/{round}") }));
        let shown = agent.ok("evaluate", json!({ "js": "return document.body.innerText" }))["value"].to_string();
        has(&shown, &if cfg!(windows) { "ERR_CONNECTION_REFUSED".to_owned() } else { format!("127.0.0.1:{port}/{round}") });
    }
}

#[test]
fn refs_are_never_reused_after_a_navigation() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "careful", &[]);
    let search = ref_in(&agent.open(&sites.url("/shop")), "searchbox");
    lacks(&agent.says("navigate", json!({ "url": sites.url("/nested") })), &format!("{search} "));
    let stale = agent.fails("act", json!({ "action": "fill", "target": search, "value": "x", "timeout": 500 }));
    has(&stale, "stale_ref");
}

const AGENTS: usize = 10;
const BUSY_LOAD_MS: u64 = 60_000;
const TABS_EACH: usize = 3;

fn work(app: &App, sites: &Sites, index: usize, start: &Barrier) -> (Agent, Vec<String>) {
    let mut agent = Agent::join(app, &format!("worker-{index}"), &[]);
    start.wait();
    let desks: Vec<String> = (0..TABS_EACH).map(|desk| format!("desk-{index}-{desk}")).collect();
    let owned: Vec<String> = desks
        .iter()
        .map(|desk| {
            agent.ok("tab_open", json!({ "url": sites.url(&format!("/desk/{desk}")), "timeout": BUSY_LOAD_MS }))["tab"]
                .as_str()
                .expect("tab")
                .to_owned()
        })
        .collect();
    for (desk, tab) in desks.iter().zip(&owned) {
        agent.ok("act", json!({ "tab": tab, "action": "fill", "target": "label:Note", "value": format!("note for {desk}") }));
    }
    for (desk, tab) in desks.iter().zip(&owned).rev() {
        agent.ok("act", json!({ "tab": tab, "action": "click", "target": "Send" }));
        let said = agent.ok("evaluate", json!({ "tab": tab, "js": "document.querySelector('p').textContent" }))["value"].clone();
        assert_eq!(said, json!(format!("{desk} says note for {desk}")));
    }
    let seen = agent.ok("run", json!({ "steps": [{ "tool": "events_read", "tabs": owned, "limit": 1000 }] }));
    let loads: HashSet<&str> = seen["result"]["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["kind"] == "load")
        .filter_map(|event| event["data"]["tab"].as_str())
        .collect();
    assert_eq!(loads.len(), TABS_EACH, "every load is reported to worker-{index}: {seen}");
    (agent, owned)
}

#[test]
fn ten_agents_work_beside_a_person() {
    let sites = Sites::start();
    let app = App::launch_alone();
    let mine = person(&app, "tab.open", json!({ "url": sites.url("/desk/person"), "background": false }))["tab"].clone();
    let shown = |js: &str| person(&app, "evaluate", json!({ "js": js }))["value"].clone();
    person(
        &app,
        "evaluate",
        json!({ "js": "document.querySelector('input').focus(); document.documentElement.dataset.hidden = 0; document.addEventListener('visibilitychange', () => document.documentElement.dataset.hidden++); document.querySelector('input').addEventListener('blur', () => document.documentElement.dataset.blurred = 1); return 1" }),
    );
    let start = Barrier::new(AGENTS + 1);
    let workers: Vec<(Agent, Vec<String>)> = std::thread::scope(|scope| {
        let (app, sites, start) = (&app, &sites, &start);
        let handles: Vec<_> = (0..AGENTS).map(|index| scope.spawn(move || work(app, sites, index, start))).collect();
        start.wait();
        for word in ["one", "two", "three", "four"] {
            person(app, "type", json!({ "text": word }));
            assert_eq!(shown("location.pathname"), "/desk/person", "the person still sees their own tab");
        }
        handles.into_iter().map(|handle| handle.join().expect("the agent finished")).collect()
    });
    assert_eq!(shown("document.querySelector('input').value"), "onetwothreefour");
    assert_eq!(shown("document.documentElement.dataset.hidden + ' ' + document.documentElement.dataset.blurred"), "0 undefined");

    let ids: HashSet<&String> = workers.iter().flat_map(|(_, owned)| owned).collect();
    assert_eq!(ids.len(), AGENTS * TABS_EACH, "no tab is shared");
    let listed = tabs(&app);
    for (_, owned) in &workers {
        let owners: HashSet<&str> =
            listed.iter().filter(|tab| owned.iter().any(|id| tab["tab"] == json!(id))).filter_map(|tab| tab["owner"].as_str()).collect();
        assert_eq!(owners.len(), 1, "{listed:?}");
    }
    for (agent, _) in workers {
        agent.leave();
    }
    eventually("the tabs of every agent to close", || tabs(&app).iter().all(|tab| tab["owner"].is_null()).then_some(()));
    assert!(tabs(&app).iter().any(|tab| tab["tab"] == mine), "the person keeps their tab");
    assert_eq!(shown("location.pathname"), "/desk/person");
}

#[test]
fn leaving_closes_only_what_nobody_else_uses() {
    let sites = Sites::start();
    let app = App::launch();
    let mut named = Agent::known(&app, "steady");
    let kept = named.ok("tab_open", json!({ "url": sites.url("/desk/kept") }))["tab"].clone();
    let mut passing = Agent::join(&app, "passing", &[]);
    let hidden = passing.ok("tab_open", json!({ "url": sites.url("/desk/hidden") }))["tab"].clone();
    let shown = passing.ok("tab_open", json!({ "url": sites.url("/desk/shown") }))["tab"].clone();
    let given = passing.ok("tab_open", json!({ "url": sites.url("/desk/given") }))["tab"].clone();
    person(&app, "tab.show", json!({ "tab": shown }));
    passing.step(json!({ "tool": "tab_transfer", "tab": given, "toAgent": "steady" }));
    named.leave();
    passing.leave();
    let left = eventually("the hidden tab to close", || {
        let open: Vec<Value> = tabs(&app).iter().map(|tab| tab["tab"].clone()).collect();
        (!open.contains(&hidden)).then_some(open)
    });
    for tab in [&kept, &shown, &given] {
        assert!(left.contains(tab), "{tab} is still in use: {left:?}");
    }
}

#[test]
fn a_recorded_journey_plays_for_as_long_as_it_took() {
    let sites = Sites::start();
    let app = App::launch();
    let mut agent = Agent::join(&app, "presenter", &["--packs", "recording"]);
    agent.open(&sites.url("/shop"));
    let path = app.file("demo.mp4").to_string_lossy().into_owned();
    let before = Instant::now();
    agent.ok("record_start", json!({ "path": path, "compressIdle": false }));
    let started = Instant::now();
    agent.fill("label:Search products", "can");
    agent.act("click", "role:button \"Add to cart\"");
    agent.act("click", "Cart (1)");
    agent.act("click", "Go to checkout");
    agent.fill("label:Full name", "Ada Lovelace");
    let shortest = started.elapsed().as_millis() as u64;
    let stopped = agent.ok("record_stop", json!({}));
    let longest = before.elapsed().as_millis() as u64;
    let length = stopped["durationMs"].as_u64().expect("a length");
    let slack = 1000;
    assert!(length + slack >= shortest && length <= longest + slack, "{length} ms for a journey of {shortest} to {longest} ms");
    let clip = std::fs::read(stopped["path"].as_str().expect("a path")).expect("read the video");
    assert_eq!(stopped["size"], json!(clip.len()));
    sites.ledger.lock().expect("ledger").clip = clip;
    agent.open(&sites.url("/cinema"));
    let played = agent.ok("evaluate", json!({ "js": "const v = document.querySelector('video'); while (!v.error && v.readyState < 2) await new Promise((r) => setTimeout(r, 50)); if (v.error) throw new Error('unplayable ' + v.error.message); if (!Number.isFinite(v.duration)) { v.currentTime = 1e6; while (!Number.isFinite(v.duration)) await new Promise((r) => setTimeout(r, 50)); } return { ms: Math.round(v.duration * 1000), width: v.videoWidth }", "timeout": 20000 }))["value"].clone();
    assert!(played["width"].as_u64().is_some_and(|width| width > 0), "{played}");
    assert!(played["ms"].as_u64().is_some_and(|ms| ms.abs_diff(length) <= 200), "{played} for {length}");
}
