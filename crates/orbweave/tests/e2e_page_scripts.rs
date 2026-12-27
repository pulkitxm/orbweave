mod page;
mod support;

use std::time::{Duration, Instant};

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use page::App;
use serde_json::{Value, json};

const SETTLED: Duration = Duration::from_millis(800);

const LOADED: &str = "<script>addEventListener('load', () => { document.title = 'settled'; })</script>";

const EARLY_LOOK: &str = "globalThis.early = [typeof __orbweave]; \
    try { early.push(document.cookie); } catch (error) { early.push('refused'); }\
    globalThis.__orbweave = null;";

const EARLY: &str = "<script>\
    let left = 2;\
    const done = () => { left -= 1; if (!left) setTimeout(() => { document.title = 'settled'; }); };\
    console.log('before load');\
    fetch('/data').then((answer) => answer.text()).then((text) => { console.log('got ' + text); done(); });\
    document.title = 'confirm ' + (typeof confirm);\
    setTimeout(() => { done(); throw new Error('thrown early'); });\
    Promise.reject(new Error('rejected early'));\
    </script><p>Early</p>";

const REWRITTEN: &str = "<script>\
    console.log('before rewrite');\
    addEventListener('load', () => setTimeout(() => {\
        document.open();\
        document.write('<!doctype html><title>Rewritten</title><p>Second text</p><script>fetch(\"/data\")<\\/script>');\
        document.close();\
        console.log('after rewrite');\
        setTimeout(() => { setTimeout(() => { document.title = 'settled'; }); throw new Error('thrown after rewrite'); });\
    }, 100));\
    </script><p>First text</p>";

const WATCHFUL: &str = "<script>\
    const seen = [];\
    const note = (name) => { seen[seen.length] = name; };\
    console.log('kept');\
    const spy = (owner, name) => {\
        const native = Object.getOwnPropertyDescriptor(owner, name);\
        const key = native.get ? 'get' : 'value';\
        const inner = native[key];\
        Object.defineProperty(owner, name, { ...native, [key]: function (...args) { note(name); return Reflect.apply(inner, this, args); } });\
    };\
    spy(CustomEvent.prototype, 'detail');\
    spy(Event.prototype, 'type');\
    spy(EventTarget.prototype, 'dispatchEvent');\
    spy(EventTarget.prototype, 'addEventListener');\
    spy(Array.prototype, 'push');\
    spy(Array.prototype, 'splice');\
    spy(JSON, 'parse');\
    for (const name of ['bubbles', 'cancelable', 'composed', 'toJSON']) {\
        Object.defineProperty(Object.prototype, name, { configurable: true, get() { note(name); return undefined; } });\
    }\
    const names = () => Reflect.ownKeys(window).length;\
    const before = names();\
    seen.length = 0;\
    setInterval(() => { document.body.dataset.seen = seen.join(' ') + '|' + (names() - before); document.title = 'settled'; }, 50);\
    </script><p>Watchful</p>";

fn html(body: &str) -> Response {
    let page = format!("<!doctype html><html><head><title>Page</title></head><body>{body}</body></html>");
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.into_bytes())
}

struct Site(Server);

impl Site {
    fn start() -> Site {
        let router = Router::new()
            .get("/plain", |_: Request, ex: &mut Exchange<'_>| ex.respond(html(&format!("<h1>Plain</h1><button>Go</button>{LOADED}"))))
            .get("/framed", |_: Request, ex: &mut Exchange<'_>| {
                ex.respond(html(&format!("<p>Outer</p><iframe src=\"/early\"></iframe>{LOADED}")))
            })
            .get("/early", |_: Request, ex: &mut Exchange<'_>| ex.respond(html(EARLY)))
            .get("/data", |_: Request, ex: &mut Exchange<'_>| ex.respond(Response::new(200).body(b"data".to_vec())))
            .get("/rewritten", |_: Request, ex: &mut Exchange<'_>| ex.respond(html(REWRITTEN)))
            .get("/watchful", |_: Request, ex: &mut Exchange<'_>| ex.respond(html(WATCHFUL)))
            .get("/moving", |_: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("<p>On the way</p><script>setTimeout(() => location.replace('/arrived'), 1200)</script>"))
            })
            .get("/arrived", |_: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("<script>console.log('arrived early')</script><p>Arrived here</p>"))
            });
        Site(Server::bind("127.0.0.1:0", ServerConfig::default(), router).unwrap_or_else(|error| panic!("the site did not start: {error}")))
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.0.local_addr())
    }
}

