use orbweave_engine::{EvalArgs, Request};
use orbweave_platform::{App, World};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::common::{Access, display_ref, pick_tab, read_params, spec, text, whole, with_live, with_woke};
use super::reading::engine_read;
use super::scripts::Script;
use super::{InitScript, engine, init_scripts, script_applies, scripts, secrecy};
use crate::browser::Browser;
use crate::command::{Command, Responder};
use crate::error::{CommandError, Failure};

pub const WORLDS: &[&str] = &["isolated", "page"];
pub const SCOPES: &[&str] = &["tab", "space", "agent"];
const MAX_BYTES: u64 = 4096;
const NO_RETURN: &str = "the script ran but returned nothing; use return to get a value";

pub fn commands() -> Vec<Command> {
    vec![evaluate(), devtools_open(), devtools_console(), init_script(), perf_metrics(), a11y_audit()]
}

fn dev_spec(id: &'static str, cli: &'static [&'static str], title: &'static str, summary: &'static str, when: &'static str) -> CommandSpec {
    spec(id, cli, "page-scripts", title, summary, when)
}

pub fn function_body(js: &str) -> String {
    let trimmed = js.trim().trim_end_matches(';').trim();
    let statement = trimmed.contains("return ")
        || trimmed.contains('\n')
        || trimmed.starts_with("const ")
        || trimmed.starts_with("let ")
        || trimmed.starts_with("var ")
        || trimmed.starts_with("for ")
        || trimmed.starts_with("if ")
        || trimmed.contains("; ");
    let callable = (trimmed.starts_with("() =>")
        || trimmed.starts_with("async () =>")
        || trimmed.starts_with("function")
        || trimmed.starts_with("async function"))
        && !trimmed.contains('\n');
    if callable {
        format!("return await ({trimmed})(args);")
    } else if statement {
        js.to_owned()
    } else {
        format!("return ({trimmed});")
    }
}

pub fn page_world_body(body: &str, args: &Value) -> String {
    format!(
        "const args = {};\ntry {{\n  const value = await (async function (args) {{\n{body}\n}}).call(null, args);\n  return JSON.stringify({{ ok: true, value: {{ value: value === undefined ? null : value }} }});\n}} catch (error) {{\n  const message = error && error.message !== undefined ? String(error.message) : String(error);\n  const stack = error && error.stack ? String(error.stack) : null;\n  return JSON.stringify({{ ok: false, error: {{ code: \"eval_error\", message: stack ? message + \"\\n\" + stack : message }} }});\n}}",
        orbweave_engine::js_literal(args)
    )
}

pub fn truncate(value: Value, limit: u64) -> (Value, bool) {
    let raw = value.to_string();
    if raw.len() as u64 <= limit {
        return (value, false);
    }
    let mut end = limit as usize;
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    (json!(format!("{}...", &raw[..end])), true)
}

pub fn evaluate() -> Command {
    let spec = CommandSpec {
        positionals: &["js"],
        params: read_params(vec![
            Field::required("js", "Expression or function body; use return in a body", Shape::string()),
            Field::optional("args", "JSON passed as args; strings like @e12 arrive as elements", Shape::Any),
            Field::optional("world", "isolated (the agent world) or page (needs the page-world grant)", Shape::one_of(WORLDS))
                .with_default(json!("isolated")),
            Field::optional("await", "Wait for a returned promise", Shape::Bool).with_default(json!(true)),
            Field::optional("maxBytes", "Largest JSON result", Shape::int_range(64, 1_048_576)).with_default(json!(MAX_BYTES)),
        ]),
        output: Shape::object(vec![
            Field::optional("value", "Result as JSON", Shape::Any),
            Field::optional("truncated", "The result was cut at maxBytes", Shape::Bool),
            Field::optional("error", "The script threw", Shape::string()),
            Field::optional("note", "Why the value may be missing", Shape::string()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        permission: Permission::Interact,
        effects: Effects::WRITE,
        examples: &[
            Example { summary: "Read the title", args: r#"{"js":"document.title"}"#, cli: "evaluate document.title" },
            Example {
                summary: "Read an element's dataset",
                args: r#"{"js":"return args.el.dataset","args":{"el":"@e12"}}"#,
                cli: "evaluate 'return args.el.dataset' --args '{\"el\":\"@e12\"}'",
            },
        ],
        ..dev_spec(
            "evaluate",
            &["evaluate"],
            "Evaluate",
            "Run JavaScript in the page's isolated agent world and return JSON",
            "Use only when no other tool reads or does what you need; where the user may be signed in they allow scripts once per site",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let world = if text(&args, "world") == Some("page") { World::Page } else { World::Agent };
        if world == World::Page && ctx.caller.is_agent() && !ctx.browser.settings.page.page_world_eval {
            return responder.fail(CommandError::denied("page-world eval needs the user's grant").with_hint("evaluate --world isolated"));
        }
        let body = function_body(text(&args, "js").unwrap_or_default());
        let silent = !body.contains("return");
        let script_args = args.get("args").cloned().unwrap_or(Value::Null);
        let limit = whole(&args, "maxBytes", MAX_BYTES);
        let asked = args.clone();
        with_live(ctx, &args, Access::Write, responder, move |browser, app, live, responder| {
            let source = match world {
                World::Page => page_world_body(&body, &script_args),
                World::Agent => orbweave_engine::call_body(&Request::Eval(EvalArgs { body, args: script_args })),
            };
            let tab = live.tab.clone();
            let (caller, on) = (live.caller.clone(), live.tab.clone());
            let script = Script { command: "evaluate", args: &asked, as_page: world == World::Page };
            let run = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| {
                let allowed = allowed.and_then(|site| {
                    secrecy::run_script(browser, &live.caller, &live.tab).map_err(Failure::Command)?;
                    Ok(site)
                });
                let source = match allowed {
                    Ok(site) => scripts::guard(site.as_deref()) + &source,
                    Err(failure) => return responder.send(Err(failure)),
                };
                engine::call_asked(
                    browser,
                    app,
                    &tab.clone(),
                    world,
                    source,
                    Box::new(move |_browser, _app, result| {
                        let value = match result {
                            Ok(value) => {
                                let (value, truncated) = truncate(value.get("value").cloned().unwrap_or(Value::Null), limit);
                                let mut out = json!({ "tab": tab, "value": value });
                                if truncated {
                                    out["truncated"] = json!(true);
                                }
                                if silent {
                                    out["note"] = json!(NO_RETURN);
                                }
                                out
                            }
                            Err(Failure::Usage(message)) => json!({ "tab": tab, "error": message }),
                            Err(other) => return responder.send(Err(other)),
                        };
                        responder.ok(value);
                    }),
                );
            };
            scripts::allow(browser, app, &caller, &on, script, Box::new(run));
        });
    })
    .with_text(|value| {
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            return format!("the script threw {}", error.trim_end_matches(['@', '\n']));
        }
        if let Some(note) = value.get("note").and_then(Value::as_str) {
            return note.to_owned();
        }
        let body = match value.get("value") {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => "null".into(),
        };
        if value.get("truncated").and_then(Value::as_bool) == Some(true) { format!("{body}\n(truncated)") } else { body }
    })
}

fn inspector(ctx: &mut crate::command::Ctx<'_>, args: &Value, responder: Responder, console: bool) {
    let tab = match pick_tab(ctx.browser, ctx.caller, args, Access::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if ctx.browser.windows.main().is_none() || orbweave_platform::is_hidden() {
        return responder.fail(CommandError::unsupported("the inspector needs a visible window").with_hint("console_read"));
    }
    with_live(ctx, args, Access::Read, responder, move |browser, app, live, responder| {
        crate::browser::windows::show_tab(browser, app, &live.tab);
        match app.show_inspector(live.webview, console) {
            Ok(()) => responder.ok(json!({ "ok": true, "tab": tab })),
            Err(message) if message == "unsupported_on_platform" => {
                responder.fail(CommandError::unsupported("the inspector is not available here").with_hint("console_read"))
            }
            Err(message) => responder.send(Err(Failure::Internal(message))),
        }
    });
}

pub fn devtools_open() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![Field::optional("tab", "Tab to inspect", Shape::string())],
        output: Shape::object(vec![Field::required("ok", "Opened", Shape::Bool), Field::optional("tab", "Tab id", Shape::string())]),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        surfaces: Surfaces::PALETTE_AND_AGENT,
        examples: &[Example { summary: "Inspect a tab", args: r#"{"tab":"t7"}"#, cli: "devtools open t7" }],
        ..dev_spec(
            "devtools.open",
            &["devtools", "open"],
            "Developer tools",
            "Open the native web inspector on a tab for a person",
            "Use to hand a debugging session to the user",
        )
    };
    Command::new(spec, |ctx, args, responder| inspector(ctx, &args, responder, false))
        .with_text(|value| format!("inspector open on {}", value.get("tab").and_then(Value::as_str).unwrap_or_default()))
}

pub fn devtools_console() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![Field::optional("tab", "Tab to inspect", Shape::string())],
        output: Shape::object(vec![Field::required("ok", "Opened", Shape::Bool), Field::optional("tab", "Tab id", Shape::string())]),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        examples: &[Example { summary: "Open the console", args: r#"{}"#, cli: "devtools console" }],
        ..dev_spec(
            "devtools.console",
            &["devtools", "console"],
            "Console",
            "Open the web inspector's console on a tab",
            "Use to show a person the page console",
        )
    };
    Command::new(spec, |ctx, args, responder| inspector(ctx, &args, responder, true))
        .with_text(|value| format!("console open on {}", value.get("tab").and_then(Value::as_str).unwrap_or_default()))
}

pub fn init_script() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::required("js", "Script source that runs at every document start", Shape::string()),
            Field::optional("scope", "tab, space or agent", Shape::one_of(SCOPES)).with_default(json!("tab")),
            Field::optional("world", "isolated or page", Shape::one_of(WORLDS)).with_default(json!("isolated")),
        ]),
        output: Shape::object(vec![
            Field::required("id", "Script id", Shape::string()),
            Field::required("applied", "Live pages it was added to", Shape::integer()),
        ]),
        permission: Permission::Sensitive,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Stub a clock",
            args: r#"{"js":"window.__fixedNow = 0"}"#,
            cli: "init script --js 'window.__fixedNow = 0'",
        }],
        ..dev_spec(
            "init.script",
            &["init", "script"],
            "Init script",
            "Add a script that runs at the start of every document in a tab, Space or the agent's tabs",
            "Use to stub APIs or set flags before page scripts run; the user approves it, because it runs on every site opened there",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        let scope = text(&args, "scope").unwrap_or("tab").to_owned();
        let key = match scope.as_str() {
            "space" => ctx.browser.state.find_tab(&tab).map(|(space, _)| space.id.clone()).unwrap_or_default(),
            "agent" => match ctx.caller.agent_id() {
                Some(agent) => agent.to_owned(),
                None => return responder.send(Err(Failure::Usage("scope agent needs an agent caller".into()))),
            },
            _ => tab.clone(),
        };
        let world = if text(&args, "world") == Some("page") { World::Page } else { World::Agent };
        if world == World::Page && ctx.caller.is_agent() && !ctx.browser.settings.page.page_world_eval {
            return responder
                .fail(CommandError::denied("page-world scripts need the user's grant").with_hint("init script --world isolated"));
        }
        ctx.browser.page.next_script += 1;
        let id = format!("is{}", ctx.browser.page.next_script);
        let script = InitScript {
            id: id.clone(),
            source: text(&args, "js").unwrap_or_default().to_owned(),
            world,
            scope,
            key,
            agent: ctx.caller.agent_id().map(str::to_owned),
        };
        let targets: Vec<orbweave_platform::WebViewId> = ctx
            .browser
            .state
            .all_tabs()
            .iter()
            .map(|(_, tab)| tab.id.clone())
            .filter(|tab| script_applies(&script, ctx.browser, tab))
            .filter_map(|tab| ctx.browser.tabs.webview(&tab))
            .collect();
        let user_scripts = init_scripts(&ctx.browser.page.channel, &script);
        let applied = targets.iter().filter(|webview| user_scripts.iter().all(|script| ctx.app.add_user_script(**webview, script))).count();
        ctx.browser.page.scripts.push(script);
        responder.ok(json!({ "id": id, "applied": applied }));
    })
    .with_text(|value| {
        format!(
            "{} on {} live pages",
            value.get("id").and_then(Value::as_str).unwrap_or_default(),
            value.get("applied").and_then(Value::as_u64).unwrap_or(0)
        )
    })
}

