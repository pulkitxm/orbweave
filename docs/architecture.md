# orbweave architecture

This is the contract between crates. Each crate can be built and tested on its own against these interfaces. Detailed background for each area lives in `docs/research/`.

## Rules for all code

- **Dependencies.** Only the crates matched by `policy/allowed-crates.txt`: serde, serde_json, and thin OS binding crates (objc2 family on Apple, `windows` and `webview2-com` on Windows, GTK 4 and WebKitGTK 6.0 `-sys` crates on Linux). Everything else is written here. Crypto, randomness, compression, secret storage and video encoding come from OS APIs. Never implement a cryptographic algorithm.
- **No comments** in any source file (Rust, JS, CSS, HTML, YAML). Names and structure carry the meaning. `cargo xtask policy` enforces it.
- **No em-dash character** anywhere in the repository.
- **Tests with every feature.** Pure logic gets unit tests. Platform behaviour gets integration tests that run the real webview.
- **Errors** are plain enums or `String` messages. No `anyhow`, no `thiserror`.
- **Threads.** No async runtime. Std threads, channels, and the platform main loop. A program that is started away from the main thread is started with `orbweave_sys::process::command`, so that on Linux it holds no pipe the web engine is just opening.

## Process model

One binary, `orbweave`, with these roles chosen by its arguments (`docs/app.md` has the details):

| Invocation | Role |
|---|---|
| `orbweave` or `orbweave <url or file> ...` | The browser. If one is already running for this data directory, hand the addresses to it and exit. `--new-window` opens them in another window. |
| `orbweave serve [--agents-only] [--headless]` | The browser started for agents, without a window until a human asks for one. |
| `orbweave <command> ...` | A CLI client. Finds the running browser through the endpoint file, launching it if needed, sends one registry command, prints the result. `orbweave open <url>` is the alias of `orbweave tab open <url>`. |
| `orbweave mcp` | An MCP stdio bridge: pipes newline-delimited JSON-RPC between stdin/stdout and the browser's local socket. |

The browser listens on a local socket (Unix domain socket on macOS and Linux, named pipe on Windows) and, when enabled, on `127.0.0.1:<port>` for HTTP, MCP Streamable HTTP and the event stream. `<data_dir>/run/endpoint.json` names both, and `<data_dir>/run/token` (mode 0600) holds the bearer token. `<data_dir>/run/instance.lock` makes the browser a single instance.

## Crates

| Crate | Depends on | Responsibility |
|---|---|---|
| `orbweave-sys` | std | randomness, hashing, base64, paths, atomic writes, later keychain, AEAD, compression |
| `orbweave-core` | sys | the state model: spaces, tabs, folders, favorites, archive, settings, persistence, tab lifecycle policy, history store, fuzzy matching |
| `orbweave-registry` | serde_json | command descriptors, parameter shapes, JSON Schema output, validation, CLI parsing and help, MCP tool mapping, skill doc generation, parity checks |
| `orbweave-net` | sys | HTTP/1.1 server and client, SSE, WebSocket, JSON-RPC 2.0, MCP server (dual era), local IPC (socket or pipe), endpoint discovery |
| `orbweave-engine` | serde_json | the in-page agent runtime (`agent.js`) and the Rust types for its operations |
| `orbweave-backup` | sys, core | backup bundles, encryption through `orbweave-sys`, targets (folder, iCloud Drive, OneDrive, Dropbox, Google Drive, GitHub via `gh`), cron schedules, browser import |
| `orbweave-ui` | none | the chrome UI assets (HTML, CSS, JS) embedded with `include_str!` |
| `orbweave-platform` | sys | windows, menus, webviews, data stores, snapshots, cookies, native input, on raw OS APIs |
| `orbweave` | all | wiring: the app state machine, every registry command handler, tab sleeper, archiver, agent hosts, CLI and MCP entry points (see `docs/app.md`) |

## Platform API (`orbweave-platform`)

All calls happen on the main thread through `&mut App`. Other threads send work with a `Proxy`. Asynchronous results come back as callbacks on the main thread. Ids are small `Copy` newtypes.

