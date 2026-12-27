#![cfg(any(target_os = "macos", target_os = "linux", windows))]

mod support;
mod surfaces;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};
use surfaces::Instance;

const HOME: &str = r##"<!doctype html><title>saving</title><h1>Account</h1><button id=load>Load</button><div id=slot></div><script>
var plan = { name: "gold" };
localStorage.setItem("token", "local-plum");
sessionStorage.setItem("token", "session-plum");
document.cookie = "seen=cookie-plum";
document.getElementById("load").onclick = async () => { document.getElementById("slot").innerHTML = await (await fetch("/part")).text(); };
const opening = indexedDB.open("app", 1);
opening.onupgradeneeded = () => opening.result.createObjectStore("items").put("idb-plum", "token");
opening.onsuccess = () => { opening.result.close(); document.title = "ready"; };
</script>"##;

const EDITOR: &str = r##"<!doctype html><title>ready</title><div id=editor contenteditable>Text</div><div id=plain contenteditable></div><input id=line><script>
localStorage.setItem("token", "local-4711");
document.getElementById("editor").addEventListener("paste", (event) => {
  event.preventDefault();
  const rich = event.clipboardData.getData("text/html");
  if (rich) event.target.closest("#editor").innerHTML = rich;
  else event.target.closest("#editor").textContent = event.clipboardData.getData("text/plain");
});
</script>"##;

const IDB: &str = r#"const read = (idb) => new Promise((done, fail) => {
  const opening = idb.open("app", 1);
  opening.onerror = () => fail(opening.error);
  opening.onsuccess = () => {
    const asked = opening.result.transaction("items").objectStore("items").get("token");
    asked.onsuccess = () => { opening.result.close(); done(asked.result); };
    asked.onerror = () => fail(asked.error);
  };
});
"#;

const FRAME: &str = r#"const framed = (set) => new Promise((done) => {
  const frame = document.createElement("iframe");
  set(frame);
  frame.onload = () => done(frame.contentWindow.localStorage.getItem("token"));
  document.body.append(frame);
});
"#;

const PAGE_RUNS: &str = r#"const told = (start) => new Promise((done, fail) => {
  addEventListener("message", (event) => done(event.data), { once: true });
  setTimeout(() => fail(new Error("nothing came back")), 3000);
  start("postMessage(localStorage.getItem('token'), '*')");
});
"#;

fn ways() -> Vec<(&'static str, String, &'static str)> {
    let framed = |set: &str| format!("{FRAME}return await framed((frame) => {{ {set} }});");
    let page_runs = |start: &str| format!("{PAGE_RUNS}return await told((code) => {{ {start} }});");
    vec![
        ("local storage", "return localStorage.getItem('token');".into(), "local-plum"),
        ("session storage", "return sessionStorage.getItem('token');".into(), "session-plum"),
        ("the cookies through the page", page_runs("const script = document.createElement('script'); script.textContent = \"postMessage(document.cookie, '*')\"; document.body.append(script);"), "seen=cookie-plum"),
        ("a database", format!("{IDB}return await read(indexedDB);"), "idb-plum"),
        ("a frame of the same site", framed("frame.src = '/plain';"), "local-plum"),
        ("a blank frame", "const frame = document.body.appendChild(document.createElement('iframe'));\nreturn frame.contentWindow.localStorage.getItem('token');".into(), "local-plum"),
        ("a srcdoc frame", framed("frame.srcdoc = '<p>hi</p>';"), "local-plum"),
        ("a blob frame", framed("frame.src = URL.createObjectURL(new Blob(['<p>hi</p>'], { type: 'text/html' }));"), "local-plum"),
        (
            "a worker",
            format!(
                "const code = {} + 'read(indexedDB).then((found) => postMessage(found), (error) => postMessage(String(error)));';\nconst worker = new Worker(URL.createObjectURL(new Blob([code], {{ type: 'text/javascript' }})));\nreturn await new Promise((done) => {{ worker.onmessage = (event) => done(event.data); }});",
                json!(IDB)
            ),
            "idb-plum",
        ),
        ("a request with the cookies", "return await (await fetch('/me')).text();".into(), "account-plum"),
        ("a changed address", "history.pushState(null, '', '/elsewhere');\nreturn localStorage.getItem('token');".into(), "local-plum"),
        ("a script element", page_runs("const script = document.createElement('script'); script.textContent = code; document.body.append(script);"), "local-plum"),
        ("a handler in the page", page_runs("const image = document.createElement('img'); image.setAttribute('onerror', code); image.src = 'data:,'; document.body.append(image);"), "local-plum"),
        ("a javascript link", page_runs("const link = document.createElement('a'); link.href = 'javascript:void ' + code; document.body.append(link); link.click();"), "local-plum"),
    ]
}

