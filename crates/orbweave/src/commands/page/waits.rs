use std::time::{Duration, Instant};

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{Access, Live, Then, display_ref, envelope_shape, escalate, spec, tab_field, text, timeout, timeout_field, with_live};
use super::envelope::{Action, Marks, envelope_text, finish, marks};
use super::scripts::{self, Script};
use super::{engine, secrecy};
use crate::browser::Browser;
use crate::command::{Command, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const STATES: &[&str] = &["visible", "hidden", "attached", "detached", "enabled"];
pub const LOADS: &[&str] = &["domcontentloaded", "load", "network"];
pub const EVENTS: &[&str] = &["download", "popup", "dialog", "navigation"];
const WAIT_TIMEOUT: u64 = 15_000;
const CHUNK_MS: u64 = 2_000;
const RETRY: Duration = Duration::from_millis(200);
const ROUND: Duration = Duration::from_millis(150);

pub fn commands() -> Vec<Command> {
    vec![wait_for(), wait_any()]
}

fn wait_params(mut fields: Vec<Field>) -> Vec<Field> {
    fields.push(tab_field());
    fields.push(timeout_field(WAIT_TIMEOUT));
    fields
}

fn condition_fields() -> Vec<Field> {
    vec![
        Field::optional("text", "Text that should appear", Shape::string()),
        Field::optional("target", "Element whose state to wait for", Shape::string()),
        Field::optional("state", "visible, hidden, attached, detached or enabled", Shape::one_of(STATES)),
        Field::optional("url", "URL glob, such as **/orders/*", Shape::string()),
        Field::optional("load", "domcontentloaded, load or network", Shape::one_of(LOADS)),
        Field::optional("js", "JavaScript expression that should become true; needs approval where evaluate does", Shape::string()),
        Field::optional(
            "event",
            "download, popup, dialog or navigation, also when the previous action already caused it",
            Shape::one_of(EVENTS),
        ),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Engine { args: Value, label: String },
    Event(String),
}

pub fn parse_condition(source: &Value) -> Result<Condition, Failure> {
    if let Some(event) = text(source, "event") {
        return Ok(Condition::Event(event.to_owned()));
    }
    let mut args = json!({});
    let mut labels = Vec::new();
    if let Some(value) = text(source, "text") {
        args["text"] = json!(value);
        labels.push(format!("text {value:?}"));
    }
    if let Some(target) = text(source, "target") {
        let state = text(source, "state").unwrap_or("visible");
        args["target"] = json!(target);
        args["state"] = json!(state);
        labels.push(format!("{target} {state}"));
    }
    if let Some(url) = text(source, "url") {
        args["url"] = json!(url);
        labels.push(format!("url {url}"));
    }
    match text(source, "load") {
        Some("network") => {
            args["network_idle"] = json!(true);
            args["idle_ms"] = json!(500);
            labels.push("load network".into());
        }
        Some(load) => {
            args["load"] = json!(load);
            labels.push(format!("load {load}"));
        }
        None => {}
    }
    if let Some(js) = text(source, "js") {
        args["function"] = json!(js);
        labels.push("js".into());
    }
    if labels.is_empty() {
        return Err(Failure::Usage("wait needs one of text, target, url, load, js or event".into()));
    }
    Ok(Condition::Engine { args, label: labels.join(" and ") })
}

impl Condition {
    pub fn label(&self) -> String {
        match self {
            Condition::Engine { label, .. } => label.clone(),
            Condition::Event(kind) => format!("event {kind}"),
        }
    }
}

pub fn event_fired(browser: &mut Browser, tab: &str, kind: &str, marks: &Marks) -> bool {
    let state = browser.page.tab(tab);
    match kind {
        "download" => state.downloads.len() > marks.downloads,
        "popup" => state.popups.len() > marks.popups,
        "dialog" => state.dialogs.len() > marks.dialogs,
        _ => state.navigations > marks.navigations,
    }
}

fn retryable(failure: &Failure) -> bool {
    match failure {
        Failure::Command(error) => {
            matches!(error.code, ErrorCode::StaleRef | ErrorCode::NotFound | ErrorCode::Timeout | ErrorCode::NavigationFailed)
        }
        Failure::Internal(_) => true,
        Failure::Usage(_) => false,
    }
}

type Fired = Box<dyn FnOnce(&mut Browser, &mut App, Result<(usize, Value), Failure>)>;

struct Race {
    live: Live,
    conditions: Vec<Condition>,
    marks: Marks,
    deadline: Instant,
    limit: Duration,
    script: Option<Scripted>,
    done: Fired,
}

struct Scripted {
    args: Value,
    site: Option<String>,
}

fn allow_scripts(browser: &mut Browser, app: &mut App, live: &Live, args: &Value, done: Then<Option<String>>) {
    let (caller, tab) = (live.caller.clone(), live.tab.clone());
    let marked = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| {
        let allowed = allowed.and_then(|site| {
            secrecy::run_script(browser, &caller, &tab).map_err(Failure::Command)?;
            Ok(site)
        });
        done(browser, app, allowed);
    };
    scripts::allow(browser, app, &live.caller, &live.tab, Script { command: "wait.for", args, as_page: false }, Box::new(marked));
}

fn race_on(browser: &mut Browser, app: &mut App, mut race_state: Race) {
    let (live, asked) = (race_state.live.clone(), race_state.script.as_ref().map(|script| script.args.clone()).unwrap_or_default());
    let again = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| match allowed {
        Ok(site) => {
            if let Some(script) = &mut race_state.script {
                script.site = site;
            }
            race(browser, app, race_state);
        }
        Err(failure) => (race_state.done)(browser, app, Err(failure)),
    };
    allow_scripts(browser, app, &live, &asked, Box::new(again));
}

fn race(browser: &mut Browser, app: &mut App, race_state: Race) {
    let Race { live, conditions, marks, deadline, limit, script, done } = race_state;
    for (index, condition) in conditions.iter().enumerate() {
        if let Condition::Event(kind) = condition
            && event_fired(browser, &live.tab, kind, &marks)
        {
            return done(browser, app, Ok((index, json!({}))));
        }
    }
    let engines: Vec<(usize, Value)> = conditions
        .iter()
        .enumerate()
        .filter_map(|(index, condition)| match condition {
            Condition::Engine { args, .. } => Some((index, args.clone())),
            Condition::Event(_) => None,
        })
        .collect();
    let single = conditions.len() == 1;
    probe(browser, app, Race { live, conditions, marks, deadline, limit, script, done }, engines, single);
}

fn probe(browser: &mut Browser, app: &mut App, race_state: Race, mut engines: Vec<(usize, Value)>, single: bool) {
    if engines.is_empty() {
        let remaining = race_state.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let labels: Vec<String> = race_state.conditions.iter().map(Condition::label).collect();
            let error = CommandError::timeout(format!("{} did not happen within {} ms", labels.join(" or "), race_state.limit.as_millis()))
                .with_hint("snapshot to see the page, or wait_for with a longer timeout");
            return (race_state.done)(browser, app, Err(Failure::Command(error)));
        }
        let pause = if single && race_state.conditions.iter().all(|c| matches!(c, Condition::Event(_))) {
            Duration::from_millis(100)
        } else {
            ROUND
        };
        browser.timers.after(pause.min(remaining), Box::new(move |browser, app| race(browser, app, race_state)));
        return;
    }
    let (index, mut args) = engines.remove(0);
    let remaining = race_state.deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
    args["timeout_ms"] = json!(if single { remaining.min(CHUNK_MS) } else { 0 });
    let tab = race_state.live.tab.clone();
    let site = race_state.script.as_ref().filter(|_| !args["function"].is_null()).and_then(|script| script.site.clone());
    engine::call_on(
        browser,
        app,
        &tab,
        site.as_deref(),
        "wait",
        args,
        Box::new(move |browser, app, result| match result {
            Ok(value) => (race_state.done)(browser, app, Ok((index, value))),
            Err(failure) if scripts::moved(&failure) && Instant::now() < race_state.deadline => race_on(browser, app, race_state),
            Err(failure) if retryable(&failure) => {
                if single && engines.is_empty() && !Instant::now().ge(&race_state.deadline) {
                    if matches!(&failure, Failure::Command(error) if error.code == ErrorCode::Timeout) {
                        return race(browser, app, race_state);
                    }
                    browser.timers.after(RETRY, Box::new(move |browser, app| race(browser, app, race_state)));
                    return;
                }
                probe(browser, app, race_state, engines, single)
            }
            Err(failure) => (race_state.done)(browser, app, Err(failure)),
        }),
    );
}

fn fired_value(index: usize, condition: &Condition, value: &Value, started: Instant) -> Value {
    let mut out = json!({ "index": index, "fired": condition.label(), "elapsedMs": started.elapsed().as_millis() as u64 });
    if let Some(reference) = value.get("ref").and_then(Value::as_str) {
        out["ref"] = json!(display_ref(reference));
    }
    if let Some(url) = value.get("url").and_then(Value::as_str) {
        out["url"] = json!(url);
    }
    out["note"] = json!(format!("fired {} after {}ms", condition.label(), out["elapsedMs"]));
    out
}

fn run_wait(ctx: &mut crate::command::Ctx<'_>, args: Value, responder: Responder, name: &'static str, conditions: Vec<Condition>) {
    let scripted = conditions.iter().any(|condition| matches!(condition, Condition::Engine { args, .. } if !args["function"].is_null()));
    if scripted && let Err(error) = escalate(ctx, "wait.for", Permission::Interact, &args) {
        return responder.fail(error);
    }
    let limit = Duration::from_millis(timeout(&args, WAIT_TIMEOUT));
    let mut settled = args.clone();
    if settled.get("settle").is_none() {
        settled["settle"] = json!("none");
    }
    let asked = args.clone();
    let access = if scripted { Access::Write } else { Access::Read };
    with_live(ctx, &args, access, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), name, String::new(), &settled) {
            Ok(action) => action,
            Err(failure) => return responder.send(Err(failure)),
        };
        let started = Instant::now();
        let now = marks(browser, &live.tab);
        let start_marks = browser.page.tab(&live.tab).recent.take().unwrap_or(now);
        let listed = conditions.clone();
        let done: Fired = Box::new(move |browser, app, result| {
            let result = result.map(|(index, value)| fired_value(index, &listed[index], &value, started));
            finish(browser, app, action, result, responder);
        });
        let deadline = Instant::now() + limit;
        let script = scripted.then_some(Scripted { args: asked, site: None });
        let start = if scripted { race_on } else { race };
        start(browser, app, Race { live, conditions, marks: start_marks, deadline, limit, script, done });
    });
}

