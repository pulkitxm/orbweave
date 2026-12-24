use orbweave_core::Section;
use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape, Surfaces};
use serde_json::{Value, json};

use crate::browser::Browser;
use crate::browser::tabs::OpenTab;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const WAIT_STATES: &[&str] = &["load", "commit", "none"];
pub const REUSE: &[&str] = &["never", "if_exists"];
pub const SCOPES: &[&str] = &["mine", "user", "all"];

fn tab_summary() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id such as t7", Shape::string()),
        Field::required("url", "Current URL", Shape::string()),
        Field::required("title", "Document title", Shape::string()),
    ])
}

pub fn tab_open() -> Command {
    let spec = CommandSpec {
        id: "tab.open",
        title: "Open tab",
        summary: "Open a URL in a new tab that shares the Space's logins",
        when_to_use: "Use when a task needs a page that is not open yet; agent tabs open hidden in the background by default",
        group: "tab",
        cli: &["tab", "open"],
        positionals: &["url"],
        params: vec![
            Field::required("url", "Address to load", Shape::formatted("uri")),
            Field::optional("space", "Space to open in; defaults to the active Space", Shape::string()),
            Field::optional("background", "Open as a hidden background tab instead of showing it", Shape::Bool).with_default(json!(true)),
            Field::optional("reuse", "Reuse a tab that already shows this URL", Shape::one_of(REUSE)).with_default(json!("never")),
            Field::optional("waitUntil", "Load state to wait for before returning", Shape::one_of(WAIT_STATES)).with_default(json!("load")),
        ],
        output: tab_summary(),
        permission: Permission::Navigate,
        effects: Effects { open_world: true, ..Effects::WRITE },
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[
            Example {
                summary: "Open documentation in a background tab",
                args: r#"{"url":"https://example.com/docs"}"#,
                cli: "tab open https://example.com/docs",
            },
            Example {
                summary: "Open a page in the work Space and show it",
                args: r#"{"url":"https://example.com","space":"work","background":false}"#,
                cli: "tab open https://example.com --space work --no-background",
            },
        ],
    };
    Command::new(spec, open).with_text(summary_line)
}

