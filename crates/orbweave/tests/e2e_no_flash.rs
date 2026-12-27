#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::time::Duration;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Screen};
use serde_json::{Value, json};

const PAGE: [u8; 3] = [32, 48, 64];
const PLACE: (i16, i16) = (900, 500);
const NEXT: u32 = 23;
const WHITE: [u8; 3] = [255; 3];
const SLOW_BODY: Duration = Duration::from_millis(700);

fn site() -> Server {
    const HTML: (&str, &str) = ("Content-Type", "text/html; charset=utf-8");
    const BODY: &str = "<body style=\"margin:0;background:rgb(32,48,64)\">";
    let router = Router::new()
        .get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
            let name = req.param("name").unwrap_or_default().to_owned();
            let html = format!("<!doctype html><title>{name}</title>{BODY}");
            ex.respond(Response::new(200).header(HTML.0, HTML.1).body(html.into_bytes()))
        })
        .get("/slow", |_req: Request, ex: &mut Exchange<'_>| {
            let mut page = ex.chunked(200, &[HTML])?;
            page.chunk(format!("<!doctype html><title>slow</title><!--{}-->", " ".repeat(4096)).as_bytes())?;
            std::thread::sleep(SLOW_BODY);
            page.chunk(BODY.as_bytes())?;
            page.finish().map(|_| ())
        });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts")
}

fn dark(color: &[u8; 3]) -> bool {
    color.iter().all(|part| *part < 90)
}

fn settles(screen: &Screen, tab: &str, fits: impl Fn(&[u8; 3]) -> bool) {
    screen.drawn(tab);
    screen.wait("the color of the page", || fits(&screen.pixel(PLACE.0, PLACE.1)).then_some(()));
    screen.drawn(tab);
}

fn asleep(screen: &Screen, tab: &str) -> bool {
    screen.listed(tab)["sleeping"] == true
}

fn sleeping_beside_the_shown(screen: &Screen, server: &Server) -> Vec<String> {
    let mut tabs = Vec::new();
    for name in ["one", "two", "three"] {
        let tab = screen.open_tab(&format!("http://{}/page/{name}", server.local_addr()));
        screen.titled(&tab, name);
        tabs.push(tab);
    }
    screen.wait("the page on the screen", || (screen.pixel(PLACE.0, PLACE.1) == PAGE).then_some(()));
    screen.person("tabs.sleep.others", json!({}));
    tabs.pop();
    screen.wait("the other tabs to sleep", || tabs.iter().all(|tab| asleep(screen, tab)).then_some(()));
    tabs
}

fn wake_the_next(screen: &Screen, sleeping: &[String]) {
    screen.key(&[CONTROL], NEXT);
    let woken = screen.wait("a tab to wake", || sleeping.iter().find(|tab| !asleep(screen, tab)));
    let there = "document.readyState === 'complete' && location.pathname.startsWith('/page/')";
    screen.wait("its page", || (screen.evaluate(woken, there) == true).then_some(()));
    screen.drawn(woken);
    screen.wait("the page on the screen", || (screen.pixel(PLACE.0, PLACE.1) == PAGE).then_some(()));
}

fn opened(screen: &Screen, answer: &Value) {
    screen.drawn(answer["tab"].as_str().expect("a tab id"));
}

#[test]
fn a_tab_that_wakes_shows_no_color_but_its_own() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    let sleeping = sleeping_beside_the_shown(&screen, &server);
    let seen = screen.colors_during(PLACE, || wake_the_next(&screen, &sleeping));
    assert_eq!(seen, [PAGE], "another color showed through");
}

#[test]
fn the_marks_of_a_search_leave_the_page_with_it() {
    const WORDS: &str = "data:text/html,<title>words</title><body style=\"margin:0;color:transparent;font:200px monospace\">mm mm";
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(WORDS);
    screen.titled(&tab, "words");
    let second = || screen.pixel(740, 150);
    screen.wait("the plain page", || (second() == WHITE).then_some(()));
    for ends in
        [&|| screen.person("find.close", json!({ "tab": tab })), &|| screen.person("find.in.page", json!({ "tab": tab, "text": "x" }))]
            as [&dyn Fn() -> Value; 2]
    {
        screen.person("find.in.page", json!({ "tab": tab, "text": "mm" }));
        screen.wait("the second match to be marked", || (second() != WHITE).then_some(()));
        ends();
        screen.wait("the marks to leave", || (second() == WHITE).then_some(()));
    }
}

