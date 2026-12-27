mod browse;
mod page;
mod support;

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use browse::eventually;
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use orbweave_net::ipc::IpcStream;
use page::{App, EMAIL, PASSWORD, Pages};
use serde_json::{Value, json};

const LATE: Duration = Duration::from_secs(5);
const NUMBER: &str = "4242424242424242";
const SECRET_FIELD: &str = "(document.querySelector('[name=password]') || document.querySelector('[name=number]'))";

fn launch(pages: &Pages) -> App {
    let login = |id: &str| json!({ "id": id, "origin": pages.origin(), "username": EMAIL });
    let card = |id: &str| json!({ "id": id, "name": "Ada Lovelace", "last4": "4242", "exp_month": 8, "exp_year": 2031 });
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": { "vault": [login("acme"), login("spare")], "cards": [card("blue"), card("green")] }
    });
    let vault = json!({
        "acme:password": PASSWORD, "spare:password": PASSWORD, "blue:card_number": NUMBER, "green:card_number": NUMBER
    });
    App::launch_late(settings, vault, LATE)
}

struct Sent(BufReader<IpcStream>);

impl Sent {
    fn answer(self) -> Result<Value, Value> {
        let mut replies = self.0.lines().map_while(Result::ok).filter_map(|line| serde_json::from_str::<Value>(&line).ok());
        let reply = replies.find(|reply| reply["id"] == json!(1)).ok_or(json!("the browser closed the connection"))?;
        reply["result"].get("ok").cloned().ok_or(reply)
    }
}

fn send(app: &App, agent: Option<&str>, id: &str, args: Value) -> Sent {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let hello = match agent {
        Some(agent) => json!({ "client": "cli", "human": false, "agent": agent }),
        None => json!({ "client": "cli", "human": true }),
    };
    let mut connection = Connection::open(&endpoint, &hello).expect("connect to the browser");
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": RUN, "params": { "id": id, "args": args } });
    connection.send(&call).expect("send the call");
    Sent(connection.into_stream().1)
}

fn person(app: &App, id: &str, args: Value) -> Value {
    send(app, None, id, args).answer().unwrap_or_else(|error| panic!("{id} failed: {error}"))
}

fn agent(app: &App, name: &str, id: &str, args: Value) -> Value {
    send(app, Some(name), id, args).answer().unwrap_or_else(|error| panic!("{id} failed: {error}"))
}

fn eval(app: &App, tab: &str, js: &str) -> Value {
    person(app, "evaluate", json!({ "tab": tab, "js": js }))["value"].clone()
}

fn open(app: &App, url: &str) -> String {
    let tab = person(app, "tab.open", json!({ "url": url, "background": false }))["tab"].as_str().expect("tab id").to_owned();
    eventually("the form to load", || (eval(app, &tab, "document.querySelector('form') !== null") == json!(true)).then_some(()));
    tab
}

fn choose(app: &App, tab: &str, ask: &str) {
    let js = format!(
        "const found = await __orbweave.run({{ op: 'eval', args: {{}} }}, async () => [{SECRET_FIELD}]); \
         const ref = found.value[0].ref; \
         window.webkit.messageHandlers.agent.postMessage(JSON.stringify(Object.assign({{ ow: 'env', k: 'autofill', ask: 'fill', document: __orbweave.document }}, {ask}))); \
         return true;"
    );
    eval(app, tab, &js);
}

fn choose_login(app: &App, tab: &str, id: &str) {
    choose(app, tab, &format!("{{ id: {id:?}, fields: {{ password: ref }} }}"));
}

fn choose_card(app: &App, tab: &str, id: &str) {
    choose(app, tab, &format!("{{ form: 'card', id: {id:?}, fields: [[ref, 'cc-number']] }}"));
}

fn filled(app: &App, tab: &str) -> bool {
    eval(app, tab, &format!("{SECRET_FIELD}.value.length > 0")) == json!(true)
}

struct Asked {
    login: String,
    card: String,
}

