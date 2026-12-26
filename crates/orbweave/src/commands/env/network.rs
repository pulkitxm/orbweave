use std::collections::BTreeSet;

use orbweave_platform::App;
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde_json::{Value, json};

use super::netlog::{self, Filter};
use super::rules::{self, BlockRule, Scope};
use super::util::{self, flag, int, strings, text};
use super::{Route, push_config, spec, tab_param};
use crate::browser::Browser;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::page::scripts::{self, Script};
use crate::error::{CommandError, ErrorCode, Failure};

pub const THROTTLE: &[&str] = &["none", "offline", "slow-3g", "3g", "4g"];
pub const FETCH_AS: &[&str] = &["json", "text", "file"];
pub const BLOCK_SCOPES: &[&str] = &["tab", "space", "agent"];
const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
pub const FIELDS: &[&str] = &["id", "tab", "method", "url", "status", "type", "size", "ms", "source", "mocked", "error"];

pub fn pick_fields(entry: Value, fields: &[String]) -> Value {
    if fields.is_empty() {
        return entry;
    }
    match entry {
        Value::Object(map) => Value::Object(map.into_iter().filter(|(key, _)| fields.iter().any(|field| field == key)).collect()),
        other => other,
    }
}

pub fn commands() -> Vec<Command> {
    vec![network_log(), network_get(), network_capture(), fetch(), api_discover(), route(), har_export(), throttle(), block()]
}

fn entry_shape() -> Shape {
    Shape::object(vec![
        Field::optional("id", "Request id such as r41", Shape::string()),
        Field::optional("tab", "Tab that made the request", Shape::string()),
        Field::optional("method", "HTTP method", Shape::string()),
        Field::optional("url", "Full URL", Shape::string()),
        Field::optional("status", "HTTP status once known", Shape::integer()),
        Field::optional("type", "fetch, xhr, websocket, document or a resource type", Shape::string()),
        Field::optional("size", "Bytes when known", Shape::integer()),
        Field::optional("ms", "Duration in milliseconds", Shape::integer()),
        Field::optional("source", "page, timing, document or route: where the entry came from", Shape::string()),
        Field::optional("mocked", "A route rule answered the request", Shape::Bool),
        Field::optional("error", "Why the request failed", Shape::string()),
    ])
}

fn network_log() -> Command {
    let spec = spec(
        "network.log",
        "Network log",
        "List the requests tabs made, one line each",
        "Use to see which API calls a page makes before reading one with network_get or calling it with fetch",
        "network",
        &["network", "log"],
        &[],
        vec![
            tab_param(),
            Field::optional("all", "Include every tab, not just the current one", Shape::Bool).with_default(json!(false)),
            Field::optional("since", "Only requests after this id, such as r40", Shape::string()),
            Field::optional("filter", "URL substring or glob such as */api/*", Shape::string()),
            Field::optional("method", "Only this HTTP method", Shape::string()),
            Field::optional("status", "Status or range such as 404, 4xx or 400-599", Shape::string()),
            Field::optional("type", "Only this type: fetch, xhr, websocket, document, script, img and so on", Shape::string()),
            Field::optional("limit", "Most recent entries to return", Shape::int_range(1, 1000)).with_default(json!(30)),
            Field::optional("fields", "Only these fields of each entry, such as id, url and status", Shape::array(Shape::one_of(FIELDS))),
        ],
        Shape::object(vec![
            Field::required("entries", "Matching requests, oldest first", Shape::array(entry_shape())),
            Field::required("last", "Newest request id; pass it as since next time", Shape::string()),
        ]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "API calls of the current tab", args: r#"{"filter":"/api/"}"#, cli: "network log --filter /api/" },
            Example {
                summary: "Failed requests in every tab",
                args: r#"{"all":true,"status":"4xx"}"#,
                cli: "network log --all --status 4xx",
            },
        ],
    );
    Command::new(spec, log_handler).with_text(log_text)
}

pub fn readable_spaces(ctx: &Ctx<'_>) -> Option<BTreeSet<String>> {
    if !ctx.caller.is_agent() {
        return None;
    }
    Some(
        ctx.browser
            .state
            .spaces
            .iter()
            .filter(|space| util::readable_space(ctx.browser, ctx.caller, &space.id))
            .map(|space| space.id.clone())
            .collect(),
    )
}

fn log_tab(ctx: &Ctx<'_>, args: &Value) -> Result<Option<String>, CommandError> {
    if flag(args, "all") == Some(true) {
        return Ok(None);
    }
    util::resolve_tab(ctx.browser, ctx.caller, args, Permission::Read).map(Some)
}

fn log_filter(ctx: &Ctx<'_>, args: &Value) -> Result<Filter, CommandError> {
    let tab = log_tab(ctx, args)?;
    let status = match text(args, "status") {
        Some(raw) => Some(netlog::parse_status(raw).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, format!("status {raw:?} is not a status or range")).with_hint("use 404, 4xx or 400-599")
        })?),
        None => None,
    };
    let since = match text(args, "since") {
        Some(raw) => Some(
            netlog::seq_of(raw)
                .ok_or_else(|| CommandError::not_found(format!("{raw} is not a request id")).with_hint("use an id such as r40"))?,
        ),
        None => None,
    };
    Ok(Filter {
        tab,
        spaces: readable_spaces(ctx),
        owner: ctx.caller.agent_id().map(str::to_owned),
        since,
        pattern: text(args, "filter").map(str::to_owned),
        method: text(args, "method").map(str::to_owned),
        status,
        kind: text(args, "type").map(str::to_owned),
        limit: int(args, "limit").unwrap_or(30).max(0) as usize,
    })
}

