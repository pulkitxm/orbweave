use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

use orbweave_platform::{App, World};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::netlog::{self, Filter};
use super::network::write_private;
use super::spec;
use super::util::{self, flag, text};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode, Outcome, outcome_to_value};

pub const SCREENSHOTS: &[&str] = &["each_action", "on_error", "off"];
const RESULT_CHARS: usize = 600;
const TEXT_CHARS: usize = 3000;

#[derive(Debug, Clone, Default)]
pub struct Step {
    pub seq: u64,
    pub command: String,
    pub args: Value,
    pub tab: Option<String>,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub ok: Option<bool>,
    pub error: Option<String>,
    pub result: Option<String>,
    pub thumb: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Trace {
    pub id: String,
    pub tabs: Vec<String>,
    pub screenshots: String,
    pub snapshots: bool,
    pub network: bool,
    pub path: Option<String>,
    pub started_ms: i64,
    pub net_since: u64,
    pub steps: Vec<Step>,
    pub markers: Vec<(String, i64)>,
    pub pending: u32,
}

#[derive(Debug, Default)]
pub struct Tracing {
    pub active: BTreeMap<String, Trace>,
    next: u64,
    seq: u64,
}

type Finished = (String, u64, Value, i64);

thread_local! {
    static FINISHED: RefCell<Vec<Finished>> = const { RefCell::new(Vec::new()) };
    static DELAYED: RefCell<Vec<(u64, Responder, Outcome)>> = const { RefCell::new(Vec::new()) };
}

const PERSON: &str = "\0person";

pub fn caller_key(caller: &Caller) -> String {
    caller.agent_id().map_or_else(|| PERSON.to_owned(), str::to_owned)
}

const SECRET_WORDS: &[&str] = &[
    "password",
    "passcode",
    "passwd",
    "secret",
    "token",
    "otp",
    "cookie",
    "authorization",
    "apikey",
    "api_key",
    "credential",
    "cvc",
    "cvv",
];
const REDACTED: &str = "[redacted]";
const PRIVATE: &[&str] = &["vault.reveal", "card.save", "card.reveal", "clipboard.copy"];

fn secretish(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| lower.contains(word)) || lower == "pin" || lower.ends_with(":pin")
}

