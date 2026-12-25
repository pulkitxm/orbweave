use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::json;

use super::vault::vault_spec;
use super::vault_store::person_only;
use crate::command::Command;
use crate::error::{CommandError, ErrorCode};

pub fn commands() -> Vec<Command> {
    vec![import(), export()]
}

fn path_field(what: &'static str) -> Field {
    Field::required("path", what, Shape::string())
}

fn unbuilt() -> CommandError {
    CommandError::new(ErrorCode::NotActionable, "CSV files are not supported yet")
}

fn import() -> Command {
    let spec = CommandSpec {
        positionals: &["path"],
        params: vec![
            path_field("CSV file exported by another browser or password manager"),
            Field::optional("dryRun", "Count what would change without saving anything", Shape::Bool).with_default(json!(false)),
        ],
        output: Shape::object(vec![
            Field::required("added", "Logins added", Shape::int_min(0)),
            Field::required("updated", "Logins whose password changed", Shape::int_min(0)),
            Field::required("unchanged", "Logins already saved", Shape::int_min(0)),
            Field::required("skipped", "Rows without a web address or a password", Shape::int_min(0)),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Import passwords from a CSV file",
            args: r#"{"path":"/tmp/passwords.csv"}"#,
            cli: "vault import /tmp/passwords.csv",
        }],
        ..vault_spec(
            "vault.import",
            &["vault", "import"],
            "Import passwords",
            "Save every login from a CSV file in the system keychain",
            "Only for people moving from another browser or password manager",
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        responder.fail(person_only(ctx.caller, "import passwords").err().unwrap_or_else(unbuilt));
    })
}

fn export() -> Command {
    let spec = CommandSpec {
        positionals: &["path"],
        params: vec![path_field("CSV file to create")],
        output: Shape::object(vec![
            Field::required("path", "File that was written", Shape::string()),
            Field::required("logins", "Logins written", Shape::int_min(0)),
        ]),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Export passwords to a CSV file",
            args: r#"{"path":"/tmp/passwords.csv"}"#,
            cli: "vault export /tmp/passwords.csv",
        }],
        ..vault_spec(
            "vault.export",
            &["vault", "export"],
            "Export passwords",
            "Write every saved login to an unencrypted CSV file; agents are always refused",
            "Only for people moving their logins to another machine or password manager",
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        responder.fail(person_only(ctx.caller, "export passwords").err().unwrap_or_else(unbuilt));
    })
}