fn log_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let filter = match log_filter(ctx, &args) {
        Ok(filter) => filter,
        Err(error) => return responder.fail(error),
    };
    let fields = strings(&args, "fields");
    let log = &ctx.browser.env.netlog;
    let entries: Vec<Value> = log.query(&filter).into_iter().map(|entry| pick_fields(netlog::summary(entry), &fields)).collect();
    responder.ok(json!({ "entries": entries, "last": format!("r{}", log.last_seq()) }));
}

fn summary_line(value: &Value) -> String {
    let get = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let status = value
        .get("status")
        .and_then(Value::as_u64)
        .map(|s| s.to_string())
        .unwrap_or_else(|| if value["error"].is_string() { "ERR".into() } else { "...".into() });
    let size = value.get("size").and_then(Value::as_u64).map(util::human_size).unwrap_or_else(|| "-".into());
    let ms = value.get("ms").and_then(Value::as_i64).map(|ms| format!("{ms}ms")).unwrap_or_else(|| "-".into());
    let mut line = format!("{} {} {} {} {} {} {}", get("id"), get("method"), status, get("type"), netlog::short_url(&get("url")), size, ms);
    if value["mocked"] == true {
        line.push_str(" mocked");
    }
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        line.push_str(&format!(" ({error})"));
    }
    line
}

fn log_text(value: &Value) -> String {
    let entries = value["entries"].as_array().cloned().unwrap_or_default();
    if entries.is_empty() {
        return format!("no requests match; last id {}", value["last"].as_str().unwrap_or("r0"));
    }
    entries.iter().map(summary_line).collect::<Vec<_>>().join("\n")
}

fn network_get() -> Command {
    let spec = spec(
        "network.get",
        "Request details",
        "Show one request's headers, timing, body and pruned JSON",
        "Use after network_log to read the response of one request; bodies need network_capture with bodies first",
        "network",
        &["network", "get"],
        &["id"],
        vec![
            Field::required("id", "Request id from network_log, such as r41", Shape::string()),
            Field::optional("body", "Include the captured request and response bodies", Shape::Bool).with_default(json!(false)),
            Field::optional("maxBytes", "Cap on each body", Shape::int_range(1, 4_194_304)).with_default(json!(8192)),
            Field::optional("jsonPath", "JSONPath into the response body, such as $.items[*].id", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("request", "Request metadata with redacted headers", Shape::Any),
            Field::optional("requestBody", "Captured request body", Shape::string()),
            Field::optional("responseBody", "Captured response body, capped", Shape::string()),
            Field::optional("json", "Response JSON pruned by jsonPath", Shape::Any),
            Field::required("truncated", "A body was cut at maxBytes", Shape::Bool),
            Field::optional("note", "Why a body is missing", Shape::string()),
        ]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Headers and timing", args: r#"{"id":"r41"}"#, cli: "network get r41" },
            Example {
                summary: "Pick ids out of a captured body",
                args: r#"{"id":"r41","jsonPath":"$.items[*].id"}"#,
                cli: "network get r41 --json-path $.items[*].id",
            },
        ],
    );
    Command::new(spec, get_handler).with_text(get_text)
}

fn cap(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn get_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default();
    let allowed = readable_spaces(ctx);
    let owner = ctx.caller.agent_id();
    let Some(entry) = ctx
        .browser
        .env
        .netlog
        .get(id)
        .filter(|entry| allowed.as_ref().is_none_or(|spaces| spaces.contains(&entry.space)))
        .filter(|entry| owner.is_none() || entry.owner.as_deref() == owner)
    else {
        return responder.fail(
            CommandError::not_found(format!("no request {id}; old entries roll off after {}", netlog::LIMIT)).with_hint("network_log"),
        );
    };
    let max = int(&args, "maxBytes").unwrap_or(8192).max(1) as usize;
    let mut out = json!({ "request": netlog::detail(entry), "truncated": entry.truncated });
    let mut truncated = entry.truncated;
    if flag(&args, "body") == Some(true) {
        if let Some(body) = &entry.request_body {
            let (body, cut) = cap(body, max);
            truncated |= cut;
            out["requestBody"] = json!(body);
        }
        if let Some(body) = &entry.response_body {
            let (body, cut) = cap(body, max);
            truncated |= cut;
            out["responseBody"] = json!(body);
        }
    }
    if let Some(path) = text(&args, "jsonPath") {
        match entry.response_body.as_deref().map(serde_json::from_str::<Value>) {
            Some(Ok(document)) => match super::jsonpath::prune(&document, path) {
                Ok(pruned) => out["json"] = pruned,
                Err(error) => return responder.fail(CommandError::not_found(error).with_hint("use a path such as $.items[*].id")),
            },
            Some(Err(_)) => out["note"] = json!("the captured body is not JSON or was cut short"),
            None => {}
        }
    }
    if entry.response_body.is_none() && (flag(&args, "body") == Some(true) || text(&args, "jsonPath").is_some()) {
        out["note"] = json!("no body was captured; run network_capture with bodies, reload, then read the new request");
    }
    out["truncated"] = json!(truncated);
    responder.ok(out);
}

fn get_text(value: &Value) -> String {
    let request = &value["request"];
    let mut lines = vec![summary_line(request)];
    for (label, key) in [("request", "requestHeaders"), ("response", "responseHeaders")] {
        if let Some(headers) = request[key].as_array().filter(|headers| !headers.is_empty()) {
            lines.push(format!("{label} headers:"));
            for header in headers {
                lines.push(format!("  {}: {}", header["name"].as_str().unwrap_or_default(), header["value"].as_str().unwrap_or_default()));
            }
        }
    }
    if let Some(body) = value["requestBody"].as_str() {
        lines.push(format!("request body:\n{body}"));
    }
    if let Some(body) = value["responseBody"].as_str() {
        lines.push(format!("response body:\n{body}"));
    }
    if !value["json"].is_null() {
        lines.push(serde_json::to_string_pretty(&value["json"]).unwrap_or_default());
    }
    if let Some(note) = value["note"].as_str() {
        lines.push(format!("note: {note}"));
    }
    lines.join("\n")
}

