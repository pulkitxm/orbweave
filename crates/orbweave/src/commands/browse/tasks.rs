use orbweave_registry::Permission;

use super::util::{spec, tab_shape, tab_text};
use crate::command::Command;

pub fn commands() -> Vec<Command> {
    vec![show()]
}

fn show() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: tab_shape(),
        examples: &[ex!("Open the task manager", "{}", "tasks show")],
        ..spec(
            "tasks.show",
            &["tasks", "show"],
            "window",
            "Task manager",
            "Open the task manager page, which lists open tabs with their state and memory",
            "Use when the user wants to see which tabs are awake and sleep or close them by hand",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| super::window::show_page(ctx, responder, "tasks", None)).with_text(tab_text)
}
