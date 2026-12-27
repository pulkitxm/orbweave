use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use orbweave_core::lifecycle::{self as policy, TICK_SECONDS, TabFacts};
use orbweave_platform::slices::browse::MemoryPressure;
use orbweave_platform::{App, Parent, Rect, WebViewId, World};
use orbweave_registry::{Field, Permission, Shape};
use serde_json::{Value, json};

use super::util::{describe, int, since_ms, spec, tab_field, tab_shape, tab_text, target_tab, text};
use crate::browser::Browser;
use crate::browser::tabs::stands_in;
use crate::command::{Command, Ctx, Responder};
use crate::error::{CommandError, ErrorCode};

#[derive(Debug, Default)]
pub struct Lifecycle {
    hidden_since: HashMap<String, i64>,
    last_audible: HashMap<String, i64>,
    last_used: HashMap<String, i64>,
    slept: HashSet<String>,
    sessions: HashMap<String, (String, Vec<u8>)>,
    checking: HashSet<String>,
    colors: HashMap<String, (String, [u8; 3])>,
}

const PAGE_COLOR: &str = include_str!("js/page_color.js");

pub fn remember_color(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(webview) = browser.tabs.webview(tab).filter(|_| App::SHOWS_WAITING_COLOR && !stands_in(browser, tab)) else {
        return;
    };
    let (tab, url) = (tab.to_owned(), browser.tab_url(tab));
    let seen = move |app: &mut App, color: Result<String, String>| {
        crate::browser::with(app, move |browser, _app| {
            let color = color.ok().and_then(|color| serde_json::from_str(&color).ok());
            if let Some(color) = color.filter(|_| browser.tab_url(&tab) == url) {
                browser.browse.lifecycle.colors.insert(tab, (url, color));
            }
        });
    };
    app.eval(webview, World::Agent, PAGE_COLOR, Box::new(seen));
}

pub fn color_of(browser: &Browser, tab: &str) -> Option<[u8; 3]> {
    let (url, color) = browser.browse.lifecycle.colors.get(tab)?;
    (*url == browser.tab_url(tab)).then_some(*color)
}

pub fn keep_session(browser: &mut Browser, app: &mut App, tab: &str) {
    if let Some(webview) = browser.tabs.webview(tab).filter(|_| !stands_in(browser, tab))
        && let Some(bytes) = app.session_state(webview)
    {
        let url = browser.tab_url(tab);
        browser.browse.lifecycle.sessions.insert(tab.to_owned(), (url, bytes));
    }
}

pub fn sleep_tab(browser: &mut Browser, app: &mut App, tab: &str) {
    keep_session(browser, app, tab);
    if let Some(webview) = browser.tabs.webview(tab) {
        app.end_page_process(webview, false);
    }
    browser.release_webview(app, tab);
}

pub const HISTORY_FILE: &str = "tab-history.json";

pub fn encode_sessions(sessions: &HashMap<String, (String, Vec<u8>)>) -> Value {
    let entries: serde_json::Map<String, Value> = sessions
        .iter()
        .map(|(tab, (url, bytes))| (tab.clone(), json!({ "url": url, "state": orbweave_sys::base64::encode(bytes) })))
        .collect();
    Value::Object(entries)
}

pub fn decode_sessions(value: &Value) -> HashMap<String, (String, Vec<u8>)> {
    let Some(entries) = value.as_object() else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(tab, entry)| {
            let url = entry.get("url")?.as_str()?.to_owned();
            let bytes = orbweave_sys::base64::decode(entry.get("state")?.as_str()?).ok()?;
            Some((tab.clone(), (url, bytes)))
        })
        .collect()
}

