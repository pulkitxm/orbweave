use orbweave_core::{AgentAccess, AgentPolicy, State};
use orbweave_registry::{CommandSpec, Permission};
use serde_json::Value;

use crate::browser::Browser;
use crate::command::Caller;
use crate::error::{CommandError, ErrorCode};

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

pub fn decide(permission: Permission, access: AgentAccess, confirm_sensitive: bool) -> Result<(), CommandError> {
    match (permission, access) {
        (Permission::Admin, _) => Err(CommandError::denied("this command is for the user only").with_hint("ask_human")),
        (_, AgentAccess::Off) => Err(CommandError::denied("agent access is off for this Space").with_hint("spaces_list")),
        (Permission::Read, _) => Ok(()),
        (_, AgentAccess::ReadOnly) => Err(CommandError::denied("agent access is read only for this Space").with_hint("read")),
        (Permission::Sensitive, AgentAccess::Full) if confirm_sensitive => {
            Err(CommandError::new(ErrorCode::ApprovalRequired, "this action needs the user's approval").with_hint("ask_human"))
        }
        _ => Ok(()),
    }
}

pub fn hidden(state: &State, policy: &AgentPolicy, args: &Value) -> Option<CommandError> {
    let name = args.get("space").and_then(Value::as_str)?;
    let space = state.space(name)?;
    (policy.enabled && access(state, policy, Some(&space.id)) == AgentAccess::Off)
        .then(|| CommandError::not_found(format!("no Space named {name}")).with_hint("spaces_list"))
}

pub fn check(browser: &Browser, spec: &CommandSpec, args: &Value, caller: &Caller) -> Result<(), CommandError> {
    if !caller.is_agent() || crate::commands::data::schedule::is_scheduled_run(browser, spec.id, args) {
        return Ok(());
    }
    if let Some(error) = hidden(&browser.state, &browser.settings.agents, args) {
        return Err(error);
    }
    let space = target_space(&browser.state, args);
    let access = access(&browser.state, &browser.settings.agents, space.as_deref());
    let permission = crate::commands::data::site::effective_permission(spec, &browser.state, space.as_deref());
    decide(permission, access, browser.settings.agents.confirm_sensitive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_is_never_granted_to_agents() {
        assert_eq!(decide(Permission::Admin, AgentAccess::Full, false).unwrap_err().code, ErrorCode::DeniedByPolicy);
    }

    #[test]
    fn read_only_spaces_allow_only_reads() {
        assert!(decide(Permission::Read, AgentAccess::ReadOnly, true).is_ok());
        assert_eq!(decide(Permission::Navigate, AgentAccess::ReadOnly, true).unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert_eq!(decide(Permission::Read, AgentAccess::Off, true).unwrap_err().code, ErrorCode::DeniedByPolicy);
    }

    #[test]
    fn sensitive_actions_need_approval_only_when_confirmation_is_on() {
        assert_eq!(decide(Permission::Sensitive, AgentAccess::Full, true).unwrap_err().code, ErrorCode::ApprovalRequired);
        assert!(decide(Permission::Sensitive, AgentAccess::Full, false).is_ok());
        assert!(decide(Permission::Manage, AgentAccess::Full, true).is_ok());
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

    #[test]
    fn spaces_with_access_off_look_missing_to_agents() {
        let mut state = State::default();
        let bank = state.add_space("Bank", "b");
        state.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Off);
        let policy = AgentPolicy::default();
        let error = hidden(&state, &policy, &serde_json::json!({ "space": "bank" })).expect("hidden");
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, "no Space named bank");
        assert!(hidden(&state, &policy, &serde_json::json!({ "space": state.spaces[0].id.clone() })).is_none());
        assert!(hidden(&state, &policy, &serde_json::json!({ "space": "nowhere" })).is_none());
        let disabled = AgentPolicy { enabled: false, ..AgentPolicy::default() };
        assert!(hidden(&state, &disabled, &serde_json::json!({ "space": "bank" })).is_none());
    }
}
