use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use orbweave_core::{Node, SavedWindow, Section, Space, SplitLayout};
use orbweave_platform::{App, Content, Corners, Parent, Rect, Store, WebViewId, WebViewOptions, WindowId, WindowOptions};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::Browser;
use super::patch;
use super::persist;
use super::tabs::{OpenTab, page_url};
use crate::command::{Caller, Responder, Surface};
use crate::commands::browse;
use crate::dispatch::dispatch;
use crate::error::outcome_to_value;

pub const CHROME_STORE: Store = Store::Ephemeral(0);
const MIN_SIZE: (f64, f64) = (640.0, 420.0);
const QUICK_MIN_SIZE: (f64, f64) = (420.0, 320.0);
const QUICK_SIZE: (f64, f64) = (760.0, 560.0);
pub const PANE_GAP: f64 = 8.0;
const FRAME: f64 = 8.0;
const PEEK_RADIUS: f64 = 15.0;
const MAX_RADIUS: f64 = 32.0;
pub const SIDEBAR_WIDTH: f64 = 240.0;
const UPDATE_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Main,
    Quick,
}

impl WindowKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            WindowKind::Main => "main",
            WindowKind::Quick => "quick",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChromeWindow {
    pub id: WindowId,
    pub chrome: WebViewId,
    pub kind: WindowKind,
    pub content: Rect,
    pub overlay: bool,
    pub ready: bool,
    pub revived: bool,
    pub active_tab: Option<String>,
    pub peek: Option<String>,
    pub peek_frame: Option<Rect>,
    pub peek_pip: bool,
    pub shown: Vec<String>,
    pub fullscreen: bool,
    pub slide_ms: u32,
    pub radius: f64,
}

#[derive(Debug, Default)]
pub struct Windows {
    pub list: Vec<ChromeWindow>,
    pub focused: Option<WindowId>,
    pub pages: Vec<WebViewId>,
    restored: bool,
    dirty: bool,
    pace: Pace,
    sent: Sent,
}

#[derive(Debug, Default)]
struct Pace {
    last: Option<Instant>,
    waiting: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Now,
    In(Duration),
    Waiting,
}

impl Pace {
    fn turn(&mut self, now: Instant) -> Turn {
        if self.waiting {
            return Turn::Waiting;
        }
        match self.last.and_then(|last| (last + UPDATE_INTERVAL).checked_duration_since(now)).filter(|left| !left.is_zero()) {
            Some(left) => {
                self.waiting = true;
                Turn::In(left)
            }
            None => {
                self.last = Some(now);
                Turn::Now
            }
        }
    }
}

#[derive(Debug, Default)]
struct Sent {
    state: Map<String, Value>,
    tabs: Map<String, Value>,
    digests: HashMap<String, u64>,
    tab_digests: HashMap<String, u64>,
    views: Vec<(WebViewId, Value)>,
}

#[derive(Serialize)]
struct TabLook<'a> {
    id: &'a str,
    title: &'a str,
    url: &'a str,
    favicon: Option<&'a str>,
    loading: bool,
    failed: bool,
    progress: f64,
    audible: bool,
    muted: bool,
    sleeping: bool,
    state: &'static str,
    owner: Option<&'a str>,
    background: bool,
    transient: bool,
    keep_awake: bool,
    zoom: f64,
    can_go_back: bool,
    can_go_forward: bool,
}

fn update_part(
    parts: &mut Map<String, Value>,
    digests: &mut HashMap<String, u64>,
    path: Vec<Value>,
    key: &str,
    value: &impl Serialize,
) -> Vec<Value> {
    let digest = persist::digest(value);
    if digest.is_some() && digests.get(key).copied() == digest {
        return Vec::new();
    }
    match digest {
        Some(digest) => digests.insert(key.to_owned(), digest),
        None => digests.remove(key),
    };
    let value = serde_json::to_value(value).unwrap_or(Value::Null);
    let changes = patch::at(path, parts.get(key), &value);
    parts.insert(key.to_owned(), value);
    changes
}

impl Sent {
    fn update(&mut self, key: &'static str, value: &impl Serialize) -> Vec<Value> {
        update_part(&mut self.state, &mut self.digests, vec![json!(key)], key, value)
    }

