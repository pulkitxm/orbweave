use std::fmt;
use std::path::PathBuf;

use crate::App;
use crate::slices::{BrowseEvent, DataEvent, EnvEvent, PageEvent, SurfacesEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WebViewId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Corners {
    All,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Store {
    Persistent([u8; 16]),
    Ephemeral(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Parent {
    Window(WindowId),
    Host(HostId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum World {
    Page,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Url(String),
    Chrome { path: String },
}

impl Content {
    pub(crate) fn is_interface(&self) -> bool {
        matches!(self, Content::Chrome { path } if path.starts_with("index.html"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebViewOptions {
    pub parent: Parent,
    pub frame: Rect,
    pub store: Store,
    pub content: Content,
    pub user_scripts: Vec<UserScript>,
    pub transparent: bool,
    pub agent: bool,
    pub user_agent: Option<String>,
    pub session: Option<Vec<u8>>,
    pub https_upgrade: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserScript {
    pub source: String,
    pub world: World,
    pub all_frames: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowOptions {
    pub title: String,
    pub frame: Option<Rect>,
    pub min_size: (f64, f64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Named(&'static str),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: u32,
    pub title: String,
    pub shortcut: Option<Shortcut>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: String,
    pub modifiers: Modifiers,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Item(MenuItem),
    Standard(StandardItem),
    Separator,
    Submenu(Menu),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StandardItem {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteAndMatchStyle,
    SelectAll,
    Minimize,
    Zoom,
    Fullscreen,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

pub type Reply<T> = Box<dyn FnOnce(&mut App, Result<T, String>)>;

pub type ChromeResolver = Box<dyn Fn(&str) -> Option<(String, Vec<u8>)>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    BeforeUnload,
}

pub enum Event {
    Ready,
    WindowResized { window: WindowId, width: f64, height: f64 },
    WindowCloseRequested(WindowId),
    WindowFocusChanged { window: WindowId, focused: bool },
    MenuCommand(u32),
    OpenUrls(Vec<String>),
    ThemeChanged { dark: bool },
    NavigationStarted { webview: WebViewId, url: String },
    NavigationCommitted { webview: WebViewId, url: String },
    LoadFinished { webview: WebViewId, url: String },
    LoadFailed { webview: WebViewId, url: String, error: String },
    TitleChanged { webview: WebViewId, title: String },
    UrlChanged { webview: WebViewId, url: String },
    ProgressChanged { webview: WebViewId, progress: f64 },
    AudioChanged { webview: WebViewId, playing: bool },
    NewWindowRequested { webview: WebViewId, url: String, user_gesture: bool, behind: bool },
    ChromeMessage { webview: WebViewId, json: String },
    AgentMessage { webview: WebViewId, json: String },
    DownloadStarted { webview: WebViewId, id: u32, url: String, suggested_name: String },
    DownloadProgress { id: u32, received: u64, total: Option<u64> },
    DownloadFinished { id: u32, path: Option<PathBuf>, error: Option<String> },
    PermissionRequested { webview: WebViewId, origin: String, kind: String, reply: Box<dyn FnOnce(bool)> },
    Dialog { webview: WebViewId, kind: DialogKind, message: String, default: Option<String>, reply: Box<dyn FnOnce(Option<String>)> },
    FileChooser { webview: WebViewId, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)> },
    WebProcessTerminated { webview: WebViewId },
    WebProcessUnresponsive { webview: WebViewId },
    RuntimeUpdateAvailable { version: String },
    QuitRequested,
    Browse(BrowseEvent),
    Data(DataEvent),
    Surfaces(SurfacesEvent),
    Page(PageEvent),
    Env(EnvEvent),
}

impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Ready => f.write_str("Ready"),
            Event::WindowResized { window, width, height } => {
                f.debug_struct("WindowResized").field("window", window).field("width", width).field("height", height).finish()
            }
            Event::WindowCloseRequested(window) => f.debug_tuple("WindowCloseRequested").field(window).finish(),
            Event::WindowFocusChanged { window, focused } => {
                f.debug_struct("WindowFocusChanged").field("window", window).field("focused", focused).finish()
            }
            Event::MenuCommand(id) => f.debug_tuple("MenuCommand").field(id).finish(),
            Event::OpenUrls(urls) => f.debug_tuple("OpenUrls").field(urls).finish(),
            Event::ThemeChanged { dark } => f.debug_struct("ThemeChanged").field("dark", dark).finish(),
            Event::NavigationStarted { webview, url } => {
                f.debug_struct("NavigationStarted").field("webview", webview).field("url", url).finish()
            }
            Event::NavigationCommitted { webview, url } => {
                f.debug_struct("NavigationCommitted").field("webview", webview).field("url", url).finish()
            }
            Event::LoadFinished { webview, url } => f.debug_struct("LoadFinished").field("webview", webview).field("url", url).finish(),
            Event::LoadFailed { webview, url, error } => {
                f.debug_struct("LoadFailed").field("webview", webview).field("url", url).field("error", error).finish()
            }
            Event::TitleChanged { webview, title } => {
                f.debug_struct("TitleChanged").field("webview", webview).field("title", title).finish()
            }
            Event::UrlChanged { webview, url } => f.debug_struct("UrlChanged").field("webview", webview).field("url", url).finish(),
            Event::ProgressChanged { webview, progress } => {
                f.debug_struct("ProgressChanged").field("webview", webview).field("progress", progress).finish()
            }
            Event::AudioChanged { webview, playing } => {
                f.debug_struct("AudioChanged").field("webview", webview).field("playing", playing).finish()
            }
            Event::NewWindowRequested { webview, url, user_gesture, behind } => f
                .debug_struct("NewWindowRequested")
                .field("webview", webview)
                .field("url", url)
                .field("user_gesture", user_gesture)
                .field("behind", behind)
                .finish(),
            Event::ChromeMessage { webview, json } => {
                f.debug_struct("ChromeMessage").field("webview", webview).field("json", json).finish()
            }
            Event::AgentMessage { webview, json } => f.debug_struct("AgentMessage").field("webview", webview).field("json", json).finish(),
            Event::DownloadStarted { webview, id, url, suggested_name } => f
                .debug_struct("DownloadStarted")
                .field("webview", webview)
                .field("id", id)
                .field("url", url)
                .field("suggested_name", suggested_name)
                .finish(),
            Event::DownloadProgress { id, received, total } => {
                f.debug_struct("DownloadProgress").field("id", id).field("received", received).field("total", total).finish()
            }
            Event::DownloadFinished { id, path, error } => {
                f.debug_struct("DownloadFinished").field("id", id).field("path", path).field("error", error).finish()
            }
            Event::PermissionRequested { webview, origin, kind, .. } => f
                .debug_struct("PermissionRequested")
                .field("webview", webview)
                .field("origin", origin)
                .field("kind", kind)
                .finish_non_exhaustive(),
            Event::Dialog { webview, kind, message, default, .. } => f
                .debug_struct("Dialog")
                .field("webview", webview)
                .field("kind", kind)
                .field("message", message)
                .field("default", default)
                .finish_non_exhaustive(),
            Event::FileChooser { webview, multiple, .. } => {
                f.debug_struct("FileChooser").field("webview", webview).field("multiple", multiple).finish_non_exhaustive()
            }
            Event::WebProcessTerminated { webview } => f.debug_struct("WebProcessTerminated").field("webview", webview).finish(),
            Event::WebProcessUnresponsive { webview } => f.debug_struct("WebProcessUnresponsive").field("webview", webview).finish(),
            Event::RuntimeUpdateAvailable { version } => f.debug_struct("RuntimeUpdateAvailable").field("version", version).finish(),
            Event::QuitRequested => f.write_str("QuitRequested"),
            Event::Browse(event) => f.debug_tuple("Browse").field(event).finish(),
            Event::Data(event) => f.debug_tuple("Data").field(event).finish(),
            Event::Surfaces(event) => f.debug_tuple("Surfaces").field(event).finish(),
            Event::Page(event) => f.debug_tuple("Page").field(event).finish(),
            Event::Env(event) => f.debug_tuple("Env").field(event).finish(),
        }
    }
}
