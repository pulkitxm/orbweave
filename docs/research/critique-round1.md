# Review round 1: corrections and gaps across the arc, agents, stack, backup and name reports

> Historical: the project later chose to build its own platform layer instead of wry, see `../architecture.md`.

Three findings change the v1 design. Keeping agent tabs running in the background on Windows and Linux has no supported wry API. The MCP session model assumes an `initialize` handshake that rmcp's newest protocol version drops. Restoring cookies through wry loses their domain scope on all three platforms.

Paths are relative to the cargo registry source directory (written `REG/`). Everything below I checked against local source unless it says otherwise.

## A. Claims that are wrong or overstated

1. **Background throttling only works on macOS 14+.** arc §4 (tab sleeping) and agents §2.2 (`tab_keep`, mapped to `BackgroundThrottlingPolicy::Disabled`) treat it as cross-platform.
   - `REG/wry-0.58.2/src/lib.rs:1497-1501` says: "Linux / Windows / Android: Unsupported ... macOS: Supported since version 14.0+". The stack report is right on this.
   - Effect: on Windows, `set_visible(false)` calls `controller.SetIsVisible(false)` (`webview2/mod.rs:1713`), so hidden agent tabs get the normal hidden-page throttling.
   - Fix: keep agent tabs "visible" but off-screen, or behind the active tab. On Windows, try `TrySuspend` only for tabs we want frozen (the binding exists in `webview2-com-sys-0.39.1`). This needs a spike before the "many tabs at once" promise is made.

2. **Session backup through wry cookies is not lossless.** backup §0.1 and tier C say cookies are "restorable via `set_cookie`" on any OS. They are not.
   - `cookie-0.18.4/src/lib.rs:807-815`: `domain()` strips the leading dot.
   - wry passes that stripped domain on restore on all three backends:
     - macOS: `wkwebview/mod.rs:1244-1256`, into `NSHTTPCookieDomain`
     - Windows: `webview2/mod.rs:1804-1807`, into `CreateCookie(&name,&value,&domain,...)`
     - Linux: `webkitgtk/mod.rs:1126`
   - So `.github.com` comes back as a host-only `github.com` cookie, and logins that use subdomains break. CHIPS (partitioned cookies) has no mapping anywhere: grepping wry for `partitioned` returns nothing.
   - Fix: a native cookie path for both export and import (`NSHTTPCookie` property dictionaries, `ICoreWebView2Cookie`, libsoup cookies), or a patch to wry.

3. **The MCP lifecycle assumptions are outdated for rmcp 3.17's latest protocol.**
   - `rmcp-3.17.0/src/model.rs:175-231`: `LATEST = 2026-07-28`, and `NO_INITIALIZE = 2026-07-28` ("replaced the `initialize` handshake with per-request `_meta`", SEP-2567).
   - `src/service.rs:282`: "2026-07-28 has no server-to-client requests".
   - `handler/client.rs:287`: list-changed notifications only arrive on a client-opened `listen` subscription.
   - What this breaks in the agents report:
     - Naming the session from `clientInfo` at initialize, and "one session per MCP connection", do not hold on 2026-07-28 HTTP.
     - Elicitation for approvals is a server-to-client request, so it is unavailable on 2026-07-28 connections.
     - Sending `tools/list_changed` unprompted no longer works.
   - Fix:
     - Make `session_id` an explicit tool argument, or derive it from per-request `_meta`.
     - Keep the in-browser approval banner as the main path.
     - Treat elicitation as an extra only for clients on 2025-11-25 or older.
     - Test `notifications/progress` keepalive for `request_human` on both protocol versions.

4. **Agents §2.3 says "each frame reports to Rust directly over IPC, which carries the frame URL".** That only holds on macOS.
   - Linux reports the main-frame URI (stack report).
   - On Windows, wry's IPC is `window.chrome.webview.postMessage` (`webview2/mod.rs:1002`). wry wires only the top-level `WebMessageReceived`, and there is no `FrameCreated` or `ICoreWebView2Frame` handling (grep finds none).
   - My view, plausible but untested: cross-origin iframe messages will not arrive on Windows.
   - Fix: relay messages from subframes to the top frame with `window.top.postMessage` plus a `MessageChannel` nonce, then send one IPC message from the top frame.

5. **Arc §5.3 says "Linux WebKitGTK has no extensions".** Linux does have `WebViewBuilderExtUnix::with_extensions_path` (`lib.rs:2082`), which calls `set_web_extensions_directory` (`webkitgtk/web_context.rs:91`).
   - These are native WebKit web-process extensions (`.so` files), not Chrome WebExtensions, so the conclusion about browser extensions stands.
   - They are still a strong native hook into page DOMs and script worlds on Linux.

6. **Arc §4 says the WebView2 Find API is uncertain in the `webview2-com` version wry uses.** It is present: `ICoreWebView2Find` appears 112 times in `webview2-com-sys-0.39.1/src/bindings.rs`.

