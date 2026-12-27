pub mod backup;
pub mod choose;
pub mod clear;
pub mod default_browser;
pub mod import;
pub mod import_page;
pub mod jobs;
pub mod schedule;
pub mod settings;
pub mod site;
pub mod spaces;
pub mod sync;
pub mod update;

use orbweave_platform::slices::DataEvent;
use orbweave_platform::{App, Event};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Group, Permission, Shape, Surfaces};
use serde_json::Value;

use crate::browser::Browser;
use crate::command::Command;
use crate::error::Failure;

#[derive(Default)]
pub struct State {
    pub choosing: bool,
    pub jobs: jobs::Jobs,
    pub schedules: schedule::Timers,
    pub sync: sync::Sync,
    pub update: update::Wiring,
}

pub struct Spec {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub when_to_use: &'static str,
    pub group: &'static str,
    pub cli: &'static [&'static str],
    pub positionals: &'static [&'static str],
    pub params: Vec<Field>,
    pub output: Shape,
    pub permission: Permission,
    pub effects: Effects,
    pub examples: &'static [Example],
}

impl Spec {
    pub fn build(self) -> CommandSpec {
        CommandSpec {
            id: self.id,
            title: self.title,
            summary: self.summary,
            when_to_use: self.when_to_use,
            group: self.group,
            cli: self.cli,
            positionals: self.positionals,
            params: self.params,
            output: self.output,
            permission: self.permission,
            effects: self.effects,
            surfaces: Surfaces::ALL,
            shortcut: None,
            examples: self.examples,
        }
    }
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: "space", title: "Spaces", summary: "Create, switch, theme, reorder and delete Spaces" },
        Group { name: "spaces", title: "Space lists", summary: "List the Spaces and their agent access" },
        Group { name: "settings", title: "Settings", summary: "Read, change and reset browser settings" },
        Group { name: "site", title: "Site data", summary: "Per-site permissions and website data in a Space" },
        Group { name: "data", title: "Browsing data", summary: "Clear history, cookies, storage and cache of a Space" },
        Group { name: "import", title: "Import", summary: "Bring bookmarks and Spaces from other browsers" },
        Group { name: "backup", title: "Backups", summary: "Encrypted backups to folders, cloud drives and GitHub" },
        Group { name: "default", title: "Default browser", summary: "Open links and files from other apps in orbweave" },
        orbweave_update::commands::GROUP,
    ]
}

pub fn commands() -> Vec<Command> {
    let mut all = Vec::new();
    all.extend(spaces::commands());
    all.extend(settings::commands());
    all.extend(choose::commands());
    all.extend(site::commands());
    all.extend(clear::commands());
    all.extend(import::commands());
    all.extend(import_page::commands());
    all.extend(backup::commands());
    all.extend(schedule::commands());
    all.extend(sync::commands());
    all.extend(update::commands());
    all.extend(default_browser::commands());
    all
}

pub fn on_start(browser: &mut Browser, app: &mut App) {
    settings::apply_color_mode(browser, app);
    if crate::bench::enabled() {
        return;
    }
    backup::on_start(browser);
    schedule::on_start(browser, app);
    sync::on_start(browser, app);
    update::on_start(browser, app);
    default_browser::on_start(browser);
}

pub fn on_event(browser: &mut Browser, _app: &mut App, _event: &Event) {
    update::refresh_busy(browser);
}

pub fn on_platform(_browser: &mut Browser, _app: &mut App, event: DataEvent) {
    match event {}
}

pub fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

pub fn flag(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .flat_map(|item| item.split(','))
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn invalid(message: impl Into<String>) -> Failure {
    Failure::Usage(message.into())
}

pub fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn list_arguments_accept_commas_and_repeats() {
        let args = json!({ "types": ["cookies,storage", " cache ", ""] });
        assert_eq!(list(&args, "types"), vec!["cookies", "storage", "cache"]);
        assert!(list(&json!({}), "types").is_empty());
    }

    #[test]
    fn text_arguments_ignore_empty_strings() {
        let args = json!({ "space": "", "name": "Work" });
        assert_eq!(text(&args, "space"), None);
        assert_eq!(text(&args, "name"), Some("Work"));
        assert_eq!(flag(&json!({ "dryRun": true }), "dryRun"), Some(true));
    }

    #[test]
    fn every_data_command_uses_a_registered_group() {
        let names: Vec<&str> = groups().iter().map(|group| group.name).collect();
        for command in commands() {
            assert!(names.contains(&command.spec.group), "{} uses group {}", command.spec.id, command.spec.group);
        }
    }
}
