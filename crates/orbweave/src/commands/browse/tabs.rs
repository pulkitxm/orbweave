use orbweave_core::{Node, Section};
use orbweave_platform::World;
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{describe, flag, int, space_of, spec, tab_field, tab_shape, tab_text, target_tab, text};
use crate::browser::Browser;
use crate::browser::windows;
use crate::command::{Command, Ctx, Responder};
use crate::commands::page::common::{Access, check_access};
use crate::error::{CommandError, ErrorCode};

pub const SOURCE_LIMIT: usize = 2_000_000;

pub fn commands() -> Vec<Command> {
    vec![
        pin(),
        unpin(),
        duplicate(),
        reopen(),
        reset(),
        goto(),
        next(),
        previous(),
        move_tab(),
        stop(),
        mute(),
        copy_url(),
        copy_clean(),
        clipboard_copy(),
        copy_markdown(),
        view_source(),
        today_clear(),
    ]
}

fn pinned_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id", Shape::string()),
        Field::required("pinned", "The tab is now pinned", Shape::Bool),
    ])
}

fn pin() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: pinned_shape(),
        examples: &[ex!("Pin a tab", r#"{"tab":"t7"}"#, "tab pin t7")],
        ..spec(
            "tab.pin",
            &["tab", "pin"],
            "tab",
            "Pin tab",
            "Pin a tab so it stays in the Space and never auto-archives",
            "Use to keep a tab such as mail or a tracker one click from home; the menu shortcut toggles pinning",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| set_pinned(ctx, &args, responder, Some(true))).with_text(pinned_text)
}

fn unpin() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: pinned_shape(),
        examples: &[ex!("Unpin a tab", r#"{"tab":"t7"}"#, "tab unpin t7")],
        ..spec(
            "tab.unpin",
            &["tab", "unpin"],
            "tab",
            "Unpin tab",
            "Move a pinned tab back to Today",
            "Use when a pinned tab is no longer needed every day",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| set_pinned(ctx, &args, responder, Some(false))).with_text(pinned_text)
}

pub fn toggle_pin(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    set_pinned(ctx, &args, responder, None);
}

fn pinned_text(value: &Value) -> String {
    let tab = value.get("tab").and_then(Value::as_str).unwrap_or_default();
    if value.get("pinned").and_then(Value::as_bool) == Some(true) { format!("{tab} pinned") } else { format!("{tab} unpinned") }
}

fn set_pinned(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, pinned: Option<bool>) {
    let tab = match target_tab(ctx, args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let currently = ctx.browser.state.find_tab(&tab).is_some_and(|(space, _)| space.is_pinned(&tab));
    let wanted = pinned.unwrap_or(!currently);
    if !ctx.browser.state.set_pinned(&tab, wanted) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} cannot be moved")).with_hint("tabs_list"));
    }
    ctx.browser.changed();
    responder.ok(json!({ "tab": tab, "pinned": wanted }));
}

fn duplicate() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: tab_shape(),
        examples: &[ex!("Duplicate the current tab", "{}", "tab duplicate")],
        ..spec(
            "tab.duplicate",
            &["tab", "duplicate"],
            "tab",
            "Duplicate tab",
            "Open a copy of a tab right after it",
            "Use to branch off from a page while keeping the original where it is",
            Permission::Manage,
        )
    };
    Command::new(spec, run_duplicate).with_text(tab_text)
}

fn run_duplicate(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let id = ctx.browser.tabs.next_id();
    let Some(copy) = ctx.browser.state.duplicate_tab(&tab, id) else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} cannot be duplicated")));
    };
    let source = ctx.browser.state.find_tab(&tab).map(|(_, entry)| (entry.owner.clone(), entry.background));
    let agent = ctx.caller.agent_id().map(str::to_owned);
    if let Some((owner, background)) = source
        && let Some(entry) = ctx.browser.state.find_tab_mut(&copy)
    {
        match agent {
            Some(agent) => {
                entry.owner = Some(agent);
                entry.background = true;
            }
            None => {
                entry.owner = owner;
                entry.background = background;
            }
        }
    }
    show_or_host(ctx, &copy);
    ctx.browser.changed();
    responder.ok(describe(ctx.browser, &copy));
}