fn redact(args: &Value) -> Value {
    match args {
        Value::Object(map) => {
            let hinted = map.iter().any(|(key, value)| key != "value" && value.as_str().is_some_and(secretish));
            Value::Object(
                map.iter()
                    .map(|(key, value)| {
                        let carries_value = matches!(key.as_str(), "value" | "text" | "html" | "values");
                        if secretish(key) || (hinted && carries_value) {
                            (key.clone(), json!(REDACTED))
                        } else {
                            (key.clone(), redact(value))
                        }
                    })
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        other => other.clone(),
    }
}

fn paced(spec: &CommandSpec) -> bool {
    matches!(spec.permission, Permission::Interact | Permission::Navigate)
        && !spec.id.starts_with("macro.")
        && spec.id != "caption"
        && spec.id != "marker"
}

pub fn observe(browser: &mut Browser, caller: &Caller, spec: &CommandSpec, args: &Value, responder: Responder) -> Responder {
    let key = caller_key(caller);
    let delay = if caller.is_agent() && paced(spec) { browser.env.demo.step_delay() } else { 0 };
    let traced = browser.env.trace.active.contains_key(&key) && !spec.id.starts_with("trace.");
    let private = PRIVATE.contains(&spec.id);
    let sensitive = private || spec.permission == Permission::Sensitive;
    if !traced && delay == 0 {
        return responder;
    }
    browser.env.trace.seq += 1;
    let seq = browser.env.trace.seq;
    if traced {
        let tab = text(args, "tab").map(str::to_owned).or_else(|| util::caller_tab(browser, caller));
        if let Some(trace) = browser.env.trace.active.get_mut(&key) {
            trace.steps.push(Step {
                seq,
                command: spec.id.to_owned(),
                args: if private { json!(REDACTED) } else { redact(args) },
                tab,
                started_ms: orbweave_sys::now_ms(),
                ..Step::default()
            });
        }
    }
    let proxy = browser.proxy();
    Responder::new(move |outcome| {
        if traced {
            let mut summary = outcome_to_value(&outcome);
            if sensitive && summary.get("ok").is_some() {
                summary = json!({ "ok": "[sensitive result not kept]" });
            }
            FINISHED.with_borrow_mut(|finished| finished.push((key, seq, summary, orbweave_sys::now_ms())));
        }
        if delay > 0 {
            DELAYED.with_borrow_mut(|delayed| delayed.push((seq, responder, outcome)));
            proxy.send(Box::new(move |app| {
                crate::browser::with(app, move |browser, _app| {
                    browser.timers.after(
                        Duration::from_millis(delay),
                        Box::new(move |_browser: &mut Browser, _app: &mut App| {
                            let found = DELAYED.with_borrow_mut(|delayed| {
                                delayed.iter().position(|(id, _, _)| *id == seq).map(|index| delayed.remove(index))
                            });
                            if let Some((_, responder, outcome)) = found {
                                responder.send(outcome);
                            }
                        }),
                    );
                });
            }));
        } else {
            responder.send(outcome);
        }
        if traced {
            proxy.send(Box::new(|app| crate::browser::with(app, settle)));
        }
    })
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push_str("...");
    out
}

pub fn settle(browser: &mut Browser, app: &mut App) {
    let finished = FINISHED.with_borrow_mut(std::mem::take);
    for (key, seq, summary, ended) in finished {
        let Some(trace) = browser.env.trace.active.get_mut(&key) else {
            continue;
        };
        let fallback = trace.tabs.first().cloned();
        let Some(step) = trace.steps.iter_mut().find(|step| step.seq == seq) else {
            continue;
        };
        step.ended_ms = Some(ended);
        let ok = summary.get("ok").is_some();
        step.ok = Some(ok);
        if ok {
            step.result = Some(clip(&serde_json::to_string(&summary["ok"]).unwrap_or_default(), RESULT_CHARS));
        } else {
            let error = summary.get("error").cloned().unwrap_or(summary.clone());
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| serde_json::to_string(&error).unwrap_or_default());
            let code = error.get("code").and_then(Value::as_str).unwrap_or("error");
            step.error = Some(format!("{code}: {message}"));
        }
        let want_shot = match trace.screenshots.as_str() {
            "each_action" => true,
            "on_error" => !ok,
            _ => false,
        };
        let tab = step.tab.clone().or(fallback);
        let snapshots = trace.snapshots;
        let Some(webview) = tab.as_deref().and_then(|tab| browser.tabs.webview(tab)) else {
            continue;
        };
        if want_shot {
            trace.pending += 1;
            let key = key.clone();
            app.env_jpeg(
                webview,
                480,
                0.6,
                Box::new(move |app, result| {
                    crate::browser::with(app, move |browser, _app| {
                        if let Some(trace) = browser.env.trace.active.get_mut(&key) {
                            trace.pending = trace.pending.saturating_sub(1);
                            if let (Ok(bytes), Some(step)) = (result, trace.steps.iter_mut().find(|step| step.seq == seq)) {
                                step.thumb = Some(orbweave_sys::base64::encode(&bytes));
                            }
                        }
                    });
                }),
            );
        }
        if snapshots {
            trace.pending += 1;
            let key = key.clone();
            util::eval(
                app,
                webview,
                World::Agent,
                "return document.body ? document.body.innerText : \"\";",
                Box::new(move |browser: &mut Browser, _app: &mut App, result| {
                    if let Some(trace) = browser.env.trace.active.get_mut(&key) {
                        trace.pending = trace.pending.saturating_sub(1);
                        if let (Ok(Value::String(text)), Some(step)) = (result, trace.steps.iter_mut().find(|step| step.seq == seq)) {
                            step.text = Some(clip(&text, TEXT_CHARS));
                        }
                    }
                }),
            );
        }
    }
}

pub fn mark(browser: &mut Browser, caller: &Caller, label: &str) -> bool {
    match browser.env.trace.active.get_mut(&caller_key(caller)) {
        Some(trace) => {
            trace.markers.push((label.to_owned(), orbweave_sys::now_ms()));
            true
        }
        None => false,
    }
}

pub fn commands() -> Vec<Command> {
    vec![trace_start(), trace_stop()]
}

fn trace_start() -> Command {
    let spec = spec(
        "trace.start",
        "Start a trace",
        "Record every command you run with timing, results, screenshots and network",
        "Use before a flow you may need to debug or hand to a person; trace_stop writes a viewer",
        "recording",
        &["trace", "start"],
        &[],
        vec![
            Field::optional("tabs", "Tabs to capture; defaults to the current tab", Shape::array(Shape::string())),
            Field::optional("screenshots", "each_action, on_error or off", Shape::one_of(SCREENSHOTS)).with_default(json!("each_action")),
            Field::optional("snapshots", "Keep the page text after each step", Shape::Bool).with_default(json!(false)),
            Field::optional("network", "Include the network log", Shape::Bool).with_default(json!(true)),
            Field::optional("path", "HTML file to write at the end; relative paths go in the agent folder", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("trace", "Trace id", Shape::string()),
            Field::required("tabs", "Tabs captured", Shape::array(Shape::string())),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example { summary: "Trace with a screenshot per step", args: "{}", cli: "trace start" },
            Example {
                summary: "Screenshots only on errors, with page text",
                args: r#"{"screenshots":"on_error","snapshots":true}"#,
                cli: "trace start --screenshots on_error --snapshots",
            },
        ],
    );
    Command::new(spec, start_handler).with_text(|value| {
        format!(
            "tracing {} on {}",
            value["trace"].as_str().unwrap_or_default(),
            value["tabs"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
        )
    })
}

fn start_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let key = caller_key(ctx.caller);
    if ctx.browser.env.trace.active.contains_key(&key) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, "a trace is already running").with_hint("trace_stop"));
    }
    let mut tabs = util::strings(&args, "tabs");
    if tabs.is_empty()
        && let Some(tab) = util::caller_tab(ctx.browser, ctx.caller)
    {
        tabs.push(tab);
    }
    if let Some(missing) = tabs.iter().find(|tab| ctx.browser.state.find_tab(tab).is_none()) {
        return responder.fail(CommandError::not_found(format!("no tab {missing}")).with_hint("tabs_list"));
    }
    if let Some(error) = tabs.iter().find_map(|tab| util::allow_tab(ctx.browser, ctx.caller, tab, Permission::Sensitive).err()) {
        return responder.fail(error);
    }
    if let Err(error) = util::output_path(ctx.browser, ctx.caller, text(&args, "path"), "trace.html") {
        return responder.fail(error);
    }
    ctx.browser.env.trace.next += 1;
    let id = format!("tr{}", ctx.browser.env.trace.next);
    let trace = Trace {
        id: id.clone(),
        tabs: tabs.clone(),
        screenshots: text(&args, "screenshots").unwrap_or("each_action").to_owned(),
        snapshots: flag(&args, "snapshots") == Some(true),
        network: flag(&args, "network") != Some(false),
        path: text(&args, "path").map(str::to_owned),
        started_ms: orbweave_sys::now_ms(),
        net_since: ctx.browser.env.netlog.last_seq(),
        steps: Vec::new(),
        markers: Vec::new(),
        pending: 0,
    };
    ctx.browser.env.trace.active.insert(key, trace);
    responder.ok(json!({ "trace": id, "tabs": tabs }));
}

