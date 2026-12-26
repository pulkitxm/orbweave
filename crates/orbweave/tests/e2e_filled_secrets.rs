mod page;
mod secure;
mod support;

use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use page::App;
use serde_json::{Value, json};

const SECRET: &str = "p@ss \"w0rd\"&1";
const SPELLINGS: &[&str] = &["p@ss", "p%40ss", "w0rd"];

const FORM: &str = r##"<!doctype html><title>form</title>
<form id="get" action="/done"><label>Password <input type="password" name="secret"></label><button id="go">Go</button></form>
<button id="send" type="button">Send</button><p id="state">ready</p>
<script>
document.querySelector("#send").onclick = async () => {
  const value = document.querySelector("[name=secret]").value;
  const send = (url, body) => fetch(url, { method: "POST", body });
  await send("/api/json", JSON.stringify({ value }));
  await send("/api/form", new URLSearchParams({ value }).toString());
  await send("/api/component?value=" + encodeURIComponent(value), "none");
  await send("/api/raw?value=" + value, "none");
  document.querySelector("#state").textContent = "sent";
};
</script>"##;

fn html(page: &'static str) -> impl Fn(Request, &mut Exchange<'_>) -> std::io::Result<()> + Send + Sync + 'static {
    move |_request, exchange| {
        exchange.respond(Response::new(200).header("Content-Type", "text/html; charset=utf-8").body(page.as_bytes().to_vec()))
    }
}

fn launch() -> (Server, App, String) {
    let mut router = Router::new().get("/form", html(FORM)).get("/done", html("<!doctype html><title>done</title><p>finished</p>"));
    for path in ["/api/json", "/api/form", "/api/component", "/api/raw"] {
        router = router.post(path, |_request: Request, exchange: &mut Exchange<'_>| exchange.respond(Response::json(200, &json!({}))));
    }
    let server = Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("site");
    let origin = format!("http://{}", server.local_addr());
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [{ "id": "acme", "origin": origin, "username": "ada", "totp": false }] }
    });
    let app = App::launch_with(settings, Some(json!({ "acme:password": SECRET })));
    (server, app, origin)
}

fn assert_hidden(what: &str, text: &str) {
    for spelling in SPELLINGS {
        assert!(!text.contains(spelling), "{what} shows {spelling}: {text}");
    }
}

fn filled(app: &App, origin: &str) -> String {
    let tab = app.open(&format!("{origin}/form"));
    app.json(&["network", "capture", "--bodies", "--tab", &tab]);
    app.json(&["fill", "label:Password", "vault:acme/password", "--tab", &tab]);
    tab
}

#[test]
fn an_encoded_password_stays_out_of_the_network_log() {
    let (_server, app, origin) = launch();
    let tab = filled(&app, &origin);
    app.json(&["click", "css:#send", "--tab", &tab]);
    app.wait_text(&tab, "sent");
    let log = app.json(&["network", "log", "--tab", &tab]);
    let entries = log["entries"].as_array().cloned().unwrap_or_default();
    let sent: Vec<&Value> = entries.iter().filter(|entry| entry["url"].as_str().is_some_and(|url| url.contains("/api/"))).collect();
    assert_eq!(sent.len(), 4, "{log}");
    assert_hidden("the log", &log.to_string());
    for entry in sent {
        let id = entry["id"].as_str().expect("request id");
        assert_hidden("a request", &app.json(&["network", "get", id]).to_string());
    }
}

#[test]
fn a_password_in_an_address_stays_out_of_tabs_and_events() {
    let (_server, app, origin) = launch();
    let tab = filled(&app, &origin);
    app.json(&["click", "css:#go", "--tab", &tab]);
    app.wait_text(&tab, "finished");
    for words in [&["tabs", "list"][..], &["events", "read"], &["page", "info", "--tab", &tab], &["network", "log", "--tab", &tab]] {
        let read = app.json(words).to_string();
        assert!(read.contains("/done"), "{words:?}: {read}");
        assert_hidden(&words.join(" "), &read);
    }
}

#[test]
fn a_watcher_never_reports_a_filled_password() {
    let (_server, app, origin) = launch();
    let tab = filled(&app, &origin);
    app.json(&["watch", "create", "--tab", &tab, "--selector", "[name=secret]", "--every", "1s"]);
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_hidden("the watcher", &app.json(&["watch", "list"]).to_string());
}

#[cfg(target_os = "linux")]
#[test]
fn a_filled_page_stays_closed_to_scripts_after_a_certificate_page() {
    let (_server, app, origin) = launch();
    let tab = filled(&app, &origin);
    let read = ["evaluate", "document.querySelector('[name=secret]').value.length", "--tab", &tab];
    let refused = |when: &str| {
        let run = app.cli(&read);
        assert!(!run.ok() && run.stderr.contains("filled secret"), "{when}: {} {}", run.stdout, run.stderr);
    };
    refused("at first");
    let site = secure::SelfSigned::start();
    assert!(!app.cli(&["navigate", &site.url(), "--tab", &tab]).ok());
    std::thread::sleep(std::time::Duration::from_secs(2));
    app.json(&["history", "nav", "back", "--tab", &tab]);
    app.wait_text(&tab, "ready");
    refused("after the certificate page");
}