    fn update_tabs(&mut self, looks: &[TabLook<'_>]) -> Vec<Value> {
        let open: HashSet<&str> = looks.iter().map(|look| look.id).collect();
        let closed: Vec<String> = self.tabs.keys().filter(|id| !open.contains(id.as_str())).cloned().collect();
        let mut changes = Vec::new();
        for id in closed {
            self.tabs.remove(&id);
            self.tab_digests.remove(&id);
            changes.push(json!({ "at": ["tabs", id] }));
        }
        for look in looks {
            changes.extend(update_part(&mut self.tabs, &mut self.tab_digests, vec![json!("tabs"), json!(look.id)], look.id, look));
        }
        changes
    }

    fn messages(&mut self, shared: &[Value], views: Vec<(WebViewId, Value)>) -> Vec<(WebViewId, String)> {
        let mut messages = Vec::new();
        for (view, own) in &views {
            let message = match self.views.iter().find(|(known, _)| known == view) {
                Some((_, before)) => {
                    let mut changes = shared.to_vec();
                    changes.extend(patch::between(before, own));
                    if changes.is_empty() {
                        continue;
                    }
                    json!({ "type": "patch", "changes": changes })
                }
                None => {
                    let mut whole = self.state.clone();
                    whole.insert("tabs".into(), Value::Object(self.tabs.clone()));
                    whole.extend(own.as_object().cloned().unwrap_or_default());
                    json!({ "type": "state", "state": whole })
                }
            };
            messages.push((*view, message.to_string()));
        }
        self.views = views;
        messages
    }

    fn forget(&mut self, view: WebViewId) {
        self.views.retain(|(known, _)| *known != view);
    }
}

impl Windows {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn main(&self) -> Option<&ChromeWindow> {
        self.list.iter().find(|window| window.kind == WindowKind::Main)
    }

    pub fn current(&self) -> Option<&ChromeWindow> {
        self.focused.and_then(|id| self.by_id(id)).or_else(|| self.main()).or_else(|| self.list.first())
    }

    pub fn current_main(&self) -> Option<&ChromeWindow> {
        self.current().filter(|window| window.kind == WindowKind::Main).or_else(|| self.main())
    }

    pub fn by_id(&self, id: WindowId) -> Option<&ChromeWindow> {
        self.list.iter().find(|window| window.id == id)
    }

    pub fn by_id_mut(&mut self, id: WindowId) -> Option<&mut ChromeWindow> {
        self.list.iter_mut().find(|window| window.id == id)
    }

    pub fn by_chrome_mut(&mut self, webview: WebViewId) -> Option<&mut ChromeWindow> {
        self.list.iter_mut().find(|window| window.chrome == webview)
    }

    pub fn showing(&self, tab: &str) -> Option<&ChromeWindow> {
        self.list.iter().find(|window| window.shown.iter().any(|shown| shown == tab) || window.peek.as_deref() == Some(tab))
    }

