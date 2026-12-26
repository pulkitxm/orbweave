use orbweave_core::{AgentAccess, AgentPolicy, ConfirmLevel, State};
use orbweave_registry::{CommandSpec, Permission};
use serde_json::Value;

use super::approvals::{self, Approval, Place, Standing};
use crate::browser::Browser;
use crate::browser::agents::LeaseMode;
use crate::browser::tabs::{IMPORT_PAGE, chrome_page};
use crate::command::{Agent, Caller};
use crate::commands::env::dangerous::agent_refusal;
use crate::commands::page::common::{Access, check_access};
use crate::commands::page::scripts;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Global,
    Spaces(Vec<String>),
}

pub fn listed_tabs(state: &State, spec: &CommandSpec, args: &Value) -> Vec<String> {
    if spec.permission == Permission::Read {
        return Vec::new();
    }
    let listed = args.get("tabs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    listed.filter(|tab| state.find_tab(tab).is_some()).map(str::to_owned).collect()
}

pub fn scope_of(state: &State, spec: &CommandSpec, args: &Value, tab: Option<&str>) -> Scope {
    let mut spaces = Vec::new();
    if let Some(name) = args.get("space").and_then(Value::as_str)
        && let Some(space) = state.space(name)
    {
        spaces.push(space.id.clone());
    }
    if let Some((space, _)) = tab.and_then(|tab| state.find_tab(tab))
        && !spaces.contains(&space.id)
    {
        spaces.push(space.id.clone());
    }
    for listed in listed_tabs(state, spec, args) {
        if let Some((space, _)) = state.find_tab(&listed)
            && !spaces.contains(&space.id)
        {
            spaces.push(space.id.clone());
        }
    }
    if spaces.is_empty() {
        if spec.param("space").is_none() && spec.param("tab").is_none() {
            return Scope::Global;
        }
        spaces.push(state.active().id.clone());
    }
    Scope::Spaces(spaces)
}

fn rank(access: AgentAccess) -> u8 {
    match access {
        AgentAccess::Off => 0,
        AgentAccess::ReadOnly => 1,
        AgentAccess::Full => 2,
    }
}

fn confirm_rank(level: ConfirmLevel) -> u8 {
    match level {
        ConfirmLevel::Never => 0,
        ConfirmLevel::Sensitive => 1,
        ConfirmLevel::Always => 2,
    }
}

pub fn scope_access(state: &State, policy: &AgentPolicy, scope: &Scope) -> AgentAccess {
    match scope {
        Scope::Global => state
            .spaces
            .iter()
            .map(|space| access(state, policy, Some(&space.id)))
            .max_by_key(|level| rank(*level))
            .unwrap_or(if policy.enabled { policy.default_access } else { AgentAccess::Off }),
        Scope::Spaces(spaces) => {
            spaces.iter().map(|space| access(state, policy, Some(space))).min_by_key(|level| rank(*level)).unwrap_or(AgentAccess::Off)
        }
    }
}

pub fn scope_confirm(policy: &AgentPolicy, scope: &Scope) -> ConfirmLevel {
    match scope {
        Scope::Global => policy.confirm_for(None),
        Scope::Spaces(spaces) => {
            spaces.iter().map(|space| policy.confirm_for(Some(space))).max_by_key(|level| confirm_rank(*level)).unwrap_or_default()
        }
    }
}

pub fn raised(permission: Permission) -> Permission {
    match permission {
        Permission::Read => Permission::Interact,
        Permission::Interact => Permission::Navigate,
        Permission::Navigate => Permission::Manage,
        Permission::Manage | Permission::Sensitive => Permission::Sensitive,
        Permission::Admin => Permission::Admin,
    }
}

pub fn on_user_tab(browser: &Browser, agent: &str, tab: Option<&str>) -> bool {
    let Some(tab) = tab else {
        return false;
    };
    let user_tab = browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.owner.is_none());
    user_tab && !browser.agents.leases.iter().any(|lease| lease.tab == tab && lease.agent == agent && lease.mode == LeaseMode::Write)
}

pub fn effective(browser: &Browser, spec: &CommandSpec, agent: &str, tabs: &[String]) -> Permission {
    if tabs.iter().any(|tab| on_user_tab(browser, agent, Some(tab))) { raised(spec.permission) } else { spec.permission }
}

pub fn hidden_spaces(state: &State, policy: &AgentPolicy) -> Vec<String> {
    state.spaces.iter().filter(|space| access(state, policy, Some(&space.id)) == AgentAccess::Off).map(|space| space.id.clone()).collect()
}

