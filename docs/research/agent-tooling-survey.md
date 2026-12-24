# Agent-first browser: capability research report

Scope: what tool surface to expose, which transports to use, and how to package skills and MCP configs. Everything here assumes system webviews only: WKWebView, WebView2 and WebKitGTK through wry 0.58.2 and tao 0.38.

---

## 0. Ground truth: what wry 0.58.2 gives us

I checked these in `wry-0.58.2/src/lib.rs` from the cargo registry.

**Builder hooks**
- `with_initialization_script` and `with_initialization_script_for_main_only(js, bool)`. On macOS they run at document start (`WKUserScriptInjectionTime::AtDocumentStart`, wkwebview/mod.rs:884). On Windows they are always injected into subframes.
- `with_ipc_handler`. JS calls `window.ipc.postMessage(string)` and Rust receives an `http::Request<String>` whose URI is the posting frame's URL (macOS reads `msg.frameInfo()`, wry_web_view_delegate.rs:49).
- `with_navigation_handler(Fn(String)->bool)` and `with_new_window_req_handler(Fn(String, NewWindowFeatures)->NewWindowResponse{Allow|Create{webview}|Deny})`. Together these let us force popups into tabs we manage.
- `with_download_started_handler` and `with_download_completed_handler`. These report start and end only, with no progress.
- `with_on_page_load_handler`, `with_document_title_changed_handler`, `with_permission_handler`.
- `with_background_throttling(BackgroundThrottlingPolicy)`. This is critical for agents working in background tabs.
- `with_incognito`, `with_proxy_config`, `with_user_agent`.
- `with_data_store_identifier([u8;16])` on macOS, for per-Space storage.

**Runtime calls**
- `evaluate_script`, `evaluate_script_with_callback`, `url()`, `load_url`, `load_url_with_headers`, `reload`, `go_back`, `go_forward`, `can_go_*`.
- `cookies()`, `cookies_for_url`, `set_cookie`, `delete_cookie`. These go through the native cookie store, so HttpOnly cookies are included.
- `zoom`, `set_bounds`, `set_visible`, `focus`, `print`, `clear_all_browsing_data`.

**Raw native handles**
- `WebViewExtMacOS::webview()` (WKWebView) and `manager()` (WKUserContentController).
- `WebViewExtWindows::webview()` (ICoreWebView2) and `controller()`.
- `WebViewExtUnix::webview()` (webkit2gtk::WebView).

These handles are how we reach anything wry does not wrap: snapshots, PDF, isolated JS worlds, dialogs, and CDP on Windows.

**Gaps that matter for agents**
1. **JS dialogs on macOS.** wry's `WryWebViewUIDelegate` implements `runOpenPanel` and media-permission, but no `runJavaScriptAlertPanel`, `runJavaScriptConfirmPanel` or `runJavaScriptTextInputPanel` (grep found none). WKWebView ignores alert, confirm and prompt when the delegate does not implement them, so this is broken for humans too. Fix it by upstreaming a patch to wry, or by adding the selectors to the delegate class at startup with `class_addMethod`.
2. **No screenshot API.** Use the native calls instead:
   - WKWebView `takeSnapshotWithConfiguration:completionHandler:`
   - WebView2 `CapturePreview` (viewport only), or full page through CDP `Page.captureScreenshot{captureBeyondViewport:true}` via `CallDevToolsProtocolMethod`
   - WebKitGTK `webkit_web_view_get_snapshot(WEBKIT_SNAPSHOT_REGION_FULL_DOCUMENT)`
   - Full-page capture on macOS is uncertain. It probably needs `createPDF` or scroll-and-stitch.
3. **No network or console events.** Use JS instrumentation everywhere. On Windows, CDP (`Network.*`, `Runtime.consoleAPICalled`) through `GetDevToolsProtocolEventReceiver` is also available. WebView2 is the one engine where a real CDP subset exists in-process.
4. **Promise results.** `evaluate_script_with_callback` does not await Promises on WebView2. Recommendation: run every agent call as an async wrapper that posts `{call_id, ok, value|error}` back over IPC, and correlate by `call_id` in Rust. That behaves the same on all three engines.

---

## 1. Reference surfaces surveyed

