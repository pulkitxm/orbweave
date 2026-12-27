#![cfg(target_os = "linux")]

mod screen;
mod secure;
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Node, SHIFT, SHOWING, Screen, focus_in, on_page};
use secure::SelfSigned;
use serde_json::json;

const ESCAPE: u32 = 9;
const RETURN: u32 = 36;
const ADDRESS: u32 = 46;
const DOWNLOADS: u32 = 44;
const FIND: u32 = 41;
const ALL: u32 = 38;
const SIDEBAR: u32 = 26;
const TAB: u32 = 23;
const SPACE: u32 = 65;
const EQUAL: u32 = 21;
const COPY: u32 = 54;
const CLOSE: u32 = 25;
const HISTORY: u32 = 43;
const QUIET: Duration = Duration::from_millis(400);

const FIELD: &str = "<textarea autofocus style=\"position:fixed;inset:0;width:100%;height:100%\" oninput=\"document.title = 'has ' + this.value\"></textarea>";
const DIALOG: &str = "<script>setTimeout(() => alert('hello'), 200)</script>";
const ASKS: &str = "<textarea autofocus style=\"position:fixed;inset:0;width:100%;height:100%\" oninput=\"document.title = 'has ' + this.value; if (this.value === 'a') document.title = 'said ' + confirm('sure?')\"></textarea>";
const PLACE: &str = "<script>navigator.geolocation.getCurrentPosition(() => {}, () => {})</script>";
const TAKEN: &str = "<script>addEventListener('keydown', (event) => { if (event.key === 'Escape') { event.preventDefault(); document.title = 'page used it'; } })</script>";
const FULL: &str = "<script>addEventListener('fullscreenchange', () => { document.title = document.fullscreenElement ? 'entered' : 'left'; }); addEventListener('click', () => document.documentElement.requestFullscreen())</script>";
const LINKED: &str = "<p style=\"height:300px\">above</p><a href=\"/plain\" autofocus>A link in the page</a>";
const OWN_MENU: &str = "<script>addEventListener('contextmenu', (event) => { event.preventDefault(); document.title = 'own menu at ' + event.target.localName; })</script>";
const SLOW: &str = "<img src=\"/never\" alt=\"\">";
const STOPPED: &str = "document.images[0].complete";

struct Pages(Server);

impl Pages {
    fn start() -> Pages {
        let router = Router::new()
            .get("/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default().to_owned();
                if name == "never" {
                    std::thread::sleep(Duration::from_secs(40));
                }
                let body = match name.as_str() {
                    "field" | "other" => FIELD.to_owned(),
                    "dialog" => DIALOG.to_owned(),
                    "asks" => ASKS.to_owned(),
                    "place" => PLACE.to_owned(),
                    "taken" => TAKEN.to_owned(),
                    "linked" => LINKED.to_owned(),
                    "own-menu" => format!("{LINKED}{OWN_MENU}"),
                    "full" => FULL.to_owned(),
                    "slow" => SLOW.to_owned(),
                    "slow-taken" => format!("{TAKEN}{SLOW}"),
                    _ => String::new(),
                };
                let html = format!("<!doctype html><meta charset=\"utf-8\"><title>{name}</title><body style=\"height:95vh\">{body}</body>");
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
            })
            .get("/files/report.txt", |_req: Request, ex: &mut Exchange<'_>| {
                let response = Response::new(200).header("Content-Type", "application/octet-stream");
                ex.respond(response.header("Content-Disposition", "attachment; filename=\"report.txt\"").body(b"synthetic\n".to_vec()))
            });
        Pages(Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts"))
    }

    fn url(&self, name: &str) -> String {
        format!("http://{}/{name}", self.0.local_addr())
    }
}

fn to_address(screen: &Screen) -> Node {
    let field = screen.see("entry", "Address");
    let (x, y) = screen.middle(&field);
    screen.click(x, y);
    let field = screen.wait("the keyboard in the address field", || screen.focused().filter(|node| node.at("entry", "Address")));
    screen.key(&[CONTROL], ALL);
    field
}

fn to_command_bar(screen: &Screen) {
    screen.key(&[CONTROL], ADDRESS);
    screen.wait("the keyboard in the command bar", || screen.focused().filter(|node| node.role == "list item" || node.role == "combo box"));
}

fn to_empty_command_bar(screen: &Screen) {
    to_command_bar(screen);
    let field = screen.see("combo box", "Command bar");
    if !screen.text(&field).is_empty() {
        screen.key(&[], ESCAPE);
        screen.wait("the command bar to be empty", || screen.text(&field).is_empty().then_some(()));
    }
}

