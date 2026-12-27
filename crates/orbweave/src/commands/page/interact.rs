use orbweave_platform::{App, Key, Modifiers, WebViewId};
use orbweave_registry::{CommandSpec, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::common::{
    ACT, ACTION_TIMEOUT, Access, action_params, display_ref, envelope_shape, optional_target, read_file, spec, target, text, timeout,
    whole, with_live,
};
use super::envelope::{Action, envelope_text, finish};
use super::scripts::Script;
use super::{engine, scripts, secrecy};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::env::util::guard_file;
use crate::error::{CommandError, ErrorCode, Failure};

pub const BUTTONS: &[&str] = &["left", "right", "middle"];
pub const INPUTS: &[&str] = &["auto", "native", "js"];
pub const DIRECTIONS: &[&str] = &["up", "down", "left", "right"];
pub const POSITIONS: &[&str] = &["top", "bottom"];
pub const UPLOAD_MODES: &[&str] = &["auto", "input", "drop", "chooser"];
pub const DRAG_MODES: &[&str] = &["auto", "html5", "pointer", "native"];
pub const OVERLAY_KINDS: &[&str] = &["cookies", "modals", "newsletter", "all"];
pub const CONSENT: &[&str] = &["reject", "accept"];
pub const ACTIONS: &[&str] = &["click", "fill", "type", "press", "select", "check", "hover", "scroll", "upload", "drag"];
const UPLOAD_LIMIT: u64 = 50 * 1024 * 1024;

pub fn commands() -> Vec<Command> {
    vec![
        click(),
        hover(),
        fill(),
        type_text(),
        press(),
        select(),
        set_checked(),
        scroll(),
        upload(),
        act(),
        drag(),
        paste(),
        dismiss_overlays(),
    ]
}

fn input_field() -> Field {
    Field::optional("input", "auto, native (trusted OS events to the hidden page) or js (DOM events)", Shape::one_of(INPUTS))
        .with_default(json!("auto"))
}

fn interact_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
) -> CommandSpec {
    CommandSpec {
        permission: Permission::Interact,
        effects: ACT,
        output: envelope_shape(Vec::new()),
        ..spec(id, cli, "page-input", title, summary, when)
    }
}

#[derive(Clone, Copy)]
pub enum Native {
    None,
    Click { button: u8, count: u8 },
}

fn button_code(name: &str) -> u8 {
    match name {
        "middle" => 1,
        "right" => 2,
        _ => 0,
    }
}

fn base_args(args: &Value) -> Value {
    json!({ "timeout_ms": timeout(args, ACTION_TIMEOUT) })
}

fn with_target(mut engine_args: Value, args: &Value) -> Value {
    if let Some(target) = text(args, "target") {
        engine_args["target"] = json!(target);
    }
    engine_args
}

pub fn shape(mut value: Value) -> Value {
    if let Some(reference) = value.get("ref").and_then(Value::as_str).map(display_ref) {
        value["ref"] = json!(reference);
    }
    value
}

pub fn point_of(value: &Value) -> Option<(f64, f64)> {
    let point = value.get("point")?;
    Some((point.get("x")?.as_f64()?, point.get("y")?.as_f64()?))
}

pub fn run_action(
    ctx: &mut Ctx<'_>,
    args: Value,
    responder: Responder,
    name: &'static str,
    op: &'static str,
    engine_args: Value,
    native: Native,
) {
    let label = text(&args, "target").unwrap_or_default().to_owned();
    let want_native = text(&args, "input") == Some("native") && matches!(native, Native::Click { .. });
    let carries_script = scripts::runs(name, &args);
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let (caller, tab, asked) = (live.caller.clone(), live.tab.clone(), args.clone());
        let act = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| {
            let started = allowed.and_then(|site| Ok((site, Action::new(browser, live.clone(), name, label, &args)?)));
            let (site, action) = match started {
                Ok((site, action)) => (site, action.native(want_native)),
                Err(failure) => return responder.send(Err(failure)),
            };
            let mut engine_args = engine_args;
            if want_native {
                engine_args["native"] = json!(true);
            }
            let webview = live.webview;
            if matches!(native, Native::Click { .. }) {
                app.mark_clicked(webview);
            }
            engine::call_on(
                browser,
                app,
                &live.tab,
                site.as_deref(),
                op,
                engine_args,
                Box::new(move |browser, app, result| {
                    let result = result.map(|value| {
                        if let (true, Native::Click { button, count }, Some((x, y))) = (want_native, native, point_of(&value)) {
                            app.native_click(webview, x, y, button, count);
                        }
                        shape(value)
                    });
                    finish(browser, app, action, result, responder);
                }),
            );
        };
        if !carries_script {
            return act(browser, app, Ok(None));
        }
        let script = Script { command: name, args: &asked, as_page: false };
        let (by, on) = (caller.clone(), tab.clone());
        let marked = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| {
            let allowed = allowed.and_then(|site| secrecy::run_script(browser, &by, &on).map(|()| site).map_err(Failure::Command));
            act(browser, app, allowed);
        };
        scripts::allow(browser, app, &caller, &tab, script, Box::new(marked));
    });
}

