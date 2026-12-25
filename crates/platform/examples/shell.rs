use orbweave_platform::{
    App, Content, DialogKind, Event, Menu, MenuEntry, MenuItem, Modifiers, Parent, Rect, Shortcut, StandardItem, Store, WebViewId,
    WebViewOptions, WindowId, WindowOptions, run, set_chrome_resolver,
};
use serde_json::{Value, json};

const BAR_HEIGHT: f64 = 44.0;
const HOME: &str = "https://example.com";

const RELOAD: u32 = 1;
const BACK: u32 = 2;
const FORWARD: u32 = 3;
const FOCUS_LOCATION: u32 = 4;
const CLOSE_WINDOW: u32 = 5;

const CHROME_HTML: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
  html, body { margin: 0; height: 100%; font: 13px -apple-system, system-ui, sans-serif; background: transparent; }
  #bar { height: 44px; display: flex; align-items: center; gap: 6px; padding: 0 10px 0 84px; box-sizing: border-box;
         background: rgba(236, 236, 240, 0.92); border-bottom: 1px solid rgba(0, 0, 0, 0.1); }
  @media (prefers-color-scheme: dark) { #bar { background: rgba(40, 40, 46, 0.92); color: #eee; } #url { background: rgba(255, 255, 255, 0.08); } }
  button { border: 0; background: transparent; font-size: 16px; width: 28px; height: 28px; border-radius: 6px; color: inherit; }
  button:hover { background: rgba(127, 127, 127, 0.2); }
  #url { flex: 1; height: 28px; border-radius: 8px; border: 1px solid rgba(127, 127, 127, 0.3); padding: 0 10px;
         background: rgba(255, 255, 255, 0.6); color: inherit; }
  #title { max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; opacity: 0.7; }
  #progress { position: fixed; top: 42px; left: 0; height: 2px; background: #3a7bfd; width: 0; transition: width 0.2s; }
</style>
</head>
<body>
<div id="bar">
  <button id="back" title="Back">&#8249;</button>
  <button id="forward" title="Forward">&#8250;</button>
  <button id="reload" title="Reload">&#8635;</button>
  <input id="url" spellcheck="false" placeholder="Search or enter address">
  <span id="title"></span>
</div>
<div id="progress"></div>
<script>
  const send = (message) => window.webkit.messageHandlers.chrome.postMessage(JSON.stringify(message));
  const url = document.getElementById("url");
  document.getElementById("back").onclick = () => send({ type: "back" });
  document.getElementById("forward").onclick = () => send({ type: "forward" });
  document.getElementById("reload").onclick = () => send({ type: "reload" });
  url.addEventListener("keydown", (event) => { if (event.key === "Enter") send({ type: "navigate", url: url.value }); });
  document.getElementById("bar").addEventListener("mousedown", (event) => { if (event.target.id === "bar") send({ type: "drag" }); });
  window.orbweave = {
    receive(message) {
      if (message.type === "state") {
        if (document.activeElement !== url) url.value = message.url || "";
        document.getElementById("title").textContent = message.title || "";
        document.getElementById("progress").style.width = message.loading ? `${Math.round(message.progress * 100)}%` : "0";
      } else if (message.type === "focus_location") {
        url.focus();
        url.select();
      }
    },
  };
  send({ type: "ready" });
</script>
</body>
</html>"#;

struct Shell {
    window: WindowId,
    chrome: WebViewId,
    page: WebViewId,
    progress: f64,
    loading: bool,
}

fn item(id: u32, title: &str, key: &str, shift: bool) -> MenuEntry {
    MenuEntry::Item(MenuItem {
        id,
        title: title.into(),
        shortcut: Some(Shortcut { key: key.into(), modifiers: Modifiers { meta: true, shift, ..Modifiers::default() } }),
        enabled: true,
    })
}

fn menus() -> Vec<Menu> {
    vec![
        Menu {
            title: "Shell".into(),
            items: vec![
                MenuEntry::Standard(StandardItem::Hide),
                MenuEntry::Standard(StandardItem::HideOthers),
                MenuEntry::Standard(StandardItem::ShowAll),
                MenuEntry::Separator,
                MenuEntry::Standard(StandardItem::Quit),
            ],
        },
        Menu {
            title: "File".into(),
            items: vec![item(FOCUS_LOCATION, "Open Location", "l", false), item(CLOSE_WINDOW, "Close Window", "w", false)],
        },
        Menu {
            title: "Edit".into(),
            items: vec![
                MenuEntry::Standard(StandardItem::Undo),
                MenuEntry::Standard(StandardItem::Redo),
                MenuEntry::Separator,
                MenuEntry::Standard(StandardItem::Cut),
                MenuEntry::Standard(StandardItem::Copy),
                MenuEntry::Standard(StandardItem::Paste),
                MenuEntry::Standard(StandardItem::PasteAndMatchStyle),
                MenuEntry::Standard(StandardItem::SelectAll),
            ],
        },
        Menu {
            title: "View".into(),
            items: vec![
                item(RELOAD, "Reload", "r", false),
                item(BACK, "Back", "[", false),
                item(FORWARD, "Forward", "]", false),
                MenuEntry::Separator,
                MenuEntry::Standard(StandardItem::Fullscreen),
            ],
        },
        Menu { title: "Window".into(), items: vec![MenuEntry::Standard(StandardItem::Minimize), MenuEntry::Standard(StandardItem::Zoom)] },
    ]
}

