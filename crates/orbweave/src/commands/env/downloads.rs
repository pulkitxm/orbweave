use std::path::{Path, PathBuf};
use std::time::Duration;

use orbweave_platform::slices::env::{PdfRefusal, pdf_text};
use orbweave_platform::{App, Event};
use orbweave_registry::{Effects, Example, Field, Permission, Shape};
use serde::Serialize;
use serde_json::{Value, json};

use super::spec;
use super::util::{self, glob_match, int, text};
use crate::browser::Browser;
use crate::browser::timers::TimerId;
use crate::command::{Caller, Command, Ctx, Responder};
use crate::commands::data::jobs::background;
use crate::error::{CommandError, ErrorCode};

pub const STATES: &[&str] = &["in_progress", "complete", "held", "failed", "cancelled"];
pub const READ_AS: &[&str] = &["text", "markdown", "meta"];
const MIB: u64 = 1024 * 1024;
const RISKY: &[&str] = &[
    "exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "dmg", "pkg", "app", "command", "sh", "jar", "apk", "deb", "rpm", "appimage",
    "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "iso",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Download {
    pub id: String,
    #[serde(skip)]
    pub platform: u32,
    pub name: String,
    pub path: Option<String>,
    pub url: String,
    pub tab: Option<String>,
    pub owner: Option<String>,
    pub state: String,
    pub received: u64,
    pub total: Option<u64>,
    pub mime: String,
    pub error: Option<String>,
    #[serde(rename = "startedAt")]
    pub started_at: i64,
    #[serde(skip)]
    pub claimed: bool,
}

pub struct Waiter {
    pub id: u64,
    pub pattern: Option<String>,
    pub owner: Option<String>,
    pub responder: Responder,
    pub timer: TimerId,
}

#[derive(Default)]
pub struct Downloads {
    pub items: Vec<Download>,
    pub waiters: Vec<Waiter>,
    next: u64,
    next_waiter: u64,
}

impl std::fmt::Debug for Downloads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Downloads").field("items", &self.items).field("waiters", &self.waiters.len()).finish()
    }
}

impl Downloads {
    pub fn get(&self, id: &str) -> Option<&Download> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn by_platform(&mut self, platform: u32) -> Option<&mut Download> {
        self.items.iter_mut().rev().find(|item| item.platform == platform)
    }

    pub fn start(&mut self, platform: u32, url: &str, name: &str, tab: Option<String>, owner: Option<String>) -> String {
        self.next += 1;
        let id = format!("d{}", self.next);
        self.items.push(Download {
            id: id.clone(),
            platform,
            name: name.to_owned(),
            path: None,
            url: url.to_owned(),
            tab,
            owner,
            state: "in_progress".into(),
            received: 0,
            total: None,
            mime: mime_of(name).to_owned(),
            error: None,
            started_at: orbweave_sys::now_ms(),
            claimed: false,
        });
        id
    }
}

pub fn mime_of(name: &str) -> &'static str {
    let ext = Path::new(name).extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "csv" => "text/csv",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "mp4" => "video/mp4",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        _ => "application/octet-stream",
    }
}

pub fn risky(name: &str, size: u64, max_mb: u64) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    if lower.contains('.') && RISKY.contains(&ext) {
        return Some(if matches!(ext, "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "iso") {
            "archive"
        } else {
            "executable"
        });
    }
    if size > max_mb.saturating_mul(MIB) {
        return Some("large");
    }
    None
}

fn visible(item: &Download, owner: Option<&str>) -> bool {
    owner.is_none() || item.owner.as_deref() == owner
}

pub fn commands() -> Vec<Command> {
    vec![downloads_list(), download_wait(), download_cancel(), downloads_keep(), file_read()]
}

fn download_shape() -> Shape {
    Shape::object(vec![
        Field::required("id", "Download id such as d3", Shape::string()),
        Field::required("name", "File name", Shape::string()),
        Field::optional("path", "Where the file is", Shape::string()),
        Field::required("url", "Source URL", Shape::string()),
        Field::optional("tab", "Tab that started it", Shape::string()),
        Field::required("state", "in_progress, complete, held, failed or cancelled", Shape::string()),
        Field::required("received", "Bytes received", Shape::integer()),
        Field::optional("total", "Expected bytes", Shape::integer()),
        Field::required("mime", "MIME type from the name", Shape::string()),
        Field::optional("error", "Why it failed or is held", Shape::string()),
    ])
}