pub fn click() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            target("Element to click, such as @e14, Save, or role:button \"Delete\" within \"Ada\""),
            Field::optional("button", "left, right or middle", Shape::one_of(BUTTONS)).with_default(json!("left")),
            Field::optional("count", "1 for a click, 2 for a double click", Shape::int_range(1, 3)).with_default(json!(1)),
            Field::optional("modifiers", "Keys held during the click, such as Shift or Meta", Shape::array(Shape::string())),
            Field::optional(
                "offset",
                "Point inside the element in CSS pixels",
                Shape::object(vec![Field::required("x", "x", Shape::number()), Field::required("y", "y", Shape::number())]),
            ),
            input_field(),
            Field::optional("force", "Skip the actionability checks", Shape::Bool).with_default(json!(false)),
        ]),
        examples: &[
            Example { summary: "Click a ref", args: r#"{"target":"@e14"}"#, cli: "click @e14" },
            Example {
                summary: "Double click with trusted input",
                args: r#"{"target":"text:\"Row 3\"","count":2,"input":"native"}"#,
                cli: "click 'text:\"Row 3\"' --count 2 --input native",
            },
        ],
        ..interact_spec(
            "click",
            &["click"],
            "Click",
            "Click, double click or right click an element once it is actionable",
            "Use to press buttons and links; the response carries the page diff",
        )
    };
    Command::new(spec, click_handler).with_text(envelope_text)
}

fn click_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let count = whole(&args, "count", 1).clamp(1, 3) as u8;
    let button = text(&args, "button").unwrap_or("left").to_owned();
    let mut engine_args = with_target(base_args(&args), &args);
    engine_args["button"] = json!(button);
    if let Some(modifiers) = args.get("modifiers") {
        engine_args["modifiers"] = modifiers.clone();
    }
    if let Some(offset) = args.get("offset") {
        engine_args["position"] = offset.clone();
    }
    if args.get("force").and_then(Value::as_bool) == Some(true) {
        engine_args["force"] = json!(true);
    }
    let op = if count >= 2 { "dblclick" } else { "click" };
    run_action(ctx, args, responder, "click", op, engine_args, Native::Click { button: button_code(&button), count });
}

pub fn hover() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![target("Element to hover"), input_field()]),
        examples: &[Example { summary: "Open a hover menu", args: r#"{"target":"@e9"}"#, cli: "hover @e9" }],
        ..interact_spec("hover", &["hover"], "Hover", "Move the pointer over an element", "Use for hover menus and tooltips")
    };
    Command::new(spec, |ctx, args, responder| {
        let engine_args = with_target(base_args(&args), &args);
        run_action(ctx, args, responder, "hover", "hover", engine_args, Native::None);
    })
    .with_text(envelope_text)
}

pub fn fill() -> Command {
    let spec = CommandSpec {
        positionals: &["target", "value"],
        params: action_params(vec![
            target("Field to fill"),
            Field::required("value", "New value, or a vault reference such as vault:c4/password", Shape::string()),
            Field::optional("submit", "Press Enter afterwards", Shape::Bool).with_default(json!(false)),
        ]),
        permission: Permission::Interact,
        examples: &[Example {
            summary: "Fill a field by label",
            args: r#"{"target":"label:Title","value":"Crash on resume"}"#,
            cli: "fill label:Title \"Crash on resume\"",
        }],
        ..interact_spec(
            "fill",
            &["fill"],
            "Fill",
            "Set a field's value the way frameworks notice, optionally pressing Enter",
            "Use for text inputs, textareas and rich editors",
        )
    };
    Command::new(spec, fill_handler).with_text(envelope_text)
}

