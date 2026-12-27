use orbweave_core::{SPLIT_MAX, Section, SplitLayout};
use orbweave_platform::{App, WebViewId, WindowId};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{describe, ensure_window, main_window, spec, strings, text};
use crate::browser::Browser;
use crate::browser::windows;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

const MODES: &[&str] = &["panel", "pip"];

pub fn commands() -> Vec<Command> {
    vec![create(), add(), remove(), close(), focus_next(), focus_previous(), peek(), peek_close(), peek_expand()]
}

fn split_shape() -> Shape {
    Shape::object(vec![
        Field::required("split", "Split id such as v2", Shape::string()),
        Field::required("tabs", "Tabs in pane order", Shape::array(Shape::string())),
        Field::required("layout", "columns, rows or grid", Shape::string()),
        Field::required("focused", "Tab in the focused pane", Shape::string()),
    ])
}

fn split_text(value: &Value) -> String {
    let tabs: Vec<&str> =
        value.get("tabs").and_then(Value::as_array).map(|tabs| tabs.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    format!(
        "split {} {} {}",
        value.get("split").and_then(Value::as_str).unwrap_or_default(),
        value.get("layout").and_then(Value::as_str).unwrap_or_default(),
        tabs.join(" ")
    )
}

fn split_json(browser: &Browser, id: &str) -> Option<Value> {
    let (_, split) = browser.state.split(id)?;
    let focused = split.tabs.get(split.focused).or(split.tabs.first()).cloned().unwrap_or_default();
    Some(json!({ "split": split.id, "tabs": split.tabs, "layout": split.layout.as_str(), "focused": focused }))
}

fn window_for(ctx: &mut Ctx<'_>) -> WindowId {
    main_window(ctx.browser, ctx.caller).unwrap_or_else(|| ensure_window(ctx.browser, ctx.app))
}

fn show_split(ctx: &mut Ctx<'_>, id: &str, responder: Responder) {
    let Some(value) = split_json(ctx.browser, id) else {
        return responder.fail(no_split(id));
    };
    let focused = value["focused"].as_str().unwrap_or_default().to_owned();
    let window = window_for(ctx);
    windows::show_in(ctx.browser, ctx.app, window, &focused);
    ctx.browser.changed();
    responder.ok(value);
}

fn split_id_of(browser: &Browser, tab: &str) -> Option<String> {
    browser.state.find_tab(tab).and_then(|(space, _)| space.split_of(tab)).map(|split| split.id.clone())
}

fn new_pane_tab(ctx: &mut Ctx<'_>, split: Option<&str>, current: Option<&str>) -> Result<String, CommandError> {
    let space = match split.and_then(|id| ctx.browser.state.split(id)) {
        Some((_, record)) if record.tabs.len() >= SPLIT_MAX => {
            return Err(CommandError::new(ErrorCode::ResourceLimit, format!("a split holds at most {SPLIT_MAX} tabs")));
        }
        Some((space, _)) => Some(space.id.clone()),
        None => current.and_then(|tab| super::util::space_of(ctx.browser, tab)),
    };
    let url = windows::initial_url(ctx.browser);
    let request = crate::browser::tabs::OpenTab { url, space, background: false, owner: None, section: Some(Section::Today) };
    ctx.browser.open_tab_hidden(ctx.app, request)
}

fn no_split(id: &str) -> CommandError {
    CommandError::not_found(format!("no split {id}")).with_hint("tabs_list")
}

fn guard_split(ctx: &Ctx<'_>, id: &str) -> Result<(), CommandError> {
    match ctx.browser.state.split(id).map(|(space, _)| space.id.clone()) {
        Some(space) => super::util::guard_space(ctx.browser, ctx.caller, &space, Permission::Manage),
        None => Ok(()),
    }
}

fn user_tab(ctx: &Ctx<'_>, tab: &str) -> Result<(), CommandError> {
    super::util::guard_tab(ctx.browser, ctx.caller, tab, Permission::Manage)?;
    match ctx.browser.state.find_tab(tab) {
        None => Err(super::util::no_tab(tab)),
        Some((_, entry)) if entry.transient => {
            Err(CommandError::new(ErrorCode::NotActionable, format!("{tab} is a peek or quick window tab")))
        }
        Some(_) => Ok(()),
    }
}

fn create() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tabs"],
        params: vec![
            Field::required(
                "tabs",
                "Two to four tabs from one Space, in pane order",
                Shape::array_len(Shape::string(), 2, Some(SPLIT_MAX)),
            ),
            Field::optional("layout", "Pane arrangement", Shape::one_of(SplitLayout::NAMES)).with_default(json!("columns")),
        ],
        output: split_shape(),
        examples: &[
            ex!("Show two tabs side by side", r#"{"tabs":["t7","t9"],"layout":"columns"}"#, "split create t7 t9 --layout columns"),
            ex!("Show four tabs in a grid", r#"{"tabs":["t1","t2","t3","t4"],"layout":"grid"}"#, "split create t1 t2 t3 t4 --layout grid"),
        ],
        ..spec(
            "split.create",
            &["split", "create"],
            "split",
            "Split view",
            "Show two to four tabs side by side in the window as one sidebar item",
            "Use only when the user asked to see pages together, such as a draft next to its source",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tabs = strings(&args, "tabs");
        for tab in &tabs {
            if let Err(error) = user_tab(ctx, tab) {
                return responder.fail(error);
            }
        }
        let layout = text(&args, "layout").and_then(SplitLayout::parse).unwrap_or(SplitLayout::Columns);
        match ctx.browser.state.create_split(&tabs, layout) {
            Ok(id) => show_split(ctx, &id, responder),
            Err(message) => responder.fail(CommandError::new(ErrorCode::NotActionable, message)),
        }
    })
    .with_text(split_text)
}

fn add() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["split", "tab"],
        params: vec![
            Field::optional(
                "split",
                "Split id such as v2; defaults to the current tab's split, or a new split with the current tab",
                Shape::string(),
            ),
            Field::optional("tab", "Tab to add as a new pane; defaults to a new tab", Shape::string()),
        ],
        output: split_shape(),
        examples: &[
            ex!("Add a pane", r#"{"split":"v2","tab":"t15"}"#, "split add v2 t15"),
            ex!("Add a new tab next to the current one", "{}", "split add"),
        ],
        ..spec(
            "split.add",
            &["split", "add"],
            "split",
            "Add split pane",
            "Add a tab to a split as a new pane, up to four",
            "Use to bring one more page into a split",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let current = super::util::current_tab(ctx.browser, ctx.caller).filter(|tab| ctx.browser.state.find_tab(tab).is_some());
        let id = text(&args, "split").map(str::to_owned).or_else(|| current.as_deref().and_then(|tab| split_id_of(ctx.browser, tab)));
        if let Some(id) = &id
            && let Err(error) = guard_split(ctx, id)
        {
            return responder.fail(error);
        }
        let tab = match text(&args, "tab") {
            Some(tab) => tab.to_owned(),
            None => match new_pane_tab(ctx, id.as_deref(), current.as_deref()) {
                Ok(tab) => tab,
                Err(error) => return responder.fail(error),
            },
        };
        if let Err(error) = user_tab(ctx, &tab) {
            return responder.fail(error);
        }
        let Some(id) = id else {
            let Some(current) = current else {
                return responder.fail(CommandError::not_found("there is no current tab to split").with_hint("split_create"));
            };
            if let Err(error) = user_tab(ctx, &current) {
                return responder.fail(error);
            }
            return match ctx.browser.state.create_split(&[current, tab], SplitLayout::Columns) {
                Ok(id) => show_split(ctx, &id, responder),
                Err(message) => responder.fail(CommandError::new(ErrorCode::NotActionable, message)),
            };
        };
        let Some((space, split)) = ctx.browser.state.split(&id).map(|(space, split)| (space.id.clone(), split.clone())) else {
            return responder.fail(no_split(&id));
        };
        if split.tabs.contains(&tab) {
            return show_split(ctx, &id, responder);
        }
        if split.tabs.len() >= SPLIT_MAX {
            return responder.fail(CommandError::new(ErrorCode::ResourceLimit, format!("a split holds at most {SPLIT_MAX} tabs")));
        }
        if super::util::space_of(ctx.browser, &tab).as_deref() != Some(space.as_str()) {
            return responder
                .fail(CommandError::new(ErrorCode::NotActionable, "panes in a split come from the same Space").with_hint("tab_move"));
        }
        let mut tabs = split.tabs.clone();
        tabs.push(tab.clone());
        ctx.browser.state.forget_in_splits(&tab);
        match ctx.browser.state.split_mut(&id) {
            Some(record) => {
                record.tabs = tabs;
                record.focused = record.tabs.len() - 1;
            }
            None => {
                let layout = split.layout;
                let mut all = split.tabs.clone();
                all.push(tab.clone());
                if let Err(message) = ctx.browser.state.create_split(&all, layout) {
                    return responder.fail(CommandError::new(ErrorCode::NotActionable, message));
                }
            }
        }
        show_split(ctx, &id, responder);
    })
    .with_text(split_text)
}

