macro_rules! ex {
    ($summary:expr, $args:expr, $cli:expr) => {
        orbweave_registry::Example { summary: $summary, args: $args, cli: $cli }
    };
}

pub mod bookmarks;
pub mod context;
pub mod downloads;
pub mod engines;
pub mod find;
pub mod history;
pub mod lifecycle;
pub mod navigation;
pub mod palette;
pub mod prompts;
pub mod reader;
pub mod reading;
pub mod shortcuts;
pub mod site_ask;
pub mod split;
pub mod tabs;
pub mod tasks;
pub mod translate;
pub mod util;
pub mod window;
pub mod zoom;

use orbweave_platform::slices::BrowseEvent;
use orbweave_platform::{App, DialogKind, Event, WebViewId, World};
use orbweave_registry::Group;

use crate::browser::Browser;
use crate::command::Command;

#[derive(Default)]
pub struct State {
    pub history: history::Ledger,
    pub downloads: downloads::Downloads,
    pub prompts: prompts::Prompts,
    pub find: find::Finds,
    pub lifecycle: lifecycle::Lifecycle,
    pub bindings: Vec<shortcuts::Binding>,
    pub context: context::Open,
    pub translations: translate::Translations,
    pub openers: std::collections::HashMap<String, String>,
    pub opened_from: std::collections::HashMap<String, String>,
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "window", title: "Windows and chrome", summary: "Windows, the sidebar, the command bar and settings" },
        Group { name: "split", title: "Split view and peek", summary: "Show tabs side by side or in a floating peek" },
        Group { name: "lifecycle", title: "Sleep and archive", summary: "Sleep, wake, archive and restore tabs" },
        Group {
            name: "library",
            title: "History, downloads and reading list",
            summary: "Search history, manage downloads and save pages for later",
        },
        Group { name: "bookmarks", title: "Favorites and folders", summary: "Favorites, sidebar folders and agent task groups" },
        Group { name: "engines", title: "Search engines and Boosts", summary: "Search keywords and per-site tweaks" },
        Group {
            name: "view",
            title: "Find, zoom, reader and translation",
            summary: "Find in page, page zoom, the reader view and page translation",
        },
        Group { name: "shortcuts", title: "Keyboard shortcuts", summary: "List and change keyboard shortcuts" },
    ]
}

pub fn commands() -> Vec<Command> {
    let mut all = Vec::new();
    all.extend(tabs::commands());
    all.extend(lifecycle::commands());
    all.extend(navigation::commands());
    all.extend(zoom::commands());
    all.extend(find::commands());
    all.extend(reader::commands());
    all.extend(translate::commands());
    all.extend(history::commands());
    all.extend(reading::commands());
    all.extend(bookmarks::commands());
    all.extend(engines::commands());
    all.extend(window::commands());
    all.extend(tasks::commands());
    all.extend(split::commands());
    all.extend(shortcuts::commands());
    all.extend(prompts::commands());
    all.extend(downloads::commands());
    all
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    let dropped = browser.state.drop_transient();
    if !dropped.is_empty() {
        browser.changed();
    }
    lifecycle::load_sessions(browser);
    lifecycle::archive_unrestored(browser, app);
    let path = browser.persist.dir().join(orbweave_core::history::HISTORY_FILE);
    browser.browse.history = history::Ledger::open(path);
    downloads::load(browser);
    shortcuts::install_menus(browser, app);
    if crate::bench::tab_sleep_after_s().is_none() {
        app.watch_memory_pressure();
    }
}

pub fn on_quit(browser: &mut Browser) {
    if !browser.settings.privacy.clear_history_on_exit {
        return;
    }
    super::env::bounce::before_history_clears(browser, None);
    browser.browse.downloads.clear_finished();
    browser.state.closed.clear();
    browser.persist.clear_copies();
    if let Err(error) = browser.browse.history.get_mut().clear(None, None, None) {
        eprintln!("orbweave: cannot clear history: {error}");
    }
}

