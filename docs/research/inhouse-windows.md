# Windows platform layer, in-house (windows / windows-sys + webview2-com)

Status: research, December 2026. Scope: everything the Windows backend needs below the shared command registry: the Win32 window and message loop, the custom title bar, DPI, accelerators, the WebView2 environment, profile and controller model, the hidden agent host, every WebView2 API the browser uses, recording with Media Foundation, and the OS crypto, secret, randomness and compression APIs. Default browser registration closes the document.

Sources read for this report:

- `webview2-com-sys 0.39.1` generated bindings (`src/bindings.rs`), `webview2-com 0.39.1` (`callback.rs`, `options.rs`, `lib.rs`).
- `wry 0.58.2` `src/webview2/mod.rs` and `tao 0.38.0` `src/platform_impl/windows/*` (MIT/Apache, read as reference only for how they call the OS).
- `windows 0.62.2` crate sources, to confirm function names, signatures and constants.

Every interface method name in this document was checked against the 0.39.1 bindings. Minimum SDK and runtime versions come from the WebView2 release notes, not re-fetched, and are marked `[approx]`; anything not confirmed by reading code or docs is marked `[uncertain]` or `[spike]` (needs a prototype on real Windows before we rely on it).

---

## 1. Decisions at a glance

| Topic | Decision |
|---|---|
| Bindings | `windows 0.62` for Win32/WinRT, `webview2-com 0.39` (plus its `-sys`) for WebView2 COM. No `windows-sys` unless a crate needs a no-COM leaf; `windows` already covers everything. |
| Loader | Keep the Microsoft loader statically linked: `webview2-com-sys` already links `WebView2LoaderStatic.lib` on `target_env = "msvc"`. No `WebView2Loader.dll` to ship. Ship MSVC only. A pure Rust loader is a later option, not v1. |
| OS baseline | Windows 11 primary, Windows 10 22H2 (build 19045) minimum. WebView2 Evergreen Runtime required, enforce a minimum runtime version at startup. |
| Process model | One app process, one UI thread (STA) that owns every HWND and every WebView2 object. All other threads (MCP, CLI pipe, HTTP, encoders) talk to it only through the command queue. |
| Command queue | `Mutex<VecDeque<Job>>` + `AtomicBool` "posted" flag + one `PostMessageW(WM_APP_DRAIN)` to a message-only window. Coalesced, bounded drain per pass. |
| Data stores | One `CoreWebView2Environment` (one user data folder) for the whole app. One WebView2 profile per Space (`ICoreWebView2ControllerOptions::SetProfileName`). Ephemeral agent sessions use `SetIsInPrivateModeEnabled(true)`. All tabs, human or agent, share one browser process. |
| Agent background tabs | Same profile as the Space, hosted in a hidden host: off-screen, non-activating, tool top-level windows, controller `IsVisible = true` so the page renders and can be captured. Promotion to the visible window uses `ICoreWebView2Controller::SetParentWindow` (no reload). |
| Sleeping tabs | Human tabs that are not shown: `SetIsVisible(false)`, then `MemoryUsageTargetLevel = LOW`, then `TrySuspend` after an idle timeout, then `Close()` (discard) after a longer one. |
| CDP | Use `CallDevToolsProtocolMethod` on Windows for the things only CDP can do correctly (trusted input, full page screenshots, isolated worlds, accessibility tree, screencast fallback). Behind the shared command registry with per-OS capability flags. No remote debugging port, ever. |
| Recording | Windows.Graphics.Capture on the tab's own top-level host window into D3D11 textures, encoded by `IMFSinkWriter` to H.264 in MP4, hardware MFT preferred. CDP `Page.startScreencast` as fallback. |
| Secrets | Vault master key (32 random bytes from `BCryptGenRandom`) stored in Credential Manager (`CredWriteW`, `CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`). Vault records sealed with CNG AES-256-GCM. Passphrase export uses PBKDF2-HMAC-SHA256. |
| Compression | Compression API (`cabinet.dll`), `COMPRESS_ALGORITHM_XPRESS_HUFF` for local data. Not portable across OSes; see section 15 for the cross-OS answer. |
| Title bar | Custom: `WM_NCCALCSIZE` removes the caption, HTML tab strip uses CSS `app-region: drag` (`ICoreWebView2Settings9::SetIsNonClientRegionSupportEnabled`), caption buttons drawn natively so Windows 11 Snap Layouts work (`HTMAXBUTTON`). |
| Accelerators | One keymap generated from the command registry, matched in `ICoreWebView2Controller::add_AcceleratorKeyPressed` (page focused) and `WM_KEYDOWN`/`WM_SYSKEYDOWN` (native focus). Browser builtin shortcuts disabled with `ICoreWebView2Settings3::SetAreBrowserAcceleratorKeysEnabled(false)`. |

---

## 2. Crates, features and what they pull in

### 2.1 Cargo

```toml
[target.'cfg(windows)'.dependencies]
webview2-com = "0.39"
windows-core = "0.62"
windows = { version = "0.62", features = [
  "Win32_Foundation",
  "Win32_Graphics_Gdi",
  "Win32_Graphics_Dwm",
  "Win32_Graphics_Direct3D",
  "Win32_Graphics_Direct3D11",
  "Win32_Graphics_Dxgi",
  "Win32_Graphics_Dxgi_Common",
  "Win32_Graphics_Imaging",
  "Win32_Media_MediaFoundation",
  "Win32_Media_Audio",
  "Win32_Security",
  "Win32_Security_Authorization",
  "Win32_Security_Cryptography",
  "Win32_Security_Credentials",
  "Win32_Storage_Compression",
  "Win32_Storage_FileSystem",
  "Win32_System_Com",
  "Win32_System_Com_StructuredStorage",
  "Win32_System_LibraryLoader",
  "Win32_System_Memory",
  "Win32_System_Pipes",
  "Win32_System_ProcessStatus",
  "Win32_System_Registry",
  "Win32_System_Threading",
  "Win32_System_WinRT",
  "Win32_System_WinRT_Direct3D11",
  "Win32_System_WinRT_Graphics_Capture",
  "Win32_UI_HiDpi",
  "Win32_UI_Input_KeyboardAndMouse",
  "Win32_UI_Shell",
  "Win32_UI_WindowsAndMessaging",
  "Foundation",
  "Graphics_Capture",
  "Graphics_DirectX",
  "Graphics_DirectX_Direct3D11",
] }
```

Feature names were checked against `windows-0.62.2/Cargo.toml`. Trim when the code exists; unused features only cost compile time.

### 2.2 Transitive cost (honest accounting)

- `windows-core 0.62` depends on `windows-implement` and `windows-interface`, which are proc macros on `syn 2`, `quote`, `proc-macro2`. These are compile-time only and are inherent to the `windows` crate, so the policy already accepts them by allowing `windows`.
- `webview2-com` adds `webview2-com-macros` (also `syn`/`quote`/`proc-macro2`, compile time only).
- `webview2-com-sys` has a build dependency on `thiserror 2` (build script only). Nothing of it lands in the binary.
- Runtime code in the final binary: only `windows*` and `webview2-com*`. No `tokio`, no `serde` inside them.

If the policy wants zero proc-macro build deps from the WebView2 side, the fallback is `webview2-com-sys` only and implementing completion handlers ourselves with `#[windows_core::implement]` (same proc macro family, so it buys nothing). Recommendation: accept `webview2-com`.

### 2.3 Things in webview2-com to use and to avoid

Use:

- The handler types (`CreateCoreWebView2EnvironmentCompletedHandler::create(Box<dyn FnMut ...>)`, `ExecuteScriptWithResultCompletedHandler`, `WebMessageReceivedEventHandler`, ...) in `callback.rs`. They implement the COM handler interfaces around Rust closures.
- `CoreWebView2EnvironmentOptions` in `options.rs`: an in-Rust implementation of `ICoreWebView2EnvironmentOptions` through `...Options8`.
- `CoreWebView2CustomSchemeRegistration` in `options.rs`.
- `take_pwstr` / `pwstr` helpers to turn `CoTaskMemAlloc` strings into `String` and free them.

Avoid:

- `webview2_com::wait_with_pump` and every `wait_for_async_operation` helper. They run a nested `GetMessage` loop until a channel fires. Nested loops re-enter our window procedures and WebView2 event handlers, which is exactly the re-entrancy WebView2's threading doc warns about, and they block the command queue. Every async WebView2 call in our code completes into a continuation that runs on the UI thread from the handler itself.

Known binding bug: the generated `ICoreWebView2EnvironmentOptions4::SetCustomSchemeRegistrations(count) -> Result<ICoreWebView2CustomSchemeRegistration>` is wrong (the `windows` generator read the input array as an out param). `webview2-com` works around it with `IFixedEnvironmentOptions4` (`options.rs` around line 463). Always go through `CoreWebView2EnvironmentOptions::set_scheme_registrations` (or the fixed interface), never the raw `-sys` method.

SDK level: `webview2-com-sys 0.38.2` moved to WebView2 SDK 1.0.3650.58, and 0.39.0 updated again. The bindings expose `ICoreWebView2_2` through `ICoreWebView2_28`, `ICoreWebView2Environment` through `Environment15`, `EnvironmentOptions` through `Options8`, `Controller` through `Controller4`, `ControllerOptions` through `Options4`, `Profile` through `Profile8`, `Settings` through `Settings9`.

---

## 3. OS and runtime baseline

| Requirement | Minimum | Why |
|---|---|---|
| Windows | 10 22H2 (19045), Windows 11 21H2+ primary | Windows 10 consumer ESU ended Oct 2026; WebView2 Runtime dropped Windows 7/8.1 after runtime 109. Per-monitor V2 needs 1703; Windows.Graphics.Capture needs 1903; borderless capture needs Windows 11 (build 22000) or Server 2022 (20348). |
| WebView2 Runtime | Evergreen, enforce `>= 130.0.0.0` `[approx, pick at implementation time]` | Gives every interface used below without per-feature fallbacks. Check with `GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut pwstr)` and `CompareBrowserVersions`. |
| Architecture | x64 and ARM64, MSVC toolchain | `WebView2LoaderStatic.lib` exists for `x64`, `x86`, `arm64` in the crate; GNU targets would need `WebView2Loader.dll`. |
| Windows N editions | Need Media Feature Pack for recording | Media Foundation H.264 encoder is missing on N/KN editions until the pack is installed. Detect and surface a capability error. |

Runtime missing: `GetAvailableCoreWebView2BrowserVersionString` fails (HRESULT for `ERROR_FILE_NOT_FOUND`). The installer runs the Evergreen bootstrapper (`MicrosoftEdgeWebview2Setup.exe /silent /install`) if absent. The runtime is preinstalled on Windows 11 and on updated Windows 10. Do not ship Fixed Version (roughly 250 MB, no security updates unless we ship them).

Runtime updates: an update is staged while we run; `ICoreWebView2Environment::add_NewBrowserVersionAvailable` fires. The new version is used only after every WebView2 in every process using this user data folder is closed. Offer "restart to update" UI; agents get a `browser.update_available` event.

---

## 4. Threading and the command queue

### 4.1 Rules WebView2 imposes

- Every `ICoreWebView2*` object is bound to the STA thread that created its environment. Calls from other threads fail with `RPC_E_WRONG_THREAD` or misbehave.
- Every completion handler and event handler runs on that same thread, dispatched from its message loop. No messages pumped means no completions.
- Handlers must not block and must not start a nested loop. Work that needs another WebView2 call after an event (for example `NewWindowRequested` creating a new controller) must take a deferral (`args.GetDeferral()`) and continue from a posted message. wry does the same with `dispatch_handler` (`PostMessageW` of a boxed closure to a subclassed HWND).

`CoInitializeEx(None, COINIT_APARTMENTTHREADED)` once at the top of the UI thread, before creating any window. `OleInitialize` instead if we use OLE drag and drop for our own native drop targets.

### 4.2 Shape

```
 MCP stdio thread ─┐
 MCP HTTP thread  ─┤   Job = Box<dyn FnOnce(&mut Ui) + Send>
 CLI pipe thread  ─┼─► UiQueue { jobs: Mutex<VecDeque<Job>>, posted: AtomicBool, hwnd: isize }
 encoder threads  ─┤          │ PostMessageW(hwnd, WM_APP_DRAIN, 0, 0) only when posted flips false -> true
 timers           ─┘          ▼
                     UI thread: GetMessageW loop ─► msg-only window proc ─► drain up to N jobs
                                                         └─► job calls WebView2, its completion handler
                                                             sends the reply on the job's reply channel
```

Details:

- The drain target is a message-only window: `CreateWindowExW(.., class, .., Some(HWND_MESSAGE), ..)`. It never appears, never gets broadcast messages, and its HWND is stable for the app's life. Store it as `isize` because `HWND` in `windows 0.62` wraps a raw pointer and is not `Send`.
- Message id: `WM_APP + 1` is enough because the message-only window is ours. `RegisterWindowMessageW` is only needed for messages that cross processes (single-instance forwarding, section 17).
- Coalescing: producers push, then `if !posted.swap(true, AcqRel) { PostMessageW(...) }`. The window proc stores `posted = false` before draining so a push during the drain posts again. This keeps the thread's posted-message queue (limit 10,000 per thread by default) far from full even with thousands of agent calls per second.
- Bounded drain: run at most 64 jobs or 8 ms per `WM_APP_DRAIN`, then re-post if the queue is not empty. Input and paint messages interleave, so the visible window stays responsive while agents hammer the queue.
- Replies: each job carries a one-shot reply. Use `std::sync::mpsc::sync_channel(1)` or a small in-house `Oneshot<T>` (`Mutex<Option<T>> + Condvar`). WebView2 completion handlers are `FnMut` closures, so move the sender into an `Option` and `take()` it.
- Timeouts: the caller thread waits with a deadline (`recv_timeout`). The UI side never waits. A late completion after timeout just finds a dropped receiver.
- Timers on the UI thread: `SetTimer(Some(msg_hwnd), id, ms, None)` and handle `WM_TIMER`. For many timers, one in-house timer wheel ticked by one `SetTimer`.

