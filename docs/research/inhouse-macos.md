# In-house macOS platform layer (objc2, no wry/tao)

Status: research and design, December 2026. Scope: everything between our Rust core and AppKit/WebKit on macOS: app bootstrap and run loop, windows, menus, `WKWebView` creation and every delegate we need, the hidden background host for agent tabs, snapshots/PDF/recording, content blocking, our UI scheme, OS crypto/keychain/compression, and default-browser registration. Dependency policy applies: only thin OS binding crates (objc2 family, block2) plus serde/serde_json.

How this was checked:

- **(header)**: read from the Xcode SDK headers on the build Mac (`MacOSX.sdk`, SDK 27.2) for exact selector names and `API_AVAILABLE` versions.
- **(crate)**: read from local crate sources: `objc2 0.6.5`, `objc2-foundation 0.3.2`, `objc2-app-kit 0.3.2`, `objc2-web-kit 0.3.2`, `objc2-core-foundation 0.3.2`, `block2 0.6.2`, plus wry 0.58.2 / tao 0.38.0 as reference for call patterns.
- **(probed)**: verified by running small Objective-C probe programs against the system WebKit on macOS 27.2.1 (build 26B131), arm64, in December 2026. Probe sources were local scratch programs, not committed. Objective-C was used only because it compiles in one `clang` line; every call maps 1:1 to an objc2 call.
- **(verify)**: behaviour I am not certain about. Needs a spike before we depend on it.
- **(SPI)**: private WebKit API. Must be guarded with `respondsToSelector:` and must have a fallback.

---

## 1. Decisions at a glance

| Topic | Decision |
|---|---|
| Minimum macOS | **macOS 14.0 (Sonoma)**. Needed for `WKWebsiteDataStore dataStoreForIdentifier:` (per-space persistent stores), `WKPreferences.inactiveSchedulingPolicy`, `WKWebsiteDataStore.proxyConfigurations`, `WKHTTPCookieStore setCookiePolicy:`. Everything else we use is 11.x to 13.3. macOS 26/27 extras are runtime-gated. |
| Crates | `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-web-kit`, `objc2-core-foundation`, `block2`. Decision needed: also allow same-family generated bindings `objc2-av-foundation`, `objc2-core-media`, `objc2-core-video`, `objc2-core-graphics`, `objc2-security` (same author, same generator, same "thin binding" nature). If not allowed, hand-write `extern "C"` blocks for the ~40 C functions we call (listed in section 13). |
| Run loop | `NSApplication::run()` owns the main thread. Other threads (MCP socket, CLI socket, recorder) post closures to main with `dispatch_async_f(&_dispatch_main_q, ...)` (libSystem, no crate). Alternative with coalescing: a version-0 `CFRunLoopSource` added to `kCFRunLoopCommonModes`. Never spin nested run loops for synchronous results. |
| Window | `Titled | Closable | Miniaturizable | Resizable | FullSizeContentView`, `titlebarAppearsTransparent = YES`, `titleVisibility = Hidden`, `tabbingMode = Disallowed`. Traffic lights stay native; optional inset by moving `standardWindowButton:` frames (tao pattern) re-applied on resize and fullscreen exit. |
| Browser chrome | Our UI is HTML in its own `WKWebView` served from `orbweave://` via `WKURLSchemeHandler`. Page tabs are sibling `WKWebView`s. Window drag from HTML via `-[NSWindow performWindowDragWithEvent:]`. |
| Menus | Real `NSMenu` main menu built from the command registry. Edit menu uses nil-targeted standard selectors (`copy:`, `paste:`, ...) so the first responder (`WKWebView`) handles them. Our commands go through one `OrbweaveMenuTarget` class whose action reads `NSMenuItem.tag` -> command id. |
| Data stores | Space = `WKWebsiteDataStore::dataStoreForIdentifier(uuid)`. Same UUID returns the same object **(probed)**. Private windows = `nonPersistentDataStore`. Agent background tabs use the same store object as the user's space, so they are logged in. |
| Agent JS | All agent code in `WKContentWorld::worldWithName("agent")`. Page world cannot see it **(probed)**. Calls via `callAsyncJavaScript:arguments:inFrame:inContentWorld:completionHandler:` which awaits promises **(probed)**. Messages from agent world via `addScriptMessageHandlerWithReply:contentWorld:name:`. |
| Background host | One borderless `NSWindow` per host, ordered in but positioned off-screen (or `alphaValue = 0`), `ignoresMouseEvents`, plus **(SPI)** `-[WKWebView _setWindowOcclusionDetectionEnabled:NO]` on every hosted web view. Result: `document.visibilityState == "visible"`, rAF at about 57 to 60 fps, timers unthrottled, 8 parallel tabs for 45 s with no degradation **(probed)**. Without the SPI every invisible variant is treated as hidden (rAF 0, timers 1 Hz) **(probed)**. |
| Screenshots | `takeSnapshotWithConfiguration:` works for any web view, even one with no window at all **(probed)**. Roughly 100 snapshots/s at 2560x1600 sequentially **(probed)**. It does **not** render outside the viewport (area beyond is white) **(probed)**, so full-page = temporarily resize the view inside the hidden host, or `createPDFWithConfiguration:` (gives the whole page as one PDF page) **(probed)**. |
| Recording | Snapshot frames at a fixed 30 Hz -> `CVPixelBuffer` (BGRA) -> `AVAssetWriterInputPixelBufferAdaptor` -> H.264 `.mp4`. End-to-end verified (High profile, 1280x800, 150 frames) **(probed)**. No screen-recording permission needed. |
| Native input | `NSEvent mouseEventWithType:...` / `keyEventWithType:...` sent directly to the `WKWebView` (`mouseDown:`, `keyDown:`) produces `isTrusted == true` events, also in the hidden host **(probed)**. |
| Encryption | Files/bundles: Apple Encrypted Archive (`AEAContextCreateWithProfile(AEA_PROFILE__HKDF_SHA256_AESCTR_HMAC__SCRYPT__NONE)` + `AEA_CONTEXT_FIELD_PASSWORD`), C API in `libAppleArchive`, round-trip verified **(probed)**. Small secrets: Keychain `SecItemAdd`/`SecItemCopyMatching`. Random: `SecRandomCopyBytes`. CryptoKit is Swift-only, not usable. |
| Compression | Compression framework `compression_encode_buffer` / `compression_stream_*` (LZFSE, LZ4, LZMA, raw DEFLATE, Brotli). For gzip/zlib containers and CRC32 use the system `libz` (`/usr/lib/libz.dylib`, an OS library). |
| Default browser | Info.plist declares `http`/`https` URL types and HTML document types; set via `-[NSWorkspace setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:]` (macOS 12) for both schemes. `LSSetDefaultHandlerForURLScheme` is marked to-be-deprecated. Receive URLs via `application:openURLs:`. |

---

## 2. Crates, linking, threading rules

### 2.1 Cargo

```toml
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.6"
block2 = "0.6"
objc2-foundation = { version = "0.3", default-features = false, features = ["std", "NSString", "NSURL", "NSURLRequest", "NSData", "NSDictionary", "NSArray", "NSUUID", "NSError", "NSNumber", "NSValue", "NSGeometry", "NSProcessInfo", "NSHTTPCookie", "NSURLResponse", "NSKeyValueCoding", "NSObjCRuntime", "NSProgress", "block2"] }
objc2-app-kit = { version = "0.3", default-features = false, features = ["std", "NSApplication", "NSResponder", "NSWindow", "NSView", "NSMenu", "NSMenuItem", "NSEvent", "NSImage", "NSScreen", "NSGraphics", "NSRunningApplication", "NSWorkspace", "NSOpenPanel", "NSSavePanel", "NSPanel", "NSAlert", "NSButton", "NSControl", "NSColor", "NSVisualEffectView", "NSPasteboard", "block2", "objc2-core-foundation"] }
objc2-web-kit = { version = "0.3", default-features = false, features = ["std", "block2", "objc2-app-kit", "objc2-core-foundation", "WKWebView", "WKWebViewConfiguration", "WKPreferences", "WKWebpagePreferences", "WKWebsiteDataStore", "WKHTTPCookieStore", "WKUserContentController", "WKUserScript", "WKContentWorld", "WKScriptMessage", "WKScriptMessageHandler", "WKScriptMessageHandlerWithReply", "WKNavigation", "WKNavigationAction", "WKNavigationResponse", "WKNavigationDelegate", "WKUIDelegate", "WKFrameInfo", "WKSecurityOrigin", "WKWindowFeatures", "WKOpenPanelParameters", "WKDownload", "WKDownloadDelegate", "WKSnapshotConfiguration", "WKPDFConfiguration", "WKFindConfiguration", "WKFindResult", "WKContentRuleList", "WKContentRuleListStore", "WKURLSchemeHandler", "WKURLSchemeTask", "WKBackForwardList", "WKBackForwardListItem", "WKError"] }
objc2-core-foundation = { version = "0.3", default-features = false, features = ["std", "CFRunLoop", "CFCGTypes"] }
```

Feature names follow the generated file names in `objc2-web-kit-0.3.2/src/generated/` **(crate)**. Default features of the objc2 framework crates enable everything, which bloats compile time; turn them off and list what we use.

`objc2-web-kit 0.3.2` was generated from an older SDK: it has macOS 26 items like `isBlockedByScreenTime` and `fetchDataOfTypes:` on `WKWebsiteDataStore`, but not the macOS 27 classes (`WKJSHandle`, `WKDOMNodeSnapshot`, `WKContentWorldConfiguration`, `-[WKWebView loadURL:]`). Call those with `msg_send!` and `AnyClass::get(c"WKJSHandle")` checks.

### 2.2 Linking

Frameworks are linked by the objc2 crates. We add by hand only what has no crate:

```rust
#[link(name = "AppleArchive")] unsafe extern "C" {}   // libAppleArchive.dylib (AEA*)
#[link(name = "z")] unsafe extern "C" {}              // system zlib, optional
#[link(name = "compression")] unsafe extern "C" {}    // libcompression.dylib
#[link(name = "Security", kind = "framework")] unsafe extern "C" {}
#[link(name = "AVFoundation", kind = "framework")] unsafe extern "C" {}
#[link(name = "CoreMedia", kind = "framework")] unsafe extern "C" {}
#[link(name = "CoreVideo", kind = "framework")] unsafe extern "C" {}
```

libdispatch, CommonCrypto (`CC_*`, `CCCrypt`, `CCRandomGenerateBytes`) and `arc4random_buf` live in libSystem and need no link attribute.

### 2.3 Threading rules (these drive the architecture)

- Every AppKit and WebKit object is main-thread-only. objc2 enforces it with `MainThreadMarker` (`MainThreadMarker::new()` returns `None` off main) and `#[thread_kind = MainThreadOnly]` classes.
- All WebKit completion handlers run on the main thread.
- So: the Rust core keeps a `Platform` handle that is `!Send`; every command that touches a tab is executed on main. Background threads only do I/O and CPU-heavy work (PNG/JPEG encoding with ImageIO, `AVAssetWriterInput` appends, AEA encryption, JSON parsing).
- objc2 callbacks are `extern "C-unwind"`; a Rust panic in a delegate method unwinds into Objective-C frames. Release profile uses `panic = "abort"` (workspace `Cargo.toml`), which is the safe choice. In debug, wrap delegate bodies in `std::panic::catch_unwind` and log.

---

## 3. NSApplication bootstrap and run loop integration

### 3.1 Bootstrap

```rust
use objc2::{define_class, msg_send, rc::Retained, runtime::ProtocolObject, MainThreadOnly, DefinedClass};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate};
use objc2_foundation::{MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSURL};

struct AppIvars { /* Rc<Core> etc. */ }

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveAppDelegate"]
    #[ivars = AppIvars]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationWillFinishLaunching:))]
        fn will_finish(&self, _n: &NSNotification) { /* install main menu here */ }

        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish(&self, _n: &NSNotification) { /* open windows, start IPC threads */ }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) { /* section 14 */ }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn last_window(&self, _app: &NSApplication) -> bool { false }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restore(&self, _app: &NSApplication) -> bool { true }
    }
);

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate: Retained<AppDelegate> = {
        let this = AppDelegate::alloc(mtm).set_ivars(AppIvars { });
        unsafe { msg_send![super(this), init] }
    };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
```