fn fill_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let value = text(&args, "value").unwrap_or_default().to_owned();
    if value.starts_with("vault:") {
        return super::vault::fill_reference(ctx, args, responder);
    }
    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
    let mut engine_args = with_target(base_args(&args), &args);
    engine_args["value"] = json!(value);
    let label = text(&args, "target").unwrap_or_default().to_owned();
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "fill", label.clone(), &args) {
            Ok(action) => action,
            Err(failure) => return responder.send(Err(failure)),
        };
        let tab = live.tab.clone();
        engine::call(
            browser,
            app,
            &tab.clone(),
            "fill",
            engine_args,
            Box::new(move |browser, app, result| {
                if !submit || result.is_err() {
                    return finish(browser, app, action, result.map(shape), responder);
                }
                let filled = result.map(shape).unwrap_or_default();
                engine::call(
                    browser,
                    app,
                    &tab,
                    "press",
                    json!({ "target": label, "key": "Enter" }),
                    Box::new(move |browser, app, pressed| finish(browser, app, action, pressed.map(|_| filled), responder)),
                );
            }),
        );
    });
}

pub fn type_text() -> Command {
    let spec = CommandSpec {
        positionals: &["text"],
        params: action_params(vec![
            Field::required("text", "Text to type one key at a time", Shape::string()),
            optional_target("Field to type into; defaults to the focused element"),
            Field::optional("delay", "Milliseconds between keys", Shape::int_range(0, 1000)),
            input_field(),
        ]),
        examples: &[Example {
            summary: "Type into a search box",
            args: r#"{"text":"usb c hub","target":"@e2","delay":30}"#,
            cli: "type \"usb c hub\" --target @e2 --delay 30",
        }],
        ..interact_spec(
            "type",
            &["type"],
            "Type",
            "Type text key by key into a field",
            "Use for autocomplete, input masks and one-box-per-digit codes; fill is faster otherwise",
        )
    };
    Command::new(spec, type_handler).with_text(envelope_text)
}

fn type_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let value = text(&args, "text").unwrap_or_default().to_owned();
    let native = text(&args, "input") == Some("native");
    let mut engine_args = with_target(base_args(&args), &args);
    if !native {
        engine_args["text"] = json!(value);
        engine_args["delay_ms"] = json!(whole(&args, "delay", 0));
        return run_action(ctx, args, responder, "type", "type", engine_args, Native::None);
    }
    let label = text(&args, "target").unwrap_or_default().to_owned();
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "type", label, &args) {
            Ok(action) => action.native(true),
            Err(failure) => return responder.send(Err(failure)),
        };
        let has_target = engine_args.get("target").is_some();
        let webview = live.webview;
        let typed = move |browser: &mut Browser, app: &mut App, action: Action, responder: Responder| {
            app.native_text(webview, &value);
            finish(browser, app, action, Ok(json!({ "typed": value.chars().count() })), responder);
        };
        if !has_target {
            return typed(browser, app, action, responder);
        }
        engine::call(
            browser,
            app,
            &live.tab,
            "focus",
            engine_args,
            Box::new(move |browser, app, result| match result {
                Ok(_) => typed(browser, app, action, responder),
                Err(failure) => responder.send(Err(failure)),
            }),
        );
    });
}

pub fn parse_combo(combo: &str) -> Result<(Key, Modifiers), String> {
    let parts: Vec<&str> = combo.split('+').filter(|part| !part.is_empty()).collect();
    let Some((last, held)) = parts.split_last() else {
        return Err(format!("empty key {combo:?}"));
    };
    let mut modifiers = Modifiers::default();
    for part in held {
        match part.to_ascii_lowercase().as_str() {
            "shift" => modifiers.shift = true,
            "control" | "ctrl" => modifiers.control = true,
            "alt" | "option" => modifiers.alt = true,
            "meta" | "cmd" | "command" | "controlormeta" => modifiers.meta = true,
            other => return Err(format!("unknown modifier {other}")),
        }
    }
    const NAMED: &[&str] = &[
        "Enter",
        "Tab",
        "Space",
        "Backspace",
        "Escape",
        "Delete",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "ArrowLeft",
        "ArrowRight",
        "ArrowDown",
        "ArrowUp",
    ];
    if let Some(name) = NAMED.iter().find(|name| name.eq_ignore_ascii_case(last)) {
        return Ok((Key::Named(name), modifiers));
    }
    let mut chars = last.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok((Key::Char(c), modifiers)),
        _ => Err(format!("unknown key {last}")),
    }
}

