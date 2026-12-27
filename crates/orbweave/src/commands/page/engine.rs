use std::time::{Duration, Instant};

use orbweave_engine::{EngineError, ErrorCode as EngineCode};
use orbweave_platform::{App, WebViewId, World};
use serde_json::{Value, json};

use super::common::{Then, deadline, remaining};
use super::secrecy::SHORTEST_KEPT;
use crate::browser::Browser;
use crate::commands::env::dangerous::{built_in_refusal, refusal, script_refusal};
use crate::commands::env::util::eval;
use crate::error::{CommandError, ErrorCode, Failure};

const READY_WAIT: u64 = 10_000;
const RETRY: Duration = Duration::from_millis(100);
const HALT_LASTS: Duration = Duration::from_secs(3);
const HALT_JS: &str = "if (typeof __orbweave !== \"undefined\") __orbweave.halt(); return null;";

pub struct PendingCall {
    pub tab: String,
    pub agent: bool,
    pub done: Then<Value>,
}

pub fn failure(error: EngineError) -> Failure {
    let message = error.message.clone();
    let not_editable_hint =
        if message.ends_with("is read-only") { "click it and use the picker it opens" } else { "snapshot to find the field itself" };
    let command = |code: ErrorCode, hint: &str| Failure::Command(CommandError::new(code, message.clone()).with_hint(hint));
    match &error.code {
        EngineCode::NotFound if message.starts_with("unknown ref") => {
            command(ErrorCode::StaleRef, "find or snapshot; refs from an earlier page no longer work")
        }
        EngineCode::NotFound => command(ErrorCode::NotFound, "find or snapshot"),
        EngineCode::Detached => command(ErrorCode::StaleRef, "find or snapshot"),
        EngineCode::Covered => command(ErrorCode::NotActionable, "dismiss_overlays"),
        EngineCode::NotChanged => command(ErrorCode::NotActionable, "repeat with input native"),
        EngineCode::NotEditable => command(ErrorCode::NotActionable, not_editable_hint),
        EngineCode::NotVisible | EngineCode::NotEnabled | EngineCode::NotStable => {
            command(ErrorCode::NotActionable, "wait_for the element, or scroll to it")
        }
        EngineCode::NoOption => command(ErrorCode::NotFound, "one of the options listed, or snapshot"),
        EngineCode::Timeout => command(ErrorCode::Timeout, "wait_for a page condition, or raise timeout"),
        EngineCode::NotReady | EngineCode::NotLoaded => command(ErrorCode::Timeout, "wait_for load"),
        EngineCode::Unsupported => command(ErrorCode::UnsupportedOnPlatform, "capabilities"),
        EngineCode::InvalidArgs | EngineCode::EvalError => Failure::Usage(message),
        EngineCode::Other(code) => match code.as_str() {
            "moved" => command(ErrorCode::NotActionable, "the same call again"),
            "ambiguous" => command(ErrorCode::Ambiguous, "one of these refs, or add within \"text nearby\""),
            other => match ErrorCode::parse(other) {
                Some(code) => command(code, "snapshot"),
                None => Failure::Internal(format!("{other}: {message}")),
            },
        },
        EngineCode::UnknownOp | EngineCode::Internal | EngineCode::Bridge => Failure::Internal(message),
    }
}

fn hide_cut_short(text: &mut String, secret: &str, label: &str) {
    let mut ends: Vec<usize> = text.match_indices('\u{2026}').map(|(at, _)| at).collect();
    ends.push(text.len());
    for end in ends.into_iter().rev() {
        let starts = secret.char_indices().map(|(at, _)| at).filter(|at| *at >= SHORTEST_KEPT).rev();
        if let Some(start) = starts.map(|at| &secret[..at]).find(|start| text[..end].ends_with(start)) {
            text.replace_range(end - start.len()..end, label);
        }
    }
}

pub fn redact_text(text: &mut String, secrets: &[(String, String)]) {
    for (secret, label) in secrets {
        if secret.len() >= 3 && text.contains(secret.as_str()) {
            *text = text.replace(secret.as_str(), label);
        }
        hide_cut_short(text, secret, label);
    }
}

