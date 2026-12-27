use std::time::Duration;

use orbweave_core::Section;
use orbweave_platform::{App, WebViewId, WindowId};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{caller_window, describe, ensure_window, flag, main_window, spec, text};
use crate::browser::Browser;
use crate::browser::tabs::{OpenTab, chrome_page, may_open, page_url};
use crate::browser::windows::{self, WindowKind};
use crate::command::{Command, Ctx, Responder};
use crate::commands::page::common::{Wake, wake};
use crate::error::CommandError;

pub const QUIT_DELAY: Duration = Duration::from_millis(150);
pub const SETTINGS_SECTIONS: &[&str] = &[
    "general",
    "appearance",
    "tabs",
    "search",
    "shortcuts",
    "boosts",
    "shields",
    "privacy",
    "passwords",
    "autofill",
    "agents",
    "backups",
    "updates",
];
const PALETTE_MODES: &[&str] = &["new_tab", "current", "move"];

pub fn post(browser: &Browser, app: &mut App, window: Option<WindowId>, message: &Value) {
    let target = window.and_then(|id| browser.windows.by_id(id)).or_else(|| browser.windows.current());
    if let Some(window) = target.filter(|window| window.ready) {
        app.post_to_chrome(window.chrome, &message.to_string());
    }
}

pub fn toast(browser: &Browser, app: &mut App, text: &str) {
    post(browser, app, None, &json!({ "type": "toast", "text": text }));
}

pub fn commands() -> Vec<Command> {
    vec![
        quit(),
        window_new(),
        window_quick(),
        window_close(),
        window_fullscreen(),
        sidebar_toggle(),
        sidebar_focus(),
        palette_open(),
        settings_show(),
    ]
}

fn window_shape() -> Shape {
    Shape::object(vec![
        Field::required("window", "Window number", Shape::integer()),
        Field::optional("tab", "Tab shown in the window", Shape::string()),
    ])
}

fn window_text(value: &Value) -> String {
    format!("window {} {}", value.get("window").unwrap_or(&Value::Null), value.get("tab").and_then(Value::as_str).unwrap_or_default())
}

fn quit() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::ok_shape(),
        examples: &[ex!("Quit the browser", "{}", "app quit")],
        ..spec(
            "app.quit",
            &["app", "quit"],
            "window",
            "Quit orbweave",
            "Save everything and quit the browser",
            "Use when the user is done browsing",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        responder.ok(super::util::ok());
        ctx.browser.timers.after(QUIT_DELAY, Box::new(|browser, app| browser.quit(app)));
    })
    .with_text(super::util::ok_text)
}

fn window_new() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: window_shape(),
        examples: &[ex!("Open a new window", "{}", "window new")],
        ..spec(
            "window.new",
            &["window", "new"],
            "window",
            "New window",
            "Open another browser window with a new tab",
            "Use to work on two things side by side in separate windows",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let window = windows::open_window(ctx.browser, ctx.app, Vec::new());
        let tab = ctx.browser.windows.by_id(window).and_then(|entry| entry.active_tab.clone());
        responder.ok(json!({ "window": window.0, "tab": tab }));
    })
    .with_text(window_text)
}

fn window_quick() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["url"],
        params: vec![Field::optional("url", "Address to open; defaults to the home page", Shape::string())],
        output: window_shape(),
        examples: &[
            ex!("Open a quick window", "{}", "window quick"),
            ex!("Look something up in a quick window", r#"{"url":"https://example.com/"}"#, "window quick https://example.com/"),
        ],
        ..spec(
            "window.quick",
            &["window", "quick"],
            "window",
            "New quick window",
            "Open a small window for a quick look that leaves no tab behind when closed",
            "Use for a one-off lookup; move it into the sidebar with peek_expand if it turns out to matter",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let url = text(&args, "url").map(str::to_owned).unwrap_or_else(|| windows::initial_url(ctx.browser));
        match windows::open_quick(ctx.browser, ctx.app, &url) {
            Ok((window, tab)) => responder.ok(json!({ "window": window.0, "tab": tab })),
            Err(error) => responder.fail(error),
        }
    })
    .with_text(window_text)
}