pub fn press() -> Command {
    let spec = CommandSpec {
        positionals: &["keys"],
        params: action_params(vec![
            Field::required("keys", "Keys and chords separated by spaces, such as Enter, Meta+A or Shift+Tab Tab Enter", Shape::string()),
            optional_target("Element to focus first"),
            input_field(),
        ]),
        examples: &[
            Example { summary: "Press Enter", args: r#"{"keys":"Enter"}"#, cli: "press Enter" },
            Example { summary: "Select all in a field", args: r#"{"keys":"Meta+A","target":"@e3"}"#, cli: "press Meta+A --target @e3" },
        ],
        ..interact_spec(
            "press",
            &["press"],
            "Press",
            "Press keys or chords on the focused element or a target",
            "Use for Enter, Escape, shortcuts and keyboard navigation",
        )
    };
    Command::new(spec, press_handler).with_text(envelope_text)
}

fn press_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let keys = text(&args, "keys").unwrap_or_default().to_owned();
    let mut engine_args = with_target(base_args(&args), &args);
    if text(&args, "input") != Some("native") {
        engine_args["key"] = json!(keys);
        return run_action(ctx, args, responder, "press", "press", engine_args, Native::None);
    }
    let combos: Result<Vec<(Key, Modifiers)>, String> = keys.split_whitespace().map(parse_combo).collect();
    let combos = match combos {
        Ok(combos) => combos,
        Err(message) => return responder.send(Err(Failure::Usage(message))),
    };
    let label = keys.clone();
    with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
        let action = match Action::new(browser, live.clone(), "press", label, &args) {
            Ok(action) => action.native(true),
            Err(failure) => return responder.send(Err(failure)),
        };
        let webview = live.webview;
        let send = move |browser: &mut Browser, app: &mut App, action: Action, responder: Responder| {
            for (key, modifiers) in combos {
                app.native_key(webview, key, modifiers);
            }
            finish(browser, app, action, Ok(json!({ "keys": keys })), responder);
        };
        if engine_args.get("target").is_none() {
            return send(browser, app, action, responder);
        }
        engine::call(
            browser,
            app,
            &live.tab,
            "focus",
            engine_args,
            Box::new(move |browser, app, result| match result {
                Ok(_) => send(browser, app, action, responder),
                Err(failure) => responder.send(Err(failure)),
            }),
        );
    });
}

pub fn select() -> Command {
    let spec = CommandSpec {
        positionals: &["target", "values"],
        params: action_params(vec![
            target("Select, combobox or listbox"),
            Field::optional("values", "Option values or labels", Shape::array(Shape::string())),
            Field::optional("labels", "Option labels", Shape::array(Shape::string())),
            Field::optional("indices", "Option positions from 0", Shape::array(Shape::int_min(0))),
        ]),
        examples: &[Example {
            summary: "Choose a country",
            args: r#"{"target":"label:Country","labels":["India"]}"#,
            cli: "select label:Country --labels India",
        }],
        ..interact_spec(
            "select",
            &["select"],
            "Select",
            "Choose options in a native select or a custom listbox",
            "Use for dropdowns; the response lists what was selected",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = with_target(base_args(&args), &args);
        if let Some(indices) = args.get("indices").and_then(Value::as_array).filter(|list| !list.is_empty()) {
            engine_args["indices"] = json!(indices);
        } else {
            let mut wanted: Vec<Value> = Vec::new();
            for key in ["values", "labels"] {
                if let Some(list) = args.get(key).and_then(Value::as_array) {
                    wanted.extend(list.iter().cloned());
                }
            }
            if wanted.is_empty() {
                return responder.send(Err(Failure::Usage("select needs values, labels or indices".into())));
            }
            engine_args["values"] = json!(wanted);
        }
        run_action(ctx, args, responder, "select", "select", engine_args, Native::None);
    })
    .with_text(envelope_text)
}

pub fn set_checked() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            target("Checkbox, radio or switch"),
            Field::optional("checked", "The state to end in", Shape::Bool).with_default(json!(true)),
            input_field(),
        ]),
        examples: &[
            Example {
                summary: "Accept the terms",
                args: r#"{"target":"label:Terms","checked":true}"#,
                cli: "set checked label:Terms --checked",
            },
            Example { summary: "Untick a box", args: r#"{"target":"@e5","checked":false}"#, cli: "set checked @e5 --no-checked" },
        ],
        ..interact_spec(
            "set.checked",
            &["set", "checked"],
            "Set checked",
            "Check or uncheck a checkbox, radio or switch",
            "Use for checkboxes; it does nothing when the state already matches",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let checked = args.get("checked").and_then(Value::as_bool).unwrap_or(true);
        let engine_args = with_target(base_args(&args), &args);
        run_action(
            ctx,
            args,
            responder,
            "set_checked",
            if checked { "check" } else { "uncheck" },
            engine_args,
            Native::Click { button: 0, count: 1 },
        );
    })
    .with_text(envelope_text)
}

