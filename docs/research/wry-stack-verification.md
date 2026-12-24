> Historical: the project later chose to build its own platform layer instead of wry, see `../architecture.md`.

Report: Rust technical verification of wry 0.58.2, tao 0.38.0, muda 0.22.3, global-hotkey 0.11.0 and rmcp 3.17.0

How I checked this. I read every source quoted below in the local cargo registry, abbreviated `REG` from here on. I also built a local probe, made of `src/main.rs`, `src/mcp.rs`, `src/menu.rs`, `src/snap_mac.rs` and `src/snap_win.rs`. The probe has a sidebar webview, child tabs, an rmcp streamable-HTTP server, muda menus and a global hotkey.

| Platform | Status |
|---|---|
| macOS arm64 | Compiled and run. Results from the run are marked RUN below. |
| Windows (`cargo check --target x86_64-pc-windows-msvc`) | Type-checks only, never run. |
| Linux | Not compiled. No gnu target or GTK sysroot here; snippets are written from the source. |

I deleted the WebKit data the probe created under `~/Library/WebKit`, `Caches` and `HTTPStorages`.

Version requirements: wry 0.58.2 is edition 2024 and needs rust-version 1.92; tao 0.38 also needs 1.92. On Linux, wry, tao and muda all share gtk 0.19, glib 0.22 and cairo-rs 0.22.11.

---

## (a) One window: a sidebar webview plus many content webviews

### Source facts

**`build_as_child` (lib.rs:1580), macOS** (`wkwebview/mod.rs`)
- Adds a WKWebView as an NSView subview of the window's content view.
- Child autoresizing mask is `ViewMinYMargin`, so the webview stays pinned to the top but never resizes. You must call `set_bounds` on `WindowEvent::Resized`.
- `set_bounds` is a no-op unless the webview is a child. Logical units are points; physical values are divided by `backingScaleFactor`.
- `set_visible` maps to `setHidden`.
- The constructor needs `MainThreadMarker`, otherwise it returns `Err(NotMainThread)`.
- Z-order is subview insertion order. wry has no reorder API; use native `removeFromSuperview` / `addSubview_positioned_relativeTo`.

**`build_as_child`, Windows** (`webview2/mod.rs:121-200`)
- Creates a `WRY_WEBVIEW` child HWND (`WS_CHILD | WS_CLIPCHILDREN`, `HWND_TOP`) plus an `ICoreWebView2Controller`.
- Child webviews do not auto-resize. Only non-child webviews get the parent subclass that handles `WM_SIZE`.
- `set_bounds` does `controller.SetBounds` plus `SetWindowPos(SWP_ASYNCWINDOWPOS)`, with DPI taken from the webview's own HWND.
- `set_visible` does `ShowWindow` plus `controller.SetIsVisible`.
- Each creation blocks: `create_environment` and `create_controller` each spin `webview2_com::wait_with_pump`, which pumps the Win32 message loop (re-entrancy risk).

**Linux**
- `build_as_child` is X11 only. Per webview it creates an `XCreateSimpleWindow`, a foreign GdkWindow, a `gtk::Window` and a `gtk::Box` (`webkitgtk/mod.rs:145-260`). That fails on Wayland and is heavy with many tabs.
- Use `WebViewBuilderExtUnix::build_gtk(&gtk::Fixed)` instead (lib.rs:2077):
  - For a `gtk::Fixed` it calls `set_size_request` and `Fixed::put`.
  - `set_bounds` calls `set_size_request` and `fixed.move_`.
  - `set_visible` calls `show_all` + `queue_resize`, or `hide`.
- tao 0.38 creates a default vertical `gtk::Box`, reachable through `WindowExtUnix::default_vbox()` (`tao/src/platform/unix.rs:83`). You can disable it with `WindowBuilderExtUnix::with_default_vbox(false)`.
- tao runs the GTK main loop itself, so there is no need to call `gtk::init` or pump GTK.

### Hosting skeleton

This is the structure the probe uses; the Linux branch has not been compiled.

```rust
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tao::{dpi::{LogicalPosition, LogicalSize}, event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoopBuilder}, window::WindowBuilder};
use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder};

const SIDEBAR_W: f64 = 260.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w, h).into() }
}

struct Host {
    window: Rc<tao::window::Window>,
    #[cfg(target_os = "linux")]
    fixed: gtk::Fixed,
}

impl Host {
    fn new(window: tao::window::Window) -> Self {
        #[cfg(target_os = "linux")]
        let fixed = {
            use gtk::prelude::*;
            use tao::platform::unix::WindowExtUnix;
            let fixed = gtk::Fixed::new();
            window.default_vbox().unwrap().pack_start(&fixed, true, true, 0);
            fixed.show_all();
            fixed
        };
        Self { window: Rc::new(window), #[cfg(target_os = "linux")] fixed }
    }

    fn build(&self, b: WebViewBuilder<'_>) -> wry::Result<WebView> {
        #[cfg(target_os = "linux")]
        { use wry::WebViewBuilderExtUnix; b.build_gtk(&self.fixed) }
        #[cfg(not(target_os = "linux"))]
        { b.build_as_child(&*self.window) }
    }

    fn content_rect(&self) -> Rect {
        let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        rect(SIDEBAR_W, 0.0, s.width - SIDEBAR_W, s.height)
    }
}
```

