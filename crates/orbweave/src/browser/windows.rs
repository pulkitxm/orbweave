use orbweave_core::{Node, Section};
use orbweave_platform::{App, Content, Parent, Rect, Store, WebViewId, WebViewOptions, WindowId, WindowOptions};
use serde_json::{Map, Value, json};

use super::Browser;
use super::tabs::OpenTab;
use crate::command::{Caller, Responder, Surface};
use crate::dispatch::dispatch;
use crate::error::outcome_to_value;

pub const BLANK: &str = "about:blank";
pub const CHROME_STORE: Store = Store::Ephemeral(0);
const MIN_SIZE: (f64, f64) = (640.0, 420.0);

#[derive(Debug, Clone, PartialEq)]
pub struct ChromeWindow {
    pub id: WindowId,
    pub chrome: WebViewId,
    pub content: Rect,
    pub overlay: bool,
    pub ready: bool,
    pub active_tab: Option<String>,
}

#[derive(Debug, Default)]
pub struct Windows {
    pub list: Vec<ChromeWindow>,
    dirty: bool,
}

impl Windows {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn main(&self) -> Option<&ChromeWindow> {
        self.list.first()
    }

    pub fn by_id(&self, id: WindowId) -> Option<&ChromeWindow> {
        self.list.iter().find(|window| window.id == id)
    }

    fn by_id_mut(&mut self, id: WindowId) -> Option<&mut ChromeWindow> {
        self.list.iter_mut().find(|window| window.id == id)
    }

    fn by_chrome_mut(&mut self, webview: WebViewId) -> Option<&mut ChromeWindow> {
        self.list.iter_mut().find(|window| window.chrome == webview)
    }
}

fn initial_content(width: f64, height: f64) -> Rect {
    Rect::new(268.0, 8.0, (width - 276.0).max(1.0), (height - 16.0).max(1.0))
}

pub fn open_main(browser: &mut Browser, app: &mut App) -> WindowId {
    let window = app.create_window(WindowOptions { title: "orbweave".into(), frame: None, min_size: MIN_SIZE });
    let (width, height) = app.window_size(window);
    let chrome = app.create_webview(WebViewOptions {
        parent: Parent::Window(window),
        frame: Rect::new(0.0, 0.0, width, height),
        store: CHROME_STORE,
        content: Content::Chrome { path: orbweave_ui::CHROME_PAGE.into() },
        user_scripts: Vec::new(),
        transparent: true,
        agent: false,
        user_agent: None,
    });
    browser.windows.list.push(ChromeWindow {
        id: window,
        chrome,
        content: initial_content(width, height),
        overlay: false,
        ready: false,
        active_tab: None,
    });
    browser.windows.mark_dirty();
    window
}

