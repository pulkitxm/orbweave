use orbweave_platform::App;
use orbweave_registry::{CommandSpec, Example, Field, Shape};
use serde_json::{Map, Value, json};

use super::common::{
    Access, Live, display_ref, flag, optional_target, read_params, spec, strip_css, target, text, whole, with_live, with_woke, within_field,
};
use super::engine;
use crate::browser::Browser;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, Failure};

pub const MODES: &[&str] = &["interactive", "full", "outline"];
pub const READABILITY: &[&str] = &["auto", "on", "off"];
pub const LINKS: &[&str] = &["inline", "refs", "none"];
pub const IMAGES: &[&str] = &["alt", "none"];
pub const AUTO_KINDS: &[&str] = &["tables", "lists", "jsonld", "meta", "all"];

pub fn commands() -> Vec<Command> {
    vec![
        snapshot(),
        find(),
        text_command(),
        markdown(),
        page_info(),
        describe(),
        extract(),
        extract_auto(),
        links(),
        search_text(),
        frames_list(),
        html(),
        ax_native(),
    ]
}

type Shaper = fn(&mut Browser, &Live, Value) -> Result<Value, Failure>;

pub fn engine_read<F>(ctx: &mut Ctx<'_>, args: &Value, responder: Responder, op: &'static str, engine_args: Value, shape: F)
where
    F: FnOnce(&mut Browser, &Live, Value) -> Result<Value, Failure> + 'static,
{
    with_live(ctx, args, Access::Read, responder, move |browser, app, live, responder| {
        let tab = live.tab.clone();
        engine::call(
            browser,
            app,
            &tab,
            op,
            engine_args,
            Box::new(move |browser, _app, result| {
                responder.send(result.and_then(|value| shape(browser, &live, value)).map(|value| with_woke(value, &live)));
            }),
        );
    });
}

fn with_target(mut engine_args: Value, args: &Value, key: &str) -> Value {
    if let Some(target) = text(args, key) {
        engine_args["target"] = json!(target);
    }
    engine_args
}

fn snapshot_output() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Tab id", Shape::string()),
        Field::required("id", "Snapshot id such as s41, the base for later diffs", Shape::string()),
        Field::required("text", "Snapshot text", Shape::string()),
        Field::optional("refs", "Number of refs", Shape::integer()),
        Field::optional("truncated", "Nodes were left out", Shape::Bool),
        Field::optional("diff", "The text is a diff", Shape::Bool),
        Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
    ])
}

pub fn snapshot() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("mode", "interactive, full or outline", Shape::one_of(MODES)).with_default(json!("interactive")),
            within_field(),
            Field::optional("depth", "Maximum nesting depth", Shape::int_range(1, 200)),
            Field::optional("viewport", "Only what is on screen", Shape::Bool).with_default(json!(false)),
            Field::optional("frames", "Inline same-origin frames", Shape::Bool).with_default(json!(true)),
            Field::optional("diff", "full, auto (a full snapshot) or since:s41 for changes since s41", Shape::string())
                .with_default(json!("auto")),
            Field::optional("maxTokens", "Fold the deepest subtrees until the text fits", Shape::int_min(50)),
        ]),
        output: snapshot_output(),
        examples: &[
            Example { summary: "Interactive snapshot", args: r#"{}"#, cli: "snapshot" },
            Example {
                summary: "Outline of a large page",
                args: r#"{"mode":"outline","maxTokens":800}"#,
                cli: "snapshot --mode outline --max-tokens 800",
            },
            Example { summary: "Changes since s41", args: r#"{"diff":"since:s41","tab":"t3"}"#, cli: "snapshot --diff since:s41 --tab t3" },
        ],
        ..spec(
            "snapshot",
            &["snapshot"],
            "page-reading",
            "Snapshot",
            "Outline the page with refs such as @e12 on everything you can act on",
            "Use to discover what is on a page; prefer find when you know what you want",
        )
    };
    Command::new(spec, take_snapshot).with_text(snapshot_text)
}

fn take_snapshot(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let mode = text(&args, "mode").unwrap_or("interactive");
    let mut engine_args = json!({
        "interactive": mode != "full",
        "outline": mode == "outline",
        "viewport_only": flag(&args, "viewport", false),
    });
    if let Some(depth) = args.get("depth").and_then(Value::as_u64) {
        engine_args["max_depth"] = json!(depth);
    }
    if let Some(tokens) = args.get("maxTokens").and_then(Value::as_u64) {
        engine_args["max_tokens"] = json!(tokens);
    }
    engine_args = with_target(engine_args, &args, "within");
    match text(&args, "diff").unwrap_or("auto") {
        "auto" | "full" => {}
        since => match since.strip_prefix("since:").map(|id| id.trim_start_matches('s')).and_then(|id| id.parse::<u64>().ok()) {
            Some(base) => engine_args["diff_from"] = json!(base),
            None => return responder.send(Err(Failure::Usage(format!("diff must be auto, full or since:s41, got {since:?}")))),
        },
    }
    engine_read(ctx, &args, responder, "snapshot", engine_args, shape_snapshot);
}

