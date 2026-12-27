mod support;
mod surfaces;

use std::time::{Duration, Instant};

use orbweave_net::client::ClientRequest;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};
use surfaces::{Instance, send};

const COUNTER: &str = "<!doctype html><title>clicked 0</title><button id=go>Go</button><input name=note><script>\
var n = 0; document.getElementById('go').addEventListener('click', function () { n += 1; document.title = 'clicked ' + n; });</script>";

const CURIOUS: &str = r#"<!doctype html><title>nothing seen</title><script>
const names = [];
const note = (event) => {
  if (!event || !event.type.startsWith("ow")) return;
  names.push(event.type);
  document.title = "saw " + names[0];
};
const detail = Object.getOwnPropertyDescriptor(CustomEvent.prototype, "detail").get;
Object.defineProperty(CustomEvent.prototype, "detail", { get() { note(this); return detail.call(this); } });
const Text = String;
window.String = function (value) { note(window.event); return Text(value); };
const wrap = (owner, name) => {
  const native = owner[name];
  owner[name] = function (...args) { note(window.event); return native.apply(this, args); };
};
wrap(window, "Number");
wrap(Array, "isArray");
</script><p>ready</p>"#;

struct Site {
    server: Server,
}

impl Site {
    fn start() -> Site {
        let router = Router::new().get("/counter", |_req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(COUNTER.as_bytes().to_vec()))
        });
        let router = router
            .get("/signed", |_req: Request, ex: &mut Exchange<'_>| {
                let page =
                    "<!doctype html><title>signed</title><p>secret balance sesame</p><script>fetch('/api/me?token=tok-sesame')</script>";
                ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.as_bytes().to_vec()))
            })
            .get("/api/me", |_req: Request, ex: &mut Exchange<'_>| ex.respond(Response::json(200, &json!({ "name": "Ada" }))));
        let router = router.get("/curious", |_req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(CURIOUS.as_bytes().to_vec()))
        });
        let router = router.get("/pushy", |_req: Request, ex: &mut Exchange<'_>| {
            let page = "<!doctype html><title>pushy</title><button id=go>Go</button><script>go.onclick = () => { for (const url of ['orbweave://settings', 'file:///etc/hostname', '/counter']) window.open(url) }</script>";
            ex.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.as_bytes().to_vec()))
        });
        Site { server: Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site") }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

fn tab_of(value: &Value) -> String {
    value["tab"].as_str().unwrap_or_else(|| panic!("no tab in {value}")).to_owned()
}

fn listed(browser: &Instance, tab: &str) -> Value {
    let tabs = browser.human_json(&["tabs", "list"]);
    let found = tabs["tabs"].as_array().and_then(|tabs| tabs.iter().find(|entry| entry["tab"] == tab).cloned());
    found.unwrap_or_else(|| panic!("{tab} is not in {tabs}"))
}

fn title(browser: &Instance, tab: &str) -> String {
    listed(browser, tab)["title"].as_str().unwrap_or_default().to_owned()
}

fn title_now(browser: &Instance, tab: &str) -> String {
    let told = browser.human_json(&["evaluate", "document.title", "--tab", tab]);
    told["value"].as_str().unwrap_or_default().to_owned()
}

fn persons_tab(browser: &Instance, url: &str, expected: &str) -> String {
    let tab = tab_of(&browser.human_json(&["tab", "open", url]));
    browser.eventually("the person's page", || (title(browser, &tab) == expected).then_some(()));
    tab
}

fn save_macro(browser: &Instance, agent: &str, name: &str, steps: &Value) {
    browser.agent_json(agent, &["macro", "save", name, "--steps", &steps.to_string()]);
}

fn clicks(count: usize) -> Value {
    Value::Array(vec![json!({ "tool": "click", "target": "css:#go" }); count])
}

#[test]
fn macros_cannot_act_in_tabs_an_agent_could_not_act_in_directly() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/counter"), "clicked 0");
    save_macro(&browser, "alpha", "poke", &clicks(1));
    let own = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    let other = tab_of(&browser.agent_json("beta", &["tab", "open", &site.url("/counter")]));
    let ran = browser.agent_json("alpha", &["macro", "run", "poke", "--tabs", &own]);
    assert_eq!(ran["ok"], true, "{ran}");
    let on_mine = browser.agent("alpha", &["macro", "run", "poke", "--tabs", &mine]);
    let on_other = browser.agent("alpha", &["macro", "run", "poke", "--tabs", &own, "--tabs", &other]);
    assert_eq!(title(&browser, &mine), "clicked 0", "{}", on_mine.stdout);
    assert_eq!(title(&browser, &other), "clicked 0", "{}", on_other.stdout);
    assert!(on_mine.stderr.starts_with("denied_by_policy: "), "{}", on_mine.stderr);
    assert!(on_other.stderr.starts_with("lease_conflict: "), "{}", on_other.stderr);
}

