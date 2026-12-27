use orbweave_core::Section;
use orbweave_platform::{App, Menu, MenuEntry, MenuItem, Modifiers, Shortcut, StandardItem};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{flag, spec, text};
use crate::browser::Browser;
use crate::browser::tabs::OpenTab;
use crate::command::{Caller, Command, Ctx, Responder, Surface};
use crate::dispatch::dispatch;
use crate::error::{CommandError, ErrorCode};

pub const MENU_BASE: u32 = 1000;
pub const GROUPS: &[&str] = &["tabs", "spaces", "navigation", "palette", "split", "find", "window", "devtools", "agents"];

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub key: String,
    pub command: String,
    pub args: Value,
    pub title: String,
    pub group: &'static str,
    pub menu: &'static str,
    pub mac: Option<String>,
    pub other: Option<String>,
}

fn bind(
    key: &str,
    command: &str,
    args: Value,
    title: &str,
    group: &'static str,
    menu: &'static str,
    keys: (Option<&str>, Option<&str>),
) -> Binding {
    let (mac, other) = keys;
    Binding {
        key: key.to_owned(),
        command: command.to_owned(),
        args,
        title: title.to_owned(),
        group,
        menu,
        mac: mac.map(str::to_owned),
        other: other.map(str::to_owned),
    }
}

const OPENS_A_PAGE: [&str; 7] =
    ["space.create", "settings.show", "library.show", "history.show", "reading.show", "tab.reopen", "tab.view.source"];