```rust
pub struct WindowId(pub u32);
pub struct HostId(pub u32);
pub struct WebViewId(pub u32);

pub struct Rect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 }

pub enum Store { Persistent([u8; 16]), Ephemeral(u32) }

pub enum Parent { Window(WindowId), Host(HostId) }

pub enum World { Page, Agent }

pub enum Content { Url(String), Chrome { path: String } }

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

pub struct UserScript { pub source: String, pub world: World, pub all_frames: bool }

pub struct WindowOptions { pub title: String, pub frame: Option<Rect>, pub min_size: (f64, f64) }

pub struct Image { pub width: u32, pub height: u32, pub png: Vec<u8> }

pub struct Cookie {
    pub name: String, pub value: String, pub domain: String, pub path: String,
    pub expires: Option<f64>, pub secure: bool, pub http_only: bool, pub same_site: Option<String>,
}

pub enum Key { Char(char), Named(&'static str) }
pub struct Modifiers { pub shift: bool, pub control: bool, pub alt: bool, pub meta: bool }

pub struct MenuItem { pub id: u32, pub title: String, pub shortcut: Option<Shortcut>, pub enabled: bool }
pub struct Shortcut { pub key: String, pub modifiers: Modifiers }
pub struct Menu { pub title: String, pub items: Vec<MenuEntry> }
pub enum MenuEntry { Item(MenuItem), Standard(StandardItem), Separator, Submenu(Menu) }
pub enum StandardItem { Undo, Redo, Cut, Copy, Paste, PasteAndMatchStyle, SelectAll, Minimize, Zoom, Fullscreen, Hide, HideOthers, ShowAll, Quit }

pub type Reply<T> = Box<dyn FnOnce(&mut App, Result<T, String>)>;

impl App {
    pub fn proxy(&self) -> Proxy;
    pub fn quit(&mut self);
    pub fn set_menu(&mut self, menus: Vec<Menu>);

    pub fn create_window(&mut self, options: WindowOptions) -> WindowId;
    pub fn close_window(&mut self, id: WindowId);
    pub fn window_size(&self, id: WindowId) -> (f64, f64);
    pub fn set_window_title(&mut self, id: WindowId, title: &str);
    pub fn focus_window(&mut self, id: WindowId);
    pub fn set_fullscreen(&mut self, id: WindowId, on: bool);
    pub fn start_window_drag(&mut self, id: WindowId);

    pub fn create_host(&mut self, width: f64, height: f64) -> HostId;

    pub fn create_webview(&mut self, options: WebViewOptions) -> WebViewId;
    pub fn destroy_webview(&mut self, id: WebViewId);
    pub fn set_frame(&mut self, id: WebViewId, frame: Rect);
    pub fn set_corner_radius(&mut self, id: WebViewId, radius: f64, corners: Corners);
    pub fn set_window_buttons(&mut self, id: WindowId, offset: Option<f64>);
    pub const LAYERS_CHROME: bool;
    pub const SHOWS_WAITING_COLOR: bool;
    pub const KEEPS_HISTORY_WHEN_LEFT_EARLY: bool;
    pub fn set_waiting_color(&mut self, id: WebViewId, color: [u8; 3]);
    pub fn set_visible(&mut self, id: WebViewId, visible: bool);
    pub fn reparent(&mut self, id: WebViewId, parent: Parent);
    pub fn raise(&mut self, id: WebViewId);
    pub fn focus_webview(&mut self, id: WebViewId);
    pub fn last_page(&self, window: WindowId) -> Option<WebViewId>;

    pub fn load_url(&mut self, id: WebViewId, url: &str);
    pub fn reload(&mut self, id: WebViewId);
    pub fn stop(&mut self, id: WebViewId);
    pub fn go_back(&mut self, id: WebViewId);
    pub fn go_forward(&mut self, id: WebViewId);
    pub fn set_zoom(&mut self, id: WebViewId, zoom: f64);
    pub fn set_muted(&mut self, id: WebViewId, muted: bool);
    pub fn url(&self, id: WebViewId) -> Option<String>;
    pub fn title(&self, id: WebViewId) -> Option<String>;
    pub fn can_go_back(&self, id: WebViewId) -> bool;
    pub fn can_go_forward(&self, id: WebViewId) -> bool;
    pub fn suspend(&mut self, id: WebViewId, reply: Reply<bool>);
    pub fn resume(&mut self, id: WebViewId);

    pub fn eval(&mut self, id: WebViewId, world: World, js: &str, reply: Reply<String>);
    pub fn post_to_chrome(&mut self, id: WebViewId, json: &str);

    pub fn snapshot(&mut self, id: WebViewId, rect: Option<Rect>, reply: Reply<Image>);
    pub fn print_pdf(&mut self, id: WebViewId, reply: Reply<Vec<u8>>);
    pub fn find(&mut self, id: WebViewId, text: &str, backwards: bool, reply: Reply<bool>);
    pub fn end_find(&mut self, id: WebViewId);

    pub fn session_state(&self, id: WebViewId) -> Option<Vec<u8>>;
    pub fn restore_session_state(&mut self, id: WebViewId, state: &[u8]) -> bool;

    pub fn cookies(&mut self, store: Store, reply: Reply<Vec<Cookie>>);
    pub fn set_cookies(&mut self, store: Store, cookies: Vec<Cookie>, reply: Reply<()>);
    pub fn clear_store(&mut self, store: Store, reply: Reply<()>);

    pub fn native_click(&mut self, id: WebViewId, x: f64, y: f64, button: u8, count: u8);
    pub fn native_key(&mut self, id: WebViewId, key: Key, modifiers: Modifiers);
    pub fn native_text(&mut self, id: WebViewId, text: &str);
    pub fn native_scroll(&mut self, id: WebViewId, x: f64, y: f64, dx: f64, dy: f64);

    pub fn open_external(&mut self, url: &str);
    pub fn reveal_path(&mut self, path: &std::path::Path);
    pub fn clipboard_set(&mut self, text: &str);
    pub fn clipboard_get(&self) -> Option<String>;
}

impl Proxy {
    pub fn send(&self, job: Box<dyn FnOnce(&mut App) + Send>);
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
    DownloadFinished { id: u32, path: Option<std::path::PathBuf>, error: Option<String> },
    PermissionRequested { webview: WebViewId, origin: String, kind: String, reply: Box<dyn FnOnce(bool)> },
    Dialog { webview: WebViewId, kind: DialogKind, message: String, default: Option<String>, reply: Box<dyn FnOnce(Option<String>)> },
    FileChooser { webview: WebViewId, multiple: bool, reply: Box<dyn FnOnce(Vec<std::path::PathBuf>)> },
    WebProcessTerminated { webview: WebViewId },
    RuntimeUpdateAvailable { version: String },
    QuitRequested,
}

pub enum DialogKind { Alert, Confirm, Prompt, BeforeUnload }

pub fn run(handler: impl FnMut(&mut App, Event) + 'static) -> !;
```

