use std::cell::RefCell;
use std::time::{Duration, Instant};

use orbweave_core::AgentAccess;
use orbweave_platform::{App, Parent, Rect, WebViewId};
use orbweave_registry::{CommandSpec, Effects, Field, Permission, Shape, Surfaces};
use serde_json::{Map, Value, json};

use super::engine;
use crate::browser::Browser;
use crate::browser::hosts::HOST_SIZE;
use crate::command::{Caller, Ctx, Responder};
use crate::commands::env::dangerous::agent_refusal;
use crate::error::{CommandError, ErrorCode, Failure, Outcome};

pub const ACTION_TIMEOUT: u64 = 5000;
pub const NAV_TIMEOUT: u64 = 15000;
pub const SETTLE_CAP: u64 = 1500;

pub type Job = Box<dyn FnOnce(&mut Browser, &mut App)>;
pub type Then<T> = Box<dyn FnOnce(&mut Browser, &mut App, Result<T, Failure>)>;

thread_local! {
    static QUEUE: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
}

fn drain(browser: &mut Browser, app: &mut App) {
    while let Some(job) = QUEUE.with_borrow_mut(|queue| (!queue.is_empty()).then(|| queue.remove(0))) {
        job(browser, app);
    }
}

pub fn defer(browser: &Browser, job: Job) {
    QUEUE.with_borrow_mut(|queue| queue.push(job));
    browser.proxy().send(Box::new(|app| crate::browser::with(app, drain)));
}

pub fn collect(browser: &Browser, then: impl FnOnce(&mut Browser, &mut App, Outcome) + 'static) -> Responder {
    let proxy = browser.proxy();
    Responder::new(move |outcome| {
        QUEUE.with_borrow_mut(|queue| queue.push(Box::new(move |browser, app| then(browser, app, outcome))));
        proxy.send(Box::new(|app| crate::browser::with(app, drain)));
    })
}

pub fn spec(
    id: &'static str,
    cli: &'static [&'static str],
    group: &'static str,
    title: &'static str,
    summary: &'static str,
    when_to_use: &'static str,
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
        output: Shape::object(Vec::new()),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::AGENT,
        shortcut: None,
        examples: &[],
    }
}

pub const ACT: Effects = Effects { read_only: false, destructive: false, idempotent: false, open_world: true };

pub fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub fn owned(args: &Value, key: &str) -> Option<String> {
    text(args, key).map(str::to_owned)
}