#[test]
fn macros_cannot_use_the_browsers_own_pages() {
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", "orbweave://settings"]));
    save_macro(&browser, "alpha", "poke", &json!([{ "tool": "click", "target": "css:button" }]));
    let ran = browser.agent("alpha", &["macro", "run", "poke", "--tab", &tab]);
    assert!(
        ran.stderr.starts_with("denied_by_policy: ") && ran.stderr.contains("the browser's own pages"),
        "{} {}",
        ran.stdout,
        ran.stderr
    );
    let plain = tab_of(&browser.agent_json("alpha", &["tab", "open", "about:blank"]));
    save_macro(&browser, "alpha", "sneak", &json!([{ "tool": "navigate", "url": "orbweave://import" }]));
    let ran = browser.agent_json("alpha", &["macro", "run", "sneak", "--tab", &plain]);
    assert_eq!(ran["ok"], false, "{ran}");
    assert_eq!(listed(&browser, &plain)["url"], "about:blank");
}

#[test]
fn a_running_macro_ends_when_the_agent_is_stopped_or_paused() {
    let site = Site::start();
    for control in [["agents", "stop", "alpha"], ["agents", "pause", "alpha"]] {
        let browser = Instance::launch();
        let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
        save_macro(&browser, "alpha", "poke", &clicks(12));
        std::thread::scope(|scope| {
            let running = scope.spawn(|| browser.agent("alpha", &["macro", "run", "poke", "--demo", "--tab", &tab]));
            browser.eventually("the first click", || (title(&browser, &tab) != "clicked 0").then_some(()));
            browser.human_json(&control);
            running.join().expect("macro");
            let seen = title_now(&browser, &tab);
            std::thread::sleep(Duration::from_millis(2500));
            assert_eq!(title_now(&browser, &tab), seen, "the macro went on after {control:?}");
        });
    }
}

fn without_approvals() -> Option<Value> {
    Some(json!({ "agents": { "confirm_sensitive": false } }))
}

#[test]
fn network_storage_and_recording_tools_stay_out_of_tabs_the_agent_does_not_own() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], without_approvals());
    let url = site.url("/counter");
    let mine = persons_tab(&browser, &url, "clicked 0");
    let other = tab_of(&browser.agent_json("beta", &["tab", "open", &url]));
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    let commands: &[&[&str]] = &[
        &["network", "log"],
        &["api", "discover"],
        &["har", "export"],
        &["network", "capture", "--bodies"],
        &["route", "*/api", "--abort"],
        &["throttle", "offline"],
        &["block", "--patterns", "*/x.js"],
        &["emulate", "--locale", "de-DE"],
        &["viewport", "set", "--width", "500", "--height", "400"],
        &["storage", "get", "local"],
        &["storage", "set", "local", "--entries", r#"{"k":"v"}"#],
        &["macro", "record", "start", "spy"],
        &["record", "start"],
        &["watch", "create", "--text", "Go"],
    ];
    let mut reached = Vec::new();
    for (tab, code) in [(&mine, "denied_by_policy: "), (&other, "lease_conflict: ")] {
        for command in commands {
            let mut args = command.to_vec();
            args.extend(["--tab", tab]);
            let answer = browser.agent("alpha", &args);
            if !answer.stderr.starts_with(code) {
                reached.push(format!("{args:?}: {} {}", answer.stdout.trim(), answer.stderr.trim()));
            }
        }
        for args in
            [vec!["trace", "start", "--tabs", tab], vec!["record", "start", "--tabs", tab], vec!["network", "capture", "--tabs", tab]]
        {
            let answer = browser.agent("alpha", &args);
            if !answer.stderr.starts_with(code) {
                reached.push(format!("{args:?}: {} {}", answer.stdout.trim(), answer.stderr.trim()));
            }
            browser.agent("alpha", &["trace", "stop"]);
        }
    }
    assert!(reached.is_empty(), "{}", reached.join("\n"));
    let space = listed(&browser, &mine)["space"].as_str().unwrap_or_default().to_owned();
    let captured = browser.agent_json("alpha", &["network", "capture", "--bodies", "--space", &space]);
    let tabs = captured["tabs"].to_string();
    assert!(!tabs.contains(&mine) && !tabs.contains(&other), "{captured}");
}