pub fn defaults() -> Vec<Binding> {
    let none = || json!({});
    let mut all = vec![
        bind("palette.open", "palette.open", none(), "New tab", "tabs", "File", (Some("Cmd+T"), Some("Ctrl+T"))),
        bind("window.new", "window.new", none(), "New window", "tabs", "File", (Some("Cmd+N"), Some("Ctrl+N"))),
        bind("window.quick", "window.quick", none(), "New quick window", "tabs", "File", (Some("Cmd+Opt+N"), Some("Ctrl+Shift+Y"))),
        bind(
            "space.create",
            "space.create",
            json!({ "ephemeral": true, "switch": true }),
            "New private Space",
            "spaces",
            "File",
            (Some("Cmd+Shift+N"), Some("Ctrl+Shift+N")),
        ),
        bind("tab.reopen", "tab.reopen", none(), "Reopen closed tab", "tabs", "File", (Some("Cmd+Shift+T"), Some("Ctrl+Shift+T"))),
        bind("tab.close", "tab.close", none(), "Close tab", "tabs", "File", (Some("Cmd+W"), Some("Ctrl+W"))),
        bind("window.close", "window.close", none(), "Close window", "window", "File", (Some("Cmd+Shift+W"), Some("Ctrl+Shift+W"))),
        bind("tab.save", "tab.save", none(), "Save page as PDF", "navigation", "File", (Some("Cmd+Shift+S"), Some("Ctrl+Shift+S"))),
        bind("tab.print", "tab.print", none(), "Print", "navigation", "File", (Some("Cmd+P"), Some("Ctrl+P"))),
        bind(
            "palette.open.current",
            "palette.open",
            json!({ "mode": "current" }),
            "Edit address",
            "palette",
            "Edit",
            (Some("Cmd+L"), Some("Ctrl+L")),
        ),
        bind("find.in.page", "find.in.page", none(), "Find in page", "find", "Edit", (Some("Cmd+F"), Some("Ctrl+F"))),
        bind("find.next", "find.next", none(), "Find next", "find", "Edit", (Some("Cmd+G"), Some("Ctrl+G"))),
        bind("find.previous", "find.previous", none(), "Find previous", "find", "Edit", (Some("Cmd+Shift+G"), Some("Ctrl+Shift+G"))),
        bind("tab.copy.url", "tab.copy.url", none(), "Copy link", "tabs", "Edit", (Some("Cmd+Shift+C"), Some("Ctrl+Shift+C"))),
        bind(
            "tab.copy.markdown",
            "tab.copy.markdown",
            none(),
            "Copy link as Markdown",
            "tabs",
            "Edit",
            (Some("Cmd+Shift+Opt+C"), Some("Ctrl+Shift+X")),
        ),
        bind(
            "sidebar.toggle",
            "sidebar.toggle",
            none(),
            "Show or hide sidebar",
            "window",
            "View",
            (Some("Cmd+Shift+B"), Some("Ctrl+Shift+B")),
        ),
        bind("sidebar.focus", "sidebar.focus", none(), "Focus sidebar", "window", "View", (Some("Cmd+Shift+E"), Some("Ctrl+Shift+E"))),
        bind("zoom.in", "zoom.in", none(), "Zoom in", "find", "View", (Some("Cmd+="), Some("Ctrl+="))),
        bind("zoom.out", "zoom.out", none(), "Zoom out", "find", "View", (Some("Cmd+-"), Some("Ctrl+-"))),
        bind("zoom.reset", "zoom.reset", none(), "Actual size", "find", "View", (Some("Cmd+0"), Some("Ctrl+0"))),
        bind(
            "history.nav.reload",
            "history.nav",
            json!({ "action": "reload", "wait": false }),
            "Reload",
            "navigation",
            "View",
            (Some("Cmd+R"), Some("Ctrl+R")),
        ),
        bind(
            "history.nav.hard_reload",
            "history.nav",
            json!({ "action": "hard_reload", "wait": false }),
            "Reload without cache",
            "navigation",
            "View",
            (Some("Cmd+Shift+R"), Some("Ctrl+Shift+R")),
        ),
        bind("tab.stop", "tab.stop", none(), "Stop loading", "navigation", "View", (Some("Cmd+."), Some("Esc"))),
        bind("tab.reader", "tab.reader", none(), "Reader view", "find", "View", (Some("Cmd+Opt+R"), Some("F9"))),
        bind("tab.translate", "tab.translate", none(), "Translate page", "find", "View", (Some("Cmd+Opt+L"), Some("Shift+F9"))),
        bind("tab.view.source", "tab.view.source", none(), "View source", "devtools", "View", (Some("Cmd+Opt+U"), Some("Ctrl+U"))),
        bind("devtools.open", "devtools.open", none(), "Developer tools", "devtools", "View", (Some("Cmd+Opt+I"), Some("Ctrl+Shift+I"))),
        bind("devtools.console", "devtools.console", none(), "Console", "devtools", "View", (Some("Cmd+Opt+J"), Some("Ctrl+Shift+J"))),
        bind("window.fullscreen", "window.fullscreen", none(), "Full screen", "navigation", "View", (Some("Cmd+Ctrl+F"), Some("F11"))),
        bind(
            "history.nav.back",
            "history.nav",
            json!({ "action": "back", "wait": false }),
            "Back",
            "navigation",
            "History",
            (Some("Cmd+["), Some("Alt+Left")),
        ),
        bind(
            "history.nav.forward",
            "history.nav",
            json!({ "action": "forward", "wait": false }),
            "Forward",
            "navigation",
            "History",
            (Some("Cmd+]"), Some("Alt+Right")),
        ),
        bind("history.show", "history.show", none(), "Show history", "navigation", "History", (Some("Cmd+Y"), Some("Ctrl+H"))),
        bind("downloads.show", "downloads.show", none(), "Show downloads", "navigation", "History", (Some("Cmd+Shift+J"), Some("Ctrl+J"))),
        bind("library.show", "library.show", none(), "Show library", "window", "History", (Some("Cmd+Shift+L"), Some("Ctrl+Shift+L"))),
        bind("reading.add", "reading.add", none(), "Add to reading list", "window", "History", (Some("Cmd+Shift+D"), Some("Ctrl+Shift+D"))),
        bind("reading.show", "reading.show", none(), "Show reading list", "window", "History", (None, None)),
        bind(
            "data.clear.show",
            "data.clear.show",
            none(),
            "Clear browsing data",
            "window",
            "History",
            (Some("Cmd+Shift+Backspace"), Some("Ctrl+Shift+Delete")),
        ),
        bind("tab.pin", "tab.pin", none(), "Pin or unpin tab", "tabs", "Tabs", (Some("Cmd+D"), Some("Ctrl+D"))),
        bind("tab.duplicate", "tab.duplicate", none(), "Duplicate tab", "tabs", "Tabs", (None, None)),
        bind("mute", "mute", none(), "Mute or unmute tab", "tabs", "Tabs", (Some("Cmd+Shift+M"), Some("Ctrl+Shift+M"))),
        bind("tab.reset", "tab.reset", none(), "Go back to pinned page", "navigation", "Tabs", (None, None)),
        bind("tab.next", "tab.next", none(), "Next tab", "tabs", "Tabs", (Some("Cmd+Opt+Down"), Some("Ctrl+Tab"))),
        bind("tab.previous", "tab.previous", none(), "Previous tab", "tabs", "Tabs", (Some("Cmd+Opt+Up"), Some("Ctrl+Shift+Tab"))),
        bind(
            "tab.move.up",
            "tab.move",
            json!({ "offset": -1 }),
            "Move tab up",
            "window",
            "Tabs",
            (Some("Cmd+Opt+Shift+Up"), Some("Ctrl+Shift+PageUp")),
        ),
        bind(
            "tab.move.down",
            "tab.move",
            json!({ "offset": 1 }),
            "Move tab down",
            "window",
            "Tabs",
            (Some("Cmd+Opt+Shift+Down"), Some("Ctrl+Shift+PageDown")),
        ),
        bind(
            "tab.move",
            "palette.open",
            json!({ "mode": "move" }),
            "Move tab to Space",
            "spaces",
            "Tabs",
            (Some("Cmd+Shift+O"), Some("Ctrl+Shift+O")),
        ),
        bind("today.clear", "today.clear", none(), "Clear Today", "tabs", "Tabs", (Some("Cmd+Shift+K"), Some("Ctrl+Shift+K"))),
        bind("tabs.sleep.others", "tabs.sleep.others", none(), "Sleep other tabs", "tabs", "Tabs", (None, None)),
    ];
    for index in 1..=9 {
        all.push(bind(
            &format!("tab.goto.{index}"),
            "tab.goto",
            json!({ "index": index }),
            &if index == 9 { "Go to last tab".to_owned() } else { format!("Go to tab {index}") },
            "tabs",
            "Tabs",
            (Some(&format!("Cmd+{index}")), Some(&format!("Ctrl+{index}"))),
        ));
    }
    all.extend([
        bind("space.next", "space.next", json!({}), "Next Space", "spaces", "Spaces", (Some("Cmd+Opt+Right"), Some("Alt+PageDown"))),
        bind(
            "space.previous",
            "space.previous",
            json!({}),
            "Previous Space",
            "spaces",
            "Spaces",
            (Some("Cmd+Opt+Left"), Some("Alt+PageUp")),
        ),
    ]);
    for index in 1..=9 {
        all.push(bind(
            &format!("space.switch.{index}"),
            "space.switch",
            json!({ "index": index }),
            &format!("Go to Space {index}"),
            "spaces",
            "Spaces",
            (Some(&format!("Ctrl+{index}")), Some(&format!("Alt+{index}"))),
        ));
    }
    all.extend([
        bind("split.add", "split.add", json!({}), "Add split pane", "split", "Split", (Some("Ctrl+Shift+="), Some("Ctrl+Shift+="))),
        bind(
            "split.remove",
            "split.remove",
            json!({}),
            "Remove focused pane",
            "split",
            "Split",
            (Some("Ctrl+Shift+-"), Some("Ctrl+Shift+-")),
        ),
        bind(
            "split.focus.next",
            "split.focus.next",
            json!({}),
            "Next pane",
            "split",
            "Split",
            (Some("Ctrl+Shift+]"), Some("Ctrl+Shift+]")),
        ),
        bind(
            "split.focus.previous",
            "split.focus.previous",
            json!({}),
            "Previous pane",
            "split",
            "Split",
            (Some("Ctrl+Shift+["), Some("Ctrl+Shift+[")),
        ),
        bind("peek.expand", "peek.expand", json!({}), "Open peek as tab", "split", "Split", (Some("Cmd+O"), Some("Ctrl+O"))),
        bind("peek.close", "peek.close", json!({}), "Close peek", "split", "Split", (Some("Esc"), Some("Esc"))),
        bind(
            "agents.show",
            "agents.show",
            json!({}),
            "Show agent activity",
            "agents",
            "Agents",
            (Some("Cmd+Shift+A"), Some("Ctrl+Shift+A")),
        ),
        bind(
            "agents.take.over",
            "agents.take.over",
            json!({}),
            "Take over agent tab",
            "agents",
            "Agents",
            (Some("Cmd+Shift+Return"), Some("Ctrl+Shift+Enter")),
        ),
        bind(
            "agents.pause",
            "agents.pause",
            json!({}),
            "Pause or resume agents",
            "agents",
            "Agents",
            (Some("Cmd+Shift+P"), Some("Ctrl+Shift+P")),
        ),
        bind(
            "agents.stop",
            "agents.stop",
            json!({ "all": true }),
            "Stop all agents",
            "agents",
            "Agents",
            (Some("Ctrl+Opt+Cmd+K"), Some("Ctrl+Shift+F12")),
        ),
        bind("settings.show", "settings.show", json!({}), "Settings", "window", "App", (Some("Cmd+,"), Some("Ctrl+,"))),
    ]);
    if on_linux() {
        all.push(bind("app.quit", "app.quit", json!({}), "Quit orbweave", "window", "App", (None, Some("Ctrl+Q"))));
    }
    all
}