fn shape_snapshot(browser: &mut Browser, live: &Live, value: Value) -> Result<Value, Failure> {
    engine::remember(browser, &live.tab, &value);
    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    let body = engine::label_snapshot(value.get("text").and_then(Value::as_str).unwrap_or_default(), &live.tab);
    Ok(json!({
        "tab": live.tab,
        "id": format!("s{id}"),
        "text": body,
        "refs": value.get("refs").cloned().unwrap_or(json!(0)),
        "truncated": value.get("truncated").cloned().unwrap_or(json!(false)),
        "diff": value.get("diff").cloned().unwrap_or(json!(false)),
    }))
}

fn snapshot_text(value: &Value) -> String {
    let mut out = value.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
    if value.get("woke").and_then(Value::as_bool) == Some(true) {
        out.push_str("\n(woke: the tab reloaded, refs are new)");
    }
    out
}

pub fn find() -> Command {
    let spec = CommandSpec {
        positionals: &["query"],
        params: read_params(vec![
            Field::required(
                "query",
                "Target such as role:button \"Save\", role:button \"Delete\" within \"Ada\", or plain words",
                Shape::string(),
            ),
            Field::optional("limit", "Most matches to return", Shape::int_range(1, 50)).with_default(json!(5)),
            within_field(),
        ]),
        output: Shape::object(vec![
            Field::required(
                "matches",
                "Ranked matches",
                Shape::array(Shape::object(vec![
                    Field::required("ref", "Ref such as @e31", Shape::string()),
                    Field::required("line", "Snapshot line of the element", Shape::string()),
                    Field::optional("why", "Why it matched", Shape::string()),
                ])),
            ),
            Field::required("total", "All matches before the limit", Shape::integer()),
            Field::optional("near", "Similar elements when nothing matched", Shape::array(Shape::string())),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[
            Example { summary: "Find the export button", args: r#"{"query":"export"}"#, cli: "find export" },
            Example { summary: "Find by role and name", args: r#"{"query":"role:button \"Save\""}"#, cli: "find 'role:button \"Save\"'" },
        ],
        ..spec(
            "find",
            &["find"],
            "page-reading",
            "Find",
            "Find elements by target syntax or plain words, ranked",
            "Use when you know what you want; it costs far less than a snapshot",
        )
    };
    Command::new(spec, find_handler).with_text(find_text)
}

fn find_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let mut engine_args = json!({ "query": text(&args, "query").unwrap_or_default(), "limit": whole(&args, "limit", 5) });
    if let Some(within) = text(&args, "within") {
        engine_args["within"] = json!(within);
    }
    engine_read(ctx, &args, responder, "find", engine_args, shape_find);
}

pub fn shape_find(_browser: &mut Browser, live: &Live, value: Value) -> Result<Value, Failure> {
    let matches: Vec<Value> = value
        .get("matches")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|hit| {
                    let reference = display_ref(hit.get("ref").and_then(Value::as_str).unwrap_or_default());
                    let line = hit.get("line").and_then(Value::as_str).unwrap_or_default().replace(&format!(" {reference}"), "");
                    json!({ "ref": reference, "line": line, "why": hit.get("why").cloned().unwrap_or(Value::Null) })
                })
                .collect()
        })
        .unwrap_or_default();
    let total = value.get("total").cloned().unwrap_or(json!(matches.len()));
    let mut out = json!({ "tab": live.tab, "matches": matches, "total": total });
    if let Some(near) = value.get("near").filter(|near| near.as_array().is_some_and(|near| !near.is_empty())) {
        out["near"] = near.clone();
    }
    Ok(out)
}