pub fn save_sessions(browser: &mut Browser, app: &mut App) {
    let kept = crate::browser::persist::persistable(&browser.state);
    let mut sessions: HashMap<String, (String, Vec<u8>)> = browser
        .browse
        .lifecycle
        .sessions
        .iter()
        .filter(|(tab, _)| kept.find_tab(tab).is_some())
        .map(|(tab, entry)| (tab.clone(), entry.clone()))
        .collect();
    for (_, tab) in kept.all_tabs() {
        if let Some(webview) = browser.tabs.webview(&tab.id).filter(|_| !stands_in(browser, &tab.id))
            && let Some(bytes) = app.session_state(webview)
        {
            sessions.insert(tab.id.clone(), (browser.tab_url(&tab.id), bytes));
        }
    }
    browser.persist.save_later("tab history", move |store| store.save(HISTORY_FILE, &encode_sessions(&sessions)));
}

pub fn load_sessions(browser: &mut Browser) {
    let loaded = browser.persist.store().load::<Value>(HISTORY_FILE, Value::is_object);
    if let Some(trouble) = loaded.trouble("back and forward history of open tabs") {
        browser.persist.report(trouble);
    }
    for (tab, (url, bytes)) in decode_sessions(&loaded.into_inner()) {
        if browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.url == url) {
            browser.browse.lifecycle.sessions.insert(tab, (url, bytes));
        }
    }
}

pub fn archive_unrestored(browser: &mut Browser, app: &mut App) {
    if browser.settings.general.restore_session {
        return;
    }
    let spaces: Vec<String> = browser.state.spaces.iter().map(|space| space.id.clone()).collect();
    for space in spaces {
        for tab in browser.state.clear_today(&space, orbweave_sys::now_ms()) {
            browser.forget_archived(app, &tab);
        }
    }
    browser.changed();
}

pub fn restore_order(space: &orbweave_core::Space, limit: usize) -> Vec<String> {
    let mut tabs: Vec<_> = space.tabs().into_iter().filter(|tab| tab.is_user_tab()).collect();
    tabs.sort_by_key(|tab| std::cmp::Reverse(tab.last_active_ms));
    tabs.into_iter().take(limit).map(|tab| tab.id.clone()).collect()
}

pub fn wake_restored(browser: &mut Browser, app: &mut App) {
    if browser.settings.tabs.lazy_restore {
        return;
    }
    for tab in restore_order(browser.state.active(), browser.settings.tabs.max_awake_tabs as usize) {
        wake_hidden(browser, app, &tab);
    }
}

pub fn take_session(browser: &mut Browser, tab: &str) -> Option<Vec<u8>> {
    let (url, bytes) = browser.browse.lifecycle.sessions.remove(tab)?;
    (url == browser.tab_url(tab)).then_some(bytes)
}

pub fn hidden(browser: &mut Browser, tab: &str) {
    browser.browse.lifecycle.hidden_since.insert(tab.to_owned(), orbweave_sys::now_ms());
}

pub fn used(browser: &mut Browser, tab: &str) {
    browser.browse.lifecycle.last_used.insert(tab.to_owned(), orbweave_sys::now_ms());
}

pub fn woke(browser: &mut Browser, tab: &str) {
    let lifecycle = &mut browser.browse.lifecycle;
    let was_asleep = lifecycle.slept.remove(tab);
    lifecycle.hidden_since.insert(tab.to_owned(), orbweave_sys::now_ms());
    if was_asleep {
        crate::bench::mark_with("tab_woken", || json!({ "tab": tab }));
        browser.events.emit("tab_woke", json!({ "tab": tab }));
    }
}

pub fn slept(browser: &mut Browser, tab: &str) {
    browser.browse.lifecycle.slept.insert(tab.to_owned());
    crate::bench::mark_with("tab_slept", || json!({ "tab": tab }));
    browser.events.emit("tab_slept", json!({ "tab": tab }));
}

pub fn forget(browser: &mut Browser, tab: &str) {
    let lifecycle = &mut browser.browse.lifecycle;
    lifecycle.hidden_since.remove(tab);
    lifecycle.last_audible.remove(tab);
    lifecycle.last_used.remove(tab);
    lifecycle.slept.remove(tab);
    lifecycle.sessions.remove(tab);
    lifecycle.colors.remove(tab);
    browser.browse.openers.remove(tab);
    browser.browse.opened_from.remove(tab);
}