In the event loop, on `Resized`, call `sidebar.set_bounds(rect(0, 0, SIDEBAR_W, h))` and loop over every tab calling `tab.set_bounds(host.content_rect())`. When activating a tab, `set_visible(false)` the others, then `set_visible(true)` plus `focus()` on the new one. On Linux, if muda's menubar is packed into the vbox, the Fixed is shorter than `inner_size`; read the real size from `fixed.connect_size_allocate`.

### Gotchas with many webviews
- **`target=_blank` and `window.open` do nothing unless you set `with_new_window_req_handler`**:
  - macOS returns nil.
  - Windows calls `SetHandled(true)` (`webview2/mod.rs:897`).
  - Linux does not connect the `create` signal.

  For a plain new tab, return `Deny` and open a tab. For OAuth popups that need `window.opener`, see `Create` in (d).
- **`window.close()`**: Linux destroys the WebKitWebView and Windows calls `DestroyWindow` on the container. macOS does nothing, because wry does not implement `webViewDidClose`.
- **JS `alert`/`confirm`/`prompt` on macOS**: wry's `WKUIDelegate` does not implement the `runJavaScript*Panel` methods (grep finds nothing), so dialogs are silently dropped. WebView2 and WebKitGTK show their default dialogs. You need a native addition, for example adding the methods to the class at runtime with objc2.
- **No "URL changed" event for SPA `pushState`**: page-load fires only on navigations. Hook `history.pushState`/`replaceState`/`popstate` in an init script and report over IPC, or use native signals: WKWebView `URL` KVO, WebView2 `SourceChanged`, WebKitGTK `notify::uri`.
- **Windows "airspace"**: a child HWND cannot be truly transparent over a sibling HWND, so an Arc-style command bar cannot be a transparent webview over the page. Make it an opaque child, or a borderless top-level popup window. macOS NSView layering allows `with_transparent` overlays. On Linux, overlapping children in a Fixed draw in insertion order; transparency there is uncertain.
- **macOS clipboard shortcuts** (Cmd+C/V/X/A/Z) need an Edit menu with muda predefined items. The wry docs say so, and the probe adds one.
- **Background tabs**:
  - `with_background_throttling(BackgroundThrottlingPolicy::Disabled)` works on macOS 14+ only.
  - Windows: `WebViewExtWindows::set_memory_usage_level(MemoryUsageLevel::Low)` (runtime 114+, otherwise a no-op), and optionally native `ICoreWebView2_3::TrySuspend`.
  - Linux: no throttling API.
  - Whether a hidden webview snapshots correctly is unverified on all three platforms.

---

## (b) Per-space isolation

**macOS**
- `WebContext` is a no-op on macOS: `WebContextImpl` is an empty struct (`web_context.rs:105`).
- Use `WebViewBuilderExtDarwin::with_data_store_identifier([u8;16])` (lib.rs:1648). The code is `match (incognito, os_major >= 14, identifier)` (`wkwebview/mod.rs:289-310`):
  - incognito → `nonPersistentDataStore()`
  - macOS 14+ with an identifier → `dataStoreForIdentifier`
  - everything else → `defaultDataStore()`
- **On macOS 13 and older the identifier is ignored without any error, so every space shares one cookie jar.** You must check the OS version yourself and refuse or degrade spaces.
- RUN, storage layout:
  - Per-space data: `~/Library/WebKit/<bundle-id or exe name>/WebsiteDataStore/<UUID>/`, containing `Cookies/`, `LocalStorage/`, `IndexedDB/`, `CacheStorage/`, `NetworkCache/`, `Origins/`, `HSTS/` and others.
  - Default store: `~/Library/WebKit/<id>/WebsiteData/`, with cookies in `~/Library/HTTPStorages/<id>.binarycookies`.
- Deleting a space: `WebViewExtDarwin::remove_data_store(&uuid, cb)` after dropping all its webviews (otherwise `Error::DataStoreInUse`). `fetch_data_store_identifiers(cb)` lists stores. Both need the main thread and a running event loop.
- Incognito: each `nonPersistentDataStore()` call is a separate store, so incognito tabs do not share a session. To share one, build a `WKWebViewConfiguration` holding a single non-persistent store and a fresh `WKUserContentController`, then pass it with `WebViewBuilderExtMacos::with_webview_configuration`.
- Configuration reuse warning: `CONTROLLER_REF_COUNT` (`wkwebview/mod.rs:112-170`) skips init scripts **and the IPC handler** when the controller is already in use. Reusing one configuration for two tabs breaks the second tab's IPC.