7. **Arc §1 says the macOS download "completed path is always empty".** It is `None`, not an empty string (`wkwebview/download.rs:98,119`). The started handler sets the destination (line 79), so remembering a url-to-path map works.

8. **Stack §(c) says the macOS cookie call has a "1 s hard timeout".** The code adds 2 ms to `elapsed` on each loop, but each loop can block for about 4 ms (`recv_timeout` plus `acceptInputForMode`), so the real wait can be about 2 s (`wkwebview/mod.rs:1585-1611`). It is still bounded. Big cookie jars may hit `TimedOut`, so retry.

9. **Linux `set_cookie` and `cookies()` can hang forever.** If there is no cookie manager, `tx` is dropped and `try_recv` keeps returning `Disconnected`, which the `loop { gtk::main_iteration() }` never exits (`webkitgtk/mod.rs:1211-1231`). Guard this before calling.

10. **wry checks `#[cfg(feature = "v2_42")]` (`webkitgtk/mod.rs:605`), but wry's `[features]` defines no such feature.** So that code is always compiled out. Separately, linking `cookies()` against `webkit_cookie_manager_get_all_cookies` (`mod.rs:1380-1400`) means a hard runtime floor of WebKitGTK 2.42. That excludes older LTS distros, and the reports do not say so as a minimum requirement.

## B. Contradictions between reports

1. **Background throttling:** arc and agents say it works everywhere; stack says macOS 14+ only. Stack is correct (A1).
2. **Restoring sessions:** backup says the cookie API is "the primary session-backup mechanism everywhere"; stack says "Restoring backups through wry loses data". Stack is correct (A2).
3. **Backup timing:**
   - backup tier C needs "one live (possibly hidden) webview" per Space, because cookie calls are `WebView` methods.
   - The same report says to take the native snapshot "before any webview of that space is created".
   - The two runs need to be sequenced: cold copy first, then a hidden webview to export cookies. Note that a hidden webview costs a web-content process.
4. **Atlassian's acquisition of The Browser Company:** arc marks it [H] with a source; agents says "from my memory, not confirmed". Use the arc citation.
5. **Default MCP HTTP port:** agents uses 39222, the stack probe uses 47823. Choose one. Note that 39222 sits near Chrome's well-known remote debugging port 9222 range, and some tools scan around there.
6. **macOS sessions below macOS 14:** arc offers "single-store Spaces" on older systems, stack says "refuse or degrade". The product has to pick one. I recommend requiring macOS 14 for Spaces: wry silently falls back to `defaultDataStore` (`wkwebview/mod.rs:289-310`).

## C. Unverified claims to treat as low confidence

- **Recent ecosystem claims that no local source confirms:** "Cursor renamed Grok Build 2026-11-30 after SpaceX acquisition", "Atlas retired Aug 2026", "Gemini CLI replaced by Antigravity CLI 2026-06-18", "Opera Neon MCP Connector", "Claude Code idle timeout 30 min stdio / 5 min HTTP", and "Codex default `tool_timeout_sec` 60". The plan to keep client paths as data (`integrations.toml`) is the right hedge.
- **Crate versions not in the local registry:** `notify 9.0.1`, `walkdir 3.1.1`, `rusqlite 0.44.0`, `plist 1.11.0`, `interprocess`. `walkdir 3.x` is suspicious: walkdir stayed on 2.x for years. Run `cargo info` before pinning.
- **Crate versions confirmed present:** age 0.13.0, chacha20poly1305 0.11.0, argon2 0.6.0, orion 0.18.2, keyring 4.2.0, tar 0.4.47, zstd 0.14.6, zip 9.10.1, blake3 1.8.9, dirs 7.0.0, uuid 1.30.0, opendal 0.60.0, axum 0.8.9, schemars 1.2.3, rmcp 3.17.0, webview2-com 0.39.1, webkit2gtk 3.1.0.
- **rmcp size and advisory:** rmcp declares `rust-version` 1.88 (wry and tao need 1.92; local rustc is 1.100.1). I did not check the "RUSTSEC-2026-0543 / chrono" claim.
- **Binary size:** the 2.05 to 2.3 MB numbers are macOS-only, from a local probe build. Windows and Linux sizes are estimates.

## D. Missing features or risks for a minimal but complete v1

1. **Shortcuts on Windows while the page has focus.** wry registers no WebView2 `AcceleratorKeyPressed` handler; grep finds only `SetAreBrowserAcceleratorKeysEnabled` (`webview2/mod.rs:696`). Keys typed in the child WebView2 go to the WebView2 process's window, not ours, so the `TranslateAcceleratorW` msg hook may never see Cmd/Ctrl+T, L or W while the page is focused. My view, plausible but needs a spike: this breaks the Arc shortcut model on Windows unless we attach `AcceleratorKeyPressed` natively.
2. **IPC can be forged by any page.** Content pages share `window.ipc` with our injected runtime in the page world. The tool surface needs a design for:
   - checking the sender (origin plus a per-tab secret held in an isolated world on macOS and Linux)
   - limiting the sidebar/chrome protocol to `app://` origins
   - rejecting commands from content webviews
   
   The reports mention this but none specifies it.