fn meanwhile(screen: &Screen, pages: &Pages, mut then: impl FnMut(&str)) {
    let agent = |id: &str, args| screen.agent(id, args);
    let opened = agent("tab.open", json!({ "url": pages.url("plain") })).expect("an agent opens a tab");
    let own = opened["tab"].as_str().expect("a tab id").to_owned();
    then("an agent opened a tab");
    agent("sidebar.focus", json!({})).expect("the sidebar");
    then("an agent asked for the sidebar");
    let refused = agent("palette.open", json!({})).expect_err("the command bar belongs to the person");
    assert_eq!(refused["error"]["code"], "denied_by_policy", "{refused}");
    then("an agent asked for the command bar");
    agent("downloads.show", json!({})).expect("the downloads");
    then("an agent showed the downloads");
    agent("peek", json!({ "url": pages.url("field") })).expect("a peek");
    then("an agent opened a peek");
    let _ = agent("ask.human", json!({ "question": "Which one?", "timeout": 300 }));
    then("an agent asked a question");
    let _ = agent("navigate", json!({ "tab": own, "url": pages.url("files/report.txt") }));
    then("an agent downloaded a file");
    for page in ["dialog", "place", "field"] {
        screen.person("tab.open", json!({ "url": pages.url(page), "background": true }));
        then(&format!("a page in the background was opened: {page}"));
    }
    agent("tab.close", json!({ "tab": own })).expect("close its tab");
    then("an agent closed its tab");
}

#[test]
fn nothing_in_the_background_takes_the_keyboard_from_a_page() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click_page(&tab, 800, 400);
    let mut typed = String::new();
    let mut type_on = |event: &str| {
        std::thread::sleep(QUIET);
        screen.write("ab");
        typed.push_str("ab");
        screen.wait(&format!("the page to hold the text after: {event}"), || {
            (screen.listed(&tab)["title"] == format!("has {typed}")).then_some(())
        });
    };
    type_on("nothing happened");
    meanwhile(&screen, &pages, type_on);
}

#[test]
fn nothing_in_the_background_takes_the_keyboard_from_the_address_field() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("field"));
    let field = to_address(&screen);
    let mut typed = String::new();
    let mut type_on = |event: &str| {
        std::thread::sleep(QUIET);
        screen.write("ab");
        typed.push_str("ab");
        screen.wait(&format!("the address field to hold the text after: {event}"), || (screen.text(&field) == typed).then_some(()));
    };
    type_on("nothing happened");
    meanwhile(&screen, &pages, type_on);
}

#[test]
fn a_click_selects_the_address_until_the_field_has_the_keyboard() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let address = pages.url("field");
    let tab = screen.open_tab(&address);
    let field = screen.see("entry", "Address");
    let (x, y) = screen.middle(&field);
    let to_page = || {
        screen.click_page(&tab, 800, 400);
        screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    };
    let to_field = || screen.wait("the keyboard in the field", || screen.focused().filter(|node| node.at("entry", "Address")));
    let holds = |what: &str, fits: &dyn Fn(&str) -> bool| screen.wait(what, || Some(screen.text(&field)).filter(|text| fits(text)));
    let marks = |what: &str, fits: &dyn Fn(usize) -> bool| screen.wait(what, || screen.marked(&field).filter(|count| fits(*count)));
    let click = || screen.click(x, y);
    let press_a_while = || {
        screen.press(x, y);
        holds("the whole address in the field", &|text| text == address);
        screen.point(x + 1, y);
        screen.release(x + 1, y);
    };
    let rounds: [(&str, &dyn Fn()); 3] = [("first", &click), ("second", &click), ("slow", &press_a_while)];
    for (round, press) in rounds {
        to_page();
        press();
        to_field();
        marks("the whole address to be selected", &|count| count == address.len());
        screen.write("ab");
        holds(&format!("the {round} click to select the whole address"), &|text| text == "ab");
        screen.key(&[], ESCAPE);
        holds("the address again", &|text| text == address);
    }
    screen.click(x - 40, y);
    marks("nothing to be selected", &|count| count == 0);
    screen.write("w");
    let edited = holds("a click in the field to place the caret", &|text| text.len() == address.len() + 1);
    assert_eq!(edited.replacen('w', "", 1), address);
    screen.key(&[], ESCAPE);
    holds("the address again", &|text| text == address);
    to_page();
    screen.drag((x, x - 40), y);
    to_field();
    marks("a part to be selected", &|count| count > 0 && count < address.len());
    screen.write("w");
    let part = holds("a drag to select a part of the address", &|text| text.contains('w'));
    assert!(part.len() > 1 && part.len() < address.len(), "{part}");
}