pub fn tabs_list() -> Command {
    let spec = CommandSpec {
        id: "tabs.list",
        title: "List tabs",
        summary: "List open tabs with their ids, owners and URLs",
        when_to_use: "Use to find a tab id before acting on a tab, or to see what the user has open",
        group: "tabs",
        cli: &["tabs", "list"],
        positionals: &[],
        params: vec![
            Field::optional("space", "Only tabs in this Space", Shape::string()),
            Field::optional("scope", "mine lists the caller's tabs, user the user's tabs, all both", Shape::one_of(SCOPES))
                .with_default(json!("all")),
            Field::optional("query", "Only tabs whose title or URL contains this text", Shape::string()),
        ],
        output: Shape::object(vec![Field::required(
            "tabs",
            "Matching tabs",
            Shape::array(Shape::object(vec![
                Field::required("tab", "Short tab id", Shape::string()),
                Field::required("title", "Document title", Shape::string()),
                Field::required("url", "Current URL", Shape::string()),
                Field::required("space", "Space id", Shape::string()),
                Field::optional("owner", "Agent that owns the tab", Shape::string()),
                Field::required("background", "Hidden background tab", Shape::Bool),
                Field::required("sleeping", "The tab has no live page", Shape::Bool),
            ])),
        )]),
        permission: Permission::Read,
        effects: Effects::READ,
        surfaces: Surfaces::ALL,
        shortcut: None,
        examples: &[Example { summary: "List my tabs", args: r#"{"scope":"mine"}"#, cli: "tabs list --scope mine" }],
    };
    Command::new(spec, list).with_text(list_lines)
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn describe(browser: &Browser, tab: &str) -> Value {
    json!({ "tab": tab, "url": browser.tab_url(tab), "title": browser.tab_title(tab) })
}

fn existing(browser: &Browser, space: &str, url: &str) -> Option<String> {
    browser.state.space(space)?.tabs().into_iter().find(|tab| tab.url == url).map(|tab| tab.id.clone())
}

fn open(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let url = text(&args, "url").unwrap_or_default().to_owned();
    let background = args.get("background").and_then(Value::as_bool).unwrap_or(true);
    let wait = text(&args, "waitUntil").unwrap_or("load").to_owned();
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let owner = ctx.caller.agent_id().map(str::to_owned);
    if text(&args, "reuse") == Some("if_exists")
        && let Some(tab) = existing(ctx.browser, &space, &url)
    {
        if let Some(agent) = &owner {
            ctx.browser.agents.adopt_tab(agent, &tab);
        }
        return responder.ok(describe(ctx.browser, &tab));
    }
    let request = OpenTab { url, space: Some(space), background, owner: owner.clone(), section: Some(Section::Today) };
    let tab = match ctx.browser.open_tab(ctx.app, request) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if let Some(agent) = &owner {
        ctx.browser.agents.adopt_tab(agent, &tab);
    }
    ctx.browser.events.emit("tab.opened", json!({ "tab": tab, "owner": owner }));
    if wait == "none" {
        return responder.ok(describe(ctx.browser, &tab));
    }
    let id = tab.clone();
    ctx.browser.when_loaded(
        ctx.app,
        &tab,
        Box::new(move |browser: &mut Browser, _app: &mut App, loaded| match loaded {
            Ok(_) => responder.ok(describe(browser, &id)),
            Err(error) => responder.fail(
                CommandError::new(ErrorCode::NavigationFailed, format!("{id} did not load: {error}"))
                    .with_hint(format!("snapshot --tab {id}")),
            ),
        }),
    );
}

fn visible(caller: &Caller, scope: &str, owner: Option<&str>) -> bool {
    match (scope, caller.agent_id()) {
        ("mine", Some(agent)) => owner == Some(agent),
        ("mine", None) | ("user", _) => owner.is_none(),
        _ => true,
    }
}

fn list(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let space = match text(&args, "space") {
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => Some(space),
            Err(error) => return responder.fail(error),
        },
        None => None,
    };
    let scope = text(&args, "scope").unwrap_or("all");
    let query = text(&args, "query").map(str::to_lowercase);
    let tabs: Vec<Value> = ctx
        .browser
        .state
        .all_tabs()
        .into_iter()
        .filter(|(owner_space, _)| space.as_deref().is_none_or(|id| owner_space.id == id))
        .filter(|(_, tab)| visible(ctx.caller, scope, tab.owner.as_deref()))
        .filter(|(_, tab)| query.as_deref().is_none_or(|q| tab.title.to_lowercase().contains(q) || tab.url.to_lowercase().contains(q)))
        .map(|(owner_space, tab)| {
            json!({
                "tab": tab.id,
                "title": tab.title,
                "url": tab.url,
                "space": owner_space.id,
                "owner": tab.owner,
                "background": tab.background,
                "sleeping": !ctx.browser.tabs.is_live(&tab.id),
            })
        })
        .collect();
    responder.ok(json!({ "tabs": tabs }))
}

pub fn summary_line(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {:?} {}", field("tab"), field("title"), field("url"))
}

pub fn list_lines(value: &Value) -> String {
    let Some(tabs) = value.get("tabs").and_then(Value::as_array) else {
        return String::new();
    };
    tabs.iter()
        .map(|tab| {
            let field = |key: &str| tab.get(key).and_then(Value::as_str).unwrap_or_default();
            let owner = if tab.get("owner").is_some_and(Value::is_string) { format!(" [{}]", field("owner")) } else { String::new() };
            let sleeping = if tab.get("sleeping").and_then(Value::as_bool) == Some(true) { " (sleeping)" } else { "" };
            format!("{}{} {:?} {}{}", field("tab"), owner, field("title"), field("url"), sleeping)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Agent, Surface};

    #[test]
    fn text_formats_match_the_documented_lines() {
        let opened = json!({ "tab": "t7", "title": "Docs", "url": "https://a.test/" });
        assert_eq!(summary_line(&opened), "t7 \"Docs\" https://a.test/");
        let listed = json!({ "tabs": [
            { "tab": "t4", "title": "Mail", "url": "https://m.test/", "owner": "codex", "sleeping": true },
            { "tab": "t5", "title": "Home", "url": "https://h.test/", "owner": null, "sleeping": false },
        ]});
        assert_eq!(list_lines(&listed), "t4 [codex] \"Mail\" https://m.test/ (sleeping)\nt5 \"Home\" https://h.test/");
    }

    #[test]
    fn scopes_separate_agent_and_user_tabs() {
        let agent = Caller::Agent(Agent { id: "codex".into(), client: "cli".into(), connection: 1 });
        let human = Caller::Human(Surface::Terminal);
        assert!(visible(&agent, "mine", Some("codex")));
        assert!(!visible(&agent, "mine", Some("claude")));
        assert!(!visible(&agent, "mine", None));
        assert!(visible(&agent, "user", None));
        assert!(visible(&human, "mine", None));
        assert!(visible(&human, "all", Some("codex")));
    }
}