pub fn audio(browser: &mut Browser, webview: WebViewId, playing: bool) {
    if let Some(tab) = browser.tabs.tab_of(webview).map(str::to_owned) {
        browser.browse.lifecycle.last_audible.insert(tab, orbweave_sys::now_ms());
        if !playing {
            browser.changed();
        }
    }
}

pub fn state_name(browser: &Browser, tab: &str) -> &'static str {
    if browser.tabs.is_live(tab) {
        "awake"
    } else if browser.browse.lifecycle.slept.contains(tab) {
        "asleep"
    } else {
        "lazy"
    }
}

pub fn facts(browser: &Browser, tab: &str) -> Option<TabFacts> {
    let (space, entry) = browser.state.find_tab(tab)?;
    let live = browser.tabs.live(tab);
    let visible = browser.windows.visible_tabs().iter().any(|id| id == tab);
    let lifecycle = &browser.browse.lifecycle;
    Some(TabFacts {
        id: tab.to_owned(),
        awake: live.is_some(),
        visible,
        pinned: space.is_pinned(tab),
        loading: live.is_some_and(|live| live.loading) || super::downloads::active_in(browser, tab),
        agent: entry.owner.is_some() || entry.background,
        keep_awake: entry.keep_awake,
        ephemeral: space.ephemeral,
        audible: live.is_some_and(|live| live.audible),
        last_audible_ms: lifecycle.last_audible.get(tab).copied(),
        last_used_ms: lifecycle.last_used.get(tab).copied(),
        hidden_since_ms: lifecycle.hidden_since.get(tab).copied().unwrap_or(entry.last_active_ms).max(entry.last_active_ms),
        unsaved: false,
    })
}

pub fn tick_interval(bench_sleep_after_s: Option<u64>) -> Duration {
    match bench_sleep_after_s {
        Some(_) => Duration::from_secs(1),
        None => Duration::from_secs(TICK_SECONDS),
    }
}

pub fn sleep_timeout_ms(policy: &orbweave_core::TabPolicy, bench_sleep_after_s: Option<u64>) -> i64 {
    match bench_sleep_after_s {
        Some(seconds) => i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX),
        None => i64::from(policy.sleep_after_minutes) * 60_000,
    }
}

fn awake_facts(browser: &Browser) -> Vec<TabFacts> {
    browser.tabs.live_ids().iter().filter_map(|tab| facts(browser, tab)).collect()
}

pub const HOLDS_INPUT: &str = r#"
const buttons = ["hidden", "submit", "button", "reset", "image"];
const changed = (field) => {
  if (field.localName === "select") {
    const options = [...field.options];
    if (field.multiple) return options.some((option) => option.selected !== option.defaultSelected);
    const preset = options.findLastIndex((option) => option.defaultSelected);
    return options.length > 0 && field.selectedIndex !== Math.max(0, preset);
  }
  if (field.type === "checkbox" || field.type === "radio") return field.checked !== field.defaultChecked;
  return !buttons.includes(field.type) && field.value !== field.defaultValue;
};
const holds = (root) =>
  [...root.querySelectorAll("*")].some((element) => {
    if (["input", "textarea", "select"].includes(element.localName)) return changed(element);
    if (element.isContentEditable) return element.textContent.trim() !== "";
    if (element.localName === "iframe" && element.contentDocument) return holds(element.contentDocument);
    return element.shadowRoot ? holds(element.shadowRoot) : false;
  });
return holds(document);
"#;

fn unchecked_facts(browser: &Browser) -> Vec<TabFacts> {
    let checking = &browser.browse.lifecycle.checking;
    awake_facts(browser).into_iter().filter(|facts| !checking.contains(&facts.id)).collect()
}

type Queue = Rc<RefCell<VecDeque<String>>>;

pub fn relieve(browser: &mut Browser, app: &mut App, pressure: MemoryPressure) {
    let pressure = match pressure {
        MemoryPressure::Low => policy::MemoryPressure::Low,
        MemoryPressure::Critical => policy::MemoryPressure::Critical,
    };
    let awake = unchecked_facts(browser);
    let relief = policy::relief(&browser.settings.tabs, &awake, orbweave_sys::now_ms(), pressure);
    let queue: Queue = Rc::new(RefCell::new(relief.candidates.into()));
    for _ in 0..relief.count {
        sleep_next(browser, app, &queue);
    }
}

