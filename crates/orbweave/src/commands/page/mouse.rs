use orbweave_platform::{Key, Modifiers};
use orbweave_registry::{CommandSpec, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{ACT, Access, read_params, spec, with_live};
use crate::command::{Command, Ctx, Responder};
use crate::error::Failure;

const BUTTONS: &[&str] = &["left", "right", "middle"];
const MAX_TEXT: usize = 4096;

pub fn commands() -> Vec<Command> {
    vec![mouse_click(), mouse_wheel(), keyboard_type()]
}

fn point_fields() -> Vec<Field> {
    vec![
        Field::required("x", "Distance from the left of the viewport in CSS pixels", Shape::number()),
        Field::required("y", "Distance from the top of the viewport in CSS pixels", Shape::number()),
    ]
}

fn coordinate(args: &Value, key: &str) -> Result<f64, Failure> {
    match args.get(key).and_then(Value::as_f64) {
        Some(value) if value.is_finite() && value >= 0.0 => Ok(value),
        _ => Err(Failure::Usage(format!("{key} must be a number of CSS pixels from 0"))),
    }
}

fn button_code(name: &str) -> u8 {
    match name {
        "middle" => 1,
        "right" => 2,
        _ => 0,
    }
}

fn input_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    CommandSpec {
        permission: Permission::Interact,
        effects: ACT,
        output: Shape::object(vec![Field::required("tab", "Tab that got the input", Shape::string())]),
        ..spec(id, cli, "page-input", title, summary, when)
    }
}

fn mouse_click() -> Command {
    let mut params = point_fields();
    params.push(Field::optional("button", "left, right or middle", Shape::one_of(BUTTONS)).with_default(json!("left")));
    params.push(Field::optional("count", "1 for a click, 2 for a double click", Shape::int_range(1, 3)).with_default(json!(1)));
    let spec = CommandSpec {
        params: read_params(params),
        examples: &[
            Example { summary: "Click a point", args: r#"{"x":120,"y":48}"#, cli: "mouse click --x 120 --y 48" },
            Example {
                summary: "Right click a point",
                args: r#"{"x":10,"y":10,"button":"right"}"#,
                cli: "mouse click --x 10 --y 10 --button right",
            },
        ],
        ..input_spec(
            "mouse.click",
            &["mouse", "click"],
            "Click a point",
            "Send a trusted OS click at a point in the viewport",
            "Use when you have coordinates from a screenshot, such as a canvas or a terminal view, instead of an element",
        )
    };
    Command::new(spec, |ctx: &mut Ctx<'_>, args: Value, responder: Responder| {
        let (x, y) = match (coordinate(&args, "x"), coordinate(&args, "y")) {
            (Ok(x), Ok(y)) => (x, y),
            (Err(failure), _) | (_, Err(failure)) => return responder.send(Err(failure)),
        };
        let button = button_code(args.get("button").and_then(Value::as_str).unwrap_or("left"));
        let count = args.get("count").and_then(Value::as_u64).unwrap_or(1).clamp(1, 3) as u8;
        with_live(ctx, &args.clone(), Access::Write, responder, move |_browser, app, live, responder| {
            app.native_click(live.webview, x, y, button, count);
            responder.ok(json!({ "tab": live.tab }));
        });
    })
}

fn mouse_wheel() -> Command {
    let mut params = point_fields();
    params.push(Field::optional("dx", "Pixels to scroll right; negative scrolls left", Shape::number()).with_default(json!(0)));
    params.push(Field::optional("dy", "Pixels to scroll down; negative scrolls up", Shape::number()).with_default(json!(0)));
    let spec = CommandSpec {
        params: read_params(params),
        examples: &[Example {
            summary: "Scroll down under a point",
            args: r#"{"x":300,"y":300,"dy":240}"#,
            cli: "mouse wheel --x 300 --y 300 --dy 240",
        }],
        ..input_spec(
            "mouse.wheel",
            &["mouse", "wheel"],
            "Scroll at a point",
            "Send a trusted OS scroll wheel event at a point in the viewport",
            "Use to scroll whatever is under a point, such as a map or a nested list, when you work from coordinates",
        )
    };
    Command::new(spec, |ctx: &mut Ctx<'_>, args: Value, responder: Responder| {
        let (x, y) = match (coordinate(&args, "x"), coordinate(&args, "y")) {
            (Ok(x), Ok(y)) => (x, y),
            (Err(failure), _) | (_, Err(failure)) => return responder.send(Err(failure)),
        };
        let dx = args.get("dx").and_then(Value::as_f64).filter(|value| value.is_finite()).unwrap_or(0.0);
        let dy = args.get("dy").and_then(Value::as_f64).filter(|value| value.is_finite()).unwrap_or(0.0);
        with_live(ctx, &args.clone(), Access::Write, responder, move |_browser, app, live, responder| {
            app.native_scroll(live.webview, x, y, dx, dy);
            responder.ok(json!({ "tab": live.tab }));
        });
    })
}

fn keyboard_type() -> Command {
    let spec = CommandSpec {
        positionals: &["text"],
        params: read_params(vec![Field::required("text", "Characters to type into whatever has focus", Shape::string())]),
        examples: &[Example { summary: "Type into the focused field", args: r#"{"text":"hello"}"#, cli: "keyboard type hello" }],
        ..input_spec(
            "keyboard.type",
            &["keyboard", "type"],
            "Type at the focus",
            "Send characters as trusted OS key presses to whatever has focus",
            "Use after clicking a point to type into it; use type with a target when you know the element",
        )
    };
    Command::new(spec, |ctx: &mut Ctx<'_>, args: Value, responder: Responder| {
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
        if text.chars().count() > MAX_TEXT {
            return responder.send(Err(Failure::Usage(format!("text is longer than {MAX_TEXT} characters"))));
        }
        with_live(ctx, &args.clone(), Access::Write, responder, move |_browser, app, live, responder| {
            for character in text.chars() {
                let key = match character {
                    '\n' | '\r' => Key::Named("Enter"),
                    '\t' => Key::Named("Tab"),
                    ' ' => Key::Named("Space"),
                    other => Key::Char(other),
                };
                app.native_key(live.webview, key, Modifiers::default());
            }
            responder.ok(json!({ "tab": live.tab }));
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_use_dom_numbers_and_points_must_be_on_screen() {
        assert_eq!((button_code("left"), button_code("middle"), button_code("right")), (0, 1, 2));
        assert!(coordinate(&json!({ "x": 4.5 }), "x").is_ok());
        assert!(coordinate(&json!({ "x": -1 }), "x").is_err());
        assert!(coordinate(&json!({}), "x").is_err());
    }
}