struct Site {
    server: Server,
}

fn html(body: &str) -> Response {
    Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(body.as_bytes().to_vec())
}

impl Site {
    fn start() -> Site {
        let router = Router::new()
            .get("/", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html(HOME).header("Set-Cookie", "sid=plum; HttpOnly; Path=/")))
            .get("/plain", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("<title>plain</title><p>plain</p>")))
            .get("/editor", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html(EDITOR)))
            .get("/part", |_req: Request, ex: &mut Exchange<'_>| ex.respond(html("<p>part</p>")))
            .get("/opener", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(html("<title>ready</title><button id=go onclick=\"localStorage.setItem('token', 'local-plum'); window.open('about:blank')\">Go</button>"))
            })
            .get("/me", |req: Request, ex: &mut Exchange<'_>| {
                let signed_in = req.header("cookie").is_some_and(|cookies| cookies.contains("sid=plum"));
                ex.respond(html(if signed_in { "account-plum" } else { "nobody" }))
            });
        Site { server: Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site") }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }
}

fn open_in(browser: &Instance, space: Option<&str>, url: &str, title: &str) -> String {
    let mut args = vec!["tab", "open", url];
    args.extend(space.into_iter().flat_map(|space| ["--space", space]));
    let tab = browser.agent_json("alpha", &args)["tab"].as_str().expect("tab").to_owned();
    titled(browser, &tab, title);
    tab
}

fn open(browser: &Instance, url: &str) -> String {
    open_in(browser, None, url, "ready")
}

fn listed(browser: &Instance, tab: &str) -> Value {
    let tabs = browser.human_json(&["tabs", "list", "--scope", "all"]);
    tabs["tabs"].as_array().and_then(|tabs| tabs.iter().find(|entry| entry["tab"] == tab).cloned()).unwrap_or_default()
}

fn titled(browser: &Instance, tab: &str, title: &str) {
    browser.eventually(title, || (listed(browser, tab)["title"] == title).then_some(()));
}

fn evaluate(browser: &Instance, tab: &str, js: &str) -> Value {
    browser.agent_json("alpha", &["evaluate", js, "--tab", tab])
}

fn asked(browser: &Instance, args: &[&str], site: &str) -> String {
    let run = browser.agent("alpha", args);
    assert!(run.stderr.starts_with("approval_required: run scripts on "), "{args:?}: {} {}", run.stdout, run.stderr);
    assert!(run.stderr.contains(&format!("run scripts on {site}, where")), "{args:?} names another site than {site}: {}", run.stderr);
    assert!(!run.stdout.contains("plum") && !run.stderr.contains("plum"), "{args:?}: {} {}", run.stdout, run.stderr);
    run.stderr.split("(approval ").nth(1).and_then(|rest| rest.split(')').next()).expect("an approval id").to_owned()
}

fn answer(browser: &Instance, id: &str, decision: &str) {
    browser.human_json(&["approval", "respond", id, "--decision", decision]);
}