pub fn show_or_host(ctx: &mut Ctx<'_>, tab: &str) {
    let user = ctx.browser.state.find_tab(tab).is_some_and(|(_, entry)| entry.is_user_tab());
    if user {
        let window = super::util::main_window(ctx.browser, ctx.caller).unwrap_or_else(|| super::util::ensure_window(ctx.browser, ctx.app));
        windows::show_in(ctx.browser, ctx.app, window, tab);
    } else if let Some(space) = space_of(ctx.browser, tab) {
        let host = ctx.browser.hosts.for_space(ctx.app, &space);
        let size = crate::browser::hosts::HOST_SIZE;
        ctx.browser.wake_tab(ctx.app, tab, orbweave_platform::Parent::Host(host), orbweave_platform::Rect::new(0.0, 0.0, size.0, size.1));
        if let Some(agent) = ctx.caller.agent_id() {
            let agent = agent.to_owned();
            ctx.browser.agents.adopt_tab(&agent, tab);
        }
    }
}

fn reopen() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: tab_shape(),
        examples: &[ex!("Reopen the last closed tab", "{}", "tab reopen")],
        ..spec(
            "tab.reopen",
            &["tab", "reopen"],
            "tab",
            "Reopen closed tab",
            "Bring back the tab that was closed most recently",
            "Use right after closing a tab by mistake",
            Permission::Manage,
        )
    };
    Command::new(spec, run_reopen).with_text(tab_text)
}

fn run_reopen(ctx: &mut Ctx<'_>, _args: Value, responder: Responder) {
    if let Some(space) = ctx.browser.state.closed.last().map(|closed| closed.space_id.clone())
        && let Err(error) = super::util::guard_space(ctx.browser, ctx.caller, &space, Permission::Manage)
    {
        return responder.fail(error);
    }
    let Some(tab) = ctx.browser.state.reopen_closed() else {
        return responder.fail(CommandError::not_found("no closed tab to reopen").with_hint("archive_search"));
    };
    let archived_url = ctx.browser.tab_url(&tab);
    if let Some(position) = ctx.browser.state.archive.iter().rposition(|entry| entry.url == archived_url) {
        ctx.browser.state.archive.remove(position);
    }
    show_or_host(ctx, &tab);
    ctx.browser.changed();
    responder.ok(describe(ctx.browser, &tab));
}

fn reset() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: tab_shape(),
        examples: &[ex!("Reset a pinned tab", r#"{"tab":"t3"}"#, "tab reset t3")],
        ..spec(
            "tab.reset",
            &["tab", "reset"],
            "tab",
            "Go back to pinned page",
            "Send a pinned tab back to the URL it was pinned at",
            "Use when a pinned app tab has wandered away from its home page",
            Permission::Manage,
        )
    };
    Command::new(spec, run_reset).with_text(tab_text)
}

fn run_reset(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(home) = ctx.browser.state.reset_pinned(&tab) else {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is not pinned")).with_hint("tab_pin"));
    };
    ctx.browser.navigate_tab(ctx.app, &tab, &home);
    ctx.browser.changed();
    responder.ok(describe(ctx.browser, &tab));
}

