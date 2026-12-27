use orbweave_registry::{CommandSpec, Effects, Example, Field, Group, Permission, Registry, RegistryError, Shape, Surfaces};
use serde_json::{Value, json};

use crate::manifest::{Channel, Target};
use crate::service::{Call, Updater};
use crate::state::Phase;

pub const GROUP: Group = Group { name: "update", title: "Updates", summary: "Check for, download and apply orbweave updates" };
pub const EVENT: &str = "update.changed";

pub const STATUS: &str = "update.status";
pub const CHECK: &str = "update.check";
pub const DOWNLOAD: &str = "update.download";
pub const APPLY: &str = "update.apply";
pub const ROLLBACK: &str = "update.rollback";
pub const SETTINGS_GET: &str = "update.settings.get";
pub const SETTINGS_SET: &str = "update.settings.set";

pub const IDS: [&str; 7] = [STATUS, CHECK, DOWNLOAD, APPLY, ROLLBACK, SETTINGS_GET, SETTINGS_SET];

fn nullable(name: &'static str, description: &'static str) -> Field {
    Field::required(name, description, Shape::Any)
}

pub fn status_shape() -> Shape {
    Shape::object(vec![
        Field::required(
            "state",
            "Where the updater is: idle, checking, up_to_date, available, downloading, verifying, ready, applying or error",
            Shape::one_of(Phase::NAMES),
        ),
        Field::required(
            "current",
            "The running build",
            Shape::object(vec![
                Field::required("version", "Running version", Shape::string()),
                Field::required("build", "Running build number", Shape::int_min(0)),
                Field::required("target", "Platform target", Shape::one_of(Target::NAMES)),
            ]),
        ),
        Field::required("channel", "Release channel followed", Shape::one_of(Channel::NAMES)),
        Field::required("automatic", "Whether updates download and apply by themselves", Shape::Bool),
        Field::required(
            "install",
            "How this copy was installed",
            Shape::object(vec![
                Field::required("source", "Install source such as direct, brew-cask, snap or winget", Shape::string()),
                Field::required("self_update", "Whether orbweave replaces itself", Shape::Bool),
                nullable("command", "Package manager command or download link to update, or null"),
                nullable("reason", "Why self-update is off, such as managed or not_writable, or null"),
            ]),
        ),
        nullable("last_checked_at", "Time of the last check, or null"),
        nullable("next_check_at", "Time of the next background check, or null when automatic updates are off"),
        nullable(
            "available",
            "The newer build on offer with version, build, published_at, notes_url, critical, required and size, or null",
        ),
        nullable("progress", "Download progress with received and total bytes, or null"),
        nullable("ready_since", "When the staged build became ready, or null"),
        nullable("blocked_reason", "Why an available update is not downloading, or null"),
        nullable("error", "The last failure with code, message and retry_at, or null"),
        Field::required("outdated", "Whether automatic updates are off and the build is over 56 days old", Shape::Bool),
    ])
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: STATUS,
            title: "Update status",
            summary: "Show the running version, the update channel and where the updater is",
            when_to_use: "Use to see whether an update is available, downloading or ready to apply without contacting the server",
            group: GROUP.name,
            cli: &["update", "status"],
            positionals: &[],
            params: vec![],
            output: status_shape(),
            permission: Permission::Read,
            effects: Effects::READ,
            surfaces: Surfaces::AGENT,
            shortcut: None,
            examples: &[Example { summary: "Show the update status", args: "{}", cli: "update status" }],
        },
        CommandSpec {
            id: CHECK,
            title: "Check for updates",
            summary: "Ask the update server now whether a newer build exists and verify its signed manifest",
            when_to_use: "Use when someone asks whether orbweave is up to date; a manual check ignores the schedule and the rollout",
            group: GROUP.name,
            cli: &["update", "check"],
            positionals: &[],
            params: vec![],
            output: status_shape(),
            permission: Permission::Read,
            effects: Effects { open_world: true, ..Effects::READ },
            surfaces: Surfaces::ALL,
            shortcut: None,
            examples: &[Example { summary: "Check for a newer build", args: "{}", cli: "update check" }],
        },
        CommandSpec {
            id: DOWNLOAD,
            title: "Download update",
            summary: "Download and verify the available build so it is ready to apply",
            when_to_use: "Use after a check finds an update that is not downloading, for example when automatic updates are off",
            group: GROUP.name,
            cli: &["update", "download"],
            positionals: &[],
            params: vec![Field::optional("wait", "Wait until the build is verified and ready", Shape::Bool).with_default(json!(false))],
            output: status_shape(),
            permission: Permission::Manage,
            effects: Effects { idempotent: true, open_world: true, ..Effects::WRITE },
            surfaces: Surfaces::PALETTE_AND_AGENT,
            shortcut: None,
            examples: &[
                Example { summary: "Start the download in the background", args: "{}", cli: "update download" },
                Example { summary: "Download and wait until it is ready", args: r#"{"wait":true}"#, cli: "update download --wait" },
            ],
        },
        CommandSpec {
            id: APPLY,
            title: "Relaunch to update",
            summary: "Swap in the verified build and relaunch orbweave",
            when_to_use: "Use when the status is ready and the person agrees to restart; it refuses while other agent tasks run unless forced",
            group: GROUP.name,
            cli: &["update", "apply"],
            positionals: &[],
            params: vec![
                Field::optional("force", "Apply even while other agent tasks are running", Shape::Bool).with_default(json!(false)),
                Field::optional(
                    "relaunch",
                    "Install and start the new build now; without it orbweave closes and the next start installs it",
                    Shape::Bool,
                )
                .with_default(json!(true)),
            ],
            output: Shape::object(vec![
                Field::required("applying", "Whether the update is under way and the process is about to exit", Shape::Bool),
                Field::required("to_version", "Version being applied", Shape::string()),
                Field::required("relaunched", "Whether the new build was started", Shape::Bool),
            ]),
            permission: Permission::Admin,
            effects: Effects { destructive: true, ..Effects::WRITE },
            surfaces: Surfaces::PALETTE_AND_AGENT,
            shortcut: None,
            examples: &[
                Example { summary: "Relaunch into the ready build", args: "{}", cli: "update apply" },
                Example {
                    summary: "Close now and install at the next start",
                    args: r#"{"force":true,"relaunch":false}"#,
                    cli: "update apply --force --no-relaunch",
                },
            ],
        },
        CommandSpec {
            id: ROLLBACK,
            title: "Roll back update",
            summary: "Put the previous build back, block the current one from being offered again and relaunch",
            when_to_use: "Use when the person reports that the newest build is broken and the previous copy is still on disk",
            group: GROUP.name,
            cli: &["update", "rollback"],
            positionals: &[],
            params: vec![],
            output: Shape::object(vec![
                Field::required("rolling_back", "Whether the previous build was restored", Shape::Bool),
                Field::required("to_version", "Version restored", Shape::string()),
            ]),
            permission: Permission::Admin,
            effects: Effects { destructive: true, ..Effects::WRITE },
            surfaces: Surfaces::PALETTE_AND_AGENT,
            shortcut: None,
            examples: &[Example { summary: "Go back to the previous build", args: "{}", cli: "update rollback" }],
        },
        CommandSpec {
            id: SETTINGS_GET,
            title: "Update settings",
            summary: "Show the update channel and whether automatic updates are on",
            when_to_use: "Use before changing update settings or to explain why updates are not arriving",
            group: GROUP.name,
            cli: &["update", "settings", "get"],
            positionals: &[],
            params: vec![],
            output: settings_shape(),
            permission: Permission::Manage,
            effects: Effects::READ,
            surfaces: Surfaces::AGENT,
            shortcut: None,
            examples: &[Example { summary: "Show update settings", args: "{}", cli: "update settings get" }],
        },
        CommandSpec {
            id: SETTINGS_SET,
            title: "Change update settings",
            summary: "Switch the release channel or turn automatic updates on or off",
            when_to_use: "Use when the person asks for beta or nightly builds, or wants to stop or resume automatic updates",
            group: GROUP.name,
            cli: &["update", "settings", "set"],
            positionals: &[],
            params: vec![
                Field::optional("channel", "Release channel to follow; switching never downgrades", Shape::one_of(Channel::NAMES)),
                Field::optional("automatic", "Download and apply updates by themselves", Shape::Bool),
            ],
            output: settings_shape(),
            permission: Permission::Manage,
            effects: Effects { idempotent: true, ..Effects::WRITE },
            surfaces: Surfaces::PALETTE_AND_AGENT,
            shortcut: None,
            examples: &[
                Example { summary: "Follow the beta channel", args: r#"{"channel":"beta"}"#, cli: "update settings set --channel beta" },
                Example {
                    summary: "Turn automatic updates off",
                    args: r#"{"automatic":false}"#,
                    cli: "update settings set --no-automatic",
                },
            ],
        },
    ]
}