fn page_frame(width: f64, height: f64) -> Rect {
    Rect::new(0.0, BAR_HEIGHT, width, (height - BAR_HEIGHT).max(0.0))
}

fn normalize(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.contains("://") || trimmed.starts_with("about:") || trimmed.starts_with("data:") {
        trimmed.to_string()
    } else if trimmed.contains('.') && !trimmed.contains(' ') {
        format!("https://{trimmed}")
    } else {
        format!("https://duckduckgo.com/?q={}", trimmed.replace(' ', "+"))
    }
}

impl Shell {
    fn open(app: &mut App) -> Self {
        app.set_menu(menus());
        let window = app.create_window(WindowOptions { title: "orbweave shell".into(), frame: None, min_size: (480.0, 320.0) });
        let (width, height) = app.window_size(window);
        let chrome = app.create_webview(WebViewOptions {
            parent: Parent::Window(window),
            frame: Rect::new(0.0, 0.0, width, height),
            store: Store::Ephemeral(0),
            content: Content::Chrome { path: "index.html".into() },
            user_scripts: Vec::new(),
            transparent: true,
            agent: false,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        let page = app.create_webview(WebViewOptions {
            parent: Parent::Window(window),
            frame: page_frame(width, height),
            store: Store::Persistent(*b"orbweave-shell-1"),
            content: Content::Url(HOME.into()),
            user_scripts: Vec::new(),
            transparent: false,
            agent: false,
            user_agent: None,
            session: None,
            https_upgrade: false,
        });
        Shell { window, chrome, page, progress: 0.0, loading: true }
    }

    fn push_state(&self, app: &mut App) {
        let state = json!({
            "type": "state",
            "url": app.url(self.page).unwrap_or_default(),
            "title": app.title(self.page).unwrap_or_default(),
            "loading": self.loading,
            "progress": self.progress,
        });
        app.post_to_chrome(self.chrome, &state.to_string());
    }

    fn chrome_message(&mut self, app: &mut App, json: &str) {
        let message: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        match message["type"].as_str() {
            Some("ready") => self.push_state(app),
            Some("navigate") => app.load_url(self.page, &normalize(message["url"].as_str().unwrap_or_default())),
            Some("back") => app.go_back(self.page),
            Some("forward") => app.go_forward(self.page),
            Some("reload") => app.reload(self.page),
            Some("drag") => app.start_window_drag(self.window),
            _ => {}
        }
    }

    fn menu(&mut self, app: &mut App, id: u32) {
        match id {
            RELOAD => app.reload(self.page),
            BACK => app.go_back(self.page),
            FORWARD => app.go_forward(self.page),
            FOCUS_LOCATION => {
                app.focus_webview(self.chrome);
                app.post_to_chrome(self.chrome, "{\"type\":\"focus_location\"}");
            }
            CLOSE_WINDOW => app.quit(),
            _ => {}
        }
    }

    fn handle(&mut self, app: &mut App, event: Event) {
        match event {
            Event::WindowResized { width, height, .. } => {
                app.set_frame(self.chrome, Rect::new(0.0, 0.0, width, height));
                app.set_frame(self.page, page_frame(width, height));
            }
            Event::WindowCloseRequested(_) | Event::QuitRequested => app.quit(),
            Event::MenuCommand(id) => self.menu(app, id),
            Event::ChromeMessage { json, .. } => self.chrome_message(app, &json),
            Event::NavigationStarted { .. } => {
                self.loading = true;
                self.push_state(app);
            }
            Event::LoadFinished { .. } | Event::LoadFailed { .. } => {
                self.loading = false;
                self.push_state(app);
            }
            Event::ProgressChanged { progress, .. } => {
                self.progress = progress;
                self.push_state(app);
            }
            Event::TitleChanged { webview, .. } | Event::UrlChanged { webview, .. } if webview == self.page => {
                self.push_state(app);
                if let Some(title) = app.title(self.page) {
                    app.set_window_title(self.window, &title);
                }
            }
            Event::NewWindowRequested { url, .. } => app.load_url(self.page, &url),
            Event::Dialog { kind, message, default, reply, .. } => {
                eprintln!("dialog {kind:?}: {message}");
                reply(match kind {
                    DialogKind::Prompt => default.or(Some(String::new())),
                    _ => Some(String::new()),
                });
            }
            Event::PermissionRequested { origin, kind, reply, .. } => {
                eprintln!("denied {kind} for {origin}");
                reply(false);
            }
            Event::FileChooser { reply, .. } => reply(Vec::new()),
            Event::DownloadFinished { path, error, .. } => eprintln!("download finished: {path:?} {error:?}"),
            _ => {}
        }
    }
}

fn main() {
    set_chrome_resolver(Box::new(|path| match path {
        "" | "index.html" => Some(("text/html; charset=utf-8".to_string(), CHROME_HTML.as_bytes().to_vec())),
        _ => None,
    }));
    let mut shell: Option<Shell> = None;
    run(move |app, event| match (&mut shell, event) {
        (None, Event::Ready) => shell = Some(Shell::open(app)),
        (Some(shell), event) => shell.handle(app, event),
        (None, _) => {}
    });
}
