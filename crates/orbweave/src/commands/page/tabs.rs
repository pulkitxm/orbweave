use orbweave_core::Section;
use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{
    ACT, Access, NAV_TIMEOUT, Wake, agent_sees_space, check_access, pick_tab, spec, tab_field, text, timeout, timeout_field, url_matches,
    with_page,
};
use super::regex::Regex;
use super::{DialogRule, engine};
use crate::browser::Browser;
use crate::browser::tabs::{OpenTab, chrome_page};
use crate::browser::windows;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::env::dangerous;
use crate::error::{CommandError, ErrorCode, Failure};

pub const WAIT_STATES: &[&str] = &["load", "commit", "none"];
pub const REUSE: &[&str] = &["never", "if_exists"];
pub const SCOPES: &[&str] = &["mine", "user", "all"];
pub const RULES: &[&str] = &["accept", "dismiss", "ask"];

fn tab_summary() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id such as t7", Shape::string()),
        Field::required("url", "Current URL", Shape::string()),
        Field::required("title", "Document title", Shape::string()),
        Field::optional("snapshot", "First snapshot when snapshot is true", Shape::string()),
        Field::optional("dialog", "A dialog that is holding the page until it is answered", Shape::string()),
        Field::optional("download", "The address was a file, saved as this download", Shape::string()),
        Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
    ])
}

fn dialog_rules() -> Shape {
    Shape::object(vec![
        Field::optional("alert", "accept, dismiss or ask", Shape::one_of(RULES)),
        Field::optional("confirm", "accept, dismiss or ask", Shape::one_of(RULES)),
        Field::optional("prompt", "accept, dismiss or ask", Shape::one_of(RULES)),
        Field::optional("beforeunload", "accept, dismiss or ask", Shape::one_of(RULES)),
    ])
}

pub fn commands() -> Vec<Command> {
    vec![tab_open(), tabs_list(), tab_find(), tab_close(), tab_select(), tab_show(), navigate()]
}

pub fn tab_open() -> Command {
    let spec = CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::required("url", "Address to load", Shape::formatted("uri")),
            Field::optional("space", "Space to open in; defaults to the active Space", Shape::string()),
            Field::optional("background", "Open as a hidden background tab; on by default for agents, off for people", Shape::Bool),
            Field::optional("group", "Sidebar folder id to put the tab in", Shape::string()),
            Field::optional("reuse", "Reuse a tab that already shows this URL", Shape::one_of(REUSE)).with_default(json!("never")),
            Field::optional("waitUntil", "Load state to wait for before returning", Shape::one_of(WAIT_STATES)).with_default(json!("load")),
            Field::optional("dialogs", "Dialog policy for this tab", dialog_rules()),
            Field::optional("snapshot", "Return the first interactive snapshot", Shape::Bool).with_default(json!(false)),
            timeout_field(NAV_TIMEOUT),
        ],
        output: tab_summary(),
        permission: Permission::Navigate,
        effects: Effects { open_world: true, ..Effects::WRITE },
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
        ..spec(
            "tab.open",
            &["tab", "open"],
            "tab",
            "Open tab",
            "Open a URL in a new tab that shares the Space's logins",
            "Use when a task needs a page that is not open yet; pass snapshot true to see the page in the same call",
        )
    };
    Command::new(spec, open).with_text(summary_line)
}