fn network_capture() -> Command {
    let spec = spec(
        "network.capture",
        "Capture network",
        "Choose what the network log records for a tab, including bodies",
        "Use before reproducing a request when you need its body; body capture is off by default",
        "network",
        &["network", "capture"],
        &[],
        vec![
            tab_param(),
            Field::optional("tabs", "Apply to these tabs instead of one", Shape::array(Shape::string())),
            Field::optional("space", "Apply to every open tab in this Space instead of one tab", Shape::string()),
            Field::optional("bodies", "Record request and response bodies", Shape::Bool).with_default(json!(false)),
            Field::optional("types", "Only record these types, such as fetch, xhr, websocket, script", Shape::array(Shape::string())),
            Field::optional("maxBodyBytes", "Largest body kept per request", Shape::int_range(1, 4_194_304)).with_default(json!(65_536)),
        ],
        Shape::object(vec![
            Field::required("ok", "The capture settings changed", Shape::Bool),
            Field::required("tabs", "Tabs that use the settings", Shape::array(Shape::string())),
        ]),
        Permission::Manage,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example { summary: "Capture bodies in the current tab", args: r#"{"bodies":true}"#, cli: "network capture --bodies" },
            Example {
                summary: "Only fetch and XHR in a Space",
                args: r#"{"space":"work","types":["fetch","xhr"]}"#,
                cli: "network capture --space work --types fetch --types xhr",
            },
        ],
    );
    Command::new(spec, capture_handler).with_text(|value| format!("capture set for {}", tabs_text(value)))
}

fn tabs_text(value: &Value) -> String {
    let tabs: Vec<&str> = value["tabs"].as_array().map(|tabs| tabs.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if tabs.is_empty() { "no tabs".into() } else { tabs.join(", ") }
}

pub fn scoped_tabs(ctx: &Ctx<'_>, args: &Value, permission: Permission) -> Result<Vec<String>, CommandError> {
    if !strings(args, "tabs").is_empty() {
        let tabs = strings(args, "tabs");
        if let Some(missing) = tabs.iter().find(|tab| ctx.browser.state.find_tab(tab).is_none()) {
            return Err(CommandError::not_found(format!("no tab {missing}")).with_hint("tabs_list"));
        }
        return util::resolve_tabs(ctx.browser, ctx.caller, args, permission);
    }
    if let Some(space) = text(args, "space").filter(|_| text(args, "tab").is_none()) {
        let id = ctx.browser.resolve_space(Some(space))?;
        util::allow_space(ctx.browser, ctx.caller, &id, permission)?;
        let tabs = ctx.browser.state.space(&id).map(|space| space.tabs()).unwrap_or_default();
        return Ok(tabs
            .into_iter()
            .map(|tab| tab.id.clone())
            .filter(|tab| util::allow_tab(ctx.browser, ctx.caller, tab, permission).is_ok())
            .collect());
    }
    Ok(vec![util::resolve_tab(ctx.browser, ctx.caller, args, permission)?])
}

fn capture_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tabs = match scoped_tabs(ctx, &args, Permission::Manage) {
        Ok(tabs) => tabs,
        Err(error) => return responder.fail(error),
    };
    for tab in &tabs {
        let config = ctx.browser.env.configs.entry(tab.clone()).or_default();
        config.bodies = flag(&args, "bodies") == Some(true);
        config.types = strings(&args, "types");
        config.max_body = int(&args, "maxBodyBytes").unwrap_or(65_536).max(1) as u64;
        push_config(ctx.browser, ctx.app, tab);
    }
    responder.ok(json!({ "ok": true, "tabs": tabs }));
}

fn fetch() -> Command {
    let spec = spec(
        "fetch",
        "Fetch with the page's session",
        "Call a URL from a tab of its origin, with the Space's cookies",
        "Use to call a JSON endpoint found with api_discover instead of scrolling and reading pages",
        "network",
        &["fetch"],
        &["url"],
        vec![
            Field::required("url", "URL to request", Shape::formatted("uri")),
            Field::optional("method", "HTTP method", Shape::one_of(METHODS)).with_default(json!("GET")),
            Field::optional("headers", "Extra request headers", Shape::map(Shape::string())),
            Field::optional("body", "Request body; objects are sent as JSON", Shape::Any),
            Field::optional("as", "json parses the body, text returns it, file saves it", Shape::one_of(FETCH_AS))
                .with_default(json!("json")),
            Field::optional("jsonPath", "JSONPath into a JSON response, such as $.items[*].id", Shape::string()),
            Field::optional("maxBytes", "Cap on the returned body", Shape::int_range(1, 4_194_304)).with_default(json!(8192)),
            Field::optional("path", "Where to save the body when as is file", Shape::string()),
            Field::optional("space", "Space whose session to use; defaults to the current tab's Space", Shape::string()),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("status", "HTTP status", Shape::integer()),
            Field::required("url", "Final URL after redirects", Shape::string()),
            Field::optional("mime", "Response content type", Shape::string()),
            Field::required("headers", "Response headers with credentials redacted", Shape::map(Shape::string())),
            Field::optional("body", "Body text, capped at maxBytes", Shape::string()),
            Field::optional("json", "Parsed JSON, pruned by jsonPath", Shape::Any),
            Field::optional("path", "Saved file when as is file", Shape::string()),
            Field::required("size", "Body length in characters", Shape::integer()),
            Field::required("truncated", "The body was cut at maxBytes", Shape::Bool),
        ]),
        Permission::Sensitive,
        Effects { open_world: true, ..Effects::WRITE },
        &[
            Example {
                summary: "Read ids from a JSON API",
                args: r#"{"url":"https://example.com/api/items","jsonPath":"$.items[*].id"}"#,
                cli: "fetch https://example.com/api/items --json-path $.items[*].id",
            },
            Example {
                summary: "Post JSON",
                args: r#"{"url":"https://example.com/api/items","method":"POST","body":{"name":"New"}}"#,
                cli: r#"fetch https://example.com/api/items --method POST --body '{"name":"New"}'"#,
            },
        ],
    );
    Command::new(spec, fetch_handler).with_text(fetch_text)
}