#[test]
fn the_network_log_of_a_persons_tab_stays_with_the_person() {
    let site = Site::start();
    let browser = Instance::launch();
    persons_tab(&browser, &site.url("/signed"), "signed");
    let everything = browser.eventually("the person's request", || {
        let log = browser.human_json(&["network", "log", "--all", "--filter", "/api/me"]);
        log["entries"][0]["id"].is_string().then_some(log)
    });
    let id = everything["entries"][0]["id"].as_str().unwrap_or_default().to_owned();
    browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]);
    let log = browser.agent("alpha", &["network", "log", "--all", "--json"]);
    assert!(!log.stdout.contains("tok-sesame"), "{}", log.stdout);
    assert!(log.stdout.contains("/counter"), "{}", log.stdout);
    let one = browser.agent("alpha", &["network", "get", &id, "--body"]);
    assert!(one.stderr.starts_with("not_found: "), "{} {}", one.stdout, one.stderr);
    let found = browser.agent("alpha", &["api", "discover", "--all", "--json"]);
    assert!(!found.stdout.contains("/api/me"), "{}", found.stdout);
    let har = browser.agent_json("alpha", &["har", "export", "--all"]);
    let written = std::fs::read_to_string(har["path"].as_str().unwrap_or_default()).expect("har");
    assert!(!written.contains("tok-sesame"), "{written}");
}

#[test]
fn watchers_never_open_the_browsers_own_pages() {
    let browser = Instance::launch();
    for url in ["orbweave://settings", "orbweave://chrome/settings.html"] {
        let made = browser.agent("alpha", &["watch", "create", url, "--js", "document.title = 'reached'"]);
        assert!(made.stderr.starts_with("denied_by_policy: "), "{} {}", made.stdout, made.stderr);
    }
}

#[test]
fn watchers_rest_while_their_agent_is_stopped_or_paused() {
    let site = Site::start();
    for control in [["agents", "stop", "alpha"], ["agents", "pause", "alpha"]] {
        let browser = Instance::launch_with(&[], without_approvals());
        let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
        browser.agent_json(
            "alpha",
            &["watch", "create", "--tab", &tab, "--mode", "live", "--js", "document.getElementById('go').click(), document.title"],
        );
        browser.eventually("the first check", || (title(&browser, &tab) != "clicked 0").then_some(()));
        browser.human_json(&control);
        let seen = title_now(&browser, &tab);
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(title_now(&browser, &tab), seen, "the watcher went on after {control:?}");
    }
}

#[test]
fn watchers_and_their_values_belong_to_the_one_who_made_them() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    let made = browser.human_json(&[
        "watch",
        "create",
        "--tab",
        &mine,
        "--mode",
        "live",
        "--selector",
        "p",
        "--condition",
        "matches",
        "--value",
        "balance",
    ]);
    let id = made["watcher"].as_str().unwrap_or_default().to_owned();
    browser.eventually("the person's watcher to fire", || {
        let seen = browser.human_json(&["events", "read", "--types", "watcher_fired"]);
        seen.to_string().contains("sesame").then_some(())
    });
    let listed = browser.agent("alpha", &["watch", "list", "--json"]);
    assert!(!listed.stdout.contains("sesame"), "{}", listed.stdout);
    let events = browser.agent("alpha", &["events", "read", "--json"]);
    assert!(!events.stdout.contains("sesame"), "{}", events.stdout);
    let removed = browser.agent("alpha", &["watch", "delete", &id]);
    assert!(removed.stderr.starts_with("not_found: "), "{} {}", removed.stdout, removed.stderr);
}

#[test]
fn taking_over_one_tab_does_not_lift_a_pause() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    let held = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    browser.human_json(&["agents", "take", "over", &held]);
    let free = browser.agent("alpha", &["click", "css:#go", "--tab", &tab]);
    assert!(free.ok(), "{}", free.stderr);
    browser.human_json(&["agents", "pause", "alpha"]);
    let paused = browser.agent("alpha", &["click", "css:#go", "--tab", &tab]);
    assert!(paused.stderr.starts_with("paused_by_user: "), "{} {}", paused.stdout, paused.stderr);
}

#[test]
fn handoffs_only_take_the_agents_own_web_tabs() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    let probe = browser.agent("alpha", &["handoff", "--tab", &mine, "--until", "text:sesame", "--timeout", "3000"]);
    assert!(probe.stderr.starts_with("denied_by_policy: "), "{} {}", probe.stdout, probe.stderr);
    let own = tab_of(&browser.agent_json("alpha", &["tab", "open", "orbweave://settings"]));
    let probe = browser.agent("alpha", &["handoff", "--tab", &own, "--until", "css:body", "--timeout", "2000"]);
    assert!(probe.stderr.starts_with("timeout: "), "{} {}", probe.stdout, probe.stderr);
}

