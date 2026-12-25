use std::time::Duration;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use super::{agent_of, int, text};
use crate::browser::Browser;
use crate::browser::agents::{Agents, DEFAULT_LEASE_MS, LeaseMode};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const MODES: &[&str] = &["read", "write"];
pub const SWEEP: Duration = Duration::from_secs(1);

fn tab_param() -> Field {
    Field::required("tab", "Tab id such as t7", Shape::string())
}

fn lease_shape() -> Shape {
    Shape::object(vec![
        Field::required("lease", "Lease id such as l3", Shape::string()),
        Field::required("tab", "The tab", Shape::string()),
        Field::required("mode", "read or write", Shape::string()),
        Field::required("expires_ms", "When the lease ends unless you keep using the tab", Shape::integer()),
    ])
}

fn owner_of(browser: &Browser, tab: &str) -> Result<Option<String>, CommandError> {
    browser
        .state
        .find_tab(tab)
        .map(|(_, entry)| entry.owner.clone())
        .ok_or_else(|| CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list --scope all"))
}

fn calling_agent(ctx: &Ctx<'_>) -> Result<String, CommandError> {
    agent_of(ctx.caller).ok_or_else(|| CommandError::not_found("leases are for agents").with_hint("agents_list"))
}

pub fn tab_claim() -> Command {
    let spec = CommandSpec {
        id: "tab.claim",
        title: "Claim a tab",
        summary: "Take a read or write lease on a tab so other agents cannot change it while you work",
        when_to_use: "Use before working in a tab another agent opened or released; read leases can be shared, write leases cannot",
        group: "leases",
        cli: &["tab", "claim"],
        positionals: &["tab"],
        params: vec![
            tab_param(),
            Field::optional("mode", "read or write", Shape::one_of(MODES)).with_default(json!("write")),
            Field::optional("ttl", "Milliseconds the lease lasts after your last call on the tab", Shape::int_range(1000, 3_600_000))
                .with_default(json!(DEFAULT_LEASE_MS)),
        ],
        output: lease_shape(),
        permission: Permission::Manage,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Claim tab t7 for writing", args: r#"{"tab":"t7"}"#, cli: "tab claim t7" }],
    };
    Command::new(spec, claim).with_text(|value| {
        format!(
            "{} {} lease on {}",
            value["lease"].as_str().unwrap_or_default(),
            value["mode"].as_str().unwrap_or_default(),
            value["tab"].as_str().unwrap_or_default()
        )
    })
}

fn claim(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").unwrap_or_default().to_owned();
    let result = calling_agent(ctx).and_then(|agent| {
        let owner = owner_of(ctx.browser, &tab)?;
        let mode = LeaseMode::parse(text(&args, "mode").unwrap_or("write"));
        let ttl = int(&args, "ttl").unwrap_or(DEFAULT_LEASE_MS);
        ctx.browser.agents.claim(&tab, &agent, owner.as_deref(), mode, ttl, orbweave_sys::now_ms()).map_err(|reason| {
            CommandError::new(ErrorCode::LeaseConflict, reason).with_hint(format!("tab_clone {tab}, or wait and claim again"))
        })
    });
    match result {
        Ok(lease) => {
            ctx.browser.changed();
            responder.ok(json!({ "lease": lease.id, "tab": lease.tab, "mode": lease.mode, "expires_ms": lease.expires_ms }));
        }
        Err(error) => responder.fail(error),
    }
}

pub fn tab_release() -> Command {
    let spec = CommandSpec {
        id: "tab.release",
        title: "Release a tab",
        summary: "Give up your lease on a tab, or let other agents use a tab you own",
        when_to_use: "Use when you are done with a tab so another agent can claim it",
        group: "leases",
        cli: &["tab", "release"],
        positionals: &["tab"],
        params: vec![tab_param()],
        output: Shape::object(vec![
            Field::required("tab", "The tab", Shape::string()),
            Field::required("released", "Something was released", Shape::Bool),
        ]),
        permission: Permission::Manage,
        effects: Effects { idempotent: true, ..Effects::WRITE },
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Release tab t7", args: r#"{"tab":"t7"}"#, cli: "tab release t7" }],
    };
    Command::new(spec, release).with_text(|value| {
        let verb = if value["released"] == true { "released" } else { "nothing to release on" };
        format!("{verb} {}", value["tab"].as_str().unwrap_or_default())
    })
}

fn release(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").unwrap_or_default().to_owned();
    let result = calling_agent(ctx).and_then(|agent| {
        let owner = owner_of(ctx.browser, &tab)?;
        Ok(ctx.browser.agents.release(&tab, &agent, owner.as_deref()))
    });
    match result {
        Ok(released) => {
            ctx.browser.changed();
            responder.ok(json!({ "tab": tab, "released": released }));
        }
        Err(error) => responder.fail(error),
    }
}

pub fn tab_transfer() -> Command {
    let spec = CommandSpec {
        id: "tab.transfer",
        title: "Transfer a tab",
        summary: "Hand a tab you own to another agent; it becomes that agent's tab",
        when_to_use: "Use as an orchestrator to give a prepared tab, such as a signed-in page, to a worker agent",
        group: "leases",
        cli: &["tab", "transfer"],
        positionals: &["tab"],
        params: vec![tab_param(), Field::required("toAgent", "Agent id that gets the tab, from agents_list", Shape::text(1, 200))],
        output: Shape::object(vec![
            Field::required("tab", "The tab", Shape::string()),
            Field::required("from", "Previous owner", Shape::string()),
            Field::required("to", "New owner", Shape::string()),
        ]),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example {
            summary: "Give tab t7 to codex",
            args: r#"{"tab":"t7","toAgent":"codex"}"#,
            cli: "tab transfer t7 --to-agent codex",
        }],
    };
    Command::new(spec, transfer).with_text(|value| {
        format!(
            "{} moved from {} to {}",
            value["tab"].as_str().unwrap_or_default(),
            value["from"].as_str().unwrap_or_default(),
            value["to"].as_str().unwrap_or_default()
        )
    })
}