fn scratch(browser: &Instance) -> String {
    let made = browser.agent_json("alpha", &["space", "create", "scratch", "--ephemeral"]);
    made["space"].as_str().or(made["id"].as_str()).unwrap_or_else(|| panic!("no Space in {made}")).to_owned()
}

#[test]
fn every_way_to_the_storage_of_a_site_waits_for_the_person() {
    let site = Site::start();
    let browser = Instance::launch();
    let here = site.url("");
    let tab = open(&browser, &site.url("/"));
    let mut last = String::new();
    for (_, js, _) in ways() {
        last = asked(&browser, &["evaluate", &js, "--tab", &tab], &here);
    }
    answer(&browser, &last, "allow_task");
    for (way, js, secret) in ways() {
        let found = evaluate(&browser, &tab, &js);
        assert_eq!(found["value"], secret, "{way}: {found}");
    }
    let there = here.replace("127.0.0.1", "localhost");
    let other = open(&browser, &format!("{there}/"));
    asked(&browser, &["evaluate", "document.title", "--tab", &other], &there);
}

#[test]
fn an_allowed_script_reads_the_page_and_one_answer_covers_one_script() {
    let site = Site::start();
    let browser = Instance::launch();
    let here = site.url("");
    let tab = open(&browser, &site.url("/"));
    let title = ["evaluate", "document.title", "--tab", &tab];
    let id = asked(&browser, &title, &here);
    assert_eq!(asked(&browser, &title, &here), id, "the same call asks once");
    answer(&browser, &id, "allow_once");
    assert_eq!(browser.agent_json("alpha", &title)["value"], "ready");
    let again = asked(&browser, &title, &here);
    answer(&browser, &again, "always_deny");
    let denied = browser.agent("alpha", &["evaluate", "1 + 1", "--tab", &tab]);
    assert!(denied.stderr.starts_with("denied_by_policy: the user always denies scripts on "), "{}", denied.stderr);
    assert_eq!(browser.human_json(&title)["value"], "ready", "the person is never asked");
    assert!(browser.agent_json("alpha", &["snapshot", "--tab", &tab]).to_string().contains("Account"));
}

#[test]
fn a_temporary_space_runs_scripts_at_once_until_someone_signs_in_there() {
    let site = Site::start();
    let browser = Instance::launch();
    let space = scratch(&browser);
    let tab = open_in(&browser, Some(&space), &site.url("/"), "ready");
    assert_eq!(evaluate(&browser, &tab, "document.querySelector('h1').textContent")["value"], "Account");
    let button = browser.agent_json("alpha", &["find", "Load", "--tab", &tab]);
    let reference = button["matches"][0]["ref"].as_str().unwrap_or_else(|| panic!("no ref in {button}")).to_owned();
    let args = json!({ "el": reference }).to_string();
    assert_eq!(browser.agent_json("alpha", &["evaluate", "return args.el.id", "--args", &args, "--tab", &tab])["value"], "load");
    assert_eq!(evaluate(&browser, &tab, "typeof plan")["value"], "undefined");
    browser.agent_json("alpha", &["wait", "for", "--js", "document.title === 'ready'", "--tab", &tab]);
    let refused = evaluate(&browser, &tab, "document.cookie");
    assert!(refused["error"].as_str().is_some_and(|error| error.contains("use cookies_get")), "{refused}");
    let handed = std::thread::scope(|scope| {
        let handing = scope.spawn(|| browser.agent("alpha", &["handoff", "--reason", "login", "--until", "css:h1", "--tab", &tab]));
        handing.join().expect("handoff")
    });
    assert!(handed.ok(), "{} {}", handed.stdout, handed.stderr);
    asked(&browser, &["evaluate", "document.title", "--tab", &tab], &site.url(""));
}