    pub fn visible_tabs(&self) -> Vec<String> {
        let mut tabs = Vec::new();
        for window in &self.list {
            tabs.extend(window.shown.iter().cloned());
            tabs.extend(window.peek.iter().cloned());
        }
        tabs
    }
}

fn initial_content(width: f64, height: f64, framed: bool) -> Rect {
    let frame = if framed { FRAME } else { 0.0 };
    Rect::new(SIDEBAR_WIDTH, frame, (width - SIDEBAR_WIDTH - frame).max(1.0), (height - frame * 2.0).max(1.0))
}

pub fn pane_rects(content: Rect, layout: SplitLayout, count: usize) -> Vec<Rect> {
    if count <= 1 {
        return vec![content];
    }
    let n = count as f64;
    match layout {
        SplitLayout::Columns => {
            let width = ((content.width - PANE_GAP * (n - 1.0)) / n).max(1.0);
            (0..count).map(|i| Rect::new(content.x + i as f64 * (width + PANE_GAP), content.y, width, content.height)).collect()
        }
        SplitLayout::Rows => {
            let height = ((content.height - PANE_GAP * (n - 1.0)) / n).max(1.0);
            (0..count).map(|i| Rect::new(content.x, content.y + i as f64 * (height + PANE_GAP), content.width, height)).collect()
        }
        SplitLayout::Grid => {
            let columns = if count > 2 { 2 } else { count };
            let rows = count.div_ceil(columns);
            let width = ((content.width - PANE_GAP * (columns as f64 - 1.0)) / columns as f64).max(1.0);
            let height = ((content.height - PANE_GAP * (rows as f64 - 1.0)) / rows as f64).max(1.0);
            (0..count)
                .map(|i| {
                    let (row, column) = (i / columns, i % columns);
                    let last_alone = i == count - 1 && count % columns == 1;
                    let w = if last_alone { content.width } else { width };
                    Rect::new(content.x + column as f64 * (width + PANE_GAP), content.y + row as f64 * (height + PANE_GAP), w, height)
                })
                .collect()
        }
    }
}

pub fn default_peek_frame(width: f64, height: f64) -> Rect {
    let w = (width - 64.0).clamp(1.0, 960.0);
    let h = (height - 96.0).max(1.0);
    Rect::new(((width - w) / 2.0).round(), 72.0, w, (h - 24.0).max(1.0))
}

fn chrome_webview(app: &mut App, window: WindowId, width: f64, height: f64, path: &str) -> WebViewId {
    app.create_webview(WebViewOptions {
        parent: Parent::Window(window),
        frame: Rect::new(0.0, 0.0, width, height),
        store: CHROME_STORE,
        content: Content::Chrome { path: path.into() },
        user_scripts: Vec::new(),
        transparent: true,
        agent: false,
        user_agent: None,
        session: None,
        https_upgrade: false,
    })
}

fn add_window(browser: &mut Browser, app: &mut App, kind: WindowKind) -> WindowId {
    let (title, frame, min_size, path) = match kind {
        WindowKind::Main => ("orbweave", None, MIN_SIZE, orbweave_ui::CHROME_PAGE.to_owned()),
        WindowKind::Quick => (
            "orbweave quick window",
            Some(Rect::new(160.0, 160.0, QUICK_SIZE.0, QUICK_SIZE.1)),
            QUICK_MIN_SIZE,
            format!("{}?mode=quick", orbweave_ui::CHROME_PAGE),
        ),
    };
    let window = app.create_window(WindowOptions { title: title.into(), frame, min_size });
    crate::bench::mark_with("window_created", || serde_json::json!({ "main": kind == WindowKind::Main }));
    let (width, height) = app.window_size(window);
    let chrome = chrome_webview(app, window, width, height, &path);
    let content = match kind {
        WindowKind::Main => initial_content(width, height, browser.settings.appearance.page_frame),
        WindowKind::Quick => Rect::new(0.0, 40.0, width.max(1.0), (height - 40.0).max(1.0)),
    };
    browser.windows.list.push(ChromeWindow {
        id: window,
        chrome,
        kind,
        content,
        overlay: false,
        ready: false,
        revived: false,
        active_tab: None,
        peek: None,
        peek_frame: None,
        peek_pip: false,
        shown: Vec::new(),
        fullscreen: false,
        slide_ms: 0,
        radius: 0.0,
    });
    browser.windows.mark_dirty();
    window
}

pub fn open_main(browser: &mut Browser, app: &mut App) -> WindowId {
    let main = add_window(browser, app, WindowKind::Main);
    if !std::mem::replace(&mut browser.windows.restored, true) && browser.settings.general.restore_session {
        for tab in browser.state.other_windows() {
            let window = add_window(browser, app, WindowKind::Main);
            if let Some(entry) = browser.windows.by_id_mut(window) {
                entry.active_tab = Some(tab);
            }
            present(browser, app, window);
        }
    }
    main
}

pub fn remember(browser: &mut Browser) {
    if browser.windows.restored {
        let main = browser.windows.list.iter().filter(|window| window.kind == WindowKind::Main);
        browser.state.windows = main.map(|window| SavedWindow { active_tab: window.active_tab.clone() }).collect();
    }
}

pub fn open_window(browser: &mut Browser, app: &mut App, urls: Vec<String>) -> WindowId {
    let window = add_window(browser, app, WindowKind::Main);
    let urls = if urls.is_empty() { vec![initial_url(browser)] } else { urls };
    for url in urls {
        let request = OpenTab { url, space: None, background: false, owner: None, section: Some(Section::Today) };
        if let Ok(tab) = browser.open_tab_hidden(app, request) {
            show_in(browser, app, window, &tab);
        }
    }
    app.focus_window(window);
    window
}

pub fn open_quick(browser: &mut Browser, app: &mut App, url: &str) -> Result<(WindowId, String), crate::error::CommandError> {
    let tab = browser.open_transient(app, url)?;
    let window = add_window(browser, app, WindowKind::Quick);
    show_in(browser, app, window, &tab);
    app.focus_window(window);
    Ok((window, tab))
}

pub fn open_urls(browser: &mut Browser, app: &mut App, urls: Vec<String>, surface: Surface) {
    if browser.windows.main().is_none() {
        open_main(browser, app);
    }
    let restored =
        browser.state.active().active_tab.clone().filter(|id| browser.state.find_tab(id).is_some_and(|(_, tab)| tab.is_user_tab()));
    let urls = if urls.is_empty() && restored.is_none() { vec![initial_url(browser)] } else { urls };
    if urls.is_empty() {
        if let Some(tab) = restored {
            show_tab(browser, app, &tab);
        }
        return;
    }
    for url in urls {
        let request = OpenTab { url, space: None, background: false, owner: None, section: Some(Section::Today) };
        if let Err(error) = browser.open_tab(app, request) {
            eprintln!("orbweave: {}", error.line());
        }
    }
    if matches!(surface, Surface::Handoff)
        && let Some(window) = browser.windows.main().map(|window| window.id)
    {
        app.focus_window(window);
    }
}

pub fn initial_url(browser: &Browser) -> String {
    let configured = browser.settings.general.new_tab_url.trim();
    if configured.is_empty() { page_url("start") } else { configured.to_owned() }
}

pub fn show_tab(browser: &mut Browser, app: &mut App, tab: &str) {
    let target = browser
        .windows
        .list
        .iter()
        .find(|window| window.shown.iter().any(|shown| shown == tab))
        .or_else(|| browser.windows.current_main())
        .map(|window| window.id);
    if let Some(window) = target {
        show_in(browser, app, window, tab);
    }
}

pub fn show_in(browser: &mut Browser, app: &mut App, window: WindowId, tab: &str) {
    if let Some(entry) = browser.windows.by_id_mut(window) {
        entry.active_tab = Some(tab.to_owned());
    }
    browser.page.human_tab = Some(tab.to_owned());
    activate(browser, tab);
    present(browser, app, window);
    browser.changed();
}

fn panes_for(browser: &Browser, tab: &str) -> (Vec<String>, SplitLayout, usize) {
    match browser.state.find_tab(tab).and_then(|(space, _)| space.split_of(tab).cloned()) {
        Some(split) => {
            let focused = split.tabs.iter().position(|id| id == tab).unwrap_or(split.focused);
            (split.tabs, split.layout, focused)
        }
        None => (vec![tab.to_owned()], SplitLayout::Columns, 0),
    }
}

pub fn present(browser: &mut Browser, app: &mut App, window: WindowId) {
    let Some(entry) = browser.windows.by_id(window).cloned() else {
        return;
    };
    let (panes, layout, _) = match entry.active_tab.as_deref() {
        Some(tab) if browser.state.find_tab(tab).is_some() => panes_for(browser, tab),
        _ => (Vec::new(), SplitLayout::Columns, 0),
    };
    let peek = entry.peek.clone().filter(|tab| browser.state.find_tab(tab).is_some());
    for old in &entry.shown {
        if !panes.contains(old)
            && peek.as_deref() != Some(old.as_str())
            && let Some(webview) = browser.tabs.webview(old)
        {
            browse::lifecycle::remember_color(browser, app, old);
            app.set_visible(webview, false);
            browse::lifecycle::hidden(browser, old);
        }
    }
    let over_page = peek.is_some() && !entry.peek_pip;
    let rects = pane_rects(entry.content, layout, panes.len());
    let slide = f64::from(entry.slide_ms) / 1000.0;
    for (tab, rect) in panes.iter().zip(rects) {
        let webview = match browser.tabs.webview(tab) {
            Some(webview) => {
                app.reparent(webview, Parent::Window(window));
                app.slide_frame(webview, rect, slide);
                if let Some(live) = browser.tabs.live_mut(tab) {
                    live.parent = Parent::Window(window);
                }
                Some(webview)
            }
            None => browser.wake_tab(app, tab, Parent::Window(window), rect),
        };
        if let Some(webview) = webview {
            app.set_corner_radius(webview, entry.radius, Corners::All);
            app.set_visible(webview, App::LAYERS_CHROME || !(entry.overlay || over_page));
            app.raise(webview);
        }
    }
    if App::LAYERS_CHROME && over_page {
        app.raise(entry.chrome);
    }
    if let Some(tab) = &peek {
        let frame = entry.peek_frame.unwrap_or_else(|| {
            let (width, height) = app.window_size(window);
            default_peek_frame(width, height)
        });
        let webview = match browser.tabs.webview(tab) {
            Some(webview) => {
                app.reparent(webview, Parent::Window(window));
                app.set_frame(webview, frame);
                if let Some(live) = browser.tabs.live_mut(tab) {
                    live.parent = Parent::Window(window);
                }
                Some(webview)
            }
            None => browser.wake_tab(app, tab, Parent::Window(window), frame),
        };
        if let Some(webview) = webview {
            app.set_corner_radius(webview, PEEK_RADIUS, Corners::Bottom);
            app.set_visible(webview, true);
            app.raise(webview);
        }
    }
    if App::LAYERS_CHROME && entry.overlay {
        app.raise(entry.chrome);
    }
    if let Some(entry) = browser.windows.by_id_mut(window) {
        entry.shown = panes;
        entry.peek = peek;
    }
    browser.windows.mark_dirty();
}

fn activate(browser: &mut Browser, tab: &str) {
    let Some((space_id, user)) = browser.state.find_tab(tab).map(|(space, entry)| (space.id.clone(), entry.is_user_tab())) else {
        return;
    };
    if let Some(entry) = browser.state.find_tab_mut(tab) {
        entry.last_active_ms = orbweave_sys::now_ms();
    }
    if !user {
        return;
    }
    browser.state.active_space = space_id.clone();
    if let Some(space) = browser.state.space_mut(&space_id) {
        space.active_tab = Some(tab.to_owned());
        if let Some(split) = space.splits.iter_mut().find(|split| split.tabs.iter().any(|id| id == tab))
            && let Some(position) = split.tabs.iter().position(|id| id == tab)
        {
            split.focused = position;
        }
    }
}

pub fn resized(browser: &mut Browser, app: &mut App, window: WindowId, width: f64, height: f64) {
    if let Some(entry) = browser.windows.by_id(window) {
        app.set_frame(entry.chrome, Rect::new(0.0, 0.0, width, height));
    }
}

pub fn close(browser: &mut Browser, app: &mut App, window: WindowId) {
    let Some(position) = browser.windows.list.iter().position(|entry| entry.id == window) else {
        return;
    };
    let entry = browser.windows.list.remove(position);
    if browser.windows.focused == Some(window) {
        browser.windows.focused = None;
    }
    let attached: Vec<String> = browser
        .state
        .all_tabs()
        .iter()
        .map(|(_, tab)| tab.id.clone())
        .filter(|id| browser.tabs.live(id).is_some_and(|live| live.parent == Parent::Window(window)))
        .collect();
    for tab in attached {
        let transient = browser.state.find_tab(&tab).is_some_and(|(_, entry)| entry.transient);
        if transient {
            let _ = browser.discard_tab(app, &tab);
        } else if browser.state.find_tab(&tab).is_some_and(|(_, entry)| !entry.is_user_tab()) {
            browser.park_in_host(app, &tab);
        } else {
            browse::lifecycle::sleep_tab(browser, app, &tab);
        }
    }
    app.close_window(entry.id);
    browser.changed();
    if let Some(main) = browser.windows.main().map(|window| window.id) {
        follow(browser, main);
    }
}

pub fn follow(browser: &mut Browser, window: WindowId) {
    let shown = browser.windows.by_id(window).filter(|entry| entry.kind == WindowKind::Main).and_then(|entry| entry.active_tab.clone());
    let Some(tab) = shown.filter(|tab| browser.state.find_tab(tab).is_some()) else {
        return;
    };
    let space = browser.state.active();
    if space.active_tab.as_ref() == Some(&tab) {
        return;
    }
    browser.page.human_tab = Some(tab.clone());
    activate(browser, &tab);
    browser.changed();
}

const MAX_SLIDE_MS: u64 = 600;

fn apply_layout(browser: &mut Browser, app: &mut App, chrome: WebViewId, message: &Value) {
    let Some(window) = browser.windows.by_chrome_mut(chrome) else {
        return;
    };
    let rect = |value: &Value| {
        let number = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        Rect::new(number("x"), number("y"), number("width").max(1.0), number("height").max(1.0))
    };
    if let Some(content) = message.get("content") {
        window.content = rect(content);
    }
    window.peek_frame = message.get("peek").filter(|peek| peek.is_object()).map(rect);
    window.overlay = message.get("overlay").and_then(Value::as_bool).unwrap_or(false);
    window.slide_ms = message.get("slide").and_then(Value::as_u64).map_or(0, |ms| ms.min(MAX_SLIDE_MS) as u32);
    window.radius = message.get("radius").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, MAX_RADIUS);
    let id = window.id;
    app.set_window_buttons(id, message.get("buttons").and_then(Value::as_f64));
    present(browser, app, id);
    if let Some(window) = browser.windows.by_chrome_mut(chrome) {
        window.slide_ms = 0;
    }
}

