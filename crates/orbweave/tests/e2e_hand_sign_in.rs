#![cfg(target_os = "linux")]

mod screen;
mod support;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::Screen;
use serde_json::{Value, json};

const LOGIN: &str = "<!doctype html><title>login</title><form action=/home><input name=user aria-label=User>\
<input type=password aria-label=Secret><button>Sign in</button></form>";
const SEARCH: &str = "<!doctype html><title>search</title><input name=q aria-label=Words>";

fn site() -> Server {
    let page = |body: &'static str| {
        move |_req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(body.as_bytes().to_vec()))
        }
    };
    let router = Router::new().get("/login", page(LOGIN)).get("/search", page(SEARCH)).get("/home", page("<title>home</title>"));
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts")
}

fn reads(screen: &Screen, tab: &str) -> Result<Value, Value> {
    screen.agent("evaluate", json!({ "tab": tab, "js": "return document.title" }))
}

#[test]
fn a_temporary_space_belongs_to_the_person_once_they_type_a_password_there() {
    let server = site();
    let at = |path: &str| format!("http://{}{path}", server.local_addr());
    let Some(screen) = Screen::open() else { return };
    let made = screen.agent("space.create", json!({ "name": "scratch", "ephemeral": true })).expect("a temporary Space");
    let opened = screen.agent("tab.open", json!({ "url": at("/login"), "space": made["space"] })).expect("a tab");
    let tab = opened["tab"].as_str().expect("a tab id").to_owned();
    screen.titled(&tab, "login");
    let fill = json!({ "tab": tab, "target": "css:[type=password]", "value": "synthetic-pw", "submit": true });
    screen.agent("fill", fill).expect("an agent fills its own login");
    screen.titled(&tab, "home");
    screen.agent("navigate", json!({ "tab": tab, "url": at("/search") })).expect("the search page");
    screen.titled(&tab, "search");

    screen.person("tab.show", json!({ "tab": tab }));
    let type_into = |role: &str, name: &str| {
        let (x, y) = screen.middle(&screen.see(role, name));
        screen.click(x, y);
        screen.lands(&[], 38, role, name);
        screen.write("ab");
    };
    type_into("entry", "Words");
    assert_eq!(reads(&screen, &tab).expect("a script while nobody signed in")["value"], "search");

    screen.agent("navigate", json!({ "tab": tab, "url": at("/login") })).expect("the login page");
    screen.titled(&tab, "login");
    type_into("password text", "Secret");
    screen.wait("scripts to be asked for", || {
        let refused = reads(&screen, &tab).err()?;
        refused.to_string().contains("approval_required").then_some(())
    });
}
