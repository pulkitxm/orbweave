use std::time::Duration;

use orbweave_platform::slices::page::{ImageFormat, PrintOptions, Rgba};
use orbweave_platform::{App, Image, Parent, Rect};
use orbweave_registry::{CommandSpec, Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::common::{Access, Live, flag, number, path_field, read_params, spec, target, text, whole, with_live, write_file};
use super::engine;
use crate::browser::Browser;
use crate::browser::hosts::HOST_SIZE;
use crate::command::{Command, Ctx, Responder};
use crate::commands::env::util::guard_file;
use crate::error::{CommandError, Failure};

pub const FORMATS: &[&str] = &["jpeg", "png"];
pub const SCALES: &[&str] = &["css", "device"];
pub const PAPERS: &[&str] = &["letter", "a4", "legal"];
pub const ARCHIVES: &[&str] = &["webarchive", "mhtml"];
const ARCHIVE: &str = if cfg!(any(target_os = "linux", target_os = "windows")) { "mhtml" } else { "webarchive" };
const FULL_PAGE_LIMIT: f64 = 16_000.0;
const GROW_SETTLE: Duration = Duration::from_millis(250);

pub fn commands() -> Vec<Command> {
    vec![screenshot(), pdf(), highlight(), visual_diff(), archive_page()]
}

#[derive(Debug, Clone)]
pub struct ShotOptions {
    pub target: Option<String>,
    pub clip: Option<Rect>,
    pub full_page: bool,
    pub annotate: bool,
}

pub struct Shot {
    pub image: Image,
    pub css_width: f64,
}

fn clip_rect(args: &Value) -> Option<Rect> {
    let clip = args.get("clip")?;
    let n = |key: &str| clip.get(key).and_then(Value::as_f64);
    Some(Rect::new(n("x")?, n("y")?, n("width")?, n("height")?))
}

pub fn shot_options(args: &Value) -> ShotOptions {
    ShotOptions {
        target: text(args, "target").map(str::to_owned),
        clip: clip_rect(args),
        full_page: flag(args, "fullPage", false),
        annotate: flag(args, "annotate", false),
    }
}

type ShotDone = Box<dyn FnOnce(&mut Browser, &mut App, Result<Shot, Failure>)>;

fn rest_frame(browser: &Browser, tab: &str) -> Rect {
    match browser.tabs.live(tab).map(|live| live.parent) {
        Some(Parent::Window(_)) => {
            browser.windows.main().map(|window| window.content).unwrap_or(Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1))
        }
        _ => Rect::new(0.0, 0.0, HOST_SIZE.0, HOST_SIZE.1),
    }
}

pub fn capture(browser: &mut Browser, app: &mut App, live: &Live, options: ShotOptions, done: ShotDone) {
    let tab = live.tab.clone();
    let webview = live.webview;
    let annotate = options.annotate;
    let finish: ShotDone = Box::new(move |browser, app, result| {
        if annotate {
            let id = tab.clone();
            engine::call(
                browser,
                app,
                &id,
                "annotate",
                json!({ "clear": true }),
                Box::new(move |browser, app, _| done(browser, app, result)),
            );
        } else {
            done(browser, app, result);
        }
    });
    let tab = live.tab.clone();
    let start = move |browser: &mut Browser, app: &mut App| {
        if let Some(clip) = options.clip {
            return snap(app, webview, Some(clip), clip.width, finish);
        }
        if let Some(target) = options.target.clone() {
            let args = json!({ "target": target, "scroll_into_view": true });
            return engine::call(
                browser,
                app,
                &tab,
                "rect",
                args,
                Box::new(move |_browser, app, result| match result {
                    Err(failure) => finish(_browser, app, Err(failure)),
                    Ok(value) => {
                        let rect =
                            value.get("rects").and_then(Value::as_array).and_then(|rects| rects.first()).cloned().unwrap_or(json!({}));
                        let n = |key: &str| rect.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                        if n("width") < 1.0 || n("height") < 1.0 {
                            let error = CommandError::new(crate::error::ErrorCode::NotActionable, "the element has no visible box")
                                .with_hint("scroll or wait_for");
                            return finish(_browser, app, Err(Failure::Command(error)));
                        }
                        let area = Rect::new(n("x").max(0.0), n("y").max(0.0), n("width"), n("height"));
                        snap(app, webview, Some(area), area.width, finish);
                    }
                }),
            );
        }
        if options.full_page {
            return engine::call(
                browser,
                app,
                &tab.clone(),
                "page_info",
                json!({}),
                Box::new(move |browser, app, result| {
                    let info = match result {
                        Ok(info) => info,
                        Err(failure) => return finish(browser, app, Err(failure)),
                    };
                    let width = info.pointer("/viewport/width").and_then(Value::as_f64).unwrap_or(HOST_SIZE.0);
                    let height = info.pointer("/scroll/height").and_then(Value::as_f64).unwrap_or(HOST_SIZE.1).clamp(1.0, FULL_PAGE_LIMIT);
                    let rest = rest_frame(browser, &tab);
                    app.set_frame(webview, Rect::new(rest.x, rest.y, width, height));
                    browser.timers.after(
                        GROW_SETTLE,
                        Box::new(move |_browser, app| {
                            app.snapshot(
                                webview,
                                None,
                                Box::new(move |app, image| {
                                    app.set_frame(webview, rest);
                                    crate::browser::with(app, move |browser, app| {
                                        finish(
                                            browser,
                                            app,
                                            image.map(|image| Shot { image, css_width: width }).map_err(Failure::Internal),
                                        );
                                    });
                                }),
                            );
                        }),
                    );
                }),
            );
        }
        let width = rest_frame(browser, &tab).width;
        snap(app, webview, None, width, finish);
    };
    if annotate {
        let id = live.tab.clone();
        engine::call(browser, app, &id, "annotate", json!({}), Box::new(move |browser, app, _| start(browser, app)));
    } else {
        start(browser, app);
    }
}