### 4.3 Message loop

```rust
pub fn run(ui: &mut Ui) -> i32 {
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 == 0 { return msg.wParam.0 as i32; }
        if r.0 == -1 { return -1; }
        if ui.keymap.translate_native(&msg) { continue; }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
```

`GetMessageW` is enough; nothing on the UI thread waits on kernel handles. If that changes (for example waiting on a `HANDLE` from overlapped pipe I/O), switch to `MsgWaitForMultipleObjectsEx(&handles, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)` followed by a `PeekMessageW(.., PM_REMOVE)` drain, as tao does in `event_loop.rs`. Keep I/O off the UI thread and this never comes up.

### 4.4 Optional second UI thread for agents `[spike]`

WebView2 allows several environments created on different UI threads with the same user data folder and identical options; they share one browser process and therefore the same profiles and cookie jars. If that holds in a spike, the hidden agent host can live on its own STA thread with its own message loop and queue, so a burst of agent `WebResourceRequested` or `WebMessageReceived` traffic never delays human input. Cost: promoting an agent tab to the visible window then crosses threads, and `SetParentWindow` with a parent owned by another thread is not something to rely on, so promotion would become "navigate a new visible tab to the same URL" instead of a reparent. v1: single UI thread; revisit only if profiling shows UI latency.

---

## 5. Windows: class, styles, DPI

### 5.1 Window classes

| Class | Purpose | Styles |
|---|---|---|
| `AppMain` | Visible browser window | `WS_OVERLAPPEDWINDOW` (keeps snap, Aero shake, min/max animations), `CS_HREDRAW | CS_VREDRAW` not needed because WebView2 children paint themselves. Background brush `None`, we paint the frame color in `WM_PAINT` or rely on Mica. |
| `AppHost` | Hidden agent host, one top-level window per agent tab (see 9.3) | `WS_POPUP`, ex `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`. Never `WS_EX_APPWINDOW`. |
| `AppMsg` | Message-only command window | parent `HWND_MESSAGE` |

`RegisterClassExW` with `WNDCLASSEXW { lpfnWndProc, hInstance: GetModuleHandleW(None), lpszClassName, hIcon, hIconSm, hCursor: LoadCursorW(None, IDC_ARROW) }`. Per-window Rust state goes in `GWLP_USERDATA` (`SetWindowLongPtrW` in `WM_NCCREATE` from `CREATESTRUCTW::lpCreateParams`), the usual pattern tao uses.

### 5.2 DPI awareness

- Primary: application manifest with `<dpiAwareness>PerMonitorV2</dpiAwareness>` and `<dpiAware>true/pm</dpiAware>` (fallback element). PerMonitorV2 needs Windows 10 1703.
- Belt and braces at startup: `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`; ignore the error if the manifest already set it (it fails with `ERROR_ACCESS_DENIED` once awareness is set).
- Per window DPI: `GetDpiForWindow(hwnd)`; frame metrics with `GetSystemMetricsForDpi(SM_CXFRAME, dpi)` + `GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)`; window sizing with `AdjustWindowRectExForDpi`.
- `WM_DPICHANGED`: `HIWORD(wParam)` is the new DPI, `lParam` points to the suggested `RECT`; apply it with `SetWindowPos(hwnd, None, r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE)` and relayout.
- WebView2 side, visible windows: keep the defaults. `ICoreWebView2Controller3::BoundsMode` default `COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS` (bounds in physical pixels) and `ShouldDetectMonitorScaleChanges = TRUE`, so the controller follows the monitor and `RasterizationScale` tracks it. Our layout code works in physical pixels from `GetClientRect`.
- WebView2 side, hidden host: deterministic scale for screenshots. `SetShouldDetectMonitorScaleChanges(false)`, `SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RASTERIZATION_SCALE)`, `SetRasterizationScale(requested_dsf)` (1.0 default, 2.0 for "retina" screenshots), then `SetBounds` in DIPs. An off-screen window has no real monitor, so we must not let the OS pick a scale.

### 5.3 Manifest without a crate

No `embed-resource`/`winres`. The MSVC linker embeds a manifest directly:

```rust
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("windows/app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
        println!("cargo:rerun-if-changed={}", manifest.display());
    }
}
```

Manifest contents: `supportedOS` Windows 10/11 GUID `{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}`, `dpiAwareness PerMonitorV2`, `longPathAware true`, `activeCodePage UTF-8` (so `*A` APIs and the CRT treat strings as UTF-8; we still call `*W` everywhere). The exe icon needs a `.res`: build.rs runs `rc.exe` from the Windows SDK (found through `%WindowsSdkDir%` or `vswhere`) on a tiny `.rc` file and passes the `.res` with `cargo:rustc-link-arg-bins=`. In-house, about 40 lines.

---

## 6. Custom title bar

Goal: Arc-like chrome where the tab strip and sidebar are HTML in a "chrome" WebView2, the window keeps native resize borders, shadow, snap, and Windows 11 Snap Layouts.

### 6.1 Frame

1. Create with `WS_OVERLAPPEDWINDOW`.
2. `WM_NCCALCSIZE` with `wParam == TRUE`: let `DefWindowProcW` compute the standard client rect into `NCCALCSIZE_PARAMS.rgrc[0]`, then restore its `top` to the original window top (removes the caption, keeps left/right/bottom resize frame). When maximized (`IsZoomed`), add the frame thickness (`SM_CYFRAME + SM_CXPADDEDBORDER` for the window DPI) to `top` so content is not clipped off-screen. Keep the 1 px auto-hide taskbar gap tao implements (`SHAppBarMessage(ABM_GETAUTOHIDEBAR, ..)`). Return 0. tao's `WM_NCCALCSIZE` handler is a good reference for both `wParam` forms.
3. `DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cyTopHeight: 1, ..Default::default() })` to keep the DWM shadow and the 1 px top border on Windows 10.
4. Trigger a frame recalculation after creation: `SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER)`.
5. Windows 11 cosmetics (all `DwmSetWindowAttribute`, errors ignored on Windows 10):
   - `DWMWA_USE_IMMERSIVE_DARK_MODE` (20) `BOOL` for dark caption glyphs and borders.
   - `DWMWA_SYSTEMBACKDROP_TYPE` (38) `DWMSBT_MAINWINDOW` (Mica), Windows 11 22H2 (22621)+. The chrome WebView2 then needs a transparent default background (`ICoreWebView2Controller2::SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, .. })`) and transparent CSS where Mica should show.
   - `DWMWA_WINDOW_CORNER_PREFERENCE` (33) `DWMWCP_ROUND`.
   - `DWMWA_CAPTION_COLOR` (35), `DWMWA_BORDER_COLOR` (34) to match the theme.

### 6.2 Hit testing

- Drag regions in HTML: `ICoreWebView2Settings9::SetIsNonClientRegionSupportEnabled(true)` on the chrome WebView2 (wry turns this on too), then CSS `app-region: drag` on the tab strip background and `app-region: no-drag` on interactive elements. WebView2 then treats those regions as caption: drag to move, double-click to maximize, right-click for the system menu. Runtime support from SDK 1.0.2420.47 `[approx]`. Behaviour in windowed (HWND) hosting rather than composition hosting `[spike]`: if it does not work, fall back to posting `{"type":"drag"}` from JS on `mousedown` and calling `ReleaseCapture(); SendMessageW(main, WM_NCLBUTTONDOWN, HTCAPTION, 0)`.
- Resize edges: the WebView2 child HWND covers the client area and swallows `WM_NCHITTEST`, so leave a resize band uncovered: inset the chrome WebView2 by the resize border on the top edge (`SM_CYFRAME + SM_CXPADDEDBORDER`, scaled) and handle `WM_NCHITTEST` in `AppMain` returning `HTTOP`, `HTTOPLEFT`, `HTTOPRIGHT` there. Left/right/bottom borders already exist because `WM_NCCALCSIZE` kept them.
- Caption buttons and Snap Layouts: Snap Layouts appear only when `WM_NCHITTEST` returns `HTMAXBUTTON` for the maximize button. HTML buttons inside a windowed WebView2 cannot produce that. The enum `COREWEBVIEW2_NON_CLIENT_REGION_KIND_MINIMIZE / _MAXIMIZE / _CLOSE` exists, but it is surfaced through `ICoreWebView2CompositionController4::GetNonClientRegionAtPoint`, i.e. composition hosting only. Decision: leave a native strip in the top-right corner (3 buttons x 46 px x 32 px at 96 DPI, scaled) that the chrome WebView2 does not cover, paint the three glyphs natively (GDI `ExtTextOutW` with the "Segoe Fluent Icons" font on Windows 11, "Segoe MDL2 Assets" on Windows 10: E921 minimize, E922 maximize, E923 restore, E8BB close), and return `HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE` from `WM_NCHITTEST`. Handle `WM_NCLBUTTONDOWN`/`WM_NCLBUTTONUP` for those codes ourselves (DefWindowProc draws classic buttons otherwise) and track hover with `WM_NCMOUSEMOVE` + `TrackMouseEvent(TME_LEAVE | TME_NONCLIENT)`.
- Fullscreen (F11 or page `requestFullscreen` via `add_ContainsFullScreenElementChanged`): drop `WS_OVERLAPPEDWINDOW`, set `WS_POPUP`, size to `GetMonitorInfoW(MonitorFromWindow(..)).rcMonitor`, return 0 from `WM_NCCALCSIZE`.

---

## 7. Accelerators and keyboard

There is one keymap, generated from the command registry (each command has `id`, `default_keys`, `when` context). Two entry points feed it:

1. Focus inside any WebView2 (page or chrome): `ICoreWebView2Controller::add_AcceleratorKeyPressed`. Args: `KeyEventKind` (`COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN`, `_KEY_UP`, `_SYSTEM_KEY_DOWN`, `_SYSTEM_KEY_UP`), `VirtualKey`, `KeyEventLParam`, `PhysicalKeyStatus` (`RepeatCount`, `ScanCode`, `IsExtendedKey`, `IsMenuKeyDown`, `WasKeyDown`, `IsKeyReleased`). Modifiers via `GetKeyState(VK_CONTROL)`, `VK_SHIFT`, `VK_MENU`, `VK_LWIN`/`VK_RWIN` inside the handler (the Microsoft sample app does this). On a match: `args.SetHandled(true)` and enqueue the command. `ICoreWebView2AcceleratorKeyPressedEventArgs2::SetIsBrowserAcceleratorKeyEnabled(false)` can veto a single builtin per event.
2. Focus on a native HWND (rare: caption buttons, hidden host never has focus): `WM_KEYDOWN` / `WM_SYSKEYDOWN` checked in `keymap.translate_native` before `TranslateMessage`.

Notes:

- The event only fires for "accelerator" keys: something with Ctrl or Alt held, or a key that produces no character (F1..F24, Esc, arrows with modifiers). Single-letter shortcuts (vim-style, `/` for command bar) must be handled by a `keydown` listener in our injected page script that posts to the host; that path is the same on every OS.
- `ICoreWebView2Settings3::SetAreBrowserAcceleratorKeysEnabled(false)` on every tab: disables builtin Ctrl+F, Ctrl+P, Ctrl+R/F5, Ctrl+Shift+I, Ctrl+plus/minus, Ctrl+S, Alt+Left/Right and so on, so our registry owns them (find, print, reload, zoom, devtools, back/forward all become registry commands with MCP tools and CLI verbs). Clipboard, editing and Tab focus keys stay with the page because they are not "browser accelerators".
- `ICoreWebView2ControllerOptions4::SetAllowHostInputProcessing(true)` `[uncertain semantics, approx SDK 1.0.2739+]` lets the host see input before the browser; not needed with the scheme above.
- `TranslateAcceleratorW` / `CreateAcceleratorTableW` are not used: they only see messages for HWNDs in our thread's queue, and WebView2 key input is routed through its own windows.
- Keyboard focus between chrome and page: `ICoreWebView2Controller::MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)` and `add_MoveFocusRequested` (Tab out of the page into chrome UI).

---

## 8. WebView2 loader

### 8.1 What exists

`webview2-com-sys 0.39.1` declares the loader exports (`CreateCoreWebView2EnvironmentWithOptions`, `GetAvailableCoreWebView2BrowserVersionString`, `GetAvailableCoreWebView2BrowserVersionStringWithOptions`, `CompareBrowserVersions`, `CreateCoreWebView2Environment`) through a custom `link_webview2!` macro in `src/lib.rs`:

- `target_env = "msvc"`: `#[link(name = "WebView2LoaderStatic", kind = "static")]`. The static loader is linked into our exe. Nothing to ship.
- other targets: `#[link(name = "WebView2Loader.dll")]`, which needs the DLL next to the exe.

