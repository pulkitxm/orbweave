# Arc Browser UI/UX Feature Inventory, with Feasibility on wry 0.58.2 / tao 0.38

Most of what made Arc feel like Arc can be built on a system webview. Spaces, pinned tabs, the command bar, Split View, Peek, Little Arc, Boosts, auto-archive and Air Traffic Control are mostly UI and state work. The hard limits are platform ones:

- **Space isolation on macOS** needs macOS 14 or later (`with_data_store_identifier`).
- **Chrome extensions** are partial on Windows (WebView2) and unavailable or different elsewhere.
- **Tab thumbnails, find-in-page, download progress and crash events** need small per-OS native code, because wry does not expose them.

Arc itself was put into maintenance mode in May 2025, when The Browser Company moved to Dia. Atlassian agreed to buy the company in September 2025 for $610M. So Arc's behavior is a fixed target now.

Keyboard shortcuts below are the macOS defaults (on Windows, Ctrl replaces Cmd). The official shortcuts page at resources.arc.net returned 403 to my fetch, so most shortcuts come from a third-party list (Hongkiat) and are marked where my confidence is lower.

**Confidence legend:** [H] means an official Arc help or release note confirmed it, or the wry/tao source code confirmed it. [M] means several third-party sources agree. [L] means one source or my recollection, so verify it.

**Feasibility scale for wry/tao:**
- **easy:** pure UI and state work on top of the existing wry/tao API.
- **medium:** needs some per-OS native code through wry's ext traits (`WebViewExtMacOS::webview()`, `WebViewExtWindows::webview()`, `WebViewExtUnix::webview()`) or a well-known crate.
- **hard:** a large per-platform effort, or uneven results across platforms.
- **infeasible:** not possible on at least one webview, or needs a server or engine we do not have.

**Priority scale:** P0 is needed for the MVP, P1 comes soon after, P2 is nice to have.

---

## 1. wry/tao capabilities this rating relies on

I checked these against the source in the cargo registry: `wry-0.58.2/src/lib.rs` and `tao-0.38.0/src/`.

| Capability | wry/tao API | Notes |
|---|---|---|
| Many webviews in one window (sidebar, content, overlays, splits) | `WebViewBuilder::build_as_child`, `set_bounds`, `set_visible`, `focus` | Underpins splits, Peek and overlays. Overlays stacking above content is the main layout risk (see section 5). |
| Isolated storage per Space | macOS: `WebViewBuilderExtDarwin::with_data_store_identifier([u8;16])`, **macOS 14 or later only**. Windows: `WebViewBuilderExtWindows::with_profile_name` (isolated cookies, storage, IndexedDB and cache in one shared environment). Linux: `WebContext::new(Some(dir))` per Space | On macOS below 14, the only isolated option is `with_incognito` (a non-persistent store). `WebViewExtDarwin::fetch_data_store_identifiers` and `remove_data_store` let us list and delete a Space's store. |
| Private window | `with_incognito(true)` | |
| Navigation and title tracking | `with_navigation_handler`, `with_on_page_load_handler`, `with_document_title_changed_handler`, `url()` | SPA `pushState` changes do not fire the navigation handler. An injected script that hooks `history.pushState` and posts over IPC covers that. |
| Script injection (Boosts, agent hooks) | `with_initialization_script`, `with_initialization_script_for_main_only`, `evaluate_script_with_callback`, `with_ipc_handler` | |
| New-window and popup control | `with_new_window_req_handler`, returning a `NewWindowResponse` (Allow, Create with a related webview, or deny) | Lets us turn `window.open` calls into sidebar tabs or a Peek. |
| Downloads | `with_download_started_handler` (can set the path or deny), `with_download_completed_handler` | No progress events. On macOS the completed path is always empty ("due to API limitations"). |
| Permission prompts | `with_permission_handler(Fn(PermissionKind) -> PermissionResponse)` | **Synchronous.** It must answer at once, so a real "Allow/Block" prompt needs a stored per-site decision or native code. On macOS, Geolocation and Notifications are "not yet supported by platform backends", and ClipboardRead only works on Windows (`src/permissions.rs`). |
| Zoom | `zoom(f64)`, `with_hotkeys_zoom` | We have to store per-site zoom ourselves. |
| Print | `print()`; `print_with_options` on macOS | |
| Devtools | `open_devtools`, `close_devtools`, `with_devtools` | On macOS this calls private APIs. It works in debug builds, but release builds need the `devtools` Cargo feature, and private APIs are a Mac App Store concern. |
| Cookies | `cookies()`, `cookies_for_url`, `set_cookie`, `delete_cookie`, `clear_all_browsing_data` | Key to session backup and restore. |
| User agent | `with_user_agent` | |
| Background throttling | `with_background_throttling(Disabled / Suspend / Throttle)`; on Windows `set_memory_usage_level` (WebView2 runtime 114 or later) | |
| Crash hook | macOS: `with_on_web_content_process_terminate_handler` | On Windows and Linux we need native code: the WebView2 `ProcessFailed` event and the WebKitGTK `web-process-terminated` signal. |
| Element fullscreen | wry turns on `setElementFullscreenEnabled` on macOS 12.3 and later (`wkwebview/mod.rs:448-459`) | |
| Trackpad back/forward swipe | `with_back_forward_navigation_gestures` | |
| Links opened from other apps | tao `Event::Opened { urls }` (`tao-0.38.0/src/event.rs:131`) | On Windows and Linux this is command-line arguments plus our own single-instance handoff. |
| macOS window styling | tao `set_titlebar_transparent`, `set_fullsize_content_view`, `set_traffic_light_inset` | |
| Windows extensions | `with_browser_extensions_enabled`, `with_extensions_path` | Unpacked extensions only, no Web Store. Webviews with different extension settings need different data directories. |