fn snap(app: &mut App, webview: orbweave_platform::WebViewId, rect: Option<Rect>, css_width: f64, done: ShotDone) {
    app.snapshot(
        webview,
        rect,
        Box::new(move |app, image| {
            crate::browser::with(app, move |browser, app| {
                done(browser, app, image.map(|image| Shot { image, css_width }).map_err(Failure::Internal))
            });
        }),
    );
}

pub fn target_width(shot_width: u32, css_width: f64, scale: &str, max_width: u32) -> u32 {
    let base = if scale == "device" { shot_width } else { (css_width.round() as u32).clamp(1, shot_width.max(1)) };
    base.min(max_width.max(1))
}

pub fn encode(app: &App, shot: &Shot, format: ImageFormat, quality: f64, width: u32) -> Result<(Vec<u8>, u32, u32), Failure> {
    if format == ImageFormat::Png && width == shot.image.width {
        return Ok((shot.image.png.clone(), shot.image.width, shot.image.height));
    }
    let pixels = app.decode_image(&shot.image.png, Some(width)).map_err(unsupported_or_internal)?;
    let bytes = app.encode_image(&pixels, format, quality).map_err(unsupported_or_internal)?;
    Ok((bytes, pixels.width, pixels.height))
}

fn unsupported_or_internal(message: String) -> Failure {
    if message == "unsupported_on_platform" {
        Failure::Command(
            CommandError::unsupported("image processing is not available on this platform").with_hint("screenshot --format png"),
        )
    } else {
        Failure::Internal(message)
    }
}

