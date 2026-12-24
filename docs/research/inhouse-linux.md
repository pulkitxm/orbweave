# Linux platform layer: in-house design on WebKitGTK

Status: research, December 2026. Scope: the Linux backend of the agent-first browser under the near-zero dependency policy (OS binding crates plus serde/serde_json only). Everything not marked "verified" was not compiled or run on Linux during this research; items marked **[uncertain]** need a spike before they are relied on.

Verification basis:

- Verified by reading crate sources fetched into the local cargo registry: `webkit6 0.6.1` / `webkit6-sys 0.6.0` (WebKitGTK 6.0 API, feature gates up to `v2_52`), `webkit2gtk 3.1.0` / `webkit2gtk-sys 3.1.0` (WebKitGTK 4.1 API, safe crate gates up to `v2_40`, sys crate up to `v2_52`), `gtk4 0.11.5`, `gdk4 0.11.5`, `gtk 0.19.0` (GTK3), `glib 0.22.11`, `gio 0.22.11`, `soup3 0.9.0`, `gstreamer 0.25.4`, `libc 0.2.192`, plus `wry 0.58.2` and `tao 0.38.0` Linux code as reference.
- From the WebKitGTK, GTK, GLib and kernel documentation, not re-fetched: marked where confidence is lower.

---

## 1. Decisions (summary)

| Topic | Decision |
|---|---|
| Toolkit / engine | **GTK4 + WebKitGTK 6.0** (`webkitgtk-6.0`, crate `webkit6`). GTK3 + WebKitGTK 4.1 is the documented fallback if the hidden-host spike (section 5) fails. |
| Runtime floor | WebKitGTK **2.44**, GTK **4.12**, GLib **2.76**, libsoup **3.x**. That means Ubuntu 24.04+, Debian 13+, Fedora 40+, Arch, openSUSE Tumbleweed, GNOME Flatpak runtime 46+. Debian 12 (GTK 4.8) is out unless installed via Flatpak. **[uncertain: exact distro package versions, check before release]** |
| Newer APIs | Call symbols newer than the floor (`webkit_web_view_get_theme_color` 2.50, immersive mode 2.52) through `dlsym` at runtime, not through crate feature gates, so the floor does not move. |
| Binding crates | `webkit6`, `gtk4`, `gdk4`, `gio`, `glib`, `javascriptcore6`, `soup3` (safe crates, about 55 transitive crates incl. `futures-*`, `syn`, `smallvec`) **or** the `-sys` crates only (about 26 crates incl. build-time `system-deps`/`pkg-config`/`toml`). Recommendation: safe crates for velocity; the policy question is the transitive `futures-*`/`syn` set (section 2.3). |
| Not used | `libadwaita` (GNOME-only look, extra policy surface), `gstreamer-rs` (replace with ~15 hand-written `dlopen` symbols), `libsecret` crate (use D-Bus directly through `gio`). |
| Spaces / profiles | One `WebKitNetworkSession` per space (`webkit_network_session_new(data_dir, cache_dir)`), `webkit_network_session_new_ephemeral()` for private spaces. One shared `WebKitWebContext`. |
| Agent background tabs | Same `WebKitNetworkSession` as the user's space (live shared cookies, storage, service workers). Hosted in a hidden host that is not the visible window (section 5). |
| Main loop | `GtkApplication` + default `glib::MainContext`. Async via `MainContext::spawn_local` and the `*_future` variants of GIO/WebKit calls. Cross-thread: `MainContext::default().invoke(f)`. `glib::MainContext::channel` no longer exists in glib-rs 0.22 (verified: not present). |
| Control plane | Unix socket via `gio::SocketService` + `gio::UnixSocketAddress` (JSON lines, same protocol as other OSes). Optional MCP Streamable HTTP via `soup::Server` (libsoup3, already a WebKit dependency) on loopback. |
| Screenshots | `webkit_web_view_get_snapshot` -> `GdkTexture` -> `gdk_texture_save_to_png_bytes` (GTK 4.6) or `GdkTextureDownloader` (GTK 4.10) for raw BGRA. |
| Recording | Snapshot pump -> GStreamer `appsrc` (libgstapp, part of gst-plugins-base which WebKitGTK requires) -> encoder probed at runtime (`vah264enc`, `openh264enc`, `x264enc`, `vp8enc`, fallback `jpegenc` + `avimux`). |
| Randomness | `getrandom(2)` via `libc::getrandom` (kernel 3.17+, glibc 2.25+). Never `g_random_*` or `g_uuid_string_random` (not cryptographic per GLib docs). |
| AEAD | Primary: libgcrypt via `dlopen("libgcrypt.so.20")` (AES-256-GCM). Secondary: kernel AF_ALG `gcm(aes)`. **[uncertain: libgcrypt being a hard WebKitGTK dependency on every distro; verify with `ldd`]** |
| Key storage | Secret Service D-Bus API via `gio::DBusConnection` (`org.freedesktop.secrets`), Flatpak: `org.freedesktop.portal.Secret`. |
| Hash / HMAC / compression / base64 | `GChecksum`, `GHmac` (`g_compute_hmac_for_data`), `GZlibCompressor`/`GZlibDecompressor`, `g_base64_encode`. |
| Default browser | `.desktop` file in `$XDG_DATA_HOME/applications/<app-id>.desktop` + `g_app_info_set_as_default_for_type` for `x-scheme-handler/http`, `x-scheme-handler/https`, `text/html`; `xdg-settings` as a fallback. |
| Headless / CI | GTK4 on a headless Wayland compositor (`weston --backend=headless`, or wlroots `WLR_BACKENDS=headless`, or `mutter --headless`), or Xvfb with `GDK_BACKEND=x11`. WPE WebKit is the right tool for display-less server agents but cannot share a live data store with a running GTK instance. |

---

## 2. GTK3 + WebKitGTK 4.1 vs GTK4 + WebKitGTK 6.0

### 2.1 API differences that matter to us

| Area | WebKitGTK 4.1 (GTK3, libsoup3) | WebKitGTK 6.0 (GTK4, libsoup3) |
|---|---|---|
| pkg-config | `webkit2gtk-4.1`, `javascriptcoregtk-4.1` | `webkitgtk-6.0`, `javascriptcoregtk-6.0` |
| First release | 2.32 (4.1 = 4.0 API on libsoup3) | 2.40 (March 2023) |
| Data store | `WebKitWebsiteDataManager` is a construct-only property of `WebKitWebContext`. One context per profile: `webkit_web_context_new_with_website_data_manager` (2.10). | `WebKitNetworkSession` is a construct property of each `WebKitWebView` (`"network-session"`). Many sessions share one context. |
| Ephemeral | `webkit_web_context_new_ephemeral()` / `webkit_website_data_manager_new_ephemeral()` (2.16) | `webkit_network_session_new_ephemeral()` |
| JS eval | `webkit_web_view_evaluate_javascript` (2.40), older `run_javascript` (deprecated) | `webkit_web_view_evaluate_javascript` |
| Async function call (awaits promises) | `webkit_web_view_call_async_javascript_function` (2.40) | same, always present |
| Message handler with reply | `webkit_user_content_manager_register_script_message_handler_with_reply` (2.40) | same; plain `register_script_message_handler(manager, name, world_name)` takes the world directly (verified in `webkit6-sys`) |
| Snapshot result | `cairo_surface_t*` | `GdkTexture*` |
| Hardware acceleration policy | `ON_DEMAND`, `ALWAYS`, `NEVER` (verified enum values 0/1/2) | `ALWAYS`, `NEVER` only (verified 0/1) |
| Offscreen hosting | `GtkOffscreenWindow` exists (verified `gtk-0.19.0/src/auto/offscreen_window.rs`) | No offscreen window in GTK4 |
| Synthetic input | `gdk_event_new` + `gtk_main_do_event` / `gtk_widget_event` produce real GDK events, so the page sees `isTrusted == true` | GDK4 events are read-only; no public constructor. No trusted input injection outside WebKit automation (section 7.3) |
| Toplevel suspended state | n/a | `GDK_TOPLEVEL_STATE_SUSPENDED` (GTK 4.12, verified constant 65536); WebKit uses it to mark pages hidden **[uncertain: exact WebKit version]** |
| Cookie bulk APIs | `get_all_cookies`, `replace_cookies` (2.42) | same (2.42) |
| Theme color | `webkit_web_view_get_theme_color` (2.50) | same (2.50) |
| Rust bindings | `webkit2gtk 3.x` (tauri-apps), on `gtk 0.19` from gtk3-rs. gtk3-rs was declared unmaintained in 2024 (RustSec advisories), yet `gtk 0.19.0` (edition 2024, MSRV 1.92) is published. **[uncertain: who maintains it now]** | `webkit6 0.6.x` (gitlab.gnome.org/World/Rust/webkit6-rs), `gtk4 0.11.x` (gtk-rs, actively maintained) |

### 2.2 Why GTK4 + 6.0, and what it costs

For GTK4 / 6.0:

1. Per-view `NetworkSession` maps directly to our "space" model. Agent tabs bind to the user's session object with no extra process pool.
2. It is the upstream direction. The GTK3 port is in maintenance and the 4.0 (libsoup2) API is already gone. Building a new browser in 2026 on GTK3 means a forced port later. **[uncertain: published GTK3 removal date; check webkitgtk.org release notes]**
3. Flatpak: the GNOME runtime ships WebKitGTK 6.0. This is the cleanest distribution route and avoids building WebKit. **[uncertain: whether 4.1 is still in the GNOME runtime]**
4. GTK4 rendering on Wayland (DMA-BUF path, fractional scaling, GSK) is where WebKitGTK performance work lands.
5. gtk4-rs is maintained; GTK3 bindings are on borrowed time.

Costs, all of which hit agent features:

1. No `GtkOffscreenWindow`. Background tabs need another hidden host (section 5).
2. No trusted synthetic input. Agent clicks are JS events (`isTrusted == false`) unless the WebKit automation path works (section 7.3).
3. A minimized or fully occluded main window can make WebKit pages hidden via `GDK_TOPLEVEL_STATE_SUSPENDED`. Hidden pages get throttled timers and paused `requestAnimationFrame`.

Kill criteria for switching to GTK3 + 4.1: if after the section 5 spike none of hosts H1 or H2 gives (a) non-zero layout size, (b) working `get_snapshot`, (c) working navigation and JS for unmapped or occluded views, **and** trusted input turns out to be a product requirement, ship Linux v1 on GTK3 + 4.1 behind the same platform trait. The trait boundary (section 13) keeps that a single-module swap. GTK3 and GTK4 cannot be mixed in one process.

### 2.3 Dependency footprint (verified with `cargo tree` for `x86_64-unknown-linux-gnu`)

- `webkit6` safe crate, normal deps: about 55 crates, among them `futures-channel/core/executor/io/macro/task/util`, `pin-project-lite`, `slab`, `smallvec`, `syn`, `quote`, `proc-macro2`, `proc-macro-crate`, `toml_edit`, `winnow`, `indexmap`, `hashbrown`, `field-offset`, `memoffset`, `bitflags`, plus all gtk-rs crates (`glib`, `gio`, `gdk4`, `gsk4`, `gtk4`, `pango`, `cairo-rs`, `gdk-pixbuf`, `graphene-rs`, `javascriptcore6`, `soup3`).
- `webkit6-sys` alone (normal + build): about 26 crates. Build-only: `system-deps`, `pkg-config`, `toml`, `cfg-expr`, `target-lexicon`, `version-compare`, `heck`, `serde_spanned`. Runtime: the `*-sys` crates, `libc`, `smallvec`.

Recommendation: accept the safe gtk-rs crates as "safe binding crates". The `futures-*` crates are what make `glib::MainContext::spawn_local` work as our only async executor, which is exactly what replaces tokio. If the policy owner rejects them, use `-sys` crates plus a ~1500-line in-house wrapper over the ~120 functions we call. That is feasible but slows the first milestone.

`libc` is needed directly (AF_ALG, `getrandom`, `dlopen`). It is already a transitive dependency of every `-sys` crate; treat it as an allowed OS binding crate.

---

## 3. Window, chrome and webview stacking (GTK4)

