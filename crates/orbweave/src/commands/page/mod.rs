pub mod tabs;

use orbweave_platform::slices::PageEvent;
use orbweave_platform::{App, DialogKind, Event, UserScript, WebViewId, World};
use orbweave_registry::Group;

use crate::browser::Browser;
use crate::command::Command;

pub const AGENT_CHANNEL: &str = "agent";

#[derive(Debug, Default)]
pub struct State {}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "tab", title: "Tabs", summary: "Open, list and close tabs" },
        Group { name: "tabs", title: "Tab lists", summary: "List the tabs an agent or the user can see" },
    ]
}

pub fn commands() -> Vec<Command> {
    vec![tabs::tab_open(), tabs::tabs_list()]
}

pub fn user_scripts(_browser: &Browser, _tab: &str) -> Vec<UserScript> {
    vec![UserScript { source: orbweave_engine::agent_script(AGENT_CHANNEL), world: World::Agent, all_frames: true }]
}

pub fn on_start(_browser: &mut Browser, _app: &mut App) {}

pub fn on_event(_browser: &mut Browser, _app: &mut App, _event: &Event) {}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: PageEvent) {
    match event {}
}

pub fn on_permission(
    _browser: &mut Browser,
    _app: &mut App,
    _webview: WebViewId,
    _origin: &str,
    _kind: &str,
    reply: Box<dyn FnOnce(bool)>,
) {
    reply(false);
}

pub fn on_dialog(
    _browser: &mut Browser,
    _app: &mut App,
    _webview: WebViewId,
    kind: DialogKind,
    _message: &str,
    default: Option<String>,
    reply: Box<dyn FnOnce(Option<String>)>,
) {
    match kind {
        DialogKind::Alert | DialogKind::BeforeUnload => reply(Some(String::new())),
        DialogKind::Confirm => reply(None),
        DialogKind::Prompt => reply(default),
    }
}

pub fn on_file_chooser(
    _browser: &mut Browser,
    _app: &mut App,
    _webview: WebViewId,
    _multiple: bool,
    reply: Box<dyn FnOnce(Vec<std::path::PathBuf>)>,
) {
    reply(Vec::new());
}