pub fn redact(value: &mut Value, secrets: &[(String, String)]) {
    if secrets.is_empty() {
        return;
    }
    match value {
        Value::String(text) => redact_text(text, secrets),
        Value::Array(items) => items.iter_mut().for_each(|item| redact(item, secrets)),
        Value::Object(map) => {
            let leaks = map.keys().any(|key| secrets.iter().any(|(secret, _)| secret.len() >= 3 && key.contains(secret.as_str())));
            if leaks {
                let entries = std::mem::take(map);
                for (mut key, item) in entries {
                    redact_text(&mut key, secrets);
                    map.insert(key, item);
                }
            }
            map.values_mut().for_each(|item| redact(item, secrets));
        }
        _ => {}
    }
}

pub fn redact_failure(failure: &mut Failure, secrets: &[(String, String)]) {
    match failure {
        Failure::Command(error) => {
            redact_text(&mut error.message, secrets);
            redact_text(&mut error.hint, secrets);
        }
        Failure::Usage(message) | Failure::Internal(message) => redact_text(message, secrets),
    }
}

pub fn call(browser: &mut Browser, app: &mut App, tab: &str, op: &str, args: Value, done: Then<Value>) {
    call_on(browser, app, tab, None, op, args, done);
}

pub fn call_on(browser: &mut Browser, app: &mut App, tab: &str, site: Option<&str>, op: &str, args: Value, done: Then<Value>) {
    if let Some(error) = built_in_refusal(browser, tab) {
        return done(browser, app, Err(Failure::Command(error)));
    }
    let body = super::scripts::guard(site) + &orbweave_engine::op_body(op, &args);
    start(browser, app, tab, Script { world: World::Agent, body, loads: false, acts: ACTS.contains(&op) }, done);
}

pub fn call_eval(browser: &mut Browser, app: &mut App, tab: &str, world: World, body: String, done: Then<Value>) {
    start(browser, app, tab, Script { world, body, loads: false, acts: false }, done);
}

pub fn call_asked(browser: &mut Browser, app: &mut App, tab: &str, world: World, body: String, done: Then<Value>) {
    start(browser, app, tab, Script { world, body, loads: false, acts: true }, done);
}

fn start(browser: &mut Browser, app: &mut App, tab: &str, script: Script, done: Then<Value>) {
    let loads = script.world == World::Agent && !browser.page.tab(tab).loaded;
    run_body(browser, app, tab, Script { loads, ..script }, deadline(READY_WAIT), done);
}

fn mark_loaded(browser: &mut Browser, tab: &str, navigations: u64) {
    if let Some(state) = browser.page.tabs.get_mut(tab).filter(|state| state.navigations == navigations) {
        state.loaded = true;
    }
}

pub fn load_ahead(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId) {
    let source = orbweave_engine::load_script(&browser.page.channel) + "return typeof __orbweave !== \"undefined\";";
    let tab = tab.to_owned();
    let navigations = browser.page.tab(&tab).navigations;
    eval(
        app,
        webview,
        World::Agent,
        &source,
        Box::new(move |browser, _, reply| {
            if reply.is_ok_and(|loaded| loaded == true) {
                mark_loaded(browser, &tab, navigations);
            }
        }),
    );
}

const ACTS: &[&str] =
    &["click", "fill", "type", "press", "select", "check", "uncheck", "submit", "drag", "paste", "upload", "dismiss_overlays"];

struct Script {
    world: World,
    body: String,
    loads: bool,
    acts: bool,
}

impl Script {
    fn source(&self, browser: &mut Browser, tab: &str, id: u64) -> String {
        if self.world != World::Agent {
            return self.body.clone();
        }
        let mark = browser.page.tab(tab).mark;
        let load = if self.loads { orbweave_engine::load_script(&browser.page.channel) } else { String::new() };
        let resume = if mark == (0, 0) { String::new() } else { orbweave_engine::resume_script(mark) };
        [orbweave_engine::enter_script(id), load, resume, self.body.clone()].concat()
    }
}