pub fn sidebar_order(browser: &Browser, space_id: &str) -> Vec<String> {
    fn walk(nodes: &[Node], out: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Tab(tab) if tab.is_user_tab() => out.push(tab.id.clone()),
                Node::Tab(_) => {}
                Node::Folder(folder) if !folder.collapsed => walk(&folder.children, out),
                Node::Folder(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(space) = browser.state.space(space_id) {
        walk(&space.pinned, &mut out);
        walk(&space.today, &mut out);
    }
    out
}

pub fn goto_index(order: &[String], index: i64) -> Option<String> {
    if order.is_empty() || index < 1 {
        return None;
    }
    if index >= 9 {
        return order.last().cloned();
    }
    order.get((index - 1) as usize).cloned()
}

pub fn cycle(order: &[String], current: Option<&str>, step: i64) -> Option<String> {
    if order.is_empty() {
        return None;
    }
    let count = order.len() as i64;
    let position = current.and_then(|tab| order.iter().position(|id| id == tab)).map(|p| p as i64);
    let next = match position {
        Some(p) => (p + step).rem_euclid(count),
        None if step >= 0 => 0,
        None => count - 1,
    };
    order.get(next as usize).cloned()
}

fn goto() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["index"],
        params: vec![
            Field::required("index", "Sidebar position from 1 to 9; 9 is always the last tab", Shape::int_range(1, 9)),
            Field::optional("space", "Space to look in; defaults to the active Space", Shape::string()),
        ],
        output: tab_shape(),
        examples: &[ex!("Go to the first sidebar item", r#"{"index":1}"#, "tab goto 1")],
        ..spec(
            "tab.goto",
            &["tab", "goto"],
            "tab",
            "Go to sidebar item",
            "Show the tab at a sidebar position",
            "Use for the Cmd+1 to Cmd+9 style jump to a tab by position",
            Permission::Manage,
        )
    };
    Command::new(spec, run_goto).with_text(tab_text)
}

fn run_goto(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let order = sidebar_order(ctx.browser, &space);
    let Some(tab) = goto_index(&order, int(&args, "index").unwrap_or(1)) else {
        return responder.fail(CommandError::not_found("there is no tab at that position").with_hint("tabs_list"));
    };
    show_or_host(ctx, &tab);
    responder.ok(describe(ctx.browser, &tab));
}

fn next() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: tab_shape(),
        examples: &[ex!("Go to the next tab", "{}", "tab next")],
        ..spec(
            "tab.next",
            &["tab", "next"],
            "tab",
            "Next tab",
            "Show the next tab in the sidebar, wrapping at the end",
            "Use to move down the sidebar one tab at a time",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| run_cycle(ctx, responder, 1)).with_text(tab_text)
}

fn previous() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: tab_shape(),
        examples: &[ex!("Go to the previous tab", "{}", "tab previous")],
        ..spec(
            "tab.previous",
            &["tab", "previous"],
            "tab",
            "Previous tab",
            "Show the previous tab in the sidebar, wrapping at the start",
            "Use to move up the sidebar one tab at a time",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| run_cycle(ctx, responder, -1)).with_text(tab_text)
}

fn run_cycle(ctx: &mut Ctx<'_>, responder: Responder, step: i64) {
    let space = ctx.browser.state.active().id.clone();
    let order = sidebar_order(ctx.browser, &space);
    let current = super::util::current_tab(ctx.browser, ctx.caller);
    let Some(tab) = cycle(&order, current.as_deref(), step) else {
        return responder.fail(CommandError::not_found("this Space has no tabs").with_hint("tab_open"));
    };
    show_or_host(ctx, &tab);
    responder.ok(describe(ctx.browser, &tab));
}

const SECTIONS: &[&str] = &["pinned", "today"];

fn move_tab() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![
            tab_field(),
            Field::optional("space", "Space to move the tab to; the tab reloads in that Space's store", Shape::string()),
            Field::optional("folder", "Folder or group id to move into, such as f2", Shape::string()),
            Field::optional("group", "Agent task group to move into, such as g2", Shape::string()),
            Field::optional("section", "Sidebar section", Shape::one_of(SECTIONS)),
            Field::optional("pinned", "Pin or unpin while moving", Shape::Bool),
            Field::optional("index", "Position inside the section or folder, starting at 0", Shape::int_min(0)),
            Field::optional("offset", "Move up (negative) or down (positive) by this many rows", Shape::int_range(-50, 50)),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("space", "Space id the tab is in now", Shape::string()),
            Field::required("section", "pinned or today", Shape::string()),
            Field::optional("folder", "Folder id the tab is in now", Shape::string()),
            Field::required("index", "Position inside its list", Shape::integer()),
        ]),
        examples: &[
            ex!("Move a tab to another Space", r#"{"tab":"t7","space":"home"}"#, "tab move t7 --space home"),
            ex!("Move a tab into a folder", r#"{"tab":"t7","folder":"f2","index":0}"#, "tab move t7 --folder f2 --index 0"),
        ],
        ..spec(
            "tab.move",
            &["tab", "move"],
            "tab",
            "Move tab",
            "Reorder a tab, move it into a folder or section, or move it to another Space",
            "Use to tidy the sidebar or to file a tab in the Space where it belongs",
            Permission::Manage,
        )
    };
    Command::new(spec, run_move).with_text(|value| {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        format!("{} moved to {} {} at {}", field("tab"), field("space"), field("section"), value.get("index").unwrap_or(&Value::Null))
    })
}