fn ask_and_change<T>(app: &App, pages: &Pages, change: impl FnOnce(&Asked) -> T) -> Asked {
    let asked = Asked { login: open(app, &pages.url("/login")), card: open(app, &pages.url("/checkout")) };
    let untouched = open(app, &pages.url("/login"));
    choose_login(app, &asked.login, "acme");
    choose_card(app, &asked.card, "blue");
    choose_login(app, &untouched, "spare");
    let changing = change(&asked);
    eventually("the login that nothing happened to", || filled(app, &untouched).then_some(()));
    drop(changing);
    asked
}

#[test]
fn a_tab_that_went_to_another_site_is_not_filled() {
    let (pages, other) = (Pages::start(), Pages::start());
    let app = launch(&pages);
    let asked = ask_and_change(&app, &pages, |asked| {
        person(&app, "navigate", json!({ "tab": asked.login, "url": other.url("/login"), "snapshot": false }));
        person(&app, "navigate", json!({ "tab": asked.card, "url": other.url("/checkout"), "snapshot": false }));
    });
    assert!(!filled(&app, &asked.login) && !filled(&app, &asked.card));
}

#[test]
fn a_closed_tab_leaves_the_login_and_the_card_unused() {
    let pages = Pages::start();
    let app = launch(&pages);
    ask_and_change(&app, &pages, |asked| {
        person(&app, "tab.close", json!({ "tabs": [asked.login, asked.card] }));
    });
    eventually("the settings to be written", || {
        let settings = std::fs::read_to_string(app.data_dir().join("settings.json")).unwrap_or_default();
        let settings: Value = serde_json::from_str(&settings).unwrap_or_default();
        let used = |list: &str, at: usize| settings["page"][list][at]["last_used_ms"].is_i64();
        used("vault", 1).then(|| assert!(!used("vault", 0) && !used("cards", 0), "{settings}"))
    });
}

#[test]
fn a_login_and_a_card_that_are_being_deleted_are_not_filled() {
    let pages = Pages::start();
    let app = launch(&pages);
    let asked = ask_and_change(&app, &pages, |_| {
        [send(&app, None, "card.remove", json!({ "id": "blue" })), send(&app, None, "vault.remove", json!({ "id": "acme" }))]
    });
    assert!(!filled(&app, &asked.login), "the login was deleted before the keyring answered");
    assert!(!filled(&app, &asked.card), "the card was deleted before the keyring answered");
}

#[test]
fn turning_filling_off_stops_what_was_asked_before() {
    let pages = Pages::start();
    let app = launch(&pages);
    let asked = Asked { login: open(&app, &pages.url("/login")), card: open(&app, &pages.url("/checkout")) };
    choose_login(&app, &asked.login, "acme");
    choose_card(&app, &asked.card, "blue");
    person(&app, "settings.set", json!({ "key": "page.autofill_passwords", "value": false }));
    person(&app, "settings.set", json!({ "key": "page.autofill_cards", "value": false }));
    person(&app, "vault.reveal", json!({ "id": "spare" }));
    assert!(!filled(&app, &asked.login) && !filled(&app, &asked.card));
}

struct Working {
    login: String,
    card: String,
    calls: [Sent; 2],
}

fn agent_fills(app: &App, pages: &Pages) -> Working {
    let open = |path: &str| {
        let opened = agent(app, "helper", "tab.open", json!({ "url": pages.url(path) }));
        opened["tab"].as_str().expect("tab id").to_owned()
    };
    let (login, card) = (open("/login"), open("/checkout"));
    let password = json!({ "tab": login, "target": "css:[name=password]", "value": "vault:acme/password" });
    let number = json!({ "tab": card, "target": "css:[name=number]", "id": "blue" });
    let calls = [send(app, Some("helper"), "fill", password), send(app, Some("helper"), "card.fill", number)];
    for tab in [&login, &card] {
        eventually("the agent to ask for the secret", || {
            (eval(app, tab, "typeof __orbweave !== 'undefined'") == json!(true)).then_some(())
        });
    }
    Working { login, card, calls }
}

