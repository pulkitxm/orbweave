mod browse;
mod page;
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use browse::eventually;
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use page::{App, Pages};
use serde_json::{Value, json};

const NUMBER: &str = "4242424242424242";
const TYPED: &str = "4242 4242 4242 4242";
const SETTLE: Duration = Duration::from_millis(700);
const STREET: &str = "12 Example Street\nFlat 3";
const ADDRESS: &[(&str, &str)] = &[
    ("name", "name"),
    ("email", "email"),
    ("street", "street-address"),
    ("city", "address-level2"),
    ("country", "country"),
    ("tel", "tel"),
];
const CARD: &[(&str, &str)] = &[("owner", "cc-name"), ("number", "cc-number"), ("month", "cc-exp-month"), ("expiry", "cc-exp")];

fn launch(addresses: bool, cards: bool) -> App {
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": {
            "autofill_passwords": false,
            "autofill_addresses": addresses,
            "autofill_cards": cards,
            "profiles": { "home": {
                "given-name": "Ada", "family-name": "Lovelace", "email": "ada@example.com", "street-address": STREET,
                "address-level2": "London", "country": "GB", "tel": "555 0100"
            } }
        }
    });
    App::launch_with(settings, Some(json!({})))
}

fn call(app: &App, human: bool, id: &str, args: Value) -> Result<Value, Value> {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let hello =
        if human { json!({ "client": "cli", "human": true }) } else { json!({ "client": "cli", "human": false, "agent": "helper" }) };
    let mut connection = Connection::open(&endpoint, &hello).expect("connect to the browser");
    let reply = connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"));
    reply.get("ok").cloned().ok_or_else(|| reply.get("error").cloned().unwrap_or(reply))
}

fn person(app: &App, id: &str, args: Value) -> Value {
    call(app, true, id, args).unwrap_or_else(|error| panic!("{id} failed: {error}"))
}

fn eval(app: &App, tab: &str, js: &str) -> Value {
    person(app, "evaluate", json!({ "tab": tab, "js": js }))["value"].clone()
}

fn open(app: &App, url: &str) -> String {
    let tab = person(app, "tab.open", json!({ "url": url, "background": false }))["tab"].as_str().expect("tab id").to_owned();
    eventually("the form to load", || (eval(app, &tab, "document.querySelector('form') !== null") == json!(true)).then_some(()));
    tab
}

fn installed(app: &App, tab: &str) -> Value {
    eval(app, tab, "Object.getOwnPropertyNames(window).some((name) => name.endsWith(':autofill'))")
}

fn choose(app: &App, tab: &str, form: &str, id: &str, fields: &[(&str, &str)], document: &str) {
    let (names, kinds): (Vec<&str>, Vec<&str>) = fields.iter().copied().unzip();
    let js = format!(
        "const kinds = {}; \
         const found = await __orbweave.run({{ op: 'eval', args: {{}} }}, async () => {}.map((name) => document.querySelector(`[name=${{name}}]`))); \
         const fields = found.value.map((item, at) => [item.ref, kinds[at]]); \
         window.webkit.messageHandlers.agent.postMessage(JSON.stringify({{ ow: 'env', k: 'autofill', ask: 'fill', form: {form:?}, id: {id:?}, fields, document: {document} }})); \
         return true;",
        json!(kinds),
        json!(names),
    );
    eval(app, tab, &js);
}

const DOCUMENT: &str = "__orbweave.document";

fn values(app: &App, tab: &str, names: &[&str]) -> Value {
    eval(app, tab, &format!("{}.map((name) => document.querySelector(`[name=${{name}}]`).value)", json!(names)))
}

fn number_filled(app: &App, tab: &str) -> bool {
    eval(app, tab, "document.querySelector('[name=number]').value.replaceAll(' ', '') === '4242'.repeat(4)") == json!(true)
}

fn save_card(app: &App) -> String {
    let saved = person(app, "card.save", json!({ "cardNumber": TYPED, "name": "Ada Lovelace", "expiry": "08/2031" }));
    assert_eq!((&saved["status"], &saved["last4"]), (&json!("added"), &json!("4242")), "{saved}");
    saved["id"].as_str().expect("card id").to_owned()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().flat_map(|entry| if entry.path().is_dir() { files(&entry.path()) } else { vec![entry.path()] }).collect()
}