Its `build.rs` copies `x64/`, `x86/`, `arm64/` `WebView2Loader.dll`, `.dll.lib`, `WebView2LoaderStatic.lib` into `OUT_DIR` and adds the link search path, and links `advapi32`.

### 8.2 Options

| Option | Pros | Cons |
|---|---|---|
| A. Static `WebView2LoaderStatic.lib` (default via webview2-com-sys on MSVC) | Zero runtime files, Microsoft maintained runtime discovery (registry, channels, env vars, policies), supported | MSVC only, opaque binary blob in the build |
| B. Ship `WebView2Loader.dll` | Works on GNU | Extra file, DLL search order hijack risk (must load from app dir only) |
| C. In-house Rust loader | No blob; full control of channel search and logging | Must call the runtime's undocumented export (`CreateWebViewEnvironmentWithOptionsInternal` in `EmbeddedBrowserWebView.dll`), behaviour can change with runtime updates, unsupported by Microsoft |

What an in-house loader has to do (for the record, `[uncertain, based on the open reimplementations in webview/webview's built-in loader and OpenWebView2Loader]`):

1. Honour `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, `WEBVIEW2_USER_DATA_FOLDER`, `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, `WEBVIEW2_RELEASE_CHANNEL_PREFERENCE`, plus the matching group policies under `HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\`.
2. Find the Evergreen runtime: value `pv` and `location` under `SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` in HKLM (WOW6432Node on x64) and HKCU, then the Beta/Dev/Canary client GUIDs if channel search allows.
3. `LoadLibraryExW("<runtime>\\<version>\\EBWebView\\<arch>\\EmbeddedBrowserWebView.dll", None, LOAD_WITH_ALTERED_SEARCH_PATH)`, `GetProcAddress("CreateWebViewEnvironmentWithOptionsInternal")`, call it with `(checkRunningInstance = 1, runtimeType = 0 (installed), userDataFolder, options, handler)`.

Decision: A. Revisit C only if we ever need a GNU build or a feature the static loader lacks. The loader is a Microsoft SDK component delivered by an allowed binding crate, not a third-party library, so it fits the policy.

---

## 9. Environments, profiles, controllers

### 9.1 One environment, profile per Space

Two ways to isolate Spaces:

| Approach | API | Processes | Memory | Notes |
|---|---|---|---|---|
| Separate user data folder per Space | `CreateCoreWebView2EnvironmentWithOptions(None, udf_space_n, options, handler)` per Space | One browser process + GPU + network + utility processes per Space | Roughly 100 to 150 MB fixed overhead per Space before any tab `[approx]` | Strongest isolation; each Space can have different browser arguments; total cost grows with Spaces |
| One user data folder, one WebView2 profile per Space | `ICoreWebView2Environment10::CreateCoreWebView2ControllerOptions()`, `ICoreWebView2ControllerOptions::SetProfileName("space-<id>")`, `CreateCoreWebView2ControllerWithOptions(parent, &opts, handler)` | One browser process, one GPU process, one network service for all Spaces; renderers per site per profile | Fixed overhead paid once | Profiles are fully separate cookie jars, storage, cache, permissions, history, autofill; same browser arguments for all |

Decision: one environment, profile per Space. That is the memory win, and isolation between profiles is the same Chromium "profile" boundary Edge uses between its own user profiles.

Profile facts:

- Data lives in `<UDF>\EBWebView\<ProfileName>\`. `ICoreWebView2Profile::ProfilePath` returns it.
- Name rules: up to 64 characters, ASCII letters, digits and `#@$()+-_~.` and space, case-insensitive `[approx, from the API reference]`. Use `space-<ulid>`; never the user-visible Space name.
- Get the profile from any tab: `ICoreWebView2_13::Profile()`.
- Profile-wide APIs: `ICoreWebView2Profile::SetPreferredColorScheme`, `SetDefaultDownloadFolderPath`; `Profile2::ClearBrowsingData(kinds, handler)`, `ClearBrowsingDataInTimeRange`, `ClearBrowsingDataAll`; `Profile3::SetPreferredTrackingPreventionLevel`; `Profile4::SetPermissionState`, `GetNonDefaultPermissionSettings`; `Profile5::CookieManager`; `Profile6::SetIsPasswordAutosaveEnabled`, `SetIsGeneralAutofillEnabled`; `Profile7::AddBrowserExtension`, `GetBrowserExtensions`; `Profile8::Delete()` + `add_Deleted` (delete a Space: close all its tabs, call `Delete`, data is removed on next browser start if files are locked).
- A profile is shared live by every controller that names it inside this environment. Two tabs with `ProfileName = "space-a"` see each other's cookies and `localStorage` immediately, exactly like two tabs in Chrome.

Environment creation (once, at startup, on the UI thread):

```rust
let options = CoreWebView2EnvironmentOptions::default();
unsafe {
    options.set_additional_browser_arguments(BROWSER_ARGS.to_string());
    options.set_language(user_ui_locale());
    options.set_exclusive_user_data_folder_access(true);
    options.set_enable_tracking_prevention(true);
    options.set_are_browser_extensions_enabled(false);
    options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
    options.set_scheme_registrations(vec![Some(app_scheme_registration())]);
    CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(udf_path),
        &ICoreWebView2EnvironmentOptions::from(options),
        &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            ui_continue(move |ui| ui.on_environment(hr, env));
            Ok(())
        })),
    )?;
}
```

