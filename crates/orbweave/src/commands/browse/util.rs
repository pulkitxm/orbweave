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

pub fn target_tab(ctx: &Ctx<'_>, args: &Value) -> Result<String, CommandError> {
    match text(args, "tab") {
        Some(tab) => {
            if ctx.browser.state.find_tab(tab).is_some() {
                Ok(tab.to_owned())
            } else {
                Err(no_tab(tab))
            }
        }
        None => current_tab(ctx.browser, ctx.caller)
            .filter(|tab| ctx.browser.state.find_tab(tab).is_some())
            .ok_or_else(|| CommandError::not_found("there is no current tab").with_hint("tabs_list")),
    }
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
        .filter(|space| {
            !caller.is_agent()
                || crate::commands::surfaces::policy::access(&browser.state, &browser.settings.agents, Some(&space.id))
                    != orbweave_core::AgentAccess::Off
        })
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
    Some(number * unit_ms)
}

pub fn since_ms(args: &Value, now_ms: i64) -> Result<Option<i64>, CommandError> {
    match text(args, "since") {
        None => Ok(None),
        Some(raw) => parse_duration_ms(raw)
            .map(|span| Some(now_ms - span))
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
    }

    #[test]
    fn tab_lines_quote_the_title() {
        assert_eq!(tab_text(&json!({ "tab": "t2", "title": "Mail", "url": "https://m.test/" })), "t2 \"Mail\" https://m.test/");
    }
}