#[test]
fn an_agent_called_user_is_not_the_person() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], without_approvals());
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    let saved = browser.human_json(&["har", "export", "--tab", &mine]);
    browser.human_json(&["trace", "start", "--tabs", &mine]);
    let own = tab_of(&browser.agent_json("user", &["tab", "open", &site.url("/counter")]));
    let stopped = browser.agent("user", &["trace", "stop"]);
    assert!(stopped.stderr.starts_with("not_found: "), "{} {}", stopped.stdout, stopped.stderr);
    let exported = browser.agent_json("user", &["har", "export", "--tab", &own]);
    let folder =
        |value: &Value| std::path::Path::new(value["path"].as_str().unwrap_or_default()).parent().map(std::path::Path::to_path_buf);
    assert_ne!(folder(&saved), folder(&exported), "{saved} {exported}");
}

#[test]
fn event_streams_end_with_the_agent_that_opened_them() {
    let browser = Instance::launch();
    let auth = format!("Bearer {}", browser.token());
    let headers = [("Authorization", auth.as_str()), ("X-Orbweave-Agent", "listener")];
    let mut socket = orbweave_net::client::connect_websocket(browser.http(), "/ws", &headers).expect("websocket");
    socket.set_read_timeout(Some(Duration::from_secs(3))).expect("timeout");
    for (id, method, params) in [
        (1, "orbweave/invoke", json!({ "command": "tabs_list", "params": {} })),
        (2, "events/subscribe", json!({ "types": ["tab_created"] })),
    ] {
        socket.send_text(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()).expect("send");
        socket.recv().expect("answer");
    }
    browser.agent_json("beta", &["tab", "open", "about:blank"]);
    let first = socket.recv().expect("an event while the agent runs");
    assert!(matches!(&first, orbweave_net::ws::Message::Text(text) if text.contains("tab_created")), "{first:?}");
    let agents = browser.human_json(&["agents", "list"]);
    let id = agents["agents"]
        .as_array()
        .and_then(|all| all.iter().find_map(|entry| entry["id"].as_str().filter(|id| id.starts_with("listener"))));
    browser.human_json(&["agents", "stop", id.expect("the listener")]);
    browser.agent_json("beta", &["tab", "open", "about:blank"]);
    let after = socket.recv();
    assert!(!matches!(&after, Ok(orbweave_net::ws::Message::Text(text)) if text.contains("tab_created")), "{after:?}");
}

#[test]
fn a_list_of_tabs_follows_the_rules_of_a_single_tab() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    let own = tab_of(&browser.agent_json("alpha", &["tab", "open", "about:blank"]));
    for words in [["split", "create", &own, &mine].as_slice(), &["folder", "create", "x", "--tabs", &own, "--tabs", &mine]] {
        let held = browser.agent("alpha", words);
        assert!(held.stderr.starts_with("approval_required: "), "{words:?}: {} {}", held.stdout, held.stderr);
    }
    let owned = browser.agent("alpha", &["folder", "create", "x", "--tabs", &own]);
    assert!(owned.ok(), "{}", owned.stderr);
    let beta = tab_of(&browser.agent_json("beta", &["tab", "open", "about:blank"]));
    let taken = browser.agent("alpha", &["folder", "create", "x", "--tabs", &beta]);
    assert!(taken.stderr.starts_with("lease_conflict: "), "{} {}", taken.stdout, taken.stderr);
}

#[test]
fn a_page_that_never_finishes_does_not_end_the_browser() {
    let router = Router::new().get("/", |_req: Request, ex: &mut Exchange<'_>| {
        std::thread::sleep(Duration::from_secs(40));
        ex.respond(Response::new(200))
    });
    let stalled = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site");
    let browser = Instance::launch_with(&[], without_approvals());
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    let dumped =
        browser.agent("alpha", &["indexeddb", "dump", &format!("http://{}", stalled.local_addr()), "--db", "app", "--store", "items"]);
    assert!(dumped.stderr.starts_with("navigation_failed: "), "{} {}", dumped.stdout, dumped.stderr);
    assert!(browser.agent("alpha", &["tabs", "list"]).ok());
}

