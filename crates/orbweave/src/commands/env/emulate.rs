use orbweave_platform::slices::env::NativeEmulation;
use orbweave_platform::{App, Rect, World};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Map, Value, json};

use super::util::{self, flag, num, text};
use super::{push_config, spec, tab_param};
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

pub const SCHEMES: &[&str] = &["light", "dark"];
pub const MEDIA: &[&str] = &["screen", "print"];
pub const MOTION: &[&str] = &["reduce", "no-preference"];
const RESIZE_WAIT_MS: u32 = 2000;

pub fn commands() -> Vec<Command> {
    vec![emulate(), viewport_set()]
}

fn emulate() -> Command {
    let spec = spec(
        "emulate",
        "Emulate page conditions",
        "Change a tab's color scheme, media, user agent, motion, locale, timezone, location or zoom",
        "Use to check dark mode, print styles, another locale or a location-aware page",
        "emulation",
        &["emulate"],
        &[],
        vec![
            Field::optional("colorScheme", "light or dark", Shape::one_of(SCHEMES)),
            Field::optional("userAgent", "User agent string; an empty string restores the default", Shape::string()),
            Field::optional("media", "screen or print", Shape::one_of(MEDIA)),
            Field::optional("reducedMotion", "reduce or no-preference", Shape::one_of(MOTION)),
            Field::optional(
                "geolocation",
                "Position the page sees",
                Shape::object(vec![
                    Field::required("latitude", "Degrees north", Shape::num_range(-90.0, 90.0)),
                    Field::required("longitude", "Degrees east", Shape::num_range(-180.0, 180.0)),
                    Field::optional("accuracy", "Meters", Shape::number()),
                ]),
            ),
            Field::optional("locale", "BCP 47 locale such as de-DE", Shape::string()),
            Field::optional(
                "timezone",
                "IANA timezone such as Europe/Berlin, for formatted dates and the offset; getHours and the like keep the system zone",
                Shape::string(),
            ),
            Field::optional("javascript", "Run page scripts", Shape::Bool),
            Field::optional("zoom", "Page zoom factor", Shape::num_range(0.25, 5.0)),
            Field::optional("reset", "Clear every emulation on the tab first", Shape::Bool).with_default(json!(false)),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("applied", "Settings now in effect", Shape::array(Shape::string())),
            Field::required("unsupported", "Settings this engine cannot apply", Shape::array(Shape::string())),
            Field::required(
                "pageLevel",
                "Settings applied by page overrides, which scripts that cache values early may miss",
                Shape::array(Shape::string()),
            ),
        ]),
        Permission::Manage,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example { summary: "Dark mode", args: r#"{"colorScheme":"dark"}"#, cli: "emulate --color-scheme dark" },
            Example {
                summary: "German locale in Berlin",
                args: r#"{"locale":"de-DE","timezone":"Europe/Berlin"}"#,
                cli: "emulate --locale de-DE --timezone Europe/Berlin",
            },
            Example { summary: "Print styles", args: r#"{"media":"print"}"#, cli: "emulate --media print" },
            Example { summary: "Back to normal", args: r#"{"reset":true}"#, cli: "emulate --reset" },
        ],
    );
    Command::new(spec, emulate_handler).with_text(emulation_line)
}

fn emulation_line(value: &Value) -> String {
    let parts: Vec<String> = [("applied", "applied"), ("pageLevel", "page-level:"), ("unsupported", "unsupported here:")]
        .into_iter()
        .filter_map(|(key, label)| {
            let names: Vec<&str> = value[key].as_array()?.iter().filter_map(Value::as_str).collect();
            (!names.is_empty()).then(|| format!("{label} {}", names.join(", ")))
        })
        .collect();
    if parts.is_empty() { "no emulation".to_owned() } else { parts.join("; ") }
}

fn emulate_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (tab, webview) = match util::target(ctx, &args, Permission::Manage) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    let config = ctx.browser.env.configs.entry(tab.clone()).or_default();
    let scripts_were_off = config.native.javascript == Some(false);
    let mut native = NativeEmulation::default();
    if flag(&args, "reset") == Some(true) {
        let had_zoom = config.zoom.take().is_some();
        config.native = NativeEmulation::default();
        config.emulation = None;
        native.reset_appearance = true;
        native.user_agent = Some(String::new());
        native.print = Some(false);
        if had_zoom {
            ctx.app.set_zoom(webview, 1.0);
        }
    }
    let mut applied = Vec::new();
    let mut page_level = Vec::new();
    let mut unsupported: Vec<String> = Vec::new();
    if let Some(scheme) = text(&args, "colorScheme") {
        native.dark = Some(scheme == "dark");
        config.native.dark = native.dark;
        applied.push("colorScheme");
    }
    if let Some(agent) = args.get("userAgent").and_then(Value::as_str) {
        native.user_agent = Some(agent.to_owned());
        config.native.user_agent = (!agent.is_empty()).then(|| agent.to_owned());
        applied.push("userAgent");
    }
    if let Some(media) = text(&args, "media") {
        native.print = Some(media == "print");
        config.native.print = native.print;
        applied.push("media");
    }
    let mut page = config.emulation.clone().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    for (key, name) in [("reducedMotion", "reducedMotion"), ("locale", "locale"), ("timezone", "timezone"), ("geolocation", "geolocation")]
    {
        if let Some(value) = args.get(key).filter(|value| !value.is_null()) {
            page.insert(name.into(), value.clone());
            page_level.push(name);
        }
    }
    if let Some(motion) = text(&args, "reducedMotion") {
        native.reduced_motion = Some(motion == "reduce");
        config.native.reduced_motion = native.reduced_motion;
    }
    let javascript = flag(&args, "javascript");
    if let Some(enabled) = javascript {
        native.javascript = Some(enabled);
        config.native.javascript = (!enabled).then_some(false);
        applied.push("javascript");
    } else if flag(&args, "reset") == Some(true) {
        native.javascript = Some(true);
    }
    let zoom = num(&args, "zoom");
    if let Some(zoom) = zoom {
        config.zoom = Some(zoom);
        applied.push("zoom");
    }
    config.emulation = (!page.is_empty()).then(|| Value::Object(page.clone()));
    let scripts_off = config.native.javascript == Some(false);
    unsupported.extend(ctx.app.env_emulate(webview, &native).into_iter().map(str::to_owned));
    if let Some(zoom) = zoom {
        ctx.app.set_zoom(webview, zoom);
    }
    push_config(ctx.browser, ctx.app, &tab);
    if scripts_were_off != scripts_off && !unsupported.iter().any(|item| item == "javascript") {
        ctx.app.reload(webview);
    }
    let applied: Vec<&str> = applied.into_iter().filter(|name| !unsupported.iter().any(|item| item == name)).collect();
    responder.ok(json!({ "applied": applied, "unsupported": unsupported, "pageLevel": page_level_names(&page, &page_level) }));
}