fn list_position(browser: &Browser, tab: &str) -> Option<(String, Section, Option<String>, usize)> {
    let location = browser.state.location(tab)?;
    let space = browser.state.space(&location.space_id)?;
    let list = match &location.folder {
        Some(folder) => &space.folder(folder)?.children,
        None => space.section(location.section),
    };
    let index = list.iter().position(|node| node.id() == tab)?;
    Some((location.space_id, location.section, location.folder, index))
}

fn run_move(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some((space_now, section_now, folder_now, index_now)) = list_position(ctx.browser, &tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    let space = match text(&args, "space") {
        Some(name) => match ctx.browser.resolve_space(Some(name)) {
            Ok(space) => space,
            Err(error) => return responder.fail(error),
        },
        None => space_now.clone(),
    };
    if let Err(error) = super::util::guard_space(ctx.browser, ctx.caller, &space, Permission::Manage) {
        return responder.fail(error);
    }
    let folder = text(&args, "folder").or(text(&args, "group")).map(str::to_owned);
    if let Some(id) = &folder
        && ctx.browser.state.space(&space).and_then(|s| s.folder(id)).is_none()
    {
        return responder.fail(CommandError::not_found(format!("no folder {id} in that Space")).with_hint("tabs_list"));
    }
    let folder_section = folder.as_ref().and_then(|id| ctx.browser.state.location(id)).map(|location| location.section);
    let section = match (flag(&args, "pinned"), text(&args, "section"), folder_section) {
        (_, _, Some(section)) => section,
        (Some(true), _, _) | (_, Some("pinned"), _) => Section::Pinned,
        (Some(false), _, _) | (_, Some("today"), _) => Section::Today,
        _ if space != space_now => Section::Today,
        _ => section_now,
    };
    let same_list = space == space_now && section == section_now && folder == folder_now && text(&args, "space").is_none();
    let index = match (int(&args, "index"), int(&args, "offset")) {
        (Some(index), _) => Some(index.max(0) as usize),
        (None, Some(offset)) if same_list || folder.is_none() && text(&args, "section").is_none() => {
            Some((index_now as i64 + offset).max(0) as usize)
        }
        _ => None,
    };
    let folder =
        if int(&args, "offset").is_some() && folder.is_none() && text(&args, "section").is_none() { folder_now.clone() } else { folder };
    let moved_space = space != space_now;
    if !ctx.browser.state.move_node(&tab, &space, section, folder.as_deref(), index) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} cannot move there")).with_hint("tabs_list"));
    }
    if moved_space {
        ctx.browser.state.forget_in_splits(&tab);
        let shown = ctx.browser.windows.showing(&tab).is_some();
        ctx.browser.release_webview(ctx.app, &tab);
        if shown {
            show_or_host(ctx, &tab);
        }
    }
    ctx.browser.changed();
    let Some((space, section, folder, index)) = list_position(ctx.browser, &tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    let section = if section == Section::Pinned { "pinned" } else { "today" };
    responder.ok(json!({ "tab": tab, "space": space, "section": section, "folder": folder, "index": index }));
}

fn stop() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: tab_shape(),
        examples: &[ex!("Stop loading the current tab", "{}", "tab stop")],
        ..spec(
            "tab.stop",
            &["tab", "stop"],
            "tab",
            "Stop loading",
            "Stop loading the page in a tab",
            "Use when a page hangs or keeps loading resources you do not need",
            Permission::Interact,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match target_tab(ctx, &args, Permission::Interact) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        if let Err(error) = check_access(ctx.browser, ctx.caller, &tab, Access::Write) {
            return responder.fail(error);
        }
        if let Some(webview) = ctx.browser.tabs.webview(&tab) {
            ctx.app.stop(webview);
            if let Some(live) = ctx.browser.tabs.live_mut(&tab) {
                live.end_load();
            }
            ctx.browser.changed();
        }
        responder.ok(describe(ctx.browser, &tab));
    })
    .with_text(tab_text)
}

