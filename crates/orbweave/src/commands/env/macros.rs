use std::path::{Path, PathBuf};
use std::time::Duration;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::util::{self, flag, text};
use super::watch::same_client;
use super::{spec, tab_param, yaml};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::surfaces::policy;
use crate::error::{CommandError, ErrorCode};

const NAVIGATION_AFTER_ACTION_MS: i64 = 2500;

#[derive(Debug, Clone)]
pub struct Session {
    pub name: String,
    pub owner: Option<String>,
    pub tab: String,
    pub steps: Vec<Value>,
    pub params: Vec<Value>,
    pub last_action_ms: i64,
    pub last_url: String,
}

#[derive(Debug, Default)]
pub struct Recording {
    pub session: Option<Session>,
}

pub fn macros_dir() -> PathBuf {
    match std::env::var_os("ORBWEAVE_DATA_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("macros"),
        None => orbweave_sys::paths::home_dir().join(".config").join("orbweave").join("macros"),
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn name_error(name: &str) -> CommandError {
    CommandError::new(ErrorCode::NotFound, format!("{name:?} is not a macro name")).with_hint("use letters, digits, - and _")
}

pub fn macro_path(name: &str) -> PathBuf {
    macros_dir().join(format!("{name}.yaml"))
}

pub fn load(name: &str) -> Result<Value, CommandError> {
    if !valid_name(name) {
        return Err(name_error(name));
    }
    let path = macro_path(name);
    let source = std::fs::read_to_string(&path).map_err(|_| CommandError::not_found(format!("no macro {name}")).with_hint("macro_list"))?;
    yaml::parse(&source).map_err(|error| {
        CommandError::new(ErrorCode::NotFound, format!("{} is not a valid macro: {error}", path.display()))
            .with_hint("fix the YAML or record it again")
    })
}

fn author(document: &Value) -> Option<&str> {
    document["agent"].as_str()
}

fn may_replace(name: &str, caller: &Caller) -> Result<(), CommandError> {
    let path = macro_path(name);
    if !caller.is_agent() || path.symlink_metadata().is_err() {
        return Ok(());
    }
    if load(name).is_ok_and(|document| same_client(author(&document), caller.agent_id())) {
        return Ok(());
    }
    Err(CommandError::denied(format!("macro {name} belongs to someone else")).with_hint("use another name"))
}

fn store(name: &str, mut document: Value, caller: &Caller) -> Result<PathBuf, CommandError> {
    may_replace(name, caller)?;
    if let Some(agent) = caller.agent_id() {
        document["agent"] = json!(agent);
    }
    let path = macro_path(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot create {}: {error}", parent.display())))?;
    }
    orbweave_sys::paths::write_atomic(&path, yaml::to_string(&document).as_bytes())
        .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot write {}: {error}", path.display())))?;
    Ok(path)
}

pub fn substitute(text: &str, params: &Map<String, Value>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let name = after[..end].trim();
        match params.get(name) {
            Some(Value::String(value)) => out.push_str(value),
            Some(Value::Null) | None => return Err(name.to_owned()),
            Some(other) => out.push_str(&other.to_string()),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn param_name(field: &str, taken: &[Value]) -> String {
    let base = if field.is_empty() { "value".to_owned() } else { field.to_owned() };
    let mut name = base.clone();
    let mut counter = 2;
    while taken.iter().any(|param| param["name"] == json!(name)) {
        name = format!("{base}_{counter}");
        counter += 1;
    }
    name
}

fn host_key(url: &str) -> String {
    util::host_of(url).unwrap_or_else(|| "site".into())
}

pub fn record_input(session: &mut Session, record: &Value, now: i64) {
    let kind = record["kind"].as_str().unwrap_or_default();
    let locators = record["locators"].clone();
    match kind {
        "click" => {
            session.steps.push(json!({ "tool": "click", "locators": locators }));
            session.last_action_ms = now;
        }
        "check" => {
            session.steps.push(json!({ "tool": "set_checked", "checked": record["checked"] == true, "locators": locators }));
            session.last_action_ms = now;
        }
        "select" => {
            session.steps.push(json!({ "tool": "select", "labels": record["labels"], "locators": locators }));
        }
        "fill" => {
            let field = record["field"].as_str().unwrap_or("value").to_owned();
            if let Some(last) = session.steps.last_mut()
                && last["tool"] == "fill"
                && last["locators"] == locators
            {
                if record["secret"] != true
                    && let Some(name) = last["value"]
                        .as_str()
                        .and_then(|value| value.strip_prefix("{{"))
                        .and_then(|value| value.strip_suffix("}}"))
                        .map(str::to_owned)
                    && let Some(param) = session.params.iter_mut().find(|param| param["name"] == json!(name))
                {
                    param["default"] = record["value"].clone();
                }
                return;
            }
            if record["secret"] == true {
                let base = if field.contains("password") { "password".to_owned() } else { field.clone() };
                let name = param_name(&base, &session.params);
                session.params.push(json!({ "name": name, "vault": format!("{}/password", host_key(&session.last_url)) }));
                session.steps.push(json!({ "tool": "fill", "value": format!("{{{{{name}}}}}"), "locators": locators }));
            } else {
                let name = param_name(&field, &session.params);
                session.params.push(json!({ "name": name, "default": record["value"] }));
                session.steps.push(json!({ "tool": "fill", "value": format!("{{{{{name}}}}}"), "locators": locators }));
            }
        }
        "key" => {
            let key = record["key"].as_str().unwrap_or_default();
            let wanted = matches!(key, "Enter" | "Escape") || key.contains('+') && record["named"] == true;
            if wanted {
                let locators = if record["inField"] == true { locators } else { json!([]) };
                session.steps.push(json!({ "tool": "press", "key": key, "locators": locators }));
                session.last_action_ms = now;
            }
        }
        _ => {}
    }
}

pub fn record_navigation(session: &mut Session, url: &str, now: i64) {
    if url == session.last_url {
        return;
    }
    session.last_url = url.to_owned();
    if now - session.last_action_ms > NAVIGATION_AFTER_ACTION_MS {
        session.steps.push(json!({ "tool": "navigate", "url": url }));
    }
}

pub fn on_input(browser: &mut Browser, tab: &str, record: &Value) {
    if let Some(session) = browser.env.macros.session.as_mut().filter(|session| session.tab == tab) {
        record_input(session, record, orbweave_sys::now_ms());
    }
}

pub fn on_navigation(browser: &mut Browser, tab: &str, url: &str) {
    if let Some(session) = browser.env.macros.session.as_mut().filter(|session| session.tab == tab) {
        record_navigation(session, url, orbweave_sys::now_ms());
    }
}

pub fn commands() -> Vec<Command> {
    vec![macro_record_start(), macro_record_stop(), macro_list(), macro_run(), macro_save(), macro_delete()]
}

fn macro_record_start() -> Command {
    let spec = spec(
        "macro.record.start",
        "Record a macro",
        "Start recording the person's clicks and typing in a tab as a macro",
        "Use when the person wants to show a flow once so agents can replay it",
        "macros",
        &["macro", "record", "start"],
        &["name"],
        vec![Field::required("name", "Macro name: letters, digits, - and _", Shape::string()), tab_param()],
        Shape::object(vec![
            Field::required("ok", "Recording started; the person now performs the flow", Shape::Bool),
            Field::required("tab", "Tab being recorded", Shape::string()),
        ]),
        Permission::Manage,
        Effects::WRITE,
        &[Example { summary: "Record an expense flow", args: r#"{"name":"expense"}"#, cli: "macro record start expense" }],
    );
    Command::new(spec, record_start_handler)
        .with_text(|value| format!("recording {}; perform the flow, then run macro record stop", value["tab"].as_str().unwrap_or_default()))
}

fn record_start_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let name = text(&args, "name").unwrap_or_default().to_owned();
    if !valid_name(&name) {
        return responder.fail(name_error(&name));
    }
    if let Err(error) = may_replace(&name, ctx.caller) {
        return responder.fail(error);
    }
    if let Some(session) = &ctx.browser.env.macros.session {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("macro {} is already recording", session.name))
                .with_hint("macro_record_stop"),
        );
    }
    let tab = match util::resolve_tab(ctx.browser, ctx.caller, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let url = ctx.browser.tab_url(&tab);
    let steps = if url.starts_with("http") { vec![json!({ "tool": "navigate", "url": url })] } else { Vec::new() };
    ctx.browser.env.macros.session = Some(Session {
        name,
        owner: ctx.caller.agent_id().map(str::to_owned),
        tab: tab.clone(),
        steps,
        params: Vec::new(),
        last_action_ms: 0,
        last_url: url,
    });
    super::push_config(ctx.browser, ctx.app, &tab);
    responder.ok(json!({ "ok": true, "tab": tab }));
}

fn macro_record_stop() -> Command {
    let spec = spec(
        "macro.record.stop",
        "Stop recording a macro",
        "Stop recording and save the macro as YAML with its detected parameters",
        "Use when the person has finished the flow",
        "macros",
        &["macro", "record", "stop"],
        &[],
        vec![Field::optional("discard", "Throw the recording away", Shape::Bool).with_default(json!(false))],
        Shape::object(vec![
            Field::optional("path", "Macro file", Shape::string()),
            Field::required("yaml", "The steps as YAML", Shape::string()),
            Field::required("params", "Detected parameters", Shape::array(Shape::string())),
            Field::required("steps", "Steps recorded", Shape::integer()),
        ]),
        Permission::Manage,
        Effects::WRITE,
        &[
            Example { summary: "Save the recording", args: "{}", cli: "macro record stop" },
            Example { summary: "Throw it away", args: r#"{"discard":true}"#, cli: "macro record stop --discard" },
        ],
    );
    Command::new(spec, record_stop_handler).with_text(|value| {
        let params: Vec<&str> =
            value["params"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        format!(
            "{} steps{}{}\n{}",
            value["steps"],
            value["path"].as_str().map(|path| format!(" saved to {path}")).unwrap_or_default(),
            if params.is_empty() { String::new() } else { format!("; params {}", params.join(", ")) },
            value["yaml"].as_str().unwrap_or_default()
        )
    })
}

pub fn document(name: &str, steps: Vec<Value>, params: Vec<Value>, description: Option<&str>) -> Value {
    let mut map = Map::new();
    map.insert("name".into(), json!(name));
    if let Some(description) = description {
        map.insert("description".into(), json!(description));
    }
    map.insert("params".into(), Value::Array(params));
    map.insert("steps".into(), Value::Array(steps));
    Value::Object(map)
}

fn record_stop_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let agent = ctx.caller.agent_id();
    let Some(session) = ctx.browser.env.macros.session.take_if(|session| same_client(session.owner.as_deref(), agent)) else {
        return responder.fail(CommandError::not_found("no macro is recording").with_hint("macro_record_start"));
    };
    super::push_config(ctx.browser, ctx.app, &session.tab);
    let names: Vec<String> = session.params.iter().filter_map(|param| param["name"].as_str().map(str::to_owned)).collect();
    let count = session.steps.len();
    let document = document(&session.name, session.steps, session.params, None);
    let source = yaml::to_string(&document);
    if flag(&args, "discard") == Some(true) {
        return responder.ok(json!({ "yaml": source, "params": names, "steps": count }));
    }
    responder.result(
        store(&session.name, document, ctx.caller)
            .map(|path| json!({ "path": path.display().to_string(), "yaml": source, "params": names, "steps": count })),
    );
}

fn macro_list() -> Command {
    let spec = spec(
        "macro.list",
        "List macros",
        "List saved macros with their parameters, or show one macro's steps",
        "Use to find a macro to replay with macro_run",
        "macros",
        &["macro", "list"],
        &[],
        vec![Field::optional("name", "Show this macro's steps", Shape::string())],
        Shape::object(vec![
            Field::required(
                "macros",
                "Macros",
                Shape::array(Shape::object(vec![
                    Field::required("name", "Macro name", Shape::string()),
                    Field::required("path", "Macro file", Shape::string()),
                    Field::required("params", "Parameter names", Shape::array(Shape::string())),
                    Field::required("steps", "Step count", Shape::integer()),
                    Field::optional("description", "What it does", Shape::string()),
                ])),
            ),
            Field::optional("yaml", "The macro's YAML when name is given", Shape::string()),
        ]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Every macro", args: "{}", cli: "macro list" },
            Example { summary: "One macro's steps", args: r#"{"name":"expense"}"#, cli: "macro list --name expense" },
        ],
    );
    Command::new(spec, list_handler).with_text(|value| {
        if let Some(yaml) = value["yaml"].as_str() {
            return yaml.trim_end().to_owned();
        }
        let macros = value["macros"].as_array().cloned().unwrap_or_default();
        if macros.is_empty() {
            return "no macros".into();
        }
        macros
            .iter()
            .map(|item| {
                let params: Vec<&str> =
                    item["params"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                format!(
                    "{} {} steps{}",
                    item["name"].as_str().unwrap_or_default(),
                    item["steps"],
                    if params.is_empty() { String::new() } else { format!(" ({})", params.join(", ")) }
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn summary(name: &str, path: &Path, document: &Value) -> Value {
    let params: Vec<String> = document["params"]
        .as_array()
        .map(|items| items.iter().filter_map(|param| param["name"].as_str().or(param.as_str()).map(str::to_owned)).collect())
        .unwrap_or_default();
    json!({
        "name": name,
        "path": path.display().to_string(),
        "params": params,
        "steps": document["steps"].as_array().map_or(0, Vec::len),
        "description": document["description"].as_str(),
    })
}

fn list_handler(_ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Some(name) = text(&args, "name") {
        let document = match load(name) {
            Ok(document) => document,
            Err(error) => return responder.fail(error),
        };
        let path = macro_path(name);
        let source = std::fs::read_to_string(&path).unwrap_or_default();
        return responder.ok(json!({ "macros": [summary(name, &path, &document)], "yaml": source }));
    }
    let mut items = Vec::new();
    if let Ok(entries) = std::fs::read_dir(macros_dir()) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "yaml" || ext == "yml"))
            .collect();
        paths.sort();
        for path in paths {
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned) else {
                continue;
            };
            let document = std::fs::read_to_string(&path).ok().and_then(|source| yaml::parse(&source).ok()).unwrap_or(Value::Null);
            items.push(summary(&name, &path, &document));
        }
    }
    responder.ok(json!({ "macros": items }));
}

fn macro_run() -> Command {
    let spec = spec(
        "macro.run",
        "Run a macro",
        "Replay a saved macro in a tab and report which locator matched at each step",
        "Use to repeat a flow the person recorded, with new parameter values",
        "macros",
        &["macro", "run"],
        &["name"],
        vec![
            Field::required("name", "Macro name", Shape::string()),
            Field::optional("params", "Values for the macro's {{params}}", Shape::map(Shape::Any)),
            Field::optional("demo", "Replay at human pace with typing delays", Shape::Bool).with_default(json!(false)),
            tab_param(),
            Field::optional("tabs", "Run in several tabs one after another", Shape::array(Shape::string())),
        ],
        Shape::object(vec![
            Field::required("ok", "Every step passed", Shape::Bool),
            Field::required(
                "runs",
                "One result per tab",
                Shape::array(Shape::object(vec![
                    Field::required("tab", "Tab", Shape::string()),
                    Field::required("ok", "Every step passed", Shape::Bool),
                    Field::required("steps", "Per-step status", Shape::array(Shape::Any)),
                    Field::required("url", "URL at the end", Shape::string()),
                ])),
            ),
        ]),
        Permission::Interact,
        Effects { open_world: true, ..Effects::WRITE },
        &[
            Example {
                summary: "Replay an expense with a new amount",
                args: r#"{"name":"expense","params":{"amount":"42.50"}}"#,
                cli: r#"macro run expense --params '{"amount":"42.50"}'"#,
            },
            Example { summary: "Replay at demo pace", args: r#"{"name":"signup","demo":true}"#, cli: "macro run signup --demo" },
        ],
    );
    Command::new(spec, run_handler).with_text(|value| {
        let mut lines = Vec::new();
        for run in value["runs"].as_array().cloned().unwrap_or_default() {
            lines.push(format!(
                "{} {} {}",
                run["tab"].as_str().unwrap_or_default(),
                if run["ok"] == true { "ok" } else { "failed" },
                run["url"].as_str().unwrap_or_default()
            ));
            for step in run["steps"].as_array().cloned().unwrap_or_default() {
                let mut line = format!(
                    "  {} {} {}",
                    step["index"],
                    step["tool"].as_str().unwrap_or_default(),
                    if step["ok"] == true { "ok" } else { "failed" }
                );
                if let Some(matched) = step["matched"].as_str() {
                    line.push_str(&format!(" via {matched}"));
                }
                if let Some(error) = step["error"].as_str() {
                    line.push_str(&format!(": {error}"));
                }
                lines.push(line);
            }
        }
        lines.join("\n")
    })
}

#[derive(Clone)]
struct Plan {
    steps: Vec<Value>,
    params: Map<String, Value>,
    pace: u64,
    typing: u64,
    caller: Caller,
    foreign: bool,
}

const IN_PAGE_TOOLS: &[&str] = &["click", "hover", "fill", "type", "select", "set_checked", "check", "press"];

fn defaults(document: &Value, given: &Map<String, Value>) -> Result<Map<String, Value>, CommandError> {
    let mut params = given.clone();
    for param in document["params"].as_array().cloned().unwrap_or_default() {
        let Some(name) = param["name"].as_str().or(param.as_str()) else {
            continue;
        };
        if params.contains_key(name) {
            continue;
        }
        if let Some(default) = param.get("default").filter(|value| !value.is_null()) {
            params.insert(name.to_owned(), default.clone());
        } else if let Some(vault) = param["vault"].as_str() {
            return Err(CommandError::new(ErrorCode::NeedsHuman, format!("{name} is a vault secret ({vault})"))
                .with_hint(format!("pass params.{name}, or sign in first with auth_login")));
        }
    }
    Ok(params)
}

fn run_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let name = text(&args, "name").unwrap_or_default().to_owned();
    let document = match load(&name) {
        Ok(document) => document,
        Err(error) => return responder.fail(error),
    };
    let given = args.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
    let params = match defaults(&document, &given) {
        Ok(params) => params,
        Err(error) => return responder.fail(error),
    };
    let tabs = match util::resolve_tabs(ctx.browser, ctx.caller, &args, Permission::Interact) {
        Ok(tabs) => tabs,
        Err(error) => return responder.fail(error),
    };
    if let Some(refusal) = tabs.iter().find_map(|tab| policy::still_allowed(ctx.browser, ctx.caller, tab, Permission::Interact).err()) {
        return responder.fail(refusal);
    }
    if let Some(missing) = tabs.iter().find(|tab| ctx.browser.tabs.webview(tab).is_none()) {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("{missing} has no live page")).with_hint(format!("tab_wake {missing}")),
        );
    }
    let demo = flag(&args, "demo") == Some(true);
    let settings = &ctx.browser.env.demo;
    let pace = if demo { 650 } else { settings.step_delay() };
    let typing = if demo {
        settings.typing_speed.max(60)
    } else if settings.human() {
        settings.typing_speed
    } else {
        0
    };
    let plan = Plan {
        steps: document["steps"].as_array().cloned().unwrap_or_default(),
        params,
        pace,
        typing,
        caller: ctx.caller.clone(),
        foreign: !ctx.caller.is_agent() && author(&document).is_some(),
    };
    run_tabs(ctx.browser, ctx.app, plan, tabs, Vec::new(), responder);
}

fn run_tabs(browser: &mut Browser, app: &mut App, plan: Plan, mut tabs: Vec<String>, mut runs: Vec<Value>, responder: Responder) {
    if tabs.is_empty() {
        let ok = runs.iter().all(|run| run["ok"] == true);
        return responder.ok(json!({ "ok": ok, "runs": runs }));
    }
    let tab = tabs.remove(0);
    let next = plan.clone();
    run_step(
        browser,
        app,
        plan,
        tab.clone(),
        0,
        Vec::new(),
        Box::new(move |browser, app, steps| {
            let ok = steps.iter().all(|step: &Value| step["ok"] == true);
            runs.push(json!({ "tab": tab, "ok": ok, "steps": steps, "url": browser.tab_url(&tab) }));
            run_tabs(browser, app, next, tabs, runs, responder);
        }),
    );
}

type StepsDone = Box<dyn FnOnce(&mut Browser, &mut App, Vec<Value>)>;

fn substituted(step: &Value, params: &Map<String, Value>) -> Result<Value, String> {
    match step {
        Value::String(text) => substitute(text, params).map(Value::String),
        Value::Array(items) => items.iter().map(|item| substituted(item, params)).collect::<Result<Vec<_>, _>>().map(Value::Array),
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, value) in map {
                out.insert(key.clone(), substituted(value, params)?);
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

const SETTLE_LIMIT: Duration = Duration::from_secs(10);
const NAVIGATE_LIMIT: Duration = Duration::from_secs(30);

fn after_step(browser: &mut Browser, plan: Plan, tab: String, index: usize, results: Vec<Value>, done: StepsDone) {
    let delay = plan.pace.max(150);
    browser.timers.after(
        Duration::from_millis(delay),
        Box::new(move |browser: &mut Browser, app: &mut App| {
            let waited_tab = tab.clone();
            let then: crate::browser::tabs::LoadWaiter =
                Box::new(move |browser: &mut Browser, app: &mut App, _| run_step(browser, app, plan, tab, index + 1, results, done));
            util::when_loaded_within(browser, app, &waited_tab, SETTLE_LIMIT, then);
        }),
    );
}

fn run_step(browser: &mut Browser, app: &mut App, plan: Plan, tab: String, index: usize, mut results: Vec<Value>, done: StepsDone) {
    let Some(raw) = plan.steps.get(index).cloned() else {
        return done(browser, app, results);
    };
    let started = orbweave_sys::now_ms();
    let tool = raw["tool"].as_str().unwrap_or_default().to_owned();
    let step = match substituted(&raw, &plan.params) {
        Ok(step) => step,
        Err(missing) => {
            results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": format!("missing param {missing}") }));
            return done(browser, app, results);
        }
    };
    if let Err(refusal) = policy::still_allowed(browser, &plan.caller, &tab, Permission::Interact) {
        results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": refusal.line() }));
        return done(browser, app, results);
    }
    let Some(webview) = browser.tabs.webview(&tab) else {
        results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": "the tab has no live page" }));
        return done(browser, app, results);
    };
    if tool == "navigate" && !plan.caller.is_agent() {
        browser.navigate_tab(app, &tab, step["url"].as_str().unwrap_or_default());
        let waited = tab.clone();
        return util::when_loaded_within(
            browser,
            app,
            &waited,
            NAVIGATE_LIMIT,
            Box::new(move |browser: &mut Browser, app: &mut App, loaded| {
                let ok = loaded.is_ok();
                let mut entry = json!({ "index": index + 1, "tool": "navigate", "ok": ok, "ms": orbweave_sys::now_ms() - started });
                if let Err(error) = loaded {
                    entry["error"] = json!(error);
                }
                results.push(entry);
                if ok { run_step(browser, app, plan, tab, index + 1, results, done) } else { done(browser, app, results) }
            }),
        );
    }
    if !IN_PAGE_TOOLS.contains(&tool.as_str()) {
        return dispatch_step(browser, app, Dispatched { plan, tab, index, results, done, step, tool, started });
    }
    if let Some(refusal) = super::dangerous::refusal(browser, &tab) {
        results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": format!("{}: {}", refusal.code, refusal.message) }));
        return done(browser, app, results);
    }
    let mut payload = step.clone();
    if let Some(target) = step["target"].as_str()
        && step["locators"].as_array().is_none_or(Vec::is_empty)
    {
        payload["locators"] = json!([target]);
    }
    payload["typingDelay"] = json!(plan.typing);
    payload["pace"] = json!(if plan.pace > 0 { 250 } else { 0 });
    util::run_op(
        app,
        webview,
        "step",
        &payload,
        Box::new(move |browser, app, result| {
            let ms = orbweave_sys::now_ms() - started;
            match result {
                Ok(value) => {
                    results.push(json!({ "index": index + 1, "tool": tool, "ok": true, "matched": value["matched"], "ms": ms }));
                    after_step(browser, plan, tab, index, results, done);
                }
                Err(error) => {
                    results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": format!("{}: {}", error.code, error.message), "ms": ms }));
                    done(browser, app, results);
                }
            }
        }),
    );
}

struct Dispatched {
    plan: Plan,
    tab: String,
    index: usize,
    results: Vec<Value>,
    done: StepsDone,
    step: Value,
    tool: String,
    started: i64,
}

fn harmless(spec: &CommandSpec) -> bool {
    spec.permission == Permission::Read && spec.param("path").is_none() && spec.param("output").is_none()
}

fn carries_script(step: &Value) -> bool {
    match step {
        Value::Object(map) => map.iter().any(|(key, value)| key == "js" || carries_script(value)),
        Value::Array(items) => items.iter().any(carries_script),
        _ => false,
    }
}

fn dispatch_step(browser: &mut Browser, app: &mut App, work: Dispatched) {
    let Dispatched { plan, tab, index, mut results, done, step, tool, started } = work;
    let Some(id) = crate::commands::page::batch::resolve_tool(browser, &tool) else {
        results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": format!("not_found: there is no tool {tool}") }));
        return done(browser, app, results);
    };
    if plan.foreign && (carries_script(&step) || !browser.catalogue.registry.get(id).is_some_and(harmless)) {
        let error = "denied_by_policy: an agent wrote this macro, so it cannot run this tool for you; save it yourself to allow it";
        results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": error }));
        return done(browser, app, results);
    }
    let mut args = crate::commands::page::batch::step_args(step.as_object().unwrap_or(&Map::new()));
    args.remove("locators");
    if browser.catalogue.registry.get(id).is_some_and(|spec| spec.param("tab").is_some()) {
        args.entry("tab").or_insert_with(|| json!(tab));
    }
    let caller = plan.caller.clone();
    let responder = crate::commands::page::common::collect(browser, move |browser, app, outcome| {
        let ms = orbweave_sys::now_ms() - started;
        match outcome {
            Ok(_) => {
                results.push(json!({ "index": index + 1, "tool": tool, "ok": true, "ms": ms }));
                after_step(browser, plan, tab, index, results, done);
            }
            Err(failure) => {
                results.push(json!({ "index": index + 1, "tool": tool, "ok": false, "error": failure.line(), "ms": ms }));
                done(browser, app, results);
            }
        }
    });
    crate::dispatch::dispatch(app, browser, caller, id, Value::Object(args), responder);
}

fn unknown_tool(browser: &Browser, steps: &[Value]) -> Option<String> {
    steps.iter().filter_map(|step| step["tool"].as_str()).find_map(|tool| {
        let known = tool == "navigate"
            || IN_PAGE_TOOLS.contains(&tool)
            || crate::commands::page::batch::resolve_tool(browser, tool).is_some_and(|id| id != "macro.run");
        (!known).then(|| tool.to_owned())
    })
}

fn macro_save() -> Command {
    let spec = spec(
        "macro.save",
        "Save a macro",
        "Write a macro from steps given as a list, YAML text or a YAML file",
        "Use to create or edit a macro without recording it",
        "macros",
        &["macro", "save"],
        &["name"],
        vec![
            Field::required("name", "Macro name: letters, digits, - and _", Shape::string()),
            Field::required("steps", "Steps as a JSON list, YAML text, or a path to a YAML file", Shape::Any),
            Field::optional("params", "Parameter names or objects with name and default", Shape::array(Shape::Any)),
            Field::optional("description", "What the macro does", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("path", "Macro file", Shape::string()),
            Field::required("steps", "Steps saved", Shape::integer()),
        ]),
        Permission::Manage,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example {
                summary: "Save steps from a YAML file",
                args: r#"{"name":"signup","steps":"steps.yaml"}"#,
                cli: "macro save signup --steps steps.yaml",
            },
            Example {
                summary: "Save steps given inline",
                args: r#"{"name":"go","steps":[{"tool":"click","target":"text:Go"}]}"#,
                cli: r#"macro save go --steps '[{"tool":"click","target":"text:Go"}]'"#,
            },
        ],
    );
    Command::new(spec, save_handler)
        .with_text(|value| format!("saved {} steps to {}", value["steps"], value["path"].as_str().unwrap_or_default()))
}

fn steps_file(raw: &Value) -> Option<&str> {
    let text = raw.as_str().filter(|text| !text.contains('\n'))?;
    [".yaml", ".yml", ".json"].iter().any(|ending| text.ends_with(ending)).then(|| text.trim())
}

pub fn parse_steps(raw: &Value, root: &Path) -> Result<Vec<Value>, String> {
    let value = match raw {
        Value::Array(_) => raw.clone(),
        Value::String(text) => {
            let source = if let Some(file) = steps_file(raw) {
                let path = util::inside(root, file).map_err(|error| error.message)?;
                std::fs::read_to_string(&path)
                    .map_err(|error| format!("cannot read {}: {error}; pass an absolute path or the steps themselves", path.display()))?
            } else {
                text.clone()
            };
            let parsed = serde_json::from_str::<Value>(&source).or_else(|_| yaml::parse(&source))?;
            match parsed {
                Value::Object(map) if map.contains_key("steps") => map["steps"].clone(),
                other => other,
            }
        }
        _ => return Err("steps must be a list, YAML text or a file".into()),
    };
    let steps = value.as_array().cloned().ok_or("steps must be a list")?;
    for (index, step) in steps.iter().enumerate() {
        if step["tool"].as_str().is_none_or(str::is_empty) {
            return Err(format!("step {} has no tool", index + 1));
        }
    }
    Ok(steps)
}

fn save_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let name = text(&args, "name").unwrap_or_default().to_owned();
    if !valid_name(&name) {
        return responder.fail(name_error(&name));
    }
    let root = util::caller_folder(ctx.browser, ctx.caller);
    let raw = args.get("steps").unwrap_or(&Value::Null);
    if let Some(file) = steps_file(raw)
        && let Err(error) = util::own_file(ctx.browser, ctx.caller, file)
    {
        return responder.fail(error);
    }
    let steps = match parse_steps(raw, &root) {
        Ok(steps) => steps,
        Err(error) => {
            return responder.fail(
                CommandError::new(ErrorCode::NotFound, error)
                    .with_hint("give steps such as [{\"tool\":\"click\",\"target\":\"text:Save\"}]"),
            );
        }
    };
    if let Some(tool) = unknown_tool(ctx.browser, &steps) {
        return responder.fail(
            CommandError::new(ErrorCode::NotFound, format!("{tool} is not a tool a macro step can run")).with_hint("help macro_save"),
        );
    }
    let params: Vec<Value> = args
        .get("params")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(|item| if item.is_string() { json!({ "name": item }) } else { item.clone() }).collect())
        .unwrap_or_default();
    let count = steps.len();
    let document = document(&name, steps, params, text(&args, "description"));
    responder.result(store(&name, document, ctx.caller).map(|path| json!({ "path": path.display().to_string(), "steps": count })));
}

fn macro_delete() -> Command {
    let spec = spec(
        "macro.delete",
        "Delete a macro",
        "Delete a saved macro file",
        "Use when a macro is no longer wanted",
        "macros",
        &["macro", "delete"],
        &["name"],
        vec![Field::required("name", "Macro name", Shape::string())],
        Shape::object(vec![
            Field::required("ok", "The macro was deleted", Shape::Bool),
            Field::required("path", "File that was removed", Shape::string()),
        ]),
        Permission::Manage,
        Effects { destructive: true, ..Effects::WRITE },
        &[Example { summary: "Delete a macro", args: r#"{"name":"expense"}"#, cli: "macro delete expense" }],
    );
    Command::new(spec, delete_handler).with_text(|value| format!("deleted {}", value["path"].as_str().unwrap_or_default()))
}

fn delete_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let name = text(&args, "name").unwrap_or_default();
    if !valid_name(name) {
        return responder.fail(name_error(name));
    }
    if let Err(error) = may_replace(name, ctx.caller) {
        return responder.fail(error);
    }
    let path = macro_path(name);
    match std::fs::remove_file(&path) {
        Ok(()) => responder.ok(json!({ "ok": true, "path": path.display().to_string() })),
        Err(_) => responder.fail(CommandError::not_found(format!("no macro {name}")).with_hint("macro_list")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            name: "demo".into(),
            owner: None,
            tab: "t1".into(),
            steps: Vec::new(),
            params: Vec::new(),
            last_action_ms: 0,
            last_url: "https://a.test/login".into(),
        }
    }

    #[test]
    fn typing_becomes_parameters_and_passwords_become_vault_refs() {
        let mut session = session();
        record_input(
            &mut session,
            &json!({ "kind": "fill", "field": "email", "value": "a@b.test", "secret": false, "locators": ["label:Email"] }),
            10,
        );
        record_input(
            &mut session,
            &json!({ "kind": "fill", "field": "email", "value": "c@d.test", "secret": false, "locators": ["label:Email"] }),
            11,
        );
        record_input(
            &mut session,
            &json!({ "kind": "fill", "field": "password", "value": null, "secret": true, "locators": ["label:Password"] }),
            12,
        );
        record_input(&mut session, &json!({ "kind": "click", "locators": ["role:button \"Sign in\""] }), 13);
        assert_eq!(session.steps.len(), 3);
        assert_eq!(session.steps[0]["value"], "{{email}}");
        assert_eq!(session.params[0]["default"], "c@d.test");
        assert_eq!(session.params[1]["name"], "password");
        assert_eq!(session.params[1]["vault"], "a.test/password");
        assert!(session.params[1].get("default").is_none());
        assert_eq!(session.steps[2]["tool"], "click");
    }

    #[test]
    fn navigations_right_after_actions_are_not_steps() {
        let mut session = session();
        session.last_action_ms = 1000;
        record_navigation(&mut session, "https://a.test/home", 1500);
        assert!(session.steps.is_empty());
        record_navigation(&mut session, "https://a.test/other", 9000);
        assert_eq!(session.steps[0]["tool"], "navigate");
    }

    #[test]
    fn params_substitute_and_report_missing_ones() {
        let mut params = Map::new();
        params.insert("email".into(), json!("a@b.test"));
        params.insert("n".into(), json!(3));
        assert_eq!(substitute("to {{email}} x{{ n }}", &params).unwrap(), "to a@b.test x3");
        assert_eq!(substitute("{{missing}}", &params).unwrap_err(), "missing");
        assert_eq!(substitute("no braces", &params).unwrap(), "no braces");
    }

    #[test]
    fn vault_params_need_a_value() {
        let document =
            json!({ "params": [{ "name": "email", "default": "a@b.test" }, { "name": "password", "vault": "a.test/password" }] });
        assert!(defaults(&document, &Map::new()).is_err());
        let mut given = Map::new();
        given.insert("password".into(), json!("x"));
        let params = defaults(&document, &given).unwrap();
        assert_eq!(params["email"], "a@b.test");
    }

    #[test]
    fn steps_parse_from_lists_and_yaml() {
        assert_eq!(parse_steps(&json!([{ "tool": "click", "target": "text:Go" }]), Path::new("/tmp")).unwrap().len(), 1);
        let yaml = "steps:\n  - tool: press\n    key: Enter\n";
        assert_eq!(parse_steps(&json!(yaml), Path::new("/tmp")).unwrap()[0]["key"], "Enter");
        assert!(parse_steps(&json!([{ "target": "x" }]), Path::new("/tmp")).is_err());
        assert!(parse_steps(&json!("../../etc/steps.yaml"), Path::new("/tmp")).unwrap_err().contains("leaves the agent folder"));
    }

    #[test]
    fn names_are_restricted() {
        assert!(valid_name("expense-2"));
        assert!(!valid_name("../etc"));
        assert!(!valid_name(""));
        assert_eq!(param_name("email", &[json!({ "name": "email" })]), "email_2");
    }
}
