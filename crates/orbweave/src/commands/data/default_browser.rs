use std::process::ExitCode;

use orbweave_platform::default_browser::{self, Chosen, Status};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use orbweave_update::source::{self, SystemProbe};
use serde_json::{Value, json};

use super::jobs::background;
use super::{Spec, field, flag};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};
use crate::role::{ClientOptions, HIDDEN_ENV, LaunchOptions};

pub const STATUS: &str = "default.browser.status";
pub const SET: &str = "default.browser.set";
pub const REMOVE: &str = "default.browser.remove";
const UNPACKAGED: &[&str] = &["source", "unknown", "docker"];

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            Spec {
                id: STATUS,
                title: "Default browser status",
                summary: "Say whether orbweave is the default browser, and which app opens each kind of link and file",
                when_to_use: "Use to find out why links from other apps do or do not open in orbweave",
                group: "default",
                cli: &["default", "browser", "status"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![
                    Field::required("default", "Whether http and https links open in orbweave", Shape::Bool),
                    Field::required("registered", "Whether the system lists orbweave as a browser", Shape::Bool),
                    Field::required("handlers", "Each kind with the app that opens it", Shape::Any),
                ]),
                permission: Permission::Read,
                effects: Effects::READ,
                examples: &[Example { summary: "Check the default browser", args: "{}", cli: "default browser status" }],
            }
            .build(),
            |ctx, _args, responder| answer(ctx, STATUS, responder),
        )
        .with_text(status_text),
        Command::new(
            Spec {
                id: SET,
                title: "Make orbweave the default browser",
                summary: "Make orbweave the default browser for web links",
                when_to_use: "Use from your own terminal or Settings; macOS asks you to confirm, and Windows opens the page where you choose",
                group: "default",
                cli: &["default", "browser", "set"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![
                    Field::required("default", "Whether orbweave is the default browser now", Shape::Bool),
                    Field::required("opened_settings", "Whether the system page for default apps was opened", Shape::Bool),
                ]),
                permission: Permission::Admin,
                effects: Effects { idempotent: true, ..Effects::WRITE },
                examples: &[Example { summary: "Open web links in orbweave", args: "{}", cli: "default browser set" }],
            }
            .build(),
            |ctx, _args, responder| answer(ctx, SET, responder),
        )
        .with_text(set_text),
        Command::new(
            Spec {
                id: REMOVE,
                title: "Stop being a browser choice",
                summary: "Remove everything orbweave registered with the system to open links and files",
                when_to_use: "Use before deleting orbweave by hand; package managers run it when they uninstall",
                group: "default",
                cli: &["default", "browser", "remove"],
                positionals: &[],
                params: vec![],
                output: Shape::object(vec![Field::required("removed", "Whether there was anything to remove", Shape::Bool)]),
                permission: Permission::Admin,
                effects: Effects { idempotent: true, destructive: true, ..Effects::WRITE },
                examples: &[Example { summary: "Take orbweave off the list of browsers", args: "{}", cli: "default browser remove" }],
            }
            .build(),
            |ctx, _args, responder| answer(ctx, REMOVE, responder),
        )
        .with_text(remove_text),
    ]
}

fn perform(id: &str) -> Result<Value, String> {
    match id {
        SET if orbweave_platform::is_hidden() || std::env::var_os(HIDDEN_ENV).is_some() => {
            Err("choosing the default browser needs a visible browser".to_owned())
        }
        SET => {
            let chosen = default_browser::choose()?;
            Ok(json!({ "default": default_browser::status()?.is_default(), "opened_settings": chosen == Chosen::AskedInSettings }))
        }
        REMOVE => Ok(json!({ "removed": default_browser::remove()? })),
        _ => Ok(describe(&default_browser::status()?)),
    }
}

fn failure(message: String) -> CommandError {
    CommandError::new(ErrorCode::NotActionable, message)
}

fn describe(status: &Status) -> Value {
    let handlers: Vec<Value> =
        status.handlers.iter().map(|handler| json!({ "kind": handler.kind, "app": handler.app, "orbweave": handler.ours })).collect();
    json!({ "default": status.is_default(), "registered": status.registered, "handlers": handlers })
}

fn answer(ctx: &mut Ctx<'_>, id: &'static str, responder: Responder) {
    background(
        ctx.browser,
        "default-browser",
        move || perform(id),
        move |_browser, _app, result| responder.result(result.map_err(failure)),
    );
}