fn page_level_names(page: &Map<String, Value>, changed: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = page.keys().cloned().collect();
    for name in changed {
        if !names.iter().any(|existing| existing == name) {
            names.push((*name).to_owned());
        }
    }
    names
}

fn viewport_set() -> Command {
    let spec = spec(
        "viewport.set",
        "Set viewport",
        "Resize a tab's viewport and optionally its device pixel ratio",
        "Use to check a responsive layout or take screenshots at a fixed size",
        "emulation",
        &["viewport", "set"],
        &[],
        vec![
            Field::required("width", "Viewport width in CSS pixels", Shape::int_range(200, 7680)),
            Field::required("height", "Viewport height in CSS pixels", Shape::int_range(200, 4320)),
            Field::optional("dpr", "Device pixel ratio", Shape::num_range(1.0, 4.0)),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("ok", "The viewport changed", Shape::Bool),
            Field::required("width", "Width the page now reports", Shape::integer()),
            Field::required("height", "Height the page now reports", Shape::integer()),
            Field::required("dpr", "devicePixelRatio the page now reports", Shape::number()),
            Field::required("unsupported", "Settings this engine cannot apply", Shape::array(Shape::string())),
        ]),
        Permission::Interact,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example { summary: "Laptop size", args: r#"{"width":1280,"height":800}"#, cli: "viewport set --width 1280 --height 800" },
            Example {
                summary: "Phone size at 3x",
                args: r#"{"width":390,"height":844,"dpr":3}"#,
                cli: "viewport set --width 390 --height 844 --dpr 3",
            },
        ],
    );
    Command::new(spec, viewport_handler).with_text(|value| {
        let mut line = format!("viewport {}x{} at {}x", value["width"], value["height"], value["dpr"]);
        if let Some(items) = value["unsupported"].as_array().filter(|items| !items.is_empty()) {
            line.push_str(&format!("; unsupported here: {}", items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
        }
        line
    })
}

fn viewport_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (tab, webview) = match util::target(ctx, &args, Permission::Interact) {
        Ok(found) => found,
        Err(error) => return responder.fail(error),
    };
    if !ctx.browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.background) {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("{tab} is shown in the person's window and follows its size"))
                .with_hint("open a background tab with tab_open --bg, then viewport_set"),
        );
    }
    let width = num(&args, "width").unwrap_or(1280.0);
    let height = num(&args, "height").unwrap_or(800.0);
    let dpr = num(&args, "dpr");
    let config = ctx.browser.env.configs.entry(tab).or_default();
    config.viewport = Some((width, height));
    let mut unsupported: Vec<String> = Vec::new();
    if let Some(dpr) = dpr {
        config.native.device_scale = Some(dpr);
        let native = NativeEmulation { device_scale: Some(dpr), ..NativeEmulation::default() };
        unsupported.extend(ctx.app.env_emulate(webview, &native).into_iter().map(str::to_owned));
    }
    ctx.app.set_frame(webview, Rect::new(0.0, 0.0, width, height));
    measure(ctx.app, webview, (width, height), unsupported, responder);
}