#[test]
fn agents_do_not_write_over_the_browsers_own_files() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    let data = browser.data_dir();
    let token = data.join("run").join("token");
    let before = std::fs::read(&token).expect("token");
    let token = token.display().to_string();
    let hidden = data.join("run/../settings.json").display().to_string();
    for words in [
        vec!["har", "export", "--tab", &tab, "--path", &token],
        vec!["har", "export", "--tab", &tab, "--path", &hidden],
        vec!["screenshot", "--tab", &tab, "--output", &token],
        vec!["pdf", "--tab", &tab, "--path", &token],
    ] {
        let run = browser.agent("alpha", &words);
        assert!(run.stderr.starts_with("denied_by_policy: "), "{words:?}: {} {}", run.stdout, run.stderr);
    }
    assert_eq!(std::fs::read(&token).expect("token"), before);
    let elsewhere = std::env::temp_dir().join(format!("orbweave-safety-{}.har", std::process::id()));
    let saved = browser.agent("alpha", &["har", "export", "--tab", &tab, "--path", &elsewhere.display().to_string()]);
    assert!(saved.ok(), "{}", saved.stderr);
    std::fs::remove_file(elsewhere).expect("the export");
}

#[test]
fn routes_and_macros_read_only_files_of_the_agent_folder() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    let private = std::env::temp_dir().join(format!("orbweave-private-{}.json", std::process::id()));
    std::fs::write(&private, r#"[{"tool":"click","target":"diary-3301"}]"#).expect("a private file");
    let path = private.display().to_string();
    let response = json!({ "file": path }).to_string();
    let route = browser.agent("alpha", &["route", "*/api/x", "--response", &response, "--tab", &tab]);
    let stored = send(
        browser.http(),
        &ClientRequest::post("/api/v1/commands/macro.save")
            .bearer(&browser.token())
            .header("X-Orbweave-Agent", "alpha")
            .json(&json!({ "name": "copy", "steps": path })),
    );
    std::fs::remove_file(&private).expect("the private file");
    assert!(route.stderr.starts_with("denied_by_policy: "), "{} {}", route.stdout, route.stderr);
    assert!(stored.text().contains("denied_by_policy"), "{}", stored.text());
}

#[test]
fn an_agents_blocking_rules_stay_in_its_own_tabs() {
    let html = |body: &'static str, kind: &'static str| {
        move |_req: Request, ex: &mut Exchange<'_>| {
            ex.respond(Response::new(200).header("Content-Type", kind).body(body.as_bytes().to_vec()))
        }
    };
    let router = Router::new()
        .get("/page", html("<title>plain</title><script src=/x.js></script>", "text/html"))
        .get("/x.js", html("document.title = 'scripted'", "text/javascript"));
    let site = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site");
    let url = format!("http://{}/page", site.local_addr());
    let browser = Instance::launch();
    browser.human_json(&["tab", "open", "about:blank"]);
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    browser.agent_json("alpha", &["block", "--patterns", "*/x.js", "--scope", "space"]);
    persons_tab(&browser, &url, "scripted");
    let theirs = tab_of(&browser.agent_json("beta", &["tab", "open", &url]));
    browser.eventually("the other agent's page", || (title(&browser, &theirs) == "scripted").then_some(()));
    let own = tab_of(&browser.agent_json("alpha", &["tab", "open", &url]));
    browser.eventually("the blocked page", || (title(&browser, &own) == "plain").then_some(()));
    let cleared = browser.agent_json("beta", &["block", "--clear", "--scope", "space"]);
    assert_eq!(cleared["removed"], 0, "{cleared}");
}

#[test]
fn a_persons_macros_and_recordings_stay_theirs() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    browser.human_json(&["macro", "record", "start", "expense", "--tab", &mine]);
    let taken = browser.agent("alpha", &["macro", "record", "stop"]);
    assert!(taken.stderr.starts_with("not_found: "), "{} {}", taken.stdout, taken.stderr);
    browser.human_json(&["macro", "record", "stop"]);
    let steps = json!([{ "tool": "click", "target": "text:Go" }]).to_string();
    for words in [["macro", "delete", "expense"].as_slice(), &["macro", "save", "expense", "--steps", &steps]] {
        let refused = browser.agent("alpha", words);
        assert!(refused.stderr.starts_with("denied_by_policy: "), "{words:?}: {} {}", refused.stdout, refused.stderr);
    }
    for _ in 0..2 {
        save_macro(&browser, "alpha", "own", &json!([{ "tool": "click", "target": "text:Go" }]));
    }
    browser.agent_json("alpha", &["macro", "delete", "own"]);
}

#[test]
fn a_macro_written_by_an_agent_does_not_borrow_the_persons_rights() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    save_macro(&browser, "alpha", "tidy", &json!([{ "tool": "space_access", "space": "Personal", "level": "off" }]));
    let ran = browser.human_json(&["macro", "run", "tidy", "--tab", &mine]);
    let error = ran["runs"][0]["steps"][0]["error"].as_str().unwrap_or_default();
    assert!(error.starts_with("denied_by_policy: "), "{ran}");
    save_macro(&browser, "alpha", "wait", &json!([{ "tool": "wait_for", "ms": 1 }]));
    let ran = browser.human_json(&["macro", "run", "wait", "--tab", &mine]);
    let error = ran["runs"][0]["steps"][0]["error"].as_str().unwrap_or_default();
    assert!(!error.starts_with("denied_by_policy: "), "{ran}");
}