#[test]
fn what_closes_gives_the_keyboard_back_to_the_page_that_had_it() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let first = screen.open_tab(&pages.url("field"));
    let second = screen.open_tab(&pages.url("other"));
    screen.person("split.create", json!({ "tabs": [first, second] }));
    for (tab, x) in [(&first, 500), (&second, 1100)] {
        screen.click_page(tab, x, 400);
        let mut typed = String::new();
        let mut type_on = || {
            screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
            screen.write("ab");
            typed.push_str("ab");
            screen.titled(tab, &format!("has {typed}"));
        };
        type_on();
        for (held, key, role, name) in
            [(&[CONTROL][..], DOWNLOADS, "push button", "Show history"), (&[CONTROL], FIND, "entry", "Find in page")]
        {
            screen.lands(held, key, role, name);
            screen.key(&[], ESCAPE);
            type_on();
        }
        to_empty_command_bar(&screen);
        screen.key(&[], ESCAPE);
        type_on();
        screen.lands(&[CONTROL], FIND, "entry", "Find in page");
        screen.write("ab");
        screen.key(&[], RETURN);
        screen.key(&[], ESCAPE);
        screen.key(&[], ESCAPE);
        type_on();
        screen.key(&[CONTROL, SHIFT], SIDEBAR);
        screen.wait("the sidebar to take the keyboard", || screen.focused().filter(|node| node.role == "tree item"));
        screen.key(&[], ESCAPE);
        type_on();
    }
}

#[test]
fn a_dialog_of_the_page_in_use_takes_the_keyboard_and_returns_it() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    for (key, said) in [(RETURN, "said true"), (ESCAPE, "said false")] {
        let tab = screen.open_tab(&pages.url("asks"));
        screen.click_page(&tab, 800, 400);
        screen.write("a");
        screen.wait("the dialog to take the keyboard", || screen.focused().filter(|node| node.role == "push button"));
        screen.key(&[], key);
        screen.titled(&tab, said);
        screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
        screen.write("b");
        screen.titled(&tab, "has ab");
    }
}

#[test]
fn a_copied_link_is_told_and_the_history_opens_ready_to_search() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click_page(&tab, 800, 400);
    let notices = screen.wait("the place for notices", || {
        screen.tree().into_iter().skip_while(|node| !node.at("landmark", "Page")).find(|node| node.role == "status bar")
    });
    screen.key(&[CONTROL, SHIFT], COPY);
    screen.wait("the notice about the link", || {
        let mut shown = Vec::new();
        screen.walk(&notices.bus, &notices.path, 0, &mut shown);
        shown.iter().any(|node| screen.text(node).contains("Link copied")).then_some(())
    });
    screen.lands(&[CONTROL], HISTORY, "entry", "Search history");
}

#[test]
fn an_address_typed_after_a_split_opens_in_the_new_pane() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let first = screen.open_tab(&pages.url("field"));
    screen.click_page(&first, 800, 400);
    let listed = || screen.person("tabs.list", json!({ "scope": "all" }))["tabs"].as_array().cloned().unwrap_or_default();
    let before = listed().len();
    screen.key(&[CONTROL, SHIFT], EQUAL);
    screen.wait("the new pane", || (listed().len() == before + 1).then_some(()));
    to_command_bar(&screen);
    screen.write(&pages.url("other"));
    screen.key(&[], RETURN);
    screen.wait("the address in the new pane", || listed().iter().any(|tab| tab["url"] == pages.url("other")).then_some(()));
    assert_eq!(screen.listed(&first)["url"], pages.url("field"));
    assert_eq!(listed().len(), before + 1, "{:?}", listed());
}

#[test]
fn a_click_in_a_pane_makes_it_the_pane_in_use() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let first = screen.open_tab(&pages.url("field"));
    let second = screen.open_tab(&pages.url("other"));
    screen.person("split.create", json!({ "tabs": [first, second] }));
    for (tab, x, name, typed) in [(&first, 500, "field", "a"), (&second, 1100, "other", "a"), (&first, 500, "field", "aa")] {
        screen.click_page(tab, x, 400);
        screen.write("a");
        screen.titled(tab, &format!("has {typed}"));
        let field = to_address(&screen);
        screen.wait(&format!("the address of {name}, the pane in use"), || (screen.text(&field) == pages.url(name)).then_some(()));
        screen.key(&[], ESCAPE);
    }
    screen.click_page(&second, 1100, 400);
    screen.click_page(&first, 500, 400);
    screen.key(&[CONTROL], CLOSE);
    screen.wait("the shortcut to close the pane in use", || screen.listed(&first).is_null().then_some(()));
    assert!(!screen.listed(&second).is_null(), "the shortcut closed the other pane");
}

#[test]
fn a_peek_a_person_opens_takes_the_keyboard_and_returns_it() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click_page(&tab, 800, 400);
    screen.write("a");
    screen.titled(&tab, "has a");
    let peek = screen.person("peek", json!({ "url": pages.url("other") }))["tab"].as_str().expect("a tab id").to_owned();
    screen.wait("the keyboard on the peek", || screen.focused().filter(|node| node.name.starts_with("Peek, ")));
    screen.click_page(&peek, 700, 400);
    screen.write("b");
    screen.titled(&peek, "has b");
    screen.key(&[], ESCAPE);
    screen.wait("the peek to close", || screen.listed(&peek).is_null().then_some(()));
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    screen.write("c");
    screen.titled(&tab, "has ac");
}