Notes per OS, from the research:

- **macOS.** AppKit main thread, `dispatch_async_f` on the main queue for `Proxy`. Persistent stores use `WKWebsiteDataStore dataStoreForIdentifier:`. The agent world is `WKContentWorld worldWithName:"agent"`, calls use `callAsyncJavaScript:...inContentWorld:` which awaits promises. Hosts are borderless windows ordered in at (-30000, -30000) and every hosted web view gets `_setWindowOcclusionDetectionEnabled:NO`, so background agent tabs run at full speed. Memory pressure comes from a dispatch source, and `end_page_process` does nothing. `Content::Chrome` is served by a `WKURLSchemeHandler` for `orbweave://`. Native input is `NSEvent` sent to the web view, which pages see as trusted.
- **Windows.** Win32 message loop, `PostMessage` for `Proxy`. One WebView2 environment, one profile per Space through `ICoreWebView2ControllerOptions` profile names. Hosts are off-screen windows. `TrySuspend` and `MemoryUsageTargetLevel` for sleeping tabs: `suspend` replies whether the page was suspended, and any later call on the web view, or `resume`, wakes it. Other backends reply `false`. Memory pressure comes from `CreateMemoryResourceNotification`, low only, and `end_page_process` does nothing. Text in PDF files is read with the reader in `crates/platform/src/pdf_text`. WebView2's own browser shortcuts are off in every web view, so the app's keymap owns them through `AcceleratorKeyPressed`. Startup refuses a WebView2 runtime older than major version 120 with a clear error. When the WebView2 runtime stages an update, `RuntimeUpdateAvailable` carries the new version so the app can offer a restart; macOS and Linux never emit it, because their engines update with the OS. When the WebView2 browser process ends, every web view reports `WebProcessTerminated`, and a new environment starts so new web views load again. `OpenUrls` carries the launch arguments when every one is an http, https or file URL or an existing path. Web views in hosts never take keyboard focus, and one in a window that is not active waits until the person returns to that window. Downloads go to the folder WebView2 proposes, which is the user's Downloads known folder by default. `open_external` only opens well-formed URLs, never bare paths or commands.
- **Linux.** GTK 4 main loop, `g_main_context_invoke` for `Proxy`. WebKitGTK 6.0 is loaded at runtime with `dlopen`, so a missing library is a clear startup error instead of a link failure. One `WebKitNetworkSession` per Space, persistent ones under `<data_dir>/webkit/<uuid>`. The agent world is the `agent` script world and calls use `webkit_web_view_call_async_javascript_function`, which awaits promises. `Content::Chrome` is served by a URI scheme handler for `orbweave://` that refuses page web views. While a browser window is open, every host is docked on an invisible stage at the bottom of that window: mapped, so WebKit treats its pages as `visible` and runs frames and timers at full rate, but clipped to nothing, not targetable, not focusable and hidden from accessibility. A hosted page is painted only after its first load commits: WebKit releases the next frame of a composited page when the last one was painted, but painting a page that has nothing to show yet blocks the main loop for up to half a second. With no window open, a host is an undecorated window that is never shown and is laid out by hand, so its pages report `hidden` and are throttled until a window docks it again. With `ORBWEAVE_HEADLESS=1` (Xvfb, a headless Wayland compositor, CI) hosts are mapped windows of their own. Element fullscreen fills the window with the page and fullscreens the window; pages in hosts cannot go fullscreen. GTK 4 has no public way to synthesize input events, so native input is dispatched as DOM events from the agent world (`isTrusted` is false) and clipboard and undo shortcuts run WebKit editing commands. `OpenUrls` carries the launch arguments when every one is an http, https or file URL or an existing path. The response of the main document is read in `decide-policy`. HTTPS upgrades on Linux and Windows share one decision module, `crates/platform/src/https_upgrade.rs`, and the engine's own upgrades are turned off on Windows; debug builds read `ORBWEAVE_TEST_NETWORK` to put a test proxy behind it. Memory and CPU of a page come from `/proc`: a web process extension of a few kilobytes, built by `crates/platform/build.rs` and written to `<data_dir>/web-process`, answers with a process handle (pidfd) of its own process, so no process is ever guessed. Text in PDF files is read with poppler when it is installed, else with the reader in `crates/platform/src/pdf_text`, which reads form fields and notes, opens files encrypted with an empty password using the system's cryptography, and refuses files that need a password. `watch_memory_pressure` sets triggers on `/proc/pressure/memory`, with `GMemoryMonitor` as the fallback, and reports `BrowseEvent::MemoryPressure`. `end_page_process` ends the page process of a tab that goes to sleep, which WebKit would otherwise keep for five minutes, unless another tab uses it. The process of a hung page always ends. Dark mode follows the desktop portal's `color-scheme`, then GTK settings. Downloads go to the XDG download folder, and PDFs are written in an owner-only folder under the data dir. Print and file dialogs are GTK dialogs that never block the main loop; when the app is hidden or headless, printing and the inspector are refused with an error, choosing files, folders or a place to save is refused with an error, so a page's file input gets no files, and downloaded files are not opened in other apps. A page's rounded corners are a CSS class on its web view, from one style provider per display; pages in hosts and in element fullscreen stay square, and so do captures.

