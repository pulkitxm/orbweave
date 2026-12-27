use std::borrow::Cow;
use std::path::{Path, PathBuf};

use orbweave_platform::slices::browse::{Destination, SaveRequest};
use orbweave_platform::{App, Event, Pick, Reply, WebViewId, WindowId};
use orbweave_registry::{Field, Permission, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::util::{spec, text};
use crate::browser::tabs::{became_download, page_url};
use crate::browser::{Browser, windows};
use crate::command::{Caller, Command, Ctx, Surface};
use crate::error::{CommandError, ErrorCode};

pub const KEEP: usize = 200;
pub const DOWNLOADS_FILE: &str = "downloads.json";
const INTERRUPTED: &str = "orbweave closed before this download finished";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub id: String,
    #[serde(skip)]
    pub platform: u32,
    pub url: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub chosen: Option<PathBuf>,
    pub received: u64,
    pub total: Option<u64>,
    pub state: Cow<'static, str>,
    pub error: Option<String>,
    pub tab: Option<String>,
    pub space: Option<String>,
    #[serde(skip)]
    pub private: bool,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Downloads {
    pub list: Vec<Download>,
    holders: Vec<(u32, WebViewId)>,
}

impl Downloads {
    pub fn saved(&self) -> Vec<Download> {
        self.list.iter().filter(|download| !download.private).cloned().collect()
    }

    pub fn restore(&mut self, saved: Vec<Download>) {
        for (index, mut download) in saved.into_iter().enumerate() {
            download.id = format!("r{}", index + 1);
            download.tab = None;
            if download.state == "in_progress" {
                download.state = "failed".into();
                download.error = Some(INTERRUPTED.into());
                download.finished_ms = Some(download.started_ms);
            }
            self.list.push(download);
        }
    }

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

fn owned_json(download: &Download, owner: Option<String>) -> Value {
    let mut value = download_json(download);
    value["owner"] = json!(owner);
    value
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saving {
    pub setting: bool,
    pub hidden: bool,
    pub agent: bool,
    pub background: bool,
    pub visible: bool,
}

pub fn asks_where(saving: Saving) -> bool {
    saving.setting && saving.visible && !saving.hidden && !saving.agent && !saving.background
}

pub fn started_in_window(caller: &Caller) -> bool {
    matches!(caller, Caller::Human(Surface::Chrome(_) | Surface::Menu | Surface::Shortcut))
}

pub fn asking_window(browser: &Browser, tab: &str) -> Option<WindowId> {
    let (_, entry) = browser.state.find_tab(tab)?;
    let held = browser.agents.ids().filter_map(|id| browser.agents.get(id)).any(|session| session.tabs.iter().any(|held| held == tab));
    let window = browser.windows.showing(tab).map(|window| window.id);
    let saving = Saving {
        setting: browser.settings.general.ask_where_to_save,
        hidden: orbweave_platform::is_hidden(),
        agent: entry.owner.is_some() || held,
        background: entry.background,
        visible: window.is_some(),
    };
    window.filter(|_| asks_where(saving))
}

pub fn ask(app: &mut App, window: WindowId, suggested: &Path, reply: Reply<Option<PathBuf>>) {
    if let Some(dir) = suggested.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let pick = Pick::Save { suggested: suggested.to_owned(), types: Vec::new() };
    app.pick(Some(window), pick, Box::new(move |app, paths| reply(app, paths.map(|paths| paths.into_iter().next()))));
}

pub fn choose_destination(browser: &mut Browser, app: &mut App, request: SaveRequest) {
    let SaveRequest { webview, suggested, reply, .. } = request;
    let Some(window) = tab_of(browser, webview).and_then(|tab| asking_window(browser, &tab)) else {
        return reply(Destination::Usual);
    };
    let answered = move |app: &mut App, answer| {
        let place = destination(answer);
        if place == Destination::Cancelled {
            crate::browser::with(app, move |browser, app| {
                if let Some(tab) = tab_of(browser, webview).filter(|tab| browser.tabs.live(tab).is_some_and(|live| live.arriving)) {
                    became_download(browser, app, &tab);
                }
            });
        }
        reply(place);
    };
    ask(app, window, &suggested, Box::new(answered));
}

fn destination(answer: Result<Option<PathBuf>, String>) -> Destination {
    match answer {
        Ok(Some(path)) => Destination::Chosen(path),
        Ok(None) => Destination::Cancelled,
        Err(error) => {
            eprintln!("orbweave: saving to the downloads folder: {error}");
            Destination::Usual
        }
    }
}

pub fn chosen(browser: &mut Browser, platform: u32, path: PathBuf) {
    if let Some(download) = browser.browse.downloads.by_platform(platform) {
        download.chosen = Some(path);
    }
}

fn retry_destination(chosen: Option<&PathBuf>, caller: &Caller) -> Option<Destination> {
    match chosen {
        Some(path) => Some(Destination::Chosen(super::navigation::unique_path(path.clone()))),
        None if started_in_window(caller) => None,
        None => Some(Destination::Usual),
    }
}

fn tab_of(browser: &Browser, webview: WebViewId) -> Option<String> {
    browser.tabs.tab_of(webview).map(str::to_owned)
}

pub fn observe(browser: &mut Browser, app: &mut App, event: &Event) {
    let now = orbweave_sys::now_ms();
    match event {
        Event::DownloadStarted { webview, id, url, suggested_name } => {
            let tab = tab_of(browser, *webview);
            let space = tab.as_deref().and_then(|tab| super::util::space_of(browser, tab));
            let private = space.as_deref().and_then(|space| browser.state.space(space)).is_none_or(|space| space.ephemeral);
            let download = Download {
                id: format!("d{id}"),
                platform: *id,
                url: url.clone(),
                name: suggested_name.clone(),
                path: None,
                chosen: None,
                received: 0,
                total: None,
                state: "in_progress".into(),
                error: None,
                tab,
                space,
                private,
                started_ms: now,
                finished_ms: None,
            };
            let owner = download.tab.as_deref().and_then(|tab| browser.state.find_tab(tab)).and_then(|(_, entry)| entry.owner.clone());
            browser.events.emit("download_started", owned_json(&download, owner));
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
            let holders = &mut browser.browse.downloads.holders;
            if let Some(at) = holders.iter().position(|(platform, _)| platform == id) {
                let (_, webview) = holders.swap_remove(at);
                app.destroy_webview(webview);
            }
            if let Some(download) = browser.browse.downloads.by_platform(*id) {
                download.finished_ms = Some(now);
                download.error = error.clone();
                download.state = if error.is_some() { "failed" } else { "done" }.into();
                if let Some(path) = path {
                    download.name =
                        path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| download.name.clone());
                    download.path = Some(path.clone());
                }
                if download.total.is_none() && download.state == "done" {
                    download.total = Some(download.received);
                }
                let owner = browser.env.downloads.by_platform(*id).and_then(|item| item.owner.clone());
                let value = owned_json(download, owner);
                browser.events.emit("download_done", value);
            }
        }
        _ => return,
    }
    browser.windows.mark_dirty();
    if !matches!(event, Event::DownloadProgress { .. }) {
        browser.persist.mark_dirty();
    }
}

pub fn left_empty(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some((_, entry)) = browser.state.find_tab(tab).filter(|(_, entry)| entry.owner.is_none() && !entry.background) else {
        return;
    };
    let transient = entry.transient;
    let Some(live) = browser.tabs.live(tab).filter(|live| !live.arriving) else {
        return;
    };
    if let Some(former) = live.page_url.clone() {
        if let Some(entry) = browser.state.find_tab_mut(tab) {
            entry.url = former;
        }
        return browser.changed();
    }
    let window = browser.windows.showing(tab).map(|window| (window.id, window.peek.as_deref() == Some(tab)));
    let opener = browser.browse.openers.remove(tab);
    if opener.is_none() && transient {
        return;
    }
    keep_running(browser, app, tab, opener.as_deref());
    let Some(opener) = opener else {
        if !browser.navigate_tab(app, tab, &page_url("start")) && window.is_some() {
            windows::show_tab(browser, app, tab);
        }
        return browser.changed();
    };
    if let Some((window, false)) = window
        && browser.state.find_tab(&opener).is_some()
        && browser.windows.showing(&opener).is_none()
    {
        windows::show_in(browser, app, window, &opener);
    }
    if browser.discard_tab(app, tab).is_ok() {
        browser.events.emit("tab.closed", json!({ "tab": tab }));
    }
}

fn keep_running(browser: &mut Browser, app: &mut App, tab: &str, heir: Option<&str>) {
    let running = |download: &&mut Download| download.state == "in_progress" && download.tab.as_deref() == Some(tab);
    let Some(download) = browser.browse.downloads.list.iter_mut().rev().find(running) else {
        return;
    };
    let platform = download.platform;
    if let Some(heir) = heir {
        download.tab = Some(heir.to_owned());
    }
    browser.park_in_host(app, tab);
    if let Some(live) = browser.tabs.detach(tab) {
        browser.browse.downloads.holders.push((platform, live.webview));
    }
}

pub fn load(browser: &mut Browser) {
    let loaded = browser.persist.store().load::<Vec<Download>>(DOWNLOADS_FILE, |_| true);
    if let Some(trouble) = loaded.trouble("downloads list") {
        browser.persist.report(trouble);
    }
    browser.browse.downloads.restore(loaded.into_inner());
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
        super::window::post(ctx.browser, ctx.app, window, &json!({ "type": "downloads", "quiet": ctx.caller.is_agent() }));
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
            "Clear download list",
            "Remove finished and failed downloads from the list; files stay on disk",
            "Use to tidy the downloads list",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, _args, responder| {
        let cleared = ctx.browser.browse.downloads.clear_finished();
        ctx.browser.persist.clear_copies();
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
    match (&download.path, download.state.as_ref()) {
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
        let decided = retry_destination(download.chosen.as_ref(), ctx.caller);
        if !ctx.app.start_download_to(webview, &download.url, decided) {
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
            chosen: None,
            received: 0,
            total: None,
            state: state.into(),
            error: None,
            tab: None,
            space: None,
            private: false,
            started_ms: 0,
            finished_ms: None,
        }
    }

    #[test]
    fn clearing_keeps_running_downloads() {
        let mut downloads =
            Downloads { list: vec![sample(1, "done"), sample(2, "in_progress"), sample(3, "failed")], ..Downloads::default() };
        assert_eq!(downloads.clear_finished(), vec!["d1".to_owned(), "d3".to_owned()]);
        assert_eq!(downloads.list.len(), 1);
        assert!(downloads.by_platform(2).is_some());
    }

    #[test]
    fn the_list_comes_back_with_running_downloads_marked_as_stopped() {
        let private = Download { private: true, ..sample(3, "done") };
        let before = Downloads { list: vec![sample(1, "done"), sample(2, "in_progress"), private], ..Downloads::default() };
        let mut after = Downloads::default();
        after.restore(serde_json::from_str(&serde_json::to_string(&before.saved()).unwrap()).unwrap());
        let states: Vec<_> = after.list.iter().map(|download| (download.id.as_str(), download.state.as_ref())).collect();
        assert_eq!(states, [("r1", "done"), ("r2", "failed")]);
        assert_eq!(after.list[1].error.as_deref(), Some(INTERRUPTED));
        after.list.push(sample(1, "in_progress"));
        assert_eq!(after.by_platform(1).map(|download| download.id.clone()), Some("d1".into()));
    }

    const ASKED: Saving = Saving { setting: true, hidden: false, agent: false, background: false, visible: true };

    #[test]
    fn only_a_person_in_a_visible_tab_is_asked_where_to_save() {
        for bits in 0..32u8 {
            let bit = |index: u8| bits & (1 << index) != 0;
            let saving = Saving { setting: bit(0), hidden: bit(1), agent: bit(2), background: bit(3), visible: bit(4) };
            assert_eq!(asks_where(saving), saving == ASKED, "{saving:?}");
        }
    }

    fn agent() -> Caller {
        Caller::Agent(crate::command::Agent { id: "helper".into(), client: "cli".into(), connection: 1 })
    }

    #[test]
    fn only_commands_from_a_window_count_as_started_there() {
        for surface in [Surface::Chrome(WindowId(1)), Surface::Menu, Surface::Shortcut] {
            assert!(started_in_window(&Caller::Human(surface)), "{surface:?}");
        }
        assert!(!started_in_window(&Caller::Human(Surface::Terminal)));
        assert!(!started_in_window(&Caller::Human(Surface::Handoff)));
        assert!(!started_in_window(&agent()));
    }

    #[test]
    fn a_retry_reuses_the_chosen_place_and_only_a_person_can_be_asked() {
        let dir = std::env::temp_dir().join(format!("ow-retry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.zip");
        let person = Caller::Human(Surface::Chrome(WindowId(1)));
        assert_eq!(retry_destination(Some(&path), &person), Some(Destination::Chosen(path.clone())));
        assert_eq!(retry_destination(Some(&path), &agent()), Some(Destination::Chosen(path.clone())));
        std::fs::write(&path, b"x").unwrap();
        assert_eq!(retry_destination(Some(&path), &person), Some(Destination::Chosen(dir.join("f (1).zip"))));
        assert_eq!(retry_destination(None, &person), None);
        assert_eq!(retry_destination(None, &agent()), Some(Destination::Usual));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dialog_answers_become_destinations() {
        assert_eq!(destination(Ok(Some("/a/b".into()))), Destination::Chosen("/a/b".into()));
        assert_eq!(destination(Ok(None)), Destination::Cancelled);
        assert_eq!(destination(Err("no dialog".into())), Destination::Usual);
    }

    #[test]
    fn unfinished_downloads_cannot_be_opened() {
        assert!(finished_path(&sample(1, "in_progress")).is_err());
    }
}