fn remove() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["split", "tab"],
        params: vec![
            Field::optional("split", "Split id such as v2; defaults to the current tab's split", Shape::string()),
            Field::optional("tab", "Tab whose pane to remove; defaults to the focused pane", Shape::string()),
        ],
        output: Shape::object(vec![
            Field::required("split", "Split id", Shape::string()),
            Field::required("tabs", "Tabs left in the split; fewer than two means it was separated", Shape::array(Shape::string())),
        ]),
        examples: &[ex!("Remove a pane", r#"{"split":"v2","tab":"t15"}"#, "split remove v2 t15")],
        ..spec(
            "split.remove",
            &["split", "remove"],
            "split",
            "Remove focused pane",
            "Take a tab out of a split; it stays in the sidebar",
            "Use to drop one page from a split",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let current = super::util::current_tab(ctx.browser, ctx.caller);
        let Some(id) = text(&args, "split").map(str::to_owned).or_else(|| current.as_deref().and_then(|tab| split_id_of(ctx.browser, tab)))
        else {
            return responder
                .fail(CommandError::new(ErrorCode::NotActionable, "the current tab is not in a split").with_hint("split_create"));
        };
        if let Err(error) = guard_split(ctx, &id) {
            return responder.fail(error);
        }
        let focused = ctx.browser.state.split(&id).and_then(|(_, split)| split.tabs.get(split.focused).cloned());
        let tab = text(&args, "tab")
            .map(str::to_owned)
            .or_else(|| current.filter(|tab| split_id_of(ctx.browser, tab).as_deref() == Some(id.as_str())))
            .or(focused)
            .unwrap_or_default();
        let Some(split) = ctx.browser.state.split(&id).map(|(_, split)| split.clone()) else {
            return responder.fail(no_split(&id));
        };
        if !split.tabs.contains(&tab) {
            return responder.fail(CommandError::not_found(format!("{tab} is not in split {id}")));
        }
        ctx.browser.state.forget_in_splits(&tab);
        let left: Vec<String> = split.tabs.iter().filter(|other| **other != tab).cloned().collect();
        refresh(ctx, left.first().map(String::as_str));
        responder.ok(json!({ "split": id, "tabs": if left.len() >= 2 { left } else { Vec::new() } }));
    })
    .with_text(|value| format!("split {}", value.get("split").and_then(Value::as_str).unwrap_or_default()))
}

