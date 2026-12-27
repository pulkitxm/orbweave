#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::time::{Duration, Instant};

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Screen};
use serde_json::{Value, json};

const PAGE: [u8; 3] = [32, 48, 64];
const NEXT: u32 = 23;
const WHITE: [u8; 3] = [255; 3];
const WATCHED: Duration = Duration::from_millis(900);
const LIMIT: Duration = Duration::from_secs(20);

fn site() -> Server {
    let router = Router::new().get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
        let name = req.param("name").unwrap_or_default().to_owned();
        let html = format!("<!doctype html><title>{name}</title><body style=\"margin:0;background:rgb(32,48,64)\">");
        ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
    });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts")
}

fn colors_after(screen: &Screen, step: impl FnOnce(), settled: impl Fn(&[u8; 3]) -> bool) -> Vec<[u8; 3]> {
    step();
    let started = Instant::now();
    let mut seen: Vec<[u8; 3]> = Vec::new();
    while started.elapsed() < WATCHED || (started.elapsed() < LIMIT && !seen.last().is_some_and(&settled)) {
        let color = screen.pixel(900, 500);
        if seen.last() != Some(&color) {
            seen.push(color);
        }
    }
    seen
}

fn sleeping_beside_the_shown(screen: &Screen, server: &Server) {
    for name in ["one", "two", "three"] {
        let tab = screen.open_tab(&format!("http://{}/page/{name}", server.local_addr()));
        screen.titled(&tab, name);
    }
    screen.person("tabs.sleep.others", json!({}));
    std::thread::sleep(Duration::from_millis(400));
}

#[test]
fn a_tab_that_wakes_shows_an_empty_page_and_then_its_own() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    sleeping_beside_the_shown(&screen, &server);
    let seen = colors_after(&screen, || screen.key(&[CONTROL], NEXT), |color| *color == PAGE);
    assert_eq!(seen.last(), Some(&PAGE), "the page did not come back: {seen:?}");
    assert!(seen.iter().all(|color| [PAGE, WHITE].contains(color)), "another color showed through: {seen:?}");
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
    for (mode, page, dark) in
        [("light", DARK, true), ("light", BOTH, false), ("light", PLAIN, false), ("dark", DARK, true), ("dark", BOTH, true)]
    {
        screen.person("settings.set", json!({ "key": "appearance.mode", "value": mode }));
        let fits = |color: &[u8; 3]| if dark { color.iter().all(|part| *part < 90) } else { *color == WHITE };
        let seen = colors_after(&screen, || _ = screen.open_tab(page), fits);
        assert!(seen.last().is_some_and(fits), "{page} in {mode} mode is {seen:?}");
    }
    let tab = screen.open_tab(DARK);
    screen.titled(&tab, "dark");
    screen.person("navigate", json!({ "tab": tab, "url": PLAIN }));
    screen.titled(&tab, "plain");
    screen.wait("the white of a plain page", || (screen.pixel(900, 500) == WHITE).then_some(()));
}

#[test]
fn nothing_bright_flashes_in_dark_mode() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    screen.person("settings.set", json!({ "key": "appearance.mode", "value": "dark" }));
    sleeping_beside_the_shown(&screen, &server);
    let steps: [(&str, &dyn Fn()); 3] = [
        ("a tab that wakes", &|| screen.key(&[CONTROL], NEXT)),
        ("the settings", &|| _ = screen.person("settings.show", json!({}))),
        ("the history", &|| _ = screen.person("history.show", json!({}))),
    ];
    for (what, step) in steps {
        let seen = colors_after(&screen, step, |_| true);
        assert!(seen.iter().flatten().all(|part| *part < 90), "{what} flashed: {seen:?}");
    }
}
