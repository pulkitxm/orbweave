use std::path::PathBuf;

use orbweave_platform::{Event, WebViewId};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{spec, text};
use crate::browser::Browser;
use crate::command::{Command, Ctx};
use crate::error::{CommandError, ErrorCode};

pub const KEEP: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub id: String,
    pub platform: u32,
    pub url: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub received: u64,
    pub total: Option<u64>,
    pub state: &'static str,
    pub error: Option<String>,
    pub tab: Option<String>,
    pub space: Option<String>,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Downloads {
    pub list: Vec<Download>,
}

impl Downloads {
    pub fn by_platform(&mut self, platform: u32) -> Option<&mut Download> {
        self.list.iter_mut().rev().find(|download| download.platform == platform)
    }

    pub fn get(&self, id: &str) -> Option<&Download> {
        self.list.iter().find(|download| download.id == id)
    }

    pub fn clear_finished(&mut self) -> Vec<String> {
        let (gone, kept): (Vec<Download>, Vec<Download>) =
            std::mem::take(&mut self.list).into_iter().partition(|download| download.state != "in_progress");
        self.list = kept;
        gone.into_iter().map(|download| download.id).collect()
    }
}

pub fn download_json(download: &Download) -> Value {
    json!({
        "download": download.id,
        "url": download.url,
        "name": download.name,
        "path": download.path.as_ref().map(|path| path.display().to_string()),
        "received": download.received,
        "total": download.total,
        "state": download.state,
        "error": download.error,
        "tab": download.tab,
        "started_ms": download.started_ms,
        "finished_ms": download.finished_ms,
    })
}

pub fn active_in(browser: &Browser, tab: &str) -> bool {
    browser.browse.downloads.list.iter().any(|download| download.state == "in_progress" && download.tab.as_deref() == Some(tab))
}

pub fn visible_to(browser: &Browser, caller: &crate::command::Caller) -> Vec<Value> {
    let readable = super::util::readable_spaces(browser, caller);
    browser
        .browse
        .downloads
        .list
        .iter()
        .rev()
        .filter(|download| !caller.is_agent() || download.space.as_ref().is_some_and(|space| readable.contains(space)))
        .map(download_json)
        .collect()
}

pub fn json(browser: &Browser) -> Value {
    Value::Array(browser.browse.downloads.list.iter().rev().map(download_json).collect())
}

fn tab_of(browser: &Browser, webview: WebViewId) -> Option<String> {
    browser.tabs.tab_of(webview).map(str::to_owned)
}

pub fn observe(browser: &mut Browser, event: &Event) {
    let now = orbweave_sys::now_ms();
    match event {
        Event::DownloadStarted { webview, id, url, suggested_name } => {
            let tab = tab_of(browser, *webview);
            let space = tab.as_deref().and_then(|tab| super::util::space_of(browser, tab));
            let download = Download {
                id: format!("d{id}"),
                platform: *id,
                url: url.clone(),
                name: suggested_name.clone(),
                path: None,
                received: 0,
                total: None,
                state: "in_progress",
                error: None,
                tab,
                space,
                started_ms: now,
                finished_ms: None,
            };
            browser.events.emit("download_started", download_json(&download));
            browser.browse.downloads.list.push(download);
            let overflow = browser.browse.downloads.list.len().saturating_sub(KEEP);
            browser.browse.downloads.list.drain(..overflow);
        }
        Event::DownloadProgress { id, received, total } => {
            if let Some(download) = browser.browse.downloads.by_platform(*id) {
                download.received = *received;
                download.total = *total;
            }
        }
        Event::DownloadFinished { id, path, error } => {
            if let Some(download) = browser.browse.downloads.by_platform(*id) {
                download.finished_ms = Some(now);
                download.error = error.clone();
                download.state = if error.is_some() { "failed" } else { "done" };
                if let Some(path) = path {
                    download.name =
                        path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| download.name.clone());
                    download.path = Some(path.clone());
                }
                if download.total.is_none() && download.state == "done" {
                    download.total = Some(download.received);
                }
                let value = download_json(download);
                browser.events.emit("download_finished", value);
            }
        }
        _ => return,
    }
    browser.windows.mark_dirty();
}