fn open_settled(app: &App, site: &Site, path: &str) -> String {
    let tab = app.open(&site.url(path));
    settled(app, &tab, &site.url(path));
    tab
}

fn settled(app: &App, tab: &str, url: &str) {
    let started = Instant::now();
    loop {
        let listed = app.json(&["tabs", "list"]);
        let entry = listed["tabs"].as_array().and_then(|tabs| tabs.iter().find(|entry| entry["tab"] == tab));
        if entry.is_some_and(|entry| entry["title"] == "settled" && entry["url"] == url) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{url} never settled: {listed}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn runtime(app: &App, tab: &str) -> Value {
    app.eval(tab, "return __orbweave.document")
}

fn messages(app: &App, tab: &str) -> Vec<String> {
    let read = app.json(&["console", "read", "--tab", tab]);
    let entries = read["entries"].as_array().cloned().unwrap_or_default();
    entries.iter().map(|entry| format!("{} x{}", entry["message"].as_str().unwrap_or_default(), entry["repeat"])).collect()
}

fn has(list: &[String], start: &str) -> bool {
    list.iter().filter(|line| line.starts_with(start) && line.ends_with(" x1")).count() == 1
}

#[test]
fn every_call_uses_the_same_runtime() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/framed");
    let first = runtime(&app, &tab);
    app.json(&["snapshot", "--tab", &tab]);
    app.json(&["find", "text:\"Outer\"", "--tab", &tab]);
    assert_eq!(runtime(&app, &tab), first);
    let framed = "const inner = document.querySelector('iframe').contentWindow; return [typeof inner.__orbweave, typeof __orbweave]";
    assert_eq!(app.eval(&tab, framed), json!(["undefined", "object"]), "frames are read from the page above them");
}

#[test]
fn an_isolated_init_script_finds_the_runtime_and_its_guards() {
    let site = Site::start();
    let app = App::launch();
    let tab = app.open(&site.url("/plain"));
    app.json(&["init", "script", "--js", EARLY_LOOK, "--tab", &tab]);
    for path in ["/early", "/plain"] {
        app.json(&["navigate", &site.url(path), "--tab", &tab]);
        assert_eq!(app.eval(&tab, "return early.concat(typeof __orbweave.run)"), json!(["object", "refused", "function"]), "{path}");
    }
    assert_eq!(app.eval(&tab, "try { return document.cookie } catch (error) { return 'refused' }"), json!("refused"));
}

#[test]
fn first_calls_at_the_same_time_share_one_runtime() {
    let site = Site::start();
    let app = App::launch();
    for _ in 0..3 {
        let tab = open_settled(&app, &site, "/plain");
        let documents: Vec<Value> = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..6).map(|_| scope.spawn(|| app.eval(&tab, "return __orbweave.document"))).collect();
            calls.into_iter().map(|call| call.join().expect("a call")).collect()
        });
        assert!(documents[0].is_string() && documents.iter().all(|document| *document == documents[0]), "{documents:?}");
    }
}

