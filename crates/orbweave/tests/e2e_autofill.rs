mod browse;
mod page;
mod support;

use std::time::Duration;

use browse::eventually;
use orbweave::client::Connection;
use orbweave::server::RUN;
use orbweave_net::endpoint::RunDir;
use page::{App, EMAIL, PASSWORD, Pages, TOTP_SECRET};
use serde_json::{Value, json};

const SETTLE: Duration = Duration::from_millis(700);
const FOCUS_NEEDS_A_WINDOW_IN_USE: bool = cfg!(windows);
const EMAIL_FIELD: &str = "document.querySelector('input[name=email]')";
const PASSWORD_FIELD: &str = "document.querySelector('input[name=password]')";
const CODE_FIELD: &str = "document.querySelector('input[name=code]')";

fn launch(pages: &Pages, autofill: bool) -> App {
    let settings = json!({
        "agents": { "confirm_sensitive": false },
        "page": {
            "autofill_passwords": autofill,
            "autofill_addresses": autofill,
            "autofill_cards": autofill,
            "vault": [
                { "id": "acme", "origin": pages.origin(), "username": EMAIL, "totp": true },
                { "id": "secure", "origin": pages.origin().replace("http://", "https://"), "username": "secure@example.com" },
                { "id": "elsewhere", "origin": "http://127.0.0.1:1", "username": "elsewhere@example.com", "totp": true }
            ]
        }
    });
    let seed = json!({
        "acme:password": PASSWORD, "acme:totp": TOTP_SECRET,
        "secure:password": "secure-secret", "elsewhere:password": "elsewhere-secret", "elsewhere:totp": TOTP_SECRET
    });
    App::launch_with(settings, Some(seed))
}

fn person(app: &App, id: &str, args: Value) -> Value {
    let endpoint = RunDir::new(app.data_dir().join("run")).live_endpoint().ok().flatten().expect("the browser is running");
    let mut connection = Connection::open(&endpoint, &json!({ "client": "cli", "human": true })).expect("connect to the browser");
    let reply = connection.request(RUN, json!({ "id": id, "args": args })).unwrap_or_else(|error| panic!("{id} failed to send: {error}"));
    reply.get("ok").cloned().unwrap_or_else(|| panic!("{id} failed: {reply}"))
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

fn send_fill(id: &str, fields: &[(&str, &str)], document: &str) -> String {
    let names: Vec<String> = fields.iter().map(|(name, _)| format!("{name:?}")).collect();
    let elements: Vec<&str> = fields.iter().map(|(_, element)| *element).collect();
    format!(
        "const names = [{}]; \
         const found = await __orbweave.run({{ op: 'eval', args: {{}} }}, async () => [{}]); \
         const fields = {{}}; \
         names.forEach((name, at) => {{ const item = found.value[at]; fields[name] = Array.isArray(item) ? item.map((one) => one.ref) : item.ref; }}); \
         window.webkit.messageHandlers.agent.postMessage(JSON.stringify({{ ow: 'env', k: 'autofill', ask: 'fill', id: {id:?}, fields, document: {document} }})); \
         return true;",
        names.join(", "),
        elements.join(", ")
    )
}

fn login_fill(id: &str) -> String {
    send_fill(id, &[("username", EMAIL_FIELD), ("password", PASSWORD_FIELD)], "__orbweave.document")
}

fn form_values(app: &App, tab: &str) -> Value {
    eval(app, tab, &format!("[{EMAIL_FIELD}.value, {PASSWORD_FIELD}.value.length, location.pathname]"))
}

fn last_used(app: &App, id: &str) -> Value {
    let listed = person(app, "vault.list", json!({}));
    let entries = listed["entries"].as_array().cloned().unwrap_or_default();
    entries.into_iter().find(|entry| entry["id"] == json!(id)).unwrap_or_default()["lastUsedMs"].clone()
}

#[test]
fn a_choice_fills_the_form_without_submitting_it() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let tab = open(&app, &pages.url("/login"));
    assert_eq!(installed(&app, &tab), json!(true));
    assert_eq!(last_used(&app, "acme"), Value::Null);
    eval(
        &app,
        &tab,
        "document.documentElement.dataset.seen = ''; \
         for (const type of ['input', 'change', 'submit']) document.addEventListener(type, (event) => { document.documentElement.dataset.seen += type + ':' + event.target.name + ' '; }, true); \
         return true;",
    );
    eval(&app, &tab, &login_fill("acme"));
    eventually("the login to be marked as used", || last_used(&app, "acme").is_i64().then_some(()));
    assert_eq!(form_values(&app, &tab), json!([EMAIL, PASSWORD.len(), "/login"]));
    assert_eq!(
        eval(&app, &tab, "document.documentElement.dataset.seen.trim()"),
        json!("input:email change:email input:password change:password")
    );
    assert!(!eval(&app, &tab, &format!("{PASSWORD_FIELD}.value")).to_string().contains(PASSWORD), "the password is masked in results");
    let settings = std::fs::read_to_string(app.data_dir().join("settings.json")).unwrap_or_default();
    assert!(!settings.contains(PASSWORD));
}

#[test]
fn a_one_time_code_is_filled_from_the_vault() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let tab = open(&app, &pages.url("/otp"));
    let code = format!("[{CODE_FIELD}]");
    eval(&app, &tab, &send_fill("elsewhere", &[("code", &code)], "__orbweave.document"));
    std::thread::sleep(SETTLE);
    assert_eq!(eval(&app, &tab, &format!("{CODE_FIELD}.value.length")), json!(0));
    eval(&app, &tab, &send_fill("acme", &[("code", &code)], "__orbweave.document"));
    eventually("the code to be filled", || {
        (eval(&app, &tab, &format!("/^[0-9]{{6}}$/.test({CODE_FIELD}.value)")) == json!(true)).then_some(())
    });
}

