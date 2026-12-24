use orbweave_platform::slices::BrowseEvent;
use orbweave_platform::{App, DialogKind, Event, Menu, MenuEntry, StandardItem, WebViewId};
use orbweave_registry::Group;

use crate::browser::Browser;
use crate::command::Command;

#[derive(Debug, Default)]
pub struct State {}

pub fn groups() -> Vec<Group> {
    Vec::new()
}

pub fn commands() -> Vec<Command> {
    Vec::new()
}

pub fn menus() -> Vec<Menu> {
    let item = MenuEntry::Standard;
    vec![
        Menu {
            title: "orbweave".into(),
            items: vec![
                item(StandardItem::Hide),
                item(StandardItem::HideOthers),
                item(StandardItem::ShowAll),
                MenuEntry::Separator,
                item(StandardItem::Quit),
            ],
        },
        Menu {
            title: "Edit".into(),
            items: vec![
                item(StandardItem::Undo),
                item(StandardItem::Redo),
                MenuEntry::Separator,
                item(StandardItem::Cut),
                item(StandardItem::Copy),
                item(StandardItem::Paste),
                item(StandardItem::PasteAndMatchStyle),
                item(StandardItem::SelectAll),
            ],
        },
        Menu {
            title: "Window".into(),
            items: vec![item(StandardItem::Minimize), item(StandardItem::Zoom), item(StandardItem::Fullscreen)],
        },
    ]
}

pub fn on_start(_browser: &mut Browser, app: &mut App) {
    app.set_menu(menus());
}

pub fn on_event(_browser: &mut Browser, _app: &mut App, _event: &Event) {}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: BrowseEvent) {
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
    _kind: DialogKind,
    _message: &str,
    _default: Option<String>,
    reply: Box<dyn FnOnce(Option<String>)>,
) {
    reply(None);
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