pub fn on_event(browser: &mut Browser, app: &mut App, event: &Event) {
    match event {
        Event::MenuCommand(id) => {
            if !context::run(browser, app, *id) {
                shortcuts::run_menu(browser, app, *id);
            }
        }
        Event::WindowFocusChanged { window, focused } => {
            if *focused {
                browser.windows.focused = Some(*window);
                crate::browser::windows::follow(browser, *window);
            } else if browser.windows.focused == Some(*window) {
                browser.windows.focused = None;
            }
            browser.windows.mark_dirty();
        }
        Event::NavigationCommitted { webview, .. } => {
            if let Some(tab) = browser.tabs.tab_of(*webview).map(str::to_owned) {
                browser.browse.openers.remove(&tab);
                translate::forget(browser, &tab);
                prompts::forget_page(browser, &tab);
            }
        }
        Event::AudioChanged { webview, playing } => lifecycle::audio(browser, *webview, *playing),
        Event::NewWindowRequested { webview, url, user_gesture, behind } => {
            window::popup(browser, app, *webview, url, *user_gesture, *behind)
        }
        Event::DownloadStarted { .. } | Event::DownloadProgress { .. } | Event::DownloadFinished { .. } => {
            downloads::observe(browser, app, event);
        }
        _ => {}
    }
}

const STEP_INTO: &str = include_str!("js/step_into.js");

pub fn on_platform(browser: &mut Browser, app: &mut App, event: BrowseEvent) {
    match event {
        BrowseEvent::MemoryPressure(pressure) => lifecycle::relieve(browser, app, pressure),
        BrowseEvent::PageFocused(webview) => split::page_focused(browser, app, webview),
        BrowseEvent::SteppedInto { webview, backwards } => {
            if browser.windows.list.iter().any(|window| window.chrome == webview) {
                let target = if backwards { "last" } else { "first" };
                app.post_to_chrome(webview, &serde_json::json!({ "type": "focus", "target": target }).to_string());
            } else {
                app.eval(webview, World::Agent, &format!("const backwards = {backwards};\n{STEP_INTO}"), Box::new(|_, _| {}));
            }
        }
        BrowseEvent::SaveRequested(request) => downloads::choose_destination(browser, app, request),
        BrowseEvent::SaveChosen { id, path } => downloads::chosen(browser, id, path),
    }
}

pub fn loaded(browser: &mut Browser, app: &mut App, tab: &str) {
    history::record(browser, tab);
    zoom::apply_saved(browser, app, tab);
    lifecycle::remember_color(browser, app, tab);
    find::count_again(browser, app, tab);
    if let Some(webview) = browser.tabs.webview(tab) {
        let id = tab.to_owned();
        app.eval(
            webview,
            World::Agent,
            "const link = document.querySelector('link[rel~=\"icon\"]'); return link ? link.href : (location.protocol.startsWith('http') ? location.origin + '/favicon.ico' : '');",
            Box::new(move |app, icon| {
                crate::browser::with(app, move |browser, _app| {
                    if let Ok(icon) = icon
                        && let Some(entry) = browser.state.find_tab_mut(&id)
                    {
                        let icon = icon.trim().to_owned();
                        let next = (!icon.is_empty() && icon != "null" && icon.len() <= util::MAX_ICON).then_some(icon);
                        if entry.favicon != next {
                            entry.favicon = next;
                            browser.changed();
                        }
                    }
                });
            }),
        );
    }
}

pub fn on_permission(browser: &mut Browser, app: &mut App, webview: WebViewId, origin: &str, kind: &str, reply: Box<dyn FnOnce(bool)>) {
    site_ask::permission(browser, app, webview, origin, kind, reply);
}

pub fn on_dialog(
    browser: &mut Browser,
    app: &mut App,
    webview: WebViewId,
    kind: DialogKind,
    message: &str,
    default: Option<String>,
    reply: Box<dyn FnOnce(Option<String>)>,
) {
    prompts::dialog(browser, app, webview, kind, message, default, reply);
}

pub fn on_file_chooser(
    browser: &mut Browser,
    app: &mut App,
    webview: WebViewId,
    multiple: bool,
    reply: Box<dyn FnOnce(Vec<std::path::PathBuf>)>,
) {
    prompts::file_chooser(browser, app, webview, multiple, reply);
}
