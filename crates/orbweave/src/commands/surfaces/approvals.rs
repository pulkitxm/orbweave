use std::time::Duration;

use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde::Serialize;
use serde_json::{Value, json};

use super::policy::Scope;
use super::{agent_of, int, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const EXPIRY: Duration = Duration::from_secs(120);
pub const KEEP_RESOLVED: usize = 200;
pub const EXPIRED_SHOWN_MS: i64 = 60_000;
pub const DECISIONS: &[&str] = &["allow_once", "allow_task", "deny", "always_deny"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    AllowOnce,
    AllowTask,
    Deny,
    AlwaysDeny,
    Expired,
}

impl Decision {
    pub fn parse(text: &str) -> Option<Decision> {
        match text {
            "allow_once" => Some(Decision::AllowOnce),
            "allow_task" => Some(Decision::AllowTask),
            "deny" => Some(Decision::Deny),
            "always_deny" => Some(Decision::AlwaysDeny),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Decision::AllowOnce => "allow_once",
            Decision::AllowTask => "allow_task",
            Decision::Deny => "deny",
            Decision::AlwaysDeny => "always_deny",
            Decision::Expired => "expired",
        }
    }

    pub const fn allows(self) -> bool {
        matches!(self, Decision::AllowOnce | Decision::AllowTask)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Approval {
    pub id: String,
    pub agent: String,
    pub command: String,
    pub tool: String,
    pub fingerprint: String,
    pub summary: String,
    pub detail: String,
    pub tab: Option<String>,
    pub created_ms: i64,
    pub decision: Option<Decision>,
    #[serde(skip)]
    pub resolved_ms: i64,
}

impl Approval {
    pub fn new(agent: &str, command: &str, tool: &str, fingerprint: String, tab: Option<&str>) -> Approval {
        Approval {
            id: String::new(),
            agent: agent.to_owned(),
            command: command.to_owned(),
            tool: tool.to_owned(),
            fingerprint,
            summary: String::new(),
            detail: String::new(),
            tab: tab.map(str::to_owned),
            created_ms: orbweave_sys::now_ms(),
            decision: None,
            resolved_ms: 0,
        }
    }

    pub fn worded(self, summary: String, detail: String) -> Approval {
        Approval { summary, detail, ..self }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Grant {
    agent: String,
    command: String,
    fingerprint: Option<String>,
    allow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Allowed,
    Denied,
    Unknown,
}

#[derive(Default)]
pub struct Approvals {
    next: u64,
    pub list: Vec<Approval>,
    grants: Vec<Grant>,
    waiters: Vec<(String, Responder)>,
}

impl std::fmt::Debug for Approvals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Approvals").field("list", &self.list).field("waiters", &self.waiters.len()).finish()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub tabs: Vec<(String, String)>,
    pub spaces: Vec<String>,
}

impl Place {
    pub fn of(browser: &Browser, tabs: &[String], scope: &Scope) -> Place {
        let site = |tab: &String| {
            let url = browser.tab_url(tab);
            (tab.clone(), crate::commands::env::util::origin_of(&url).unwrap_or(url))
        };
        let spaces = match scope {
            Scope::Spaces(spaces) => spaces.clone(),
            Scope::Global => Vec::new(),
        };
        Place { tabs: tabs.iter().map(site).collect(), spaces }
    }

    fn sites(&self) -> String {
        self.tabs.iter().map(|(tab, site)| format!(" in {tab} on {site}")).collect()
    }
}

pub fn fingerprint(command: &str, args: &Value, place: &Place) -> String {
    format!("{command} {args}{} {}", place.sites(), place.spaces.join(" "))
}

impl Approvals {
    pub fn standing(&mut self, agent: &str, command: &str, print: &str) -> Standing {
        if self.grants.iter().any(|g| g.agent == agent && g.command == command && !g.allow) {
            return Standing::Denied;
        }
        let Some(index) = self
            .grants
            .iter()
            .position(|g| g.agent == agent && g.command == command && g.allow && g.fingerprint.as_deref().is_none_or(|f| f == print))
        else {
            return Standing::Unknown;
        };
        if self.grants[index].fingerprint.is_some() {
            self.grants.remove(index);
        }
        Standing::Allowed
    }

    pub fn pending_for(&self, agent: &str, print: &str) -> Option<&Approval> {
        self.list.iter().find(|a| a.decision.is_none() && a.agent == agent && a.fingerprint == print)
    }

    pub fn request(&mut self, mut approval: Approval) -> String {
        self.next += 1;
        approval.id = format!("a{}", self.next);
        let id = approval.id.clone();
        self.list.push(approval);
        let resolved = self.list.iter().filter(|a| a.decision.is_some()).count();
        let mut extra = resolved.saturating_sub(KEEP_RESOLVED);
        self.list.retain(|a| {
            if extra > 0 && a.decision.is_some() {
                extra -= 1;
                return false;
            }
            true
        });
        id
    }

    pub fn get(&self, id: &str) -> Option<&Approval> {
        self.list.iter().find(|a| a.id == id)
    }

    pub fn pending(&self) -> impl Iterator<Item = &Approval> {
        self.list.iter().filter(|a| a.decision.is_none())
    }

    pub fn shown(&self, now: i64) -> impl Iterator<Item = &Approval> {
        self.list.iter().filter(move |a| match a.decision {
            None => true,
            Some(Decision::Expired) => now - a.resolved_ms < EXPIRED_SHOWN_MS,
            Some(_) => false,
        })
    }

    pub fn resolve(&mut self, id: &str, decision: Decision) -> Option<(Approval, Vec<Responder>)> {
        let approval = self.list.iter_mut().find(|a| a.id == id && a.decision.is_none())?;
        approval.decision = Some(decision);
        approval.resolved_ms = orbweave_sys::now_ms();
        let approval = approval.clone();
        let grant = |fingerprint: Option<String>, allow: bool| Grant {
            agent: approval.agent.clone(),
            command: approval.command.clone(),
            fingerprint,
            allow,
        };
        match decision {
            Decision::AllowOnce => self.grants.push(grant(Some(approval.fingerprint.clone()), true)),
            Decision::AllowTask => self.grants.push(grant(None, true)),
            Decision::AlwaysDeny => self.grants.push(grant(None, false)),
            Decision::Deny | Decision::Expired => {}
        }
        let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiters).into_iter().partition(|(wanted, _)| wanted == id);
        self.waiters = waiting;
        Some((approval, ready.into_iter().map(|(_, responder)| responder).collect()))
    }

    pub fn wait(&mut self, id: &str, responder: Responder) {
        self.waiters.push((id.to_owned(), responder));
    }

    pub fn take_waiters(&mut self, agent: Option<&str>) -> Vec<Responder> {
        let ids: Vec<String> = self.list.iter().filter(|a| agent.is_none_or(|agent| a.agent == agent)).map(|a| a.id.clone()).collect();
        let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiters).into_iter().partition(|(id, _)| ids.contains(id));
        self.waiters = kept;
        taken.into_iter().map(|(_, responder)| responder).collect()
    }

    pub fn forget_agent(&mut self, agent: Option<&str>) {
        self.grants.retain(|g| agent.is_some_and(|agent| g.agent != agent));
        for approval in &mut self.list {
            if approval.decision.is_none() && agent.is_none_or(|agent| approval.agent == agent) {
                approval.decision = Some(Decision::Deny);
            }
        }
    }
}

pub fn outcome(approval: &Approval) -> Result<Value, CommandError> {
    match approval.decision {
        Some(decision) if decision.allows() => Ok(json!({ "id": approval.id, "allowed": true, "decision": decision.as_str() })),
        Some(Decision::Expired) => {
            Err(CommandError::denied(format!("approval {} expired without an answer", approval.id)).with_hint("ask_human"))
        }
        Some(decision) => Err(CommandError::denied(format!("the user denied approval {} ({})", approval.id, decision.as_str()))
            .with_hint("ask_human instead of retrying")),
        None => Err(CommandError::timeout(format!("approval {} is still waiting for the user", approval.id))
            .with_hint(format!("approval_wait id={}", approval.id))),
    }
}

pub fn summary_of(spec: &CommandSpec, args: &Value) -> String {
    if spec.id == "init.script" {
        return "add a script that runs on every site opened from now on, where it can read your sign-ins,".into();
    }
    let subject = ["url", "target", "tab", "space", "path"].iter().find_map(|key| args.get(*key).and_then(Value::as_str));
    let title = spec.title.to_lowercase();
    match subject {
        Some(subject) => format!("{title} {subject}"),
        None => title,
    }
}

pub fn hold(browser: &mut Browser, agent: &str, spec: &CommandSpec, args: &Value, place: &Place) -> CommandError {
    let tool = spec.tool_name();
    let tab = place.tabs.last().map(|(tab, _)| tab.as_str());
    let approval = Approval::new(agent, spec.id, &tool, fingerprint(spec.id, args, place), tab)
        .worded(format!("{}{}", summary_of(spec, args), place.sites()), format!("{tool} {}", super::audit::redact(args)));
    ask(browser, approval)
}

pub fn ask(browser: &mut Browser, approval: Approval) -> CommandError {
    if let Some(existing) = browser.surfaces.approvals.pending_for(&approval.agent, &approval.fingerprint) {
        return held(existing);
    }
    let event = json!({ "agent": approval.agent, "tool": approval.tool, "tab": approval.tab });
    let id = browser.surfaces.approvals.request(approval);
    browser.events.emit("approval_requested", json!({ "id": id, "agent": event["agent"], "tool": event["tool"], "tab": event["tab"] }));
    let expiring = id.clone();
    browser.timers.after(
        EXPIRY,
        Box::new(move |browser: &mut Browser, _app: &mut App| {
            settle(browser, &expiring, Decision::Expired);
        }),
    );
    browser.changed();
    match browser.surfaces.approvals.get(&id) {
        Some(approval) => held(approval),
        None => CommandError::new(ErrorCode::ApprovalRequired, "this action needs the user's approval"),
    }
}

fn held(approval: &Approval) -> CommandError {
    CommandError::new(ErrorCode::ApprovalRequired, format!("{} (approval {})", approval.summary, approval.id))
        .with_hint(format!("approval_wait id={}", approval.id))
}

pub fn settle(browser: &mut Browser, id: &str, decision: Decision) -> Option<Approval> {
    let (approval, waiters) = browser.surfaces.approvals.resolve(id, decision)?;
    browser.events.emit(
        "approval_resolved",
        json!({ "id": approval.id, "agent": approval.agent, "decision": decision.as_str(), "tab": approval.tab }),
    );
    for responder in waiters {
        responder.result(outcome(&approval));
    }
    browser.changed();
    Some(approval)
}

fn id_param() -> Field {
    Field::required("id", "Approval id such as a7, from the approval_required error", Shape::string())
}

pub fn approval_wait() -> Command {
    let spec = CommandSpec {
        id: "approval.wait",
        title: "Wait for approval",
        summary: "Wait until the user allows or denies a held action",
        when_to_use: "Use right after an approval_required error, then retry the same call once it is allowed",
        group: "safety",
        cli: &["approval", "wait"],
        positionals: &["id"],
        params: vec![
            id_param(),
            Field::optional("timeout", "Milliseconds to wait", Shape::int_range(0, 600_000)).with_default(json!(120_000)),
        ],
        output: Shape::object(vec![
            Field::required("id", "Approval id", Shape::string()),
            Field::required("allowed", "The user allowed the action", Shape::Bool),
            Field::required("decision", "allow_once or allow_task", Shape::string()),
        ]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[Example { summary: "Wait for approval a7", args: r#"{"id":"a7"}"#, cli: "approval wait a7" }],
    };
    Command::new(spec, wait).with_text(|value| {
        if value.get("decision").and_then(Value::as_str) == Some("allow_task") {
            "approved for this task".into()
        } else {
            "approved once".into()
        }
    })
}

fn wait(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let agent = agent_of(ctx.caller);
    let Some(approval) = ctx.browser.surfaces.approvals.get(&id).cloned() else {
        return responder.fail(CommandError::not_found(format!("no approval {id}")).with_hint("retry the action to get a new approval id"));
    };
    if agent.as_deref().is_some_and(|agent| agent != approval.agent) {
        return responder.fail(CommandError::not_found(format!("no approval {id} for this agent")).with_hint("audit_read"));
    }
    if approval.decision.is_some() {
        return responder.result(outcome(&approval));
    }
    ctx.browser.surfaces.approvals.wait(&id, responder);
    let timeout = Duration::from_millis(int(&args, "timeout").unwrap_or(120_000).max(0) as u64);
    let waiting = id.clone();
    ctx.browser.timers.after(
        timeout,
        Box::new(move |browser: &mut Browser, _app: &mut App| {
            let Some(approval) = browser.surfaces.approvals.get(&waiting).cloned() else { return };
            if approval.decision.is_some() {
                return;
            }
            let (ready, kept): (Vec<_>, Vec<_>) =
                std::mem::take(&mut browser.surfaces.approvals.waiters).into_iter().partition(|(wanted, _)| *wanted == waiting);
            browser.surfaces.approvals.waiters = kept;
            for (_, responder) in ready {
                responder.result(outcome(&approval));
            }
        }),
    );
}

pub fn approval_respond() -> Command {
    let spec = CommandSpec {
        id: "approval.respond",
        title: "Answer approval",
        summary: "Allow or deny an action an agent is waiting on",
        when_to_use: "Use from the approval prompt; agents can never answer their own approvals",
        group: "safety",
        cli: &["approval", "respond"],
        positionals: &["id"],
        params: vec![
            id_param(),
            Field::required("decision", "allow_once, allow_task, deny or always_deny", Shape::one_of(DECISIONS)),
            Field::optional("allow", "Shorthand the prompt sends along with the decision", Shape::Bool),
        ],
        output: Shape::object(vec![
            Field::required("id", "Approval id", Shape::string()),
            Field::required("decision", "The recorded decision", Shape::string()),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example {
            summary: "Allow a held action once",
            args: r#"{"id":"a7","decision":"allow_once"}"#,
            cli: "approval respond a7 --decision allow_once",
        }],
    };
    Command::new(spec, respond).with_text(|value| {
        format!("{} {}", value.get("id").and_then(Value::as_str).unwrap_or_default(), value["decision"].as_str().unwrap_or_default())
    })
}

fn respond(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let Some(decision) = text(&args, "decision").and_then(Decision::parse) else {
        return responder.fail(CommandError::not_found("unknown decision"));
    };
    match settle(ctx.browser, &id, decision) {
        Some(approval) => responder.ok(json!({ "id": approval.id, "decision": decision.as_str() })),
        None => responder.fail(CommandError::not_found(format!("no pending approval {id}")).with_hint("agents_show")),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::error::{Failure, Outcome};

    fn approval(agent: &str, print: &str) -> Approval {
        Approval {
            id: String::new(),
            agent: agent.into(),
            command: "tab.open".into(),
            tool: "tab_open".into(),
            fingerprint: print.into(),
            summary: "open tab https://a.test".into(),
            detail: String::new(),
            tab: None,
            created_ms: 0,
            decision: None,
            resolved_ms: 0,
        }
    }

    #[test]
    fn expired_approvals_stay_visible_for_a_minute_without_actions() {
        let mut approvals = Approvals::default();
        let expired = approvals.request(approval("codex", "p1"));
        let denied = approvals.request(approval("codex", "p2"));
        let open = approvals.request(approval("codex", "p3"));
        approvals.resolve(&expired, Decision::Expired).unwrap();
        approvals.resolve(&denied, Decision::Deny).unwrap();
        let now = approvals.get(&expired).unwrap().resolved_ms;
        let ids = |now| approvals.shown(now).map(|a| a.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(now), vec![expired.clone(), open.clone()]);
        assert_eq!(ids(now + EXPIRED_SHOWN_MS), vec![open]);
    }

    #[test]
    fn allow_once_is_consumed_by_the_matching_retry() {
        let mut approvals = Approvals::default();
        let id = approvals.request(approval("codex", "p1"));
        assert_eq!(id, "a1");
        assert_eq!(approvals.standing("codex", "tab.open", "p1"), Standing::Unknown);
        approvals.resolve(&id, Decision::AllowOnce).unwrap();
        assert_eq!(approvals.standing("codex", "tab.open", "p2"), Standing::Unknown);
        assert_eq!(approvals.standing("claude", "tab.open", "p1"), Standing::Unknown);
        assert_eq!(approvals.standing("codex", "tab.open", "p1"), Standing::Allowed);
        assert_eq!(approvals.standing("codex", "tab.open", "p1"), Standing::Unknown);
    }

    #[test]
    fn task_grants_last_and_always_deny_wins() {
        let mut approvals = Approvals::default();
        let id = approvals.request(approval("codex", "p1"));
        approvals.resolve(&id, Decision::AllowTask).unwrap();
        assert_eq!(approvals.standing("codex", "tab.open", "p9"), Standing::Allowed);
        assert_eq!(approvals.standing("codex", "tab.open", "p9"), Standing::Allowed);
        let id = approvals.request(approval("codex", "p2"));
        approvals.resolve(&id, Decision::AlwaysDeny).unwrap();
        assert_eq!(approvals.standing("codex", "tab.open", "p9"), Standing::Denied);
        approvals.forget_agent(Some("codex"));
        assert_eq!(approvals.standing("codex", "tab.open", "p9"), Standing::Unknown);
    }

    #[test]
    fn old_answers_are_dropped_but_pending_ones_stay() {
        let mut approvals = Approvals::default();
        let first = approvals.request(approval("codex", "p0"));
        for n in 0..KEEP_RESOLVED + 5 {
            let id = approvals.request(approval("codex", &format!("p{}", n + 1)));
            approvals.resolve(&id, Decision::Deny).unwrap();
        }
        approvals.request(approval("codex", "last"));
        assert!(approvals.get(&first).is_some());
        assert_eq!(approvals.list.iter().filter(|a| a.decision.is_some()).count(), KEEP_RESOLVED);
    }

    #[test]
    fn resolving_answers_waiters_once() {
        let mut approvals = Approvals::default();
        let id = approvals.request(approval("codex", "p1"));
        let seen: Rc<RefCell<Vec<Outcome>>> = Rc::default();
        let sink = Rc::clone(&seen);
        approvals.wait(&id, Responder::new(move |outcome| sink.borrow_mut().push(outcome)));
        let (resolved, waiters) = approvals.resolve(&id, Decision::Deny).unwrap();
        assert_eq!(waiters.len(), 1);
        for responder in waiters {
            responder.result(outcome(&resolved));
        }
        let seen = seen.borrow();
        let Err(Failure::Command(error)) = &seen[0] else { panic!("denied") };
        assert_eq!(error.code, ErrorCode::DeniedByPolicy);
        assert!(approvals.resolve(&id, Decision::AllowOnce).is_none());
    }

    #[test]
    fn outcomes_follow_the_decision() {
        let mut held = approval("codex", "p1");
        held.id = "a3".into();
        assert_eq!(outcome(&held).unwrap_err().code, ErrorCode::Timeout);
        held.decision = Some(Decision::AllowTask);
        assert_eq!(outcome(&held).unwrap()["decision"], "allow_task");
        held.decision = Some(Decision::Expired);
        assert!(outcome(&held).unwrap_err().message.contains("expired"));
    }

    #[test]
    fn summaries_name_the_subject() {
        let spec = approval_wait().spec;
        assert_eq!(summary_of(&spec, &json!({ "url": "https://a.test" })), "wait for approval https://a.test");
        assert_eq!(summary_of(&spec, &json!({})), "wait for approval");
    }
}