fn fetch_space(ctx: &Ctx<'_>, args: &Value) -> Result<String, CommandError> {
    let space = if let Some(space) = text(args, "space") {
        ctx.browser.resolve_space(Some(space))?
    } else if let Some(tab) = text(args, "tab").map(str::to_owned).or_else(|| util::caller_tab(ctx.browser, ctx.caller))
        && let Some(space) = util::space_of_tab(ctx.browser, &tab)
    {
        space
    } else {
        ctx.browser.resolve_space(None)?
    };
    util::allow_space(ctx.browser, ctx.caller, &space, Permission::Sensitive)?;
    Ok(space)
}

fn header_map(value: &Value) -> Value {
    let Some(map) = value.as_object() else {
        return json!({});
    };
    let pairs: Vec<(String, String)> =
        map.iter().map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned())).collect();
    let mut out = serde_json::Map::new();
    for (name, value) in netlog::redact(&pairs) {
        out.insert(name, json!(value));
    }
    Value::Object(out)
}

fn fetch_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let space = match fetch_space(ctx, &args) {
        Ok(space) => space,
        Err(error) => return responder.fail(error),
    };
    let url = text(&args, "url").unwrap_or_default().to_owned();
    let owner = ctx.caller.agent_id().map(str::to_owned);
    let path = text(&args, "path").map(str::to_owned);
    let mode = text(&args, "as").unwrap_or("json").to_owned();
    let output = match (mode == "file")
        .then(|| util::output_path(ctx.browser, ctx.caller, path.as_deref(), &format!("fetch-{}.bin", util::stamp())))
        .transpose()
    {
        Ok(output) => output,
        Err(error) => return responder.fail(error),
    };
    let request = json!({
        "url": url,
        "method": text(&args, "method").unwrap_or("GET"),
        "headers": args.get("headers").cloned().unwrap_or(json!({})),
        "body": args.get("body").cloned().unwrap_or(Value::Null),
        "maxBytes": int(&args, "maxBytes").unwrap_or(8192),
        "full": mode != "text",
    });
    let max = int(&args, "maxBytes").unwrap_or(8192).max(1) as usize;
    let json_path = text(&args, "jsonPath").map(str::to_owned);
    util::origin_tab(
        ctx.browser,
        ctx.app,
        &space,
        &url,
        owner,
        Box::new(move |browser: &mut Browser, app: &mut App, borrowed| {
            let borrowed = match borrowed {
                Ok(borrowed) => borrowed,
                Err(error) => return responder.fail(error),
            };
            let webview = borrowed.webview;
            util::run_op(
                app,
                webview,
                "request",
                &request,
                Box::new(move |browser, app, result| {
                    borrowed.release(browser, app);
                    responder.result(result.and_then(|value| shape_fetch(value, &mode, json_path.as_deref(), max, output)));
                }),
            );
            let _ = browser;
        }),
    );
}

fn shape_fetch(
    value: Value,
    mode: &str,
    json_path: Option<&str>,
    max: usize,
    output: Option<std::path::PathBuf>,
) -> Result<Value, CommandError> {
    let body = value["body"].as_str().unwrap_or_default().to_owned();
    let mut out = json!({
        "status": value["status"],
        "url": value["url"],
        "mime": value["mime"],
        "headers": header_map(&value["headers"]),
        "size": value["size"],
        "truncated": value["truncated"] == true,
    });
    match mode {
        "file" => {
            let path = output.ok_or_else(|| CommandError::new(ErrorCode::NotActionable, "no output path"))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot create {}: {error}", parent.display())))?;
            }
            std::fs::write(&path, body.as_bytes())
                .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot write {}: {error}", path.display())))?;
            out["path"] = json!(path.display().to_string());
            out["truncated"] = json!(false);
        }
        "json" => match serde_json::from_str::<Value>(&body) {
            Ok(document) => {
                let pruned = match json_path {
                    Some(path) => super::jsonpath::prune(&document, path)
                        .map_err(|error| CommandError::not_found(error).with_hint("use a path such as $.items[*].id"))?,
                    None => document,
                };
                let text = serde_json::to_string(&pruned).unwrap_or_default();
                if text.len() > max {
                    let (cut, _) = cap(&text, max);
                    out["body"] = json!(cut);
                    out["truncated"] = json!(true);
                } else {
                    out["json"] = pruned;
                    out["truncated"] = json!(false);
                }
            }
            Err(_) => {
                let (cut, truncated) = cap(&body, max);
                out["body"] = json!(cut);
                out["truncated"] = json!(truncated);
            }
        },
        _ => out["body"] = json!(body),
    }
    Ok(out)
}

