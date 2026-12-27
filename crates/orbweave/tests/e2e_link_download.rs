#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{CONTROL, Screen, on_page};
use serde_json::{Value, json};

const ESCAPE: u32 = 9;
const RETURN: u32 = 36;
const NEW_TAB: u32 = 28;
const START: usize = 65_536;

struct Files {
    server: Server,
    released: Arc<AtomicBool>,
}

impl Files {
    fn start() -> Files {
        let released = Arc::new(AtomicBool::new(false));
        let gate = released.clone();
        let router = Router::new()
            .get("/page/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default().to_owned();
                let port = req.header("Host").and_then(|host| host.rsplit(':').next()).unwrap_or_default().to_owned();
                let host = if name == "away" { format!("http://localhost:{port}") } else { String::new() };
                let html = format!(
                    "<!doctype html><title>{name}</title><meta name=\"color-scheme\" content=\"{}\"><a href=\"{host}/slow.bin\" target=\"{}\" style=\"position:fixed;inset:0\">Get the file</a>",
                    if name == "scheme" { "dark" } else { "normal" },
                    if ["opens", "away"].contains(&name.as_str()) { "_blank" } else { "_self" }
                );
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes()))
            })
            .get("/hang", |_req: Request, ex: &mut Exchange<'_>| {
                std::thread::sleep(Duration::from_secs(30));
                ex.respond(Response::new(200).body(Vec::new()))
            })
            .get("/slow.bin", move |_req: Request, ex: &mut Exchange<'_>| {
                let mut body = ex.chunked(200, &[("Content-Type", "application/octet-stream"), ("Content-Disposition", "attachment; filename=\"slow.bin\"")])?;
                body.chunk(&[b'a'; START])?;
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                body.chunk(b"last")?;
                body.finish().map(|_| ())
            });
        let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts");
        Files { server, released }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }

    fn finish(&self, screen: &Screen) {
        assert_eq!(downloads(screen)[0]["state"], "in_progress", "the download did not go on");
        self.released.store(true, Ordering::SeqCst);
        let done = screen.wait("the download to finish", || downloads(screen).into_iter().find(|item| item["state"] != "in_progress"));
        assert_eq!(done["state"], "complete", "{done}");
        assert_eq!(std::fs::read(done["path"].as_str().expect("a path")).expect("the file").len(), START + 4);
    }
}

fn downloads(screen: &Screen) -> Vec<Value> {
    screen.person("downloads.list", json!({}))["downloads"].as_array().cloned().unwrap_or_default()
}

fn started(screen: &Screen) {
    screen.wait("the download to start", || (downloads(screen).len() == 1).then_some(()));
    std::thread::sleep(Duration::from_millis(600));
}

fn open_tabs(screen: &Screen) -> Vec<Value> {
    screen.person("tabs.list", json!({ "scope": "all" }))["tabs"].as_array().cloned().unwrap_or_default()
}

fn shown(screen: &Screen, tab: &str) -> bool {
    screen.evaluate(tab, "document.visibilityState") == "visible"
}

#[test]
fn a_link_that_becomes_a_download_leaves_no_empty_tab() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    let before = open_tabs(&screen).len();
    let from = screen.open_tab(&files.url("/page/opens"));
    screen.open_tab(&files.url("/page/neighbour"));
    screen.person("tab.show", json!({ "tab": from }));
    std::thread::sleep(Duration::from_millis(400));
    screen.click(800, 400);
    started(&screen);
    let tabs = open_tabs(&screen);
    assert_eq!(tabs.len(), before + 2, "an empty tab stayed: {tabs:?}");
    assert!(shown(&screen, &from), "the page with the link is not shown");
    screen.wait("the keyboard on the page", || on_page(&screen.tree()).then_some(()));
    files.finish(&screen);
}

#[test]
fn a_peek_that_becomes_a_download_closes_again() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    let before = open_tabs(&screen).len();
    let pinned = screen.open_tab(&files.url("/page/away"));
    screen.person("tab.pin", json!({ "tab": pinned }));
    std::thread::sleep(Duration::from_millis(400));
    screen.click(800, 400);
    started(&screen);
    assert_eq!(open_tabs(&screen).len(), before + 1);
    assert!(!screen.tree().iter().any(|node| node.name.starts_with("Peek, ")), "an empty peek stayed");
    assert!(shown(&screen, &pinned));
    files.finish(&screen);
}

#[test]
fn a_download_that_is_not_saved_leaves_no_empty_tab() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    screen.person("settings.set", json!({ "key": "general.ask_where_to_save", "value": true }));
    let from = screen.open_tab(&files.url("/page/opens"));
    let before = open_tabs(&screen).len();
    std::thread::sleep(Duration::from_millis(400));
    screen.click(800, 400);
    screen.wait("the new tab", || (open_tabs(&screen).len() == before + 1).then_some(()));
    std::thread::sleep(Duration::from_millis(1500));
    screen.key(&[], ESCAPE);
    screen.wait("the empty tab to go", || (open_tabs(&screen).len() == before).then_some(()));
    screen.wait("the page with the link to show", || shown(&screen, &from).then_some(()));
}

#[test]
fn an_address_that_is_a_download_keeps_the_page_that_was_there() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    let tab = screen.open_tab(&files.url("/page/former"));
    screen.person("navigate", json!({ "tab": tab, "url": files.url("/slow.bin"), "snapshot": false }));
    started(&screen);
    assert_eq!(screen.listed(&tab)["url"], json!(files.url("/page/former")));
    assert_eq!(screen.evaluate(&tab, "document.title"), "former");
    files.finish(&screen);
}

#[test]
fn a_new_tab_with_the_address_of_a_file_shows_the_start_page() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    screen.open_tab(&files.url("/page/former"));
    let before = open_tabs(&screen).len();
    screen.key(&[CONTROL], NEW_TAB);
    screen.wait("the keyboard in a field", || screen.focused().filter(|node| node.role == "combo box" || node.role == "entry"));
    screen.write(files.url("/slow.bin").trim_start_matches("http://"));
    screen.key(&[], RETURN);
    started(&screen);
    let tabs = open_tabs(&screen);
    assert_eq!(tabs.len(), before + 1, "{tabs:?}");
    assert_eq!(tabs.iter().filter(|tab| tab["url"] == "orbweave://chrome/start.html").count(), 2, "{tabs:?}");
    files.finish(&screen);
}

#[test]
fn an_empty_page_is_dark_in_dark_mode_and_a_plain_page_is_white() {
    let files = Files::start();
    let Some(screen) = Screen::open() else { return };
    screen.person("settings.set", json!({ "key": "appearance.mode", "value": "dark" }));
    let brightness = || screen.pixel(800, 500).into_iter().max().expect("three colors");
    screen.person("tab.open", json!({ "url": files.url("/hang"), "background": false, "waitUntil": "none" }));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(brightness() < 60, "an empty page shines: {:?}", screen.pixel(800, 500));
    screen.open_tab(&files.url("/page/plain"));
    screen.wait("a plain page on white", || (screen.pixel(800, 500) == [255, 255, 255]).then_some(()));
    screen.open_tab(&files.url("/page/scheme"));
    screen.wait("a dark page on its own dark", || (brightness() < 60).then_some(()));
}