pub fn on_mac() -> bool {
    cfg!(target_os = "macos")
}

fn on_linux() -> bool {
    cfg!(target_os = "linux")
}

pub fn default_chord(binding: &Binding) -> Option<&str> {
    if on_mac() { binding.mac.as_deref() } else { binding.other.as_deref() }
}

pub fn effective(browser: &Browser) -> Vec<Binding> {
    let mut all = defaults();
    all.retain(|binding| binding.command != "tab.translate" || super::translate::supported());
    for binding in &mut all {
        let chord = browser.settings.shortcut_for(&binding.key, default_chord(binding)).map(str::to_owned);
        if on_mac() {
            binding.mac = chord;
        } else {
            binding.other = chord;
        }
    }
    for (key, chord) in &browser.settings.general.shortcuts {
        if all.iter().any(|binding| &binding.key == key) {
            continue;
        }
        if let Some(spec) = browser.catalogue.registry.get(key) {
            let mut custom = bind(key, spec.id, json!({}), spec.title, "window", "Tabs", (None, None));
            if on_mac() {
                custom.mac = chord.clone();
            } else {
                custom.other = chord.clone();
            }
            all.push(custom);
        }
    }
    all
}

pub fn chord_of(binding: &Binding) -> Option<&str> {
    default_chord(binding)
}