pub fn tabs_list() -> Command {
    let spec = CommandSpec {
        params: vec![
            Field::optional("space", "Only tabs in this Space", Shape::string()),
            Field::optional("scope", "mine lists the caller's tabs, user the user's tabs, all both", Shape::one_of(SCOPES))
                .with_default(json!("all")),
            Field::optional("query", "Only tabs whose title or URL contains this text", Shape::string()),
        ],
        output: list_shape(),
        examples: &[Example { summary: "List my tabs", args: r#"{"scope":"mine"}"#, cli: "tabs list --scope mine" }],
        ..spec(
            "tabs.list",
            &["tabs", "list"],
            "tabs",
            "List tabs",
            "List open tabs with their ids, owners and URLs",
            "Use to find a tab id before acting on a tab, or to see what the user has open",
        )
    };
    Command::new(spec, list).with_text(list_lines)
}

fn list_shape() -> Shape {
    Shape::object(vec![Field::required(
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
    )])
}

pub fn tab_find() -> Command {
    let spec = CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::optional("url", "URL glob such as *.example.com/*", Shape::string()),
            Field::optional("title", "Title regular expression, case insensitive, such as ^Invoice \\d+", Shape::string()),
            Field::optional("scope", "mine, user or all", Shape::one_of(SCOPES)).with_default(json!("all")),
        ],
        output: list_shape(),
        examples: &[Example { summary: "Find tabs on a site", args: r#"{"url":"*.example.com/*"}"#, cli: "tab find \"*.example.com/*\"" }],
        ..spec(
            "tab.find",
            &["tab", "find"],
            "tab",
            "Find tabs",
            "Find open tabs by URL glob or title",
            "Use to locate a tab you or the user opened earlier",
        )
    };
    Command::new(spec, find).with_text(list_lines)
}

pub fn tab_close() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![
            Field::optional("tab", "Tab to close; defaults to the agent's current tab", Shape::string()),
            Field::optional("tabs", "Several tabs to close", Shape::array(Shape::string())),
        ],
        output: Shape::object(vec![Field::required("closed", "Closed tab ids", Shape::array(Shape::string()))]),
        permission: Permission::Manage,
        effects: Effects { destructive: true, idempotent: true, ..Effects::WRITE },
        examples: &[
            Example { summary: "Close a tab", args: r#"{"tab":"t7"}"#, cli: "tab close t7" },
            Example { summary: "Close two tabs", args: r#"{"tabs":["t7","t8"]}"#, cli: "tab close --tabs t7 --tabs t8" },
        ],
        ..spec(
            "tab.close",
            &["tab", "close"],
            "tab",
            "Close tab",
            "Close one or more of the agent's tabs",
            "Use as soon as a tab is no longer needed; the rest of an MCP agent's hidden tabs close when it disconnects",
        )
    };
    Command::new(spec, close).with_text(closed_line)
}

pub fn tab_select() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![Field::required("tab", "Tab to make current", Shape::string())],
        output: tab_summary(),
        examples: &[Example { summary: "Make t7 the current tab", args: r#"{"tab":"t7"}"#, cli: "tab select t7" }],
        ..spec(
            "tab.select",
            &["tab", "select"],
            "tab",
            "Select tab",
            "Move the agent's current tab pointer; the user's view does not change",
            "Use when later calls should default to another of your tabs",
        )
    };
    Command::new(spec, select).with_text(summary_line)
}

pub fn tab_show() -> Command {
    let spec = CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: tab_summary(),
        permission: Permission::Manage,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Show t7 to the user", args: r#"{"tab":"t7"}"#, cli: "tab show t7" }],
        ..spec(
            "tab.show",
            &["tab", "show"],
            "tab",
            "Show tab",
            "Bring a tab into the user's window",
            "Use when the user should see a page the agent prepared",
        )
    };
    Command::new(spec, show).with_text(summary_line)
}

pub fn navigate() -> Command {
    let spec = CommandSpec {
        positionals: &["url"],
        params: vec![
            Field::required("url", "Address to load", Shape::formatted("uri")),
            Field::optional("waitUntil", "Load state to wait for", Shape::one_of(WAIT_STATES)).with_default(json!("load")),
            Field::optional("referrer", "Referrer to send", Shape::string()),
            Field::optional("headers", "Extra request headers", Shape::map(Shape::string())),
            Field::optional("snapshot", "Return an interactive snapshot of the new page", Shape::Bool).with_default(json!(true)),
            tab_field(),
            timeout_field(NAV_TIMEOUT),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Tab id", Shape::string()),
            Field::required("url", "Final URL", Shape::string()),
            Field::required("title", "Document title", Shape::string()),
            Field::optional("snapshot", "Interactive snapshot of the new page", Shape::string()),
            Field::optional("dialog", "A dialog that is holding the page until it is answered", Shape::string()),
            Field::optional("download", "The address was a file, saved as this download", Shape::string()),
            Field::optional("warnings", "Options that could not be applied", Shape::array(Shape::string())),
            Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
        ]),
        permission: Permission::Navigate,
        effects: ACT,
        examples: &[Example {
            summary: "Load a page in tab t7",
            args: r#"{"url":"https://example.com/pricing","tab":"t7"}"#,
            cli: "navigate https://example.com/pricing --tab t7",
        }],
        ..spec(
            "navigate",
            &["navigate"],
            "tab",
            "Navigate",
            "Load a URL in a tab and wait for it",
            "Use to move one of your tabs to another page",
        )
    };
    Command::new(spec, navigate_tab).with_text(navigated_text)
}