pub fn scroll() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            optional_target("Scroll container or element to bring into view"),
            Field::optional("direction", "up, down, left or right", Shape::one_of(DIRECTIONS)),
            Field::optional("amount", "Pixels to scroll", Shape::int_range(1, 100_000)).with_default(json!(600)),
            Field::optional("to", "top or bottom", Shape::one_of(POSITIONS)),
            Field::optional("until", "Keep scrolling until this target appears, or end for the end of an infinite list", Shape::string()),
            Field::optional("max", "Most scroll steps with until", Shape::int_range(1, 200)).with_default(json!(10)),
        ]),
        examples: &[
            Example { summary: "Load an infinite list", args: r#"{"until":"end","max":10}"#, cli: "scroll --until end --max 10" },
            Example { summary: "Scroll down", args: r#"{"direction":"down"}"#, cli: "scroll --direction down" },
        ],
        ..interact_spec(
            "scroll",
            &["scroll"],
            "Scroll",
            "Scroll the page or a container, to a target, or until a list ends",
            "Use for lazy and infinite lists; targets scroll into view on their own when acted on",
        )
    };
    Command::new(spec, scroll_handler).with_text(envelope_text)
}

fn scroll_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let mut engine_args = with_target(base_args(&args), &args);
    if let Some(until) = text(&args, "until") {
        engine_args["until"] = json!(until);
        engine_args["max"] = json!(whole(&args, "max", 10));
        return run_action(ctx, args, responder, "scroll", "scroll_until", engine_args, Native::None);
    }
    let amount = whole(&args, "amount", 600) as f64;
    let (dx, dy) = match text(&args, "direction") {
        Some("up") => (0.0, -amount),
        Some("left") => (-amount, 0.0),
        Some("right") => (amount, 0.0),
        Some(_) => (0.0, amount),
        None if text(&args, "to").is_none() && text(&args, "target").is_none() => (0.0, amount),
        None => (0.0, 0.0),
    };
    engine_args["dx"] = json!(dx);
    engine_args["dy"] = json!(dy);
    if let Some(to) = text(&args, "to") {
        engine_args["to"] = json!(to);
    }
    run_action(ctx, args, responder, "scroll", "scroll", engine_args, Native::None);
}

pub fn mime_of(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    match ext {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        _ => "application/octet-stream",
    }
}

pub fn allowed_upload(roots: &[String], path: &str) -> bool {
    if roots.is_empty() {
        return true;
    }
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    roots.iter().filter_map(|root| std::fs::canonicalize(root).ok()).any(|root| real.starts_with(root))
}

pub fn check_uploads(browser: &Browser, caller: &Caller, paths: &[String]) -> Result<(), CommandError> {
    let roots = &browser.settings.page.upload_roots;
    for path in paths {
        if !std::path::Path::new(path).is_absolute() {
            return Err(CommandError::denied(format!("{path} is not an absolute path")).with_hint("pass an absolute path"));
        }
        guard_file(browser, caller, std::path::Path::new(path))?;
        let meta = std::fs::metadata(path).map_err(|error| CommandError::not_found(format!("{path}: {error}")))?;
        if !meta.is_file() {
            return Err(CommandError::not_found(format!("{path} is not a file")).with_hint("pass a file path"));
        }
        if meta.len() > UPLOAD_LIMIT {
            return Err(CommandError::new(ErrorCode::ResourceLimit, format!("{path} is larger than {UPLOAD_LIMIT} bytes")));
        }
        if !allowed_upload(roots, path) {
            return Err(CommandError::denied(format!("{path} is outside the upload folders")).with_hint("ask the user to approve the path"));
        }
    }
    Ok(())
}

pub fn load_files(browser: &Browser, caller: &Caller, paths: &[String]) -> Result<Vec<Value>, CommandError> {
    check_uploads(browser, caller, paths)?;
    let mut files = Vec::new();
    for path in paths {
        let bytes = read_file(path, UPLOAD_LIMIT)?;
        let name = std::path::Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        files.push(json!({ "name": name, "mime": mime_of(path), "base64": orbweave_sys::base64::encode(&bytes) }));
    }
    Ok(files)
}