| Product | Model | Element addressing | Notable tools and ideas to borrow |
|---|---|---|---|
| **Playwright MCP** (`@playwright/mcp` 0.0.88) | MCP server over CDP | `target` = snapshot ref or unique selector; aria snapshot lines `- role "name" [ref=eN]`; optional `[box=x,y,w,h]` | Core: `browser_navigate`, `_navigate_back`, `_snapshot{target,depth,boxes}`, `_click{doubleClick,button,modifiers}`, `_type{submit,slowly}`, `_fill_form{fields}`, `_select_option`, `_hover`, `_drag`, `_drop`, `_press_key`, `_wait_for{time,text,textGone}`, `_evaluate`, `_file_upload`, `_handle_dialog`, `_console_messages`, `_network_requests`, `_take_screenshot{fullPage}`, `_tabs{action,index}`, `_find`. Opt-in caps: storage (cookie and localStorage CRUD, `storage_state`), network (`route`), vision (`mouse_*_xy`), pdf, testing (`verify_*`), devtools (video, tracing, highlight). The `--caps` gating idea keeps tool count low. |
| **Chrome DevTools MCP** (1.17.0) | MCP over CDP | `uid` from `take_snapshot`; every tool takes `pageId` | `list_pages`, `new_page{url,background,isolatedContext}`, `select_page`, `close_page`, `navigate_page{type:url/back/forward/reload, initScript}`, `wait_for{text[]}`, `click/fill/hover/drag/upload_file{uid}`, `fill_form`, `type_text{submitKey}`, `press_key`, `handle_dialog`, `evaluate_script{function,args,waitForStableDom}`, `list/get_console_message`, `list/get_network_request` (paged), `take_screenshot{uid,fullPage}`, `emulate`, `resize_page`, perf traces, Lighthouse, heap. **`includeSnapshot` on every action** returns the post-action tree in one round trip. Explicit `pageId` on every call is the right fit for multi-agent work. |
| **Vercel agent-browser** (0.45.1) | Rust CLI and daemon (CDP); `agent-browser mcp` | `@e1` refs from `snapshot -i`; also `find role/text/label/placeholder/testid ... <action>` | `snapshot --delta`, `--observe` (post-action delta), tab ids `t1..` and labels, `tab keep live/throttled/frozen`, `wait --text/--url/--load networkidle/--fn/--download`, `get text/html/value/attr/box/styles`, `is visible/enabled/checked`, `state save/load`, `--session` (one daemon each), `confirm/deny <id>` (approval), `batch --bail`, `read` (page to markdown), `webmcp list/invoke`, `skills get core` (skill stub that loads docs from the installed CLI, so docs never drift). |
| **Browser Use** (1.0) | Agent writes Python against helpers | Indexed DOM elements (older versions) | 1.0 has no fixed tools. Helpers: `new_tab`, `goto_url`, `js`, `cdp`, `click_at_xy`, `type_text`, `press_key`, `scroll`, `screenshot`, `upload_file`, `http_get`, `checkpoint`. Lesson: also offer raw `evaluate` and a batch script path for power agents. |
| **Stagehand** (v4) | `act(instruction or Action)`, `extract(instruction, schema)`, `observe(instruction) -> Action[]`, `agent()` | `Action{selector (XPath), description, method, arguments[]}` | `observe` then deterministic `act(action)` replay, which allows caching and "self-healing" without repeated LLM calls. For us: `find` returns Actions that the agent can replay and cache per URL. |
| **BrowserMCP** | Chrome extension (`chrome.debugger` relay) to a local daemon on 127.0.0.1 | Playwright-style | Drives the user's **real signed-in profile**. One-time pairing with a 6-digit code. Refuses incognito and extension pages. Global **Stop** button. |
| **Opera Neon MCP Connector** (Mar/Apr 2026) | Built-in MCP endpoint into the live browser | n/a | Closest precedent to our product. "Allow AI connection" toggle, presets for Claude Code and other clients, an authenticated MCP URL, access to open tabs, page content and authenticated sessions. Press noted Opera had not detailed per-action permissions: an opening for us. |
| **Perplexity Comet** | Built-in assistant | n/a | Cross-tab context, a "background assistant" that runs several tasks at once, opens its own tabs. Prompt-injection research on Comet (Brave, 2025) is the main cautionary tale. |
| **ChatGPT Atlas** | Agent mode | n/a | Tab groups added Jan 2026. Based on the Oct 2025 launch coverage (not re-verified): logged-out agent mode, "watch mode" on sensitive sites, browser memories, agent cannot run downloads or extensions. Secondary sources say Atlas was **retired in Aug 2026**; treat as unverified. |
| **Dia** (The Browser Company, Arc's successor) | Sidebar chat across tabs, Skills Gallery | n/a | "Skills" are reusable prompt shortcuts. Atlassian's acquisition (2025) is from my memory; this search did not confirm it. |
| **Fellou** | "Deep Action" plus background workspace | n/a | Low confidence, not re-verified: runs agent tasks in a separate workspace so the user is not interrupted. Same idea as our agent-owned background tabs and Spaces. |

**Emerging standard: WebMCP.** Sites register tools with `document.modelContext.registerTool()`. Chrome has an origin trial (reported as Chrome 149 to 162), and Edge has one too. Both Chrome DevTools MCP and agent-browser can list and call them. System webviews do not ship it. We can **polyfill `document.modelContext` in our init script** and expose `webmcp_list` and `webmcp_call` tools. This is cheap, forward-looking, and low priority.

---

## 2. Definitive tool surface

### 2.1 Conventions

- **IDs**
  - Space `s_<n>`, tab `t<n>`, group `g<n>`. They are stable for the app's lifetime and persisted for pinned tabs.
  - Refs are `e<n>` (main frame) or `f<k>e<n>` (subframe), scoped to a tab.
  - **Refs are stable across snapshots.** A `WeakMap<Element,id>` lives in the injected runtime, so one element keeps its ref until it is detached. This beats Playwright and agent-browser, where refs only describe the latest snapshot. A stale ref returns `error.code = "stale_ref"` with a hint to re-snapshot.
- **Targets.** Every element-taking tool accepts exactly one of `ref`, `selector` (CSS, with `>>>` to pierce open shadow roots), or `locator` (`{role, name, text, label, placeholder, testid, exact, nth}`).
- **tab_id.** Every page tool takes `tab_id`. If omitted, it means the session's current tab. It never means "the human's focused tab" unless the agent explicitly activated it.
- **Result envelope.** Errors are returned as tool errors (`isError:true`) carrying the same JSON.

  ```json
  {"ok":true,"result":{...},"tab":{"tab_id":"t3","url":"...","title":"...","loading":false},
   "events":{"new_tabs":["t9"],"dialogs":[],"downloads":[],"console_errors":2,"navigated":true},
   "snapshot":"...optional when include_snapshot=true..."}
  ```

  Errors: `{"ok":false,"error":{"code":"stale_ref|timeout|not_found|not_owner|needs_approval|denied|unsupported_on_engine|js_error","message":"...","hint":"..."}}`.
- **Action options.** Every action takes `include_snapshot?:bool` and `snapshot_mode?:"delta"|"interactive"`, so the agent gets the post-action state in one round trip. This combines Chrome DevTools MCP's `includeSnapshot` with agent-browser's `--observe`.
- **Common types**
  - `Tab{tab_id, space_id, group_id?, index, url, title, favicon?, loading, pinned, muted, active, owner?:{session_id, agent}, label?}`
  - `Space{space_id, name, color, icon, ephemeral, tab_count, active}`
  - `Group{group_id, space_id, name, color, collapsed, tab_ids[]}`

### 2.2 Tool list

The names are flat snake_case and identical across MCP, CLI (`<bin> tab new ...`) and HTTP (`POST /v1/call {"tool":"tab_new",...}`).

**A. Session, browser, Spaces**

| Tool | Params | Returns |
|---|---|---|
| `browser_status` | none | `{version, engine:{kind:"wkwebview"/"webview2"/"webkitgtk", version}, spaces:n, tabs:n, session}` |
| `session_start` | `agent?:string, color?, space_id?, ttl_s?` | `{session_id, color}`. MCP connections get one implicitly, named from the `clientInfo.name` sent at MCP initialization. |
| `session_end` | `close_tabs?:bool` | `{closed_tabs[]}` |
| `spaces_list` | none | `Space[]` |
| `space_create` | `name, color?, icon?, ephemeral?:bool` | `Space`. Ephemeral means an incognito data store, deleted on close; an ideal agent sandbox. |
| `space_update` | `space_id, name?, color?, icon?` | `Space` |
| `space_switch` | `space_id` | `Space`. UI only; agents rarely need it. |
| `space_delete` | `space_id` | Needs human approval |

**B. Tabs**

| Tool | Params | Returns |
|---|---|---|
| `tabs_list` | `space_id?, group_id?, owned_only?:bool` | `Tab[]` |
| `tab_new` | `url?, space_id?, group_id?, background?:true, label?, wait_until?` | `Tab`. Defaults to background and owned by the caller. |
| `tab_close` | `tab_ids:string[]` | `{closed[]}` |
| `tab_activate` | `tab_id` | Brings the tab to the foreground for the human |
| `tab_update` | `tab_id, pinned?, muted?, label?, zoom?` | `Tab` |
| `tab_move` | `tab_id, space_id?, group_id?, index?` | `Tab`. Cross-space moves reload the tab, because the data store differs. |
| `tab_duplicate` | `tab_id` | `Tab` |
| `tab_claim` / `tab_release` | `tab_id, force?` | Ownership (see section 2.4) |
| `tab_keep` | `tab_id, mode:"live"/"throttled"/"frozen"` | Maps to `BackgroundThrottlingPolicy` and visibility |
| `batch` | `calls:[{tool, params}], parallel?:bool, bail?:bool` | `results[]`. Fan-out across many tabs in one round trip. |

**C. Tab groups (Arc folders) and favorites**

| Tool | Params | Returns |
|---|---|---|
| `groups_list` | `space_id?` | `Group[]` |
| `group_create` | `name, color?, tab_ids?[], space_id?` | `Group` |
| `group_update` | `group_id, name?, color?, collapsed?` | `Group` |
| `group_add_tabs` / `group_remove_tabs` | `group_id, tab_ids[]` | `Group` |
| `group_delete` | `group_id, close_tabs?:false` | ok |
| `favorites_list` / `favorite_add` / `favorite_remove` | `url` or `tab_id` | Arc-style top tiles |

**D. Navigation**

| Tool | Params | Returns |
|---|---|---|
| `navigate` | `tab_id?, url, wait_until?:"load"/"domcontentloaded"/"networkidle"/"none", timeout_ms?` | `{url, title, status?}`. `status` comes from `performance.getEntriesByType('navigation')[0].responseStatus` where the engine supports it; otherwise it is null. Support is uncertain on WebKit. |
| `back` / `forward` / `reload{hard?}` / `stop` | `tab_id?` | `Tab` |
| `open_search` | `query, engine?` | `Tab` |

**E. Observe**

| Tool | Params | Returns |
|---|---|---|
| `snapshot` | `tab_id?, mode?:"interactive"(default)/"full"/"delta", root?:ref/selector, depth?, max_chars?:20000, boxes?:bool, frames?:true` | `{snapshot_id, text, refs:n, truncated, url, title}` |
| `find` | `tab_id?, locator or selector, limit?:20, actionable_only?` | `[{ref, role, name, box, visible, enabled}]`. Stagehand-like replayable "actions". |
| `get` | `tab_id?, target, what:"text"/"html"/"value"/"attr"/"box"/"styles"/"state", name?` | value. `state` returns `{visible, enabled, checked, focused, editable}`. |
| `extract` | `tab_id?, format:"markdown"/"text"/"links"/"tables"/"forms"/"metadata"/"html", root?, max_chars?` | `markdown` = Readability plus Turndown; `tables` = `[{caption, headers[], rows[][]}]`; `links` = `[{text, href, ref}]`; `metadata` = title, OG tags, JSON-LD, canonical, lang |
| `screenshot` | `tab_id?, target?, full_page?, format?:"png"/"jpeg", quality?, annotate?:bool, path?` | MCP `image` content, or `{path}`. `annotate` overlays ref badges, Set-of-Marks style, for vision models. |
| `pdf` | `tab_id?, path` | `{path}`. WKWebView `createPDF`, WebView2 `PrintToPdf`, WebKitGTK print-to-file. |
| `evaluate` | `tab_id?, function:string, args?:[], frame?, world?:"isolated"/"page", timeout_ms?` | `{value}`, JSON-serialized. Policy-gated: "ask" by default on sensitive domains. |

Snapshot text format: Playwright-compatible, so models already know it.

```
- document "Pull requests · acme/app" [url=https://github.com/acme/app/pulls]
  - navigation "Global"
    - link "Issues" [ref=e4]
  - searchbox "Search or jump to…" [ref=e7] [focused]
  - list
    - listitem
      - link "Fix crash on login" [ref=e12]
      - button "Assign" [ref=e13] [disabled]
  - iframe "Payment" [ref=f1]
    - textbox "Card number" [ref=f1e2]
```

**F. Act** (all take `target`, `include_snapshot?` and `timeout_ms?`)

| Tool | Params | Notes |
|---|---|---|
| `click` | `button?, click_count?, modifiers?[], position?{x,y}, new_tab?` | Scroll into view, check actionability (visible, enabled, not covered via `elementFromPoint`), then dispatch the pointer/mouse/click sequence |
| `hover`, `focus`, `scroll_into_view` | none | |
| `type` | `text, clear?, delay_ms?, submit?` | Per-key keydown/keypress/beforeinput/input/keyup |
| `fill` | `value` | Native value setter (`Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set`), then `input` and `change`. Works with React and Vue. |
| `fill_form` | `fields:[{target, value}]` | One call for a whole form |
| `select` | `values[], by?:"value"/"label"` | |
| `check` / `uncheck` | none | |
| `press` | `keys:"Control+A"` (target optional) | |
| `scroll` | `direction, amount_px?, target?` | |
| `drag` | `from, to` | Pointer events plus synthetic HTML5 DnD (`DataTransfer`) |
| `upload` | `target, paths[]` | Rust reads the files, sends chunked base64, JS builds `File`, assigns `input.files = dataTransfer.files`, fires `change`. Default cap 25 MB per file and 100 MB per call, configurable. Above that, fall back to the native open panel: wry already implements `runOpenPanel` on macOS, which we can pre-answer with the paths. |
| `mouse` | `action:"move"/"down"/"up"/"click"/"wheel", x, y, dx?, dy?` | Vision mode, opt-in |

**G. Wait**

`wait_for{tab_id?, timeout_ms?:30000, ...one of}`:
- `target + state:"visible"/"hidden"/"attached"/"detached"`
- `text`, `text_gone`
- `url` (glob)
- `load:"domcontentloaded"/"load"`
- `network_idle{idle_ms?:500}`: in-flight counter from instrumented fetch/XHR, plus no new PerformanceResourceTiming entries
- `function` (JS predicate)
- `download{url_glob?}`
- `time_ms`

Returns `{matched, elapsed_ms}`. Implementation: a MutationObserver plus polling in-page, so there is no Rust busy loop.

**H. Dialogs**

| Tool | Params |
|---|---|
| `dialogs_list` | `tab_id?`, returns `[{id, type:"alert"/"confirm"/"prompt"/"beforeunload", message, default_text}]` |
| `dialog_handle` | `id or tab_id, action:"accept"/"dismiss", prompt_text?` |
| `dialog_policy` | `tab_id?, default:"ask"/"accept"/"dismiss", prompt_text?`. Pre-arms answers for agent-owned tabs. |

Native async handlers exist on all three engines:
- WKUIDelegate completion handlers (macOS; this needs the wry patch noted in section 0)
- WebView2 `ScriptDialogOpening` with `GetDeferral()`
- WebKitGTK `script-dialog` signal with `webkit_script_dialog_ref`

Human-owned tabs show the normal UI dialog.

**I. Console and network** (ring buffers per tab, default 1000 entries each)

| Tool | Params | Returns |
|---|---|---|
| `console_logs` | `tab_id?, levels?[], since_ms?, limit?, clear?` | `[{ts, level, text, url, line, col, stack?}]`. Includes `window.onerror` and `unhandledrejection`. |
| `network_requests` | `tab_id?, filter?, types?[], method?, status?:"2xx"/"400-499", since_ms?, limit?, clear?` | `[{id, ts, method, url, type:"fetch"/"xhr"/"ws"/"sse"/"beacon"/"script"/"img"/…, status?, duration_ms?, size?, source:"js"/"timing"/"native"}]` |
| `network_request` | `id, body?:bool` | Headers, plus request and response body (text, 1 MB cap) for fetch and XHR only |
| `block_requests` | `space_id or tab_id, patterns[]` | Native: WKContentRuleList, WebView2 `WebResourceRequested`, WebKitGTK `WebKitUserContentFilter`. Doubles as the built-in ad and tracker blocker. |

There is deliberately **no `route` or mock tool** in v1. Full interception is only possible on WebView2, and on macOS WKURLSchemeHandler cannot take over http or https.

**J. Cookies and storage**

| Tool | Params | Notes |
|---|---|---|
| `cookies_get` | `space_id or tab_id, url?, name?` | wry `cookies_for_url` / `cookies()` |
| `cookies_set` | `cookie{name, value, domain, path, expires, http_only, secure, same_site}` | |
| `cookies_delete`, `cookies_clear` | | `clear` needs approval |
| `storage_get` / `storage_set` / `storage_clear` | `tab_id?, kind:"local"/"session", key?, value?` | JS, current origin only |
| `state_export` / `state_import` | `space_id, path, origins?[]` | Playwright `storageState`-compatible JSON (cookies plus localStorage of the listed origins). Shared with the backup track. Reading is gated by approval. |

**K. Downloads**
- `downloads_list` returns `[{id, url, path, state:"in_progress"/"done"/"failed", started_at, finished_at?}]`. There is no progress, because wry has no progress event.
- `download_wait{id or url_glob, timeout_ms}`.
- Each session downloads into its own directory, set through `with_download_started_handler(&mut PathBuf)`.

**L. History, bookmarks, memory** (the app's own SQLite with FTS5, not the engine's)
- `history_search{query?, since?, until?, space_id?, limit?}` returns `[{url, title, visited_at, visit_count}]`.
- `bookmarks_search`, `bookmark_add`, `bookmark_remove`. In Arc terms these are pinned tabs, favorites and folders.
- `tabs_search{query}`: fuzzy search over open tabs across Spaces. This is what Arc's command bar does.

**M. Human in the loop and activity**

| Tool | Params | Behavior |
|---|---|---|
| `request_human` | `tab_id?, kind:"login"/"captcha"/"2fa"/"confirm"/"other", message, timeout_s?:600` | Shows a banner on the tab and in the sidebar with Done and Decline buttons. Blocks until resolved and returns `{resolution:"done"/"declined"/"timeout", note?}`. Sends MCP `notifications/progress` every 15 s so client idle timeouts (Claude Code: 5 min on HTTP) do not fire. |
| `confirm_action` | `summary, risk:"low"/"high", tab_id?` | Same UI. The policy engine also calls it automatically. |
| `agent_status` | `text, progress?:0..1` | Shown in the activity indicator |
| `notify` | `message` | Toast |
| `webmcp_list` / `webmcp_call` | `tab_id?, tool?, input?` | Tools registered through our `document.modelContext` polyfill |

**N. Emulation** (only what is feasible)
- `set_viewport{tab_id, width, height}`: resizes webview bounds.
- `set_user_agent`: WKWebView `customUserAgent` and WebView2 `Settings.UserAgent` can change at runtime. WebKitGTK uses `webkit_settings_set_user_agent`.
- `set_zoom`: wry `zoom`.
- Geolocation spoofing, offline mode and CPU throttling: **not offered**. They only work on WebView2 through CDP.

**Tool profiles.** This mirrors Playwright `--caps` and agent-browser `mcp --tools`.

| Profile | Tool groups |
|---|---|
| `core` (default, about 30 tools) | A, B, D, E, F, G, H, M |
| `+groups` | C |
| `+devtools` | I, `evaluate`, `pdf` |
| `+storage` | J |
| `+data` | K, L |
| `+vision` | `mouse`, `screenshot{annotate}` |

Profiles are selected with `<bin> mcp --tools core,groups`. Claude Code's tool search is on by default, but other clients degrade with large tool lists.

### 2.3 Injected runtime (one bundle, about 60 to 90 KB minified, injected at document start)

- **Contents.** Snapshot walker (open shadow roots, same-origin and cross-origin frames), role and accessible-name computation using established libraries (`dom-accessibility-api` 0.7.1 and `aria-query`, MIT), actionability checks, event synthesis, MutationObserver waits, console and network hooks (fetch, XHR, WebSocket, EventSource, sendBeacon, PerformanceObserver), Mozilla Readability plus Turndown, ghost-cursor and highlight overlay, and the WebMCP polyfill.
- **Isolation from page JS.**
  - macOS: run it in a `WKContentWorld` (macOS 11+), using `evaluateJavaScript:inFrame:inContentWorld:` and `addScriptMessageHandler:contentWorld:name:`.
  - Linux: a `WebKitScriptWorld`, via `webkit_user_script_new_for_world`.
  - Windows: CDP `Page.createIsolatedWorld` plus `Runtime.evaluate{contextId}`.
  - Console and network hooks must run in the **page** world, because they wrap page globals. Capture references to the original functions before any page script runs, and freeze them.
- **Cross-origin iframes.** Inject into all frames (`for_main_only=false`). Each frame reports to Rust directly over IPC, which carries the frame URL. Rust stitches the frame trees using a frame id the injected code gets from its parent. **Closed shadow roots cannot be reached.** Document this.
- **Untrusted events.** JS-dispatched events have `isTrusted=false`. Some sites (anti-bot checks, some editors, file pickers, clipboard, fullscreen) reject them. Use tiered fallback:
  - Windows: CDP `Input.dispatchMouseEvent` and `Input.insertText` produce trusted events and are reliable.
  - macOS: synthesize `NSEvent` and call `mouseDown:`/`keyDown:` on the WKWebView. This should be feasible but needs a spike.
  - Linux: GTK event synthesis. Uncertain.
  - Expose the choice as `click{trusted?:true}`, which returns `unsupported_on_engine` where it is unavailable.

### 2.4 Multi-agent concurrency and ownership

- **Sessions.** One session per MCP connection or CLI `--session <name>`, with agent name, color and owned tabs. `tab_new` assigns the caller as owner. Acting on another session's tab returns `not_owner` unless the call uses `tab_claim{force}`, which asks the human. Human tabs (unowned) can be read freely, but acting on them is policy "ask" by default.
- **Serialization.** Commands on one tab run strictly in order (a per-tab async queue). Commands on different tabs run in parallel. All webview calls must happen on the tao main thread: worker tasks send `UserEvent`s through `EventLoopProxy` and await a oneshot, so per-call latency is roughly one event-loop turn plus JS execution time.
- **Background tabs.**
  - Agent tabs default to `tab_keep live`, using `BackgroundThrottlingPolicy::Disabled`.
  - Hidden WKWebViews can still suspend timers. Keep agent webviews attached to the window but occluded or offscreen, rather than removed. Needs verification per engine.
  - Human tabs idle for N minutes are discarded (webview destroyed, URL kept) to save memory.
  - Each tab is its own web-content process on WebKit, so expect roughly 40 to 100 MB per live tab. Cap concurrent live agent tabs, default 16, and queue the rest.
- **Activity indicator.**
  - Agent-owned tabs get a colored ring in the sidebar, with the agent name and the `agent_status` text.
  - The page gets a thin glowing border plus a ghost cursor animating to each target before it acts.
  - A global "Agents" pill shows live session count, with Pause all, Stop all and Take over (which releases ownership to the human).
- **Policy and approval engine.** Configured per Space and per domain.
  - Action classes: `navigate`, `submit_form`, `upload`, `download`, `evaluate`, `read_cookies` / `state_export`, `purchase_like` (heuristic on button text and URL), `close_human_tab`.
  - Each class can be set to `allow`, `ask` or `deny`. `ask` routes through `confirm_action` and the tool returns once the human answers.
- **Prompt-injection hygiene.**
  - Wrap page-derived text in result fields that are clearly marked as untrusted.
  - Never auto-follow instructions found in the page.
  - Default "ask" for cross-domain navigation chains started by page content.

---

## 3. Transport design

```
                ┌───────────────── browser process (tao main thread + tokio runtime) ───────────────┐
 CLI ──────────►│ Control server                                                                    │
 (unix socket / │  • UDS: $RUNTIME/<app>/control.sock (mac/linux), \\.\pipe\<app>-control (win)     │
  named pipe)   │  • TCP: 127.0.0.1:<random>  (needed for MCP-HTTP and websocket clients)           │
 MCP stdio ────►│  HTTP JSON  POST /v1/call          {tool, params, session?} -> envelope           │
 (`<app> mcp`)  │  WS         GET  /v1/events        tab/created|updated|closed, nav, console,      │
                │                                     network, dialog, download, approval, agent     │
 MCP HTTP ─────►│  MCP        POST|GET|DELETE /mcp   (streamable HTTP, rmcp)                        │
                └────────────────────────────────────────────────────────────────────────────────┘
```

- **Discovery file.** `<config_dir>/<app>/control.json` holds `{pid, version, port, socket, token}`, chmod 0600 (Windows ACL limited to the current user). The token is 32 random bytes, rotated each launch, with an optional persistent token for MCP-HTTP configs.
- **Auth.**
  - TCP requires `Authorization: Bearer <token>`.
  - UDS and named pipe rely on filesystem permissions, with a token still checked.
  - Bind to 127.0.0.1 only.
  - Validate `Origin` and reject any browser origin with 403, which is required by the MCP spec against DNS rebinding.
  - Reject `Host` values other than `127.0.0.1:<port>` and `localhost:<port>`.
  - An optional "pair new client" prompt, like BrowserMCP's 6-digit code and Opera Neon's "Allow AI connection", for the first connection of an unknown client name.
- **MCP stdio** (`<app> mcp [--tools ...] [--space ...]`).
  - A thin proxy in the same binary, so there is one artifact.
  - If no browser is running, it launches one (headful, or `--hidden`), waits for `control.json`, and relays JSON-RPC to the UDS.
  - It must never write non-MCP output to stdout; logs go to stderr.
  - Each stdio process equals one session.
- **MCP streamable HTTP** (`http://127.0.0.1:<port>/mcp`).
  - Spec 2025-11-25: one endpoint, POST and GET, SSE for streaming, `MCP-Session-Id`, `MCP-Protocol-Version` header, `Last-Event-ID` resume. Claude Code docs reference revision **2026-07-28** as current; implement through the SDK rather than by hand.
  - Use a fixed configurable port (default e.g. 39222) so client configs can be static. Fall back to random if it is taken.
- **Crates.**
  - `rmcp` 3.17.0 (official Rust SDK) with features `server, macros, transport-io, transport-streamable-http-server`. It has `elicitation` too: use MCP elicitation for approvals when the client supports it, with the in-browser banner as fallback.
  - `axum` 0.8.9 on tokio, with `axum`'s `ws` feature for events.
  - `interprocess` for cross-platform UDS and named pipes.
  - Size impact: roughly 1.5 to 3 MB stripped. Estimate only, not measured.
- **CLI** (same binary, clap).
  - `<app> open <url>`, `snapshot -i`, `click e12`, `fill e7 "text"`, `tab new|list|close`, `group create ...`, `wait --text ...`, `eval`, `screenshot out.png`.
  - Global flags: `--session`, `--tab`, `--json`.
  - `<app> call <tool> '<json>'`: a generic escape hatch that maps 1:1 to the tool list.
  - `<app> skills get core` prints the skill docs from the running binary, the agent-browser pattern, so docs always match the version.
- **MCP extras.**
  - Resources: `browser://tabs`, `browser://tab/{id}/snapshot`, `browser://tab/{id}/console`.
  - Send `notifications/resources/updated` and `tools/list_changed` when the tool profile changes. Claude Code refreshes on `list_changed` without reconnecting.
  - Screenshots are returned as MCP `image` content.

---

## 4. Skills and client registration

### 4.1 Skill package (Agent Skills open standard, agentskills.io)

```
<app>-browser/
├── SKILL.md
├── references/commands.md      (generated from the tool schema at build time)
├── references/recipes.md       (login handoff, multi-tab research, forms, tables)
└── scripts/ensure-running.sh / .ps1
```

`SKILL.md` frontmatter:
- Portable fields: `name` (1 to 64 chars, `[a-z0-9-]`, no leading, trailing or double hyphen, **must equal the directory name**), `description` (1 to 1024 chars, say both what it does and when to use it), optional `license`, `compatibility` (≤500 chars), `metadata` (string map), and `allowed-tools` (experimental).
- Claude Code adds `when_to_use`, `argument-hint`, `arguments`, `disable-model-invocation`, `user-invocable`, `disallowed-tools`, `model`, `effort`, `context: fork`, `agent`, `background`, `hooks`, `paths`, `shell`. Claude Code truncates description plus `when_to_use` at 1,536 chars. claude.ai and the Skills API **reject** any key beyond the portable set, so ship the portable set only.

```yaml
---
name: <app>-browser
description: Drive the <App> browser: open sites, operate many tabs in parallel, read pages as accessibility snapshots with stable refs, click/fill/select, extract markdown and tables, group tabs, use Spaces. Use when a task needs a real browser, logged-in sessions, or several sites at once.
license: Apache-2.0
compatibility: Requires the <app> binary on PATH and the browser running or launchable.
allowed-tools: Bash(<app>:*)
metadata:
  version: "0.1.0"
---
```

Body: core loop (`snapshot -i` → act by ref → `include_snapshot` delta), Space and session rules, when to call `request_human`, and pointers to references. Keep it under 500 lines and about 5k tokens.

**Install locations** (`<app> skills install --target <client>` writes or symlinks these):

| Client | User scope | Project scope |
|---|---|---|
| Claude Code | `~/.claude/skills/<name>/SKILL.md` | `.claude/skills/<name>/SKILL.md`. Plugins use `<plugin>/skills/<name>/` and show up as `/plugin:skill`. |
| Codex | `~/.agents/skills/` (current docs); older docs say `~/.codex/skills/`, so write both or symlink | `.agents/skills/` (scanned from cwd up to the repo root). Admin scope: `/etc/codex/skills`. |
| Cursor (now "Grok Build", see 4.3) | `~/.cursor/skills/`, `~/.agents/skills/` | `.cursor/skills/`, `.agents/skills/` |
| Gemini CLI | Lists "Agent Skills" in its docs; path not verified here | n/a |
| Devin Desktop (ex-Windsurf) | Still reads `.windsurf/` rule and skill paths | n/a |

**AGENTS.md / CLAUDE.md / GEMINI.md** fallback snippet, for agents without skills: "Use the `<app>` CLI for browser tasks. Run `<app> skills get core` before first use." This is the same stub pattern agent-browser uses.

**Cursor rules.** `.cursor/rules/<app>.mdc` with frontmatter `description`, `globs`, `alwaysApply`. Use `alwaysApply: false` and a description so the agent chooses when to apply it. Plain `.md` files in that folder are ignored.

### 4.2 MCP registration: exact paths and shapes

Stdio entry everywhere: `command: "<app>", args: ["mcp"]`. HTTP entry: `url: "http://127.0.0.1:39222/mcp"` with a bearer token.

**Claude Code**
```bash
claude mcp add --scope user <app> -- <app> mcp
claude mcp add --transport http --scope user <app> http://127.0.0.1:39222/mcp --header "Authorization: Bearer $APP_TOKEN"
```
- Storage: `~/.claude.json`. Local scope is the default and sits under `projects["/path"].mcpServers`; user scope is top-level. Project scope uses `.mcp.json`:
  ```json
  {"mcpServers":{"<app>":{"command":"<app>","args":["mcp"]},
                 "<app>-http":{"type":"http","url":"http://127.0.0.1:39222/mcp","headers":{"Authorization":"Bearer ${APP_TOKEN}"}}}}
  ```
- A `url` entry without `type` is an error, because Claude Code reads it as stdio.
- Env expansion: `${VAR}` and `${VAR:-default}`.
- Timeouts: `MCP_TIMEOUT` (startup) and `MCP_TOOL_TIMEOUT`. The idle timeout defaults to 30 min on stdio and 5 min on HTTP, so `request_human` must send progress notifications.
- Also shippable as a Claude Code plugin marketplace (skills plus MCP in one), as Chrome DevTools MCP does: `/plugin marketplace add <org>/<repo>`.

**Codex** (`~/.codex/config.toml`, or project `.codex/config.toml` for trusted projects)
```toml
[mcp_servers.<app>]
command = "<app>"
args = ["mcp"]
startup_timeout_sec = 20
tool_timeout_sec = 900

[mcp_servers.<app>-http]
url = "http://127.0.0.1:39222/mcp"
bearer_token_env_var = "APP_TOKEN"
```
CLI: `codex mcp add <app> -- <app> mcp` or `codex mcp add <app> --url http://127.0.0.1:39222/mcp`. The default `tool_timeout_sec` is 60, which is too short for `request_human`.

**Cursor / Grok Build**: `~/.cursor/mcp.json` (global) or `.cursor/mcp.json` (project). Interpolation uses `${env:NAME}`, `${userHome}`, `${workspaceFolder}`.
```json
{"mcpServers":{"<app>":{"command":"<app>","args":["mcp"]},
               "<app>-http":{"url":"http://127.0.0.1:39222/mcp","headers":{"Authorization":"Bearer ${env:APP_TOKEN}"}}}}
```

**Claude Desktop**: `~/Library/Application Support/Claude/claude_desktop_config.json` (macOS) or `%APPDATA%\Claude\claude_desktop_config.json` (Windows). There is no official Linux build. One secondary source reports an MSIX-virtualized path on Windows: `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\`.
```json
{"mcpServers":{"<app>":{"command":"/absolute/path/to/<app>","args":["mcp"]}}}
```
Use an absolute path, because GUI apps do not inherit the shell PATH. A `.mcpb` Desktop Extension bundle is another route; I did not research its format.

**VS Code / Copilot**
- New portable format: `.mcp.json` at the workspace root, or `~/.copilot/mcp-config.json` (`$COPILOT_HOME`): `{"mcpServers":{"<app>":{"type":"stdio","command":"<app>","args":["mcp"],"tools":["*"]}}}`.
- Legacy editor-managed format: `.vscode/mcp.json` with `{"servers":{...},"inputs":[]}`. CLI: `code --add-mcp '{"name":"<app>","type":"stdio","command":"<app>","args":["mcp"]}'`, which writes the legacy user-profile format.

**Windsurf, now Devin Desktop**: project `.devin/mcp_config.json`, local override `.devin/mcp_config.local.json`, user `~/.config/devin/mcp_config.json`. The legacy `~/.codeium/windsurf/mcp_config.json` (with `serverUrl` for remote) is from my memory and was not confirmed in current docs. Write the `mcpServers` stdio shape to both locations.

**Zed**: `settings.json` (`zed: open settings file`; on macOS and Linux typically `~/.config/zed/settings.json`, not re-verified):
```json
{"context_servers":{"<app>":{"command":"<app>","args":["mcp"],"env":{}},
                    "<app>-http":{"url":"http://127.0.0.1:39222/mcp","headers":{"Authorization":"Bearer <token>"}}}}
```

**Gemini CLI**: `~/.gemini/settings.json` (user) or `.gemini/settings.json` (project). `command` means stdio, `url` means SSE, and **`httpUrl` means streamable HTTP**.
```json
{"mcpServers":{"<app>":{"command":"<app>","args":["mcp"],"timeout":900000,"trust":false}}}
```
CLI: `gemini mcp add -s user <app> <app> mcp` or `gemini mcp add -s user --transport http <app> http://127.0.0.1:39222/mcp -H "Authorization: Bearer ..."`. Per its docs, Gemini CLI was replaced by Antigravity CLI for free and Google One tiers on 2026-06-18.

**Installer command.** `<app> integrate [--client all|claude-code|codex|cursor|claude-desktop|vscode|devin|zed|gemini] [--scope user|project] [--http] [--dry-run]`.
- It writes or merges the entries above and installs skills.
- Merge JSON and TOML non-destructively (serde_json, toml_edit), and back up the original file first.
- Prefer each client's own CLI (`claude mcp add`, `codex mcp add`, `gemini mcp add`, `code --add-mcp`) when it is on PATH.

### 4.3 Environment changes worth knowing (Dec 2026)

- **Cursor** was renamed **Grok Build** on 2026-11-30 after the SpaceX acquisition. Its docs now live at docs.grok.com and still use `.cursor/mcp.json` "for compatibility".
- **Windsurf** docs redirect to Devin (`docs.devin.ai`).
- **Atlas** is reportedly retired (secondary sources).
- These paths are volatile. Ship the client table as data, `integrations.toml` inside the binary, so it can be updated without code changes.

---

## 5. Feasibility summary (system webviews only)

| Capability | macOS (WKWebView) | Windows (WebView2) | Linux (WebKitGTK) |
|---|---|---|---|
| Snapshot, refs, act (JS) | yes | yes | yes |
| Isolated JS world | WKContentWorld (raw handle) | CDP isolated world | WebKitScriptWorld |
| Trusted input | NSEvent synthesis (spike needed) | CDP Input (solid) | uncertain |
| Screenshot | viewport `takeSnapshot`; full page uncertain | `CapturePreview`; CDP full page | `get_snapshot` full document |
| Console and network log | JS hooks | JS hooks plus CDP (full) | JS hooks |
| Response bodies | fetch/XHR only | full via CDP | fetch/XHR only |
| Request blocking | WKContentRuleList | WebResourceRequested | UserContentFilter |
| Request mocking | fetch/XHR only | full | fetch/XHR only |
| Cookies incl. HttpOnly | wry | wry | wry |
| JS dialogs (async) | needs wry patch (not implemented) | ScriptDialogOpening plus deferral | `script-dialog` signal |
| Downloads | wry start/complete, no progress | same (native has progress via raw API) | same |
| File upload | DataTransfer or open-panel hook | DataTransfer | DataTransfer |
| Cross-origin iframes | inject all frames, IPC carries frame URL | yes | yes |
| Closed shadow DOM | no | no (CDP can pierce) | no |
| Geolocation, offline, CPU emulation | no | CDP only | no |

---

## Sources

- Local (cargo registry): `wry-0.58.2/src/lib.rs`, `wkwebview/mod.rs`, `wkwebview/class/wry_web_view_delegate.rs`, `wkwebview/class/wry_web_view_ui_delegate.rs`, `webview2/mod.rs`
- Versions checked with `cargo search`, `cargo info` and `npm view`: rmcp 3.17.0, axum 0.8.9, dom-accessibility-api 0.7.1, @playwright/mcp 0.0.88, chrome-devtools-mcp 1.17.0, agent-browser 0.45.1
- [Playwright MCP](https://github.com/microsoft/playwright-mcp)
- [Chrome DevTools MCP tool reference](https://github.com/ChromeDevTools/chrome-devtools-mcp/blob/main/docs/tool-reference.md) and [repo](https://github.com/ChromeDevTools/chrome-devtools-mcp)
- [agent-browser](https://github.com/vercel-labs/agent-browser) and [commands](https://agent-browser.dev/commands)
- [Browser Use tools](https://docs.browser-use.com/open-source/customize/tools/available.md)
- [Stagehand](https://docs.stagehand.dev/), [observe v3](https://docs.stagehand.dev/v3/references/observe), [observe v4](https://docs.stagehand.dev/v4/basics/observe.md)
- [BrowserMCP](https://github.com/BrowserMCP/mcp)
- [Opera Neon MCP connector (ghacks)](https://www.ghacks.net/2026/04/02/opera-neon-adds-mcp-connector-to-let-external-ai-tools-safely-control-live-browser-sessions/), [operaneon.com](https://operaneon.com/news/opera-neon-adds-mcp-connector-to-the-browser), [Neowin](https://www.neowin.net/news/opera-neon-now-lets-external-ai-agents-like-chatgpt-and-claude-control-your-browser/)
- [Comet background assistant (TechCrunch)](https://techcrunch.com/2025/10/02/perplexitys-comet-ai-browser-now-free-max-users-get-new-background-assistant/), [ChatGPT Atlas (Wikipedia)](https://en.wikipedia.org/wiki/ChatGPT_Atlas), [OpenHermit field guide](https://www.openhermit.com/blog/browser-ai-agents-2026), [gadgetreview on Dia](https://www.gadgetreview.com/browsers-stop-being-browsers-as-dia-and-perplexity-build-digital-assistants)
- [WebMCP updates](https://developer.chrome.com/docs/ai/webmcp/updates), [Vercel on WebMCP](https://vercel.com/blog/making-the-web-agent-native-with-webmcp)
- [MCP transports 2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
- [Claude Code skills](https://code.claude.com/docs/en/skills), [Claude Code MCP](https://code.claude.com/docs/en/mcp), [Agent Skills spec](https://agentskills.io/specification)
- [Codex MCP](https://learn.chatgpt.com/docs/extend/mcp?surface=cli), [Codex skills](https://developers.openai.com/codex/skills)
- [Cursor / Grok Build MCP](https://docs.grok.com/build/agents-window/mcp), [Cursor rules](https://cursor.com/docs/context/rules), [Cursor skills](https://cursor.com/docs/skills), [Cursor renamed Grok Build (testingcatalog)](https://testingcatalog.com/cursor-becomes-grok-build-with-a-rewritten-agents-window)
- [VS Code MCP configuration](https://code.visualstudio.com/docs/agents/reference/mcp-configuration), [Zed MCP](https://zed.dev/docs/ai/mcp), [Gemini CLI MCP](https://geminicli.com/docs/tools/mcp-server/), [Devin Desktop MCP](https://docs.devin.ai/desktop/cascade/mcp)
- [Claude Desktop local servers](https://modelcontextprotocol.io/docs/develop/connect-local-servers), [Playwright Claude Desktop guide](https://playwright.dev/mcp/clients/claude-desktop)