pub fn screenshot() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("target", "Element to capture; defaults to the viewport", Shape::string()),
            Field::optional("fullPage", "Capture the whole scrollable page", Shape::Bool).with_default(json!(false)),
            Field::optional("format", "jpeg or png; png when the output file ends in .png, else jpeg", Shape::one_of(FORMATS)),
            Field::optional("quality", "JPEG quality from 1 to 100", Shape::int_range(1, 100)).with_default(json!(70)),
            Field::optional("maxWidth", "Largest width in pixels", Shape::int_range(16, 8000)).with_default(json!(1280)),
            Field::optional("scale", "css pixels or device pixels", Shape::one_of(SCALES)).with_default(json!("css")),
            Field::optional("annotate", "Draw ref badges on interactive elements", Shape::Bool).with_default(json!(false)),
            Field::optional(
                "clip",
                "Region in CSS pixels",
                Shape::object(vec![
                    Field::required("x", "Left", Shape::number()),
                    Field::required("y", "Top", Shape::number()),
                    Field::required("width", "Width", Shape::number()),
                    Field::required("height", "Height", Shape::number()),
                ]),
            ),
            path_field("output", "File to write, such as shot.jpg; without it the image comes back inline", false),
        ]),
        output: Shape::object(vec![
            Field::optional("path", "Written file", Shape::string()),
            Field::required("width", "Width in pixels", Shape::integer()),
            Field::required("height", "Height in pixels", Shape::integer()),
            Field::required("format", "Image format", Shape::string()),
            Field::optional("scale", "Device pixels per CSS pixel in the source capture", Shape::number()),
            Field::optional("image", "Inline image with mimeType and base64 data", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[
            Example {
                summary: "Element screenshot to a file",
                args: r#"{"target":"@e6","output":"/tmp/shot.jpg"}"#,
                cli: "screenshot --target @e6 --output /tmp/shot.jpg",
            },
            Example {
                summary: "Annotated viewport",
                args: r#"{"annotate":true,"output":"/tmp/marks.jpg"}"#,
                cli: "screenshot --annotate --output /tmp/marks.jpg",
            },
        ],
        ..spec(
            "screenshot",
            &["screenshot"],
            "page-capture",
            "Screenshot",
            "Capture the viewport, an element or the full page as a small JPEG",
            "Use to see layout or visual state; never to read text, use markdown for that",
        )
    };
    Command::new(spec, take_screenshot).with_text(shot_text)
}

fn take_screenshot(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Err(error) = guard_files(ctx, &args) {
        return responder.fail(error);
    }
    let named_png = text(&args, "output").is_some_and(|path| path.to_ascii_lowercase().ends_with(".png"));
    let format = match text(&args, "format") {
        Some("png") => ImageFormat::Png,
        None if named_png => ImageFormat::Png,
        _ => ImageFormat::Jpeg,
    };
    let quality = whole(&args, "quality", 70) as f64 / 100.0;
    let max_width = u32::try_from(whole(&args, "maxWidth", 1280)).unwrap_or(1280);
    let scale = text(&args, "scale").unwrap_or("css").to_owned();
    let output = text(&args, "output").map(str::to_owned);
    let options = shot_options(&args);
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        let tab = live.tab.clone();
        capture(
            browser,
            app,
            &live,
            options,
            Box::new(move |_browser, app, shot| {
                let shot = match shot {
                    Ok(shot) => shot,
                    Err(failure) => return responder.send(Err(failure)),
                };
                let width = target_width(shot.image.width, shot.css_width, &scale, max_width);
                let (bytes, width, height) = match encode(app, &shot, format, quality, width) {
                    Ok(encoded) => encoded,
                    Err(failure) => return responder.send(Err(failure)),
                };
                let name = if format == ImageFormat::Png { "png" } else { "jpeg" };
                let device = if shot.css_width > 0.0 { f64::from(shot.image.width) / shot.css_width } else { 1.0 };
                let mut value =
                    json!({ "tab": tab, "width": width, "height": height, "format": name, "scale": (device * 100.0).round() / 100.0 });
                match output {
                    Some(path) => match write_file(&path, &bytes) {
                        Ok(path) => value["path"] = json!(path),
                        Err(failure) => return responder.send(Err(failure)),
                    },
                    None => value["image"] = json!({ "mimeType": format!("image/{name}"), "data": orbweave_sys::base64::encode(&bytes) }),
                }
                responder.ok(value);
            }),
        );
    });
}

fn shot_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let n = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let path = field("path");
    let label = if path.is_empty() { "inline".to_owned() } else { path };
    format!("{label} {}x{} {}", n("width"), n("height"), field("format"))
}

pub fn pdf_pages(bytes: &[u8]) -> usize {
    let needle = b"/Type /Page";
    let compact = b"/Type/Page";
    let count = |pattern: &[u8]| {
        bytes.windows(pattern.len() + 1).filter(|window| &window[..pattern.len()] == pattern && window[pattern.len()] != b's').count()
    };
    (count(needle) + count(compact)).max(1)
}

pub fn paper(name: &str, landscape: bool) -> (f64, f64) {
    let (width, height) = match name {
        "a4" => (595.0, 842.0),
        "legal" => (612.0, 1008.0),
        _ => (612.0, 792.0),
    };
    if landscape { (height, width) } else { (width, height) }
}