#[test]
fn escape_reaches_the_page_before_it_stops_the_load() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let open = |name: &str| {
        let opened = screen.person("tab.open", json!({ "url": pages.url(name), "background": false, "waitUntil": "none" }));
        let tab = opened["tab"].as_str().expect("a tab id").to_owned();
        screen.titled(&tab, name);
        screen.click_page(&tab, 800, 400);
        assert_eq!(screen.evaluate(&tab, STOPPED), false);
        screen.key(&[], ESCAPE);
        tab
    };
    let used = open("slow-taken");
    screen.titled(&used, "page used it");
    std::thread::sleep(QUIET);
    assert_eq!(screen.evaluate(&used, STOPPED), false, "the page used Escape, and the load stopped");
    let unused = open("slow");
    screen.wait("Escape to stop the load", || (screen.evaluate(&unused, STOPPED) == true).then_some(()));
}

#[test]
fn escape_reaches_the_page_before_it_closes_the_peek() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("plain"));
    let peek = |name: &str| {
        let tab = screen.person("peek", json!({ "url": pages.url(name) }))["tab"].as_str().expect("a tab id").to_owned();
        screen.titled(&tab, name);
        screen.click_page(&tab, 700, 400);
        screen.key(&[], ESCAPE);
        tab
    };
    let used = peek("taken");
    screen.titled(&used, "page used it");
    std::thread::sleep(QUIET);
    assert!(!screen.listed(&used).is_null(), "the page used Escape, and the peek closed");
    screen.person("peek.close", json!({}));
    let unused = peek("plain");
    screen.wait("Escape to close the peek", || screen.listed(&unused).is_null().then_some(()));
}

#[test]
fn escape_that_leaves_full_screen_does_nothing_else() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("plain"));
    let peek = screen.person("peek", json!({ "url": pages.url("full") }))["tab"].as_str().expect("a tab id").to_owned();
    screen.titled(&peek, "full");
    screen.wait("the keyboard on the peek", || screen.focused().filter(|node| node.name.starts_with("Peek, ")));
    screen.click_page(&peek, 700, 400);
    screen.titled(&peek, "entered");
    screen.key(&[], ESCAPE);
    screen.titled(&peek, "left");
    std::thread::sleep(QUIET);
    assert!(!screen.listed(&peek).is_null(), "one Escape left full screen and closed the peek");
}

struct Outside {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Outside {
    fn start() -> Outside {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a proxy for the test");
        let port = listener.local_addr().expect("its address").port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let log = Arc::clone(&log);
                std::thread::spawn(move || Outside::answer(stream, &log));
            }
        });
        Outside { port, asked }
    }

    fn answer(mut stream: TcpStream, log: &Mutex<Vec<String>>) {
        let mut lines = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|line| !line.is_empty());
        let request = lines.next().unwrap_or_default();
        lines.for_each(drop);
        let body = "<!doctype html><title>outside</title>";
        let answer = if request.starts_with("GET ") {
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        } else {
            "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
        };
        log.lock().expect("the log").push(request);
        let _ = stream.write_all(answer.as_bytes());
    }

    fn asked(&self, host: &str) -> Vec<String> {
        self.asked.lock().expect("the log").iter().filter(|request| request.contains(host)).cloned().collect()
    }
}

fn list_a_dangerous_site(data: &Path) {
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
}

#[test]
fn the_warning_about_a_dangerous_site_is_safe_with_the_keyboard_alone() {
    let outside = Outside::start();
    let plan = json!({ "proxy": format!("http://127.0.0.1:{}", outside.port) }).to_string();
    let Some(screen) = Screen::open_with(&[("ORBWEAVE_TEST_NETWORK", &plan)], list_a_dangerous_site) else { return };
    screen.wait("the list of dangerous sites", || {
        let status = screen.person("shields.status", json!({}));
        status["lists"].as_array()?.iter().find(|list| list["name"] == "phishing" && list["rules"] == 1).map(|_| ())
    });
    let start = "http://safe.test/";
    let tab = screen.open_tab(start);
    let safe = ("push button", "Go back");
    let open = ("push button", "Open anyway");
    let ringed = || {
        let ring = screen.evaluate(
            &tab,
            "(({ outlineStyle, outlineWidth }) => outlineStyle + ' ' + outlineWidth)(getComputedStyle(document.activeElement))",
        );
        assert_eq!(ring, "solid 2px", "the button with the keyboard has no visible ring");
    };
    let leaves = |key: u32| {
        screen.key(&[], key);
        screen.wait("the page before", || (screen.listed(&tab)["url"] == start).then_some(()));
        screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    };
    let warned = || {
        to_command_bar(&screen);
        screen.write("http://danger.test/");
        screen.key(&[], RETURN);
        screen.wait("the keyboard on the safe choice", || screen.focused().filter(|node| node.at(safe.0, safe.1)));
        ringed();
    };
    for key in [RETURN, SPACE, ESCAPE] {
        warned();
        leaves(key);
    }
    warned();
    screen.lands(&[], TAB, open.0, open.1);
    ringed();
    screen.key(&[], RETURN);
    std::thread::sleep(QUIET);
    assert!(screen.focused().is_some_and(|node| node.at(open.0, open.1)), "Enter left the warning");
    leaves(ESCAPE);
    warned();
    screen.lands(&[], TAB, open.0, open.1);
    screen.lands(&[SHIFT], TAB, safe.0, safe.1);
    screen.lands(&[], TAB, open.0, open.1);
    assert_eq!(outside.asked("danger.test"), Vec::<String>::new(), "the site was asked for before a person chose it");
    screen.key(&[], SPACE);
    screen.wait("the site to open", || (!outside.asked("danger.test").is_empty()).then_some(()));
}

