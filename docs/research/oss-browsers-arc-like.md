# Open-source browsers: what to adopt for an Arc-like, agent-first browser on system webviews

Status: research report, December 2026.
Audience: the team building our Rust browser on wry (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux).
Goal: learn from open-source (and source-available) browsers which features to copy, how they actually implement them, and what we should avoid. Every claim about an implementation points at a source file.

## 0. Method and snapshot

- Sources were read directly from GitHub. Shallow clones were taken on 2026-12-24 at these commits:
  - Zen Browser `zen-browser/desktop` at `601f117baf30` (branch `dev`)
  - Floorp `Floorp-Projects/Floorp` at `913b83780747` (branch `main`)
  - Min `minbrowser/min` at `6a5db58a4dac` (branch `master`)
  - wry `tauri-apps/wry` at `135609ef42ea` (branch `dev`)
- Other repos (DuckDuckGo `apple-browsers`, BrowserOS, Brave `brave-core` and `adblock-rust`, Firefox, Firefox iOS, Vercel `agent-browser`, qutebrowser, Nyxt, Epiphany, Helium) were read through the GitHub API on the same day at the tip of their default branch.
- Links below use branch names so they stay clickable. If a file moves, use the commit SHAs above.
- Vivaldi's UI is closed, so its section is based on Vivaldi's own help pages and release notes, not source.
- Where we did not verify a behavior on a real device, the text says "spike needed".

## 1. TL;DR: the twelve things to steal first

| # | What | From | Why it matters to us | Priority |
|---|---|---|---|---|
| 1 | Suspend a tab by serializing its back/forward state and destroying the webview, then rebuild on select | DuckDuckGo macOS `TabSuspensionExtension` + `UnloadedTab` | This is the only real "tab sleeping" on WKWebView; it frees the WebContent process | P0 |
| 2 | Eligibility rules for unloading: never when playing audio, capturing mic/camera, PiP, loading, pinned, PDF, page veto | DuckDuckGo, Firefox `TabUnloader`, Floorp `tab-auto-unload` | Avoids the classic "my call/music died" bug | P0 |
| 3 | Per-Space data store: one isolated cookie jar per Space | wry already exposes it: `with_data_store_identifier` (macOS 14+), `with_profile_name` (WebView2), `WebContext` data dir (WebKitGTK) | Spaces with isolated cookies are native on all three platforms | P0 |
| 4 | Pinned tabs that remember a "home URL" and reset on close (Cmd+W = reset + unload + switch away) | Zen `ZenPinnedTabManager` | The core of the Arc feel | P0 |
| 5 | Glance/peek: modifier-click opens a real tab rendered as an overlay owned by the parent tab, with expand-to-full | Zen `ZenGlanceManager` + `ZenContentHandlerChild` | Arc "Peek"; a content-side click hook plus a second webview is all we need | P0 |
| 6 | Split view as a row/column tree with percentage sizes | Zen `ZenViewSplitter` (`nsSplitNode`/`nsSplitLeafNode`) | Simple, serializable layout model; maps to positioning N child webviews | P1 |
| 7 | Session file with lz4/atomic writes, rolling backups (every N hours, keep M), a "clean shutdown" copy, and ordered recovery | Zen `ZenSessionManager`, Floorp `workspaces-backup-service`, Min `write-file-atomic` | Our backups feature, minus the iCloud part, is already designed for us | P0 |
| 8 | Local automation server: loopback-only, bearer token stored in a 0600 token file, tab/instance endpoints, highlight overlays for agent actions | Floorp OS server (`os-server/*`, `HighlightManager.ts`) | Shape of our CLI/MCP backend | P0 |
| 9 | Agent tool surface: `snapshot` (a11y tree with refs) then `act` (by ref) then `diff`; page text wrapped in nonce-fenced "untrusted" markers | BrowserOS `browser-mcp`, Vercel `agent-browser` | Fewer tokens, safer against prompt injection | P0 |
| 10 | DOM-walking snapshot script that works without CDP (WebDriver backend) | `agent-browser` `cli/src/native/dom_walk.rs` (Apache-2.0, Rust) | WKWebView has no CDP; this is reusable code, license-compatible | P0 |
| 11 | Credential vault where the LLM only names a profile, the browser fills it after an origin check | `agent-browser` auth vault, DuckDuckGo SecureStorage, Min keychain service | Our "sign in via keychain vault" with no secret leakage to the model | P0 |
| 12 | Ad/tracker blocking via adblock-rust compiled to Safari content-blocker JSON | Brave `adblock-rust` (`content-blocking` feature), DuckDuckGo `ContentBlockerRulesManager`, Brave iOS | Same JSON feeds WKContentRuleList and WebKitGTK `WebKitUserContentFilter`; near-zero CPU at runtime | P1 |

Big "avoid" items: shipping a Gecko or Chromium fork (Zen, Floorp, Vivaldi, Brave, Helium, BrowserOS all pay a huge rebase tax), copying GPL or AGPL code (BrowserOS, Helium, qutebrowser, Epiphany, Vieb), relying on CDP for agents (not available on WKWebView), and putting live SQLite databases inside iCloud Drive.

## 2. License matrix and reuse rules

Our project is `MIT OR Apache-2.0`. Rules we follow:

- MIT, BSD, Apache-2.0: code reuse allowed with attribution (keep copyright headers, add to NOTICE/THIRD_PARTY).
- MPL-2.0: file-level copyleft. We may copy an MPL file into our tree if that file stays MPL-2.0 (header kept) and we publish our changes to that file. Our own files remain MIT/Apache. In practice: keep any MPL-derived code in clearly separated files or a separate crate, and prefer re-implementing ideas.
- GPL-2.0/3.0 and AGPL-3.0: no code reuse at all. Reading for ideas is fine; do not paste, translate line-by-line, or port.
- Proprietary / source-available UI (Vivaldi): ideas only.
- Ideas, UX patterns, algorithms and file formats are not copyrightable; everything in this report can be re-implemented.

| Browser / project | License (verified) | Engine | Reuse verdict |
|---|---|---|---|
| Zen Browser | MPL-2.0 | Gecko (Firefox fork) | Ideas; MPL files only with care. Code is Gecko/XUL specific, low direct value |
| Floorp | MPL-2.0 | Gecko (Firefox fork) | Ideas; MPL files with care. TypeScript utilities (backup retention, sanitizers) portable in spirit |
| Vivaldi | UI proprietary; Chromium changes published as source tarballs | Chromium (Blink) | Ideas only |
| Min | Apache-2.0 | Electron (Chromium) | Reusable with attribution (JS) |
| DuckDuckGo macOS/iOS (`apple-browsers`) | Apache-2.0 | WKWebView | Reusable with attribution (Swift). The most relevant codebase for our macOS port |
| BrowserOS | AGPL-3.0 | Chromium fork + agent server | Do not reuse code |
| Brave (`brave-core`) | MPL-2.0 | Chromium | Ideas; MPL with care |
| `adblock-rust` | MPL-2.0 | n/a (Rust crate) | Use as a dependency (MPL is fine as an unmodified dependency; modifications to its files must be published) |
| Helium | GPL-3.0 | Chromium (ungoogled) | Do not reuse code |
| Firefox | MPL-2.0 | Gecko | Ideas; MPL with care |
| Firefox iOS | MPL-2.0 | WKWebView | Ideas; MPL with care |
| qutebrowser | GPL-3.0 | QtWebEngine | Do not reuse code |
| Nyxt | BSD-3-Clause | WebKitGTK (and Electron) | Reusable (Lisp, so ideas mostly) |
| GNOME Web (Epiphany) | GPL-3.0 | WebKitGTK | Do not reuse code; great reference for WebKitGTK API usage |
| Vieb | GPL-3.0 | Electron | Do not reuse code |
| Ladybird | BSD-2-Clause | Own engine (LibWeb) | Reusable but not relevant to system webviews |
| Servo | MPL-2.0 | Servo | Future engine option only |
| Verso (archived 2025-10) | Apache-2.0 | Servo | Reference for a Rust browser shell |
| Lightpanda | AGPL-3.0 | Own headless engine (Zig) | Do not reuse code |
| Vercel `agent-browser` | Apache-2.0 | Drives Chrome/Firefox/Safari via CDP, BiDi, WebDriver | Reusable Rust code: snapshot DOM walker, policies, vault |
| Playwright MCP | Apache-2.0 | Playwright | Reusable (TS) |
| Chrome DevTools MCP | BSD-3-Clause (repo metadata) | CDP | Reusable (TS) |
| Nanobrowser | Apache-2.0 | Chrome extension | Reusable (TS) |
| Thorium, ungoogled-chromium | BSD-3-Clause | Chromium | Build-flag ideas only |
| wry | Apache-2.0 / MIT | System webviews | Our foundation |
| Sidekick | Proprietary, discontinued | Chromium | Nothing to reuse |

## 3. Primer: how each Arc feature maps onto system webviews

This table is the lens for every "feasibility" note below. "wry" means already exposed by wry at `135609ef`; "native" means the OS webview supports it but we call it through `objc2` / `webview2-com` / `webkit2gtk` directly.