## Chrome UI protocol (`orbweave-ui`)

The chrome is one web view per window that covers the whole window. Page web views sit on top of it inside the content rectangle the chrome reports. The chrome never acts on its own: every user action is a registry command.

Chrome to core, through the chrome message channel (`window.webkit.messageHandlers.chrome.postMessage` on macOS, `window.chrome.webview.postMessage` on Windows, the equivalent handler on Linux, wrapped by `orbweave.send` in `ui.js`):

```json
{ "type": "invoke", "id": 7, "command": "tab.open", "args": { "url": "https://example.com" } }
{ "type": "layout", "content": { "x": 268, "y": 8, "width": 1164, "height": 884 }, "sidebar": true }
{ "type": "ready" }
```

Core to chrome, through `window.orbweave.receive(message)`:

```json
{ "type": "result", "id": 7, "ok": true, "value": { "tab_id": "t_ab12cd34" } }
{ "type": "state", "state": { "spaces": [], "active_space": "s_x", "favorites": [], "tabs": {}, "settings": {}, "agents": [] } }
{ "type": "patch", "changes": [{ "at": ["active_space"], "value": "s_y" }, { "at": ["favorites"], "from": 0, "cut": 1, "put": [] }] }
{ "type": "overlay", "kind": "palette", "query": "" }
{ "type": "toast", "message": "Copied URL" }
```