fn downloads_list() -> Command {
    let spec = spec(
        "downloads.list",
        "List downloads",
        "List downloads with their state, size and path",
        "Use to find a file a page saved; agents see only their own downloads",
        "files",
        &["downloads", "list"],
        &[],
        vec![
            Field::optional("since", "Only downloads after this id, such as d3", Shape::string()),
            Field::optional("state", "Only this state", Shape::one_of(STATES)),
        ],
        Shape::object(vec![Field::required("downloads", "Downloads, oldest first", Shape::array(download_shape()))]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Every download", args: "{}", cli: "downloads list" },
            Example {
                summary: "Finished downloads after d3",
                args: r#"{"since":"d3","state":"complete"}"#,
                cli: "downloads list --since d3 --state complete",
            },
        ],
    );
    Command::new(spec, list_handler).with_text(list_text)
}

fn number(id: &str) -> u64 {
    id.trim_start_matches('d').parse().unwrap_or(0)
}

fn list_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let owner = ctx.caller.agent_id();
    let since = text(&args, "since").map(number);
    let state = text(&args, "state");
    let items: Vec<&Download> = ctx
        .browser
        .env
        .downloads
        .items
        .iter()
        .filter(|item| visible(item, owner))
        .filter(|item| since.is_none_or(|since| number(&item.id) > since))
        .filter(|item| state.is_none_or(|state| item.state == state))
        .collect();
    responder.ok(json!({ "downloads": items }));
}

fn item_line(item: &Value) -> String {
    let size = item["total"].as_u64().or_else(|| item["received"].as_u64()).map(util::human_size).unwrap_or_else(|| "-".into());
    let mut line = format!(
        "{} {} {} {}",
        item["id"].as_str().unwrap_or_default(),
        item["state"].as_str().unwrap_or_default(),
        item["name"].as_str().unwrap_or_default(),
        size
    );
    if let Some(path) = item["path"].as_str() {
        line.push_str(&format!(" {path}"));
    }
    if let Some(error) = item["error"].as_str() {
        line.push_str(&format!(" ({error})"));
    }
    line
}

fn list_text(value: &Value) -> String {
    let items = value["downloads"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return "no downloads".into();
    }
    items.iter().map(item_line).collect::<Vec<_>>().join("\n")
}

