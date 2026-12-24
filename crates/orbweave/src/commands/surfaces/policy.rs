use orbweave_core::{AgentAccess, AgentPolicy, ConfirmLevel, State};
use orbweave_registry::{CommandSpec, Permission};
use serde_json::Value;

use super::approvals::{self, Standing};
use crate::browser::Browser;
use crate::command::{Agent, Caller};
use crate::error::{CommandError, ErrorCode};

pub const REMOTE_CLIENT: &str = "remote";
pub const SELF_MANAGED: &[&str] = &["tab.claim", "tab.release", "tab.transfer"];

pub fn target_space(state: &State, args: &Value) -> Option<String> {
    if let Some(name) = args.get("space").and_then(Value::as_str) {
        return state.space(name).map(|space| space.id.clone());
    }
    if let Some(tab) = args.get("tab").and_then(Value::as_str) {
        return state.find_tab(tab).map(|(space, _)| space.id.clone());
    }
    Some(state.active().id.clone())
}

pub fn access(state: &State, policy: &AgentPolicy, space: Option<&str>) -> AgentAccess {
    if !policy.enabled {
        return AgentAccess::Off;
    }
    space.and_then(|id| state.space(id)).and_then(|space| space.policy.agent_access).unwrap_or(policy.default_access)
}

pub fn needs_approval(permission: Permission, confirm: ConfirmLevel) -> bool {
    match confirm {
        ConfirmLevel::Never => false,
        ConfirmLevel::Sensitive => permission == Permission::Sensitive,
        ConfirmLevel::Always => permission != Permission::Read,
    }
}

pub fn decide(permission: Permission, access: AgentAccess) -> Result<(), CommandError> {
    match (permission, access) {
        (Permission::Admin, _) => Err(CommandError::denied("this command is for the user only").with_hint("ask_human")),
        (_, AgentAccess::Off) => Err(CommandError::denied("agent access is off for this Space").with_hint("spaces_list")),
        (Permission::Read, _) => Ok(()),
        (_, AgentAccess::ReadOnly) => Err(CommandError::denied("agent access is read only for this Space").with_hint("read")),
        _ => Ok(()),
    }
}

pub fn remote_allows(permission: Permission, scope: Permission) -> bool {
    match scope {
        Permission::Read => permission == Permission::Read,
        Permission::Interact => matches!(permission, Permission::Read | Permission::Interact | Permission::Navigate),
        _ => permission != Permission::Admin,
    }
}

pub fn target_tab(browser: &Browser, spec: &CommandSpec, agent: &str, args: &Value) -> Option<String> {
    spec.param("tab")?;
    args.get("tab")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| browser.agents.get(agent).and_then(|session| session.current_tab.clone()))
        .filter(|tab| browser.state.find_tab(tab).is_some())
}

fn stopped() -> CommandError {
    CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop and tell the user")
}

fn paused(what: &str) -> CommandError {
    CommandError::new(ErrorCode::PausedByUser, what.to_owned()).with_hint("wait_resume")
}

pub fn check(browser: &mut Browser, spec: &CommandSpec, args: &Value, caller: &Caller) -> Result<(), CommandError> {
    let Caller::Agent(agent) = caller else {
        return Ok(());
    };
    let now = orbweave_sys::now_ms();
    browser.agents.touch(&agent.id, &agent.client, spec.id, now);
    if spec.permission == Permission::Admin {
        return decide(spec.permission, AgentAccess::Full);
    }
    if browser.agents.is_stopped(&agent.id) {
        return Err(stopped());
    }
    if agent.client == REMOTE_CLIENT && !remote_allows(spec.permission, browser.surfaces.remote_scope) {
        return Err(CommandError::denied(format!("the remote token does not allow {} commands", spec.permission.as_str()))
            .with_hint("ask the user for a token with more access"));
    }
    let space = target_space(&browser.state, args);
    decide(spec.permission, access(&browser.state, &browser.settings.agents, space.as_deref()))?;
    let tab = target_tab(browser, spec, &agent.id, args);
    if spec.permission != Permission::Read {
        check_control(browser, spec, agent, tab.as_deref())?;
    }
    if let Some(tab) = &tab {
        browser.agents.renew(tab, &agent.id, now);
    }
    let confirm = browser.settings.agents.confirm_for(space.as_deref());
    if !needs_approval(spec.permission, confirm) {
        return Ok(());
    }
    let print = approvals::fingerprint(spec.id, args);
    match browser.surfaces.approvals.standing(&agent.id, spec.id, &print) {
        Standing::Allowed => Ok(()),
        Standing::Denied => Err(CommandError::denied(format!("the user always denies {} for this agent", spec.tool_name()))
            .with_hint("ask_human instead of retrying")),
        Standing::Unknown => Err(approvals::hold(browser, &agent.id, spec, args)),
    }
}