pub fn upload() -> Command {
    let spec = CommandSpec {
        positionals: &["target", "files"],
        params: action_params(vec![
            target("File input, dropzone or the button that opens a file chooser"),
            Field::required("files", "Absolute file paths", Shape::array_len(Shape::formatted("path"), 1, Some(20))),
            Field::optional("mode", "auto, input, drop or chooser", Shape::one_of(UPLOAD_MODES)).with_default(json!("auto")),
        ]),
        permission: Permission::Sensitive,
        examples: &[Example {
            summary: "Attach a CV",
            args: r#"{"target":"@e17","files":["/tmp/cv.pdf"]}"#,
            cli: "upload @e17 --files /tmp/cv.pdf",
        }],
        ..interact_spec(
            "upload",
            &["upload"],
            "Upload",
            "Put files into a file input, a dropzone or the native file chooser",
            "Use for file fields; the chooser mode never shows a panel",
        )
    };
    Command::new(spec, upload_handler).with_text(envelope_text)
}

fn upload_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let paths: Vec<String> = args
        .get("files")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let mode = text(&args, "mode").unwrap_or("auto").to_owned();
    if mode == "chooser" {
        if let Err(error) = check_uploads(ctx.browser, ctx.caller, &paths) {
            return responder.fail(error);
        }
        let label = text(&args, "target").unwrap_or_default().to_owned();
        let engine_args = json!({ "target": label, "native": true, "timeout_ms": timeout(&args, ACTION_TIMEOUT) });
        return with_live(ctx, &args.clone(), Access::Write, responder, move |browser, app, live, responder| {
            let action = match Action::new(browser, live.clone(), "upload", label, &args) {
                Ok(action) => action.native(true),
                Err(failure) => return responder.send(Err(failure)),
            };
            browser.page.tab(&live.tab).chooser = Some(paths.iter().map(std::path::PathBuf::from).collect());
            let webview: WebViewId = live.webview;
            let names: Vec<String> = paths
                .iter()
                .map(|path| std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .collect();
            engine::call(
                browser,
                app,
                &live.tab,
                "click",
                engine_args,
                Box::new(move |browser, app, result| {
                    let result = result.map(|value| {
                        if let Some((x, y)) = point_of(&value) {
                            app.native_click(webview, x, y, 0, 1);
                        }
                        json!({ "mode": "chooser", "files": names })
                    });
                    finish(browser, app, action, result, responder);
                }),
            );
        });
    }
    let files = match load_files(ctx.browser, ctx.caller, &paths) {
        Ok(files) => files,
        Err(error) => return responder.fail(error),
    };
    let mut engine_args = with_target(base_args(&args), &args);
    engine_args["files"] = json!(files);
    engine_args["mode"] = json!(mode);
    run_action(ctx, args, responder, "upload", "upload", engine_args, Native::None);
}

