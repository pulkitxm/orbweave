use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::text;
use super::vault::vault_spec;
use super::vault_queue;
use super::vault_store::{Login, person_only, remove_login, save_login, stored_secret};
use crate::command::Command;
use crate::error::CommandError;

pub fn commands() -> Vec<Command> {
    vec![save(), remove(), reveal()]
}

fn login_output(extra: Vec<Field>) -> Shape {
    let mut fields = vec![
        Field::required("id", "Entry id", Shape::string()),
        Field::required("origin", "Site it belongs to", Shape::string()),
        Field::required("username", "User name", Shape::string()),
    ];
    fields.extend(extra);
    Shape::object(fields)
}

fn login_line(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {} {}", field("id"), field("origin"), field("username"))
}

fn save() -> Command {
    let spec = CommandSpec {
        positionals: &["origin"],
        params: vec![
            Field::required("origin", "Site the login is for", Shape::string()),
            Field::optional("username", "User name or email", Shape::string()).with_default(json!("")),
            Field::required("password", "Password, kept in the system keychain", Shape::string()),
            Field::optional("totp", "Two-factor secret or otpauth address", Shape::string()),
        ],
        output: login_output(vec![Field::required("status", "added, updated or unchanged", Shape::string())]),
        permission: Permission::Sensitive,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Save a login",
            args: r#"{"origin":"example.com","username":"ada","password":"correct horse"}"#,
            cli: "vault save example.com --username ada --password \"correct horse\"",
        }],
        ..vault_spec(
            "vault.save",
            &["vault", "save"],
            "Save login",
            "Save a user name and password for a site in the system keychain",
            "Use after creating an account, so the user can sign in again; saving the same user name updates it",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let given = |key: &str| text(&args, key).map(str::to_owned);
        let login = Login {
            origin: given("origin").unwrap_or_default(),
            username: given("username").unwrap_or_default(),
            password: given("password").unwrap_or_default(),
            totp: given("totp"),
        };
        vault_queue::change(
            ctx.browser,
            move |settings| save_login(settings, &login),
            |_browser, _app, saved| {
                responder.result(saved.map(|(entry, saved)| {
                    json!({ "id": entry.id, "origin": entry.origin, "username": entry.username, "status": saved.as_str() })
                }));
            },
        );
    })
    .with_text(|value| format!("{} {}", value.get("status").and_then(Value::as_str).unwrap_or_default(), login_line(value)))
}

fn id_field() -> Field {
    Field::required("id", "Entry id from vault_list", Shape::string())
}

fn remove() -> Command {
    let spec = CommandSpec {
        positionals: &["id"],
        params: vec![id_field()],
        output: login_output(Vec::new()),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Remove a login", args: r#"{"id":"c1"}"#, cli: "vault remove c1" }],
        ..vault_spec(
            "vault.remove",
            &["vault", "remove"],
            "Remove login",
            "Delete a saved login and its secrets from the system keychain",
            "Use when the user no longer wants a login kept",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        vault_queue::change(
            ctx.browser,
            move |settings| remove_login(settings, text(&args, "id").unwrap_or_default()),
            |_browser, _app, removed| {
                responder.result(removed.map(|entry| json!({ "id": entry.id, "origin": entry.origin, "username": entry.username })));
            },
        );
    })
    .with_text(|value| format!("removed {}", login_line(value)))
}

fn reveal() -> Command {
    let spec = CommandSpec {
        positionals: &["id"],
        params: vec![id_field()],
        output: Shape::object(vec![Field::required("password", "The saved password", Shape::string())]),
        permission: Permission::Admin,
        effects: Effects::READ,
        examples: &[Example { summary: "Show a saved password", args: r#"{"id":"c1"}"#, cli: "vault reveal c1" }],
        ..vault_spec(
            "vault.reveal",
            &["vault", "reveal"],
            "Show password",
            "Show a saved password to the person at the keyboard; agents are always refused",
            "Only for people; agents use vault_fill or auth_login, which never return the secret",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if let Err(error) = person_only(ctx.caller, "see a saved password") {
            return responder.fail(error);
        }
        let id = text(&args, "id").unwrap_or_default().to_owned();
        if ctx.browser.settings.page.credential(&id).is_none() {
            return responder.fail(CommandError::not_found(format!("no vault entry {id}")).with_hint("vault_list"));
        }
        vault_queue::read(
            ctx.browser,
            move || stored_secret(&id, "password")?.ok_or_else(|| CommandError::not_found(format!("{id} has no password"))),
            |_browser, _app, password| responder.result(password.map(|password| json!({ "password": password }))),
        );
    })
    .with_text(|value| value.get("password").and_then(Value::as_str).unwrap_or_default().to_owned())
}