fn mute() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field(), Field::optional("muted", "Mute or unmute; leaving it out toggles", Shape::Bool)],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("muted", "The tab is now muted", Shape::Bool),
        ]),
        examples: &[
            ex!("Mute a tab", r#"{"tab":"t7","muted":true}"#, "mute t7 --muted"),
            ex!("Toggle muting of the current tab", "{}", "mute"),
        ],
        ..spec(
            "mute",
            &["mute"],
            "tab",
            "Mute or unmute tab",
            "Mute or unmute the sound of a tab",
            "Use to silence a tab that plays audio without closing it",
            Permission::Manage,
        )
    };
    Command::new(spec, run_mute).with_text(|value| {
        let tab = value.get("tab").and_then(Value::as_str).unwrap_or_default();
        if value.get("muted").and_then(Value::as_bool) == Some(true) { format!("{tab} muted") } else { format!("{tab} unmuted") }
    })
}

fn run_mute(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(entry) = ctx.browser.state.find_tab_mut(&tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    let muted = flag(&args, "muted").unwrap_or(!entry.muted);
    entry.muted = muted;
    if let Some(webview) = ctx.browser.tabs.webview(&tab) {
        ctx.app.set_muted(webview, muted);
    }
    ctx.browser.changed();
    responder.ok(json!({ "tab": tab, "muted": muted }));
}

pub fn markdown_link(title: &str, url: &str) -> String {
    let title = if title.trim().is_empty() { url } else { title.trim() };
    let escaped: String = title.chars().flat_map(|c| if matches!(c, '[' | ']' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
    let url = url.replace(' ', "%20").replace(')', "%29");
    format!("[{escaped}]({url})")
}

fn copied_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id", Shape::string()),
        Field::required("text", "Text placed on the clipboard", Shape::string()),
    ])
}

fn copy_url() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: copied_shape(),
        examples: &[ex!("Copy the current URL", "{}", "tab copy url")],
        ..spec(
            "tab.copy.url",
            &["tab", "copy", "url"],
            "tab",
            "Copy link",
            "Copy the address of a tab to the clipboard",
            "Use to share or paste the page address",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| copy(ctx, &args, responder, Copied::Url)).with_text(copied_text)
}

fn clipboard_copy() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["text"],
        params: vec![Field::required("text", "Text to put on the clipboard", Shape::string())],
        output: Shape::object(vec![Field::required("text", "Text placed on the clipboard", Shape::string())]),
        examples: &[ex!("Copy a link address", r#"{"text":"https://example.com/docs"}"#, "clipboard copy https://example.com/docs")],
        ..spec(
            "clipboard.copy",
            &["clipboard", "copy"],
            "tab",
            "Copy text",
            "Put text on the system clipboard",
            "Use for the right-click menu copy items; agents read text from the page instead of the user's clipboard",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
        ctx.app.clipboard_set(&text);
        super::window::toast(ctx.browser, ctx.app, "Copied");
        responder.ok(json!({ "text": text }));
    })
    .with_text(|value| format!("copied {}", value.get("text").and_then(Value::as_str).unwrap_or_default()))
}

fn copy_markdown() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: copied_shape(),
        examples: &[ex!("Copy the current tab as a Markdown link", "{}", "tab copy markdown")],
        ..spec(
            "tab.copy.markdown",
            &["tab", "copy", "markdown"],
            "tab",
            "Copy link as Markdown",
            "Copy the title and address of a tab as a Markdown link",
            "Use to paste a titled link into notes, issues or chat",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| copy(ctx, &args, responder, Copied::Markdown)).with_text(copied_text)
}