`state` is sent in full on `ready`. After that a `patch` carries only what changed, coalesced to one message per frame, and a view whose state is unchanged gets nothing. `at` is the path in the state. A change with `value` sets it, one with neither `value` nor `from` removes it, and `from`, `cut` and `put` replace part of a list. Tab entries carry `id, title, url, favicon, loading, progress, audible, muted, sleeping, owner, background, can_go_back, can_go_forward`.

Overlays (command bar, peek, find bar, permission prompts, agent approvals) are drawn by the chrome. When an overlay needs the full window, the core hides the page web views for that window while it is open.

## Agent engine (`orbweave-engine`)

`agent.js` is loaded into the agent world of a page by the first call that needs it, and right after a navigation when an agent called the page before. At document start every frame gets only `agent_start.js`, which keeps cookies from scripts in that world. The runtime defines one entry point:

```js
await __orbweave.run({ op: "snapshot", args: { interactive: true } })
```

which resolves to a JSON-serialisable result or throws `{ code, message }`. Rust calls it with `App::eval(.., World::Agent, ..)` using a body like `return JSON.stringify(await __orbweave.run(JSON.parse(req)))`. A small page-world shim captures console, network (fetch and XHR wrappers) and dialogs, and reports to the agent world through DOM events with a per-launch random name. It holds what happened before the runtime came, up to a fixed number of records, and hands it over once.

Operations (all take a JSON `args` object):

| Op | Purpose |
|---|---|
| `snapshot` | Accessibility-style outline, one line per node, stable refs `e1, e2, ...` (WeakMap backed), options: `interactive`, `selector`, `max_depth`, `viewport_only`, `diff_from` |
| `find` | Elements by role, name, text, label, placeholder, test id or CSS; returns refs |
| `click`, `dblclick`, `hover`, `focus` | By `ref` or `selector`, with actionability checks (attached, visible, stable, enabled, hit target) and scroll into view; returns the rect for native input when requested |
| `fill`, `type`, `clear`, `press`, `select`, `check`, `uncheck` | Form input that frameworks observe (native value setters, input and change events) |
| `scroll` | Element or page, by delta or into view |
| `upload` | Files given as `{ name, mime, base64 }` through `DataTransfer` |
| `drag` | From one ref to another with pointer and drag events |
| `wait` | For selector, text, URL pattern, load state or network idle, with timeout |
| `extract` | `text`, `markdown`, `links`, `tables`, `forms`, `meta`, or a field map of selectors |
| `eval` | Run a function body with arguments, awaited |
| `rect` | Bounding rects for refs, in CSS pixels, plus device pixel ratio and scroll offsets |
| `console`, `network` | Read and clear the captured logs |
| `dialogs` | Policy for alert, confirm, prompt and beforeunload |
| `forms` | Describe forms and fields for smart fill |
| `highlight` | Draw the agent cursor and an outline on a ref, for recordings and the activity indicator |