fn download_wait() -> Command {
    let spec = spec(
        "download.wait",
        "Wait for a download",
        "Wait until a download finishes and return its path, size and SHA-256",
        "Use right after the click that starts a download",
        "files",
        &["download", "wait"],
        &[],
        vec![
            Field::optional("match", "File name glob or URL substring, such as *.csv", Shape::string()),
            Field::optional("timeout", "Milliseconds to wait", Shape::int_range(0, 600_000)).with_default(json!(30_000)),
        ],
        Shape::object(vec![
            Field::required("id", "Download id", Shape::string()),
            Field::required("name", "File name", Shape::string()),
            Field::required("path", "Where the file is", Shape::string()),
            Field::required("size", "Bytes", Shape::integer()),
            Field::required("mime", "MIME type", Shape::string()),
            Field::required("sha256", "SHA-256 of the file", Shape::string()),
            Field::required("held", "The file is quarantined until downloads_keep approves it", Shape::Bool),
            Field::optional("reason", "Why it is held", Shape::string()),
        ]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Wait for any download", args: "{}", cli: "download wait" },
            Example { summary: "Wait for a CSV export", args: r#"{"match":"*.csv"}"#, cli: "download wait --match *.csv" },
        ],
    );
    Command::new(spec, wait_handler).with_text(|value| {
        let mut line = format!(
            "{} {} {} sha256 {}",
            value["id"].as_str().unwrap_or_default(),
            value["path"].as_str().unwrap_or_default(),
            util::human_size(value["size"].as_u64().unwrap_or(0)),
            value["sha256"].as_str().unwrap_or_default()
        );
        if value["held"] == true {
            line.push_str(&format!(
                "\nheld ({}); approve with downloads_keep {}",
                value["reason"].as_str().unwrap_or("risky"),
                value["id"].as_str().unwrap_or_default()
            ));
        }
        line
    })
}

fn matches(item: &Download, pattern: Option<&str>) -> bool {
    match pattern {
        None => true,
        Some(pattern) => glob_match(pattern, &item.name) || util::matches_text(pattern, &item.url) || item.id == pattern,
    }
}

fn finished(item: &Download) -> bool {
    item.state == "complete" || item.state == "held"
}

fn wait_result(item: &Download) -> Result<Value, CommandError> {
    if item.state == "failed" || item.state == "cancelled" {
        return Err(CommandError::new(
            ErrorCode::NotActionable,
            format!("{} {}: {}", item.id, item.state, item.error.clone().unwrap_or_default()),
        )
        .with_hint("downloads_list"));
    }
    let path = item.path.clone().unwrap_or_default();
    let digest = orbweave_sys::hash::sha256_file(Path::new(&path)).map(|digest| orbweave_sys::hash::hex(&digest)).unwrap_or_default();
    let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(item.received);
    let held = item.state == "held";
    Ok(json!({
        "id": item.id,
        "name": item.name,
        "path": path,
        "size": size,
        "mime": item.mime,
        "sha256": digest,
        "held": held,
        "reason": if held { item.error.clone() } else { None },
    }))
}

fn wait_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let owner = ctx.caller.agent_id().map(str::to_owned);
    let pattern = text(&args, "match").map(str::to_owned);
    let downloads = &mut ctx.browser.env.downloads;
    if let Some(item) = downloads.items.iter_mut().find(|item| {
        !item.claimed && visible(item, owner.as_deref()) && matches(item, pattern.as_deref()) && (finished(item) || item.state == "failed")
    }) {
        item.claimed = true;
        let item = item.clone();
        return responder.result(wait_result(&item));
    }
    let timeout = int(&args, "timeout").unwrap_or(30_000).max(0) as u64;
    downloads.next_waiter += 1;
    let id = downloads.next_waiter;
    let label = pattern.clone().unwrap_or_else(|| "any file".into());
    let timer = ctx.browser.timers.after(
        Duration::from_millis(timeout),
        Box::new(move |browser: &mut Browser, _app: &mut App| {
            let waiters = &mut browser.env.downloads.waiters;
            if let Some(index) = waiters.iter().position(|waiter| waiter.id == id) {
                let waiter = waiters.remove(index);
                waiter.responder.fail(
                    CommandError::timeout(format!("no download matching {label} finished in {timeout} ms")).with_hint("downloads_list"),
                );
            }
        }),
    );
    ctx.browser.env.downloads.waiters.push(Waiter { id, pattern, owner, responder, timer });
}

fn download_cancel() -> Command {
    let spec = spec(
        "download.cancel",
        "Cancel a download",
        "Stop a download that is still in progress",
        "Use when a page starts a download you do not want",
        "files",
        &["download", "cancel"],
        &["id"],
        vec![Field::required("id", "Download id such as d3", Shape::string())],
        super::ok_output(),
        Permission::Manage,
        Effects { destructive: true, ..Effects::WRITE },
        &[Example { summary: "Cancel d3", args: r#"{"id":"d3"}"#, cli: "download cancel d3" }],
    );
    Command::new(spec, cancel_handler).with_text(|_| "cancelled".into())
}

fn owned<'a>(browser: &'a Browser, caller: &Caller, id: &str) -> Result<&'a Download, CommandError> {
    browser
        .env
        .downloads
        .get(id)
        .filter(|item| visible(item, caller.agent_id()))
        .ok_or_else(|| CommandError::not_found(format!("no download {id}")).with_hint("downloads_list"))
}

fn cancel_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let item = match owned(ctx.browser, ctx.caller, &id) {
        Ok(item) => item.clone(),
        Err(error) => return responder.fail(error),
    };
    if item.state != "in_progress" {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{id} is already {}", item.state)).with_hint("downloads_list"));
    }
    if !ctx.app.env_cancel_download(item.platform) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{id} could not be cancelled")));
    }
    if let Some(entry) = ctx.browser.env.downloads.by_platform(item.platform) {
        entry.state = "cancelled".into();
    }
    responder.ok(json!({ "ok": true }));
}