**Windows**
- `WebContext::new(Some(dir))` sets the user data folder (UDF) in `CreateCoreWebView2EnvironmentWithOptions` (`webview2/mod.rs:332-410`).
- Without `with_environment`, **every webview creates a new environment.** Same UDF plus same options share one browser process. Same UDF with different options fails, per the `WebContext::new` docs.
- Recommended layout: one UDF under `%LOCALAPPDATA%`. Grab the environment from the first webview with `WebViewExtWindows::environment()`, then build every tab with `with_environment(env.clone())` and `with_profile_name(space_slug)` (lib.rs:1932). That maps to `ICoreWebView2ControllerOptions::SetProfileName` through `ICoreWebView2Environment10` (`webview2/mod.rs:440-466`): one browser process, isolated cookies and storage per profile.
- Profile names: alphanumeric plus `. _ -` and space, at most 64 chars, not starting or ending with `.` or a space.
- When an environment is passed in, the WebContext data directory is ignored.
- The on-disk profile path is, as far as I know, `<UDF>\EBWebView\<ProfileName>`. Not verified.
- Incognito: `SetIsInPrivateModeEnabled` needs runtime 101.0.1210.39+ and does nothing on older runtimes.
- Never leave the data directory as `None`: WebView2 then defaults to `<exe dir>\<exe>.WebView2`, which is not writable under Program Files.

**Linux**
- `WebContext::new(Some(dir))` builds a `WebsiteDataManager` with base data and cache dir = `dir`, and a cookie jar at **`dir/cookies` in `CookiePersistentStorage::Text`** (Mozilla `cookies.txt` format) (`webkitgtk/web_context.rs:32-50`). That file is easy to back up.
- **Without a context, `new_gtk` makes a fresh `WebContext::default()` per webview** (`webkitgtk/mod.rs:271`): one WebKitWebContext per tab, which is heavy, and downloads and protocols get registered per context. Always create one `WebContext` per space, keep it alive, and build with `WebViewBuilder::new_with_web_context(&mut space.ctx)` (lib.rs:922). The `&mut` borrow ends at `build()`.
- Incognito: each webview gets its own `WebContext::new_ephemeral()` (`webkitgtk/mod.rs:265`), so incognito tabs do not share sessions here either.
- Custom protocols are registered per context. Registering the same scheme twice on one context gives `Error::DuplicateCustomProtocol`, so register only on the first webview of a context, or check `ctx.is_custom_protocol_registered()`.
- Download handlers are also connected per context, once for every webview built on it (`web_context.rs:305`). The default handler is always `Some`. The result is a growing number of handlers that are never disconnected, and the first one registered decides the destination.

```rust
struct Space { id: [u8; 16], ctx: wry::WebContext, #[cfg(windows)] env: Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment>, slug: String }

fn tab_builder<'a>(s: &'a mut Space) -> WebViewBuilder<'a> {
    #[cfg(target_os = "macos")]
    { use wry::WebViewBuilderExtDarwin; let _ = &s.ctx; WebViewBuilder::new().with_data_store_identifier(s.id) }
    #[cfg(target_os = "linux")]
    { WebViewBuilder::new_with_web_context(&mut s.ctx) }
    #[cfg(windows)]
    {
        use wry::WebViewBuilderExtWindows;
        let env = s.env.clone();
        let slug = s.slug.clone();
        let b = WebViewBuilder::new_with_web_context(&mut s.ctx).with_profile_name(slug);
        match env { Some(e) => b.with_environment(e), None => b }
    }
}
```

---

## (c) Cookies: `cookies()`, `cookies_for_url`, `set_cookie`, `delete_cookie`

All four are synchronous and blocking, and all must run on the main thread (`WebView` is `!Send`).

| | macOS | Windows | Linux |
|---|---|---|---|
| Source | `httpCookieStore()` of the webview's data store: the whole space, all domains | `ICoreWebView2_2::CookieManager().GetCookies(null)`: the whole profile | `website_data_manager().cookie_manager()` |
| HttpOnly included | Yes. RUN: github.com/login gave 7 cookies, 3 HttpOnly, 13-48 ms | Yes (`IsHttpOnly`) | Yes (`is_http_only`) |
| How it blocks | Spins `NSRunLoop` in 2 ms steps with a **1 s hard timeout**, then `Err(TimedOut)` (`wkwebview/mod.rs:1586-1612`; `let limit = 1.`) | `wait_with_pump` (pumps Win32, can re-enter), no timeout; `set_cookie`/`delete_cookie` are immediate | `loop { gtk::main_iteration() }` with **no timeout**; if there is no cookie manager the sender is dropped and the loop never ends |
| `cookies_for_url` | Filters `cookies()` by **exact** `cookie.domain() == url.domain()` plus the secure-scheme rule. No parent-domain or path matching | Native `GetCookies(uri)`, correct matching | Native `cookie_manager.cookies(url)` |
| Minimum version | macOS 10.13 | runtime with `ICoreWebView2_2` | `cookies()` links `webkit_cookie_manager_get_all_cookies` by hand, which needs WebKitGTK 2.42+ at link and run time |

