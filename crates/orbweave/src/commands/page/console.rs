use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{Access, pick_tab, read_params, spec, text, whole};
use super::reading::engine_read;
use super::{resolve_dialog, tabs};
use crate::command::{Command, Responder};
use crate::error::{CommandError, Failure};

pub const LEVELS: &[&str] = &["error", "warn", "info", "log", "debug"];
pub const DIALOG_ACTIONS: &[&str] = &["accept", "dismiss"];
pub const RULES: &[&str] = &["accept", "dismiss", "ask"];
pub const PERMISSIONS: &[&str] = &["geolocation", "camera", "microphone", "notifications", "clipboard-read"];
pub const PERMISSION_STATES: &[&str] = &["granted", "denied", "prompt"];
const MESSAGE_LIMIT: usize = 300;

pub fn commands() -> Vec<Command> {
    vec![console_read(), errors_read(), dialog_handle(), dialog_policy(), permission_set()]
}

fn console_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    spec(id, cli, "page-console", title, summary, when)
}

pub fn cut(message: &str, limit: usize) -> String {
    if message.chars().count() <= limit {
        return message.to_owned();
    }
    let mut out: String = message.chars().take(limit).collect();
    out.push_str("...");
    out
}

pub fn level_matches(levels: &[String], level: &str) -> bool {
    if levels.is_empty() {
        return true;
    }
    let level = if level == "pageerror" {
        "error"
    } else if level == "trace" {
        "log"
    } else {
        level
    };
    levels.iter().any(|wanted| wanted == level)
}

pub fn fold(entries: &[Value], levels: &[String], pattern: Option<&str>, limit: usize) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for entry in entries {
        let level = entry.get("level").and_then(Value::as_str).unwrap_or("log");
        let message = entry.get("text").and_then(Value::as_str).unwrap_or_default();
        if !level_matches(levels, level) || pattern.is_some_and(|pattern| !message.contains(pattern)) {
            continue;
        }
        let message = cut(message, MESSAGE_LIMIT);
        if let Some(last) = out.last_mut()
            && last["message"] == json!(message)
            && last["level"] == json!(level)
        {
            last["repeat"] = json!(last["repeat"].as_u64().unwrap_or(1) + 1);
            continue;
        }
        let mut item = json!({ "seq": entry.get("seq"), "level": level, "time": entry.get("t"), "message": message, "repeat": 1 });
        if let Some(source) = entry.get("source").and_then(Value::as_str) {
            let line = entry.get("line").and_then(Value::as_u64).map(|line| format!(":{line}")).unwrap_or_default();
            item["source"] = json!(format!("{source}{line}"));
        }
        out.push(item);
    }
    let skip = out.len().saturating_sub(limit);
    out.split_off(skip)
}

fn entry_line(entry: &Value) -> String {
    let get = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let repeat = entry.get("repeat").and_then(Value::as_u64).unwrap_or(1);
    let times = if repeat > 1 { format!(" x{repeat}") } else { String::new() };
    let source = get("source");
    let at = if source.is_empty() { String::new() } else { format!(" ({})", super::common::short_url(&source)) };
    format!("{} {}{at}{times}", get("level"), get("message"))
}