#[test]
fn a_page_in_the_dark_scheme_keeps_a_dark_background() {
    const DARK: &str = "data:text/html,<meta name=color-scheme content=dark><title>dark</title>";
    const BOTH: &str = "data:text/html,<title>both</title><style>:root{color-scheme:light dark}</style>";
    const PLAIN: &str = "data:text/html,<title>plain</title>";
    let Some(screen) = Screen::open() else { return };
    for (mode, page, is_dark) in
        [("light", DARK, true), ("light", BOTH, false), ("light", PLAIN, false), ("dark", DARK, true), ("dark", BOTH, true)]
    {
        screen.person("settings.set", json!({ "key": "appearance.mode", "value": mode }));
        let fits = |color: &[u8; 3]| if is_dark { dark(color) } else { *color == WHITE };
        let seen = screen.colors_during(PLACE, || settles(&screen, &screen.open_tab(page), fits));
        assert!(seen.last().is_some_and(fits), "{page} in {mode} mode is {seen:?}");
    }
    let tab = screen.open_tab(DARK);
    screen.titled(&tab, "dark");
    screen.person("navigate", json!({ "tab": tab, "url": PLAIN }));
    screen.titled(&tab, "plain");
    screen.wait("the white of a plain page", || (screen.pixel(900, 500) == WHITE).then_some(()));
    screen.person("navigate", json!({ "tab": tab, "url": DARK }));
    screen.titled(&tab, "dark");
    screen.wait("the dark of the next page", || (screen.pixel(900, 500)[0] < 90).then_some(()));
}

#[test]
fn a_dark_page_with_a_light_card_wakes_on_a_dark_background() {
    const CARD: &str = "data:text/html,<meta name=color-scheme content=dark><title>card</title><div style=\"position:fixed;inset:0 0 60px;background:rgb(240,244,248)\">";
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(CARD);
    screen.titled(&tab, "card");
    let behind = || screen.pixel(900, 765);
    screen.wait("the dark edge below the card", || (behind()[0] < 90).then_some(()));
    screen.person("tab.open", json!({ "url": "about:blank" }));
    assert_eq!(screen.person("tab.sleep", json!({ "tab": tab }))["state"], json!("asleep"));
    screen.person("tab.show", json!({ "tab": tab }));
    screen.titled(&tab, "card");
    screen.wait("the card", || (screen.pixel(900, 500) == [240, 244, 248]).then_some(()));
    screen.wait("the dark edge after waking", || (behind()[0] < 90).then_some(()));
}

#[test]
fn a_page_that_is_dark_without_a_color_of_its_own_wakes_dark() {
    let Some(screen) = Screen::open() else { return };
    screen.person("settings.set", json!({ "key": "appearance.mode", "value": "dark" }));
    let tab = screen.open_tab("data:text/html,<meta name=color-scheme content=dark><title>dark</title>");
    screen.titled(&tab, "dark");
    screen.person("tab.open", json!({ "url": "about:blank" }));
    assert_eq!(screen.person("tab.sleep", json!({ "tab": tab }))["state"], json!("asleep"));
    let seen = screen.colors_during(PLACE, || {
        screen.person("tab.show", json!({ "tab": tab }));
        screen.titled(&tab, "dark");
        settles(&screen, &tab, dark);
    });
    let first_dark = seen.iter().position(dark).expect("the page came back");
    assert!(seen[first_dark..].iter().all(dark), "the page flashed: {seen:?}");
}

#[test]
fn news_of_the_display_is_not_taken_for_its_answer() {
    const KEYS_CHANGED: u8 = 34;
    let told = [[KEYS_CHANGED; 32], [1; 32], [7; 32]].concat();
    assert_eq!(screen::answer(&mut told.as_slice(), 32, |_| 1), [7; 4]);
}

#[test]
fn nothing_bright_flashes_in_dark_mode() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    screen.turn_dark(PLACE);
    let sleeping = sleeping_beside_the_shown(&screen, &server);
    let steps: [(&str, &dyn Fn()); 3] = [
        ("a tab that wakes", &|| wake_the_next(&screen, &sleeping)),
        ("the settings", &|| opened(&screen, &screen.person("settings.show", json!({})))),
        ("the history", &|| opened(&screen, &screen.person("history.show", json!({})))),
    ];
    for (what, step) in steps {
        let seen = screen.colors_during(PLACE, step);
        assert!(seen.iter().all(dark), "{what} flashed: {seen:?}");
    }
}

#[test]
fn a_page_whose_body_comes_late_stays_dark_until_it_is_drawn() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    screen.turn_dark(PLACE);
    let slow = json!({ "url": format!("http://{}/slow", server.local_addr()), "background": false, "waitUntil": "none" });
    let seen = screen.colors_during(PLACE, || {
        screen.person("tab.open", slow);
        screen.wait("the page on the screen", || (screen.pixel(PLACE.0, PLACE.1) == PAGE).then_some(()));
    });
    assert!(seen.iter().all(dark), "the page flashed: {seen:?}");
}