#[test]
fn logins_of_other_sites_and_stale_choices_are_refused() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let tab = open(&app, &pages.url("/login"));
    for id in ["secure", "elsewhere", "missing"] {
        eval(&app, &tab, &login_fill(id));
    }
    eval(&app, &tab, &send_fill("acme", &[("password", PASSWORD_FIELD)], "'1'"));
    std::thread::sleep(SETTLE);
    assert_eq!(form_values(&app, &tab), json!(["", 0, "/login"]));
    for id in ["acme", "secure", "elsewhere"] {
        assert_eq!(last_used(&app, id), Value::Null, "{id}");
    }
}

#[test]
fn turning_autofill_off_stops_the_script_and_the_handler() {
    let pages = Pages::start();
    let app = launch(&pages, false);
    let tab = open(&app, &pages.url("/login"));
    assert_eq!(installed(&app, &tab), json!(false));
    eval(&app, &tab, &login_fill("acme"));
    std::thread::sleep(SETTLE);
    assert_eq!(form_values(&app, &tab), json!(["", 0, "/login"]));
}

#[test]
fn agent_and_background_tabs_never_get_a_list_or_a_fill() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let agent = app.open(&pages.url("/login"));
    let background =
        person(&app, "tab.open", json!({ "url": pages.url("/login"), "background": true }))["tab"].as_str().unwrap().to_owned();
    for tab in [&agent, &background] {
        eventually("the form to load", || (eval(&app, tab, "document.querySelector('form') !== null") == json!(true)).then_some(()));
        assert_eq!(installed(&app, tab), json!(false), "{tab}");
        eval(&app, tab, &login_fill("acme"));
    }
    std::thread::sleep(SETTLE);
    for tab in [&agent, &background] {
        assert_eq!(form_values(&app, tab), json!(["", 0, "/login"]), "{tab}");
    }
    assert_eq!(last_used(&app, "acme"), Value::Null);
}

#[test]
fn a_page_that_agents_could_reach_never_gets_a_fill_after_it_is_shown() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    open(&app, &pages.url("/login"));
    let opened = person(&app, "tab.open", json!({ "url": pages.url("/login"), "background": true }));
    let tab = opened["tab"].as_str().expect("tab id").to_owned();
    eventually("the form to load", || (eval(&app, &tab, "document.querySelector('form') !== null") == json!(true)).then_some(()));
    person(&app, "tab.show", json!({ "tab": tab }));
    eval(&app, &tab, &login_fill("acme"));
    std::thread::sleep(SETTLE);
    assert_eq!(form_values(&app, &tab), json!(["", 0, "/login"]));
    assert_eq!(last_used(&app, "acme"), Value::Null);
}

#[test]
fn a_page_cannot_open_the_list_or_choose_from_it() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let tab = open(&app, &pages.url("/login"));
    eval(
        &app,
        &tab,
        &format!(
            "const field = {EMAIL_FIELD}; \
             for (const type of ['pointerdown', 'mousedown', 'mouseup', 'click']) field.dispatchEvent(new MouseEvent(type, {{ bubbles: true, composed: true }})); \
             field.focus(); \
             for (const key of ['ArrowDown', 'Enter']) field.dispatchEvent(new KeyboardEvent('keydown', {{ key, bubbles: true, composed: true }})); \
             return true;"
        ),
    );
    std::thread::sleep(SETTLE);
    assert_eq!(eval(&app, &tab, "document.querySelectorAll('[popover]').length"), json!(0));
    assert_eq!(form_values(&app, &tab), json!(["", 0, "/login"]));
}

#[test]
fn the_list_script_comes_with_the_first_field_a_person_uses_and_only_once() {
    let pages = Pages::start();
    let app = launch(&pages, true);
    let tab = open(&app, &pages.url("/login"));
    let hook = "window[Object.getOwnPropertyNames(window).find((name) => name.endsWith(':autofill'))]";
    eval(
        &app,
        &tab,
        &format!(
            "const hook = {hook}; let handle = hook.handle; globalThis.loads = handle ? 1 : 0; \
             Object.defineProperty(hook, 'handle', {{ get: () => handle, set: (next) => {{ handle = next; loads += 1; }} }}); return true;"
        ),
    );
    eval(&app, &tab, &format!("{EMAIL_FIELD}.focus(); {EMAIL_FIELD}.click(); return true;"));
    std::thread::sleep(SETTLE);
    assert_eq!(eval(&app, &tab, "loads"), json!(0), "a page cannot ask for it");
    let focus = |name: &str| {
        if FOCUS_NEEDS_A_WINDOW_IN_USE {
            person(&app, "click", json!({ "tab": tab, "target": format!("css:input[name={name}]"), "input": "native" }));
        } else {
            let js = format!(
                "document.activeElement.blur(); {hook}.gesture = performance.now(); document.querySelector('input[name={name}]').focus(); return true;"
            );
            eval(&app, &tab, &js);
        }
    };
    focus("email");
    let lists = "document.querySelectorAll('[popover]').length";
    eventually("the list to open", || (eval(&app, &tab, lists) == json!(1)).then_some(()));
    for name in ["password", "email"] {
        focus(name);
    }
    std::thread::sleep(SETTLE);
    assert_eq!(eval(&app, &tab, "loads"), json!(1));
}
