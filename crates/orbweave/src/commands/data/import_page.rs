use orbweave_registry::{Effects, Example, Permission};

use super::Spec;
use crate::command::Command;
use crate::commands::browse::util::{tab_shape, tab_text};
use crate::commands::browse::window::show_page;

pub fn commands() -> Vec<Command> {
    let spec = Spec {
        id: "import.show",
        title: "Import from another browser",
        summary: "Open the import page, which previews and imports bookmarks and Spaces from another browser",
        when_to_use: "Use from your own terminal or the command bar to choose what to import by hand",
        group: "import",
        cli: &["import", "show"],
        positionals: &[],
        params: vec![],
        output: tab_shape(),
        permission: Permission::Admin,
        effects: Effects::WRITE,
        examples: &[Example { summary: "Open the import page", args: "{}", cli: "import show" }],
    };
    vec![Command::new(spec.build(), |ctx, _args, responder| show_page(ctx, responder, "import", None)).with_text(tab_text)]
}