---

## 2. Arc feature inventory

### 2.1 Sidebar and tab model

| Feature | How Arc behaved | Default shortcut | Feasibility | Priority |
|---|---|---|---|---|
| **Vertical sidebar** | A left column holds, from top to bottom: the URL/title field, the Favorites grid, the Space's pinned tabs and folders, a divider with "+ New Tab", Today (unpinned) tabs, and at the bottom a Space switcher strip, a Library button and the media controller. It could be placed on the right. The window chrome takes the Space's color. | - | **easy.** The sidebar is a small child webview (HTML/CSS) talking to Rust over IPC; tabs are a Rust data model. | P0 |
| **Hide/show sidebar (compact mode)** | Toggled the sidebar. Once hidden, pushing the pointer to the left edge slid it back over the page. [H for the shortcut, M for hover] | Cmd+S | **easy/medium.** Hiding is just `set_bounds`. Hover-to-reveal needs an edge-detection strip: either a 2-4px always-on sidebar webview, or JS `mousemove` near x=0 posted from the content page. | P0 |
| **Spaces** | Named, separate sets of pinned tabs, folders and Today tabs, each with its own color theme and icon. Switch with a two-finger horizontal swipe on the sidebar, Ctrl+1..9, or Cmd+Opt+Left/Right. [H] | Ctrl+1..9; Cmd+Opt+Left/Right | **easy.** Switching hides one Space's webviews and shows another's. The swipe can be detected with JS wheel `deltaX` inside the sidebar webview. | P0 |
| **Space theme (color, gradient, grain) and icon** | Each Space picked a solid color or a gradient, with a dark/light/auto mode and a "grain" texture slider, plus an icon or emoji. The theme tinted the sidebar and window. [M, grain L] | - | **easy.** CSS gradients and an SVG noise overlay in the sidebar. For a macOS vibrancy backdrop, the `window-vibrancy` crate (Tauri ecosystem) works. | P0 |
| **Profiles bound to Spaces** | A Profile owned logins, cookies, history, extensions and Favorites. One Profile could serve one or several Spaces. Switching Space switched Profile. Profiles did not sync across devices. [H/M] | - | **medium.** Our "Space = isolated store" maps to `data_store_identifier`, `profile_name` or `WebContext` per store. The real design choice is whether several Spaces may share one store (Arc allowed it). macOS 13 and older cannot isolate persistently. | P0 |
| **Pinned tabs** | A tab saved per Space above the divider. Each remembers its original URL; once you navigate away a "/" appears beside the name, and clicking the favicon resets it. The command bar has "Reset Tab" and "Reset Space". Pinned tabs never auto-archive. [H] | Cmd+D toggles pin | **easy.** Store `pinned_url` next to `current_url`. | P0 |
| **Today tabs (unpinned)** | Short-lived tabs below the divider, auto-archived after a set time. "Clear" removes them all. [H] | Cmd+Shift+K clears unpinned [M] | **easy** | P0 |
| **Auto-archive** | Idle unpinned tabs are archived after **12 hours by default**; the setting offered roughly 12h, 24h, 7 days and 30 days. It **cannot be turned off**. Set per Profile: Settings > Profiles > "Archive tabs after". Little Arc windows archived after 6h (2023 release note). [H] | - | **easy.** A timer over each tab's `last_active_at`. We should offer an "off" option, which Arc did not have. | P0 |
| **Archive (closed-tab store)** | Cmd+W "archives" rather than destroys. Archived tabs are searchable in the Library and the command bar and can be restored. [H] | Cmd+W; Cmd+Shift+T reopens the last | **easy** | P0 |
| **Favorites row** | A grid of icon-only tabs at the top of the sidebar, **up to 12**, shared across all Spaces of the same Profile. Arc showed unread badges for Gmail and Slack (from the title) and Google Calendar's next meeting on hover. [H count/scope, M badges] | Cmd+1..9 jump to sidebar items [M] | **easy.** Badges can be parsed from the document title, for example Gmail's "(3)". The calendar hover card is P2. | P0 (grid), P2 (calendar card) |
| **Folders** | Pinned tabs can be nested in folders; drag-and-drop to reorder. [H] | - | **easy.** A tree model plus drag-and-drop in the sidebar HTML. | P0 |
| **Live Folders** | Folders that refill themselves from a source. The first source was GitHub PRs (created, assigned, review-requested or mentioned) with finished PRs removed; github.com only, no Enterprise. RSS was shown in the demo; I could not confirm it shipped. [H for GitHub] | - | **medium.** Polling plus a provider trait; RSS is easy with `feed-rs`. A good fit for agents (agents can feed a folder over MCP). | P2 |
| **Tab tree drag-and-drop** | Drag tabs between pinned, Today, folders and Spaces; drag a tab onto the page to create a split. | - | **easy** in the sidebar. **medium** for dropping onto the page, because the content webview sees the drag, not the sidebar. Use a drop-target overlay while dragging. | P1 |
| **Sidebar media controller** | Switch away from a tab playing audio and a small play/pause/next card appears at the bottom of the sidebar; X dismisses it. [H] | - | **medium.** Inject JS that watches `play`/`pause` on media elements and reads `navigator.mediaSession.metadata`, then posts over IPC; controls go back with `evaluate_script`. Whole-OS media keys could use the `souvlaki` crate (P2). | P1 |
| **Mini Player (auto picture-in-picture)** | Switch away from a tab playing video and the video keeps playing in a corner of the window; it does not trigger if the tab is muted. Per-site off switch in the Site Control Center. [H] | - | **medium/hard.** Two routes: (a) call `video.requestPictureInPicture()` from JS when the tab hides. That is supported in WebKit on macOS; WebView2 and WebKitGTK support is uncertain, so verify. (b) Shrink the tab's webview with `set_bounds` into a corner of the window, which works the same everywhere. | P2 |