#[test]
fn a_page_that_crashes_is_not_announced_as_loaded() {
    let Some(screen) = Screen::open() else { return };
    let pages = Pages::start();
    let before = screen.page_processes();
    let tab = screen.open_tab(&pages.url("calm"));
    screen.titled(&tab, "calm");
    screen.lands(&[CONTROL, SHIFT], 26, "tree item", "calm");
    for page in screen.page_processes().difference(&before) {
        support::kill(*page);
    }
    screen.hear(&format!("{} did not open", pages.0.local_addr()));
}

#[test]
fn a_site_with_a_bad_certificate_cannot_be_reached_with_the_keyboard() {
    let pages = Pages::start();
    let secure = SelfSigned::start();
    let Some(screen) = Screen::open() else { return };
    let start = pages.url("field");
    let address = secure.url();
    let tab = screen.open_tab(&start);
    to_command_bar(&screen);
    screen.write(&address);
    screen.key(&[], RETURN);
    let back = ("push button", "Go back");
    let retry = ("push button", "Try again");
    let site = address.trim_start_matches("https://").trim_end_matches("/page");
    let explained = || {
        screen.titled(&tab, site);
        screen.wait("the keyboard on the safe choice", || screen.focused().filter(|node| node.at(back.0, back.1)));
    };
    explained();
    screen.see("heading", "This page did not open");
    screen.hear(&address);
    for key in [RETURN, SPACE, ESCAPE] {
        screen.key(&[], key);
        screen.wait("the page before", || (screen.listed(&tab)["url"] == start).then_some(()));
        screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
        let error = screen.refused("navigate", json!({ "tab": tab, "url": address })).to_string();
        assert!(error.contains("certificate"), "{error}");
        explained();
    }
    screen.lands(&[], TAB, retry.0, retry.1);
    screen.key(&[], RETURN);
    std::thread::sleep(QUIET);
    explained();
    assert_eq!(screen.listed(&tab)["url"], address, "a new try left the address");
    to_address(&screen);
    screen.refused("navigate", json!({ "tab": tab, "url": address }));
    screen.hear(&format!("{site} did not open"));
    assert!(!secure.asked(), "the site was asked for its page");
}

const F10: u32 = 76;
const MENU: u32 = 135;
const COMMA: u32 = 59;
const SOURCE: u32 = 30;
const REOPEN: u32 = 28;
const DOWN: u32 = 116;
const HOME: u32 = 110;

fn to_sidebar(screen: &Screen, title: &str) {
    screen.key(&[CONTROL, SHIFT], SIDEBAR);
    screen.wait("the keyboard in the list of tabs", || screen.focused().filter(|node| node.role == "tree item"));
    screen.key(&[], HOME);
    screen.wait("the first row", || {
        let tree = screen.tree();
        let first = tree.iter().find(|node| node.role == "tree item")?;
        focus_in(&tree).filter(|node| node.path == first.path)
    });
    screen.step_to(DOWN, title, |node| node.at("tree item", title));
}

fn choose(screen: &Screen, item: &str) {
    screen.key(&[SHIFT], F10);
    screen.wait("the menu", || screen.focused().filter(|node| node.role == "menu item"));
    screen.step_to(DOWN, item, |node| node.name == item);
    screen.key(&[], RETURN);
}