fn check_control(browser: &Browser, spec: &CommandSpec, agent: &Agent, tab: Option<&str>) -> Result<(), CommandError> {
    if browser.agents.is_paused(&agent.id) && browser.agents.takeover_of(&agent.id).is_none() {
        return Err(paused("the user paused this agent"));
    }
    let Some(tab) = tab else {
        return Ok(());
    };
    if browser.agents.takeovers.contains_key(tab) || browser.surfaces.human.handoff_on(tab).is_some() {
        return Err(paused(&format!("the user is using {tab}")));
    }
    if SELF_MANAGED.contains(&spec.id) {
        return Ok(());
    }
    let owner = browser.state.find_tab(tab).and_then(|(_, entry)| entry.owner.clone());
    browser.agents.may_write(tab, &agent.id, owner.as_deref()).map_err(|reason| {
        CommandError::new(ErrorCode::LeaseConflict, reason).with_hint(format!("tab_clone {tab} or tab_claim {tab} after it is released"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_is_never_granted_to_agents() {
        assert_eq!(decide(Permission::Admin, AgentAccess::Full).unwrap_err().code, ErrorCode::DeniedByPolicy);
    }

    #[test]
    fn read_only_spaces_allow_only_reads() {
        assert!(decide(Permission::Read, AgentAccess::ReadOnly).is_ok());
        assert_eq!(decide(Permission::Navigate, AgentAccess::ReadOnly).unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert_eq!(decide(Permission::Read, AgentAccess::Off).unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert!(decide(Permission::Sensitive, AgentAccess::Full).is_ok());
    }

    #[test]
    fn only_sensitive_actions_need_approval_by_default() {
        assert!(needs_approval(Permission::Sensitive, ConfirmLevel::Sensitive));
        assert!(!needs_approval(Permission::Manage, ConfirmLevel::Sensitive));
        assert!(!needs_approval(Permission::Sensitive, ConfirmLevel::Never));
        assert!(needs_approval(Permission::Navigate, ConfirmLevel::Always));
        assert!(!needs_approval(Permission::Read, ConfirmLevel::Always));
    }

    #[test]
    fn remote_tokens_are_scoped() {
        assert!(remote_allows(Permission::Read, Permission::Read));
        assert!(!remote_allows(Permission::Interact, Permission::Read));
        assert!(remote_allows(Permission::Navigate, Permission::Interact));
        assert!(!remote_allows(Permission::Manage, Permission::Interact));
        assert!(remote_allows(Permission::Sensitive, Permission::Sensitive));
        assert!(!remote_allows(Permission::Admin, Permission::Sensitive));
    }

    #[test]
    fn the_space_comes_from_arguments_or_the_active_space() {
        let mut state = State::default();
        let work = state.add_space("Work", "w");
        state.space_mut(&work).unwrap().policy.agent_access = Some(AgentAccess::Off);
        let policy = AgentPolicy::default();
        let space = target_space(&state, &serde_json::json!({ "space": work }));
        assert_eq!(access(&state, &policy, space.as_deref()), AgentAccess::Off);
        let active = target_space(&state, &serde_json::json!({}));
        assert_eq!(access(&state, &policy, active.as_deref()), AgentAccess::Full);
        let disabled = AgentPolicy { enabled: false, ..AgentPolicy::default() };
        assert_eq!(access(&state, &disabled, active.as_deref()), AgentAccess::Off);
    }
}