fn trace_stop() -> Command {
    let spec = spec(
        "trace.stop",
        "Stop a trace",
        "Finish the trace and write a self-contained HTML viewer and a JSON trace",
        "Use when the traced flow is done or has failed",
        "recording",
        &["trace", "stop"],
        &[],
        vec![],
        Shape::object(vec![
            Field::required("trace", "Trace id", Shape::string()),
            Field::required("path", "HTML viewer", Shape::string()),
            Field::required("json", "JSON trace", Shape::string()),
            Field::required("steps", "Steps recorded", Shape::integer()),
            Field::required("errors", "Steps that failed", Shape::integer()),
            Field::required("durationMs", "Trace length", Shape::integer()),
        ]),
        Permission::Read,
        Effects::WRITE,
        &[Example { summary: "Write the trace", args: "{}", cli: "trace stop" }],
    );
    Command::new(spec, stop_handler).with_text(|value| {
        format!(
            "{} steps, {} errors, {}\n{}",
            value["steps"],
            value["errors"],
            util::clock(value["durationMs"].as_u64().unwrap_or(0)),
            value["path"].as_str().unwrap_or_default()
        )
    })
}

fn stop_handler(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let key = caller_key(ctx.caller);
    if !ctx.browser.env.trace.active.contains_key(&key) {
        return responder.fail(CommandError::not_found("no trace is running").with_hint("trace_start"));
    }
    settle(ctx.browser, ctx.app);
    let path = ctx.browser.env.trace.active.get(&key).and_then(|trace| trace.path.clone());
    let output = match util::output_path(ctx.browser, ctx.caller, path.as_deref(), &format!("trace-{}.html", util::stamp())) {
        Ok(output) => output,
        Err(error) => {
            ctx.browser.env.trace.active.remove(&key);
            return responder.fail(error);
        }
    };
    finish(ctx.browser, key, output, responder, 0);
}

