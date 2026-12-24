pub mod audit;
pub mod policy;

use orbweave_platform::slices::SurfacesEvent;
use orbweave_platform::{App, Event};
use orbweave_registry::Group;

use crate::browser::Browser;
use crate::command::Command;
use crate::server;

#[derive(Default)]
pub struct State {
    pub server: Option<server::Handle>,
    pub audit: audit::Log,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State").field("server", &self.server.is_some()).field("audit", &self.audit).finish()
    }
}

pub fn groups() -> Vec<Group> {
    Vec::new()
}

pub fn commands() -> Vec<Command> {
    Vec::new()
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    browser.surfaces.server = server::start(browser, app);
}

pub fn on_quit(browser: &mut Browser, _app: &mut App) {
    server::stop(browser);
}

pub fn on_event(_browser: &mut Browser, _app: &mut App, _event: &Event) {}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: SurfacesEvent) {
    match event {}
}