pub fn pdf() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("paginated", "Split into printed pages; false makes one tall page", Shape::Bool).with_default(json!(true)),
            Field::optional("paper", "letter, a4 or legal", Shape::one_of(PAPERS)).with_default(json!("letter")),
            Field::optional("landscape", "Landscape orientation", Shape::Bool).with_default(json!(false)),
            Field::optional("margins", "Margins in points", Shape::num_range(0.0, 200.0)).with_default(json!(36)),
            Field::optional("background", "Print background colors and images", Shape::Bool).with_default(json!(true)),
            path_field("path", "File to write, such as invoice.pdf", true),
        ]),
        output: Shape::object(vec![
            Field::required("path", "Written file", Shape::string()),
            Field::required("pages", "Page count", Shape::integer()),
            Field::optional("paginated", "The PDF has printed pages", Shape::Bool),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example {
            summary: "Save the page as a PDF",
            args: r#"{"path":"/tmp/invoice.pdf"}"#,
            cli: "pdf --path /tmp/invoice.pdf",
        }],
        ..spec(
            "pdf",
            &["pdf"],
            "page-capture",
            "PDF",
            "Save the page as a PDF file",
            "Use to keep a printable copy of a page such as an invoice",
        )
    };
    Command::new(spec, save_pdf).with_text(|value| {
        let path = value.get("path").and_then(Value::as_str).unwrap_or_default();
        format!("{path} {} pages", value.get("pages").and_then(Value::as_u64).unwrap_or(0))
    })
}

fn save_pdf(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Err(error) = guard_files(ctx, &args) {
        return responder.fail(error);
    }
    let path = text(&args, "path").unwrap_or_default().to_owned();
    let paginated = flag(&args, "paginated", true);
    let landscape = flag(&args, "landscape", false);
    let (paper_width, paper_height) = paper(text(&args, "paper").unwrap_or("letter"), landscape);
    let margin = number(&args, "margins").unwrap_or(36.0);
    let options = PrintOptions { paper_width, paper_height, landscape, margins: [margin; 4], background: flag(&args, "background", true) };
    with_live(ctx, &args, Access::Read, responder, move |_browser, app, live, responder| {
        let tab = live.tab.clone();
        let single = move |app: &mut App, tab: String, path: String, responder: Responder| {
            app.print_pdf(
                live.webview,
                Box::new(move |_app, bytes| {
                    let result = bytes.map_err(Failure::Internal).and_then(|bytes| {
                        write_file(&path, &bytes)
                            .map(|path| json!({ "tab": tab, "path": path, "pages": pdf_pages(&bytes), "paginated": false }))
                    });
                    responder.send(result);
                }),
            );
        };
        if !paginated {
            return single(app, tab, path, responder);
        }
        let file = std::path::PathBuf::from(&path);
        if !file.is_absolute() {
            return responder.send(Err(Failure::Usage(format!("{path} is not an absolute path"))));
        }
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        app.print_to_pdf(
            live.webview,
            options,
            &file.clone(),
            Box::new(move |app, result| match result {
                Ok(()) => {
                    let pages = std::fs::read(&file).map(|bytes| pdf_pages(&bytes)).unwrap_or(1);
                    responder.ok(json!({ "tab": tab, "path": file.display().to_string(), "pages": pages, "paginated": true }));
                }
                Err(_) => single(app, tab, path, responder),
            }),
        );
    });
}