const NAMED_KEYS: &[&str] = &["Enter", "Tab", "Space", "Backspace", "Escape", "Delete", "Home", "End", "PageUp", "PageDown"];

fn function_key(name: &str) -> bool {
    name.strip_prefix('F').and_then(|number| number.parse::<u8>().ok()).is_some_and(|number| (1..=12).contains(&number))
}

pub fn parse_chord(text: &str) -> Result<Shortcut, String> {
    let parts: Vec<&str> = if let Some(head) = text.strip_suffix("++") {
        let mut parts: Vec<&str> = head.split('+').collect();
        parts.push("+");
        parts
    } else {
        text.split('+').collect()
    };
    let Some((key, modifiers)) = parts.split_last() else {
        return Err("a shortcut needs a key".to_owned());
    };
    let mut parsed = Modifiers::default();
    for modifier in modifiers {
        match modifier.trim() {
            "Cmd" | "Command" | "Meta" => parsed.meta = true,
            "Mod" => {
                if on_mac() {
                    parsed.meta = true;
                } else {
                    parsed.control = true;
                }
            }
            "Ctrl" | "Control" => parsed.control = true,
            "Opt" | "Option" | "Alt" => parsed.alt = true,
            "Shift" => parsed.shift = true,
            other => return Err(format!("unknown modifier {other:?}; use Cmd, Ctrl, Opt, Alt or Shift")),
        }
    }
    let key = match key.trim() {
        "Up" => "ArrowUp".to_owned(),
        "Down" => "ArrowDown".to_owned(),
        "Left" => "ArrowLeft".to_owned(),
        "Right" => "ArrowRight".to_owned(),
        "Return" => "Enter".to_owned(),
        "Esc" => "Escape".to_owned(),
        single if single.chars().count() == 1 => single.to_ascii_lowercase(),
        named if NAMED_KEYS.contains(&named) || function_key(named) => named.to_owned(),
        other => return Err(format!("unknown key {other:?}")),
    };
    if !(parsed.meta || parsed.control || parsed.alt) && key.chars().count() == 1 {
        return Err("a shortcut for a letter or symbol needs Cmd, Ctrl or Opt".to_owned());
    }
    Ok(Shortcut { key, modifiers: parsed })
}

pub fn same_chord(a: &str, b: &str) -> bool {
    matches!((parse_chord(a), parse_chord(b)), (Ok(a), Ok(b)) if a == b)
}

fn runnable(browser: &Browser, binding: &Binding) -> bool {
    browser.catalogue.registry.get(&binding.command).is_some()
}

pub fn install_menus(browser: &mut Browser, app: &mut App) {
    build_menus(browser, app);
    let commands = json!({ "type": "commands", "commands": super::palette::commands_json(browser) });
    crate::browser::windows::post_all(browser, app, &commands);
}

fn standard_app_items() -> Vec<MenuEntry> {
    if on_linux() {
        return Vec::new();
    }
    vec![
        MenuEntry::Separator,
        MenuEntry::Standard(StandardItem::Hide),
        MenuEntry::Standard(StandardItem::HideOthers),
        MenuEntry::Standard(StandardItem::ShowAll),
        MenuEntry::Separator,
        MenuEntry::Standard(StandardItem::Quit),
    ]
}