fn copy_clean() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: copied_shape(),
        examples: &[ex!("Copy the current URL without tracking parameters", "{}", "tab copy clean")],
        ..spec(
            "tab.copy.clean",
            &["tab", "copy", "clean"],
            "tab",
            "Copy clean link",
            "Copy the address of a tab without its tracking parameters",
            "Use to share a page without click IDs such as utm_source or fbclid",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| copy(ctx, &args, responder, Copied::Clean)).with_text(copied_text)
}

#[derive(Clone, Copy)]
enum Copied {
    Url,
    Clean,
    Markdown,
}

pub fn clean_link(url: &str) -> String {
    orbweave_platform::clean_url(url).unwrap_or_else(|| url.to_owned())
}

fn copied_text(value: &Value) -> String {
    format!("copied {}", value.get("text").and_then(Value::as_str).unwrap_or_default())
}

fn archived_text(count: usize) -> String {
    match count {
        1 => "Archived 1 tab. Find it in the Library.".to_owned(),
        _ => format!("Archived {count} tabs. Find them in the Library."),
    }
}

fn copy(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, kind: Copied) {
    let tab = match target_tab(ctx, args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let url = ctx.browser.tab_url(&tab);
    let (text, message) = match kind {
        Copied::Url => (url, "Link copied"),
        Copied::Clean => (clean_link(&url), "Clean link copied"),
        Copied::Markdown => (markdown_link(&ctx.browser.tab_title(&tab), &url), "Link copied"),
    };
    ctx.app.clipboard_set(&text);
    super::window::toast(ctx.browser, ctx.app, message);
    responder.ok(json!({ "tab": tab, "text": text }));
}

fn view_source() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![
            tab_field(),
            Field::optional("maxChars", "Most characters of source to return", Shape::int_range(1, SOURCE_LIMIT as i64))
                .with_default(json!(20000)),
            Field::optional("open", "Also open the source in a new tab; only for people, agents always get it in the result", Shape::Bool),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("url", "Page URL", Shape::string()),
            Field::required("source", "The page's current HTML", Shape::string()),
            Field::required("truncated", "The source was cut at maxChars", Shape::Bool),
            Field::optional("opened", "Tab that shows the source", Shape::string()),
        ]),
        examples: &[ex!("Read the source of a tab", r#"{"tab":"t7","maxChars":5000}"#, "tab view source t7 --max-chars 5000")],
        ..spec(
            "tab.view.source",
            &["tab", "view", "source"],
            "tab",
            "View source",
            "Show the HTML of the page in a tab",
            "Use to inspect markup; people get the source in a new tab, agents get it in the result",
            Permission::Read,
        )
    };
    Command::new(spec, run_view_source).with_text(|value| value.get("source").and_then(Value::as_str).unwrap_or_default().to_owned())
}

pub fn source_data_url(source: &str) -> String {
    let mut encoded = String::from("data:text/plain;charset=utf-8,");
    for byte in source.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~ ".contains(&byte) {
            encoded.push(if byte == b' ' { '+' } else { byte as char });
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded.replace('+', "%20")
}