## Command registry (`orbweave-registry`)

A command is data plus a handler. The registry crate holds the data model and everything generated from it; handlers live in the `orbweave` crate.

```rust
pub struct CommandSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub when_to_use: &'static str,
    pub group: &'static str,
    pub cli: &'static [&'static str],
    pub positionals: &'static [&'static str],
    pub params: Vec<Field>,
    pub output: Shape,
    pub permission: Permission,
    pub effects: Effects,
    pub surfaces: Surfaces,
    pub shortcut: Option<&'static str>,
    pub examples: &'static [Example],
}
```

- `Shape` and `Field` describe parameters and outputs and produce JSON Schema 2020-12.
- `validate(shape, value)` checks arguments before any handler runs.
- `cli::parse(registry, argv)` turns command-line words into `(id, args)` and produces help and completions.
- `mcp::tools(registry)` produces MCP tool definitions; tool names are ids with dots replaced by underscores.
- Ids are one or more dotted lowercase words (`read`, `tab.open`). Parameter names are lowerCamelCase (`waitUntil`) and become kebab-case CLI flags (`--wait-until`).
- `docs::skill(registry)` produces `SKILL.md` and the reference pages.
- `parity::check(registry)` fails when a command lacks a CLI path, a tool name, a summary, a `when_to_use` line, or an example, or when names collide.
- `Permission` is `Read`, `Interact`, `Navigate`, `Manage`, `Sensitive` or `Admin`. Spaces set which classes agents may use; `Sensitive` may require approval.

## Networking (`orbweave-net`)

- `http::Server` on `std::net::TcpListener`: elastic thread pool, keep-alive, chunked bodies, limits on header and body size, a time limit on request heads, eviction of the oldest idle connection when all workers are busy, `Host` and `Origin` checks, bearer token auth, SSE, WebSocket upgrade.
- `jsonrpc`: message types, batching rejected, error codes.
- `mcp::Server`: dual era. Modern `2026-07-28` (stateless, `server/discover`, `_meta` versioning, `resultType`, `subscriptions/listen`) and legacy `2025-11-25`, `2025-06-18`, `2025-03-26` through `initialize`. It is generic over a `ToolProvider` trait so it does not depend on the registry crate.
- `ipc`: Unix domain socket or named pipe listener and client, newline-delimited JSON-RPC, used by the CLI and the MCP bridge.
- `endpoint`: writing and reading `endpoint.json` and the token, stale detection by PID.

## Backup (`orbweave-backup`)

- **Bundle format.** An in-house container: a header, a JSON manifest, and named entries, compressed with the OS compressor and sealed with OS encryption when it holds sessions (Apple Encrypted Archive on macOS, CNG AES-GCM on Windows, libgcrypt AES-GCM on Linux).
- **Contents.** Settings, spaces and layout, history, permissions, and per-Space cookies exported through the platform API. Optionally, a Space's website data folder copied while it is closed, minus caches.
- **Targets.** A folder; iCloud Drive (`~/Library/Mobile Documents/com~apple~CloudDocs/orbweave` on macOS, the iCloud Drive folder on Windows); OneDrive, Dropbox, Google Drive and Box detected from their standard paths; a private GitHub repository through `gh` (`gh api`: one release per encrypted bundle, and one sync release with one encrypted settings file per machine).
- **Schedules.** Five-field cron expressions parsed here. Runs inside the browser and installs an OS job (launchd, systemd timer or cron, Task Scheduler) that calls `orbweave backup run`. A run is due when its time passed since the last run, so one missed by sleep or a restart is made up once. A failed run is tried again after an hour, and one lock keeps two runs apart.
- **Settings sync.** `orbweave-core::sync` merges one file per machine, key by key, by hybrid logical clock. Each file also lists how far that machine has heard every other one, so a machine that returns after the 90 days a delete is remembered still learns what is gone. Conflict copies are read as more files of the same machine.
- **Import.** Bookmarks and history from Chrome, Edge, Brave, Firefox and Safari, and spaces and pinned tabs from Arc's sidebar file.