fn settings_shape() -> Shape {
    Shape::object(vec![
        Field::required("channel", "Release channel followed", Shape::one_of(Channel::NAMES)),
        Field::required("automatic", "Whether updates download and apply by themselves", Shape::Bool),
    ])
}

pub fn register(registry: &mut Registry) -> Result<(), RegistryError> {
    if registry.group(GROUP.name).is_none() {
        registry.add_group(GROUP)?;
    }
    for spec in specs() {
        registry.add(spec)?;
    }
    Ok(())
}

pub fn registry() -> Registry {
    let mut registry = Registry::new("orbweave");
    register(&mut registry).expect("update commands register once");
    registry
}

fn flag(args: &Value, name: &str, default: bool) -> Result<bool, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| format!("{name} must be a boolean, not {value}")),
    }
}

pub fn parse_call(id: &str, args: &Value, caller: Option<&str>) -> Result<Call, String> {
    let call = match id {
        STATUS => Call::Status,
        CHECK => Call::Check,
        DOWNLOAD => Call::Download { wait: flag(args, "wait", false)? },
        APPLY => {
            Call::Apply { force: flag(args, "force", false)?, relaunch: flag(args, "relaunch", true)?, caller: caller.map(str::to_string) }
        }
        ROLLBACK => Call::Rollback { relaunch: true },
        SETTINGS_GET => Call::SettingsGet,
        SETTINGS_SET => {
            let channel = match args.get("channel") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_str().and_then(Channel::parse).ok_or_else(|| format!("{value} is not a channel"))?),
            };
            let automatic = match args.get("automatic") {
                None | Some(Value::Null) => None,
                Some(_) => Some(flag(args, "automatic", true)?),
            };
            Call::SettingsSet { channel, automatic }
        }
        other => return Err(format!("{other} is not an update command")),
    };
    Ok(call)
}