fn window_close() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("window", "Window number; defaults to the current window", Shape::int_min(1))],
        output: super::util::ok_shape(),
        examples: &[ex!("Close the current window", "{}", "window close")],
        ..spec(
            "window.close",
            &["window", "close"],
            "window",
            "Close window",
            "Close a browser window; its tabs stay in the sidebar",
            "Use to put a window away without losing its tabs",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let window = match super::util::int(&args, "window") {
            Some(number) => ctx.browser.windows.list.iter().find(|entry| i64::from(entry.id.0) == number).map(|entry| entry.id),
            None => caller_window(ctx.browser, ctx.caller),
        };
        let Some(window) = window else {
            return responder.fail(CommandError::not_found("there is no such window"));
        };
        windows::close(ctx.browser, ctx.app, window);
        responder.ok(super::util::ok());
    })
    .with_text(super::util::ok_text)
}

fn window_fullscreen() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("on", "Enter or leave full screen; leaving it out toggles", Shape::Bool)],
        output: Shape::object(vec![
            Field::required("window", "Window number", Shape::integer()),
            Field::required("fullscreen", "The window is now full screen", Shape::Bool),
        ]),
        examples: &[ex!("Toggle full screen", "{}", "window fullscreen")],
        ..spec(
            "window.fullscreen",
            &["window", "fullscreen"],
            "window",
            "Full screen",
            "Enter or leave full screen for the current window",
            "Use to focus on one page",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let Some(window) = caller_window(ctx.browser, ctx.caller) else {
            return responder.fail(CommandError::not_found("there is no window"));
        };
        let Some(entry) = ctx.browser.windows.by_id_mut(window) else {
            return responder.fail(CommandError::not_found("there is no window"));
        };
        let on = flag(&args, "on").unwrap_or(!entry.fullscreen);
        entry.fullscreen = on;
        ctx.app.set_fullscreen(window, on);
        ctx.browser.windows.mark_dirty();
        responder.ok(json!({ "window": window.0, "fullscreen": on }));
    })
    .with_text(|value| {
        if value.get("fullscreen").and_then(Value::as_bool) == Some(true) { "full screen".to_owned() } else { "windowed".to_owned() }
    })
}

fn sidebar_toggle() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("hidden", "Hide or show; leaving it out toggles", Shape::Bool)],
        output: Shape::object(vec![Field::required("hidden", "The sidebar is now hidden", Shape::Bool)]),
        examples: &[ex!("Toggle the sidebar", "{}", "sidebar toggle")],
        ..spec(
            "sidebar.toggle",
            &["sidebar", "toggle"],
            "window",
            "Show or hide sidebar",
            "Show or hide the sidebar",
            "Use to give the page the full width of the window",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let appearance = &mut ctx.browser.settings.appearance;
        appearance.sidebar_hidden = flag(&args, "hidden").unwrap_or(!appearance.sidebar_hidden);
        let hidden = appearance.sidebar_hidden;
        ctx.browser.changed();
        responder.ok(json!({ "hidden": hidden }));
    })
    .with_text(|value| {
        if value.get("hidden").and_then(Value::as_bool) == Some(true) { "sidebar hidden".to_owned() } else { "sidebar shown".to_owned() }
    })
}

pub fn focus_chrome(ctx: &mut Ctx<'_>, message: Value) -> Option<WindowId> {
    let window = main_window(ctx.browser, ctx.caller).unwrap_or_else(|| ensure_window(ctx.browser, ctx.app));
    let chrome: Option<WebViewId> = ctx.browser.windows.by_id(window).map(|entry| entry.chrome);
    if let Some(chrome) = chrome {
        ctx.app.focus_window(window);
        ctx.app.focus_webview(chrome);
    }
    post(ctx.browser, ctx.app, Some(window), &message);
    Some(window)
}

fn sidebar_focus() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: super::util::ok_shape(),
        examples: &[ex!("Move focus to the sidebar", "{}", "sidebar focus")],
        ..spec(
            "sidebar.focus",
            &["sidebar", "focus"],
            "window",
            "Focus sidebar",
            "Move keyboard focus to the sidebar",
            "Use to pick a tab with the arrow keys; for an agent it only shows the sidebar, and the keyboard stays where it is",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let hidden = ctx.browser.settings.appearance.sidebar_hidden;
        if hidden {
            ctx.browser.settings.appearance.sidebar_hidden = false;
            ctx.browser.changed();
        }
        if !ctx.caller.is_agent() {
            focus_chrome(ctx, json!({ "type": "focus", "target": "sidebar" }));
        }
        responder.ok(super::util::ok());
    })
    .with_text(super::util::ok_text)
}