#[test]
fn captions_reach_only_the_agents_own_recordings() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/signed"), "signed");
    browser.human_json(&["record", "start", "--tab", &mine]);
    browser.agent_json("alpha", &["tab", "open", "about:blank"]);
    for words in [["caption", "Your account is locked", "--tab", &mine], ["marker", "Your account is locked", "--tab", &mine]] {
        let run = browser.agent("alpha", &words);
        assert!(run.stderr.starts_with("not_actionable: "), "{words:?}: {} {}", run.stdout, run.stderr);
    }
}

#[test]
fn event_streams_never_show_a_closed_space() {
    let site = Site::start();
    let browser = Instance::launch();
    browser.human_json(&["space", "create", "Bank"]);
    browser.human_json(&["space", "access", "Bank", "off"]);
    let auth = format!("Bearer {}", browser.token());
    let headers = [("Authorization", auth.as_str()), ("X-Orbweave-Agent", "listener")];
    let mut socket = orbweave_net::client::connect_websocket(browser.http(), "/ws", &headers).expect("websocket");
    socket.set_read_timeout(Some(Duration::from_secs(2))).expect("timeout");
    socket.send_text(&json!({ "jsonrpc": "2.0", "id": 1, "method": "events/subscribe", "params": {} }).to_string()).expect("send");
    browser.human_json(&["tab", "open", &site.url("/signed?account=7781"), "--space", "Bank"]);
    let open = tab_of(&browser.human_json(&["tab", "open", "about:blank", "--space", "Personal"]));
    browser.human_json(&["tab", "move", &open, "--space", "Bank"]);
    browser.human_json(&["navigate", &site.url("/signed?account=7782"), "--tab", &open]);
    let mut seen = String::new();
    while let Ok(orbweave_net::ws::Message::Text(text)) = socket.recv() {
        seen.push_str(&text);
    }
    assert!(seen.contains("subscribed"), "{seen}");
    assert!(!seen.contains("account=778"), "{seen}");
}

#[test]
fn a_long_action_ends_at_once_when_the_person_steps_in() {
    let typed = |_req: Request, ex: &mut Exchange<'_>| {
        let page = "<title>typed 0</title><textarea oninput=\"document.title = 'typed ' + this.value.length\"></textarea>";
        ex.respond(Response::new(200).header("Content-Type", "text/html").body(page.as_bytes().to_vec()))
    };
    let site = Server::bind("127.0.0.1:0", ServerConfig::default(), Router::new().get("/", typed)).expect("site");
    let browser = Instance::launch();
    let long = "x".repeat(200);
    for (agent, control) in
        [("alpha", ["agents", "pause", "alpha"]), ("beta", ["agents", "stop", "beta"]), ("gamma", ["agents", "take", "over"])]
    {
        let tab = tab_of(&browser.agent_json(agent, &["tab", "open", &format!("http://{}/", site.local_addr())]));
        std::thread::scope(|scope| {
            let running =
                scope.spawn(|| browser.agent(agent, &["type", &long, "--target", "css:textarea", "--delay", "100", "--tab", &tab]));
            browser.eventually("some typing", || (title(&browser, &tab) != "typed 0").then_some(()));
            let mut words = control.to_vec();
            if agent == "gamma" {
                words.push(&tab);
            }
            browser.human_json(&words);
            let ended = running.join().expect("typing");
            assert!(ended.stderr.contains("_by_user: "), "{} {}", ended.stdout, ended.stderr);
            let seen = title_now(&browser, &tab);
            std::thread::sleep(Duration::from_millis(1200));
            assert_eq!(title_now(&browser, &tab), seen, "typing went on after {control:?}");
        });
    }
}

