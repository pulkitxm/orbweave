mod page;
mod support;

use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use page::{App, default_settings};
use serde_json::{Value, json};

const FIRST: &str = "synthetic-first-pw";
const SECOND: &str = "synthetic-second-pw";
const UNANSWERED: &str = "synthetic-unanswered-pw";
const WAIT: Duration = Duration::from_secs(30);
const QUIET: Duration = Duration::from_secs(3);

const LOGIN: &str = "<form method=\"post\" action=\"/session\"><input name=\"user\" autocomplete=\"username\">\
<input name=\"password\" type=\"password\"><button>Sign in</button></form>";
const FETCH: &str = "<form id=\"f\"><input type=\"email\"><input type=\"password\"><button>Sign in</button></form>\
<script>f.addEventListener('submit', async (event) => { event.preventDefault(); await fetch('/home'); f.remove(); document.title = 'inside'; });</script>";
const NAME_STEP: &str = "<form action=\"/password\"><input name=\"user\" autocomplete=\"username\"><button>Next</button></form>";
const PASSWORD_STEP: &str =
    "<form method=\"post\" action=\"/home\"><input name=\"password\" type=\"password\"><button>Sign in</button></form>";
const CHANGE: &str = "<form method=\"post\" action=\"/home\"><input type=\"password\"><input type=\"password\"><input type=\"password\"><button>Change</button></form>";
const SCRIPTED: &str =
    "<input id=\"u\" type=\"email\"><input id=\"p\" type=\"password\"><button id=\"b\" onclick=\"p.remove()\">Sign in</button>";

struct Site(Server);