fn downloads_keep() -> Command {
    let spec = spec(
        "downloads.keep",
        "Keep a held download",
        "Approve a quarantined executable, archive or large download, or discard it",
        "Use after download_wait reports a held file and the person agrees to keep it",
        "files",
        &["downloads", "keep"],
        &["id"],
        vec![
            Field::required("id", "Download id such as d3", Shape::string()),
            Field::optional("discard", "Delete the file instead of keeping it", Shape::Bool).with_default(json!(false)),
        ],
        Shape::object(vec![
            Field::required("id", "Download id", Shape::string()),
            Field::required("state", "complete when kept, cancelled when discarded", Shape::string()),
            Field::optional("path", "Where the file is", Shape::string()),
        ]),
        Permission::Sensitive,
        Effects::WRITE,
        &[
            Example { summary: "Keep a held installer", args: r#"{"id":"d4"}"#, cli: "downloads keep d4" },
            Example { summary: "Throw it away", args: r#"{"id":"d4","discard":true}"#, cli: "downloads keep d4 --discard" },
        ],
    );
    Command::new(spec, keep_handler)
        .with_text(|value| format!("{} {}", value["id"].as_str().unwrap_or_default(), value["state"].as_str().unwrap_or_default()))
}

fn keep_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let id = text(&args, "id").unwrap_or_default().to_owned();
    let item = match owned(ctx.browser, ctx.caller, &id) {
        Ok(item) => item.clone(),
        Err(error) => return responder.fail(error),
    };
    if item.state != "held" {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{id} is {}, not held", item.state)).with_hint("downloads_list"));
    }
    let discard = util::flag(&args, "discard") == Some(true);
    if discard && let Some(path) = &item.path {
        let _ = std::fs::remove_file(path);
    }
    let Some(entry) = ctx.browser.env.downloads.items.iter_mut().find(|entry| entry.id == id) else {
        return responder.fail(CommandError::not_found(format!("no download {id}")));
    };
    entry.state = if discard { "cancelled".into() } else { "complete".into() };
    entry.error = if discard { Some("discarded".into()) } else { None };
    if discard {
        entry.path = None;
    }
    let value = json!({ "id": id, "state": entry.state, "path": entry.path });
    responder.ok(value);
}

fn file_read() -> Command {
    let spec = spec(
        "file.read",
        "Read a downloaded file",
        "Read a file from the agent's download folder as text, markdown or metadata",
        "Use after download_wait to read a CSV, text file or PDF without leaving the browser",
        "files",
        &["file", "read"],
        &["path"],
        vec![
            Field::required("path", "Download id such as d3, or a path inside the agent download folder", Shape::string()),
            Field::optional("as", "text, markdown (PDF text extraction) or meta", Shape::one_of(READ_AS)).with_default(json!("text")),
            Field::optional("maxChars", "Cap on returned content", Shape::int_range(1, 2_000_000)).with_default(json!(20_000)),
        ],
        Shape::object(vec![
            Field::required("path", "Resolved file path", Shape::string()),
            Field::required("size", "Bytes", Shape::integer()),
            Field::required("mime", "MIME type from the name", Shape::string()),
            Field::required("sha256", "SHA-256 of the file", Shape::string()),
            Field::optional("content", "File content, capped", Shape::string()),
            Field::required("truncated", "Content was cut at maxChars", Shape::Bool),
        ]),
        Permission::Read,
        Effects::READ,
        &[
            Example { summary: "Read a CSV download", args: r#"{"path":"d3"}"#, cli: "file read d3" },
            Example {
                summary: "Read a PDF as markdown",
                args: r#"{"path":"report.pdf","as":"markdown"}"#,
                cli: "file read report.pdf --as markdown",
            },
        ],
    );
    Command::new(spec, read_handler).with_text(|value| match value["content"].as_str() {
        Some(content) => format!("{}{}", content, if value["truncated"] == true { "\n(truncated; raise --max-chars)" } else { "" }),
        None => format!(
            "{} {} {} sha256 {}",
            value["path"].as_str().unwrap_or_default(),
            value["mime"].as_str().unwrap_or_default(),
            util::human_size(value["size"].as_u64().unwrap_or(0)),
            value["sha256"].as_str().unwrap_or_default()
        ),
    })
}

pub fn resolve_file(browser: &Browser, caller: &Caller, raw: &str) -> Result<PathBuf, CommandError> {
    let stem = raw.split('.').next().unwrap_or(raw);
    let by_id = browser.env.downloads.get(raw).or_else(|| browser.env.downloads.get(stem)).filter(|item| visible(item, caller.agent_id()));
    if let Some(item) = by_id {
        if item.state == "held" {
            return Err(CommandError::denied(format!("{} is held for approval", item.id)).with_hint(format!("downloads_keep {}", item.id)));
        }
        if let Some(path) = &item.path {
            return Ok(PathBuf::from(path));
        }
    }
    let root = if caller.is_agent() { util::caller_folder(browser, caller) } else { util::downloads_root(browser).join("orbweave") };
    let candidate = if Path::new(raw).is_absolute() { PathBuf::from(raw) } else { root.join(raw) };
    let resolved = candidate
        .canonicalize()
        .map_err(|_| CommandError::not_found(format!("no file {raw} in {}", root.display())).with_hint("downloads_list"))?;
    let root = root.canonicalize().unwrap_or(root);
    if !resolved.starts_with(&root) {
        return Err(CommandError::denied(format!("{raw} is outside the download folder {}", root.display()))
            .with_hint("file_read reads only downloads"));
    }
    if browser
        .env
        .downloads
        .items
        .iter()
        .any(|item| item.state == "held" && item.path.as_deref().map(Path::new) == Some(resolved.as_path()))
    {
        return Err(CommandError::denied(format!("{raw} is held for approval")).with_hint("downloads_keep"));
    }
    Ok(resolved)
}

pub fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut skip = false;
    let lower = html.to_ascii_lowercase();
    let mut index = 0;
    let bytes = html.as_bytes();
    while index < bytes.len() {
        if !in_tag && bytes[index] == b'<' {
            in_tag = true;
            let rest = &lower[index..];
            if rest.starts_with("<script") || rest.starts_with("<style") {
                skip = true;
            } else if rest.starts_with("</script") || rest.starts_with("</style") {
                skip = false;
            } else if rest.starts_with("<br")
                || rest.starts_with("<p")
                || rest.starts_with("</p")
                || rest.starts_with("<li")
                || rest.starts_with("<h")
                || rest.starts_with("<tr")
                || rest.starts_with("<div")
            {
                out.push('\n');
            }
        } else if in_tag && bytes[index] == b'>' {
            in_tag = false;
        } else if !in_tag && !skip {
            let ch = html[index..].chars().next().unwrap_or(' ');
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        index += 1;
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    decoded.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

fn unreadable_pdf(refusal: PdfRefusal) -> CommandError {
    let hint = match refusal {
        PdfRefusal::NoText => "file_read --as meta",
        PdfRefusal::NeedsPassword => "the file opens only with its password; file_read --as meta",
        PdfRefusal::UnknownEncryption => "the file is encrypted in a way that cannot be read; file_read --as meta",
    };
    CommandError::unsupported("this PDF has no extractable text on this platform").with_hint(hint)
}

fn read_handler(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let raw = text(&args, "path").unwrap_or_default();
    let path = match resolve_file(ctx.browser, ctx.caller, raw) {
        Ok(path) => path,
        Err(error) => return responder.fail(error),
    };
    let meta = match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => meta,
        _ => return responder.fail(CommandError::not_found(format!("{} is not a file", path.display()))),
    };
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned();
    let mime = mime_of(&name);
    let digest = orbweave_sys::hash::sha256_file(&path).map(|digest| orbweave_sys::hash::hex(&digest)).unwrap_or_default();
    let mode = text(&args, "as").unwrap_or("text");
    let max = int(&args, "maxChars").unwrap_or(20_000).max(1) as usize;
    let mut out = json!({ "path": path.display().to_string(), "size": meta.len(), "mime": mime, "sha256": digest, "truncated": false });
    if mode != "meta" {
        if mime == "application/pdf" {
            return background(
                ctx.browser,
                "read-pdf",
                move || pdf_text(&path),
                move |_, _, text| match text {
                    Ok(text) => responder.ok(with_content(out, &text, max)),
                    Err(refusal) => responder.fail(unreadable_pdf(refusal)),
                },
            );
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("cannot read {}: {error}", path.display())));
            }
        };
        if bytes.iter().take(4096).any(|byte| *byte == 0) {
            return responder.fail(CommandError::unsupported(format!("{name} is binary")).with_hint("file_read --as meta"));
        }
        let text = String::from_utf8_lossy(&bytes);
        let html = mode == "markdown" && mime == "text/html";
        out = with_content(out, &if html { strip_html(&text).into() } else { text }, max);
    }
    responder.ok(out);
}

