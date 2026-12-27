use orbweave_platform::{App, WindowId};
use orbweave_registry::{CommandSpec, Effects, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::browser::windows::WindowKind;
use crate::command::{Caller, Ctx, Surface};
use crate::error::CommandError;

pub fn spec(
    id: &'static str,
    cli: &'static [&'static str],
    group: &'static str,
    title: &'static str,
    summary: &'static str,
    when_to_use: &'static str,
    permission: Permission,
) -> CommandSpec {
    CommandSpec {
        id,
        title,
        summary,
        when_to_use,
        group,
        cli,
        positionals: &[],
        params: Vec::new(),
        output: ok_shape(),
        permission,
        effects: if permission == Permission::Read { Effects::READ } else { Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[],
    }
}

pub const MAX_TITLE: usize = 1024;
pub const MAX_ICON: usize = 128 << 10;

pub fn clipped(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

pub fn ok_shape() -> Shape {
    Shape::object(vec![Field::required("ok", "True when the command ran", Shape::Bool)])
}

pub fn tab_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id such as t7", Shape::string()),
        Field::required("url", "Current URL", Shape::string()),
        Field::required("title", "Document title", Shape::string()),
    ])
}

pub fn tab_field() -> Field {
    Field::optional("tab", "Tab id such as t7; defaults to the current tab", Shape::string())
}

pub fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

pub fn flag(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn int(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_i64)
}

pub fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

pub fn no_tab(tab: &str) -> CommandError {
    CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list")
}

pub fn caller_window(browser: &Browser, caller: &Caller) -> Option<WindowId> {
    match caller {
        Caller::Human(Surface::Chrome(window)) if browser.windows.by_id(*window).is_some() => Some(*window),
        _ => browser.windows.current().map(|window| window.id),
    }
}

pub fn main_window(browser: &Browser, caller: &Caller) -> Option<WindowId> {
    caller_window(browser, caller)
        .filter(|window| browser.windows.by_id(*window).is_some_and(|entry| entry.kind == WindowKind::Main))
        .or_else(|| browser.windows.main().map(|window| window.id))
}

pub fn current_tab(browser: &Browser, caller: &Caller) -> Option<String> {
    if let Some(agent) = caller.agent_id() {
        return browser.agents.get(agent).and_then(|session| session.current_tab.clone());
    }
    let window = caller_window(browser, caller).and_then(|id| browser.windows.by_id(id));
    if let Some(window) = window {
        if let Some(peek) = &window.peek {
            return Some(peek.clone());
        }
        if let Some(tab) = &window.active_tab {
            return Some(tab.clone());
        }
    }
    browser.state.active().active_tab.clone()
}

pub fn target_tab(ctx: &Ctx<'_>, args: &Value, permission: Permission) -> Result<String, CommandError> {
    let tab = match text(args, "tab") {
        Some(tab) if ctx.browser.state.find_tab(tab).is_some() => tab.to_owned(),
        Some(tab) => return Err(no_tab(tab)),
        None => current_tab(ctx.browser, ctx.caller)
            .filter(|tab| ctx.browser.state.find_tab(tab).is_some())
            .ok_or_else(|| CommandError::not_found("there is no current tab").with_hint("tabs_list"))?,
    };
    guard_tab(ctx.browser, ctx.caller, &tab, permission)?;
    Ok(tab)
}

pub fn content_tab(ctx: &Ctx<'_>, args: &Value, permission: Permission) -> Result<String, CommandError> {
    let tab = target_tab(ctx, args, permission)?;
    content_allowed(ctx.browser, ctx.caller, &tab)?;
    match crate::commands::env::dangerous::agent_refusal(ctx.browser, ctx.caller, &tab) {
        Some(refusal) => Err(refusal),
        None => Ok(tab),
    }
}

pub fn content_allowed(browser: &Browser, caller: &Caller, tab: &str) -> Result<(), CommandError> {
    let Some(agent) = caller.agent_id() else {
        return Ok(());
    };
    let Some((_, entry)) = browser.state.find_tab(tab) else {
        return Ok(());
    };
    let own = entry.owner.as_deref() == Some(agent);
    let held = browser.agents.get(agent).is_some_and(|session| session.tabs.iter().any(|id| id == tab));
    if own || held {
        return Ok(());
    }
    Err(CommandError::denied(format!("{tab} is not one of your tabs; agents read pages in their own tabs")).with_hint("tab_clone"))
}

pub fn guard_space(browser: &Browser, caller: &Caller, space: &str, permission: Permission) -> Result<(), CommandError> {
    space_allows(&browser.state, &browser.settings.agents, caller, space, permission)
}

pub fn space_allows(
    state: &orbweave_core::State,
    agents: &orbweave_core::AgentPolicy,
    caller: &Caller,
    space: &str,
    permission: Permission,
) -> Result<(), CommandError> {
    if !caller.is_agent() {
        return Ok(());
    }
    let access = crate::commands::surfaces::policy::access(state, agents, Some(space));
    crate::commands::surfaces::policy::decide(permission, access)
}