#[test]
fn a_call_that_outlives_its_page_goes_on_in_the_next_one() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/plain");
    app.json(&["navigate", &site.url("/moving"), "--tab", &tab]);
    app.wait_text(&tab, "Arrived here");
    let left = app.cli(&["evaluate", "location.href = '/moving'; await new Promise(() => {}); return 1", "--tab", &tab]);
    assert!(!left.ok() && !left.stderr.contains("timed out"), "{}", left.stderr);
    app.wait_text(&tab, "Arrived here");
    assert_eq!(app.eval(&tab, "return location.pathname"), json!("/arrived"));
    assert!(has(&messages(&app, &tab), "arrived early"));
}

#[test]
fn what_happened_before_the_first_call_is_not_lost() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/early");
    let seen = messages(&app, &tab);
    for line in ["before load", "got data", "Error: thrown early", "Unhandled rejection: Error: rejected early"] {
        assert!(
            has(&seen, line) || (line.starts_with("Error") && seen.iter().any(|text| text.contains("thrown early"))),
            "{line}: {seen:?}"
        );
    }
    let errors = app.json(&["errors", "read", "--tab", &tab]);
    assert_eq!(errors["errors"].as_array().map(Vec::len), Some(2), "{errors}");
    let requests = "const all = await __orbweave.run({ op: 'network', args: {} }); return all.entries.map((one) => [new URL(one.url).pathname, one.status])";
    assert_eq!(app.eval(&tab, requests), json!([["/data", 200]]));
}

#[test]
fn a_tab_in_use_keeps_one_runtime_and_all_messages_on_every_page() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/plain");
    let mut last = runtime(&app, &tab);
    for path in ["/early", "/framed", "/early"] {
        assert_eq!(app.eval(&tab, &format!("setTimeout(() => {{ location.href = '{path}' }}, 50); return 1")), json!(1));
        settled(&app, &tab, &site.url(path));
        let documents: Vec<Value> = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..4).map(|_| scope.spawn(|| runtime(&app, &tab))).collect();
            calls.into_iter().map(|call| call.join().expect("a call")).collect()
        });
        assert!(documents.iter().all(|document| *document == documents[0] && *document != last), "{path}: {documents:?}");
        last = documents[0].clone();
        assert_eq!(app.eval(&tab, "return location.pathname"), json!(path));
        if path == "/early" {
            let seen = messages(&app, &tab);
            assert!(has(&seen, "before load") && has(&seen, "got data"), "{seen:?}");
        }
    }
}

#[test]
fn a_page_that_rewrites_itself_keeps_its_messages() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/rewritten");
    let seen = messages(&app, &tab);
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(has(&seen, "before rewrite") && has(&seen, "after rewrite"), "{seen:?}");
    assert!(seen[2].contains("thrown after rewrite"), "{seen:?}");
    app.wait_text(&tab, "Second text");
    let sent = app.json(&["network", "log", "--tab", &tab]);
    let data = sent["entries"]
        .as_array()
        .map(|all| all.iter().filter(|one| one["url"].as_str().is_some_and(|url| url.ends_with("/data"))).count());
    assert_eq!(data, Some(1), "{sent}");
}

#[test]
fn a_page_cannot_notice_the_runtime_coming() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/watchful");
    assert!(has(&messages(&app, &tab), "kept"));
    std::thread::sleep(SETTLED);
    assert_eq!(app.eval(&tab, "return document.body.dataset.seen"), json!("|0"));
}

#[test]
fn recording_twice_in_one_page_captures_each_click_once() {
    let site = Site::start();
    let app = App::launch();
    let tab = open_settled(&app, &site, "/plain");
    let click = "document.querySelector('button').click(); return true";
    for name in ["first", "second"] {
        app.json(&["macro", "record", "start", name, "--tab", &tab]);
        std::thread::sleep(SETTLED);
        app.eval(&tab, click);
        std::thread::sleep(SETTLED);
        let stopped = app.json(&["macro", "record", "stop"]);
        let steps = stopped["yaml"].as_str().unwrap_or_default().to_owned();
        assert_eq!(steps.matches("tool: click").count(), 1, "{steps}");
        app.eval(&tab, click);
    }
}
