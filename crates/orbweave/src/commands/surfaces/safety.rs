use orbweave_core::AgentAccess;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::policy::{access, needs_approval, target_space};
use super::{agent_of, approvals, int, text};
use crate::command::{Command, Ctx, Responder, Surface};
use crate::error::CommandError;

pub fn permissions_get() -> Command {
    let spec = CommandSpec {
        id: "permissions.get",
        title: "Show permissions",
        summary: "Show what you may do in a Space: access level, which classes need approval and whether you are paused",
        when_to_use: "Use before a task in an unfamiliar Space, or after denied_by_policy to learn why",
        group: "safety",
        cli: &["permissions", "get"],
        positionals: &[],
        params: vec![Field::optional("space", "Space id or name; defaults to the active Space", Shape::string())],
        output: Shape::object(vec![
            Field::optional("agent", "Your agent id", Shape::string()),
            Field::optional("space", "The Space checked", Shape::string()),
            Field::required("access", "off, read_only or full", Shape::string()),
            Field::required("confirm", "never, sensitive or always", Shape::string()),
            Field::required("allowed", "Permission classes you may use", Shape::array(Shape::string())),
            Field::required("needs_approval", "Classes that wait for the user's approval", Shape::array(Shape::string())),
            Field::required("paused", "The user paused you", Shape::Bool),
            Field::required("stopped", "The user stopped agents", Shape::Bool),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example {
            summary: "Check access to the Work Space",
            args: r#"{"space":"Work"}"#,
            cli: "permissions get --space Work",
        }],
    };
    Command::new(spec, permissions).with_text(|value| {
        format!(
            "{} access, confirm {}; allowed {}; approval for {}",
            value["access"].as_str().unwrap_or_default(),
            value["confirm"].as_str().unwrap_or_default(),
            list(&value["allowed"]),
            if value["needs_approval"].as_array().is_some_and(Vec::is_empty) {
                "nothing".to_owned()
            } else {
                list(&value["needs_approval"])
            }
        )
    })
}

fn list(value: &Value) -> String {
    value.as_array().map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
}

pub fn access_name(access: AgentAccess) -> &'static str {
    match access {
        AgentAccess::Off => "off",
        AgentAccess::ReadOnly => "read_only",
        AgentAccess::Full => "full",
    }
}

fn permissions(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let browser = &*ctx.browser;
    let space = target_space(&browser.state, &args);
    if text(&args, "space").is_some() && space.is_none() {
        return responder.fail(CommandError::not_found("no such Space").with_hint("spaces_list"));
    }
    let level = access(&browser.state, &browser.settings.agents, space.as_deref());
    let confirm = browser.settings.agents.confirm_for(space.as_deref());
    let agent = agent_of(ctx.caller);
    let allowed: Vec<&str> = Permission::ALL
        .iter()
        .filter(|class| **class != Permission::Admin || agent.is_none())
        .filter(|class| match level {
            AgentAccess::Off => agent.is_none(),
            AgentAccess::ReadOnly => **class == Permission::Read || agent.is_none(),
            AgentAccess::Full => true,
        })
        .map(|class| class.as_str())
        .collect();
    let held: Vec<&str> = Permission::ALL.iter().filter(|class| needs_approval(**class, confirm)).map(|class| class.as_str()).collect();
    let paused = agent.as_deref().is_some_and(|agent| browser.agents.is_paused(agent));
    let stopped = agent.as_deref().map_or(browser.agents.killed, |agent| browser.agents.is_stopped(agent));
    responder.ok(super::compact(json!({
        "agent": agent,
        "space": space.as_deref().and_then(|id| browser.state.space(id)).map(|space| space.name.clone()),
        "access": access_name(level),
        "confirm": confirm.as_str(),
        "allowed": allowed,
        "needs_approval": held,
        "paused": paused,
        "stopped": stopped,
    })));
}