fn sleep_next(browser: &mut Browser, app: &mut App, queue: &Queue) {
    let next = || queue.borrow_mut().pop_front();
    let Some((tab, webview)) = std::iter::from_fn(next).find_map(|tab| browser.tabs.webview(&tab).map(|webview| (tab, webview))) else {
        return;
    };
    let queue = queue.clone();
    let checked = move |browser: &mut Browser, app: &mut App, tab: &str, unsaved: bool| {
        if !sleep_unless_blocked(browser, app, tab, unsaved) {
            sleep_next(browser, app, &queue);
        }
    };
    check_input(browser, app, tab, webview, Box::new(checked));
}

type Checked = Box<dyn FnOnce(&mut Browser, &mut App, &str, bool)>;

fn check_input(browser: &mut Browser, app: &mut App, tab: String, webview: WebViewId, then: Checked) {
    browser.browse.lifecycle.checking.insert(tab.clone());
    let checked = move |app: &mut App, unsaved: Result<String, String>| {
        crate::browser::with(app, move |browser, app| {
            browser.browse.lifecycle.checking.remove(&tab);
            let unsaved = unsaved.as_deref() != Ok("false");
            then(browser, app, &tab, unsaved);
        });
    };
    app.eval(webview, World::Agent, HOLDS_INPUT, Box::new(checked));
}

fn sleep_unless_blocked(browser: &mut Browser, app: &mut App, tab: &str, unsaved: bool) -> bool {
    let free = facts(browser, tab).is_some_and(|facts| {
        policy::blocker(&browser.settings.tabs, &TabFacts { unsaved, ..facts }, orbweave_sys::now_ms(), false).is_none()
    });
    if free {
        sleep_tab(browser, app, tab);
    }
    free
}

fn stale_tabs(browser: &Browser) -> Vec<String> {
    let policy = &browser.settings.tabs;
    if !policy.archive_enabled {
        return Vec::new();
    }
    browser.state.stale_tabs(policy.archive_after_hours, orbweave_sys::now_ms(), &browser.windows.visible_tabs())
}

fn archive_now(browser: &mut Browser, app: &mut App, tab: &str) {
    if browser.state.archive_tab(tab, orbweave_sys::now_ms()).is_some() {
        browser.forget_archived(app, tab);
        browser.changed();
    }
}

fn archive_stale(browser: &mut Browser, app: &mut App) {
    for tab in stale_tabs(browser) {
        let Some(webview) = browser.tabs.webview(&tab) else {
            archive_now(browser, app, &tab);
            continue;
        };
        if browser.browse.lifecycle.checking.contains(&tab) {
            continue;
        }
        let checked = |browser: &mut Browser, app: &mut App, tab: &str, unsaved: bool| {
            if !unsaved && stale_tabs(browser).iter().any(|stale| stale == tab) {
                archive_now(browser, app, tab);
            }
        };
        check_input(browser, app, tab, webview, Box::new(checked));
    }
}

pub fn tick(browser: &mut Browser, app: &mut App, now: i64) {
    let awake = unchecked_facts(browser);
    let timeout_ms = sleep_timeout_ms(&browser.settings.tabs, crate::bench::tab_sleep_after_s());
    for tab in policy::to_sleep_after(&browser.settings.tabs, &awake, now, timeout_ms) {
        sleep_next(browser, app, &Rc::new(RefCell::new(VecDeque::from([tab]))));
    }
    archive_stale(browser, app);
    let keep_ms = i64::from(browser.settings.tabs.archive_keep_days) * 86_400_000;
    let before = browser.state.archive.len();
    browser.state.prune_archive(keep_ms, now);
    if browser.state.archive.len() != before {
        browser.changed();
    }
}

pub fn archive_json(browser: &Browser, limit: usize) -> Value {
    let entries: Vec<Value> = browser.state.archive.iter().rev().take(limit).map(entry_json).collect();
    Value::Array(entries)
}