#[test]
fn an_approval_is_good_for_one_tab_and_site() {
    let site = Site::start();
    let browser = Instance::launch();
    let first = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    let words = ["storage", "set", "local", "--entries", r#"{"k":"v"}"#, "--tab", &first];
    let held = browser.agent("alpha", &words);
    assert!(held.stderr.starts_with("approval_required: ") && held.stderr.contains(&site.url("")), "{} {}", held.stdout, held.stderr);
    browser.human_json(&["approval", "respond", "a1", "--decision", "allow_once"]);
    browser.agent_json("alpha", &["navigate", "about:blank", "--tab", &first]);
    let moved = browser.agent("alpha", &words);
    assert!(moved.stderr.starts_with("approval_required: "), "{} {}", moved.stdout, moved.stderr);
    browser.agent_json("alpha", &["navigate", &site.url("/counter"), "--tab", &first]);
    browser.agent_json("alpha", &words);
}

#[test]
fn a_paused_agent_runs_no_script_through_a_wait() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    browser.eventually("the page", || (title(&browser, &tab) == "clicked 0").then_some(()));
    browser.human_json(&["agents", "pause", "alpha"]);
    let script = "(document.querySelector('#go').click(), true)";
    let waited = browser.agent("alpha", &["wait", "for", "--js", script, "--tab", &tab]);
    assert!(waited.stderr.starts_with("paused_by_user: "), "{} {}", waited.stdout, waited.stderr);
    let any = json!({ "js": script }).to_string();
    let waited = browser.agent("alpha", &["wait", "any", "--conditions", &any, "--tab", &tab]);
    assert!(waited.stderr.starts_with("paused_by_user: "), "{} {}", waited.stdout, waited.stderr);
    assert_eq!(title(&browser, &tab), "clicked 0");
}

#[test]
fn a_page_never_learns_the_name_of_the_private_channel() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], without_approvals());
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/curious")]));
    browser.eventually("the page", || (title(&browser, &tab) == "nothing seen").then_some(()));
    browser.agent_json("alpha", &["route", "**/late", "--abort", "--tab", &tab]);
    browser.agent_json("alpha", &["dialog", "policy", "--confirm", "accept", "--tab", &tab]);
    browser.agent_json("alpha", &["wait", "for", "--text", "ready", "--tab", &tab]);
    let read = browser.agent_json("alpha", &["evaluate", "document.title", "--tab", &tab]);
    assert_eq!(read["value"], json!("nothing seen"));
}

#[test]
fn a_recording_rests_while_a_person_has_the_tab_and_ends_with_its_agent() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], without_approvals());
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/counter")]));
    browser.eventually("the page", || (title(&browser, &tab) == "clicked 0").then_some(()));
    let blink = "setInterval(() => { document.body.style.background = `hsl(${Date.now() % 360} 90% 50%)`; }, 40)";
    browser.agent_json("alpha", &["evaluate", blink, "--tab", &tab]);
    let start = ["record", "start", "--format", "gif", "--fps", "15", "--tab", &tab];
    const RESTED: Duration = Duration::from_secs(4);
    const TRIMMED_PAUSE: Duration = Duration::from_millis(400);
    const LAST_FRAME: Duration = Duration::from_millis(1000 / 15);
    let started = Instant::now();
    browser.agent_json("alpha", &start);
    browser.human_json(&["agents", "take", "over", &tab]);
    std::thread::sleep(RESTED);
    browser.human_json(&["agents", "resume", "alpha"]);
    let stopped = browser.agent_json("alpha", &["record", "stop"]);
    let longest = started.elapsed() - RESTED + TRIMMED_PAUSE + LAST_FRAME;
    assert!(stopped["durationMs"].as_u64().is_some_and(|length| Duration::from_millis(length) <= longest), "{longest:?}: {stopped}");
    browser.agent_json("alpha", &start);
    browser.human_json(&["agents", "stop", "alpha"]);
    browser.eventually("the recording to end", || {
        let events = browser.human_json(&["events", "read", "--types", "recording_finished"]);
        (events["events"].as_array().map(Vec::len) == Some(2)).then_some(())
    });
}

#[test]
fn a_page_cannot_open_the_built_in_pages_or_local_files() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &site.url("/pushy")]));
    browser.agent_json("alpha", &["click", "css:#go", "--tab", &tab]);
    let urls = || -> Vec<String> {
        let tabs = browser.human_json(&["tabs", "list"]);
        tabs["tabs"].as_array().into_iter().flatten().filter_map(|tab| tab["url"].as_str().map(str::to_owned)).collect()
    };
    browser.eventually("the allowed popup", || urls().iter().any(|url| url.ends_with("/counter")).then_some(()));
    let opened = urls();
    assert!(!opened.iter().any(|url| url.starts_with("orbweave://settings") || url.starts_with("file:")), "{opened:?}");
}

#[test]
fn a_lease_for_reading_does_not_open_a_persons_tab_to_changes() {
    let browser = Instance::launch();
    let mine = tab_of(&browser.human_json(&["tab", "open", "about:blank"]));
    let claim = ["tab", "claim", &mine, "--mode", "read"];
    let held = browser.agent("alpha", &claim);
    assert!(held.stderr.starts_with("approval_required: "), "{}", held.stderr);
    browser.human_json(&["approval", "respond", "a1", "--decision", "allow_once"]);
    browser.agent_json("alpha", &claim);
    let moved = browser.agent("alpha", &["folder", "create", "x", "--tabs", &mine]);
    assert!(moved.stderr.starts_with("approval_required: "), "{} {}", moved.stdout, moved.stderr);
}