### 3.1 Window and client-side decorations

- `gtk::Application::builder().application_id("<app-id>").flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE)`. The application id must equal the `.desktop` basename so Wayland compositors match icons and windows.
- `gtk::ApplicationWindow` + `gtk::HeaderBar` set with `window.set_titlebar(Some(&header))`. On GNOME Wayland this is CSD (mutter offers no server-side decorations). KDE and wlroots honour CSD as well. With a titlebar widget set, GTK4 always draws CSD.
- Tab strip inside the headerbar: `header.set_title_widget(Some(&tab_strip))`, `header.pack_start(&nav_buttons)`, `header.pack_end(&menu_button)`. For a fully custom chrome (tabs above the URL bar, Vercel-style dark UI), use an empty `gtk::HeaderBar` replaced by a custom `gtk::Box` inside `gtk::WindowHandle` (drag area) plus `gtk::WindowControls::new(gtk::PackType::End)` for minimize, maximize and close. Respect `gtk::Settings::gtk_decoration_layout()`.
- Dark theme: `gtk::Settings::default().set_gtk_application_prefer_dark_theme(true)` plus an app CSS provider (`gtk::CssProvider::load_from_string`, GTK 4.12) applied with `gtk::style_context_add_provider_for_display`. Web content follows `prefers-color-scheme` from the GTK setting. **[uncertain: whether WebKitGTK 6.0 maps the GTK dark preference to `prefers-color-scheme` automatically; if not, set it per view via `WebKitSettings` feature toggles]**
- Wayland limits to design around: no programmatic window positioning (`gtk_window_move` is gone in GTK4), no always-on-top, no offscreen placement, no global input grabs.

### 3.2 Stacking several webviews

Unlike WKWebView in NSView or WebView2 HWND children, a `WebKitWebView` in GTK4 is an ordinary widget. GTK composites it as a texture, so overlap, z-order, rounded clipping and popovers over web content just work.

Layout used for the visible window:

```
gtk::ApplicationWindow
└── gtk::Overlay (root)
    ├── child: gtk::Box (vertical)
    │   ├── chrome (tab strip, omnibox)
    │   └── gtk::Overlay "content"
    │       ├── child: gtk::Fixed "tab_layer"   (all visible-window webviews, positioned by our layout engine)
    │       └── overlay: find bar, download shelf, agent cursor overlay, permission prompts
    └── overlay: omnibox dropdown, toasts
```

- Positioning: `tab_layer.put(&view, x, y)`, `tab_layer.move_(&view, x, y)`, `view.set_size_request(w, h)`, `tab_layer.remove(&view)`. Same pattern wry uses for child webviews (verified: `wry-0.58.2/src/webkitgtk/mod.rs`, `add_to_container`: `set_size_request` + `fixed.put`).
- Split view: either put two views in `tab_layer` at computed rects or use `gtk::Paned`.
- Inactive tabs in the visible window: `view.set_visible(false)` (unmapped, so the page becomes hidden). Do not leave them stacked under the active tab in the visible window, since that costs GPU for nothing.
- Clipping: `tab_layer.set_overflow(gtk::Overflow::Hidden)`; rounded corners via CSS on a wrapper.
- Agent cursor overlay: a `gtk::DrawingArea` overlay (`set_can_target(false)` so it never eats input) that draws the agent's pointer and click ripples when an agent drives a visible tab.

### 3.3 Capturing the whole window (chrome included)

`gtk::WidgetPaintable::new(Some(&window))` -> `paintable.snapshot(&snapshot, w, h)` -> `snapshot.to_node()` -> `window.renderer().render_texture(&node, None)` (`gsk_renderer_render_texture`, verified in `gsk4-sys`). This is in-process and needs no portal; use it for "record what the user sees". The ScreenCast portal (`org.freedesktop.portal.ScreenCast` + PipeWire) is only needed to capture other apps.

---

## 4. Main loop and the command queue

- One thread owns GTK, WebKit and all GObjects (the thread that runs `app.run()`). Every WebKit call must happen there.
- In-thread async: `glib::MainContext::default().spawn_local(async move { ... })`. The safe crates expose futures for every async WebKit call: `evaluate_javascript_future`, `call_async_javascript_function_future`, `snapshot_future`, `save_future`, `can_execute_editing_command_future`, `send_message_to_page_future` (verified in `webkit6/src/auto/web_view.rs`). Timers: `glib::timeout_future(Duration)`, `glib::timeout_add_local`. Cancellation: `gio::Cancellable`.
- Cross-thread (rare; e.g. a blocking file hash on a `std::thread`): `glib::MainContext::default().invoke(move || ...)` (closure must be `Send + 'static`) or `glib::idle_add_once` (verified both in glib 0.22). `glib::MainContext::channel` was removed in glib-rs 0.19 (verified absent in 0.22); do not plan around it.
- Command registry wiring: commands are plain Rust values `Command { id, args: serde_json::Value }` dispatched by `registry.dispatch(cmd) -> impl Future<Output = Result<serde_json::Value>>`. Three producers, all on the main loop:
  1. UI actions: each command also registers a `gio::SimpleAction` named `app.<command-id>` with a string parameter (JSON). `gtk::Application::set_accels_for_action` binds shortcuts and menus to the same entries. Bonus: GApplication exports actions on D-Bus (`org.gtk.Actions`), so `gapplication action <app-id> <command-id> "'<json>'"` works without our CLI.
  2. CLI and MCP: `gio::SocketService` listening on `gio::UnixSocketAddress` at `$XDG_RUNTIME_DIR/<app-id>/control.sock` (directory mode 0700). `connect_incoming` gives a `gio::SocketConnection`; read JSON lines with `gio::DataInputStream::read_line_future`. Authenticate the peer with `SO_PEERCRED` (`gio::Socket::credentials()` -> uid must equal ours).
  3. Single-instance forwarding: a second launch (`<binary> https://x`) is forwarded by GApplication over D-Bus to the primary instance's `open` / `command-line` handlers. Map those into the registry too.
- MCP transport: stdio MCP is served by the CLI binary (`<binary> mcp`) proxying JSON-RPC to the control socket. If Streamable HTTP is wanted, `soup::Server` (`soup_server_add_handler`, `soup_server_listen_local(port, SOUP_SERVER_LISTEN_IPV4_ONLY)`, server-sent events by keeping `SoupServerMessage` open via `soup_server_message_pause`/`unpause` and chunked writes; WebSockets via `soup_server_add_websocket_handler`) replaces hyper/axum. libsoup3 is a hard dependency of WebKitGTK 6.0, so it costs nothing at runtime.
- Headless mode with no session bus: start `GApplication` with `gio::ApplicationFlags::NON_UNIQUE`, or run under `dbus-run-session`.

---

## 5. Hidden host for agent background tabs (the critical spike)

Requirements: shares the user's live data store, never shows anything or steals focus in the visible window, supports screenshots, many tabs at once, keeps working while the main window is minimized.

### 5.1 What WebKit needs from a host

- A **size**. The web process lays out to the size the view was allocated. A view that was never allocated lays out at 0x0.
- **Visibility.** WebKitWebViewBase reports `IsVisible` / `IsInWindow` activity state from widget mapping and, on GTK 4.12+, from the toplevel `SUSPENDED` state. Hidden pages still navigate and run JS, but `document.visibilityState == "hidden"`, `requestAnimationFrame` stops, DOM timers get throttled, and no new composited frames are produced. **[uncertain: exact throttling thresholds in 2.4x/2.5x]**
- **Snapshots.** `webkit_web_view_get_snapshot` asks the web process to paint the page into a bitmap (WebPage::takeSnapshot path) instead of reading back the GTK frame. It should work for hidden pages, but GPU-composited content (WebGL, hardware video, some canvas) may be missing from software-painted snapshots. **[uncertain: verify on 2.46+ with Skia]**

### 5.2 Candidate hosts, in spike order

| Id | Host | Visible state | Works while main window minimized | Wayland | Cost | Status |
|---|---|---|---|---|---|---|
| H1 | **Unmapped views, manual allocation.** Views are children of a never-presented `gtk::Window` (or parentless); we call `view.allocate(w, h, -1, None)` (`gtk_widget_allocate`) ourselves, ticked by a timer. | hidden | yes | yes | lowest | **[uncertain]** whether GTK4 honours allocation on unmapped widgets and whether WebKit forwards it to the drawing area while unmapped. |
| H2 | **Occluded stage in the main window.** A `gtk::Fixed` "agent_stage" is the *bottom* child of the root `gtk::Overlay`, fully covered by the opaque UI layer. Views are mapped and allocated at the agent's viewport (e.g. 1280x800, independent of window size, clipped by `Overflow::Hidden`). | visible (full rendering, rAF runs) | **no**: suspended toplevel makes pages hidden, so it falls back to H1 behaviour | yes | GPU and compositing per frame for every agent tab | **[uncertain]** whether GSK culls fully covered nodes and whether WebKit then stalls waiting for frame acknowledgement. |
| H3 | **Second toplevel "agent host" window.** | visible | yes | **no**: a mapped toplevel is visible to the user on Wayland and cannot be moved offscreen; X11 only via raw Xlib move offscreen | medium | Reject for Wayland. |
| H4 | **Separate process on a private headless compositor** (weston headless or Xvfb) with its own WebKit instance. | visible | yes | n/a | one extra WebKit network process | Cannot share a *live* data store: two network processes on one data directory do not see each other's cookie changes, and concurrent SQLite writers risk corruption. Only for ephemeral agent spaces or copied-cookie sessions. |
| G3 | **GTK3 fallback: `gtk::OffscreenWindow`** holding a `gtk::Fixed` with views; `show_all()`. | visible (offscreen windows count as mapped) | yes | yes (no compositor surface involved) | low; set `WEBKIT_HARDWARE_ACCELERATION_POLICY_NEVER` on these views to stay on the CPU path | Widely used pattern for headless screenshots with WebKitGTK 4.x. **[uncertain on 2.44+ DMA-BUF renderer]** Also gives trusted synthetic input. |

Planned behaviour on GTK4 if the spike passes: **H1 by default** (agents run hidden, cheap, unaffected by the main window), with an opt-in per agent tab "foreground-fidelity" mode that moves the view into **H2** while the main window is visible (for sites that depend on rAF or visibility). Moving a view between hosts is `parent.remove(&view)` + `new_parent.put(&view, ..)`, which keeps the web process and page state (GTK4 reparenting keeps the GObject; WebKit sees unmap and map). **[uncertain: whether reparenting triggers a web process relaunch; it should not]**

Mitigations for hidden-state throttling (H1):

- Enumerate `webkit_settings_get_all_features()` (2.42) at startup and log identifiers. If internal features such as hidden-page timer throttling or page-visibility process suppression are exposed, disable them on agent views with `webkit_settings_set_feature_enabled`. **[uncertain: these identifiers may not be in the exposed list]**
- For screenshots that need fresh rendering, briefly promote to H2 (when available), wait for two `GdkFrameClock` ticks, snapshot, demote.

Spike pass/fail (half a day each, Ubuntu 24.04 GNOME Wayland + Fedora KDE Wayland + Xorg):

1. H1: load a 1280x800 layout test page in an unmapped view, `evaluate_javascript("[innerWidth, innerHeight, document.visibilityState]")` returns `[1280, 800, "hidden"]`; `get_snapshot(VISIBLE)` returns a 1280x800 texture with correct pixels; navigation, cookies and login survive; 20 such views run concurrently.
2. H2: same page under an opaque overlay returns `"visible"`, rAF ticks at ~60 Hz, a CSS animation advances between two snapshots, and the user sees nothing.
3. Both: WebGL and `<video>` pages appear in snapshots, or are documented as not.
4. G3 (only if 1 and 2 fail): repeat on GTK3 + 4.1 with `OffscreenWindow`.

---

## 6. Spaces, sessions and data stores

### 6.1 Objects (GTK4 / 6.0)