pub fn describe(browser: &Browser, tab: &str) -> Value {
    json!({ "tab": tab, "url": browser.tab_url(tab), "title": browser.tab_title(tab) })
}

fn existing(browser: &Browser, space: &str, url: &str) -> Option<String> {
    browser.state.space(space)?.tabs().into_iter().find(|tab| tab.url == url).map(|tab| tab.id.clone())
}

pub fn apply_rules(browser: &mut Browser, tab: &str, rules: Option<&Value>) {
    let Some(rules) = rules else { return };
    let state = browser.page.tab(tab);
    let read = |key: &str| rules.get(key).and_then(Value::as_str).and_then(DialogRule::parse);
    if let Some(rule) = read("alert") {
        state.rules.alert = rule;
    }
    if let Some(rule) = read("confirm") {
        state.rules.confirm = rule;
    }
    if let Some(rule) = read("prompt") {
        state.rules.prompt = rule;
    }
    if let Some(rule) = read("beforeunload") {
        state.rules.beforeunload = rule;
    }
}

pub fn first_snapshot(browser: &mut Browser, app: &mut App, tab: &str, value: Value, responder: Responder) {
    let id = tab.to_owned();
    let quiet = json!({ "network_idle": true, "idle_ms": 150, "timeout_ms": FIRST_DATA });
    engine::call(browser, app, tab, "wait", quiet, Box::new(move |browser, app, _| snapshot_into(browser, app, &id, value, responder)));
}

fn snapshot_into(browser: &mut Browser, app: &mut App, tab: &str, mut value: Value, responder: Responder) {
    let id = tab.to_owned();
    engine::call(
        browser,
        app,
        tab,
        "snapshot",
        engine::snapshot_args(true, None, 2000),
        Box::new(move |browser, _app, result| {
            if let Ok(snapshot) = result {
                engine::remember(browser, &id, &snapshot);
                let text = snapshot.get("text").and_then(Value::as_str).unwrap_or_default();
                value["snapshot"] = json!(engine::label_snapshot(text, &id));
            }
            responder.ok(value);
        }),
    );
}

pub fn agent_left(browser: &mut Browser, app: &mut App, agent: &str) {
    let owned: Vec<(String, bool)> = browser
        .state
        .all_tabs()
        .into_iter()
        .filter(|(_, tab)| tab.owner.as_deref() == Some(agent))
        .map(|(_, tab)| (tab.id.clone(), tab.background))
        .collect();
    let mut closed = Vec::new();
    for (tab, background) in owned {
        let shared = browser.agents.released.contains(&tab) || browser.agents.takeovers.contains_key(&tab);
        if background && !shared && close_now(browser, app, &tab).is_ok() {
            closed.push(tab);
        }
    }
    let tab_owners = browser.state.all_tabs().into_iter().filter_map(|(_, tab)| tab.owner.as_deref()).collect();
    browser.agents.leave(agent, &tab_owners);
    browser.events.emit("agent.left", json!({ "agent": agent, "closed": closed }));
    browser.changed();
}

fn close_now(browser: &mut Browser, app: &mut App, tab: &str) -> Result<(), CommandError> {
    if let Some(dialog) = browser.page.tabs.get_mut(tab).and_then(|state| state.dialog.take()) {
        (dialog.reply)(None);
    }
    browser.close_tab(app, tab)?;
    browser.page.tabs.remove(tab);
    Ok(())
}