fn nothing_filled(app: &App, working: Working) {
    person(app, "vault.reveal", json!({ "id": "spare" }));
    for call in working.calls {
        let answer = call.answer();
        assert!(answer.is_err(), "{answer:?}");
    }
    assert!(!filled(app, &working.login), "the password was filled");
    assert!(!filled(app, &working.card), "the card was filled");
}

#[test]
fn a_stopped_agent_gets_nothing_filled_when_the_keyring_answers() {
    let pages = Pages::start();
    let app = launch(&pages);
    let working = agent_fills(&app, &pages);
    person(&app, "agents.stop", json!({ "id": "helper" }));
    person(&app, "agents.resume", json!({ "id": "helper" }));
    nothing_filled(&app, working);
}

#[test]
fn a_tab_handed_to_another_agent_is_not_filled_for_the_first() {
    let pages = Pages::start();
    let app = launch(&pages);
    agent(&app, "second", "tabs.list", json!({}));
    let working = agent_fills(&app, &pages);
    for tab in [&working.login, &working.card] {
        agent(&app, "helper", "tab.transfer", json!({ "tab": tab, "toAgent": "second" }));
    }
    nothing_filled(&app, working);
}

#[test]
fn an_agent_does_not_fill_what_is_being_deleted() {
    let pages = Pages::start();
    let app = launch(&pages);
    let working = agent_fills(&app, &pages);
    let _card = send(&app, None, "card.remove", json!({ "id": "blue" }));
    let _login = send(&app, None, "vault.remove", json!({ "id": "acme" }));
    nothing_filled(&app, working);
}

#[test]
fn a_deleted_login_answers_no_http_challenge() {
    let pages = Pages::start();
    let app = launch(&pages);
    let tab = agent(&app, "helper", "tab.open", json!({ "url": pages.url("/login") }))["tab"].as_str().expect("tab id").to_owned();
    agent(&app, "helper", "http.auth", json!({ "tab": tab, "credential": "acme" }));
    let staff = json!({ "tab": tab, "url": pages.url("/staff"), "snapshot": false });
    let visit = send(&app, Some("helper"), "navigate", staff);
    eventually("the page to ask for a password", || (pages.challenged.load(Ordering::SeqCst) == 1).then_some(()));
    std::thread::sleep(Duration::from_millis(500));
    let _login = send(&app, None, "vault.remove", json!({ "id": "acme" }));
    let answer = visit.answer();
    eventually("the locked page", || (eval(&app, &tab, "document.title") == json!("Locked")).then_some(()));
    assert_eq!(pages.signed.load(Ordering::SeqCst), 0, "no request carries a login: {answer:?}");
}

#[test]
fn every_change_that_waits_is_kept_when_the_browser_quits() {
    let mut app = App::launch_late(page::default_settings(), json!({}), LATE);
    let login = |name: &str| json!({ "origin": "example.com", "username": name, "password": PASSWORD });
    let card = json!({ "cardNumber": NUMBER, "name": "Ada Lovelace", "expiry": "08/2031" });
    let waiting =
        [send(&app, None, "vault.save", login("ada")), send(&app, None, "vault.save", login("grace")), send(&app, None, "card.save", card)];
    person(&app, "tabs.list", json!({}));
    person(&app, "app.quit", json!({}));
    app.ends();
    drop(waiting);
    let read = |path: PathBuf| serde_json::from_slice::<Value>(&std::fs::read(path).unwrap_or_default()).unwrap_or_default();
    let (settings, vault) = (read(app.data_dir().join("settings.json")), read(app.file("vault.json")));
    let logins = settings["page"]["vault"].as_array().cloned().unwrap_or_default();
    let mut names: Vec<&str> = logins.iter().filter_map(|entry| entry["username"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["ada", "grace"], "{settings}");
    for entry in &logins {
        assert_eq!(vault[format!("{}:password", entry["id"].as_str().expect("an id"))], json!(PASSWORD));
    }
    let card = settings["page"]["cards"][0]["id"].as_str().expect("the card");
    assert_eq!(vault[format!("{card}:card_number")], json!(NUMBER));
}