fn transfer(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").unwrap_or_default().to_owned();
    let to = text(&args, "toAgent").unwrap_or_default().trim().to_owned();
    let result = calling_agent(ctx).and_then(|agent| {
        let owner = owner_of(ctx.browser, &tab)?;
        transferable(&ctx.browser.agents, &tab, &agent, owner.as_deref(), &to)?;
        let from = owner.unwrap_or_else(|| agent.clone());
        ctx.browser.agents.transfer(&tab, &from, &to);
        if let Some(entry) = ctx.browser.state.find_tab_mut(&tab) {
            entry.owner = Some(to.clone());
        }
        Ok(from)
    });
    match result {
        Ok(from) => {
            ctx.browser.changed();
            responder.ok(json!({ "tab": tab, "from": from, "to": to }));
        }
        Err(error) => responder.fail(error),
    }
}

pub fn transferable(agents: &Agents, tab: &str, agent: &str, owner: Option<&str>, to: &str) -> Result<(), CommandError> {
    let Some(owner) = owner else {
        return Err(CommandError::denied(format!("{tab} is the user's tab; only agent tabs can be transferred"))
            .with_hint("ask the user to hand the tab over"));
    };
    let holds_write = agents.leases.iter().any(|l| l.tab == tab && l.agent == agent && l.mode == LeaseMode::Write);
    if owner != agent && !holds_write {
        return Err(CommandError::new(ErrorCode::LeaseConflict, format!("{tab} is not yours to transfer"))
            .with_hint(format!("tab_claim {tab} first")));
    }
    if agents.record(to).is_none() {
        return Err(CommandError::not_found(format!("no agent {to}")).with_hint("agents_list"));
    }
    Ok(())
}

pub fn sweep(browser: &mut Browser, _app: &mut App) {
    super::track_tabs(browser);
    super::refresh_hidden(browser);
    let expired = browser.agents.expire(orbweave_sys::now_ms());
    for lease in &expired {
        browser.events.emit("lease_expired", json!({ "lease": lease.id, "tab": lease.tab, "agent": lease.agent }));
    }
    if !expired.is_empty() {
        browser.changed();
    }
    browser.timers.after(SWEEP, Box::new(sweep));
}

pub fn commands() -> Vec<Command> {
    vec![tab_claim(), tab_release(), tab_transfer()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_agent_tabs_move_and_only_to_known_agents() {
        let mut agents = Agents::default();
        agents.touch("codex", "cli", "tab.open", 0);
        agents.touch("claude", "cli", "tab.open", 0);
        assert_eq!(transferable(&agents, "t1", "codex", None, "claude").unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert!(transferable(&agents, "t1", "codex", Some("codex"), "claude").is_ok());
        assert_eq!(transferable(&agents, "t1", "codex", Some("codex"), "nobody").unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(transferable(&agents, "t1", "claude", Some("codex"), "claude").unwrap_err().code, ErrorCode::LeaseConflict);
        agents.release("t1", "codex", Some("codex"));
        agents.claim("t1", "claude", Some("codex"), LeaseMode::Write, 1000, 0).unwrap();
        assert!(transferable(&agents, "t1", "claude", Some("codex"), "codex").is_ok());
    }
}