**Restoring backups through wry loses data.** The `cookie` crate's `domain()` strips the leading dot (`cookie-0.18.4/src/lib.rs:807-815`), and wry rebuilds cookies with `CookieBuilder` and later sets them from `cookie.domain()`. A `.github.com` domain cookie comes back as a host-only `github.com` cookie. Partitioned (CHIPS) cookies and priority are not represented either.

For session backup, do one of these:
- Snapshot the space's data directory while its webviews are closed.
- Use native cookie objects: `NSHTTPCookie` properties, `ICoreWebView2Cookie`, or the Linux `cookies.txt`.

Run cookie calls from a queued `UserEvent`, never from inside another wry callback that already holds a `RefCell` borrow, because these calls re-enter the run loop.

---

## (d) Eval, IPC, custom protocol and the other handlers (0.58 signatures)

```rust
wv.evaluate_script(js)?;
wv.evaluate_script_with_callback(js, move |json: String| { /* Fn + Send + 'static, runs on the main thread */ })?;
.with_ipc_handler(|req: http::Request<String>| { let src_url = req.uri(); let body = req.body(); })
.with_custom_protocol("app".into(), |id: wry::WebViewId, req: http::Request<Vec<u8>>| -> http::Response<std::borrow::Cow<'static, [u8]>> { todo!() })
.with_asynchronous_custom_protocol("app".into(), |id, req, responder: wry::RequestAsyncResponder| { std::thread::spawn(move || responder.respond(http::Response::new(Vec::<u8>::new()))); })
.with_navigation_handler(|url: String| -> bool { true })
.with_new_window_req_handler(|url: String, f: wry::NewWindowFeatures| -> wry::NewWindowResponse { wry::NewWindowResponse::Deny })
.with_download_started_handler(|url: String, dest: &mut std::path::PathBuf| -> bool { true })
.with_download_completed_handler(|url: String, path: Option<std::path::PathBuf>, ok: bool| {})
.with_document_title_changed_handler(|title: String| {})
.with_on_page_load_handler(|ev: wry::PageLoadEvent, url: String| {})
.with_permission_handler(|k: wry::PermissionKind| wry::PermissionResponse::Default)
```

**Eval semantics**
- The callback is `Fn`, not `FnOnce`. To complete a oneshot, wrap the sender in `Mutex<Option<Sender>>`.
- **macOS and Linux queue an `eval` made before the first commit and drop its callback** (`wkwebview/mod.rs:812-818`, `webkitgtk/mod.rs:783-790`). The callback never fires, so always wait for `PageLoadEvent::Started` and put timeouts on agent calls.
- Results:
  - macOS: `NSJSONSerialization` output. RUN: `({title, n})` gave `{"title":"Example Domain","n":1}`.
  - Windows: `ExecuteScriptWithResult().ResultAsJson`.
  - Linux: `to_json(0)`.
  - **Promises are not awaited.** RUN: `Promise.resolve(42)` returned `""`, and `undefined` returned `""`. JS exceptions also return `""` on macOS and Windows.
- How to get awaited results:
  - macOS: `callAsyncJavaScript:arguments:inFrame:inContentWorld:` through `WebViewExtMacOS::webview()`, in `WKContentWorld::defaultClientWorld`, an isolated world the page cannot tamper with. RUN: returned `{"n":42,"t":"Sign in to GitHub · GitHub","w":"undefined"}`, where `window.ipc` is invisible in that world. Snippet in (e).
  - Linux: `webkit2gtk::WebViewExt::call_async_javascript_function(body, args, Some("agent"), None, None::<&gio::Cancellable>, cb)`. Needs `webkit2gtk = { version = "3.1", features = ["v2_40"] }` in your Cargo.toml (feature unification) and WebKitGTK 2.40+ at runtime.
  - Windows: CDP `Runtime.evaluate {"awaitPromise":true,"returnByValue":true}` through `CallDevToolsProtocolMethod` (snippet in (e)).
  - Portable fallback: an IPC round-trip with a per-request nonce. Treat content-page IPC as untrusted, because any page can call `window.ipc.postMessage`.

**IPC**
- JS side: `window.ipc.postMessage(string)`, injected at document start, page world only.
- macOS accepts only `NSString` bodies; the URI is the posting frame's URL.
- Windows uses `TryGetWebMessageAsString` and `args.Source`. Whether iframes can post on Windows is uncertain.
- Linux always reports the main-frame URI.

**Custom protocol**
- The handler must be `Send + Sync`, but in practice it is called on the main thread. Capture `Arc` state or channels, not `Rc`.
- Origins:
  - macOS and Linux: `app://localhost/`.
  - Windows: rewritten to `http://app.localhost/`, or `https://` with `WebViewBuilderExtWindows::with_https_scheme(true)`.
- Linux request bodies are empty unless you enable wry's `linux-body` feature (WebKitGTK 2.40+).
- Serve the sidebar from `include_bytes!`. `with_html` gives a null origin and is capped at 2 MB on Windows.

**Navigation handler**
- macOS: fires for subframes too.
- Windows: main frame `NavigationStarting` only, including redirects.
- Linux: `decide-policy` NavigationAction.