fn palette_open() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![
            Field::optional("mode", "new_tab opens a new tab, current edits this page, move picks a Space", Shape::one_of(PALETTE_MODES))
                .with_default(json!("new_tab")),
            Field::optional("query", "Text to start with", Shape::string()),
        ],
        output: super::util::ok_shape(),
        examples: &[
            ex!("Open the command bar", "{}", "palette open"),
            ex!("Edit the current address", r#"{"mode":"current"}"#, "palette open --mode current"),
        ],
        ..spec(
            "palette.open",
            &["palette", "open"],
            "window",
            "Command bar",
            "Open the command bar to search, go to an address or run a command",
            "Use to start typing a search, an address, a tab name or a command; it takes the keyboard, so agents are refused",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if ctx.caller.is_agent() {
            return responder
                .fail(CommandError::denied("the command bar takes the keyboard, so only a person can open it").with_hint("tab_open"));
        }
        let mode = text(&args, "mode").unwrap_or("new_tab").to_owned();
        let query = match (text(&args, "query"), mode.as_str()) {
            (Some(query), _) => query.to_owned(),
            (None, "current") => super::util::current_tab(ctx.browser, ctx.caller).map(|tab| ctx.browser.tab_url(&tab)).unwrap_or_default(),
            _ => String::new(),
        };
        focus_chrome(ctx, json!({ "type": "palette", "mode": mode, "query": query }));
        responder.ok(super::util::ok());
    })
    .with_text(super::util::ok_text)
}

fn settings_show() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["section"],
        params: vec![
            Field::optional("section", "Settings section to open", Shape::one_of(SETTINGS_SECTIONS)),
            Field::optional("setting", "Dotted name of one setting to show, such as tabs.max_awake_tabs", Shape::string()),
        ],
        output: super::util::tab_shape(),
        examples: &[
            ex!("Open settings", "{}", "settings show"),
            ex!("Open the search settings", r#"{"section":"search"}"#, "settings show search"),
            ex!("Open one setting", r#"{"setting":"appearance.mode"}"#, "settings show --setting appearance.mode"),
        ],
        ..spec(
            "settings.show",
            &["settings", "show"],
            "window",
            "Settings",
            "Open the settings page in a tab",
            "Use when the user wants to change a preference by hand",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let setting = text(&args, "setting");
        if let Some(key) = setting
            && let Err(failure) = crate::commands::data::settings::read(&ctx.browser.settings, key)
        {
            return responder.send(Err(failure));
        }
        let place = setting.or_else(|| text(&args, "section")).map(str::to_owned);
        show_page(ctx, responder, "settings", place.as_deref());
    })
    .with_text(super::util::tab_text)
}

pub fn show_page(ctx: &mut Ctx<'_>, responder: Responder, name: &str, fragment: Option<&str>) {
    let base = page_url(name);
    let url = match fragment {
        Some(fragment) => format!("{base}#{fragment}"),
        None => base.clone(),
    };
    let space = ctx.browser.state.active().id.clone();
    let existing = ctx.browser.state.space(&space).and_then(|record| {
        record
            .tabs()
            .into_iter()
            .find(|tab| tab.is_user_tab() && chrome_page(&tab.url).is_some() && chrome_page(&tab.url) == chrome_page(&base))
            .map(|tab| tab.id.clone())
    });
    let tab = match existing {
        Some(tab) => {
            if let Some(fragment) = fragment
                && !ctx.browser.tab_url(&tab).ends_with(&format!("#{fragment}"))
            {
                ctx.browser.navigate_tab(ctx.app, &tab, &url);
            }
            tab
        }
        None => {
            let request = OpenTab { url, space: Some(space), background: false, owner: None, section: Some(Section::Today) };
            match ctx.browser.open_tab_hidden(ctx.app, request) {
                Ok(tab) => tab,
                Err(error) => return responder.fail(error),
            }
        }
    };
    let window = main_window(ctx.browser, ctx.caller).unwrap_or_else(|| ensure_window(ctx.browser, ctx.app));
    windows::show_in(ctx.browser, ctx.app, window, &tab);
    if let Some(entry) = ctx.browser.windows.by_id(window).map(|entry| entry.id) {
        ctx.app.focus_window(entry);
    }
    responder.ok(describe(ctx.browser, &tab));
}