pub fn commands() -> Vec<Command> {
    vec![show(), clear(), open(), reveal(), retry()]
}

fn download_shape() -> Shape {
    Shape::object(vec![
        Field::required("download", "Download id such as d3", Shape::string()),
        Field::required("url", "Address it came from", Shape::string()),
        Field::required("name", "File name", Shape::string()),
        Field::optional("path", "Where the file is", Shape::string()),
        Field::required("state", "in_progress, done or failed", Shape::string()),
    ])
}

fn download_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {} {} {}", field("download"), field("state"), field("name"), field("path"))
}

fn show() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: Shape::object(vec![Field::required("downloads", "Recent downloads, newest first", Shape::array(download_shape()))]),
        examples: &[ex!("Show downloads", "{}", "downloads show")],
        ..spec(
            "downloads.show",
            &["downloads", "show"],
            "library",
            "Show downloads",
            "Open the downloads list in the toolbar",
            "Use to check on files being downloaded",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let window = super::util::main_window(ctx.browser, ctx.caller);
        super::window::post(ctx.browser, ctx.app, window, &json!({ "type": "downloads" }));
        responder.ok(json!({ "downloads": visible_to(ctx.browser, ctx.caller) }));
    })
    .with_text(|value| {
        value
            .get("downloads")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(download_text).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    })
}

fn clear() -> Command {
    let spec = orbweave_registry::CommandSpec {
        output: Shape::object(vec![Field::required("cleared", "Downloads removed from the list", Shape::array(Shape::string()))]),
        examples: &[ex!("Clear finished downloads", "{}", "downloads clear")],
        ..spec(
            "downloads.clear",
            &["downloads", "clear"],
            "library",
            "Clear downloads",
            "Remove finished and failed downloads from the list; files stay on disk",
            "Use to tidy the downloads list",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let cleared = ctx.browser.browse.downloads.clear_finished();
        ctx.browser.windows.mark_dirty();
        responder.ok(json!({ "cleared": cleared }));
    })
    .with_text(|value| format!("cleared {}", value.get("cleared").and_then(Value::as_array).map_or(0, Vec::len)))
}

fn target<'a>(ctx: &'a Ctx<'_>, args: &Value) -> Result<&'a Download, CommandError> {
    let id = text(args, "download").unwrap_or_default();
    let download = ctx
        .browser
        .browse
        .downloads
        .get(id)
        .ok_or_else(|| CommandError::not_found(format!("no download {id}")).with_hint("downloads_show"))?;
    if ctx.caller.is_agent() {
        let space =
            download.space.as_deref().ok_or_else(|| CommandError::not_found(format!("no download {id}")).with_hint("downloads_show"))?;
        super::util::guard_space(ctx.browser, ctx.caller, space, Permission::Manage)?;
    }
    Ok(download)
}

pub fn retry_webview(browser: &Browser, download: &Download) -> Option<WebViewId> {
    let space = download.space.as_deref()?;
    let in_space = |tab: &str| super::util::space_of(browser, tab).as_deref() == Some(space);
    download
        .tab
        .as_deref()
        .filter(|tab| in_space(tab))
        .and_then(|tab| browser.tabs.webview(tab))
        .or_else(|| browser.state.space(space)?.tabs().iter().find_map(|tab| browser.tabs.webview(&tab.id)))
}

fn finished_path(download: &Download) -> Result<PathBuf, CommandError> {
    match (&download.path, download.state) {
        (Some(path), "done") if path.exists() => Ok(path.clone()),
        (Some(path), "done") => Err(CommandError::not_found(format!("{} was moved or deleted", path.display()))),
        _ => Err(CommandError::new(ErrorCode::NotActionable, format!("{} has not finished", download.id)).with_hint("downloads_wait")),
    }
}