fn holding_the_number(dir: &Path) -> Vec<PathBuf> {
    let holds = |bytes: &[u8]| [NUMBER, TYPED].iter().any(|text| bytes.windows(text.len()).any(|part| part == text.as_bytes()));
    files(dir).into_iter().filter(|path| std::fs::read(path).is_ok_and(|bytes| holds(&bytes))).collect()
}

#[test]
fn an_address_fills_visible_empty_fields_and_never_submits() {
    let pages = Pages::start();
    let app = launch(true, true);
    let tab = open(&app, &pages.url("/checkout"));
    assert_eq!(installed(&app, &tab), json!(true));
    eval(&app, &tab, "document.querySelector('[name=city]').value = 'Paris'; return true;");
    choose(&app, &tab, "address", "home", ADDRESS, DOCUMENT);
    let names = ["name", "email", "street", "city", "country", "tel"];
    let wanted = json!(["Ada Lovelace", "ada@example.com", STREET, "Paris", "GB", ""]);
    eventually("the address to be filled", || (values(&app, &tab, &names) == wanted).then_some(()));
    assert_eq!(eval(&app, &tab, "location.pathname"), json!("/checkout"));
}

#[test]
fn a_card_is_filled_from_the_keychain_and_its_number_stays_there() {
    let pages = Pages::start();
    let app = launch(true, true);
    let trace = app.file("trace.html");
    person(&app, "trace.start", json!({ "path": trace, "screenshots": "off" }));
    let id = save_card(&app);
    let tab = open(&app, &pages.url("/checkout"));
    choose(&app, &tab, "card", &id, CARD, DOCUMENT);
    eventually("the card to be filled", || number_filled(&app, &tab).then_some(()));
    eventually("the expiry to be filled", || {
        (values(&app, &tab, &["owner", "month", "expiry", "code"]) == json!(["Ada Lovelace", "08", "08/31", ""])).then_some(())
    });
    assert!(!values(&app, &tab, &["number"]).to_string().contains("4242"), "the number is masked in results");
    assert_eq!(eval(&app, &tab, "location.pathname"), json!("/checkout"));
    assert_eq!(person(&app, "card.reveal", json!({ "id": id })), json!({ "number": NUMBER }));
    person(&app, "trace.stop", json!({}));
    let settings = app.data_dir().join("settings.json");
    eventually("the card in settings.json", || std::fs::read_to_string(&settings).is_ok_and(|text| text.contains(&id)).then_some(()));
    assert_eq!(holding_the_number(app.data_dir()), Vec::<PathBuf>::new());
    assert_eq!(holding_the_number(app.files.path()), [app.file("vault.json")]);
    person(&app, "card.remove", json!({ "id": id }));
    assert_eq!(holding_the_number(app.files.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_filled_number_never_reaches_a_recording_or_the_network_log() {
    let pages = Pages::start();
    let app = launch(true, true);
    let id = save_card(&app);
    let tab = open(&app, &pages.url("/checkout"));
    person(&app, "macro.record.start", json!({ "name": "pay", "tab": tab }));
    person(&app, "network.capture", json!({ "tab": tab, "bodies": true }));
    choose(&app, &tab, "card", &id, CARD, DOCUMENT);
    eventually("the card to be filled", || number_filled(&app, &tab).then_some(()));
    let sent = "const card = document.querySelector('[name=number]').value; \
         await fetch('/done?card=' + encodeURIComponent(card), { method: 'POST', body: JSON.stringify({ card }) }).catch(() => null); \
         console.log(card); return true;";
    person(&app, "evaluate", json!({ "tab": tab, "js": sent, "world": "page" }));
    eventually("the request in the network log", || {
        let listed = person(&app, "network.log", json!({ "tab": tab })).to_string();
        listed.contains("/done").then_some(())
    });
    let recorded = person(&app, "macro.record.stop", json!({})).to_string();
    assert!(!recorded.contains(NUMBER) && !recorded.contains(TYPED), "{recorded}");
    for command in ["network.log", "console.read"] {
        let listed = person(&app, command, json!({ "tab": tab })).to_string();
        assert!(!listed.contains(NUMBER) && !listed.contains(TYPED), "{command}: {listed}");
    }
    assert_eq!(holding_the_number(app.data_dir()), Vec::<PathBuf>::new());
}

#[test]
fn agents_fill_a_card_but_never_see_save_or_remove_one() {
    let pages = Pages::start();
    let app = launch(true, true);
    let id = save_card(&app);
    let refused = [
        ("card.reveal", json!({ "id": id })),
        ("card.remove", json!({ "id": id })),
        ("card.save", json!({ "cardNumber": NUMBER, "expiry": "08/2031" })),
    ];
    for (command, args) in refused {
        let error = call(&app, false, command, args).expect_err("agents are refused");
        assert_eq!(error["code"], json!("denied_by_policy"), "{command}: {error}");
        assert!(!error.to_string().contains(NUMBER), "{command}: {error}");
    }
    let listed = call(&app, false, "cards.list", json!({})).expect("agents may list cards");
    assert_eq!(listed["cards"], json!([{ "id": id, "name": "Ada Lovelace", "last4": "4242", "expiry": "08/2031" }]));
    let opened = call(&app, false, "tab.open", json!({ "url": pages.url("/checkout") })).expect("agents open tabs");
    let tab = opened["tab"].as_str().expect("tab id").to_owned();
    eventually("the form to load", || (eval(&app, &tab, "document.querySelector('form') !== null") == json!(true)).then_some(()));
    let filled =
        call(&app, false, "card.fill", json!({ "tab": tab, "target": "css:[name=number]", "id": id })).expect("the card is filled");
    assert!(!filled.to_string().contains(NUMBER) && !filled.to_string().contains(TYPED), "{filled}");
    assert!(number_filled(&app, &tab));
    let read = call(&app, false, "evaluate", json!({ "tab": tab, "js": "document.querySelector('[name=number]').value" }))
        .expect_err("no scripts beside a card number");
    assert_eq!(read["code"], json!("denied_by_policy"), "{read}");
    assert_eq!(holding_the_number(app.data_dir()), Vec::<PathBuf>::new());
}

#[test]
fn stale_unknown_and_agent_tab_choices_are_refused() {
    let pages = Pages::start();
    let app = launch(true, true);
    let id = save_card(&app);
    let tab = open(&app, &pages.url("/checkout"));
    choose(&app, &tab, "address", "home", ADDRESS, "'1'");
    choose(&app, &tab, "address", "nowhere", ADDRESS, DOCUMENT);
    choose(&app, &tab, "card", &id, &[("number", "cc-number"), ("code", "cc-csc")], DOCUMENT);
    let agent = app.open(&pages.url("/checkout"));
    eventually("the form to load", || (eval(&app, &agent, "document.querySelector('form') !== null") == json!(true)).then_some(()));
    assert_eq!(installed(&app, &agent), json!(false));
    choose(&app, &agent, "address", "home", ADDRESS, DOCUMENT);
    choose(&app, &agent, "card", &id, CARD, DOCUMENT);
    std::thread::sleep(SETTLE);
    for tab in [&tab, &agent] {
        assert_eq!(values(&app, tab, &["name", "email", "number", "code"]), json!(["", "", "", ""]), "{tab}");
    }
}

#[test]
fn each_switch_turns_off_its_own_form() {
    let pages = Pages::start();
    let app = launch(true, false);
    let id = save_card(&app);
    let tab = open(&app, &pages.url("/checkout"));
    choose(&app, &tab, "card", &id, CARD, DOCUMENT);
    choose(&app, &tab, "address", "home", ADDRESS, DOCUMENT);
    eventually("the address to be filled", || (values(&app, &tab, &["email"]) == json!(["ada@example.com"])).then_some(()));
    std::thread::sleep(SETTLE);
    assert_eq!(values(&app, &tab, &["number"]), json!([""]));
    drop(app);
    let app = launch(false, false);
    let tab = open(&app, &pages.url("/checkout"));
    assert_eq!(installed(&app, &tab), json!(false));
}