fn run_body(browser: &mut Browser, app: &mut App, tab: &str, script: Script, until: Instant, done: Then<Value>) {
    let halted = browser.page.halted.get(tab).filter(|(since, _)| since.elapsed() < HALT_LASTS).map(|(_, error)| error.clone());
    if let Some(error) = halted.or_else(|| super::dialog_blocks(browser, tab)).or_else(|| script_refusal(browser, tab)) {
        return done(browser, app, Err(Failure::Command(error)));
    }
    let Some(webview) = browser.tabs.webview(tab) else {
        return done(browser, app, Err(Failure::Command(CommandError::not_found(format!("{tab} has no live page")).with_hint("tab_open"))));
    };
    let id = hold(browser, tab, done);
    if let Some(call) = browser.page.calls.get_mut(&id) {
        call.agent = script.world == World::Agent;
    }
    if script.world == World::Agent {
        browser.page.tab(tab).called = true;
    }
    let tab = tab.to_owned();
    let source = script.source(browser, &tab, id);
    let navigations = browser.page.tab(&tab).navigations;
    let run = if script.acts { App::eval_as_click } else { App::eval };
    run(
        app,
        webview,
        script.world,
        &source,
        Box::new(move |app, reply| {
            crate::browser::with(app, move |browser, app| {
                let Some(pending) = browser.page.calls.remove(&id) else {
                    return;
                };
                let (mark, parsed) = read_reply(script.world, reply);
                if mark.is_some() {
                    mark_loaded(browser, &tab, navigations);
                }
                if let Some((refs, snapshots)) = mark
                    && let Some(state) = browser.page.tabs.get_mut(&tab)
                {
                    state.mark = (state.mark.0.max(refs), state.mark.1.max(snapshots));
                }
                match parsed {
                    Err(error) if error.code == EngineCode::NotLoaded && remaining(until) > 0 => {
                        run_body(browser, app, &tab, Script { loads: true, ..script }, until, pending.done);
                    }
                    Err(error) if retryable(&error) && remaining(until) > 0 && browser.tabs.webview(&tab).is_some() => {
                        let done = pending.done;
                        browser.timers.after(
                            RETRY,
                            Box::new(move |browser, app| {
                                let replaced = browser.tabs.webview(&tab) != Some(webview);
                                match refusal(browser, &tab).filter(|_| replaced) {
                                    Some(refusal) => done(browser, app, Err(Failure::Command(refusal))),
                                    None => run_body(browser, app, &tab, Script { loads: false, ..script }, until, done),
                                }
                            }),
                        );
                    }
                    Err(error) => {
                        let maybe_crashed = error.code == EngineCode::Bridge;
                        let mut failure = failure(error);
                        if let Some(state) = browser.page.tabs.get(&tab) {
                            redact_failure(&mut failure, &state.secrets);
                        }
                        if !maybe_crashed {
                            return (pending.done)(browser, app, Err(failure));
                        }
                        browser.page.calls.insert(id, pending);
                        browser.timers.after(RETRY, Box::new(move |browser, app| release(browser, app, id, Err(failure))));
                    }
                    Ok(mut value) => {
                        if let Some(state) = browser.page.tabs.get(&tab) {
                            redact(&mut value, &state.secrets);
                        }
                        (pending.done)(browser, app, Ok(value));
                    }
                }
            });
        }),
    );
}

const ENGINE_LOST_THE_PAGE: &str = "Unsupported result type";
const PAGE_WENT_AWAY: &str = "the page went away during the call";

fn read_reply(world: World, reply: Result<String, String>) -> (Option<(u64, u64)>, Result<Value, EngineError>) {
    let raw = match reply {
        Ok(raw) => raw,
        Err(error) if error.contains(ENGINE_LOST_THE_PAGE) => return (None, Err(EngineError::bridge(PAGE_WENT_AWAY))),
        Err(error) => return (None, Err(EngineError::bridge(error))),
    };
    let value = orbweave_engine::parse_value(&raw);
    match world {
        World::Agent => (orbweave_engine::mark_of(&raw), value),
        World::Page => (None, value.map_err(|error| EngineError::new(EngineCode::EvalError, error.message))),
    }
}