pub fn popup(browser: &mut Browser, app: &mut App, opener: WebViewId, url: &str, user_gesture: bool, behind: bool) {
    let Some(tab) = browser.tabs.tab_of(opener).map(str::to_owned) else {
        return;
    };
    let Some((space, entry)) = browser.state.find_tab(&tab) else {
        return;
    };
    if entry.owner.is_some() || entry.background {
        return;
    }
    let (space, pinned, transient) = (space.id.clone(), space.is_pinned(&tab), entry.transient);
    if !user_gesture || !may_open(&entry.url, url) {
        toast(browser, app, "Pop-up blocked");
        return;
    }
    let window = browser.windows.showing(&tab).map(|entry| entry.id).or_else(|| browser.windows.main().map(|entry| entry.id));
    let quick = window.and_then(|id| browser.windows.by_id(id)).is_some_and(|entry| entry.kind == WindowKind::Quick);
    let behind = behind && !transient && !quick;
    let peek_from_pinned = !behind
        && pinned
        && browser.settings.general.auto_peek
        && super::zoom::site_key(url) != super::zoom::site_key(&browser.tab_url(&tab));
    if peek_from_pinned && let Some(window) = window {
        match browser.open_transient(app, url) {
            Ok(peek) => {
                browser.browse.openers.insert(peek.clone(), tab);
                super::split::show_peek(browser, app, window, &peek, false);
            }
            Err(error) => eprintln!("orbweave: {}", error.line()),
        }
        return;
    }
    let request = OpenTab { url: url.to_owned(), space: Some(space), background: false, owner: None, section: Some(Section::Today) };
    let opened = if transient { browser.open_transient(app, url) } else { browser.open_tab_hidden(app, request) };
    match opened {
        Ok(new_tab) => {
            browser.browse.openers.insert(new_tab.clone(), tab.clone());
            browser.browse.opened_from.insert(new_tab.clone(), tab.clone());
            if !transient && let Some(location) = browser.state.location(&tab) {
                let index = browser.state.space(&location.space_id).and_then(|record| {
                    let list = match &location.folder {
                        Some(folder) => &record.folder(folder)?.children,
                        None => record.section(location.section),
                    };
                    let others: Vec<&str> = list.iter().map(|node| node.id()).filter(|id| *id != new_tab).collect();
                    let at = others.iter().position(|id| *id == tab)?;
                    Some(at + others[at + 1..].iter().take_while(|id| browser.browse.opened_from.get(**id) == Some(&tab)).count())
                });
                if location.section == Section::Today && location.folder.is_none() {
                    browser.state.move_node(&new_tab, &location.space_id, Section::Today, None, index.map(|i| i + 1));
                }
            }
            if behind {
                wake(browser, app, &new_tab, Wake::ToLeave, Box::new(|_, _, _| {}));
            } else if let Some(window) = window {
                let target = if quick && !transient { browser.windows.main().map(|entry| entry.id).unwrap_or(window) } else { window };
                windows::show_in(browser, app, target, &new_tab);
            }
            browser.changed();
        }
        Err(error) => eprintln!("orbweave: {}", error.line()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_settings_page_section_can_be_opened_by_name() {
        let sections: Vec<Value> = serde_json::from_str(orbweave_ui::settings_fields()).expect("settings fields");
        let pages: Vec<&str> = sections.iter().filter_map(|section| section["id"].as_str()).collect();
        assert!(pages.len() >= SETTINGS_SECTIONS.len(), "{pages:?}");
        for section in &pages {
            assert!(SETTINGS_SECTIONS.contains(section), "settings show cannot open {section}");
        }
        for section in SETTINGS_SECTIONS {
            assert!(pages.iter().any(|page| page == section), "{section} is not a settings page section");
        }
    }
}