pub fn on_chrome_message(browser: &mut Browser, app: &mut App, chrome: WebViewId, json: &str) {
    let Ok(message) = serde_json::from_str::<Value>(json) else {
        return;
    };
    let page_window = page_window(browser, chrome).filter(|_| !owned_by_agent(browser, chrome));
    match message.get("type").and_then(Value::as_str) {
        Some("ready") => {
            if let Some(window) = browser.windows.by_chrome_mut(chrome) {
                window.ready = true;
            } else if browser.tabs.tab_of(chrome).is_some() && !browser.windows.pages.contains(&chrome) {
                browser.windows.pages.push(chrome);
            }
            let commands = json!({ "type": "commands", "commands": browse::palette::commands_json(browser) }).to_string();
            app.post_to_chrome(chrome, &commands);
            browser.windows.sent.forget(chrome);
            browser.windows.mark_dirty();
        }
        Some("layout") => apply_layout(browser, app, chrome, &message),
        Some("drag") => {
            if let Some(window) = browser.windows.list.iter().find(|window| window.chrome == chrome).map(|window| window.id) {
                app.start_window_drag(window);
            }
        }
        Some("focus") => focus_part(browser, app, chrome, message.get("target").and_then(Value::as_str).unwrap_or_default()),
        Some("stopped") => crate::commands::page::stopped::on_choice(browser, app, chrome, &message),
        Some("warning") => crate::commands::env::dangerous::on_choice(browser, app, chrome, &message),
        Some("invoke") => {
            let window = browser.windows.list.iter().find(|window| window.chrome == chrome).map(|window| window.id).or(page_window);
            if let Some(window) = window {
                invoke(browser, app, chrome, window, &message);
            }
        }
        _ => {}
    }
}