fn standard_window_items() -> Vec<MenuEntry> {
    if on_linux() {
        return Vec::new();
    }
    vec![MenuEntry::Standard(StandardItem::Minimize), MenuEntry::Standard(StandardItem::Zoom)]
}

pub fn build_menus(browser: &mut Browser, app: &mut App) {
    let bindings: Vec<Binding> = effective(browser).into_iter().filter(|binding| runnable(browser, binding)).collect();
    let peek_open = browser.windows.list.iter().any(|window| window.peek.is_some());
    let closes_peek = bindings.iter().find(|binding| binding.key == "peek.close").and_then(chord_of);
    let item = |index: usize, binding: &Binding| -> MenuEntry {
        let shortcut = chord_of(binding).and_then(|chord| parse_chord(chord).ok());
        let enabled = if binding.key == "peek.close" { peek_open } else { !peek_open || chord_of(binding) != closes_peek };
        MenuEntry::Item(MenuItem { id: MENU_BASE + index as u32, title: binding.title.clone(), shortcut, enabled })
    };
    let section = |menu: &str| -> Vec<MenuEntry> {
        bindings.iter().enumerate().filter(|(_, binding)| binding.menu == menu).map(|(index, binding)| item(index, binding)).collect()
    };
    let mut app_menu = section("App");
    app_menu.extend(standard_app_items());
    let mut edit = vec![
        MenuEntry::Standard(StandardItem::Undo),
        MenuEntry::Standard(StandardItem::Redo),
        MenuEntry::Separator,
        MenuEntry::Standard(StandardItem::Cut),
        MenuEntry::Standard(StandardItem::Copy),
        MenuEntry::Standard(StandardItem::Paste),
        MenuEntry::Standard(StandardItem::PasteAndMatchStyle),
        MenuEntry::Standard(StandardItem::SelectAll),
        MenuEntry::Separator,
    ];
    edit.extend(section("Edit"));
    let mut window = standard_window_items();
    window.push(MenuEntry::Separator);
    window.extend(section("Window"));
    let menus = vec![
        Menu { title: "orbweave".into(), items: app_menu },
        Menu { title: "File".into(), items: section("File") },
        Menu { title: "Edit".into(), items: edit },
        Menu { title: "View".into(), items: section("View") },
        Menu { title: "History".into(), items: section("History") },
        Menu { title: "Tabs".into(), items: section("Tabs") },
        Menu { title: "Spaces".into(), items: section("Spaces") },
        Menu { title: "Split".into(), items: section("Split") },
        Menu { title: "Agents".into(), items: section("Agents") },
        Menu { title: "Window".into(), items: window },
    ]
    .into_iter()
    .filter(|menu| !menu.items.is_empty())
    .collect();
    browser.browse.bindings = bindings;
    app.set_menu(menus);
}

pub fn run_menu(browser: &mut Browser, app: &mut App, id: u32) {
    let Some(binding) = id.checked_sub(MENU_BASE).and_then(|index| browser.browse.bindings.get(index as usize)).cloned() else {
        return;
    };
    run_binding(browser, app, &binding, Caller::Human(Surface::Menu));
}

fn current_tab(browser: &Browser) -> Option<String> {
    super::util::current_tab(browser, &Caller::Human(Surface::Shortcut))
}