fn retryable(error: &EngineError) -> bool {
    error.code == EngineCode::NotReady
        || (error.code == EngineCode::Bridge && (error.message.contains("unsupported type") || error.message.contains("JavaScript")))
}

pub fn hold(browser: &mut Browser, tab: &str, done: Then<Value>) -> u64 {
    browser.page.next_call += 1;
    let id = browser.page.next_call;
    browser.page.calls.insert(id, PendingCall { tab: tab.to_owned(), agent: false, done });
    super::stopped::watch(browser, tab);
    id
}

pub fn release(browser: &mut Browser, app: &mut App, id: u64, result: Result<Value, Failure>) {
    if let Some(call) = browser.page.calls.remove(&id) {
        (call.done)(browser, app, result);
    }
}

pub fn drop_lost_calls(browser: &mut Browser, app: &mut App, tab: &str, webview: WebViewId) {
    let ids: Vec<u64> = browser.page.calls.iter().filter(|(_, call)| call.agent && call.tab == tab).map(|(id, _)| *id).collect();
    if ids.is_empty() {
        return;
    }
    eval(
        app,
        webview,
        World::Agent,
        &orbweave_engine::lost_script(&ids),
        Box::new(|browser, app, reply| {
            let lost: Vec<u64> = reply.ok().and_then(|lost| serde_json::from_value(lost).ok()).unwrap_or_default();
            for id in lost {
                release(browser, app, id, Err(Failure::Internal(PAGE_WENT_AWAY.into())));
            }
        }),
    );
}

pub fn fail_calls(browser: &mut Browser, app: &mut App, tab: &str, error: &CommandError) {
    let ids: Vec<u64> = browser.page.calls.iter().filter(|(_, call)| call.tab == tab).map(|(id, _)| *id).collect();
    for id in ids {
        if let Some(call) = browser.page.calls.remove(&id) {
            (call.done)(browser, app, Err(Failure::Command(error.clone())));
        }
    }
}

pub fn halt(browser: &mut Browser, app: &mut App, tab: &str, error: &CommandError) {
    browser.page.halted.insert(tab.to_owned(), (Instant::now(), error.clone()));
    fail_calls(browser, app, tab, error);
    if let Some(webview) = browser.tabs.webview(tab) {
        app.eval(webview, World::Agent, HALT_JS, Box::new(|_, _| {}));
    }
}

pub fn snapshot_args(interactive: bool, base: Option<u64>, max_tokens: u64) -> Value {
    let mut args = json!({ "interactive": interactive });
    if let Some(base) = base {
        args["diff_from"] = json!(base);
    }
    if max_tokens > 0 {
        args["max_tokens"] = json!(max_tokens);
    }
    args
}