fn refresh(ctx: &mut Ctx<'_>, show: Option<&str>) {
    let windows: Vec<WindowId> = ctx.browser.windows.list.iter().map(|window| window.id).collect();
    for window in windows {
        windows::present(ctx.browser, ctx.app, window);
    }
    if let Some(tab) = show
        && ctx.browser.windows.showing(tab).is_some()
    {
        windows::show_tab(ctx.browser, ctx.app, tab);
    }
    ctx.browser.changed();
}

fn close() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["split"],
        params: vec![Field::required("split", "Split id such as v2", Shape::string())],
        output: Shape::object(vec![
            Field::required("split", "Split id that was separated", Shape::string()),
            Field::required("tabs", "Tabs that are separate again", Shape::array(Shape::string())),
        ]),
        examples: &[ex!("Separate a split", r#"{"split":"v2"}"#, "split close v2")],
        ..spec(
            "split.close",
            &["split", "close"],
            "split",
            "Separate tabs",
            "Break a split apart; every pane becomes a tab again",
            "Use when the side by side view is no longer needed",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let id = text(&args, "split").unwrap_or_default().to_owned();
        if let Err(error) = guard_split(ctx, &id) {
            return responder.fail(error);
        }
        let Some(split) = ctx.browser.state.remove_split(&id) else {
            return responder.fail(no_split(&id));
        };
        let focused = split.tabs.get(split.focused).cloned();
        refresh(ctx, focused.as_deref());
        responder.ok(json!({ "split": id, "tabs": split.tabs }));
    })
    .with_text(|value| format!("separated {}", value.get("split").and_then(Value::as_str).unwrap_or_default()))
}

fn focus(ctx: &mut Ctx<'_>, responder: Responder, step: i64) {
    let Some(tab) = super::util::current_tab(ctx.browser, ctx.caller) else {
        return responder.fail(CommandError::not_found("there is no current tab"));
    };
    let Some(split) = ctx.browser.state.find_tab(&tab).and_then(|(space, _)| space.split_of(&tab).cloned()) else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is not in a split")).with_hint("split_create"));
    };
    let Some(next) = super::tabs::cycle(&split.tabs, Some(&tab), step) else {
        return responder.fail(no_split(&split.id));
    };
    let window = window_for(ctx);
    windows::show_in(ctx.browser, ctx.app, window, &next);
    match split_json(ctx.browser, &split.id) {
        Some(value) => responder.ok(value),
        None => responder.fail(no_split(&split.id)),
    }
}