pub fn find_text(value: &Value) -> String {
    let Some(matches) = value.get("matches").and_then(Value::as_array) else { return String::new() };
    if matches.is_empty() {
        let near: Vec<&str> =
            value.get("near").and_then(Value::as_array).map(|near| near.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        return if near.is_empty() { "no matches".into() } else { format!("no matches; close to it: {}", near.join("; ")) };
    }
    matches
        .iter()
        .map(|hit| {
            let field = |key: &str| hit.get(key).and_then(Value::as_str).unwrap_or_default();
            if field("why").is_empty() {
                format!("{} {}", field("ref"), field("line"))
            } else {
                format!("{} {} ({})", field("ref"), field("line"), field("why"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn chunk_output(key: &'static str, description: &'static str) -> Shape {
    Shape::object(vec![
        Field::required(key, description, Shape::string()),
        Field::optional("truncated", "More text follows", Shape::Bool),
        Field::optional("nextPage", "Page number that continues the text", Shape::integer()),
        Field::optional("length", "Full length in characters", Shape::integer()),
        Field::optional("tab", "Tab id", Shape::string()),
        Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
    ])
}

pub fn text_command() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![
            optional_target("Element to read; defaults to the page"),
            Field::optional("maxChars", "Character cap", Shape::int_range(100, 200_000)).with_default(json!(4000)),
            Field::optional("page", "Page of a long text, from 1", Shape::int_min(1)).with_default(json!(1)),
        ]),
        output: chunk_output("text", "Visible text"),
        examples: &[Example { summary: "Read one element", args: r#"{"target":"@e30"}"#, cli: "text @e30" }],
        ..spec(
            "text",
            &["text"],
            "page-reading",
            "Text",
            "Read the visible text of an element or the page",
            "Use for plain text; use markdown when structure matters",
        )
    };
    Command::new(spec, read_text).with_text(|value| chunk_text(value, "text"))
}

fn paging(args: &Value, default_max: u64) -> (u64, u64) {
    let max = whole(args, "maxChars", default_max);
    let page = whole(args, "page", 1).max(1);
    (max, (page - 1) * max)
}

fn read_text(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (max, offset) = paging(&args, 4000);
    let engine_args = with_target(json!({ "kind": "text", "max_chars": max, "offset": offset }), &args, "target");
    engine_read(ctx, &args, responder, "extract", engine_args, |_, live, value| Ok(shape_chunk(live, &value, "text", "text")));
}

fn shape_chunk(live: &Live, value: &Value, from: &str, to: &str) -> Value {
    let content = value.get(from).and_then(Value::as_str).unwrap_or_default();
    let mut out = json!({ "tab": live.tab, to: content, "truncated": value.get("truncated").cloned().unwrap_or(json!(false)) });
    if let Some(length) = value.get("length") {
        out["length"] = length.clone();
    }
    if let (Some(next), Some(length)) = (value.get("next_offset").and_then(Value::as_u64), Some(content.chars().count().max(1) as u64)) {
        out["nextPage"] = json!(next / length + 1);
    }
    out
}

fn chunk_text(value: &Value, key: &str) -> String {
    let mut out = value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    if value.get("truncated").and_then(Value::as_bool) == Some(true) {
        let page = value.get("nextPage").and_then(Value::as_u64).unwrap_or(2);
        out.push_str(&format!("\n(truncated, use --page {page})"));
    }
    out
}

pub fn markdown() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("readability", "Main content detection: auto, on or off", Shape::one_of(READABILITY))
                .with_default(json!("auto")),
            within_field(),
            Field::optional("links", "inline, refs (a link table) or none", Shape::one_of(LINKS)).with_default(json!("inline")),
            Field::optional("images", "alt keeps image alt text, none drops images", Shape::one_of(IMAGES)).with_default(json!("alt")),
            Field::optional("maxChars", "Character cap per page", Shape::int_range(100, 200_000)).with_default(json!(8000)),
            Field::optional("page", "Page of a long document, from 1", Shape::int_min(1)).with_default(json!(1)),
        ]),
        output: chunk_output("markdown", "Markdown"),
        examples: &[
            Example { summary: "Page as markdown", args: r#"{}"#, cli: "markdown" },
            Example { summary: "Markdown with a link table", args: r#"{"links":"refs"}"#, cli: "markdown --links refs" },
        ],
        ..spec(
            "markdown",
            &["markdown"],
            "page-reading",
            "Markdown",
            "Read the page or a region as markdown",
            "Use to read content on a tab you already have open",
        )
    };
    Command::new(spec, read_markdown).with_text(|value| chunk_text(value, "markdown"))
}

pub fn markdown_args(args: &Value, max: u64, offset: u64) -> Value {
    let readability = text(args, "readability").unwrap_or("auto") != "off";
    let links = text(args, "links").unwrap_or("inline");
    let images = text(args, "images").unwrap_or("alt") == "alt";
    with_target(
        json!({ "kind": "markdown", "readability": readability, "refs": links == "refs", "images": images, "max_chars": max, "offset": offset }),
        args,
        "within",
    )
}

pub fn strip_links(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let chars: Vec<char> = markdown.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '['
            && (index == 0 || chars[index - 1] != '!')
            && let Some(close) = chars[index..].iter().position(|c| *c == ']').map(|p| p + index)
            && chars.get(close + 1) == Some(&'(')
            && let Some(end) = chars[close..].iter().position(|c| *c == ')').map(|p| p + close)
        {
            out.extend(&chars[index + 1..close]);
            index = end + 1;
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn read_markdown(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let (max, offset) = paging(&args, 8000);
    let none = text(&args, "links") == Some("none");
    let engine_args = markdown_args(&args, max, offset);
    let shaper: Shaper = if none {
        |_, live, value| {
            let mut out = shape_chunk(live, &value, "markdown", "markdown");
            out["markdown"] = json!(strip_links(out["markdown"].as_str().unwrap_or_default()));
            Ok(out)
        }
    } else {
        |_, live, value| Ok(shape_chunk(live, &value, "markdown", "markdown"))
    };
    engine_read(ctx, &args, responder, "extract", engine_args, shaper);
}

pub fn page_info() -> Command {
    let spec = CommandSpec {
        params: read_params(Vec::new()),
        output: Shape::object(vec![
            Field::required("tab", "Tab id", Shape::string()),
            Field::required("url", "Current URL", Shape::string()),
            Field::required("title", "Document title", Shape::string()),
            Field::optional("readyState", "Document ready state", Shape::string()),
            Field::optional("scroll", "Scroll position and size", Shape::Any),
            Field::optional("viewport", "Viewport size and device pixel ratio", Shape::Any),
            Field::optional("dialog", "Open dialog that blocks the page", Shape::string()),
            Field::optional("frames", "Number of frames", Shape::integer()),
            Field::optional("sleeping", "The tab had no live page", Shape::Bool),
            Field::optional("owner", "Agent that owns the tab", Shape::string()),
            Field::optional("lastNavigation", "Last navigation result", Shape::Any),
            Field::optional("woke", "The tab was asleep and reloaded first", Shape::Bool),
        ]),
        examples: &[Example { summary: "Inspect the current tab", args: r#"{}"#, cli: "page info" }],
        ..spec(
            "page.info",
            &["page", "info"],
            "page-reading",
            "Page info",
            "Report URL, title, ready state, scroll, viewport, dialogs and frames",
            "Use to check where a tab is and whether it is ready",
        )
    };
    Command::new(spec, info).with_text(info_text)
}

fn info(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match super::common::pick_tab(ctx.browser, ctx.caller, &args, Access::Read) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if let Some(error) = super::dialog_blocks(ctx.browser, &tab) {
        let mut value = base_info(ctx.browser, &tab);
        value["dialog"] = json!(error.message);
        return responder.ok(value);
    }
    let sleeping = !ctx.browser.tabs.is_live(&tab);
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        let id = live.tab.clone();
        engine::call(
            browser,
            app,
            &id,
            "page_info",
            json!({}),
            Box::new(move |browser, _app, result| {
                let mut value = base_info(browser, &live.tab);
                value["sleeping"] = json!(sleeping);
                if let Ok(page) = result {
                    for (from, to) in [
                        ("url", "url"),
                        ("title", "title"),
                        ("ready_state", "readyState"),
                        ("scroll", "scroll"),
                        ("viewport", "viewport"),
                        ("frames", "frames"),
                        ("focused", "focused"),
                    ] {
                        if let Some(item) = page.get(from) {
                            value[to] = item.clone();
                        }
                    }
                }
                responder.ok(with_woke(value, &live));
            }),
        );
    });
}

fn base_info(browser: &mut Browser, tab: &str) -> Value {
    let owner = browser.state.find_tab(tab).and_then(|(_, entry)| entry.owner.clone());
    let last = browser.page.tab(tab).last_navigation.clone();
    json!({ "tab": tab, "url": browser.tab_url(tab), "title": browser.tab_title(tab), "owner": owner, "lastNavigation": last })
}

fn info_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut lines = vec![format!("{} {:?} {}", field("tab"), field("title"), field("url"))];
    if !field("readyState").is_empty() {
        let viewport = value.get("viewport");
        let width = viewport.and_then(|v| v.get("width")).and_then(Value::as_u64).unwrap_or(0);
        let height = viewport.and_then(|v| v.get("height")).and_then(Value::as_u64).unwrap_or(0);
        let y = value.get("scroll").and_then(|s| s.get("y")).and_then(Value::as_u64).unwrap_or(0);
        lines.push(format!("ready {} viewport {width}x{height} scroll y={y}", field("readyState")));
    }
    if !field("dialog").is_empty() {
        lines.push(format!("dialog_open {}", field("dialog")));
    }
    lines.join("\n")
}

pub fn describe() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![target("Element to describe")]),
        output: Shape::object(vec![
            Field::required("ref", "Ref", Shape::string()),
            Field::required("line", "Snapshot line", Shape::string()),
            Field::optional("tag", "Tag name", Shape::string()),
            Field::optional("role", "ARIA role", Shape::string()),
            Field::optional("name", "Accessible name", Shape::string()),
            Field::optional("attributes", "Key attributes", Shape::Any),
            Field::optional("rect", "Bounding box in CSS pixels", Shape::Any),
            Field::optional("visible", "Visible", Shape::Bool),
            Field::optional("enabled", "Enabled", Shape::Bool),
            Field::optional("editable", "Editable", Shape::Bool),
            Field::optional("actionable", "Passes the actionability checks", Shape::Bool),
            Field::optional("reason", "Why it is not actionable", Shape::string()),
            Field::optional("states", "Computed states", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Why can I not click this?", args: r#"{"target":"@e12"}"#, cli: "describe @e12" }],
        ..spec(
            "describe",
            &["describe"],
            "page-reading",
            "Describe",
            "Describe one element: tag, role, name, attributes, box and actionability",
            "Use when an action fails and you need to know why",
        )
    };
    Command::new(spec, describe_handler).with_text(describe_text)
}

fn describe_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let engine_args = with_target(json!({}), &args, "target");
    engine_read(ctx, &args, responder, "describe", engine_args, |_, live, mut value| {
        if let Some(reference) = value.get("ref").and_then(Value::as_str).map(display_ref) {
            value["ref"] = json!(reference);
        }
        value["tab"] = json!(live.tab);
        Ok(value)
    });
}

fn describe_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut lines = vec![format!("{} {}", field("ref"), field("line").replace(&format!(" {}", field("ref")), ""))];
    if let Some(rect) = value.get("rect") {
        let n = |key: &str| rect.get(key).and_then(Value::as_f64).unwrap_or(0.0).round();
        lines.push(format!("box {},{} {}x{}", n("x"), n("y"), n("width"), n("height")));
    }
    if value.get("actionable").and_then(Value::as_bool) == Some(true) {
        lines.push("actionable".into());
    } else {
        lines.push(format!("not actionable: {}", field("reason")));
    }
    lines.join("\n")
}

pub fn extract() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            Field::optional("fields", "Map of names to css: targets with an accessor such as css:h3@text", Shape::map(Shape::string())),
            Field::optional("schema", "JSON Schema to map when no fields are given", Shape::Any),
            Field::optional("list", "Repeated item target such as css:.result", Shape::string()),
            Field::optional("limit", "Most items", Shape::int_range(1, 1000)).with_default(json!(100)),
            within_field(),
        ]),
        output: Shape::object(vec![
            Field::optional("record", "One record", Shape::Any),
            Field::optional("records", "Records, one per list item", Shape::array(Shape::Any)),
            Field::optional("total", "Items found before the limit", Shape::integer()),
            Field::optional("needsMapping", "The schema could not be mapped with confidence", Shape::Bool),
            Field::optional("candidates", "Candidate targets per schema property", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example {
            summary: "Extract search results",
            args: r#"{"list":"css:.result","fields":{"title":"css:h3@text","url":"css:a@href"}}"#,
            cli: "extract --list css:.result --fields '{\"title\":\"css:h3@text\",\"url\":\"css:a@href\"}'",
        }],
        ..spec(
            "extract",
            &["extract"],
            "page-reading",
            "Extract",
            "Pull structured data with a field map, deterministically",
            "Use for lists and records; pass a schema alone to get candidates to map",
        )
    };
    Command::new(spec, extract_handler)
        .with_text(|value| serde_json::to_string(&value.get("records").or(value.get("record")).unwrap_or(value)).unwrap_or_default())
}

fn extract_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let Some(fields) = args.get("fields").and_then(Value::as_object) else {
        let Some(schema) = args.get("schema") else {
            return responder.send(Err(Failure::Usage("extract needs fields or schema".into())));
        };
        let properties: Vec<String> =
            schema.get("properties").and_then(Value::as_object).map(|map| map.keys().cloned().collect()).unwrap_or_default();
        if properties.is_empty() {
            return responder.send(Err(Failure::Usage("the schema has no properties to map".into())));
        }
        return schema_candidates(ctx, args, properties, responder);
    };
    let mut cleaned = Map::new();
    for (key, spec) in fields {
        cleaned.insert(key.clone(), json!(strip_css(spec.as_str().unwrap_or_default())));
    }
    let mut engine_args = json!({ "kind": "fields", "fields": cleaned, "limit": whole(&args, "limit", 100) });
    if let Some(list) = text(&args, "list") {
        engine_args["list"] = json!(strip_css(list));
    }
    engine_args = with_target(engine_args, &args, "within");
    engine_read(ctx, &args, responder, "extract", engine_args, |_, live, mut value| {
        value["tab"] = json!(live.tab);
        Ok(value)
    });
}

