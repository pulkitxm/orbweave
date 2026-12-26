use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::common::{Access, collect, pick_tab, spec, text, whole};
use super::engine;
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Failure};

pub const RETURNS: &[&str] = &["last", "each", "none", "final_snapshot"];
pub const COLLECT: &[&str] = &["last", "each"];
const NESTED: &[&str] = &["run", "parallel", "map"];
const STEP_KEYS: &[&str] = &["tool", "as", "if", "optional"];

pub fn commands() -> Vec<Command> {
    vec![run(), parallel(), map()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Return {
    Last,
    Each,
    None,
    FinalSnapshot,
}

impl Return {
    pub fn parse(raw: Option<&str>) -> Return {
        match raw {
            Some("each") => Return::Each,
            Some("none") => Return::None,
            Some("final_snapshot") => Return::FinalSnapshot,
            _ => Return::Last,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<Value>,
    pub stop_on_error: bool,
    pub settle: Option<String>,
    pub returns: Return,
    pub tab: Option<String>,
    pub item: Option<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<Value>,
    pub outputs: Vec<Value>,
    pub last: Option<(String, Value)>,
    pub failure: Option<Failure>,
    pub failed: usize,
    pub saved: HashMap<String, Value>,
}

type Done = Box<dyn FnOnce(&mut Browser, &mut App, Report)>;

pub fn resolve_tool(browser: &Browser, tool: &str) -> Option<&'static str> {
    let registry = &browser.catalogue.registry;
    registry.get(tool).or_else(|| registry.by_tool_name(tool)).map(|spec| spec.id)
}

pub fn saved_value(saved: &HashMap<String, Value>, item: Option<&str>, raw: &str) -> Option<Value> {
    let name = raw.strip_prefix('$')?;
    if name == "item" {
        return item.map(|item| json!(item));
    }
    let (head, path) = match name.split_once('.') {
        Some((head, path)) => (head, Some(path)),
        None => (name, None),
    };
    let value = saved.get(head)?;
    if let Some(path) = path {
        let pointer = format!("/{}", path.replace('.', "/"));
        return value.pointer(&pointer).cloned().or_else(|| value.get("result").and_then(|result| result.pointer(&pointer)).cloned());
    }
    if let Some(reference) = value.get("ref").filter(|reference| reference.is_string()) {
        return Some(reference.clone());
    }
    if let Some(first) =
        value.get("matches").and_then(Value::as_array).and_then(|matches| matches.first()).and_then(|first| first.get("ref"))
    {
        return Some(first.clone());
    }
    if let Some(reference) = value.pointer("/result/ref").filter(|reference| reference.is_string()) {
        return Some(reference.clone());
    }
    Some(value.clone())
}

pub fn substitute(value: &mut Value, saved: &HashMap<String, Value>, item: Option<&str>) {
    match value {
        Value::String(raw) if raw.contains("$item") && raw != "$item" && item.is_some() => {
            *raw = raw.replace("$item", item.unwrap_or_default());
        }
        Value::String(raw) if raw.starts_with('$') => {
            if let Some(found) = saved_value(saved, item, raw) {
                *value = found;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item_value| substitute(item_value, saved, item)),
        Value::Object(map) => map.values_mut().for_each(|item_value| substitute(item_value, saved, item)),
        _ => {}
    }
}

pub fn step_args(step: &Map<String, Value>) -> Map<String, Value> {
    step.iter().filter(|(key, _)| !STEP_KEYS.contains(&key.as_str())).map(|(key, value)| (key.clone(), value.clone())).collect()
}

fn first_line(browser: &Browser, id: &str, value: &Value) -> String {
    match browser.catalogue.texts.get(id) {
        Some(render) => render(value).lines().next().unwrap_or_default().to_owned(),
        None => String::new(),
    }
}

fn rest_lines(browser: &Browser, id: &str, value: &Value) -> String {
    match browser.catalogue.texts.get(id) {
        Some(render) => render(value).split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or_default(),
        None => String::new(),
    }
}

pub fn run_steps(browser: &mut Browser, app: &mut App, caller: Caller, plan: Rc<Plan>, index: usize, mut report: Report, done: Done) {
    let Some(step) = plan.steps.get(index).cloned() else {
        return done(browser, app, report);
    };
    let number = index + 1;
    let Some(step) = step.as_object().cloned() else {
        report.failure = Some(Failure::Usage(format!("step {number} is not an object")));
        return done(browser, app, report);
    };
    let tool = step.get("tool").and_then(Value::as_str).unwrap_or_default().to_owned();
    let optional = step.get("optional").and_then(Value::as_bool).unwrap_or(false);
    let Some(id) = resolve_tool(browser, &tool) else {
        report.failure = Some(Failure::Usage(format!("step {number}: unknown tool {tool:?}")));
        return done(browser, app, report);
    };
    if NESTED.contains(&id) {
        report.failure = Some(Failure::Usage(format!("step {number}: {id} cannot run inside a batch")));
        return done(browser, app, report);
    }
    let spec = browser.catalogue.registry.get(id).cloned().expect("registered");
    let mut args = step_args(&step);
    let mut as_value = Value::Object(args.clone());
    substitute(&mut as_value, &report.saved, plan.item.as_deref());
    if let Value::Object(map) = as_value {
        args = map;
    }
    if spec.param("tab").is_some()
        && !args.contains_key("tab")
        && let Some(tab) = &plan.tab
    {
        args.insert("tab".into(), json!(tab));
    }
    if spec.param("settle").is_some()
        && !args.contains_key("settle")
        && let Some(settle) = &plan.settle
    {
        args.insert("settle".into(), json!(settle));
    }
    let last = index + 1 == plan.steps.len();
    if spec.param("quiet").is_some() && !args.contains_key("quiet") && !last && plan.returns != Return::Each {
        args.insert("quiet".into(), json!(true));
    }
    let step_ctx = Step { caller, plan, index, id, args, name: step.get("as").and_then(Value::as_str).map(str::to_owned), optional, done };
    let condition = step.get("if").and_then(Value::as_str).map(str::to_owned);
    let Some(condition) = condition else {
        return dispatch_step(browser, app, step_ctx, report);
    };
    let Some(target) = condition.strip_prefix("exists:").map(str::to_owned) else {
        report.failure = Some(Failure::Usage(format!("step {number}: if must look like exists:<target>")));
        return (step_ctx.done)(browser, app, report);
    };
    let probe = match step_ctx.args.get("tab") {
        Some(tab) => json!({ "tab": tab }),
        None => json!({}),
    };
    let tab = match pick_tab(browser, &step_ctx.caller, &probe, Access::Read) {
        Ok(tab) => tab,
        Err(error) => {
            report.failure = Some(Failure::Command(error));
            return (step_ctx.done)(browser, app, report);
        }
    };
    engine::call(
        browser,
        app,
        &tab,
        "wait",
        json!({ "target": target, "state": "attached", "timeout_ms": 0 }),
        Box::new(move |browser, app, found| {
            if found.is_ok() {
                return dispatch_step(browser, app, step_ctx, report);
            }
            report
                .lines
                .push(json!({ "step": number, "tool": step_ctx.id, "status": "skipped", "line": format!("{target} is not on the page") }));
            run_steps(browser, app, step_ctx.caller, step_ctx.plan, index + 1, report, step_ctx.done);
        }),
    );
}

struct Step {
    caller: Caller,
    plan: Rc<Plan>,
    index: usize,
    id: &'static str,
    args: Map<String, Value>,
    name: Option<String>,
    optional: bool,
    done: Done,
}

fn dispatch_step(browser: &mut Browser, app: &mut App, step: Step, mut report: Report) {
    let Step { caller, plan, index, id, args, name, optional, done } = step;
    let number = index + 1;
    let dispatch_caller = caller.clone();
    let responder = collect(browser, move |browser, app, outcome| {
        match outcome {
            Ok(value) => {
                let line = first_line(browser, id, &value);
                let mut line = json!({ "step": number, "tool": id, "status": "ok", "line": line });
                let detail = if plan.returns == Return::Each { rest_lines(browser, id, &value) } else { String::new() };
                if !detail.is_empty() {
                    line["detail"] = json!(detail);
                }
                report.lines.push(line);
                if let Some(name) = &name {
                    report.saved.insert(name.clone(), value.clone());
                }
                report.outputs.push(value.clone());
                report.last = Some((id.to_owned(), value));
            }
            Err(failure) => {
                report.lines.push(
                    json!({ "step": number, "tool": id, "status": if optional { "skipped" } else { "error" }, "line": failure.line() }),
                );
                report.outputs.push(json!({ "error": failure.to_value() }));
                if !optional {
                    report.failed += 1;
                    if plan.stop_on_error {
                        report.failure = Some(failure);
                        return done(browser, app, report);
                    }
                }
            }
        }
        run_steps(browser, app, caller, plan, index + 1, report, done);
    });
    crate::dispatch::dispatch(app, browser, dispatch_caller, id, Value::Object(args), responder);
}

fn steps_field() -> Field {
    Field::required(
        "steps",
        "Steps, each {tool, ...arguments}; tool is any orbweave tool, also one that is not in your list. Extra keys: as (a name for later $name use), if (exists:<target>) and optional",
        Shape::array_len(Shape::map(Shape::Any), 1, Some(100)),
    )
}

pub fn plan_from(args: &Value, tab: Option<String>, item: Option<String>) -> Plan {
    Plan {
        steps: args.get("steps").and_then(Value::as_array).cloned().unwrap_or_default(),
        stop_on_error: args.get("stopOnError").and_then(Value::as_bool).unwrap_or(true),
        settle: text(args, "settle").map(str::to_owned),
        returns: Return::parse(text(args, "return")),
        tab,
        item,
    }
}

fn report_value(browser: &Browser, plan: &Plan, report: &Report) -> Value {
    let mut out = json!({ "steps": report.lines, "completed": report.lines.iter().filter(|line| line["status"] == "ok").count(), "failed": report.failed });
    match plan.returns {
        Return::Each => out["outputs"] = json!(report.outputs),
        Return::Last => {
            if let Some((id, value)) = &report.last {
                out["result"] = value.clone();
                let rest = rest_lines(browser, id, value);
                if !rest.is_empty() {
                    out["detail"] = json!(rest);
                }
            }
        }
        Return::None | Return::FinalSnapshot => {}
    }
    out
}

pub fn run() -> Command {
    let spec = CommandSpec {
        params: vec![
            steps_field(),
            Field::optional("tab", "Tab the steps act on unless a step names its own", Shape::string()),
            Field::optional("stopOnError", "Stop at the first failing step", Shape::Bool).with_default(json!(true)),
            Field::optional("settle", "Settle mode for every step that takes one", Shape::string()),
            Field::optional("return", "last, each, none or final_snapshot", Shape::one_of(RETURNS)).with_default(json!("last")),
        ],
        output: Shape::object(vec![
            Field::required("steps", "One status line per step", Shape::array(Shape::Any)),
            Field::required("completed", "Steps that succeeded", Shape::integer()),
            Field::required("failed", "Steps that failed", Shape::integer()),
            Field::optional("result", "Output of the last step", Shape::Any),
            Field::optional("outputs", "Output of every step", Shape::array(Shape::Any)),
            Field::optional("snapshot", "Final snapshot text", Shape::string()),
        ]),
        permission: Permission::Interact,
        effects: super::common::ACT,
        examples: &[Example {
            summary: "Fill and submit in one call",
            args: r#"{"tab":"t7","steps":[{"tool":"fill","target":"@e3","value":"ada","submit":true}]}"#,
            cli: "run --tab t7 --steps '{\"tool\":\"fill\",\"target\":\"@e3\",\"value\":\"ada\",\"submit\":true}'",
        }],
        ..spec(
            "run",
            &["run"],
            "page-batch",
            "Run steps",
            "Run several tool calls in one round trip and get one status line per step",
            "Use for any known sequence of two or more actions on one tab",
        )
    };
    Command::new(spec, run_handler).with_text(run_text)
}

fn run_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").map(str::to_owned);
    if let Some(tab) = &tab
        && let Err(error) = super::common::check_access(ctx.browser, ctx.caller, tab, Access::Write)
    {
        return responder.fail(error);
    }
    let plan = Rc::new(plan_from(&args, tab, None));
    let caller = ctx.caller.clone();
    let finish_plan = Rc::clone(&plan);
    let snapshot_caller = caller.clone();
    run_steps(
        ctx.browser,
        ctx.app,
        caller,
        plan,
        0,
        Report::default(),
        Box::new(move |browser, app, report| {
            if let Some(failure) = report.failure.clone()
                && report.lines.is_empty()
            {
                return responder.send(Err(failure));
            }
            let mut value = report_value(browser, &finish_plan, &report);
            if report.failure.is_some() {
                value["stopped"] = json!(true);
            }
            if finish_plan.returns != Return::FinalSnapshot {
                return responder.ok(value);
            }
            let mut snapshot_args = json!({});
            if let Some(tab) = &finish_plan.tab {
                snapshot_args["tab"] = json!(tab);
            }
            let snapshot_responder = collect(browser, move |browser, _app, outcome| {
                if let Ok(snapshot) = outcome {
                    let text = browser.catalogue.texts.get("snapshot").map(|render| render(&snapshot)).unwrap_or_default();
                    value["snapshot"] = json!(text);
                }
                responder.ok(value);
            });
            crate::dispatch::dispatch(app, browser, snapshot_caller, "snapshot", snapshot_args, snapshot_responder);
        }),
    );
}

pub fn run_text(value: &Value) -> String {
    let mut lines: Vec<String> = value
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .map(|step| {
                    let get = |key: &str| step.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                    let line = format!(
                        "{} {} {}: {}",
                        step.get("step").and_then(Value::as_u64).unwrap_or(0),
                        get("status"),
                        get("tool"),
                        get("line")
                    )
                    .trim_end_matches(": ")
                    .to_owned();
                    match get("detail") {
                        detail if detail.is_empty() => line,
                        detail => format!("{line}\n{detail}"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if value.get("stopped").and_then(Value::as_bool) == Some(true) {
        lines.push("stopped at the first error".into());
    }
    for key in ["detail", "snapshot"] {
        if let Some(text) = value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()) {
            lines.push(text.to_owned());
        }
    }
    lines.join("\n")
}

struct Pool {
    items: Vec<Item>,
    next: usize,
    running: usize,
    results: Vec<Option<Value>>,
    responder: Option<Responder>,
    previous: Option<String>,
}

#[derive(Clone)]
enum Item {
    Url(String),
    Tab(String),
}

#[derive(Clone)]
struct Batch {
    caller: Caller,
    args: Value,
    close: bool,
    space: Option<String>,
    collect_each: bool,
}

pub fn parallel() -> Command {
    let spec = CommandSpec {
        params: vec![
            Field::optional("urls", "Pages to open, one background tab each", Shape::array_len(Shape::string(), 1, Some(200))),
            Field::optional("tabs", "Existing tabs to run on", Shape::array_len(Shape::string(), 1, Some(200))),
            steps_field(),
            Field::optional("concurrency", "Tabs working at once", Shape::int_range(1, 16)).with_default(json!(4)),
            Field::optional("space", "Space whose sign-ins the new tabs use", Shape::string()),
            Field::optional("close", "Close tabs opened for urls afterwards", Shape::Bool).with_default(json!(true)),
            Field::optional("collect", "last or each step output per tab", Shape::one_of(COLLECT)).with_default(json!("last")),
            Field::optional("stopOnError", "Stop a tab's steps at its first error", Shape::Bool).with_default(json!(true)),
        ],
        output: Shape::object(vec![Field::required("results", "One result per input, in input order", Shape::array(Shape::Any))]),
        permission: Permission::Navigate,
        effects: super::common::ACT,
        examples: &[Example {
            summary: "Read two pages at once",
            args: r#"{"urls":["https://a.test","https://b.test"],"steps":[{"tool":"page.info"}]}"#,
            cli: "parallel --urls https://a.test --urls https://b.test --steps '{\"tool\":\"page.info\"}'",
        }],
        ..spec(
            "parallel",
            &["parallel"],
            "page-batch",
            "Parallel",
            "Run the same steps on many pages at once in background tabs, failures isolated",
            "Use to read or check many pages; results come back in input order",
        )
    };
    Command::new(spec, parallel_handler).with_text(parallel_text)
}

fn parallel_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let list = |key: &str| {
        args.get(key).and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>())
    };
    let items: Vec<Item> = match (list("urls"), list("tabs")) {
        (Some(urls), None) => urls.into_iter().map(Item::Url).collect(),
        (None, Some(tabs)) => tabs.into_iter().map(Item::Tab).collect(),
        _ => return responder.send(Err(Failure::Usage("parallel needs either urls or tabs".into()))),
    };
    for item in &items {
        if let Item::Tab(tab) = item
            && let Err(error) = super::common::check_access(ctx.browser, ctx.caller, tab, Access::Write)
        {
            return responder.fail(error);
        }
    }
    let ceiling = ctx.browser.settings.page.max_parallel.max(1) as u64;
    let concurrency = whole(&args, "concurrency", 4).clamp(1, ceiling.min(16)) as usize;
    let previous = ctx.caller.agent_id().and_then(|agent| ctx.browser.agents.get(agent)).and_then(|session| session.current_tab.clone());
    let total = items.len();
    let pool = Rc::new(RefCell::new(Pool { items, next: 0, running: 0, results: vec![None; total], responder: Some(responder), previous }));
    let batch = Batch {
        caller: ctx.caller.clone(),
        close: args.get("close").and_then(Value::as_bool).unwrap_or(true),
        space: text(&args, "space").map(str::to_owned),
        collect_each: text(&args, "collect") == Some("each"),
        args,
    };
    for _ in 0..concurrency.min(total) {
        start_next(ctx.browser, ctx.app, &pool, &batch);
    }
}

fn start_next(browser: &mut Browser, app: &mut App, pool: &Rc<RefCell<Pool>>, batch: &Batch) {
    let (index, item) = {
        let mut state = pool.borrow_mut();
        if state.next >= state.items.len() {
            if state.running == 0
                && let Some(responder) = state.responder.take()
            {
                let results: Vec<Value> = state.results.iter().map(|result| result.clone().unwrap_or(Value::Null)).collect();
                let previous = state.previous.clone();
                drop(state);
                if let (Some(agent), Some(tab)) = (batch.caller.agent_id(), previous)
                    && browser.state.find_tab(&tab).is_some()
                {
                    browser.agents.session(agent).current_tab = Some(tab);
                }
                responder.ok(json!({ "results": results }));
            }
            return;
        }
        let index = state.next;
        state.next += 1;
        state.running += 1;
        (index, state.items[index].clone())
    };
    let pool = Rc::clone(pool);
    let batch_copy = batch.clone();
    match item {
        Item::Tab(tab) => work_on(browser, app, pool, batch_copy, index, tab, false),
        Item::Url(url) => {
            let mut open = json!({ "url": url, "background": true, "snapshot": false });
            if let Some(space) = &batch.space {
                open["space"] = json!(space);
            }
            let caller = batch.caller.clone();
            let responder = collect(browser, move |browser, app, outcome| match outcome {
                Ok(opened) => {
                    let tab = opened.get("tab").and_then(Value::as_str).unwrap_or_default().to_owned();
                    let close = batch_copy.close;
                    work_on(browser, app, pool, batch_copy, index, tab, close);
                }
                Err(failure) => {
                    record(browser, app, &pool, &batch_copy, index, json!({ "input": url, "ok": false, "error": failure.to_value() }))
                }
            });
            crate::dispatch::dispatch(app, browser, caller, "tab.open", open, responder);
        }
    }
}

fn work_on(browser: &mut Browser, app: &mut App, pool: Rc<RefCell<Pool>>, batch: Batch, index: usize, tab: String, close: bool) {
    let mut plan = plan_from(&batch.args, Some(tab.clone()), None);
    plan.returns = if batch.collect_each { Return::Each } else { Return::Last };
    let plan = Rc::new(plan);
    let input = match &pool.borrow().items[index] {
        Item::Url(url) => url.clone(),
        Item::Tab(tab) => tab.clone(),
    };
    let caller = batch.caller.clone();
    let report_plan = Rc::clone(&plan);
    run_steps(
        browser,
        app,
        caller,
        plan,
        0,
        Report::default(),
        Box::new(move |browser, app, report| {
            let mut value = json!({ "input": input, "tab": tab, "ok": report.failure.is_none() && report.failed == 0 });
            if let Some(failure) = &report.failure {
                value["error"] = failure.to_value();
            }
            if report_plan.returns == Return::Each {
                value["outputs"] = json!(report.outputs);
            } else if let Some((_, last)) = &report.last {
                value["result"] = compact(last);
            }
            if !close {
                return record(browser, app, &pool, &batch, index, value);
            }
            let caller = batch.caller.clone();
            let closing = json!({ "tab": tab });
            let responder = collect(browser, move |browser, app, _| {
                value["closed"] = json!(true);
                record(browser, app, &pool, &batch, index, value);
            });
            crate::dispatch::dispatch(app, browser, caller, "tab.close", closing, responder);
        }),
    );
}

pub fn compact(value: &Value) -> Value {
    match value.get("result") {
        Some(result) if value.get("action").is_some() => result.clone(),
        _ => value.clone(),
    }
}

fn record(browser: &mut Browser, app: &mut App, pool: &Rc<RefCell<Pool>>, batch: &Batch, index: usize, value: Value) {
    {
        let mut state = pool.borrow_mut();
        state.results[index] = Some(value);
        state.running -= 1;
    }
    start_next(browser, app, pool, batch);
}

pub fn parallel_text(value: &Value) -> String {
    value
        .get("results")
        .and_then(Value::as_array)
        .map(|results| {
            results
                .iter()
                .map(|result| {
                    let tab = result.get("tab").and_then(Value::as_str).unwrap_or("-");
                    if result.get("ok").and_then(Value::as_bool) == Some(true) {
                        let body = result.get("result").or_else(|| result.get("outputs")).map(Value::to_string).unwrap_or_default();
                        format!("{tab} ok {}", super::console::cut(&body, 300))
                    } else {
                        let error = result
                            .get("error")
                            .and_then(|error| CommandError::from_value(error).map(|error| error.line()))
                            .unwrap_or_else(|| result["error"].to_string());
                        format!("{tab} error {error}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

pub fn map() -> Command {
    let spec = CommandSpec {
        params: vec![
            Field::required("list", "Target that matches the repeated items, such as css:.result", Shape::string()),
            steps_field(),
            Field::optional("tab", "Tab with the list", Shape::string()),
            Field::optional("limit", "Most items", Shape::int_range(1, 200)).with_default(json!(20)),
            Field::optional(
                "concurrency",
                "Items whose steps run at once in the list's tab; keep 1 for steps that act",
                Shape::int_range(1, 16),
            )
            .with_default(json!(1)),
            Field::optional("stopOnError", "Stop an item's steps at its first error", Shape::Bool).with_default(json!(true)),
        ],
        output: Shape::object(vec![Field::required("results", "One result per item", Shape::array(Shape::Any))]),
        permission: Permission::Navigate,
        effects: super::common::ACT,
        examples: &[Example {
            summary: "Read every result card",
            args: r#"{"list":"css:.result","steps":[{"tool":"text","target":"$item"}],"limit":5}"#,
            cli: "map --list css:.result --steps '{\"tool\":\"text\",\"target\":\"$item\"}' --limit 5",
        }],
        ..spec(
            "map",
            &["map"],
            "page-batch",
            "Map",
            "Run steps once for every item a target matches, with $item as the item's ref",
            "Use for lists of results, rows or cards",
        )
    };
    Command::new(spec, map_handler).with_text(parallel_text)
}

fn map_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let list = text(&args, "list").unwrap_or_default().to_owned();
    let limit = whole(&args, "limit", 20) as usize;
    let caller = ctx.caller.clone();
    collect_items(
        ctx.browser,
        ctx.app,
        tab,
        list,
        limit,
        Vec::new(),
        Box::new(move |browser, app, items| match items {
            Err(failure) => responder.send(Err(failure)),
            Ok(items) if items.is_empty() => {
                responder.fail(CommandError::not_found("the list target matches nothing").with_hint("snapshot"))
            }
            Ok(items) => {
                let concurrency = (whole(&args, "concurrency", 1) as usize).clamp(1, 16).min(items.len());
                let total = items.len();
                let pool =
                    Rc::new(RefCell::new(MapPool { items, next: 0, running: 0, results: vec![None; total], responder: Some(responder) }));
                for _ in 0..concurrency {
                    map_next(browser, app, &pool, &caller, &args);
                }
            }
        }),
    );
}

type Items = Box<dyn FnOnce(&mut Browser, &mut App, Result<Vec<(String, String)>, Failure>)>;

fn collect_items(
    browser: &mut Browser,
    app: &mut App,
    tab: String,
    list: String,
    limit: usize,
    mut found: Vec<(String, String)>,
    done: Items,
) {
    if found.len() >= limit {
        return done(browser, app, Ok(found));
    }
    let target = format!("{list} >> nth={}", found.len());
    let call_tab = tab.clone();
    engine::call(
        browser,
        app,
        &call_tab,
        "wait",
        json!({ "target": target, "state": "attached", "timeout_ms": 0 }),
        Box::new(move |browser, app, result| match result {
            Ok(value) => match value.get("ref").and_then(Value::as_str) {
                Some(reference) => {
                    found.push((tab.clone(), super::common::display_ref(reference)));
                    collect_items(browser, app, tab, list, limit, found, done);
                }
                None => done(browser, app, Ok(found)),
            },
            Err(Failure::Command(error)) if matches!(error.code, ErrorCode::Timeout | ErrorCode::NotFound) => done(browser, app, Ok(found)),
            Err(failure) if found.is_empty() => done(browser, app, Err(failure)),
            Err(_) => done(browser, app, Ok(found)),
        }),
    );
}

struct MapPool {
    items: Vec<(String, String)>,
    next: usize,
    running: usize,
    results: Vec<Option<Value>>,
    responder: Option<Responder>,
}

fn map_next(browser: &mut Browser, app: &mut App, pool: &Rc<RefCell<MapPool>>, caller: &Caller, args: &Value) {
    let (index, tab, item) = {
        let mut state = pool.borrow_mut();
        if state.next >= state.items.len() {
            if state.running == 0
                && let Some(responder) = state.responder.take()
            {
                let results: Vec<Value> = state.results.iter().map(|result| result.clone().unwrap_or(Value::Null)).collect();
                drop(state);
                responder.ok(json!({ "results": results }));
            }
            return;
        }
        let index = state.next;
        state.next += 1;
        state.running += 1;
        let (tab, item) = state.items[index].clone();
        (index, tab, item)
    };
    let plan = Rc::new(plan_from(args, Some(tab.clone()), Some(item.clone())));
    let pool = Rc::clone(pool);
    let next_caller = caller.clone();
    let next_args = args.clone();
    run_steps(
        browser,
        app,
        caller.clone(),
        plan,
        0,
        Report::default(),
        Box::new(move |browser, app, report| {
            let mut value = json!({ "input": item, "tab": tab, "ok": report.failure.is_none() && report.failed == 0 });
            if let Some(failure) = &report.failure {
                value["error"] = failure.to_value();
            }
            if let Some((_, last)) = &report.last {
                value["result"] = compact(last);
            }
            {
                let mut state = pool.borrow_mut();
                state.results[index] = Some(value);
                state.running -= 1;
            }
            map_next(browser, app, &pool, &next_caller, &next_args);
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_outputs_substitute_into_later_steps() {
        let mut saved = HashMap::new();
        saved.insert("button".to_string(), json!({ "matches": [{ "ref": "@e31" }], "total": 1 }));
        saved.insert("info".to_string(), json!({ "title": "Docs", "nested": { "url": "https://a.test" } }));
        let mut args =
            json!({ "target": "$button", "title": "$info.title", "url": "$info.nested.url", "row": "$item >> css:a", "keep": "$missing" });
        substitute(&mut args, &saved, Some("@e9"));
        assert_eq!(args, json!({ "target": "@e31", "title": "Docs", "url": "https://a.test", "row": "@e9 >> css:a", "keep": "$missing" }));
    }

    #[test]
    fn step_keys_are_not_passed_to_tools() {
        let step = json!({ "tool": "click", "as": "x", "if": "exists:@e1", "optional": true, "target": "@e1" });
        let args = step_args(step.as_object().unwrap());
        assert_eq!(Value::Object(args), json!({ "target": "@e1" }));
    }

    #[test]
    fn reports_render_one_line_per_step() {
        let value = json!({
            "steps": [
                { "step": 1, "tool": "fill", "status": "ok", "line": "ok fill label:Email js 12ms settle 0ms" },
                { "step": 2, "tool": "click", "status": "error", "line": "not_found: no element; try snapshot" },
            ],
            "stopped": true,
        });
        assert_eq!(
            run_text(&value),
            "1 ok fill: ok fill label:Email js 12ms settle 0ms\n2 error click: not_found: no element; try snapshot\nstopped at the first error"
        );
        let results = json!({ "results": [{ "tab": "t2", "ok": true, "result": { "title": "A" } }, { "tab": "t3", "ok": false, "error": { "code": "timeout", "message": "slow" } }] });
        let text = parallel_text(&results);
        assert!(text.starts_with("t2 ok {\"title\":\"A\"}"));
        assert!(text.contains("t3 error timeout: slow"));
        assert_eq!(Return::parse(Some("final_snapshot")), Return::FinalSnapshot);
    }
}