Do not rely on it as a security boundary.

**`NewWindowResponse::Create { webview }`** must be returned synchronously with a webview the engine will load itself. Do not set a URL on it.
- macOS: build with `with_webview_configuration(features.opener.target_configuration)` and return `Retained::into_super(wv.webview())`. The popup shares the opener's controller, so it has no IPC handler or init scripts of its own, and its messages arrive at the opener's handler.
- Windows: build with `with_environment(features.opener.environment)`, plus the same profile name. That the profile must match is my assumption, not verified. wry already defers the handler through `PostMessage` (`webview2/mod.rs:880`), so building inside it does not deadlock.
- Linux: build with `with_related_view(features.opener.webview)`, still through the space's `WebContext` so protocols and downloads hit the right context.

**Downloads**
- There are no progress events. On macOS the completed path is always `None` (`wkwebview/download.rs`), so keep your own url-to-path map from the started handler.
- For progress you need native APIs: `WKDownload` NSProgress, WebView2 `ICoreWebView2DownloadOperation`, WebKitGTK `received-data`.

**Page load events**
- macOS: `Started` on didCommit, `Finished` on didFinish.
- Windows: `ContentLoading` and `NavigationCompleted`.
- Linux: `Committed` and `Finished`. Note that it calls `webview.uri().unwrap()`.

---

## (e) Screenshots and native escape hatches

**macOS** (RUN: 22 KB PNG in 16-26 ms). Crate versions wry resolves: objc2 0.6.5, block2 0.6.2, objc2-foundation / objc2-app-kit / objc2-web-kit 0.3.2.

```toml
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.6"
block2 = "0.6"
objc2-foundation = { version = "0.3", features = ["NSJSONSerialization", "NSArray", "NSData", "NSDictionary", "NSError", "NSString", "NSValue"] }
objc2-app-kit = { version = "0.3", features = ["NSImage", "NSImageRep", "NSBitmapImageRep", "NSGraphics"] }
objc2-web-kit = { version = "0.3", features = ["WKWebView", "WKSnapshotConfiguration", "WKPDFConfiguration", "WKContentWorld", "WKFrameInfo", "block2", "objc2-app-kit"] }
```
```rust
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::{MainThreadMarker, NSDictionary, NSError, NSJSONSerialization, NSJSONWritingOptions, NSString};
use objc2_web_kit::{WKContentWorld, WKSnapshotConfiguration, WKWebView};
use wry::{WebView, WebViewExtMacOS};

pub fn snapshot_png(webview: &WebView, done: impl Fn(Result<Vec<u8>, String>) + 'static) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let wk: Retained<WKWebView> = Retained::into_super(webview.webview());
    unsafe {
        let config = WKSnapshotConfiguration::new(mtm);
        config.setAfterScreenUpdates(true);
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            if image.is_null() {
                done(Err(if error.is_null() { "snapshot failed".into() } else { (*error).localizedDescription().to_string() }));
                return;
            }
            let png = (*image).TIFFRepresentation()
                .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
                .and_then(|rep| rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()))
                .map(|d| d.to_vec());
            done(png.ok_or_else(|| "encode failed".into()));
        });
        wk.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block);
    }
}

pub fn call_async_js(webview: &WebView, body: &str, done: impl Fn(Result<String, String>) + 'static) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let wk: Retained<WKWebView> = Retained::into_super(webview.webview());
    unsafe {
        let world = WKContentWorld::defaultClientWorld(mtm);
        let block = RcBlock::new(move |v: *mut AnyObject, e: *mut NSError| {
            if !e.is_null() { return done(Err((*e).localizedDescription().to_string())); }
            if v.is_null() { return done(Ok("null".into())); }
            done(NSJSONSerialization::dataWithJSONObject_options_error(&*v, NSJSONWritingOptions::FragmentsAllowed)
                .map(|d| String::from_utf8_lossy(&d.to_vec()).into_owned())
                .map_err(|e| e.localizedDescription().to_string()));
        });
        wk.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(&NSString::from_str(body), None, None, &world, Some(&block));
    }
}
```

Also available on `WKWebView` in objc2-web-kit 0.3.2: `createPDFWithConfiguration_completionHandler`, `createWebArchiveDataWithCompletionHandler`, `findString_withConfiguration_completionHandler`, `setPageZoom`, `interactionState` / `setInteractionState` (back-forward state for session restore), `pauseAllMediaPlayback`, `setCustomUserAgent`, `themeColor`, `setInspectable`.

**Windows** (type-checks for msvc). Add `webview2-com = "0.39"`, `windows-core = "0.62"`, and `windows = { version = "0.62", features = ["Win32_System_Com", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging"] }`.