fn schema_candidates(ctx: &mut Ctx<'_>, args: Value, properties: Vec<String>, responder: Responder) {
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        next_candidate(browser, app, live, properties, 0, Map::new(), responder);
    });
}

fn next_candidate(
    browser: &mut Browser,
    app: &mut App,
    live: Live,
    properties: Vec<String>,
    index: usize,
    mut found: Map<String, Value>,
    responder: Responder,
) {
    let Some(property) = properties.get(index).cloned() else {
        return responder.ok(json!({ "tab": live.tab, "needsMapping": true, "candidates": found }));
    };
    let tab = live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        "find",
        json!({ "query": property.replace(['_', '-'], " "), "limit": 3 }),
        Box::new(move |browser, app, result| {
            let hits = result
                .ok()
                .and_then(|value| shape_find(browser, &live, value).ok())
                .and_then(|value| value.get("matches").cloned())
                .unwrap_or(json!([]));
            found.insert(property, hits);
            next_candidate(browser, app, live, properties, index + 1, found, responder);
        }),
    );
}

pub fn extract_auto() -> Command {
    let spec = CommandSpec {
        cli: &["extract", "auto"],
        params: read_params(vec![
            Field::optional("kind", "tables, lists, jsonld, meta or all", Shape::one_of(AUTO_KINDS)).with_default(json!("all")),
        ]),
        output: Shape::object(vec![
            Field::optional("tables", "Tables as rows", Shape::Any),
            Field::optional("lists", "Repeated cards as objects", Shape::Any),
            Field::optional("jsonld", "JSON-LD blocks", Shape::Any),
            Field::optional("meta", "OpenGraph and meta tags", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Product data from JSON-LD", args: r#"{"kind":"jsonld"}"#, cli: "extract auto --kind jsonld" }],
        ..spec(
            "extract.auto",
            &["extract", "auto"],
            "page-reading",
            "Extract automatically",
            "Pull tables, repeated lists, JSON-LD and meta tags with no field map",
            "Use first on product, article and listing pages; JSON-LD often answers in a few tokens",
        )
    };
    Command::new(spec, auto_handler).with_text(|value| {
        let mut copy = value.clone();
        if let Value::Object(map) = &mut copy {
            map.remove("tab");
        }
        serde_json::to_string(&copy).unwrap_or_default()
    })
}

fn auto_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let kind = text(&args, "kind").unwrap_or("all").to_owned();
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        let steps: Vec<&'static str> = match kind.as_str() {
            "tables" => vec!["tables"],
            "lists" => vec!["lists"],
            "jsonld" => vec!["jsonld"],
            "meta" => vec!["meta"],
            _ => vec!["tables", "lists", "meta"],
        };
        auto_step(browser, app, live, steps, 0, json!({}), responder);
    });
}