fn focus_next() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: split_shape(),
        examples: &[ex!("Focus the next pane", "{}", "split focus next")],
        ..spec(
            "split.focus.next",
            &["split", "focus", "next"],
            "split",
            "Next pane",
            "Move focus to the next pane of the split",
            "Use to type into another pane of a split",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| focus(ctx, responder, 1)).with_text(split_text)
}

fn focus_previous() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: split_shape(),
        examples: &[ex!("Focus the previous pane", "{}", "split focus previous")],
        ..spec(
            "split.focus.previous",
            &["split", "focus", "previous"],
            "split",
            "Previous pane",
            "Move focus to the previous pane of the split",
            "Use to type into another pane of a split",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| focus(ctx, responder, -1)).with_text(split_text)
}

pub fn page_focused(browser: &mut Browser, app: &mut App, webview: WebViewId) {
    let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) else {
        return;
    };
    let window = browser.windows.list.iter().find(|window| window.shown.contains(&tab) && window.active_tab.as_deref() != Some(&tab));
    if let Some(window) = window.map(|window| window.id)
        && split_id_of(browser, &tab).is_some()
    {
        windows::show_in(browser, app, window, &tab);
    }
}

pub fn show_peek(browser: &mut Browser, app: &mut App, window: WindowId, tab: &str, pip: bool) {
    let previous = browser.windows.by_id(window).and_then(|entry| entry.peek.clone());
    if let Some(entry) = browser.windows.by_id_mut(window) {
        entry.peek = Some(tab.to_owned());
        entry.peek_pip = pip;
    }
    if let Some(previous) = previous.filter(|previous| previous != tab) {
        put_away(browser, app, &previous);
    }
    windows::present(browser, app, window);
    super::shortcuts::build_menus(browser, app);
    browser.changed();
}

fn put_away(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some((_, entry)) = browser.state.find_tab(tab) else {
        return;
    };
    if entry.transient {
        let _ = browser.discard_tab(app, tab);
    } else if !entry.is_user_tab() {
        browser.park_in_host(app, tab);
    } else if let Some(webview) = browser.tabs.webview(tab)
        && browser.windows.list.iter().all(|window| !window.shown.iter().any(|shown| shown == tab))
    {
        app.set_visible(webview, false);
    }
}

fn peek_window(ctx: &Ctx<'_>) -> Option<WindowId> {
    let caller = super::util::caller_window(ctx.browser, ctx.caller);
    caller
        .filter(|id| ctx.browser.windows.by_id(*id).is_some_and(|window| window.peek.is_some()))
        .or_else(|| ctx.browser.windows.list.iter().find(|window| window.peek.is_some()).map(|window| window.id))
}

fn peek() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![
            Field::optional("tab", "Tab to watch, such as an agent's tab", Shape::string()),
            Field::optional("url", "Address to open in a new peek instead of a tab", Shape::string()),
            Field::optional("mode", "panel floats over the page, pip is a small corner view", Shape::one_of(MODES))
                .with_default(json!("panel")),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Tab in the peek", Shape::string()),
            Field::required("url", "Its address", Shape::string()),
            Field::required("title", "Its title", Shape::string()),
            Field::required("mode", "panel or pip", Shape::string()),
        ]),
        examples: &[
            ex!("Watch an agent tab", r#"{"tab":"t7","mode":"panel"}"#, "peek t7 --mode panel"),
            ex!("Peek at a link", r#"{"url":"https://example.com/"}"#, "peek --url https://example.com/"),
        ],
        ..spec(
            "peek",
            &["peek"],
            "split",
            "Open in peek",
            "Show a tab or a link in a floating card over the current page without adding it to the sidebar",
            "Use to let the user watch an agent tab live, or to preview a link; what an agent opens always sits in the corner, as pip",
            Permission::Manage,
        )
    };
    Command::new(spec, run_peek).with_text(|value| {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        format!("peek {} {:?} {}", field("tab"), field("title"), field("url"))
    })
}