fn measure_script(width: f64, height: f64) -> String {
    format!(
        "const limit = performance.now() + {RESIZE_WAIT_MS}; do {{ await new Promise((resolve) => requestAnimationFrame(() => resolve())); }} while ((innerWidth !== {width} || innerHeight !== {height}) && performance.now() < limit); return {{ width: innerWidth, height: innerHeight, dpr: devicePixelRatio }};"
    )
}

fn measure(
    app: &mut App,
    webview: orbweave_platform::WebViewId,
    (width, height): (f64, f64),
    unsupported: Vec<String>,
    responder: Responder,
) {
    util::eval(
        app,
        webview,
        World::Agent,
        &measure_script(width, height),
        Box::new(move |_: &mut Browser, _: &mut App, result| match result {
            Ok(value) => responder.ok(
                json!({ "ok": true, "width": value["width"], "height": value["height"], "dpr": value["dpr"], "unsupported": unsupported }),
            ),
            Err(error) => {
                responder.fail(CommandError::new(ErrorCode::NotActionable, format!("the page did not report its viewport: {error}")))
            }
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_names_every_kind_of_emulation() {
        let line = |applied: &[&str], page: &[&str], unsupported: &[&str]| {
            emulation_line(&json!({ "applied": applied, "pageLevel": page, "unsupported": unsupported }))
        };
        assert_eq!(line(&[], &[], &[]), "no emulation");
        assert_eq!(line(&[], &["locale", "timezone"], &[]), "page-level: locale, timezone");
        assert_eq!(line(&["zoom"], &["locale"], &["media"]), "applied zoom; page-level: locale; unsupported here: media");
    }

    #[test]
    fn page_level_names_keep_existing_overrides() {
        let mut page = Map::new();
        page.insert("locale".into(), json!("de-DE"));
        assert_eq!(page_level_names(&page, &["timezone"]), vec!["locale".to_string(), "timezone".to_string()]);
    }
}