```rust
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG}};
use windows::Win32::UI::Shell::{IStream_Read, IStream_Reset, IStream_Size, SHCreateMemStream};
use windows_core::HSTRING;
use wry::{WebView, WebViewExtWindows};

pub fn snapshot_png(webview: &WebView, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) -> windows_core::Result<()> {
    let core: ICoreWebView2 = webview.webview();
    let stream = unsafe { SHCreateMemStream(None) }.ok_or_else(windows_core::Error::from_thread)?;
    let s = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |r| {
        let bytes = r.and_then(|()| unsafe {
            IStream_Reset(&s)?;
            let len = IStream_Size(&s)? as usize;
            let mut buf = vec![0u8; len];
            IStream_Read(&s, buf.as_mut_ptr().cast(), len as u32)?;
            Ok(buf)
        });
        done(bytes.map_err(|e| e.message()));
        Ok(())
    }));
    unsafe { core.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) }
}

pub fn cdp(webview: &WebView, method: &str, params: &str, done: impl FnOnce(Result<String, String>) + 'static) -> windows_core::Result<()> {
    let core: ICoreWebView2 = webview.webview();
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |r, json| { done(r.map(|()| json).map_err(|e| e.message())); Ok(()) }));
    unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params), &h) }
}
```

Through `cdp()`, Windows has full per-tab Chrome DevTools Protocol access: `Page.captureScreenshot {captureBeyondViewport:true}` for full-page shots, `Input.dispatchMouseEvent` / `Input.insertText` for trusted input, `Accessibility.getFullAXTree`, `Runtime.evaluate awaitPromise`. Event streams come from `GetDevToolsProtocolEventReceiver`. Playwright could attach through `--remote-debugging-port` passed via `with_additional_browser_args`. If you do that, you must also re-add wry's defaults (`--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection` and the autoplay flag), and you should only do it in a dev mode because it exposes every tab. `CapturePreview` only captures the viewport.

**Linux** (not compiled). Add `webkit2gtk = "3.1"`, `gtk = "0.19"`, and `cairo-rs = { version = "0.22", features = ["png"] }`.

```rust
use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
use wry::WebViewExtUnix;

pub fn snapshot_png(webview: &wry::WebView, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
    webview.webview().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gtk::gio::Cancellable>, move |res| {
        done(res.map_err(|e| e.to_string()).and_then(|surface| {
            let mut out = Vec::new();
            surface.write_to_png(&mut out).map_err(|e| e.to_string())?;
            Ok(out)
        }));
    });
}
```

`SnapshotRegion::FullDocument` captures the full page. `write_to_png` is defined on `cairo::Surface` (`cairo-rs-0.22.11/src/surface_png.rs:131`).

Trusted input on macOS and Linux has no public wry path. JS `click()` produces events with `isTrusted=false`. Native event synthesis (NSEvent to WKWebView `mouseDown:`, GdkEvent through `gtk_main_do_event`) is possible but unverified.

---

## (f) tao event loop, muda menus, global hotkeys (all compile on macOS and Windows)

- `EventLoopBuilder::<UserEvent>::with_user_event().build()` must run on the main thread.
- `event_loop.run(...) -> !`. Values not moved into the closure are never dropped, so a tokio `Runtime` built before `run` stays alive.
- `EventLoopProxy<T>` is `Clone + Send + Sync` when `T: Send`:
  - macOS: `unsafe impl Send/Sync` on `Proxy<T>`.
  - Windows: `event_loop.rs:557`.
  - Linux: wraps a crossbeam `Sender`.
- The probe stores the proxy directly in the rmcp handler struct, with no Mutex.
- Replying to tokio: pass a `tokio::sync::oneshot::Sender` inside the `UserEvent`. RUN: works end-to-end over MCP.

```rust
let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
#[cfg(windows)]
let haccel = std::rc::Rc::new(std::cell::Cell::new(0isize));
#[cfg(windows)]
{
    use tao::platform::windows::EventLoopBuilderExtWindows;
    let haccel = haccel.clone();
    builder.with_msg_hook(move |msg| unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{HACCEL, MSG, TranslateAcceleratorW};
        let msg = &*(msg as *const MSG);
        TranslateAcceleratorW(msg.hwnd, HACCEL(haccel.get() as _), msg) == 1
    });
}
let event_loop = builder.build();
let proxy = event_loop.create_proxy();
let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
rt.spawn(mcp::serve_http(proxy.clone()));

let menu = muda::Menu::new();
let p = proxy.clone();
muda::MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: muda::MenuEvent| { let _ = p.send_event(UserEvent::Menu(e.id.0.clone())); })));
#[cfg(target_os = "macos")] menu.init_for_nsapp();
#[cfg(windows)] { use tao::platform::windows::WindowExtWindows; unsafe { menu.init_for_hwnd(window.hwnd()).unwrap() }; haccel.set(menu.haccel()); }
#[cfg(target_os = "linux")] { use tao::platform::unix::WindowExtUnix; menu.init_for_gtk_window(window.gtk_window(), window.default_vbox()).unwrap(); }

let hk = global_hotkey::GlobalHotKeyManager::new().unwrap();
hk.register(global_hotkey::hotkey::HotKey::new(Some(global_hotkey::hotkey::Modifiers::SUPER | global_hotkey::hotkey::Modifiers::SHIFT), global_hotkey::hotkey::Code::Space)).unwrap();
let hp = proxy.clone();
global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(move |e: global_hotkey::GlobalHotKeyEvent| { let _ = hp.send_event(UserEvent::Hotkey(e.id)); }));
```