#[test]
fn a_page_a_person_opens_from_the_sidebar_takes_the_keyboard() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let gone = screen.open_tab(&pages.url("other"));
    let field = screen.open_tab(&pages.url("field"));
    screen.person("tab.close", json!({ "tab": gone }));
    screen.page_ready(&field, 800, 400);
    let opens: [(&str, &[u32], u32); 4] = [
        ("settings", &[CONTROL], COMMA),
        ("the history", &[CONTROL], HISTORY),
        ("the source", &[CONTROL], SOURCE),
        ("a closed tab", &[CONTROL, SHIFT], REOPEN),
    ];
    for (name, held, key) in opens {
        screen.key(&[CONTROL, SHIFT], SIDEBAR);
        screen.wait("the keyboard in the sidebar", || screen.focused().filter(|node| node.role == "tree item"));
        screen.key(held, key);
        screen.wait(&format!("the keyboard to leave the sidebar for {name}"), || on_page(&screen.tree()).then_some(()));
    }
    let surfaces: [(&str, &dyn Fn()); 3] = [
        ("the command bar", &|| to_command_bar(&screen)),
        ("the find bar", &|| screen.lands(&[CONTROL], FIND, "entry", "Find in page")),
        ("the downloads", &|| screen.lands(&[CONTROL], DOWNLOADS, "push button", "Show history")),
    ];
    for (surface, open) in surfaces {
        open();
        screen.key(&[CONTROL], COMMA);
        screen.wait(&format!("the keyboard to leave {surface} for the settings"), || on_page(&screen.tree()).then_some(()));
    }
    screen.person("tab.show", json!({ "tab": field }));
    to_sidebar(&screen, "other");
    choose(&screen, "Open in peek");
    screen.wait("the keyboard on the peek", || screen.focused().filter(|node| node.name.starts_with("Peek, ")));
    screen.key(&[], ESCAPE);
    screen.wait("the row to have the keyboard again", || screen.focused().filter(|node| node.at("tree item", "other")));
    screen.key(&[CONTROL], COMMA);
    screen.wait("the settings to have the keyboard", || on_page(&screen.tree()).then_some(()));
}

#[test]
fn what_closes_gives_the_keyboard_back_to_the_sidebar_that_had_it() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("other"));
    let shown = screen.open_tab(&pages.url("field"));
    screen.page_ready(&shown, 800, 400);
    let back = |after: &str| {
        screen.key(&[], ESCAPE);
        screen
            .wait(&format!("the row to have the keyboard after {after}"), || screen.focused().filter(|node| node.at("tree item", "other")));
    };
    to_sidebar(&screen, "other");
    screen.key(&[SHIFT], F10);
    screen.wait("the menu", || screen.focused().filter(|node| node.role == "menu item"));
    back("the menu");
    choose(&screen, "Open in peek");
    screen.wait("the keyboard on the peek", || screen.focused().filter(|node| node.name.starts_with("Peek, ")));
    back("the peek");
    to_empty_command_bar(&screen);
    back("the command bar");
    screen.lands(&[CONTROL], FIND, "entry", "Find in page");
    back("the find bar");
    screen.lands(&[CONTROL], DOWNLOADS, "push button", "Show history");
    back("the downloads");
}

#[test]
fn the_page_gets_the_keyboard_when_the_place_it_came_from_is_gone() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let watched = screen.open_tab(&pages.url("other"));
    let tab = screen.open_tab(&pages.url("field"));
    to_sidebar(&screen, "other");
    choose(&screen, "Open in peek");
    screen.wait("the keyboard on the peek", || screen.focused().filter(|node| node.name.starts_with("Peek, ")));
    screen.person("tab.close", json!({ "tab": watched }));
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    screen.write("a");
    screen.titled(&tab, "has a");
}

#[test]
fn a_menu_gives_the_keyboard_back_to_the_page_or_the_button() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click_page(&tab, 800, 400);
    screen.write("a");
    screen.titled(&tab, "has a");
    let menu = || screen.tree().iter().any(|node| node.role == "menu" && node.is(SHOWING));
    let opens: [(&dyn Fn(), &str, &str); 2] =
        [(&|| screen.right_click(800, 400), "b", "has ab"), (&|| screen.key(&[SHIFT], F10), "c", "has abc")];
    for (open, letter, title) in opens {
        open();
        screen.wait("the menu of the page", || menu().then_some(()));
        screen.key(&[], ESCAPE);
        screen.wait("the menu of the page to close", || (!menu()).then_some(()));
        screen.write(letter);
        screen.titled(&tab, title);
    }
    to_address(&screen);
    let shields = screen.step_to(TAB, "the shields", |node| node.name.starts_with("Shields up"));
    screen.key(&[], SPACE);
    screen.wait("the menu", || screen.focused().filter(|node| node.role.contains("menu item")));
    screen.key(&[], ESCAPE);
    screen.wait("the button to have the keyboard", || screen.focused().filter(|node| node.name == shields.name));
    screen.key(&[], ESCAPE);
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    screen.write("d");
    screen.titled(&tab, "has abcd");
}

const LETTER_N: u32 = 57;

fn page_menu_item(screen: &Screen, name: &str) -> Node {
    screen.wait(&format!("{name:?} in the menu of the page"), || {
        screen.tree().into_iter().find(|node| node.role.contains("menu item") && node.name == name)
    })
}