| Capability | macOS WKWebView | Windows WebView2 | Linux WebKitGTK |
|---|---|---|---|
| Isolated cookie store per Space | `WKWebsiteDataStore(forIdentifier:)` macOS 14+. wry: `WebViewBuilderExtDarwin::with_data_store_identifier` ([src/lib.rs](https://github.com/tauri-apps/wry/blob/dev/src/lib.rs), [src/wkwebview/mod.rs](https://github.com/tauri-apps/wry/blob/dev/src/wkwebview/mod.rs)) | Profiles in one environment: `ICoreWebView2ControllerOptions.ProfileName`. wry: `with_profile_name` ([src/webview2/mod.rs](https://github.com/tauri-apps/wry/blob/dev/src/webview2/mod.rs)) | One `WebContext` with its own data directory (`WebsiteDataManager` base dirs). wry: `WebContext::new(Some(dir))` ([src/webkitgtk/web_context.rs](https://github.com/tauri-apps/wry/blob/dev/src/webkitgtk/web_context.rs)) |
| Ephemeral session | `nonPersistentDataStore` (wry `with_incognito`) | `IsInPrivateModeEnabled` (wry `with_incognito`) | `WebContext::new_ephemeral` |
| Serialize back/forward for a slept tab | `WKWebView.interactionState` (macOS 12+) | No public serialization: keep our own history list, restore current URL only | `webkit_web_view_get_session_state` + `webkit_web_view_session_state_serialize` |
| Reduce memory of a background tab without destroying it | Destroy is the only reliable lever | `TrySuspendAsync` (needs `IsVisible=false`) and `MemoryUsageTargetLevel=Low`. wry: `set_memory_usage_level` | `webkit_web_view_terminate_web_process` or destroy |
| Background throttling control | `WKPreferences.inactiveSchedulingPolicy` (macOS 14+). wry: `with_background_throttling` | Hidden controllers are throttled; keep agent tabs "visible" offscreen (spike needed) | Hidden widgets throttle rAF; offscreen window (spike needed) |
| Snapshot image of a tab | `takeSnapshot(with:)` | `CapturePreview` | `webkit_web_view_get_snapshot` |
| Move a live webview to another window | NSView reparent. wry: `WebViewExtMacOS::reparent` | `ParentWindow`. wry: `WebViewExtWindows::reparent` | GTK reparent. wry: `WebViewExtUnix::reparent` |
| Content blocking | `WKContentRuleListStore` (Safari JSON) | `AddWebResourceRequestedFilter` + our matcher, or a WebView2 browser extension | `WebKitUserContentFilterStore` (same Safari JSON) |
| Isolated JS world for our scripts | `WKContentWorld` | CDP `Page.createIsolatedWorld` via `CallDevToolsProtocolMethod` | `WebKitScriptWorld` (named worlds) |
| Trusted input events for agents | No public automation API. Synthesized NSEvents on the view (spike needed); JS events are `isTrusted=false` | CDP `Input.dispatchMouseEvent` / `Input.dispatchKeyEvent` via `CallDevToolsProtocolMethod` | `webkit_web_context_set_automation_allowed` + WebKitWebDriver, or synthesized GDK events |
| Web extensions | `WKWebExtensionController` (macOS 15.4+) | Chromium extensions: wry `with_browser_extensions_enabled`, `with_extensions_path` | No WebExtensions API in WebKitGTK; Epiphany implements its own subset |
| File chooser answered programmatically | `WKUIDelegate runOpenPanelWith...` | `ICoreWebView2.FileChooser`-style hooks are limited; CDP `DOM.setFileInputFiles` | `run-file-chooser` signal |
| Crash signal | `webViewWebContentProcessDidTerminate` | `ProcessFailed` event | `web-process-terminated` signal |
| Process sharing to cap RAM | One process per site (WebKit decides) | Shared browser process per environment, renderers per site | wry `with_related_view` shares a web process between views |

Consequence: our tab model must be "logical tab" (persistent record) plus "optional live webview" (expensive, created on demand). Every browser below that does this well (DuckDuckGo, Min, Firefox iOS) separates the two.

## 4. Zen Browser

- Repo: https://github.com/zen-browser/desktop (46.5k stars). License MPL-2.0. Engine: Gecko, built as a patch set on top of Firefox using the `surfer` tool (`surfer.json`).
- Feature code lives in [`src/zen/`](https://github.com/zen-browser/desktop/tree/dev/src/zen), feature prefs in [`prefs/zen/*.yaml`](https://github.com/zen-browser/desktop/tree/dev/prefs/zen).

### 4.1 Feature inventory (exhaustive, from the source tree)

| Area | Feature | Source |
|---|---|---|
| Spaces | Spaces (named "workspaces" in code) with icon/emoji, gradient theme, optional container binding, per-space pinned area, swipe between spaces, wrap-around navigation, reorder, close-all-unpinned, unload space, unload all other spaces, share space | [`spaces/ZenSpaceManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpaceManager.mjs), [`spaces/ZenSpace.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpace.mjs), [`spaces/ZenGradientGenerator.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenGradientGenerator.mjs), [`spaces/ZenSpacesSwipe.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpacesSwipe.mjs), [`spaces/ZenSpaceIcons.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpaceIcons.mjs) |
| Spaces | Space Lock: lock spaces behind OS authentication (Touch ID / Windows Hello) after N idle minutes | [`spaces/ZenSpaceLock.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpaceLock.sys.mjs), prefs `zen.spaces.lock.*` in [`prefs/zen/workspaces.yaml`](https://github.com/zen-browser/desktop/blob/dev/prefs/zen/workspaces.yaml) |
| Spaces | Space Routing: URL rules (contains / equal-to / regex) that decide which space a new or external link opens in, plus a default route for external links ("most recent space" or "little window") | [`space-routing/ZenSpaceRoutingManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/space-routing/ZenSpaceRoutingManager.sys.mjs) |
| Tabs | Essentials (favorites grid at top, per container), pinned tabs with stored "pinned URL", reset-to-pinned button, "replace pinned URL with current", edit pinned URL, configurable Cmd+W behavior on pinned tabs | [`tabs/ZenPinnedTabManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/tabs/ZenPinnedTabManager.mjs) |
| Tabs | Tab rename (custom labels) | [`tabs/ZenTabRenamer.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/tabs/ZenTabRenamer.mjs) |
| Tabs | Folders (nested, collapsible, pin-to-folder) | [`folders/ZenFolders.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/folders/ZenFolders.mjs), [`folders/ZenFolder.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/folders/ZenFolder.mjs) |
| Tabs | Live Folders: folders auto-filled from GitHub PRs/issues or RSS on a timer | [`live-folders/ZenLiveFoldersManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/live-folders/ZenLiveFoldersManager.sys.mjs), [`live-folders/providers/GithubLiveFolder.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/live-folders/providers/GithubLiveFolder.sys.mjs), [`live-folders/providers/RssLiveFolder.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/live-folders/providers/RssLiveFolder.sys.mjs) |
| Tabs | Vertical tab strip, tabs on right option, drag and drop across sections | [`common/modules/ZenVerticalTabsManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/modules/ZenVerticalTabsManager.mjs), [`drag-and-drop/ZenDragAndDrop.js`](https://github.com/zen-browser/desktop/blob/dev/src/zen/drag-and-drop/ZenDragAndDrop.js) |
| Viewing | Glance (Arc Peek): modifier-click a link to open it as an overlay card; auto-glance for cross-domain links opened from pinned "app" tabs; expand to full tab or into split | [`glance/ZenGlanceManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/glance/ZenGlanceManager.mjs), [`common/actors/ZenContentHandlerChild.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/actors/ZenContentHandlerChild.sys.mjs) |
| Viewing | Split view: arbitrary grid, drag a tab over the content to split, resize, rearrange, unsplit | [`split-view/ZenViewSplitter.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/split-view/ZenViewSplitter.mjs), prefs in [`prefs/zen/split-view.yaml`](https://github.com/zen-browser/desktop/blob/dev/prefs/zen/split-view.yaml) |
| Viewing | Compact mode: hide sidebar and/or toolbar, reveal on edge hover with native pointer tracking outside the window | [`compact-mode/ZenCompactMode.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/compact-mode/ZenCompactMode.mjs), [`compact-mode/ZenMouseTracker.h`](https://github.com/zen-browser/desktop/blob/dev/src/zen/compact-mode/ZenMouseTracker.h) |
| Viewing | Little Window (Arc's "Little Arc"): small popup window for external links, can be promoted into a space | [`little-window/ZenLittleWindow.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/little-window/ZenLittleWindow.sys.mjs) |
| Command bar | URL bar as command palette: global actions (toggle compact, new split, create space/folder, copy URL, theme picker...), spaces provider, sidebar provider, site search, learning of which result the user picks | [`urlbar/ZenUBGlobalActions.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/urlbar/ZenUBGlobalActions.sys.mjs), [`urlbar/ZenUBActionsProvider.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/urlbar/ZenUBActionsProvider.sys.mjs), [`urlbar/ZenUBResultsLearner.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/urlbar/ZenUBResultsLearner.sys.mjs), [`urlbar/ZenUBSpacesProvider.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/urlbar/ZenUBSpacesProvider.sys.mjs) |
| Command bar | Site data panel (permissions, cookies, trackers) from the URL bar | [`urlbar/ZenSiteDataPanel.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/urlbar/ZenSiteDataPanel.sys.mjs) |
| Customization | Boosts (Arc Boosts): per-site CSS, color filter, fonts, "Zap" to remove elements, shareable boosts | [`boosts/ZenBoostsManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/boosts/ZenBoostsManager.sys.mjs), [`boosts/nsZenBoostsColorFilter.cpp`](https://github.com/zen-browser/desktop/blob/dev/src/zen/boosts/nsZenBoostsColorFilter.cpp), [`boosts/ZenZapDissolve.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/boosts/ZenZapDissolve.sys.mjs), [`boosts/ZenBoostShareDialog.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/boosts/ZenBoostShareDialog.mjs) |
| Customization | Mods: theme marketplace (chrome CSS) with a stylesheet cache in C++ | [`mods/ZenMods.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/mods/ZenMods.mjs), [`mods/ZenStyleSheetCache.cpp`](https://github.com/zen-browser/desktop/blob/dev/src/zen/mods/ZenStyleSheetCache.cpp) |
| Customization | Keyboard shortcuts editor, global (system-wide) shortcuts, blocked shortcuts | [`kbs/ZenKeyboardShortcuts.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/kbs/ZenKeyboardShortcuts.sys.mjs), [`kbs/ZenGlobalShortcuts.cpp`](https://github.com/zen-browser/desktop/blob/dev/src/zen/kbs/ZenGlobalShortcuts.cpp) |
| Library | Library panel: spaces, downloads, history, media, search, space routing settings | [`library/ZenLibrary.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/library/ZenLibrary.mjs), [`library/sections/`](https://github.com/zen-browser/desktop/tree/dev/src/zen/library/sections) |
| Media | Sidebar media controller (play/pause/next for any tab playing media) | [`media/ZenMediaController.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/media/ZenMediaController.sys.mjs) |
| Integrations | Google Calendar agenda, Gmail feed, Notion, Figma, GitHub PRs, meeting reminder/countdown | [`integrations/providers/`](https://github.com/zen-browser/desktop/tree/dev/src/zen/integrations/providers) |
| Sessions | Own session file for sidebar state with lz4, backups, recovery | [`sessionstore/ZenSessionManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sessionstore/ZenSessionManager.sys.mjs) |
| Sessions | Window sync: every window shows the same sidebar; live page is moved between windows | [`sessionstore/ZenWindowSync.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sessionstore/ZenWindowSync.sys.mjs) |
| Sync | Spaces/folders/tabs sync over Firefox Sync as a custom engine | [`sync/ZenSpacesSync.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSync.sys.mjs), [`sync/ZenSpacesSyncModel.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncModel.sys.mjs), [`sync/ZenSpacesSyncApplier.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncApplier.sys.mjs) |
| Migration | Arc/Chrome/other profile importers | [`migration/ZenProfileMigrators.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/migration/ZenProfileMigrators.sys.mjs) |
| Misc | Download animation, share sheet, emoji picker, welcome flow, window drag from content, portrait capture, PGO training script | [`downloads/`](https://github.com/zen-browser/desktop/tree/dev/src/zen/downloads), [`share/`](https://github.com/zen-browser/desktop/tree/dev/src/zen/share), [`common/sys/ZenPGOTraining.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/sys/ZenPGOTraining.sys.mjs) |

### 4.2 How the notable features are implemented

**Spaces and isolation.** A space is a plain record (`uuid`, `name`, `icon`, `containerTabId`, theme). Tabs carry a `zen-workspace-id` attribute and are shown or hidden on switch (`_shouldShowTab`, `#performWorkspaceChange` in `ZenSpaceManager.mjs`). Isolation is optional: `containerTabId` maps a space to a Firefox container (`userContextId`); default is `0`, meaning spaces share cookies unless the user binds a container (`#createWorkspaceData`, `contextChangeContainerTab`). Essentials are grouped per container (`getEssentialsSection(container)`), so switching between two spaces bound to the same container keeps the same essentials. Lesson for us: Arc users expect isolation per Space, so we make isolation the default and treat "share a profile between Spaces" as the option, not the reverse.

**Space Routing.** `routeUri()` walks user routes in order and returns the first match; match types are `contains`, `equal-to` (after stripping scheme, `www.` and trailing slash in `#normalizeURL`) and case-insensitive `regex`. It hooks tab creation (`onBeforeAddTab`) so the new tab is created directly in the target space's container instead of being moved later. Routes persist in `zen-space-routing.jsonlz4`. This is the same idea as Vivaldi's Workspace Rules. Cheap to build, high value for agents too ("open all links from mail.google.com in Work").

**Space Lock.** `#authenticate()` calls Firefox's `nsIOSReauthenticator` (Touch ID / Windows Hello); an idle observer locks all spaces after `zen.spaces.lock.idle-minutes` (default 5). While locked, the selected tab is hidden (`#hideSelection`). For us: `LocalAuthentication` (`LAContext`) on macOS, Windows Hello via `UserConsentVerifier`, polkit or nothing on Linux. Same primitive gates the vault.

**Pinned tabs that reset (Arc semantics).** Each pinned tab stores its pinned URL and icon (`setPinnedUrl` in `ZenWindowSync.sys.mjs`, `#resetTabToStoredState` in `ZenPinnedTabManager.mjs`). `onLocationChange` marks a pinned tab "changed" when it leaves its pinned URL and shows a reset button (`pinHasChangedUrl`, `resetPinChangedUrl`). `onCloseTabShortcut` implements a small behavior enum: `close`, `reset`, `switch`, `reset-switch`, `unload-switch`, `reset-unload-switch` (default from `zen.pinned-tab-manager.close-shortcut-behavior`). The unload path calls `gBrowser.explicitUnloadTabs()` and also closes an open glance child first. We should copy this enum exactly; it is the right abstraction.

**Glance (Peek).** Two halves:
1. Content side, [`ZenContentHandlerChild.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/actors/ZenContentHandlerChild.sys.mjs): on `mousedown` it records the clicked link's rect (for the zoom animation); on `click` it checks button 0, ignores drags beyond a threshold, checks configured modifiers (`zen.glance.activation-modifiers`, default `shift`), runs a security check (`checkLoadURIStrWithPrincipal`, blocks `javascript:`), then `preventDefault()` and posts the URL to the parent. `Escape` posts a close message.
2. Chrome side, `ZenGlanceManager.mjs`: `openGlance()` creates a real background tab (`gBrowser.addTab`) with `glance-id`, links it to its owner tab (`#registerGlance`), and renders it as an overlay with an arc-path spring animation from the link rect (`#createGlanceArcSequence`). `fullyOpenGlance()` promotes it to a normal tab or a split. `shouldOpenTabInGlance()` auto-opens glance when a pinned "app" tab opens a link to a different domain.
For us: an initialization script (wry `with_initialization_script`) in an isolated world does part 1 and posts via IPC; part 2 is a second webview positioned above the page with a scrim. The parent's dimmed background can be a `takeSnapshot` image (Zen also uses a captured image for the animation).

**Split view.** A layout tree of `nsSplitNode` (direction `row` or `column`, children) and `nsSplitLeafNode` (one tab, `sizeInParent` percent). Removing a node collapses parents with a single child and merges same-direction nesting (around line 666 onward). `applyGridLayout()` turns the tree into absolute insets. Split groups are saved in the session as tab groups. For us: the same tree, serialized in our session file, mapped to `set_bounds()` on each child webview. Keep max 4 panes in UI.

**Compact mode.** CSS hides the sidebar; a native helper (`ZenMouseTracker`) watches the global OS pointer so the sidebar stays open while the pointer is slightly outside the window, with prefs for edge offsets (`zen.view.compact.outside-window-edge-offset.*`) and hover delays. For us: the sidebar is our own view, so hover detection is easy inside the window; the outside-window tolerance needs `NSEvent.addGlobalMonitorForEvents` / `GetCursorPos` polling. P2 polish.

**Command bar learning.** `ZenUBResultsLearner` keeps, per typed prefix (max 24 chars, up to 16 inputs per command), a pick count with exponential decay (half-life 30 days), treats a score above 0.5 as a habit, forgets below 0.05. That is a tiny, effective frecency model for "user types `sp` and means Split". Adopt as is.

**Window sync.** `ZenWindowSync` mirrors tab items across all windows of a profile and swaps the live docshell into whichever window activates the tab (`#swapBrowserDocShellsInner`), leaving a pseudo-image in the other window. This is the Arc model (the sidebar is global, not per window). With wry we can do the same with `reparent()` on the live webview and a snapshot image in the old window.

**Live folders and session reuse.** The GitHub live folder fetches `https://github.com/pulls` with the user's cookies through a container-aware fetch helper ([`common/sys/ZenContainerFetch.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/sys/ZenContainerFetch.sys.mjs)) and parses HTML, rather than asking for an API token. This is exactly the "reuse the user's sessions" pattern our agents need: background work runs inside the Space's data store.

### 4.3 Performance and memory

- Zen replaced its own tab unloader with Firefox's in May 2025 (commit [`ebfc885745`](https://github.com/zen-browser/desktop/commit/ebfc885745), "Replace zen's tab unloader with firefox's one"). It now relies on Firefox `TabUnloader` for low-memory discarding and adds explicit actions: unload a space, unload all other spaces (`unloadWorkspace`, `unloadAllOtherWorkspaces`), and the pinned Cmd+W unload. Unloaded tabs fade (`browser.tabs.fadeOutExplicitlyUnloadedTabs`).
- Session file is lz4-compressed JSON with size hints (`zen.session-store.use-size-hints`).
- PGO training script for release builds ([`ZenPGOTraining.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/common/sys/ZenPGOTraining.sys.mjs)). We can do the same for our Rust binary with `cargo-pgo`.

### 4.4 Sync and backup

- Backup: `JSONFile` with `compression: "lz4"` and `backupTo: zen-sessions-backup/recovery.baklz4`; a debounced task (10 minutes) creates rotating backups with `zen.session-store.max-backups` (default 20) and `zen.session-store.backup-hour-span` (default 3 hours); a `clean.jsonlz4` copy is written on clean shutdown; on read failure it walks an ordered recovery list (`#getBackupRecoveryOrder`) and skips backups with no spaces. Source: [`ZenSessionManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sessionstore/ZenSessionManager.sys.mjs).
- Sync: a Firefox Sync engine (`services.sync.engine.spaces`) whose records are typed by `RECORD_KINDS` (`container`, `space`, `tab`, `folder`, plus split and layout records). Change detection uses a digest of canonical JSON per record (`recordDigest`) so only changed records upload. Normal (unpinned) tab sync is opt-in (`zen.spaces-sync.normal-tabs`). Source: [`ZenSpacesSyncModel.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncModel.sys.mjs).

### 4.5 Agent and automation hooks

None of its own. It inherits Firefox's Marionette and WebDriver BiDi remote agent, and the command line can switch spaces (`changeWorkspaceFromCommandLine`, `resolveWorkspaceFromCLIString`). The space CLI hook is a nice small idea: `ourbrowser --space Work https://...`.

### 4.6 Adopt / avoid

| Adopt | Priority | Feasibility on system webviews |
|---|---|---|
| Pinned tab with stored URL, reset button, Cmd+W behavior enum | P0 | All platforms: pure app state |
| Essentials grid per Space | P0 | All: app state |
| Glance/peek via content click hook and an overlay webview | P0 | All: init script + second webview; animation from snapshot |
| Space Routing rules (contains/equals/regex, default external route) | P1 | All: decide before creating the webview, so the right data store is used |
| Split view layout tree | P1 | All: N child webviews with `set_bounds` |
| Folders, nested | P0 | App state |
| Command bar actions + decaying pick learner | P0 | App state |
| Window sync (same sidebar in every window) with webview reparenting | P1 | wry `reparent` on all three; spike for WebKitGTK focus issues |
| Space Lock with OS auth | P1 | macOS `LAContext`, Windows Hello; Linux best effort |
| Little Window for external links | P1 | New small window + one webview |
| Live folders (GitHub/RSS using the Space's session) | P2 | Fetch inside the Space's data store: run in a hidden webview or reuse cookies via the store's cookie API |
| Boosts (per-site CSS/JS, Zap) | P2 | `with_initialization_script` per origin; Zap = element picker + stored selector |
| Session file + rolling backups + clean copy + ordered recovery | P0 | Rust, trivial |
| Avoid: spaces sharing cookies by default | | Arc users expect isolation |
| Avoid: the heavy gradient/theme engine (2.7k lines) early | | Polish, not core |

## 5. Floorp

- Repo: https://github.com/Floorp-Projects/Floorp (8.5k stars). License MPL-2.0. Engine: Gecko. Since v12 it is a "Noraneko" style build: Firefox plus a TypeScript/SolidJS feature layer loaded into chrome ([`browser-features/`](https://github.com/Floorp-Projects/Floorp/tree/main/browser-features), [`bridge/`](https://github.com/Floorp-Projects/Floorp/tree/main/bridge)).

### 5.1 Feature inventory

From [`browser-features/chrome/common/`](https://github.com/Floorp-Projects/Floorp/tree/main/browser-features/chrome/common) and [`browser-features/modules/`](https://github.com/Floorp-Projects/Floorp/tree/main/browser-features/modules):

- Workspaces (container-aware), workspace archive (list/restore/delete archived workspaces), workspace backups (auto/manual/pre-restore), workspace + tab sync over Firefox Sync, workspace icons: `workspaces/`.
- Panel Sidebar ("web panels"): web, static (bookmarks, history, notes, downloads) and extension panels; per panel `url`, `icon`, `userContextId` (container), `zoomLevel`, `userAgent` (mobile UA toggle), `width`; floating panel mode with position/size; open on hover; auto-unload panels; find in panel; popup notifications in panels: `panel-sidebar/`.
- Split view with tab drop and session restore: `split-view/`.
- Tab Stacks (Vivaldi-style stacked tabs with a stack bar): `tab-stacks/index.ts`.
- Tab auto-unload with memory threshold: `tab-auto-unload/`.
- Idle memory reclaim: `idle-memory-reclaim/`.
- Vertical tabs (now mostly Firefox native), tab bar customization, tab color, inline tab rename, tab refresh, undo closed tab, tab-strip wheel guard: `tabbar/`, `browser-tab-color/`, `tab-inline-edit/`, `tab-refresh/`, `undo-closed-tab/`.
- Command palette: `command-palette/`.
- Mouse gestures (with scroll actor): `mouse-gesture/`, `actors/NRMouseGestureScroll*`.
- Keyboard shortcut editor: `keyboard-shortcut/`.
- PWA / site-specific browser (install sites as apps, macOS app shim): `pwa/`, `libs/pwa`, `native/macos-app-shim`.
- Notes (synced): `pages-notes/`, `modules/notes/FloorpNotesStorage.sys.mts`.
- Chrome Web Store installer (CRX to Firefox extension conversion, manifest and DNR rule transform): `modules/chrome-web-store/`.
- Profile manager, private container, external browser handoff, QR code generator, status bar, share mode (hide sensitive UI while screen sharing), "zen mode", reverse sidebar position, design themes: matching folders under `chrome/common/`.
- Floorp OS: local HTTP automation server, MCP switch, web scraper actor, workflow progress page: `modules/os-server/`, `modules/os-apis/`, `modules/os-automotor/`, `actors/webscraper/`, `pages-workflow-progress/`.
- IP protection (VPN) gate: `modules/ipprotection/`.

### 5.2 How the notable features are implemented

**Tab auto-unload** ([`tab-auto-unload/index.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/tab-auto-unload/index.ts), [`types.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/tab-auto-unload/types.ts)):
- Settings: `enabled` (default false), `memoryThresholdMB` (default 2048), `minInactiveMinutes` (default 10), `excludePatterns`.
- Every 30 s it sums resident memory of the parent and all content processes (`ChromeUtils.requestProcInfo`); if above the threshold it asks Firefox's `TabUnloader.getSortedTabs()` for candidates and unloads at most one tab per interval ("process memory does not drop immediately", so it waits before unloading another).
- Skips tabs with PiP, sound playing, or active WebRTC peer connections; excluded URL patterns are marked `undiscardable` so Firefox's own unloader also respects them.
- Stats (`lastRunAt`, `lastUnloadAt`, `unloadCount`) are kept for a settings UI.

**Idle memory reclaim** ([`idle-memory-reclaim/index.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/idle-memory-reclaim/index.ts)): when the user is idle (idle service) and resident memory across all processes is above a floor, it triggers memory minimization; it tracks ghost windows as a leak signal. The comment explains why measuring only the parent process is wrong. For us the analog is: on idle, sleep background tabs older than X, call `MemoryUsageTargetLevel=Low` on WebView2, and drop snapshot caches.

**Panel sidebar** ([`panel-sidebar/utils/type.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/panel-sidebar/utils/type.ts)): the data model is small and worth copying: `{id, type: web|static|extension, url, icon, userContextId, zoomLevel, userAgent, width}` plus a global config `{globalWidth, autoUnload, position_start, displayed, overlay, openOnHover, floating*}`. Web panels are regular browsers with an optional mobile user agent, which makes chat apps and mail render in a narrow column.

**Workspace backups** ([`workspaces/utils/workspaces-backup-service.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/workspaces/utils/workspaces-backup-service.ts), [`backup-types.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/chrome/common/workspaces/utils/backup-types.ts)):
- Backup kinds: `auto`, `manual`, `pre-restore` (a backup is taken automatically before any restore, and fresh pre-restore backups are exempt from retention).
- Modes: `workspaces` or `tabs`.
- Files `backup-YYYYMMDD-HHMMSS-<id>.jsonlz4`, written atomically; orphaned `*.jsonlz4.tmp` files from a crash are cleaned up.
- Single-flight retention cleanup that tolerates the clock moving backwards, and a guard that the file just written survives retention.
- Tab state is sanitized and size-limited before being written; private windows are excluded.
This is the most careful backup implementation in the survey. Our iCloud/cloud-folder backups should copy these rules.

**Workspace sync contract** ([`docs/development/workspace-sync/ADR-001-workspace-tab-sync.md`](https://github.com/Floorp-Projects/Floorp/blob/main/docs/development/workspace-sync/ADR-001-workspace-tab-sync.md)): one record per workspace and one per live tab, random UUIDs, never reuse a deleted UUID, tombstones on delete/archive, per-workspace opt-in ("Sync This Workspace and Its Tabs"), unsubscribing keeps local and remote data, and a moved tab gets a new ID. Good rules for any future sync we build.

**Floorp OS automation server** ([`modules/os-server/server.sys.mts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/modules/modules/os-server/server.sys.mts), [`token-file.sys.mts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/modules/modules/os-server/token-file.sys.mts), routes in [`os-server/shared/routes.sys.mts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/modules/modules/os-server/shared/routes.sys.mts)):
- Loopback-only HTTP/JSON on port 58261, enabled by `floorp.os.enabled` or `floorp.mcp.enabled`, bearer token in a profile pref, advertised via a token file created empty and then `chmod 0600` inside a `0700` directory before the token is written (Windows uses a native owner-only helper).
- Two kinds of targets: real tabs (`/tabs/instances/:id/...`) and headless "scraper" instances (`/scraper/instances/...`). Scraper instances are `<browser remote="true">` elements in a windowless HiddenFrame, sized 1366x768, with global history disabled and `manualactiveness` ([`os-apis/web/WebScraperServices.sys.mts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/modules/modules/os-apis/web/WebScraperServices.sys.mts)).
- About 60 per-instance endpoints: `navigate`, `html`, `text`, `ax-tree`, `article` (readability), `screenshot`, `fullPageScreenshot`, `regionScreenshot`, `elementScreenshot`, `click`, `doubleClick`, `rightClick`, `hover`, `dragAndDrop`, `input`, `fillForm`, `selectOption`, `setChecked`, `submit`, `pressKey`, `dispatchTextInput`, `uploadFile`, `waitForElement`, `waitForNetworkIdle`, `waitForReady`, `cookies`, `cookie`, `acceptAlert`, `dismissAlert`, `evaluate`, `resolveFingerprint`, `clearEffects`, plus workspace endpoints (`/workspaces`, `/current`, `/next`, `/previous`) and `/browser/{tabs,history,downloads,context,events}`.
- `resolveFingerprint` maps a stable element fingerprint to a selector (refs that survive minor DOM changes).
- [`actors/webscraper/HighlightManager.ts`](https://github.com/Floorp-Projects/Floorp/blob/main/browser-features/modules/actors/webscraper/HighlightManager.ts) draws highlight overlays, an info panel and a "browser is being controlled" overlay on the page while an agent acts; `clearEffects` removes them.
- `GlobalHTTPTracker` and `NetworkIdleHelper` implement network-idle waits per browsing context.

### 5.3 Performance, sync, agent hooks summary

- Memory: auto-unload by threshold, idle reclaim, panel auto-unload.
- Sync: Firefox Sync collections for workspaces and notes; signed notes-sync contract ([`docs/development/floorp-notes-sync/`](https://github.com/Floorp-Projects/Floorp/tree/main/docs/development/floorp-notes-sync)).
- Agent hooks: the OS server above, MCP toggle, workflow progress page; the repo itself ships `AGENTS.md` and agent QA tooling (`tools/agentic_qa`).

### 5.4 Adopt / avoid

| Adopt | Priority | Feasibility |
|---|---|---|
| Local automation server design: loopback, token file 0600, `/health`, tab and headless-instance namespaces | P0 | Rust (`axum` or a Unix socket); all platforms |
| Headless "instances" in a hidden window that share a Space's data store | P0 | Offscreen window + webview using the Space's data store; throttling spike needed |
| Highlight overlay + "agent is controlling this tab" banner | P0 | Injected CSS/DOM in isolated world |
| Network-idle wait | P0 | macOS: no public request observer; approximate with `PerformanceObserver` + fetch/XHR wrappers in our script world. WebView2: `WebResourceRequested`/`WebResourceResponseReceived`. WebKitGTK: `resource-load-started` signal |
| Element fingerprint resolution | P1 | JS |
| Auto-unload by memory threshold + exclusion patterns + one-per-interval | P0 | Sum RSS of WebContent PIDs (macOS `webProcessIdentifier` is private-ish; use `proc_pid_rusage` on child PIDs), WebView2 `GetProcessInfos`, Linux `/proc` |
| Workspace backups with kinds, retention, pre-restore copy, atomic writes, temp cleanup | P0 | Rust |
| Web panels with container, zoom, mobile UA, floating | P1 | Extra webview pinned to the sidebar; per-panel UA via `with_user_agent` |
| Tab stacks | P2 | App state |
| Mouse gestures | P2 | Init script captures right-drag; risky on some sites |
| Share mode (hide sensitive UI when screen sharing) | P2 | Detect capture via `CGWindowListCopyWindowInfo`/ScreenCaptureKit hints is unreliable; manual toggle |
| Avoid: Chrome Web Store CRX conversion hacks | | We get real extensions only on WebView2 and macOS 15.4+; do not build converters |
| Avoid: a second UI framework layer over the engine (Floorp's SolidJS-in-XUL bridge) | | Our chrome UI should be one stack |

## 6. Vivaldi

- License: the browser UI (the HTML/JS/React "browser.html" layer) is proprietary. Vivaldi publishes its Chromium modifications as source tarballs at https://vivaldi.com/source/ and explains why the UI is not open source in https://vivaldi.com/blog/technology/why-isnt-vivaldi-browser-open-source/. Engine: Chromium (current desktop 8.3, November 2026, per https://vivaldi.com/blog/desktop/releases).
- No code reuse possible. Feature ideas only.

### 6.1 Feature inventory (from Vivaldi help and release notes)

- Tab Stacks in three styles: compact, accordion, two-level tab bar; stack by host; edit stack dialog (7.5).
- Tab Tiling: tile selected tabs or a stack into grid/vertical/horizontal, drag-and-drop tiling and open links directly into tiled tabs (7.8, January 2026).
- Workspaces: named, icon, one window at a time per workspace, Workspace Rules that auto-move new tabs ("If URL contains bbc.com open in News"), hibernate a whole workspace (https://help.vivaldi.com/desktop/tabs/workspaces/).
- Command Chains: user-defined sequences of Quick Commands with delays, bound to a shortcut or gesture.
- Quick Commands: command palette over tabs, history, bookmarks, settings, commands.
- Web Panels: any site docked in the side panel, with mobile UA.
- Notes with screenshots and URLs attached, synced.
- Mail, Calendar, Feed Reader built in.
- Reading List, Capture (full page / selection screenshots), Page Actions (content filters), Break Mode, Speed Dials and a unified Start Page with widgets (7.7).
- Tab Hibernation (per tab, per stack, per workspace) and "Memory Saver" granular controls (7.7); lazy loading of restored tabs.
- Session saving and restoring named sessions; tab cycler; vertical tab bar layouts (8.3).
- Mouse and rocker gestures, fully customizable keyboard shortcuts.
- Auto-hide UI mode (7.9).
- Ad and tracker blocker rebuilt in 8.3 with per-site strength levels and custom list combinations; "copy link without tracking parameters" command.
- Sync with an end-to-end encryption password; "tabs across desktops" (7.7).
- Translate (self-hosted Lingvanex), Proton VPN built in, PWA support (8.2).

### 6.2 Implementation notes

The UI is a web app running in a privileged Chromium context (closed). The engine-side features (hibernation via Chromium tab discarding, sync via Chromium sync protocol on Vivaldi's server, blocker in C++) are in the published Chromium tarballs. We cannot cite files we cannot redistribute; treat everything here as product reference.

### 6.3 Adopt / avoid

| Adopt | Priority | Feasibility |
|---|---|---|
| Workspace Rules (same as Zen Space Routing): one rules engine for both | P1 | App state |
| Command Chains: macros of command-bar actions; also a natural export format for agent "skills" | P1 | App state; agents can run a chain by name |
| Hibernate a whole Space / folder in one action | P0 | Our sleep primitive applied to a set |
| Tab Tiling from a selection (fast path into split view) | P1 | Uses our split tree |
| Per-site blocker strength with a simple 3-level UI | P1 | Per-site rule-list selection on WKContentRuleList (add/remove lists per webview's `WKUserContentController`) |
| "Copy clean link" (strip tracking params) | P1 | Pure Rust; Min has the param table too (section 7) |
| Notes with page context | P2 | App state |
| Avoid: built-in Mail/Calendar/Feeds | | Huge scope, not our product |
| Avoid: three tab-stack styles | | Pick one (folders already cover it) |

## 7. Min

- Repo: https://github.com/minbrowser/min (9.3k stars). License Apache-2.0. Engine: Electron 45 (`package.json`), pages hosted in `WebContentsView`.
- Directly reusable code (with attribution), and architecturally the closest to us: a separate UI layer drawing around native page views that float above the UI.

### 7.1 Feature inventory

- Tasks (Min's Spaces): named groups of tabs, task overlay with search, restore closed task, tasks persisted in the session: [`js/tabState/task.js`](https://github.com/minbrowser/min/blob/master/js/tabState/task.js), [`js/taskOverlay/`](https://github.com/minbrowser/min/tree/master/js/taskOverlay), [`js/searchbar/restoreTaskPlugin.js`](https://github.com/minbrowser/min/blob/master/js/searchbar/restoreTaskPlugin.js).
- Search bar as command bar with plugins: bangs and custom bangs, calculator, instant answers, place suggestions, history viewer, bookmark manager, shortcut buttons: [`js/searchbar/`](https://github.com/minbrowser/min/tree/master/js/searchbar).
- Full-text history search (page text extracted and indexed locally with stemming and stop words in IndexedDB via Dexie): [`js/places/fullTextSearch.js`](https://github.com/minbrowser/min/blob/master/js/places/fullTextSearch.js), [`js/preload/textExtractor.js`](https://github.com/minbrowser/min/blob/master/js/preload/textExtractor.js), [`js/places/placesService.js`](https://github.com/minbrowser/min/blob/master/js/places/placesService.js).
- Reader mode with automatic redirect learning: [`js/readerView.js`](https://github.com/minbrowser/min/blob/master/js/readerView.js), [`js/readerDecision.js`](https://github.com/minbrowser/min/blob/master/js/readerDecision.js), [`js/preload/readerDetector.js`](https://github.com/minbrowser/min/blob/master/js/preload/readerDetector.js), [`reader/`](https://github.com/minbrowser/min/tree/master/reader).
- Content blocking (ABP filter lists, block by content type, per-domain exceptions, tracking parameter stripping, blocked counter): [`main/filtering.js`](https://github.com/minbrowser/min/blob/master/main/filtering.js), [`ext/abp-filter-parser-modified/`](https://github.com/minbrowser/min/tree/master/ext).
- Password managers: built-in keychain store, Bitwarden CLI, 1Password CLI, password capture and fill: [`main/keychainService.js`](https://github.com/minbrowser/min/blob/master/main/keychainService.js), [`js/passwordManager/`](https://github.com/minbrowser/min/tree/master/js/passwordManager), [`js/preload/passwordFill.js`](https://github.com/minbrowser/min/blob/master/js/preload/passwordFill.js).
- Focus mode, PDF viewer, page translation, userscripts, site-unbreak shims, UA switcher, tab audio mute, macOS Handoff, Touch Bar, download manager, permission manager: matching files in [`js/`](https://github.com/minbrowser/min/tree/master/js) and [`main/`](https://github.com/minbrowser/min/tree/master/main).

### 7.2 How the notable features are implemented

**Placeholder screenshots for overlays** ([`js/webviews.js`](https://github.com/minbrowser/min/blob/master/js/webviews.js)): native page views always draw above the HTML UI. When any UI needs to draw over the page (task overlay, tab editor, password viewer, manager setup), it calls `webviews.requestPlaceholder(reason)`: the live view is hidden and replaced by an `<img>` of the last capture (`capturePage` at 1/10 resolution, skipped for private tabs). `hidePlaceholder(reason)` only restores the view when no reason remains (a reason stack). This is exactly the problem we will have with wry: our sidebar/command bar webview cannot paint over a page webview. Options: (a) Min's placeholder trick, (b) z-order a transparent overlay webview above the page (works on macOS via NSView ordering, WebView2 via `ZOrder` of sibling HWNDs or composition hosting, GTK via `GtkOverlay`), (c) native overlay. Recommendation: command bar and peek use (b); full-window overlays like the Space switcher use (a).

**Tab and task lifecycle**: closing a tab or task destroys its `WebContentsView` (`destroyView` in [`main/viewManager.js`](https://github.com/minbrowser/min/blob/master/main/viewManager.js)); switching task selects the most recently active tab (`switchToTask` in [`js/browserUI.js`](https://github.com/minbrowser/min/blob/master/js/browserUI.js)).

**Session restore** ([`js/sessionRestore.js`](https://github.com/minbrowser/min/blob/master/js/sessionRestore.js)): only the focused window saves; private tabs are filtered out; it writes only when the serialized state changed; `write-file-atomic` for crash safety; a synchronous save path at quit.

**Reader decision** ([`js/readerDecision.js`](https://github.com/minbrowser/min/blob/master/js/readerDecision.js)): per-URL memory of "was readerable", per-domain opt-in to auto reader mode, never auto-redirect a domain homepage. Returns -1/0/1 (never, after confirmation, immediately). Small and smart.

**Built-in password store** ([`main/keychainService.js`](https://github.com/minbrowser/min/blob/master/main/keychainService.js)): a JSON file `{version, credentials:[{domain, username, password}]}` encrypted with Electron `safeStorage` (key held in the OS keychain), re-encrypted when the OS says so.

**Bitwarden/1Password via their CLIs** ([`js/passwordManager/bitwarden.js`](https://github.com/minbrowser/min/blob/master/js/passwordManager/bitwarden.js), [`onePassword.js`](https://github.com/minbrowser/min/blob/master/js/passwordManager/onePassword.js)): spawn the official CLI with a session key. A good way to give agents access to the user's existing vault without storing secrets ourselves.

**Tracking parameter stripping** (`globalParamsToRemove`, `siteParamsToRemove` in [`main/filtering.js`](https://github.com/minbrowser/min/blob/master/main/filtering.js)): `gclid`, `fbclid`, `msclkid`, `dclid`, `yclid`, `igshid`, `mc_eid`, Amazon `pf_rd_*`, eBay `_trkparms`. Reusable table (Apache-2.0).

### 7.3 Performance, sync, agents

- Performance: tiny UI, previews at 10 percent resolution, views destroyed on close, no background services. No tab sleeping beyond that.
- Sync: none; local only.
- Agents: none (Electron could expose CDP, Min does not).

### 7.4 Adopt / avoid

| Adopt | Priority | Feasibility |
|---|---|---|
| Placeholder reason stack for overlays | P0 | `takeSnapshot` / `CapturePreview` / `get_snapshot` on all three |
| Full-text history search with local page-text index | P1 | Extract text in our script world on load; index with `tantivy` (MIT) in Rust |
| Bangs in command bar (`!gh foo`) | P1 | App logic; DuckDuckGo bang list licensing must be checked, or ship our own |
| Reader mode + decision memory | P1 | Ship Mozilla Readability (Apache-2.0) as an injected script; render in our own reader page via custom protocol |
| Password manager adapters for Bitwarden/1Password CLIs | P1 | Spawn CLIs from Rust |
| Tracking-param stripping table | P1 | Rust |
| Atomic writes and "only write when changed" for session | P0 | Rust (`tempfile` + rename) |
| Avoid: Electron | | Exactly the RAM we are trying not to spend |
| Avoid: JS ABP matcher in the request path | | Use WKContentRuleList / WebKitGTK filters / adblock-rust |

## 8. DuckDuckGo for macOS (WKWebView): the most relevant codebase

- Repo: https://github.com/duckduckgo/apple-browsers (monorepo for macOS and iOS). License Apache-2.0. Engine: WKWebView. This is a production browser on exactly our macOS engine, so its tab lifecycle code is the best reference we have.

### 8.1 Feature inventory (macOS)

- Fire button and Fire Windows (burner windows with their own non-persistent data store), Fireproofing (keep chosen sites signed in when burning): [`macOS/DuckDuckGo/Fire/Model/Fire.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Fire/Model/Fire.swift), [`MainWindow/FireWindowSession.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/MainWindow/FireWindowSession.swift), [`MainWindow/WKWebsiteDataStore+FireWindowSession.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/MainWindow/WKWebsiteDataStore+FireWindowSession.swift), [`Fireproofing/Model/FireproofDomains.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Fireproofing/Model/FireproofDomains.swift).
- Tab suspension under memory pressure: [`Tab/TabExtensions/TabSuspensionExtension.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabExtensions/TabSuspensionExtension.swift), [`TabBar/ViewModel/TabSuspensionService.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/ViewModel/TabSuspensionService.swift), [`TabBar/ViewModel/TabSuspensionUserScript.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/ViewModel/TabSuspensionUserScript.swift), [`Tab/Model/UnloadedTab.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Model/UnloadedTab.swift).
- Lazy loading of restored tabs: [`Tab/TabLazyLoader/TabLazyLoader.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabLazyLoader/TabLazyLoader.swift).
- Tab crash recovery with crash-loop detection: [`Tab/TabExtensions/TabCrashRecoveryExtension.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabExtensions/TabCrashRecoveryExtension.swift).
- Tab previews and snapshots on disk: [`TabPreview/Model/WebViewSnapshotRenderer.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabPreview/Model/WebViewSnapshotRenderer.swift), [`TabPreview/Services/TabSnapshotStore.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabPreview/Services/TabSnapshotStore.swift), [`Tab/TabExtensions/TabSnapshotExtension.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabExtensions/TabSnapshotExtension.swift).
- Vertical tab sidebar: [`TabBar/TabSidebar/TabSidebarViewController.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/TabSidebar/TabSidebarViewController.swift).
- Pinned tabs shared across windows: [`PinnedTabs/Model/PinnedTabsManager.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/PinnedTabs/Model/PinnedTabsManager.swift).
- State restoration (NSSecureCoding of tabs and windows, unclean exit detection, restore prompt): [`StateRestoration/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/StateRestoration).
- Content blocking via WKContentRuleList built from Tracker Radar: [`SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/ContentBlocking/ContentBlockerRulesManager.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/ContentBlocking/ContentBlockerRulesManager.swift), [`macOS/DuckDuckGo/ContentBlocker/ContentBlocking.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/ContentBlocker/ContentBlocking.swift).
- Autofill (passwords, identities, cards, email protection) via a user script talking to an encrypted vault: [`SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/Autofill/AutofillUserScript.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/Autofill/AutofillUserScript.swift), [`SharedPackages/SecureStorage/Sources/SecureStorage/SecureStorageCryptoProvider.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/SecureStorage/Sources/SecureStorage/SecureStorageCryptoProvider.swift).
- Cookie consent auto-handling (autoconsent), Duck Player, HTTPS upgrade, privacy dashboard, data import from Chrome/Firefox/Safari including logins: [`Autoconsent/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/Autoconsent), [`DataImport/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/DataImport).
- End-to-end encrypted sync (bookmarks, passwords, settings) with a recovery code: [`SharedPackages/BrowserServicesKit/Sources/DDGSync/internal/Crypter.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/DDGSync/internal/Crypter.swift).
- Memory monitoring and memory pressure reporting: [`AppHealth/MemoryPressureReporter.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AppHealth/MemoryPressureReporter.swift), [`AppHealth/MemoryUsageMonitor.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AppHealth/MemoryUsageMonitor.swift).
- Duck.ai sidebar with in-browser tools (read tab content, pin tab, highlight in page, translate) behind permission prompts: [`macOS/DuckDuckGo/AIChat/BrowserTools/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/AIChat/BrowserTools), [`SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/BrowserToolCatalog.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/BrowserToolCatalog.swift).
- Automation server for UI tests: [`SharedPackages/AutomationServer/Sources/AutomationServer/AutomationServerCore.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AutomationServer/Sources/AutomationServer/AutomationServerCore.swift), [`macOS/DuckDuckGo/Automation/AutomationServer.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Automation/AutomationServer.swift).

### 8.2 How the notable features are implemented

**Tab suspension on WKWebView** (the key technique):
- `TabSuspensionService` subscribes to a critical memory pressure notification raised by `DispatchSource.makeMemoryPressureSource(eventMask: .critical)` in `MemoryPressureReporter`. On the event it walks every non-burner window and suspends each tab whose `lastSelectedAt` is older than an inactivity cutoff (default 10 minutes, remotely configurable), summing the WebContent process memory reclaimed for telemetry.
- `TabSuspensionExtension.canBeSuspended` is the eligibility gate: feature on; URL content only; http/https only; domain not in an exception list; not pinned; no active AI chat bound to the tab; not loading; not playing audio; not capturing microphone (`microphoneState`); not capturing camera (`cameraState`); not in PiP; not a PDF; and the page has not reported it cannot be suspended.
- The page veto comes from `TabSuspensionUserScript`, a message handler named `canBeSuspended` fed by DuckDuckGo's content-scope scripts (for example unsaved form state).
- Suspending turns a live `Tab` into an `UnloadedTab` holding `content`, `title`, `favicon`, `lastSelectedAt`, `interactionStateData` (the `WKWebView.interactionState` blob), history IDs and a snapshot identifier. `materialize()` rebuilds a full `Tab` and restores `interactionState`, which brings back the back/forward list and scroll position.
- `lastSuspensionState` records whether the user came back to the same URL, path, host or domain: telemetry to tune the cutoff.

**Lazy loading after restore** (`TabLazyLoader.swift`): after a session restore, up to 20 tabs (`maxNumberOfLazyLoadedTabs`), including up to 10 adjacent to the selected one, are preloaded in the background with at most 3 concurrent loads, and loading pauses while the user is actively navigating.

**Crash recovery** (`TabCrashRecoveryExtension.swift`): on `webContentProcessDidTerminate`, a single crash reloads automatically; a second crash within 5 s (`crashLoopInterval`) is a crash loop and shows an error page instead of reloading forever.

**Fire windows**: each Fire Window owns a `FireWindowSession` and a non-persistent `WKWebsiteDataStore`; an associated object on the data store lets downloads and other extensions find the session before the web view has a window. Fireproofed domains survive "burn" for the persistent store.

**Secure storage** (`SecureStorageCryptoProvider.swift`): AES-GCM (CryptoKit) for item encryption, PBKDF2-HMAC-SHA256 for password-derived keys, salts and keys held in the Keychain. Sync uses libsodium-style secret boxes with keys derived from the account recovery code (`Crypter.swift`).

**In-browser agent tools with consent** (`BrowserToolCatalog.swift`, `BrowserToolPageAccess.swift`): tools are registered in a stable order; browser "actions" are only enabled when the parent feature is on; a `requestAccess` capability is offered only together with an action tool; tools may only target "listed" tabs (http/https, never the AI chat itself, never internal pages, never `file:` URLs because those leak local paths); payload size limits are enforced; site permissions are stored per site with a prompt presenter.

### 8.3 Performance, sync, agents summary

- Memory: memory-pressure-driven suspension with a strict eligibility list, lazy restore, snapshot store cleanup service, per-interval memory reporting.
- Sync: proprietary E2E sync server; nothing to reuse server-side, the crypto shape is a good model.
- Agents: Duck.ai tools in-process; a test automation HTTP server (navigate, execute, getUrl, window handles, screenshot, clearWebsiteData, contentBlockerReady) with a per-connection request queue and a 1 MB request cap.

### 8.4 Adopt / avoid

| Adopt | Priority | Feasibility |
|---|---|---|
| `UnloadedTab`/`Tab` split with `interactionState` restore | P0 | macOS native (12+). Linux: WebKitGTK session state blob. Windows: keep our own nav list; restore current URL only (document this limitation) |
| Exact eligibility list for suspension (+ our own: agent-owned tab with a running task, recording in progress) | P0 | macOS: `microphoneState`/`cameraState` are public (macOS 12+); DuckDuckGo reads `isPlayingAudio` through its own WKWebView extension and there is no documented public property, so add a JS check (`!media.paused && !media.muted`) in our script world. Windows: `IsDocumentPlayingAudio`. Linux: `is-playing-audio` property |
| Page veto message (`canBeSuspended`) from our script world: unsaved inputs, active uploads, `beforeunload` handlers | P0 | JS in isolated world |
| Memory-pressure trigger + idle-time trigger + per-Space manual sleep | P0 | macOS `DispatchSource` memory pressure; Windows `CreateMemoryResourceNotification`; Linux PSI (`/proc/pressure/memory`) |
| Lazy restore limits (20 / 10 adjacent / 3 concurrent) | P0 | App logic |
| Crash-loop detection (5 s) | P0 | All three have a crash signal |
| Fire window / burner Space with fireproof list | P1 | `with_incognito` on all three |
| Agent tools may only target http(s) tabs, never internal pages or `file:` | P0 | Policy in our server |
| Tab snapshot store for sidebar hover previews and Space switcher | P1 | Snapshot APIs on all three; store as HEIC/WebP at low resolution |
| Avoid: remote "privacy config" kill switches tied to a company backend | | We are local-first; a signed static config file is enough |

## 9. BrowserOS (agent-first Chromium fork)

- Repo: https://github.com/browseros-ai/BrowserOS (14.8k stars). License AGPL-3.0: no code reuse. Engine: Chromium fork plus a Bun/TypeScript agent server and an MCP package.
- Positioning (README): "neo" connects to coding agents already on the machine (Claude Code, Codex, Cursor, OpenCode), lets them act in the user's signed-in sessions, gives each agent its own tab group, lets the user watch live or replay later, hands off to the user at login walls, and reads pages as short text instead of screenshots.

### 9.1 Implementation notes (ideas only)

- MCP tools in [`agent/packages/browser-mcp/src/tools/`](https://github.com/browseros-ai/BrowserOS/tree/main/agent/packages/browser-mcp/src/tools): `tabs`, `tab-groups`, `windows`, `navigate`, `snapshot`, `act`, `diff`, `read`, `grep`, `evaluate`, `screenshot`, `pdf`, `download`, `upload`, `wait`, `history`, `run`.
- `snapshot`: indented accessibility tree, each actionable element gets `[ref=eN]`, iframes stitched inline, refs invalidated on navigation.
- `act`: one flat tool (no nested `anyOf`, because some model providers reject nested JSON Schema unions) with `kind` in `click, click_at, type, type_at, fill, press, hover, hover_at, focus, check, uncheck, select, scroll, drag, drag_at`; returns a diff of what changed; its description tells the model never to type credentials into a page the agent navigated to itself.
- `diff`: what changed since the last snapshot, a cheap observation after an action.
- `trust-boundary.ts`: page-derived text is wrapped in `[UNTRUSTED_PAGE_CONTENT nonce=<random> origin=<url>] ... [END_UNTRUSTED_PAGE_CONTENT nonce=<random>]` so a hostile page cannot forge the closing marker.
- `token-estimate.ts`, `output-file.ts`: large outputs go to files with a token estimate instead of flooding context.
- Integrations screen auto-discovers agent harnesses on disk and writes MCP config for them (`agent/apps/app/screens/connect-mcp/`, `screens/mcp-settings/`).

### 9.2 Adopt / avoid

| Adopt (re-implement) | Priority | Feasibility |
|---|---|---|
| Tool set shape: snapshot / act / diff / read / grep / tabs / wait / screenshot / upload / download | P0 | Our server over injected JS |
| One flat `act` schema | P0 | Schema design |
| Nonce-fenced untrusted content | P0 | Trivial |
| Each agent gets its own tab group (we: its own folder inside the Space, or a dedicated agent Space sharing the data store) | P0 | App state |
| Hand-off: agent pauses, notifies, user completes login/captcha, agent resumes | P0 | Notification + "resume" command |
| Auto-connect to installed agent harnesses (write MCP config / skills) | P1 | Detect `~/.claude`, `~/.codex`, Cursor config; always ask before writing |
| Replay of sessions | P1 | See recording plan in section 18 |
| Avoid: AGPL code, Chromium fork | | |

## 10. Brave (and adblock-rust)

- `brave-core` https://github.com/brave/brave-core, MPL-2.0, Chromium. `adblock-rust` https://github.com/brave/adblock-rust, MPL-2.0.
- Features: Shields (ads/trackers/fingerprinting/cookies per site) in [`components/brave_shields/core/browser`](https://github.com/brave/brave-core/tree/master/components/brave_shields/core/browser), vertical tabs ([`browser/ui/views/tabs/vertical_tab_utils.cc`](https://github.com/brave/brave-core/blob/master/browser/ui/views/tabs/vertical_tab_utils.cc)), split view ([`browser/ui/views/split_view/`](https://github.com/brave/brave-core/tree/master/browser/ui/views/split_view)), sidebar with web panels ([`browser/ui/sidebar`](https://github.com/brave/brave-core/tree/master/browser/ui/sidebar)), Leo AI chat with tools ([`components/ai_chat/core/browser/tools`](https://github.com/brave/brave-core/tree/master/components/ai_chat/core/browser/tools), [`browser/ai_chat/tools`](https://github.com/brave/brave-core/tree/master/browser/ai_chat/tools)), Playlist ([`components/playlist`](https://github.com/brave/brave-core/tree/master/components/playlist)), Tor windows ([`components/tor`](https://github.com/brave/brave-core/tree/master/components/tor)), Brave Sync with a sync chain code ([`components/brave_sync`](https://github.com/brave/brave-core/tree/master/components/brave_sync)), Wallet, VPN, News.
- Brave iOS (WKWebView) lives in `ios/brave-ios` and uses WKContentRuleList lists plus adblock-rust for cosmetic filtering: [`ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/ContentBlockerManager.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/ContentBlockerManager.swift), [`ios/brave-ios/Sources/Brave/WebFilters/AdBlock/AdblockService+Extensions.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/AdBlock/AdblockService+Extensions.swift).
- `adblock-rust` has a `content-blocking` cargo feature ([`src/content_blocking.rs`](https://github.com/brave/adblock-rust/blob/master/src/content_blocking.rs)) that converts ABP/uBO network filters into Safari content-blocker JSON. Cosmetic filters come from [`src/cosmetic_filter_cache.rs`](https://github.com/brave/adblock-rust/blob/master/src/cosmetic_filter_cache.rs), which returns hide selectors and scriptlets per URL; the engine serializes to flatbuffers for fast load.

Adopt:
- P1: adblock-rust as our filter engine. macOS and Linux: compile to rule-list JSON once per list update, store compiled lists (`WKContentRuleListStore` / `WebKitUserContentFilterStore` both cache compiled bytecode on disk), attach per webview. Cosmetic: an isolated-world script asks the Rust side for selectors for the current URL and injects a stylesheet. Windows: use `AddWebResourceRequestedFilter` and call `Engine::check_network_request` in Rust, or let users install uBlock Origin Lite through WebView2 extensions. Dependency use is fine under MPL-2.0.
- P2: sync chain code UX (QR / word list) if we ever add our own sync.
- Avoid: crypto wallet, news, rewards. Out of scope.

## 11. Firefox and Chromium baselines

**Firefox TabUnloader** ([`browser/components/tabbrowser/TabUnloader.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs)), used by Zen and Floorp:
- Criteria weights: `isNonDiscardable` never, `isLoading` 8, `usingPictureInPicture` never, `playingMedia` never, `usingWebRTC` never, `isPinned` 2, `isPrivate` never.
- Order: sort by weight, then by last access; with more than a handful of tabs, re-weight by how many tabs share a content process and by approximate memory per process, so unloading frees a whole process when possible.
- Trigger: low-memory notifications from `@mozilla.org/xpcom/memory-watcher;1`.
- Lesson for us: on WebKit, one WebContent process can host several same-site webviews in some configurations, so "unload all tabs of a process" frees more memory than unloading one tab. Track PIDs per webview where the platform exposes them.

**Chromium** (BSD-3) Memory Saver discards background tabs and keeps a placeholder; tab groups, side panel, Reading List. Nothing to copy beyond the concepts already listed.

**Firefox iOS** (MPL-2.0, WKWebView): per-tab session blobs in separate files written with `.atomicWrite`, plus cleanup of files for closed tabs ([`BrowserKit/Sources/TabDataStore/TabSessionStore.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/TabDataStore/TabSessionStore.swift), [`TabDataStore.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/TabDataStore/TabDataStore.swift)). Adopt P0: store each tab's `interactionState` blob in its own file (`tabs/<uuid>.state`) instead of inside the big session JSON, so session writes stay small and a corrupt blob only loses one tab's history.

## 12. Helium

- https://github.com/imputnet/helium, GPL-3.0, Chromium (ungoogled-chromium based). Ideas only.
- Notable: uBlock Origin (MV2, its own fork with CNAME uncloaking) preinstalled, native `!bangs` in the omnibox, no telemetry, self-hostable "services" repo for extension proxy, bangs, filter lists, updates and crash reports ([`imputnet/helium-services`](https://github.com/imputnet/helium-services)).
- Adopt P1: the principle that every network service the browser calls is documented and self-hostable (update feed, filter lists). Our filter lists and update manifests should be static files on a CDN, overridable in settings.

## 13. Keyboard-first and WebKitGTK browsers

**qutebrowser** (GPL-3.0, QtWebEngine), https://github.com/qutebrowser/qutebrowser:
- Command mode `:` for everything ([`qutebrowser/browser/commands.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/browser/commands.py)), modal input ([`qutebrowser/keyinput/modeman.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/keyinput/modeman.py)), link hints ([`qutebrowser/browser/hints.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/browser/hints.py)), named sessions as YAML ([`qutebrowser/misc/sessions.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/misc/sessions.py)), Greasemonkey userscripts ([`greasemonkey.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/browser/greasemonkey.py)), Brave adblock via python-adblock ([`components/braveadblock.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/components/braveadblock.py)).
- Single-instance IPC: running `qutebrowser :open foo` from a shell sends the command over a local socket to the running instance ([`qutebrowser/misc/ipc.py`](https://github.com/qutebrowser/qutebrowser/blob/main/qutebrowser/misc/ipc.py)). This is precisely our CLI model.
- Userscripts receive environment variables (`QUTE_URL`, `QUTE_HTML`, `QUTE_TEXT`) and write commands to a FIFO. A simple, scriptable contract.
- Adopt: P0 CLI-to-running-instance over a Unix socket / named pipe; P1 keyboard link hints (useful for users and as a visual "agent is about to click e12" overlay); P2 named sessions export.

**Nyxt** (BSD-3-Clause, WebKitGTK and Electron renderers), https://github.com/atlas-engineer/nyxt:
- Prompt buffer: one fuzzy, multi-source, multi-select prompt for every command ([`source/prompt-buffer.lisp`](https://github.com/atlas-engineer/nyxt/blob/master/source/prompt-buffer.lisp)); modes toggled per buffer (`source/mode/blocker.lisp`, `no-image.lisp`, `reading-line.lisp`, `password.lisp`, `autofill.lisp`, `hint.lisp`, `bookmarklets.lisp`); global history as a tree that keeps branches instead of discarding forward history ([`source/history.lisp`](https://github.com/atlas-engineer/nyxt/blob/master/source/history.lisp)); renderer abstraction ([`source/renderer/gtk.lisp`](https://github.com/atlas-engineer/nyxt/blob/master/source/renderer/gtk.lisp)).
- Adopt: P1 multi-select in the command bar ("close these 5 tabs", "move to Space"); P2 history tree (agents benefit from "what did I visit before this branch").

**GNOME Web / Epiphany** (GPL-3.0, WebKitGTK), https://gitlab.gnome.org/GNOME/epiphany (GitHub mirror `GNOME/epiphany`):
- Best reference for idiomatic WebKitGTK usage: web apps as separate profiles ([`lib/ephy-web-app-utils.c`](https://github.com/GNOME/epiphany/blob/main/lib/ephy-web-app-utils.c)), content filters through `WebKitUserContentFilterStore` ([`embed/ephy-filters-manager.c`](https://github.com/GNOME/epiphany/blob/main/embed/ephy-filters-manager.c)), reader mode handler ([`embed/ephy-reader-handler.c`](https://github.com/GNOME/epiphany/blob/main/embed/ephy-reader-handler.c)), Firefox Sync client and password manager ([`lib/sync/ephy-sync-service.c`](https://github.com/GNOME/epiphany/blob/main/lib/sync/ephy-sync-service.c), [`lib/sync/ephy-password-manager.c`](https://github.com/GNOME/epiphany/blob/main/lib/sync/ephy-password-manager.c)), and a partial WebExtensions implementation ([`src/webextension/ephy-web-extension-manager.c`](https://github.com/GNOME/epiphany/blob/main/src/webextension/ephy-web-extension-manager.c)).
- Adopt (ideas): P1 reading Epiphany's filter manager before writing our Linux content-blocker integration; P2 "web app" install mode per site.

**Vieb** (GPL-3.0, Electron), https://github.com/Jelmerro/Vieb: Vim-like Electron browser with containers per tab ("container names" with auto-routing rules). Ideas only; confirms per-tab container + routing is a known pattern.

## 14. New engines and Rust shells

- **Ladybird** (BSD-2-Clause, https://github.com/LadybirdBrowser/ladybird): own engine, process per tab, WebDriver support. Not usable as a system webview; watch for a future embedding API.
- **Servo** (MPL-2.0, https://github.com/servo/servo): embeddable Rust engine (`libservo`). A possible far-future engine backend behind the same tab abstraction; not production-ready for general browsing.
- **Verso** (Apache-2.0, archived October 2025, https://github.com/versotile-org/verso): a Rust browser shell on Servo. Its archive is a warning that building a browser around an immature engine stalls. Supports our decision to use system webviews.
- **Lightpanda** (AGPL-3.0, https://github.com/lightpanda-io/browser): headless engine for agents (Zig). Ideas only; shows demand for cheap headless instances, which we meet with hidden webviews that reuse the user's data store.

## 15. Agent tooling projects (not browsers, but they define the agent contract)

**Vercel `agent-browser`** (Apache-2.0, Rust, https://github.com/vercel-labs/agent-browser): the closest match to our CLI.
- Architecture: CLI sends each command to a per-session background daemon; daemon idles out after one hour; skills are shipped inside the binary and versioned with it (`agent-browser skills get core`), with a thin installed stub that tells the agent to load them ([`cli/src/skills.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/skills.rs)); `agent-browser mcp` runs an MCP server over stdio.
- Snapshot without CDP: the WebDriver backend walks each frame's DOM with an injected script and emits the same Chrome-style snapshot with refs ([`cli/src/native/dom_walk.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/dom_walk.rs), [`cli/src/native/webdriver/snapshot.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/webdriver/snapshot.rs), [`cli/src/native/snapshot.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/snapshot.rs)). It handles iframes, open shadow roots, and forms whose named elements shadow DOM properties. This code is the best starting point for our WKWebView/WebKitGTK snapshot and is license-compatible.
- Security ([docs](https://agent-browser.dev/security), [`cli/src/native/auth.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/auth.rs), [`cli/src/native/policy.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/policy.rs)):
  - Auth vault: `auth save <name> --url --username --password-stdin`; AES-256-GCM files under `~/.agent-browser/auth/`, key from env or an auto-generated key file with restricted permissions; `auth login <name>` fills and submits after checking the page origin matches; credentials never cross the daemon IPC; the model only knows the profile name.
  - Domain allowlist that blocks navigations, subresources, WebSocket, EventSource and `sendBeacon` to other domains; an empty allowlist is an error.
  - Action policy JSON with `default` allow/deny and categories (`navigate`, `click`, `fill`, `eval`, `download`, `upload`, `snapshot`, `scroll`, `wait`, `read`, `get`, `interact`, `network`, `state`).
  - Confirm/deny: risky categories return `confirmation_required` with an ID; `agent-browser confirm <id>` or `deny <id>`; pending confirmations expire after 60 s; non-TTY auto-denies.
  - Content boundaries with per-process nonce and origin; JSON mode carries a `_boundary` object.
- Recording: screencast frames piped to ffmpeg (default 30 fps, webm via libvpx or mp4 via libx264) with an injected cursor overlay ([`cli/src/native/recording.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/recording.rs), [`cli/src/native/recording-cursor.js`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/recording-cursor.js)); flow recorder ([`cli/src/native/flow/recorder.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/flow/recorder.rs)); live stream dashboard; WebMCP support ([`cli/src/native/webmcp.rs`](https://github.com/vercel-labs/agent-browser/blob/main/cli/src/native/webmcp.rs)).
- Adopt: P0 the whole security model, the skills-in-binary pattern, the snapshot walker (reuse with attribution), command naming (`open`, `snapshot -i`, `click @e1`, `fill`, `get url`). Consider being a backend `--engine` for agent-browser later (P2) so users of that CLI can drive our browser.

**Playwright MCP** (Apache-2.0, https://github.com/microsoft/playwright-mcp) and **Chrome DevTools MCP** (https://github.com/ChromeDevTools/chrome-devtools-mcp): reference tool naming and accessibility-snapshot-first design. **Nanobrowser** (Apache-2.0, https://github.com/nanobrowser/nanobrowser): multi-agent planner/navigator inside an extension; shows the planner/executor split.

**Sidekick**: proprietary Chromium browser with workspaces and app sidebar; reported discontinued, with its domain redirecting to Perplexity Comet as of mid 2026 ([superchargebrowser write-up](https://www.superchargebrowser.com/library/sidekick-browser-shutdown-chrome-alternative/), sources conflict on dates). No source to study. Lesson: a Chromium fork with a SaaS business on top is fragile.

**Arc** (closed, reference only): the features we target (Spaces with profiles, Today/pinned split, auto-archive of unpinned tabs after 12h/24h/7d/30d, Peek, Little Arc, Boosts, command bar, split view) are not open source. Notably, no open-source browser in this survey implements time-based auto-archive. We design it ourselves (section 16.3).

## 16. Cross-cutting design recommendations

### 16.1 Tab lifecycle state machine (P0)

Combine DuckDuckGo, Firefox and Floorp:

```
Archived  <-  Closed (in undo stack)  <-  Asleep  <->  Live(Background)  <->  Live(Foreground)
                                            ^                 ^
                                            |                 +-- agent-owned tabs never auto-sleep while a task runs
                                            +-- restored tabs start Asleep; lazy loader wakes up to 20 (10 adjacent), 3 at a time
```

- Record per tab: `uuid`, `space_id`, `folder_id`, `kind` (pinned / essential / today / agent), `pinned_url`, `current_url`, `title`, `favicon_ref`, `last_selected_at`, `snapshot_ref`, `state_blob_ref` (file), `owner` (user or agent id).
- Sleep triggers: memory pressure (critical), idle time (default 10 to 30 min for today tabs, configurable per Space), manual (tab, folder, Space), Space switch with "sleep others" option (Zen `unloadAllOtherWorkspaces`).
- Never sleep: playing media, mic/camera, PiP, loading, page veto (unsaved input, `beforeunload`), agent task running, recording in progress, user-excluded patterns (Floorp `excludePatterns`).
- One sleep per check interval when driven by a memory threshold (Floorp), batch when driven by OS pressure (DuckDuckGo).
- Restore: macOS `interactionState`; Linux WebKitGTK session state; Windows current URL plus our own back stack metadata.

### 16.2 Spaces and isolation (P0)

- Space = `{id, name, icon, theme, data_store_id, routing_rules, sleep_policy, archive_policy}`.
- `data_store_id`: 16-byte UUID. macOS `with_data_store_identifier` (requires macOS 14; below that fall back to one shared store and show a warning), Windows `with_profile_name(space_id)`, Linux `WebContext::new(Some(spaces/<id>/))`.
- Optional "share profile with Space X" (Zen's default, our option).
- Agent work happens in the same data store as the target Space, so agents reuse the user's sessions (Zen's container fetch idea, BrowserOS's "signed in as you").
- Ephemeral Space or agent sandbox uses `with_incognito` (DuckDuckGo Fire Window), with a fireproof list for sites to keep.
- Space Lock with OS auth (Zen) is also the gate for vault use by agents.

### 16.3 Pinned, today, folders and auto-archive (P0)

- Pinned: Zen semantics, including the Cmd+W behavior enum and reset-to-pinned-URL.
- Today (unpinned) tabs: auto-archive after the Space's `archive_after` (12h / 24h / 7d / 30d / never) measured from `last_selected_at`; skip tabs that are playing media, agent-owned with a running task, or in a split with a pinned tab. Archived tabs keep URL, title, favicon, snapshot thumbnail, and the state blob for 30 days, then the blob is deleted and only the record stays (searchable in the command bar). Floorp's workspace archive shows the restore UX.
- Folders: nested; live folders later (P2).

### 16.4 Overlays: command bar, peek, Space switcher (P0)

- Our chrome UI (sidebar, command bar) is one long-lived webview served from a custom protocol, kept small.
- Command bar and peek: a separate transparent overlay webview z-ordered above the page (spike per platform), with Min's placeholder fallback when z-order fails (for example WebView2 windowed hosting quirks).
- Peek: Zen's click hook in an isolated world plus a child webview using the same data store; on Linux consider `with_related_view` so the peek shares the parent's web process.
- Command bar ranking: Zen's decaying learner; sources for actions, tabs (all Spaces), archived tabs, history full text (Min), bookmarks, bangs.

### 16.5 Agent architecture (P0)

- Transport: CLI talks to the running browser over a Unix domain socket (macOS/Linux) or named pipe (Windows) with a token file (`0600`, Floorp), same contract as qutebrowser's IPC. Optional loopback HTTP for tools that need it, off by default.
- MCP: `ourbrowser mcp` stdio server that proxies to the socket; skills shipped in the binary (agent-browser).
- Tools: BrowserOS/agent-browser surface: `tabs`, `open`, `snapshot` (refs), `act` (flat schema), `diff`, `read` (readability text), `grep`, `wait` (load, selector, network idle), `screenshot`, `upload`, `download`, `cookies` (read-only by default), `eval` (policy-gated), `record`.
- Implementation without CDP: an isolated script world (`WKContentWorld`, `WebKitScriptWorld`, CDP isolated world on WebView2) hosting the DOM walker (port of agent-browser `dom_walk.rs` JS), ref map, highlight overlay (Floorp), and diff.
- Input: start with DOM-level actions (focus + set value + dispatch `input`/`change`, `element.click()`), and add trusted input per platform where sites need it: WebView2 CDP `Input.*` (native), macOS synthesized NSEvents into the WKWebView (spike), Linux synthesized GDK events or WebKitWebDriver automation sessions (spike).
- Parallelism: each agent gets its own folder (tab group) inside the Space; background agent tabs live in an offscreen host window so they are not throttled (`inactiveSchedulingPolicy = none` on macOS 14+; spike on other platforms); cap concurrent live agent tabs per Space; everything else sleeps.
- Safety: nonce-fenced page content; per-Space domain allowlist and action policy; confirm/deny for risky categories with expiry; agent tools never target internal pages or `file:` URLs (DuckDuckGo); visible "agent is controlling this tab" banner and highlights (Floorp).
- Hand-off: when the agent hits a login, captcha or 2FA, it calls `handoff`, we notify and focus the tab, the user finishes, the agent resumes (BrowserOS).

### 16.6 Vault and sign-in (P0)

- Store: OS keychain for the master key (macOS Keychain via `security-framework`, Windows Credential Manager / DPAPI, Linux Secret Service via the `keyring` crate), items encrypted with AES-256-GCM in a local file (DuckDuckGo SecureStorage, agent-browser vault).
- Agent contract: the model references `login <profile>`; the browser checks origin (eTLD+1 of the saved URL equals the tab origin), fills in the isolated world, never returns secrets to the agent (agent-browser).
- Gate: OS user presence (Touch ID / Windows Hello) per session or per use for sensitive profiles (Zen Space Lock primitive).
- Import: Bitwarden / 1Password CLI adapters (Min), browser password import later (DuckDuckGo `DataImport` shows the formats).
- TOTP: store seeds in the vault and generate codes for `login` (P1).

### 16.7 Recording demos (P1)

- Foreground window: ScreenCaptureKit window capture on macOS, Windows Graphics Capture on Windows, PipeWire portal on Linux.
- Background or agent tabs: snapshot loop (`takeSnapshot` / `CapturePreview` / `get_snapshot`) at 10 to 30 fps into ffmpeg or VideoToolbox, with an injected cursor overlay (agent-browser `recording-cursor.js`, Apache-2.0) and action captions from our tool log.
- Lightweight replay: record DOM mutations with rrweb (MIT) plus our tool-call log; replay inside our own viewer page. Much smaller than video and searchable.

### 16.8 Backups and cloud folders (P0 for local, P1 for cloud)

- Session file: JSON (or CBOR) compressed with lz4 or zstd, atomic write via temp file + rename, written only when changed (Min), plus per-tab state blobs as separate files (Firefox iOS).
- Rolling backups (Zen): keep N (20), at most one per span (3h), plus `clean` copy on clean exit, plus ordered recovery on startup.
- Backup kinds (Floorp): `auto`, `manual`, `pre-restore`; retention that never deletes the file just written or fresh pre-restore files; cleanup of orphaned temp files.
- Cloud folder target (iCloud Drive, Dropbox, OneDrive, Google Drive): write sealed snapshot bundles (`<device-id>/<timestamp>.bundle`), never live databases (SQLite in iCloud Drive corrupts under concurrent sync); include a manifest with app version and schema version; restore always makes a `pre-restore` backup first. Encrypt bundles with a key in the OS keychain, optionally exportable as a recovery phrase.
- Future sync (P2): Floorp's record rules (one record per Space and per tab, UUIDs never reused, tombstones, per-Space opt-in) over a CRDT (`yrs` or `automerge`, both MIT) stored as files in the same cloud folder.

### 16.9 Content blocking (P1)

- adblock-rust (`content-blocking` feature) to rule-list JSON for WebKit platforms; in-process matching on WebView2.
- Cosmetic filtering via isolated-world stylesheet.
- Per-site three-level strength (Vivaldi 8.3), tracking-param stripping (Min table), "copy clean link" command.

## 17. Consolidated adoption backlog

Legend for feasibility: N = native API available, W = workaround needed, S = spike needed before committing, X = not feasible.

| Feature | Source of idea | Priority | macOS | Windows | Linux |
|---|---|---|---|---|---|
| Logical tab vs live webview split | DuckDuckGo, Firefox iOS | P0 | N | N | N |
| Sleep with history restore | DuckDuckGo | P0 | N (`interactionState`) | W (URL only) | N (session state) |
| Sleep eligibility + page veto | DuckDuckGo, Firefox, Floorp | P0 | N/W | N | N/W |
| Memory pressure + idle + manual sleep triggers | DuckDuckGo, Floorp, Zen | P0 | N | N | N (PSI) |
| Lazy restore (20/10/3) | DuckDuckGo | P0 | N | N | N |
| Crash-loop detection | DuckDuckGo | P0 | N | N | N |
| Spaces with isolated data stores | wry, Zen, Floorp | P0 | N (14+) | N | N |
| Pinned with reset + Cmd+W enum | Zen | P0 | N | N | N |
| Essentials per Space | Zen | P0 | N | N | N |
| Folders | Zen | P0 | N | N | N |
| Today tabs auto-archive | Arc (closed), Floorp archive UX | P0 | N | N | N |
| Command bar + decaying learner | Zen, Min, Nyxt | P0 | N | N | N |
| Peek / glance | Zen | P0 | S (overlay z-order) | S | S |
| Overlay placeholder fallback | Min | P0 | N | N | N |
| Session file, atomic writes, rolling backups, ordered recovery | Zen, Min, Floorp | P0 | N | N | N |
| CLI over local socket + token file | qutebrowser, Floorp | P0 | N | N | N |
| MCP server + skills in binary | agent-browser, BrowserOS | P0 | N | N | N |
| Snapshot/act/diff tools via injected DOM walker | agent-browser, BrowserOS, Floorp | P0 | N | N | N |
| Trusted input for agents | Playwright concept | P1 | S | N (CDP) | S |
| Background agent tabs not throttled | DuckDuckGo notes, wry | P0 | N (14+) | S | S |
| Agent highlight overlay + control banner | Floorp | P0 | N | N | N |
| Untrusted content fences, allowlist, action policy, confirm/deny | BrowserOS, agent-browser | P0 | N | N | N |
| Agent hand-off at login walls | BrowserOS | P0 | N | N | N |
| Vault with origin-checked fill, keychain key, user presence | agent-browser, DuckDuckGo, Min, Zen | P0 | N | N | W |
| Split view tree | Zen | P1 | N | N | N |
| Space Routing / Workspace Rules | Zen, Vivaldi | P1 | N | N | N |
| Window sync with webview reparent | Zen | P1 | N | N | S |
| Little window for external links | Zen | P1 | N | N | N |
| Space Lock | Zen | P1 | N | N | W |
| Web panels (container, mobile UA, floating) | Floorp, Vivaldi, Brave | P1 | N | N | N |
| Content blocking via adblock-rust | Brave, DuckDuckGo, Epiphany | P1 | N | W | N |
| Reader mode + decision memory | Min | P1 | N | N | N |
| Full-text history search | Min | P1 | N | N | N |
| Bitwarden/1Password CLI adapters | Min | P1 | N | N | N |
| Command chains / macros | Vivaldi | P1 | N | N | N |
| Recording (window capture + snapshot loop + rrweb replay) | agent-browser, BrowserOS | P1 | N | N | W |
| Tab hover previews from snapshot store | DuckDuckGo, Zen 1.27 | P1 | N | N | N |
| Cloud-folder backups (sealed bundles) | Floorp rules | P1 | N | N | N |
| Fire/burner Space with fireproof list | DuckDuckGo | P1 | N | N | N |
| Boosts (per-site CSS/JS, Zap) | Zen | P2 | N | N | N |
| Live folders | Zen | P2 | N | N | N |
| Compact mode with outside-window hover tolerance | Zen | P2 | W | W | W |
| Tab stacks | Floorp, Vivaldi | P2 | N | N | N |
| Mouse gestures | Floorp, Vivaldi | P2 | W | W | W |
| Web extensions | Orion idea, WebView2 | P2 | N (15.4+) | N | X |
| Sync via CRDT files | Floorp, Zen rules | P2 | N | N | N |
| WebMCP (site-exposed tools) | agent-browser | P2 | N | N | N |
| History tree | Nyxt | P2 | N | N | N |

## 18. What to avoid (consolidated)

1. Forking an engine. Zen, Floorp, Brave, Vivaldi, Helium and BrowserOS all carry large rebase costs every engine release (Zen ships a new Firefox base most months). System webviews are our core advantage; do not undermine it with "just one patch".
2. Relying on CDP or private WebKit automation APIs. WKWebView has no CDP; `_WKAutomationSession` and similar are private and can break or block distribution. Everything agent-related must work through injected scripts first.
3. Copying GPL/AGPL code (BrowserOS, Helium, qutebrowser, Epiphany, Vieb, Lightpanda). Read for ideas only.
4. Spaces that share cookies by default (Zen default). Our Spaces isolate by default.
5. Live databases in cloud-synced folders. Write sealed, versioned bundles instead.
6. A JS request matcher in the network path (Min). Use compiled rule lists or Rust matching.
7. Built-in mail, calendar, feeds, wallets, news (Vivaldi, Brave). Out of scope and memory-hungry.
8. Remote kill switches and telemetry pixels as a core dependency (DuckDuckGo). Keep config local and optional.
9. Unloading tabs one-by-one without process awareness (Firefox's process reweighting shows why).
10. Electron or any bundled Chromium for "just the UI".

## 19. Open questions and spikes

1. Overlay webview z-order above page webviews on WebView2 (windowed vs visual hosting) and WebKitGTK (GtkOverlay with two WebViews): does input routing and transparency work? Fallback is Min's placeholder.
2. Background agent tabs: on Windows and Linux, does an offscreen but "visible" host window avoid throttling, and does `CapturePreview` / `get_snapshot` work there?
3. Trusted input on WKWebView via synthesized NSEvents: which interactions work (click, type, drag, file drop) while the window is not key?
4. WebView2 back/forward restore: is there any acceptable way to rebuild history (for example replaying `history.pushState` for same-origin SPAs), or do we accept URL-only restore?
5. Process accounting: getting WebContent PIDs per WKWebView without private API (`_webProcessIdentifier` is private) for memory-aware sleeping. Fallback: total process tree RSS plus "oldest first".
6. macOS 13 support: without `WKWebsiteDataStore(forIdentifier:)`, do we refuse to create isolated Spaces, or require macOS 14+? Recommendation: require macOS 14+.

## 20. Sources

Primary source repositories (read on 2026-12-24):
- Zen Browser: https://github.com/zen-browser/desktop (commit `601f117baf30`), tab unloader replacement commit https://github.com/zen-browser/desktop/commit/ebfc885745
- Floorp: https://github.com/Floorp-Projects/Floorp (commit `913b83780747`)
- Min: https://github.com/minbrowser/min (commit `6a5db58a4dac`)
- wry: https://github.com/tauri-apps/wry (commit `135609ef42ea`)
- DuckDuckGo apple-browsers: https://github.com/duckduckgo/apple-browsers
- BrowserOS: https://github.com/browseros-ai/BrowserOS
- Brave core: https://github.com/brave/brave-core, adblock-rust: https://github.com/brave/adblock-rust
- Firefox TabUnloader: https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs
- Firefox iOS: https://github.com/mozilla-mobile/firefox-ios
- Helium: https://github.com/imputnet/helium
- qutebrowser: https://github.com/qutebrowser/qutebrowser
- Nyxt: https://github.com/atlas-engineer/nyxt
- Epiphany mirror: https://github.com/GNOME/epiphany
- Vieb: https://github.com/Jelmerro/Vieb
- Ladybird: https://github.com/LadybirdBrowser/ladybird, Servo: https://github.com/servo/servo, Verso: https://github.com/versotile-org/verso, Lightpanda: https://github.com/lightpanda-io/browser
- Vercel agent-browser: https://github.com/vercel-labs/agent-browser and https://agent-browser.dev/security
- Playwright MCP: https://github.com/microsoft/playwright-mcp, Chrome DevTools MCP: https://github.com/ChromeDevTools/chrome-devtools-mcp, Nanobrowser: https://github.com/nanobrowser/nanobrowser

Product pages and news:
- [Vivaldi desktop release notes](https://vivaldi.com/blog/desktop/releases)
- [Vivaldi Workspaces help](https://help.vivaldi.com/desktop/tabs/workspaces/)
- [Why Vivaldi is not open source](https://vivaldi.com/blog/technology/why-isnt-vivaldi-browser-open-source/), [Vivaldi source tarballs](https://vivaldi.com/source/)
- [Neowin: Vivaldi improved tab tiling](https://www.neowin.net/news/vivaldi-gets-improved-tab-tiling-smarter-pinned-tabs-and-more/)
- [MacRumors: Vivaldi 7.9 auto-hide UI](https://macrumors.com/2026/03/19/vivaldi-7-9-desktop-auto-hide-ui-browsing)
- [PPC Land: Vivaldi 8.3 blocker levels](https://ppc.land/vivaldi-8-3-blocks-ads-and-trackers-at-three-strengths-set-site-by-site/)
- [PPC Land: Vivaldi 7.8 tab tiling](https://ppc.land/vivaldi-7-8-ships-advanced-tab-tiling-while-major-browsers-chase-ai/)
- [Thurrott: Vivaldi 8.2 PWA](https://www.thurrott.com/cloud/web-browsers/341094/vivaldi-8-2-for-desktop-adds-pwa-address-bar-improvements)
- [AlternativeTo: Zen live folders](https://alternativeto.net/news/2026/3/zen-web-browser-introduces-live-folders-firefox-148-core-linux-performance-boost-and-more)
- [Zen releases](https://github.com/zen-browser/desktop/releases)
- [LinuxCompatible: Zen 1.22b cross-device sync](https://www.linuxcompatible.org/story/zen-browser-122b-ships-crossdevice-workspace-sync-squircle-ui-and-firefox-155-security-patches/)
- [LinuxCompatible: Zen 1.24b shareable boosts](https://www.linuxcompatible.org/story/zen-browser-124b-adds-arc-migration-shareable-boosts-and-firefox-159/)
- [LinuxCompatible: Zen 1.27b hover previews](https://www.linuxcompatible.org/story/zen-browser-127b-released-arcstyle-hover-previews-and-critical-security-fix/)
- [Sidekick shutdown write-up](https://www.superchargebrowser.com/library/sidekick-browser-shutdown-chrome-alternative/), [WhatIsMyBrowser: Sidekick](https://www.whatismybrowser.com/guides/big-list-of-all-web-browsers/view/sidekick)