impl Site {
    fn start() -> Site {
        fn show(ex: &mut Exchange<'_>, body: &str) -> std::io::Result<()> {
            let page = format!("<!doctype html><meta charset=\"utf-8\"><title>page</title>{body}");
            ex.respond(
                Response::new(200)
                    .header("Content-Type", "text/html; charset=utf-8")
                    .header("Referrer-Policy", "no-referrer")
                    .body(page.into_bytes()),
            )
        }
        let router = Router::new()
            .post("/session", |req: Request, ex: &mut Exchange<'_>| {
                let sent = req.body_text().unwrap_or_default();
                if sent.contains(UNANSWERED) {
                    std::thread::sleep(QUIET);
                }
                if sent.contains(FIRST) {
                    show(ex, "<h1>Welcome</h1>")
                } else {
                    show(ex, &format!("<p role=\"alert\">Wrong password</p>{LOGIN}"))
                }
            })
            .get("/login", |_req: Request, ex: &mut Exchange<'_>| show(ex, LOGIN))
            .get("/fetch", |_req: Request, ex: &mut Exchange<'_>| show(ex, FETCH))
            .get("/name", |_req: Request, ex: &mut Exchange<'_>| show(ex, NAME_STEP))
            .get("/password", |_req: Request, ex: &mut Exchange<'_>| show(ex, PASSWORD_STEP))
            .get("/change", |_req: Request, ex: &mut Exchange<'_>| show(ex, CHANGE))
            .get("/scripted", |_req: Request, ex: &mut Exchange<'_>| show(ex, SCRIPTED))
            .any("/home", |_req: Request, ex: &mut Exchange<'_>| show(ex, "<h1>Welcome</h1>"));
        Site(
            Server::bind("127.0.0.1:0", ServerConfig { allowed_origins: vec!["null".into()], ..ServerConfig::default() }, router)
                .expect("the fixture server"),
        )
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.0.local_addr())
    }
}

struct Person {
    app: App,
}

impl Person {
    fn start() -> Person {
        Person { app: App::launch_with(default_settings(), Some(json!({}))) }
    }

    fn call(&self, id: &str, args: Value) -> Value {
        self.call_as(&json!({ "client": "cli", "human": true }), id, args)
    }

    fn call_as(&self, hello: &Value, id: &str, args: Value) -> Value {
        let endpoint = RunDir::new(self.app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser runs");
        let mut connection = Connection::open(&endpoint, hello).expect("connect to the browser");
        let reply = connection.request(RUN, json!({ "id": id, "args": args })).expect("send the command");
        reply.get("ok").cloned().unwrap_or_else(|| panic!("{id} failed: {reply}"))
    }

    fn open(&self, url: &str) -> String {
        self.call("tab.open", json!({ "url": url, "background": false }))["tab"].as_str().expect("tab id").to_owned()
    }

    fn go(&self, tab: &str, url: &str) {
        self.call("navigate", json!({ "url": url, "tab": tab }));
    }

    fn submit(&self, tab: &str, values: &[&str]) {
        let script = format!(
            "document.querySelectorAll('input').forEach((field, index) => {{ field.value = {}[index]; }}); document.querySelector('button').click(); return true;",
            json!(values)
        );
        self.call("evaluate", json!({ "js": script, "tab": tab }));
    }

    fn arrives(&self, tab: &str, path: &str) {
        let started = Instant::now();
        loop {
            let info = self.call("page.info", json!({ "tab": tab }));
            if info["url"].as_str().is_some_and(|url| url.contains(path)) && info["readyState"] != json!("loading") {
                return;
            }
            assert!(started.elapsed() < WAIT, "{path} did not load: {info}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn offers(&self) -> Vec<Value> {
        let events = self.call("events.read", json!({ "types": ["prompt_opened"], "limit": 100 }));
        events["events"].as_array().cloned().unwrap_or_default()
    }

    fn offer(&self, count: usize, kind: &str) -> String {
        let started = Instant::now();
        loop {
            let offers = self.offers();
            if offers.len() >= count {
                assert_eq!(offers.len(), count, "{offers:?}");
                assert_eq!(offers[count - 1]["data"]["kind"], json!(kind), "{offers:?}");
                return offers[count - 1]["data"]["prompt"].as_str().expect("prompt id").to_owned();
            }
            assert!(started.elapsed() < WAIT, "no {kind} offer arrived: {offers:?}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn stays_quiet(&self, count: usize) {
        std::thread::sleep(QUIET);
        let offers = self.offers();
        assert_eq!(offers.len(), count, "{offers:?}");
    }

    fn respond(&self, prompt: &str, args: Value) {
        let mut all = args;
        all["prompt"] = json!(prompt);
        self.call("permission.respond", all);
    }

    fn logins(&self) -> Vec<(String, String)> {
        let secrets: Value = serde_json::from_slice(&std::fs::read(self.app.file("vault.json")).expect("the vault")).expect("vault JSON");
        let mut logins: Vec<(String, String)> = self.call("settings.get", json!({ "key": "page.vault" }))["value"]
            .as_array()
            .expect("saved logins")
            .iter()
            .map(|entry| {
                let secret = secrets[format!("{}:password", entry["id"].as_str().expect("id"))].as_str().expect("a password");
                (entry["username"].as_str().expect("user name").to_owned(), secret.to_owned())
            })
            .collect();
        logins.sort();
        logins
    }
}

fn pair(username: &str, password: &str) -> (String, String) {
    (username.to_owned(), password.to_owned())
}

fn files_with(dir: &std::path::Path, needle: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "webkit") {
                found.extend(files_with(&path, needle));
            }
        } else if std::fs::read(&path).is_ok_and(|bytes| bytes.windows(needle.len()).any(|part| part == needle.as_bytes())) {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_new_login_is_saved_updated_and_then_left_alone() {
    let site = Site::start();
    let mut person = Person::start();
    let tab = person.open(&site.url("/fetch"));
    person.submit(&tab, &["ada@example.com", FIRST]);
    let prompt = person.offer(1, "save_password");
    let title = person.call("evaluate", json!({ "js": "return document.title;", "tab": tab }));
    assert_eq!(title["value"], json!("inside"), "an open offer does not hold up page tools");
    person.respond(&prompt, json!({ "allow": true }));
    assert_eq!(person.logins(), [pair("ada@example.com", FIRST)]);

    person.go(&tab, &site.url("/fetch"));
    person.submit(&tab, &["ada@example.com", FIRST]);
    person.stays_quiet(1);

    person.go(&tab, &site.url("/change"));
    person.submit(&tab, &[FIRST, SECOND, SECOND]);
    let prompt = person.offer(2, "update_password");
    person.respond(&prompt, json!({ "allow": true }));
    assert_eq!(person.logins(), [pair("ada@example.com", SECOND)]);

    person.go(&tab, &site.url("/name"));
    person.submit(&tab, &["grace"]);
    person.arrives(&tab, "/password");
    person.submit(&tab, &[FIRST]);
    let prompt = person.offer(3, "save_password");
    person.respond(&prompt, json!({ "allow": true }));
    assert_eq!(person.logins(), [pair("ada@example.com", SECOND), pair("grace", FIRST)]);

    person.call("app.quit", json!({}));
    person.app.wait_for_the_end();
    for secret in [FIRST, SECOND] {
        let leaks = files_with(person.app.data_dir(), secret);
        assert!(leaks.is_empty(), "{leaks:?}");
    }
}

#[test]
fn refused_untrusted_declined_and_unwanted_sign_ins_save_nothing() {
    let site = Site::start();
    let person = Person::start();
    let tab = person.open(&site.url("/login"));
    person.submit(&tab, &["ada", "wrong"]);
    person.stays_quiet(0);
    person.go(&tab, &site.url("/login"));
    person.submit(&tab, &["ada", UNANSWERED]);
    person.go(&tab, &site.url("/scripted"));
    person.submit(&tab, &["ada@example.com", FIRST]);
    person.stays_quiet(0);

    let hidden = person.call("tab.open", json!({ "url": site.url("/fetch"), "background": true }))["tab"].as_str().expect("tab").to_owned();
    person.submit(&hidden, &["ada@example.com", FIRST]);
    let agent = json!({ "client": "cli", "human": false, "agent": "helper" });
    let owned = person.call_as(&agent, "tab.open", json!({ "url": site.url("/fetch") }))["tab"].as_str().expect("tab").to_owned();
    person.submit(&owned, &["ada@example.com", FIRST]);
    person.stays_quiet(0);

    person.go(&tab, &site.url("/login"));
    person.submit(&tab, &["ada", FIRST]);
    let prompt = person.offer(1, "save_password");
    person.respond(&prompt, json!({ "allow": false }));

    person.go(&tab, &site.url("/login"));
    person.submit(&tab, &["ada", FIRST]);
    let prompt = person.offer(2, "save_password");
    person.respond(&prompt, json!({ "allow": false, "remember": true }));
    let never = person.call("settings.get", json!({ "key": "page.never_save" }));
    assert_eq!(never["value"], json!([site.url("")]));

    person.go(&tab, &site.url("/login"));
    person.submit(&tab, &["ada", FIRST]);
    person.stays_quiet(2);
    assert!(person.logins().is_empty());
}