pub fn run_binding(browser: &mut Browser, app: &mut App, binding: &Binding, caller: Caller) {
    let mut command = binding.command.clone();
    let mut args = binding.args.clone();
    let current = current_tab(browser);
    match binding.key.as_str() {
        "tab.pin" => {
            if current.as_deref().is_some_and(|tab| browser.state.find_tab(tab).is_some_and(|(space, _)| space.is_pinned(tab))) {
                command = "tab.unpin".to_owned();
            }
        }
        "peek.close" if browser.windows.list.iter().all(|window| window.peek.is_none()) => return,
        "find.in.page" => {
            let window = super::util::caller_window(browser, &caller);
            super::window::post(browser, app, window, &json!({ "type": "find", "tab": current }));
            if let Some(window) = window.and_then(|id| browser.windows.by_id(id)).map(|entry| (entry.id, entry.chrome)) {
                app.focus_window(window.0);
                app.focus_webview(window.1);
            }
            return;
        }
        key if key.starts_with("space.switch.") => {
            let index = args.get("index").and_then(Value::as_u64).unwrap_or(1) as usize;
            let Some(space) = browser.state.spaces.get(index.saturating_sub(1)).map(|space| space.id.clone()) else {
                return;
            };
            args = json!({ "space": space });
        }
        "split.add" => {
            let Some(tab) = current else {
                return;
            };
            let url = crate::browser::windows::initial_url(browser);
            let space = super::util::space_of(browser, &tab);
            let request = OpenTab { url, space, background: false, owner: None, section: Some(Section::Today) };
            let Ok(new_tab) = browser.open_tab_hidden(app, request) else {
                return;
            };
            match browser.state.find_tab(&tab).and_then(|(space, _)| space.split_of(&tab).map(|split| split.id.clone())) {
                Some(split) => args = json!({ "split": split, "tab": new_tab }),
                None => {
                    command = "split.create".to_owned();
                    args = json!({ "tabs": [tab, new_tab] });
                }
            }
        }
        "split.remove" => {
            let Some(tab) = current else {
                return;
            };
            let Some(split) = browser.state.find_tab(&tab).and_then(|(space, _)| space.split_of(&tab).map(|split| split.id.clone())) else {
                return;
            };
            args = json!({ "split": split, "tab": tab });
        }
        _ => {}
    }
    let proxy = browser.proxy();
    let title = binding.title.clone();
    let opens_page = OPENS_A_PAGE.contains(&command.as_str());
    let responder = Responder::new(move |outcome| match outcome {
        Err(failure) => {
            let line = failure.line();
            proxy.send(Box::new(move |app| {
                crate::browser::with(app, move |browser, app| super::window::toast(browser, app, &format!("{title}: {line}")));
            }));
        }
        Ok(_) if opens_page => proxy.send(Box::new(|app| {
            crate::browser::with(app, |browser, app| {
                super::window::post(browser, app, None, &json!({ "type": "focus", "target": "page" }))
            });
        })),
        Ok(_) => {}
    });
    let opens_split = command == "split.create";
    dispatch(app, browser, caller.clone(), &command, args, responder);
    if opens_split {
        dispatch(app, browser, caller, "split.focus.next", json!({}), Responder::new(|_| {}));
    }
}

pub fn binding_json(binding: &Binding) -> Value {
    json!({
        "key": binding.key,
        "command": binding.command,
        "title": binding.title,
        "group": binding.group,
        "shortcut": chord_of(binding),
        "default": if on_mac() { defaults().into_iter().find(|d| d.key == binding.key).and_then(|d| d.mac) } else { defaults().into_iter().find(|d| d.key == binding.key).and_then(|d| d.other) },
    })
}

pub fn commands() -> Vec<Command> {
    vec![list(), set(), unset(), reset()]
}

fn binding_shape() -> Shape {
    Shape::object(vec![
        Field::required("key", "Binding name, usually the command id", Shape::string()),
        Field::required("command", "Command it runs", Shape::string()),
        Field::required("title", "What it does", Shape::string()),
        Field::required("group", "Area such as tabs or navigation", Shape::string()),
        Field::optional("shortcut", "Keys, such as Cmd+Shift+T; empty when unbound", Shape::string()),
        Field::optional("default", "Default keys", Shape::string()),
    ])
}

fn binding_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let keys = if field("shortcut").is_empty() { "unbound" } else { field("shortcut") };
    format!("{:<20} {:<24} {}", keys, field("key"), field("title"))
}