fn auto_step(
    browser: &mut Browser,
    app: &mut App,
    live: Live,
    steps: Vec<&'static str>,
    index: usize,
    mut out: Value,
    responder: Responder,
) {
    let Some(step) = steps.get(index).copied() else {
        out["tab"] = json!(live.tab);
        return responder.ok(out);
    };
    let (op, engine_args) = match step {
        "tables" => ("extract", json!({ "kind": "tables" })),
        "lists" => ("lists", json!({})),
        _ => ("extract", json!({ "kind": "meta" })),
    };
    let tab = live.tab.clone();
    engine::call(
        browser,
        app,
        &tab,
        op,
        engine_args,
        Box::new(move |browser, app, result| {
            let value = match result {
                Ok(value) => value,
                Err(failure) => return responder.send(Err(failure)),
            };
            match step {
                "tables" => out["tables"] = value.get("tables").cloned().unwrap_or(value),
                "lists" => out["lists"] = value.get("lists").cloned().unwrap_or(value),
                "jsonld" => out["jsonld"] = value.get("json_ld").cloned().unwrap_or(json!([])),
                _ => {
                    out["jsonld"] = value.get("json_ld").cloned().unwrap_or(json!([]));
                    out["meta"] = json!({ "title": value.get("title"), "description": value.get("description"), "canonical": value.get("canonical"), "tags": value.get("meta") });
                }
            }
            auto_step(browser, app, live, steps, index + 1, out, responder);
        }),
    );
}