Notes:

- `NSApplication::run` never returns normally (terminate calls `exit`). Persist state in `applicationWillTerminate:` or, better, continuously.
- A bare binary (not inside `.app`) works for development: the probes ran this way. Bundle-only features: default browser registration, URL events from other apps, Keychain data protection, notifications, proper Dock icon. Ship as `.app` (see `packaging-distribution.md`).
- `NSApplicationActivationPolicy::Accessory` is useful for a headless agent mode (no Dock icon, no menu bar), still with real `NSWindow`s for the hidden host.

### 3.2 Posting work to the main thread

Option A (recommended): libdispatch main queue, no crate, no blocks.

```rust
use std::ffi::c_void;

unsafe extern "C" {
    static _dispatch_main_q: c_void;   // dispatch_get_main_queue() is a macro for &_dispatch_main_q
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

pub fn run_on_main(job: Box<dyn FnOnce() + Send>) {
    extern "C" fn trampoline(ctx: *mut c_void) {
        let job: Box<Box<dyn FnOnce() + Send>> = unsafe { Box::from_raw(ctx.cast()) };
        job();
    }
    let ctx = Box::into_raw(Box::new(job)).cast();
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, ctx, trampoline) };
}
```

The main queue is drained by the main run loop in the common modes, so jobs still run while the user drags a window edge (`NSEventTrackingRunLoopMode`) or a menu is open, and while an `NSAlert`/`NSOpenPanel` runs modally (`NSModalPanelRunLoopMode`) **(verify the modal case)**.

Option B: a `CFRunLoopSource` (what tao does, `tao/src/platform_impl/macos/event_loop.rs`). Gives one wake-up for N queued commands. `objc2-core-foundation` marks `CFRunLoopSource` as not thread-safe at the type level, but `CFRunLoopSourceSignal` and `CFRunLoopWakeUp` are documented thread-safe, so wrap the raw pointer in a newtype with `unsafe impl Send`.

```rust
let mut ctx = CFRunLoopSourceContext { version: 0, info: ptr::null_mut(), retain: None, release: None,
    copyDescription: None, equal: None, hash: None, schedule: None, cancel: None, perform: Some(drain_queue) };
let source = unsafe { CFRunLoopSource::new(None, 0, &mut ctx) }.unwrap();
CFRunLoop::main().unwrap().add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
// any thread: push to Mutex<VecDeque<Command>>, then
source.signal(); CFRunLoop::main().unwrap().wake_up();
```

### 3.3 Our command queue shape

```
 MCP socket thread ─┐
 CLI socket thread ─┼─> run_on_main(|| registry.dispatch(cmd, reply_tx))   (main thread)
 UI webview message ┘          │
                               ├─ sync work (AppKit calls) -> reply_tx.send(result)
                               └─ async WebKit call: store reply_tx in the completion block,
                                  block fires later on main -> reply_tx.send(result)
```

- Replies go back over a `std::sync::mpsc::Sender` owned by the socket thread. The main thread never blocks on anything.
- Do not copy wry's pattern of pumping `NSRunLoop acceptInputForMode:beforeDate:` while waiting for a WebKit callback (`wry/src/wkwebview/mod.rs` around line 1590). Re-entrancy from a nested run loop breaks invariants and stalls when called during tracking modes.
- Each async WebKit call gets a Rust-side timeout (a `dispatch_after_f` on main that fails the request if the completion has not fired). `callAsyncJavaScript` has no built-in timeout, and a navigation during a call can leave it without a useful result **(probed: the call in probe 4 produced no visible result when a navigation started 0 ms later; delaying the navigation by 500 ms fixed it)**.

### 3.4 App Nap and process priority

- In the probes our process ran as a non-active accessory app for 45 s with full-speed hidden-host tabs and no App Nap effect **(probed)**. App Nap can still engage after longer idle periods **(verify for multi-minute agent runs)**. While any agent task is running, hold an activity:

```rust
let reason = NSString::from_str("agent tasks running");
let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
    NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, &reason);
// keep `token` (Retained<ProtocolObject<dyn NSObjectProtocol>>) alive; endActivity: when idle
```

- WebContent processes are separate; their priority follows WebKit's view visibility logic (section 9), not our App Nap state.

---

## 4. Windows

### 4.1 Main browser window

```rust
let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable
          | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(
    mtm.alloc(), frame, style, NSBackingStoreType::Buffered, false) };
unsafe { window.setReleasedWhenClosed(false) };         // we own it via Retained
window.setTitlebarAppearsTransparent(true);
window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
window.setTabbingMode(NSWindowTabbingMode::Disallowed); // no native AppKit tabs
window.setMinSize(NSSize::new(480.0, 320.0));
window.setFrameAutosaveName(&NSString::from_str("main"));
window.setDelegate(Some(ProtocolObject::from_ref(&*window_delegate)));
window.makeKeyAndOrderFront(None);
```