fn with_content(mut out: Value, content: &str, max: usize) -> Value {
    let end = content.char_indices().nth(max).map(|(at, _)| at);
    out["content"] = json!(&content[..end.unwrap_or(content.len())]);
    out["truncated"] = json!(end.is_some());
    out
}

fn tab_owner(browser: &Browser, webview: orbweave_platform::WebViewId) -> (Option<String>, Option<String>) {
    let tab = browser.tabs.tab_of(webview).map(str::to_owned);
    let owner = tab.as_deref().and_then(|tab| browser.state.find_tab(tab)).and_then(|(_, entry)| entry.owner.clone());
    (tab, owner)
}

pub fn on_event(browser: &mut Browser, app: &mut App, event: &Event) {
    match event {
        Event::DownloadStarted { webview, id, url, suggested_name } => {
            let (tab, owner) = tab_owner(browser, *webview);
            let download = browser.env.downloads.start(*id, url, suggested_name, tab.clone(), owner.clone());
            browser.events.emit("download_started", json!({ "download": download, "name": suggested_name, "tab": tab, "owner": owner }));
        }
        Event::DownloadProgress { id, received, total } => {
            if let Some(item) = browser.env.downloads.by_platform(*id) {
                item.received = *received;
                item.total = *total;
            }
        }
        Event::DownloadFinished { id, path, error } => finish(browser, app, *id, path.clone(), error.clone()),
        _ => {}
    }
}