pub fn links() -> Command {
    let spec = CommandSpec {
        params: read_params(vec![
            within_field(),
            Field::optional("filter", "Only links whose text or URL contains this", Shape::string()),
            Field::optional("unique", "Drop repeated URLs", Shape::Bool).with_default(json!(true)),
            Field::optional("limit", "Most links", Shape::int_range(1, 2000)).with_default(json!(200)),
        ]),
        output: Shape::object(vec![
            Field::required(
                "links",
                "Links",
                Shape::array(Shape::object(vec![
                    Field::required("text", "Link text", Shape::string()),
                    Field::required("href", "Absolute URL", Shape::string()),
                    Field::optional("ref", "Ref", Shape::string()),
                ])),
            ),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Invoice links", args: r#"{"filter":"invoice"}"#, cli: "links --filter invoice" }],
        ..spec(
            "links",
            &["links"],
            "page-reading",
            "Links",
            "List links as text and URL with refs",
            "Use to collect URLs to open, often followed by parallel",
        )
    };
    Command::new(spec, links_handler).with_text(links_text)
}

fn links_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let filter = text(&args, "filter").map(str::to_lowercase);
    let unique = flag(&args, "unique", true);
    let limit = usize::try_from(whole(&args, "limit", 200)).unwrap_or(200);
    let engine_args = with_target(json!({ "kind": "links", "limit": 5000 }), &args, "within");
    with_live(ctx, &args, Access::Read, responder, move |browser, app, live, responder| {
        let tab = live.tab.clone();
        engine::call(
            browser,
            app,
            &tab,
            "extract",
            engine_args,
            Box::new(move |_browser, _app, result| {
                let value = match result {
                    Ok(value) => value,
                    Err(failure) => return responder.send(Err(failure)),
                };
                let mut seen = std::collections::HashSet::new();
                let links: Vec<Value> = value
                    .get("links")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|link| {
                        let text = link.get("text").and_then(Value::as_str).unwrap_or_default().to_lowercase();
                        let href = link.get("href").and_then(Value::as_str).unwrap_or_default().to_owned();
                        filter.as_deref().is_none_or(|f| text.contains(f) || href.to_lowercase().contains(f)) && (!unique || seen.insert(href))
                    })
                    .take(limit)
                    .map(|link| {
                        let reference = link.get("ref").and_then(Value::as_str).map(display_ref);
                        json!({ "text": link.get("text").cloned().unwrap_or(json!("")), "href": link.get("href").cloned().unwrap_or(json!("")), "ref": reference })
                    })
                    .collect();
                responder.ok(with_woke(json!({ "tab": live.tab, "links": links }), &live));
            }),
        );
    });
}