- `FullSizeContentView` makes the content view extend under the titlebar; the traffic lights draw on top of our HTML chrome. Leave about 78 pt on the left of the tab strip for them.
- Moving the traffic lights (to vertically center them in a taller toolbar): get the three buttons with `standardWindowButton(NSWindowButton::CloseButton/MiniaturizeButton/ZoomButton)`, resize their container (`close.superview().superview()`), and `setFrameOrigin` on each. AppKit resets them on title change, fullscreen exit and some resizes, so re-apply from `windowDidResize:` and `windowDidExitFullScreen:`. Reference: `tao-0.38.0/src/platform_impl/macos/view.rs` `inset_traffic_lights` **(crate)**. This touches private view hierarchy shape (not private API) and can change between releases **(verify on each major macOS)**.
- Alternative with less fragility: add an empty `NSToolbar` and set `window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact)` or `Unified`; AppKit then centers the buttons in a 38/52 pt bar.
- Window dragging from our HTML chrome: the UI web view consumes mouse events, so the UI JS sends `{"cmd":"window.drag"}` on `mousedown` in a drag region; the handler calls `window.performWindowDragWithEvent(&NSApp.currentEvent())` (macOS 10.11) while the mouse-down event is still current. Double-click in the drag region should call `performZoom:` (or honor the user's "double-click title bar" defaults key `AppleActionOnDoubleClick`).
- Background material: an `NSVisualEffectView` (`material = .UnderWindowBackground` or `.Sidebar`, `blendingMode = BehindWindow`) behind a transparent UI web view (`drawsBackground` is KVC-private in wry; public alternative is `underPageBackgroundColor` plus a transparent page background) **(verify transparency without the private key)**.

### 4.2 Window delegate methods we implement

`windowShouldClose:` (ask core: unsaved forms, active agent tasks), `windowWillClose:`, `windowDidResize:`, `windowDidBecomeKey:` / `windowDidResignKey:` (focus routing for agent vs user), `windowDidChangeOcclusionState:` (we pause our own UI animations when occluded), `windowDidEnterFullScreen:` / `windowDidExitFullScreen:` (traffic lights, layout).

### 4.3 Tab view layout

- Content view = plain `NSView`. Children: UI web view (chrome) and the active page web view positioned below the toolbar. Inactive page web views of this window are removed from the window and parked in the hidden host (section 9) or `setHidden(true)`.
- `setHidden(true)` in a visible window makes WebKit treat the page as hidden: rAF stops and timers drop to about 1 Hz **(probed, case M)**. That is the right behaviour for normal user background tabs (battery) and the wrong one for agent tabs, which must move to the hidden host instead.
- Re-parenting a live `WKWebView` between windows (`removeFromSuperview` then `addSubview:`) keeps the page alive: no reload, same JS heap **(probed: a random id stored in `window` survived the move)**.

---

## 5. Native menus

### 5.1 Why a real menu is required

Without a main menu containing an Edit menu with the standard selectors, Cmd-C/Cmd-V/Cmd-A/Cmd-Z do nothing in `WKWebView` text fields, because key equivalents are resolved through `NSMenu` and then sent nil-targeted along the responder chain.

### 5.2 Structure

| Menu | Items (title, selector, key equivalent) |
|---|---|
| App | About (`orderFrontStandardAboutPanel:`), Settings... (`performCommand:` tag, `,`), Services (`NSApp.setServicesMenu`), Hide (`hide:`, `h`), Hide Others (`hideOtherApplications:`, `h` + Option), Show All (`unhideAllApplications:`), Quit (`terminate:`, `q`) |
| File | New Tab (`t`), New Window (`n`), New Private Window (`N` = Shift), Open Location (`l`), Close Tab (`w`), Close Window (`W`), Reopen Closed Tab (`T`), Print (`p`), Save Page As (`s`), Export as PDF |
| Edit | Undo (`undo:`, `z`), Redo (`redo:`, `Z`), Cut (`cut:`, `x`), Copy (`copy:`, `c`), Paste (`paste:`, `v`), Paste and Match Style (`pasteAsPlainText:`, `V` + Option), Delete (`delete:`), Select All (`selectAll:`, `a`), Find (`f`), Find Next (`g`), Find Previous (`G`), Start Dictation / Emoji & Symbols are auto-added by AppKit to a menu titled "Edit" |
| View | Reload (`r`), Force Reload (`R`), Zoom In (`+`), Zoom Out (`-`), Actual Size (`0`), Enter Full Screen (`toggleFullScreen:`, `f` + Control), Developer Tools (`i` + Option) |
| History / Bookmarks | from registry |
| Agent | Run task, Stop all agents, Show agent tabs, Record, from registry |
| Window | Minimize (`performMiniaturize:`, `m`), Zoom (`performZoom:`), Bring All to Front (`arrangeInFront:`); set as `NSApp.setWindowsMenu` so AppKit lists windows |
| Help | set as `NSApp.setHelpMenu` to get the search field |

Key equivalent strings are lower-case for plain Cmd, upper-case means Shift is implied. Set extra modifiers with `setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option)`.

### 5.3 One command registry, one menu target

```rust
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveMenuTarget"]
    #[ivars = MenuIvars]          // Rc<CommandRegistry>
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(performCommand:))]
        fn perform_command(&self, sender: &NSMenuItem) {
            let id = CommandId(sender.tag() as u32);
            self.ivars().registry.invoke_from_menu(id);
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, item: &NSMenuItem) -> bool {
            self.ivars().registry.is_enabled(CommandId(item.tag() as u32))
        }
    }
);

fn item(mtm: MainThreadMarker, title: &str, action: Option<Sel>, key: &str) -> Retained<NSMenuItem> {
    unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(
        mtm.alloc(), &NSString::from_str(title), action, &NSString::from_str(key)) }
}
// registry command: item(mtm, "New Tab", Some(sel!(performCommand:)), "t") then setTarget(Some(&target)), setTag(id)
// standard edit item: item(mtm, "Copy", Some(sel!(copy:)), "c") with no target (nil-targeted)
```

- Each `Command` in the registry carries: id, title, optional `KeyBinding`, menu placement, MCP tool name, CLI path, enabled predicate. The menu builder, the MCP tool list and the CLI parser are all generated from the same table, which is how "every human action also has an MCP tool and CLI command" is enforced.
- Rebuild or patch titles (for example "Mute Tab"/"Unmute Tab") in `menuNeedsUpdate:` of an `NSMenuDelegate`, not on every state change.
- Key routing with `WKWebView` focused: AppKit first offers the key-equivalent to the view hierarchy (`performKeyEquivalent:`); `WKWebView` forwards it to the page, and if the page does not handle it WebKit re-sends it so that the main menu fires **(verify exact ordering: a page that calls `preventDefault()` on Cmd-key events may swallow some shortcuts; Safari reserves Cmd-W/Cmd-T/Cmd-L etc.)**. If needed, reserve browser shortcuts in an `NSEvent addLocalMonitorForEventsMatchingMask:handler:` that runs before dispatch.

---

## 6. WKWebView creation

### 6.1 Configuration per tab

```rust
let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
unsafe {
    cfg.setWebsiteDataStore(&space.data_store);           // shared per space (6.2)
    cfg.setUserContentController(&space_or_tab_ucc);      // see 6.3
    cfg.setApplicationNameForUserAgent(Some(ns_string!("Version/27.0 Safari/605.1.15")));
    cfg.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None); // per policy
    cfg.setUpgradeKnownHostsToHTTPS(true);                // macOS 11.3 era
    cfg.setAllowsInlinePredictions(false);                // macOS 14
    cfg.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*scheme)), ns_string!("orbweave"));
    let prefs = cfg.preferences();
    prefs.setElementFullscreenEnabled(true);              // macOS 12.3
    prefs.setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::Throttle); // macOS 14, see 9.4
    prefs.setFraudulentWebsiteWarningEnabled(true);
    let page_prefs = cfg.defaultWebpagePreferences();
    page_prefs.setPreferredContentMode(WKContentMode::Desktop);
}
let web = unsafe { WKWebView::initWithFrame_configuration(mtm.alloc(), frame, &cfg) };
unsafe {
    web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*nav_delegate)));
    web.setUIDelegate(Some(ProtocolObject::from_ref(&*ui_delegate)));
    web.setAllowsBackForwardNavigationGestures(true);
    web.setAllowsMagnification(true);
    if dev_mode { web.setInspectable(true); }            // macOS 13.3
}
```

- The configuration is copied at init. Changing it later has no effect on that web view; per-tab changes go through `WKWebpagePreferences` in `decidePolicyForNavigationAction:preferences:decisionHandler:` (macOS 10.15).
- `WKProcessPool` is deprecated since macOS 12: "Creating and using multiple instances of WKProcessPool no longer has any effect" **(header)**. Do not use it.
- `WKWebView.handlesURLScheme("http")` returns YES; registering a scheme handler for a scheme WebKit handles throws. We cannot intercept http(s) with `WKURLSchemeHandler`.

### 6.2 Data stores and spaces

| Need | API | Min macOS |
|---|---|---|
| Default (Safari-like shared) store | `WKWebsiteDataStore::defaultDataStore(mtm)` | 10.11 |
| Per-space persistent store | `WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID, mtm)` | 14.0 |
| Delete a space | `WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler` (fails if any web view still uses it) | 14.0 |
| List spaces on disk | `WKWebsiteDataStore::fetchAllDataStoreIdentifiers` | 14.0 |
| Private window | `WKWebsiteDataStore::nonPersistentDataStore(mtm)` (one instance per private window group) | 10.11 |
| Per-store proxy | `proxyConfigurations` = `NSArray<nw_proxy_config_t>` from Network.framework `nw_proxy_config_create_http_connect` / `nw_proxy_config_create_socksv5` (C API) | 14.0 |
| Export / import all website data of a store | `fetchDataOfTypes:completionHandler:` / `restoreData:completionHandler:` (opaque blob) | 26.0 |
| Export / import a tab's sessionStorage | `-[WKWebView fetchDataOfTypes:WKWebViewDataTypeSessionStorage ...]` / `restoreData:` | 26.0 |

Facts:

- Same UUID returns the same `WKWebsiteDataStore` object **(probed: pointer-equal)**, so background agent tabs that ask for the user's space store share cookies, localStorage, IndexedDB, service workers and HTTP cache with the visible tabs. All web views using one store share one network process session.
- Store directories live under the app container: `~/Library/WebKit/<bundle-id>/WebsiteDataStore/<UUID>/` for unsandboxed apps **(verify path)**. Our space metadata (name, color, icon) maps space id to UUID in our own storage.
- Partitioning: WebKit applies its tracking prevention and third-party storage partitioning to every store. Logins that rely on third-party cookies in iframes behave like Safari, not like Chrome **(verify per site)**.

### 6.3 User scripts, content worlds, message handlers

```rust
let agent_world = unsafe { WKContentWorld::worldWithName(ns_string!("agent"), mtm) };
let ucc = unsafe { WKUserContentController::new(mtm) };
let script = unsafe { WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
    mtm.alloc(), &NSString::from_str(AGENT_JS), WKUserScriptInjectionTime::AtDocumentStart, false, &agent_world) };
unsafe {
    ucc.addUserScript(&script);
    ucc.addScriptMessageHandlerWithReply_contentWorld_name(
        ProtocolObject::from_ref(&*bridge), &agent_world, ns_string!("agent"));
}
```

- Isolation **(probed)**: a value set on `window` in the agent world is `undefined` in the page world; the agent world sees its own globals; both share the DOM. Message handlers registered for a world are only reachable as `window.webkit.messageHandlers.<name>` from that world. In the probe, `postMessage` from the agent world arrived with `message.world().name() == "agent"` and `frameInfo.isMainFrame == true`, and the reply resolved the JS promise.
- The page cannot patch the agent world's built-ins (separate global object and prototypes). The page can still observe DOM side effects we cause (attribute changes, focus, synthetic events).
- `forMainFrameOnly: false` injects into every frame including cross-origin iframes. Each frame's agent posts a hello message; we keep `WKScriptMessage.frameInfo()` as the handle for later `callAsyncJavaScript ... inFrame:` calls **(verify that a stored `WKFrameInfo` stays valid for later calls until that frame navigates)**.
- Use one message handler name per world and multiplex with a JSON envelope `{id, kind, payload}`; replies via the reply block. Return JSON strings from JS and parse with serde_json in Rust; it avoids converting `NSDictionary`/`NSNumber` trees.
- Reply block signature in objc2: `&block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>`: call `reply.call((Retained::as_ptr(&ns_string_result) as *mut AnyObject, ptr::null_mut()))` for success, or `(null, error_string)` to reject the promise. Must be called exactly once.
- A second tiny "page shim" (fetch/XHR/console hooks) must run in `WKContentWorld::pageWorld(mtm)`; give its message handler a random per-launch name so pages cannot trivially find it. See `inhouse-agent-engine.md` for the JS side.

macOS 27 additions **(header, not in objc2-web-kit 0.3.2, use `msg_send!` behind an `AnyClass::get` check)**:

| API | Use for us |
|---|---|
| `+[WKContentWorld worldWithConfiguration:]` with `WKContentWorldConfiguration` (`allowAccessingClosedShadowRoots`, `nodeSnapshotCreationEnabled`, `JSHandleCreationEnabled` (setter `setJSHandleCreationEnabled:`), `inspectable`, `autofillScriptingEnabled`, `elementUserInfoEnabled`, `legacyBuiltinOverridesEnabled`) | Agent world that can pierce **closed** shadow roots: a real gap on older macOS. Note these worlds cannot be looked up again by name; keep a strong reference. |
| `WKJSHandle` via `window.webkit.createJSHandle(value)`, `-getWindowProxyFrameWithCompletionHandler:` | Stable element handles across calls without our own ref table; get a `WKFrameInfo` for an iframe from `iframe.contentWindow`, which finally gives a public way to address frames. |
| `WKDOMNodeSnapshot` via `window.webkit.createNodeSnapshot(node)` | Node references that survive navigation/frames, passable as `callAsyncJavaScript` arguments. |
| `-[WKUserContentController addBuffer:name:contentWorld:]` | Ship large data (for example a rule table) into a world without string-encoding it. |
| `WKWebpagePreferences.allowsJSHandleCreationInPageWorld`, `globalPrivacyControlEnabled`, `overrideReferrer`, `alternateRequest` | Optional. GPC toggle is a nice privacy setting. |
| `-[WKNavigationDelegate webView:willSubmitForm:submissionHandler:]` | Password manager / form capture without JS hooks. |
| `-[WKHTTPCookieStore getCookiesForURL:completionHandler:]` | Cheaper than `getAllCookies:` + filter. |
| `-[WKWebView loadURL:]` | Convenience only. |

### 6.4 Running JavaScript

```rust
let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
    // main thread; result is NSString if JS returned a string, NSNull/nil for undefined
});
unsafe { web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
    &NSString::from_str("return JSON.stringify(await agent.run(JSON.parse(req)))"),
    Some(&args_dict),                     // NSDictionary<NSString, AnyObject>: {"req": NSString(json)}
    frame_info.as_deref(),                // None = main frame
    &agent_world,
    Some(&block)) };
```

- The function body is wrapped as an async function; `await` works and the completion fires when the promise settles **(probed: `await new Promise(r => setTimeout(r, 50)); return x + 1` with `{x: 41}` returned 42 in the agent world)**. Rejections arrive as `NSError` with `WKErrorJavaScriptExceptionOccurred`.
- `evaluateJavaScript:inFrame:inContentWorld:completionHandler:` does not await promises; use it only for fire-and-forget.
- Pass exactly one argument (`req`, a JSON string) to keep marshalling trivial.

---

## 7. Delegates in Rust with `define_class!`

Pattern used by wry (`wry-0.58.2/src/wkwebview/class/wry_navigation_delegate.rs`) **(crate)**: `#[unsafe(super(NSObject))]`, `#[thread_kind = MainThreadOnly]`, ivars struct holding `Box<dyn Fn>` or a `Weak` to our tab state, protocol impl block with `#[unsafe(method(...))]` per selector, constructor `mtm.alloc::<T>().set_ivars(..)` then `msg_send![super(this), init]`. Delegates are weak references from WebKit's side: the tab struct must hold the `Retained<Delegate>`.

### 7.1 WKNavigationDelegate (signatures from objc2-web-kit 0.3.2)

| Selector | Rust parameter types | What we do |
|---|---|---|
| `webView:decidePolicyForNavigationAction:preferences:decisionHandler:` | `&WKWebView, &WKNavigationAction, &WKWebpagePreferences, &DynBlock<dyn Fn(WKNavigationActionPolicy, *mut WKWebpagePreferences)>` | Cmd-click / middle-click (`modifierFlags()`, `buttonNumber()`) -> cancel + open background tab; `shouldPerformDownload()` (11.3) -> `WKNavigationActionPolicy::Download`; external schemes (`mailto:`, `zoommtg:`) -> cancel + `NSWorkspace openURL:`; per-site JS disable via preferences. |
| `webView:decidePolicyForNavigationResponse:decisionHandler:` | `&WKNavigationResponse, &DynBlock<dyn Fn(WKNavigationResponsePolicy)>` | `!canShowMIMEType()` or `Content-Disposition: attachment` -> `Download`. |
| `webView:didStartProvisionalNavigation:` / `didReceiveServerRedirectForProvisionalNavigation:` / `didCommitNavigation:` / `didFinishNavigation:` | `navigation: Option<&WKNavigation>` | Emit tab events; agent wait conditions. |
| `webView:didFailProvisionalNavigation:withError:` / `didFailNavigation:withError:` | `&NSError` | Error page via `loadSimulatedRequest:responseHTMLString:` (12.0) so the URL bar keeps the failed URL. Ignore `NSURLErrorCancelled` (-999). |
| `webView:didReceiveAuthenticationChallenge:completionHandler:` | `&NSURLAuthenticationChallenge, &DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>` | HTTP basic auth sheet; client certs. Agents: fail unless a credential is supplied. |
| `webView:navigationAction:didBecomeDownload:` / `webView:navigationResponse:didBecomeDownload:` | `&WKDownload` | `download.setDelegate(...)`. |
| `webViewWebContentProcessDidTerminate:` | | Crashed tab: show sad-tab UI; agents get an error and may `reload`. |
| `webView:shouldGoToBackForwardListItem:willUseInstantBack:completionHandler:` (26.0) | | Optional. |

Window/KVO state (title, URL, `estimatedProgress`, `canGoBack`, `hasOnlySecureContent`, `themeColor` (12.0), `cameraCaptureState`/`microphoneCaptureState` (12.0), `fullscreenState` (13.0), `mediaPlaybackState` via request): observe with KVO. wry uses an `NSObject` subclass overriding `observeValueForKeyPath:ofObject:change:context:` (`class/document_title_changed_observer.rs`) **(crate)**. Register with `addObserver_forKeyPath_options_context` and remove before the web view is released.

### 7.2 WKUIDelegate

| Selector | Notes |
|---|---|
| `webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:` | Must synchronously return a **new** `WKWebView` created with the **given** configuration (WebKit raises otherwise), or nil to block. Use `method_id` style so objc2 returns `Option<Retained<WKWebView>>` with correct ownership (wry: `#[unsafe(method_id(...))]`). For agent tabs, create the popup inside the same hidden host and register it as a child tab so OAuth popups work headless. `WKWindowFeatures` gives `x/y/width/height/allowsResizing` as `NSNumber`. |
| `webViewDidClose:` | `window.close()` from the page. |
| `webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:` | Visible tab: `NSAlert beginSheetModalForWindow:completionHandler:` (never `runModal`). Hidden/agent tab: never show UI; queue a `dialog` event for the agent, auto-accept after policy timeout. Call the completion exactly once. |
| `webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:` | `DynBlock<dyn Fn(Bool)>`. Same policy. |
| `webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:` | `DynBlock<dyn Fn(*mut NSString)>`. Same policy. |
| `webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:` | Visible: `NSOpenPanel` as a sheet (`beginSheetModalForWindow:completionHandler:`), honoring `allowsMultipleSelection()` and `allowsDirectories()`. Agent: take files from a per-tab "pending file chooser" slot set by the `page.upload` command; pass `NSArray<NSURL>` of file URLs, or null to cancel. Note wry calls `openPanel.runModal()` and guards a nil `openPanel` (`wry_web_view_ui_delegate.rs`) **(crate)**. |
| `webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:` (12.0) | `WKPermissionDecision::{Prompt, Grant, Deny}`; per-site permission store. Agents: Deny by default. |
| `webView:requestGeolocationPermissionForOrigin:initiatedByFrame:decisionHandler:` (header shows it on the macOS UIDelegate; **verify minimum version**) | Same pattern. |
| `webView:contextMenuForElement:` family | iOS-only in the header list we checked; macOS context menus are customized via `willOpenMenu:withEvent:` on a `WKWebView` subclass **(verify)**. |

### 7.3 WKDownloadDelegate (WKDownload: macOS 11.3)

| Selector | Notes |
|---|---|
| `download:decideDestinationUsingResponse:suggestedFilename:completionHandler:` | `DynBlock<dyn Fn(*mut NSURL)>`. Destination file must not already exist; we pick `~/Downloads/<unique name>`. null cancels. |
| `download:willPerformHTTPRedirection:newRequest:decisionHandler:` | Allow. |
| `download:didReceiveAuthenticationChallenge:completionHandler:` | Same as navigation. |
| `downloadDidFinish:` | Event + quarantine is applied by WebKit **(verify `com.apple.quarantine` xattr is set; set it ourselves with `setxattr` if not)**. |
| `download:didFailWithError:resumeData:` | Keep `resumeData`; `WKWebView.resumeDownloadFromResumeData_completionHandler` later. |
| `download:decidePlaceholderPolicy:` / `didReceivePlaceholderURL:` / `didReceiveFinalURL:` | Newer placeholder flow (Finder progress); optional. |

Progress: `WKDownload` conforms to `NSProgressReporting`; KVO `progress.fractionCompleted`. Programmatic downloads (agent `download(url)`): `web.startDownloadUsingRequest_completionHandler`.

---

## 8. Page operations (one table)

| Operation | API | Min macOS | Notes |
|---|---|---|---|
| Screenshot | `takeSnapshotWithConfiguration:completionHandler:` with `WKSnapshotConfiguration { rect, snapshotWidth, afterScreenUpdates }` -> `NSImage` | 10.13 | Works with no window, ordered-out window, hidden view **(probed, all 13 cases)**. Output is backing-scale pixels: a 200x150 pt view gave 400x300 px; `snapshotWidth` is in points (1280 still gave 2560 px wide on a 2x host) **(probed)**. For 1x output set `snapshotWidth = width_pt / backingScaleFactor`. Content outside the viewport is not rendered (white) **(probed)**. Convert: `NSImage.CGImageForProposedRect_context_hints` then ImageIO `CGImageDestinationCreateWithData` (`public.png`, `public.jpeg`, `public.heic`) on a background thread. ImageIO cannot write WebP **(verify on 27)**. |
| Element screenshot | Same with `rect` = element rect in view coordinates | 10.13 | Agent computes rect; scroll into view first. |
| Full-page screenshot | In the hidden host: set the web view frame height to `document.scrollingElement.scrollHeight` (cap at 16384 px tall per tile), snapshot, restore | | Layout changes with viewport height (`vh` units, sticky headers). Tiling with scroll is the fallback. |
| PDF | `createPDFWithConfiguration:completionHandler:` (`WKPDFConfiguration { rect, allowTransparentBackground }`) | 11.0 | `nil` config = whole page as one tall PDF page (800x3000 for an 800x3000 page) **(probed)**. Paginated print PDF: `printOperationWithPrintInfo:` + `NSPrintOperation` with `NSPrintJobSavingURL`. |
| Web archive | `createWebArchiveDataWithCompletionHandler:` | 11.0 | `.webarchive` (plist). |
| Find in page | `findString:withConfiguration:completionHandler:` (`WKFindConfiguration { backwards, caseSensitive, wraps }`) -> `WKFindResult.matchFound` | 10.15.4 | No match count; for counts use agent JS. Native find bar UX: `NSTextFinder` integration is possible but more work. |
| Media state | `requestMediaPlaybackStateWithCompletionHandler:` -> `WKMediaPlaybackState::{None, Playing, Paused, Suspended}` | 12.0 | Tab audio indicator polling. |
| Pause all | `pauseAllMediaPlaybackWithCompletionHandler:` | 12.0 | Page can resume. |
| Suspend all | `setAllMediaPlaybackSuspended:completionHandler:` | 12.0 | Blocks resume until unsuspended; pair calls. Use for sleeping tabs and agent tabs. |
| Close PiP/fullscreen | `closeAllMediaPresentationsWithCompletionHandler:` | 12.0 | |
| Mute tab | **(SPI)** `_setPageMuted:` (responds on 27.2 **(probed)**) | | Public fallback: suspend media. |
| Camera/mic state | KVO `cameraCaptureState`, `microphoneCaptureState`; set with `setCameraCaptureState:completionHandler:` / `setMicrophoneCaptureState:...` (`None` stops, `Muted`, `Active`) | 12.0 | Recording indicator in tab strip. |
| Sleeping tabs | Save `interactionState` (opaque, is `NSData` subclass `WKNSData`, conforms to `NSSecureCoding`, about 1 KB for a 2-entry history) then release the web view; later create a new web view and `setInteractionState(Some(&data))` | 12.0 | Restores back/forward list and current URL (it reloads the page) **(probed: restored URL and `canGoBack == true` in a fresh web view)**. Persist with `NSKeyedArchiver archivedDataWithRootObject:requiringSecureCoding:YES` or just the raw bytes of the `NSData`. sessionStorage is lost unless also saved with `fetchDataOfTypes:` (26.0). |
| Zoom | `pageZoom` / `setPageZoom:` (11.0); pinch `magnification` | 11.0 | Per-site zoom map in core. |
| User agent | `setCustomUserAgent:`; or `applicationNameForUserAgent` in config | 10.11 | |
| Inspector | `setInspectable(true)` then Safari > Develop menu | 13.3 | Developer tools open in Safari's Web Inspector, not in our window. SPI `_inspector` exists but avoid. |
| Theme color | KVO `themeColor` (12.0), `underPageBackgroundColor` (12.0) | 12.0 | Tab tinting. |
| Load HTML/data | `loadHTMLString:baseURL:`, `loadSimulatedRequest:response:responseData:` (12.0), `loadFileRequest:allowingReadAccessToURL:` (12.0) | | |
| Obscured insets | `obscuredContentInsets` (26.0) | 26.0 | Lets the page lay out under a translucent toolbar. |

### 8.1 Cookies

`WKHTTPCookieStore` from `dataStore.httpCookieStore()` (10.13): `getAllCookies:`, `setCookie:completionHandler:`, `setCookies:completionHandler:` (26.0), `deleteCookie:completionHandler:`, `addObserver:` (`cookiesDidChangeInCookieStore:`), `setCookiePolicy:` / `getCookiePolicy:` (14.0, `WKCookiePolicy::Allow/Disallow`), `getCookiesForURL:` (27.0). Cookies are `NSHTTPCookie`; build them with `NSHTTPCookie cookieWithProperties:` (keys `NSHTTPCookieName`, `Value`, `Domain`, `Path`, `Secure`, `Expires`, plus string keys `"HttpOnly"`, `"SameSite"` as wry does in `mod.rs` around line 1283 **(crate)**). Cookies set by pages on our custom `orbweave://` scheme are not stored (0 cookies after a page on that scheme set `document.cookie`) **(probed)**.

Bulk data management: `fetchDataRecordsOfTypes:completionHandler:` + `removeDataOfTypes:forDataRecords:completionHandler:` per site, `removeDataOfTypes:modifiedSince:` for "clear last hour". Types from `WKWebsiteDataStore.allWebsiteDataTypes()`.

---

## 9. The background host (agents)

### 9.1 What we measured

Probe 1: 13 web views created at once, each loading a page that counts `requestAnimationFrame` callbacks, a 10 ms `setInterval`, a `setTimeout(0)` chain, and reports `document.visibilityState`. Read after about 5 s. `occlusionState` 8194 means the `NSWindowOcclusionStateVisible` bit (2) is set; 8192 means not visible. **(probed, macOS 27.2.1)**

| Case | visibilityState | rAF calls | 10 ms interval calls | Snapshot |
|---|---|---|---|---|
| A. Normal visible window on screen (baseline) | visible | 236 | 353 | ok |
| B. Web view not in any window | hidden | 0 | 10 | ok |
| C. B + `inactiveSchedulingPolicy = None` | hidden | 0 | 10 | ok |
| D. Window created, never ordered in | hidden | 0 | 10 | ok |
| E. D + policy None | hidden | 0 | 10 | ok |
| F. `alphaValue = 0`, ordered front, `ignoresMouseEvents` | hidden (occlusion 8192) | 0 | 10 | ok |
| G. Ordered in at (-30000, -30000) | hidden (occlusion 8192) | 0 | 10 | ok |
| **H. G + `_setWindowOcclusionDetectionEnabled:NO`** | **visible** | **236** | **353** | ok |
| I. alpha 0 under an opaque cover window | hidden | 0 | 10 | ok |
| **J. I + occlusion detection off** | **visible** | **237** | **353** | ok |
| **K. Opaque window fully covered + occlusion detection off** | **visible** | **236** | **353** | ok |
| L. Ordered out + occlusion detection off | hidden | 0 | 10 | ok |
| M. Visible window, `web.setHidden(true)` | hidden | 0 | 10 | ok |

Probe 2: 8 web views sharing one `dataStoreForIdentifier` store, stacked as overlapping subviews of one 1280x800 borderless window at (-30000, -30000), occlusion detection off on each, app inactive (accessory policy), 45 s: all 8 reported `visible`, 57 rAF/s and 9.6 of 10 expected interval ticks/s. One of them was moved to a second host window after 3 s and kept its JS state. **(probed)**

### 9.2 Why

Reading of WebKit's macOS view visibility check (based on `PageClientImplMac::isViewVisible` in WebKit source, not re-read; treat as **(verify)** but it matches every probe row): the page is "visible" only if the view is in a window, the window `isVisible` (ordered in), the view is not hidden (no hidden ancestor), and, if window occlusion detection is enabled, the window's `occlusionState` contains `NSWindowOcclusionStateVisible`. Off-screen and fully transparent windows are reported as occluded by the window server, so they fail the last check. `_windowOcclusionDetectionEnabled` (property in `WKWebViewPrivate.h`, setter `_setWindowOcclusionDetectionEnabled:`) removes only that last check. It does not remove "ordered in" (case L) or "not hidden" (case M).

When the page is hidden, WebCore stops rAF, aligns/throttles DOM timers (about 1 Hz here), pauses CSS animations and media autoplay, and pages see `visibilitychange`. `WKPreferences.inactiveSchedulingPolicy` (macOS 14; `Suspend`, `Throttle`, `None`) controls process-level throttling of inactive web content processes; it does not make a hidden page visible (cases C and E) **(probed)**.

Snapshots are produced by the web process painting into a bitmap (`WebPageProxy::takeSnapshot` appears in the probe 5 crash backtrace), not by reading the window server, which is why they work in every case.

### 9.3 Recommended host recipe

```rust
fn make_agent_host(mtm: MainThreadMarker, size: NSSize) -> Retained<NSWindow> {
    let rect = NSRect::new(NSPoint::new(-30000.0, -30000.0), size);
    let w = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(), rect, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
    unsafe {
        w.setReleasedWhenClosed(false);
        w.setIgnoresMouseEvents(true);
        w.setHasShadow(false);
        w.setExcludedFromWindowsMenu(true);
        w.setSharingType(NSWindowSharingType::None);   // keep agent pages out of screen sharing (verify honored on 15+)
        w.setCollectionBehavior(NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle | NSWindowCollectionBehavior::Stationary);
        w.setAnimationBehavior(NSWindowAnimationBehavior::None);
        w.orderBack(None);                             // must be ordered in (case L)
    }
    w
}

fn attach_to_host(host: &NSWindow, web: &WKWebView) {
    let sel = sel!(_setWindowOcclusionDetectionEnabled:);
    if web.respondsToSelector(sel) {
        let _: () = unsafe { msg_send![web, _setWindowOcclusionDetectionEnabled: false] };
    } else {
        // fallback: accept hidden-page semantics (see 9.5) and flag the tab as "throttled"
    }
    web.setFrame(host.contentView().unwrap().bounds());
    host.contentView().unwrap().addSubview(web);
}
```

Design rules:

- One host window per viewport size (agents usually use one or two sizes). All agent tabs of that size are overlapping subviews of it. Overlap is fine: WebKit does no per-view occlusion (probe 2).
- When the user opens an agent tab in the UI, move the live web view into the visible window (and restore occlusion detection to YES so it throttles normally when the user hides the window). When the user closes it from view, move it back to the host. No reload either way.
- Never call `makeKeyWindow` on the host: it would steal focus from the user's window. Consequence: in agent tabs `document.hasFocus()` is `false` and `focus` events fire late (probe 7 log order: click, key, then focus) **(probed)**. Sites that gate behaviour on window focus (some editors, some anti-bot checks) may differ. **(verify)** whether SPI like `_setOverrideActivityState` style knobs exist on 27; otherwise patch `document.hasFocus` in the page world for agent tabs only.
- Host windows survive display reconfiguration at (-30000, -30000) because borderless windows are not constrained to screens **(verify after plugging/unplugging displays and on Space switches)**. Alternative placement if that bites: on-screen coordinates with `alphaValue = 0.0` (case J), which also measured fully visible.
- Do not put agent hosts behind an `NSPanel` or a child window of the user's window: ordering, Spaces and minimize would couple them.
- Concurrency limits: every `WKWebView` that is not same-site-coalesced gets its own WebContent process (tens to low hundreds of MB each) **(verify memory per process on 27)**. Cap concurrent live agent tabs (default 8, configurable) and put idle ones to sleep via `interactionState`.

### 9.4 Scheduling policy

- User background tabs: leave `inactiveSchedulingPolicy = Throttle` (macOS default) and park them hidden.
- Agent tabs in the host: they are visible (via the SPI), so the policy does not apply while hosted. Set `None` anyway on agent-created configs so that a fallback-path agent tab (no SPI) keeps its process scheduled.

### 9.5 If Apple removes the SPI

Measured fallback behaviour without it: JS still runs, `callAsyncJavaScript` works, snapshots work, trusted `NSEvent` input works (probe 7 ran with the SPI, **verify without**), but rAF is paused and timers run at about 1 Hz. Agent consequences: animations and rAF-driven UIs (some SPAs wait on rAF before rendering) stall, and lazy loading driven by IntersectionObserver may not fire. Mitigations in order: (1) put the agent tab briefly into a tiny real on-screen window region (ugly), (2) in the page world, override `requestAnimationFrame` with a `setTimeout(16)` polyfill and override `document.visibilityState`/`hidden` for agent tabs only (detectable by pages), (3) accept it. The SPI has been present since about macOS 10.13 and is used by WebKit's own tests **(verify)**.

### 9.6 Native trusted input into background tabs

```rust
let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
    NSEventType::LeftMouseDown, point_in_window, NSEventModifierFlags::empty(),
    NSProcessInfo::processInfo().systemUptime(), host.windowNumber(), None, 0, 1, 1.0).unwrap();
web.mouseDown(&ev);   // then LeftMouseUp with pressure 0.0 -> web.mouseUp(&ev)
// keys: host.makeFirstResponder(Some(&web)); NSEvent::keyEventWithType_..._keyCode(KeyDown, .., "x", "x", false, 7); web.keyDown(&ev)
```

Result: page saw `click trusted=true`, `keydown trusted=true`, and the input value became `x` **(probed)**. Coordinates are window coordinates with a bottom-left origin (`y = viewHeight - cssY` for a full-window web view). No Accessibility or Input Monitoring permission is involved because nothing goes through the window server. Text with IME/emoji: `insertText:` via `NSTextInputClient` on the web view **(verify)**.

---

## 10. Recording (AVFoundation)

### 10.1 Pipeline (verified)

```
 30 Hz timer on main (dispatch_source or NSTimer in common modes)
   └─ takeSnapshotWithConfiguration (snapshotWidth = W / backingScale)  -> NSImage
        └─ CGImage (CGImageForProposedRect)  -> send to recorder serial queue
             └─ CVPixelBuffer 32BGRA (from adaptor.pixelBufferPool, else CVPixelBufferCreate with IOSurface props)
                  └─ CGBitmapContextCreate(base, W, H, 8, bytesPerRow, sRGB, PremultipliedFirst | ByteOrder32Little)
                       └─ CGContextDrawImage
                            └─ adaptor.appendPixelBuffer:withPresentationTime:  (CMTime, timescale 1_000_000)
```

Setup:

```
AVAssetWriter assetWriterWithURL:fileType:error:     fileType = AVFileTypeMPEG4
AVAssetWriterInput assetWriterInputWithMediaType:outputSettings:
    AVMediaTypeVideo, { AVVideoCodecKey: AVVideoCodecTypeH264, AVVideoWidthKey: W, AVVideoHeightKey: H,
                        AVVideoCompressionPropertiesKey: { AVVideoAverageBitRateKey: 4_000_000,
                        AVVideoMaxKeyFrameIntervalKey: 60, AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel } }
input.expectsMediaDataInRealTime = YES
AVAssetWriterInputPixelBufferAdaptor assetWriterInputPixelBufferAdaptorWithAssetWriterInput:sourcePixelBufferAttributes:
    { kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey: W, kCVPixelBufferHeightKey: H }
writer addInput:, startWriting, startSessionAtSourceTime:kCMTimeZero
... append ...
input markAsFinished, writer finishWritingWithCompletionHandler:
```

Probe 5 results **(probed)**: 150 frames at 1280x800 from a hidden-host canvas animation, output `h264 High 1280x800, 150 frames, 8.96 s`, frames differ over time (frame at 5 s shows counter 416). Lessons from failures during the probe:

- `adaptor.pixelBufferPool` was nil right after `startWriting`/`startSessionAtSourceTime:`; creating buffers from a nil pool gives NULL and `appendPixelBuffer` throws `NSInvalidArgumentException`. Fall back to `CVPixelBufferCreate` until the pool appears.
- Appending as fast as snapshots arrive (about 350/s at 1x) produced `AVAssetWriterStatusFailed`. Pace with a fixed-rate timer, keep PTS strictly increasing, and drop a frame (do not queue) when `isReadyForMoreMediaData` is false.
- A chained "snapshot, then wait 33 ms" loop reached only 17 fps because snapshot plus draw is serialized; use a fixed timer that fires snapshots independently and drops ticks if one is still in flight.
- Snapshot throughput alone: about 100/s at 2560x1600 sequential, with or without `afterScreenUpdates` **(probed)**. 30 fps per tab for several tabs is realistic on Apple silicon **(verify on Intel minimum hardware, if we support it)**.

### 10.2 Alternatives

- VideoToolbox `VTCompressionSessionCreate` + `VTCompressionSessionEncodeFrame` gives lower-level control (fragmented MP4 for streaming) but we would have to mux ourselves; AVAssetWriter already writes fragmented MP4 when `movieFragmentInterval` is set. Stay with AVAssetWriter.
- HEVC: `AVVideoCodecTypeHEVC` works the same; H.264 is the safe default for sharing.
- Audio: snapshots carry no audio. Capturing tab audio needs ScreenCaptureKit (`SCStream` with `capturesAudio`, macOS 13) and the Screen Recording TCC permission, and it captures by app/window rather than by tab **(verify for hidden-host windows: SCK likely captures nothing useful from an off-screen window)**. Defer.
- ScreenCaptureKit video of the visible window is the better option for "record what the user sees" (cursor, chrome, at display refresh). Requires TCC permission; use only for user-initiated recordings.

---

## 11. Content blocking

```
WKContentRuleListStore::defaultStore()  or  storeWithURL:(our dir)              10.13
compileContentRuleListForIdentifier:encodedContentRuleList:completionHandler:   (JSON string) -> WKContentRuleList
lookUpContentRuleListForIdentifier:completionHandler:                           reuse compiled list at launch
removeContentRuleListForIdentifier:completionHandler:
getAvailableContentRuleListIdentifiers:
WKUserContentController addContentRuleList: / removeContentRuleList: / removeAllContentRuleLists
```

Rule JSON (Safari content blocker format):

```json
[
  {"trigger": {"url-filter": "^https?://([^/]+\\.)?doubleclick\\.net[/:]", "load-type": ["third-party"]},
   "action": {"type": "block"}},
  {"trigger": {"url-filter": ".*", "if-domain": ["*example.com"]},
   "action": {"type": "css-display-none", "selector": ".ad-banner, #cookie-wall"}},
  {"trigger": {"url-filter": ".*"}, "action": {"type": "make-https"}}
]
```

- Action types: `block`, `block-cookies`, `css-display-none`, `ignore-previous-rules`, `make-https`, plus `redirect` and `modify-headers` in newer WebKit **(verify which are enabled for apps, not only Safari extensions)**. `WKNavigationAction.isContentRuleListRedirect` (26.0) exists, which suggests redirect rules apply to apps on 26+.
- `url-filter` is a restricted regex (no backrefs, no `|` alternation in older versions). Convert EasyList with our own converter in Rust (in-house, no crate).
- Compile off the critical path at first launch; compiled lists are cached in the store directory and looked up by identifier on later launches. Large lists (50k+ rules) take seconds to compile **(verify)**. Safari's extension limit is 150k rules per list; the app API limit is not documented **(verify)**.
- Lists attach per `WKUserContentController`; give agent tabs the same lists as the user's space, or a stricter set (block media, fonts) for speed.

---

## 12. Our UI scheme (`orbweave://`)

```rust
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbweaveSchemeHandler"]
    #[ivars = SchemeIvars]          // asset table (include_bytes!), active task set
    struct SchemeHandler;

    unsafe impl NSObjectProtocol for SchemeHandler {}

    unsafe impl WKURLSchemeHandler for SchemeHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _web: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            let url = unsafe { task.request().URL() }.unwrap();
            let (status, mime, body) = self.ivars().resolve(&url);
            let headers = /* NSDictionary {"Content-Type": mime, "Content-Security-Policy": ..., "Cache-Control": "no-store"} */;
            let resp = unsafe { NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(), &url, status, Some(ns_string!("HTTP/1.1")), Some(&headers)) }.unwrap();
            unsafe {
                task.didReceiveResponse(&resp);
                task.didReceiveData(&NSData::with_bytes(&body));
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _web: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            self.ivars().cancel(task);  // never touch the task after this
        }
    }
);
```

- Works end to end **(probed: page loaded from `orbweave://app/one`, user script ran, back/forward worked)**.
- Async responses: keep the task in a set keyed by its pointer; respond later on main; calling any `didReceive*` after `stopURLSchemeTask:` raises an exception. wry tracks this with task keys and guards (`class/url_scheme_handler.rs`) **(crate)**.
- Only register `orbweave` on the UI web view's configuration (and on internal pages like `orbweave://newtab`). Page tabs must not be able to load `orbweave://settings` with privileges: the UI bridge message handler is registered only on the UI web view's controller, and the scheme handler checks `webView` identity.
- Custom schemes: cookies are not persisted (section 8.1). Whether `orbweave://` counts as a secure context (needed for `crypto.subtle`, clipboard API) **(verify)**; if not, the UI does crypto through native commands.

---

## 13. OS crypto, randomness, keychain, compression

Hard rule: no hand-rolled algorithms. Everything below is an OS call. Which are callable from Rust without Swift:

| Facility | C-callable? | Header / library | Use |
|---|---|---|---|
| CryptoKit | **No** (Swift-only) | | Not usable. |
| Apple Encrypted Archive (AEA) | Yes | `<AppleArchive/AEAContext.h>`, `<AppleArchive/AEAStreams.h>`, `libAppleArchive.dylib` | Password- or key-encrypted files: exported profiles, backups, recordings at rest. |
| CommonCrypto | Yes | `<CommonCrypto/*.h>`, libSystem | SHA-256 (`CC_SHA256`), HMAC (`CCHmac`), PBKDF2 (`CCKeyDerivationPBKDF`), AES-CBC/CTR (`CCCryptorCreateWithMode` with `kCCModeCTR`), `CCRandomGenerateBytes`. **No public AES-GCM** (GCM is SPI). |
| Security framework | Yes | `<Security/*.h>` | `SecRandomCopyBytes`, Keychain `SecItem*`, `SecKeyCreateRandomKey`, `SecKeyCreateEncryptedData` (ECIES with AES-GCM: `kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM`), `SecAccessControlCreateWithFlags`. |
| Compression framework | Yes | `<compression.h>`, `libcompression.dylib` | LZFSE, LZ4, LZMA, ZLIB (raw DEFLATE), Brotli (12.0), LZBITMAP (12.0, buffer API). |
| zlib | Yes | `<zlib.h>`, `/usr/lib/libz.dylib` | gzip/zlib containers, `crc32`. |
| libc | Yes | `arc4random_buf` | Fine for non-secret randomness (ids); same CSPRNG source. |

### 13.1 Apple Encrypted Archive (the API is `AEAContext`, not "AAEncryptionContext")

Verified round trip with password-based profile **(probed)**:

```c
AEAContext ctx = AEAContextCreateWithProfile(AEA_PROFILE__HKDF_SHA256_AESCTR_HMAC__SCRYPT__NONE);   // = 5, macOS 11
AEAContextSetFieldBlob(ctx, AEA_CONTEXT_FIELD_PASSWORD /* 19, macOS 11.3 */, AEA_CONTEXT_FIELD_REPRESENTATION_RAW, pw, pw_len);
AEAContextSetFieldUInt(ctx, AEA_CONTEXT_FIELD_COMPRESSION_ALGORITHM, AA_COMPRESSION_ALGORITHM_LZFSE);
AAByteStream file = AAFileStreamOpenWithPath(path, O_CREAT | O_WRONLY | O_TRUNC, 0600);
AAByteStream enc  = AEAEncryptionOutputStreamOpen(file, ctx, 0, 0);
AAByteStreamWrite(enc, data, len); AAByteStreamClose(enc); AAByteStreamClose(file); AEAContextDestroy(ctx);

AAByteStream in   = AAFileStreamOpenWithPath(path, O_RDONLY, 0);
AEAContext dctx   = AEAContextCreateWithEncryptedStream(in);
AEAContextSetFieldBlob(dctx, AEA_CONTEXT_FIELD_PASSWORD, AEA_CONTEXT_FIELD_REPRESENTATION_RAW, pw, pw_len);
AAByteStream dec  = AEADecryptionInputStreamOpen(in, dctx, 0, 0);    // NULL on wrong password (probed)
AAByteStreamRead(dec, buf, n);
```

- Symmetric-key mode: `AEA_PROFILE__HKDF_SHA256_AESCTR_HMAC__SYMMETRIC__NONE` (= 1) with `AEA_CONTEXT_FIELD_SYMMETRIC_KEY` (= 9); generate keys with `AEAContextGenerateFieldBlob` (12.0) or `SecRandomCopyBytes`, store the key in the Keychain.
- Output starts with magic `AEA1`. Overhead is large for tiny payloads (25 bytes became 19,456 bytes) **(probed)**: use AEA for files and bundles, not per-record encryption.
- Random-access decryption for big files: `AEADecryptionRandomAccessInputStreamOpen`.
- Rust FFI: declare `AEAContext`/`AAByteStream` as `*mut c_void`, the enums as `u32` constants copied from `AEADefs.h`, link `AppleArchive`.

### 13.2 Keychain

```
SecItemAdd({kSecClass: kSecClassGenericPassword, kSecAttrService: "app.orbweave.<purpose>", kSecAttrAccount: <id>,
            kSecValueData: <bytes>, kSecUseDataProtectionKeychain: true, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlock}, NULL)
SecItemCopyMatching({..., kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne}, &out)
SecItemUpdate(query, {kSecValueData: new}) ; SecItemDelete(query)
```

- `kSecUseDataProtectionKeychain` (10.15) selects the iOS-style keychain. It requires a signed app with an application identifier and `keychain-access-groups` entitlement (Developer ID plus provisioning profile) **(verify our signing setup)**; unsigned dev builds get `errSecMissingEntitlement` (-34018). Fallback for dev: legacy file keychain (omit the key), which shows "allow access" prompts whenever the binary's signature changes (every rebuild).
- Store per-space secrets (master key for the password manager vault, AEA keys), not bulk data.
- Biometric gate: `SecAccessControlCreateWithFlags(kSecAttrAccessibleWhenUnlockedThisDeviceOnly, kSecAccessControlUserPresence)` in `kSecAttrAccessControl`.
- Secure Enclave keys (`kSecAttrTokenIDSecureEnclave`) also need the data protection keychain and entitlements.

### 13.3 Randomness

`SecRandomCopyBytes(kSecRandomDefault, len, buf)` returns `errSecSuccess` (0). Use it for keys, tokens, the MCP auth token. Also fine: `CCRandomGenerateBytes`, `arc4random_buf`. Note: the workspace `Cargo.toml` currently lists `fastrand` (not a crypto RNG and not on the allowed list); replace it with an OS call.

### 13.4 Compression

```c
size_t compression_encode_buffer(uint8_t *dst, size_t dst_size, const uint8_t *src, size_t src_size, void *scratch, compression_algorithm alg);
size_t compression_decode_buffer(...same...);
compression_stream_init / compression_stream_process / compression_stream_destroy   (streaming, COMPRESSION_STREAM_ENCODE/DECODE)
```

- `COMPRESSION_ZLIB` (0x205) is raw DEFLATE (RFC 1951) with no zlib header or gzip wrapper **(header comment, verify)**. For `.gz` or HTTP `Content-Encoding: gzip` bodies we build ourselves, use system `libz` (`deflateInit2` with windowBits 31) rather than writing the gzip header and CRC32 by hand.
- `COMPRESSION_BROTLI` (0xB02, 12.0): **(verify)** encode support; decode is what we need (WebKit already decodes `br` for page loads, so we only need it for our own files).
- Our own storage (session files, snapshots cache): LZFSE (fast, Apple-native) via the buffer API.

---

## 14. Default browser and opening URLs

### 14.1 Info.plist (bundle required)

```xml
<key>CFBundleURLTypes</key>
<array>
  <dict>
    <key>CFBundleURLName</key><string>Web site URL</string>
    <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string></array>
    <key>LSHandlerRank</key><string>Default</string>
  </dict>
</array>
<key>CFBundleDocumentTypes</key>
<array>
  <dict>
    <key>CFBundleTypeName</key><string>HTML document</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Default</string>
    <key>LSItemContentTypes</key>
    <array><string>public.html</string><string>public.xhtml</string><string>com.apple.webarchive</string><string>com.adobe.pdf</string></array>
  </dict>
</array>
```

To appear in System Settings > Desktop & Dock > Default web browser, the app must claim both `http` and `https` and the HTML content type **(verify exact criteria on 27)**.

### 14.2 Setting it

```
-[NSWorkspace setDefaultApplicationAtURL:(our bundle URL) toOpenURLsWithScheme:@"http"  completionHandler:]   macOS 12.0
-[NSWorkspace setDefaultApplicationAtURL:... toOpenURLsWithScheme:@"https" completionHandler:]
-[NSWorkspace setDefaultApplicationAtURL:... toOpenContentType:(UTType public.html) completionHandler:]   macOS 12.0
-[NSWorkspace URLForApplicationToOpenURL:[NSURL URLWithString:@"https:"]]     check current default
```

- For `http`/`https` the system shows its own confirmation alert ("Do you want to change your default web browser?") and the completion reports an error if the user declines **(verify error code)**. Call it only from an explicit user action ("Make default" button). It is a UI-thread call with an async completion.
- `LSSetDefaultHandlerForURLScheme` is `API_DEPRECATED(... macos(10.4, API_TO_BE_DEPRECATED))` with replacement `setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:`, and `LSCopyDefaultHandlerForURLScheme` is deprecated since 10.15 **(header)**. Do not use them.
- `UTType` objects come from UniformTypeIdentifiers (`+[UTType typeWithIdentifier:]`); objc2 has `objc2-uniform-type-identifiers` (same family) or use `msg_send!` on `AnyClass::get(c"UTType")`.

### 14.3 Receiving URLs

- Preferred: `application:openURLs:` on the app delegate (macOS 10.13). It receives `http(s)` links and also file URLs for HTML documents. It may arrive before `applicationDidFinishLaunching:` on cold launch: buffer URLs until the first window exists.
- Legacy Apple Event path: `NSAppleEventManager.sharedAppleEventManager().setEventHandler_andSelector_forEventClass_andEventID(target, sel!(handleGetURL:withReply:), kInternetEventClass /* 'GURL' */, kAEGetURL /* 'GURL' */)` in `applicationWillFinishLaunching:`; read the URL with `event.paramDescriptorForKeyword(keyDirectObject /* '----' */).stringValue()`. Installing this handler takes precedence over `application:openURLs:` for URL events **(verify)**. Use one path only; we pick `application:openURLs:`.
- Launch Services delivers to the already running instance; there is no second process. Our CLI does not use Apple Events: it talks to the running app over our own Unix domain socket (see the CLI/MCP docs), and launches the app with `open -b <bundle id> --args` if the socket is absent.
- Opening external schemes from pages: `NSWorkspace.sharedWorkspace().openURL(&url)` after user confirmation.

---

## 15. Minimum-version matrix

| Feature | Min macOS | Source |
|---|---|---|
| `WKContentWorld`, `callAsyncJavaScript`, `evaluateJavaScript:inFrame:inContentWorld:`, `addScriptMessageHandlerWithReply`, `WKUserScript ... inContentWorld:`, `createPDFWithConfiguration`, `createWebArchiveData`, `pageZoom` | 11.0 | header |
| `WKDownload`, `startDownloadUsingRequest`, `shouldPerformDownload` | 11.3 | header |
| AEA password profile field `AEA_CONTEXT_FIELD_PASSWORD` | 11.3 | header |
| `interactionState`, media playback APIs, capture state APIs, `themeColor`, `loadSimulatedRequest`, `loadFileRequest`, `URLsForApplicationsToOpenURL`, `setDefaultApplicationAtURL:...` | 12.0 | header |
| `elementFullscreenEnabled`, `siteSpecificQuirksModeEnabled` | 12.3 | header |
| `fullscreenState`, `lockdownModeEnabled`, viewport insets | 13.0 | header |
| `isInspectable`, `shouldPrintBackgrounds` | 13.3 | header |
| `dataStoreForIdentifier`, `removeDataStoreForIdentifier`, `fetchAllDataStoreIdentifiers`, `WKWebsiteDataStore.identifier`, `proxyConfigurations`, `inactiveSchedulingPolicy`, `setCookiePolicy`, `allowsInlinePredictions` | **14.0 (our floor)** | header |
| `writingToolsBehavior`, `isWritingToolsActive` | 15.0 | header |
| `preferredHTTPSNavigationPolicy` | 15.2 | header |
| `webExtensionController` (Safari Web Extensions in WKWebView) | 15.4 | header |
| `WKWebsiteDataStore fetchDataOfTypes:/restoreData:`, `WKWebView fetchDataOfTypes:/restoreData:`, `setCookies:`, `obscuredContentInsets`, `isBlockedByScreenTime` | 26.0 | header |
| `securityRestrictionMode` | 26.4 | header |
| `WKJSHandle`, `WKDOMNodeSnapshot`, `WKContentWorldConfiguration`, `worldWithConfiguration:`, `getCookiesForURL:`, `willSubmitForm:`, `loadURL:`, `addBuffer:name:contentWorld:` | 27.0 | header |

Side note for a later track: `WKWebExtensionController` (15.4) means WebExtensions (Safari-format) can run inside our `WKWebView`s on macOS. Worth its own research doc.

---

## 16. Risks and open questions

1. **(SPI)** `_setWindowOcclusionDetectionEnabled:` is the single load-bearing private call for agent tabs. Guard with `respondsToSelector:`, keep the fallback path tested in CI (a flag that skips the SPI), and re-run probe 1 on every macOS beta. Mac App Store review may flag private selectors; our distribution is Developer ID (see `packaging-distribution.md`), where this is a stability risk, not a review risk.
2. Hidden host focus semantics (`document.hasFocus() == false`) may change site behaviour. Needs a site survey.
3. App Nap and WebContent process throttling over long (more than a few minutes) unattended agent runs: only 45 s was measured. Run a 30-minute soak with `beginActivityWithOptions` on and off.
4. Memory per WebContent process and the practical cap on parallel agent tabs on 8 GB machines.
5. `callAsyncJavaScript` behaviour across navigations (completion may be dropped or come back with an error): all agent calls need our own timeout plus a navigation-generation check.
6. Whether a stored `WKFrameInfo` from a script message stays valid for later `inFrame:` calls (pre-27 frame addressing depends on it).
7. Keychain data-protection entitlements require a provisioning profile with Developer ID; decide before the password manager lands.
8. `NSWindowSharingType::None` is reportedly not honored by ScreenCaptureKit on macOS 15+; only matters for privacy of agent pages during the user's own screen sharing (host is off-screen anyway).
9. The traffic-light inset trick depends on AppKit's titlebar view hierarchy; prefer the toolbar-style approach if it looks acceptable.
10. Crate policy decision: allow the rest of the objc2 generated family (AVFoundation, CoreMedia, CoreVideo, CoreGraphics, Security, UniformTypeIdentifiers) or hand-write those FFI declarations.

---

## Appendix A. Probe programs

All were local scratch programs, built with `clang -fobjc-arc -framework Cocoa -framework WebKit [...]`:

| Probe | What it checked |
|---|---|
| `probe.m` | 13 visibility configurations (table in 9.1), snapshot in each with `afterScreenUpdates` NO and YES |
| `probe2.m` | 8 parallel hidden-host tabs sharing a `dataStoreForIdentifier` store for 45 s; re-parenting between host windows |
| `probe3.m` | Snapshot throughput and pixel size vs `snapshotWidth` and `afterScreenUpdates` |
| `probe4.m` | Isolated world visibility, reply handlers, custom scheme, `interactionState` class/archive/restore, store identity, SPI selector presence (`_setWindowOcclusionDetectionEnabled:`, `_setPageMuted:`, `_mediaMutedState`, `_webProcessIdentifier`, `_killWebContentProcess`, `_setOverrideDeviceScaleFactor:`, `_setTopContentInset:`, `_getMainResourceDataWithCompletionHandler:`, `_isPlayingAudio`, `_setMediaCaptureEnabled:` all respond on 27.2) |
| `probe5.m` | Snapshot to AVAssetWriter H.264 MP4, verified with ffprobe and frame extraction |
| `probe6.m` | Snapshot rect beyond the viewport (white), `createPDFWithConfiguration:nil` page size |
| `probe7.m` | Trusted `NSEvent` click and key injection into a hidden-host web view |
| `aea.c` | AEA password encryption round trip and wrong-password failure (`clang aea.c -lAppleArchive`) |

---

## Verification notes

Adversarial check, December 2026, macOS 27.2.1 (build 26B131), arm64, Xcode SDK 27.2. Sources: SDK headers, local crate sources (objc2 0.6.5, objc2-foundation / objc2-app-kit / objc2-web-kit / objc2-core-foundation 0.3.2, wry 0.58.2, tao 0.38.0), WebKit `main` source on GitHub, Apple developer forums, and re-runs of the probe binaries plus three new micro-probes (`spi.m`, `pol.m`, `modal.m`, and `probe7.m` with the SPI line commented out). Labels: CONFIRMED, WRONG (with correction), UNVERIFIED.

### WRONG (fix these in the body)

1. **Find in page minimum version (section 8).** `-[WKWebView findString:withConfiguration:completionHandler:]` is `API_AVAILABLE(macos(11.0))` (`WKWebView.h:524`), not 10.15.4.
2. **`inactiveSchedulingPolicy` default (section 9.4).** The header does not state a default, but at runtime a fresh `WKPreferences` and a `WKWebView`'s `configuration.preferences` both return `0` = `WKInactiveSchedulingPolicySuspend` on 27.2.1 (`pol.m`, `spi.m`). "leave `Throttle` (macOS default)" is wrong: the default is Suspend. Keep setting `Throttle` explicitly for user tabs (section 6.1 already does) and `None` for agent configs. Also note the header scopes the policy to web views that are "inactive and detached from the view hierarchy".
3. **Cargo feature `NSNumber` (section 2.1) does not exist** in objc2-foundation 0.3.2 and will make `cargo` fail with an unknown-feature error. `NSNumber` is generated in `src/generated/NSValue.rs:142` and gated by the `NSValue` feature, which is already listed. Remove `"NSNumber"`.
4. **Missing objc2-app-kit feature `NSGraphicsContext` (section 2.1).** `NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure` and `keyEventWithType_..._keyCode` are `#[cfg(feature = "NSGraphicsContext")]` (`NSEvent.rs:1076`, `:1091`). Without it, section 9.6 does not compile. Add `"NSGraphicsContext"`.
5. **`webView:requestGeolocationPermissionForOrigin:initiatedByFrame:decisionHandler:` (section 7.2)** is `API_AVAILABLE(macos(27.0))` (`WKUIDelegate.h:302`), resolving the "(verify minimum version)". It is not in objc2-web-kit 0.3.2, so implement it as a plain `#[unsafe(method(...))]` in `define_class!` and expect it to be called only on 27+.
6. **`WKContentWorldConfiguration` JS-handle property name (section 6.3).** The property is `jsHandleCreationEnabled` with `getter=isJSHandleCreationEnabled, setter=setJSHandleCreationEnabled:` (`WKContentWorldConfiguration.h:64`), not `JSHandleCreationEnabled`. The setter selector in the report is right.
7. **Probe 7 event order (section 9.3).** Re-runs (with and without the SPI) logged `click trusted=true`, `focus`, `key x trusted=true`, so focus arrives after the click but before the key, not "click, key, then focus". `document.hasFocus()` was `false` in both runs, as reported.
8. **Probe case M is confounded (sections 4.3, 9.1).** In `probe.m:105-110` the M window sits under the floating-level cover window and reported `occlusionState` 8192, so "hidden" there could come from occlusion and not from `setHidden:`. The conclusion is still right per WebKit source (a hidden view or ancestor makes `isViewVisible` return false, see below), but the probe does not isolate it. Re-test M with an uncovered window if the claim matters.
9. **Minor references.** `objc2_foundation::MainThreadMarker` (section 3.1 import) is a deprecated re-export (`objc2-foundation/src/lib.rs:215`, "Moved to `objc2::MainThreadMarker`"); import `objc2::MainThreadMarker`. The wry nested-run-loop call `acceptInputForMode_beforeDate` is at `wry-0.58.2/src/wkwebview/mod.rs:1610`, not about 1590.

### CONFIRMED

Background host (section 9):
- Re-ran `probe` on 27.2.1: all 13 rows reproduced. H (off-screen + SPI), J (alpha 0 under cover + SPI), K (covered + SPI) reported `visible` with 245 to 247 rAF and 380 interval ticks in the window; every other case reported `hidden`, 0 rAF, 10 to 11 interval ticks. Occlusion 8194 vs 8192 matches `NSWindowOcclusionStateVisible = 1 << 1`.
- WebKit source `Source/WebKit/UIProcess/mac/PageClientImplMac.mm` `isViewVisible(NSView*, NSWindow*)`: returns false with no window, with a hidden view or ancestor, with a non-visible window, or when `m_impl->windowOcclusionDetectionEnabled()` and `(occlusionState & NSWindowOcclusionStateVisible) != NSWindowOcclusionStateVisible`. This matches section 9.2, which can drop its "(verify)". Extra detail found: the window-visible and occlusion checks are skipped when an internal "background text extraction" mode is enabled (not exposed, do not rely on it), and `WebViewImpl` disables occlusion detection itself when `isInBaseSystem()`. `isVisuallyIdle()` also consults the flag.
- `_setWindowOcclusionDetectionEnabled:` and `_windowOcclusionDetectionEnabled` respond on 27.2.1 (`spi.m`), as do `_setPageMuted:`, `_setOverrideDeviceScaleFactor:`, `_webProcessIdentifier`, `_killWebContentProcess` and the rest of the probe 4 list (re-run).
- SPI history: declared in `WKWebViewPrivate.h` already in the pre-2017 `Source/WebKit2` tree, as the successor of the `WKView` `windowOcclusionDetectionEnabled` SPI added in 2013 for WebKitTestRunner (WebKit bug 111107). "Present since about macOS 10.13" is plausible and probably conservative; the exact first shipping OS is UNVERIFIED.
- Fallback trusted input: `probe7.m` with the SPI call commented out still produced `click trusted=true`, `key x trusted=true`, input value `x`. This answers open question "fallback path still delivers trusted input" for one short run.
- `NSWindowSharingNone`: Apple forum threads (including a DTS reply) report that `sharingType = .none` no longer excludes a window from ScreenCaptureKit on macOS 15+ and that there is no public API to prevent capture. Risk 8 stands (sources are forums, not Apple docs). `NSWindowSharingReadWrite` is deprecated 10.5 to 15.0 (`NSWindow.h:1069`).

Data stores, worlds, JS (section 6):
- Header: `dataStoreForIdentifier:`, `removeDataStoreForIdentifier:completionHandler:`, `fetchAllDataStoreIdentifiers:`, `proxyConfigurations` (`NSArray<nw_proxy_config_t>`), `setCookiePolicy:completionHandler:`, `allowsInlinePredictions`, `inactiveSchedulingPolicy` (enum order Suspend, Throttle, None) are all macOS 14.0. Same UUID returns the same store object (re-probed in `spi.m` and probe 4).
- objc2-web-kit 0.3.2 signatures: `WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID, mtm)`, `removeDataStoreForIdentifier_completionHandler(.., &DynBlock<dyn Fn(*mut NSError)>, mtm)`, `fetchAllDataStoreIdentifiers(&DynBlock<dyn Fn(NonNull<NSArray<NSUUID>>)>, mtm)`, `WKContentWorld::worldWithName(&NSString, mtm)`, `pageWorld(mtm)`, `WKWebViewConfiguration::new(mtm)`, `WKUserContentController::new(mtm)`, `callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(&NSString, Option<&NSDictionary<NSString, AnyObject>>, Option<&WKFrameInfo>, &WKContentWorld, Option<&DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>>)`, reply handler `&DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>`, `WKWebView::handlesURLScheme(&NSString, mtm)`.
- Runtime: `handlesURLScheme:@"http"` = YES, `@"orbweave"` = NO. Probe 4 re-run: page world sees `undefined` for agent globals, agent world sees its own values, `postMessage` arrives with world `agent` and `isMainFrame` 1, `interactionState` is `WKNSData`, conforms to `NSSecureCoding`, archives to 954 bytes, and restore gives `canGoBack == 1`; custom-scheme page cookies: 0.
- `WKProcessPool` deprecation string is exactly "Creating and using multiple instances of WKProcessPool no longer has any effect." with `macos(10.10, 12.0)`.
- macOS 27 additions all exist in SDK 27.2 and none are in objc2-web-kit 0.3.2: `WKJSHandle` (`getWindowProxyFrameWithCompletionHandler:`, `sourceFrame`, weak `contentWorld`), `WKDOMNodeSnapshot`, `WKContentWorldConfiguration` (`allowAccessingClosedShadowRoots`, `autofillScriptingEnabled`, `elementUserInfoEnabled`, `legacyBuiltinOverridesEnabled`, `nodeSnapshotCreationEnabled`, `inspectable`), `+worldWithConfiguration:` (world name is nil, confirming "cannot be looked up by name"), JS entry points `window.webkit.createJSHandle(...)` and `window.webkit.createNodeSnapshot(...)`, `addBuffer:name:contentWorld:`, `webView:willSubmitForm:submissionHandler:`, `getCookiesForURL:completionHandler:`, `loadURL:`, and `WKWebpagePreferences` `alternateRequest`, `overrideReferrer`, `allowsJSHandleCreationInPageWorld`, `globalPrivacyControlEnabled`.
- macOS 26 items present in objc2-web-kit 0.3.2: `isBlockedByScreenTime`, `fetchDataOfTypes_completionHandler` (web view and data store), `webView_shouldGoToBackForwardListItem_willUseInstantBack_completionHandler`.

Delegates (section 7): objc2-web-kit 0.3.2 signatures match the table for `decidePolicyForNavigationAction:preferences:decisionHandler:`, `decidePolicyForNavigationResponse:decisionHandler:` (`DynBlock<dyn Fn(WKNavigationResponsePolicy)>`), `didStartProvisionalNavigation:` (`Option<&WKNavigation>`), `createWebViewWithConfiguration:...` (returns `Option<Retained<WKWebView>>`), confirm panel (`DynBlock<dyn Fn(Bool)>`), text input (`DynBlock<dyn Fn(*mut NSString)>`), open panel (`DynBlock<dyn Fn(*mut NSArray<NSURL>)>`), download destination (`DynBlock<dyn Fn(*mut NSURL)>`). `#[unsafe(method_id(...))]` is still supported by objc2 0.6.5 `define_class!` and wry uses it for `createWebViewWithConfiguration` (`wry_web_view_ui_delegate.rs:180`). wry calls `open_panel.runModal()` and guards nil `openPanel` (`:110-124`). `contextMenuConfigurationForElement:` is `API_AVAILABLE(ios(13.0))` only, confirming "iOS-only".

Page operations and versions (sections 8 and 15): header availability confirmed for `takeSnapshotWithConfiguration:` 10.13, `createPDFWithConfiguration:` and `createWebArchiveDataWithCompletionHandler:` 11.0, `pageZoom` 11.0, `startDownloadUsingRequest:` / `resumeDownloadFromResumeData:` 11.3, media playback / capture-state / `interactionState` / `loadSimulatedRequest` / `loadFileRequest` / `themeColor` / `underPageBackgroundColor` 12.0, `upgradeKnownHostsToHTTPS` 11.3, `elementFullscreenEnabled` and `siteSpecificQuirksModeEnabled` 12.3, `lockdownModeEnabled` and `fullscreenState` 13.0, `inspectable` and `shouldPrintBackgrounds` 13.3, `writingToolsBehavior` 15.0, `preferredHTTPSNavigationPolicy` 15.2, `WKWebExtensionController` 15.4, `setCookies:`, `obscuredContentInsets`, `isContentRuleListRedirect` 26.0, `securityRestrictionMode` 26.4. Note: `WKPDFConfiguration.allowTransparentBackground` is 14.0 (the PDF call itself is 11.0). `WKErrorJavaScriptExceptionOccurred` exists; there is no separate public "async function rejected" error code.

Snapshots and recording (sections 8, 10):
- `WKSnapshotConfiguration.h:45`: "snapshotWidth represents the width in points". Probe 3 re-run: 125.3 snapshots/s at 2560x1600. Probe 6 re-run: 800x3000 rect gave a 1600x6000 image with a white bottom, `createPDF(nil)` gave 1 page of 800x3000.
- Existing `out.mp4` inspected with ffprobe: `h264`, `High`, 1280x800, 150 frames. `AVVideoProfileLevelH264HighAutoLevel` is macOS 10.9; `AVAssetWriter.movieFragmentInterval` exists; `SCStreamConfiguration.capturesAudio` is macOS 13.0.

Run loop and threading (section 3):
- `dispatch/queue.h`: `struct dispatch_queue_s _dispatch_main_q;` and inline `dispatch_get_main_queue()` returns `DISPATCH_GLOBAL_OBJECT(dispatch_queue_main_t, _dispatch_main_q)`; `dispatch_async_f(queue, void *context, dispatch_function_t)` and `dispatch_after_f(when, queue, context, work)` with `typedef void (*dispatch_function_t)(void *)`.
- Modal case resolved: `modal.m` scheduled a `dispatch_after_f` job on the main queue, then ran `-[NSAlert runModal]`; the job ran in `NSModalPanelRunLoopMode` and its `abortModal` ended the modal session (returned -1001).
- objc2-core-foundation 0.3.2: `CFRunLoopSource::new(Option<&CFAllocator>, CFIndex, *mut CFRunLoopSourceContext)`, context fields `version, info, retain, release, copyDescription, equal, hash, schedule, cancel, perform` (callbacks are `extern "C-unwind"`), `CFRunLoop::main()`, `add_source(Option<&CFRunLoopSource>, Option<&CFRunLoopMode>)`, `kCFRunLoopCommonModes: Option<&CFRunLoopMode>`, `signal()`, `wake_up()`. No `Send`/`Sync` impl for `CFRunLoopSource`, so the newtype is needed. tao uses `CFRunLoopSourceContext` in `event_loop.rs:332`.
- objc2-foundation: `beginActivityWithOptions_reason(NSActivityOptions, &NSString) -> Retained<ProtocolObject<dyn NSObjectProtocol>>`, `NSActivityOptions::UserInitiatedAllowingIdleSystemSleep` exists.

Windows, menus, AppKit (sections 4, 5, 9.3, 9.6): objc2-app-kit 0.3.2 has `NSWindowSharingType::None` (0), `NSWindowCollectionBehavior::{Transient, Stationary, IgnoresCycle}`, `NSWindowToolbarStyle::UnifiedCompact`, `performWindowDragWithEvent` (macOS 10.11 in header), `setTabbingMode`, `setSharingType`, `setAnimationBehavior`, `orderBack`, `setExcludedFromWindowsMenu`, `unsafe setReleasedWhenClosed`. NSEvent constructors match the shown argument order and return `Option<Retained<NSEvent>>`. tao `inset_traffic_lights` is at `view.rs:1036`. wry sets cookie string keys `"HttpOnly"` (`mod.rs:1283`) and `"SameSite"` (`:1288`). All other Cargo features in section 2.1 exist in the 0.3.2 crates.

Crypto, compression, keychain (section 13):
- AEA (`AEADefs.h`, `AEAContext.h`, `AEAStreams.h`): `AEA_PROFILE__HKDF_SHA256_AESCTR_HMAC__SYMMETRIC__NONE = 1`, `..._SCRYPT__NONE = 5`, `AEA_CONTEXT_FIELD_COMPRESSION_ALGORITHM = 3`, `..._SYMMETRIC_KEY = 9`, `..._PASSWORD = 19` (comment: macOS 11.3), `AEA_CONTEXT_FIELD_REPRESENTATION_RAW = 0`, `AEAProfile` is `uint32_t`. `AEAContextCreateWithProfile`, `AEAContextCreateWithEncryptedStream`, `AEAEncryptionOutputStreamOpen(stream, ctx, AAFlagSet, int n_threads)`, `AEADecryptionInputStreamOpen`, `AEADecryptionRandomAccessInputStreamOpen(stream, ctx, size_t alloc_limit, flags, n_threads)` are macOS 11.0; `AEAContextGenerateFieldBlob` is 12.0. `libAppleArchive.tbd` ships in the SDK. `aea` re-run: 25-byte round trip ok, wrong password gives a NULL stream, file is 19,456 bytes starting with `AEA1`.
- `compression.h`: `COMPRESSION_ZLIB = 0x205` and the comment says "The encoded format is the raw DEFLATE format as described in IETF RFC 1951" (equivalent to `deflateInit2(..., -15, ...)`), resolving that "(verify)". `COMPRESSION_BROTLI = 0xB02` (12.0) has an encoder ("We implement Brotli level 2 encoder only"), resolving the Brotli "(verify)". `COMPRESSION_LZBITMAP = 0x702` is buffer-only, 12.0. New on 27: `COMPRESSION_LZRAVEN = 0xD05` and `COMPRESSION_LZMESH = 0xE05`, buffer API only. System `libz.tbd` is in the SDK.
- CommonCrypto: no `CCCryptorGCM` or `kCCModeGCM` in any public SDK header; `kCCModeCTR = 4`; `CCRandomGenerateBytes` is macOS 10.10.
- Security: `kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM` macOS 10.13, `kSecUseDataProtectionKeychain` macOS 10.15, `errSecMissingEntitlement = -34018`, `SecRandomCopyBytes(SecRandomRef, size_t, void *)`.

Default browser (section 14): `setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:` and `toOpenContentType:` are macOS 12.0, `URLsForApplicationsToOpenURL:` 12.0, `URLForApplicationToOpenURL:` 10.6. `LSSetDefaultHandlerForURLScheme` is `API_DEPRECATED("Use -[NSWorkspace setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:] instead.", macos(10.4, API_TO_BE_DEPRECATED))` and `LSCopyDefaultHandlerForURLScheme` is deprecated `macos(10.4, 10.15)`. `application:openURLs:` is macOS 10.13 and its header comment confirms it receives `CFBundleURLTypes` URLs and document types with no `NSDocument` class, and that implementing it suppresses `application:openFile(s):`.

Repo facts: workspace `Cargo.toml` has `fastrand = "2"` (line 14, used by `crates/model`) and `panic = "abort"` (line 23).

### UNVERIFIED (still open after this pass)

- Probe 2 (8 tabs, one store, 45 s, 57 rAF/s) was not re-run; App Nap and throttling over multi-minute runs; memory per WebContent process.
- Whether a stored `WKFrameInfo` stays usable for later `inFrame:` calls.
- `callAsyncJavaScript` rejection surfacing as `WKErrorJavaScriptExceptionOccurred` (not re-probed; the header has no other candidate code).
- Data-protection keychain needing a provisioning profile with Developer ID (the -34018 value is confirmed; the signing requirement was not tested).
- Content-blocker `redirect` / `modify-headers` actions for non-extension apps, rule-count limits, compile times.
- `LSHandlerRank` inside `CFBundleURLTypes`: documented for `CFBundleDocumentTypes`; for URL types it is not documented and is probably ignored (harmless).
- Whether an `NSAppleEventManager` `kAEGetURL` handler takes precedence over `application:openURLs:` (commonly reported, not in the header).
- Exact Settings "Default web browser" eligibility criteria on 27, the WebsiteDataStore on-disk path, ImageIO WebP writing, `orbweave://` secure-context status, quarantine xattr on downloads, `drawsBackground` alternative, key-equivalent ordering with `preventDefault()`.
- The exact first macOS release that shipped `_setWindowOcclusionDetectionEnabled:` on `WKWebView`.