fn finish(browser: &mut Browser, key: String, output: std::path::PathBuf, responder: Responder, waited: u32) {
    let pending = browser.env.trace.active.get(&key).map_or(0, |trace| trace.pending);
    if pending > 0 && waited < 100 {
        browser.timers.after(
            Duration::from_millis(30),
            Box::new(move |browser: &mut Browser, _app: &mut App| finish(browser, key, output, responder, waited + 1)),
        );
        return;
    }
    let Some(trace) = browser.env.trace.active.remove(&key) else {
        return responder.fail(CommandError::not_found("no trace is running"));
    };
    let owner = (key != PERSON).then(|| key.clone());
    let network: Vec<Value> = if trace.network {
        trace
            .tabs
            .iter()
            .flat_map(|tab| {
                browser.env.netlog.query(&Filter {
                    tab: Some(tab.clone()),
                    owner: owner.clone(),
                    since: Some(trace.net_since),
                    ..Filter::default()
                })
            })
            .map(netlog::summary)
            .collect()
    } else {
        Vec::new()
    };
    let ended = orbweave_sys::now_ms();
    let document = trace_json(&trace, &network, ended);
    let json_path = output.with_extension("json");
    let html = render(&document);
    let mut plain = document.clone();
    if let Some(steps) = plain["steps"].as_array_mut() {
        for step in steps {
            if let Some(object) = step.as_object_mut() {
                object.remove("thumb");
            }
        }
    }
    let result = write_private(&json_path, &serde_json::to_vec_pretty(&plain).unwrap_or_default())
        .and_then(|()| write_private(&output, html.as_bytes()));
    let errors = trace.steps.iter().filter(|step| step.ok == Some(false)).count();
    responder.result(result.map(|()| {
        json!({
            "trace": trace.id,
            "path": output.display().to_string(),
            "json": json_path.display().to_string(),
            "steps": trace.steps.len(),
            "errors": errors,
            "durationMs": (ended - trace.started_ms).max(0),
        })
    }));
}