pub fn wait_for() -> Command {
    let mut params = condition_fields();
    params.push(Field::optional(
        "settle",
        "How long to let the page settle afterwards: none, auto, network or milliseconds",
        Shape::string(),
    ));
    params.push(Field::optional("quiet", "Leave out the page diff", Shape::Bool));
    let spec = CommandSpec {
        params: wait_params(params),
        output: envelope_shape(Vec::new()),
        examples: &[
            Example { summary: "Wait for a confirmation", args: r#"{"text":"Order placed"}"#, cli: "wait for --text \"Order placed\"" },
            Example {
                summary: "Wait for a spinner to go",
                args: r#"{"target":"css:.spinner","state":"hidden"}"#,
                cli: "wait for --target css:.spinner --state hidden",
            },
        ],
        ..spec(
            "wait.for",
            &["wait", "for"],
            "page-waits",
            "Wait for",
            "Wait for text, an element state, a URL, a load state, a predicate or an event",
            "Use after an action whose result arrives later; never sleep instead",
        )
    };
    Command::new(spec, |ctx, args, responder| match parse_condition(&args) {
        Ok(condition) => run_wait(ctx, args, responder, "wait_for", vec![condition]),
        Err(failure) => responder.send(Err(failure)),
    })
    .with_text(envelope_text)
}

pub fn wait_any() -> Command {
    let spec = CommandSpec {
        params: wait_params(vec![
            Field::required(
                "conditions",
                "Conditions, each shaped like wait_for's arguments",
                Shape::array_len(Shape::object(condition_fields()), 1, Some(10)),
            ),
            Field::optional("quiet", "Leave out the page diff", Shape::Bool),
        ]),
        output: envelope_shape(Vec::new()),
        examples: &[Example {
            summary: "Success or an error, whichever comes first",
            args: r#"{"conditions":[{"text":"Saved"},{"text":"Error"}]}"#,
            cli: "wait any --conditions '{\"text\":\"Saved\"}' --conditions '{\"text\":\"Error\"}'",
        }],
        ..spec(
            "wait.any",
            &["wait", "any"],
            "page-waits",
            "Wait any",
            "Wait until the first of several conditions fires and say which",
            "Use when an action can end in success or an error",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let list = args.get("conditions").and_then(Value::as_array).cloned().unwrap_or_default();
        let parsed: Result<Vec<Condition>, Failure> = list.iter().map(parse_condition).collect();
        match parsed {
            Ok(conditions) => run_wait(ctx, args, responder, "wait_any", conditions),
            Err(failure) => responder.send(Err(failure)),
        }
    })
    .with_text(envelope_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_map_to_engine_arguments() {
        let condition = parse_condition(&json!({ "target": "@e4", "state": "hidden" })).unwrap();
        assert_eq!(condition, Condition::Engine { args: json!({ "target": "@e4", "state": "hidden" }), label: "@e4 hidden".into() });
        let network = parse_condition(&json!({ "load": "network" })).unwrap();
        assert!(matches!(&network, Condition::Engine { args, .. } if args["network_idle"] == json!(true)));
        assert_eq!(parse_condition(&json!({ "event": "download" })).unwrap(), Condition::Event("download".into()));
        assert!(parse_condition(&json!({})).is_err());
        assert_eq!(parse_condition(&json!({ "text": "Saved", "url": "**/done" })).unwrap().label(), "text \"Saved\" and url **/done");
    }

    #[test]
    fn fired_values_carry_refs() {
        let condition = Condition::Engine { args: json!({}), label: "text \"Hi\"".into() };
        let value = fired_value(1, &condition, &json!({ "ref": "e7" }), Instant::now());
        assert_eq!(value["index"], json!(1));
        assert_eq!(value["ref"], json!("@e7"));
        assert!(value["note"].as_str().unwrap().starts_with("fired text"));
    }
}
