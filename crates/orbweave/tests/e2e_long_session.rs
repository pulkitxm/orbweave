#![cfg(target_os = "linux")]

mod screen;
mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use screen::{ALT, CONTROL, Screen, on_page};
use serde_json::{Value, json};
use support::OwnTime;

const PAGE: [u8; 3] = [32, 48, 64];
const ONE: u32 = 10;
const TAB: u32 = 23;
const RELOAD: u32 = 27;
const RETURN: u32 = 36;
const SILENCE: Duration = Duration::from_millis(400);

fn site() -> Server {
    let page = |html: String| Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(html.into_bytes());
    let router = Router::new()
        .get("/page/{name}", move |req: Request, ex: &mut Exchange<'_>| {
            let name = req.param("name").unwrap_or_default();
            ex.respond(page(format!("<!doctype html><title>{name}</title><body style=\"margin:0;background:rgb(32,48,64)\">")))
        })
        .get("/sign-in", move |_req: Request, ex: &mut Exchange<'_>| {
            let fields = "<input autocomplete=\"username\" autofocus><input type=\"password\" autocomplete=\"current-password\"><button>Sign in</button>";
            ex.respond(page(format!("<!doctype html><title>sign-in</title><form action=\"/page/welcome\">{fields}</form>")))
        })
        .get("/file/{name}", |req: Request, ex: &mut Exchange<'_>| {
            let disposition = format!("attachment; filename=\"{}\"", req.param("name").unwrap_or_default());
            let answer = Response::new(200).header("Content-Type", "application/octet-stream").header("Content-Disposition", &disposition);
            ex.respond(answer.body(vec![b'a'; 400_000]))
        });
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the fixture server starts")
}

struct Pulse {
    longest: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    beat: Option<JoinHandle<()>>,
}

impl Pulse {
    fn of(screen: &Screen) -> Pulse {
        let (longest, done) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let browser = screen.process();
        let folder: PathBuf = screen.data_dir().join("run");
        let (most, stop) = (longest.clone(), done.clone());
        let beat = std::thread::spawn(move || {
            let endpoint = RunDir::new(folder).live_endpoint().ok().flatten().expect("the browser is running");
            let mut connection = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("connect to the browser");
            while !stop.load(Ordering::SeqCst) {
                let asked = OwnTime::of(browser);
                connection.request(RUN, json!({ "id": "spaces.list", "args": {} })).expect("an answer");
                most.fetch_max(asked.elapsed().as_millis() as u64, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Pulse { longest, done, beat: Some(beat) }
    }

    fn during<T>(&self, what: &str, step: impl FnOnce() -> T) -> T {
        self.longest.store(0, Ordering::SeqCst);
        let result = step();
        std::thread::sleep(Duration::from_millis(150));
        let longest = Duration::from_millis(self.longest.load(Ordering::SeqCst));
        eprintln!("{what}: the longest silence was {longest:?}");
        assert!(longest < SILENCE, "the browser did not answer for {longest:?} during {what}");
        result
    }

    fn stop(mut self) {
        self.done.store(true, Ordering::SeqCst);
        self.beat.take().expect("the thread").join().expect("an answer to every question");
    }
}

fn open_tabs(screen: &Screen) -> Vec<Value> {
    screen.person("tabs.list", json!({ "scope": "all" }))["tabs"].as_array().cloned().unwrap_or_default()
}

fn kept(screen: &Screen) -> Vec<Value> {
    open_tabs(screen).iter().map(|tab| json!([tab["tab"], tab["url"], tab["title"], tab["space"]])).collect()
}

fn stays(screen: &Screen, what: &str) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(500) {
        assert_eq!(screen.pixel(900, 500), PAGE, "{what} flickered");
    }
}

fn keyboard_on_page(screen: &Screen, what: &str) {
    screen.wait(&format!("the keyboard on the page after {what}"), || on_page(&screen.tree()).then_some(()));
}

#[test]
fn a_long_session_stays_quick_and_comes_back() {
    let server = site();
    let url = |path: &str| format!("http://{}{path}", server.local_addr());
    let Some(mut screen) = Screen::open() else { return };
    let pulse = Pulse::of(&screen);
    let mut tabs: Vec<Vec<String>> = Vec::new();
    for space in ["Personal", "Work", "Trip"] {
        match space {
            "Personal" => {}
            "Work" => _ = screen.person("space.switch", json!({ "space": space })),
            _ => _ = pulse.during("a new Space", || screen.person("space.create", json!({ "name": space, "switch": true }))),
        }
        let open = |number: usize| {
            let name = format!("{}{number}", space.to_lowercase());
            let tab = pulse.during("a new tab", || screen.open_tab(&url(&format!("/page/{name}"))));
            screen.titled(&tab, &name);
            tab
        };
        tabs.push((0..7).map(open).collect());
    }
    let last = &tabs[2];
    for tab in [&last[5], &last[0], &last[6]] {
        pulse.during("another tab", || screen.person("tab.show", json!({ "tab": tab })));
        stays(&screen, "another tab");
        keyboard_on_page(&screen, "another tab");
    }
    for space in 0..3 {
        pulse.during("another Space", || screen.key(&[ALT], ONE + space));
        stays(&screen, "another Space");
        keyboard_on_page(&screen, "another Space");
    }

    pulse.during("a split", || screen.person("split.create", json!({ "tabs": [last[0], last[1]] })));
    for name in ["one.bin", "two.bin"] {
        pulse.during("a download", || screen.person("tab.open", json!({ "url": url(&format!("/file/{name}")), "background": false })));
        screen.wait("the download", || {
            let list = screen.person("downloads.list", json!({}));
            list["downloads"].as_array()?.iter().any(|item| item["name"] == name && item["state"] == "complete").then_some(())
        });
    }

    let sign_in = screen.open_tab(&url("/sign-in"));
    screen.titled(&sign_in, "sign-in");
    keyboard_on_page(&screen, "the sign-in page");
    screen.evaluate(&sign_in, "document.querySelector('input').focus()");
    screen.write("ada");
    screen.key(&[], TAB);
    screen.write("pass");
    pulse.during("signing in", || screen.key(&[], RETURN));
    screen.titled(&sign_in, "welcome");
    keyboard_on_page(&screen, "signing in");

    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address");
    let address = format!("http://{closed}/");
    pulse.during("a page that fails", || screen.refused("tab.open", json!({ "url": address, "background": false })));
    pulse.during("another try", || screen.key(&[CONTROL], RELOAD));
    keyboard_on_page(&screen, "a page that fails");
    assert!(open_tabs(&screen).iter().any(|tab| tab["url"] == address), "the address that failed is gone");

    pulse.during("sleep", || screen.person("tabs.sleep.others", json!({})));
    for tab in &last[3..5] {
        assert_eq!(screen.listed(tab)["sleeping"], true);
        pulse.during("a tab that wakes", || screen.person("tab.show", json!({ "tab": tab })));
        screen.wait("the page of the tab", || (screen.pixel(900, 500) == PAGE).then_some(()));
        keyboard_on_page(&screen, "a tab that wakes");
    }

    pulse.stop();
    let before = kept(&screen);
    assert!(before.len() > 20, "{before:?}");
    screen.quit_and_start_again();
    assert_eq!(kept(&screen), before);
    screen.wait("the page that was shown", || (screen.pixel(900, 500) == PAGE).then_some(()));
    keyboard_on_page(&screen, "the start");
}