pub fn trace_json(trace: &Trace, network: &[Value], ended: i64) -> Value {
    let steps: Vec<Value> = trace
        .steps
        .iter()
        .map(|step| {
            json!({
                "seq": step.seq,
                "command": step.command,
                "args": step.args,
                "tab": step.tab,
                "startedAt": util::iso_time(step.started_ms),
                "offsetMs": step.started_ms - trace.started_ms,
                "ms": step.ended_ms.map(|ended| ended - step.started_ms),
                "ok": step.ok,
                "error": step.error,
                "result": step.result,
                "text": step.text,
                "thumb": step.thumb,
            })
        })
        .collect();
    json!({
        "trace": trace.id,
        "version": 1,
        "startedAt": util::iso_time(trace.started_ms),
        "durationMs": (ended - trace.started_ms).max(0),
        "tabs": trace.tabs,
        "markers": trace.markers.iter().map(|(label, at)| json!({ "label": label, "offsetMs": at - trace.started_ms })).collect::<Vec<_>>(),
        "steps": steps,
        "network": network,
    })
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const STYLE: &str = ":root{color-scheme:light dark;--bg:#ffffff;--surface:#f4f4f5;--surface-raised:#ffffff;--text:#18181b;--text-secondary:#52525b;--text-tertiary:#6b6b74;--border-subtle:#e4e4e7;--accent:#4f46e5;--focus-ring:#4f46e5;--ok:#15803d;--danger:#c81e1e;--font-sans:system-ui,sans-serif;--font-mono:ui-monospace,Menlo,Consolas,\"Liberation Mono\",monospace}\
@media (prefers-color-scheme:dark){:root{--bg:#111113;--surface:#19191c;--surface-raised:#232327;--text:#ededef;--text-secondary:#a1a1aa;--text-tertiary:#8b8b94;--border-subtle:#2a2a2e;--accent:#5b54e8;--focus-ring:#818cf8;--ok:#4ade80;--danger:#f87171}}\
summary{cursor:pointer;border-radius:6px}summary:focus-visible{outline:2px solid var(--focus-ring);outline-offset:2px}\
@media (forced-colors:active){summary:focus-visible{outline:2px solid CanvasText}.step.failed{border-left:3px solid CanvasText}}\
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:1rem/1.5 var(--font-sans)}\
main{max-width:72rem;margin:0 auto;padding:2rem 1rem}h1{font-size:1.5rem;margin:0 0 .25rem}h2{font-size:1.125rem;margin:2rem 0 .75rem}\
.meta{color:var(--text-secondary);font-variant-numeric:tabular-nums}.steps{list-style:none;margin:0;padding:0;display:grid;gap:.75rem}\
.step{background:var(--surface);border:1px solid var(--border-subtle);border-radius:12px;padding:1rem;display:grid;grid-template-columns:minmax(0,1fr) auto;gap:1rem}\
.step.failed{box-shadow:inset 3px 0 0 var(--danger)}.head{display:flex;flex-wrap:wrap;gap:.5rem;align-items:baseline}\
.cmd{font:600 .9375rem var(--font-mono)}.time{color:var(--text-tertiary);font-variant-numeric:tabular-nums;font-size:.875rem}\
.ok{color:var(--ok)}.err{color:var(--danger)}pre{margin:.5rem 0 0;background:var(--bg);border:1px solid var(--border-subtle);border-radius:8px;padding:.5rem .75rem;font:.8125rem/1.5 var(--font-mono);overflow-x:auto;white-space:pre-wrap;overflow-wrap:anywhere}\
img{display:block;max-width:16rem;width:100%;border-radius:8px;border:1px solid var(--border-subtle)}details{margin-top:.5rem;color:var(--text-secondary)}\
.table{overflow-x:auto;border:1px solid var(--border-subtle);border-radius:12px}table{border-collapse:collapse;width:100%;font-size:.875rem}\
th,td{text-align:left;padding:.5rem .75rem;border-bottom:1px solid var(--border-subtle);overflow-wrap:anywhere}th{background:var(--surface);color:var(--text-secondary);font-weight:600}\
td.num{font-variant-numeric:tabular-nums}.marker{color:var(--text);font-weight:600}@media (max-width:40rem){.step{grid-template-columns:minmax(0,1fr)}}";

pub fn render(document: &Value) -> String {
    let mut body = String::new();
    let steps = document["steps"].as_array().cloned().unwrap_or_default();
    let errors = steps.iter().filter(|step| step["ok"] == false).count();
    body.push_str(&format!(
        "<h1>Trace {}</h1><p class=\"meta\">{} &middot; {} steps &middot; {} errors &middot; {}</p>",
        escape(document["trace"].as_str().unwrap_or_default()),
        escape(document["startedAt"].as_str().unwrap_or_default()),
        steps.len(),
        errors,
        util::clock(document["durationMs"].as_u64().unwrap_or(0))
    ));
    let markers = document["markers"].as_array().cloned().unwrap_or_default();
    if !markers.is_empty() {
        body.push_str("<h2>Markers</h2><ul>");
        for marker in &markers {
            body.push_str(&format!(
                "<li><span class=\"marker\">{}</span> <span class=\"time\">+{} ms</span></li>",
                escape(marker["label"].as_str().unwrap_or_default()),
                marker["offsetMs"]
            ));
        }
        body.push_str("</ul>");
    }
    body.push_str("<h2>Steps</h2><ol class=\"steps\">");
    for step in &steps {
        let failed = step["ok"] == false;
        let status = match step["ok"].as_bool() {
            Some(true) => "<span class=\"ok\">ok</span>".to_owned(),
            Some(false) => "<span class=\"err\">failed</span>".to_owned(),
            None => "<span class=\"time\">running</span>".to_owned(),
        };
        body.push_str(&format!("<li class=\"step{}\"><div>", if failed { " failed" } else { "" }));
        body.push_str(&format!(
            "<div class=\"head\"><span class=\"cmd\">{}</span>{}<span class=\"time\">+{} ms{}</span></div>",
            escape(step["command"].as_str().unwrap_or_default()),
            status,
            step["offsetMs"],
            step["ms"].as_i64().map(|ms| format!(" &middot; {ms} ms")).unwrap_or_default()
        ));
        body.push_str(&format!("<pre>{}</pre>", escape(&serde_json::to_string(&step["args"]).unwrap_or_default())));
        if let Some(error) = step["error"].as_str() {
            body.push_str(&format!("<pre class=\"err\">{}</pre>", escape(error)));
        }
        if let Some(result) = step["result"].as_str() {
            body.push_str(&format!("<details><summary>Result</summary><pre>{}</pre></details>", escape(result)));
        }
        if let Some(text) = step["text"].as_str() {
            body.push_str(&format!("<details><summary>Page text</summary><pre>{}</pre></details>", escape(text)));
        }
        body.push_str("</div>");
        if let Some(thumb) = step["thumb"].as_str() {
            body.push_str(&format!(
                "<img alt=\"Page after {}\" src=\"data:image/jpeg;base64,{}\">",
                escape(step["command"].as_str().unwrap_or_default()),
                thumb
            ));
        }
        body.push_str("</li>");
    }
    body.push_str("</ol>");
    let network = document["network"].as_array().cloned().unwrap_or_default();
    if !network.is_empty() {
        body.push_str("<h2>Network</h2><div class=\"table\"><table><thead><tr><th>Id</th><th>Method</th><th>Status</th><th>Type</th><th>URL</th><th>ms</th></tr></thead><tbody>");
        for entry in &network {
            body.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td class=\"num\">{}</td><td>{}</td><td>{}</td><td class=\"num\">{}</td></tr>",
                escape(entry["id"].as_str().unwrap_or_default()),
                escape(entry["method"].as_str().unwrap_or_default()),
                entry["status"].as_u64().map(|status| status.to_string()).unwrap_or_else(|| "-".into()),
                escape(entry["type"].as_str().unwrap_or_default()),
                escape(entry["url"].as_str().unwrap_or_default()),
                entry["ms"].as_i64().map(|ms| ms.to_string()).unwrap_or_else(|| "-".into())
            ));
        }
        body.push_str("</tbody></table></div>");
    }
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Trace {}</title><style>{STYLE}</style></head><body><main>{body}</main></body></html>\n",
        escape(document["trace"].as_str().unwrap_or_default())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Trace {
        Trace {
            id: "tr1".into(),
            tabs: vec!["t1".into()],
            screenshots: "each_action".into(),
            snapshots: false,
            network: true,
            path: None,
            started_ms: 1000,
            net_since: 0,
            steps: vec![
                Step {
                    seq: 1,
                    command: "click".into(),
                    args: json!({ "target": "text:Save" }),
                    started_ms: 1100,
                    ended_ms: Some(1150),
                    ok: Some(true),
                    result: Some("{}".into()),
                    thumb: Some("AAAA".into()),
                    ..Step::default()
                },
                Step {
                    seq: 2,
                    command: "fill".into(),
                    args: json!({ "password": "[redacted]" }),
                    started_ms: 1200,
                    ended_ms: Some(1210),
                    ok: Some(false),
                    error: Some("not_found: <missing>".into()),
                    ..Step::default()
                },
            ],
            markers: vec![("Checkout".into(), 1180)],
            pending: 0,
        }
    }

    #[test]
    fn secrets_in_args_are_redacted() {
        let redacted = redact(&json!({ "target": "label:Password", "password": "hunter2", "nested": { "apiToken": "x" } }));
        assert_eq!(redacted["password"], "[redacted]");
        assert_eq!(redacted["nested"]["apiToken"], "[redacted]");
        assert_eq!(redacted["target"], "label:Password");
        let fill = redact(&json!({ "target": "label:Password", "value": "hunter2" }));
        assert_eq!(fill["value"], "[redacted]");
        let email = redact(&json!({ "target": "label:Email", "value": "ada@example.com" }));
        assert_eq!(email["value"], "ada@example.com");
        let cookies = redact(&json!({ "cookies": [{ "name": "sid", "value": "abc" }] }));
        assert_eq!(cookies["cookies"], "[redacted]");
        let pin = redact(&json!({ "target": "label:PIN", "text": "1234" }));
        assert_eq!(pin["text"], "[redacted]");
    }

    #[test]
    fn trace_json_has_offsets_and_markers() {
        let document = trace_json(&sample(), &[], 2000);
        assert_eq!(document["durationMs"], 1000);
        assert_eq!(document["steps"][0]["offsetMs"], 100);
        assert_eq!(document["steps"][0]["ms"], 50);
        assert_eq!(document["markers"][0]["offsetMs"], 180);
    }

    #[test]
    fn the_viewer_is_self_contained_and_escaped() {
        let html = render(&trace_json(
            &sample(),
            &[json!({ "id": "r1", "method": "GET", "status": 200, "type": "fetch", "url": "https://a.test/?q=<x>", "ms": 3 })],
            2000,
        ));
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("data:image/jpeg;base64,AAAA"));
        assert!(html.contains("not_found: &lt;missing&gt;"));
        assert!(html.contains("q=&lt;x&gt;"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("http-equiv"));
        assert!(!html.contains('\u{2014}'));
    }
}