pub fn guard_tab(browser: &Browser, caller: &Caller, tab: &str, permission: Permission) -> Result<(), CommandError> {
    match space_of(browser, tab) {
        Some(space) => guard_space(browser, caller, &space, permission),
        None => Ok(()),
    }
}

pub fn guard_node(browser: &Browser, caller: &Caller, node: &str, permission: Permission) -> Result<(), CommandError> {
    match browser.state.space_of(node) {
        Some(space) => guard_space(browser, caller, &space.id, permission),
        None => Ok(()),
    }
}

pub fn writable_spaces(browser: &Browser, caller: &Caller) -> Vec<String> {
    browser
        .state
        .spaces
        .iter()
        .filter(|space| guard_space(browser, caller, &space.id, Permission::Manage).is_ok())
        .map(|space| space.id.clone())
        .collect()
}

pub fn describe(browser: &Browser, tab: &str) -> Value {
    json!({ "tab": tab, "url": browser.tab_url(tab), "title": browser.tab_title(tab) })
}

pub fn space_of(browser: &Browser, tab: &str) -> Option<String> {
    browser.state.find_tab(tab).map(|(space, _)| space.id.clone())
}

pub fn readable_spaces(browser: &Browser, caller: &Caller) -> Vec<String> {
    browser
        .state
        .spaces
        .iter()
        .filter(|space| guard_space(browser, caller, &space.id, Permission::Read).is_ok())
        .map(|space| space.id.clone())
        .collect()
}

pub fn ensure_window(browser: &mut Browser, app: &mut App) -> WindowId {
    match browser.windows.main().map(|window| window.id) {
        Some(window) => window,
        None => crate::browser::windows::open_main(browser, app),
    }
}

pub fn ok() -> Value {
    json!({ "ok": true })
}

pub fn ok_text(_: &Value) -> String {
    "ok".to_owned()
}

pub fn tab_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {:?} {}", field("tab"), field("title"), field("url"))
}

pub fn parse_duration_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (number, unit) = text.split_at(split);
    let number: i64 = number.parse().ok()?;
    let unit_ms = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 7 * 86_400_000,
        _ => return None,
    };
    number.checked_mul(unit_ms)
}

pub fn since_ms(args: &Value, now_ms: i64) -> Result<Option<i64>, CommandError> {
    match text(args, "since") {
        None => Ok(None),
        Some(raw) => parse_duration_ms(raw)
            .map(|span| Some(now_ms.saturating_sub(span)))
            .ok_or_else(|| CommandError::not_found(format!("cannot read the duration {raw:?}")).with_hint("use 30m, 12h, 7d or 4w")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_take_a_number_and_a_unit() {
        assert_eq!(parse_duration_ms("7d"), Some(7 * 86_400_000));
        assert_eq!(parse_duration_ms("30m"), Some(1_800_000));
        assert_eq!(parse_duration_ms("1h"), Some(3_600_000));
        assert_eq!(parse_duration_ms("2w"), Some(14 * 86_400_000));
        assert_eq!(parse_duration_ms("7"), None);
        assert_eq!(parse_duration_ms("d"), None);
        assert_eq!(parse_duration_ms("5y"), None);
        assert_eq!(parse_duration_ms("99999999999999999w"), None);
    }

    #[test]
    fn agents_are_held_to_the_access_of_the_space_they_touch() {
        use orbweave_core::{AgentAccess, AgentPolicy, State};
        let mut state = State::default();
        let bank = state.add_space("Bank", "b");
        let notes = state.add_space("Notes", "n");
        state.space_mut(&bank).unwrap().policy.agent_access = Some(AgentAccess::Off);
        state.space_mut(&notes).unwrap().policy.agent_access = Some(AgentAccess::ReadOnly);
        let policy = AgentPolicy::default();
        let agent = Caller::Agent(crate::command::Agent { id: "helper".into(), client: "cli".into(), connection: 1 });
        let human = Caller::Human(Surface::Menu);
        let code = |result: Result<(), CommandError>| result.err().map(|error| error.code);
        assert_eq!(code(space_allows(&state, &policy, &agent, &bank, Permission::Read)), Some(crate::error::ErrorCode::DeniedByPolicy));
        assert_eq!(code(space_allows(&state, &policy, &agent, &notes, Permission::Manage)), Some(crate::error::ErrorCode::DeniedByPolicy));
        assert!(space_allows(&state, &policy, &agent, &notes, Permission::Read).is_ok());
        assert!(space_allows(&state, &policy, &human, &bank, Permission::Manage).is_ok());
        let active = state.active().id.clone();
        assert!(space_allows(&state, &policy, &agent, &active, Permission::Sensitive).is_ok());
    }

    #[test]
    fn tab_lines_quote_the_title() {
        assert_eq!(tab_text(&json!({ "tab": "t2", "title": "Mail", "url": "https://m.test/" })), "t2 \"Mail\" https://m.test/");
    }
}