pub fn console_read() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("since", "Only entries after this sequence number", Shape::int_min(0)),
            Field::optional("levels", "error, warn, info, log or debug", Shape::array(Shape::one_of(LEVELS))),
            Field::optional("pattern", "Only messages containing this text", Shape::string()),
            Field::optional("limit", "Most entries", Shape::int_range(1, 500)).with_default(json!(20)),
        ]),
        output: Shape::object(vec![
            Field::required("entries", "Entries: level, time, message, source, repeat", Shape::array(Shape::Any)),
            Field::optional("last", "Sequence number to pass as since next time", Shape::integer()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Recent errors", args: r#"{"levels":["error"]}"#, cli: "console read --levels error" }],
        ..console_spec(
            "console.read",
            &["console", "read"],
            "Read console",
            "Read the page console, folding repeats and cutting long messages",
            "Use when a page misbehaves and you need its own logs",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let levels: Vec<String> = args
            .get("levels")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let pattern = super::common::owned(&args, "pattern");
        let limit = whole(&args, "limit", 20) as usize;
        let engine_args = json!({ "since": whole(&args, "since", 0), "limit": 500 });
        engine_read(ctx, &args, responder, "console", engine_args, move |_, live, value| {
            let entries = value.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
            Ok(json!({ "tab": live.tab, "entries": fold(&entries, &levels, pattern.as_deref(), limit), "last": value.get("last") }))
        });
    })
    .with_text(|value| {
        let lines: Vec<String> =
            value.get("entries").and_then(Value::as_array).map(|list| list.iter().map(entry_line).collect()).unwrap_or_default();
        if lines.is_empty() { "no console entries".into() } else { lines.join("\n") }
    })
}

pub fn first_frames(stack: &str, count: usize) -> Vec<String> {
    stack.lines().map(str::trim).filter(|line| !line.is_empty()).take(count).map(str::to_owned).collect()
}

pub fn errors_read() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![Field::optional("since", "Only errors after this sequence number", Shape::int_min(0))]),
        output: Shape::object(vec![
            Field::required("errors", "Uncaught errors and unhandled rejections with up to 5 stack frames", Shape::array(Shape::Any)),
            Field::optional("last", "Sequence number to pass as since next time", Shape::integer()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Uncaught errors", args: r#"{}"#, cli: "errors read" }],
        ..console_spec(
            "errors.read",
            &["errors", "read"],
            "Read errors",
            "List uncaught errors and unhandled promise rejections",
            "Use when a click does nothing and the page may have thrown",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let engine_args = json!({ "since": whole(&args, "since", 0), "limit": 500 });
        engine_read(ctx, &args, responder, "console", engine_args, |_, live, value| {
            let errors: Vec<Value> = value
                .get("entries")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter(|entry| entry.get("level").and_then(Value::as_str) == Some("pageerror"))
                        .map(|entry| {
                            let stack = entry.get("stack").and_then(Value::as_str).unwrap_or_default();
                            json!({
                                "seq": entry.get("seq"),
                                "time": entry.get("t"),
                                "message": cut(entry.get("text").and_then(Value::as_str).unwrap_or_default(), MESSAGE_LIMIT),
                                "stack": first_frames(stack, 5),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({ "tab": live.tab, "errors": errors, "last": value.get("last") }))
        });
    })
    .with_text(|value| {
        let mut lines = Vec::new();
        for error in value.get("errors").and_then(Value::as_array).cloned().unwrap_or_default() {
            lines.push(error.get("message").and_then(Value::as_str).unwrap_or_default().to_owned());
            for frame in error.get("stack").and_then(Value::as_array).cloned().unwrap_or_default() {
                lines.push(format!("  {}", frame.as_str().unwrap_or_default()));
            }
        }
        if lines.is_empty() { "no uncaught errors".into() } else { lines.join("\n") }
    })
}

pub fn dialog_handle() -> Command {
    let spec = CommandSpec {
        positionals: &["action"],
        params: read_params(vec![
            Field::required("action", "accept or dismiss", Shape::one_of(DIALOG_ACTIONS)),
            Field::optional("text", "Answer for a prompt", Shape::string()),
        ]),
        output: Shape::object(vec![
            Field::required("kind", "alert, confirm, prompt or beforeunload", Shape::string()),
            Field::required("message", "Dialog message", Shape::string()),
            Field::required("accepted", "Accepted", Shape::Bool),
        ]),
        permission: Permission::Interact,
        effects: Effects::WRITE,
        examples: &[
            Example { summary: "Accept a confirm", args: r#"{"action":"accept"}"#, cli: "dialog handle accept" },
            Example { summary: "Answer a prompt", args: r#"{"action":"accept","text":"Ada"}"#, cli: "dialog handle accept --text Ada" },
        ],
        ..console_spec(
            "dialog.handle",
            &["dialog", "handle"],
            "Handle dialog",
            "Accept or dismiss the open JavaScript dialog",
            "Use when a call fails with dialog_open",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        let accept = text(&args, "action") == Some("accept");
        match resolve_dialog(ctx.browser, &tab, accept, super::common::owned(&args, "text")) {
            Some(summary) => responder.ok(summary),
            None => responder.fail(
                CommandError::not_found(format!("no dialog is open in {tab}")).with_hint("dialog_policy to answer dialogs automatically"),
            ),
        }
    })
    .with_text(|value| {
        let verb = if value.get("accepted").and_then(Value::as_bool) == Some(true) { "accepted" } else { "dismissed" };
        format!(
            "{verb} {} {:?}",
            value.get("kind").and_then(Value::as_str).unwrap_or_default(),
            value.get("message").and_then(Value::as_str).unwrap_or_default()
        )
    })
}

fn respond_rules(responder: Responder, tab: String, rules: Value) {
    responder.ok(json!({ "tab": tab, "rules": rules }));
}

pub fn dialog_policy() -> Command {
    let rule = |name: &'static str| Field::optional(name, "accept, dismiss or ask", Shape::one_of(RULES));
    let spec = CommandSpec {
        params: read_params(vec![
            rule("alert"),
            rule("confirm"),
            rule("prompt"),
            rule("beforeunload"),
            Field::optional("promptText", "Text to answer accepted prompts with", Shape::string()),
        ]),
        output: Shape::object(vec![
            Field::required("rules", "The tab's rules", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        permission: Permission::Manage,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        examples: &[Example { summary: "Stop on confirms", args: r#"{"confirm":"ask"}"#, cli: "dialog policy --confirm ask" }],
        ..console_spec(
            "dialog.policy",
            &["dialog", "policy"],
            "Dialog policy",
            "Choose how the tab answers alerts, confirms, prompts and leave-page dialogs",
            "Use before a flow that raises dialogs you want handled for you",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        tabs::apply_rules(ctx.browser, &tab, Some(&args));
        if let Some(prompt) = super::common::owned(&args, "promptText") {
            ctx.browser.page.tab(&tab).prompt_text = Some(prompt);
        }
        let rules = ctx.browser.page.tab(&tab).rules.to_value();
        respond_rules(responder, tab, rules);
    })
    .with_text(|value| {
        let rules = value.get("rules").cloned().unwrap_or_default();
        let get = |key: &str| rules.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        format!("alert {} confirm {} prompt {} beforeunload {}", get("alert"), get("confirm"), get("prompt"), get("beforeunload"))
    })
}

pub fn permission_set() -> Command {
    let spec = CommandSpec {
        positionals: &["origin"],
        params: vec![
            Field::required("origin", "Site, such as example.com", Shape::string()),
            Field::required("permission", "geolocation, camera, microphone, notifications or clipboard-read", Shape::one_of(PERMISSIONS)),
            Field::required("state", "granted, denied or prompt", Shape::one_of(PERMISSION_STATES)),
        ],
        output: Shape::object(vec![
            Field::required("ok", "Stored", Shape::Bool),
            Field::optional("enforced", "This engine asks the browser for it", Shape::Bool),
        ]),
        permission: Permission::Sensitive,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        examples: &[Example {
            summary: "Allow location",
            args: r#"{"origin":"example.com","permission":"geolocation","state":"granted"}"#,
            cli: "permission set example.com --permission geolocation --state granted",
        }],
        ..console_spec(
            "permission.set",
            &["permission", "set"],
            "Set permission",
            "Grant or deny a site permission for agent tabs",
            "Use before a page asks for location, camera, microphone or notifications",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let host = orbweave_core::origin_host(text(&args, "origin").unwrap_or_default()).to_ascii_lowercase();
        if host.is_empty() {
            return responder.send(Err(Failure::Usage("origin is empty".into())));
        }
        let permission = text(&args, "permission").unwrap_or_default().to_owned();
        let key = (host, permission.clone());
        match text(&args, "state") {
            Some("granted") => ctx.browser.page.permissions.insert(key, true),
            Some("denied") => ctx.browser.page.permissions.insert(key, false),
            _ => ctx.browser.page.permissions.remove(&key),
        };
        responder.ok(json!({ "ok": true, "enforced": matches!(permission.as_str(), "camera" | "microphone") }));
    })
    .with_text(|value| {
        if value.get("enforced").and_then(Value::as_bool) == Some(true) {
            "ok".into()
        } else {
            "ok (stored; this engine decides this permission itself)".into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_entries_fold_and_filter() {
        let entries = vec![
            json!({ "seq": 1, "level": "log", "text": "boot" }),
            json!({ "seq": 2, "level": "error", "text": "boom", "source": "https://a.test/app.js", "line": 4 }),
            json!({ "seq": 3, "level": "error", "text": "boom" }),
            json!({ "seq": 4, "level": "pageerror", "text": "Uncaught TypeError" }),
        ];
        let errors = fold(&entries, &["error".into()], None, 20);
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0]["repeat"], json!(2));
        assert_eq!(errors[0]["source"], json!("https://a.test/app.js:4"));
        assert_eq!(fold(&entries, &[], Some("boot"), 20).len(), 1);
        assert_eq!(fold(&entries, &[], None, 1).len(), 1);
        assert_eq!(cut(&"x".repeat(400), 300).len(), 303);
    }

    #[test]
    fn stacks_keep_five_frames() {
        let stack = "a\n b\n\nc\nd\ne\nf\ng";
        assert_eq!(first_frames(stack, 5), vec!["a", "b", "c", "d", "e"]);
    }
}