pub fn act() -> Command {
    let spec = CommandSpec {
        positionals: &["action", "target"],
        params: action_params(vec![
            Field::required("action", "click, fill, type, press, select, check, hover, scroll, upload or drag", Shape::one_of(ACTIONS)),
            optional_target("Element to act on: @e14, its label, label:Email, or role:button \"Delete\" within \"Ada\""),
            Field::optional("value", "Value for fill", Shape::string()),
            Field::optional("submit", "Press Enter after fill", Shape::Bool),
            Field::optional("text", "Text for type", Shape::string()),
            Field::optional("keys", "Keys for press", Shape::string()),
            Field::optional("values", "Options for select, also for boxes that suggest as you type", Shape::array(Shape::string())),
            Field::optional("checked", "State for check", Shape::Bool),
            Field::optional("direction", "Direction for scroll", Shape::one_of(DIRECTIONS)),
            Field::optional("until", "Scroll until this target or end", Shape::string()),
            Field::optional("files", "Paths for upload", Shape::array(Shape::formatted("path"))),
            Field::optional("to", "Drop target for drag, or top or bottom for scroll", Shape::string()),
            Field::optional("count", "2 for a double click", Shape::int_range(1, 3)),
            input_field(),
        ]),
        examples: &[
            Example { summary: "Click through act", args: r#"{"action":"click","target":"@e14"}"#, cli: "act click @e14" },
            Example {
                summary: "Fill through act",
                args: r#"{"action":"fill","target":"label:Email","value":"ada@example.com"}"#,
                cli: "act fill label:Email --value ada@example.com",
            },
        ],
        ..interact_spec(
            "act",
            &["act"],
            "Act",
            "Run any page action through one tool: click, fill, type, press, select, check, hover, scroll, upload or drag",
            "Use from the small core tool profile instead of the separate action tools",
        )
    };
    Command::new(spec, act_handler).with_text(envelope_text)
}

fn act_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let action = text(&args, "action").unwrap_or("click").to_owned();
    let mut sub = Map::new();
    let copy = |sub: &mut Map<String, Value>, from: &str, to: &str| {
        if let Some(value) = args.get(from) {
            sub.insert(to.into(), value.clone());
        }
    };
    for key in ["tab", "timeout", "settle", "quiet"] {
        copy(&mut sub, key, key);
    }
    let id = match action.as_str() {
        "click" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "count", "count");
            copy(&mut sub, "input", "input");
            "click"
        }
        "fill" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "value", "value");
            copy(&mut sub, "submit", "submit");
            "fill"
        }
        "type" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "text", "text");
            copy(&mut sub, "input", "input");
            "type"
        }
        "press" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "keys", "keys");
            copy(&mut sub, "input", "input");
            "press"
        }
        "select" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "values", "values");
            "select"
        }
        "check" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "checked", "checked");
            "set.checked"
        }
        "hover" => {
            copy(&mut sub, "target", "target");
            "hover"
        }
        "scroll" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "direction", "direction");
            copy(&mut sub, "until", "until");
            copy(&mut sub, "to", "to");
            "scroll"
        }
        "upload" => {
            copy(&mut sub, "target", "target");
            copy(&mut sub, "files", "files");
            "upload"
        }
        _ => {
            copy(&mut sub, "target", "from");
            copy(&mut sub, "to", "to");
            "drag"
        }
    };
    let caller = ctx.caller.clone();
    crate::dispatch::dispatch(ctx.app, ctx.browser, caller, id, Value::Object(sub), responder);
}

