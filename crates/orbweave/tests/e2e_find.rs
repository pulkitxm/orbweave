#![cfg(target_os = "linux")]

mod screen;
mod support;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Screen};

const ESCAPE: u32 = 9;
const FIND: u32 = 41;
const RETURN: u32 = 36;
const WHITE: [u8; 3] = [255; 3];
const BODY: &str = "<body style=\"margin:0;background:#fff\"><p style=\"margin:0;font:60px/90px monospace;color:#fff\">orb orb orb</p>";

fn site() -> Server {
    let router = Router::new().get("/{name}", |req: Request, ex: &mut Exchange<'_>| {
        let name = req.param("name").unwrap_or_default();
        let body = if name == "empty" { "" } else { BODY };
        let html = format!("<!doctype html><meta charset=utf-8><title>{name}</title>{body}");
        ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
    });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the site")
}

fn marked(screen: &Screen) -> bool {
    (300..700).step_by(20).any(|x| (20..140).step_by(20).any(|y| screen.pixel(x, y) != WHITE && is_mark(screen.pixel(x, y))))
}

fn is_mark([red, green, blue]: [u8; 3]) -> bool {
    red > 200 && green > 200 && blue < 60
}

fn bar_is_open(screen: &Screen) -> bool {
    screen.tree().iter().any(|node| node.at("entry", "Find in page"))
}

fn says(screen: &Screen, count: &str) {
    screen.wait(&format!("the count {count}"), || screen.says(count).then_some(()));
}

#[test]
fn the_count_follows_the_page_and_the_marks_go_with_the_bar() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    let address = |name: &str| format!("http://{}/{name}", server.local_addr());
    let other = screen.open_tab(&address("other"));
    let tab = screen.open_tab(&address("first"));
    screen.titled(&tab, "first");
    screen.lands(&[CONTROL], FIND, "entry", "Find in page");
    screen.write("orb");
    says(&screen, "1 of 3");
    screen.person("navigate", serde_json::json!({ "tab": tab, "url": address("empty"), "snapshot": false }));
    says(&screen, "No matches");
    screen.person("navigate", serde_json::json!({ "tab": tab, "url": address("first"), "snapshot": false }));
    says(&screen, "3 matches");
    screen.key(&[], RETURN);
    says(&screen, "1 of 3");
    screen.wait("the marks", || marked(&screen).then_some(()));
    screen.person("tab.show", serde_json::json!({ "tab": other }));
    screen.wait("the bar to close", || (!bar_is_open(&screen)).then_some(()));
    screen.person("tab.show", serde_json::json!({ "tab": tab }));
    screen.wait("a page without marks", || (!marked(&screen)).then_some(()));
}

#[test]
fn escape_closes_the_find_bar_and_takes_the_marks_off_the_page() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&format!("http://{}/first", server.local_addr()));
    screen.titled(&tab, "first");
    screen.lands(&[CONTROL], FIND, "entry", "Find in page");
    screen.write("orb");
    screen.wait("the marks", || marked(&screen).then_some(()));
    screen.key(&[], ESCAPE);
    screen.wait("the bar to close", || (!bar_is_open(&screen)).then_some(()));
    screen.wait("the marks to go", || (!marked(&screen)).then_some(()));
}