fn id_spec(
    id: &'static str,
    cli: &'static [&'static str],
    title: &'static str,
    summary: &'static str,
    when: &'static str,
    permission: Permission,
    examples: &'static [orbweave_registry::Example],
) -> orbweave_registry::CommandSpec {
    orbweave_registry::CommandSpec {
        positionals: &["download"],
        params: vec![Field::required("download", "Download id such as d3", Shape::string())],
        output: download_shape(),
        examples,
        ..spec(id, cli, "library", title, summary, when, permission)
    }
}

fn open() -> Command {
    let spec = id_spec(
        "download.open",
        &["download", "open"],
        "Open download",
        "Open a downloaded file with its default app",
        "Use when the user wants to look at a file they downloaded",
        Permission::Admin,
        &[ex!("Open a download", r#"{"download":"d3"}"#, "download open d3")],
    );
    Command::new(spec, |ctx, args, responder| {
        let download = match target(ctx, &args) {
            Ok(download) => download.clone(),
            Err(error) => return responder.fail(error),
        };
        match finished_path(&download) {
            Ok(path) if ctx.app.open_path(&path) => responder.ok(download_json(&download)),
            Ok(path) => responder.fail(CommandError::unsupported(format!("no app opened {}", path.display())).with_hint("download_reveal")),
            Err(error) => responder.fail(error),
        }
    })
    .with_text(download_text)
}

fn reveal() -> Command {
    let spec = id_spec(
        "download.reveal",
        &["download", "reveal"],
        "Show in folder",
        "Show a downloaded file in the file manager",
        "Use to find where a download was saved",
        Permission::Manage,
        &[ex!("Reveal a download", r#"{"download":"d3"}"#, "download reveal d3")],
    );
    Command::new(spec, |ctx, args, responder| {
        let download = match target(ctx, &args) {
            Ok(download) => download.clone(),
            Err(error) => return responder.fail(error),
        };
        match finished_path(&download) {
            Ok(path) => {
                ctx.app.reveal_path(&path);
                responder.ok(download_json(&download));
            }
            Err(error) => responder.fail(error),
        }
    })
    .with_text(download_text)
}

fn retry() -> Command {
    let spec = id_spec(
        "download.retry",
        &["download", "retry"],
        "Retry download",
        "Start a failed download again from its address",
        "Use after a download failed because of a network problem",
        Permission::Manage,
        &[ex!("Retry a download", r#"{"download":"d3"}"#, "download retry d3")],
    );
    Command::new(spec, |ctx, args, responder| {
        let download = match target(ctx, &args) {
            Ok(download) => download.clone(),
            Err(error) => return responder.fail(error),
        };
        if download.state == "in_progress" {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{} is still downloading", download.id)));
        }
        let Some(webview) = retry_webview(ctx.browser, &download) else {
            return responder.fail(
                CommandError::new(ErrorCode::NotActionable, "open a tab in the download's Space first; downloads start from a page")
                    .with_hint("tab_open"),
            );
        };
        if !ctx.app.start_download(webview, &download.url) {
            return responder.fail(CommandError::unsupported("this platform cannot start downloads yet"));
        }
        responder.ok(download_json(&download));
    })
    .with_text(download_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: u32, state: &'static str) -> Download {
        Download {
            id: format!("d{id}"),
            platform: id,
            url: "https://a.test/f.zip".into(),
            name: "f.zip".into(),
            path: None,
            received: 0,
            total: None,
            state,
            error: None,
            tab: None,
            space: None,
            started_ms: 0,
            finished_ms: None,
        }
    }

    #[test]
    fn clearing_keeps_running_downloads() {
        let mut downloads = Downloads { list: vec![sample(1, "done"), sample(2, "in_progress"), sample(3, "failed")] };
        assert_eq!(downloads.clear_finished(), vec!["d1".to_owned(), "d3".to_owned()]);
        assert_eq!(downloads.list.len(), 1);
        assert!(downloads.by_platform(2).is_some());
    }

    #[test]
    fn unfinished_downloads_cannot_be_opened() {
        assert!(finished_path(&sample(1, "in_progress")).is_err());
    }
}