pub fn highlight() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![
            target("Element to outline"),
            Field::optional("label", "Caption next to the box", Shape::string()),
            Field::optional("color", "CSS color", Shape::string()),
            Field::optional("duration", "Milliseconds to show it", Shape::int_range(0, 60_000)).with_default(json!(1500)),
        ]),
        output: Shape::object(vec![Field::required("ok", "Drawn", Shape::Bool), Field::optional("ref", "Ref", Shape::string())]),
        permission: Permission::Interact,
        effects: Effects::WRITE,
        examples: &[Example {
            summary: "Point at the export button",
            args: r#"{"target":"@e12","label":"Export"}"#,
            cli: "highlight @e12 --label Export",
        }],
        ..spec(
            "highlight",
            &["highlight"],
            "page-capture",
            "Highlight",
            "Draw a box around an element for people watching or for demos",
            "Use when a person should see what the agent is about to use",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let mut engine_args = json!({ "target": text(&args, "target").unwrap_or_default(), "duration_ms": whole(&args, "duration", 1500) });
        for key in ["label", "color"] {
            if let Some(value) = text(&args, key) {
                engine_args[key] = json!(value);
            }
        }
        super::reading::engine_read(ctx, &args, responder, "highlight", engine_args, |_, _, value| {
            Ok(json!({ "ok": true, "ref": value.get("ref").and_then(Value::as_str).map(super::common::display_ref) }))
        });
    })
    .with_text(|value| format!("highlighted {}", value.get("ref").and_then(Value::as_str).unwrap_or_default()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub ratio: f64,
    pub changed: u64,
    pub boxes: Vec<[u32; 4]>,
}

pub fn compare(baseline: &Rgba, current: &Rgba, threshold: f64) -> (Comparison, Rgba) {
    let width = baseline.width.min(current.width);
    let height = baseline.height.max(current.height);
    let mut marked = Rgba::new(baseline.width.max(current.width), height);
    marked.blit(current, 0, 0);
    let limit = (threshold.clamp(0.0, 1.0) * 255.0 * 3.0) as u32;
    let cell = 64u32;
    let columns = baseline.width.max(current.width).div_ceil(cell);
    let rows = height.div_ceil(cell);
    let mut cells = vec![false; (columns * rows) as usize];
    let mut changed = 0u64;
    for y in 0..height {
        for x in 0..baseline.width.max(current.width) {
            let inside = x < width && y < baseline.height.min(current.height);
            let differs = if inside {
                let a = baseline.pixel(x, y);
                let b = current.pixel(x, y);
                let delta: u32 = (0..3).map(|i| u32::from(a[i].abs_diff(b[i]))).sum();
                delta > limit
            } else {
                true
            };
            if differs {
                changed += 1;
                cells[((y / cell) * columns + x / cell) as usize] = true;
                marked.set_pixel(x, y, [255, 0, 64, 255]);
            }
        }
    }
    let total = u64::from(baseline.width.max(current.width)) * u64::from(height);
    let mut boxes = Vec::new();
    for row in 0..rows {
        let mut column = 0;
        while column < columns {
            if cells[(row * columns + column) as usize] {
                let start = column;
                while column < columns && cells[(row * columns + column) as usize] {
                    column += 1;
                }
                boxes.push([start * cell, row * cell, (column - start) * cell, cell]);
            } else {
                column += 1;
            }
        }
    }
    boxes.truncate(20);
    let ratio = if total == 0 { 0.0 } else { changed as f64 / total as f64 };
    (Comparison { ratio: (ratio * 10_000.0).round() / 10_000.0, changed, boxes }, marked)
}

pub fn visual_diff() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            path_field("baseline", "Baseline image file (PNG or JPEG)", true),
            Field::optional("target", "Element to compare; defaults to the viewport", Shape::string()),
            Field::optional("threshold", "Per-pixel color difference from 0 to 1 that counts as a change", Shape::num_range(0.0, 1.0))
                .with_default(json!(0.1)),
            path_field("output", "Where to write the diff image (PNG)", false),
        ]),
        output: Shape::object(vec![
            Field::required("ratio", "Changed pixel ratio", Shape::number()),
            Field::required("changedPixels", "Changed pixels", Shape::integer()),
            Field::required("boxes", "Changed regions as [x, y, width, height]", Shape::array(Shape::Any)),
            Field::optional("path", "Diff image", Shape::string()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example {
            summary: "Compare with a baseline",
            args: r#"{"baseline":"/tmp/before.png"}"#,
            cli: "visual diff --baseline /tmp/before.png",
        }],
        ..spec(
            "visual.diff",
            &["visual", "diff"],
            "page-capture",
            "Visual diff",
            "Compare the page with a baseline image",
            "Use to check whether a change altered how a page looks",
        )
    };
    Command::new(spec, diff_handler).with_text(|value| {
        let ratio = value.get("ratio").and_then(Value::as_f64).unwrap_or(0.0);
        let boxes = value.get("boxes").and_then(Value::as_array).map_or(0, Vec::len);
        let path = value.get("path").and_then(Value::as_str).map(|path| format!(" diff {path}")).unwrap_or_default();
        format!("changed {:.2}% in {boxes} regions{path}", ratio * 100.0)
    })
}

fn diff_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    if let Err(error) = guard_files(ctx, &args) {
        return responder.fail(error);
    }
    let baseline = match super::common::read_file(text(&args, "baseline").unwrap_or_default(), 64 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(error) => return responder.fail(error),
    };
    let threshold = number(&args, "threshold").unwrap_or(0.1);
    let output = text(&args, "output").map(str::to_owned);
    let options = ShotOptions { target: text(&args, "target").map(str::to_owned), clip: None, full_page: false, annotate: false };
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        let tab = live.tab.clone();
        capture(
            browser,
            app,
            &live,
            options,
            Box::new(move |_browser, app, shot| {
                let result = shot.and_then(|shot| {
                    let base = app.decode_image(&baseline, None).map_err(unsupported_or_internal)?;
                    let current = app.decode_image(&shot.image.png, Some(base.width)).map_err(unsupported_or_internal)?;
                    let (comparison, marked) = compare(&base, &current, threshold);
                    let mut value =
                        json!({ "tab": tab, "ratio": comparison.ratio, "changedPixels": comparison.changed, "boxes": comparison.boxes });
                    if let Some(path) = output {
                        let png = app.encode_image(&marked, ImageFormat::Png, 1.0).map_err(unsupported_or_internal)?;
                        value["path"] = json!(write_file(&path, &png)?);
                    }
                    Ok(value)
                });
                responder.send(result);
            }),
        );
    });
}

