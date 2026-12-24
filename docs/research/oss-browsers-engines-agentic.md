# Open-source browsers, engines and agentic browsers: what to learn, adopt and avoid

Research date: 2026-12-24. Target: a Rust desktop browser on OS system webviews through `wry` (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux). It has an Arc-like UI, is agent-first, and is licensed MIT/Apache-2.0.

Scope: Ladybird, Servo/servoshell/Verso, BrowserOS, Nanobrowser, Browser Use, Firefox and Chromium. The goal is to cover all popular open-source browsers, so the survey also includes the other popular open-source browsers and agent tools: Zen, Brave, Floorp, Min, GNOME Web (Epiphany), qutebrowser, Nyxt, Helium, ungoogled-chromium, Thorium, Lightpanda, Steel, Stagehand, Playwright MCP and chrome-devtools-mcp. Arc and Dia are closed source and appear only as a product reference.

All source links point at default branches as read on the research date. Firefox links use the `mozilla-firefox/firefox` GitHub mirror. Chromium links use `chromium.googlesource.com`.

---

## 0. TL;DR

1. **Tab sleeping: copy Ladybird's design, not Firefox's or Chromium's.** Ladybird's [`TabDiscarder.cpp`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/TabDiscarder.cpp) and [`DiscardBlockers.h`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/DiscardBlockers.h) (BSD-2-Clause, so code-compatible) are a small, modern design. A bitmask of blockers is checked per discard reason. A 5 s check timer runs only while some tab is hidden. Under critical pressure it discards one tab per tick, least recently seen first, preferring a tab whose discard ends a process. Separately, it discards on inactivity after a user-set number of minutes. Add Chromium's richer blocker list on top (form interaction, notifications, capture, background title/favicon updates, PDF, DevTools). Firefox's weighting and Chromium's 2/4/6 h Memory Saver timers are the reference. Every signal maps onto system webview APIs (section 4.1).
2. **Session restore: Firefox's file rotation plus Chromium's background restore budget.** Write a compressed JSON snapshot atomically (tmp file then rename), every 15 s while active and 1 h while idle. Keep `recovery` and `recovery.bak`, a clean-shutdown file and per-upgrade backups, like [`SessionFile.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionFile.sys.mjs) and [`SessionWriter.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionWriter.sys.mjs). Restore lazily: never create a webview for a tab the user has not selected (Firefox `restore_on_demand=true`, `restore_tabs_lazily=true`). Per-tab history uses `WKWebView.interactionState` on macOS and `webkit_web_view_get_session_state` on Linux. WebView2 has no history-restore API, so restore the current URL there.
3. **Spaces equal real storage partitions, and every platform supports them.** wry `0.58.2` already exposes `with_data_store_identifier([u8;16])` (macOS 14+), `with_profile_name()` (WebView2 multi-profile) and `WebContext` data directories (WebKitGTK). Firefox containers ([`ContextualIdentityService.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/contextualidentity/ContextualIdentityService.sys.mjs)), Multi-Account Containers' site assignment ([`assignManager.js`](https://github.com/mozilla/multi-account-containers/blob/main/src/js/background/assignManager.js)) and Zen's [`ZenSpaceRoutingManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/space-routing/ZenSpaceRoutingManager.sys.mjs) show how to route URLs to spaces.
4. **Sync: a per-device, append-only, E2E-encrypted record log in a cloud folder (iCloud Drive, Dropbox, OneDrive and so on).** Model the records on Firefox Sync's BSO plus key bundle design ([`sync15/key_bundle.rs`](https://github.com/mozilla/application-services/blob/main/components/sync15/src/key_bundle.rs), MPL-2.0 Rust). Zen's typed records (`container`, `space`, `tab`, `folder`, `split`, `layout`) show how to sync spaces ([`ZenSpacesSyncModel.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncModel.sys.mjs)). Never let two devices write the same file.
5. **Agent layer: copy BrowserOS's and Nanobrowser's control-layer contracts, Browser Use's tab-ownership model and BrowserOS's code-mode `run` tool.** Use an accessibility snapshot with refs scoped to `frame:document` that fail closed. Return a cheap diff after each action and a three-part receipt (input dispatched / page reacted / expected state reached). Fence page text as untrusted with a per-call nonce. Show a working overlay with an input shield and a "take over" control. Fill credentials in the browser so the model never sees them. Per-agent tab groups and `owner` / `mark_tab(deliverable|handoff)` / `release_tabs`. Loop guards. BrowserOS is AGPL-3.0, so take ideas only. Nanobrowser (Apache-2.0), Browser Use (MIT) and Playwright's `ariaSnapshot.ts` (Apache-2.0) can be reused as code.
6. **Avoid:** forking Chromium or Gecko (BrowserOS needs about 100 GB to build), reusing GPL or AGPL code (BrowserOS, Lightpanda, qutebrowser, GNOME Web, Helium), cloud-only browsers, screenshot-first agents, extension-only agents (Nanobrowser's MV3 constraints), and trying to give WKWebView a CDP surface. WKWebView has no public CDP. Design the agent protocol around injected scripts plus native input, and use CDP only on WebView2, where `CallDevToolsProtocolMethod` exists.

---

## 1. License compatibility matrix (for a MIT/Apache-2.0 project)

| Project | License | Engine | Code reuse in our repo |
|---|---|---|---|
| Ladybird | BSD-2-Clause | LibWeb/LibJS (own engine) | **Yes** (keep notice). Best source for tab discard logic. |
| Servo | MPL-2.0 | Servo (Stylo, WebRender) | File-level OK with care (MPL files stay MPL, keep headers, publish changes to those files). |
| Verso | Apache-2.0 OR MIT | Servo | Yes, but archived 2025-10-08. Little worth taking. |
| servoshell | MPL-2.0 (in Servo repo) | Servo | File-level MPL. |
| BrowserOS (neo) | **AGPL-3.0** (+ ungoogled-chromium BSD notice) | Chromium fork | **No code.** Ideas only. Even its Rust crates are AGPL. |
| Nanobrowser | Apache-2.0 | Chrome/Edge extension | **Yes** (Apache-2.0, keep NOTICE). |
| Browser Use | MIT | Chrome via CDP | **Yes.** |
| Firefox (Gecko + front end) | MPL-2.0 | Gecko | File-level OK with care. |
| mozilla/application-services | MPL-2.0 (rc_crypto parts ISC) | n/a (Rust crates) | Crate-level reuse OK (MPL). Most interesting: `sync15`, `tabs`, `places`, `logins`. |
| mozilla/dogear (bookmark merger) | Apache-2.0 | n/a (Rust) | **Yes.** |
| Multi-Account Containers | MPL-2.0 | WebExtension | File-level OK. Mostly ideas. |
| Chromium | BSD-3-Clause | Blink/V8 | **Yes** (keep notice). Heuristics are portable. |
| Zen | MPL-2.0 | Gecko (Firefox fork) | File-level OK. Arc-like feature reference. |
| Brave (brave-core, go-sync) | MPL-2.0 | Chromium | File-level OK. |
| Floorp | MPL-2.0 | Gecko | File-level OK. |
| Min | Apache-2.0 | Electron | Yes. |
| ungoogled-chromium, Thorium | BSD-3-Clause | Chromium | Yes (patches). |
| GNOME Web (Epiphany) | **GPL-3.0** | WebKitGTK | **No code.** Good reference for WebKitGTK APIs. |
| qutebrowser | **GPL-3.0** | QtWebEngine | No code. |
| Helium | **GPL-3.0** | Chromium | No code. |
| Nyxt | BSD-3-Clause | WebKitGTK / Electron | Yes, but it is Common Lisp. |
| Lightpanda | **AGPL-3.0** | Own headless engine (Zig) | No code. |
| Steel browser | Apache-2.0 | Chromium (Puppeteer) | Yes. |
| Stagehand | MIT | Playwright/CDP | Yes. |
| Playwright / Playwright MCP | Apache-2.0 | n/a | **Yes.** `packages/injected/src/ariaSnapshot.ts` and `roleUtils.ts` are prime reuse candidates. |
| chrome-devtools-mcp | BSD-3-Clause | n/a | Yes. |
| wry | Apache-2.0 OR MIT | system webviews | Yes (our base). |
| rmcp (official Rust MCP SDK) | Apache-2.0 (MIT for some older contributions) | n/a | Yes. |
| rrweb | MIT | n/a | Yes. DOM recording for demos and replays. |
| automerge / loro | MIT | n/a | Yes, if we ever need CRDTs. |
| keyring-rs / security-framework | Apache-2.0 / MIT | n/a | Yes, for the vault. |

MPL-2.0 rule of thumb: copying an MPL file keeps that file under MPL-2.0. Keep its header, mark our modifications, and make the source of those files available. Combining with MIT/Apache code is allowed (MPL-2.0 section 3.3). Keep MPL code in its own module or crate, such as `crates/third_party/mpl/`, so the boundary is obvious.

---

## 2. Per-browser profiles

### 2.1 Ladybird

- **License:** BSD-2-Clause. **Engine:** its own (LibWeb rendering, LibJS JavaScript, LibWasm, LibGfx, LibMedia, LibTLS/LibCrypto, LibHTTP, LibIPC, LibCore). **Status:** alpha, Linux and macOS (Windows through WSL2). The `UI/` directory currently holds only the Qt frontend.
- **Process architecture** ([`Documentation/ProcessArchitecture.md`](https://github.com/LadybirdBrowser/ladybird/blob/master/Documentation/ProcessArchitecture.md)):
  - UI (`ladybird`) and Hub (`ladybird-hub`). Hub launches every helper and owns cookies, web storage and permissions.
  - Compositor (`ladybird-gpu`), so renderers need no GPU access.
  - WebContent (`ladybird-render`): site-isolated, sandboxed. The process decision is made in `CanonicalNavigable::process_to_host()`. `about:settings` → Memory chooses whether tabs share a process per origin or per site.
  - **RequestServer** per browsing session plus top-level site. It is sandboxed to that site's cache directory and asks Hub for cookies on every request. It shuts down when idle.
  - **ImageDecoder** per session and site. A process releases its decoder after **30 s** with nothing to decode.
  - Media, Audio, Camera, ScreenCapture, VideoDecoder and WebRTC helpers.
  - Hub keeps **one spare WebContent process** ready for the next tab.
  - Sandboxing: seccomp and Landlock on Linux, Seatbelt on macOS, a restricted token and job object on Windows. Policies live in `Services/*/SandboxPolicy.h` and are applied twice (Hub's `Sandbox::prepare_launch()` and the helper's `apply_sandbox()`).
  - IPC is defined in `.ipc` files, for example `Services/Hub/HubServer.ipc`.
- **Notable features in `Libraries/LibWebView/`** ([listing](https://github.com/LadybirdBrowser/ladybird/tree/master/Libraries/LibWebView)):
  - `TabDiscarder`, `DiscardBlockers`, `TabPerformanceMonitor`, `TabPerformanceStats`, `TabIndicators`, `ProcessMonitor`, `ProcessResponsiveness`.
  - `HeadlessWebView`, `WebDriverBiDi*`.
  - WebExtensions support in progress (`ExtensionTabs`, `ExtensionWebRequests`, `ExtensionCookies`, `ExtensionSidebar`...).
  - `Omnibox`, `AutocompleteRanker`, `HistoryStore`, `FaviconStore`, `DownloadStore`, `PageTranslation`, `ContentBlocking`, `PermissionManager`, `PictureInPictureManager`, `MediaSessionCoordinator`, `NotificationManager`, `CrashReport*`, `SiteCompatibility`, `WebCompatReport`, `Profile`, `BrowsingSession`, `CookieJar`, `StorageJar`.
- **Tab discarding (the key finding):**
  - [`TabDiscarder.cpp`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/TabDiscarder.cpp) runs a repeating 5 s timer. The timer stops when no tab is hidden and restarts through `did_hide_a_tab()`.
  - Under `MemoryPressure::Critical` it discards **one tab per check**. It picks the least recently seen tab, but prefers the least recently seen tab whose discard **ends a process** (`discarding_ends_a_process()`). Memory comes back as processes exit, so the next tick re-checks pressure.
  - The memory-pressure discard requires the tab to have been hidden for **10 min** (`minimum_time_hidden_under_memory_pressure`).
  - Separately, inactivity discard happens after `tab_settings().discard_hidden_tabs_after_minutes` (0 disables it).
  - Blockers ([`ViewImplementation.cpp`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/ViewImplementation.cpp), `discard_blockers()`):
    - always: `NotRestorable`, `Visible`, `Pinned`, `CurrentTabOfWindow`, `Loading`, `Crashed`, `DevToolsConnected`, `UserEdits`, `AwaitingPermissionPrompt`.
    - activity, skipped when the user explicitly asks to unload: `PlayingAudio`, `RecentlyPlayedAudio` (60 s), `CapturingAudio`/`CapturingVideo`, `UsingLocation`, `SharingDisplay`, `OwnsAView` (for example PiP).
    - inactivity only: `ChangedTitleWhileHidden`, `ChangedFaviconWhileHidden`, `MayShowNotifications`.
  - A comment notes that `beforeunload` is **not** used as a signal, because many pages register it unconditionally.
  - Before discarding, it saves session-history entry state (scroll and similar) with a 1 s budget (`time_to_save_session_history_entry_states`).
- **Performance and memory techniques:** per-site helper processes that idle out, a spare renderer, shared-memory bitmaps from ImageDecoder, decoder release after 30 s.
- **Sync and backup:** none yet.
- **Agent and automation hooks:** WebDriver BiDi in-tree (`WebDriverBiDi.cpp`, `WebDriverBiDiNetwork*.cpp`) and `HeadlessWebView`.
- **Adopt:**
  - **P0** Port `TabDiscarder` and `DiscardBlockers` logic (feasible on all three webviews, see section 4.1).
  - **P1** "Prefer the discard that ends a process". Feasible on WebView2 (`GetProcessExtendedInfos`). Partly feasible elsewhere: on macOS, use the WebContent PID if obtainable, otherwise skip.
  - **P2** Idle teardown of helpers (we do not own the helpers, but we can close idle background webviews and their partitions).
- **Avoid:** embedding Ladybird today. It is alpha, and our premise is system webviews.

### 2.2 Servo, servoshell and Verso

- **License:** MPL-2.0. **Engine:** Servo (Rust; Stylo CSS, WebRender, its own layout, SpiderMonkey JS).
- **Embedding API:** [`components/servo/`](https://github.com/servo/servo/tree/main/components/servo) contains `servo.rs`, `webview.rs`, [`webview_delegate.rs`](https://github.com/servo/servo/blob/main/components/servo/webview_delegate.rs), [`site_data_manager.rs`](https://github.com/servo/servo/blob/main/components/servo/site_data_manager.rs), `user_content_manager.rs` (user scripts), `network_manager.rs` and `javascript_evaluator.rs`.
  - The `WebViewDelegate` callbacks show what a good embedder API looks like: `notify_url_changed`, `notify_page_title_changed`, `notify_load_status_changed`, `notify_favicon_changed`, `notify_history_changed`, `notify_crashed`, `notify_media_session_event`, `request_navigation`, `request_unload`, `request_create_new`, `request_permission`, `request_authentication`, `show_notification`, `show_console_message`, `notify_accessibility_tree_update`, `load_web_resource` (request interception).
  - `SiteDataManager` lists sites with stored data by storage type (cookies, localStorage, sessionStorage) at eTLD+1 granularity.
  - The Servo Book says embedding is "still ongoing". API docs are at [doc.servo.org/servo](https://doc.servo.org/servo/).
- **servoshell:** [`ports/servoshell`](https://github.com/servo/servo/tree/main/ports/servoshell), built on winit and egui (`desktop/app.rs`, `gui.rs`, `headed_window.rs`, `headless_window.rs`, `webview_widget.rs`, `webxr.rs`).
- **WebDriver:** [`components/webdriver_server`](https://github.com/servo/servo/tree/main/components/webdriver_server).
- **Memory:** `components/profile` and `components/malloc_size_of` give per-component memory reports, the basis of an `about:memory`-style page.
- **Verso** ([repo](https://github.com/versotile-org/verso)): Apache/MIT, **archived 2025-10-08**. It explored a multi-view and multi-window browser on Servo and a Tauri runtime ([`tauri-runtime-verso`](https://github.com/versotile-org/tauri-runtime-verso)). It shut down because it "was unable to keep pace" with Servo with limited people and funding. **Lesson:** an embedder that tracks a moving engine needs dedicated staff. System webviews avoid this: the OS ships the engine.
- **Servo policy note:** Servo has a "No AI" contribution policy ([book.servo.org/policy/ai-usage.html](https://book.servo.org/policy/ai-usage.html)), which matters if we ever upstream to it.
- **Adopt:**
  - **P1** Model our internal `TabEngine` trait on Servo's `WebViewDelegate` surface (one event enum per signal), so a future Servo backend can plug in.
  - **P2** A `SiteDataManager`-style "Manage site data per Space" panel. Feasible: `WKWebsiteDataStore.fetchDataRecords`, WebView2 `ClearBrowsingData*`, WebKitGTK `webkit_website_data_manager_fetch`.
- **Avoid:** shipping a Servo backend before it is "consumable as a webview library".

### 2.3 BrowserOS (neo)

- **License:** AGPL-3.0 (copyright Felafax, Inc.) plus an ungoogled-chromium notice, and a CLA. **Engine:** Chromium fork. The browser is C++/Python patches; the agent stack is TypeScript, React and Rust. Building needs about 100 GB of disk. ([repo](https://github.com/browseros-ai/BrowserOS))
- **Notable features:**
  - Agents act in the user's signed-in sessions. Each agent gets **its own tab group**, and several agents run in parallel.
  - **Live step view and replay** of past sessions.
  - **Hand-off:** when an agent hits a login or other blocker, the user is notified, helps, and the agent continues.
  - Pages are read as compact text rather than screenshots. Its own benchmark claims about 102 s and 21.6k tokens per task, against about 192 s and 29.4k for chrome-devtools-mcp.
  - One-click import from Chrome; Chrome extensions keep working.
  - **"Connected agents" board:** one click writes a `browseros-neo` entry into the MCP config of Claude Code, Codex, Cursor, OpenCode, Antigravity, VS Code and Zed, and migrates older entries. Claude Desktop gets a one-file extension.
  - Local-only sessions, screenshots and history. Anonymous telemetry can be turned off.
  - A schedules feature (`agent/apps/server/src/lib/schedules`), managed third-party MCP integrations (`agent/apps/app/modules/mcp`), and skills (`agent/apps/claw-app/components/skills`, "Make skill" from a run).
- **MCP server:** `http://127.0.0.1:9200/mcp` (port configurable) ([docs](https://docs.browseros.com/neo/mcp)). By default it exposes **one tool, `run`**, which executes JS against a `browser` SDK (code mode). The full tool set lives in [`agent/packages/browser-mcp/src/tools/registry.ts`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/registry.ts): `tabs, tab_groups, history, navigate, snapshot, diff, act, download, upload, read, grep, screenshot, pdf, wait, windows, evaluate, run`.
- **How notable features are implemented (ideas only, AGPL):**
  - **Snapshot and refs:** [`tools/snapshot.ts`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/snapshot.ts) returns "an indented accessibility tree" in which each actionable element carries `[ref=eN]`, with iframes stitched inline. [`crates/browseros-core/src/snapshot/refs.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/snapshot/refs.rs) scopes refs to a synthesized document identity `frame_id:loader_id`. A new document starts fresh ref assignment, so stale refs cannot hit the wrong node.
  - **Diff after action:** [`snapshot/diff.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/snapshot/diff.rs) is a bounded line diff. It uses an LCS table capped at `MAX_TABLE_CELLS = 1 << 22` and falls back to Myers search capped at `MAX_SEARCHED_EDITS = 1000`. The agent reads what changed instead of re-dumping the tree.
  - **Untrusted fences:** [`tools/trust-boundary.ts`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/trust-boundary.ts) wraps page text in `[UNTRUSTED_PAGE_CONTENT nonce=<random> origin=...]`, so a page cannot forge the closing marker.
  - **Working overlay:** [`overlay.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/overlay.rs) draws "neo is working on this page" from a script in an **isolated world**, so page scripts cannot see or forge it. A **shield** blocks the human's input while the agent works, and a "take over" path lets them grab control. The agent's own trusted input is wrapped in `yield_input`/`resume_input`. The overlay disposes itself when heartbeats stop.
  - **Settle detection:** [`settle.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/settle.rs) installs a MutationObserver counter and reads it in the same call, so a navigation cannot freeze the counter at zero. Readiness means "the counter stopped moving". It documents the known gap that MutationObserver does not cross iframes or shadow roots.
  - **Page signals:** [`page_signals.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/page_signals.rs) keeps a console ring (50 entries), alert notes (10) and document marks, so an action's effects (navigations, console errors, dialogs) can be told apart from earlier ones.
  - **Credentials:** [`credential_routing.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/credential_routing.rs) and `payment_card_routing.rs` route password and card fill through a custom `Passwords` CDP domain added to Chromium. The browser fills; the agent only asks.
  - **Destructive-op coordination:** [`close_lease.rs`](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/close_lease.rs) binds loopback UDP on the browser port as an exclusive lease, so two clients (HTTP and stdio) cannot close windows concurrently.
  - **Evals:** `agent/tools/neo-evals` has a grader, judge, leak-check, budgets and Docker images, plus `neo-viewer` for replays.
- **Performance and memory:** inherits Chromium's. Agent efficiency comes from text snapshots and diffs.
- **Sync and backup:** relies on Chromium and Chrome import. Local-first.
- **Adopt (ideas):**
  - **P0** ref-scoped snapshots, diff, untrusted fences, overlay with shield and take-over, per-agent tab group, credential routing, one-click MCP config writer.
  - **P1** code-mode `run` tool, replay viewer, evals harness.
  - **P2** schedules, "make skill from run".
- **Avoid:** any code copy (AGPL), a Chromium fork, telemetry on by default.

### 2.4 Nanobrowser

- **License:** Apache-2.0. **Engine:** none of its own; it is a Chrome/Edge MV3 extension (WXT) using `chrome.debugger` (CDP) with Puppeteer as frame manager. ([repo](https://github.com/nanobrowser/nanobrowser), [`AGENTS.md`](https://github.com/nanobrowser/nanobrowser/blob/master/AGENTS.md))
- **Two generations:**
  - **v0.1.x** (for example tag `v0.1.13`): a multi-agent **Planner + Navigator** design in `chrome-extension/src/background/agent/agents/planner.ts` and `navigator.ts`, orchestrated by `executor.ts`. The DOM was extracted by `chrome-extension/public/buildDomTree.js` with numbered highlight indices, an approach inherited from Browser Use. It added guardrails (`services/guardrails/sanitizer.ts`, `patterns.ts`) and a URL firewall (`packages/storage/lib/settings/firewall.ts`).
  - **v0.3.0 (current):** a rewrite with **one agent, one loop** ([`src/agent/loop.ts`](https://github.com/nanobrowser/nanobrowser/blob/master/src/agent/loop.ts)) on top of a **deterministic browser control layer** (`src/browser-control/`). The layer contains no model and stays inside the extension: no CLI, daemon or remote CDP. Outside access is planned through an MCP bridge only.
- **Notable features:**
  - Side-panel chat; parallel tasks, each in its own tab group.
  - Ask and Auto modes, plus per-site Allow/Ask/Block.
  - Per-chat model and reasoning effort. Cloud providers (Anthropic, OpenAI, Gemini, Bedrock, OpenRouter, Grok, DeepSeek, Mistral, any OpenAI-compatible endpoint) and local ones (Ollama, LM Studio, llama.cpp, vLLM), all through the Vercel AI SDK.
  - Attachments, file upload, saving results as CSV or Markdown, `/` prompt shortcuts, voice input.
  - Automatic compaction that keeps the user's messages verbatim; chat history with edit-and-rerun; Markdown export.
- **How it is implemented** (the control-layer invariants in `AGENTS.md`):
  1. Act on the node the agent was shown.
  2. **Refs fail closed:** valid only for the document they were seen in and only if shown.
  3. The layer never resends input.
  4. No hidden substitution.
  5. **Three outcomes reported separately:** input dispatched, page reacted, expected state reached.
  6. Observation is read-only.
  7. Degrade loudly (truncation is stated).
  8. Bounded budgets for everything.
  9. Disposable state across worker restarts and navigations.
  10. No model inside the layer.
  11. **Consequential actions need a person:** submit, pay, delete and page script.
  - Before acting, it checks that the target is visible, stable, enabled and not covered.
  - **Redaction:** [`src/browser-control/core/redact.ts`](https://github.com/nanobrowser/nanobrowser/blob/master/src/browser-control/core/redact.ts) replaces every typed or set value with `‹redacted, N characters›` in audit logs. Secrets shorter than 6 characters are not searched for (`MIN_FILTERED_SECRET = 6`).
  - **Loop guards:** [`src/agent/guards.ts`](https://github.com/nanobrowser/nanobrowser/blob/master/src/agent/guards.ts) sets `REPEAT_WINDOW = 6`, `REPEAT_LIMIT = 3`, `NO_EFFECT_NUDGE = 2`, `NO_EFFECT_STOP = 3` and `ERROR_STOP = 5`. A nudge is attached to the tool result; a stop ends the run with one salvage call.
  - **URL policy:** `src/browser-control/core/url-policy.ts`. **Navigation guard:** `navigation-guard.ts`. **Per-tab lock:** `lock.ts`.
  - **Permission model:** reading and moving never ask. Detected writes ask in Ask mode. Payments, access grants, secret input and page `prompt()` **always** go to the user, with no Approve option. No agent call can change these settings.
- **Sync and backup:** IndexedDB only (`src/store/`).
- **Adopt:**
  - **P0** the 11 invariants as our agent-layer contract, the three-outcome receipt, the permission tiers, redaction and loop guards. The code is Apache-2.0, so `guards.ts` and `redact.ts` can be ported directly with attribution.
- **Avoid:** an extension-only architecture. We own the browser, so the control layer should live in Rust with a tiny injected probe.

### 2.5 Browser Use

- **License:** MIT. **Engine:** Chrome or Chromium through CDP (local, the user's open Chrome, a copied profile, or a cloud browser). ([repo](https://github.com/browser-use/browser-use))
- **Current design (v1.x):** "the model, a REPL and CDP". The model writes Python cells, a persistent REPL runs them against helpers from [browser-harness](https://github.com/browser-use/browser-harness) plus raw `cdp(...)`, and `finish(result)` ends the run. It is built on Pydantic AI.
- **Notable features:**
  - Browser modes: `Browser()` (cloud), `Browser('chromium')` (fresh profile), `Browser('chrome')` (your logins), `Browser('chrome', profile='Work')` (a copy of a profile).
  - **MCP:** `browser-use --mcp` exposes a single `browser_exec` tool ([`browser_use/mcp/cli_mcp.py`](https://github.com/browser-use/browser-use/blob/main/browser_use/mcp/cli_mcp.py)).
  - **CLI with heredocs** and **skills** ([`skills/browser-use/SKILL.md`](https://github.com/browser-use/browser-use/blob/main/skills/browser-use/SKILL.md), installed with `browser-use skill install`). Optional per-site **domain skills** (`BH_DOMAIN_SKILLS=1`).
  - `sensitive_data` with `type_secret()` redaction; `allowed_domains`/`prohibited_domains`/`block_ip_addresses`.
  - Structured output (`output_model_schema`), a judge, web search, captcha solving and proxy rotation (cloud).
- **How notable features are implemented:**
  - **Tab ownership for parallel agents** (from the SKILL file): the first command opens a **background** tab, never the person's. `list_tabs()` shows `owner`: `"you"`, `None` (the person's; `switch_tab()` takes it) or `"taken"` (another agent's, off limits). Each agent sets `BH_OWNER=<name>`. `mark_tab(tab, "deliverable"|"handoff")` marks tabs the person should keep or act in now. `release_tabs()` closes unmarked tabs the agent opened and gives back borrowed ones. Nothing closes by itself. Tabs are titled with a marker prefix plus a session name. Pages that require focus are handled with `Emulation.setFocusEmulationEnabled` instead of stealing focus.
  - **Element finding:** prefer `Accessibility.getFullAXTree`, then `DOM.getBoxModel` to get the centre point, then `click_at_xy`, then verify with a targeted JS check. HTML or screenshots are fallbacks.
  - **Domain canonicalization done right:** [`browser_use/domains.py`](https://github.com/browser-use/browser-use/blob/main/browser_use/domains.py) parses URLs the way WHATWG does. It applies UTS46/IDNA2008 punycode, normalizes IPv4 forms (`0x7f.1` to `127.0.0.1`), resolves dot segments (`/docs/../admin` matches `/admin`) and canonicalizes globs.
  - **Network idle:** [`browser_use/repl/network_idle.py`](https://github.com/browser-use/browser-use/blob/main/browser_use/repl/network_idle.py) ignores worker scripts and out-of-process iframes, which never finish on the tab's session.
  - **Profile copy:** [`browser_use/browser/local.py`](https://github.com/browser-use/browser-use/blob/main/browser_use/browser/local.py) copies a Chrome profile, skipping files that are large, rebuilt by Chrome, or owned by a running Chrome.
- **Adopt:**
  - **P0** the tab ownership model, background-only agent tabs, `deliverable`/`handoff` marks, the title marker (render it as a sidebar badge rather than a title change), and URL canonicalization for allow/deny lists (port `domains.py` logic to Rust with `url` + `idna`).
  - **P1** a single code-mode MCP tool beside discrete tools, and installable skills with per-site skills.
- **Avoid:** cloud-first defaults and telemetry on by default.

### 2.6 Firefox (reference)

- **License:** MPL-2.0. **Engine:** Gecko.
- **Notable features in the current tree:**
  - Vertical tabs (`sidebar.verticalTabs`).
  - **Tab groups** (`browser.tabs.groups.enabled`), with "smart" ML-suggested grouping (`browser.tabs.groups.smart.*`).
  - **Split view** (`browser.tabs.splitView.enabled`, [`tabsplitview.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/content/tabsplitview.mjs), [`TabSplitViewState.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabSplitViewState.sys.mjs)).
  - Tab notes (`tabnote-menu.mjs`), tab hover previews (`tab-hover-preview.mjs`), "Unload tab" in the context menu (`browser.tabs.unloadTabInContextMenu`).
  - Containers (`privacy.userContext.enabled=true`), Firefox Sync, and session restore.
- **Tab unloading** ([`TabUnloader.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs)):
  - **Triggers:** the native low-memory watcher calls `unloadTabAsync()`. Watchers:
    - macOS: [`xpcom/base/AvailableMemoryWatcherMac.cpp`](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherMac.cpp), driven by dispatch memory-pressure events and polling every `browser.lowMemoryPollingIntervalMS = 10000`. `browser.lowMemoryResponseMask`: bit 1 unloads tabs, bit 2 fires the internal memory-pressure notification.
    - Windows: [`AvailableMemoryWatcherWin.cpp`](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherWin.cpp).
    - Linux: [`AvailableMemoryWatcherLinux.cpp`](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherLinux.cpp).
  - `browser.tabs.unloadOnLowMemory` defaults to true on macOS and Windows and false on Linux ([`firefox.js`](https://github.com/mozilla-firefox/firefox/blob/main/browser/app/profile/firefox.js)).
  - **Weights:** `NEVER_DISCARD = 100000` for selected, `undiscardable`, PiP, playing media, WebRTC and private windows. Pinned adds 2.
  - **Freshness filter:** `browser.tabs.min_inactive_duration_before_unload = 600000` (10 min).
  - **Order:** sort by weight, then `lastAccessed`. Then **resource reweighting** with `ChromeUtils.requestProcInfo()`:
    - Per-frame memory is the process memory divided by (top-level frames × 2 + subframes).
    - Tabs that exclusively own several processes get an extra penalty.
    - Tabs are ranked by unique processes and by memory, then combined.
    - The top `MIN_TABS_COUNT = 10` most-important tabs are excluded from reweighting.
  - It unloads **one tab per call** and refuses concurrent runs (`_isUnloading`).
  - Zen patches it to iterate all spaces' tabs and to protect its "zen mode" tabs ([patch](https://github.com/zen-browser/desktop/blob/dev/src/browser/components/tabbrowser/TabUnloader-sys-mjs.patch)).
- **Session store** ([`browser/components/sessionstore/`](https://github.com/mozilla-firefox/firefox/tree/main/browser/components/sessionstore)): see section 4.2.
- **Containers:** see section 4.3. **Sync:** see section 4.4.
- **Agent and automation hooks:** WebDriver BiDi (Marionette/Remote Agent, `remote/`), `UserContextManager.sys.mjs` for mapping BiDi user contexts to containers.
- **Adopt:**
  - **P0** session file rotation and timing, lazy restore, the privacy rules (no password fields, `privacy_level`), and the per-tab undo-close cap (`browser.sessionstore.max_tabs_undo = 25`, `max_windows_undo = 5`).
  - **P1** process and memory reweighting where per-tab memory is knowable (WebView2).
  - **P1** the shape of Multi-Account Containers' site assignment.
- **Avoid:** Firefox's pref sprawl. Ship two or three modes, not 20 prefs.

### 2.7 Chromium (reference)

- **License:** BSD-3-Clause. **Engine:** Blink/V8.
- **Memory Saver and discarding:** [`chrome/browser/performance_manager/policies/`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/). Details in section 4.1.
  - **Eligibility** ([`discard_eligibility_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc)): returns `kEligible`, `kProtected` or `kDisallowed`, with about 30 `CannotDiscardReason` values ([`cannot_discard_reason.h`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/cannot_discard_reason.h)).
  - **Proactive timers** ([`memory_saver_mode_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc)): a per-tab timer starts when a tab is hidden. `kConservative` is 6 h with at most 5 revisits, `kMedium` 4 h / 15, `kAggressive` 2 h / 15. The timer callback re-arms for the remainder if the machine slept.
  - **Urgent discarding** ([`urgent_page_discarding_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/urgent_page_discarding_policy.cc)): one page per critical pressure event on desktop. On ChromeOS it discards until a reclaim target is met. On Windows, the `kDiscardOnCommitLimit` variant watches available commit charge. `kSustainedPMUrgentDiscarding` keeps discarding on a timer while pressure persists.
  - **Selection and footprint** ([`page_discarding_helper.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/page_discarding_helper.cc)): candidates are sorted by importance. Footprint is the process RSS split evenly across frames, with a default of `MiB(80)` when not yet measured.
  - Also in this directory: **freezing** ([`components/performance_manager/freezing`](https://chromium.googlesource.com/chromium/src/+/main/components/performance_manager/freezing/)), frame throttling, and the legacy `chrome/browser/resource_coordinator/tab_lifecycle_unit.cc`.
- **Session restore:**
  - [`components/sessions/core/command_storage_backend.cc`](https://chromium.googlesource.com/chromium/src/+/main/components/sessions/core/command_storage_backend.cc) writes an append-only **command log**, not snapshots. Files are named `Session_<µs timestamp>`, `Tabs_<timestamp>` and `Apps_<timestamp>` in `Sessions/`. Each starts with an `SSNS` header (version 3 has a marker; version 5 is encrypted with OSCrypt). Command id 255 is an `InitialStateMarker` that delimits a full-state snapshot, followed by deltas.
  - Saves are coalesced with `kSaveDelay = 2500 ms` ([`command_storage_manager.cc`](https://chromium.googlesource.com/chromium/src/+/main/components/sessions/core/command_storage_manager.cc)). The file is rebuilt from current state periodically (`kWritesPerReset = 250`).
  - **Background restore budget** ([`background_tab_loading_policy.h`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/background_tab_loading_policy.h)): load between 4 (`kMinTabsToLoad`) and 20 (`kMaxTabsToLoad`) restored background tabs. Skip tabs unused for over 30 days (`kMaxTimeSinceLastUseToLoad`). Run 1 to 4 loads at a time, one per 2 CPU cores. Stop when free memory falls below 150 MB. Order by a score: category signals plus an age term in [0,1) ([`background_tab_loading_policy_helpers.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/background_tab_loading_policy_helpers.cc)).
- **Tab groups:** [`components/tab_groups/tab_group_visual_data.h`](https://chromium.googlesource.com/chromium/src/+/main/components/tab_groups/tab_group_visual_data.h) (title, color, collapsed) and [`chrome/browser/ui/tabs/tab_strip_model.h`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/ui/tabs/tab_strip_model.h).
  - **Saved tab groups** ([`components/saved_tab_groups`](https://chromium.googlesource.com/chromium/src/+/main/components/saved_tab_groups/)) sync through [`saved_tab_group_specifics.proto`](https://chromium.googlesource.com/chromium/src/+/main/components/sync/protocol/saved_tab_group_specifics.proto). Groups and tabs are separate entities keyed by GUID, with positions.
- **Profiles:** [`chrome/browser/profiles/profile_manager.h`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/profiles/profile_manager.h). Each profile is a directory with its own cookies, storage, extensions and sync account, and profile metadata lives in `Local State`. Arc's Spaces sit on Chromium profiles.
- **Sync:** client-side [`components/sync/model/data_type_sync_bridge.h`](https://chromium.googlesource.com/chromium/src/+/main/components/sync/model/data_type_sync_bridge.h) (one bridge per data type) talks to the server protocol in [`sync.proto`](https://chromium.googlesource.com/chromium/src/+/main/components/sync/protocol/sync.proto). Open tabs on other devices ("Sessions") use [`session_specifics.proto`](https://chromium.googlesource.com/chromium/src/+/main/components/sync/protocol/session_specifics.proto): one header entity per device plus one entity per tab. Encryption uses Nigori keys (keystore by default, a custom passphrase for E2E).
- **Adopt:**
  - **P0** the eligibility reason list, Memory Saver's per-tab timer mechanics (including the sleep-aware re-arm), and the background restore budget.
  - **P1** saved-tab-group entity modelling (group and tab entities with fractional positions).
  - **P2** a freeze tier (WebView2 only).
- **Avoid:** a command log for sessions (snapshots are simpler at our scale) and coupling sync to an account server.

### 2.8 Zen (the open-source Arc-like browser)

- **License:** MPL-2.0. **Engine:** Gecko (Firefox fork). About 46k stars. ([repo](https://github.com/zen-browser/desktop), feature code in [`src/zen/`](https://github.com/zen-browser/desktop/tree/dev/src/zen))
- **Arc equivalents, with implementation pointers:**
  - **Spaces** (`spaces/ZenSpaceManager.mjs`, `ZenSpace.mjs`, `ZenSpaceCreation.mjs`, `ZenGradientGenerator.mjs`, swipe between spaces in `ZenSpacesSwipe.mjs`). Each space is bound to a Firefox container.
  - **Space lock:** [`ZenSpaceLock.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpaceLock.sys.mjs) hides locked spaces until the user authenticates with the OS account. One authentication unlocks all.
  - **Essentials** (pinned across spaces) and **pinned tabs that reset to their pinned URL** ([`ZenPinnedTabManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/tabs/ZenPinnedTabManager.mjs) `resetPinnedTab`, a "changed" indicator, a context menu showing the pinned URL).
  - **Folders** (`folders/ZenFolders.mjs`) and **live folders** ([`ZenLiveFoldersManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/live-folders/ZenLiveFoldersManager.sys.mjs)): RSS, GitHub pull requests and GitHub issues as auto-refreshing folders. Fetches are rescheduled after the machine wakes, and the provider config syncs while fetch bookkeeping stays device-local.
  - **Glance** = Arc Peek: [`ZenGlanceManager.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/glance/ZenGlanceManager.mjs) opens a preview overlay tab with an arc animation and can be promoted to a full tab.
  - **Space routing** = Arc's Air Traffic Control: [`ZenSpaceRoutingManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/space-routing/ZenSpaceRoutingManager.sys.mjs) checks routes in order with `matchType` `contains` / `equal-to` / `regex` (case-insensitive). The target is a space, the most recent space, or the little window, with a separate default for external links. A loop guard stops a routed tab from being re-routed.
  - **Little window** = Little Arc: `little-window/ZenLittleWindow.sys.mjs` remembers its size per screen.
  - **Split view** (`split-view/ZenViewSplitter.mjs`), **compact mode** (`compact-mode/ZenCompactMode.mjs`), **Boosts** (per-site CSS/JS, `boosts/`), a **command bar** built on urlbar providers (`urlbar/ZenUBActionsProvider.sys.mjs`, `ZenUBSpacesProvider.sys.mjs`, `ZenUBResultsLearner.sys.mjs`), the **tab renamer**, **mods** (themes), and a **media controller**.
  - **Session:** [`sessionstore/ZenSessionManager.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sessionstore/ZenSessionManager.sys.mjs) stores its own "sidebar" object (tabs, groups, folders, split views) in a `JSONFile`, with a debounced backup regeneration. `ZenWindowSync.sys.mjs` keeps windows consistent.
- **Spaces sync:** [`sync/ZenSpacesSync.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSync.sys.mjs) and [`ZenSpacesSyncModel.sys.mjs`](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncModel.sys.mjs) form a custom Firefox Sync engine.
  - Record kinds: `container`, `space`, `tab`, `folder`, `split`, `layout`.
  - Outgoing records are pure projections of session data. The tracker diffs projections against the last uploaded snapshot and only bumps the score on real change.
  - "Never delete user data on an engine wipe".
  - Containers are mapped to a GUID per device (`guidForContextId`), with fixed `builtin-N` GUIDs for the default containers.
  - Favicons are normalized so per-process wrappers are not synced.
  - Normal (non-pinned) tabs sync only when `zen.spaces-sync.normal-tabs` is enabled.
- **Adopt (ideas; MPL file reuse is possible, but it is Gecko chrome JS):**
  - **P0** pinned-tab reset, the space-routing rule model, Glance/Peek semantics, sync record kinds and the "never delete on wipe" rule.
  - **P1** space lock with OS authentication (`LocalAuthentication` on macOS, Windows Hello), live folders, little window.
  - **P2** Boosts (per-site user scripts and CSS through wry initialization scripts).

### 2.9 Other popular open-source browsers (brief)

| Browser | License / engine | What is worth learning | Adopt |
|---|---|---|---|
| **Brave** ([brave-core](https://github.com/brave/brave-core)) | MPL-2.0 / Chromium | Shields (adblock in Rust: [`adblock-rust`](https://github.com/brave/adblock-rust), MPL-2.0); **Sync without accounts**: a "sync chain" joined with a 24-word code, Chromium sync protocol against its own server [`brave/go-sync`](https://github.com/brave/go-sync) (MPL-2.0), with client-side encryption; Leo AI side panel; vertical tabs. | **P1** use `adblock-rust` through content rule lists (WKContentRuleList on macOS, WebView2 `WebResourceRequested`, WebKitGTK `WebKitUserContentFilterStore`). **P1** a code-phrase device pairing UX for sync. |
| **Floorp** ([repo](https://github.com/Floorp-Projects/Floorp)) | MPL-2.0 / Gecko | Workspaces, a panel sidebar (web panels), split view, a mouse-gesture and keyboard-shortcut editor. | **P2** web panels in the sidebar. |
| **Min** ([repo](https://github.com/minbrowser/min)) | Apache-2.0 / Electron | "Tasks" (lightweight spaces), a minimal UI, built-in reader mode, full-text history search. | **P1** full-text history search over page text (SQLite FTS5). |
| **GNOME Web / Epiphany** ([repo](https://github.com/GNOME/epiphany)) | GPL-3.0 / WebKitGTK | The reference for **WebKitGTK session state** (`webkit_web_view_get_session_state` / `restore_session_state`), web apps, and adblock through `WebKitUserContentFilterStore`. | Ideas only (GPL). |
| **qutebrowser** | GPL-3.0 / QtWebEngine | Keyboard-first, hint mode for links, userscripts. | **P1** link hints (also usable as agent refs). Ideas only. |
| **Nyxt** ([repo](https://github.com/atlas-engineer/nyxt)) | BSD-3 / WebKitGTK | Fully programmable, buffer-based, history tree. | **P2** history tree view. |
| **Helium** ([repo](https://github.com/imputnet/helium)) | GPL-3.0 / Chromium | Privacy-first ungoogled base, uBlock Origin built in, no telemetry. | Ideas only. |
| **ungoogled-chromium / Thorium** | BSD-3 / Chromium | Patch-series maintenance and de-googling; Thorium compiler optimizations. | Not applicable (no engine). |
| **Lightpanda** ([repo](https://github.com/lightpanda-io/browser)) | AGPL-3.0 / own headless engine (Zig) | Headless browser built for agents: very low memory, CDP compatible. | Ideas only. Shows that agents do not need pixels. |
| **Steel browser** | Apache-2.0 / Chromium | Session API for agents: sessions, profiles, proxies, live view. | **P2** a session REST API shape. |
| **Stagehand** | MIT | `act` / `extract` / `observe` primitives, action caching ("self-healing"). | **P1** cache resolved actions per site and replay them without the LLM. |
| **Playwright MCP** | Apache-2.0 | Accessibility snapshots with refs (`ariaSnapshot.ts`); a tool catalogue the market already knows. | **P0** reuse `packages/injected/src/ariaSnapshot.ts` and `roleUtils.ts` as our injected snapshotter. |
| **chrome-devtools-mcp** | BSD-3 | Performance traces and network inspection for agents. | **P2** on WebView2 through CDP. |
| Arc / Dia (closed) | Chromium | Today tabs auto-archive (12 h default; 24 h, 7 d, 30 d options), Peek, Air Traffic Control, Little Arc, Boosts, Easels, command bar. | Product reference only. |

---

## 3. Engines and shells at a glance

| | Ladybird | Servo | WKWebView | WebView2 | WebKitGTK |
|---|---|---|---|---|---|
| Ships with OS | no | no | **yes** | **yes** (Evergreen) | distro package |
| Our binary size impact | huge | large | none | none (runtime shared) | none (dependency) |
| Per-space storage partition | Profile/BrowsingSession | in progress | `WKWebsiteDataStore(forIdentifier:)` macOS 14+ | profile name (`with_profile_name`) | WebContext / `WebKitWebsiteDataManager` dir |
| History restore | own | own | `interactionState` (macOS 12+) | **none** (URL only) | `WebKitWebViewSessionState` |
| CDP | no (BiDi) | no (WebDriver) | **no public** | **yes** (`CallDevToolsProtocolMethod`) | no (WebDriver through `WebKitWebDriver`) |
| Freeze or suspend | n/a | n/a | no public API (throttling only) | `TrySuspend()` / `Resume()` | no |
| Memory target | n/a | n/a | no | `MemoryUsageTargetLevel = Low` | `WebKitMemoryPressureSettings` |
| Audio state | n/a | n/a | `requestMediaPlaybackState` (macOS 12+) | `IsDocumentPlayingAudio` + event | `is-playing-audio` property |
| Capture state | n/a | n/a | `cameraCaptureState` / `microphoneCaptureState` (KVO) | permission handler + JS | `camera-capture-state` / `microphone-capture-state` |
| Isolated script world | n/a | n/a | `WKContentWorld` | CDP `Page.createIsolatedWorld` | `webkit_user_script_new_for_world` |
| Process crash signal | n/a | n/a | wry `with_on_web_content_process_terminate_handler` | `ProcessFailed` event | `web-process-terminated` |
| DevTools in release | n/a | n/a | `isInspectable` (macOS 13.3+) | yes | yes |

---

## 4. Deep dives

### 4.1 Tab sleeping, discarding and auto-archive

#### 4.1.1 What the references do

| | Firefox `TabUnloader` | Chromium Memory Saver + urgent | Ladybird `TabDiscarder` | Zen |
|---|---|---|---|---|
| Proactive (timer) | no | per-tab timer from hide: 2 h / 4 h / 6 h by mode; skipped after 15 / 15 / 5 revisits | yes: `discard_hidden_tabs_after_minutes` (user setting) | Firefox's, plus a per-space "unload all other spaces" |
| Reactive (pressure) | yes, one tab per watcher call | one tab per critical event (desktop); to reclaim target (ChromeOS); commit-limit (Windows) | critical pressure: one tab per 5 s tick | Firefox's |
| Min hidden time | 10 min (`min_inactive_duration_before_unload`) | `kNonVisiblePagesUrgentProtectionTime`; desktop "recently visible" = 0 | 10 min under pressure | Firefox's |
| Order | weight, then `lastAccessed`, then memory and unique-process reweight | importance sort; footprint = RSS / frames, default 80 MiB | least recently seen, prefer "ends a process" | Firefox's, over all spaces' tabs |
| Hard protection | selected, PiP, media, WebRTC, private, `undiscardable` | visible, recently visible, audible (+ protection time after audio), PiP, PDF, web app, capture (video, audio, window, display), mirrored, Bluetooth/USB, active tab, pinned, DevTools, form interaction, user edits, notifications (proactive only), background title/favicon updates (proactive only), extension or enterprise opt-out | visible, current tab of window, pinned, loading, crashed, DevTools, user edits, pending permission prompt, audio (+60 s), mic/cam, location, display sharing, owns PiP; inactivity only: title/favicon changed while hidden, notifications | glance and zen-mode tabs |
| Explicit user unload | context menu | n/a | `UserRequest` reason ignores activity blockers | context menu, "unload space" |
| Restore | lazy browser keeps the session-history entry | discarded `WebContents` keeps its `NavigationController` | UI restores from the session history it keeps | Firefox's |

Sources: [`TabUnloader.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs), [`discard_eligibility_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc), [`memory_saver_mode_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc), [`urgent_page_discarding_policy.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/urgent_page_discarding_policy.cc), [`page_discarding_helper.cc`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/page_discarding_helper.cc), [`TabDiscarder.cpp`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/TabDiscarder.cpp), [`ViewImplementation.cpp`](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/ViewImplementation.cpp).

#### 4.1.2 Our design (P0)

The lifecycle tiers are `Active`, then `Hidden` (throttled), then `Frozen` (WebView2 only), then `Discarded` (webview destroyed, metadata kept), then `Archived` (removed from the sidebar).

1. **Blockers bitmask per tab** (port Ladybird's enum and add Chromium's extras):
   - Always: `Visible | CurrentTabOfSpace | Pinned* | Loading | Crashed | DevToolsOpen | UserEdits | FormInteraction | AwaitingPermission | AgentLeased`.
   - Activity (ignored for `UserRequest`): `PlayingAudio | RecentlyPlayedAudio(60 s) | CapturingCam | CapturingMic | SharingDisplay | UsingLocation | PictureInPicture | Fullscreen | DownloadInProgress`.
   - Inactivity only: `TitleChangedWhileHidden | FaviconChangedWhileHidden | NotificationsGranted | Exempted(site list, "always keep active")`.
   - `Pinned*`: Arc-style pinned tabs are cheap to reload. Make it a setting; default to protecting pinned tabs only from inactivity discard, not from pressure discard (Firefox gives pinned only a +2 weight).
   - `AgentLeased`: **new and agent-specific.** A tab an agent currently owns (Browser Use's `owner = you`) must never be discarded. An agent that is merely idle releases the lease after N minutes.
2. **Proactive timer** (Chromium mechanics, Ladybird simplicity):
   - Start a per-tab deadline when the tab is hidden; cancel it when shown.
   - One global 5 s ticker runs only while at least one hidden tab exists. This is Ladybird's `did_hide_a_tab()` trick: zero wakeups when nothing is hidden.
   - Modes: `Off`, `Balanced` (60 min), `Max` (15 min). Default to Balanced. Chromium's 2 to 6 h is tuned for Chromium-sized tabs; system webview processes are lighter but share memory with the OS.
   - Re-arm for the remaining time after system sleep (Chromium's suspend-aware callback).
   - Skip the proactive timer for tabs revisited more than 15 times (Chromium `num_revisits`).
3. **Pressure discard:**
   - On a critical pressure signal, discard **one** tab (hidden for at least 10 min, no blockers). Choose by `hidden_since` ascending; on WebView2, prefer a tab that ends a renderer process. Re-check on the next tick.
   - Pressure sources:
     - macOS: `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` (warn/critical) through the `dispatch` crate, plus a 10 s poll while pressured (Firefox).
     - Windows: `CreateMemoryResourceNotification(LowMemoryResourceNotification)` plus `GlobalMemoryStatusEx`.
     - Linux: PSI `/proc/pressure/memory` (`some avg10` threshold) or `MemAvailable` in `/proc/meminfo`.
4. **Freeze tier** (WebView2 only, **P2**): after 5 min hidden, call `ICoreWebView2_3::TrySuspend` and set `MemoryUsageTargetLevel = Low`. On macOS, rely on WebKit's background throttling (wry `with_background_throttling`, macOS 14+). Agent tabs must set throttling to `Disabled`.
5. **Discard implementation:**
   1. Snapshot the tab state: URL, title, favicon, a thumbnail through `takeSnapshot` / `CapturePreview` / `webkit_web_view_get_snapshot`, `interactionState` / `SessionState` bytes, scroll and form data from the injected collector (section 4.2).
   2. Destroy the `wry::WebView`.
   3. Render the sidebar entry from metadata (dimmed favicon, a "sleeping" ring like Chromium's).
   4. On select, rebuild the webview in the same Space partition, restore state, then restore scroll and form data after `DOMContentLoaded`.
6. **Auto-archive** (Arc "Today" tabs, **P0**):
   - A separate policy from discard. Unpinned tabs not viewed for `archive_after` (12 h default; 24 h, 7 d, 30 d, never) move to the Archive (searchable, restorable, synced).
   - Never archive tabs with `AgentLeased`, `UserEdits` or `deliverable`/`handoff` marks. Agent tabs marked `deliverable` get their own retention.
7. **Telemetry-free observability (P1):** a local `about:performance` view showing tier, blockers (as words, the way Ladybird names them) and estimated memory. WebView2 gets real per-process numbers; macOS and Linux show an estimate from the process list.

#### 4.1.3 How each blocker is read on system webviews

| Signal | macOS (WKWebView) | Windows (WebView2) | Linux (WebKitGTK) |
|---|---|---|---|
| Visible / hidden | our UI state | our UI state | our UI state |
| Playing audio | `requestMediaPlaybackState` (macOS 12+) or JS `play`/`pause` hooks | `IsDocumentPlayingAudio`, `IsDocumentPlayingAudioChanged` | `is-playing-audio` notify |
| Camera / mic | KVO `cameraCaptureState`, `microphoneCaptureState` | our permission handler + JS `MediaStreamTrack` hooks | `camera-capture-state`, `microphone-capture-state` |
| Display sharing | `displayCaptureState` (macOS 13+) / JS hook | JS hook on `getDisplayMedia` | `display-capture-state` |
| Location | our permission handler + JS hook | our permission handler | our permission handler |
| PiP / fullscreen | JS `enterpictureinpicture`, `fullscreenchange` | same + `ContainsFullScreenElementChanged` | same |
| User edits / form interaction | injected isolated-world listener (`input`/`change` on editable fields, contenteditable) | same (AddScriptToExecuteOnDocumentCreated) | same (user script in a world) |
| Title / favicon changed while hidden | wry `with_document_title_changed_handler` + KVO favicon from JS | same | same |
| Notifications granted | our permission store (we implement the Notification bridge) | `PermissionRequested` (Notifications) | `permission-request` |
| DevTools open | wry `is_devtools_open` | not exposed: track `OpenDevToolsWindow` calls | wry `is_devtools_open` |
| Crashed | wry content-process-terminate handler | `ProcessFailed` | `web-process-terminated` |
| Per-tab memory | best effort (private PID API; avoid in release) | `GetProcessExtendedInfos` (renderer to frames) | best effort (process list) |

Feasibility: **High** on all three for P0. Per-tab memory is Medium on macOS and Linux.

### 4.2 Session restore

#### 4.2.1 Firefox design ([`browser/components/sessionstore/`](https://github.com/mozilla-firefox/firefox/tree/main/browser/components/sessionstore))

- **Files** ([`SessionFile.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionFile.sys.mjs)):
  - `sessionstore.jsonlz4`: written on clean shutdown, moved to `sessionstore-backups/previous.jsonlz4` after startup.
  - `recovery.jsonlz4` and `recovery.baklz4`: written while running; deleted on clean shutdown because they are more privacy-sensitive.
  - `upgrade.jsonlz4-<buildID>`: one per upgrade, at most `maxUpgradeBackups = 3`.
  - Read order: `clean`, then `recovery`, `recoveryBackup`, `cleanBackup`, `upgradeBackup`. A `SyntaxError`, a decrypt failure or a version mismatch counts as "corrupt" and the next file is tried. An unreadable favicon cache drops icons, not the session.
  - Optional encryption (`browser.sessionstore.encryption.available`).
- **Atomic writes** ([`SessionWriter.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionWriter.sys.mjs)): `IOUtils.writeJSON(path, state, { tmpPath: path + ".tmp", compress: true })`. `recovery` is moved to `recovery.baklz4` before the new write, and only once `recovery` is known to be good. All I/O is serialized on one worker.
- **Scheduling** ([`SessionSaver.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionSaver.sys.mjs)):
  - `browser.sessionstore.interval = 15000` ms while active; `interval.idle = 3600000` (1 h) after `idleDelay = 180` s of user idle.
  - `runDelayed()` coalesces changes: if a timer is pending, do nothing. The delay is `max(lastSave + interval - now, 0)`. The save runs in `requestIdleCallback`.
  - Before writing, `PrivacyFilter` removes private windows and `keepOnlyWorthSavingTabs` drops empty tabs.
- **Data collection:**
  - [`TabState.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabState.sys.mjs), [`TabStateCache.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabStateCache.sys.mjs) and [`TabStateFlusher.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabStateFlusher.sys.mjs) hold the parent-side cache. Content changes arrive incrementally from [`toolkit/components/sessionstore/SessionStoreChangeListener.cpp`](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/sessionstore/SessionStoreChangeListener.cpp). [`SessionStoreUtils.cpp`](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/sessionstore/SessionStoreUtils.cpp) collects and restores form data (by id and XPath) and scroll.
  - `privacy_level` 0 means everywhere, 1 means unencrypted sites only, 2 means never. Password fields are never stored.
  - History depth: `max_serialize_back = 10`, `max_serialize_forward = -1`.
  - Groups, split views and attributes have their own modules (`TabGroupState.sys.mjs`, `TabSplitViewState.sys.mjs`, `TabAttributes.sys.mjs`). Undo close is capped at 25 tabs and 5 windows.
- **Lazy restore:** `restore_on_demand = true`, `restore_pinned_tabs_on_demand = false`, `restore_tabs_lazily = true`. Unselected tabs get a "lazy browser" with no docshell until selected.

#### 4.2.2 Chromium design

A command log (`Session_*`, `Tabs_*` in `Sessions/`, `SSNS` header, an `InitialStateMarker` snapshot followed by deltas, 2.5 s coalescing, a rebuild every 250 writes). Background tabs are restored under a CPU and memory budget (section 2.7).

#### 4.2.3 Our design (P0)

- **One `session.json.zst` per window set** (zstd is faster than lz4 at better ratios; `zstd` crate is MIT/BSD).
  - Schema: `spaces[] → {pinned[], folders[], today[], splits[], archive_ref}`. Per tab: `{id, url, title, favicon_ref, last_seen, created, space_id, parent_id, nav_state: {platform, bytes_b64}, scroll, form?, marks, agent_owner?}`.
  - Write with `tempfile::NamedTempFile::persist` (atomic rename) plus `fsync` of the directory.
  - Rotation: `recovery` → `recovery.bak` before the write, then `clean` on shutdown and `previous` on start, then `upgrade-<version>` ×3. Read in that order with corrupt-file fallthrough (Firefox).
- **Scheduler:** a dirty flag, 15 s active, 1 h idle (user idle from `CGEventSourceSecondsSinceLastEventType` / `GetLastInputInfo` / the logind/X11 idle hint), a forced flush on quit and on sleep notification.
- **History bytes per platform:**
  - macOS: `WKWebView.interactionState` (macOS 12+, opaque `NSData`). It covers back/forward and scroll on WebKit's side.
  - Linux: `webkit_web_view_get_session_state` → `webkit_web_view_session_state_serialize`, and the reverse on restore.
  - Windows: there is no history API. Store the URL list ourselves (from `HistoryChanged` / `SourceChanged`); restore only the current URL, and show our own back list in a long-press menu.
  - Mark `nav_state.platform`, so a session synced from a Mac to Windows degrades to URL-only.
- **Form and scroll collector:** an injected isolated-world script captures non-password, non-hidden field values (by id, else a CSS path) and scroll on `visibilitychange` to hidden and before discard (Ladybird's 1 s budget). Respect a `privacy_level` setting, and never collect on `https` pages marked `autocomplete=off`.
- **Restore budget** (Chromium):
  - Create a webview only for the selected tab of each visible Space.
  - Optionally warm up to 4 background tabs, one at a time, and only while free memory is above 150 MB.
  - Never warm tabs unused for over 30 days.
- **Closed tabs and windows:** an undo stack of 25 tabs and 5 windows, persisted.
- **Crash loop guard:** if the last two launches crashed during restore, start with tabs unloaded and show "Restore session".

Feasibility: **High** on all platforms. Back/forward restore is **Low** on Windows (URL only).

### 4.3 Containers, Spaces and isolation

#### 4.3.1 Firefox containers

- **Platform layer:** every principal carries `OriginAttributes`. Containers add `userContextId`, and same-origin checks compare all attributes, so cookies, localStorage, IndexedDB, cache and permissions are keyed by container in one process model ([wiki](https://wiki.mozilla.org/Security/Contextual_Identity_Project/Containers)).
  - Definitions live in `containers.json` in the profile, managed by [`ContextualIdentityService.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/contextualidentity/ContextualIdentityService.sys.mjs).
  - Extensions see `cookieStoreId` (`firefox-container-N`) through the [`contextualIdentities` API](https://developer.mozilla.org/docs/Mozilla/Add-ons/WebExtensions/API/contextualIdentities).
  - WebDriver BiDi maps "user contexts" onto containers ([`remote/shared/UserContextManager.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/remote/shared/UserContextManager.sys.mjs)).
- **Multi-Account Containers** (MPL-2.0, [`src/js/background/`](https://github.com/mozilla/multi-account-containers/tree/main/src/js/background)):
  - [`assignManager.js`](https://github.com/mozilla/multi-account-containers/blob/main/src/js/background/assignManager.js) handles `webRequest.onBeforeRequest`. If a site is assigned to another container, it cancels the request and calls `reloadPageInContainer`, with a `neverAsk` option.
  - **Isolated** containers (`isIsolated`) keep their tabs from leaving the assigned sites.
  - `_resetCookiesForSite` clears cookies per site.
  - `sync.js` syncs container definitions and assignments through `storage.sync`.
  - `mozillaVpnBackground.js` gives each container its own proxy or VPN exit.

#### 4.3.2 Our design (P0)

- **Space = partition.** Each Space has a stable 16-byte UUID.
  - macOS 14+: `WebViewBuilderExtDarwin::with_data_store_identifier(uuid)`. List and delete with `fetch_data_store_identifiers` / `remove_data_store` ([wry `src/lib.rs`](https://github.com/tauri-apps/wry/blob/dev/src/lib.rs)). On macOS 13 and earlier there is no per-store isolation in wry, so require macOS 14.
  - Windows: `WebViewBuilderExtWindows::with_profile_name(space_slug)`. Profiles in one environment share the runtime processes and isolate cookies, storage, IndexedDB and cache.
  - Linux: one `wry::WebContext::new(Some(dir_for(space)))` per Space (separate `WebKitWebsiteDataManager`; costs one network process per Space).
  - Private or temporary Spaces: `with_incognito(true)` (non-persistent store).
- **Optional per-Space proxy (P2):** wry `with_proxy_config` (HTTP CONNECT or SOCKS5; macOS 14+ with the `mac-proxy` feature). This is the Multi-Account Containers VPN-per-container idea.
- **Space routing (P0):** MAC assignment plus Zen routing.
  - Rules: `{match: host | host_suffix | url_prefix | regex, target: space_id | most_recent | little_window, external_only?: bool}`, checked in order. A loop guard stops a routed tab from being re-routed.
  - Hook it into wry `with_navigation_handler` (return `false`, then open in the target Space) and `with_new_window_req_handler`.
  - Match against **canonical** URLs (Browser Use's `domains.py` rules).
  - "Isolated Space": navigation outside the Space's sites leaves the Space.
- **Agent isolation (P0):**
  - Agents run in the user's Space by default, because reusing sessions is a feature.
  - Offer a "Sandbox Space" (incognito or a throwaway store) per agent run.
  - Add a per-run `allowed_spaces` capability, so an agent cannot open tabs in the "Banking" Space without consent.
- **Space lock (P1):** OS authentication before a Space shows (Zen `ZenSpaceLock`). macOS `LAContext.evaluatePolicy`; Windows `UserConsentVerifier`; Linux polkit or skip.
- **Site data panel per Space (P2):** a Servo `SiteDataManager`-like list and clear.

Feasibility: **High** (macOS 14+, any WebView2 Runtime with multi-profile support, WebKitGTK 2.x).

### 4.4 Sync and backup

#### 4.4.1 Firefox Sync

- **Server:** a "dumb whiteboard" storage server ([syncstorage-rs](https://github.com/mozilla-services/syncstorage-rs), MPL-2.0) with a token server. Data is in collections (bookmarks, history, passwords, tabs, clients, forms, prefs, addons, addresses, creditcards) of **BSOs** `{id, modified, sortindex, ttl, payload}`. The server never sees keys ([overview](https://mozilla-services.readthedocs.io/en/latest/sync/overview.html)).
- **Keys:** the Firefox Account yields `kB`, from which `kSync` is derived. `crypto/keys` holds the default and per-collection key bundles encrypted under kSync. Each bundle is an AES-256-CBC key plus an HMAC-SHA256 key, and payloads carry `{ciphertext, IV, hmac}` ([`components/sync15/src/key_bundle.rs`](https://github.com/mozilla/application-services/blob/main/components/sync15/src/key_bundle.rs), with `bso/` and `enc_payload.rs` alongside). `meta/global` records storage and engine versions and sync IDs, so a client that sees a changed sync ID resets.
- **Merging:** done on the client, using server timestamps and `X-If-Unmodified-Since` for concurrency. Bookmarks use a structure-aware three-way merge ([`mozilla/dogear`](https://github.com/mozilla/dogear), Apache-2.0, Rust).
- **Tabs:** each device uploads **one record of its open tabs** with a TTL of 180 days (`TABS_CLIENT_TTL = 15_552_000`) and remote commands with a 48 h TTL ([`components/tabs/src/storage.rs`](https://github.com/mozilla/application-services/blob/main/components/tabs/src/storage.rs)).
- **Zen's spaces engine** adds typed records and the "never delete on wipe" policy (section 2.8).

#### 4.4.2 Chromium and Brave

Chromium uses per-data-type bridges, a Google server, and Nigori encryption: keystore keys by default, or a custom passphrase for E2E. Brave reuses the protocol with its own MPL-2.0 Go server and an account-less "sync chain" joined by a code phrase.

#### 4.4.3 Our design (P0 backups, P1 sync)

- **Backups (P0):** a nightly or on-quit encrypted snapshot (session, spaces, routes, archive, history DB, settings; vault excluded) into a user-chosen folder, defaulting to iCloud Drive (`~/Library/Mobile Documents/com~apple~CloudDocs/<App>/Backups/`) on macOS and OneDrive/Dropbox/any folder elsewhere. Keep 7 daily and 4 weekly copies. Restore from a picker. Firefox upgrade-backup rule: always back up before a schema migration.
- **Sync over cloud folders (P1), "one writer per file":**
  - Layout: `<sync>/<account_id>/devices/<device_id>/log-<seq>.bin` (append-only, roll at 4 MB) plus `snapshot-<n>.bin`, and `<sync>/<account_id>/keys.json` (wrapped key bundle).
  - Each device writes **only its own directory**. iCloud and Dropbox conflict copies are therefore impossible for log files.
  - Every device reads all the others' logs and merges.
  - **Records:** BSO-like `{kind, id, modified_hlc, deleted, payload}` with kinds `space`, `tab`, `folder`, `split`, `route`, `pinned`, `archive_item`, `history_visit`, `setting` (from Zen and Firefox).
  - **Merge:** last-writer-wins per record by **hybrid logical clock**. Tombstones are kept for 90 days. Ordered lists (pinned, folder contents) use fractional indexing (like Chromium saved-tab-group positions). Move to a CRDT (automerge or loro, both MIT) only if LWW proves insufficient.
  - **Crypto:** a 256-bit account key generated on the first device and shown as a **24-word code** (Brave sync chain UX), or stored in iCloud Keychain on Apple-only setups. Per-record XChaCha20-Poly1305 (`chacha20poly1305` crate) instead of CBC+HMAC: fewer ways to get it wrong.
  - **Open tabs from other devices:** one `device_tabs` record per device with a TTL (Firefox).
  - Never sync the vault through this channel (OS keychains have their own sync); never sync agent transcripts by default.
- **Do not** reuse Firefox Accounts or Mozilla servers: the OAuth client needs Mozilla's approval and couples us to their infrastructure. `sync15`'s record and crypto code is a good **reference** (MPL crate reuse possible), but the folder transport above is simpler.

Feasibility: **High** (pure Rust, file-system based). The iCloud placeholder (`.icloud`) download needs `NSFileCoordinator` or `startDownloadingUbiquitousItem` on macOS, which is Medium effort.

### 4.5 Agentic features: ideas mapped onto system webviews

#### 4.5.1 What the agent browsers converge on

| Concern | BrowserOS (AGPL, ideas) | Nanobrowser (Apache-2.0) | Browser Use (MIT) | Playwright MCP (Apache-2.0) |
|---|---|---|---|---|
| Page model | AX-tree text with `[ref=eN]`, iframes inline | refs bound to node and document, fail closed | AX tree, then box model, then click | aria snapshot with refs |
| Change feedback | `diff` tool (bounded LCS/Myers) | three-outcome receipt | targeted JS verify | snapshot after action |
| Tool surface | 17 tools, or one `run` (code mode) | agent tools inside the extension | one `browser_exec` (code mode) | about 20 tools |
| Prompt-injection defence | nonce-fenced untrusted blocks | page-content boundaries; human approval for consequential actions | "not a sandbox" guards | none |
| Secrets | browser fills through a native Passwords domain | secret input always goes to a human; redaction | `sensitive_data` + `type_secret()` | none |
| Parallelism | tab group per agent | tab group per task | owner / `taken` / marks / `release_tabs` | one context per session |
| Human-in-the-loop | overlay with shield and take-over; login hand-off notification | Ask/Auto + per-site Allow/Ask/Block | `handoff` mark | none |
| Reliability | MutationObserver settle; console and dialog marks; close lease | visibility/stability/cover checks; loop guards | network idle ignoring workers and OOPIFs | auto-wait |
| Discovery | one-click MCP config writer for 7 clients | n/a | `skill install`, `--doctor` | n/a |
| Evaluation | neo-evals grader, judge, leak-check | fixture server with a fake LLM | judge, benchmark | n/a |

#### 4.5.2 What to build (with feasibility on system webviews)

The architecture is a Rust `agentd` inside the browser process, exposing **MCP (rmcp, streamable HTTP on 127.0.0.1 plus stdio through the CLI)**, a **CLI** (`orbweave agent ...`, heredoc code mode) and **skills** (a SKILL.md bundle). A tiny injected **probe** runs in an isolated world: `WKContentWorld` on macOS, `webkit_user_script_new_for_world` on Linux, and CDP `Page.createIsolatedWorld` on WebView2. It handles snapshots, refs, settle and collectors. Input is dispatched natively for `isTrusted` events.

| Feature | Priority | macOS WKWebView | Windows WebView2 | Linux WebKitGTK | Notes |
|---|---|---|---|---|---|
| AX snapshot with refs scoped to `frame:document`, fail-closed | **P0** | High (probe JS; reuse Playwright `ariaSnapshot.ts`) | High (probe, or CDP `Accessibility.getFullAXTree`) | High (probe) | Cross-origin iframes: the probe runs per frame (`with_initialization_script` with all frames); stitch by frame id. |
| `diff` since last snapshot (bounded) | **P0** | High | High | High | Implement Myers in Rust (the `similar` crate, Apache-2.0) with caps like BrowserOS. |
| Trusted input (click, type, keys, scroll) | **P0** | Medium: synthesize `NSEvent`s and send them to the WKWebView (`mouseDown:`/`keyDown:`); JS `.click()` only as a fallback | High: CDP `Input.dispatchMouseEvent`/`dispatchKeyEvent` | Medium: synthesize `GdkEvent`s on the widget | Pre-checks: visible, stable for 2 frames, enabled, not covered (`elementFromPoint`). |
| Three-outcome receipt + settle (MutationObserver counter + network idle + navigation marks) | **P0** | High | High | High | Network idle: count fetch/XHR in the probe, plus `WKNavigationDelegate`; WebView2 `WebResourceRequested`/CDP `Network.*`. |
| Background agent tabs that keep running | **P0** | Medium: keep the view in an off-screen window; `with_background_throttling(Disabled)` (macOS 14+) | Medium: keep `IsVisible=true` in a hidden host HWND; `TrySuspend` never on agent tabs | Medium: keep the view mapped in an off-screen window | Must be verified per platform early (spike). Timers and rAF throttle otherwise. |
| Tab ownership: `owner`, lease, `deliverable`/`handoff` marks, `release_tabs`, per-agent tab group or folder in the sidebar | **P0** | High | High | High | The lease also blocks discard and archive (section 4.1). |
| Working overlay with input shield and take-over button | **P0** | High (isolated world) | Medium (CDP isolated world) | High | Plus a sidebar badge and a "watch live" mode. |
| Untrusted content fences with per-call nonce; page-derived data marked in MCP results | **P0** | High | High | High | Pure server side. |
| Vault: `fill_credential(ref, item)` resolved in Rust; model never sees the secret; eTLD+1 binding; redaction in transcripts | **P0** | High (Keychain through `security-framework`) | High (Credential Manager through `keyring`) | High (Secret Service through `keyring`) | Passkeys in WKWebView need the browser entitlement `com.apple.developer.web-browser.public-key-credential`. Plan for it. |
| Permission tiers: read/move free; writes ask (Ask mode); pay, grant, secret, `prompt()` always human; per-site Allow/Ask/Block; agents cannot change policy | **P0** | High | High | High | Port Nanobrowser's rules. Detection by form/button heuristics plus a site list. |
| Domain allow/deny with canonical URL parsing | **P0** | High | High | High | Port `domains.py` semantics (`url` + `idna` crates). |
| Loop guards and run budgets (repeat 3 in 6, no-effect stop 3, error stop 5) | **P0** | High | High | High | From Nanobrowser `guards.ts`. |
| One-click "connect agent" writing MCP config for Claude Code, Codex, Cursor, VS Code, Zed... | **P0** | High | High | High | BrowserOS "Connected agents" board. |
| Code-mode tool (`run`: script against a typed SDK) beside discrete tools | **P1** | High | High | High | Run in a sandboxed JS (QuickJS through `rquickjs`, MIT) or Rhai in `agentd`, not in the page. |
| Parallel runs (N agents × M tabs) with a per-tab lock and a global concurrency cap | **P1** | High | High | High | Cap by memory pressure signal (section 4.1). |
| Hand-off on login, captcha or 2FA: notify, user acts in the tab, agent resumes | **P1** | High | High | High | OS notification + sidebar "needs you" state. |
| Demo and replay recording | **P1** | High: rrweb (MIT) DOM recording through the probe; video through ScreenCaptureKit (window filter) | High: rrweb; video through Windows.Graphics.Capture | High: rrweb; video through PipeWire/xdg-desktop-portal | rrweb is tiny and engine-neutral. Export MP4 by replaying in an off-screen view. |
| Screenshots, PDF | **P1** | High (`takeSnapshot`, `createPDF`) | High (`CapturePreview`, `PrintToPdf`) | High (`get_snapshot`, print to file) | Prefer text; screenshots only for vision models (Nanobrowser rule). |
| Action cache: resolved selectors per site replayed without the LLM | **P2** | High | High | High | Stagehand idea; invalidate on miss. |
| Skills: installable SKILL.md bundles, per-site skills, "make skill from this run" | **P1** | High | High | High | Browser Use + BrowserOS. |
| Schedules (cron agents in background Spaces) | **P2** | High | High | High | BrowserOS schedules. |
| Evals harness with a fixture server and fake LLM | **P1** | High | High | High | Nanobrowser fixtures + BrowserOS neo-evals. |
| WebDriver BiDi / CDP passthrough for power users | **P2** | Low (no public automation) | High (CDP) | Medium (WebKitWebDriver, automation mode) | Do not promise parity. |

---

## 5. Master ADOPT / AVOID list

### Adopt

| # | Item | From | Priority | Feasibility (mac / win / linux) |
|---|---|---|---|---|
| 1 | Blocker-bitmask discard policy, proactive timer + pressure discard, one tab per tick | Ladybird + Chromium + Firefox | P0 | High / High / High |
| 2 | `AgentLeased` discard and archive protection | new | P0 | High / High / High |
| 3 | Auto-archive Today tabs (12 h default) with a searchable archive | Arc (product) | P0 | High / High / High |
| 4 | Atomic, rotated, compressed session snapshots; 15 s active / 1 h idle; corrupt fallthrough | Firefox | P0 | High / High / High |
| 5 | Lazy restore + background warm-up budget (≤4 tabs, ≥150 MB free, ≤30 days) | Firefox + Chromium | P0 | High / High / High |
| 6 | Native per-tab history restore | WebKit APIs | P0 | High / **Low (URL only)** / High |
| 7 | Space = storage partition (data store id / profile name / WebContext dir) | Firefox containers concept, wry | P0 | High (macOS 14+) / High / High |
| 8 | URL → Space routing rules + isolated Spaces | MAC + Zen | P0 | High / High / High |
| 9 | Pinned tabs reset to pinned URL; Peek/Glance overlay; folders | Zen / Arc | P0 | High / High / High |
| 10 | Agent control layer invariants + three-outcome receipt | Nanobrowser | P0 | High / High / High |
| 11 | Ref-scoped AX snapshot + diff (reuse Playwright `ariaSnapshot.ts`) | BrowserOS / Playwright | P0 | High / High / High |
| 12 | Tab ownership, marks, release; per-agent folder or group | Browser Use / BrowserOS | P0 | High / High / High |
| 13 | Overlay shield + take-over; login hand-off | BrowserOS | P0/P1 | High / Medium / High |
| 14 | Vault fill without exposing secrets; redaction; eTLD+1 binding | BrowserOS + Nanobrowser + Browser Use | P0 | High / High / High |
| 15 | Permission tiers and per-site Allow/Ask/Block | Nanobrowser | P0 | High / High / High |
| 16 | Untrusted content fences with nonce | BrowserOS | P0 | High / High / High |
| 17 | One-click MCP client config writer | BrowserOS | P0 | High / High / High |
| 18 | Encrypted backups to iCloud/cloud folders with rotation | Firefox upgrade backups idea | P0 | High / High / High |
| 19 | Per-device append-only sync logs, LWW+HLC, typed records, 24-word key | Firefox Sync + Zen + Brave | P1 | High / High / High |
| 20 | Code-mode `run` tool | BrowserOS / Browser Use | P1 | High / High / High |
| 21 | rrweb demo recording + native window video | rrweb | P1 | High / High / High |
| 22 | Space lock with OS authentication | Zen | P1 | High / High / Medium |
| 23 | Live folders (RSS, GitHub) | Zen | P1 | High / High / High |
| 24 | Adblock via `adblock-rust` → native content filters | Brave | P1 | High / Medium / High |
| 25 | Full-text history search | Min | P1 | High / High / High |
| 26 | Freeze tier (`TrySuspend`, `MemoryUsageTargetLevel`) | Chromium freezing / WebView2 | P2 | n/a / High / n/a |
| 27 | Per-Space proxy | MAC VPN | P2 | Medium (14+) / High / High |
| 28 | Boosts (per-site CSS/JS) | Zen / Arc | P2 | High / High / High |
| 29 | Site data manager per Space | Servo | P2 | High / Medium / High |
| 30 | Action cache, schedules | Stagehand / BrowserOS | P2 | High / High / High |

### Avoid

- **Forking an engine** (BrowserOS: about 100 GB builds; Verso died keeping up with Servo). System webviews are our core advantage.
- **Copying AGPL/GPL code** (BrowserOS, Lightpanda, GNOME Web, qutebrowser, Helium). Read for ideas, re-implement cleanly, and do not paste.
- **A CDP-dependent agent design.** WKWebView has no public CDP or automation. Make the probe plus native input the primary path on all platforms; CDP is a WebView2 optimization.
- **Screenshot-first agents.** Text snapshots and diffs cost fewer tokens and are faster (BrowserOS benchmark; Nanobrowser adds `screenshot` only for vision models).
- **Planner/Navigator multi-agent splits inside the browser.** Nanobrowser dropped them for one loop; let external agents orchestrate.
- **`beforeunload` as a discard signal** (Ladybird comment: too noisy). Use real user-edit tracking.
- **Proactive discard of pinned or agent tabs**, and discarding more than one tab per pressure tick.
- **A command-log session format** (Chromium). Snapshots are simpler, and our sessions are small.
- **Account-server sync or Firefox Accounts.** Use cloud folders and E2E keys.
- **Syncing via shared files written by several devices** (iCloud conflict copies).
- **Telemetry on by default** (BrowserOS, Browser Use).
- **Agents changing their own permission policy**, and agents typing secrets the model can read.

---

## 6. Platform API appendix (for implementation)

wry `0.58.2` (Apache-2.0 OR MIT), [`src/lib.rs`](https://github.com/tauri-apps/wry/blob/dev/src/lib.rs):

- **Cross-platform builder:**
  - Scripts and IPC: `with_initialization_script`, `with_initialization_script_for_main_only`, `with_ipc_handler`.
  - Protocols: `with_custom_protocol`, `with_asynchronous_custom_protocol`.
  - Navigation and windows: `with_navigation_handler`, `with_new_window_req_handler`, `with_permission_handler`, `with_on_page_load_handler`, `with_document_title_changed_handler`.
  - Downloads: `with_download_started_handler`, `with_download_completed_handler`.
  - Storage and network: `with_incognito`, `with_proxy_config`, `with_user_agent`.
  - Behaviour: `with_background_throttling` (macOS 14+ / iOS 17+ only), `with_devtools`, `with_javascript_disabled`, `with_general_autofill_enabled`, `with_autoplay`, `with_bounds`, `with_visible`.
- **macOS (`WebViewBuilderExtDarwin`):** `with_data_store_identifier([u8;16])` (macOS 14+), `with_on_web_content_process_terminate_handler`, `with_allow_link_preview`, `with_traffic_light_inset`. `WebViewExtDarwin::fetch_data_store_identifiers`, `remove_data_store`, `print_with_options`. `WebViewExtMacOS::webview()` gives the raw `WKWebView` for `interactionState`, `WKContentWorld`, capture-state KVO, `takeSnapshot`, `createPDF`, `isInspectable`.
- **Windows (`WebViewBuilderExtWindows`):** `with_profile_name`, `with_environment` (share one environment across tabs), `with_additional_browser_args`, `with_browser_extensions_enabled` + `with_extensions_path`, `with_https_scheme`, `with_default_context_menus`, `with_browser_accelerator_keys`. `WebViewExtWindows::webview()` / `controller()` give `ICoreWebView2` for `TrySuspend`, `MemoryUsageTargetLevel`, `IsDocumentPlayingAudio`, `CallDevToolsProtocolMethod`, `CapturePreview`, `PrintToPdf`, `ProcessFailed`.
- **Linux (`WebViewBuilderExtUnix`):** `build_gtk`, `with_related_view` (share a web process, for popups), `with_extensions_path`. `WebContext::new(Some(dir))` per Space. `WebViewExtUnix::webview()` gives `webkit2gtk::WebView` for session state, `is-playing-audio`, capture states, snapshots and `web-process-terminated`.
- **Gaps to fill with raw handles:** history restore, audio and capture state, freeze, AX, trusted input, per-process memory. Wrap them in one internal `PlatformTab` trait, so the policy code (discard, session, agent) stays platform-free.

---

## 7. Sources

Firefox (GitHub mirror `mozilla-firefox/firefox`):
- [browser/components/tabbrowser/TabUnloader.sys.mjs](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs)
- [browser/app/profile/firefox.js](https://github.com/mozilla-firefox/firefox/blob/main/browser/app/profile/firefox.js)
- [xpcom/base/AvailableMemoryWatcherMac.cpp](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherMac.cpp), [Win](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherWin.cpp), [Linux](https://github.com/mozilla-firefox/firefox/blob/main/xpcom/base/AvailableMemoryWatcherLinux.cpp)
- [browser/components/sessionstore/](https://github.com/mozilla-firefox/firefox/tree/main/browser/components/sessionstore): [SessionFile](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionFile.sys.mjs), [SessionSaver](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionSaver.sys.mjs), [SessionWriter](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/SessionWriter.sys.mjs), [TabState](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabState.sys.mjs), [TabStateFlusher](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabStateFlusher.sys.mjs), [TabSplitViewState](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/sessionstore/TabSplitViewState.sys.mjs)
- [toolkit/components/sessionstore/SessionStoreChangeListener.cpp](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/sessionstore/SessionStoreChangeListener.cpp), [SessionStoreUtils.cpp](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/sessionstore/SessionStoreUtils.cpp)
- [toolkit/components/contextualidentity/ContextualIdentityService.sys.mjs](https://github.com/mozilla-firefox/firefox/blob/main/toolkit/components/contextualidentity/ContextualIdentityService.sys.mjs)
- [Containers wiki](https://wiki.mozilla.org/Security/Contextual_Identity_Project/Containers), [contextualIdentities API](https://developer.mozilla.org/docs/Mozilla/Add-ons/WebExtensions/API/contextualIdentities)
- [Sync overview (archived)](https://mozilla-services.readthedocs.io/en/latest/sync/overview.html), [syncstorage-rs](https://github.com/mozilla-services/syncstorage-rs)
- [application-services](https://github.com/mozilla/application-services): [sync15/key_bundle.rs](https://github.com/mozilla/application-services/blob/main/components/sync15/src/key_bundle.rs), [tabs/storage.rs](https://github.com/mozilla/application-services/blob/main/components/tabs/src/storage.rs)
- [mozilla/dogear](https://github.com/mozilla/dogear)
- [Multi-Account Containers assignManager.js](https://github.com/mozilla/multi-account-containers/blob/main/src/js/background/assignManager.js)

Chromium (`chromium.googlesource.com/chromium/src/+/main/`):
- [performance_manager/policies/](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/): [discard_eligibility_policy.cc](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc), [memory_saver_mode_policy.cc](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc), [urgent_page_discarding_policy.cc](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/urgent_page_discarding_policy.cc), [page_discarding_helper.cc](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/page_discarding_helper.cc), [background_tab_loading_policy.h](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/performance_manager/policies/background_tab_loading_policy.h)
- [components/sessions/core/command_storage_backend.cc](https://chromium.googlesource.com/chromium/src/+/main/components/sessions/core/command_storage_backend.cc), [command_storage_manager.cc](https://chromium.googlesource.com/chromium/src/+/main/components/sessions/core/command_storage_manager.cc)
- [components/saved_tab_groups](https://chromium.googlesource.com/chromium/src/+/main/components/saved_tab_groups/), [saved_tab_group_specifics.proto](https://chromium.googlesource.com/chromium/src/+/main/components/sync/protocol/saved_tab_group_specifics.proto), [session_specifics.proto](https://chromium.googlesource.com/chromium/src/+/main/components/sync/protocol/session_specifics.proto), [data_type_sync_bridge.h](https://chromium.googlesource.com/chromium/src/+/main/components/sync/model/data_type_sync_bridge.h), [profile_manager.h](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/profiles/profile_manager.h)
- [ChromeOS tab discarding design doc](https://chromium.org/chromium-os/chromiumos-design-docs/tab-discarding-and-reloading)

Ladybird:
- [repo](https://github.com/LadybirdBrowser/ladybird), [ProcessArchitecture.md](https://github.com/LadybirdBrowser/ladybird/blob/master/Documentation/ProcessArchitecture.md), [TabDiscarder.cpp](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/TabDiscarder.cpp), [DiscardBlockers.h](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/DiscardBlockers.h), [ViewImplementation.cpp](https://github.com/LadybirdBrowser/ladybird/blob/master/Libraries/LibWebView/ViewImplementation.cpp)

Servo and Verso:
- [servo](https://github.com/servo/servo), [components/servo](https://github.com/servo/servo/tree/main/components/servo), [webview_delegate.rs](https://github.com/servo/servo/blob/main/components/servo/webview_delegate.rs), [site_data_manager.rs](https://github.com/servo/servo/blob/main/components/servo/site_data_manager.rs), [servoshell](https://github.com/servo/servo/tree/main/ports/servoshell), [Servo Book](https://book.servo.org/), [Verso](https://github.com/versotile-org/verso)

BrowserOS:
- [repo](https://github.com/browseros-ai/BrowserOS), [MCP docs](https://docs.browseros.com/neo/mcp), [registry.ts](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/registry.ts), [snapshot.ts](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/snapshot.ts), [run.ts](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/run.ts), [trust-boundary.ts](https://github.com/browseros-ai/BrowserOS/blob/main/agent/packages/browser-mcp/src/tools/trust-boundary.ts), [refs.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/snapshot/refs.rs), [diff.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/snapshot/diff.rs), [overlay.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/overlay.rs), [settle.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/settle.rs), [credential_routing.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/credential_routing.rs), [close_lease.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/close_lease.rs), [page_signals.rs](https://github.com/browseros-ai/BrowserOS/blob/main/agent/crates/browseros-core/src/page_signals.rs)

Nanobrowser:
- [repo](https://github.com/nanobrowser/nanobrowser), [AGENTS.md](https://github.com/nanobrowser/nanobrowser/blob/master/AGENTS.md), [guards.ts](https://github.com/nanobrowser/nanobrowser/blob/master/src/agent/guards.ts), [redact.ts](https://github.com/nanobrowser/nanobrowser/blob/master/src/browser-control/core/redact.ts), [v0.1.13 tree](https://github.com/nanobrowser/nanobrowser/tree/v0.1.13)

Browser Use:
- [repo](https://github.com/browser-use/browser-use), [SKILL.md](https://github.com/browser-use/browser-use/blob/main/skills/browser-use/SKILL.md), [domains.py](https://github.com/browser-use/browser-use/blob/main/browser_use/domains.py), [network_idle.py](https://github.com/browser-use/browser-use/blob/main/browser_use/repl/network_idle.py), [local.py](https://github.com/browser-use/browser-use/blob/main/browser_use/browser/local.py), [cli_mcp.py](https://github.com/browser-use/browser-use/blob/main/browser_use/mcp/cli_mcp.py), [browser-harness](https://github.com/browser-use/browser-harness)

Zen:
- [repo](https://github.com/zen-browser/desktop), [ZenSpaceRoutingManager](https://github.com/zen-browser/desktop/blob/dev/src/zen/space-routing/ZenSpaceRoutingManager.sys.mjs), [ZenGlanceManager](https://github.com/zen-browser/desktop/blob/dev/src/zen/glance/ZenGlanceManager.mjs), [ZenPinnedTabManager](https://github.com/zen-browser/desktop/blob/dev/src/zen/tabs/ZenPinnedTabManager.mjs), [ZenSpacesSyncModel](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSyncModel.sys.mjs), [ZenSpacesSync](https://github.com/zen-browser/desktop/blob/dev/src/zen/sync/ZenSpacesSync.sys.mjs), [ZenSpaceLock](https://github.com/zen-browser/desktop/blob/dev/src/zen/spaces/ZenSpaceLock.sys.mjs), [ZenLiveFoldersManager](https://github.com/zen-browser/desktop/blob/dev/src/zen/live-folders/ZenLiveFoldersManager.sys.mjs), [ZenSessionManager](https://github.com/zen-browser/desktop/blob/dev/src/zen/sessionstore/ZenSessionManager.sys.mjs), [TabUnloader patch](https://github.com/zen-browser/desktop/blob/dev/src/browser/components/tabbrowser/TabUnloader-sys-mjs.patch)

Others:
- [brave-core](https://github.com/brave/brave-core), [brave/go-sync](https://github.com/brave/go-sync), [adblock-rust](https://github.com/brave/adblock-rust)
- [Floorp](https://github.com/Floorp-Projects/Floorp), [Min](https://github.com/minbrowser/min), [GNOME Web](https://github.com/GNOME/epiphany), [qutebrowser](https://github.com/qutebrowser/qutebrowser), [Nyxt](https://github.com/atlas-engineer/nyxt), [Helium](https://github.com/imputnet/helium), [ungoogled-chromium](https://github.com/ungoogled-software/ungoogled-chromium), [Thorium](https://github.com/Alex313031/thorium)
- [Lightpanda](https://github.com/lightpanda-io/browser), [Steel](https://github.com/steel-dev/steel-browser), [Stagehand](https://github.com/browserbase/stagehand)
- [Playwright ariaSnapshot.ts](https://github.com/microsoft/playwright/blob/main/packages/injected/src/ariaSnapshot.ts), [Playwright MCP](https://github.com/microsoft/playwright-mcp), [chrome-devtools-mcp](https://github.com/ChromeDevTools/chrome-devtools-mcp)
- [wry](https://github.com/tauri-apps/wry), [wry docs](https://docs.rs/wry/latest/wry/struct.WebViewBuilder.html), [rmcp](https://github.com/modelcontextprotocol/rust-sdk), [rrweb](https://github.com/rrweb-io/rrweb), [automerge](https://github.com/automerge/automerge), [loro](https://github.com/loro-dev/loro), [keyring-rs](https://github.com/open-source-cooperative/keyring-rs), [security-framework](https://github.com/kornelski/rust-security-framework)

Caveats:
- Arc and Dia behaviour comes from product use and public material, not source.
- The exact WebView2 interface numbers and some WebKit API minimum OS versions are from vendor docs memory and should be checked during implementation spikes.
- BrowserOS benchmark numbers are self-reported.
