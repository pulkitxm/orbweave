use std::time::{Duration, Instant};

use orbweave_engine::{EngineError, ErrorCode as EngineCode};
use orbweave_platform::{App, World};
use serde_json::{Value, json};

use super::common::{Then, deadline, remaining};
use crate::browser::Browser;
use crate::commands::env::dangerous::{refusal, script_refusal};
use crate::error::{CommandError, ErrorCode, Failure};

const READY_WAIT: u64 = 10_000;
const RETRY: Duration = Duration::from_millis(100);

pub struct PendingCall {
    pub tab: String,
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
        EngineCode::NotReady => command(ErrorCode::Timeout, "wait_for load"),
        EngineCode::Unsupported => command(ErrorCode::UnsupportedOnPlatform, "capabilities"),
        EngineCode::InvalidArgs | EngineCode::EvalError => Failure::Usage(message),
        EngineCode::Other(code) => match code.as_str() {
            "ambiguous" => command(ErrorCode::Ambiguous, "one of these refs, or add within \"text nearby\""),
            other => match ErrorCode::parse(other) {
                Some(code) => command(code, "snapshot"),
                None => Failure::Internal(format!("{other}: {message}")),
            },
        },
        EngineCode::UnknownOp | EngineCode::Internal | EngineCode::Bridge => Failure::Internal(message),
    }
}

pub fn redact_text(text: &mut String, secrets: &[(String, String)]) {
    for (secret, label) in secrets {
        if secret.len() >= 3 && text.contains(secret.as_str()) {
            *text = text.replace(secret.as_str(), label);
        }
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
    let body = orbweave_engine::op_body(op, &args);
    run_body(browser, app, tab, World::Agent, body, deadline(READY_WAIT), done);
}

pub fn call_eval(browser: &mut Browser, app: &mut App, tab: &str, world: World, body: String, done: Then<Value>) {
    run_body(browser, app, tab, world, body, deadline(READY_WAIT), done);
}

fn run_body(browser: &mut Browser, app: &mut App, tab: &str, world: World, body: String, until: Instant, done: Then<Value>) {
    if let Some(error) = super::dialog_blocks(browser, tab).or_else(|| script_refusal(browser, tab)) {
        return done(browser, app, Err(Failure::Command(error)));
    }
    let Some(webview) = browser.tabs.webview(tab) else {
        return done(browser, app, Err(Failure::Command(CommandError::not_found(format!("{tab} has no live page")).with_hint("tab_open"))));
    };
    let id = hold(browser, tab, done);
    let tab = tab.to_owned();
    let retry_body = body.clone();
    let mark = browser.page.tab(&tab).mark;
    let body = if world == World::Agent && mark != (0, 0) { orbweave_engine::resume_script(mark) + &body } else { body };
    app.eval(
        webview,
        world,
        &body,
        Box::new(move |app, reply| {
            crate::browser::with(app, move |browser, app| {
                let Some(pending) = browser.page.calls.remove(&id) else {
                    return;
                };
                if let Some((refs, snapshots)) = reply.as_deref().ok().and_then(orbweave_engine::mark_of)
                    && let Some(state) = browser.page.tabs.get_mut(&tab)
                {
                    state.mark = (state.mark.0.max(refs), state.mark.1.max(snapshots));
                }
                let parsed = reply.map_err(EngineError::bridge).and_then(|raw| orbweave_engine::parse_value(&raw));
                match parsed {
                    Err(error) if retryable(&error) && remaining(until) > 0 && browser.tabs.webview(&tab).is_some() => {
                        let done = pending.done;
                        browser.timers.after(
                            RETRY,
                            Box::new(move |browser, app| {
                                let replaced = browser.tabs.webview(&tab) != Some(webview);
                                match refusal(browser, &tab).filter(|_| replaced) {
                                    Some(refusal) => done(browser, app, Err(Failure::Command(refusal))),
                                    None => run_body(browser, app, &tab, world, retry_body, until, done),
                                }
                            }),
                        );
                    }
                    Err(error) => {
                        let mut failure = failure(error);
                        if let Some(state) = browser.page.tabs.get(&tab) {
                            redact_failure(&mut failure, &state.secrets);
                        }
                        (pending.done)(browser, app, Err(failure))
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

fn retryable(error: &EngineError) -> bool {
    error.code == EngineCode::NotReady
        || (error.code == EngineCode::Bridge && (error.message.contains("unsupported type") || error.message.contains("JavaScript")))
}

pub fn hold(browser: &mut Browser, tab: &str, done: Then<Value>) -> u64 {
    browser.page.next_call += 1;
    let id = browser.page.next_call;
    browser.page.calls.insert(id, PendingCall { tab: tab.to_owned(), done });
    id
}

pub fn release(browser: &mut Browser, app: &mut App, id: u64, result: Result<Value, Failure>) {
    if let Some(call) = browser.page.calls.remove(&id) {
        (call.done)(browser, app, result);
    }
}

pub fn fail_calls(browser: &mut Browser, app: &mut App, tab: &str, error: &CommandError) {
    let ids: Vec<u64> = browser.page.calls.iter().filter(|(_, call)| call.tab == tab).map(|(id, _)| *id).collect();
    for id in ids {
        if let Some(call) = browser.page.calls.remove(&id) {
            (call.done)(browser, app, Err(Failure::Command(error.clone())));
        }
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