fn fetch_text(value: &Value) -> String {
    let mut line = format!("{} {}", value["status"], value["url"].as_str().unwrap_or_default());
    if let Some(path) = value["path"].as_str() {
        line.push_str(&format!("\nsaved {path}"));
    } else if !value["json"].is_null() {
        line.push('\n');
        line.push_str(&serde_json::to_string_pretty(&value["json"]).unwrap_or_default());
    } else if let Some(body) = value["body"].as_str() {
        line.push('\n');
        line.push_str(body);
    }
    if value["truncated"] == true {
        line.push_str("\n(truncated; raise --max-bytes)");
    }
    line
}

fn api_discover() -> Command {
    let spec = spec(
        "api.discover",
        "Discover APIs",
        "Group the JSON endpoints a page called by URL template",
        "Use on a data-heavy page to find the API behind it, then call it with fetch",
        "network",
        &["api", "discover"],
        &[],
        vec![
            tab_param(),
            Field::optional("all", "Look at every tab, not just the current one", Shape::Bool).with_default(json!(false)),
            Field::optional("filter", "URL substring or glob", Shape::string()),
        ],
        Shape::object(vec![Field::required(
            "endpoints",
            "Endpoints, most called first",
            Shape::array(Shape::object(vec![
                Field::required("method", "HTTP method", Shape::string()),
                Field::required("template", "URL with ids folded into {id}", Shape::string()),
                Field::required("count", "Requests seen", Shape::integer()),
                Field::required("queryKeys", "Query parameter names seen", Shape::array(Shape::string())),
                Field::required("statuses", "Statuses seen", Shape::array(Shape::integer())),
                Field::optional("shape", "Response JSON shape with value types", Shape::Any),
                Field::required("example", "One full URL", Shape::string()),
            ])),
        )]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Endpoints of the current tab", args: "{}", cli: "api discover" },
            Example { summary: "Only search endpoints", args: r#"{"filter":"/search"}"#, cli: "api discover --filter /search" },
        ],
    );
    Command::new(spec, discover_handler).with_text(discover_text)
}

fn discover_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match log_tab(ctx, &args) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let entries = ctx.browser.env.netlog.query(&Filter {
        tab,
        spaces: readable_spaces(ctx),
        owner: ctx.caller.agent_id().map(str::to_owned),
        ..Filter::default()
    });
    let endpoints = netlog::discover(&entries, text(&args, "filter"));
    responder.ok(json!({ "endpoints": endpoints }));
}