fn entry_json(entry: &orbweave_core::ArchivedTab) -> Value {
    json!({
        "entry": entry.id,
        "title": entry.title,
        "url": entry.url,
        "space": entry.space_id,
        "archived_ms": entry.archived_ms,
        "favicon": entry.favicon,
    })
}

pub fn commands() -> Vec<Command> {
    vec![sleep(), wake(), keep_awake(), archive(), sleep_others(), restore(), search()]
}

fn state_shape() -> Shape {
    Shape::object(vec![
        Field::required("tab", "Short tab id", Shape::string()),
        Field::required("state", "lazy, awake or asleep", Shape::string()),
    ])
}

fn state_text(value: &Value) -> String {
    let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} {}", field("tab"), field("state"))
}

fn sleep() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: state_shape(),
        examples: &[ex!("Put a tab to sleep", r#"{"tab":"t9"}"#, "tab sleep t9")],
        ..spec(
            "tab.sleep",
            &["tab", "sleep"],
            "lifecycle",
            "Sleep tab",
            "Release a tab's live page to free memory while keeping it in the sidebar",
            "Use on tabs you are done with for now; the page reloads when the tab is shown again",
            Permission::Manage,
        )
    };
    Command::new(spec, run_sleep).with_text(state_text)
}

fn run_sleep(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let Some(facts) = facts(ctx.browser, &tab) else {
        return responder.fail(super::util::no_tab(&tab));
    };
    let owned_by_caller =
        ctx.caller.agent_id().is_some_and(|agent| ctx.browser.state.find_tab(&tab).is_some_and(|(_, t)| t.owner.as_deref() == Some(agent)));
    let check = TabFacts { agent: facts.agent && !owned_by_caller, ..facts };
    match policy::blocker(&ctx.browser.settings.tabs, &check, orbweave_sys::now_ms(), true) {
        None => sleep_tab(ctx.browser, ctx.app, &tab),
        Some(policy::Blocker::Asleep) => {}
        Some(blocker) => {
            return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} cannot sleep: {}", blocker.as_str())));
        }
    }
    responder.ok(json!({ "tab": tab, "state": state_name(ctx.browser, &tab) }));
}

fn wake() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: state_shape(),
        examples: &[ex!("Wake a sleeping tab", r#"{"tab":"t9"}"#, "tab wake t9")],
        ..spec(
            "tab.wake",
            &["tab", "wake"],
            "lifecycle",
            "Wake tab",
            "Load a sleeping or lazy tab again without showing it",
            "Use to warm a tab before you need it; element refs from before it slept are gone",
            Permission::Manage,
        )
    };
    Command::new(spec, run_wake).with_text(state_text)
}

pub fn wake_hidden(browser: &mut Browser, app: &mut App, tab: &str) -> bool {
    if browser.tabs.is_live(tab) {
        return true;
    }
    let Some((space, entry)) = browser.state.find_tab(tab) else {
        return false;
    };
    let space_id = space.id.clone();
    let parent = if entry.is_user_tab() { browser.windows.main().map(|window| (Parent::Window(window.id), window.content)) } else { None };
    let (parent, frame) = match parent {
        Some(found) => found,
        None => {
            let host = browser.hosts.for_space(app, &space_id);
            let size = crate::browser::hosts::HOST_SIZE;
            (Parent::Host(host), Rect::new(0.0, 0.0, size.0, size.1))
        }
    };
    let Some(webview) = browser.wake_tab(app, tab, parent, frame) else {
        return false;
    };
    if matches!(parent, Parent::Window(_)) {
        app.set_visible(webview, false);
    }
    browser.changed();
    true
}

fn run_wake(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    if !wake_hidden(ctx.browser, ctx.app, &tab) {
        return responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} could not be woken")));
    }
    responder.ok(json!({ "tab": tab, "state": state_name(ctx.browser, &tab) }));
}

const SWITCH: &[&str] = &["on", "off"];

