use orbweave_platform::World;
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{spec, tab_field, text};
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

const SCRIPT: &str = include_str!("js/reader.js");
const STATES: &[&str] = &["toggle", "on", "off"];

pub fn commands() -> Vec<Command> {
    vec![tab_reader()]
}

pub fn script(state: &str) -> String {
    let literal = serde_json::to_string(state).unwrap_or_else(|_| "\"toggle\"".to_owned());
    format!("const STATE = {literal};\n{SCRIPT}")
}

fn tab_reader() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field(), Field::optional("state", "toggle, on or off", Shape::one_of(STATES)).with_default(json!("toggle"))],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("reader", "Whether the reader view is showing", Shape::Bool),
            Field::optional("title", "Article title", Shape::string()),
            Field::optional("words", "Words in the article", Shape::integer()),
        ]),
        examples: &[
            ex!("Show or hide the reader view", "{}", "tab reader"),
            ex!("Leave the reader view", r#"{"state":"off"}"#, "tab reader --state off"),
        ],
        ..spec(
            "tab.reader",
            &["tab", "reader"],
            "view",
            "Reader view",
            "Show the page's article alone in a clean, readable column, or go back to the page",
            "Use when a person wants to read an article without ads, menus and clutter",
            Permission::Interact,
        )
    };
    Command::new(spec, run).with_text(|value| {
        let tab = value.get("tab").and_then(Value::as_str).unwrap_or_default();
        if value.get("reader").and_then(Value::as_bool) == Some(true) {
            let words = value.get("words").and_then(Value::as_u64).unwrap_or(0);
            format!("{tab} reader on: {} ({words} words)", value.get("title").and_then(Value::as_str).unwrap_or_default())
        } else {
            format!("{tab} reader off")
        }
    })
}

fn run(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match super::util::content_tab(ctx, &args, Permission::Interact) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(webview) = ctx.browser.tabs.webview(&tab) else {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is asleep")).with_hint(format!("tab wake {tab}")));
    };
    let state = text(&args, "state").unwrap_or("toggle").to_owned();
    ctx.app.eval(
        webview,
        World::Agent,
        &script(&state),
        Box::new(move |_, result| {
            let parsed = match result.map(|raw| serde_json::from_str::<Value>(&raw)) {
                Ok(Ok(value)) => value,
                Ok(Err(error)) => return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("reader view: {error}"))),
                Err(error) => return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("reader view: {error}"))),
            };
            if parsed.get("reason").and_then(Value::as_str) == Some("no_article") {
                return responder.fail(
                    CommandError::new(ErrorCode::NotActionable, format!("{tab} has no article to show in the reader view"))
                        .with_hint("open an article page, then try again"),
                );
            }
            let mut out = json!({ "tab": tab, "reader": parsed.get("reader").and_then(Value::as_bool).unwrap_or(false) });
            for key in ["title", "words"] {
                if let Some(value) = parsed.get(key) {
                    out[key] = value.clone();
                }
            }
            responder.ok(out);
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_starts_with_the_requested_state() {
        assert!(script("off").starts_with("const STATE = \"off\";\n"));
        assert!(script("on").contains("__orbweave_reader"));
    }
}