pub fn audit_read() -> Command {
    let spec = CommandSpec {
        id: "audit.read",
        title: "Read the audit log",
        summary: "Read your own recent calls from the audit log with their results",
        when_to_use: "Use to recover after a restart or to check which of your actions were denied or held",
        group: "safety",
        cli: &["audit", "read"],
        positionals: &[],
        params: vec![
            Field::optional("since", "Return entries after this sequence number", Shape::int_min(0)).with_default(json!(0)),
            Field::optional("limit", "Most entries to return", Shape::int_range(1, 500)).with_default(json!(50)),
            Field::optional("agent", "Agent to read; only the user can read other agents", Shape::string()),
        ],
        output: Shape::object(vec![
            Field::required(
                "entries",
                "Audit entries, oldest first",
                Shape::array(Shape::object(vec![
                    Field::required("seq", "Sequence number", Shape::integer()),
                    Field::required("t", "UTC time", Shape::string()),
                    Field::required("at_ms", "UTC time in milliseconds", Shape::integer()),
                    Field::required("agent", "Agent id", Shape::string()),
                    Field::required("tool", "Tool name", Shape::string()),
                    Field::required("params", "Arguments with secrets redacted", Shape::Any),
                    Field::optional("tab", "Tab the call was about", Shape::string()),
                    Field::optional("url", "URL of that tab", Shape::string()),
                    Field::required("result", "ok or the error code", Shape::string()),
                    Field::optional("approval", "Approval id when the call was held", Shape::string()),
                    Field::required("prev", "SHA-256 of the previous line in the file", Shape::string()),
                ])),
            ),
            Field::required("cursor", "Pass as since to read newer entries", Shape::integer()),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Read your last 20 calls", args: r#"{"limit":20}"#, cli: "audit read --limit 20" }],
    };
    Command::new(spec, read).with_text(|value| {
        let lines: Vec<String> = value["entries"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| {
                        let approval = entry["approval"].as_str().map(|id| format!(" ({id})")).unwrap_or_default();
                        format!(
                            "{} {} {} {}{approval}",
                            entry["t"].as_str().unwrap_or_default(),
                            entry["agent"].as_str().unwrap_or_default(),
                            entry["tool"].as_str().unwrap_or_default(),
                            entry["result"].as_str().unwrap_or_default()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() { "no audit entries".into() } else { lines.join("\n") }
    })
}

fn read(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let me = agent_of(ctx.caller);
    let wanted = text(&args, "agent").map(str::to_owned);
    let agent = match (&me, &wanted) {
        (Some(me), Some(wanted)) if me != wanted => {
            return responder
                .fail(CommandError::denied("agents read only their own audit entries").with_hint("audit_read without --agent"));
        }
        (Some(me), _) => Some(me.clone()),
        (None, wanted) => wanted.clone(),
    };
    let since = int(&args, "since").unwrap_or(0).max(0) as u64;
    let limit = int(&args, "limit").unwrap_or(50).max(1) as usize;
    let entries = ctx.browser.surfaces.audit.for_agent(agent.as_deref(), since, limit);
    let cursor = entries.last().map_or(since, |entry| entry.seq);
    responder.ok(json!({ "entries": entries, "cursor": cursor }));
}

pub fn audit_show() -> Command {
    let spec = CommandSpec {
        id: "audit.show",
        title: "Show the audit log",
        summary: "Open today's audit log file in a browser tab",
        when_to_use: "Use to review everything agents did today",
        group: "safety",
        cli: &["audit", "show"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![
            Field::required("path", "Path of today's audit file", Shape::string()),
            Field::required("entries", "Entries in memory", Shape::integer()),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Open the audit log", args: r#"{}"#, cli: "audit show" }],
    };
    Command::new(spec, show).with_text(|value| value["path"].as_str().unwrap_or_default().to_owned())
}

fn show(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let Some(path) = ctx.browser.surfaces.audit.file_for(orbweave_sys::now_ms()) else {
        return responder.fail(CommandError::not_found("the audit log has no directory").with_hint("doctor"));
    };
    if path.exists() {
        let url = format!("file://{}", path.display());
        ctx.browser.open_urls(ctx.app, vec![url], Surface::Menu);
    }
    responder.ok(json!({ "path": path.display().to_string(), "entries": ctx.browser.surfaces.audit.entries.len() }));
}

pub fn commands() -> Vec<Command> {
    vec![approvals::approval_wait(), approvals::approval_respond(), audit_read(), audit_show(), permissions_get()]
}