fn run_peek(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let pip = ctx.caller.is_agent() || text(&args, "mode") == Some("pip");
    let tab = match (text(&args, "tab"), text(&args, "url")) {
        (Some(tab), _) => {
            if ctx.browser.state.find_tab(tab).is_none() {
                return responder.fail(super::util::no_tab(tab));
            }
            if let Err(error) = super::util::guard_tab(ctx.browser, ctx.caller, tab, Permission::Manage) {
                return responder.fail(error);
            }
            tab.to_owned()
        }
        (None, Some(url)) => match ctx.browser.open_transient(ctx.app, url) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        },
        (None, None) => return responder.fail(CommandError::not_found("give a tab or a url to peek at").with_hint("peek --url <address>")),
    };
    let window = window_for(ctx);
    if ctx.browser.windows.by_id(window).is_some_and(|entry| entry.shown.contains(&tab)) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is already on screen")));
    }
    show_peek(ctx.browser, ctx.app, window, &tab, pip);
    let mut value = describe(ctx.browser, &tab);
    value["mode"] = json!(if pip { "pip" } else { "panel" });
    responder.ok(value);
}

fn peek_close() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: Shape::object(vec![Field::required("closed", "Tab that was in the peek", Shape::string())]),
        examples: &[ex!("Close the peek", "{}", "peek close")],
        ..spec(
            "peek.close",
            &["peek", "close"],
            "split",
            "Close peek",
            "Close the floating peek; a peeked link is thrown away, a watched tab goes back where it was",
            "Use when done looking",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let Some(window) = peek_window(ctx) else {
            return responder.fail(CommandError::not_found("no peek is open"));
        };
        let tab = ctx.browser.windows.by_id_mut(window).and_then(|entry| {
            entry.peek_pip = false;
            entry.peek.take()
        });
        let Some(tab) = tab else {
            return responder.fail(CommandError::not_found("no peek is open"));
        };
        put_away(ctx.browser, ctx.app, &tab);
        windows::present(ctx.browser, ctx.app, window);
        super::shortcuts::build_menus(ctx.browser, ctx.app);
        ctx.browser.changed();
        responder.ok(json!({ "closed": tab }));
    })
    .with_text(|value| format!("closed {}", value.get("closed").and_then(Value::as_str).unwrap_or_default()))
}

fn peek_expand() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::tab_shape(),
        examples: &[ex!("Keep the peeked page as a tab", "{}", "peek expand")],
        ..spec(
            "peek.expand",
            &["peek", "expand"],
            "split",
            "Open peek as tab",
            "Turn the page in the peek or quick window into a normal Today tab in the main window",
            "Use when a peeked page turns out to be worth keeping",
            Permission::Manage,
        )
    };
    Command::new(spec, run_peek_expand).with_text(super::util::tab_text)
}

fn run_peek_expand(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    let caller = super::util::caller_window(ctx.browser, ctx.caller);
    let quick = caller.filter(|id| ctx.browser.windows.by_id(*id).is_some_and(|window| window.kind == windows::WindowKind::Quick));
    let (source, tab) = match quick {
        Some(window) => (window, ctx.browser.windows.by_id(window).and_then(|entry| entry.active_tab.clone())),
        None => match peek_window(ctx) {
            Some(window) => (window, ctx.browser.windows.by_id(window).and_then(|entry| entry.peek.clone())),
            None => return responder.fail(CommandError::not_found("no peek or quick window is open")),
        },
    };
    let Some(tab) = tab else {
        return responder.fail(CommandError::not_found("no peek or quick window is open"));
    };
    let Some((_, entry)) = ctx.browser.state.find_tab(&tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    if entry.owner.is_some() || entry.background {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} belongs to an agent")).with_hint("handoff"));
    }
    if let Some(entry) = ctx.browser.state.find_tab_mut(&tab) {
        entry.transient = false;
    }
    let space = super::util::space_of(ctx.browser, &tab).unwrap_or_else(|| ctx.browser.state.active().id.clone());
    ctx.browser.state.move_node(&tab, &space, Section::Today, None, Some(0));
    if let Some(entry) = ctx.browser.windows.by_id_mut(source) {
        entry.peek = None;
        entry.peek_pip = false;
        if quick.is_some() {
            entry.active_tab = None;
            entry.shown.clear();
        }
    }
    let window = ctx.browser.windows.main().map(|window| window.id).unwrap_or_else(|| ensure_window(ctx.browser, ctx.app));
    windows::show_in(ctx.browser, ctx.app, window, &tab);
    if quick.is_some() {
        windows::close(ctx.browser, ctx.app, source);
    }
    ctx.app.focus_window(window);
    responder.ok(describe(ctx.browser, &tab));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_text_lists_the_panes() {
        let value = json!({ "split": "v2", "layout": "columns", "tabs": ["t7", "t9"], "focused": "t7" });
        assert_eq!(split_text(&value), "split v2 columns t7 t9");
    }
}