fn focus_part(browser: &Browser, app: &mut App, chrome: WebViewId, target: &str) {
    let Some(window) = browser.windows.list.iter().find(|window| window.chrome == chrome) else {
        return;
    };
    let peek = window.peek.as_deref().filter(|_| !window.peek_pip);
    let before = || {
        let last = app.last_page(window.id)?;
        window.shown.iter().map(String::as_str).find(|tab| browser.tabs.webview(tab) == Some(last))
    };
    let tab = match target {
        "page" => peek.or_else(before).or(window.active_tab.as_deref()),
        "tab_unless_held" if app.has_keyboard(chrome) => return,
        "tab" | "tab_unless_held" => peek.or(window.active_tab.as_deref()),
        _ => None,
    };
    let webview = tab.and_then(|tab| browser.tabs.webview(tab)).unwrap_or(chrome);
    app.focus_webview(webview);
}

fn owned_by_agent(browser: &Browser, webview: WebViewId) -> bool {
    browser.tabs.tab_of(webview).and_then(|tab| browser.state.find_tab(tab)).is_some_and(|(_, tab)| tab.owner.is_some())
}

fn page_window(browser: &Browser, webview: WebViewId) -> Option<WindowId> {
    let tab = browser.tabs.tab_of(webview)?;
    match browser.tabs.live(tab)?.parent {
        Parent::Window(window) => Some(window),
        Parent::Host(_) => None,
    }
}