fn keep_awake() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab", "state"],
        params: vec![
            tab_field(),
            Field::optional("state", "on keeps the tab awake, off lets it sleep again", Shape::one_of(SWITCH)).with_default(json!("on")),
        ],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id", Shape::string()),
            Field::required("keepAwake", "The tab never sleeps on a timer", Shape::Bool),
        ]),
        examples: &[
            ex!("Keep a tab awake", r#"{"tab":"t4","state":"on"}"#, "tab keep awake t4 on"),
            ex!("Let a tab sleep again", r#"{"tab":"t4","state":"off"}"#, "tab keep awake t4 off"),
        ],
        ..spec(
            "tab.keep.awake",
            &["tab", "keep", "awake"],
            "lifecycle",
            "Keep tab awake",
            "Stop a tab from sleeping or auto-archiving on a timer",
            "Use for tabs that must stay live, such as a call or a dashboard",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let tab = match target_tab(ctx, &args, Permission::Manage) {
            Ok(tab) => tab,
            Err(error) => return responder.fail(error),
        };
        let on = text(&args, "state") != Some("off");
        if let Some(entry) = ctx.browser.state.find_tab_mut(&tab) {
            entry.keep_awake = on;
        }
        ctx.browser.changed();
        responder.ok(json!({ "tab": tab, "keepAwake": on }));
    })
    .with_text(|value| {
        let tab = value.get("tab").and_then(Value::as_str).unwrap_or_default();
        if value.get("keepAwake").and_then(Value::as_bool) == Some(true) {
            format!("{tab} stays awake")
        } else {
            format!("{tab} may sleep")
        }
    })
}

fn archive() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["tab"],
        params: vec![tab_field()],
        output: Shape::object(vec![
            Field::required("tab", "Short tab id that was archived", Shape::string()),
            Field::required("entry", "Archive entry id such as a31", Shape::string()),
        ]),
        examples: &[ex!("Archive a tab", r#"{"tab":"t9"}"#, "tab archive t9")],
        ..spec(
            "tab.archive",
            &["tab", "archive"],
            "lifecycle",
            "Archive tab",
            "Move a Today tab out of the sidebar into the searchable archive",
            "Use to tidy Today without losing the page; pinned tabs are never archived",
            Permission::Manage,
        )
    };
    Command::new(spec, run_archive).with_text(|value| {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        format!("{} archived as {}", field("tab"), field("entry"))
    })
}

fn run_archive(ctx: &mut Ctx<'_>, args: Value, responder: Responder) {
    let tab = match target_tab(ctx, &args, Permission::Manage) {
        Ok(tab) => tab,
        Err(error) => return responder.fail(error),
    };
    let pinned = ctx.browser.state.find_tab(&tab).is_some_and(|(space, _)| space.is_pinned(&tab));
    if pinned {
        return responder.fail(
            CommandError::new(ErrorCode::NotActionable, format!("{tab} is pinned and pinned tabs are never archived"))
                .with_hint(format!("tab unpin {tab}")),
        );
    }
    if !ctx.browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.is_user_tab()) {
        return responder
            .fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} is not one of the user's tabs")).with_hint("tab_close"));
    }
    let before = ctx.browser.state.archive.len();
    if let Err(error) = ctx.browser.close_tab(ctx.app, &tab) {
        return responder.fail(error);
    }
    ctx.browser.state.closed.pop();
    let entry = ctx.browser.state.archive.get(before).map(|entry| entry.id.clone());
    match entry {
        Some(entry) => responder.ok(json!({ "tab": tab, "entry": entry })),
        None => responder.fail(CommandError::new(ErrorCode::NotActionable, format!("{tab} was closed without an archive entry"))),
    }
}

const PAGE_ANSWER: Duration = Duration::from_secs(2);

struct Round {
    left: usize,
    slept: Vec<String>,
    responder: Option<Responder>,
}

impl Round {
    fn heard(&mut self, tab: &str, slept: bool) {
        self.left -= 1;
        if slept {
            self.slept.push(tab.to_owned());
        }
        if self.left == 0 {
            self.answer();
        }
    }

    fn answer(&mut self) {
        if let Some(responder) = self.responder.take() {
            responder.ok(json!({ "slept": self.slept }));
        }
    }
}