pub fn handle_as(updater: &Updater, id: &str, args: Value, caller: Option<&str>) -> Result<Value, String> {
    updater.call(parse_call(id, &args, caller)?)
}

pub fn handle(updater: &Updater, id: &str, args: Value) -> Result<Value, String> {
    handle_as(updater, id, args, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbweave_registry::cli::{Invocation, parse};

    fn run(words: &[&str]) -> (&'static str, Value) {
        match parse(&registry(), words).unwrap() {
            Invocation::Run { id, args } => (id, args),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parity_passes() {
        let problems = orbweave_registry::parity::check(&registry());
        assert!(problems.is_empty(), "{}", problems.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn every_command_is_registered_once() {
        let registry = registry();
        for id in IDS {
            assert!(registry.get(id).is_some(), "{id}");
        }
        assert_eq!(registry.commands().count(), IDS.len());
        let mut twice = registry;
        assert!(register(&mut twice).is_err());
    }

    #[test]
    fn cli_lines_reach_the_right_calls() {
        assert_eq!(run(&["update", "status"]).0, STATUS);
        assert_eq!(run(&["update", "check"]).0, CHECK);
        let (id, args) = run(&["update", "download", "--wait"]);
        assert_eq!(parse_call(id, &args, None).unwrap(), Call::Download { wait: true });
        let (id, args) = run(&["update", "download"]);
        assert_eq!(parse_call(id, &args, None).unwrap(), Call::Download { wait: false });
        let (id, args) = run(&["update", "apply", "--no-relaunch"]);
        assert_eq!(
            parse_call(id, &args, Some("agent-1")).unwrap(),
            Call::Apply { force: false, relaunch: false, caller: Some("agent-1".into()) }
        );
        let (id, args) = run(&["update", "apply", "--force"]);
        assert_eq!(parse_call(id, &args, None).unwrap(), Call::Apply { force: true, relaunch: true, caller: None });
        assert_eq!(run(&["update", "rollback"]).0, ROLLBACK);
        assert_eq!(run(&["update", "settings", "get"]).0, SETTINGS_GET);
        let (id, args) = run(&["update", "settings", "set", "--channel", "nightly", "--automatic"]);
        assert_eq!(parse_call(id, &args, None).unwrap(), Call::SettingsSet { channel: Some(Channel::Nightly), automatic: Some(true) });
        let (id, args) = run(&["update", "settings", "set"]);
        assert_eq!(parse_call(id, &args, None).unwrap(), Call::SettingsSet { channel: None, automatic: None });
        assert!(parse(&registry(), &["update", "settings", "set", "--channel", "canary"]).is_err());
    }

    #[test]
    fn handler_arguments_are_checked() {
        assert!(parse_call("update.nope", &json!({}), None).is_err());
        assert!(parse_call(SETTINGS_SET, &json!({"channel": "canary"}), None).is_err());
        assert!(parse_call(SETTINGS_SET, &json!({"automatic": "yes"}), None).is_err());
        assert!(parse_call(APPLY, &json!({"relaunch": "no"}), None).is_err());
        assert!(parse_call(APPLY, &json!({"force": 1}), None).is_err());
        assert!(parse_call(DOWNLOAD, &json!({"wait": "true"}), None).is_err());
        assert_eq!(
            parse_call(APPLY, &json!({"relaunch": null}), None).unwrap(),
            Call::Apply { force: false, relaunch: true, caller: None }
        );
        assert_eq!(
            parse_call(SETTINGS_SET, &json!({"channel": null}), None).unwrap(),
            Call::SettingsSet { channel: None, automatic: None }
        );
    }

    #[test]
    fn status_values_match_the_declared_shape() {
        let status = json!({
            "state": "available",
            "current": {"version": "0.4.1", "build": 41, "target": "linux-x64"},
            "channel": "stable",
            "automatic": true,
            "install": {"source": "direct", "self_update": true, "command": null, "reason": null},
            "last_checked_at": "2026-12-24T12:00:00Z",
            "next_check_at": null,
            "available": {"version": "0.4.2", "build": 42},
            "progress": null,
            "ready_since": null,
            "blocked_reason": null,
            "error": null,
            "outdated": false
        });
        assert!(orbweave_registry::validate(&status_shape(), status).is_ok());
    }
}