fn shown_pages(browser: &Browser) -> Vec<WebViewId> {
    browser.windows.pages.iter().copied().filter(|page| page_window(browser, *page).is_some()).collect()
}

fn invoke(browser: &mut Browser, app: &mut App, chrome: WebViewId, window: WindowId, message: &Value) {
    let Some(command) = message.get("command").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    let args = message.get("args").cloned().unwrap_or_else(|| json!({}));
    let request = message.get("id").cloned().filter(|id| !id.is_null());
    let proxy = browser.proxy();
    let responder = Responder::new(move |outcome| {
        let Some(request) = request else {
            return;
        };
        let mut reply = Map::new();
        reply.insert("type".into(), json!("result"));
        reply.insert("id".into(), request);
        reply.insert("ok".into(), json!(outcome.is_ok()));
        let body = outcome_to_value(&outcome);
        match outcome {
            Ok(value) => reply.insert("value".into(), value),
            Err(_) => reply.insert("error".into(), body),
        };
        let text = Value::Object(reply).to_string();
        proxy.send(Box::new(move |app| app.post_to_chrome(chrome, &text)));
    });
    dispatch(app, browser, Caller::Human(Surface::Chrome(window)), &command, args, responder);
}

fn tab_looks(browser: &Browser) -> Vec<TabLook<'_>> {
    let mut looks = Vec::new();
    for (space, tab) in browser.state.all_tabs() {
        let live = browser.tabs.live(&tab.id);
        looks.push(TabLook {
            id: &tab.id,
            title: &tab.title,
            url: &tab.url,
            favicon: tab.favicon.as_deref(),
            loading: live.is_some_and(|l| l.loading),
            failed: live.is_some_and(|l| l.failed) || super::tabs::stands_in(browser, &tab.id),
            progress: live.map_or(0.0, |l| l.progress),
            audible: live.is_some_and(|l| l.audible),
            muted: tab.muted,
            sleeping: live.is_none(),
            state: browse::lifecycle::state_name(browser, &tab.id),
            owner: tab.owner.as_deref(),
            background: tab.background,
            transient: tab.transient,
            keep_awake: tab.keep_awake,
            zoom: browse::zoom::effective(browser, &space.id, &tab.url),
            can_go_back: live.is_some_and(|l| l.can_go_back),
            can_go_forward: live.is_some_and(|l| l.can_go_forward),
        });
    }
    looks
}

fn visible_nodes(nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Tab(tab) if !tab.is_user_tab() => None,
            Node::Tab(_) => Some(node.clone()),
            Node::Folder(folder) => {
                let mut folder = folder.clone();
                folder.children = visible_nodes(&folder.children);
                Some(Node::Folder(folder))
            }
        })
        .collect()
}

fn update_state(browser: &Browser, sent: &mut Sent) -> Vec<Value> {
    let visible = |space: &Space| Space {
        pinned: visible_nodes(&space.pinned),
        today: visible_nodes(&space.today),
        site_permissions: space.kept_answers(),
        ..space.clone()
    };
    let spaces: Vec<Space> = browser.state.spaces.iter().map(visible).collect();
    [
        sent.update("platform", &std::env::consts::OS),
        sent.update("dark", &browser.dark),
        sent.update("active_space", &browser.state.active_space),
        sent.update("spaces", &spaces),
        sent.update("favorites", &browser.state.favorites),
        sent.update_tabs(&tab_looks(browser)),
        sent.update("settings", &browser.settings),
        sent.update("agents", &crate::commands::surfaces::chrome_agents(browser)),
        sent.update("prompts", &crate::commands::surfaces::chrome_prompts(browser)),
        sent.update("downloads", &browse::downloads::json(browser)),
        sent.update("find", &browse::find::json(browser)),
        sent.update("reopens", &browser.state.closed.last().map(|closed| &closed.tab.id)),
        sent.update("archive", &browse::lifecycle::archive_json(browser, 50)),
        sent.update("update", &crate::commands::data::update::chrome_state(browser)),
        sent.update("sync", &crate::commands::data::sync::status(browser)),
    ]
    .concat()
}

