use orbweave_platform::slices::DataEvent;
use orbweave_platform::{App, Event};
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

pub fn on_start(_browser: &mut Browser, _app: &mut App) {}

pub fn on_event(_browser: &mut Browser, _app: &mut App, _event: &Event) {}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: DataEvent) {
    match event {}
}