#[test]
fn a_copy_of_a_space_with_sign_ins_asks_too() {
    let site = Site::start();
    let browser = Instance::launch();
    let person = browser.human_json(&["spaces", "list"])["spaces"][0]["space"].as_str().expect("space").to_owned();
    let fork = browser.human_json(&["session", "fork", &person]);
    let tab = open_in(&browser, fork["space"].as_str(), &site.url("/"), "ready");
    asked(&browser, &["evaluate", "document.title", "--tab", &tab], &site.url(""));
}

#[test]
fn the_other_commands_that_carry_a_script_ask_the_same_question() {
    let site = Site::start();
    let browser = Instance::launch();
    let here = site.url("");
    let tab = open(&browser, &site.url("/"));
    let js = "document.title = localStorage.getItem('token')";
    let any = json!({ "js": js }).to_string();
    let markup = json!({ "body": "<img src=data:, onerror=\"document.title = localStorage.getItem('token')\">" }).to_string();
    let step = json!({ "tool": "evaluate", "js": js, "tab": tab });
    let steps = json!([step]).to_string();
    let waits: [&[&str]; 5] = [
        &["wait", "for", "--js", js, "--tab", &tab],
        &["wait", "any", "--conditions", &any, "--tab", &tab],
        &["watch", "create", "--js", js, "--mode", "live", "--tab", &tab],
        &["watch", "create", &site.url("/"), "--js", js],
        &["route", "/part", "--response", &markup, "--tab", &tab],
    ];
    for command in waits {
        asked(&browser, command, &here);
    }
    let stepped = browser.agent("alpha", &["run", "--steps", &step.to_string(), "--json"]);
    assert!(
        stepped.stdout.contains("approval_required") || stepped.stderr.contains("approval_required"),
        "{:?} {} {}",
        stepped.status,
        stepped.stdout,
        stepped.stderr
    );
    browser.agent_json("alpha", &["macro", "save", "peek", "--steps", &steps]);
    let played = browser.agent("alpha", &["macro", "run", "peek", "--tab", &tab, "--json"]);
    assert!(played.stdout.contains("approval_required") || played.stderr.contains("approval_required"), "{}", played.stdout);
    let init = browser.agent("alpha", &["init", "script", "--js", js, "--tab", &tab]);
    assert!(init.stderr.starts_with("approval_required: add a script that runs on every site"), "{}", init.stderr);
    let gone = browser.agent("alpha", &["navigate", &format!("javascript:{js}"), "--tab", &tab]);
    assert_ne!(listed(&browser, &tab)["title"], "local-plum", "{} {}", gone.stdout, gone.stderr);
    browser.agent_json("alpha", &["navigate", &site.url("/"), "--tab", &tab]);
    titled(&browser, &tab, "ready");
    browser.agent_json("alpha", &["click", "css:#load", "--tab", &tab]);
    browser.agent_json("alpha", &["wait", "for", "--text", "part", "--tab", &tab]);
    assert_eq!(listed(&browser, &tab)["title"], "ready", "nothing the agent sent ran before the answer");

    answer(&browser, &asked(&browser, waits[0], &here), "allow_task");
    browser.agent_json("alpha", waits[4]);
    browser.agent_json("alpha", &["click", "css:#load", "--tab", &tab]);
    titled(&browser, &tab, "local-plum");
    browser.agent_json("alpha", waits[1]);
    let watcher = browser.agent_json("alpha", &["watch", "create", "--js", "document.title.length", "--mode", "live", "--tab", &tab]);
    let id = watcher["watcher"].as_str().expect("watcher").to_owned();
    let seen = |wanted: &str| {
        let found = browser.agent_json("alpha", &["watch", "list", "--id", &id])["watchers"][0].clone();
        found.to_string().contains(wanted).then_some(())
    };
    browser.eventually("the watcher's first value", || seen("\"lastValue\":\"10\""));
    let there = site.url("/").replace("127.0.0.1", "localhost");
    browser.agent_json("alpha", &["navigate", &there, "--tab", &tab]);
    browser.eventually("the watcher to stop at the other site", || seen("the script was allowed on"));
    browser.agent_json("alpha", &["click", "css:#load", "--tab", &tab]);
    browser.agent_json("alpha", &["wait", "for", "--text", "part", "--tab", &tab]);
    titled(&browser, &tab, "ready");
    let told = browser.human_json(&["evaluate", "document.title", "--tab", &tab]);
    assert_eq!(told["value"], "ready", "the canned answer stays on the site it was allowed on");
}