fn guard_files(ctx: &Ctx<'_>, args: &Value) -> Result<(), CommandError> {
    let named = ["output", "path", "baseline"].into_iter().filter_map(|name| text(args, name)).map(std::path::Path::new);
    named.filter(|path| path.is_absolute()).try_for_each(|path| guard_file(ctx.browser, ctx.caller, path))
}

pub fn archive_page() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("format", "webarchive or mhtml", Shape::one_of(ARCHIVES)).with_default(json!(ARCHIVE)),
            path_field("path", "File to write", true),
        ]),
        output: Shape::object(vec![
            Field::required("path", "Written file", Shape::string()),
            Field::required("bytes", "File size", Shape::integer()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example {
            summary: "Archive the page",
            args: r#"{"path":"/tmp/page.webarchive"}"#,
            cli: "archive page --path /tmp/page.webarchive",
        }],
        ..spec(
            "archive.page",
            &["archive", "page"],
            "page-capture",
            "Archive page",
            "Save the page with its resources as one file",
            "Use to keep an offline copy of a page",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        if let Some(format) = text(&args, "format").filter(|format| *format != ARCHIVE) {
            return responder.fail(
                CommandError::unsupported(format!("the {format} format is not available on this engine"))
                    .with_hint(format!("archive page --format {ARCHIVE}")),
            );
        }
        if let Err(error) = guard_files(ctx, &args) {
            return responder.fail(error);
        }
        let path = text(&args, "path").unwrap_or_default().to_owned();
        with_live(ctx, &args, Access::Read, responder, move |_browser, app, live, responder| {
            let tab = live.tab.clone();
            app.web_archive(
                live.webview,
                Box::new(move |_app, bytes| {
                    let result = bytes.map_err(|message| {
                        if message == "unsupported_on_platform" {
                            Failure::Command(CommandError::unsupported("web archives are not available here").with_hint("pdf"))
                        } else {
                            Failure::Internal(message)
                        }
                    });
                    responder.send(
                        result.and_then(|bytes| {
                            write_file(&path, &bytes).map(|path| json!({ "tab": tab, "path": path, "bytes": bytes.len() }))
                        }),
                    );
                }),
            );
        });
    })
    .with_text(|value| {
        format!(
            "{} {} bytes",
            value.get("path").and_then(Value::as_str).unwrap_or_default(),
            value.get("bytes").and_then(Value::as_u64).unwrap_or(0)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_scale_and_cap() {
        assert_eq!(target_width(2560, 1280.0, "css", 1280), 1280);
        assert_eq!(target_width(2560, 1280.0, "device", 4000), 2560);
        assert_eq!(target_width(2560, 1280.0, "css", 800), 800);
        assert_eq!(target_width(400, 800.0, "css", 1280), 400);
    }

    #[test]
    fn paper_sizes_swap_for_landscape() {
        assert_eq!(paper("a4", false), (595.0, 842.0));
        assert_eq!(paper("letter", true), (792.0, 612.0));
    }

    #[test]
    fn pdf_pages_are_counted_without_the_pages_tree() {
        let pdf = b"<< /Type /Pages /Count 2 >> << /Type /Page >> << /Type/Page >>";
        assert_eq!(pdf_pages(pdf), 2);
        assert_eq!(pdf_pages(b"nothing"), 1);
    }

    #[test]
    fn comparisons_find_changed_regions() {
        let base = Rgba::new(128, 64);
        let mut current = Rgba::new(128, 64);
        for y in 0..10 {
            for x in 70..80 {
                current.set_pixel(x, y, [0, 0, 0, 255]);
            }
        }
        let (same, _) = compare(&base, &base, 0.1);
        assert_eq!(same.changed, 0);
        assert!(same.boxes.is_empty());
        let (changed, marked) = compare(&base, &current, 0.1);
        assert_eq!(changed.changed, 100);
        assert_eq!(changed.boxes, vec![[64, 0, 64, 64]]);
        assert_eq!(marked.pixel(75, 5), [255, 0, 64, 255]);
        assert!(changed.ratio > 0.0);
    }
}