fn window_json(browser: &Browser, window: &ChromeWindow) -> Value {
    json!({
        "id": window.id.0,
        "kind": window.kind.as_str(),
        "active_tab": window.active_tab,
        "page": window.active_tab.as_deref().and_then(|tab| browser.tabs.webview(tab)).map(|webview| webview.0),
        "shown": window.shown,
        "peek": window.peek,
        "peek_mode": if window.peek_pip { "pip" } else { "panel" },
        "focused": browser.windows.focused == Some(window.id),
        "fullscreen": window.fullscreen,
    })
}

pub fn post_all(browser: &Browser, app: &mut App, message: &Value) {
    let text = message.to_string();
    let targets: Vec<WebViewId> =
        browser.windows.list.iter().filter(|window| window.ready).map(|window| window.chrome).chain(shown_pages(browser)).collect();
    for target in targets {
        app.post_to_chrome(target, &text);
    }
}

fn tell_troubles(browser: &mut Browser, app: &mut App) {
    if let Some(trouble) = browser.browse.history.take_trouble() {
        browser.persist.report(trouble);
    }
    let current = browser.windows.current().filter(|window| window.ready).map(|window| window.chrome);
    if let Some(chrome) = current
        && let Some(message) = browser.persist.take_troubles()
    {
        app.post_to_chrome(chrome, &json!({ "type": "toast", "message": message, "level": "error" }).to_string());
    }
}