pub fn visible_to_agents(browser: &Browser, space: &str) -> bool {
    access(&browser.state, &browser.settings.agents, Some(space)) != AgentAccess::Off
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

pub const READ_ONLY_TAB_COMMANDS: &[&str] = &["tab.open", "read", "tab.close"];

pub fn read_only_allows(id: &str, on_user_tab: bool) -> bool {
    id == "tab.clone" || (!on_user_tab && READ_ONLY_TAB_COMMANDS.contains(&id))
}

pub fn remote_allows(permission: Permission, scope: Permission) -> bool {
    match scope {
        Permission::Read => permission == Permission::Read,
        Permission::Interact => matches!(permission, Permission::Read | Permission::Interact | Permission::Navigate),
        _ => permission != Permission::Admin,
    }
}

pub fn target_tab(browser: &Browser, spec: &CommandSpec, agent: &str, args: &Value) -> Option<String> {
    let named = args.get("tab").and_then(Value::as_str).map(str::to_owned);
    let current = || spec.param("tab").and_then(|_| browser.agents.get(agent).and_then(|session| session.current_tab.clone()));
    named.or_else(current).filter(|tab| browser.state.find_tab(tab).is_some())
}

fn stopped() -> CommandError {
    CommandError::new(ErrorCode::KilledByUser, "the user stopped agents").with_hint("stop and tell the user")
}

fn paused(what: &str) -> CommandError {
    CommandError::new(ErrorCode::PausedByUser, what.to_owned()).with_hint("wait_resume")
}

pub fn hidden(state: &State, policy: &AgentPolicy, args: &Value) -> Option<CommandError> {
    let name = args.get("space").and_then(Value::as_str)?;
    let space = state.space(name)?;
    (policy.enabled && access(state, policy, Some(&space.id)) == AgentAccess::Off)
        .then(|| CommandError::not_found(format!("no Space named {name}")).with_hint("spaces_list"))
}

fn class_for(browser: &Browser, spec: &CommandSpec, agent: &str, tabs: &[String], scope: &Scope) -> Permission {
    let permission = effective(browser, spec, agent, tabs);
    if permission != spec.permission {
        return permission;
    }
    let space = match scope {
        Scope::Spaces(spaces) => spaces.first().map(String::as_str),
        Scope::Global => None,
    };
    crate::commands::data::site::effective_permission(spec, &browser.state, space)
}

const SCHEDULER_AGENT: &str = "cli";

pub fn check(browser: &mut Browser, spec: &CommandSpec, args: &Value, caller: &Caller) -> Result<(), CommandError> {
    let Caller::Agent(agent) = caller else {
        return Ok(());
    };
    if agent.id == SCHEDULER_AGENT && crate::commands::data::schedule::is_scheduled_run(browser, spec.id, args) {
        return Ok(());
    }
    let now = orbweave_sys::now_ms();
    browser.agents.touch(&agent.id, &agent.client, spec.id, now);
    super::refresh_hidden(browser);
    if spec.permission == Permission::Admin {
        return decide(spec.permission, AgentAccess::Full);
    }
    if let Some(error) = crate::commands::data::settings::agent_refusal(spec.id, args) {
        return Err(error);
    }
    if args.get("url").and_then(Value::as_str).and_then(chrome_page) == Some(IMPORT_PAGE) {
        return Err(CommandError::denied("the import page is for the user only").with_hint("ask_human"));
    }
    if browser.agents.is_stopped(&agent.id) {
        return Err(stopped());
    }
    if let Some(error) = hidden(&browser.state, &browser.settings.agents, args) {
        return Err(error);
    }
    let tab = target_tab(browser, spec, &agent.id, args);
    let scope = scope_of(&browser.state, spec, args, tab.as_deref());
    let mut tabs = listed_tabs(&browser.state, spec, args);
    tabs.extend(tab);
    let permission = class_for(browser, spec, &agent.id, &tabs, &scope);
    if agent.client == REMOTE_CLIENT && !remote_allows(permission, browser.surfaces.remote_scope) {
        return Err(CommandError::denied(format!("the remote token does not allow {} commands", permission.as_str()))
            .with_hint("ask the user for a token with more access"));
    }
    let access = scope_access(&browser.state, &browser.settings.agents, &scope);
    let opens_or_closes_own = read_only_allows(spec.id, permission != spec.permission);
    let decided = if access == AgentAccess::ReadOnly && opens_or_closes_own { Ok(()) } else { decide(permission, access) };
    decided.map_err(|error| {
        if permission == spec.permission {
            error
        } else {
            CommandError::denied(format!("{}; it targets one of the user's tabs", error.message))
                .with_hint("tab_clone, or ask the user to hand the tab over")
        }
    })?;
    if permission != Permission::Read {
        check_control(browser, spec, agent, &tabs)?;
    }
    for tab in &tabs {
        browser.agents.renew(tab, &agent.id, now);
    }
    let asked_by_site = permission != Permission::Sensitive && scripts::runs(spec.id, args);
    if asked_by_site || !needs_approval(permission, scope_confirm(&browser.settings.agents, &scope)) {
        return Ok(());
    }
    let place = Place::of(browser, &tabs, &scope);
    let print = approvals::fingerprint(spec.id, args, &place);
    match browser.surfaces.approvals.standing(&agent.id, spec.id, &print) {
        Standing::Allowed => Ok(()),
        Standing::Denied => Err(always_denied(&spec.tool_name())),
        Standing::Unknown => Err(approvals::hold(browser, &agent.id, spec, args, &place)),
    }
}

fn always_denied(what: &str) -> CommandError {
    CommandError::denied(format!("the user always denies {what} for this agent")).with_hint("ask_human instead of retrying")
}

pub fn scripts_ask(browser: &Browser, caller: &Caller, space: &str, as_page: bool) -> Result<bool, CommandError> {
    let Caller::Agent(agent) = caller else {
        return Ok(false);
    };
    let sensitive = as_page || crate::commands::env::storage::keeps_sign_ins(browser, space);
    let permission = if sensitive { Permission::Sensitive } else { Permission::Interact };
    if agent.client == REMOTE_CLIENT && !remote_allows(permission, browser.surfaces.remote_scope) {
        return Err(CommandError::denied("the remote token does not allow scripts where the user may be signed in")
            .with_hint("ask the user for a token with more access"));
    }
    Ok(needs_approval(permission, browser.settings.agents.confirm_for(Some(space))))
}

pub fn ask_for_script(
    browser: &mut Browser,
    agent: &str,
    command: &str,
    args: &Value,
    tab: Option<&str>,
    place: (&str, &str),
) -> Result<(), CommandError> {
    running(browser, agent)?;
    let (site, space) = place;
    let grant = format!("scripts on {site} in {space}");
    let print = format!("{grant} {command} {args}");
    match browser.surfaces.approvals.standing(agent, &grant, &print) {
        Standing::Allowed => Ok(()),
        Standing::Denied => Err(always_denied(&format!("scripts on {site}"))),
        Standing::Unknown => {
            let tool = command.replace('.', "_");
            let approval = Approval::new(agent, &grant, &tool, print, tab)
                .worded(scripts::question(site), format!("{tool} {}", super::audit::redact(args)));
            Err(approvals::ask(browser, approval))
        }
    }
}

pub fn still_allowed(browser: &Browser, caller: &Caller, tab: &str, permission: Permission) -> Result<(), CommandError> {
    let Caller::Agent(agent) = caller else {
        return Ok(());
    };
    if browser.agents.is_stopped(&agent.id) {
        return Err(stopped());
    }
    let reads = permission == Permission::Read;
    check_access(browser, caller, tab, if reads { Access::Read } else { Access::Write })?;
    let space = browser.state.find_tab(tab).map(|(space, _)| space.id.as_str());
    decide(permission, access(&browser.state, &browser.settings.agents, space))?;
    if !reads {
        in_control(browser, &agent.id, Some(tab))?;
    }
    agent_refusal(browser, caller, tab).map_or(Ok(()), Err)
}

pub fn running(browser: &Browser, agent: &str) -> Result<(), CommandError> {
    if browser.agents.is_stopped(agent) {
        return Err(stopped());
    }
    if browser.agents.is_held(agent) {
        return Err(paused("the user paused this agent"));
    }
    Ok(())
}

fn in_control(browser: &Browser, agent: &str, tab: Option<&str>) -> Result<(), CommandError> {
    running(browser, agent)?;
    match tab {
        Some(tab) if browser.agents.takeovers.contains_key(tab) || browser.surfaces.human.handoff_on(tab).is_some() => {
            Err(paused(&format!("the user is using {tab}")))
        }
        _ => Ok(()),
    }
}

fn check_control(browser: &Browser, spec: &CommandSpec, agent: &Agent, tabs: &[String]) -> Result<(), CommandError> {
    running(browser, &agent.id)?;
    tabs.iter().try_for_each(|tab| check_tab(browser, spec, agent, tab))
}

fn check_tab(browser: &Browser, spec: &CommandSpec, agent: &Agent, tab: &str) -> Result<(), CommandError> {
    in_control(browser, &agent.id, Some(tab))?;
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
    fn read_only_spaces_still_let_agents_open_read_clone_and_close_their_own_tabs() {
        for id in ["tab.open", "read", "tab.close", "tab.clone"] {
            assert!(read_only_allows(id, false), "{id}");
        }
        assert!(read_only_allows("tab.clone", true));
        assert!(!read_only_allows("tab.close", true));
        assert!(!read_only_allows("read", true));
        for id in ["navigate", "click", "form.fill", "cookies.get"] {
            assert!(!read_only_allows(id, false), "{id}");
        }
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

    fn spec_with(params: &[&'static str]) -> CommandSpec {
        let mut spec = super::super::approvals::approval_wait().spec;
        spec.params =
            params.iter().map(|&name| orbweave_registry::Field::optional(name, "x", orbweave_registry::Shape::string())).collect();
        spec
    }

    #[test]
    fn every_space_a_call_touches_is_checked_and_the_strictest_wins() {
        let mut state = State::default();
        let work = state.add_space("Work", "w");
        let bank = state.add_space("Bank", "b");
        state.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Off);
        let tab = orbweave_core::Tab::new("https://bank.test/");
        let tab_id = tab.id.clone();
        state.open_tab(&bank, tab, orbweave_core::Section::Today, None, None).unwrap();
        let policy = AgentPolicy::default();
        let spec = spec_with(&["space", "tab"]);
        let both = scope_of(&state, &spec, &serde_json::json!({ "space": work, "tab": tab_id }), Some(&tab_id));
        assert_eq!(both, Scope::Spaces(vec![work.clone(), bank.clone()]));
        assert_eq!(scope_access(&state, &policy, &both), AgentAccess::Off);
        let current = scope_of(&state, &spec, &serde_json::json!({}), Some(&tab_id));
        assert_eq!(current, Scope::Spaces(vec![bank]));
        let fallback = scope_of(&state, &spec, &serde_json::json!({}), None);
        assert_eq!(fallback, Scope::Spaces(vec![state.active().id.clone()]));
        assert_eq!(scope_of(&state, &spec_with(&[]), &serde_json::json!({}), None), Scope::Global);
        assert_eq!(scope_access(&state, &policy, &Scope::Global), AgentAccess::Full);
        let disabled = AgentPolicy { enabled: false, ..AgentPolicy::default() };
        assert_eq!(scope_access(&state, &disabled, &Scope::Global), AgentAccess::Off);
    }

    #[test]
    fn the_strictest_confirm_level_applies() {
        let mut policy = AgentPolicy::default();
        policy.space_confirm.insert("a".into(), ConfirmLevel::Never);
        policy.space_confirm.insert("b".into(), ConfirmLevel::Always);
        assert_eq!(scope_confirm(&policy, &Scope::Spaces(vec!["a".into(), "b".into()])), ConfirmLevel::Always);
        assert_eq!(scope_confirm(&policy, &Scope::Spaces(vec!["a".into()])), ConfirmLevel::Never);
    }

    #[test]
    fn user_tabs_raise_the_class_one_level_up_to_sensitive() {
        assert_eq!(raised(Permission::Read), Permission::Interact);
        assert_eq!(raised(Permission::Interact), Permission::Navigate);
        assert_eq!(raised(Permission::Navigate), Permission::Manage);
        assert_eq!(raised(Permission::Manage), Permission::Sensitive);
        assert_eq!(raised(Permission::Sensitive), Permission::Sensitive);
        assert_eq!(raised(Permission::Admin), Permission::Admin);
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

    #[test]
    fn off_spaces_are_hidden() {
        let mut state = State::default();
        let bank = state.add_space("Bank", "b");
        state.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Off);
        assert_eq!(hidden_spaces(&state, &AgentPolicy::default()), vec![bank]);
        let disabled = AgentPolicy { enabled: false, ..AgentPolicy::default() };
        assert_eq!(hidden_spaces(&state, &disabled).len(), state.spaces.len());
    }
}