fn status_text(value: &Value) -> String {
    let first = match (flag(value, "default"), flag(value, "registered")) {
        (Some(true), _) => "orbweave is the default browser",
        (_, Some(true)) => "orbweave is not the default browser",
        _ => "orbweave is not registered as a browser",
    };
    let handlers = value["handlers"].as_array().into_iter().flatten();
    let lines = handlers.map(|handler| {
        let app = field(handler, "app");
        format!("{} {}", field(handler, "kind"), if app.is_empty() { "none" } else { app })
    });
    std::iter::once(first.to_owned()).chain(lines).collect::<Vec<_>>().join("\n")
}

fn set_text(value: &Value) -> String {
    match (flag(value, "opened_settings"), flag(value, "default")) {
        (Some(true), _) => "ok choose Orbweave in the settings page that opened",
        (_, Some(true)) => "ok orbweave is the default browser",
        _ => "orbweave is registered, but the system still opens links in another browser",
    }
    .to_owned()
}

fn remove_text(value: &Value) -> String {
    if flag(value, "removed") == Some(true) { "ok removed" } else { "ok nothing to remove" }.to_owned()
}

fn refusal(id: &str, client: &ClientOptions) -> Option<CommandError> {
    let allowed = match id {
        STATUS => true,
        REMOVE => client.agent.is_none(),
        _ => client.human,
    };
    (!allowed)
        .then(|| CommandError::denied("only the user can change the default browser").with_hint("ask the user to run it in their terminal"))
}

pub fn run_local(id: &str, client: &ClientOptions, render: impl FnOnce(&Value) -> String) -> Option<ExitCode> {
    if client.remote.is_some() || ![STATUS, SET, REMOVE].contains(&id) {
        return None;
    }
    let result = match refusal(id, client) {
        Some(error) => Err(error),
        None => perform(id).map_err(failure),
    };
    Some(match result {
        Ok(value) => {
            println!("{}", render(&value));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", error.line());
            ExitCode::from(error.code.exit_code())
        }
    })
}

fn belongs_to_the_person(options: &LaunchOptions, own_data_dir: bool) -> bool {
    !options.hidden && !options.agents_only && options.headless.is_none() && options.instance.is_none() && !own_data_dir
}

pub fn on_start(browser: &mut Browser) {
    let own_data_dir = orbweave_sys::paths::data_dir() != orbweave_sys::paths::default_data_dir();
    if !belongs_to_the_person(&browser.options, own_data_dir) {
        return;
    }
    background(
        browser,
        "default-browser",
        || {
            let probe = SystemProbe { build_source: option_env!("ORBWEAVE_INSTALL_SOURCE").map(str::to_owned) };
            if UNPACKAGED.contains(&source::detect(&probe).source.as_str()) {
                return Ok(false);
            }
            default_browser::refresh()
        },
        |_browser, _app, result| {
            if let Err(error) = result {
                eprintln!("orbweave: registering as a browser failed: {error}");
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use orbweave_platform::default_browser::Handler;

    use super::*;

    #[test]
    fn only_ordinary_launches_touch_the_system() {
        let ordinary = LaunchOptions::default();
        assert!(belongs_to_the_person(&ordinary, false));
        assert!(!belongs_to_the_person(&ordinary, true));
        for options in [
            LaunchOptions { hidden: true, ..ordinary.clone() },
            LaunchOptions { agents_only: true, ..ordinary.clone() },
            LaunchOptions { instance: Some("work".into()), ..ordinary.clone() },
        ] {
            assert!(!belongs_to_the_person(&options, false), "{options:?}");
        }
    }

    #[test]
    fn uninstallers_may_remove_and_only_people_may_set() {
        let script = ClientOptions::default();
        let agent = ClientOptions { agent: Some("helper".into()), ..script.clone() };
        let person = ClientOptions { human: true, ..script.clone() };
        assert!(refusal(REMOVE, &script).is_none() && refusal(REMOVE, &agent).is_some());
        assert!(refusal(SET, &script).is_some() && refusal(SET, &agent).is_some() && refusal(SET, &person).is_none());
        assert!(refusal(STATUS, &agent).is_none());
    }

    #[test]
    fn the_status_names_every_app() {
        let status = Status {
            registered: true,
            handlers: vec![
                Handler { kind: "https", app: Some("fox.desktop".into()), ours: false },
                Handler { kind: "pdf", app: None, ours: false },
            ],
        };
        assert_eq!(status_text(&describe(&status)), "orbweave is not the default browser\nhttps fox.desktop\npdf none");
        assert_eq!(status_text(&describe(&Status::default())), "orbweave is not registered as a browser");
    }
}