### 2.2 Navigation, Command Bar, multitasking

| Feature | How Arc behaved | Default shortcut | Feasibility | Priority |
|---|---|---|---|---|
| **Command Bar** | A centered spotlight-style overlay. Cmd+T opens it empty and searches open tabs ("Switch to Tab"), pinned tabs, history, bookmarks and **actions** (Reset Tab, Reset Space, View History, new Note, theme commands, settings) at once. Enter opens the top result or a web search. [M] | Cmd+T | **easy/medium.** The UI is an overlay webview; ranking is in Rust with `nucleo` or `fuzzy-matcher`. The risk is getting the overlay above the content webview (section 5). Agents can call the same actions as commands. | P0 |
| **Edit current URL** | Cmd+L opens the command bar pre-filled with the current URL. The URL field at the top of the sidebar shows the domain only. [L, I could not verify Cmd+L] | Cmd+L | **easy** | P0 |
| **Copy URL** | Copies the current URL and shows a small "Copied" toast. Cmd+Shift+Opt+C copies it as a Markdown link. [M] | Cmd+Shift+C; Cmd+Shift+Opt+C | **easy.** Use the `arboard` crate. | P0 |
| **Tab search** | Part of the Command Bar (open tabs ranked first). The Raycast extension added "Search Tabs/Spaces". [M] | Cmd+T | **easy** | P0 |
| **Split View** | Shows 2 to 4 tabs side by side (horizontal or vertical). The split becomes **one sidebar item** you can return to. Option-click it to break it apart. Splits can be resized on macOS; a third-party guide says not on Windows. Create one by dragging a tab onto the page or from the context menu. [H] | Ctrl+Shift+= add, Ctrl+Shift+- remove, Ctrl+Shift+] / [ to cycle focus [M] | **easy/medium.** Several child webviews sized with `set_bounds`; resize handles live in the chrome webview. | P1 |
| **Peek** | From a pinned tab or Favorite, opening a link to another domain shows it in a floating card over the current page instead of navigating away. Cmd+O expands it to a full tab; a button sends it to Split View; clicking outside, X or Cmd+W closes it. Can be turned off. [H] | Cmd+O expands | **easy/medium.** Intercept the link with `with_navigation_handler` or `with_new_window_req_handler`, then show a child webview with rounded bounds and a dim backdrop. Shares the overlay stacking risk. | P1 |
| **Little Arc** | A small, single-tab window with no sidebar, used for links opened from other apps (the default) and quick lookups. It can be sent to any Space, which promotes it to a full tab. No extra tabs can be opened in it. Archived after 6h. [H/M] | Cmd+Opt+N new; Cmd+O open in main window; Cmd+Shift+O "Open in" menu [M] | **easy.** A separate tao window holding one webview. | P1 |
| **Air Traffic Control** | Rules that send links opened from outside the browser to a chosen Space, matching "contains" or "is equal to" on the URL, with a fallback (Little Arc or a default Space). Rules for a deleted Space are removed. macOS only. [H] | Settings > Links | **easy.** Rules run on tao `Event::Opened` (macOS) and single-instance argument handoff (Windows/Linux). | P1 |
| **Swipe between Spaces** | A two-finger horizontal swipe on the sidebar animates to the next or previous Space. [H] | trackpad | **easy/medium.** Wheel `deltaX` in the sidebar webview, then a CSS slide. Content webviews just change visibility. | P1 |
| **Back/forward swipe on page** | Native trackpad gesture. | trackpad, Cmd+[ / Cmd+] | **easy.** `with_back_forward_navigation_gestures(true)` covers macOS; on other platforms, use mouse buttons 4 and 5 and JS. | P0 |
| **5-Second Previews (Arc Max)** | Hover a link (with a modifier) to get an AI summary card. macOS only. [M] | hover [L on the exact modifier] | **medium.** Fetch and summarize through a model we plug in. Agent-first alternative: expose it as an MCP tool. | P2 |
| **Ask on Page (Arc Max)** | Holding Cmd+F asked an LLM about the page. [M] | hold Cmd+F | **medium.** A model integration we would need to choose. | P2 |
| **Tidy Tabs, Tidy Titles, Tidy Downloads, Instant Links (Arc Max)** | AI grouping of Today tabs (broom button), shortened pinned-tab titles, renamed downloads, and Enter-to-top-result search. [H/M] | - | **easy** in our code: a hook that sends the tab list to an agent or LLM and applies groups. | P2 |

### 2.3 Creation and customization

| Feature | How Arc behaved | Default shortcut | Feasibility | Priority |
|---|---|---|---|---|
| **Boosts** | Per-site user CSS, JS and font/color tweaks, applied on every visit, plus a "Zap" mode to click-delete page elements. There was a community gallery and they could be shared. [M] | - | **easy.** One initialization script that checks `location.host` and injects that site's CSS/JS from our store. Zap is a small JS element picker that saves selectors. | P1 |
| **Notes** | Rich-text pages (text, links, images) that live in the sidebar like tabs; they could be shared by link. [M] | Ctrl+N new note, Ctrl+Opt+N note in split [L] | **easy/medium.** A local page served through `with_custom_protocol`, saved as Markdown on disk. Sharing needs a server: skip, or export instead. | P2 |
| **Easels** | A freeform canvas mixing drawing, shapes, text, images and live web captures that stay updated; shareable. [M] | Ctrl+Shift+E [L] | **hard.** Needs a canvas editor (for example, bundling Excalidraw or tldraw via a custom protocol, which adds size) and a live-capture pipeline. Sharing is infeasible without a server. | P2 or skip |
| **Capture** | Screenshot a region or element of the page, saved to Library or copied. [M] | Cmd+Shift+2 | **medium.** Needs native snapshot APIs that wry does not wrap: WKWebView `takeSnapshotWithConfiguration`, WebView2 `CapturePreview`, WebKitGTK `get_snapshot`. The same code gives tab thumbnails, which agents also want. | P1 |
| **Library** | A hub showing archived tabs, downloads, captures, Spaces, Boosts, Easels and Notes. [M] | Cmd+Shift+L [L] | **easy.** An internal page on a custom protocol. | P1 |
| **Site Control Center** | A per-site panel next to the URL with permissions, Mini Player on/off, Boosts, cookies and clear-site-data. | click | **medium.** UI is easy; real permission enforcement is limited by the synchronous `with_permission_handler` and missing macOS kinds. | P1 |
| **Customizable shortcuts** | Settings > Shortcuts on macOS; not supported on Windows. [H] | Cmd+, | **easy.** The `muda` crate gives native menus and accelerators; `global-hotkey` gives system-wide shortcuts (for example, a quick Little Arc). | P1 |
| **Sharing Spaces, folders and splits by link** | Public links that non-Arc users can open (TechCrunch, Oct 2023). | - | **infeasible** without a hosted service. Substitute: export to file or JSON, which agents can use. | P2 or skip |
| **Arc Sync** | Cloud sync of Spaces and pinned tabs across Macs and Windows PCs; Favorites reportedly excluded; mismatched archive timings caused problems. [H/M] | - | **medium.** Swap for the file-based backup and sync into iCloud Drive, Dropbox or OneDrive folders that this project already plans. | P1 (via backup) |
| **Developer Mode** | Shows ports and full URLs for localhost, plus an easier console. [L] | - | **easy** | P2 |
| **Chrome extensions** | Full Chrome Web Store support (Arc was built on Chromium). | Cmd+E [M] | **hard / partly infeasible.** Windows: WebView2 can load unpacked extensions (`with_extensions_path`). macOS: wry has no hook; WebKit's newer `WKWebExtension` API (I believe macOS 15.4 and later; verify) would need custom native code and runs Safari-format extensions. Linux: WebKitGTK has no WebExtension support. Plan on Boosts and built-in features instead. | P2 |

---

## 3. Arc default shortcuts (macOS) to copy

Mostly from the Hongkiat list, checked against Arc's help pages where possible. Hongkiat itself lists some keys twice (Cmd+W, Cmd+Shift+R, Cmd+Opt+C), so items marked [L] need checking on a real Arc install.

| Area | Shortcut: action |
|---|---|
| Tabs | Cmd+T: new tab / Command Bar. Cmd+W: archive tab. Cmd+Shift+T: reopen closed. Cmd+Opt+Up/Down or Cmd+{ / }: previous/next tab. Cmd+D: pin/unpin. Cmd+Shift+K: clear Today tabs. Cmd+1..9: sidebar item N. |
| Spaces | Ctrl+1..9: go to Space N. Cmd+Opt+Left/Right: previous/next Space. Two-finger swipe on the sidebar. |
| Split | Ctrl+Shift+=: add split (up to 4). Ctrl+Shift+-: remove. Ctrl+Shift+] / [: next/previous pane. |
| Sidebar and URL | Cmd+S: toggle sidebar. Cmd+L: edit URL in the Command Bar [L]. Cmd+Shift+C: copy URL. Cmd+Shift+Opt+C: copy URL as Markdown. |
| Little Arc and Peek | Cmd+Opt+N: new Little Arc. Cmd+O: Peek or Little Arc to a full tab. Cmd+Shift+O: "Open in" Space menu. |
| Page | Cmd+F/G/Shift+G: find. Cmd + / - / 0: zoom. Cmd+R and Cmd+Shift+R: reload and hard reload. Cmd+. : stop. Cmd+[ / ]: back/forward. Cmd+Ctrl+F: fullscreen. Cmd+P: print. Cmd+Shift+S: save page. Cmd+Opt+U: view source. Cmd+Opt+I / Cmd+Opt+J: devtools / console. |
| App | Cmd+N: new window. Cmd+Shift+N: private window. Cmd+Y: history. Cmd+Shift+J: downloads. Cmd+Shift+L: Library [L]. Cmd+Shift+2: Capture. Ctrl+Shift+E: new Easel [L]. Ctrl+N: new Note [L]. Cmd+, : settings. |

---

## 4. Standard browser basics we must not forget

| Basic | Implementation on wry | Feasibility | Priority |
|---|---|---|---|
| Find in page (Cmd+F/G) | Not in wry. Native options: WKWebView `findString:withConfiguration:completionHandler:`, WebKitGTK `WebKitFindController`, WebView2 Find API (recent SDK; check that the `webview2-com` version wry uses includes it). A cross-platform fallback is our own JS walking text nodes and highlighting with the CSS Custom Highlight API. | medium | P0 |
| Zoom, per site | `zoom()`, with site-to-zoom values stored by us | easy | P0 |
| Back, forward, reload, stop | `go_back`, `go_forward`, `reload`, `can_go_back`; stop is `evaluate_script("window.stop()")` | easy | P0 |
| Downloads list, progress, open/reveal | Start and complete handlers exist; progress needs native code (WKDownload `NSProgress`, WebView2 `BytesReceivedChanged`, WebKitGTK `received-data`). The macOS completed path is empty, so we must set the path ourselves in the start handler and remember it. Reveal in Finder/Explorer with the `opener` crate. | medium | P0 |
| History, searchable | Record from the navigation, page-load and title handlers plus a JS `pushState` hook; store in SQLite (`rusqlite`, bundled) with FTS5 | easy | P0 |
| Bookmarks import | Chrome/Edge/Brave `Bookmarks` JSON, Firefox `places.sqlite`, Safari `Bookmarks.plist` (Full Disk Access needed), Netscape HTML. Arc's own sidebar export lives at `~/Library/Application Support/Arc/StorableSidebar.json` (path from memory, verify). Import Arc Spaces as Spaces: a strong pitch to ex-Arc users. | easy/medium | P1 |
| Cookie and session import from other browsers | Chromium cookies are encrypted with a key held in the Keychain or DPAPI; values could be written in with `set_cookie`. Technically possible, but brittle and sensitive. | hard | P2 |
| Password autofill | No portable password-manager hook. Windows: `with_general_autofill_enabled`. macOS WKWebView in a third-party app gets little or no iCloud Keychain autofill (uncertain). A built-in manager with a JS fill script plus OS keyring (`keyring` crate) is a large project. | hard | P2 |
| Print / save as PDF | `print()`, `print_with_options` (macOS) | easy | P1 |
| Devtools | `open_devtools`; turn on the `devtools` feature for release builds (private API on macOS) | easy | P0 (agents and developers) |
| Permission prompts (camera, mic, location, notifications, screen) | `with_permission_handler` is synchronous, so the plan is "ask once, remember per site": deny by default, show a sidebar prompt, then reload or re-request. On macOS, Geolocation and Notifications are not wired up; web `Notification` needs a JS shim to native notifications (`notify-rust`, `mac-notification-sys`). | medium | P0 (basic), P1 (full) |
| Default browser registration | macOS: `CFBundleURLTypes` for http/https in Info.plist plus `NSWorkspace setDefaultApplication...` (macOS 12 and later, user confirms). Windows: registry ProgID and `Capabilities` entries, then send the user to `ms-settings:defaultapps` (setting it programmatically is blocked). Linux: `.desktop` file plus `xdg-settings set default-web-browser`. | medium | P0 |
| Links opened from other apps | macOS: tao `Event::Opened`. Windows/Linux: command-line URL plus a single-instance lock and a local socket to pass it to the running process. Then apply Air Traffic Control rules. | medium | P0 |
| Fullscreen (window and video) | Window: tao `set_fullscreen`. Video element fullscreen: on by default on macOS; on Windows, `ContainsFullScreenElementChanged` must resize the child webview to fill the window (native code); on Linux, the WebKitGTK `enter-fullscreen` signal. | medium | P0 |
| Private window | `with_incognito(true)`, a separate window with a distinct theme | easy | P0 |
| Session restore | Save the tab tree and URLs on every change (debounced). Restored tabs are not loaded until clicked, which keeps startup fast. Per-tab back/forward history cannot be restored portably (WKWebView `interactionState` on macOS 12 and later is the only native one), so accept losing it. | easy (URLs), hard (history stacks) | P0 |
| Crash recovery | App level: an "unclean shutdown" marker plus the restore above. Page process crash: macOS handler exists; WebView2 `ProcessFailed` and WebKitGTK `web-process-terminated` via native code, then show a "Reload" card. | medium | P1 |
| PDF viewing | WKWebView shows PDFs natively and WebView2 uses the Edge PDF viewer. WebKitGTK support depends on version; it may need bundled pdf.js (uncertain). | easy (mac/win), medium (Linux) | P1 |
| Dark mode | Follow OS theme (tao theme, WebView2 `with_theme`). Pages get `prefers-color-scheme`. Optional "force dark" Boost via CSS. | easy | P0 |
| User agent | `with_user_agent`; keep the platform default unless a site needs a Chrome-like UA (WebKit on Linux is sometimes blocked by sites) | easy | P1 |
| Content and ad blocking | macOS: `WKContentRuleListStore` (Safari JSON rules). Linux: `WebKitUserContentFilterStore` (same format). Windows: `WebResourceRequested` filter with Brave's `adblock` crate. All native code. Arc relied on extensions such as uBlock. | medium/hard | P1 |
| Tab memory management (sleeping tabs) | Destroy webviews of long-idle tabs and keep only the URL (lazy reload). Use `with_background_throttling(Suspend)`, and on Windows `set_memory_usage_level(Low)` for hidden tabs. Essential for "snappy", since every webview is an OS process. | easy/medium | P0 |
| Tab hover previews / thumbnails | Same native snapshot code as Capture | medium | P2 |
| Spellcheck, context menus, clipboard | Native in all three webviews; WebView2 `with_default_context_menus`; `with_clipboard(true)` on Windows/Linux | easy | P0 |
| Reader mode | Inject Mozilla Readability.js (Apache-2.0, about 90 KB) and render it in our template | medium | P2 |
| Proxy | `with_proxy_config` | easy | P2 |
| Clear browsing data per Space | `clear_all_browsing_data`; macOS `remove_data_store(uuid)` | easy | P0 |
| Accessibility | The native webviews handle page accessibility. Our sidebar HTML needs ARIA roles and full keyboard navigation. | easy | P1 |
| Auto-update | Not a webview concern. Options: Sparkle (macOS), the `self_update` crate, or Tauri's updater design as a model. The webview engine itself updates with the OS (WebView2 Evergreen; WKWebView with macOS; WebKitGTK with the distro). | medium | P1 |

---

## 5. Risks and gaps to resolve before committing to the Arc UI

1. **Overlay stacking over content webviews.** The Command Bar, Peek, the hover sidebar and permission prompts all need to draw over a native content webview. wry has no explicit z-order API; stacking is whatever order the platform gives child views (commonly the last one created is on top, but that needs testing on each OS). Options: create the overlay webview last and toggle it with `set_visible`; use native reordering (`addSubview:positioned:` on macOS, `SetWindowPos` on Windows, a GTK overlay on Linux); or a separate borderless transparent tao child window. This should be prototyped first because the core Arc feel depends on it.
2. **macOS 13 and older cannot have persistent per-Space isolation** (`with_data_store_identifier` requires macOS 14). Either require macOS 14 or later, or run single-store Spaces on older systems.
3. **Linux WebKitGTK is the weakest backend.** It has no extensions, its PDF support is unclear, and some sites block its UA. The `with_permission_handler` docs claim full Linux support, so permissions are fine there.
4. **Permissions are synchronous** in wry, so true "ask now" prompts need native code or the remember-and-retry pattern.
5. **No snapshot, find, download-progress or fullscreen-event APIs in wry.** Expect a small native module for each OS (roughly a few hundred lines each) built on wry's ext traits. These same primitives (screenshots, find, downloads) are what agents will need over MCP, so they are worth building properly once.
6. **I could not reach the official Arc shortcuts page (HTTP 403).** Items marked [L] should be checked on a real Arc install before being copied.

## 6. Suggested scope for a lightweight clone

- **P0:** sidebar (Favorites, pinned tabs, folders, Today tabs), Spaces with theme and isolated store, pin/reset, auto-archive (with an "off" option), archive, Command Bar with tab, history and action search, copy URL, hide/hover sidebar, the browser basics marked P0 in section 4, and tab sleeping.
- **P1:** Split View (2 to 4 panes), Peek, Little Arc, Air Traffic Control, swipe between Spaces, Boosts with Zap, sidebar media card, Capture, Library, Site Control Center, custom shortcuts, import from Arc, Chrome and Safari, content blocking.
- **P2:** Notes, Live Folders (GitHub and RSS, agent-fed), Mini Player, AI features (better delivered by agents over MCP: "tidy tabs", "summarize link", "ask page"), Easels, Windows-only extensions, password manager.

## Sources

- Local source (cargo registry): `wry-0.58.2/src/lib.rs`, `wry-0.58.2/src/permissions.rs`, `wry-0.58.2/src/wkwebview/mod.rs`, `tao-0.38.0/src/event.rs`, `tao-0.38.0/src/platform/macos.rs`
- [Arc Help: Auto Archive](https://resources.arc.net/hc/en-us/articles/19228855311127)
- [Arc Help: Split View](https://resources.arc.net/hc/en-us/articles/19335393146775-Split-View-View-Multiple-Tabs-at-Once)
- [Arc Help: Peek](https://resources.arc.net/hc/en-us/articles/19335302900887-Peek-Preview-Sites-From-Pinned-Tabs)
- [Arc Help: Air Traffic Control](https://resources.arc.net/hc/en-us/articles/22932014625431)
- [Arc Help: Mini Player](https://resources.arc.net/hc/en-us/articles/19234766331799-Mini-Player-Watch-or-Listen-as-you-Browse)
- [Arc Help: Hide the Sidebar](https://resources.arc.net/hc/en-us/articles/25619487530519-How-Do-You-Hide-the-Sidebar)
- [Arc Help: Slash next to a pinned tab](https://resources.arc.net/hc/en-us/articles/25625148480279-Why-is-There-a-Slash-Next-to-My-Pinned-Tab-s-Name)
- [Arc Help: Live Folders](https://resources.arc.net/hc/en-us/articles/22731612065815)
- [Arc Help: Spaces](https://resources.arc.net/hc/en-us/articles/19228064149143)
- [Arc Help: Shortcuts (403 to my fetch)](https://resources.arc.net/hc/en-us/articles/20595231349911-Keyboard-Shortcuts)
- [Arc Help: Custom shortcuts](https://resources.arc.net/hc/en-us/articles/25622899860631)
- [Arc for macOS 2023 Release Notes](https://resources.arc.net/hc/en-us/articles/20498377604887-Arc-for-macOS-2023-Release-Notes)
- [Arc Release Notes, Dec 2021](https://resources.arc.net/hc/en-us/articles/20498463803799)
- [Arc Command Bar Actions (Notion)](https://browserinc.notion.site/Command-Bar-T-Actions-e18b0069b1db45a99db1fc07d9ba4c41)
- [Arc Spotify integration](https://arc.net/integrations/spotify)
- [Arc Max](https://arc.net/max)
- [Hongkiat: 60+ Arc shortcuts](https://www.hongkiat.com/blog/arc-browser-keyboard-shortcuts/)
- [allthings.how: Favorites](https://allthings.how/how-do-favorites-work-in-arc-browser/)
- [allthings.how: Little Arc](https://allthings.how/whats-little-arc-in-the-arc-browser-and-how-to-configure-it/)
- [allthings.how: Spaces](https://allthings.how/how-to-use-spaces-in-arc-browser/)
- [TechCrunch: Live Folders](https://techcrunch.com/2024/04/11/arc-browsers-live-folders-will-auto-update-tabs-for-you/amp/)
- [TechCrunch: Sharing Spaces](https://techcrunch.com/2023/10/27/startup-browser-maker-arc-now-lets-you-share-spaces-folders-and-split-views-with-non-arc-users/)
- [TidBITS: Arc AI features](https://tidbits.com/2023/10/06/arc-web-browser-introduces-focused-ai-features/)
- [TidBITS: Arc review](https://tidbits.com/2023/05/01/arc-will-change-the-way-you-work-on-the-web/)
- [How-To Geek: Arc](https://www.howtogeek.com/888738/ways-arc-transforms-your-web-browser-experience/)
- [Wikipedia: Arc](https://en.wikipedia.org/wiki/Arc_(web_browser))
- [Atlassian acquires The Browser Company](https://www.atlassian.com/blog/announcements/atlassian-acquires-the-browser-company)
- [Engadget on the acquisition and Arc maintenance mode](https://www.engadget.com/big-tech/atlassian-is-buying-arc-maker-the-browser-company-for-610-million-145236236.html)