pub fn flag(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn number(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

pub fn whole(args: &Value, key: &str, default: u64) -> u64 {
    args.get(key).and_then(Value::as_u64).unwrap_or(default)
}

pub fn timeout(args: &Value, default: u64) -> u64 {
    whole(args, "timeout", default).max(1)
}

pub fn tab_field() -> Field {
    Field::optional("tab", "Tab id such as t7; defaults to the agent's current tab", Shape::string())
}

pub fn timeout_field(default: u64) -> Field {
    Field::optional("timeout", "Milliseconds before giving up", Shape::int_range(1, 600_000)).with_default(json!(default))
}

pub fn settle_field() -> Field {
    Field::optional("settle", "After the action wait: auto, none, network or a number of milliseconds", Shape::string())
        .with_default(json!("auto"))
}

pub fn quiet_field() -> Field {
    Field::optional("quiet", "Leave the page diff out of the response", Shape::Bool).with_default(json!(false))
}

pub fn target(description: &'static str) -> Field {
    Field::required("target", description, Shape::string())
}

pub fn optional_target(description: &'static str) -> Field {
    Field::optional("target", description, Shape::string())
}

pub fn within_field() -> Field {
    Field::optional("within", "Only look inside this target, such as @e5", Shape::string())
}

pub fn path_field(name: &'static str, description: &'static str, required: bool) -> Field {
    if required {
        Field::required(name, description, Shape::formatted("path"))
    } else {
        Field::optional(name, description, Shape::formatted("path"))
    }
}

pub fn read_params(mut fields: Vec<Field>) -> Vec<Field> {
    fields.push(tab_field());
    fields.push(timeout_field(ACTION_TIMEOUT));
    fields
}

pub fn action_params(fields: Vec<Field>) -> Vec<Field> {
    action_params_within(ACTION_TIMEOUT, fields)
}

pub fn action_params_within(limit: u64, mut fields: Vec<Field>) -> Vec<Field> {
    fields.push(tab_field());
    fields.push(timeout_field(limit));
    fields.push(settle_field());
    fields.push(quiet_field());
    fields
}

pub fn object(fields: Vec<Field>) -> Shape {
    Shape::object(fields)
}

pub fn envelope_shape(extra: Vec<Field>) -> Shape {
    let mut fields = vec![
        Field::required("ok", "The action ran", Shape::Bool),
        Field::required("action", "Action name", Shape::string()),
        Field::required("tab", "Tab id", Shape::string()),
        Field::optional("input", "How the action was performed: js or native", Shape::string()),
        Field::optional("ms", "Milliseconds the action took", Shape::integer()),
        Field::optional("settleMs", "Milliseconds spent settling", Shape::integer()),
        Field::optional("nav", "URL after a navigation", Shape::string()),
        Field::optional("events", "Dialogs, popups and downloads the action caused", Shape::array(Shape::string())),
        Field::optional("diff", "Snapshot diff or full snapshot after the action", Shape::string()),
        Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
        Field::optional("result", "Action specific details", Shape::Any),
    ];
    fields.extend(extra);
    Shape::object(fields)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

pub fn current_tab(browser: &Browser, caller: &Caller) -> Option<String> {
    match caller.agent_id() {
        Some(agent) => browser.agents.get(agent).and_then(|session| session.current_tab.clone()),
        None => browser.page.human_tab.clone().filter(|tab| browser.state.find_tab(tab).is_some()).or_else(|| {
            let space = browser.state.active();
            space.active_tab.clone().or_else(|| space.tabs().last().map(|tab| tab.id.clone()))
        }),
    }
}

pub fn space_access(browser: &Browser, space: &str) -> AgentAccess {
    crate::commands::surfaces::policy::access(&browser.state, &browser.settings.agents, Some(space))
}

pub fn agent_sees_space(browser: &Browser, caller: &Caller, space: &str) -> bool {
    !caller.is_agent() || space_access(browser, space) != AgentAccess::Off
}

pub fn check_access(browser: &Browser, caller: &Caller, tab: &str, access: Access) -> Result<(), CommandError> {
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"));
    };
    let Some(agent) = caller.agent_id() else {
        return Ok(());
    };
    match space_access(browser, &space.id) {
        AgentAccess::Off => return Err(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list")),
        AgentAccess::ReadOnly if access == Access::Write && entry.owner.as_deref() != Some(agent) => {
            return Err(CommandError::denied("agent access is read only for this Space").with_hint("read"));
        }
        _ => {}
    }
    match entry.owner.as_deref() {
        Some(owner) if owner == agent => Ok(()),
        Some(owner) => {
            Err(CommandError::new(ErrorCode::LeaseConflict, format!("{tab} belongs to {owner}"))
                .with_hint(format!("tab_clone --tab {tab}")))
        }
        None if entry.background => Ok(()),
        None => {
            let verb = if access == Access::Write { "act on" } else { "read" };
            Err(CommandError::denied(format!("agents do not {verb} the user's tab {tab} directly"))
                .with_hint(format!("tab_clone --tab {tab}")))
        }
    }
}

pub fn escalate(ctx: &mut Ctx<'_>, id: &str, permission: Permission, args: &Value) -> Result<(), CommandError> {
    if !ctx.caller.is_agent() {
        return Ok(());
    }
    let Some(mut spec) = ctx.browser.catalogue.registry.get(id).cloned() else {
        return Ok(());
    };
    spec.permission = permission;
    crate::commands::surfaces::policy::check(ctx.browser, &spec, args, ctx.caller)
}

pub fn pick_tab(browser: &Browser, caller: &Caller, args: &Value, access: Access) -> Result<String, CommandError> {
    let tab = match text(args, "tab") {
        Some(tab) => tab.to_owned(),
        None => current_tab(browser, caller).ok_or_else(|| CommandError::not_found("there is no current tab").with_hint("tab_open"))?,
    };
    check_access(browser, caller, &tab, access)?;
    Ok(tab)
}

#[derive(Debug, Clone)]
pub struct Live {
    pub tab: String,
    pub webview: WebViewId,
    pub woke: bool,
    pub caller: Caller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Loaded,
    ToLeave,
}

pub fn wake(browser: &mut Browser, app: &mut App, tab: &str, until: Wake, then: Then<bool>) {
    if browser.tabs.webview(tab).is_some() {
        return then(browser, app, Ok(false));
    }
    let Some(space) = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()) else {
        return then(browser, app, Err(Failure::Command(CommandError::not_found(format!("no tab {tab}")).with_hint("tabs_list"))));
    };
    let host = browser.hosts.for_space(app, &space);
    if browser.wake_tab(app, tab, Parent::Host(host), Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1)).is_none() {
        return then(browser, app, Err(Failure::Internal(format!("{tab} could not be woken"))));
    }
    browser.events.emit("tab.woke", json!({ "tab": tab }));
    if until == Wake::ToLeave && App::KEEPS_HISTORY_WHEN_LEFT_EARLY {
        return then(browser, app, Ok(true));
    }
    let wait = engine::hold(browser, tab, Box::new(move |browser, app, result| then(browser, app, result.map(|_| true))));
    browser.when_loaded(app, tab, Box::new(move |browser, app, _| engine::release(browser, app, wait, Ok(Value::Null))));
}

pub fn with_live(
    ctx: &mut Ctx<'_>,
    args: &Value,
    access: Access,
    responder: Responder,
    then: impl FnOnce(&mut Browser, &mut App, Live, Responder) + 'static,
) {
    with_page(ctx, args, access, Wake::Loaded, responder, move |browser, app, live, responder| {
        match agent_refusal(browser, &live.caller, &live.tab) {
            Some(refusal) => responder.fail(refusal),
            None => then(browser, app, live, responder),
        }
    });
}

pub fn with_page(
    ctx: &mut Ctx<'_>,
    args: &Value,
    access: Access,
    until: Wake,
    responder: Responder,
    then: impl FnOnce(&mut Browser, &mut App, Live, Responder) + 'static,
) {
    let tab = match pick_tab(ctx.browser, ctx.caller, args, access) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if let Some(error) = crate::commands::page::dialog_blocks(ctx.browser, &tab) {
        return responder.fail(error);
    }
    ctx.browser.page.halted.remove(&tab);
    let caller = ctx.caller.clone();
    let id = tab.clone();
    wake(
        ctx.browser,
        ctx.app,
        &tab,
        until,
        Box::new(move |browser, app, woke| match woke {
            Err(failure) => responder.send(Err(failure)),
            Ok(woke) => match browser.tabs.webview(&id) {
                Some(webview) => {
                    crate::commands::browse::lifecycle::used(browser, &id);
                    then(browser, app, Live { tab: id, webview, woke, caller }, responder);
                }
                None => responder.send(Err(Failure::Internal(format!("{id} has no live page")))),
            },
        }),
    );
}

pub fn with_woke(mut value: Value, live: &Live) -> Value {
    if let Value::Object(map) = &mut value {
        map.entry("tab").or_insert_with(|| json!(live.tab));
        if live.woke {
            map.insert("woke".into(), json!(true));
        }
    }
    value
}

pub fn after(browser: &mut Browser, delay: Duration, job: Job) {
    browser.timers.after(delay, job);
}

pub fn deadline(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

pub fn remaining(deadline: Instant) -> u64 {
    u64::try_from(deadline.saturating_duration_since(Instant::now()).as_millis()).unwrap_or(u64::MAX)
}

pub fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    match rest.split_once('?') {
        Some((base, query)) if query.len() > 40 => base.to_owned(),
        _ => rest.to_owned(),
    }
}

pub fn display_ref(raw: &str) -> String {
    if raw.starts_with('@') { raw.to_owned() } else { format!("@{raw}") }
}

pub fn strip_css(spec: &str) -> String {
    spec.strip_prefix("css:").unwrap_or(spec).trim().to_owned()
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                while pattern.get(p) == Some(&'*') {
                    p += 1;
                }
                star = Some((p, t));
            }
            Some('?') => {
                p += 1;
                t += 1;
            }
            Some(c) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((after, from)) => {
                    p = after;
                    t = from + 1;
                    star = Some((after, from + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

pub fn url_matches(pattern: &str, url: &str) -> bool {
    if !pattern.contains('*') && !pattern.contains('?') {
        return url.contains(pattern);
    }
    glob_match(pattern, url) || glob_match(pattern, &short_url(url))
}

pub fn insert(value: &mut Value, key: &str, item: Value) {
    if let Value::Object(map) = value {
        map.insert(key.into(), item);
    }
}

pub fn fields_of(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

pub fn line_of(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

pub fn lines(items: &[String]) -> String {
    items.join("\n")
}

pub fn read_file(path: &str, limit: u64) -> Result<Vec<u8>, CommandError> {
    let path = std::path::Path::new(path);
    if !path.is_absolute() {
        return Err(CommandError::denied(format!("{} is not an absolute path", path.display())).with_hint("pass an absolute path"));
    }
    let meta = std::fs::metadata(path).map_err(|error| CommandError::not_found(format!("{}: {error}", path.display())))?;
    if meta.len() > limit {
        return Err(CommandError::new(ErrorCode::ResourceLimit, format!("{} is larger than {limit} bytes", path.display())));
    }
    std::fs::read(path).map_err(|error| CommandError::not_found(format!("{}: {error}", path.display())))
}

pub fn write_file(path: &str, bytes: &[u8]) -> Result<String, Failure> {
    let path = std::path::Path::new(path);
    if !path.is_absolute() {
        return Err(Failure::Usage(format!("{} is not an absolute path", path.display())));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| Failure::Internal(format!("{}: {error}", parent.display())))?;
    }
    std::fs::write(path, bytes).map_err(|error| Failure::Internal(format!("{}: {error}", path.display())))?;
    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_urls_with_and_without_scheme() {
        assert!(url_matches("**/dashboard", "https://app.test/dashboard"));
        assert!(url_matches("*.example.com/*", "https://docs.example.com/guide"));
        assert!(url_matches("/form", "http://127.0.0.1:4000/form?x=1"));
        assert!(!url_matches("*/admin", "https://app.test/home"));
        assert!(glob_match("t?st", "test"));
        assert!(glob_match("*", ""));
        assert!(!glob_match("?", ""));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        let long = "a".repeat(5000);
        let started = Instant::now();
        assert!(!glob_match(&format!("{}b", "*a".repeat(40)), &long));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn short_urls_drop_scheme_and_long_queries() {
        assert_eq!(short_url("https://a.test/x?q=1"), "a.test/x?q=1");
        let long = format!("https://a.test/x?{}", "k=v&".repeat(20));
        assert_eq!(short_url(&long), "a.test/x");
        assert_eq!(display_ref("e4"), "@e4");
        assert_eq!(display_ref("@f2e1"), "@f2e1");
        assert_eq!(strip_css("css: h1 "), "h1");
    }

    #[test]
    fn file_paths_must_be_absolute() {
        assert_eq!(read_file("relative.txt", 10).unwrap_err().code, ErrorCode::DeniedByPolicy);
        assert!(matches!(write_file("relative.txt", b"x"), Err(Failure::Usage(_))));
    }
}