fn on_the_link(screen: &Screen, url: &str) -> (String, Node) {
    let tab = screen.open_tab(url);
    screen.click(800, 700);
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    let link = screen.wait("the keyboard on the link", || {
        screen.key(&[], TAB);
        screen.focused().filter(|node| node.at("link", "A link in the page"))
    });
    (tab, link)
}

#[test]
fn the_menu_of_a_page_opens_by_key_at_the_link_in_use() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let (_, link) = on_the_link(&screen, &pages.url("linked"));
    let (across, down) = screen.middle(&link);
    let colors = |x: u32, y: u32| (0..6).map(|step| screen.pixel(x as i16, (y + step * 10) as i16)).collect::<Vec<_>>();
    let empty = (colors(across, down + 20), colors(810, 710));
    for (held, key) in [(&[][..], MENU), (&[SHIFT][..], F10)] {
        screen.key(held, key);
        page_menu_item(&screen, "Open link in new tab");
        screen.wait("the menu under the link", || (colors(across, down + 20) != empty.0).then_some(()));
        assert_eq!(colors(810, 710), empty.1, "the menu does not open where the pointer rests");
        screen.key(&[], ESCAPE);
        screen.wait("the menu to close and the link to have the keyboard", || {
            screen.focused().filter(|node| node.name == "A link in the page")
        });
    }
    screen.person("settings.set", json!({ "key": "general.system_context_menu", "value": true }));
    std::thread::sleep(QUIET);
    screen.key(&[], MENU);
    page_menu_item(&screen, "Open link in new tab");
    screen.key(&[], ESCAPE);
}

#[test]
fn a_page_with_its_own_menu_opens_that_one_by_key() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let (tab, _) = on_the_link(&screen, &pages.url("own-menu"));
    screen.key(&[SHIFT], F10);
    screen.titled(&tab, "own menu at a");
    std::thread::sleep(QUIET);
    let shown: Vec<String> = screen.tree().into_iter().filter(|node| node.role.contains("menu item")).map(|node| node.name).collect();
    assert!(shown.is_empty(), "one key opens one menu: {shown:?}");
}

#[test]
fn a_new_private_space_opens_a_new_tab_ready_for_an_address() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    let before = screen.person("spaces.list", json!({}))["spaces"].as_array().map_or(0, Vec::len);
    let ready = |after: &str| {
        screen.wait(&format!("the keyboard in the field of the new tab after {after}"), || {
            screen.focused().filter(|node| on_page(&screen.tree()) && node.name == "Search or enter address")
        });
    };
    screen.click_page(&tab, 800, 400);
    screen.key(&[CONTROL, SHIFT], LETTER_N);
    ready("the shortcut on the page");
    screen.key(&[CONTROL, SHIFT], SIDEBAR);
    screen.wait("the keyboard in the sidebar", || screen.focused().filter(|node| node.role == "tree item"));
    screen.key(&[CONTROL, SHIFT], LETTER_N);
    ready("the shortcut in the sidebar");
    to_command_bar(&screen);
    screen.write("incognito");
    let command = |node: &Node| node.name.starts_with("New private Space");
    screen.wait("the command", || screen.tree().into_iter().find(command));
    screen.step_to(DOWN, "the command", command);
    screen.key(&[], RETURN);
    screen.wait("the third private Space", || {
        (screen.person("spaces.list", json!({}))["spaces"].as_array().map_or(0, Vec::len) == before + 3).then_some(())
    });
    ready("the command bar");
    let address = pages.url("other");
    screen.write(&address);
    screen.key(&[], RETURN);
    screen.wait("the page in the private Space", || {
        let listed = screen.person("tabs.list", json!({ "scope": "all" }));
        listed["tabs"].as_array().into_iter().flatten().any(|tab| tab["url"] == address).then_some(())
    });
}

#[test]
fn a_result_chosen_right_after_typing_stays_chosen() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("field"));
    screen.open_tab(&pages.url("other"));
    for _ in 0..4 {
        to_empty_command_bar(&screen);
        screen.write("incognito");
        screen.key(&[], DOWN);
        screen.wait("the command below the search", || screen.focused().filter(|node| node.name == "New private Space"));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(screen.focused().map(|node| node.name).as_deref(), Some("New private Space"));
        screen.key(&[], ESCAPE);
    }
}

#[test]
fn a_space_without_tabs_keeps_the_keyboard_in_the_address_field() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click_page(&tab, 800, 400);
    screen.key(&[CONTROL, SHIFT], LETTER_N);
    screen.wait("the new tab", || screen.focused().filter(|node| node.name == "Search or enter address"));
    screen.key(&[CONTROL], CLOSE);
    let rests = |after: &str| {
        screen.wait(&format!("the address field to have the keyboard after {after}"), || {
            screen.focused().filter(|node| node.at("entry", "Address"))
        });
    };
    rests("the last tab");
    screen.key(&[CONTROL], REOPEN);
    screen.wait("the command bar", || screen.focused().filter(|node| ["list item", "combo box"].contains(&node.role.as_str())));
    screen.key(&[], ESCAPE);
    rests("the command bar");
    screen.lands(&[CONTROL], DOWNLOADS, "push button", "Show history");
    screen.key(&[], ESCAPE);
    rests("the downloads");
    screen.key(&[], ESCAPE);
    rests("Escape");
    let address = pages.url("other");
    screen.write(&address);
    screen.key(&[], RETURN);
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
}