pub fn label_snapshot(text: &str, tab: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if index == 0 {
            if let Some(rest) = line.strip_prefix("page ") {
                out.push_str(&format!("page {tab} {rest}"));
                continue;
            }
            if let Some(rest) = line.strip_prefix("diff ") {
                out.push_str(&format!("diff {tab} {rest}"));
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

pub fn remember(browser: &mut Browser, tab: &str, value: &Value) {
    let navigations = browser.page.tab(tab).navigations;
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        let state = browser.page.tab(tab);
        state.snapshot = Some(id);
        state.snapshot_nav = navigations;
    }
}

pub fn base_for(browser: &mut Browser, tab: &str) -> Option<u64> {
    let state = browser.page.tab(tab);
    state.snapshot.filter(|_| state.snapshot_nav == state.navigations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_leaves_during_a_call_is_named_as_the_cause() {
        let (_, reply) = read_reply(World::Agent, Err("Unsupported result type".to_owned()));
        assert!(matches!(failure(reply.unwrap_err()), Failure::Internal(message) if message == PAGE_WENT_AWAY));
    }

    #[test]
    fn engine_codes_map_onto_the_documented_codes() {
        let code = |engine: EngineCode, message: &str| match failure(EngineError::new(engine, message)) {
            Failure::Command(error) => Some(error.code),
            _ => None,
        };
        assert_eq!(code(EngineCode::NotFound, "unknown ref @e4"), Some(ErrorCode::StaleRef));
        assert_eq!(code(EngineCode::NotFound, "no element matches"), Some(ErrorCode::NotFound));
        assert_eq!(code(EngineCode::Covered, "covered by @e9"), Some(ErrorCode::NotActionable));
        assert_eq!(code(EngineCode::Other("ambiguous".into()), "3 matches"), Some(ErrorCode::Ambiguous));
        assert_eq!(code(EngineCode::Other("captcha".into()), "captcha"), Some(ErrorCode::Captcha));
        assert_eq!(code(EngineCode::Timeout, "waited"), Some(ErrorCode::Timeout));
        assert!(matches!(failure(EngineError::new(EngineCode::InvalidArgs, "bad")), Failure::Usage(_)));
        assert!(matches!(failure(EngineError::new(EngineCode::Internal, "boom")), Failure::Internal(_)));
    }

    #[test]
    fn the_start_of_a_secret_that_was_cut_short_is_hidden_too() {
        let secrets = [("tok-abcdefghij-klmnopqrst".to_owned(), "vault:acme/token".to_owned())];
        let hidden = |text: &str| {
            let mut text = text.to_owned();
            redact_text(&mut text, &secrets);
            text
        };
        assert_eq!(hidden("textbox \"Token\" =\"tok-abcdefghij\u{2026}\" [e4]"), "textbox \"Token\" =\"vault:acme/token\u{2026}\" [e4]");
        assert_eq!(hidden("<p>tok-abcdefghij-k"), "<p>vault:acme/token");
        assert_eq!(hidden("a token\u{2026} and tok"), "a token\u{2026} and tok");
    }

    #[test]
    fn a_reply_of_the_page_world_only_carries_a_value() {
        let read = |world, raw: &str| read_reply(world, Ok(raw.to_owned()));
        let marked = r#"{"ok":true,"value":{"value":1},"mark":[900719925474,7]}"#;
        assert_eq!(read(World::Agent, marked).0, Some((900_719_925_474, 7)));
        let (mark, value) = read(World::Page, marked);
        assert_eq!((mark, value.unwrap()), (None, json!({ "value": 1 })));
        for code in ["not_ready", "bridge", "captcha"] {
            let forged = format!(r#"{{"ok":false,"error":{{"code":"{code}","message":"JavaScript"}}}}"#);
            let error = read(World::Page, &forged).1.unwrap_err();
            assert!(!retryable(&error) && matches!(failure(error), Failure::Usage(_)), "{code}");
        }
        assert!(retryable(&read(World::Agent, r#"{"ok":false,"error":{"code":"not_ready","message":""}}"#).1.unwrap_err()));
    }

    #[test]
    fn secrets_are_replaced_everywhere() {
        let secrets = vec![("hunter22".to_string(), "[vault:c1/password]".to_string())];
        let mut value = json!({ "text": "pw=hunter22", "list": ["hunter22", 3] });
        redact(&mut value, &secrets);
        assert_eq!(value, json!({ "text": "pw=[vault:c1/password]", "list": ["[vault:c1/password]", 3] }));
        let mut keyed = json!({ "hunter22": { "again": "hunter22" } });
        redact(&mut keyed, &secrets);
        assert_eq!(keyed, json!({ "[vault:c1/password]": { "again": "[vault:c1/password]" } }));
        let mut thrown = Failure::Usage("Error: hunter22".into());
        redact_failure(&mut thrown, &secrets);
        assert!(matches!(thrown, Failure::Usage(message) if message == "Error: [vault:c1/password]"));
    }

    #[test]
    fn snapshot_headers_carry_the_tab() {
        assert_eq!(label_snapshot("page s3 \"T\" a.test/\nmain", "t4"), "page t4 s3 \"T\" a.test/\nmain");
        assert_eq!(label_snapshot("diff s3->s4 (+1 ~0 -0)\n+ x", "t4"), "diff t4 s3->s4 (+1 ~0 -0)\n+ x");
        assert_eq!(snapshot_args(true, Some(4), 0), json!({ "interactive": true, "diff_from": 4 }));
    }
}