fn sleep_others() -> Command {
    let spec = orbweave_registry::CommandSpec {
        params: vec![Field::optional("space", "Space to tidy; defaults to the active Space", Shape::string())],
        output: Shape::object(vec![Field::required("slept", "Ids of the tabs put to sleep", Shape::array(Shape::string()))]),
        examples: &[ex!("Sleep every other tab", "{}", "tabs sleep others")],
        ..spec(
            "tabs.sleep.others",
            &["tabs", "sleep", "others"],
            "lifecycle",
            "Sleep other tabs",
            "Put every hidden tab in a Space to sleep",
            "Use to free memory in one step; visible, loading, kept awake and agent tabs keep running, and so do tabs with text you typed",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let space = match ctx.browser.resolve_space(text(&args, "space")) {
            Ok(space) => space,
            Err(error) => return responder.fail(error),
        };
        let tabs: Vec<String> =
            ctx.browser.state.space(&space).map(|s| s.tabs().iter().map(|tab| tab.id.clone()).collect()).unwrap_or_default();
        let now = orbweave_sys::now_ms();
        let free = |tab: &String| {
            let checking = ctx.browser.browse.lifecycle.checking.contains(tab);
            !checking
                && facts(ctx.browser, tab).is_some_and(|facts| policy::blocker(&ctx.browser.settings.tabs, &facts, now, false).is_none())
        };
        let tabs: Vec<(String, WebViewId)> =
            tabs.into_iter().filter(free).filter_map(|tab| ctx.browser.tabs.webview(&tab).map(|webview| (tab, webview))).collect();
        let round = Rc::new(RefCell::new(Round { left: tabs.len(), slept: Vec::new(), responder: Some(responder) }));
        if tabs.is_empty() {
            return round.borrow_mut().answer();
        }
        let late = round.clone();
        ctx.browser.timers.after(PAGE_ANSWER, Box::new(move |_, _| late.borrow_mut().answer()));
        for (tab, webview) in tabs {
            let round = round.clone();
            let checked = move |browser: &mut Browser, app: &mut App, tab: &str, unsaved: bool| {
                let slept = sleep_unless_blocked(browser, app, tab, unsaved);
                round.borrow_mut().heard(tab, slept);
            };
            check_input(ctx.browser, ctx.app, tab, webview, Box::new(checked));
        }
    })
    .with_text(|value| format!("slept {}", value.get("slept").and_then(Value::as_array).map_or(0, Vec::len)))
}

fn restore() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["entry"],
        params: vec![Field::required("entry", "Archive entry id such as a31", Shape::string())],
        output: tab_shape(),
        examples: &[ex!("Restore an archived tab", r#"{"entry":"a31"}"#, "archive restore a31")],
        ..spec(
            "archive.restore",
            &["archive", "restore"],
            "lifecycle",
            "Restore archived tab",
            "Bring an archived tab back to Today in the Space it came from",
            "Use after archive_search finds the page you want back",
            Permission::Manage,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let entry = text(&args, "entry").unwrap_or_default().to_owned();
        let Some(space) = ctx.browser.state.archive.iter().find(|item| item.id == entry).map(|item| item.space_id.clone()) else {
            return responder.fail(CommandError::not_found(format!("no archive entry {entry}")).with_hint("archive_search"));
        };
        if let Err(error) = super::util::guard_space(ctx.browser, ctx.caller, &space, Permission::Manage) {
            return responder.fail(error);
        }
        let id = ctx.browser.tabs.next_id();
        let Some(tab) = ctx.browser.state.restore_archived(&entry, id) else {
            return responder.fail(CommandError::not_found(format!("no archive entry {entry}")).with_hint("archive_search"));
        };
        if let Some(agent) = ctx.caller.agent_id()
            && let Some(record) = ctx.browser.state.find_tab_mut(&tab)
        {
            record.owner = Some(agent.to_owned());
            record.background = true;
        }
        super::tabs::show_or_host(ctx, &tab);
        ctx.browser.changed();
        responder.ok(describe(ctx.browser, &tab));
    })
    .with_text(tab_text)
}

