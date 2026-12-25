#![cfg(unix)]

mod page;
mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use page::{App, EMAIL, PASSWORD, TOTP_SECRET, default_settings};
use serde_json::{Value, json};

const CHANGED: &str = "a-brand-new-battery";

fn call(app: &App, hello: Value, id: &str, args: Value) -> Result<Value, Value> {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let mut connection = Connection::open(&endpoint, &hello).expect("connect to the browser");
    let reply = connection.request(RUN, json!({ "id": id, "args": args })).expect("a reply");
    reply.get("ok").cloned().ok_or_else(|| reply["error"].clone())
}

fn person(app: &App, id: &str, args: Value) -> Result<Value, Value> {
    call(app, json!({ "client": "cli", "human": true }), id, args)
}

fn agent(app: &App, id: &str, args: Value) -> Result<Value, Value> {
    call(app, json!({ "client": "cli", "human": false, "agent": "helper" }), id, args)
}

fn launch() -> App {
    App::launch_with(default_settings(), Some(json!({})))
}

fn secrets(app: &App) -> Value {
    serde_json::from_slice(&std::fs::read(app.file("vault.json")).expect("the test vault")).expect("the test vault is JSON")
}

fn login(origin: &str, username: &str, password: &str) -> Value {
    json!({ "origin": origin, "username": username, "password": password })
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found.extend(files(&entry.path())),
            Ok(kind) if kind.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
    found
}

fn holding(dir: &Path, secret: &str) -> Vec<PathBuf> {
    let holds = |path: &PathBuf| std::fs::read(path).is_ok_and(|bytes| bytes.windows(secret.len()).any(|part| part == secret.as_bytes()));
    files(dir).into_iter().filter(holds).collect()
}