fn discover_text(value: &Value) -> String {
    let endpoints = value["endpoints"].as_array().cloned().unwrap_or_default();
    if endpoints.is_empty() {
        return "no JSON endpoints seen yet; load or use the page, then try again".into();
    }
    endpoints
        .iter()
        .map(|endpoint| {
            let keys: Vec<&str> =
                endpoint["queryKeys"].as_array().map(|keys| keys.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let mut line = format!(
                "{} {} x{}",
                endpoint["method"].as_str().unwrap_or_default(),
                endpoint["template"].as_str().unwrap_or_default(),
                endpoint["count"]
            );
            if !keys.is_empty() {
                line.push_str(&format!(" ?{}", keys.join("&")));
            }
            if !endpoint["shape"].is_null() {
                let shape = serde_json::to_string(&endpoint["shape"]).unwrap_or_default();
                let (shape, cut) = cap(&shape, 160);
                line.push_str(&format!(" -> {shape}{}", if cut { "..." } else { "" }));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn route() -> Command {
    let spec = spec(
        "route",
        "Mock or abort requests",
        "Answer matching fetch and XHR requests with a canned response, or abort them",
        "Use to test a page against fake API data or a failing endpoint without a server; a response can carry scripts into the page, so it needs approval where evaluate does",
        "network",
        &["route"],
        &["pattern"],
        vec![
            Field::required("pattern", "URL substring or glob such as */api/flags", Shape::string()),
            Field::optional("method", "Only this HTTP method", Shape::one_of(METHODS)),
            Field::optional(
                "response",
                "Canned response: status, headers and a body, or a file to read the body from",
                Shape::object(vec![
                    Field::optional("status", "HTTP status", Shape::int_range(100, 599)),
                    Field::optional("headers", "Response headers", Shape::map(Shape::string())),
                    Field::optional("body", "Body; objects are sent as JSON", Shape::Any),
                    Field::optional("file", "Read the body from this file; relative paths are inside the agent folder", Shape::string()),
                ]),
            ),
            Field::optional("abort", "Fail matching requests instead", Shape::Bool).with_default(json!(false)),
            Field::optional("off", "Remove the routes with this pattern", Shape::Bool).with_default(json!(false)),
            tab_param(),
        ],
        Shape::object(vec![
            Field::optional("rule", "Route id", Shape::string()),
            Field::required("routes", "Routes now active on the tab", Shape::integer()),
        ]),
        Permission::Manage,
        Effects::WRITE,
        &[
            Example {
                summary: "Mock a feature flag endpoint",
                args: r#"{"pattern":"*/api/flags","response":{"body":{"beta":true}}}"#,
                cli: r#"route */api/flags --response '{"body":{"beta":true}}'"#,
            },
            Example { summary: "Make tracking calls fail", args: r#"{"pattern":"/collect","abort":true}"#, cli: "route /collect --abort" },
            Example { summary: "Remove a route", args: r#"{"pattern":"*/api/flags","off":true}"#, cli: "route */api/flags --off" },
        ],
    );
    Command::new(spec, route_handler).with_text(|value| match value["rule"].as_str() {
        Some(rule) => format!("{rule} active; {} routes on the tab", value["routes"]),
        None => format!("{} routes on the tab", value["routes"]),
    })
}

fn route_response(browser: &Browser, caller: &Caller, args: &Value) -> Result<Value, CommandError> {
    let mut response = args.get("response").cloned().unwrap_or_else(|| json!({}));
    if let Some(file) = response.get("file").and_then(Value::as_str).map(str::to_owned) {
        let path = util::own_file(browser, caller, &file)?;
        let body = std::fs::read_to_string(&path).map_err(|error| CommandError::not_found(format!("cannot read {file}: {error}")))?;
        let looks_json = file.ends_with(".json");
        response["body"] = if looks_json { serde_json::from_str(&body).unwrap_or(Value::String(body)) } else { Value::String(body) };
        if let Some(object) = response.as_object_mut() {
            object.remove("file");
        }
    }
    Ok(response)
}

fn route_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match util::resolve_tab(ctx.browser, ctx.caller, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let pattern = text(&args, "pattern").unwrap_or_default().to_owned();
    if flag(&args, "off") == Some(true) {
        let config = ctx.browser.env.configs.entry(tab.clone()).or_default();
        config.routes.retain(|route| route.pattern != pattern);
        let count = config.routes.len();
        push_config(ctx.browser, ctx.app, &tab);
        return responder.ok(json!({ "routes": count }));
    }
    let response = match route_response(ctx.browser, ctx.caller, &args) {
        Ok(response) => response,
        Err(error) => return responder.fail(error),
    };
    let route = Route {
        id: ctx.browser.env.next("m"),
        pattern,
        method: text(&args, "method").map(str::to_owned),
        response,
        abort: flag(&args, "abort") == Some(true),
        site: None,
        space: util::space_of_tab(ctx.browser, &tab).unwrap_or_default(),
        by: Some(ctx.caller.clone()),
    };
    let on = tab.clone();
    let add = move |browser: &mut Browser, app: &mut App, allowed: Result<Option<String>, Failure>| {
        let added = allowed.map(|site| {
            let id = route.id.clone();
            let config = browser.env.configs.entry(on.clone()).or_default();
            config.routes.insert(0, Route { site, ..route });
            let count = config.routes.len();
            push_config(browser, app, &on);
            json!({ "rule": id, "routes": count })
        });
        responder.send(added);
    };
    if !scripts::runs("route", &args) {
        return add(ctx.browser, ctx.app, Ok(None));
    }
    scripts::allow(ctx.browser, ctx.app, ctx.caller, &tab, Script { command: "route", args: &args, as_page: false }, Box::new(add));
}

fn har_export() -> Command {
    let spec = spec(
        "har.export",
        "Export HAR",
        "Write the network log as a HAR 1.2 file",
        "Use to hand a request trace to a person or another tool",
        "network",
        &["har", "export"],
        &[],
        vec![
            Field::optional("path", "File to write; relative paths go in the agent folder", Shape::string()),
            tab_param(),
            Field::optional("all", "Include every tab", Shape::Bool).with_default(json!(false)),
            Field::optional("filter", "URL substring or glob", Shape::string()),
        ],
        Shape::object(vec![
            Field::required("path", "HAR file", Shape::string()),
            Field::required("entries", "Requests written", Shape::integer()),
        ]),
        Permission::Read,
        Effects { read_only: false, ..Effects::WRITE },
        &[
            Example { summary: "Export the current tab", args: r#"{"path":"run.har"}"#, cli: "har export --path run.har" },
            Example {
                summary: "Export API calls of every tab",
                args: r#"{"all":true,"filter":"/api/"}"#,
                cli: "har export --all --filter /api/",
            },
        ],
    );
    Command::new(spec, har_handler)
        .with_text(|value| format!("wrote {} entries to {}", value["entries"], value["path"].as_str().unwrap_or_default()))
}

pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), CommandError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot create {}: {error}", parent.display())))?;
    }
    orbweave_sys::paths::write_atomic(path, bytes)
        .map_err(|error| CommandError::new(ErrorCode::NotActionable, format!("cannot write {}: {error}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn har_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match log_tab(ctx, &args) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let path = match util::output_path(ctx.browser, ctx.caller, text(&args, "path"), &format!("network-{}.har", util::stamp())) {
        Ok(path) => path,
        Err(error) => return responder.fail(error),
    };
    let filter = Filter {
        tab,
        spaces: readable_spaces(ctx),
        owner: ctx.caller.agent_id().map(str::to_owned),
        pattern: text(&args, "filter").map(str::to_owned),
        ..Filter::default()
    };
    let entries = ctx.browser.env.netlog.query(&filter);
    let har = netlog::har(&entries, env!("CARGO_PKG_VERSION"));
    let bytes = serde_json::to_vec_pretty(&har).unwrap_or_default();
    let count = entries.len();
    responder.result(write_private(&path, &bytes).map(|()| json!({ "path": path.display().to_string(), "entries": count })));
}

fn throttle() -> Command {
    let spec = spec(
        "throttle",
        "Throttle network",
        "Slow a tab's requests down or take it offline",
        "Use to test loading states, slow networks or offline handling",
        "network",
        &["throttle"],
        &["profile"],
        vec![Field::required("profile", "none, offline, slow-3g, 3g or 4g", Shape::one_of(THROTTLE)), tab_param()],
        Shape::object(vec![
            Field::required("ok", "The profile applies", Shape::Bool),
            Field::required("profile", "Active profile", Shape::string()),
            Field::required("latencyMs", "Delay added before each fetch and XHR", Shape::integer()),
            Field::required("unsupported", "Parts of the profile this engine cannot apply", Shape::array(Shape::string())),
        ]),
        Permission::Manage,
        Effects { idempotent: true, ..Effects::WRITE },
        &[
            Example { summary: "Simulate a 3G connection", args: r#"{"profile":"3g"}"#, cli: "throttle 3g" },
            Example { summary: "Go offline", args: r#"{"profile":"offline"}"#, cli: "throttle offline" },
            Example { summary: "Back to normal", args: r#"{"profile":"none"}"#, cli: "throttle none" },
        ],
    );
    Command::new(spec, throttle_handler).with_text(|value| {
        let profile = value["profile"].as_str().unwrap_or_default();
        let mut line =
            if profile == "offline" { "tab is offline".to_string() } else { format!("{profile}: +{}ms per request", value["latencyMs"]) };
        let unsupported: Vec<&str> =
            value["unsupported"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if !unsupported.is_empty() {
            line.push_str(&format!("; not applied here: {}", unsupported.join(", ")));
        }
        line
    })
}

pub fn latency(profile: &str) -> u64 {
    match profile {
        "slow-3g" => 2000,
        "3g" => 560,
        "4g" => 150,
        _ => 0,
    }
}

fn throttle_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match util::resolve_tab(ctx.browser, ctx.caller, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let profile = text(&args, "profile").unwrap_or("none").to_owned();
    let config = ctx.browser.env.configs.entry(tab.clone()).or_default();
    config.offline = profile == "offline";
    config.latency = latency(&profile);
    let latency = config.latency;
    push_config(ctx.browser, ctx.app, &tab);
    refresh_rules(ctx.browser, ctx.app, &tab, None);
    let unsupported: Vec<&str> = match profile.as_str() {
        "none" | "offline" => Vec::new(),
        _ => vec!["bandwidth", "subresources"],
    };
    responder.ok(json!({ "ok": true, "profile": profile, "latencyMs": latency, "unsupported": unsupported }));
}

fn block() -> Command {
    let spec = spec(
        "block",
        "Block requests",
        "Block URL patterns, resource types or built-in lists such as ads and fonts",
        "Use to speed pages up, hide overlays or test how a page copes without a resource",
        "network",
        &["block"],
        &[],
        vec![
            Field::optional("patterns", "URL globs to block, such as */tracker.js", Shape::array(Shape::string())),
            Field::optional(
                "types",
                "Resource types to block: image, font, media, script, style-sheet, raw",
                Shape::array(Shape::string()),
            ),
            Field::optional("lists", "Built-in lists: ads, trackers, fonts, media", Shape::array(Shape::one_of(rules::LISTS))),
            Field::optional(
                "scope",
                "Where the rule applies: this tab, its Space, or every tab of the calling agent",
                Shape::one_of(BLOCK_SCOPES),
            )
            .with_default(json!("tab")),
            Field::optional("clear", "Remove the rules in this scope instead", Shape::Bool).with_default(json!(false)),
            tab_param(),
        ],
        Shape::object(vec![
            Field::required("rules", "Rule ids now active in the scope", Shape::array(Shape::string())),
            Field::optional("removed", "Rules removed by clear", Shape::integer()),
        ]),
        Permission::Manage,
        Effects::WRITE,
        &[
            Example { summary: "Block fonts and media", args: r#"{"lists":["fonts","media"]}"#, cli: "block --lists fonts --lists media" },
            Example {
                summary: "Block a script for the whole Space",
                args: r#"{"patterns":["*/chat-widget.js"],"scope":"space"}"#,
                cli: "block --patterns */chat-widget.js --scope space",
            },
            Example { summary: "Remove this tab's rules", args: r#"{"clear":true}"#, cli: "block --clear" },
        ],
    );
    Command::new(spec, block_handler).with_text(|value| {
        let rules: Vec<&str> = value["rules"].as_array().map(|items| items.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        match value["removed"].as_u64() {
            Some(removed) => format!("removed {removed} rules"),
            None => format!("blocking with {}", rules.join(", ")),
        }
    })
}

fn block_scope(ctx: &Ctx<'_>, args: &Value, tab: &str) -> Result<Scope, CommandError> {
    match text(args, "scope").unwrap_or("tab") {
        "space" => ctx
            .browser
            .state
            .find_tab(tab)
            .map(|(space, _)| Scope::Space(space.id.clone()))
            .ok_or_else(|| CommandError::not_found(format!("no tab {tab}"))),
        "agent" => match ctx.caller.agent_id() {
            Some(agent) => Ok(Scope::Agent(agent.to_owned())),
            None => Err(CommandError::new(ErrorCode::NotActionable, "scope agent needs an agent caller")
                .with_hint("use --scope tab or --scope space")),
        },
        _ => Ok(Scope::Tab(tab.to_owned())),
    }
}

fn block_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match util::resolve_tab(ctx.browser, ctx.caller, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let scope = match block_scope(ctx, &args, &tab) {
        Ok(scope) => scope,
        Err(error) => return responder.fail(error),
    };
    let agent = ctx.caller.agent_id().map(str::to_owned);
    let ours = |rule: &BlockRule| rule.scope == scope && (agent.is_none() || rule.agent == agent);
    let mut removed = None;
    if flag(&args, "clear") == Some(true) {
        let before = ctx.browser.env.rules.len();
        ctx.browser.env.rules.retain(|rule| !ours(rule));
        removed = Some(before - ctx.browser.env.rules.len());
    } else {
        let patterns = strings(&args, "patterns");
        let types = strings(&args, "types");
        let lists = strings(&args, "lists");
        if patterns.is_empty() && types.is_empty() && lists.is_empty() {
            return responder
                .fail(CommandError::new(ErrorCode::NotActionable, "nothing to block").with_hint("pass --patterns, --types or --lists"));
        }
        if let Some(bad) =
            types.iter().find(|kind| !rules::TYPES.contains(&kind.as_str()) && kind.as_str() != "xhr" && kind.as_str() != "stylesheet")
        {
            return responder.fail(CommandError::not_found(format!("{bad} is not a resource type")).with_hint(rules::TYPES.join(", ")));
        }
        let id = ctx.browser.env.next("b");
        ctx.browser.env.rules.push(BlockRule { id, scope: scope.clone(), agent: agent.clone(), patterns, types, lists });
    }
    let ids: Vec<String> = ctx.browser.env.rules.iter().filter(|rule| ours(rule)).map(|rule| rule.id.clone()).collect();
    let affected: Vec<String> = ctx
        .browser
        .state
        .all_tabs()
        .into_iter()
        .filter(|(space, entry)| match &scope {
            Scope::Tab(id) => &entry.id == id,
            Scope::Space(id) => &space.id == id,
            Scope::Agent(id) => entry.owner.as_deref() == Some(id.as_str()),
        })
        .map(|(_, entry)| entry.id.clone())
        .collect();
    let value = match removed {
        Some(removed) => json!({ "rules": ids, "removed": removed }),
        None => json!({ "rules": ids }),
    };
    let mut pending = affected.len();
    if pending == 0 {
        return responder.ok(value);
    }
    let shared = std::rc::Rc::new(std::cell::RefCell::new(Some((responder, value))));
    for tab in affected {
        let shared = shared.clone();
        pending -= 1;
        let last = pending == 0;
        refresh_rules(
            ctx.browser,
            ctx.app,
            &tab,
            Some(Box::new(move |_, _, result| {
                if let Err(error) = result
                    && let Some((responder, _)) = shared.borrow_mut().take()
                {
                    return responder
                        .fail(CommandError::new(ErrorCode::NotActionable, format!("the blocking rules did not compile: {error}")));
                }
                if last && let Some((responder, value)) = shared.borrow_mut().take() {
                    responder.ok(value);
                }
            })),
        );
    }
}

pub type RulesDone = Box<dyn FnOnce(&mut Browser, &mut App, Result<(), String>)>;

fn blocks_ads(block_trackers: bool, agent_tab: bool, block_agent_ads: bool) -> bool {
    block_trackers || (agent_tab && block_agent_ads)
}

pub fn tab_rules(browser: &Browser, tab: &str) -> Vec<Value> {
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if blocks_ads(browser.settings.privacy.block_trackers, entry.owner.is_some(), browser.settings.env.block_agent_ads) {
        out.extend(rules::list_rules("ads"));
        out.extend(rules::list_rules("trackers"));
    }
    for rule in browser.env.rules.iter().filter(|rule| rule.applies(tab, &space.id, entry.owner.as_deref())) {
        out.extend(rules::rule_json(rule));
    }
    if browser.env.configs.get(tab).is_some_and(|config| config.offline) {
        out.extend(rules::offline_rules());
    }
    out
}

pub fn refresh_rules(browser: &mut Browser, app: &mut App, tab: &str, done: Option<RulesDone>) {
    let Some(webview) = browser.tabs.webview(tab) else {
        if let Some(done) = done {
            done(browser, app, Ok(()));
        }
        return;
    };
    let rules = tab_rules(browser, tab);
    let mut lists = super::shields::tab_lists(browser, tab);
    if !rules.is_empty() {
        lists.push(rules::encode(&rules));
    }
    app.env_apply_rules(
        webview,
        lists,
        Box::new(move |app, result| {
            if let Some(done) = done {
                crate::browser::with(app, move |browser, app| done(browser, app, result));
            }
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_blocking_covers_every_tab_and_agent_ads_only_agent_tabs() {
        assert!(blocks_ads(true, false, false));
        assert!(blocks_ads(true, true, false));
        assert!(blocks_ads(false, true, true));
        assert!(!blocks_ads(false, false, true));
        assert!(!blocks_ads(false, true, false));
    }

    #[test]
    fn log_entries_keep_only_the_chosen_fields() {
        let entry = json!({ "id": "r1", "url": "https://a.test/", "status": 200, "tab": "t1" });
        assert_eq!(pick_fields(entry.clone(), &["id".into(), "status".into()]), json!({ "id": "r1", "status": 200 }));
        assert_eq!(pick_fields(entry.clone(), &[]), entry);
    }

    #[test]
    fn throttle_profiles_map_to_latency() {
        assert_eq!(latency("3g"), 560);
        assert_eq!(latency("offline"), 0);
        assert_eq!(latency("none"), 0);
    }

    #[test]
    fn fetch_results_parse_prune_and_cap_json() {
        let raw = json!({ "status": 200, "url": "https://a.test/api", "mime": "application/json", "headers": { "set-cookie": "s=1", "etag": "x" }, "body": "{\"items\":[{\"id\":1},{\"id\":2}]}", "size": 30, "truncated": false });
        let out = shape_fetch(raw.clone(), "json", Some("$.items[*].id"), 8192, None).unwrap();
        assert_eq!(out["json"], json!([1, 2]));
        assert_eq!(out["headers"]["set-cookie"], "[redacted]");
        let small = shape_fetch(raw.clone(), "json", None, 5, None).unwrap();
        assert_eq!(small["truncated"], true);
        assert_eq!(small["body"].as_str().unwrap().len(), 5);
        let text = shape_fetch(raw, "text", None, 8192, None).unwrap();
        assert!(text["body"].as_str().unwrap().contains("items"));
    }

    #[test]
    fn caps_respect_char_boundaries() {
        assert_eq!(cap("héllo", 2), ("h".to_string(), true));
        assert_eq!(cap("abc", 5), ("abc".to_string(), false));
    }

    #[test]
    fn summaries_read_as_one_line() {
        let line = summary_line(
            &json!({ "id": "r3", "method": "GET", "status": 200, "type": "fetch", "url": "https://a.test/api/x", "size": 2048, "ms": 12, "mocked": true }),
        );
        assert_eq!(line, "r3 GET 200 fetch /api/x 2.0 KB 12ms mocked");
    }
}