fn list() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("group", "Only this area", Shape::one_of(GROUPS))],
        output: Shape::object(vec![Field::required("shortcuts", "Key bindings", Shape::array(binding_shape()))]),
        examples: &[
            ex!("List shortcuts", "{}", "shortcuts list"),
            ex!("List tab shortcuts", r#"{"group":"tabs"}"#, "shortcuts list --group tabs"),
        ],
        ..spec(
            "shortcuts.list",
            &["shortcuts", "list"],
            "shortcuts",
            "List shortcuts",
            "List keyboard shortcuts and the commands they run",
            "Use to find or explain a shortcut",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let group = text(&args, "group");
        let shortcuts: Vec<Value> =
            effective(ctx.browser).iter().filter(|binding| group.is_none_or(|group| binding.group == group)).map(binding_json).collect();
        responder.ok(json!({ "shortcuts": shortcuts }));
    })
    .with_text(|value| {
        value
            .get("shortcuts")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(binding_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

fn known_key(ctx: &Ctx<'_>, key: &str) -> bool {
    defaults().iter().any(|binding| binding.key == key) || ctx.browser.catalogue.registry.get(key).is_some()
}

fn answer(ctx: &mut Ctx<'_>, responder: Responder, key: &str, conflicts: Vec<String>) {
    ctx.browser.changed();
    install_menus(ctx.browser, ctx.app);
    match effective(ctx.browser).iter().find(|binding| binding.key == key) {
        Some(binding) => {
            let mut value = binding_json(binding);
            value["conflicts"] = json!(conflicts);
            responder.ok(value);
        }
        None => {
            responder.ok(json!({ "key": key, "command": key, "title": key, "group": "window", "shortcut": null, "conflicts": conflicts }))
        }
    }
}

fn set() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["key", "shortcut"],
        params: vec![
            Field::required("key", "Binding name or command id, such as tab.reset", Shape::string()),
            Field::required("shortcut", "Keys such as Cmd+Shift+H", Shape::text(1, 40)),
        ],
        output: Shape::object(vec![
            Field::required("key", "Binding name", Shape::string()),
            Field::optional("shortcut", "Keys now bound", Shape::string()),
            Field::required("conflicts", "Other bindings that used the same keys and were unbound", Shape::array(Shape::string())),
        ]),
        examples: &[ex!("Bind reset tab", r#"{"key":"tab.reset","shortcut":"Cmd+Shift+H"}"#, "shortcuts set tab.reset Cmd+Shift+H")],
        ..spec(
            "shortcuts.set",
            &["shortcuts", "set"],
            "shortcuts",
            "Set shortcut",
            "Bind keys to a command, unbinding any other command that used them",
            "Use when the user wants a different or a new shortcut",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let key = text(&args, "key").unwrap_or_default().to_owned();
        let chord = text(&args, "shortcut").unwrap_or_default().to_owned();
        if !known_key(ctx, &key) {
            return responder.fail(CommandError::not_found(format!("no command or binding {key}")).with_hint("shortcuts_list"));
        }
        if let Err(message) = parse_chord(&chord) {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, message).with_hint("write keys like Cmd+Shift+H"));
        }
        let conflicts: Vec<String> = effective(ctx.browser)
            .iter()
            .filter(|binding| binding.key != key && chord_of(binding).is_some_and(|other| same_chord(other, &chord)))
            .map(|binding| binding.key.clone())
            .collect();
        let shortcuts = &mut ctx.browser.settings.general.shortcuts;
        for other in &conflicts {
            shortcuts.insert(other.clone(), None);
        }
        shortcuts.insert(key.clone(), Some(chord));
        answer(ctx, responder, &key, conflicts);
    })
    .with_text(binding_text)
}

fn unset() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["key"],
        params: vec![Field::required("key", "Binding name or command id, such as mute", Shape::string())],
        output: binding_shape(),
        examples: &[ex!("Remove a shortcut", r#"{"key":"mute"}"#, "shortcuts unset mute")],
        ..spec(
            "shortcuts.unset",
            &["shortcuts", "unset"],
            "shortcuts",
            "Remove shortcut",
            "Remove the keys bound to a command",
            "Use to free keys for a web page or another command",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let key = text(&args, "key").unwrap_or_default().to_owned();
        if !known_key(ctx, &key) {
            return responder.fail(CommandError::not_found(format!("no command or binding {key}")).with_hint("shortcuts_list"));
        }
        ctx.browser.settings.general.shortcuts.insert(key.clone(), None);
        answer(ctx, responder, &key, Vec::new());
    })
    .with_text(binding_text)
}

fn reset() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["key"],
        params: vec![
            Field::optional("key", "Binding to restore to its default keys", Shape::string()),
            Field::optional("all", "Restore every default shortcut", Shape::Bool),
        ],
        output: Shape::object(vec![Field::required("reset", "Bindings restored to their defaults", Shape::array(Shape::string()))]),
        examples: &[
            ex!("Restore every default", r#"{"all":true}"#, "shortcuts reset --all"),
            ex!("Restore one shortcut", r#"{"key":"mute"}"#, "shortcuts reset mute"),
        ],
        ..spec(
            "shortcuts.reset",
            &["shortcuts", "reset"],
            "shortcuts",
            "Reset shortcuts",
            "Go back to the default keys for one binding or all of them",
            "Use to undo shortcut changes",
            Permission::Admin,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let shortcuts = &mut ctx.browser.settings.general.shortcuts;
        let reset: Vec<String> = match (text(&args, "key"), flag(&args, "all")) {
            (_, Some(true)) => std::mem::take(shortcuts).into_keys().collect(),
            (Some(key), _) => shortcuts.remove(key).map(|_| vec![key.to_owned()]).unwrap_or_default(),
            (None, _) => return responder.fail(CommandError::not_found("name a binding or pass --all").with_hint("shortcuts reset --all")),
        };
        ctx.browser.changed();
        install_menus(ctx.browser, ctx.app);
        responder.ok(json!({ "reset": reset }));
    })
    .with_text(|value| format!("reset {}", value.get("reset").and_then(Value::as_array).map_or(0, Vec::len)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_parse_into_platform_shortcuts() {
        let shortcut = parse_chord("Cmd+Shift+T").unwrap();
        assert_eq!(shortcut.key, "t");
        assert!(shortcut.modifiers.meta && shortcut.modifiers.shift && !shortcut.modifiers.control);
        assert_eq!(parse_chord("Cmd+Opt+Down").unwrap().key, "ArrowDown");
        assert_eq!(parse_chord("Ctrl+Shift+=").unwrap().key, "=");
        assert_eq!(parse_chord("F11").unwrap().key, "F11");
        assert_eq!(parse_chord("Esc").unwrap().key, "Escape");
        assert!(parse_chord("Hyper+T").is_err());
        assert!(parse_chord("T").is_err());
        assert!(same_chord("Cmd+Shift+H", "Shift+Cmd+H"));
    }

    #[test]
    fn default_bindings_have_unique_keys_and_chords() {
        let all = defaults();
        let mut keys = std::collections::HashSet::new();
        for binding in &all {
            assert!(keys.insert(binding.key.clone()), "duplicate key {}", binding.key);
            for chord in [&binding.mac, &binding.other].into_iter().flatten() {
                assert!(parse_chord(chord).is_ok(), "{chord}");
            }
        }
        let contextual = |chord: &str| chord == "Esc";
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                if a.other.as_deref().is_some_and(contextual) || a.mac.as_deref().is_some_and(contextual) {
                    continue;
                }
                if let (Some(x), Some(y)) = (&a.mac, &b.mac) {
                    assert!(!same_chord(x, y), "{} and {} share {x}", a.key, b.key);
                }
                if let (Some(x), Some(y)) = (&a.other, &b.other) {
                    assert!(!same_chord(x, y), "{} and {} share {x}", a.key, b.key);
                }
            }
        }
    }

    #[test]
    fn default_keys_leave_out_what_sites_layouts_and_desktops_need() {
        let sites = ["S", "B", "I", "K", "M", "A", "C", "V", "X", "Z"];
        for binding in defaults() {
            for (chord, primary) in [(&binding.mac, "Cmd"), (&binding.other, "Ctrl")] {
                let taken = |key: &&str| chord.as_deref().is_some_and(|chord| same_chord(chord, &format!("{primary}+{key}")));
                assert!(!sites.iter().any(taken), "{} takes {chord:?} from sites", binding.key);
            }
            let Some(chord) = &binding.other else { continue };
            let keys = parse_chord(chord).unwrap();
            assert!(
                !(keys.modifiers.control && keys.modifiers.alt),
                "{}: {chord} is AltGr, which types letters, or switches workspaces",
                binding.key
            );
        }
    }

    #[test]
    fn every_key_that_works_is_in_the_overview() {
        let quits = defaults().into_iter().find(|binding| binding.key == "app.quit").and_then(|binding| binding.other);
        assert_eq!(quits.as_deref(), cfg!(target_os = "linux").then_some("Ctrl+Q"));
        let page = include_str!("../../../../../site/pages/docs/shortcuts.html");
        for binding in defaults() {
            for chord in [&binding.mac, &binding.other].into_iter().flatten() {
                let ranged = ["tab.goto.", "space.switch."].iter().any(|range| binding.key.starts_with(range));
                assert!(ranged || page.contains(&format!("<kbd>{chord}</kbd>")), "{}: {chord} is not in the docs", binding.key);
            }
        }
        assert!(!(cfg!(target_os = "linux") && standard_window_items().contains(&MenuEntry::Standard(StandardItem::Minimize))));
    }

    #[test]
    fn every_default_binding_runs_with_arguments_its_command_accepts() {
        let catalogue = crate::catalogue::Catalogue::load();
        let resolved_first = |key: &str| key.starts_with("space.switch.") || key == "find.in.page";
        for binding in defaults().into_iter().filter(|binding| !resolved_first(&binding.key)) {
            let spec = catalogue.registry.get(&binding.command).unwrap_or_else(|| panic!("{} runs an unknown command", binding.key));
            if let Err(error) = spec.validate_args(binding.args.clone()) {
                panic!("{} cannot run: {error}", binding.key);
            }
        }
    }

    #[test]
    fn every_group_is_listed() {
        for binding in defaults() {
            assert!(GROUPS.contains(&binding.group), "{}", binding.group);
        }
    }
}
