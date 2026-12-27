#![cfg(target_os = "linux")]

mod screen;
mod support;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Screen};

const MIDDLE: u32 = 2;
const PAD_MINUS: u32 = 82;
const PAD_PLUS: u32 = 86;
const LINKS: &str = "<p><a href=/one>one</a><p><a href=/two>two</a><p><a href=/three target=_blank>three</a>";

fn site() -> Server {
    let router = Router::new().get("/{name}", |req: Request, ex: &mut Exchange<'_>| {
        let name = req.param("name").unwrap_or_default();
        let links = if name == "list" { LINKS } else { "" };
        let html = format!("<!doctype html><meta charset=utf-8><title>{name}</title><h1>{name}</h1>{links}");
        ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
    });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the site")
}

fn rows(screen: &Screen) -> Vec<String> {
    screen.tree().iter().filter(|node| node.role == "tree item").map(|node| node.name.clone()).collect()
}

fn shows(screen: &Screen, name: &str) -> bool {
    screen.tree().iter().any(|node| node.at("heading", name))
}

#[test]
fn the_number_pad_changes_the_zoom() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    let page = screen.open_tab(&format!("http://{}/page", server.local_addr()));
    screen.titled(&page, "page");
    let width = || screen.evaluate(&page, "return innerWidth").as_f64().expect("a width");
    let normal = width();
    let mut before = normal;
    for wider in [false, false, true, true, true] {
        screen.key(&[CONTROL], if wider { PAD_MINUS } else { PAD_PLUS });
        before = screen.wait("another size", || Some(width()).filter(|now| if wider { *now > before } else { *now < before }));
    }
    assert!(before > normal, "{before} is the width at a smaller size than {normal}");
}

#[test]
fn a_link_opened_with_the_middle_button_waits_behind_the_page() {
    let server = site();
    let Some(screen) = Screen::open() else { return };
    let list = screen.open_tab(&format!("http://{}/list", server.local_addr()));
    screen.titled(&list, "list");
    for name in ["one", "two"] {
        screen.click_with(MIDDLE, screen.middle(&screen.see("link", name)));
        screen.wait(&format!("{name} to load"), || rows(&screen).iter().any(|row| row.starts_with(name)).then_some(()));
        assert!(shows(&screen, "list"), "the page stays in front of {name}");
    }
    let places: Vec<_> = ["list", "one", "two"].map(|name| rows(&screen).iter().position(|row| row.starts_with(name))).into();
    assert!(places.is_sorted() && places[0].is_some(), "{places:?} in {:?}", rows(&screen));
    let (x, y) = screen.middle(&screen.see("tree item", "one"));
    screen.click(x, y);
    screen.see("heading", "one");
    screen.person("tab.show", serde_json::json!({ "tab": list }));
    let (x, y) = screen.middle(&screen.see("link", "three"));
    screen.click(x, y);
    screen.see("heading", "three");
}