#[test]
fn a_login_is_added_updated_and_left_unchanged() {
    let app = launch();
    let added = person(&app, "vault.save", login("Example.com/login", EMAIL, PASSWORD)).expect("save");
    assert_eq!(added["status"], json!("added"), "{added}");
    assert_eq!(added["origin"], json!("https://example.com"));
    let id = added["id"].as_str().expect("id").to_owned();
    let account = format!("{id}:password");
    assert_eq!(secrets(&app)[&account], json!(PASSWORD));

    let same = person(&app, "vault.save", login("https://example.com", EMAIL, PASSWORD)).expect("save again");
    assert_eq!((&same["status"], &same["id"]), (&json!("unchanged"), &json!(id)));
    let updated = person(&app, "vault.save", login("example.com", EMAIL, CHANGED)).expect("change the password");
    assert_eq!((&updated["status"], &updated["id"]), (&json!("updated"), &json!(id)));
    assert_eq!(secrets(&app)[&account], json!(CHANGED));
    assert_eq!(person(&app, "vault.reveal", json!({ "id": id })), Ok(json!({ "password": CHANGED })));

    let other = person(&app, "vault.save", login("example.com", "grace", PASSWORD)).expect("save another user");
    assert_eq!(other["status"], json!("added"));
    assert_ne!(other["id"], json!(id));
    let mut coded = login("example.com", EMAIL, CHANGED);
    coded["totp"] = json!(TOTP_SECRET);
    assert_eq!(person(&app, "vault.save", coded).expect("add a code")["status"], json!("updated"));

    let listed = person(&app, "vault.list", json!({})).expect("list");
    let entries = listed["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 2, "{listed}");
    assert!(entries.iter().any(|entry| entry["id"] == json!(id) && entry["totp"] == json!(true)), "{listed}");

    for refused in [login("file:///etc", EMAIL, PASSWORD), login("example.com", EMAIL, "")] {
        let error = person(&app, "vault.save", refused).expect_err("a login needs a site and a password");
        assert_eq!(error["code"], json!("not_actionable"), "{error}");
        assert!(!error.to_string().contains(PASSWORD), "{error}");
    }
}

#[test]
fn removing_a_login_deletes_its_secrets() {
    let app = launch();
    let mut coded = login("example.com", EMAIL, PASSWORD);
    coded["totp"] = json!(TOTP_SECRET);
    let gone = person(&app, "vault.save", coded).expect("save")["id"].clone();
    let kept = person(&app, "vault.save", login("shop.test", EMAIL, CHANGED)).expect("save")["id"].clone();
    assert_eq!(secrets(&app).as_object().map(|all| all.len()), Some(3));

    let removed = person(&app, "vault.remove", json!({ "id": gone })).expect("remove");
    assert_eq!(removed, json!({ "id": gone, "origin": "https://example.com", "username": EMAIL }));
    assert_eq!(secrets(&app), json!({ format!("{}:password", kept.as_str().expect("id")): CHANGED }));
    let listed = person(&app, "vault.list", json!({})).expect("list");
    assert_eq!(listed["entries"].as_array().map(Vec::len), Some(1), "{listed}");
    for id in ["vault.remove", "vault.reveal"] {
        assert_eq!(person(&app, id, json!({ "id": gone })).expect_err("the login is gone")["code"], json!("not_found"));
    }
}

#[test]
fn agents_may_save_but_never_see_or_remove_a_login() {
    let app = launch();
    let id = person(&app, "vault.save", login("example.com", EMAIL, PASSWORD)).expect("save")["id"].clone();
    for command in ["vault.reveal", "vault.remove"] {
        let error = agent(&app, command, json!({ "id": id })).expect_err("agents are refused");
        assert_eq!(error["code"], json!("denied_by_policy"), "{error}");
        assert!(!error.to_string().contains(PASSWORD), "{error}");
    }
    let run = app.cli(&["vault", "reveal", id.as_str().expect("id")]);
    assert!(!run.ok(), "a command without a terminal is an agent");
    assert!(!format!("{}{}", run.stdout, run.stderr).contains(PASSWORD));
    assert_eq!(person(&app, "vault.reveal", json!({ "id": id })), Ok(json!({ "password": PASSWORD })));

    let saved = agent(&app, "vault.save", login("shop.test", "helper", CHANGED)).expect("agents may save");
    assert_eq!(saved["status"], json!("added"));
    assert!(!saved.to_string().contains(CHANGED), "{saved}");
}

#[test]
fn passwords_stay_out_of_settings_the_audit_log_and_traces() {
    let app = launch();
    let trace = app.file("trace.html");
    person(&app, "trace.start", json!({ "path": trace, "screenshots": "off" })).expect("start a trace");
    let id = person(&app, "vault.save", login("example.com", EMAIL, PASSWORD)).expect("save")["id"].clone();
    let shown = person(&app, "vault.reveal", json!({ "id": id })).expect("reveal");
    person(&app, "clipboard.copy", json!({ "text": shown["password"] })).expect("copy");
    person(&app, "trace.stop", json!({})).expect("stop the trace");
    agent(&app, "vault.save", login("shop.test", "helper", CHANGED)).expect("agents may save");
    agent(&app, "vault.reveal", json!({ "id": id })).expect_err("agents are refused");

    let settings = app.data_dir().join("settings.json");
    wait_until("both logins in settings.json", || {
        std::fs::read_to_string(&settings).is_ok_and(|text| text.contains("https://example.com") && text.contains("https://shop.test"))
    });
    let audit: String =
        files(&app.data_dir().join("audit")).iter().map(|path| std::fs::read_to_string(path).expect("the audit log")).collect();
    assert!(audit.contains("vault_save") && audit.contains("vault_reveal"), "{audit}");
    assert!(std::fs::read_to_string(&trace).expect("the trace").contains("vault.reveal"));
    for secret in [PASSWORD, CHANGED] {
        assert_eq!(holding(app.data_dir(), secret), Vec::<PathBuf>::new());
        assert_eq!(holding(app.files.path(), secret), [app.file("vault.json")]);
    }
}