(Setter names follow `webview2-com`'s `CoreWebView2EnvironmentOptions`; check exact names when writing the code.)

- `ExclusiveUserDataFolderAccess = TRUE` (`EnvironmentOptions2`): no other process can open our user data folder while we run. This forces the CLI and any second instance to go through the running app's command pipe instead of spinning up a private WebView2 on the same profile (which would fail or corrupt state anyway, since Chromium locks profiles).
- Every environment created on the same UDF must use identical options or creation fails with `HRESULT_FROM_WIN32(ERROR_INVALID_STATE)`. Keep the option set in one constant.
- `BROWSER_ARGS` (one string for the whole browser process): `--disable-features=msSmartScreenProtection,msWebOOUI,msPdfOOUI,CalculateNativeWinOcclusion` (wry disables the first three; the last one is for the hidden host, see 9.3). Optionally `--autoplay-policy=no-user-gesture-required` for agent media tests (global, so off by default). Never `--remote-debugging-port`.
- `AllowSingleSignOnUsingOSPrimaryAccount`: leave FALSE. It silently signs Microsoft/Entra sites in with the Windows account, which agents should not get by default.

UDF location: `%LOCALAPPDATA%\<App>\WebView2` (`SHGetKnownFolderPath(&FOLDERID_LocalAppData, ..)`). Never under Program Files, never roaming.

### 9.2 Controller per tab

```rust
let env10: ICoreWebView2Environment10 = env.cast()?;
let opts = env10.CreateCoreWebView2ControllerOptions()?;
opts.SetProfileName(&HSTRING::from(profile))?;
opts.SetIsInPrivateModeEnabled(ephemeral)?;
if let Ok(o3) = opts.cast::<ICoreWebView2ControllerOptions3>() {
    o3.SetDefaultBackgroundColor(theme_bg)?;
}
if let Ok(o2) = opts.cast::<ICoreWebView2ControllerOptions2>() {
    o2.SetScriptLocale(&HSTRING::from(locale))?;
}
env10.CreateCoreWebView2ControllerWithOptions(parent_hwnd, &opts, &handler)?;
```

Per new tab, before the first navigation (order matters, these must all be registered before `Navigate` so nothing is missed):

1. `ICoreWebView2::Settings()`: `SetIsStatusBarEnabled(false)`, `SetAreDefaultContextMenusEnabled(true)` (or false plus `ICoreWebView2_11::add_ContextMenuRequested` for our own menu), `SetAreDevToolsEnabled(dev_mode)`, `SetIsZoomControlEnabled(false)` (zoom is a registry command), `SetIsBuiltInErrorPageEnabled(true)`, `SetAreDefaultScriptDialogsEnabled(!agent_tab)`; `Settings3::SetAreBrowserAcceleratorKeysEnabled(false)`; `Settings4::SetIsPasswordAutosaveEnabled(false)` if our vault owns passwords; `Settings5::SetIsPinchZoomEnabled`; `Settings6::SetIsSwipeNavigationEnabled(true)`; `Settings8::SetIsReputationCheckingRequired` (SmartScreen per tab).
2. Event handlers (section 10).
3. `AddScriptToExecuteOnDocumentCreated` for the agent runtime script (section 10.1).
4. `ICoreWebView2Controller::SetBounds(RECT)`, `SetIsVisible(...)`.
5. `Navigate(&HSTRING)` or `ICoreWebView2_2::NavigateWithWebResourceRequest` (custom headers, POST) using `ICoreWebView2Environment2::CreateWebResourceRequest(uri, method, postData IStream, headers)`.

Closing a tab: remove handlers (or drop the closures), `ICoreWebView2Controller::Close()`, drop the COM references.

### 9.3 Hidden host for agent tabs

Requirements: agent tabs share the user's logged-in Space data, never appear or take focus, render for screenshots and recording, run many in parallel, and can be promoted to the visible window.

Data sharing is free: create the agent controller with the same `ProfileName` as the Space. Same environment, same browser process, same live cookie jar and storage.

The hard part is rendering. With `ICoreWebView2Controller::SetIsVisible(false)` Chromium marks the page hidden: `document.visibilityState == "hidden"`, `requestAnimationFrame` stops, timers are throttled (1 per second, and "intensive wake-up throttling" to 1 per minute for chained timers after 5 minutes), no frames are produced, and `CapturePreview` / CDP screenshots of such a view are unreliable (Puppeteer historically calls `Page.bringToFront` before screenshots for this reason) `[spike]`. So agent tabs stay `IsVisible = true` but live where nobody sees them:

- One `AppHost` top-level window per agent tab (they are cheap: an HWND and a few KB). Per-tab top-level windows make per-tab recording possible because Windows.Graphics.Capture captures top-level windows only (`IGraphicsCaptureItemInterop::CreateForWindow`), and each tab gets its own viewport size.
- Styles `WS_POPUP`, ex `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`: no taskbar button, not in Alt+Tab, never activated on click.
- Position fully outside the virtual screen: `x = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 1000`. Recompute on `WM_DISPLAYCHANGE` and `WM_SETTINGCHANGE` (broadcasts reach top-level windows, not message-only windows; the visible main window forwards them).
- Show with `ShowWindow(hwnd, SW_SHOWNOACTIVATE)` and `SetWindowPos(.., SWP_NOACTIVATE)`. Never `SetForegroundWindow`.
- Chromium's native window occlusion tracker would see an off-screen window as occluded and hide the page anyway, so the environment disables it (`--disable-features=CalculateNativeWinOcclusion`). Human tabs are unaffected because we hide them explicitly with `SetIsVisible(false)` on tab switch and on `WM_SIZE` with `SIZE_MINIMIZED`, which is what drives visibility in WebView2 in the first place.
- Deterministic viewport: controller `SetBoundsMode(USE_RASTERIZATION_SCALE)`, `SetShouldDetectMonitorScaleChanges(false)`, `SetRasterizationScale(dsf)`, `SetBounds(RECT { 0, 0, 1280, 800 })` in DIPs; host window sized to match in physical pixels.
- Audio: `ICoreWebView2_8::SetIsMuted(true)` by default for agent tabs.
- Dialogs: `SetAreDefaultScriptDialogsEnabled(false)` plus `add_ScriptDialogOpening` so `alert/confirm/prompt/beforeunload` never pop a window; the agent decides (`args.Accept()`, `SetResultText`) under a deferral, with a policy timeout.
- Focus side effects: an agent page calling `window.focus()` or `element.focus()` affects only its own off-screen window, which cannot activate because of `WS_EX_NOACTIVATE`.

Alternatives considered:

| Alternative | Why not (v1) |
|---|---|
| `SetIsVisible(false)` and flip to true briefly for each capture | Simple, but pages run throttled between captures, and the first frame after unhiding can take 100+ ms `[uncertain]`; keep as the low-power mode for idle agent tabs |
| `DWMWA_CLOAK` on the host window | Cloaked windows count as occluded for Chromium (fine with the flag) but Windows.Graphics.Capture may deliver black or no frames for cloaked windows `[uncertain]`; off-screen is safer |
| Layered window with alpha 0 | DWM may skip composing it; capture becomes black `[uncertain]` |
| Message-only parent (`HWND_MESSAGE`) | No real window to render into or capture |
| Composition hosting (`ICoreWebView2Environment3::CreateCoreWebView2CompositionController` with a DirectComposition visual never attached to a target) | Could avoid HWNDs entirely, but we would forward all input ourselves (`ICoreWebView2CompositionController::SendMouseInput`, `SendPointerInput`), and whether Chromium renders into a detached visual tree is unknown `[spike]`; worth a spike later if HWND count ever matters |

Promotion to a visible tab: `ICoreWebView2Controller::SetParentWindow(main_hwnd)`, then `SetBoundsMode(USE_RAW_PIXELS)`, `SetShouldDetectMonitorScaleChanges(true)`, `SetBounds(tab_rect)`, `NotifyParentWindowPositionChanged()`, destroy the empty host window. The page does not reload; state, scroll and in-flight requests survive. Demotion is the reverse. Same UI thread required (section 4.4).

### 9.4 Parallelism and memory

- Many tabs in parallel cost renderer processes, not threads: Chromium site isolation gives roughly one renderer per site per profile (tens of MB each, more for heavy apps). The UI thread only dispatches events; JS runs out of process. Throughput limits are CPU and memory, not our loop.
- Agent tab budget: configurable concurrent cap (default 8), queue the rest. Report per-tab memory with `ICoreWebView2Environment13::GetProcessExtendedInfos` (each `ICoreWebView2ProcessExtendedInfo` gives `ProcessInfo` with `ProcessId`, `Kind` and `AssociatedFrameInfos`, mapping renderer pids to frames and tabs) and `K32GetProcessMemoryInfo(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, ..), PROCESS_MEMORY_COUNTERS_EX2)` for private bytes. Renderers can be shared between same-site tabs, so attribute shared processes proportionally.
- `ICoreWebView2_19::SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)` on tabs that are not shown and agent tabs that are idle; back to `_NORMAL` before use. It is a hint: Chromium trims caches and may page out. SDK `[approx 1.0.1774.30]`.
- Sleeping (human tabs not shown for N minutes): requires `IsVisible == false`, then `ICoreWebView2_3::TrySuspend(handler)` (completion gives `isSuccessful`), `IsSuspended()`, `Resume()`. Suspended pages run no script and no timers. It can fail or be refused (audio playing, active media capture, the call made while visible) `[approx, check HRESULTs]`. Becoming visible resumes automatically; resume explicitly before agent calls. Memory is reclaimed only once every page in that renderer is suspended, because renderers are shared `[uncertain]`.
- Discarding (tab not shown for a long time): store URL, title, favicon, scroll position (via script), `Close()` the controller, recreate on activation.
- Crash recovery: `ICoreWebView2::add_ProcessFailed`. `COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED` / `_RENDER_PROCESS_UNRESPONSIVE`: show a sad-tab page in the chrome UI, offer reload (agents get a `tab.crashed` event and retry policy). `_BROWSER_PROCESS_EXITED`: every controller in the environment is dead; recreate the environment and restore tabs from session state. `ICoreWebView2Environment5::add_BrowserProcessExited` reports the exit kind and pid.

---

## 10. WebView2 API map (what we use and how)

### 10.1 Script injection and evaluation

- `AddScriptToExecuteOnDocumentCreated(js, handler)`: runs before any page script in every new document, top frame and child frames, for the rest of the tab's life. The completion gives an id for `RemoveScriptToExecuteOnDocumentCreated`. Used for the agent runtime (DOM snapshot, element refs, action helpers, message bridge). Registered before the first `Navigate`.
- `ExecuteScript(js, handler)`: top-level frame, result is a JSON string (`"null"` for undefined; exceptions also come back as `null`, indistinguishable).
- `ICoreWebView2_21::ExecuteScriptWithResult(js, handler)`: handler gets `ICoreWebView2ExecuteScriptResult` with `Succeeded`, `ResultAsJson`, `TryGetResultAsString(&mut pwstr, &mut is_string)`, and `Exception()` -> `ICoreWebView2ScriptException` (`Name`, `Message`, `LineNumber`, `ColumnNumber`, `ToJson`). Use this everywhere; agents need real errors. SDK `[approx 1.0.2210.55]`.
- Neither awaits Promises. Pattern: the script stores the Promise result and posts it back with `chrome.webview.postMessage({id, result})`, or wraps in CDP `Runtime.evaluate { awaitPromise: true, returnByValue: true }` (section 11).
- Frames: `ICoreWebView2_4::add_FrameCreated` gives `ICoreWebView2Frame`; `ICoreWebView2Frame2::ExecuteScript`, `PostWebMessageAsJson`, `add_WebMessageReceived`, `add_NavigationStarting`, `add_DOMContentLoaded`; `Frame5::FrameId` and `ICoreWebView2_20::FrameId` for stable frame ids. Only frames whose creation we observed are reachable this way; nested iframes come through `ICoreWebView2Frame7::add_FrameCreated` `[approx]`.
- World: these scripts run in the page's main JavaScript world; a hostile page can monkeypatch `Element.prototype`, `JSON`, `postMessage`. WebView2 has no public isolated-world API. Options: capture pristine references at document start (our script runs first) and freeze them, or use CDP `Page.addScriptToEvaluateOnNewDocument { source, worldName: "agent", runImmediately: true }` / `Page.createIsolatedWorld` (Windows only). Cross-OS this maps cleanly: WKWebView has `WKContentWorld`, WebKitGTK has `webkit_script_world_new`, WebView2 has CDP isolated worlds. Decision: the agent runtime lives in an isolated world on all three OSes; on Windows that means CDP.

### 10.2 Messaging page -> host

- Page: `window.chrome.webview.postMessage(obj)` (structured clone of JSON-able values) or a string.
- Host: `ICoreWebView2::add_WebMessageReceived(handler)`; args `Source()` (URL of the sending document, always check the origin before trusting anything), `WebMessageAsJson()`, `TryGetWebMessageAsString()`. `ICoreWebView2WebMessageReceivedEventArgs2::AdditionalObjects` carries `File`/`FileSystemHandle` objects.
- Host -> page: `PostWebMessageAsJson` / `PostWebMessageAsString`, received by `chrome.webview.addEventListener("message", ..)`.
- `ICoreWebView2Settings::SetIsWebMessageEnabled(true)` is the default; it exposes `chrome.webview` to every page, including untrusted ones. The bridge protocol therefore authenticates: the injected script receives a per-tab random token (from `BCryptGenRandom`) in a closure and includes it in every message; messages without it are dropped. In the CDP isolated world the page cannot see the token at all; bindings use `Runtime.addBinding { name, executionContextName: "agent" }` + `Runtime.bindingCalled` instead of `chrome.webview`.
- `AddHostObjectToScript` (COM IDispatch exposed to JS): not used. Large attack surface, IDispatch boilerplate, no parity.

### 10.3 Navigation and page state events

`add_NavigationStarting` (`Uri`, `IsUserInitiated`, `IsRedirected`, `RequestHeaders`, `SetCancel`, `NavigationId`; `Args3::NavigationKind`), `add_ContentLoading`, `add_SourceChanged`, `add_HistoryChanged`, `add_DOMContentLoaded` (`ICoreWebView2_2`), `add_NavigationCompleted` (`IsSuccess`, `WebErrorStatus`; `Args2::HttpStatusCode`), `add_DocumentTitleChanged` + `DocumentTitle`, `ICoreWebView2_15::add_FaviconChanged` + `GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, handler)`, `add_ContainsFullScreenElementChanged`, `add_WindowCloseRequested`, `ICoreWebView2_12::add_StatusBarTextChanged` (link hover URL in our own status UI), `ICoreWebView2_18::add_LaunchingExternalUriScheme` (block or confirm `mailto:`, `ms-*`, app protocols; agents default deny), `ICoreWebView2_14::add_ServerCertificateErrorDetected` (agents: always cancel; humans: interstitial), `ICoreWebView2_10::add_BasicAuthenticationRequested` (vault lookup under a deferral), `ICoreWebView2_5::add_ClientCertificateRequested`, `ICoreWebView2_24::add_NotificationReceived` (route web notifications to our UI and to agents instead of system toasts), `ICoreWebView2_25::add_SaveAsUIShowing`, `ICoreWebView2_26::add_SaveFileSecurityCheckStarting`, `ICoreWebView2_27::add_ScreenCaptureStarting` (getDisplayMedia: deny for agent tabs). Navigation control: `Navigate`, `NavigateToString`, `Reload`, `Stop`, `GoBack`, `GoForward`, `CanGoBack`, `CanGoForward`. Zoom: `ICoreWebView2Controller::SetZoomFactor`.

### 10.4 Cookies

`ICoreWebView2Profile5::CookieManager()` (or `ICoreWebView2_2::CookieManager()`; same jar, the profile's):

- `GetCookies(uri_or_empty, handler)` -> `ICoreWebView2CookieList` (`Count`, `GetValueAtIndex`). Empty URI returns all cookies of the profile.
- `CreateCookie(name, value, domain, path)` -> set `Expires` (seconds since epoch, `-1` for session), `IsHttpOnly`, `SameSite` (`COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE/LAX/STRICT`), `IsSecure`, then `AddOrUpdateCookie(cookie)`.
- `CopyCookie`, `DeleteCookie(cookie)`, `DeleteCookies(name, uri)`, `DeleteCookiesWithDomainAndPath(name, domain, path)`, `DeleteAllCookies()`.

wry's `cookie_from_win32` / `cookie_into_win32` are a compact reference for field mapping. No cookie change event exists; poll or use CDP `Network.*` if ever needed. Cookie import from other browsers is out of scope for this track.

### 10.5 Screenshots

- `ICoreWebView2::CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG | _JPEG, stream, handler)`: captures the current viewport at device pixels into an `IStream` we supply. Stream: `SHCreateMemStream(None)` (returns `Option<IStream>`); after completion `IStream::Seek(0, STREAM_SEEK_SET)` then `Read` into a `Vec<u8>`, or `Stat` for the size. One call in flight per tab; serialize per tab. Works for agent tabs because they are `IsVisible = true` in the hidden host `[spike: confirm frames off-screen]`.
- Full page and element/clip shots, other formats, quality: CDP `Page.captureScreenshot { format: "png"|"jpeg"|"webp", quality, clip: { x, y, width, height, scale }, captureBeyondViewport: true, fromSurface: true }` returns base64 in the JSON (decode in a worker thread, in-house base64). This is the path for `screenshot --full-page` on Windows.
- Encoding/resizing in-house via WIC (`IWICImagingFactory`: `CreateDecoderFromStream`, `CreateBitmapScaler`, `CreateEncoder(&GUID_ContainerFormatPng, None)` or `&GUID_ContainerFormatJpeg`), off the UI thread. WIC ships a WebP decoder on Windows 10 1809+ but no WebP encoder `[uncertain]`; CDP gives webp directly.

### 10.6 PDF

- `ICoreWebView2Environment6::CreatePrintSettings()` -> `ICoreWebView2PrintSettings`: `SetOrientation`, `SetScaleFactor`, `SetPageWidth`/`SetPageHeight` (inches), `SetMarginTop/Bottom/Left/Right` (inches), `SetShouldPrintBackgrounds`, `SetShouldPrintSelectionOnly`, `SetShouldPrintHeaderAndFooter`, `SetHeaderTitle`, `SetFooterUri`. `ICoreWebView2PrintSettings2`: `SetPageRanges`, `SetPagesPerSide`, `SetCopies`, `SetCollation`, `SetColorMode`, `SetDuplex`, `SetMediaSize`, `SetPrinterName`.
- `ICoreWebView2_7::PrintToPdf(path, settings, handler)` writes a file. `ICoreWebView2_16::PrintToPdfStream(settings, handler)` returns an `IStream` (better for MCP: no temp file). `ICoreWebView2_16::Print(settings, handler)` prints to a printer silently; `ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER | _SYSTEM)`.
- One print operation per tab at a time; a second call while one is pending fails `[approx]`.

### 10.7 Audio

`ICoreWebView2_8`: `IsMuted`, `SetIsMuted`, `add_IsMutedChanged`, `IsDocumentPlayingAudio`, `add_IsDocumentPlayingAudioChanged`. Drives the tab speaker icon, "mute tab" command, and the "agent tabs muted by default" rule. SDK `[approx 1.0.1072.54]`.

### 10.8 New windows and popups

`add_NewWindowRequested`: args `Uri`, `IsUserInitiated`, `WindowFeatures` (`HasPosition`, `Left`, `Top`, `HasSize`, `Width`, `Height`, `ShouldDisplayMenuBar`, ...), `Args2::Name` (the `window.open` target name), `Args3::OriginalSourceFrameInfo`, `SetHandled`, `SetNewWindow(ICoreWebView2)`, `GetDeferral`.

- Default: `GetDeferral()`, post a job that creates a new tab controller in the same profile (and, for agent tabs, in the hidden host), and in its creation completion call `args.SetNewWindow(&new_webview)` then `deferral.Complete()`. The new WebView2 must not have navigated yet; WebView2 navigates it. This keeps `window.opener` and `postMessage` between opener and popup, which OAuth and payment popups need. wry's handler shows the same deferral pattern.
- The new controller must come from the same environment and, as far as I know, the same profile as the opener `[uncertain]`.
- `SetHandled(true)` without a new window cancels; `SetHandled(false)` lets WebView2 open its own popup window, which we never allow (it would bypass our window management).
- Agents get a `tab.opened` event with the new tab id and `opener_tab_id`.

### 10.9 Downloads

`ICoreWebView2_4::add_DownloadStarting`: args `DownloadOperation`, `ResultFilePath` / `SetResultFilePath`, `SetHandled(true)` (suppress the default download flyout), `SetCancel`, `GetDeferral`. `ICoreWebView2DownloadOperation`: `Uri`, `ContentDisposition`, `MimeType`, `TotalBytesToReceive`, `BytesReceived`, `EstimatedEndTime`, `ResultFilePath`, `State` (`IN_PROGRESS`, `INTERRUPTED`, `COMPLETED`), `InterruptReason`, `Cancel`, `Pause`, `Resume`, `CanResume`, `add_BytesReceivedChanged`, `add_EstimatedEndTimeChanged`, `add_StateChanged`. Profile default folder via `ICoreWebView2Profile::SetDefaultDownloadFolderPath`. The default flyout APIs (`ICoreWebView2_9::OpenDefaultDownloadDialog` etc.) are unused because downloads have their own registry commands and UI. Agent downloads go to a per-task folder and are reported as `download.completed { path, sha256 }` (SHA-256 via `BCryptHash(BCRYPT_SHA256_ALG_HANDLE, ..)`).

### 10.10 Permissions

`add_PermissionRequested`: args `Uri`, `PermissionKind` (`CAMERA`, `MICROPHONE`, `GEOLOCATION`, `NOTIFICATIONS`, `OTHER_SENSORS`, `CLIPBOARD_READ`, `MULTIPLE_AUTOMATIC_DOWNLOADS`, `FILE_READ_WRITE`, `AUTOPLAY`, `LOCAL_FONTS`, `MIDI_SYSTEM_EXCLUSIVE_MESSAGES`, `WINDOW_MANAGEMENT`, `UNKNOWN_PERMISSION`), `IsUserInitiated`, `State` / `SetState(COREWEBVIEW2_PERMISSION_STATE_DEFAULT | ALLOW | DENY)`, `GetDeferral`; `Args2::SetHandled` (stop the frame-level event from also reaching the webview level); `Args3::SetSavesInProfile` (persist or not).

Policy: human tabs show our own prompt (deferral + chrome UI), remember per origin per Space via `ICoreWebView2Profile4::SetPermissionState(kind, origin, state, handler)`; settings page lists `GetNonDefaultPermissionSettings`. Agent tabs: deny camera, microphone, geolocation, notifications, window management by default; allow clipboard read only for the agent's own clipboard command; everything configurable by the user, never by the agent.

### 10.11 Network interception, blocking, custom schemes

- Filters: `ICoreWebView2_22::AddWebResourceRequestedFilterWithRequestSourceKinds(uri_pattern, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_*, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT | _SHARED_WORKER | _SERVICE_WORKER | _ALL)`; older `AddWebResourceRequestedFilter(uri, context)` only sees document requests (no workers). Pattern is a wildcard URL (`*://*.doubleclick.net/*`).
- Handler: `add_WebResourceRequested`; args `Request()` (`Uri`, `Method`, `Content`, `Headers`), `ResourceContext`, `SetResponse(ICoreWebView2WebResourceResponse)`, `GetDeferral`. Responses: `ICoreWebView2Environment::CreateWebResourceResponse(content IStream, status, reason, headers)`. Block: status 403 with empty body, or a deliberately failing response. Rewrite headers: mutate `Request().Headers()` (`SetHeader`, `RemoveHeader`).
- Cost: every request matching a filter crosses IPC to our UI thread and back, synchronously unless deferred. A broad filter (`*`) on every tab slows all browsing and competes with the command queue. So:
  - Tracker blocking for humans: Edge's built-in tracking prevention, `ICoreWebView2Profile3::SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)` (requires `EnableTrackingPrevention = TRUE` at environment creation). Zero host cost.
  - Our own block lists: narrow filters (one per blocked domain pattern, contexts `SCRIPT | IMAGE | XML_HTTP_REQUEST | FETCH | MEDIA`), not a global `*`.
  - Agent request logging: `ICoreWebView2_2::add_WebResourceResponseReceived` (read-only, async, no filter needed; `Response().GetContent(handler)` for bodies) or CDP `Network.enable` when an agent explicitly asks for a HAR.
- Custom scheme for internal pages (`app://settings`, `app://newtab`): register at environment creation through `CoreWebView2CustomSchemeRegistration::new("app")` with `set_treat_as_secure(true)`, `set_has_authority_component(true)`, `set_allowed_origins([...])`, passed via `set_scheme_registrations`. Then `AddWebResourceRequestedFilterWithRequestSourceKinds("app://*", ALL, ALL)` and serve from memory (`SHCreateMemStream(Some(bytes))`). SDK `[approx 1.0.1587.40]`. wry still uses the old `http://<scheme>.localhost` workaround for Windows 7 era compatibility; we do not need it.
- Simpler alternative for static chrome UI assets: `ICoreWebView2_3::SetVirtualHostNameToFolderMapping("chrome.app.invalid", folder, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS)` serves a folder at `https://chrome.app.invalid/` with no per-request host callbacks. Use it for the chrome UI bundle; use the custom scheme only for dynamic internal pages.
- Content blocking parity note: macOS compiles block lists into `WKContentRuleList` (no per-request callbacks at all). On Windows the equivalent cost profile is tracking prevention plus narrow filters; a large EasyList-sized list via WebResourceRequested is not viable. Loading an MV3 content blocker as an unpacked extension (`AreBrowserExtensionsEnabled` + `ICoreWebView2Profile7::AddBrowserExtension(folder, handler)`) works technically but has no macOS/Linux parity; out of scope for v1.

### 10.12 Find in page

`ICoreWebView2_28::Find()` -> `ICoreWebView2Find`; options from `ICoreWebView2Environment15::CreateFindOptions()` -> `ICoreWebView2FindOptions` (`SetFindTerm`, `SetIsCaseSensitive`, `SetShouldMatchWord`, `SetShouldHighlightAllMatches`, `SetSuppressDefaultFindDialog(true)` so our chrome UI shows the bar). Calls: `Start(options, handler)`, `FindNext()`, `FindPrevious()`, `Stop()`, `MatchCount`, `ActiveMatchIndex`, `add_MatchCountChanged`, `add_ActiveMatchIndexChanged`. Newest interface in the SDK (`[approx SDK 1.0.3240+]`); on older runtimes fall back to the JS find in our injected runtime (also what agents use for "find text and return element refs", since `ICoreWebView2Find` reports counts, not positions).

### 10.13 Other useful bits

- DevTools for humans: `OpenDevToolsWindow()` (registry command `devtools.open`), `ICoreWebView2_6::OpenTaskManagerWindow()` (debug only).
- `ICoreWebView2Settings2::SetUserAgent` per tab. Default UA is Edge's (`... Chrome/x Safari/537.36 Edg/x`), which is what we want for sites that block "embedded browsers".
- `ICoreWebView2_17::PostSharedBufferToScript` + `ICoreWebView2Environment12::CreateSharedBuffer(size)`: zero-copy large data host -> page. Not needed v1.
- Clearing data: `ICoreWebView2Profile2::ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES | _ALL_DOM_STORAGE | _DISK_CACHE | ..., handler)`.

---

## 11. CallDevToolsProtocolMethod: use it or not

What it is: `ICoreWebView2::CallDevToolsProtocolMethod(method, params_json, handler)` returns the CDP result JSON; `ICoreWebView2_11::CallDevToolsProtocolMethodForSession(session_id, method, params, handler)` targets a child session (OOPIF, worker) attached with `Target.attachToTarget { flatten: true }`; events via `GetDevToolsProtocolEventReceiver("Page.screencastFrame")` -> `add_DevToolsProtocolEventReceived` (args `ParameterObjectAsJson`, `Args2::SessionId`). It is an in-process channel owned by the host: no port, no socket, no other process can attach. It is part of the OS-provided WebView2 runtime, so it does not violate the dependency policy.

Whether it works when `AreDevToolsEnabled = FALSE`: I believe yes (the setting governs the DevTools UI, not the host channel) `[spike]`.

Parity problem: WKWebView has no CDP; WebKitGTK has none either (its remote inspector speaks the WebKit inspector protocol, not CDP, and is not exposed as a host API). So anything built on CDP is Windows only.

Decision: use CDP on Windows where it is the only correct mechanism, keep the command registry semantic ("click element ref 42"), and let each backend pick its mechanism. Capability flags in `browser.capabilities` tell agents what is native vs emulated per OS.

| Need | Windows mechanism | Why CDP | macOS / Linux mechanism |
|---|---|---|---|
| Trusted click, type, scroll, drag without focus | `Input.dispatchMouseEvent`, `Input.dispatchKeyEvent`, `Input.insertText`, `Input.dispatchDragEvent` | Events are `isTrusted: true`, no OS focus or cursor movement. `SendInput` would steal focus; `SendMouseInput` exists only for composition hosting and has no keyboard counterpart | JS synthesized events (untrusted), plus OS event injection into the view where the platform allows `[other tracks]` |
| Isolated agent world | `Page.addScriptToEvaluateOnNewDocument { worldName }`, `Page.createIsolatedWorld`, `Runtime.addBinding { executionContextName }` | No public WebView2 API | `WKContentWorld`, `webkit_script_world_new` |
| Await Promises in eval | `Runtime.evaluate { awaitPromise, returnByValue, contextId }` | ExecuteScript does not await | `callAsyncJavaScript` (WKWebView), `webkit_web_view_evaluate_javascript` with promise handling `[other tracks]` |
| Full page screenshot | `Page.captureScreenshot { captureBeyondViewport: true }` | `CapturePreview` is viewport only | `WKWebView takeSnapshot` with full rect, WebKitGTK `webkit_web_view_get_snapshot(WEBKIT_SNAPSHOT_REGION_FULL_DOCUMENT)` |
| Accessibility tree | `Accessibility.getFullAXTree` | UI Automation on Chromium works but is slower and heavier | JS DOM-based snapshot |
| File upload | `DOM.setFileInputFiles` | No WebView2 file chooser hook | JS `DataTransfer` + `new File([...])` assigned to `input.files` (works in Chromium and WebKit; Windows uses it too when CDP is unavailable) |
| Viewport / device emulation | `Emulation.setDeviceMetricsOverride`, `Emulation.setUserAgentOverride`, `Emulation.setGeolocationOverride`, `Emulation.setTimezoneOverride` | No WebView2 API beyond UA | partial |
| Screencast fallback | `Page.startScreencast { format: "jpeg", quality, maxWidth, maxHeight, everyNthFrame }` + `Page.screencastFrameAck` | When Windows.Graphics.Capture is unavailable | platform capture |

Not used: `Fetch.*` interception (WebResourceRequested covers it), `Network.*` by default (cost), anything `Browser.*` that affects all profiles.

Rules: one CDP dispatcher per tab on the UI thread (sequence ids, pending map, event fan-out); results are parsed with `serde_json` off the UI thread when large (screenshots); domains are enabled lazily and disabled when no agent needs them.

---

## 12. Recording

### 12.1 Frame sources

| Source | API | Works for | Notes |
|---|---|---|---|
| A. Windows.Graphics.Capture (default) | `IGraphicsCaptureItemInterop::CreateForWindow(hwnd)` -> `GraphicsCaptureItem`; `Direct3D11CaptureFramePool::CreateFreeThreaded(device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)`; `pool.CreateCaptureSession(item)`; `session.StartCapture()`; `FrameArrived` -> `TryGetNextFrame()` -> `Surface()` -> `IDirect3DDxgiInterfaceAccess::GetInterface::<ID3D11Texture2D>()` | Visible main window, and each agent tab's own off-screen host window | Windows 10 1903+. `GraphicsCaptureSession::SetIsCursorCaptureEnabled(false)` (2004+). `SetIsBorderRequired(false)` removes the yellow border (Windows 11 / 20348+, after `GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)`). WinRT D3D device from `CreateDirect3D11DeviceFromDXGIDevice`. Capturing off-screen windows: DWM still updates the redirection surface `[spike]` |
| B. CDP screencast | `Page.startScreencast` events with base64 JPEG | Any tab that renders | 10 to 30 fps `[approx]`, frames only on paint, JPEG decode cost; fallback only |
| C. CapturePreview loop | repeated PNG captures | Any tab | 2 to 10 fps `[approx]`; thumbnails and "timelapse" mode only |

Captures the chrome UI too when the source is the main window; per-tab clean recordings use an agent tab (or a temporarily promoted host window) so only page pixels are captured.

### 12.2 Encoder: IMFSinkWriter to MP4/H.264

Setup (encoder thread, MTA: `CoInitializeEx(None, COINIT_MULTITHREADED)`):

1. `MFStartup(MF_VERSION, MFSTARTUP_FULL)` once per process; `MFShutdown` at exit.
2. D3D11 device: `D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, None, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, ..)`; `ID3D10Multithread::SetMultithreadProtected(true)` (MF uses the device from its own threads).
3. `MFCreateDXGIDeviceManager(&mut token, &mut manager)`; `manager.ResetDevice(&device, token)`.
4. Attributes: `MFCreateAttributes(&mut attrs, 4)`; `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = 1`; `MF_SINK_WRITER_D3D_MANAGER = manager`; `MF_TRANSCODE_CONTAINERTYPE = MFTranscodeContainerType_MPEG4`; `MF_LOW_LATENCY = 1` (optional).
5. `MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attrs)` -> `IMFSinkWriter`.
6. Output type (`MFCreateMediaType`): `MF_MT_MAJOR_TYPE = MFMediaType_Video`, `MF_MT_SUBTYPE = MFVideoFormat_H264`, `MF_MT_AVG_BITRATE` (for example 8 Mbit/s at 1080p30), `MF_MT_INTERLACE_MODE = MFVideoInterlace_Progressive`, `MF_MT_FRAME_SIZE = (width << 32) | height`, `MF_MT_FRAME_RATE = (num << 32) | den`, `MF_MT_PIXEL_ASPECT_RATIO = (1 << 32) | 1`, `MF_MT_MPEG2_PROFILE = eAVEncH264VProfile_High`. `MFSetAttributeSize` / `MFSetAttributeRatio` are inline helpers in `mfapi.h`, not DLL exports, so pack the `u64` ourselves and call `SetUINT64`. `AddStream(&out_type)` -> stream index.
7. Input type: `MFVideoFormat_NV12` with the same size/rate. Hardware encoders want NV12. Convert BGRA -> NV12 on the GPU with `ID3D11VideoDevice::CreateVideoProcessor` + `ID3D11VideoContext::VideoProcessorBlt` (in-house, about 150 lines). Giving the sink writer `MFVideoFormat_ARGB32` and letting it insert a converter also works but may fall back to the software color converter `[uncertain]`. `SetInputMediaType(stream, &in_type, None)`.
8. `BeginWriting()`.

Per frame:

1. Copy the capture texture into a pooled NV12 texture (video processor blt).
2. `MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &texture, 0, false)` -> `IMFMediaBuffer`; `IMF2DBuffer::GetContiguousLength` -> `SetCurrentLength`.
3. `MFCreateSample()`, `AddBuffer`, `SetSampleTime(t_100ns)`, `SetSampleDuration(d_100ns)`. Timestamps from `Direct3D11CaptureFrame::SystemRelativeTime` (already 100 ns units) minus the first frame's time. WGC delivers frames only on change; repeat the last frame on a timer or rely on variable frame rate timestamps (MP4 handles VFR).
4. `WriteSample(stream, &sample)`.

Finish: `Finalize()` (writes the `moov` atom; a crash before this leaves an unplayable file, so record in fragments or keep segments short `[uncertain whether MF exposes fragmented MP4 via MF_MPEG4SINK_* attributes]`).

Constraints: H.264 needs even width and height (round the host window size); the Microsoft software H.264 MFT (fallback when no GPU encoder) has a level cap around 4K `[approx]`; on N editions without the Media Feature Pack, `MFStartup` or `AddStream` fails, reported as `recording.unavailable`.

### 12.3 Audio (optional, v2)

Tab audio is produced by the WebView2 browser's audio service utility process, not by our process. WASAPI process loopback: `ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, &PROPVARIANT{ AUDIOCLIENT_ACTIVATION_PARAMS { ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, ProcessLoopbackParams: { TargetProcessId: browser_pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } } }, handler)` (Windows 10 2004, build 19041+). `browser_pid` from `ICoreWebView2::BrowserProcessId`. This captures every tab of the environment, so per-tab audio needs every other tab muted during the recording. Encode with the AAC encoder (`MF_MT_SUBTYPE = MFAudioFormat_AAC`, 44.1/48 kHz, `MF_MT_AUDIO_AVG_BYTES_PER_SECOND` 16000 or 24000) as a second sink writer stream.

---

## 13. Randomness and crypto (CNG)

All from `bcrypt.dll`. Use the pseudo algorithm handles (Windows 10+), which skip `BCryptOpenAlgorithmProvider` / `BCryptCloseAlgorithmProvider` and are thread-safe: `BCRYPT_AES_GCM_ALG_HANDLE` (481), `BCRYPT_HMAC_SHA256_ALG_HANDLE` (177), `BCRYPT_PBKDF2_ALG_HANDLE` (817), `BCRYPT_SHA256_ALG_HANDLE`. All checked present in `windows 0.62`.

### 13.1 Random

`BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG)` returns `NTSTATUS` (`.is_ok()` / `.ok()` in windows 0.62). Use for keys, nonces, bridge tokens, ids, `fastrand` replacement. Never fails in practice; treat failure as fatal.

### 13.2 AES-256-GCM

```rust
pub fn seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> windows_core::Result<Vec<u8>> {
    unsafe {
        let mut nonce = [0u8; 12];
        BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()?;
        let mut hkey = BCRYPT_KEY_HANDLE::default();
        BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut hkey, None, key, 0).ok()?;
        let mut tag = [0u8; 16];
        let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce.as_mut_ptr(),
            cbNonce: nonce.len() as u32,
            pbAuthData: aad.as_ptr() as *mut u8,
            cbAuthData: aad.len() as u32,
            pbTag: tag.as_mut_ptr(),
            cbTag: tag.len() as u32,
            ..Default::default()
        };
        let mut out = vec![0u8; 12 + plaintext.len() + 16];
        let mut written = 0u32;
        let status = BCryptEncrypt(
            hkey,
            Some(plaintext),
            Some(&info as *const _ as *const core::ffi::c_void),
            None,
            Some(&mut out[12..12 + plaintext.len()]),
            &mut written,
            BCRYPT_FLAGS(0),
        );
        let _ = BCryptDestroyKey(hkey);
        status.ok()?;
        out[..12].copy_from_slice(&nonce);
        out[12 + plaintext.len()..].copy_from_slice(&tag);
        Ok(out)
    }
}
```

(Sketch against windows 0.62 signatures, not compiled.)

- `BCRYPT_INIT_AUTH_MODE_INFO` is a C macro; filling `cbSize` + `dwInfoVersion` as above is what it does.
- With the GCM pseudo handle the chaining mode is already GCM. With an opened `BCRYPT_AES_ALGORITHM` handle set it explicitly: `BCryptSetProperty(h, BCRYPT_CHAINING_MODE, BCRYPT_CHAIN_MODE_GCM as bytes incl. NUL, 0)`.
- No IV argument and no padding flag for GCM; the nonce goes in the info struct.
- `BCryptDecrypt` with the same struct (tag as input) returns `STATUS_AUTH_TAG_MISMATCH` (`0xC000A002`) on tampering; map that to `VaultError::Tampered`.
- Format: `nonce(12) || ciphertext || tag(16)`, AAD = record id + schema version. Random 96-bit nonces are safe for well under 2^32 encryptions per key; rotate the data key long before that.

### 13.3 PBKDF2

`BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(password_utf8), Some(salt16), iterations, &mut out32, 0)`. Iterations: 600,000 for PBKDF2-HMAC-SHA256 (OWASP 2023 guidance). Older docs show passing a provider opened with `BCRYPT_ALG_HANDLE_HMAC_FLAG`; the HMAC pseudo handle is equivalent on Windows 10+ `[verify]`. Used only for passphrase-protected vault export/import and cross-OS sync, never for the local unlock path (that is the OS-protected master key).

### 13.4 Hashing

`BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out32)` one-shot (Windows 10+). HMAC: `BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(key), data, out)`.

---

## 14. Secret storage

### 14.1 DPAPI

`CryptProtectData(&CRYPT_INTEGER_BLOB { cbData, pbData }, w!("vault"), Some(&entropy_blob), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)`, then copy `out.pbData[..out.cbData]` and `LocalFree(HLOCAL(out.pbData as _))`. `CryptUnprotectData` reverses it. Bound to the Windows user's logon secret: safe against other users and offline disk theft, not against malware running as the same user (true of every OS keystore; Chrome/Edge `os_crypt` uses exactly this). Optional entropy adds an app-specific secret but is not a security boundary against same-user code.

### 14.2 Credential Manager

```rust
let blob: [u8; 32] = master_key;
let cred = CREDENTIALW {
    Type: CRED_TYPE_GENERIC,
    TargetName: PWSTR(target_w.as_mut_ptr()),
    CredentialBlobSize: blob.len() as u32,
    CredentialBlob: blob.as_ptr() as *mut u8,
    Persist: CRED_PERSIST_LOCAL_MACHINE,
    UserName: PWSTR(user_w.as_mut_ptr()),
    ..Default::default()
};
unsafe { CredWriteW(&cred, 0)? };
```

- Read: `CredReadW(w!("<App>/vault/master-key"), CRED_TYPE_GENERIC, None, &mut pcred)`, copy `CredentialBlob`, `CredFree(pcred as _)`. Delete: `CredDeleteW(target, CRED_TYPE_GENERIC, None)`.
- `CredentialBlob` is limited to `CRED_MAX_CREDENTIAL_BLOB_SIZE` = 2560 bytes, so store only the master key there, never the vault.
- `CRED_PERSIST_LOCAL_MACHINE`: survives logoff, stays on this machine (no roaming to other domain machines, which `CRED_PERSIST_ENTERPRISE` would do).
- The OS protects the blob with DPAPI internally; the entry is visible and deletable in Control Panel > Credential Manager, which is good for user trust.

Decision: Credential Manager holds the 32-byte vault master key; vault records (passwords, TOTP seeds, API tokens agents may use) are AES-256-GCM sealed with it in our own store. DPAPI (`CryptProtectData`) is kept as the fallback when `CredWriteW` fails (some locked-down enterprise policies disable Credential Manager for generic credentials `[uncertain]`).

### 14.3 User presence for agent access (optional)

Before an agent reads a secret the user marked "ask every time": Windows Hello via WinRT `Windows.Security.Credentials.UI.UserConsentVerifier`. Desktop apps must use the interop `IUserConsentVerifierInterop::RequestVerificationForWindowAsync(main_hwnd, message, &IAsyncOperation<UserConsentVerificationResult>::IID)` (Windows 10 1507+, in `windows` under `Win32_System_WinRT` + `Security_Credentials_UI` features). Result `Verified` gates the read. Falls back to a plain in-app confirm dialog if Hello is not set up (`CheckAvailabilityAsync`).

---

## 15. Compression (cabinet.dll)

API (Windows 8+): `CreateCompressor(COMPRESS_ALGORITHM_XPRESS_HUFF, None, &mut h)`; size query `Compress(h, Some(src), len, None, 0, &mut needed)` fails with `ERROR_INSUFFICIENT_BUFFER` and sets `needed`; then `Compress(h, Some(src), len, Some(dst), needed, &mut written)`; `CloseCompressor(h)`. Decompress with `CreateDecompressor` / `Decompress` / `CloseDecompressor`. Buffer mode includes a small header with the uncompressed size; `COMPRESS_RAW` (`0x20000000`) OR-ed into the algorithm drops it (block mode, caller tracks sizes). Algorithms: `COMPRESS_ALGORITHM_MSZIP` (2), `_XPRESS` (3), `_XPRESS_HUFF` (4), `_LZMS` (5).

| Algorithm | Use |
|---|---|
| XPRESS_HUFF | Default: session snapshots, DOM snapshots, logs. Fast, decent ratio. |
| LZMS | Large cold data (archived sessions, > 2 MB inputs); slow to compress, best ratio. |
| MSZIP | Do not use: Deflate blocks inside a Microsoft "CK" framing, not readable as zlib/gzip elsewhere. |

Cross-OS problem: none of these formats exist as OS APIs on macOS (Compression framework: zlib/raw deflate, LZFSE, LZ4, LZMA) or Linux (GIO `GZlibCompressor`: zlib/gzip/raw deflate). There is no OS deflate API on Windows (`RtlCompressBuffer` offers LZNT1/XPRESS only; WinRT `Windows.Storage.Compression` wraps the same cabinet algorithms). So:

- Compressed data stays machine-local and carries a one-byte algorithm tag (`0x01 = xpress_huff`, `0x02 = lzms` on Windows; other OSes use their own tags).
- Anything that crosses machines or OSes (sync, export, MCP payloads) is either uncompressed, or compressed with a format every OS can read. If we need that, the only policy-compliant answer is an in-house inflate (decoder only, about 400 lines, no crypto) plus "stored" or in-house deflate on Windows. Decision: not needed for v1; exports are uncompressed JSON plus files.
- HTTP content encoding for our own local MCP HTTP server: none (loopback).

---

## 16. CLI, MCP and the pipe into the command queue (Windows specifics)

- Subsystems: the GUI exe is `#![windows_subsystem = "windows"]` (no console window). A GUI-subsystem exe cannot print to the calling terminal reliably (`AttachConsole(ATTACH_PARENT_PROCESS)` works for output but the shell does not wait for it). So ship two binaries from one crate: `<app>.exe` (GUI) and `<app>-cli.exe` (console, also the MCP stdio server entry). Both are thin; the CLI speaks to the GUI over a named pipe and launches it with a `--background` flag (hidden host only, no main window) if it is not running.
- Named pipe: `CreateNamedPipeW(w!("\\\\.\\pipe\\<app>-<user-sid>"), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 64 KiB, 64 KiB, 0, Some(&sa))`. Security descriptor from `ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:P(A;;GA;;;<current-user-SID>)(A;;GA;;;SY)"), SDDL_REVISION_1, ..)`, user SID via `GetTokenInformation(TokenUser)` + `ConvertSidToStringSidW`. `PIPE_REJECT_REMOTE_CLIENTS` blocks SMB access. Server side verifies the client with `GetNamedPipeClientProcessId` (logging) and runs on a pipe thread, never the UI thread; framing is length-prefixed JSON (serde_json). Each request becomes a `Job` on the `UiQueue`.
- MCP streamable HTTP: in-house HTTP/1.1 on `std::net::TcpListener::bind("127.0.0.1:0")`, port and a random bearer token written to `%LOCALAPPDATA%\<App>\mcp.json` with an ACL restricted to the user (the default ACL of `%LOCALAPPDATA%` already is). Check the `Host` and `Origin` headers to block DNS rebinding from web pages.
- Single instance: the pipe with `FILE_FLAG_FIRST_PIPE_INSTANCE` doubles as the single-instance lock. A second `<app>.exe` launch (for example from a link click) fails to create it, connects as a client, sends `{"cmd":"tab.open","url":...}` and exits. Same path, same registry command, as the CLI's `open`.
- AppUserModelID: `SetCurrentProcessExplicitAppUserModelID(w!("<Publisher>.<App>"))` at startup for stable taskbar grouping and jump lists; the Start menu shortcut created by the installer must carry the same id (`IPropertyStore` with `PKEY_AppUserModel_ID`).

---

## 17. Default browser registration

Windows 10 and 11 do not let an app set itself as default programmatically. The `UserChoice` keys are protected by a hash; writing them is detected and reset. What an app must do:

1. Register capabilities (per-user install, no admin; use `HKLM` equivalents for per-machine installs):
   - `HKCU\Software\Clients\StartMenuInternet\<App>`: default value `<App>`; `DefaultIcon` = `"C:\...\<app>.exe",0`; `shell\open\command` = `"C:\...\<app>.exe"`; `Capabilities`: `ApplicationName`, `ApplicationDescription`, `ApplicationIcon`; `Capabilities\URLAssociations`: `http` = `<App>URL`, `https` = `<App>URL` (optionally `ftp`, `mailto` not for a browser); `Capabilities\FileAssociations`: `.htm`, `.html`, `.shtml`, `.xht`, `.xhtml`, `.svg`, `.webp`, `.pdf` = `<App>HTML`; `Capabilities\StartMenu\StartMenuInternet` = `<App>`.
   - `HKCU\Software\RegisteredApplications`: value `<App>` = `Software\Clients\StartMenuInternet\<App>\Capabilities`.
   - ProgIDs `HKCU\Software\Classes\<App>URL` and `<App>HTML`: default value friendly name, `URL Protocol` = `""` on the URL ProgID, `DefaultIcon`, `Application\ApplicationName`, `Application\ApplicationIcon`, `Application\AppUserModelId`, and `shell\open\command` = `"C:\...\<app>.exe" --single-argument %1` style. Security: put the URL after a terminator our parser enforces (Chrome uses `--single-argument %1`; we use `-- "%1"` and treat everything after `--` as one URL), so a crafted link cannot inject flags.
   - Write with `RegCreateKeyExW` / `RegSetValueExW` (`REG_SZ`), remove on uninstall.
2. Notify the shell: `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None)`.
3. Ask the user: open `ms-settings:defaultapps?registeredAppUser=<App>` (per-user registration; `registeredAppMachine=<App>` for HKLM) with `ShellExecuteW(None, w!("open"), uri, None, None, SW_SHOWNORMAL)`. Windows 11 (since the 2023/2024 updates) shows a "Set default" button there that assigns all of the app's declared associations in one click. EEA-specific changes Microsoft announced in 2024/2025 relax some of this further `[uncertain, verify on a current Windows 11 build]`.
4. Detect: `IApplicationAssociationRegistration` is deprecated for querying on Windows 8+; read `HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice\ProgId` and compare to `<App>URL` (read-only is fine).

Optional: register a protocol for our own deep links (`<app>://`) the same way under `HKCU\Software\Classes\<app>` (needs `URL Protocol`).

---

## 18. Command registry mapping (Windows backend)

| Registry command | Windows implementation |
|---|---|
| `tab.open { url, space, agent? }` | `CreateCoreWebView2ControllerWithOptions` (profile = Space, InPrivate if ephemeral), parent = main window or new hidden host window |
| `tab.close` | `ICoreWebView2Controller::Close` |
| `tab.navigate / back / forward / reload / stop` | `Navigate`, `GoBack`, `GoForward`, `Reload`, `Stop` |
| `tab.promote / tab.demote` | `SetParentWindow` between hidden host and main window |
| `tab.eval { js, await? }` | `ExecuteScriptWithResult`, or CDP `Runtime.evaluate` in the agent world when `await` |
| `tab.screenshot { full_page?, format }` | `CapturePreview` (viewport) or CDP `Page.captureScreenshot` |
| `tab.pdf` | `PrintToPdfStream` |
| `tab.find` | `ICoreWebView2Find` (UI), JS runtime (agents) |
| `tab.mute / unmute` | `ICoreWebView2_8::SetIsMuted` |
| `tab.sleep / wake` | `SetIsVisible(false)` + `SetMemoryUsageTargetLevel(LOW)` + `TrySuspend` / `Resume` |
| `input.click / type / scroll / drag` | CDP `Input.*` |
| `page.snapshot` | injected runtime (isolated world) or CDP `Accessibility.getFullAXTree` |
| `cookies.get / set / delete` | `ICoreWebView2CookieManager` |
| `downloads.*` | `DownloadStarting` + `ICoreWebView2DownloadOperation` |
| `permissions.*` | `PermissionRequested` + `ICoreWebView2Profile4` |
| `space.create / delete / clear` | new profile name; `ICoreWebView2Profile8::Delete`; `Profile2::ClearBrowsingData` |
| `record.start / stop` | WGC + `IMFSinkWriter` |
| `vault.*` | Credential Manager master key + CNG AES-GCM |
| `devtools.open` | `OpenDevToolsWindow` |
| `browser.set_default` | registry capabilities + `ms-settings:defaultapps` |

---

## 19. Risks and spikes (do these first on a real Windows 11 box)

1. Off-screen hidden host renders and captures. Create an `AppHost` window outside the virtual screen with `--disable-features=CalculateNativeWinOcclusion`, controller visible, load an animated page; verify: `document.visibilityState == "visible"`, `requestAnimationFrame` at 60 Hz, `CapturePreview` returns current pixels, WGC `CreateForWindow` delivers frames. Repeat with `DWMWA_CLOAK` instead of off-screen for comparison. This decides the whole agent-tab design.
2. `CapturePreview` and CDP `Page.captureScreenshot` on `IsVisible = false` tabs (expected unreliable; decides whether idle agent tabs can be screenshotted without waking).
3. `SetIsNonClientRegionSupportEnabled` + CSS `app-region: drag` in windowed hosting.
4. `CallDevToolsProtocolMethod` with `AreDevToolsEnabled = FALSE`; `Input.dispatchKeyEvent` into an off-screen, never-focused tab (does text input reach a focused `<input>` without OS focus).
5. Profiles: 10 Spaces x 5 tabs in one environment vs 10 user data folders; measure total private bytes to confirm the memory win.
6. `TrySuspend` behaviour and HRESULTs (visible, audio playing, shared renderer).
7. `NewWindowRequested` with `SetNewWindow` from a controller in the hidden host while the opener is in the main window (cross-parent popups, OAuth flows).
8. Static loader on ARM64 (`WebView2LoaderStatic.lib` arm64) and the linker flags it needs.
9. Google and other identity providers in WebView2: sign-in pages sometimes refuse embedded browsers. Edge's UA usually passes, but verify the main providers (Google, Microsoft, GitHub, Apple) since "agents reuse your logged-in sessions" depends on users being able to log in at all.
10. Media Foundation hardware H.264 with D3D surfaces on Intel, AMD, NVIDIA, Qualcomm (ARM64); software fallback timing at 1080p30.

---

## 20. Notes on the current repository

- `Cargo.toml` `[workspace.dependencies]` lists `fastrand`, `anyhow`, `thiserror` and `url`, which are outside the decided policy (only OS binding crates plus `serde`/`serde_json`). On Windows `fastrand` is replaced by `BCryptGenRandom` (and a tiny in-house PRNG seeded from it where speed matters), and URL parsing has to be in-house. Flagging it here; the change belongs to the core track.
- No Windows code exists yet; `crates/model` is platform independent. Suggested crate for this track: `crates/platform-windows` with modules `app` (class, loop, queue), `chrome` (title bar, keymap), `webview` (environment, profiles, tabs, CDP dispatcher), `host` (hidden host), `capture` (WGC, MF), `secrets` (CNG, CredMan, DPAPI), `compress`, `shell` (default browser, AppUserModelID, pipe).

---

## Verification notes

Adversarial pass, December 2026. Sources: `webview2-com-sys 0.39.1` (`src/lib.rs`, `src/bindings.rs`, `build.rs`), `webview2-com 0.39.1` (`callback.rs`, `options.rs`, `lib.rs`, `pwstr.rs`), `webview2-com-macros 0.8.1`, `windows 0.62.2`, `windows-core 0.62.2`, `wry 0.58.2`, `tao 0.38.0` in the local cargo registry, and the WebView2 Win32 reference on learn.microsoft.com (docs moniker 1.0.4370.26). About 200 `Interface::Method` pairs from sections 7 to 11 and 18 were checked by script against an interface-to-method map built from `bindings.rs`; every pair exists on the interface the report names. Labels: CONFIRMED, WRONG (with correction), UNVERIFIED.

### Wrong (fix before building on it)

1. WRONG: completion handlers are `FnMut` (4.2, and `create(Box<dyn FnMut ...>)` in 2.3). In `webview2-com` `CompletedClosure` is `Box<dyn FnOnce(..) -> Result<()>>` and only `EventClosure` (event handlers) is `FnMut` (`callback.rs` lines 69 to 82). Correction: move the reply sender straight into a completion closure; the `Option::take()` trick is only needed for event handlers.
2. WRONG: the sleeping tab sequence `SetIsVisible(false)`, then `MemoryUsageTargetLevel LOW`, then `TrySuspend` (sections 1, 9.4, 18). The `ICoreWebView2_19` docs say to use either `TrySuspend`/`Resume` or `MemoryUsageTargetLevel` LOW/NORMAL, not both. `TrySuspend` sets the level to LOW itself, `Resume` sets it back to NORMAL, and setting the level while suspended is ignored. Correction: hidden human tabs use `SetIsVisible(false)` then `TrySuspend`, then `Close()` later. Idle agent tabs that must keep scripts or sockets alive use `MemoryUsageTargetLevel` LOW only, which does not need `IsVisible = false`.
3. WRONG: some SDK versions. From the "Applies to" tables:
   - `ICoreWebView2_21::ExecuteScriptWithResult`: 1.0.2277.86, not 1.0.2210.55.
   - `ICoreWebView2_19::MemoryUsageTargetLevel`: 1.0.1823.32, not 1.0.1774.30.
   - `ICoreWebView2_28::Find`: 1.0.3405.78, not 1.0.3240+.
   - `ICoreWebView2ControllerOptions4::AllowHostInputProcessing`: 1.0.3351.48, not 1.0.2739+. Its meaning is now documented: input passes through the host app before WebView2 gets it. It only applies to windowed (HWND) controllers, does nothing with visual hosting, and defaults to FALSE. It may let `keymap.translate_native` see page key input `[spike]`.
4. WRONG: minimum OS for WASAPI process loopback (12.3). Microsoft lists Windows 10 build 20348 as the minimum for `AUDIOCLIENT_ACTIVATION_PARAMS` and `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`, not 2004 (19041). The `ActivateAudioInterfaceAsync` page says 20438. On the Windows 10 22H2 (19045) baseline this is officially unsupported; community reports say it works on 19041+ `[uncertain]`. Correction: treat per-process tab audio as Windows 11 only, behind a capability flag.
5. WRONG: the feature list in 2.1 is missing features that the APIs used in the report need (checked against the `#[cfg(feature = ...)]` gates in `windows 0.62.2`):
   - `Win32_UI_Controls`: `DwmExtendFrameIntoClientArea` takes `UI::Controls::MARGINS` and is gated on it.
   - `Win32_System_Variant`: `ActivateAudioInterfaceAsync` needs both `Win32_System_Com_StructuredStorage` and `Win32_System_Variant`.
   - `Win32_Graphics_Direct3D10`: `ID3D10Multithread` lives there. Better: use `ID3D11Multithread::SetMultithreadProtected` from `Win32_Graphics_Direct3D11`, which is already listed.
   - `Security_Credentials_UI`: `UserConsentVerifier` (14.3).
   - `Win32_Storage_EnhancedStorage` (`PKEY_AppUserModel_ID`) and `Win32_UI_Shell_PropertiesSystem` (`IPropertyStore`): needed for the AppUserModelID on the shortcut (16).
6. WRONG: small signature errors in the sketches (`windows 0.62.2`):
   - `LocalFree` takes `Option<HLOCAL>`: `LocalFree(Some(HLOCAL(out.pbData as _)))`.
   - `Compress` and `Decompress` take `Option<*const c_void>` / `Option<*mut c_void>` plus `usize` sizes, not slices. `Decompress`'s output size is `Option<*mut usize>`.
   - `K32GetProcessMemoryInfo(HANDLE, *mut PROCESS_MEMORY_COUNTERS, u32) -> BOOL`: cast a `PROCESS_MEMORY_COUNTERS_EX2` pointer and pass its size.
   - `webview2-com` has no `pwstr` function. The helpers are `take_pwstr`, `pwstr_from_str` and `string_from_pcwstr`, plus the `CoTaskMemPWSTR` wrapper.
   - `set_scheme_registrations` takes `Vec<Option<ICoreWebView2CustomSchemeRegistration>>`, and `CoreWebView2CustomSchemeRegistration::new` takes a `String`. So it is `Some(CoreWebView2CustomSchemeRegistration::new("app".to_string()).into())`.

### Confirmed

- Loader (8.1): `link_webview2!` in `webview2-com-sys/src/lib.rs` uses `#[link(name = "WebView2LoaderStatic", kind = "static")]` on `target_env = "msvc"` and `#[link(name = "WebView2Loader.dll")]` otherwise. `build.rs` copies the `arm64`/`x64`/`x86` libs into `OUT_DIR`, maps `aarch64` to `arm64` and `arm64ec` to `x64`, and links `advapi32`. The loader exports and signatures are as listed: `GetAvailableCoreWebView2BrowserVersionString(PCWSTR, *mut PWSTR)` and `CompareBrowserVersions(PCWSTR, PCWSTR, *mut i32)`.
- Binding bug (2.3): the generated `ICoreWebView2EnvironmentOptions4::SetCustomSchemeRegistrations(&self, count: u32) -> Result<ICoreWebView2CustomSchemeRegistration>` is wrong. `IFixedEnvironmentOptions4` is at `options.rs` line 467 with IID `AC52D13F-0D38-475A-9DCA-876580D6793E`. `CoreWebView2EnvironmentOptions` implements Options, Options2, Options3, `IFixedEnvironmentOptions4`, then Options5 to Options8, so the runtime's `QueryInterface` for Options4 gets the fixed vtable.
- Nested loops (2.3): `wait_with_pump` (`lib.rs` line 60) runs a nested `GetMessageA`/`DispatchMessageA` loop. `wait_for_async_operation` is generated by `webview2-com-macros` and calls `wait_with_pump`.
- Dependencies (2.2, 20):
  - Build time only: `webview2-com-sys` has a build-dependency on `thiserror 2`; `webview2-com-macros` uses `proc-macro2`, `quote` and `syn 2`; `windows-core` pulls in `windows-implement` and `windows-interface` (both proc macros on `syn`).
  - Runtime: `webview2-com` depends only on `webview2-com-macros`, `-sys`, `windows` and `windows-core`. `windows` also pulls in `windows-collections`, `-future`, `-numerics`, `-link`, `-result` and `-strings`.
  - The repo `Cargo.toml` lines 14 to 17 list `fastrand`, `anyhow`, `thiserror 2` and `url 2`.
- Interface ranges (2.3): `ICoreWebView2_2` to `_28`, `Environment` to `15`, `EnvironmentOptions` to `8`, `Controller` to `4`, `ControllerOptions` to `4`, `Profile` to `8`, `Settings` to `9`, `Frame` to `7`. Also present: `CompositionController` to `5`.
- Every WebView2 method and enum named in sections 6.2, 7, 9, 10, 11 and 18 exists on the stated interface. The permission kind list in 10.10 exactly matches the `COREWEBVIEW2_PERMISSION_KIND_*` constants. `GetNonClientRegionAtPoint(POINT, *mut COREWEBVIEW2_NON_CLIENT_REGION_KIND)` is on `ICoreWebView2CompositionController4` only, which supports the native caption button decision.
- Environment option setters on `CoreWebView2EnvironmentOptions` match section 9.1:
  - `set_additional_browser_arguments`, `set_language`, `set_exclusive_user_data_folder_access`, `set_enable_tracking_prevention`, `set_are_browser_extensions_enabled`, `set_scroll_bar_style`, `set_scheme_registrations`.
  - The underlying COM properties sit on Options2 (ExclusiveUserDataFolderAccess), Options5 (EnableTrackingPrevention), Options6 (AreBrowserExtensionsEnabled) and Options8 (ScrollBarStyle).
  - `COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY` exists.
- wry and tao references:
  - wry `webview2/mod.rs` line 346 sets default args `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`.
  - wry line 713 calls `SetIsNonClientRegionSupportEnabled(true)`.
  - wry lines 877 to 888 handle NewWindowRequested: `GetDeferral`, then `dispatch_handler`, then `SetNewWindow`.
  - wry `dispatch_handler` posts a boxed closure with `PostMessageW` to a registered message id (lines 1290 to 1301).
  - wry custom protocols still use the `http(s)://<scheme>.localhost` workaround with `AddWebResourceRequestedFilterWithRequestSourceKinds(.., CONTEXT_ALL, SOURCE_KINDS_ALL)` (lines 1056 to 1067).
  - tao handles `WM_NCCALCSIZE` (`event_loop.rs` line 2078) with the `ABM_GETAUTOHIDEBAR` gap (line 2109), and uses `MsgWaitForMultipleObjectsEx(.., MWMO_INPUTAVAILABLE)` (lines 423 to 427).
- `HWND` in `windows 0.62` is `pub struct HWND(pub *mut c_void)` with no `Send` impl, so storing it as `isize` is needed.
- Win32 signatures: `PostMessageW(Option<HWND>, ..)`, `SetTimer(Option<HWND>, usize, u32, TIMERPROC)`, `CreateWindowExW(.., hwndparent: Option<HWND>, ..)`, `MsgWaitForMultipleObjectsEx(Option<&[HANDLE]>, ..)`, `SHCreateMemStream(Option<&[u8]>) -> Option<IStream>`, `CreateNamedPipeW` (needs `Win32_Security` + `Win32_Storage_FileSystem`), `ConvertStringSecurityDescriptorToSecurityDescriptorW`, `GetNamedPipeClientProcessId`, `SetProcessDpiAwarenessContext`, `GetSystemMetricsForDpi`, `AdjustWindowRectExForDpi`. Constants `HWND_MESSAGE`, `HTMAXBUTTON`, `SM_CXPADDEDBORDER`, `TME_NONCLIENT`, `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, `SDDL_REVISION_1` and `SHCNE_ASSOCCHANGED` all exist.
- DWM values: `DWMWA_USE_IMMERSIVE_DARK_MODE` 20, `DWMWA_WINDOW_CORNER_PREFERENCE` 33, `DWMWA_BORDER_COLOR` 34, `DWMWA_CAPTION_COLOR` 35, `DWMWA_SYSTEMBACKDROP_TYPE` 38, `DWMWA_CLOAK` 13, `DWMSBT_MAINWINDOW` 2, `DWMWCP_ROUND` 2.
- CNG (13):
  - Pseudo handles: `BCRYPT_AES_GCM_ALG_HANDLE` 481, `BCRYPT_HMAC_SHA256_ALG_HANDLE` 177, `BCRYPT_PBKDF2_ALG_HANDLE` 817, and `BCRYPT_SHA256_ALG_HANDLE` 65 (the report gave no value for SHA256).
  - Signatures: `BCryptGenRandom(Option<BCRYPT_ALG_HANDLE>, &mut [u8], BCRYPTGENRANDOM_FLAGS) -> NTSTATUS`, `BCryptGenerateSymmetricKey(h, *mut KEY, Option<&mut [u8]>, &[u8], u32)`, `BCryptEncrypt(key, Option<&[u8]>, Option<*const c_void>, Option<&mut [u8]>, Option<&mut [u8]>, *mut u32, BCRYPT_FLAGS)`, `BCryptDeriveKeyPBKDF2(h, Option<&[u8]>, Option<&[u8]>, u64, &mut [u8], u32)`, `BCryptHash(h, Option<&[u8]>, &[u8], &mut [u8])`. The AES-GCM sketch matches them.
  - Constants: `BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO` implements `Default`; `BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION` = 1; `STATUS_AUTH_TAG_MISMATCH` = `0xC000A002`; `BCRYPT_CHAIN_MODE_GCM` is `w!("ChainingModeGCM")`.
- Secrets (14): `CryptProtectData(*const CRYPT_INTEGER_BLOB, PCWSTR, Option<*const ..>, None, None, u32, *mut ..) -> Result<()>`. `CRYPTPROTECT_UI_FORBIDDEN` = 1. `CredWriteW(*const CREDENTIALW, u32)`, `CredReadW(target, CRED_TYPE, Option<u32>, *mut *mut CREDENTIALW)`, `CredDeleteW` and `CredFree(*const c_void)` exist. `CRED_MAX_CREDENTIAL_BLOB_SIZE` = 2560, `CRED_PERSIST_LOCAL_MACHINE` = 2, `CRED_TYPE_GENERIC` = 1.
- Compression (15): `COMPRESS_ALGORITHM_MSZIP` 2, `_XPRESS` 3, `_XPRESS_HUFF` 4, `_LZMS` 5, and `COMPRESS_RAW` = `0x20000000`.
- Recording (12):
  - Media Foundation: `MFCreateSinkWriterFromURL(url, bytestream, attrs) -> Result<IMFSinkWriter>`, `MFCreateDXGIDeviceManager(*mut u32, *mut Option<..>)`, `MFCreateDXGISurfaceBuffer(*const GUID, punk, u32, bool) -> Result<IMFMediaBuffer>`, `MFCreateAttributes`, `MFStartup(u32, u32)`. The `MF_*`, `MFVideoFormat_*`, `MFAudioFormat_AAC`, `MFTranscodeContainerType_MPEG4` and `eAVEncH264VProfile_High` constants exist. `MFSetAttributeSize` is not in the crate (inline helper), as the report says.
  - Windows.Graphics.Capture: `Direct3D11CaptureFramePool::CreateFreeThreaded(IDirect3DDevice, DirectXPixelFormat, i32, SizeInt32)`, `DirectXPixelFormat::B8G8R8A8UIntNormalized`, `SetIsCursorCaptureEnabled`, `SetIsBorderRequired`, `GraphicsCaptureAccess::RequestAccessAsync` and `Direct3D11CaptureFrame::SystemRelativeTime` all exist.
  - Interop: `IGraphicsCaptureItemInterop::CreateForWindow<T>(HWND)` is in `Win32_System_WinRT_Graphics_Capture`, `IDirect3DDxgiInterfaceAccess` in `Win32_System_WinRT_Direct3D11`, and `CreateDirect3D11DeviceFromDXGIDevice` returns `IInspectable`.
  - Other names in 12 and 14.3: `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`, `AUDIOCLIENT_ACTIVATION_PARAMS`, `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE` and `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` exist.
- ProfileName rules (9.1), from the docs: at most 64 characters, ASCII letters, digits and `#@$()+-_~.` plus space, case-insensitive. Addition: the name must not end with `.` or a space. `ICoreWebView2ControllerOptions` and profiles were introduced in 1.0.1210.39.
- TrySuspend (9.4), from the docs: `IsVisible` must be false or the call fails with `HRESULT_FROM_WIN32(ERROR_INVALID_STATE)`. When a page can't be suspended, the handler gets `isSuccessful = FALSE` with `errorCode = S_OK`, not a failing HRESULT. The view resumes automatically when made visible, and `Navigate` also resumes it. `ICoreWebView2_3` was introduced in 1.0.774.44.
- NewWindowRequested (10.8): the `[uncertain]` is resolved. The docs say the new WebView "must be on the same Environment", "should not have been navigated", and "must have the same profile as the opener WebView". Ordering from the same page: `AddScriptToExecuteOnDocumentCreated` must have completed before `SetNewWindow`; `add_WebResourceRequested` filters must be added after it.
- `ICoreWebView2Settings9::IsNonClientRegionSupportEnabled` (6.2) was introduced in 1.0.2420.47. It defaults to FALSE and takes effect after the next navigation. The docs do not limit it to composition hosting; whether it works in windowed hosting is still `[spike]`.

### Unverified (keep as spikes or check on Windows)

- Off-screen rendering (9.3, spike 1). Chromium's occlusion doc says the calculator starts with the virtual screen region as the unoccluded area, so a window entirely outside the virtual screen will almost certainly be computed as occluded. That supports disabling `CalculateNativeWinOcclusion`. No Microsoft page confirms that the WebView2 runtime honours `--disable-features=CalculateNativeWinOcclusion` in `AdditionalBrowserArguments`, and a related Chromium feature `ApplyNativeOcclusionToCompositor` also exists. The Edge policy `NativeWindowOcclusionEnabled` applies to Edge, not WebView2. Spike 1 stays the top risk. Also test `--disable-backgrounding-occluded-windows` as a second switch `[uncertain in WebView2]`.
- Whether `CapturePreview` and WGC `CreateForWindow` deliver fresh frames for a `WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` window off the virtual screen, and whether cloaked or alpha-0 windows capture as black: not documented.
- `CallDevToolsProtocolMethod` with `AreDevToolsEnabled = FALSE`: not documented.
- PBKDF2 with the HMAC pseudo handle (13.3): Microsoft lists `BCRYPT_HMAC_SHA256_ALG_HANDLE` (0xB1) as a pseudo handle and requires `hPrf` to be a MAC provider, but the `BCryptDeriveKeyPBKDF2` page does not say pseudo handles are accepted. Safe fallback: `BCryptOpenAlgorithmProvider(BCRYPT_SHA256_ALGORITHM, None, BCRYPT_ALG_HANDLE_HMAC_FLAG)` (flag value 8, present in `windows 0.62`), or `BCryptKeyDerivation` with `BCRYPT_PBKDF2_ALG_HANDLE`.
- Not re-fetched in this pass; they match the Microsoft documentation as previously read:
  - Windows 10 consumer ESU ends October 2026; WebView2 runtime 109 was the last for Windows 7/8.1.
  - WGC `CreateForWindow` needs 1903, `IsCursorCaptureEnabled` needs 2004, `IsBorderRequired` needs 20348; Mica needs 22621.
  - The posted message limit is 10,000 per queue.
  - Mismatched environment options fail with `ERROR_INVALID_STATE`.
- Still open:
  - Exact wrong-thread HRESULT (`RPC_E_WRONG_THREAD`).
  - The profile folder layout `<UDF>\EBWebView\<ProfileName>`.
  - The WIC WebP decoder version.
  - EEA default-browser changes.
  - The runtime floor `>= 130`.
