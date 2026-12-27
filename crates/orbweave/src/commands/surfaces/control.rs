use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::human::{return_to_background, show_to_user, wake_resumed};
use super::{boolean, compact, text};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder, Surface};
use crate::error::{CommandError, ErrorCode, Failure};

fn agent_param(description: &'static str) -> Field {
    Field::optional("id", description, Shape::string())
}

pub fn agents_list() -> Command {
    let spec = CommandSpec {
        id: "agents.list",
        title: "List agents",
        summary: "List connected agents with their tabs, status and what they are waiting on",
        when_to_use: "Use as an orchestrator to see which agent owns which tab before claiming or transferring one",
        group: "agents",
        cli: &["agents", "list"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![
            Field::required(
                "agents",
                "Known agents",
                Shape::array(Shape::object(vec![
                    Field::required("id", "Agent id such as claude-code#2", Shape::string()),
                    Field::required("name", "Name shown in the sidebar", Shape::string()),
                    Field::required("label", "Name shown in the sidebar", Shape::string()),
                    Field::required("client", "Client kind such as mcp, cli or http", Shape::string()),
                    Field::required("color", "Badge colour", Shape::string()),
                    Field::required("tabs", "Tabs the agent owns", Shape::array(Shape::string())),
                    Field::optional("current_tab", "The agent's current tab", Shape::string()),
                    Field::optional("status", "Caption from status_set", Shape::string()),
                    Field::optional("progress", "Fraction done from status_set", Shape::number()),
                    Field::required("paused", "Paused by the user", Shape::Bool),
                    Field::required("stopped", "Stopped by the user", Shape::Bool),
                    Field::optional("last_command", "The agent's last command", Shape::string()),
                    Field::required("last_seen_ms", "When the agent last called", Shape::integer()),
                    Field::required("waiting", "Questions and handoffs the agent waits on", Shape::array(Shape::Any)),
                    Field::required("leases", "Leases the agent holds", Shape::array(Shape::Any)),
                ])),
            ),
            Field::required("paused_all", "Every agent is paused", Shape::Bool),
            Field::required("killed", "The kill switch is on", Shape::Bool),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "List agents", args: r#"{}"#, cli: "agents list" }],
    };
    Command::new(spec, list).with_text(list_lines)
}

pub fn agents_json(browser: &Browser) -> Vec<Value> {
    browser
        .agents
        .records()
        .map(|record| {
            let owned: Vec<String> = browser
                .state
                .all_tabs()
                .iter()
                .filter(|(_, tab)| tab.owner.as_deref() == Some(record.id.as_str()))
                .map(|(_, tab)| tab.id.clone())
                .collect();
            compact(json!({
                "id": record.id,
                "name": record.label,
                "label": record.label,
                "client": record.client,
                "color": record.color,
                "tabs": owned,
                "current_tab": browser.agents.get(&record.id).and_then(|session| session.current_tab.clone()),
                "status": record.status,
                "progress": record.progress,
                "paused": browser.agents.is_paused(&record.id),
                "stopped": record.stopped || browser.agents.killed,
                "last_command": record.last_command,
                "last_seen_ms": record.last_seen_ms,
                "waiting": browser.surfaces.human.waiting_for(&record.id),
                "leases": browser.agents.leases.iter().filter(|lease| lease.agent == record.id).collect::<Vec<_>>(),
            }))
        })
        .collect()
}

fn list(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    responder.ok(json!({
        "agents": agents_json(ctx.browser),
        "paused_all": ctx.browser.agents.paused_all,
        "killed": ctx.browser.agents.killed,
    }));
}

fn list_lines(value: &Value) -> String {
    let mut lines: Vec<String> = value["agents"]
        .as_array()
        .map(|agents| {
            agents
                .iter()
                .map(|agent| {
                    let tabs: Vec<&str> =
                        agent["tabs"].as_array().map(|t| t.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                    let state = if agent["stopped"] == true {
                        "stopped"
                    } else if agent["paused"] == true {
                        "paused"
                    } else {
                        "active"
                    };
                    let status = agent["status"].as_str().map(|s| format!(" \"{s}\"")).unwrap_or_default();
                    format!("{} {state} tabs [{}]{status}", agent["id"].as_str().unwrap_or_default(), tabs.join(" "))
                })
                .collect()
        })
        .unwrap_or_default();
    if value["killed"] == true {
        lines.insert(0, "kill switch on".into());
    }
    if lines.is_empty() { "no agents".into() } else { lines.join("\n") }
}

pub fn agents_pause() -> Command {
    let spec = CommandSpec {
        id: "agents.pause",
        title: "Pause agents",
        summary: "Pause one agent or every agent; their write calls return paused_by_user",
        when_to_use: "Use to stop agents from acting for a moment without cancelling their work",
        group: "agents",
        cli: &["agents", "pause"],
        positionals: &["id"],
        params: vec![agent_param("Agent to pause; leave out to pause every agent")],
        output: Shape::object(vec![Field::required("paused", "Paused agents, or all", Shape::array(Shape::string()))]),
        permission: Permission::Admin,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+Shift+P"),
        examples: &[Example { summary: "Pause one agent", args: r#"{"id":"codex"}"#, cli: "agents pause codex" }],
    };
    Command::new(spec, pause).with_text(|value| format!("paused {}", joined(&value["paused"])))
}

fn joined(value: &Value) -> String {
    value.as_array().map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

fn known(browser: &Browser, id: &str) -> Result<(), CommandError> {
    if browser.agents.record(id).is_some() {
        Ok(())
    } else {
        Err(CommandError::not_found(format!("no agent {id}")).with_hint("agents_list"))
    }
}

fn pause(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    match text(&args, "id") {
        Some(id) => {
            if let Err(error) = known(ctx.browser, id) {
                return responder.fail(error);
            }
            if let Some(record) = ctx.browser.agents.record_mut(id) {
                record.paused = true;
            }
            halt_agents(ctx.browser, ctx.app, Some(id), &paused());
            ctx.browser.changed();
            responder.ok(json!({ "paused": [id] }));
        }
        None if ctx.browser.agents.paused_all && *ctx.caller == Caller::Human(Surface::Shortcut) => resume(ctx, args, responder),
        None => {
            ctx.browser.agents.paused_all = true;
            halt_agents(ctx.browser, ctx.app, None, &paused());
            ctx.browser.changed();
            responder.ok(json!({ "paused": ["all"] }));
        }
    }
}

pub fn agents_resume() -> Command {
    let spec = CommandSpec {
        id: "agents.resume",
        title: "Resume agents",
        summary: "Resume a paused or stopped agent, or every agent, and turn the kill switch off",
        when_to_use: "Use after a pause, a takeover or the kill switch to let agents continue",
        group: "agents",
        cli: &["agents", "resume"],
        positionals: &["id"],
        params: vec![agent_param("Agent to resume; leave out to resume every agent")],
        output: Shape::object(vec![Field::required("resumed", "Resumed agents, or all", Shape::array(Shape::string()))]),
        permission: Permission::Admin,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Resume every agent", args: r#"{}"#, cli: "agents resume" }],
    };
    Command::new(spec, resume).with_text(|value| format!("resumed {}", joined(&value["resumed"])))
}

fn end_takeovers(browser: &mut Browser, app: &mut App, agent: Option<&str>) {
    let tabs: Vec<String> = browser
        .agents
        .takeovers
        .iter()
        .filter(|(_, owner)| agent.is_none_or(|agent| agent == owner.as_str()))
        .map(|(tab, _)| tab.clone())
        .collect();
    for tab in tabs {
        if let Some(owner) = browser.agents.takeovers.remove(&tab) {
            let previous = browser.surfaces.takeover_previous.remove(&tab);
            return_to_background(browser, app, &tab, previous);
            browser.events.emit("resumed", json!({ "tab": tab, "agent": owner }));
        }
    }
}

fn resume(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let resumed = match text(&args, "id") {
        Some(id) => {
            if let Err(error) = known(ctx.browser, id) {
                return responder.fail(error);
            }
            if let Some(record) = ctx.browser.agents.record_mut(id) {
                record.paused = false;
                record.stopped = false;
            }
            end_takeovers(ctx.browser, ctx.app, Some(id));
            ctx.browser.events.emit("resumed", json!({ "agent": id }));
            vec![id.to_owned()]
        }
        None => {
            ctx.browser.agents.paused_all = false;
            ctx.browser.agents.killed = false;
            for record in ctx.browser.agents.records_mut() {
                record.paused = false;
                record.stopped = false;
            }
            end_takeovers(ctx.browser, ctx.app, None);
            ctx.browser.events.emit("resumed", json!({ "agent": "all" }));
            vec!["all".to_owned()]
        }
    };
    wake_resumed(ctx.browser);
    ctx.browser.changed();
    responder.ok(json!({ "resumed": resumed }));
}

pub fn agents_stop() -> Command {
    let spec = CommandSpec {
        id: "agents.stop",
        title: "Stop agents",
        summary: "Stop one agent, or with --all turn on the kill switch for every agent",
        when_to_use: "Use when an agent misbehaves; leases are revoked, waits are cancelled and agent tabs stop loading",
        group: "agents",
        cli: &["agents", "stop"],
        positionals: &["id"],
        params: vec![
            agent_param("Agent to stop"),
            Field::optional("all", "Stop every agent: the kill switch", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("stopped", "Stopped agents, or all", Shape::array(Shape::string())),
            Field::required("leases", "Leases revoked", Shape::integer()),
        ]),
        permission: Permission::Admin,
        effects: Effects { destructive: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[
            Example { summary: "Turn on the kill switch", args: r#"{"all":true}"#, cli: "agents stop --all" },
            Example { summary: "Stop one agent", args: r#"{"id":"codex"}"#, cli: "agents stop codex" },
        ],
    };
    Command::new(spec, stop).with_text(|value| format!("stopped {}", joined(&value["stopped"])))
}

fn halt_agents(browser: &mut Browser, app: &mut App, agent: Option<&str>, reason: &CommandError) -> Vec<String> {
    let ours = |owner: Option<&str>| owner.is_some_and(|owner| agent.is_none_or(|agent| owner == agent));
    let tabs: Vec<String> =
        browser.state.all_tabs().iter().filter(|(_, tab)| ours(tab.owner.as_deref())).map(|(_, tab)| tab.id.clone()).collect();
    for tab in &tabs {
        crate::commands::page::engine::halt(browser, app, tab, reason);
    }
    tabs
}

fn paused() -> CommandError {
    CommandError::new(ErrorCode::PausedByUser, "the user paused this agent").with_hint("wait_resume")
}

pub fn stop_agents(browser: &mut Browser, app: &mut App, agent: Option<&str>) -> usize {
    let revoked = browser.agents.revoke_all(agent);
    browser.surfaces.approvals.forget_agent(agent);
    for responder in browser.surfaces.approvals.take_waiters(agent) {
        responder.fail(CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop"));
    }
    let (responders, handoffs) = browser.surfaces.human.cancel_agent(agent);
    for responder in responders {
        responder.fail(CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop"));
    }
    for handoff in handoffs {
        return_to_background(browser, app, &handoff.tab, None);
    }
    browser.events.cancel_agent(agent);
    let killed = CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop");
    for tab in halt_agents(browser, app, agent, &killed) {
        if let Some(webview) = browser.tabs.webview(&tab) {
            app.stop(webview);
        }
    }
    revoked
}

fn stop(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let all = boolean(&args, "all");
    let stopped = match (text(&args, "id"), all) {
        (_, true) => {
            ctx.browser.agents.killed = true;
            ctx.browser.events.emit("kill_switch", json!({ "on": true }));
            None
        }
        (Some(id), false) => {
            if let Err(error) = known(ctx.browser, id) {
                return responder.fail(error);
            }
            if let Some(record) = ctx.browser.agents.record_mut(id) {
                record.stopped = true;
            }
            Some(id.to_owned())
        }
        (None, false) => {
            return responder.send(Err(Failure::Usage("agents stop needs an agent id or --all".into())));
        }
    };
    let revoked = stop_agents(ctx.browser, ctx.app, stopped.as_deref());
    ctx.browser.changed();
    responder.ok(json!({ "stopped": [stopped.unwrap_or_else(|| "all".into())], "leases": revoked }));
}

pub fn agents_show() -> Command {
    let spec = CommandSpec {
        id: "agents.show",
        title: "Show agent activity",
        summary: "Open the browser window with the sidebar's Agents section",
        when_to_use: "Use when the user asks to see what agents are doing",
        group: "agents",
        cli: &["agents", "show"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![Field::required("agents", "Agents listed in the sidebar", Shape::integer())]),
        permission: Permission::Manage,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+Shift+A"),
        examples: &[Example { summary: "Show agent activity", args: r#"{}"#, cli: "agents show" }],
    };
    Command::new(spec, show).with_text(|value| format!("{} agent(s)", value["agents"]))
}

fn show(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    if ctx.browser.windows.main().is_none() {
        crate::browser::windows::open_main(ctx.browser, ctx.app);
    }
    if let Some((window, chrome)) = ctx.browser.windows.main().map(|window| (window.id, window.chrome)) {
        let quiet = ctx.caller.is_agent();
        if !quiet {
            ctx.app.focus_window(window);
            ctx.app.focus_webview(chrome);
        }
        ctx.app.post_to_chrome(chrome, &json!({ "type": "agents", "quiet": quiet }).to_string());
    }
    ctx.browser.changed();
    responder.ok(json!({ "agents": ctx.browser.agents.records().count() }));
}

pub fn agents_take_over() -> Command {
    let spec = CommandSpec {
        id: "agents.take.over",
        title: "Take over agent tab",
        summary: "Take over an agent's tab to use it yourself, or hand it back",
        when_to_use: "Use when you want to act in a tab an agent is working in; the agent waits with paused_by_user",
        group: "agents",
        cli: &["agents", "take", "over"],
        positionals: &["tab"],
        params: vec![Field::optional(
            "tab",
            "Agent tab such as t7; defaults to the one in view, else the tab of the agent seen last",
            Shape::string(),
        )],
        output: Shape::object(vec![
            Field::required("tab", "The tab", Shape::string()),
            Field::required("agent", "Agent that owns the tab", Shape::string()),
            Field::required("taken_over", "true while you hold the tab, false once it is handed back", Shape::Bool),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        shortcut: Some("Mod+Shift+Enter"),
        examples: &[Example { summary: "Take over tab t7", args: r#"{"tab":"t7"}"#, cli: "agents take over t7" }],
    };
    Command::new(spec, take_over).with_text(|value| {
        let verb = if value["taken_over"] == true { "took over" } else { "handed back" };
        format!("{verb} {} from {}", value["tab"].as_str().unwrap_or_default(), value["agent"].as_str().unwrap_or_default())
    })
}

fn tab_to_take(browser: &Browser, caller: &Caller) -> Option<String> {
    let owned = |tab: &String| browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.owner.is_some());
    crate::commands::browse::util::current_tab(browser, caller).filter(owned).or_else(|| {
        browser
            .agents
            .records()
            .filter_map(|record| {
                let tab = browser.agents.get(&record.id)?.current_tab.clone().filter(owned)?;
                Some((record.last_seen_ms, tab))
            })
            .max()
            .map(|(_, tab)| tab)
    })
}

fn take_over(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let Some(tab) = text(&args, "tab").map(str::to_owned).or_else(|| tab_to_take(ctx.browser, ctx.caller)) else {
        return responder.fail(CommandError::not_found("no agent has a tab open").with_hint("tabs_list --scope all"));
    };
    let Some(owner) = ctx.browser.state.find_tab(&tab).map(|(_, entry)| entry.owner.clone()) else {
        return responder.fail(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
    };
    let Some(owner) = owner else {
        return responder.fail(CommandError::not_found(format!("{tab} is not an agent tab")).with_hint("tabs_list --scope all"));
    };
    if ctx.browser.agents.takeovers.remove(&tab).is_some() {
        let previous = ctx.browser.surfaces.takeover_previous.remove(&tab);
        return_to_background(ctx.browser, ctx.app, &tab, previous);
        ctx.browser.events.emit("resumed", json!({ "tab": tab, "agent": owner }));
        wake_resumed(ctx.browser);
        return responder.ok(json!({ "tab": tab, "agent": owner, "taken_over": false }));
    }
    crate::commands::page::secrecy::note_sign_in(ctx.browser, &tab);
    ctx.browser.agents.takeovers.insert(tab.clone(), owner.clone());
    crate::commands::page::engine::halt(ctx.browser, ctx.app, &tab, &paused());
    let previous = show_to_user(ctx.browser, ctx.app, &tab);
    if let Some(previous) = previous {
        ctx.browser.surfaces.takeover_previous.insert(tab.clone(), previous);
    }
    ctx.browser.events.emit("takeover", json!({ "tab": tab, "agent": owner }));
    ctx.browser.changed();
    responder.ok(json!({ "tab": tab, "agent": owner, "taken_over": true }));
}

pub fn agents_token_rotate() -> Command {
    let spec = CommandSpec {
        id: "agents.token.rotate",
        title: "Rotate the HTTP token",
        summary: "Replace the bearer token in run/token; clients using the old token get 401",
        when_to_use: "Use when the token may have leaked or a client should lose HTTP access",
        group: "agents",
        cli: &["agents", "token", "rotate"],
        positionals: &[],
        params: vec![],
        output: Shape::object(vec![Field::required("token_file", "Path of the new token file", Shape::string())]),
        permission: Permission::Admin,
        effects: Effects { destructive: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "Rotate the token", args: r#"{}"#, cli: "agents token rotate" }],
    };
    Command::new(spec, rotate)
        .with_text(|value| format!("rotated; the new token is in {}", value["token_file"].as_str().unwrap_or_default()))
}

fn rotate(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    match ctx.browser.boot.run_dir.rotate_token() {
        Ok(token) => {
            if let Some(server) = &ctx.browser.surfaces.server {
                server.set_token(&token);
            }
            responder.ok(json!({ "token_file": ctx.browser.boot.run_dir.token_file().display().to_string() }));
        }
        Err(error) => responder.send(Err(Failure::Internal(format!("cannot write the token file: {error}")))),
    }
}

pub fn commands() -> Vec<Command> {
    vec![agents_list(), agents_pause(), agents_resume(), agents_stop(), agents_show(), agents_take_over(), agents_token_rotate()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_lines_show_state_and_tabs() {
        let value = json!({
            "agents": [
                { "id": "codex", "tabs": ["t1", "t2"], "paused": false, "stopped": false, "status": "Reading" },
                { "id": "claude-code#1", "tabs": [], "paused": true, "stopped": false, "status": null },
            ],
            "killed": false,
        });
        assert_eq!(list_lines(&value), "codex active tabs [t1 t2] \"Reading\"\nclaude-code#1 paused tabs []");
        assert_eq!(list_lines(&json!({ "agents": [], "killed": false })), "no agents");
    }

    #[test]
    fn agent_controls_are_for_the_user_only() {
        for command in commands() {
            let expected = matches!(command.spec.id, "agents.list" | "agents.show");
            assert_eq!(command.spec.permission != Permission::Admin, expected, "{}", command.spec.id);
        }
    }
}