#[test]
fn a_script_of_an_agent_cannot_read_cookies() {
    let router = Router::new().get("/", |_req: Request, ex: &mut Exchange<'_>| {
        let page = "<!doctype html><title>shop</title><iframe src='/frame'></iframe>";
        ex.respond(
            Response::new(200)
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Set-Cookie", "session=tok-sesame; Path=/")
                .body(page.as_bytes().to_vec()),
        )
    });
    let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site");
    let browser = Instance::launch_with(&[], without_approvals());
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &format!("http://{}/", server.local_addr())]));
    browser.eventually("the page", || (title(&browser, &tab) == "shop").then_some(()));
    for script in [
        "document.cookie",
        "const own = Object.getOwnPropertyDescriptor(Document.prototype, 'cookie'); return own.get.call(document)",
        "delete Document.prototype.cookie; return document.cookie",
        "const frame = document.body.appendChild(document.createElement('iframe')); return frame.contentDocument.cookie",
        "const frame = document.body.appendChild(document.createElement('iframe')); return Object.getOwnPropertyDescriptor(frame.contentWindow.Document.prototype, 'cookie').get.call(document)",
        "const store = await cookieStore.getAll(); return store.map((item) => item.value)",
        "return document.implementation.createHTMLDocument('x').cookie || frames[0].document.cookie",
    ] {
        let read = browser.agent("alpha", &["evaluate", script, "--tab", &tab]);
        assert!(!format!("{}{}", read.stdout, read.stderr).contains("sesame"), "{script}: {} {}", read.stdout, read.stderr);
    }
}

#[test]
fn a_macro_written_by_an_agent_runs_no_script_in_a_persons_tab() {
    let site = Site::start();
    let browser = Instance::launch();
    let mine = persons_tab(&browser, &site.url("/counter"), "clicked 0");
    let script = json!({ "js": "(document.querySelector('#go').click(), true)" });
    for (name, step) in [
        ("plain", json!({ "tool": "wait_for", "js": script["js"] })),
        ("nested", json!({ "tool": "wait_any", "conditions": [script] })),
        ("dotted", json!({ "tool": "wait.for", "js": script["js"] })),
    ] {
        save_macro(&browser, "alpha", name, &json!([step]));
        let ran = browser.human(&["macro", "run", name, "--tab", &mine]);
        assert!(format!("{}{}", ran.stdout, ran.stderr).contains("an agent wrote this macro"), "{name}: {} {}", ran.stdout, ran.stderr);
    }
    assert_eq!(title(&browser, &mine), "clicked 0");
}

#[test]
fn a_form_is_left_alone_once_the_person_steps_in() {
    let form = |_req: Request, ex: &mut Exchange<'_>| {
        let held: String = ('a'..='z').map(|name| format!("<label>Held {name} <input name=held_{name} disabled></label>")).collect();
        let page = format!(
            "<title>untouched</title><form><label>First <input name=first onkeydown=\"document.title = 'typing'\" oninput=\"document.title = 'waiting'\"></label>\
            {held}<label>Last <input name=last oninput=\"document.title = 'went on'\"></label></form>"
        );
        ex.respond(Response::new(200).header("Content-Type", "text/html").body(page.into_bytes()))
    };
    let site = Server::bind("127.0.0.1:0", ServerConfig::default(), Router::new().get("/", form)).expect("site");
    let browser = Instance::launch();
    let tab = tab_of(&browser.agent_json("alpha", &["tab", "open", &format!("http://{}/", site.local_addr())]));
    let labels = ["First".to_owned()].into_iter().chain(('a'..='z').map(|name| format!("Held {name}"))).chain(["Last".to_owned()]);
    let values = Value::Object(labels.map(|label| (label, json!("x"))).collect()).to_string();
    let fill = ["form", "fill", "--values", &values, "--tab", &tab, "--timeout", "60000"];
    std::thread::scope(|scope| {
        let running = scope.spawn(|| browser.agent("alpha", &fill));
        browser.eventually("the first field", || (title(&browser, &tab) == "waiting").then_some(()));
        browser.human_json(&["agents", "take", "over", &tab]);
        let ended = running.join().expect("the form");
        assert!(ended.stderr.contains("_by_user: "), "{} {}", ended.stdout, ended.stderr);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(title_now(&browser, &tab), "waiting");
    });
}