fn links_text(value: &Value) -> String {
    let Some(links) = value.get("links").and_then(Value::as_array) else { return String::new() };
    links
        .iter()
        .map(|link| {
            let field = |key: &str| link.get(key).and_then(Value::as_str).unwrap_or_default();
            let reference = if field("ref").is_empty() { String::new() } else { format!("{} ", field("ref")) };
            format!("{reference}{} -> {}", field("text"), field("href"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn search_text() -> Command {
    let spec = CommandSpec {
        positionals: &["query"],
        params: read_params(vec![
            Field::required("query", "Text to look for", Shape::string()),
            Field::optional("regex", "Treat the query as a regular expression", Shape::Bool).with_default(json!(false)),
            Field::optional("limit", "Most matches", Shape::int_range(1, 100)).with_default(json!(10)),
            within_field(),
        ]),
        output: Shape::object(vec![
            Field::required("matches", "Matches with context and the nearest actionable element", Shape::array(Shape::Any)),
            Field::required("total", "All matches", Shape::integer()),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "Find the amount due", args: r#"{"query":"Total due"}"#, cli: "search text \"Total due\"" }],
        ..spec(
            "search.text",
            &["search", "text"],
            "page-reading",
            "Search text",
            "Search visible text and return context plus the nearest actionable ref",
            "Use to locate a value on a long page without reading all of it",
        )
    };
    Command::new(spec, search_handler).with_text(search_lines)
}

fn search_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let engine_args = with_target(
        json!({ "query": text(&args, "query").unwrap_or_default(), "regex": flag(&args, "regex", false), "limit": whole(&args, "limit", 10) }),
        &args,
        "within",
    );
    engine_read(ctx, &args, responder, "search_text", engine_args, |_, live, mut value| {
        value["tab"] = json!(live.tab);
        Ok(value)
    });
}

fn search_lines(value: &Value) -> String {
    let Some(matches) = value.get("matches").and_then(Value::as_array) else { return String::new() };
    if matches.is_empty() {
        return "no matches".into();
    }
    matches
        .iter()
        .map(|hit| {
            let field = |key: &str| hit.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let near = field("near");
            if near.is_empty() { format!("{:?}", field("context")) } else { format!("{:?} near {near}", field("context")) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn frames_list() -> Command {
    let spec = CommandSpec {
        params: read_params(Vec::new()),
        output: Shape::object(vec![
            Field::required("frames", "Frame tree", Shape::array(Shape::Any)),
            Field::optional("main", "Main frame", Shape::Any),
            Field::optional("tab", "Tab id", Shape::string()),
        ]),
        examples: &[Example { summary: "List frames", args: r#"{}"#, cli: "frames list" }],
        ..spec(
            "frames.list",
            &["frames", "list"],
            "page-reading",
            "List frames",
            "List frames with id, origin, URL, size and whether they are reachable",
            "Use when content sits in an iframe",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        engine_read(ctx, &args, responder, "frames", json!({}), |_, live, mut value| {
            value["tab"] = json!(live.tab);
            Ok(value)
        })
    })
    .with_text(frames_text)
}

fn frames_text(value: &Value) -> String {
    let Some(frames) = value.get("frames").and_then(Value::as_array) else { return String::new() };
    if frames.is_empty() {
        return "no frames".into();
    }
    frames
        .iter()
        .map(|frame| {
            let field = |key: &str| frame.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let n = |key: &str| frame.get(key).and_then(Value::as_u64).unwrap_or(0);
            let reach = if frame.get("reachable").and_then(Value::as_bool) == Some(true) { "" } else { " (not reachable)" };
            format!("{} {} {}x{}{reach}", field("id"), field("url"), n("width"), n("height"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn html() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![
            optional_target("Element; defaults to the document"),
            Field::optional("clean", "Drop scripts, styles and most attributes", Shape::Bool).with_default(json!(false)),
            Field::optional("maxChars", "Character cap", Shape::int_range(100, 500_000)).with_default(json!(20000)),
        ]),
        output: chunk_output("html", "HTML"),
        examples: &[Example { summary: "Clean HTML of one element", args: r#"{"target":"@e5","clean":true}"#, cli: "html @e5 --clean" }],
        ..spec(
            "html",
            &["html"],
            "page-reading",
            "HTML",
            "Read the HTML of an element or the page",
            "Use when markup details matter; markdown is cheaper for content",
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let engine_args =
            with_target(json!({ "clean": flag(&args, "clean", false), "max_chars": whole(&args, "maxChars", 20000) }), &args, "target");
        engine_read(ctx, &args, responder, "html", engine_args, |_, live, value| Ok(shape_chunk(live, &value, "html", "html")));
    })
    .with_text(|value| chunk_text(value, "html"))
}

pub fn ax_native() -> Command {
    let spec = CommandSpec {
        positionals: &["target"],
        params: read_params(vec![optional_target("Element; defaults to the web area")]),
        output: Shape::object(vec![Field::optional("tree", "OS accessibility tree", Shape::Any)]),
        examples: &[Example { summary: "OS accessibility tree", args: r#"{}"#, cli: "ax native" }],
        ..spec(
            "ax.native",
            &["ax", "native"],
            "page-reading",
            "Native accessibility tree",
            "Read the operating system accessibility tree of the web area",
            "Use only to debug how assistive technology sees a page",
        )
    };
    Command::new(spec, |_ctx, _args, responder| {
        responder.fail(
            CommandError::unsupported("the OS accessibility tree of a web view is not exposed here").with_hint("snapshot --mode full"),
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_can_be_stripped_from_markdown() {
        assert_eq!(strip_links("See [the docs](https://a.test/) and ![x](i.png)."), "See the docs and ![x](i.png).");
        assert_eq!(strip_links("[a] b"), "[a] b");
    }

    #[test]
    fn find_lines_put_the_ref_first() {
        let value = json!({ "matches": [{ "ref": "@e31", "line": "button \"Export\"", "why": "name" }] });
        assert_eq!(find_text(&value), "@e31 button \"Export\" (name)");
        assert_eq!(find_text(&json!({ "matches": [] })), "no matches");
    }

    #[test]
    fn markdown_arguments_follow_the_options() {
        let args = json!({ "readability": "off", "links": "refs", "images": "none", "within": "@e3" });
        assert_eq!(
            markdown_args(&args, 100, 200),
            json!({ "kind": "markdown", "readability": false, "refs": true, "images": false, "max_chars": 100, "offset": 200, "target": "@e3" })
        );
    }

    #[test]
    fn text_formats_read_well() {
        assert_eq!(chunk_text(&json!({ "text": "hi", "truncated": true, "nextPage": 3 }), "text"), "hi\n(truncated, use --page 3)");
        assert_eq!(
            links_text(&json!({ "links": [{ "text": "Docs", "href": "https://a.test/d", "ref": "@e2" }] })),
            "@e2 Docs -> https://a.test/d"
        );
        let frames = json!({ "frames": [{ "id": "f1", "url": "https://p.test/", "width": 300, "height": 100, "reachable": false }] });
        assert_eq!(frames_text(&frames), "f1 https://p.test/ 300x100 (not reachable)");
    }
}