const FIRST_DATA: u64 = 1500;

pub type Loaded = Box<dyn FnOnce(&mut Browser, &mut App, Result<(), CommandError>)>;

pub fn wait_loaded(browser: &mut Browser, app: &mut App, tab: &str, limit: u64, then: Loaded) {
    let wait = engine::hold(
        browser,
        tab,
        Box::new(move |browser, app, result| match result {
            Ok(_) => then(browser, app, Ok(())),
            Err(Failure::Command(error)) if error.code == ErrorCode::DialogOpen => then(browser, app, Ok(())),
            Err(Failure::Command(error)) => then(browser, app, Err(error)),
            Err(Failure::Usage(message) | Failure::Internal(message)) => {
                then(browser, app, Err(CommandError::new(ErrorCode::NavigationFailed, message)));
            }
        }),
    );
    let id = tab.to_owned();
    browser.timers.after(
        std::time::Duration::from_millis(limit),
        Box::new(move |browser, app| {
            let error = CommandError::timeout(format!("{id} did not finish loading in {limit} ms"))
                .with_hint(format!("wait_for --tab {id} --load load"));
            engine::release(browser, app, wait, Err(Failure::Command(error)));
        }),
    );
    let id = tab.to_owned();
    browser.when_loaded(
        app,
        tab,
        Box::new(move |browser, app, loaded| {
            let result = loaded.map(|_| Value::Null).map_err(|error| {
                Failure::Command(dangerous::refusal(browser, &id).unwrap_or_else(|| {
                    CommandError::new(ErrorCode::NavigationFailed, format!("{id} did not load: {error}"))
                        .with_hint("navigate again, or check the address")
                }))
            });
            engine::release(browser, app, wait, result);
        }),
    );
}

fn describe_loaded(browser: &Browser, tab: &str) -> Value {
    let mut value = describe(browser, tab);
    if let Some(download) = browser.page.tabs.get(tab).and_then(|state| state.last_navigation.as_ref()?.get("download")) {
        value["download"] = download.clone();
    }
    if let Some(error) = super::dialog_blocks(browser, tab) {
        value["dialog"] = json!(error.message);
    }
    value
}

fn open(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let url = text(&args, "url").unwrap_or_default().to_owned();
    let hidden = ctx.caller.is_agent() || ctx.browser.windows.main().is_none();
    let background = ctx.browser.options.agents_only || args.get("background").and_then(Value::as_bool).unwrap_or(hidden);
    let wait = text(&args, "waitUntil").unwrap_or("load").to_owned();
    let want_snapshot = args.get("snapshot").and_then(Value::as_bool).unwrap_or(false);
    let limit = timeout(&args, NAV_TIMEOUT);
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let owner = ctx.caller.agent_id().map(str::to_owned);
    if text(&args, "reuse") == Some("if_exists")
        && let Some(tab) = existing(ctx.browser, &space, &url)
        && check_access(ctx.browser, ctx.caller, &tab, Access::Write).is_ok()
    {
        if let Some(agent) = &owner {
            ctx.browser.agents.adopt_tab(agent, &tab);
        }
        return responder.ok(describe(ctx.browser, &tab));
    }
    if !background && ctx.caller.is_agent() && !ctx.browser.settings.agents.background_tabs {
        return responder.fail(CommandError::denied("agents may not open visible tabs here").with_hint("tab_open with background true"));
    }
    if !background && ctx.browser.windows.main().is_none() {
        windows::open_main(ctx.browser, ctx.app);
    }
    let request = OpenTab { url, space: Some(space.clone()), background, owner: owner.clone(), section: Some(Section::Today) };
    let tab = match ctx.browser.open_tab(ctx.app, request) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if let Some(folder) = text(&args, "group") {
        ctx.browser.state.move_node(&tab, &space, Section::Today, Some(folder), None);
    }
    apply_rules(ctx.browser, &tab, args.get("dialogs"));
    if let Some(agent) = &owner {
        ctx.browser.agents.adopt_tab(agent, &tab);
    } else {
        ctx.browser.page.human_tab = Some(tab.clone());
    }
    ctx.browser.events.emit("tab.opened", json!({ "tab": tab, "owner": owner }));
    if wait == "none" {
        return responder.ok(describe(ctx.browser, &tab));
    }
    let id = tab.clone();
    wait_loaded(
        ctx.browser,
        ctx.app,
        &tab,
        limit,
        Box::new(move |browser, app, loaded| match loaded {
            Err(error) => responder.fail(error),
            Ok(()) if want_snapshot => {
                let value = describe_loaded(browser, &id);
                first_snapshot(browser, app, &id, value, responder);
            }
            Ok(()) => responder.ok(describe_loaded(browser, &id)),
        }),
    );
}