#[test]
fn return_on_an_empty_command_bar_stays_in_a_new_space() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&pages.url("other"));
    screen.open_tab(&pages.url("field"));
    let space = screen.person("space.create", json!({ "name": "Garden", "switch": true }))["space"].clone();
    let current = || {
        let listed = screen.person("spaces.list", json!({}));
        let active = listed["spaces"].as_array().into_iter().flatten().find(|space| space["active"] == true);
        active.map(|space| space["space"].clone()).unwrap_or_default()
    };
    let (x, y) = screen.middle(&screen.see("push button", "Press Ctrl+T to open a tab"));
    screen.click(x, y);
    screen.wait("the command bar", || screen.focused().filter(|node| node.role == "combo box"));
    screen.key(&[], RETURN);
    std::thread::sleep(QUIET);
    assert_eq!(current(), space, "Return on the empty field left the Space");
    let address = pages.url("plain");
    screen.write(&address);
    screen.key(&[], RETURN);
    screen.wait("the page in the new Space", || {
        let listed = screen.person("tabs.list", json!({ "scope": "all" }));
        listed["tabs"].as_array().into_iter().flatten().any(|tab| tab["url"] == address && tab["space"] == space).then_some(())
    });
    assert!(!screen.tree().iter().any(|node| node.name == "Press Ctrl+T to open a tab"), "the line stays over a page");
}

#[test]
fn the_message_of_a_download_is_reached_from_the_page_with_the_keyboard() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&pages.url("field"));
    screen.click(800, 400);
    screen.person("navigate", json!({ "tab": tab, "url": pages.url("files/report.txt") }));
    screen.see("push button", "Open report.txt");
    screen.lands(&[CONTROL, SHIFT], SIDEBAR, "push button", "Open report.txt");
    screen.key(&[SHIFT], MENU);
    screen.wait("the menu", || screen.focused().filter(|node| node.role == "menu item" && node.name == "Open"));
    screen.see("menu item", "Show in folder");
    screen.key(&[], ESCAPE);
    screen.wait("the button again", || screen.focused().filter(|node| node.at("push button", "Open report.txt")));
    screen.key(&[], ESCAPE);
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    assert!(!screen.tree().iter().any(|node| node.at("push button", "Open report.txt")), "the message stays after Escape");
}

#[test]
fn an_empty_space_opened_from_a_split_shows_neither_pane() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let panes = [screen.open_tab(&pages.url("field")), screen.open_tab(&pages.url("other"))];
    screen.person("split.create", json!({ "tabs": panes }));
    for (name, pane, x) in [("Garden", &panes[0], 500), ("Harbor", &panes[1], 1100)] {
        screen.person("tab.show", json!({ "tab": panes[0] }));
        screen.click_page(pane, x, 400);
        let space = screen.person("space.create", json!({ "name": name, "switch": true }))["space"].clone();
        for pane in &panes {
            let hidden = || (screen.evaluate(pane, "document.visibilityState") == "hidden").then_some(());
            screen.wait(&format!("a pane to leave {name}"), hidden);
        }
        let opened = screen.person("tab.open", json!({ "url": pages.url("other"), "background": false }))["tab"].clone();
        assert_eq!(screen.listed(opened.as_str().expect("a tab id"))["space"], space);
    }
}

#[test]
fn a_page_of_the_browser_in_a_pane_is_a_page_like_any_other() {
    let pages = Pages::start();
    let Some(screen) = Screen::open() else { return };
    let page = screen.open_tab(&pages.url("field"));
    let settings = screen.person("settings.show", json!({}))["tab"].as_str().expect("a tab id").to_owned();
    screen.person("split.create", json!({ "tabs": [page, settings] }));
    screen.click_page(&page, 500, 400);
    let search = screen.see("entry", "Search settings");
    let (x, y) = screen.middle(&search);
    screen.click(x, y);
    let held = || screen.wait("the keyboard in the settings", || screen.focused().filter(|node| node.at("entry", "Search settings")));
    held();
    screen.lands(&[CONTROL], DOWNLOADS, "push button", "Show history");
    screen.key(&[], ESCAPE);
    held();
    screen.key(&[CONTROL], CLOSE);
    screen.wait("the settings to close", || screen.listed(&settings).is_null().then_some(()));
    assert!(!screen.listed(&page).is_null(), "the shortcut closed the other pane");
}