- Windows menu accelerators only work if you call `TranslateAcceleratorW` with `menu.haccel()` (muda docs at `items/menu.rs:320`), which is what the msg hook above does.
- macOS needs predefined Edit items for clipboard shortcuts.
- `MenuEvent::set_event_handler` replaces the previous handler, and while a handler is set the `receiver()` channel gets nothing.
- global-hotkey works on Windows, macOS and X11 only, through `x11rb`. There is no Wayland support. Create the manager on the event-loop thread (main thread on macOS).
- For a minimal Linux build, tao's default features include `dbus` (used only for the portal theme lookup, `linux/window.rs:213`). Use `tao = { version = "0.38", default-features = false, features = ["rwh_06", "x11"] }` to drop libdbus.

---

## (g) rmcp 3.17.0: MCP server over stdio and streamable HTTP

Compiled, and RUN over HTTP against `initialize`, `tools/list` and `tools/call`.

```toml
rmcp = { version = "3.17", default-features = false, features = ["server", "macros", "transport-io", "transport-streamable-http-server"] }
schemars = "1"
axum = "0.8"
tokio = { version = "1", features = ["rt-multi-thread", "macros", "net", "sync", "io-std"] }
```

`default-features = false` drops `chrono`; the rmcp README cites RUSTSEC-2026-0543. rmcp pins `schemars = "1.0"` (resolves to 1.2.3) and re-exports it as `rmcp::schemars`.

API changes from older rmcp versions you may have seen:
- `ContentBlock` replaces `Content`.
- `ServerConfig` is what `get_info` returns.
- `Parameters` and `Json` live in `rmcp::handler::server::wrapper`.
- `#[tool_handler]` calls `Self::tool_router()` by default, so no router field is needed.

```rust
use rmcp::{ErrorData, ServerHandler, ServiceExt,
    handler::server::wrapper::{Json, Parameters},
    model::{CallToolResult, ContentBlock}, schemars::JsonSchema, tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager}};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct Browser { proxy: tao::event_loop::EventLoopProxy<UserEvent> }

#[derive(Deserialize, JsonSchema)]
pub struct OpenArgs { #[schemars(description = "Absolute URL")] pub url: String }
#[derive(Deserialize, JsonSchema)]
pub struct EvalArgs { pub tab: u32, pub js: String }
#[derive(Serialize, JsonSchema)]
pub struct EvalOut { pub json: String }

#[tool_router]
impl Browser {
    #[tool(description = "Open a URL in a new tab", annotations(open_world_hint = true))]
    async fn open_tab(&self, Parameters(a): Parameters<OpenArgs>) -> Result<CallToolResult, ErrorData> {
        self.proxy.send_event(UserEvent::OpenTab { url: a.url }).map_err(|_| ErrorData::internal_error("event loop closed", None))?;
        Ok(CallToolResult::success(vec![ContentBlock::text("ok")]))
    }
    #[tool(description = "Evaluate JavaScript in a tab")]
    async fn eval(&self, Parameters(a): Parameters<EvalArgs>) -> Result<Json<EvalOut>, ErrorData> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.proxy.send_event(UserEvent::Eval { tab: a.tab, js: a.js, reply: tx }).map_err(|_| ErrorData::internal_error("closed", None))?;
        let json = tokio::time::timeout(std::time::Duration::from_secs(10), rx).await
            .map_err(|_| ErrorData::internal_error("timeout", None))?.map_err(|_| ErrorData::internal_error("dropped", None))?;
        Ok(Json(EvalOut { json }))
    }
}

#[tool_handler(name = "browser", instructions = "Drive the browser")]
impl ServerHandler for Browser {}

pub async fn serve_stdio(b: Browser) -> Result<(), String> {
    b.serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?.waiting().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn serve_http(proxy: tao::event_loop::EventLoopProxy<UserEvent>) -> Result<(), String> {
    let svc = StreamableHttpService::new(move || Ok(Browser { proxy: proxy.clone() }), std::sync::Arc::new(LocalSessionManager::default()), StreamableHttpServerConfig::default());
    let app = axum::Router::new().nest_service("/mcp", svc);
    let l = tokio::net::TcpListener::bind("127.0.0.1:47823").await.map_err(|e| e.to_string())?;
    axum::serve(l, app).await.map_err(|e| e.to_string())
}
```

RUN results:
- `Json<T>` produced an `outputSchema` plus `structuredContent`.
- `Parameters<T>` produced an `inputSchema` (draft 2020-12).
- With the probe's client sending protocol `2025-06-18`, the default config replied with an `mcp-session-id` header and SSE framing.