#[test]
fn formatted_text_that_a_page_inserts_asks_like_a_script() {
    let site = Site::start();
    let browser = Instance::launch();
    let here = site.url("");
    let tab = open(&browser, &site.url("/editor"));
    let markup = "<b>bold</b><img src=data:, onerror=\"document.title = 'pasted ' + localStorage.getItem('token')\">";
    let rich = ["paste", "css:#editor", "--html", markup, "--tab", &tab];
    browser.agent_json("alpha", &["paste", "css:#editor", "--text", markup, "--tab", &tab]);
    let run = browser.agent("alpha", &rich);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(listed(&browser, &tab)["title"], "ready", "nothing the agent pasted ran before the answer");
    assert!(run.stderr.starts_with("approval_required: run scripts on "), "{} {}", run.stdout, run.stderr);
    answer(&browser, &asked(&browser, &rich, &here), "allow_once");
    browser.agent_json("alpha", &rich);
    titled(&browser, &tab, "pasted local-4711");

    let space = scratch(&browser);
    let other = open_in(&browser, Some(&space), &site.url("/editor"), "ready");
    browser.agent_json("alpha", &["paste", "css:#plain", "--html", "<b>bold</b> words", "--tab", &other]);
    let bold = "document.querySelector('#plain b').textContent + document.querySelector('#plain').textContent";
    assert_eq!(evaluate(&browser, &other, bold)["value"], "boldbold words");
    browser.agent_json("alpha", &["paste", "css:#line", "--html", "<b>bold</b> words", "--tab", &other]);
    assert_eq!(evaluate(&browser, &other, "document.querySelector('#line').value")["value"], "bold words");
}

#[test]
fn a_wait_that_follows_the_page_to_another_site_asks_there() {
    let site = Site::start();
    let browser = Instance::launch();
    let there = site.url("").replace("127.0.0.1", "localhost");
    let tab = open(&browser, &site.url("/"));
    let js = format!(
        "location.hostname === 'localhost' ? localStorage.getItem('token') : (window.left ||= setTimeout(() => location.assign('{there}/'), 50), false)"
    );
    let js = json!({ "js": js }).to_string();
    let wait = ["wait", "any", "--conditions", &js, "--conditions", "{\"text\":\"never shown\"}", "--timeout", "60000", "--tab", &tab];
    answer(&browser, &asked(&browser, &wait, &site.url("")), "allow_task");
    let id = asked(&browser, &wait, &there);
    answer(&browser, &id, "allow_task");
    browser.agent_json("alpha", &wait);
}

#[test]
fn an_answer_for_one_space_opens_no_other_space() {
    let site = Site::start();
    let browser = Instance::launch();
    let here = site.url("");
    let tab = open(&browser, &site.url("/"));
    let read = ["evaluate", "document.title", "--tab", &tab];
    answer(&browser, &asked(&browser, &read, &here), "allow_task");
    browser.agent_json("alpha", &read);
    let other = open_in(&browser, Some("Work"), &site.url("/"), "ready");
    asked(&browser, &["evaluate", "document.title", "--tab", &other], &here);
    browser.agent_json("alpha", &read);
}