pub fn visible(caller: &Caller, scope: &str, owner: Option<&str>) -> bool {
    match (scope, caller.agent_id()) {
        ("mine", Some(agent)) => owner == Some(agent),
        ("mine", None) | ("user", _) => owner.is_none(),
        _ => true,
    }
}

fn rows(browser: &Browser, caller: &Caller, scope: &str, keep: impl Fn(&str, &orbweave_core::Tab) -> bool) -> Vec<Value> {
    browser
        .state
        .all_tabs()
        .into_iter()
        .filter(|(space, tab)| {
            agent_sees_space(browser, caller, &space.id) && visible(caller, scope, tab.owner.as_deref()) && keep(&space.id, tab)
        })
        .map(|(space, tab)| {
            json!({
                "tab": tab.id,
                "title": tab.title,
                "url": tab.url,
                "space": space.id,
                "owner": tab.owner,
                "background": tab.background,
                "sleeping": !browser.tabs.is_live(&tab.id),
            })
        })
        .collect()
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
    let tabs = rows(ctx.browser, ctx.caller, scope, |owner_space, tab| {
        space.as_deref().is_none_or(|id| owner_space == id)
            && query.as_deref().is_none_or(|q| tab.title.to_lowercase().contains(q) || tab.url.to_lowercase().contains(q))
    });
    responder.ok(json!({ "tabs": tabs }))
}

fn find(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let url = text(&args, "url").map(str::to_owned);
    let title = match text(&args, "title").map(|pattern| Regex::new(pattern, true)).transpose() {
        Ok(title) => title,
        Err(error) => return responder.send(Err(Failure::Usage(format!("title is not a valid regular expression: {error}")))),
    };
    if url.is_none() && title.is_none() {
        return responder.send(Err(Failure::Usage("tab find needs url or title".into())));
    }
    let scope = text(&args, "scope").unwrap_or("all");
    let tabs = rows(ctx.browser, ctx.caller, scope, |_, tab| {
        url.as_deref().is_none_or(|pattern| url_matches(pattern, &tab.url)) && title.as_ref().is_none_or(|title| title.is_match(&tab.title))
    });
    responder.ok(json!({ "tabs": tabs }))
}