pub fn open_urls(browser: &mut Browser, app: &mut App, urls: Vec<String>, surface: Surface) {
    if browser.windows.main().is_none() {
        open_main(browser, app);
    }
    let restored = browser.state.active().active_tab.clone().filter(|id| browser.state.find_tab(id).is_some());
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

fn initial_url(browser: &Browser) -> String {
    let configured = browser.settings.general.new_tab_url.trim();
    if configured.is_empty() { BLANK.to_owned() } else { configured.to_owned() }
}

pub fn show_tab(browser: &mut Browser, app: &mut App, tab: &str) {
    let Some(window) = browser.windows.main().cloned() else {
        return;
    };
    if let Some(previous) = window.active_tab.as_deref().filter(|previous| *previous != tab)
        && let Some(webview) = browser.tabs.webview(previous)
    {
        app.set_visible(webview, false);
    }
    let webview = match browser.tabs.webview(tab) {
        Some(webview) => {
            app.reparent(webview, Parent::Window(window.id));
            app.set_frame(webview, window.content);
            Some(webview)
        }
        None => browser.wake_tab(app, tab, Parent::Window(window.id), window.content),
    };
    if let Some(webview) = webview {
        app.set_visible(webview, !window.overlay);
        app.raise(webview);
    }
    if let Some(entry) = browser.windows.by_id_mut(window.id) {
        entry.active_tab = Some(tab.to_owned());
    }
    activate(browser, tab);
    browser.changed();
}

fn activate(browser: &mut Browser, tab: &str) {
    let Some(space_id) = browser.state.find_tab(tab).map(|(space, _)| space.id.clone()) else {
        return;
    };
    browser.state.active_space = space_id.clone();
    if let Some(space) = browser.state.space_mut(&space_id) {
        space.active_tab = Some(tab.to_owned());
    }
    if let Some(entry) = browser.state.find_tab_mut(tab) {
        entry.last_active_ms = orbweave_sys::now_ms();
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
    let shown: Vec<String> = browser
        .state
        .all_tabs()
        .iter()
        .filter(|(_, tab)| !tab.background)
        .map(|(_, tab)| tab.id.clone())
        .filter(|id| browser.tabs.live(id).is_some_and(|live| live.parent == Parent::Window(window)))
        .collect();
    for tab in shown {
        browser.release_webview(app, &tab);
    }
    app.close_window(entry.id);
}

fn apply_layout(browser: &mut Browser, app: &mut App, chrome: WebViewId, message: &Value) {
    let Some(window) = browser.windows.by_chrome_mut(chrome) else {
        return;
    };
    if let Some(content) = message.get("content") {
        let number = |key: &str| content.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        window.content = Rect::new(number("x"), number("y"), number("width").max(1.0), number("height").max(1.0));
    }
    window.overlay = message.get("overlay").and_then(Value::as_bool).unwrap_or(false);
    let (content, overlay, active) = (window.content, window.overlay, window.active_tab.clone());
    if let Some(webview) = active.and_then(|tab| browser.tabs.webview(&tab)) {
        app.set_frame(webview, content);
        app.set_visible(webview, !overlay);
    }
}

pub fn on_chrome_message(browser: &mut Browser, app: &mut App, chrome: WebViewId, json: &str) {
    let Ok(message) = serde_json::from_str::<Value>(json) else {
        return;
    };
    match message.get("type").and_then(Value::as_str) {
        Some("ready") => {
            if let Some(window) = browser.windows.by_chrome_mut(chrome) {
                window.ready = true;
            }
            browser.windows.mark_dirty();
        }
        Some("layout") => apply_layout(browser, app, chrome, &message),
        Some("invoke") => invoke(browser, app, chrome, &message),
        _ => {}
    }
}

fn invoke(browser: &mut Browser, app: &mut App, chrome: WebViewId, message: &Value) {
    let Some(window) = browser.windows.list.iter().find(|window| window.chrome == chrome).map(|window| window.id) else {
        return;
    };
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

fn tab_entries(browser: &Browser) -> Value {
    let mut tabs = Map::new();
    for (_, tab) in browser.state.all_tabs() {
        let live = browser.tabs.live(&tab.id);
        tabs.insert(
            tab.id.clone(),
            json!({
                "id": tab.id,
                "title": tab.title,
                "url": tab.url,
                "favicon": tab.favicon,
                "loading": live.is_some_and(|l| l.loading),
                "progress": live.map_or(0.0, |l| l.progress),
                "audible": live.is_some_and(|l| l.audible),
                "muted": tab.muted,
                "sleeping": live.is_none(),
                "owner": tab.owner,
                "background": tab.background,
                "can_go_back": live.is_some_and(|l| l.can_go_back),
                "can_go_forward": live.is_some_and(|l| l.can_go_forward),
            }),
        );
    }
    Value::Object(tabs)
}

fn visible_nodes(nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Tab(tab) if tab.background => None,
            Node::Tab(_) => Some(node.clone()),
            Node::Folder(folder) => {
                let mut folder = folder.clone();
                folder.children = visible_nodes(&folder.children);
                Some(Node::Folder(folder))
            }
        })
        .collect()
}

pub fn state_json(browser: &Browser) -> Value {
    let spaces: Vec<Value> = browser
        .state
        .spaces
        .iter()
        .map(|space| {
            let mut space = space.clone();
            space.pinned = visible_nodes(&space.pinned);
            space.today = visible_nodes(&space.today);
            serde_json::to_value(space).unwrap_or(Value::Null)
        })
        .collect();
    json!({
        "platform": std::env::consts::OS,
        "dark": browser.dark,
        "active_space": browser.state.active_space,
        "spaces": spaces,
        "favorites": browser.state.favorites,
        "tabs": tab_entries(browser),
        "settings": browser.settings,
        "agents": crate::commands::surfaces::chrome_agents(browser),
        "prompts": crate::commands::surfaces::chrome_prompts(browser),
        "downloads": [],
    })
}

pub fn flush(browser: &mut Browser, app: &mut App) {
    if !browser.windows.dirty {
        return;
    }
    browser.windows.dirty = false;
    let ready: Vec<WebViewId> = browser.windows.list.iter().filter(|window| window.ready).map(|window| window.chrome).collect();
    if ready.is_empty() {
        return;
    }
    let message = json!({ "type": "state", "state": state_json(browser) }).to_string();
    for chrome in ready {
        app.post_to_chrome(chrome, &message);
    }
}

#[cfg(test)]
mod tests {
    use orbweave_core::{State, Tab};

    use super::*;

    #[test]
    fn agent_tabs_are_hidden_from_the_sidebar_tree() {
        let mut state = State::default();
        let space = state.spaces[0].id.clone();
        state.open_tab(&space, Tab::new("https://a.test/"), Section::Today, None, None);
        state.open_tab(&space, Tab { background: true, ..Tab::new("https://b.test/") }, Section::Today, None, None);
        let nodes = visible_nodes(&state.spaces[0].today);
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn the_initial_content_rect_leaves_room_for_the_sidebar() {
        let rect = initial_content(1280.0, 800.0);
        assert!(rect.x > 0.0 && rect.width < 1280.0 && rect.height < 800.0);
    }
}