```rust
let ctx = webkit6::WebContext::default().unwrap();
ctx.set_cache_model(webkit6::CacheModel::WebBrowser);

let space_session = webkit6::NetworkSession::new(
    Some(&format!("{data_home}/<app-id>/spaces/{space_id}")),
    Some(&format!("{cache_home}/<app-id>/spaces/{space_id}")),
);
let private_session = webkit6::NetworkSession::new_ephemeral();

let view = webkit6::WebView::builder()
    .network_session(&space_session)
    .user_content_manager(&webkit6::UserContentManager::new())
    .settings(&tab_settings)
    .build();
```

- `WebKitNetworkSession` API (verified): `new`, `new_ephemeral`, `get_default`, `is_ephemeral`, `get_website_data_manager`, `get_cookie_manager`, `set_itp_enabled`, `set_persistent_credential_storage_enabled`, `set_proxy_settings`, `set_tls_errors_policy`, `allow_tls_certificate_for_host`, `download_uri`, `prefetch_dns`, `get_itp_summary`, signal `download-started`; static `set_memory_pressure_settings`.
- `WebKitWebsiteDataManager` (verified): `fetch`, `remove`, `clear` (with `WebKitWebsiteDataTypes` flags: cookies, disk cache, local storage, IndexedDB, service worker registrations, DOM cache, HSTS, ITP, etc.), `get_base_data_directory`, `get_base_cache_directory`, `set_favicons_enabled` / `get_favicon_database` (favicons are off by default in 6.0; turn them on per session).
- Agent tabs reuse the user's `NetworkSession` object, so they share cookies, storage, IndexedDB, service workers and HTTP cache live, through the same network process.
- One `UserContentManager` per view. Reason (verified): `script-message-received` delivers `(manager, JSCValue)` without the sending view, so per-view managers are the simplest way to know which tab spoke. Shared scripts are added to each manager at creation.
- `WebKitWebContext` stays shared and holds process-wide things: custom URI schemes (`webkit_web_context_register_uri_scheme`), `set_preferred_languages`, spell checking, `memory-pressure-settings` (construct-only), web process extension directory, automation.
- `window.open`: handle `create` (verified signature returns `Option<gtk::Widget>`); build the child with `.related_view(&opener)` (required so it shares the opener's process and session), show it after `ready-to-show`.

GTK3 / 4.1 equivalent: one `WebKitWebContext` per space built with `WebKitWebsiteDataManager::builder().base_data_directory(..).base_cache_directory(..)` (as wry does, verified in `wry-0.58.2/src/webkitgtk/web_context.rs`), `WebContext::new_ephemeral()` for private. URI schemes and extensions must be registered on every context.

### 6.2 Cookies

`webkit_network_session_get_cookie_manager` -> `webkit_cookie_manager_get_all_cookies` (2.42, returns `GList` of `SoupCookie`), `get_cookies(uri)`, `add_cookie(SoupCookie)`, `delete_cookie`, `replace_cookies` (2.42), `set_accept_policy` (`ALWAYS`, `NEVER`, `NO_THIRD_PARTY`), `set_persistent_storage(path, WEBKIT_COOKIE_PERSISTENT_STORAGE_SQLITE)`. A persistent `NetworkSession` already stores cookies in its data directory; call `set_persistent_storage` only to relocate. Cookie import and export for agent "copy session to ephemeral space" = `get_all_cookies` from one session and `replace_cookies` into another.

### 6.3 Sleeping tabs (session state)

- Save: `webkit_web_view_get_session_state(view)` -> `webkit_web_view_session_state_serialize(state)` -> `GBytes`; store base64 (`g_base64_encode`) in our JSON tab record with URL, title, favicon and the last snapshot PNG.
- Destroy: remove from parent and drop the last reference. Each view normally has its own web process, so memory comes back. `webkit_web_view_terminate_web_process` (2.34) exists but kills a process that related views may share.
- Restore: `webkit_web_view_session_state_new(bytes)` -> `webkit_web_view_restore_session_state(view, state)`. This only restores the back/forward list; then call `webkit_web_view_go_to_back_forward_list_item(view, webkit_back_forward_list_get_current_item(list))` to actually load. **[uncertain: whether scroll position and form state are restored; WebKit session state contains frame state, verify]**
- Triggers: idle time, memory pressure (`web-process-terminated` with `EXCEEDED_MEMORY_LIMIT`), tab count over budget.

### 6.4 Memory pressure

- Web processes: `WebKitMemoryPressureSettings` (2.34) passed as the `memory-pressure-settings` construct property of `WebKitWebContext` (verified builder method `memory_pressure_settings` in `webkit6`). Fields (verified): `set_memory_limit` (MB), `set_conservative_threshold` (fraction of limit), `set_strict_threshold`, `set_kill_threshold` (0 disables kill), `set_poll_interval` (seconds).
- Network process: static `webkit_network_session_set_memory_pressure_settings` before creating any session.
- Starting values: limit = min(2048, RAM/8) MB, conservative 0.33, strict 0.5, kill disabled; our own tab sleeper does the discarding. **[uncertain: tune with real measurements]**
- Crash and hang handling: `web-process-terminated` (reasons `CRASHED`, `EXCEEDED_MEMORY_LIMIT`, `TERMINATED_BY_API`), `is_web_process_responsive` + its `notify` (2.34).

---

## 7. Agent plumbing inside the page

### 7.1 Isolated worlds, user scripts, message handlers

- Agent runtime script: `webkit_user_script_new_for_world(source, WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES, WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START, "<agent-world>", NULL, NULL)` (2.22) added with `webkit_user_content_manager_add_script`. Runs in an isolated JS world: shares the DOM, not the page's globals, so pages cannot tamper with it or detect it through prototype changes.
- Page -> host RPC: `register_script_message_handler_with_reply(manager, "agent", "<agent-world>")`; script calls `await window.webkit.messageHandlers.agent.postMessage(obj)`; host handles `script-message-with-reply-received` (verified signature `Fn(&UserContentManager, &JSCValue, &ScriptMessageReply) -> bool`) and answers with `webkit_script_message_reply_return_value(reply, jsc_value)` or `return_error_message`. Return `true` from the handler to keep the reply alive for async answers.
- Fire-and-forget events (DOM mutations, console relay): plain `register_script_message_handler(manager, "events", "<agent-world>")` + `script-message-received`.
- Host -> page:
  - `webkit_web_view_evaluate_javascript(view, script, len, world_name, source_uri, cancellable, cb)` returns the completion value as `JSCValue`.
  - `webkit_web_view_call_async_javascript_function(view, body, len, arguments, world_name, source_uri, cancellable, cb)`: `body` is a function body; `arguments` is a `GVariant` of type `a{sv}` whose keys become local variables; if the body returns a Promise the callback fires on settle. This is the main agent call.
  - Result marshaling: `jsc_value_to_json(value, 0)` (JSC 2.28) -> `serde_json::from_str`. Arguments: build `a{sv}` with `glib::VariantDict`; pass complex data as one JSON string argument and `JSON.parse` it in the body to avoid GVariant type mapping.
- Main-world access (page globals, monkeypatching `console`, `fetch`) = `world_name = None`. Keep it to the minimum, since the page can observe it.
- Content blocking: `WebKitUserContentFilterStore` (compile Safari content-blocker JSON) + `webkit_user_content_manager_add_filter`.

```rust
let args = glib::VariantDict::new(None);
args.insert("args", payload_json.as_str());
let value = view
    .call_async_javascript_function_future(
        "const a = JSON.parse(args); return await window.__agent.run(a);",
        Some(&args.end()),
        Some("<agent-world>"),
        None,
    )
    .await?;
let json = value.to_json(0).map(|s| s.to_string()).unwrap_or_default();
let result: serde_json::Value = serde_json::from_str(&json)?;
```

Verified: `call_async_javascript_function_future(&self, body: &str, arguments: Option<&glib::Variant>, world_name: Option<&str>, source_uri: Option<&str>)` resolves to `Result<javascriptcore::Value, glib::Error>`; `javascriptcore6::Value::to_json(&self, indent: u32) -> Option<glib::GString>`.

### 7.2 Navigation, dialogs, files, auth: everything an agent must answer itself

| Need | API (6.0) |
|---|---|
| Navigation events | `load-changed` (`STARTED`, `REDIRECTED`, `COMMITTED`, `FINISHED`), `load-failed`, `load-failed-with-tls-errors`, `notify::estimated-load-progress`, `notify::uri`, `notify::title`, `notify::favicon` |
| Policy | `decide-policy` with `WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION`, `NEW_WINDOW_ACTION`, `RESPONSE`; `webkit_policy_decision_use/ignore/download`; `webkit_navigation_policy_decision_get_navigation_action` -> `webkit_navigation_action_get_request`, `is_user_gesture`, `get_mouse_button`, `get_modifiers`; `webkit_response_policy_decision_is_mime_type_supported` |
| JS dialogs | `script-dialog` (verified) -> `webkit_script_dialog_get_dialog_type` (`ALERT`, `CONFIRM`, `PROMPT`, `BEFORE_UNLOAD_CONFIRM`), `confirm_set_confirmed`, `prompt_set_text`, `webkit_script_dialog_ref` + `webkit_script_dialog_close` (2.24) to answer asynchronously. Background tabs must return `true` and queue the dialog to the agent; never show UI. |
| File uploads | `run-file-chooser` (verified) -> `webkit_file_chooser_request_select_files(request, paths)` or `cancel`. Agents can upload files without any picker. |
| HTTP auth | `authenticate` -> `webkit_authentication_request_authenticate(request, webkit_credential_new(user, pass, persistence))` |
| Network observation | `resource-load-started` -> `WebKitWebResource` (`get_uri`, `get_response`, signals `finished`, `failed`, `sent-request`), `webkit_web_resource_get_data` for bodies. No request rewriting from the UI process; that needs a web process extension (`.so` loaded via `webkit_web_context_set_web_process_extensions_directory`), out of scope for v1. |
| Find in page | `webkit_web_view_get_find_controller` -> `webkit_find_controller_search(fc, text, options, max_match_count)` (verified signature; options `WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE | WRAP_AROUND | AT_WORD_STARTS`), `search_next`, `search_previous`, `search_finish`, `count_matches`; signals `found-text(match_count)`, `failed-to-find-text`, `counted-matches` |
| Downloads | `NetworkSession::download-started` (verified) and `webkit_web_view_download_uri`; on `WebKitDownload`: `decide-destination(suggested_filename) -> bool` (call `set_destination(path)`; 6.0 takes a path, 4.1 a URI), `created-destination`, `received-data`, `finished`, `failed`, `get_estimated_progress`, `get_received_data_length`, `cancel`, `set_allow_overwrite` |
| Permissions | `permission-request` (verified) with subclasses `WebKitGeolocationPermissionRequest`, `WebKitNotificationPermissionRequest`, `WebKitUserMediaPermissionRequest` (`webkit_user_media_permission_is_for_audio_device`, `_video_device`, `_display_device`), `WebKitDeviceInfoPermissionRequest`, `WebKitPointerLockPermissionRequest`, `WebKitMediaKeySystemPermissionRequest`, `WebKitWebsiteDataAccessPermissionRequest`, `WebKitClipboardPermissionRequest` (2.42), `WebKitXRPermissionRequest` (newer); answer with `webkit_permission_request_allow` / `deny`. `query-permission-state` (verified) -> `webkit_permission_state_query_get_name`, `get_security_origin`, `finish(GRANTED | DENIED | PROMPT)` backs `navigator.permissions.query`. Notifications: `show-notification` and `webkit_web_context_initialize_notification_permissions`. |
| Media | `webkit_web_view_is_playing_audio` + `notify::is-playing-audio`, `webkit_web_view_set_is_muted` / `get_is_muted` (2.30), `get_camera_capture_state`, `get_microphone_capture_state`, `get_display_capture_state` and setters (2.34) for tab indicators and agent kill switches. Autoplay: `WebKitWebsitePolicies` (`WEBKIT_AUTOPLAY_ALLOW`, `ALLOW_WITHOUT_SOUND`, `DENY`) via the `website-policies` construct property. |
| Print to PDF | `webkit_print_operation_new(view)`; `gtk::PrintSettings` with `set(GTK_PRINT_SETTINGS_PRINTER, "Print to File")`, `set(GTK_PRINT_SETTINGS_OUTPUT_FILE_FORMAT, "pdf")`, `set(GTK_PRINT_SETTINGS_OUTPUT_URI, "file:///abs/out.pdf")`; optional `gtk::PageSetup`; `webkit_print_operation_set_print_settings`; `webkit_print_operation_print` (no dialog); signals `finished`, `failed`. Requires GTK's "file" print backend module to be installed (normally part of the gtk4 package). **[uncertain: behaviour for hidden (H1) views; test]** |
| Save page | `webkit_web_view_save_to_file(view, gfile, WEBKIT_SAVE_MODE_MHTML, ...)` |
| Editing | `webkit_web_view_execute_editing_command(view, "Copy" / "Paste" / "SelectAll" / "Undo")`, `execute_editing_command_with_argument(view, "InsertText", text)` |
| Theme color | `webkit_web_view_get_theme_color` (2.50, via `dlsym` below the floor) |
| Inspector | `WebKitSettings::set_enable_developer_extras(true)`, `webkit_web_view_get_inspector` -> `webkit_web_inspector_show` |

### 7.3 Input for agents

1. Baseline (GTK4): DOM-level actions from the isolated world: `element.focus()`, `element.click()`, `dispatchEvent(new PointerEvent(..))`, value setting via the native setter + `InputEvent`. These have `isTrusted == false`; most sites accept them, some do not.
2. Text entry: `execute_editing_command_with_argument("InsertText", text)` goes through WebKit's editor as a user-agent edit. **[uncertain: whether resulting `beforeinput` / `input` events are trusted; test]**
3. Trusted input on GTK4 via WebKit's own automation (the WebDriver backend): `webkit_web_context_set_automation_allowed(ctx, TRUE)`, signal `automation-started` -> `WebKitAutomationSession` (`set_application_info`, signal `create-web-view`); views created there carry `is-controlled-by-automation = TRUE`; the client speaks WebKit's remote inspector protocol (enabled by the `WEBKIT_INSPECTOR_SERVER=127.0.0.1:<port>` environment variable at startup) and sends `Automation.performMouseInteraction` / `performKeyboardInteractions`, which WebKit turns into real platform events. All of this is WebKit API, not a third-party library, but it is a large in-house client. **[uncertain: whether automation views may use the user's `NetworkSession` instead of `webkit_web_context_get_network_session_for_automation`, which is ephemeral; if not, this path cannot share logins and is only good for ephemeral agent spaces]**
4. GTK3 fallback: `gdk::Event::new(gdk::EventType::ButtonPress)` with window = the view's `GdkWindow`, device from `gdk::Display::default_seat().pointer()`, coordinates, button, time; deliver with `gtk::main_do_event`. Keyboard: `GdkEventKey` with `keyval` and `hardware_keycode` from `gdk_keymap_get_entries_for_keyval`. Works inside `GtkOffscreenWindow`. **[uncertain: focus-dependent behaviour when the offscreen window is never "active"]**
5. Never: XTest, uinput, or the RemoteDesktop portal. They move the user's real pointer and keyboard and violate "never disturb the visible window".

---

## 8. Screenshots

```rust
let texture = view
    .snapshot_future(webkit6::SnapshotRegion::Visible, webkit6::SnapshotOptions::NONE)
    .await?;
let png: glib::Bytes = texture.save_to_png_bytes();
```

- Regions (verified constants): `WEBKIT_SNAPSHOT_REGION_VISIBLE = 0`, `WEBKIT_SNAPSHOT_REGION_FULL_DOCUMENT = 1`. Options: `NONE`, `INCLUDE_SELECTION_HIGHLIGHTING`, `TRANSPARENT_BACKGROUND`.
- Raw pixels: `gdk::TextureDownloader::new(&texture)` (GTK 4.10) + `set_format(gdk::MemoryFormat::R8g8b8a8)` + `download_bytes()`, or `texture.download(&mut buf, stride)` which gives `GDK_MEMORY_DEFAULT` (B8G8R8A8 premultiplied on little-endian).
- JPEG for cheap agent frames: wrap raw RGBA in `gdk_pixbuf::Pixbuf::from_bytes(.., Colorspace::Rgb, true, 8, w, h, stride)` -> `save_to_bufferv("jpeg", &[("quality", "70")])`. gdk-pixbuf's JPEG saver ships with gdk-pixbuf on all mainstream distros. WebP saving is not guaranteed.
- Element screenshots: get the rect with `call_async_javascript_function` (`getBoundingClientRect()` * `devicePixelRatio`), crop the texture via `gdk::Texture` + `gtk::Snapshot` clip, or crop raw bytes ourselves.
- Full-document snapshots of very long pages can exceed GPU texture limits; cap height (e.g. 16384 px) and tile by scrolling if needed.
- HiDPI: snapshots come back at device pixels (`view.scale_factor()`); report the scale with every image.
- GTK3 path: result is a `cairo::ImageSurface`; PNG via `surface.write_to_png(&mut writer)`.

---

## 9. Recording

### 9.1 Pipeline

GStreamer core and gst-plugins-base are hard runtime dependencies of WebKitGTK (media playback), so `libgstreamer-1.0.so.0` and `libgstapp-1.0.so.0` are present wherever WebKit is. Encoders are not guaranteed.

```
appsrc name=src is-live=true format=time do-timestamp=true
       caps=video/x-raw,format=BGRA,width=W,height=H,framerate=0/1
  ! videoconvert ! videorate ! video/x-raw,framerate=15/1
  ! <encoder> ! <muxer> ! filesink location=<path>
```

Encoder probe order (`gst_element_factory_find`), first hit wins:

| Encoder | Plugin set | Container | Notes |
|---|---|---|---|
| `vah264enc` | gst-plugins-bad `va` (GStreamer 1.22+) | `mp4mux` | VA-API hardware, Intel and AMD |
| `openh264enc` | gst-plugins-bad | `mp4mux` | Fedora ships it via the Cisco repo |
| `x264enc` | gst-plugins-ugly | `mp4mux` | often missing on Fedora |
| `vp8enc deadline=1 cpu-used=8` | gst-plugins-good (libvpx) | `webmmux` | most commonly installed alongside WebKit |
| `jpegenc` | gst-plugins-good | `avimux` | last resort, large files |

If none load (`gst_parse_launch` error), fall back to writing JPEG frames plus a JSON timing manifest; a later export step can encode elsewhere.

### 9.2 Frame source

- Background or any tab: a `glib::timeout_add_local` pump (66 ms for 15 fps) calls `snapshot_future(Visible)`, skips the tick if the previous snapshot is still pending, downloads BGRA, pushes to `appsrc`. Timestamps come from `do-timestamp=true` (running time at push), so no `GstBuffer` struct field access is needed. **[uncertain: achievable snapshot rate; budget 10 to 20 fps per tab at 1280x800, measure]** Hidden (H1) tabs produce static frames unless content changes through layout, since rAF-driven animation is paused.
- Visible window with chrome: `gtk::WidgetPaintable` + `gsk_renderer_render_texture` on each frame clock tick (`window.frame_clock().connect_after_paint`), downloaded and pushed the same way.
- Size changes: keep the caps fixed and scale with `videoscale` + `video/x-raw,width=W,height=H` after `videoconvert`, or restart the segment.
- Stop: `gst_app_src_end_of_stream`, wait for `GST_MESSAGE_EOS` on the bus (`gst_bus_timed_pop_filtered`), then `gst_element_set_state(pipeline, GST_STATE_NULL)`.
- Audio: WebKit offers no per-tab audio tap. Capturing our own process's output needs PipeWire (`pipewiresrc` targeting our stream node). **[uncertain; out of scope for v1]**

### 9.3 Binding strategy

`gstreamer-rs` is outside the stated policy. The surface we need is small, so bind it by hand and load it at runtime with `libc::dlopen("libgstreamer-1.0.so.0", RTLD_NOW)` / `dlsym`. That keeps recording optional and needs no `-dev` packages at build time:

`gst_init_check`, `gst_parse_launch`, `gst_bin_get_by_name`, `gst_element_set_state`, `gst_element_get_bus`, `gst_bus_timed_pop_filtered`, `gst_message_unref`, `gst_object_unref`, `gst_element_factory_find`, `gst_buffer_new_wrapped_full` (from `libgstreamer`), `gst_app_src_push_buffer`, `gst_app_src_end_of_stream` (from `libgstapp-1.0.so.0`). Errors: `gst_message_parse_error` + `g_error_free`.

---

## 10. Crypto, randomness, secrets, hashing, compression

Rule: no hand-rolled algorithms. Each primitive comes from the kernel or a system library already present because of WebKitGTK.

### 10.1 Randomness

`libc::getrandom(buf.as_mut_ptr().cast(), len, 0)`; loop on partial reads and `EINTR`. Syscall since Linux 3.17, glibc wrapper since 2.25 (verified present in `libc` for gnu and musl). Blocks only until the kernel pool is first initialised at boot. Use for keys, nonces, session tokens, control-socket auth tokens. Do **not** use `g_random_*` or `g_uuid_string_random`: GLib documents both as unsuitable for cryptographic use.

### 10.2 AEAD (AES-256-GCM)

Option A, recommended: **libgcrypt** through `dlopen("libgcrypt.so.20")`. WebKitGTK uses libgcrypt for WebCrypto, so it ships wherever WebKit does. **[uncertain: confirm with `ldd /usr/lib/*/libwebkitgtk-6.0.so.4 | grep gcrypt` on each target distro]**

Symbols: `gcry_check_version(NULL)`, `gcry_control(GCRYCTL_INITIALIZATION_FINISHED, 0)`, `gcry_cipher_open(&h, GCRY_CIPHER_AES256, GCRY_CIPHER_MODE_GCM, 0)`, `gcry_cipher_setkey`, `gcry_cipher_setiv` (12-byte nonce from `getrandom`), `gcry_cipher_authenticate` (AAD), `gcry_cipher_encrypt` / `gcry_cipher_decrypt`, `gcry_cipher_gettag` / `gcry_cipher_checktag` (16 bytes), `gcry_cipher_close`. Constants as remembered: `GCRY_CIPHER_AES256 = 9`, `GCRY_CIPHER_MODE_GCM = 9`. **[uncertain: check against `gcrypt.h` before use]**

Option B: **kernel AF_ALG** (no userspace library). Constants verified in `libc`: `AF_ALG = 38`, `SOL_ALG = 279`, `ALG_SET_AEAD_AUTHSIZE = 5`, structs `sockaddr_alg`, `af_alg_iv`.

1. `socket(AF_ALG, SOCK_SEQPACKET, 0)`; `bind` with `sockaddr_alg { salg_family: AF_ALG, salg_type: "aead", salg_name: "gcm(aes)" }`.
2. `setsockopt(SOL_ALG, ALG_SET_KEY, key, 32)`; `setsockopt(SOL_ALG, ALG_SET_AEAD_AUTHSIZE, NULL, 16)`.
3. `accept` -> op fd; `sendmsg` with control messages `ALG_SET_OP` (`ALG_OP_ENCRYPT = 1` / `ALG_OP_DECRYPT = 0`), `ALG_SET_IV` (`af_alg_iv { ivlen: 12, iv }`), `ALG_SET_AEAD_ASSOCLEN`; data = AAD || plaintext.
4. `read` returns AAD || ciphertext || tag. Decrypt input is AAD || ciphertext || tag; failure is `EBADMSG`.

Needs `CONFIG_CRYPTO_USER_API_AEAD` (enabled as a module on mainstream distro kernels) and Linux 4.9+ for the current AEAD interface. Flatpak's seccomp filter only allows a fixed set of socket families, which likely excludes AF_ALG. **[uncertain: verify in a Flatpak sandbox]** Some hardened container profiles block it too.

Option C: GnuTLS `gnutls_aead_cipher_init/encrypt/decrypt` with `GNUTLS_CIPHER_AES_256_GCM`. Usually present through glib-networking, but distros may build glib-networking with OpenSSL instead, so it is not guaranteed.

Implementation: one `Aead` trait with `seal(key, nonce, aad, pt)` / `open(..)`, backends tried in order A, B, C at startup; a known-answer self-test (NIST GCM test vector) runs once before a backend is accepted.

### 10.3 Key storage

Secret Service over D-Bus with `gio::DBusConnection::call_future` on the session bus, no libsecret needed:

1. `org.freedesktop.Secret.Service.OpenSession("plain", <"">)` on `/org/freedesktop/secrets` -> `(v output, o session)`. "plain" sends the secret unencrypted over the local session bus, which is what most clients do; the DH variant would need our own DH + AES-CBC.
2. Lookup: `SearchItems(a{ss} {"xdg:schema": "<app-id>.Key", "space": id})` -> `(ao unlocked, ao locked)`; `Unlock(ao)` -> `(ao, o prompt)`; if a prompt path is returned, call `org.freedesktop.Secret.Prompt.Prompt(window_id)` and wait for the `Completed(b dismissed, v result)` signal. On Wayland, pass `""` or an xdg-foreign handle as `window_id`.
3. Read: `org.freedesktop.Secret.Item.GetSecret(o session)` -> `(oayays)` = (session, parameters, value, content_type).
4. Create: `org.freedesktop.Secret.Collection.CreateItem(a{sv} props, (oayays) secret, b replace)` on `/org/freedesktop/secrets/aliases/default` with props `org.freedesktop.Secret.Item.Label` (s) and `org.freedesktop.Secret.Item.Attributes` (a{ss}).

Providers: gnome-keyring, KWallet / ksecretd (Secret Service API since KDE Frameworks 5.97), KeePassXC. Using the `xdg:schema` attribute keeps items readable by libsecret tools (`secret-tool`).

Flatpak: `org.freedesktop.portal.Secret.RetrieveSecret(h fd, a{sv} options)` on `org.freedesktop.portal.Desktop` writes a per-app master secret into the fd; derive per-purpose keys with HMAC-SHA256 from it (an HKDF built from `GHmac` is composition, not a new primitive).

No Secret Service (headless servers): fall back to a 0600 key file under `$XDG_DATA_HOME/<app-id>/` with a visible warning, or the kernel keyring (`add_key("user", ..)` / `keyctl` via `libc::syscall`) for per-boot keys.

### 10.4 Hashing, HMAC, encoding, compression

- `glib::Checksum::new(glib::ChecksumType::Sha256)`, `update`, `string()` / `digest`; also MD5, SHA1, SHA384, SHA512 (verified enum). One-shot: `glib::compute_checksum_for_data`.
- HMAC: `glib::compute_hmac_for_data(ChecksumType::Sha256, key, data)` (verified) or `GHmac` incremental. Compare MACs in constant time with our own XOR-accumulate loop (GLib has no constant-time compare).
- Base64: `glib::base64_encode` / `base64_decode`.
- Compression: `gio::ZlibCompressor::new(gio::ZlibCompressorFormat::Gzip | Zlib | Raw, level)` and `gio::ZlibDecompressor` (verified modules), used with `gio::ConverterOutputStream` / `ConverterInputStream` or `gio::prelude::ConverterExt::convert`. zstd and brotli are not available through GLib.
- Atomic file writes for our JSON state: `gio::File::replace_contents(bytes, None, false, FileCreateFlags::PRIVATE | REPLACE_DESTINATION)` (write-to-temp + rename).

---

## 11. Default browser and desktop integration

`$XDG_DATA_HOME/applications/<app-id>.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=<Product>
Exec=<binary> %U
Icon=<app-id>
Terminal=false
StartupNotify=true
StartupWMClass=<app-id>
Categories=Network;WebBrowser;
MimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;
Actions=new-window;new-private-window;

[Desktop Action new-window]
Name=New Window
Exec=<binary> --new-window

[Desktop Action new-private-window]
Name=New Private Window
Exec=<binary> --private-window
```

- Set default: `gio::DesktopAppInfo::new("<app-id>.desktop")`, then `set_as_default_for_type("x-scheme-handler/http")`, the same for `x-scheme-handler/https` and `text/html`. This writes `$XDG_CONFIG_HOME/mimeapps.list`, which GNOME and most desktops read.
- Check: `gio::AppInfo::default_for_uri_scheme("https")` and compare ids.
- Fallback: `xdg-settings set default-web-browser <app-id>.desktop` (xdg-utils, handles KDE `kdeglobals`, XFCE and others) and `xdg-settings check default-web-browser <app-id>.desktop`. xdg-utils may not be installed; probe with `glib::find_program_in_path`.
- Optionally `update-desktop-database $XDG_DATA_HOME/applications` (desktop-file-utils), not required on modern desktops.
- Flatpak: the app cannot set itself as default; it ships the desktop file and the user picks it in system settings. Show instructions.
- Icons: `$XDG_DATA_HOME/icons/hicolor/scalable/apps/<app-id>.svg` (+ PNG sizes).

---

## 12. Headless and CI

| Option | How | Notes |
|---|---|---|
| Headless Wayland, weston | `weston --backend=headless --socket=wayland-agent --width=1920 --height=1080 &` then `WAYLAND_DISPLAY=wayland-agent GDK_BACKEND=wayland <binary>` | weston 10+ syntax (`--backend=headless-backend.so` earlier). Pixman renderer by default; GTK then falls back to software rendering. **[uncertain: WebKit DMA-BUF renderer under headless weston; SHM fallback exists since about 2.44]** |
| Headless Wayland, wlroots | `WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway` or `cage` | Same notes |
| GNOME headless | `mutter --headless --wayland --virtual-monitor 1920x1080` | Closest to real GNOME behaviour |
| X11 | `Xvfb :99 -screen 0 1920x1080x24 &` then `DISPLAY=:99 GDK_BACKEND=x11` | Most battle-tested; Mesa llvmpipe for GL |
| Containers | Need `bwrap` and `xdg-dbus-proxy` for the WebKit sandbox, or `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` in throwaway CI only | WebKitGTK 6.0 sandboxing is always on (no API toggle) |
| GPU trouble | `WEBKIT_DISABLE_DMABUF_RENDERER=1` (2.42+), `GSK_RENDERER=gl` or `cairo`, `LIBGL_ALWAYS_SOFTWARE=1` | Same workarounds Tauri apps use for NVIDIA blank views |
| WPE WebKit | `wpe-webkit-2.0` API mirrors WebKitGTK 6.0 names (`WebKitWebView`, `WebKitNetworkSession`, `evaluate_javascript`, `get_snapshot`). Headless via the WPEPlatform headless display (2.44+, matured through 2.48/2.50) or the older libwpe + WPEBackend-fdo exportable path. **[uncertain: API stability and distro packaging of WPEPlatform]** | No usable Rust crates; hand FFI. Right choice for display-less server agents (one profile per process). Wrong choice for "share the logged-in store of a running desktop browser". |

Recommendation: CI and server mode run the same GTK4 binary under `mutter --headless` or weston headless with a dedicated profile directory. WPE is a phase-2 "cloud agent" backend behind the same platform trait.

---

## 13. Proposed module layout (Linux backend)

```
platform/linux/
  app.rs          GtkApplication, single instance, actions <-> command registry, accelerators
  window.rs       ApplicationWindow, headerbar or custom chrome, Overlay/Fixed layout, CSS theme
  host.rs         HiddenHost (H1 unmapped + manual allocate, H2 occluded stage), reparenting
  space.rs        NetworkSession per space, ephemeral spaces, data manager clear/fetch, cookies
  tab.rs          WebView construction, signals -> events, policy, dialogs, downloads, permissions
  js.rs           user scripts, isolated world, message handlers with reply, evaluate/call_async, JSON marshaling
  capture.rs      snapshot -> PNG/JPEG/raw, element crop, window capture via WidgetPaintable
  record.rs       dlopen GStreamer, encoder probe, appsrc pump
  sleep.rs        session state save/restore, memory pressure, tab discard
  ipc.rs          gio SocketService control socket, peer credential check, JSON lines
  http_mcp.rs     optional soup::Server MCP endpoint
  crypto.rs       getrandom, Aead (gcrypt | AF_ALG | gnutls) with self-test
  secrets.rs      Secret Service over gio D-Bus, Secret portal, fallbacks
  desktop.rs      .desktop install, default browser get/set
  dl.rs           tiny dlopen/dlsym helper for optional symbols (theme color, gst, gcrypt)
```

Platform trait surface the shared core sees (same on macOS and Windows): `create_space`, `create_tab(space, host: Visible | Hidden, viewport)`, `navigate`, `eval(world, js)`, `call_async(world, body, json_args)`, `snapshot(region, format)`, `set_muted`, `print_pdf`, `find`, `sleep_tab` / `wake_tab`, `move_tab(host)`, plus an event stream (load, title, url, audio, download, permission, dialog, crash).

---

## 14. Open questions and spike list (ordered)

1. Hidden host H1 and H2 on GTK4 (section 5.2 pass/fail). Decides GTK4 vs the GTK3 fallback.
2. Snapshot fidelity for hidden views with WebGL, video and accelerated canvas on WebKitGTK 2.46+ (Skia).
3. Can WebKit automation sessions drive views bound to a persistent user `NetworkSession`? Decides whether trusted input on GTK4 is possible while sharing logins.
4. Snapshot throughput per tab and in aggregate (20 hidden tabs at 2 fps each) for recording and agent vision loops.
5. Is libgcrypt present in the UI-process link set on Ubuntu 24.04, Debian 13, Fedora 41+, Arch and the GNOME Flatpak runtime?
6. AF_ALG availability inside Flatpak and default Docker / Podman seccomp profiles.
7. Exact distro versions of GTK4 and WebKitGTK 6.0 on the floor targets; whether 4.12 / 2.44 is a realistic floor or must rise to 4.14 / 2.46.
8. `prefers-color-scheme` propagation from GTK dark preference in WebKitGTK 6.0.
9. Session state restore: scroll position and form contents.
10. Upstream WebKitGTK plans for removing the GTK3 port (affects the fallback's lifetime).

---

## Verification notes

Adversarial pass, 2026-12-24. Method: every concrete claim above was checked against (a) crate sources in the local cargo registry (`webkit6 0.6.1`, `webkit6-sys 0.6.0`, `webkit2gtk 3.1.0`, `webkit2gtk-sys 3.1.0`, `gtk4/gdk4/gsk4 0.11.5`, `gtk 0.19.0`, `glib/gio 0.22.11`, `soup3 0.9.0`, `gstreamer-sys 0.25.4`, `gstreamer-app-sys 0.25.4`, `libc 0.2.192`, `wry 0.58.2`, plus `gio-unix 0.22.11` fetched for this pass), (b) upstream WebKit source on GitHub (`main` and the `webkitgtk-2.44.0` ... `webkitgtk-2.54.0` release tags), GTK `gtkwidget.c`, Flatpak `flatpak-run.c`, libgcrypt `gcrypt.h.in`, GNOME `gnome-build-meta`, and (c) packages.debian.org / packages.ubuntu.com and crates.io metadata. Verdicts: **CONFIRMED**, **WRONG** (with correction), **UNVERIFIED** (could not be settled from source or docs in this pass).

### V.1 Corrections that change the design

1. **WRONG: "a persistent `NetworkSession` already stores cookies in its data directory" (6.2).** Upstream `WebKitCookieManager.cpp` docs for `webkit_cookie_manager_set_persistent_storage`: "By default, @cookie_manager doesn't store the cookies persistently, so you need to call this method to keep cookies saved across sessions." Neither `WebKitNetworkSession.cpp` nor `WebKitWebsiteDataManager.cpp` sets a default cookie file. wry also calls it explicitly (`wry-0.58.2/src/webkitgtk/web_context.rs:42`). Correction: for every persistent space, call `session.cookie_manager().set_persistent_storage("<data_dir>/cookies.sqlite", CookiePersistentStorage::Sqlite)` right after `NetworkSession::new`. Never call it on an ephemeral session (it `g_return_if_fail`s). Without this, every login is lost on restart.
2. **WRONG direction for the open question in 7.3(3) and spike 14.3: automation views cannot use the user's `NetworkSession`.** In `WebKitWebView.cpp` (`webkitWebViewConstructed`, 2022 GLib API = 6.0), when `is-controlled-by-automation` is TRUE the code unconditionally does `priv->networkSession = webkit_web_context_get_network_session_for_automation(ctx)`, overwriting any `network-session` passed at construction. `webkit_web_context_get_network_session_for_automation` (`WebKitWebContext.cpp:945`) creates it with `webkit_network_session_new_ephemeral()`. So the WebDriver/automation trusted-input path on GTK4 only works on an ephemeral store. Cookies can be copied in with `get_all_cookies` + `replace_cookies`, but localStorage, IndexedDB and service workers cannot. Spike 14.3 can be closed as "no".
3. **WRONG: `gio::DesktopAppInfo` (11).** `gio 0.22.11` no longer contains `DesktopAppInfo` (not in `gio` or `gio-sys`). It moved to the separate crates **`gio-unix 0.22.11` / `gio-unix-sys 0.22.11`** (`gio_unix::DesktopAppInfo::new(desktop_id: &str) -> Option<DesktopAppInfo>`, `gio-unix-0.22.11/src/auto/desktop_app_info.rs:19`). Add `gio-unix` to the allowed binding crate list. `AppInfo::default_for_uri_scheme` and `AppInfoExt::set_as_default_for_type` are still in `gio` (CONFIRMED, `gio/src/auto/app_info.rs:149,556`).
4. **WRONG (going stale): libgcrypt as the primary AEAD backend (10.2 Option A).** Upstream `Source/cmake/OptionsGTK.cmake` on `main` now has `WEBKIT_OPTION_DEFINE(USE_OPENSSL "Whether to use OpenSSL instead of libgcrypt as the crypto backend." PRIVATE ON)` and `find_package(OpenSSL 3.0 REQUIRED)`, with libgcrypt only as the `else` branch. The option is absent from every release tag from `webkitgtk-2.44.0` through `webkitgtk-2.54.0`, so current releases still link libgcrypt (CONFIRMED for Debian 13: `libwebkitgtk-6.0-4` 2.54.5 Depends on `libgcrypt20`), but the next major release built with defaults will link OpenSSL 3 instead. Correction: make **OpenSSL 3 libcrypto via `dlopen("libcrypto.so.3")`** (`EVP_CIPHER_CTX_new`, `EVP_aes_256_gcm`, `EVP_EncryptInit_ex`, `EVP_CTRL_GCM_SET_IVLEN` / `GET_TAG` / `SET_TAG`) a first-class backend alongside libgcrypt, probe both at runtime, keep the known-answer self-test. The libgcrypt function names and constants in 10.2 are otherwise correct (see V.9).
5. **WRONG for GTK >= 4.20 builds: dark mode via `gtk_application_prefer_dark_theme` (3.1).** (a) `gtk4-0.11.5/src/auto/settings.rs:95` marks `set_gtk_application_prefer_dark_theme` `deprecated = "Since 4.20"`. (b) WebKit `SystemSettingsManagerProxyGtk.cpp::darkMode()` reads `gtk-interface-color-scheme` when compiled with `GTK_CHECK_VERSION(4, 20, 0)` and ignores `gtk-application-prefer-dark-theme` entirely in that branch. That branch first appears in the `webkitgtk-2.54.0` tag (absent in 2.50.0 and 2.52.0). Correction: at runtime, if GTK >= 4.20 call `gtk::Settings::default().set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Dark)` (gated `v4_20`, so call through `dlsym`/`g_object_set` to keep the 4.12 floor), else set `gtk-application-prefer-dark-theme`. This also answers open question 14.8: yes, WebKitGTK maps the UI process GTK setting to `prefers-color-scheme` (via `PageClientImpl::effectiveAppearanceIsDark` -> `SystemSettings::darkMode`), process-wide, no per-view feature toggle needed.
6. **Hidden-host mechanics are now known from source (5.1, 5.2), and they make H1 weaker than assumed.**
   - Visibility (CONFIRMED, `WebKitWebViewBase.cpp::webkitWebViewBaseUpdateVisibility`): `IsVisible = gtk_widget_get_mapped(view) && (!toplevel || (toplevel->isInMonitor() && !isMinimized() && !isSuspended()))`. So an unmapped H1 view is always hidden, and H2 views go hidden on minimize, on `GDK_TOPLEVEL_STATE_SUSPENDED`, and on leaving all monitors (workspace switch).
   - The `GDK_TOPLEVEL_STATE_SUSPENDED` check exists from the **`webkitgtk-2.48.0`** tag on (absent in 2.44.0 and 2.46.0), behind `GTK_CHECK_VERSION(4, 12, 0)`. On the 2.44/2.46 floor, a fully covered window does not make pages hidden; minimize still does. This resolves the "[uncertain: exact WebKit version]" in 2.1.
   - Allocation of unmapped widgets (CONFIRMED, GTK `gtkwidget.c::gtk_widget_allocate_internal`): the only guard is `if (!priv->visible && !GTK_IS_ROOT (widget)) goto out;`. Mapping is not required, so `view.allocate(w, h, -1, None)` on a visible-but-unmapped view does run `size_allocate`. WebKit's `webkitWebViewBaseSizeAllocate` then unconditionally calls `webkitWebViewBaseSetSize` -> `drawingArea->setSize(viewSize)`. So H1 will get a non-zero layout size (spike check (a) should pass). Debug GTK builds may print "Allocating size to ... without calling gtk_widget_measure()"; call `view.measure(..)` first.
   - Frame pacing (new risk, CONFIRMED in `UIProcess/gtk/AcceleratedBackingStore.cpp`): `frameDone()`, which unblocks the web process to render its next composited frame, is sent only from `AcceleratedBackingStore::snapshot(GtkSnapshot*)`, that is, when GTK snapshots the widget. A view GTK never snapshots (H1, or an H2 view whose toplevel gets no frame callbacks because the compositor throttles it) stalls after one frame. `webkit_web_view_get_snapshot` does not depend on this: it calls `WebPageProxy::takeSnapshotLegacy` and the web process paints into a `ShareableBitmap` that the UI process wraps with `gdk_memory_texture_new(..., GDK_MEMORY_DEFAULT, ...)` (CONFIRMED, `WebKitWebView.cpp`). So H1 should still yield screenshots, but rAF/CSS animation will not advance there. Whether the snapshot path forces a fresh layout and paint for a hidden page remains **UNVERIFIED**; keep spike check 1.
   - H2 and GSK culling: GtkOverlay snapshots every child, and culling (if any) happens later at GSK render time, so the covered views still receive `snapshot()` and `frameDone()`. **UNVERIFIED** at runtime; the mechanism suggests H2 does not stall while the window is mapped, on a monitor, and not suspended.
7. **Throttling identifiers exist (5.2 mitigations).** Upstream `UnifiedWebPreferences.yaml`: `HiddenPageDOMTimerThrottlingEnabled` (status `embedder`, default true on GTK/WPE), `HiddenPageCSSAnimationSuspensionEnabled` (embedder, default true on GTK), `HiddenPageDOMTimerThrottlingAutoIncreases` (embedder, default false), `PageVisibilityBasedProcessSuppressionEnabled` (internal, default true). `webkit_settings_get_all_features()` returns `webkitFeatureListCreate(WebPreferences::features())`, and `WebKitFeature.cpp` maps both `Embedder` and `Internal` statuses, so these are very likely settable with `webkit_settings_set_feature_enabled` by identifier. Presence in a given release's list: **UNVERIFIED**, keep the startup enumeration log.

### V.2 Section 1 and 2 (decisions, GTK3 vs GTK4)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `webkit6 0.6.1` gates up to `v2_52`; `webkit2gtk 3.1.0` safe gates up to `v2_40`; `webkit2gtk-sys 3.1.0` up to `v2_52` | CONFIRMED | Cargo.toml feature tables |
| Floor GTK 4.12 / WebKitGTK 2.44; Ubuntu 24.04+, Debian 13+, Debian 12 out | CONFIRMED | noble `libgtk-4-1` 4.14.2, noble-updates `libwebkitgtk-6.0-4` 2.52.6; bookworm `libgtk-4-1` 4.8.3; trixie `libgtk-4-1` 4.18.6, `libwebkitgtk-6.0-4` 2.54.5. Fedora 40 / openSUSE versions UNVERIFIED. Note: WebKit's own GTK4 minimum is 4.6.0 (`OptionsGTK.cmake`, all tags 2.44 to 2.54), so 4.12 is our floor, not WebKit's. |
| `webkit_web_view_get_theme_color` 2.50, immersive mode 2.52 | CONFIRMED | `webkit6-sys` `#[cfg(feature = "v2_50")]` line 5125, `v2_52` on `webkit_web_view_is_immersive_mode_enabled`/`leave_immersive_mode`. Same 2.50 gate in `webkit2gtk-sys`. |
| ~55 crates for `webkit6`, ~26 for `webkit6-sys` | CONFIRMED | `cargo tree --target x86_64-unknown-linux-gnu -e normal` gives 55 unique crates for `webkit6`; `-e normal,build` gives 27 for `webkit6-sys`. Add `gio-unix` + `gio-unix-sys` (V.1 item 3). |
| `glib::MainContext::channel` absent in glib 0.22 | CONFIRMED absent | no `fn channel` in `glib-0.22.11/src`. The "removed in 0.19" version is UNVERIFIED. |
| `MainContext::invoke` needs `Send + 'static`; `glib::idle_add_once`, `glib::timeout_future` | CONFIRMED | `main_context.rs:42` (`F: FnOnce() + Send + 'static`), `source.rs:264`, `source_futures.rs:121` |
| 4.1 first release 2.32; 6.0 first stable 2.40 (March 2023) | CONFIRMED | Catanzaro, "WebKitGTK API Versions Demystified" and "WebKitGTK API for GTK 4 is now stable" |
| Data store: 4.1 `new_with_website_data_manager` (2.10), `new_ephemeral` (2.16) | CONFIRMED | `webkit2gtk-sys` gates `v2_10`, `v2_16` |
| `evaluate_javascript`, `call_async_javascript_function`, `register_script_message_handler_with_reply` are 2.40 on 4.1 | CONFIRMED | `webkit2gtk-sys` `v2_40` gates |
| 6.0 `register_script_message_handler(manager, name, world_name)` | CONFIRMED | `webkit6-sys:4683`. In 4.1 the same name takes only `(manager, name)`; the world variant is `..._in_world`. |
| Snapshot returns `cairo_surface_t*` (4.1) / `GdkTexture*` (6.0) | CONFIRMED | `webkit2gtk-sys:6447`; `webkit6` `snapshot_future -> Result<gdk::Texture, glib::Error>` |
| HW accel enum 4.1 `ON_DEMAND=0, ALWAYS=1, NEVER=2`; 6.0 `ALWAYS=0, NEVER=1` | CONFIRMED, add | Upstream `WebKitSettings.cpp` now warns "`WEBKIT_HARDWARE_ACCELERATION_POLICY_ON_DEMAND` is deprecated and is equivalent to `..._ALWAYS` now". Do not rely on ON_DEMAND on 4.1. |
| `GtkOffscreenWindow` in `gtk 0.19.0` | CONFIRMED | `gtk-0.19.0/src/auto/offscreen_window.rs` |
| GDK4 events have no public constructor; GTK3 `gdk::Event::new` + `gtk::main_do_event` | CONFIRMED | `gdk-0.19.0/src/event.rs:36`, `gtk-0.19.0/src/auto/functions.rs:376`; no constructor in `gdk4`. That such events report `isTrusted == true` is UNVERIFIED (expected, since WebKit sees a native GDK event). |
| `GDK_TOPLEVEL_STATE_SUSPENDED = 65536`, GTK 4.12 | CONFIRMED | `gdk4-sys:3035` under `v4_12`. WebKit honours it from 2.48.0 (V.1 item 6). |
| Cookie bulk APIs 2.42 | CONFIRMED | `webkit6-sys` `v2_42` gates on `get_all_cookies` and `replace_cookies` |
| gtk3-rs unmaintained, "who maintains it now" | WRONG (outdated) | crates.io: `gtk 0.19.0` published 2026-09-08 by owner `kelnos`; owners include `GuillaumeGomez`, `sdroege`, `bilelmoussaoui`, `kelnos`, `github:gtk-rs:crates-io`. GitHub `gtk-rs/gtk3-rs` reports `archived: false`, last push 2026-12-01. The 2024 RustSec "unmaintained" advisories predate the revival; check whether they were withdrawn before citing them. |
| `webkit6` repo gitlab.gnome.org/World/Rust/webkit6-rs | CONFIRMED | Cargo.toml `repository`; 0.6.1 published 2026-03-11 by `bilelmoussaoui` |
| "the 4.0 (libsoup2) API is already gone" | CONFIRMED | webkitgtk.org 2025-10-07 "Sunsetting libsoup 2 support": 2.52.0 (March 2026) is the first stable release without libsoup 2 |
| Published GTK3 port removal date | UNVERIFIED | No upstream statement found; the libsoup2 sunset post does not mention GTK3 |
| GNOME Flatpak runtime ships 6.0; whether 4.1 is still there | CONFIRMED / answered | `gnome-build-meta` master has a single `elements/sdk/webkitgtk.bst` (2.54.5) built with `-DUSE_GTK4=ON`; there is no 4.1 element, so the GNOME runtime (master) has no webkit2gtk-4.1. Older branches UNVERIFIED. The GTK3 fallback is therefore not Flatpak-distributable on the GNOME runtime. |

### V.3 Section 3 (window, chrome, stacking)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `gtk::WindowControls::new(PackType)`, `gtk::WindowHandle`, `HeaderBar::set_title_widget`, `Settings::gtk_decoration_layout()` | CONFIRMED | `gtk4` auto bindings (`window_controls.rs:42`, `settings.rs:166`) |
| `CssProvider::load_from_string` is GTK 4.12 | CONFIRMED | `gtk4/src/auto/css_provider.rs:98` gate `v4_12` |
| `gtk::style_context_add_provider_for_display` | CONFIRMED | `gtk4/src/functions.rs:268`, not deprecated |
| `set_gtk_application_prefer_dark_theme` | WRONG for 4.20+ | deprecated since 4.20 and ignored by WebKit 2.54+ built on GTK 4.20; see V.1 item 5 |
| `gtk_window_move` gone in GTK4 | CONFIRMED | absent from `gtk4-sys` |
| `Fixed::put` / `move_` / `remove`, `set_overflow`, `set_can_target`, `set_size_request` | CONFIRMED | `gtk4-sys` symbols; `FixedExt::move_(&self, widget, x: f64, y: f64)` (coordinates are `f64`) |
| wry `add_to_container` does `set_size_request` then `fixed.put` | CONFIRMED | `wry-0.58.2/src/webkitgtk/mod.rs:696-717` |
| Window capture: `WidgetPaintable::new` -> `snapshot` -> `to_node` -> `renderer().render_texture` | CONFIRMED (API) | `gtk4 widget_paintable.rs:24`, `gtk_snapshot_to_node`, `gsk4 renderer.rs:104`, `gtk_native_get_renderer`. Whether the WebView's DMA-BUF texture nodes render correctly into an offscreen `render_texture` is UNVERIFIED. |
| Inactive tab `set_visible(false)` unmaps and hides the page | CONFIRMED | unmapped -> `IsVisible` removed (V.1 item 6). Note `set_visible(false)` also makes `gtk_widget_allocate` a no-op, so do not use it for H1 views; H1 views must stay `visible = true` but unparented or in an unmapped parent. |

### V.4 Section 4 (main loop, control plane)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `evaluate_javascript_future`, `call_async_javascript_function_future`, `snapshot_future`, `save_future`, `can_execute_editing_command_future`, `send_message_to_page_future` | CONFIRMED | `webkit6/src/auto/web_view.rs:454,539,652,983,1327,1462`; `save_to_file_future` (1393) also exists |
| `gio::SocketService`, `gio::UnixSocketAddress`, `DataInputStream::read_line_future`, `Socket::credentials()` | CONFIRMED | `gio/src/auto/socket_service.rs`, `unix_socket_address.rs`, `data_input_stream.rs:103`, `auto/socket.rs:233`; compare `Credentials::unix_user()` (`credentials.rs:34`) with `libc::getuid()` |
| `soup_server_listen_local` + `SOUP_SERVER_LISTEN_IPV4_ONLY`, `add_handler`, `add_websocket_handler` | CONFIRMED | `soup3/src/auto/server.rs:255`, `server.rs:61,109`; constant = 2 |
| `soup_server_message_pause` / `unpause` | CONFIRMED, add | gated `v3_2` in `soup3` (libsoup 3.2+); enable that feature |
| GApplication exports actions on D-Bus; `gapplication action <app-id> <action> "'<json>'"` | CONFIRMED with caveat | `org.gtk.Actions` export is standard GApplication behaviour. `gapplication action` goes through `org.freedesktop.Application.ActivateAction`, which needs `DBusActivatable=true` plus a D-Bus service file to start a non-running instance. UNVERIFIED whether it works against a running instance without those. |
| `HANDLES_OPEN | HANDLES_COMMAND_LINE` | CONFIRMED with caveat | with `HANDLES_COMMAND_LINE`, `open` is not emitted for command-line launches; the `command-line` handler must parse URIs itself (GLib `GApplication` docs) |
| `NON_UNIQUE` for no session bus | CONFIRMED | standard `GApplicationFlags` |

### V.5 Section 6 (spaces, sessions, data)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `NetworkSession` API list (`new`, `new_ephemeral`, `get_default`, `is_ephemeral`, `get_website_data_manager`, `get_cookie_manager`, ITP, credential storage, proxy, TLS policy, `allow_tls_certificate_for_host`, `download_uri`, `prefetch_dns`, `get_itp_summary`, static `set_memory_pressure_settings`) | CONFIRMED | `webkit6-sys:3941-4002`. Rust names: `NetworkSession::new(Option<&str>, Option<&str>)`, `NetworkSession::default()` (not `get_default`), `NetworkSession::set_memory_pressure_settings(&mut MemoryPressureSettings)` |
| `WebsiteDataManager` `fetch/remove/clear`, base dirs, favicons | CONFIRMED | `webkit6-sys:5289-5354` |
| Builder `.network_session`, `.user_content_manager`, `.settings`, `.related_view`, `.website_policies` | CONFIRMED | `webkit6/src/auto/web_view.rs:141-185` |
| `related_view` forces the opener's session | CONFIRMED | `webkitWebViewConstructed`: with `related-view` set, a passed `network-session` triggers `g_critical(... is ignored)` and the related view's session is used |
| `create` signal returns `Option<gtk::Widget>` | CONFIRMED | `connect_create<F: Fn(&Self, &NavigationAction) -> Option<gtk::Widget>>` (`web_view.rs:1733`) |
| `script-message-received` carries no view, hence per-view managers | CONFIRMED | `connect_script_message_received(&self, detail: Option<&str>, f: Fn(&UserContentManager, &javascriptcore::Value))`. Note the `detail` argument: the signal is `G_SIGNAL_DETAILED` by handler name, so pass `Some("agent")` / `Some("events")`. |
| `WebContext` holds URI schemes, languages, `memory-pressure-settings` (construct-only), extensions dir, automation | CONFIRMED | `webkit6/src/auto/web_context.rs` (`register_uri_scheme`, `set_preferred_languages`, `set_web_process_extensions_directory`, `set_automation_allowed`, builder `memory_pressure_settings` at 412) |
| GTK3 equivalent via `WebsiteDataManager::builder().base_data_directory(..).base_cache_directory(..)` as wry does | CONFIRMED | `wry/src/webkitgtk/web_context.rs:36-39` (wry passes the same directory for both) |
| Cookie read/write API and accept policy values | CONFIRMED | `webkit6-sys:3584-3667`; `WEBKIT_COOKIE_POLICY_ACCEPT_ALWAYS=0, NEVER=1, NO_THIRD_PARTY=2` |
| Persistent session stores cookies by default | **WRONG** | see V.1 item 1 |
| Session state: `get_session_state`, `serialize`, `session_state_new`, `restore_session_state`, `go_to_back_forward_list_item` | CONFIRMED | `webkit6-sys:3322-3332, 5108, 5153, 5193`. `restore_session_state` calls `restoreFromSessionState(state, false)` (no navigation), so the explicit `go_to_back_forward_list_item(current_item)` is required. Scroll/form restore UNVERIFIED. |
| `terminate_web_process` 2.34 | CONFIRMED | upstream doc `Since: 2.34` |
| `MemoryPressureSettings` setters | CONFIRMED | `set_memory_limit(u32)`, `set_conservative_threshold(f64)`, `set_strict_threshold(f64)`, `set_kill_threshold(f64)`, `set_poll_interval(f64)` |
| `web-process-terminated` reasons | CONFIRMED | `CRASHED=0, EXCEEDED_MEMORY_LIMIT=1, TERMINATED_BY_API=2` |
| "`is_web_process_responsive` with its notify signal (2.34)" | CONFIRMED, rename | the getter is `webkit_web_view_get_is_web_process_responsive`; the property is `is-web-process-responsive` |

### V.6 Section 7 (agent plumbing)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `webkit_user_script_new_for_world(source, frames, time, world, allow, block)` | CONFIRMED | `webkit6-sys:3196` |
| `call_async_javascript_function(view, body, len, arguments, world, source_uri, cancellable, cb)` | CONFIRMED | `webkit6-sys:5002` |
| Rust `call_async_javascript_function_future(&self, &str, Option<&glib::Variant>, Option<&str>, Option<&str>) -> Result<javascriptcore::Value, glib::Error>` | CONFIRMED | `web_view.rs:454` |
| `javascriptcore6::Value::to_json(&self, indent: u32) -> Option<GString>` | CONFIRMED | `javascriptcore6/src/auto/value.rs:438` |
| `glib::VariantDict::insert(key, value: impl Into<Variant>)`, `.end()` | CONFIRMED | `variant_dict.rs:130` |
| `script-message-with-reply-received` signature and "return true to keep the reply alive" | CONFIRMED with correction | Rust signature `Fn(&UserContentManager, &javascriptcore::Value, &ScriptMessageReply) -> bool` is correct. Upstream docs: "It is possible to handle the reply asynchronously, by simply calling g_object_ref() on the @reply and returning %TRUE"; if neither `return_value` nor `return_error_message` is called, undefined is sent automatically. So returning `true` is not enough: clone the `ScriptMessageReply` (which refs it) into the async task, and return `true`. The return value means "stop other handlers". |
| Find options `CASE_INSENSITIVE=1, AT_WORD_STARTS=2, WRAP_AROUND=16`; `search(fc, text, options, max)` | CONFIRMED | `webkit6-sys:328-333, 3775` |
| Policy decision types 0/1/2 | CONFIRMED | `webkit6-sys:212-214` |
| Script dialog types and `ref`/`close` | CONFIRMED | `webkit6-sys:236-239`; `webkit_script_dialog_ref`, `_close`, `_confirm_set_confirmed`, `_prompt_set_text` present |
| File chooser, authentication, credential, web resource data, response mime check, navigation action getters | CONFIRMED | all present in `webkit6-sys` |
| Downloads `set_destination` takes a path in 6.0 | CONFIRMED (signature) | `webkit_download_set_destination(download, *const c_char)`; path-vs-URI semantics per the 6.0 migration guide |
| Permission request subclasses | CONFIRMED | all `*_get_type` present; `WebKitClipboardPermissionRequest` gated `v2_42`, `WebKitXRPermissionRequest` gated `v2_52` (so "newer" = 2.52) |
| `query-permission-state` + `finish(GRANTED=0, DENIED=1, PROMPT=2)` | CONFIRMED | `webkit6-sys:207-209` |
| Capture state getters/setters, `set_is_muted`/`get_is_muted`, `is_playing_audio` | CONFIRMED | `webkit6-sys:5082-5163`; capture state `Since: 2.34` upstream |
| Autoplay `ALLOW=0, ALLOW_WITHOUT_SOUND=1, DENY=2` | CONFIRMED | `webkit6-sys:58-60` |
| Print: `webkit_print_operation_new/set_print_settings/print`; `GTK_PRINT_SETTINGS_PRINTER`/`OUTPUT_FILE_FORMAT`/`OUTPUT_URI` | CONFIRMED (API) | `gtk4-sys:1067-1074` (`"printer"`, `"output-file-format"`, `"output-uri"`). Printer name `"Print to File"` is UNVERIFIED and may be localized by the GTK file backend; safer to enumerate printers and pick the file backend's virtual printer. Hidden-view behaviour UNVERIFIED. |
| `save_to_file(view, GFile, WEBKIT_SAVE_MODE_MHTML=0, ..)` | CONFIRMED | `webkit6-sys:233, 5209` |
| `execute_editing_command_with_argument`, inspector, developer extras, content filter store + `add_filter` | CONFIRMED | present in `webkit6-sys` |
| Automation: `set_automation_allowed`, `automation-started`, `AutomationSession::create-web-view`, `set_application_info`, `is-controlled-by-automation` | CONFIRMED | `web_context.rs:197,272`, `automation_session.rs:52` |
| `WEBKIT_INSPECTOR_SERVER` env var | CONFIRMED | read in `UIProcess/glib/WebProcessPoolGLib.cpp:87` |
| Automation views may use the user's session | **WRONG** | see V.1 item 2 |
| `InsertText` editing command produces trusted input events | UNVERIFIED | |
| GTK3 `gdk::Display::default_seat().pointer()`, `Keymap::entries_for_keyval` | CONFIRMED | `gdk-0.19.0/src/auto/display.rs:85`, `seat.rs:54`, `keymap.rs:43` |

### V.7 Section 8 (screenshots)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| Regions `VISIBLE=0`, `FULL_DOCUMENT=1`; options `NONE=0`, `INCLUDE_SELECTION_HIGHLIGHTING=1`, `TRANSPARENT_BACKGROUND=2` | CONFIRMED | `webkit6-sys:245-246, 354-356` |
| `gdk_texture_save_to_png_bytes` 4.6; `GdkTextureDownloader` 4.10 | CONFIRMED | `gdk4-sys:6257` (`v4_6`), `:4865-4916` (`v4_10`) |
| `GDK_MEMORY_DEFAULT` = B8G8R8A8 premultiplied on little-endian | CONFIRMED | the snapshot texture itself is created with `gdk_memory_texture_new(..., GDK_MEMORY_DEFAULT, ...)` in `WebKitWebView.cpp`; `GDK_MEMORY_B8G8R8A8_PREMULTIPLIED = 0` in `gdk4-sys:192` |
| Snapshot painted by the web process, not a GTK readback | CONFIRMED | `takeSnapshotLegacy` -> `ShareableBitmap` (V.1 item 6) |
| `gdk_pixbuf::Pixbuf::from_bytes`, `save_to_bufferv("jpeg", &[("quality","70")])` | CONFIRMED (API) | `gdk-pixbuf auto/pixbuf.rs:40`, `pixbuf.rs:392`; JPEG saver availability per distro UNVERIFIED |
| GPU content missing from snapshots; device-pixel output; texture size limits | UNVERIFIED | |

### V.8 Section 9 (recording)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| GStreamer core + plugins-base are hard WebKit deps, `libgstapp-1.0.so.0` present | CONFIRMED, stronger | Debian 13 `libwebkitgtk-6.0-4` Depends on `libgstreamer1.0-0`, `libgstreamer-plugins-base1.0-0` (provides libgstapp), `gstreamer1.0-plugins-base` **and `gstreamer1.0-plugins-good`**; GNOME runtime `webkitgtk.bst` depends on gstreamer-plugins-base and -bad, runtime-depends on -good and -libav. So on Debian and Flatpak, `vp8enc`, `jpegenc`, `avimux`, `webmmux`, `mp4mux` (all plugins-good) are effectively guaranteed. Fedora/Arch package deps UNVERIFIED. |
| `vah264enc` in plugins-bad `va` since 1.22; `openh264enc` bad; `x264enc` ugly; `vp8enc` good | CONFIRMED from GStreamer release notes; not re-fetched | |
| Hand-bound symbol list | CONFIRMED | all present in `gstreamer-sys 0.25.4` / `gstreamer-app-sys 0.25.4`. `gst_message_unref` and `gst_buffer_unref` are exported functions only since GStreamer 1.18.3 (`v1_18_3` gate; earlier they were header inlines). `gst_app_src_push_buffer` takes ownership of the buffer. |
| BGRA caps | CONFIRMED with note | snapshot pixels are premultiplied BGRA; `video/x-raw,format=BGRA` is straight alpha. Identical for opaque pages; wrong only with `TRANSPARENT_BACKGROUND`. |
| `frame_clock().connect_after_paint` | CONFIRMED | `gdk4/src/auto/frame_clock.rs:110` |

### V.9 Section 10 (crypto, secrets, hashing)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `libc::getrandom` (gnu and musl), Linux 3.17, glibc 2.25 | CONFIRMED | `libc gnu/mod.rs:961`, `musl/mod.rs:765` |
| `g_random_*` / `g_uuid_string_random` not cryptographic | CONFIRMED | GLib docs (GRand; `g_uuid_string_random` "same randomness guarantees as GRand") |
| libgcrypt names; `GCRY_CIPHER_AES256 = 9`, `GCRY_CIPHER_MODE_GCM = 9`, `GCRYCTL_INITIALIZATION_FINISHED = 38` | CONFIRMED | `gcrypt.h.in:940, 987, 303`; `gcry_cipher_open/setkey/setiv/authenticate/encrypt/decrypt/gettag/checktag/close`, `gcry_check_version` all real functions |
| libgcrypt ships wherever WebKit does | CONFIRMED today, WRONG going forward | V.1 item 4 |
| AF_ALG constants `AF_ALG=38`, `SOL_ALG=279`, `ALG_SET_KEY=1`, `ALG_SET_IV=2`, `ALG_SET_OP=3`, `ALG_SET_AEAD_ASSOCLEN=4`, `ALG_SET_AEAD_AUTHSIZE=5`, `ALG_OP_DECRYPT=0`, `ALG_OP_ENCRYPT=1`, `sockaddr_alg`, `af_alg_iv` | CONFIRMED | `libc linux_like/mod.rs:668,708`, `linux/mod.rs:762,1048,2503-2512` |
| Flatpak seccomp "likely excludes AF_ALG" | CONFIRMED (excluded) | `flatpak-run.c` socket family allowlist: `AF_UNSPEC, AF_LOCAL, AF_INET, AF_INET6, AF_NETLINK`, plus `AF_CAN` / `AF_BLUETOOTH` behind permissions. AF_ALG is blocked in every Flatpak. Docker/Podman default profiles UNVERIFIED. |
| GnuTLS AEAD, glib-networking may use OpenSSL | CONFIRMED (documentation, not re-fetched) | |
| Secret Service method signatures | CONFIRMED with addition | `CreateItem` returns `(o item, o prompt)`; a non-`/` prompt must be run like `Unlock`'s |
| Secret portal `RetrieveSecret(h fd, a{sv})` | CONFIRMED with note | it returns a Request handle `o`; passing the fd needs `DBusConnection::call_with_unix_fd_list_future` (present, `gio auto/dbus_connection.rs:305`) and `gio::UnixFDList` |
| KWallet Secret Service since KF 5.97 | UNVERIFIED in this pass (documentation only) | |
| libsecret "not needed" | CONFIRMED, add | `libsecret-1-0` is a hard dependency of Debian's `libwebkitgtk-6.0-4` and of the GNOME runtime WebKit element, so it is present anyway. Hand-rolled D-Bus is still fine under the policy. |
| `glib::Checksum` (`digest`, `string`), `compute_checksum_for_data`, ChecksumType Md5/Sha1/Sha256/Sha384/Sha512 | CONFIRMED | `glib checksum.rs:10,29`, `auto/enums.rs` |
| `glib::compute_hmac_for_data(ChecksumType, key, data)` | CONFIRMED with correction | it returns a **hex `GString`**, not raw bytes (`auto/functions.rs:116`), and `glib 0.22` has no safe `Hmac` type. For HKDF, either hex-decode the result or call `glib_sys::g_hmac_new` / `g_hmac_get_digest` directly. |
| `glib::base64_encode/decode`, `gio::ZlibCompressor::new(format, level)`, `ConverterExt::convert`, `File::replace_contents` | CONFIRMED | `glib auto/functions.rs:20,42`, `gio auto/zlib_compressor.rs:24`, `converter.rs:11`, `auto/file.rs:2096` |

### V.10 Sections 11 and 12 (desktop integration, headless)

| Claim | Verdict | Evidence / correction |
|---|---|---|
| `gio::DesktopAppInfo::new` | **WRONG** | `gio_unix::DesktopAppInfo::new` (V.1 item 3) |
| `glib::find_program_in_path` | CONFIRMED | `glib auto/functions.rs:308` |
| `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS`, no sandbox API toggle in 6.0 | CONFIRMED | `WebProcessPoolGLib.cpp:335`; `webkit_web_context_set_sandbox_enabled` exists only in `webkit2gtk-sys`, not in `webkit6-sys` (6.0 keeps `webkit_web_context_add_path_to_sandbox`) |
| `WEBKIT_DISABLE_DMABUF_RENDERER` | CONFIRMED | `UIProcess/gtk/AcceleratedBackingStore.cpp:88`; also `WEBKIT_DMABUF_RENDERER_FORCE_SHM` (:100) for forcing the SHM path under headless compositors |
| weston 10+ short backend names, mutter `--headless --virtual-monitor`, WPEPlatform headless maturity | UNVERIFIED | |

### V.11 Answers to open questions (section 14)

- 14.1 Hidden hosts: partially answered by source (V.1 item 6). Allocation works unmapped; visibility is always hidden unmapped; composited frames stall without GTK snapshots; `get_snapshot` uses a separate web-process paint path. Runtime spike still required.
- 14.3 Automation with the user's session: **no** (V.1 item 2).
- 14.5 libgcrypt: present in current releases (Debian 13 confirmed), going away upstream (V.1 item 4).
- 14.6 AF_ALG in Flatpak: **no** (V.9).
- 14.7 Floor: 4.12 / 2.44 is realistic for Ubuntu 24.04 and Debian 13, but the SUSPENDED-based hiding needs 2.48 and the color-scheme path needs 2.54 + GTK 4.20, so behaviour differs across the supported range.
- 14.8 Dark preference propagation: **yes**, through the GTK setting, with the 4.20 switch to `gtk-interface-color-scheme` (V.1 item 5).
- 14.10 GTK3 removal: no published plan found; note the GNOME runtime already ships no 4.1 build.

Sources: [WebKit bug 285167](https://bugs.webkit.org/show_bug.cgi?id=285167), [WebKit bug 260352](https://bugs.webkit.org/show_bug.cgi?id=260352), [Sunsetting libsoup 2 support in WebKitGTK](https://webkitgtk.org/2025/10/07/webkitgtk-soup2-deprecation.html), [WebKitGTK API Versions Demystified](https://blogs.gnome.org/mcatanzaro/2025/04/28/webkitgtk-api-versions/), [WebKitGTK API for GTK 4 is now stable](https://blogs.gnome.org/mcatanzaro/2023/03/21/webkitgtk-api-for-gtk-4-is-now-stable/), [WebKit bug 216201 (remove libgcrypt)](https://bugs.webkit.org/show_bug.cgi?id=216201), upstream files on github.com/WebKit/WebKit (`WebKitWebViewBase.cpp`, `WebKitWebView.cpp`, `WebKitWebContext.cpp`, `WebKitCookieManager.cpp`, `WebKitUserContentManager.cpp`, `WebKitSettings.cpp`, `SystemSettingsManagerProxyGtk.cpp`, `AcceleratedBackingStore.cpp`, `WebProcessPoolGLib.cpp`, `OptionsGTK.cmake`, `UnifiedWebPreferences.yaml`), gitlab.gnome.org GNOME/gtk `gtkwidget.c`, GNOME/gnome-build-meta `elements/sdk/webkitgtk.bst`, github.com/flatpak/flatpak `common/flatpak-run.c`, github.com/gpg/libgcrypt `src/gcrypt.h.in`, packages.debian.org and packages.ubuntu.com package pages, crates.io API for `gtk` and `webkit6`.