pub fn drag() -> Command {
    let spec = CommandSpec {
        positionals: &["from", "to"],
        params: action_params(vec![
            Field::required("from", "Element to drag", Shape::string()),
            Field::required("to", "Element to drop on", Shape::string()),
            Field::optional("mode", "auto, html5, pointer or native", Shape::one_of(DRAG_MODES)).with_default(json!("auto")),
            Field::optional("steps", "Pointer moves between the two points", Shape::int_range(1, 50)).with_default(json!(10)),
        ]),
        examples: &[Example { summary: "Reorder a list", args: r#"{"from":"@e14","to":"@e20"}"#, cli: "drag @e14 @e20" }],
        ..interact_spec(
            "drag",
            &["drag"],
            "Drag",
            "Drag one element onto another with HTML5 or pointer events",
            "Use for sortable lists, kanban boards and drop targets",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mode = text(&args, "mode").unwrap_or("auto");
        if mode == "native" {
            return responder.fail(
                CommandError::unsupported("native drag is not available; pointer events cover most pages").with_hint("drag --mode pointer"),
            );
        }
        let mut engine_args = base_args(&args);
        engine_args["from"] = json!({ "target": text(&args, "from").unwrap_or_default() });
        engine_args["to"] = json!({ "target": text(&args, "to").unwrap_or_default() });
        engine_args["strategy"] = json!(mode);
        engine_args["steps"] = json!(whole(&args, "steps", 10));
        let mut labelled = args.clone();
        labelled["target"] = json!(format!("{} -> {}", text(&args, "from").unwrap_or_default(), text(&args, "to").unwrap_or_default()));
        run_action(ctx, labelled, responder, "drag", "drag", engine_args, Native::None);
    })
    .with_text(envelope_text)
}

pub fn paste() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: action_params(vec![
            target("Field or editor to paste into"),
            Field::optional("text", "Plain text", Shape::string()),
            Field::optional("html", "HTML", Shape::string()),
            Field::optional("files", "Absolute file paths", Shape::array(Shape::formatted("path"))),
        ]),
        examples: &[Example { summary: "Paste text", args: r#"{"target":"@e3","text":"hello"}"#, cli: "paste @e3 --text hello" }],
        ..interact_spec(
            "paste",
            &["paste"],
            "Paste",
            "Paste text, HTML or files into an element without touching the system clipboard",
            "Use for editors that handle paste differently from typing",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = with_target(base_args(&args), &args);
        for key in ["text", "html"] {
            if let Some(value) = text(&args, key) {
                engine_args[key] = json!(value);
            }
        }
        if let Some(paths) = args.get("files").and_then(Value::as_array) {
            let paths: Vec<String> = paths.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            if let Err(error) = super::common::escalate(ctx, "upload", Permission::Sensitive, &args) {
                return responder.fail(error);
            }
            match load_files(ctx.browser, ctx.caller, &paths) {
                Ok(files) => engine_args["files"] = json!(files),
                Err(error) => return responder.fail(error),
            }
        }
        if engine_args.get("text").is_none() && engine_args.get("html").is_none() && engine_args.get("files").is_none() {
            return responder.send(Err(Failure::Usage("paste needs text, html or files".into())));
        }
        run_action(ctx, args, responder, "paste", "paste", engine_args, Native::None);
    })
    .with_text(envelope_text)
}

pub fn dismiss_overlays() -> Command {
    let spec = CommandSpec {
        params: action_params(vec![
            Field::optional("kinds", "cookies, modals, newsletter or all", Shape::array(Shape::one_of(OVERLAY_KINDS))),
            Field::optional("consent", "Answer cookie banners with reject or accept", Shape::one_of(CONSENT)).with_default(json!("reject")),
        ]),
        examples: &[Example {
            summary: "Reject cookie banners",
            args: r#"{"kinds":["cookies"]}"#,
            cli: "dismiss overlays --kinds cookies",
        }],
        ..interact_spec(
            "dismiss.overlays",
            &["dismiss", "overlays"],
            "Dismiss overlays",
            "Close cookie banners, modals and newsletter popups that cover the page",
            "Use when an action fails with not_actionable covered by a banner",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = base_args(&args);
        engine_args["kinds"] = args.get("kinds").cloned().unwrap_or(json!(["all"]));
        engine_args["consent"] = json!(text(&args, "consent").unwrap_or("reject"));
        run_action(ctx, args, responder, "dismiss_overlays", "overlays", engine_args, Native::None);
    })
    .with_text(|value| {
        let closed: Vec<String> = value
            .pointer("/result/closed")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|entry| {
                        let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
                        format!("closed {} ({})", field("kind"), field("action"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut text = if closed.is_empty() { "nothing to close".to_owned() } else { closed.join("\n") };
        let rest = envelope_text(value);
        if let Some((_, tail)) = rest.split_once('\n') {
            text.push('\n');
            text.push_str(tail);
        }
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_buttons_use_dom_button_numbers() {
        assert_eq!(button_code("left"), 0);
        assert_eq!(button_code("middle"), 1);
        assert_eq!(button_code("right"), 2);
    }

    #[test]
    fn chords_parse_into_keys_and_modifiers() {
        let (key, modifiers) = parse_combo("Meta+A").unwrap();
        assert_eq!(key, Key::Char('A'));
        assert!(modifiers.meta && !modifiers.shift);
        assert_eq!(parse_combo("Shift+Tab").unwrap().0, Key::Named("Tab"));
        assert_eq!(parse_combo("enter").unwrap().0, Key::Named("Enter"));
        assert!(parse_combo("Hyper+X").is_err());
        assert!(parse_combo("F13").is_err());
    }

    #[test]
    fn uploads_respect_roots_and_types() {
        assert!(allowed_upload(&[], "/any/where.pdf"));
        assert!(!allowed_upload(&["/work".into()], "/etc/passwd"));
        let root = std::env::temp_dir().join(format!("ow-upload-{}", std::process::id()));
        std::fs::create_dir_all(root.join("inside")).unwrap();
        std::fs::write(root.join("inside/cv.pdf"), b"x").unwrap();
        std::fs::write(root.join("outside.txt"), b"x").unwrap();
        let roots = vec![root.join("inside").display().to_string()];
        assert!(allowed_upload(&roots, &root.join("inside/cv.pdf").display().to_string()));
        assert!(!allowed_upload(&roots, &root.join("inside/../outside.txt").display().to_string()));
        assert!(!allowed_upload(&roots, &root.join("inside/missing.pdf").display().to_string()));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(mime_of("/a/B.PDF"), "application/pdf");
        assert_eq!(mime_of("/a/b.bin"), "application/octet-stream");
    }

    #[test]
    fn engine_points_and_refs_are_shaped() {
        assert_eq!(point_of(&json!({ "point": { "x": 3.5, "y": 4 } })), Some((3.5, 4.0)));
        assert_eq!(point_of(&json!({})), None);
        assert_eq!(shape(json!({ "ref": "e4" })), json!({ "ref": "@e4" }));
    }
}