fn close(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let mut wanted: Vec<String> = args
        .get("tabs")
        .and_then(Value::as_array)
        .map(|tabs| tabs.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    if wanted.is_empty() {
        match pick_tab(ctx.browser, ctx.caller, &args, Access::Write) {
            Ok(tab) => wanted.push(tab),
            Err(error) => return responder.fail(error),
        }
    }
    for tab in &wanted {
        if let Err(error) = check_access(ctx.browser, ctx.caller, tab, Access::Write) {
            return responder.fail(error);
        }
    }
    let mut closed = Vec::new();
    for tab in wanted {
        if let Err(error) = close_now(ctx.browser, ctx.app, &tab) {
            return responder.fail(error);
        }
        closed.push(tab);
    }
    responder.ok(json!({ "closed": closed }))
}

fn select(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = text(&args, "tab").unwrap_or_default().to_owned();
    if let Err(error) = check_access(ctx.browser, ctx.caller, &tab, Access::Read) {
        return responder.fail(error);
    }
    match ctx.caller.agent_id() {
        Some(agent) => ctx.browser.agents.adopt_tab(agent, &tab),
        None => ctx.browser.page.human_tab = Some(tab.clone()),
    }
    responder.ok(describe(ctx.browser, &tab))
}

fn show(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match pick_tab(ctx.browser, ctx.caller, &args, Access::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if ctx.browser.windows.main().is_none() {
        return responder.fail(CommandError::unsupported("there is no browser window in agent-only mode").with_hint("screenshot"));
    }
    crate::browser::windows::show_tab(ctx.browser, ctx.app, &tab);
    let was_background = ctx.browser.state.find_tab_mut(&tab).is_some_and(|entry| std::mem::take(&mut entry.background));
    if was_background {
        ctx.browser.page.tab(&tab).handed_over = ctx.browser.tabs.webview(&tab);
        crate::commands::env::push_config(ctx.browser, ctx.app, &tab);
    }
    ctx.browser.changed();
    ctx.browser.events.emit("tab.shown", json!({ "tab": tab }));
    responder.ok(describe(ctx.browser, &tab))
}

fn navigate_tab(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let url = text(&args, "url").unwrap_or_default().to_owned();
    let wait = text(&args, "waitUntil").unwrap_or("load").to_owned();
    let want_snapshot = args.get("snapshot").and_then(Value::as_bool).unwrap_or(true);
    let limit = timeout(&args, NAV_TIMEOUT);
    let mut warnings = Vec::new();
    let headers = match request_headers(&args) {
        Ok(headers) => headers,
        Err(error) => return responder.send(Err(error)),
    };
    with_page(ctx, &args, Access::Write, Wake::ToLeave, responder, move |browser, app, live, responder| {
        if browser.built_in_page(&live.tab).is_some() || chrome_page(&url).is_some() {
            if !headers.is_empty() {
                warnings.push("a built-in page cannot send a referrer or extra headers; the page loaded without them".to_owned());
            }
            browser.navigate_tab(app, &live.tab, &url);
        } else {
            if headers.is_empty() {
                app.load_url(live.webview, &url);
            } else if !app.load_with_headers(live.webview, &url, &headers) {
                warnings.push("this engine cannot send a referrer or extra headers; the page loaded without them".to_owned());
                app.load_url(live.webview, &url);
            }
            if let Some(entry) = browser.tabs.live_mut(&live.tab) {
                entry.begin_load();
            }
        }
        let tab = live.tab.clone();
        let target = live.tab.clone();
        let woke = live.woke;
        let loaded = wait == "load";
        let finish = move |browser: &mut Browser, app: &mut App, responder: Responder| {
            let mut value = describe_loaded(browser, &tab);
            if !warnings.is_empty() {
                value["warnings"] = json!(warnings);
            }
            if woke {
                value["woke"] = json!(true);
            }
            match (want_snapshot, loaded) {
                (true, true) => first_snapshot(browser, app, &tab, value, responder),
                (true, false) => snapshot_into(browser, app, &tab, value, responder),
                (false, _) => responder.ok(value),
            }
        };
        if wait == "none" {
            return finish(browser, app, responder);
        }
        wait_loaded(
            browser,
            app,
            &target,
            limit,
            Box::new(move |browser, app, loaded| match loaded {
                Ok(()) => finish(browser, app, responder),
                Err(error) => responder.fail(error),
            }),
        );
    });
}

pub const FORBIDDEN_HEADERS: &[&str] = &[
    "host",
    "cookie",
    "content-length",
    "connection",
    "transfer-encoding",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "proxy-authorization",
];

pub fn request_headers(args: &Value) -> Result<Vec<(String, String)>, Failure> {
    let mut headers = Vec::new();
    if let Some(map) = args.get("headers").and_then(Value::as_object) {
        for (name, value) in map {
            let lower = name.to_ascii_lowercase();
            let valid_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
            if !valid_name {
                return Err(Failure::Usage(format!("{name:?} is not a header name")));
            }
            if FORBIDDEN_HEADERS.contains(&lower.as_str()) || lower.starts_with("proxy-") || lower.starts_with("sec-") {
                return Err(Failure::Usage(format!("the {name} header cannot be set by a page load")));
            }
            let value = value.as_str().unwrap_or_default();
            if value.contains(['\r', '\n']) {
                return Err(Failure::Usage(format!("the {name} header value has a line break")));
            }
            headers.push((name.clone(), value.to_owned()));
        }
    }
    if let Some(referrer) = text(args, "referrer") {
        if !referrer.starts_with("http://") && !referrer.starts_with("https://") {
            return Err(Failure::Usage("referrer must be an http or https URL".into()));
        }
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("referer"));
        headers.push(("Referer".into(), referrer.to_owned()));
    }
    Ok(headers)
}

pub fn summary_line(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let mut line = format!("{} {:?} {}", field("tab"), field("title"), field("url"));
    if let Some(snapshot) = value.get("snapshot").and_then(Value::as_str) {
        line.push('\n');
        line.push_str(snapshot);
    }
    if let Some(dialog) = value.get("dialog").and_then(Value::as_str) {
        line.push_str(&format!("\ndialog {dialog}"));
    }
    if let Some(download) = value.get("download").and_then(Value::as_str) {
        line.push_str(&format!("\ndownload {download}"));
    }
    line
}

fn navigated_text(value: &Value) -> String {
    let mut text = summary_line(value);
    if let Some(warnings) = value.get("warnings").and_then(Value::as_array) {
        for warning in warnings.iter().filter_map(Value::as_str) {
            text.push_str(&format!("\nwarning: {warning}"));
        }
    }
    text
}

fn closed_line(value: &Value) -> String {
    let closed: Vec<&str> =
        value.get("closed").and_then(Value::as_array).map(|tabs| tabs.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    format!("closed {}", closed.join(" "))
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
            { "tab": "t4", "title": "Mail", "url": "https://m.test/", "owner": "helper", "sleeping": true },
            { "tab": "t5", "title": "Home", "url": "https://h.test/", "owner": null, "sleeping": false },
        ]});
        assert_eq!(list_lines(&listed), "t4 [helper] \"Mail\" https://m.test/ (sleeping)\nt5 \"Home\" https://h.test/");
        assert_eq!(closed_line(&json!({ "closed": ["t1", "t2"] })), "closed t1 t2");
        assert_eq!(navigated_text(&json!({ "tab": "t1", "title": "A", "url": "u", "warnings": ["x"] })), "t1 \"A\" u\nwarning: x");
    }

    #[test]
    fn navigation_headers_are_checked() {
        let headers = request_headers(&json!({ "headers": { "X-Trace": "1" }, "referrer": "https://a.test/" })).unwrap();
        assert_eq!(headers, vec![("X-Trace".to_string(), "1".to_string()), ("Referer".to_string(), "https://a.test/".to_string())]);
        assert!(request_headers(&json!({ "headers": { "Cookie": "a=1" } })).is_err());
        assert!(request_headers(&json!({ "headers": { "Sec-Fetch-Site": "none" } })).is_err());
        assert!(request_headers(&json!({ "headers": { "X-A": "1\r\nX-B: 2" } })).is_err());
        assert!(request_headers(&json!({ "headers": { "Bad Name": "1" } })).is_err());
        assert!(request_headers(&json!({ "referrer": "javascript:alert(1)" })).is_err());
        assert!(request_headers(&json!({})).unwrap().is_empty());
    }

    #[test]
    fn scopes_separate_agent_and_user_tabs() {
        let agent = Caller::Agent(Agent { id: "helper".into(), client: "cli".into(), connection: 1 });
        let human = Caller::Human(Surface::Terminal);
        assert!(visible(&agent, "mine", Some("helper")));
        assert!(!visible(&agent, "mine", Some("scraper")));
        assert!(!visible(&agent, "mine", None));
        assert!(visible(&agent, "user", None));
        assert!(visible(&human, "mine", None));
        assert!(visible(&human, "all", Some("helper")));
    }
}