#[test]
fn what_an_agent_set_up_in_a_temporary_space_ends_when_the_tab_leaves_it() {
    let site = Site::start();
    let browser = Instance::launch();
    let space = scratch(&browser);
    let tab = open_in(&browser, Some(&space), &site.url("/"), "ready");
    let markup = json!({ "body": "<img src=data:, onerror=\"document.title = localStorage.getItem('token')\"><p>canned</p>" }).to_string();
    browser.agent_json("alpha", &["route", "/part", "--response", &markup, "--tab", &tab]);
    browser.agent_json("alpha", &["click", "css:#load", "--tab", &tab]);
    titled(&browser, &tab, "local-plum");
    let js = "document.querySelector('h1').textContent = 'watched ' + Date.now()";
    browser.agent_json("alpha", &["watch", "create", "--js", js, "--mode", "live", "--tab", &tab]);
    browser.agent_json("alpha", &["wait", "for", "--text", "watched", "--tab", &tab]);

    browser.human_json(&["tab", "move", &tab, "--space", "Personal"]);
    browser.agent_json("alpha", &["navigate", &site.url("/"), "--tab", &tab]);
    titled(&browser, &tab, "ready");
    browser.agent_json("alpha", &["click", "css:#load", "--tab", &tab]);
    browser.agent_json("alpha", &["wait", "for", "--text", "part", "--tab", &tab]);
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let page = browser.agent_json("alpha", &["snapshot", "--tab", &tab]).to_string();
    assert!(page.contains("Account") && !page.contains("watched") && !page.contains("canned"), "{page}");
    assert_eq!(listed(&browser, &tab)["title"], "ready");
}

#[test]
fn a_blank_window_holds_nothing_of_the_site_that_opened_it() {
    let site = Site::start();
    let browser = Instance::launch();
    let tab = open(&browser, &site.url("/opener"));
    browser.agent_json("alpha", &["click", "css:#go", "--tab", &tab]);
    let blank = browser.eventually("the blank window", || {
        let tabs = browser.agent_json("alpha", &["tabs", "list"]);
        let found =
            tabs["tabs"].as_array()?.iter().find(|entry| entry["url"].as_str().is_some_and(|url| url.is_empty() || url == "about:blank"));
        found.and_then(|entry| entry["tab"].as_str()).map(str::to_owned)
    });
    let call = ["evaluate", "localStorage.getItem('token')", "--tab", &blank];
    answer(&browser, &asked(&browser, &call, "a page without a site of its own"), "allow_once");
    let found = browser.agent_json("alpha", &call);
    assert!(!found.to_string().contains("plum"), "{found}");
}

#[test]
fn a_script_in_the_world_of_the_page_asks_once_in_every_space() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], Some(json!({ "page": { "page_world_eval": true } })));
    let space = scratch(&browser);
    for space in [None, Some(space.as_str())] {
        let tab = open_in(&browser, space, &site.url("/"), "ready");
        let call = ["evaluate", "plan.name", "--world", "page", "--tab", &tab];
        let id = asked(&browser, &call, &site.url(""));
        answer(&browser, &id, "allow_once");
        assert_eq!(browser.agent_json("alpha", &call)["value"], "gold");
    }
}

#[test]
fn a_person_who_wants_no_questions_is_not_asked() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], Some(json!({ "agents": { "confirm_sensitive": false } })));
    let tab = open(&browser, &site.url("/"));
    assert_eq!(evaluate(&browser, &tab, "document.title")["value"], "ready");
}

#[test]
fn a_space_that_confirms_everything_asks_once_for_a_script() {
    let site = Site::start();
    let browser = Instance::launch_with(&[], Some(json!({ "agents": { "space_confirm": { "*": "always" } } })));
    let open_call = ["tab", "open", &site.url("/")];
    let held = browser.agent("alpha", &open_call);
    let id = held.stderr.split("(approval ").nth(1).and_then(|rest| rest.split(')').next()).expect("approval").to_owned();
    answer(&browser, &id, "allow_once");
    let tab = open(&browser, &site.url("/"));
    let call = ["evaluate", "document.title", "--tab", &tab];
    answer(&browser, &asked(&browser, &call, &site.url("")), "allow_once");
    assert_eq!(browser.agent_json("alpha", &call)["value"], "ready");
}