pub fn perf_metrics() -> Command {
    let spec = CommandSpec {
        params: read_params(Vec::new()),
        output: Shape::object(vec![
            Field::required("supported", "The page exposes timing", Shape::Bool),
            Field::optional("memory_bytes", "Memory of the page's process, where the system reports it", Shape::Any),
            Field::optional("cpu_ms", "CPU time the page's process has used since it started", Shape::Any),
            Field::optional("process", "Number of the page's process, where the system reports it", Shape::Any),
            Field::optional("window_process", "Number of the process that draws the window around the page", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Page timing", args: r#"{}"#, cli: "perf metrics" }],
        ..dev_spec(
            "perf.metrics",
            &["perf", "metrics"],
            "Performance",
            "Read navigation timing, paints, LCP, CLS, long tasks, heap and resource totals",
            "Use to check how fast a page loads",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = pick_tab(ctx.browser, ctx.caller, &args, Access::Read).ok();
        let window = tab.as_ref().and_then(|tab| ctx.browser.windows.showing(tab)).map(|window| window.chrome);
        let window = window.and_then(|chrome| ctx.app.page_usage(chrome));
        let usage = tab.and_then(|tab| ctx.browser.tabs.webview(&tab)).and_then(|webview| ctx.app.page_usage(webview));
        engine_read(ctx, &args, responder, "perf", json!({}), move |_, live, mut value| {
            value["memory_bytes"] = json!(usage.map(|usage| usage.memory_bytes));
            value["cpu_ms"] = json!(usage.map(|usage| usage.cpu_ms));
            value["process"] = json!(usage.map(|usage| usage.process));
            value["window_process"] = json!(window.map(|usage| usage.process));
            value["tab"] = json!(live.tab);
            Ok(value)
        });
    })
    .with_text(|value| {
        let n = |pointer: &str| value.pointer(pointer).and_then(Value::as_f64).map(|v| format!("{v:.0}")).unwrap_or_else(|| "-".into());
        format!(
            "ttfb {}ms dcl {}ms load {}ms fcp {}ms lcp {}ms cls {} resources {}",
            n("/navigation/ttfb"),
            n("/navigation/dom_content_loaded"),
            n("/navigation/load"),
            n("/paint/first_contentful_paint"),
            n("/lcp"),
            value.get("cls").and_then(Value::as_f64).map(|v| format!("{v:.3}")).unwrap_or_else(|| "-".into()),
            n("/resources/count")
        )
    })
}

fn audit_json(mut value: Value) -> Value {
    let violations = value.get_mut("violations").and_then(Value::as_array_mut).into_iter().flatten();
    for reference in violations.filter_map(|violation| violation.get_mut("refs")?.as_array_mut()).flatten() {
        if let Some(raw) = reference.as_str() {
            *reference = json!(display_ref(raw));
        }
    }
    value
}

pub fn a11y_audit() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("within", "Region to audit", Shape::string()),
            Field::optional("rules", "Only these rules", Shape::array(Shape::string())),
        ]),
        output: Shape::object(vec![
            Field::required("violations", "rule, impact, count and the first 3 refs", Shape::array(Shape::Any)),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Audit the page", args: r#"{}"#, cli: "a11y audit" }],
        ..dev_spec(
            "a11y.audit",
            &["a11y", "audit"],
            "Accessibility audit",
            "Check the page for common accessibility problems",
            "Use to review a page you built or changed",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = json!({});
        if let Some(within) = text(&args, "within") {
            engine_args["target"] = json!(within);
        }
        if let Some(rules) = args.get("rules") {
            engine_args["rules"] = rules.clone();
        }
        with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
            let call = orbweave_engine::op_body("a11y", &engine_args);
            let body = match browser.built_in_page(&live.tab) {
                Some(_) => orbweave_engine::start_script() + &orbweave_engine::load_script(&browser.page.channel) + &call,
                None => call,
            };
            let tab = live.tab.clone();
            let done = move |result: Result<Value, Failure>| responder.send(result.map(|value| with_woke(audit_json(value), &live)));
            engine::call_eval(browser, app, &tab, World::Agent, body, Box::new(move |_, _, result| done(result)));
        });
    })
    .with_text(|value| {
        let lines: Vec<String> = value
            .get("violations")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|violation| {
                        let get = |key: &str| violation.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                        let refs: Vec<&str> = violation
                            .get("refs")
                            .and_then(Value::as_array)
                            .map(|refs| refs.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        format!(
                            "{} {} x{} {}",
                            get("impact"),
                            get("rule"),
                            violation.get("count").and_then(Value::as_u64).unwrap_or(0),
                            refs.join(" ")
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() { "no violations".into() } else { lines.join("\n") }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_and_bodies_become_function_bodies() {
        assert_eq!(function_body("document.title"), "return (document.title);");
        assert_eq!(function_body("return 1"), "return 1");
        assert_eq!(function_body("() => location.href"), "return await (() => location.href)(args);");
        assert_eq!(function_body("const a = 1; return a"), "const a = 1; return a");
    }

    #[test]
    fn results_are_cut_at_max_bytes() {
        let (value, cut) = truncate(json!("x".repeat(10)), 100);
        assert!(!cut);
        assert_eq!(value, json!("xxxxxxxxxx"));
        let (value, cut) = truncate(json!({ "a": "y".repeat(200) }), 64);
        assert!(cut);
        assert!(value.as_str().unwrap().ends_with("..."));
    }

    #[test]
    fn page_world_bodies_report_errors_as_json() {
        let body = page_world_body("return 1", &json!({ "a": 1 }));
        assert!(body.starts_with("const args = {\"a\":1};"));
        assert!(body.contains("eval_error"));
    }
}