3. **One process-singleton design.** Single-instance URL handoff (arc), the control socket and `control.json` (agents), and `<app> mcp` auto-launch (stack) should be one mechanism: the control socket is also the lock. Missing so far: stale `control.json` after a crash (check whether the PID is alive) and a race when two `mcp` bridges launch at the same time.
4. **Windows popups.** `NewWindowResponse::Allow` calls `SetHandled(false)` (`webview2/mod.rs:883`), which opens an unbranded WebView2 top-level window outside our model. The default should be `Create` for `opener`/OAuth flows and `Deny` plus a new tab otherwise. On macOS, `Create` popups share the opener's controller and so have no IPC of their own (stack), which means agents cannot snapshot OAuth popups until that is solved.
5. **Linux packaging.** No report covers how WebKitGTK and GStreamer get shipped: Flatpak with the GNOME runtime, AppImage (does not bundle WebKitGTK reliably), or a `.deb`/`.rpm` with dependencies. Also missing:
   - global-hotkey is X11-only (`global-hotkey-0.11.0/README.md:7`), so a Wayland portal is needed
   - `build_as_child` is X11-only (`lib.rs:1565-1573`), so `build_gtk` is required for Wayland, as stack says
4. **Signing, notarization and updates.** These are needed for the default-browser prompt, TCC prompts for iCloud Drive, Keychain access, and the WebView2 bootstrapper. Arc lists auto-update as P1 and nothing else. For a v1 users install, Developer ID signing on macOS and Authenticode on Windows are blockers. The `devtools` feature (private API) conflicts with the Mac App Store only, not Developer ID.
7. **No crash or hang handling for wry's blocking calls.** Cookie calls and Windows `create_controller` run nested message loops, and Windows uses `wait_with_pump` with no timeout. Re-entering from MCP-driven `UserEvent`s can deadlock or panic on a `RefCell` borrow. With `panic = "abort"` that kills every tab. v1 needs one rule: blocking wry calls run only from top-level `UserEvent` dispatch, never nested, plus a watchdog.
8. **Web Notifications and Geolocation on macOS.** These are "Not yet supported by platform backends" (`permissions.rs:16-18`). Gmail, Slack and Calendar in Favorites (an Arc P0) will not notify without a JS `Notification` shim.
9. **Password autofill.** arc marks it P2, but without it logged-in Spaces are painful for humans, and agents hit login walls (`request_human`). At minimum, v1 should keep OS autofill working (WebView2 `with_general_autofill_enabled`, `lib.rs:1531`) and document the gap on macOS and Linux.
10. **Backup scope gaps.**
    - Agent and session policy, and per-site permission decisions, are tier A. Approval and audit logs of agent actions are not covered; consider them tier B.
    - Encrypting the Linux plaintext `cookies` file at rest is not addressed. It sits in the Space data directory (`webkitgtk/web_context.rs:32-47`), outside any backup encryption.
11. **Rules for the injected runtime.** The 60 to 90 KB bundle is injected at document start into every frame of every tab. It needs a lazy design (a tiny bootstrap with the full runtime fetched on first agent call through `evaluate`) so human browsing stays "snappy". This is not addressed.

## E. Confirmed correct (key items)

- `dataStoreForIdentifier` gated at macOS >= 14, with silent fallback to `defaultDataStore` (`wkwebview/mod.rs:287-310`).
- No `runJavaScript*Panel` and no `webViewDidClose` in `wkwebview/class/` (grep finds nothing). Only the file-upload, media-permission and create-webview delegates exist (`wry_web_view_ui_delegate.rs:101,139,181`).
- Evals made before the first commit are queued and their callbacks dropped (`wkwebview/mod.rs:812-814`).
- macOS `cookies_for_url` uses an exact-domain filter (`wkwebview/mod.rs:1308-1330`).
- `CONTROLLER_REF_COUNT` (`wkwebview/mod.rs:124`).
- Windows `with_profile_name` and `SetProfileName`, plus incognito through controller options (`webview2/mod.rs:458-461`).
- `NewWindowResponse::Create` platform requirements (`lib.rs:460-484`).
- WebView2 default args (`webview2/mod.rs:346-350`).
- tao `Event::Opened` (`event.rs:131`), `default_vbox` and `with_default_vbox` (`platform/unix.rs:83,157`). tao's default features include `dbus`.
- rmcp `StreamableHttpServerConfig` builders and `legacy_session_mode: true` default (`transport/streamable_http_server/tower.rs:344-414`); the `skills-fs` feature with `SkillCatalog::from_dir` (`handler/server/skill_catalog.rs:160`); the `elicitation` feature.

## F. Note on the agents report

The agents report contains MCP client configuration examples (`.mcp.json`, `~/.cursor/mcp.json`, `claude mcp add`, Codex TOML). The installer should still show a dry run and back up files before merging into a user's client configs, as the report suggests.