pub fn flush(browser: &mut Browser, app: &mut App) {
    if !browser.windows.dirty {
        return;
    }
    match browser.windows.pace.turn(Instant::now()) {
        Turn::Now => {}
        Turn::Waiting => return,
        Turn::In(left) => {
            let update = |browser: &mut Browser, _: &mut App| {
                browser.windows.pace.waiting = false;
                browser.idle.settle();
            };
            browser.timers.after(left, Box::new(update));
            return;
        }
    }
    browser.windows.dirty = false;
    let pages = shown_pages(browser);
    if pages.is_empty() && !browser.windows.list.iter().any(|window| window.ready) {
        return;
    }
    let mut sent = std::mem::take(&mut browser.windows.sent);
    let shared = update_state(browser, &mut sent);
    let mut views: Vec<(WebViewId, Value)> = browser
        .windows
        .list
        .iter()
        .filter(|window| window.ready)
        .map(|window| (window.chrome, json!({ "window": window_json(browser, window) })))
        .collect();
    views.extend(pages.into_iter().map(|page| (page, json!({ "window": null, "page_tab": browser.tabs.tab_of(page) }))));
    for (view, message) in sent.messages(&shared, views) {
        app.post_to_chrome(view, &message);
    }
    browser.windows.sent = sent;
    tell_troubles(browser, app);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use orbweave_core::{State, Tab};

    use super::*;

    #[test]
    fn agent_and_transient_tabs_are_hidden_from_the_sidebar_tree() {
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        state.open_tab(&space, Tab::new("https://a.test/"), Section::Today, None, None);
        state.open_tab(&space, Tab { background: true, ..Tab::new("https://b.test/") }, Section::Today, None, None);
        state.open_tab(&space, Tab { transient: true, ..Tab::new("https://c.test/") }, Section::Today, None, None);
        let nodes = visible_nodes(&state.spaces[0].today);
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn a_view_gets_the_whole_state_once_and_then_only_what_changed() {
        let (chrome, page) = (WebViewId(1), WebViewId(2));
        let own = |id: WebViewId| (id, json!({ "window": id.0 }));
        let types = |messages: Vec<(WebViewId, String)>| -> Vec<(u32, String)> {
            let kind = |text: &str| serde_json::from_str::<Value>(text).unwrap()["type"].as_str().unwrap().to_owned();
            messages.into_iter().map(|(view, text)| (view.0, kind(&text))).collect()
        };
        let send = |sent: &mut Sent, dark: bool, views| {
            let shared = sent.update("dark", &dark);
            types(sent.messages(&shared, views))
        };
        let mut sent = Sent::default();
        assert_eq!(send(&mut sent, false, vec![own(chrome)]), [(1, "state".to_owned())]);
        assert!(send(&mut sent, false, vec![own(chrome)]).is_empty());
        assert_eq!(send(&mut sent, true, vec![own(chrome), own(page)]), [(1, "patch".to_owned()), (2, "state".to_owned())]);
        send(&mut sent, false, vec![own(chrome)]);
        assert_eq!(send(&mut sent, false, vec![own(chrome), own(page)]), [(2, "state".to_owned())]);
        sent.forget(chrome);
        assert_eq!(send(&mut sent, false, vec![own(chrome)]), [(1, "state".to_owned())]);
    }

    struct Counted<'a>(&'a Cell<usize>, &'a str);

    impl Serialize for Counted<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            self.0.set(self.0.get() + 1);
            serializer.serialize_str(self.1)
        }
    }

    #[test]
    fn an_unchanged_part_is_neither_rebuilt_nor_compared() {
        let (written, mut sent) = (Cell::new(0), Sent::default());
        assert_eq!(sent.update("find", &Counted(&written, "a")), [json!({ "at": ["find"], "value": "a" })]);
        written.set(0);
        assert!(sent.update("find", &Counted(&written, "a")).is_empty());
        assert_eq!(written.get(), 1, "only the digest is made");
        assert_eq!(sent.update("find", &Counted(&written, "b")), [json!({ "at": ["find"], "value": "b" })]);
    }

    fn look<'a>(id: &'a str, title: &'a str) -> TabLook<'a> {
        TabLook {
            id,
            title,
            url: "https://a.test/",
            favicon: None,
            loading: false,
            failed: false,
            progress: 0.0,
            audible: false,
            muted: false,
            sleeping: true,
            state: "lazy",
            owner: None,
            background: false,
            transient: false,
            keep_awake: false,
            zoom: 1.0,
            can_go_back: false,
            can_go_forward: false,
        }
    }

    #[test]
    fn only_tabs_that_changed_opened_or_closed_are_told() {
        let mut sent = Sent::default();
        assert_eq!(sent.update_tabs(&[look("t1", "One"), look("t2", "Two")]).len(), 2);
        assert!(sent.update_tabs(&[look("t1", "One"), look("t2", "Two")]).is_empty());
        let added = look("t3", "Three");
        assert_eq!(
            sent.update_tabs(&[look("t2", "Second"), look("t3", "Three")]),
            [
                json!({ "at": ["tabs", "t1"] }),
                json!({ "at": ["tabs", "t2", "title"], "value": "Second" }),
                json!({ "at": ["tabs", "t3"], "value": added }),
            ]
        );
        let whole = sent.messages(&[], vec![(WebViewId(1), json!({}))]);
        let whole: Value = serde_json::from_str(&whole[0].1).unwrap();
        assert_eq!(whole["state"]["tabs"], json!({ "t2": look("t2", "Second"), "t3": look("t3", "Three") }));
    }

    #[test]
    fn many_changes_in_one_frame_become_one_update() {
        let mut pace = Pace::default();
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(pace.turn(start), Turn::Now);
        assert_eq!(pace.turn(after(5)), Turn::In(Duration::from_millis(11)));
        assert_eq!(pace.turn(after(6)), Turn::Waiting);
        pace.waiting = false;
        assert_eq!(pace.turn(after(16)), Turn::Now);
        assert_eq!(pace.turn(after(500)), Turn::Now);
    }

    #[test]
    fn the_initial_content_rect_leaves_room_for_the_sidebar() {
        assert_eq!(initial_content(1280.0, 800.0, false), Rect::new(SIDEBAR_WIDTH, 0.0, 1280.0 - SIDEBAR_WIDTH, 800.0));
        assert_eq!(initial_content(1280.0, 800.0, true), Rect::new(SIDEBAR_WIDTH, 8.0, 1272.0 - SIDEBAR_WIDTH, 784.0));
    }

    #[test]
    fn panes_share_the_content_area_without_overlap() {
        let content = Rect::new(100.0, 10.0, 901.0, 600.0);
        let columns = pane_rects(content, SplitLayout::Columns, 2);
        assert_eq!(columns.len(), 2);
        assert_eq!(columns[0], Rect::new(100.0, 10.0, 446.5, 600.0));
        assert_eq!(columns[1].x, 554.5);
        let rows = pane_rects(content, SplitLayout::Rows, 3);
        assert!(rows[1].y > rows[0].y + rows[0].height);
        let grid = pane_rects(content, SplitLayout::Grid, 3);
        assert_eq!(grid[2].width, content.width);
        assert_eq!(grid[0].width, grid[1].width);
        assert_eq!(pane_rects(content, SplitLayout::Grid, 1), vec![content]);
    }

    #[test]
    fn the_default_peek_frame_is_centered_and_capped() {
        let frame = default_peek_frame(1600.0, 900.0);
        assert_eq!(frame.width, 960.0);
        assert_eq!(frame.x, 320.0);
        let small = default_peek_frame(500.0, 400.0);
        assert_eq!(small.width, 436.0);
    }
}
