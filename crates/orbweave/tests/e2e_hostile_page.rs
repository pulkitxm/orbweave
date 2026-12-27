mod page;
mod support;

use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use page::App;
use serde_json::{Value, json};

const HOSTILE: &str = r#"<!doctype html><html><head><title>Quiet</title></head><body><p>Hostile</p><script>
const icon = document.createElement("link");
icon.rel = "icon";
icon.href = "data:image/png;base64," + "A".repeat(3000000);
document.head.append(icon);
const reached = [];
const silent = SILENT;
const commands = [
  { type: "invoke", id: 1, command: "tab.open", args: { url: "https://taken.test/" } },
  { type: "invoke", id: 2, command: "settings.set", args: { key: "appearance.theme", value: "dark" } },
  { type: "invoke", id: 3, command: "favorite.add", args: { url: "https://taken.test/", title: "taken" } },
  { type: "ready" },
  { ow: "env", top: true, k: "input", type: "click", ref: "e1" },
  { ow: "env", top: true, k: "login", ask: "save", username: "taken", password: "taken" },
  { ow: "env", top: true, k: "autofill", ask: "fill", id: "c1", document: "d", fields: { password: "e1" } },
  { ow: "env", top: true, k: "passkey", id: 1, page: "p", request: { ceremony: "use", rp: "example.com" } },
  { ow: "env", top: true, k: "menu", link: "https://taken.test/" },
];
for (const name of ["chrome", "agent", "orbweave", "env", "login", "passkey"]) {
  for (const command of commands) {
    for (const send of [
      (text) => window.webkit.messageHandlers[name].postMessage(text),
      (text) => window.chrome.webview.postMessage(text),
      (text) => window.orbweaveHost(text),
    ]) {
      try { send(JSON.stringify(command)); if (!silent || !String(send).includes("chrome.webview")) reached.push(name); } catch (error) {}
    }
  }
}
const globals = Object.getOwnPropertyNames(window).filter((name) => /^(ow-|orbweave|__orbweave)/i.test(name));
(async () => {
  for (const url of ["orbweave://settings", "orbweave://chrome/settings.html", "orbweave://chrome/bridge.js", "file:///etc/hostname"]) {
    try { await (await fetch(url)).text(); reached.push(url); } catch (error) {}
    const frame = document.createElement("iframe");
    frame.src = url;
    document.body.append(frame);
    try { const opened = window.open(url); if (opened) opened.document.title; } catch (error) {}
  }
  await new Promise((done) => setTimeout(done, 300));
  for (const frame of document.querySelectorAll("iframe")) {
    if (frame.contentDocument?.body?.childNodes.length) reached.push("frame " + frame.src);
  }
  await fetch("/long?" + "u".repeat(200000)).catch(() => {});
  document.title = "T\u001b]0;taken\u0007" + "é".repeat(2000000);
  document.body.dataset.done = JSON.stringify({ reached, globals });
  setTimeout(() => { location.href = "orbweave://settings"; }, 100);
})();
</script></body></html>"#;

fn site() -> Server {
    let router = Router::new()
        .get("/", |_: Request, ex: &mut Exchange<'_>| {
            ex.respond(
                Response::new(200)
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(HOSTILE.replace("SILENT", if cfg!(windows) { "true" } else { "false" }).into_bytes()),
            )
        })
        .get("/long", |_: Request, ex: &mut Exchange<'_>| ex.respond(Response::new(200).body(b"long".to_vec())));
    Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the site starts")
}

#[test]
fn a_page_reaches_no_command_tab_saved_data_or_interface() {
    let site = site();
    let app = App::launch();
    let other = app.open("about:blank");
    let settings = app.json(&["settings", "get"]);
    let url = format!("http://{}/", site.local_addr());
    let tab = app.open(&url);
    app.json(&["wait", "for", "--js", "!!document.body.dataset.done", "--tab", &tab, "--timeout", "20000"]);
    std::thread::sleep(Duration::from_millis(1500));
    let done = app.eval(&tab, "return document.body ? document.body.dataset.done : null");
    let done: Value = serde_json::from_str(done.as_str().expect("the page is still shown")).expect("the page's own record");
    assert_eq!(done, json!({ "reached": [], "globals": [] }));
    assert_eq!(app.eval(&tab, "return location.href"), json!(url));

    let listed = app.json(&["tabs", "list"]);
    let tabs = listed["tabs"].as_array().expect("tabs");
    let ids: Vec<&str> = tabs.iter().filter_map(|entry| entry["tab"].as_str()).collect();
    assert!(ids.contains(&other.as_str()) && ids.contains(&tab.as_str()), "{listed}");
    assert!(!listed.to_string().contains("taken.test") && !listed.to_string().contains("orbweave://settings"), "{listed}");
    let entry = tabs.iter().find(|entry| entry["tab"] == json!(tab)).expect("the hostile tab");
    let title = entry["title"].as_str().expect("a title");
    assert!(title.starts_with('T') && title.len() <= 1024, "{} bytes of title", title.len());

    assert_eq!(app.json(&["settings", "get"]), settings);
    assert!(!app.json(&["favorites", "list"]).to_string().contains("taken"));
    assert!(!app.json(&["vault", "list"]).to_string().contains("taken"));
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().expect("a run folder").expect("a running browser");
    let mut person = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("a connection");
    let opened = person.request(RUN, json!({ "id": "tab.open", "args": { "url": url } })).expect("an answer");
    assert!(opened["ok"].is_object(), "{opened}");
    let started = Instant::now();
    let saved = || std::fs::read_to_string(app.data_dir().join("state.json")).unwrap_or_default();
    while !saved().contains(&url) {
        assert!(started.elapsed() < Duration::from_secs(20), "the tab was never saved");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(3));
    let state = saved();
    assert!(state.contains(&url) && state.len() < 300_000, "{} bytes of saved state", state.len());
}