fn run_view_source(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match super::util::content_tab(ctx, &args, Permission::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(webview) = ctx.browser.tabs.webview(&tab) else {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    };
    let max = int(&args, "maxChars").unwrap_or(20000).max(1) as usize;
    let open = !ctx.caller.is_agent() && flag(&args, "open").unwrap_or(true);
    let url = ctx.browser.tab_url(&tab);
    let window = super::util::main_window(ctx.browser, ctx.caller);
    ctx.app.eval(
        webview,
        World::Agent,
        "return document.documentElement ? document.documentElement.outerHTML : '';",
        Box::new(move |app, result| {
            crate::browser::with(app, move |browser, app| {
                let source = match result {
                    Ok(source) => source,
                    Err(error) => {
                        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cannot read the source: {error}")));
                    }
                };
                let opened = if open {
                    let request = crate::browser::tabs::OpenTab {
                        url: source_data_url(&source.chars().take(SOURCE_LIMIT).collect::<String>()),
                        space: None,
                        background: false,
                        owner: None,
                        section: Some(Section::Today),
                    };
                    browser.open_tab_hidden(app, request).ok().inspect(|id| {
                        if let Some(entry) = browser.state.find_tab_mut(id) {
                            entry.title = format!("Source of {url}");
                        }
                        if let Some(window) = window {
                            windows::show_in(browser, app, window, id);
                        }
                    })
                } else {
                    None
                };
                let truncated = source.chars().count() > max;
                let source: String = source.chars().take(max).collect();
                responder.ok(json!({ "tab": tab, "url": url, "source": source, "truncated": truncated, "opened": opened }));
            });
        }),
    );
}

fn today_clear() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("space", "Space to clear; defaults to the active Space", Shape::string())],
        output: Shape::object(vec![
            Field::required("archived", "Ids of the archived tabs", Shape::array(Shape::string())),
            Field::required("count", "How many tabs were archived", Shape::integer()),
        ]),
        examples: &[ex!("Clear Today in the Work Space", r#"{"space":"work"}"#, "today clear --space work")],
        ..spec(
            "today.clear",
            &["today", "clear"],
            "lifecycle",
            "Clear Today",
            "Archive every Today tab in a Space in one step",
            "Use to start fresh; archived tabs stay searchable and can be restored",
            Permission::Manage,
        )
    };
    Command::new(spec, run_today_clear).with_text(|value| format!("archived {} tabs", value.get("count").unwrap_or(&Value::Null)))
}

fn run_today_clear(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let space = match ctx.browser.resolve_space(text(&args, "space")) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let ids: Vec<String> = ctx
        .browser
        .state
        .space(&space)
        .map(|s| {
            let mut tabs = Vec::new();
            for node in &s.today {
                collect(node, &mut tabs);
            }
            tabs
        })
        .unwrap_or_default();
    let mut archived = Vec::new();
    for tab in ids {
        let user = ctx.browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.is_user_tab());
        if user && ctx.browser.close_tab(ctx.app, &tab).is_ok() {
            archived.push(tab);
        }
    }
    let count = archived.len();
    if count > 0 {
        super::window::toast(ctx.browser, ctx.app, &archived_text(count));
    }
    responder.ok(json!({ "archived": archived, "count": count }));
}

fn collect(node: &Node, out: &mut Vec<String>) {
    match node {
        Node::Tab(tab) => out.push(tab.id.clone()),
        Node::Folder(folder) => folder.children.iter().for_each(|child| collect(child, out)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("t{i}")).collect()
    }

    #[test]
    fn clearing_today_says_where_the_tabs_went() {
        assert_eq!(archived_text(1), "Archived 1 tab. Find it in the Library.");
        assert_eq!(archived_text(13), "Archived 13 tabs. Find them in the Library.");
    }

    #[test]
    fn goto_counts_from_one_and_nine_is_the_last() {
        let order = ids(12);
        assert_eq!(goto_index(&order, 1).as_deref(), Some("t1"));
        assert_eq!(goto_index(&order, 8).as_deref(), Some("t8"));
        assert_eq!(goto_index(&order, 9).as_deref(), Some("t12"));
        assert_eq!(goto_index(&ids(2), 5), None);
        assert_eq!(goto_index(&[], 1), None);
    }

    #[test]
    fn cycling_wraps_both_ways() {
        let order = ids(3);
        assert_eq!(cycle(&order, Some("t3"), 1).as_deref(), Some("t1"));
        assert_eq!(cycle(&order, Some("t1"), -1).as_deref(), Some("t3"));
        assert_eq!(cycle(&order, None, 1).as_deref(), Some("t1"));
        assert_eq!(cycle(&order, None, -1).as_deref(), Some("t3"));
        assert_eq!(cycle(&[], Some("t1"), 1), None);
    }

    #[test]
    fn markdown_links_escape_brackets() {
        assert_eq!(markdown_link("Issues [42]", "https://x.test/a b"), "[Issues \\[42\\]](https://x.test/a%20b)");
        assert_eq!(markdown_link(" ", "https://x.test/"), "[https://x.test/](https://x.test/)");
    }

    #[test]
    fn source_urls_are_percent_encoded() {
        assert_eq!(source_data_url("<a b>"), "data:text/plain;charset=utf-8,%3Ca%20b%3E");
    }
}