fn search() -> Command {
    let spec = orbweave_registry::CommandSpec {
        positionals: &["query"],
        params: vec![
            Field::optional("query", "Words that must all appear in the title or URL", Shape::string()).with_default(json!("")),
            Field::optional("since", "Only entries archived within this span, such as 7d", Shape::string()),
            Field::optional("limit", "Most entries to return", Shape::int_range(1, 500)).with_default(json!(20)),
            Field::optional("offset", "Skip this many entries, to read further down the list", Shape::integer()).with_default(json!(0)),
        ],
        output: Shape::object(vec![Field::required(
            "entries",
            "Matching archive entries, newest first",
            Shape::array(Shape::object(vec![
                Field::required("entry", "Archive entry id", Shape::string()),
                Field::required("title", "Title when archived", Shape::string()),
                Field::required("url", "URL when archived", Shape::string()),
                Field::required("space", "Space id it came from", Shape::string()),
                Field::required("archived_ms", "When it was archived", Shape::integer()),
            ])),
        )]),
        examples: &[ex!("Search the archive", r#"{"query":"flights"}"#, "archive search flights")],
        ..spec(
            "archive.search",
            &["archive", "search"],
            "lifecycle",
            "Search the archive",
            "Find tabs that were archived from Today or closed",
            "Use to recover a page the user had open before; restore it with archive_restore",
            Permission::Read,
        )
    };
    Command::new(spec, |ctx, args, responder| {
        let now = orbweave_sys::now_ms();
        let since = match since_ms(&args, now) {
            Ok(since) => since,
            Err(error) => return responder.fail(error),
        };
        let limit = int(&args, "limit").unwrap_or(20).max(1) as usize;
        let offset = int(&args, "offset").unwrap_or(0).max(0) as usize;
        let readable = super::util::readable_spaces(ctx.browser, ctx.caller);
        let entries: Vec<Value> = ctx
            .browser
            .state
            .search_archive(text(&args, "query").unwrap_or_default(), since)
            .into_iter()
            .filter(|entry| {
                readable.contains(&entry.space_id) || ctx.browser.state.space(&entry.space_id).is_none() && !ctx.caller.is_agent()
            })
            .skip(offset)
            .take(limit)
            .map(entry_json)
            .collect();
        responder.ok(json!({ "entries": entries }));
    })
    .with_text(|value| {
        value
            .get("entries")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| {
                        let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
                        format!("{} {:?} {}", field("entry"), field("title"), field("url"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_sleep_timers_run_in_seconds() {
        let policy = orbweave_core::TabPolicy::default();
        assert_eq!(sleep_timeout_ms(&policy, None), i64::from(policy.sleep_after_minutes) * 60_000);
        assert_eq!(sleep_timeout_ms(&policy, Some(5)), 5_000);
        assert_eq!(tick_interval(None), Duration::from_secs(TICK_SECONDS));
        assert_eq!(tick_interval(Some(5)), Duration::from_secs(1));
    }

    #[test]
    fn saved_tab_history_round_trips_through_its_file_format() {
        let mut sessions = HashMap::new();
        sessions.insert("t3".to_owned(), ("https://example.com/b".to_owned(), vec![0u8, 1, 2, 250, 255]));
        sessions.insert("t9".to_owned(), ("https://example.com/".to_owned(), Vec::new()));
        let text = encode_sessions(&sessions).to_string();
        assert_eq!(decode_sessions(&serde_json::from_str(&text).unwrap()), sessions);
    }

    #[test]
    fn damaged_tab_history_entries_are_skipped() {
        let value = json!({
            "t1": { "url": "https://a.example/", "state": "AAEC" },
            "t2": { "url": "https://b.example/", "state": "not base64 !!" },
            "t3": { "state": "AAEC" },
            "t4": "junk",
        });
        let decoded = decode_sessions(&value);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded["t1"], ("https://a.example/".to_owned(), vec![0u8, 1, 2]));
        assert!(decode_sessions(&json!([1, 2])).is_empty());
    }
}