fn finish(browser: &mut Browser, app: &mut App, platform: u32, path: Option<PathBuf>, error: Option<String>) {
    let max_mb = browser.settings.env.max_download_mb;
    let Some(item) = browser.env.downloads.by_platform(platform) else {
        return;
    };
    if item.state == "cancelled" {
        return;
    }
    match (&path, &error) {
        (Some(path), None) => {
            let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(item.received);
            item.received = size;
            item.total = Some(size);
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                item.name = name.to_owned();
                item.mime = mime_of(name).to_owned();
            }
            item.path = Some(path.display().to_string());
            let reason = if item.owner.is_some() { risky(&item.name, size, max_mb) } else { None };
            match reason {
                Some(reason) => {
                    app.env_quarantine(path);
                    item.state = "held".into();
                    item.error = Some(reason.into());
                }
                None => item.state = "complete".into(),
            }
        }
        _ => {
            item.state = if error.as_deref().is_some_and(|error| error.contains("cancel")) { "cancelled".into() } else { "failed".into() };
            item.error = Some(error.unwrap_or_else(|| "the download failed".into()));
        }
    }
    let item = item.clone();
    browser.events.emit(
        "download_done",
        json!({ "download": item.id, "state": item.state, "path": item.path, "name": item.name, "owner": item.owner }),
    );
    let waiters = std::mem::take(&mut browser.env.downloads.waiters);
    let mut claimed = false;
    for waiter in waiters {
        if !claimed && visible(&item, waiter.owner.as_deref()) && matches(&item, waiter.pattern.as_deref()) {
            claimed = true;
            browser.timers.cancel(waiter.timer);
            waiter.responder.result(wait_result(&item));
        } else {
            browser.env.downloads.waiters.push(waiter);
        }
    }
    if claimed && let Some(entry) = browser.env.downloads.items.iter_mut().find(|entry| entry.id == item.id) {
        entry.claimed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_files_are_held() {
        assert_eq!(risky("setup.exe", 10, 500), Some("executable"));
        assert_eq!(risky("site.tar.gz", 10, 500), Some("archive"));
        assert_eq!(risky("video.mp4", 600 * MIB, 500), Some("large"));
        assert_eq!(risky("report.csv", 10, 500), None);
        assert_eq!(risky("README", 10, 500), None);
    }

    #[test]
    fn mime_types_follow_extensions() {
        assert_eq!(mime_of("a.CSV"), "text/csv");
        assert_eq!(mime_of("a.pdf"), "application/pdf");
        assert_eq!(mime_of("a"), "application/octet-stream");
    }

    #[test]
    fn matching_uses_globs_urls_and_ids() {
        let mut downloads = Downloads::default();
        let id = downloads.start(7, "https://a.test/export?format=csv", "report.csv", None, Some("bot".into()));
        let item = downloads.get(&id).unwrap();
        assert!(matches(item, Some("*.csv")));
        assert!(matches(item, Some("/export")));
        assert!(matches(item, Some("d1")));
        assert!(!matches(item, Some("*.pdf")));
        assert!(visible(item, Some("bot")));
        assert!(!visible(item, Some("other")));
        assert!(visible(item, None));
    }

    #[test]
    fn html_is_reduced_to_text_lines() {
        let text = strip_html("<html><style>p{}</style><h1>Title</h1><p>One &amp; two</p><script>x()</script><p>Three</p></html>");
        assert_eq!(text, "Title\nOne & two\nThree");
    }
}