Gotchas:
- `StreamableHttpServerConfig` has private fields, so struct-update syntax fails. Use `Default` plus the builders: `with_allowed_hosts`, `with_allowed_origins`, `enforce_origin_validation`, `with_json_response`, `with_legacy_session_mode`, `with_cancellation_token`, `with_max_request_body_bytes`.
- Defaults: allowed hosts `localhost` / `127.0.0.1` / `::1` (DNS-rebinding guard), Origin check off, `legacy_session_mode: true`. Protocol `2026-07-28` is always stateless (SEP-2567).
- Add your own bearer-token axum layer, with a 0600 token file, and enable origin validation.
- Combining routers needs parentheses: `#[tool_handler(router = (Self::tool_router() + Self::other_router()))]`. Without them the macro mis-expands into type errors (I hit this).
- Async tool bodies must be `Send`, or enable the `local` feature.
- On stdio, write nothing to stdout except protocol frames.
- Skills: rmcp 3.17 ships SEP-2640 skills, with `skills-fs` providing `SkillCatalog::from_dir` and `skill://` resources. You can serve the browser's skills over MCP as well as installing `SKILL.md` files.
- Suggested shape: one binary with subcommands. `app` is the GUI. `app mcp` is a stdio bridge to the running GUI over a Unix socket or named pipe, or the HTTP endpoint, and launches the GUI if it is not running. `app tab ls` and similar are the CLI.

---

## (h) Release profile and measured size

```toml
[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

Measured on macOS arm64 for the full probe (wry, tao, muda, global-hotkey, tokio multi-thread, axum 0.8, rmcp 3.17 server and HTTP, objc2 snapshot code):

| Setting | Size |
|---|---|
| `opt-level = "s"` | 2,300,976 bytes (2.3 MB) |
| `opt-level = "z"` | 2,049,424 bytes (2.05 MB) |

- The binary links only system frameworks (WebKit, AppKit, and so on), checked with `otool -L`.
- I could not measure `opt-level = 3`: the build was killed with SIGTERM (exit 143) in this environment.
- Windows and Linux sizes are not measured. I expect a similar 2-4 MB; this is an estimate.
- A universal macOS binary roughly doubles the size.
- `panic = "abort"` means panics inside webview callbacks kill the process.
- Further savings:
  - Drop axum and serve `StreamableHttpService` with hyper-util directly (it implements a `tower::Service`).
  - Use a current-thread tokio runtime.
  - Nightly `-Zbuild-std` with `panic_immediate_abort`.
  - Avoid UPX: antivirus false positives on Windows, and it interferes with macOS notarization.
- RAM and CPU are dominated by the system webview processes, not by this binary.

---

## (i) Platform build and runtime dependencies

**Linux**
- Debian/Ubuntu: `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev` (pulls in libgtk-3-dev, libsoup-3.0-dev, libjavascriptcoregtk-4.1-dev). Add `libdbus-1-dev` if tao's default `dbus` feature is on.
- Fedora: `gtk3-devel webkit2gtk4.1-devel`. Arch: `webkit2gtk-4.1`.
- `libxdo` is not needed: muda 0.22's Linux deps are just gtk and libc.
- Runtime: WebKitGTK 2.42+ for `cookies()`, 2.40+ for async JS and `linux-body`.
- For a real browser you also need GStreamer plugins (`gstreamer1.0-plugins-good`, `-bad`, `gstreamer1.0-libav`) or video and MSE fail. This is general WebKitGTK knowledge, not from these crates.
- A widely reported workaround for blank windows on some NVIDIA/DMABUF setups is `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Not verified here.
- Prefer `build_gtk` over `build_as_child` so Wayland works.

**Windows**
- With `target_env = "msvc"`, `webview2-com-sys` statically links `WebView2LoaderStatic.lib` (`webview2-com-sys-0.39.1/src/lib.rs:15-22`), so there is no DLL to ship. The `-gnu` target needs `WebView2Loader.dll` next to the exe.
- The WebView2 Evergreen runtime ships with Windows 11 and current Windows 10. Check `wry::webview_version()` at startup and run the Evergreen bootstrapper if it is missing (LTSC and Server editions).
- tao initializes OLE as STA. Do not `CoInitializeEx(MULTITHREADED)` on the UI thread (`tao/src/platform/windows.rs:295-301`).
- Runtime-gated features:

| Feature | Minimum runtime |
|---|---|
| user agent | 86 |
| incognito, theme | 101.0.1210.39 |
| memory usage level | 114 |
| browser extensions | 120 |
| scrollbar style | 125 |

**macOS**
- Data store identifiers (spaces), background throttling and the proxy config (`mac-proxy` feature) all need macOS 14+.
- The `devtools` feature calls private APIs, so do not enable it for App Store builds.

---

### Unverified items (flagged above)
- Linux snippets were not compiled.
- Windows code type-checks but was never run.
- Snapshots of hidden or background tabs on all three platforms.
- WebView2 profile directory path, and whether `Create` popups need a matching profile.
- Windows iframe IPC.
- Exact `undefined` eval output on Windows and Linux.
- Wayland global shortcuts would need the xdg-desktop-portal GlobalShortcuts API (for example the `ashpd` crate); not checked.