# Open-source browsers: synthesis for our system-webview, agent-first browser

Research date: 2026-12-24.

This document merges five survey reports into one decision document. The reports live next to it in `docs/research/`:

| Report | Browsers it covers |
|---|---|
| `oss-browsers-arc-like.md` | Zen, Floorp, Vivaldi, Min, DuckDuckGo macOS, BrowserOS, Brave, Firefox and Chromium baselines, Firefox iOS, Helium, qutebrowser, Nyxt, Epiphany, Vieb, Ladybird, Servo, Verso, Lightpanda, agent-browser |
| `oss-browsers-system-webview.md` | DuckDuckGo macOS, GNOME Web (Epiphany), Surf, Firefox iOS (and Focus), Brave iOS, plus Nyxt, Luakit, vimb, qutebrowser, Min |
| `oss-browsers-keyboard-hackable.md` | qutebrowser, Nyxt, Vieb, luakit, vimb, Tridactyl |
| `oss-browsers-privacy-forks.md` | Brave, LibreWolf, Ungoogled Chromium, Mullvad Browser, Tor Browser, Thorium, Cromite, Helium, Waterfox |
| `oss-browsers-engines-agentic.md` | Ladybird, Servo, servoshell, Verso, BrowserOS, Nanobrowser, Browser Use, Firefox, Chromium, Zen, plus Brave, Floorp, Min, Epiphany, qutebrowser, Nyxt, Helium, Lightpanda, Steel, Stagehand, Playwright MCP, chrome-devtools-mcp |

Every implementation claim below is traced to a source file in one of those reports. Where two reports disagree, section 7 records the decision and the reason. Our project is MIT OR Apache-2.0, so license verdicts follow that.

Our target, restated so the rest is easy to judge: a tiny Rust browser on `wry` (WKWebView on macOS, WebView2 on Windows, WebKitGTK through webkit2gtk 4.1 on Linux). It has an Arc-like UI (Spaces with isolated cookie stores, vertical sidebar, pinned and today tabs, folders, command bar, split view, peek). It is agent-first (CLI, MCP and skills; background tabs that reuse the user's sessions; parallel tabs; form fill; keychain vault sign-in; demo recording). It also sleeps tabs, auto-archives them, and backs up to iCloud or other cloud folders.

---

## 0. TL;DR

1. **The tab is data; the webview is an optional, expensive attachment.** Every browser that handles many tabs well keeps these apart: DuckDuckGo `UnloadedTab`/`AnyTab`, Firefox iOS `Tab.createWebview`, Brave iOS `createWebView`, Vieb's placeholder `<div>`, Helium's deferred tabs. This single decision makes sleeping, lazy restore, archive, sync and agent leases cheap. It is the first thing we build.
2. **Tab sleeping on system webviews means: save the history blob and a snapshot, destroy the webview, rebuild on select.** macOS uses `WKWebView.interactionState`, Linux uses `webkit_web_view_get_session_state`, and Windows has no history API, so we keep our own back list and restore only the current URL (WebView2 adds a real `TrySuspend` freeze tier). The eligibility rules come from Chromium's `CannotDiscardReason`, Ladybird's `DiscardBlockers` (BSD-2, code-reusable) and DuckDuckGo's `canBeSuspended`. Section 4 is the merged policy.
3. **Spaces equal real storage partitions, and wry already exposes all three:** `with_data_store_identifier` (macOS 14+), `with_profile_name` (WebView2 profiles in one shared environment), and `WebContext::new(Some(dir))` (WebKitGTK). Isolation is our default; Zen's "share cookies unless bound to a container" default is the thing to avoid.
4. **Arc UX already exists in open source, mostly in Zen.** Copy Zen's pinned-tab reset and its Cmd+W behavior list, Glance (peek), Space Routing, split tree, Space Lock, Little Window, live folders and the decaying command-bar learner. Helium adds hibernate-pins-on-close and lazy restore. Arc's time-based auto-archive has no open-source implementation; Firefox iOS auto-close by `lastExecutedTime` is the closest, so we design it (section 4.8).
5. **Ad blocking is solved by one crate.** `adblock-rust` (MPL-2.0) compiles filter lists to WebKit content-blocker JSON, which both `WKContentRuleListStore` and WebKitGTK `WebKitUserContentFilterStore` accept, and its `Engine` answers per-request checks inside WebView2's `WebResourceRequested`. Brave iOS and Waterfox ship exactly this. Cap lists at 150k rules, cache by identifier plus version, mmap the serialized engine.
6. **The agent layer is the one area where we must build our own protocol.** WKWebView has no public CDP or automation API. Converge on: an injected probe in an isolated world that produces an accessibility snapshot with refs scoped to the document and failing closed (BrowserOS, Nanobrowser, Playwright `ariaSnapshot.ts`, agent-browser `dom_walk.rs`), a cheap diff after each action, a three-part receipt, nonce-fenced untrusted page text, native trusted input, Browser Use's tab ownership model, an overlay with an input shield and take-over, and a vault that fills credentials without the model ever seeing them.
7. **Transport: JSON-RPC over a per-profile Unix socket or named pipe with 0600 permissions; the CLI is a client; MCP is a stdio bridge.** Floorp's token file, qutebrowser's socket naming, Nyxt's endpoint discovery file and DuckDuckGo's request caps are the parts to take. Unauthenticated loopback ports (Nyxt MCP, DuckDuckGo's debug server), fire-and-forget IPC (qutebrowser) and file-polled results (Vieb) are the parts to avoid.
8. **Persistence: atomic, rotated, compressed snapshots; per-tab state blobs in their own files; backups as sealed encrypted bundles into a cloud folder; never a live SQLite file inside iCloud or Dropbox.** Firefox's file rotation, Zen's rolling backups, Floorp's backup kinds and retention rules, Firefox iOS's per-tab files, and nfiles' "backup on corruption, reload on external change" combine into one design (section 2, items 13 to 15).
9. **License hygiene.** Reuse code from Apache-2.0, MIT and BSD sources (DuckDuckGo, Min, Nyxt, Tridactyl, Ladybird, Chromium, Ungoogled, Thorium, Nanobrowser, Browser Use, agent-browser, Playwright). MPL-2.0 (Firefox, Zen, Floorp, Brave, Waterfox, Tor, Mullvad, LibreWolf, adblock-rust) is fine as a dependency or as isolated files that keep their header. Never copy GPL or AGPL code (BrowserOS, Helium, Cromite, qutebrowser, Vieb, luakit, vimb, Epiphany, Lightpanda, uBlock Origin). Never bundle CC BY-NC-SA data (DuckDuckGo Tracker Radar and blocklists, Disconnect).
10. **Do not fork an engine.** Zen, Floorp, Brave, Vivaldi, Helium and BrowserOS all pay a constant rebase tax (BrowserOS needs about 100 GB to build), and Verso died trying to keep up with Servo. System webviews are our advantage; everything above is designed to work without engine patches.

---

## 1. Browsers covered

The goal is to cover all popular open-source browsers. This is the full list from the five reports, with the one-line takeaway for each. "Reuse" is the code-reuse verdict for an MIT OR Apache-2.0 project.

| Browser | License | Engine | Reuse | The main thing to take from it |
|---|---|---|---|---|
| Zen | MPL-2.0 | Gecko fork | MPL file-level | Most complete open-source Arc: Spaces, Essentials, pinned reset, Glance, routing, split tree, Space Lock, live folders, spaces sync |
| Floorp | MPL-2.0 | Gecko fork | MPL file-level | Local automation server with token file, web panels, memory-threshold unload, the most careful backup rules |
| Firefox (desktop) | MPL-2.0 | Gecko | MPL file-level | `TabUnloader` weights, session file rotation and timing, containers, vertical tabs, split view |
| Chromium | BSD-3 | Blink | Yes | 30 `CannotDiscardReason`s, Memory Saver timers, background restore budget, tab groups data model |
| Brave (desktop and iOS) | MPL-2.0 | Chromium; iOS on WKWebView | MPL file-level | adblock-rust hybrid on WKWebView, shared pinned tabs, query stripping, containers, Leo agent tool schema, WebMCP |
| Vivaldi | UI proprietary | Chromium | Ideas only | Workspace Rules, Command Chains, Tab Tiling, hibernate a whole workspace, per-site blocker levels |
| Helium | GPL-3.0 | Chromium | No | Hibernate pins on close, lazy restore, Memory Saver default, offline bangs, Arc and Zen importers, pluggable sync vault |
| Ungoogled Chromium | BSD-3 | Chromium | Yes | Fail-safe "no phone home" (domain substitution plus a network block); flags as discoverable settings |
| Thorium | BSD-3 | Chromium | Yes | Release build tuning (LTO, PGO); ships ChromeDriver |
| Cromite | GPL-3.0 | Chromium | No | Per-site settings matrix (JS, images, adblock, WebRTC, JIT), internal firewall, "allow once" permissions |
| LibreWolf | MPL-2.0 | Gecko | MPL | One readable, versioned privacy-defaults file; clear-on-quit; cookie banner auto-reject |
| Tor Browser | MPL-2.0 | Gecko | MPL | Security levels per site; per-first-party circuit isolation via SOCKS auth; New Identity |
| Mullvad Browser | MPL-2.0 | Gecko | MPL | Always-private model; letterboxing; DoH or proxy per profile |
| Waterfox | MPL-2.0 | Gecko | MPL | adblock-rust operational rules (off-thread, atomic engine swap, build-id cache), iCloud Passwords backend, private tab in a normal window, tree tabs |
| DuckDuckGo macOS and iOS | Apache-2.0 | WKWebView | Yes | Best reference for our macOS port: `UnloadedTab`, suspension checklist, lazy loader budget, crash-loop detection, Fire Windows, SecureStorage, AI browser tools with consent, headless job runner |
| Firefox iOS (and Focus) | MPL-2.0 | WKWebView | MPL file-level | `Engine`/`EngineSession` abstraction, one session file per tab, auto-close by `lastExecutedTime`, content-blocker safelist trick, vendored Gecko form heuristics, `Summarizer.js` |
| GNOME Web (Epiphany) | GPL-3.0 | WebKitGTK | No | Idiomatic WebKitGTK: filter store with sidecar metadata, session state XML with crash markers, unresponsive-process dialog, web apps as profiles, WebDriver automation mode |
| Surf | MIT | WebKitGTK | Yes | Minimal recipe for an isolated WebKitGTK profile; every command reachable from an external one-liner; per-URI parameter overrides |
| Min | Apache-2.0 | Electron | Yes | Overlay placeholder stack, full-text history search, reader decision memory, Bitwarden and 1Password CLI adapters, tracking-parameter table |
| qutebrowser | GPL-3.0 | QtWebEngine | No | Click strategy (JS click, focus, native event), element-id registry, socket IPC naming, userscript env-var contract, throttled autosave with crash marker |
| Nyxt | BSD-3 | WebKitGTK, CEF | Yes | Multi-source command bar with marks and preview action, nfiles policies, shadow-root hints, built-in TOTP, MCP endpoint discovery file |
| Vieb | GPL-3.0 | Electron | No | Placeholder tab sleeping with idle timer and ignore list, containers with routing and temporary containers, IntersectionObserver hint visibility |
| luakit | GPL-3.0 | WebKitGTK | No | DOM work next to the page, host-routed `target=_blank`, formfiller DSL, per-origin JS bridge for internal pages, recovery session file |
| vimb | GPL-3.0 | WebKitGTK | No | Cross-origin frame hinting coordinated by the top frame; `flock` on shared files; autocmd events |
| Tridactyl | Apache-2.0 | Firefox extension | Yes | Command metadata generated from typed definitions; `composite` pipes; `tabopenwait`; bounded, defensive listener tracking |
| Ladybird | BSD-2 | LibWeb (own) | Yes | The cleanest tab discarder: blocker bitmask per reason, 5 s ticker only while a tab is hidden, one tab per tick, prefer the discard that ends a process |
| Servo, servoshell | MPL-2.0 | Servo | MPL | `WebViewDelegate` as a model for our engine event surface; `SiteDataManager` |
| Verso | Apache/MIT, archived | Servo | Yes | Warning: an embedder chasing a moving engine stalls |
| BrowserOS | AGPL-3.0 | Chromium fork | No | Agent ideas: ref-scoped snapshot, diff, untrusted fences, overlay with shield and take-over, per-agent tab group, credential routing, one-click MCP config writer, code-mode `run` tool |
| Nanobrowser | Apache-2.0 | Chrome extension | Yes | 11 control-layer invariants, three-outcome receipt, permission tiers, loop guards (`guards.ts`), redaction (`redact.ts`) |
| Browser Use | MIT | Chrome via CDP | Yes | Tab ownership (`owner`, `mark_tab`, `release_tabs`), WHATWG-correct domain matching (`domains.py`), network idle that ignores workers |
| Vercel agent-browser | Apache-2.0 | Chrome, Firefox, Safari drivers | Yes (Rust) | DOM walker without CDP (`dom_walk.rs`), auth vault with origin check, action policy, confirm or deny with expiry, skills in the binary |
| Lightpanda | AGPL-3.0 | Own headless (Zig) | No | Proof that agents do not need pixels |
| Steel, Stagehand, Playwright MCP, chrome-devtools-mcp | Apache-2.0, MIT, Apache-2.0, BSD-3 | Chromium drivers | Yes | Session API shape, action cache, `ariaSnapshot.ts` reuse, tool naming the market already knows |
| Arc, Dia, Sidekick, Orion | Closed | Chromium, WebKit | Nothing | Product reference only; Sidekick's shutdown is a warning about Chromium-fork businesses |

---

## 2. Feature matrix

Rows are features, columns are browsers, and the last column is our priority. Cells reflect what the surveys found in source or official docs.

Legend: **Y** = present, **P** = partial (behind a flag, via extension, only part of the feature, or inherited), **-** = not present or not found in the surveys. "Gecko priv" combines LibreWolf, Tor and Mullvad. "DDG" is DuckDuckGo macOS. "FFi" is Firefox iOS. "Epi" is Epiphany. "Qute" is qutebrowser. "Lady" is Ladybird. "BOS" is BrowserOS. "Water" is Waterfox.

Priority legend: **P0** = v1, **P1** = soon after v1, **P2** = later or optional, **No** = will not build.

### 2.1 Spaces, tabs, layout

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Spaces / workspaces | Y | Y | P | P | P | P | Y | - | - | Y | - | - | - | P | - | P | - | - | P0 |
| Isolated cookie store per Space | P | P | Y | Y | Y | Y | - | P | P | - | P | - | P | Y | P | - | P | P | P0 |
| URL to Space routing rules | Y | - | P | - | - | - | Y | - | - | - | - | - | P | Y | - | - | - | - | P1 |
| Temporary or burner Space | - | - | P | P | Y | - | - | Y | P | - | P | P | P | Y | - | - | Y | Y | P1 |
| Space Lock with OS auth | Y | - | - | - | - | - | - | P | - | - | - | - | - | - | - | - | - | - | P1 |
| Vertical sidebar tabs | Y | Y | Y | - | Y | Y | Y | Y | - | - | - | - | - | P | - | - | Y | - | P0 |
| Pinned tabs that reset to a pinned URL | Y | - | - | - | P | Y | P | P | - | - | P | P | - | - | P | - | - | - | P0 |
| Pinned tabs shared across windows | Y | - | - | - | Y | Y | - | Y | - | - | - | - | - | - | - | - | - | - | P0 |
| Essentials (favorites grid across Spaces) | Y | - | - | - | - | - | P | - | - | - | - | - | - | - | - | - | - | - | P0 |
| Folders / tab groups | Y | P | Y | Y | Y | - | Y | - | Y | - | - | - | - | - | - | Y | Y | - | P0 |
| Tree tabs | - | - | - | - | Y | - | - | - | - | - | - | - | P | - | - | - | Y | - | P2 |
| Live folders (RSS, GitHub) | Y | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | P2 |
| Auto-archive or auto-close old tabs | - | P | - | - | - | - | - | - | Y | - | - | - | - | - | - | - | - | - | P0 |
| Split view | Y | Y | Y | Y | Y | Y | Y | - | - | - | - | - | - | Y | - | - | - | - | P1 |
| Peek / glance overlay | Y | - | - | - | - | - | - | - | P | - | - | - | P | - | - | - | - | - | P0 |
| Little window for external links | Y | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | P1 |
| Compact / zen mode | Y | Y | - | - | - | Y | Y | - | - | Y | - | - | - | - | - | - | - | - | P1 |
| Web panels in the sidebar | - | Y | - | P | Y | - | Y | - | - | - | - | - | - | - | - | - | - | - | P1 |
| Boosts (per-site CSS and JS) | Y | - | P | P | - | - | - | - | - | Y | - | Y | Y | P | - | - | - | - | P2 |
| Window sync (same sidebar in every window) | Y | - | - | - | P | P | - | P | - | - | - | - | - | - | - | - | - | - | P1 |
| Tab hover previews from snapshots | Y | - | Y | - | - | - | - | Y | P | - | P | - | - | - | - | - | - | - | P1 |

### 2.2 Command bar and input

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Command palette with actions | Y | Y | P | P | Y | P | Y | - | - | Y | - | Y | Y | Y | P | - | - | - | P0 |
| Learns which result you pick | Y | - | P | P | - | - | - | - | - | - | - | - | - | - | Y | - | - | - | P0 |
| Multi-source with multi-select | - | - | - | - | - | - | - | - | - | P | - | P | Y | - | - | - | - | - | P1 |
| Offline !bangs | - | - | - | - | - | Y | - | - | - | Y | - | - | - | - | - | - | - | - | P1 |
| Command chains / macros | - | - | - | - | - | - | Y | - | - | - | - | Y | P | Y | - | - | - | - | P1 |
| Keyboard link hints | - | - | - | - | - | - | - | - | - | - | - | Y | Y | Y | - | - | - | - | P1 |
| Shortcut editor | Y | Y | - | - | - | - | Y | - | - | - | - | Y | Y | Y | - | - | - | - | P1 |
| Mouse gestures | - | Y | - | - | - | - | Y | - | - | - | Y | - | - | - | - | - | - | - | P2 |
| Per-URL settings cascade | P | - | P | P | Y | - | Y | P | - | P | - | Y | P | Y | - | - | Y | P | P1 |

### 2.3 Memory, sessions, robustness

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Sleep tabs under memory pressure | Y | Y | Y | Y | Y | Y | Y | Y | - | - | - | - | - | - | Y | P | Y | P | P0 |
| Sleep tabs after idle time | P | P | - | Y | Y | Y | Y | - | - | - | - | - | - | Y | Y | P | - | - | P0 |
| Manual sleep of tab, folder or Space | Y | - | Y | - | - | Y | Y | - | - | - | - | - | - | Y | Y | - | - | - | P0 |
| Page veto (form edits, unsaved input) | - | - | - | Y | Y | Y | - | Y | - | - | - | - | - | - | Y | - | - | - | P0 |
| Lazy session restore | Y | P | Y | Y | Y | Y | Y | Y | Y | - | Y | Y | - | Y | - | P | Y | P | P0 |
| Background restore budget | - | - | P | Y | P | - | - | Y | - | - | - | - | - | - | - | - | - | - | P0 |
| Atomic session writes with rotation | Y | Y | Y | Y | P | P | - | Y | Y | Y | Y | Y | P | - | - | - | Y | P | P0 |
| Rolling or kinded backups | Y | Y | Y | - | - | - | Y | - | - | - | - | - | P | - | - | - | - | - | P0 |
| Crash marker and recovery | Y | P | Y | Y | P | P | - | Y | - | - | Y | Y | P | - | Y | - | P | P | P0 |
| Crash-loop detection | - | - | - | - | - | - | - | Y | - | - | P | - | - | - | - | - | - | - | P0 |
| Unresponsive page dialog with terminate | - | - | Y | Y | Y | Y | Y | - | - | - | Y | - | - | - | Y | - | Y | Y | P0 |
| Per-tab memory view | - | P | Y | Y | P | P | - | P | - | - | Y | - | - | - | Y | - | P | P | P1 |

### 2.4 Sync, backup, data

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Account or server sync | Y | Y | Y | Y | Y | P | Y | Y | Y | - | Y | - | - | - | - | P | Y | P | No (v1) |
| E2E encrypted sync | Y | Y | Y | P | Y | Y | Y | Y | Y | - | Y | - | - | - | - | - | Y | P | P1 |
| Spaces and tabs sync | Y | Y | P | P | P | - | Y | - | P | - | P | - | - | - | - | - | P | - | P1 |
| File or cloud-folder backups | - | P | - | P | - | P | - | - | - | - | - | P | P | P | - | - | - | - | P0 |
| Import from Arc | Y | - | - | - | - | Y | - | - | - | - | - | - | - | - | - | - | - | - | P1 |
| Import from Chrome, Firefox, Safari | Y | P | Y | Y | Y | Y | Y | Y | - | - | Y | - | - | - | - | Y | Y | P | P1 |
| Full-text history search | - | - | - | - | - | - | - | - | - | Y | - | - | - | - | - | - | - | - | P1 |

### 2.5 Privacy and identity

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Built-in ad and tracker blocking | P | P | Y | - | Y | Y | Y | Y | Y | Y | Y | Y | Y | Y | Y | P | Y | Y | P1 |
| Tracking-parameter stripping | P | P | Y | - | Y | - | Y | - | - | Y | - | - | - | - | - | - | - | Y | P1 |
| Cookie banner handling | - | - | Y | - | Y | P | - | Y | - | - | Y | - | - | - | - | - | - | Y | P1 |
| Fire / burn Space data | - | - | P | - | Y | Y | - | Y | - | - | - | - | - | P | - | - | P | Y | P1 |
| Security levels per site | - | - | - | - | P | - | - | - | - | - | - | P | P | - | - | - | - | Y | P1 |
| Password manager and autofill | Y | Y | Y | Y | Y | - | Y | Y | Y | Y | Y | P | Y | - | - | P | Y | P | P0 |
| Bitwarden / 1Password adapters | - | - | - | - | - | - | - | P | - | Y | - | Y | P | - | - | - | - | - | P1 |
| Built-in TOTP | - | - | - | - | - | - | - | - | - | - | - | - | Y | - | - | - | - | - | P1 |
| Reader mode | Y | Y | Y | P | Y | - | Y | - | Y | Y | Y | P | P | Y | - | - | Y | Y | P1 |
| Web extensions | Y | Y | Y | Y | Y | Y | Y | Y | - | P | P | - | - | P | P | Y | Y | Y | P2 |

### 2.6 Agents and automation

| Feature | Zen | Floorp | Firefox | Chromium | Brave | Helium | Vivaldi | DDG | FFi | Min | Epi | Qute | Nyxt | Vieb | Lady | BOS | Water | Gecko priv | Ours |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| CLI controls running instance | P | Y | P | - | - | - | - | - | - | - | P | P | Y | P | - | Y | - | - | P0 |
| External automation protocol | P | Y | Y | Y | Y | Y | P | P | - | - | Y | - | Y | - | Y | Y | Y | P | P0 |
| MCP server | - | Y | - | - | - | - | - | - | - | - | - | - | Y | - | - | Y | - | - | P0 |
| In-browser AI with browser tools | - | P | P | P | Y | - | - | Y | P | - | - | - | - | - | - | Y | - | - | P1 |
| Accessibility snapshot with refs | - | P | - | - | P | - | - | - | - | - | - | P | P | - | - | Y | - | - | P0 |
| Headless or hidden agent instances | - | Y | P | P | P | - | - | Y | P | - | P | - | - | - | Y | Y | - | - | P0 |
| Agent highlight overlay and banner | - | Y | - | - | - | - | - | - | - | - | - | - | - | - | - | Y | - | - | P0 |
| Per-agent tab groups | - | - | - | - | Y | - | - | - | - | - | - | - | - | - | - | Y | - | - | P0 |
| Credential fill hidden from the model | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | Y | - | - | P0 |
| Consent gate for sensitive actions | - | - | - | - | Y | - | - | Y | - | - | - | - | - | - | - | Y | - | - | P0 |
| Session replay or demo recording | - | P | - | - | - | - | - | - | - | - | - | P | - | P | - | Y | - | - | P1 |
| WebMCP (page-declared tools) | - | - | - | - | Y | - | - | - | - | - | - | - | - | - | - | - | - | - | P2 |

Takeaways from the matrix:
- Zen covers the Arc column, DuckDuckGo covers the "how do you do this on WKWebView" column, and BrowserOS covers the agent column. No single browser covers all three, which is exactly our position.
- Nobody ships file or cloud-folder backups as a first-class feature, and nobody ships time-based auto-archive in open source. Both are ours to design.
- Credential fill hidden from the model and consent gates exist in only two or three projects; they are where we can lead.

---

## 3. Ranked ADOPT list (deduplicated)

Each item appears once, with every browser it came from. Ranking within a tier is by dependency order first (what other items need), then user value.

Platform columns say how we build it on each webview. "wry" means wry 0.58.2 exposes it directly. "native" means we reach the raw object through `WebViewExtMacOS::webview()`, `WebViewExtWindows::webview()/controller()/environment()` or `WebViewExtUnix::webview()` and call the OS API through `objc2`, `webview2-com` or `webkit2gtk`.

### 3.1 P0: build in v1

| # | Feature | Learn from (source) | macOS (WKWebView) | Windows (WebView2) | Linux (WebKitGTK) |
|---|---|---|---|---|---|
| 1 | **Logical tab record separate from the live webview**, plus a `PlatformTab` trait so policy code is engine-free | DDG `Tab/Model/UnloadedTab.swift`, `AnyTab.swift`; Firefox iOS `BrowserKit/Sources/WebEngine/EngineSession.swift`; Servo `webview_delegate.rs` | Rust struct; webview created on demand | Same | Same |
| 2 | **Space = storage partition** (16-byte UUID per Space), isolation on by default, optional "share with Space X" | Firefox `ContextualIdentityService.sys.mjs`; Brave `components/containers/`; Vieb `tabs.js` partitions; Nyxt `renderer/gtk.lisp` context table; Surf `newview()` | wry `with_data_store_identifier` (macOS 14+), `fetch_data_store_identifiers`, `remove_data_store` | wry `with_profile_name` in one shared `with_environment` (profiles share the browser process; not one user-data folder per Space) | `WebContext::new(Some(spaces/<id>))` (own `WebKitWebsiteDataManager`) |
| 3 | **Typed command registry** that generates the command bar, CLI (`clap`), MCP tool schemas (`schemars`), help and keybindings | Tridactyl `scripts/build.sh` metadata; Nyxt `define-command`; qutebrowser `cmdutils.register` | Pure Rust | Pure Rust | Pure Rust |
| 4 | **Control socket**: JSON-RPC with ids, results and an event subscription; per-profile Unix socket or named pipe, mode 0600 in a 0700 dir; `protocol_version`; 1 MB request cap; endpoint discovery file; CLI is a client, MCP is a stdio bridge; optional loopback HTTP off by default, with bearer token and Origin check | qutebrowser `misc/ipc.py`; Floorp `os-server/token-file.sys.mts`; Nyxt `mcp.lisp` discovery file; DDG `AutomationServerCore.swift` caps | `interprocess` or tokio Unix socket | Named pipe with owner-only ACL | Unix socket |
| 5 | **Session store**: compressed JSON snapshot, atomic write (temp file, fsync, rename), `recovery` / `recovery.bak` / `clean` / `previous` / `upgrade-<ver>` x3, corrupt-file fallthrough; dirty flag, 15 s active, 1 h idle, flush on quit and system sleep | Firefox `SessionFile.sys.mjs`, `SessionWriter.sys.mjs`, `SessionSaver.sys.mjs`; qutebrowser `sessions.py` crash marker; luakit `session.lua`; Min `sessionRestore.js` "write only on change" | Pure Rust (`tempfile`, `zstd`) | Same | Same |
| 6 | **Per-tab state blob in its own file** (`tabs/<uuid>.state`) with GC of orphans | Firefox iOS `TabSessionStore.swift`; Epiphany `ephy-session.c` | `interactionState` bytes (macOS 12+) | Our own JSON back list from `HistoryChanged` / `NavigationCompleted` (no history API exists) | `webkit_web_view_session_state_serialize` |
| 7 | **Tab sleeping** with blockers, triggers, ordering and pacing (full policy in section 4) | Ladybird `TabDiscarder.cpp`, `DiscardBlockers.h`; Chromium `discard_eligibility_policy.cc`, `memory_saver_mode_policy.cc`; Firefox `TabUnloader.sys.mjs`; DDG `TabSuspensionExtension.swift`; Floorp `tab-auto-unload/index.ts`; Vieb `pagelayout.js` | Save `interactionState` + `takeSnapshot`, drop the webview | `TrySuspend` freeze tier, then destroy with our history list | `get_session_state` + `webkit_web_view_get_snapshot`, destroy |
| 8 | **Lazy restore with a budget**: only the selected tab per visible Space gets a webview; warm at most 20 tabs (10 adjacent), 3 at a time, pause while the user navigates, stop below 150 MB free, skip tabs unused for 30 days | DDG `TabLazyLoader.swift` (20/10/3); Chromium `background_tab_loading_policy.h`; Helium `lazy-session-restore.patch`; Firefox `restore_on_demand` | Pure Rust scheduling | Same | Same |
| 9 | **Crash handling**: auto-reload once; a second crash within 5 s is a crash loop and shows an error page; distinct "exceeded memory limit" reason; unresponsive dialog with terminate; crashed tab becomes Sleeping with "tap to reload"; refuse to overwrite a good session after a crash at startup | DDG `TabCrashRecoveryExtension.swift`; Epiphany `ephy-web-view.c`, `ephy-session.c` | wry `with_on_web_content_process_terminate_handler` | `ProcessFailed` (incl. render process unresponsive) | `web-process-terminated`, `is-web-process-responsive`, `webkit_web_view_terminate_web_process` |
| 10 | **Pinned tabs that remember a home URL**: changed indicator, reset button, "replace pinned URL with current", Cmd+W behavior list (`close`, `reset`, `switch`, `reset-switch`, `unload-switch`, `reset-unload-switch`), shared across windows, hibernate instead of close | Zen `ZenPinnedTabManager.mjs`; Helium `pins/hibernate-on-close.patch`; Brave `shared_pinned_tab_service.cc`; DDG `PinnedTabsManager.swift` | App state; one live webview, moved with wry `reparent`, a snapshot image in other windows | Same (`reparent`) | Same (`reparent`; spike focus behavior) |
| 11 | **Essentials, folders and Today tabs per Space** | Zen `ZenFolders.mjs`, `getEssentialsSection`; Chromium `tab_group_visual_data.h` | App state | App state | App state |
| 12 | **Auto-archive Today tabs** (12 h / 24 h / 7 d / 30 d / never per Space, from `last_selected_at`), archive keeps URL, title, favicon, snapshot and state blob for 30 days, then record only; searchable in the command bar | Arc (closed, product); Firefox iOS `TabManagerImplementation.swift` auto-close cutoff; Floorp workspace archive UX | Pure Rust | Same | Same |
| 13 | **Rolling local backups** of kinds `auto` / `manual` / `pre-restore`, at most one per 3 h span, keep 20; retention never deletes the file just written or recent pre-restore files; clean up leftover temp files; tolerate clock moving backwards | Zen `ZenSessionManager.sys.mjs`; Floorp `workspaces-backup-service.ts`, `backup-types.ts` | Pure Rust | Same | Same |
| 14 | **Encrypted cloud-folder backups**: sealed bundles `<device-id>/<timestamp>.bundle` with a manifest (app and schema version), `age` or XChaCha20-Poly1305 with a key in the OS keychain (optionally a recovery phrase), SQLite captured via `VACUUM INTO` or the backup API, never the live DB; cookies and vault excluded by default | Helium sync vault provider idea; Floorp backup rules; Nyxt nfiles policies | Default folder `~/Library/Mobile Documents/com~apple~CloudDocs/<App>/`; placeholders need `NSFileCoordinator` / `startDownloadingUbiquitousItem` | OneDrive, Dropbox, any folder | Any folder |
| 15 | **Data file hygiene**: backup on read error, reload on external change, WAL SQLite with `synchronous=NORMAL`, `flock` for files shared between instances | Nyxt `user-files.lisp` (nfiles); vimb `file-storage.c`; luakit `history.lua` (as the thing not to do: `synchronous=OFF`) | `notify`, `fs4` | Same | Same |
| 16 | **Command bar**: sources for actions, tabs across Spaces, archive, history, bookmarks; every term must match in any order; input cap; cancel stale queries; decaying pick learner (prefix up to 24 chars, 16 prefixes per command, 30-day half-life, habit above 0.5, forget below 0.05) | Zen `ZenUBResultsLearner.sys.mjs`; qutebrowser `listcategory.py`, `histcategory.py`; Nyxt `prompt-buffer.lisp` | Our UI webview | Same | Same |
| 17 | **Peek**: modifier-click (default Shift) in an isolated-world script, security check, then a child webview in the same data store drawn above the page with a dimmed snapshot backdrop; Esc closes; promote to a tab by moving the webview, not reloading; auto-peek for cross-domain links from pinned "app" tabs | Zen `ZenContentHandlerChild.sys.mjs`, `ZenGlanceManager.mjs` | Init script + second webview stacked by NSView order | Same; stacking spike (sibling HWND z-order or visual hosting) | Same; `GtkOverlay` spike; `with_related_view` to share the parent's web process |
| 18 | **Overlay strategy**: our UI cannot paint over a page webview, so stack a transparent overlay webview for the command bar and peek, and fall back to a placeholder stack of reasons (hide the live view, show a 1/10 resolution capture) for full-window overlays | Min `js/webviews.js` `requestPlaceholder` | NSView ordering; `takeSnapshot` | z-order spike; `CapturePreview` | `GtkOverlay`; `get_snapshot` |
| 19 | **Internal pages on a custom scheme** with a per-origin IPC allowlist (only our pages can call privileged functions) | DDG `DuckURLSchemeHandler.swift`; Firefox iOS `internal://`; luakit `chrome_wm.lua` `register_function` | wry `with_asynchronous_custom_protocol` | wry (served as `http(s)://<scheme>.localhost`) | wry |
| 20 | **Injected script architecture**: one manifest, scripts grouped by frame (main or all) and timing (start or end), privileged code in an isolated world, a per-launch security token in every message, frozen helper functions, decisions made from the native frame origin, never from page-supplied data | Firefox iOS `UserScripts/` layout, `__firefox__.js`; Brave `RequestBlockingScript.js`; DDG `UserScripts.swift`, `UserScriptMessaging.swift` | `WKUserScript` + `WKContentWorld`, `frameInfo.securityOrigin` | No isolated world for init scripts: token + captured builtins at document start; CDP `Page.createIsolatedWorld` for agent calls | `webkit_user_script_new_for_world`, script worlds |
| 21 | **Agent page model**: accessibility snapshot with `[ref=eN]`, refs scoped to `frame:document` and invalid after navigation (fail closed), iframes stitched inline, visible-only by default; same pipeline powers human link hints | BrowserOS `snapshot.ts`, `refs.rs`; Nanobrowser `AGENTS.md`; agent-browser `dom_walk.rs` (Apache-2.0); Playwright `ariaSnapshot.ts`, `roleUtils.ts` (Apache-2.0); qutebrowser `webelem.js` id registry; Vieb `follow.js` IntersectionObserver; Tridactyl `lib/dom.ts` listener tracking | Probe in a `WKContentWorld`, all frames (`forMainFrameOnly:false`), per-frame calls via `evaluateJavaScript(_:in:in:)` | Probe via init script, or CDP `Accessibility.getFullAXTree` as an optimization | Probe in a named world, `INJECT_ALL_FRAMES` |
| 22 | **Action loop contract**: pre-checks (visible, stable 2 frames, enabled, not covered via `elementFromPoint`); click strategy (JS `click()` for plain links, `focus()` for fields, native trusted event otherwise); host-routed `target=_blank` and `window.open`; never resend input; three-outcome receipt (dispatched, page reacted, expected state reached); bounded diff since last snapshot; settle detection via a MutationObserver counter read in the same call plus network idle that ignores workers | Nanobrowser invariants; qutebrowser `webelem.py` `click`; luakit `follow_wm.lua`; BrowserOS `diff.rs`, `settle.rs`, `page_signals.rs`; Browser Use `network_idle.py` | Synthesized `NSEvent`s into the WKWebView (spike for non-key windows); `WKNavigationDelegate` for navigations | CDP `Input.dispatchMouseEvent` / `dispatchKeyEvent` via `CallDevToolsProtocolMethod`; `WebResourceRequested` for network idle | Synthesized GDK events, or WebKit automation session; `resource-load-started` |
| 23 | **Tool surface**: `tabs`, `open` (with wait state: `domcontentloaded`, `load`, `networkidle`, selector), `snapshot`, `act` (one flat schema, no nested unions; `kind` in click, type, fill, press, hover, focus, check, select, scroll, drag), `diff`, `read` (Readability + DOMPurify text), `grep`, `wait`, `screenshot`, `upload`, `download`, `handoff`, `record`; `eval` behind a per-Space permission; outputs clipped (title 256, url 1280, content 3000 code points) with `truncated` flags; large outputs to files | BrowserOS `registry.ts`; Tridactyl `tabopenwait`; DDG `BrowserToolOutputLimits.swift`; Firefox iOS `Summarizer.js`; Brave `browser/ai_chat/tools/` | Shared Rust core | Same | Same |
| 24 | **Tab ownership for parallel agents**: agents open background tabs only; `owner` is `you`, `none` (user's) or `taken`; per-agent folder inside the Space; `mark_tab(deliverable or handoff)`; `release_tabs()` closes unmarked agent tabs; lease blocks sleep and archive; per-tab lock; global concurrency cap tied to memory pressure | Browser Use `skills/browser-use/SKILL.md`; BrowserOS tab groups; DDG DBP `BrokerJobExecutionConfig.swift` (2 concurrent, per-job timeouts) | App state | Same | Same |
| 25 | **Background agent tabs that keep running** in an offscreen host window that shares the Space's persistent store; "show me" reparents into a visible window | DDG `WebViewHandler.swift`; Floorp `WebScraperServices.sys.mts` (1366x768 hidden instances) | wry `with_background_throttling(Disabled)` (macOS 14+, maps to `inactiveSchedulingPolicy = .none`) | Keep `IsVisible=true` in a hidden host HWND; never `TrySuspend` agent tabs (spike) | Keep the view mapped in an offscreen window (spike) |
| 26 | **Agent safety**: nonce-fenced untrusted page content; per-Space domain allowlist with WHATWG-correct canonicalization (IDNA, IPv4 forms, dot segments); action policy per category with confirm or deny that expires after 60 s and auto-denies without a TTY; permission tiers (read and move free, writes ask in Ask mode, pay, grant, secret input and page `prompt()` always go to a human); agents cannot change policy; never target internal pages or `file:` URLs; loop guards (repeat 3 in 6, no-effect nudge 2, stop 3, error stop 5); redaction of typed values in logs | BrowserOS `trust-boundary.ts`; agent-browser `policy.rs`; Browser Use `domains.py`; Nanobrowser `guards.ts`, `redact.ts`; DDG `BrowserToolPageAccess.swift`, `BrowserToolPermissions.swift` | Pure Rust | Same | Same |
| 27 | **Visible agent presence**: "agent is controlling this tab" banner, element highlights, input shield with a "take over" control, overlay disposes itself when heartbeats stop; sidebar badge per agent | Floorp `HighlightManager.ts`; BrowserOS `overlay.rs` | Isolated world (page cannot see or forge it) | Page world or CDP isolated world | Script world |
| 28 | **Hand-off**: agent calls `handoff` at login, captcha or 2FA; we notify, focus the tab, the user finishes, the agent resumes | BrowserOS | OS notification | Same | Same |
| 29 | **Vault and sign-in**: master key in the OS keychain, items AES-256-GCM (or SQLCipher with L1/L2 keys); `login <profile>` from the agent, origin check (saved eTLD+1 equals the tab's), fill in the isolated world with `setUserInput` (set value, dispatch `input` and `change`), secrets never returned to the agent; OS user presence per session or per use | agent-browser `auth.rs`; DDG `SecureStorage/` (SQLCipher, L1/L2, AES-GCM, PBKDF2); Firefox iOS `LoginsHelper.js`; BrowserOS `credential_routing.rs`; Min `keychainService.js`; Zen `ZenSpaceLock.sys.mjs` | `security-framework`; `LAContext` | `keyring` (Credential Manager) or DPAPI; Windows Hello | `keyring` (Secret Service); polkit best effort |
| 30 | **Form detection** by vendoring a proven classifier | DDG `duckduckgo-autofill` (Apache-2.0, has Apple and Windows interfaces) or Gecko `FormAutofillHeuristics`, `fathom.mjs`, `NewPasswordModel` via Firefox iOS `Assets/CC_Script/` (MPL-2.0 files) | Injected JS | Same | Same |
| 31 | **Turn off engine-owned password storage** so nothing lands outside our vault | wry `with_general_autofill_enabled` | Not applicable (WKWebView has none) | `IsPasswordAutosaveEnabled = false` | Not applicable |
| 32 | **Skills shipped in the binary**, versioned with it; installed stub tells the agent to load them; `skills.list` returns metadata only, bodies loaded on demand; one-click "connect agent" writes MCP config for Claude Code, Codex, Cursor, VS Code, Zed (always ask first) | agent-browser `cli/src/skills.rs`; DDG `LoadUserSkillBrowserTool.swift`; BrowserOS "Connected agents" | Pure Rust | Same | Same |
| 33 | **Zero phone-home**: one HTTP client with a host allowlist (list updates, update feed, user traffic); CI fails on unknown hosts; every service documented and self-hostable | Ungoogled `block-trk-and-subdomains.patch`; Cromite `Internal-firewall.patch`; Helium services | Pure Rust | Same | Same |
| 34 | **Private SPI availability tests**: any private selector we touch has a unit test that fails when it disappears, plus a public fallback | DDG `WKWebViewPrivateMethodsAvailabilityTests.swift` | XCTest-like Rust test via `objc2` `respondsToSelector` | Same idea for undocumented flags | Same |
| 35 | **Release build tuning**: `lto`, `codegen-units = 1`, `panic = "abort"`, `strip`, PGO via `cargo-pgo` trained on sidebar, command bar and blocker paths | Thorium `args.gn`; Zen `ZenPGOTraining.sys.mjs` | Cargo profile | Same | Same (plus BOLT) |

### 3.2 P1: soon after v1

| # | Feature | Learn from (source) | macOS | Windows | Linux |
|---|---|---|---|---|---|
| 36 | **Ad and tracker blocking via adblock-rust**: lists downloaded at runtime; `FilterSet::into_content_blocking()` to WebKit JSON split at 150k rules; compiled lists cached by `list@version`, stale ones deleted, fallback to a bundled list on compile failure; standard vs aggressive variants via a first-party `ignore-previous-rules` rule; per-site off via an appended `ignore-previous-rules` + `if-domain`; one process-wide engine, mmapped with `deserialize_from_owner`; cosmetic selectors and scriptlets via `url_cosmetic_resources` and a MutationObserver feeding `hidden_class_id_selectors`; sidecar metadata (source, checksum, last update), refresh 24 h, 28 days on metered networks; blocked-document interstitial with session "load anyway" | Brave iOS `ContentBlockerManager.swift`, `CosmeticFilteringTabHelper.swift`; adblock-rust `content_blocking.rs`, `engine.rs`; Firefox iOS `ContentBlocker+Safelist.swift`; DDG `ContentBlockerRulesManager.swift`; Epiphany `ephy-filters-manager.c`; Waterfox `blocker/README.md` | `WKContentRuleListStore`, attached per webview via `WKUserContentController` (`with_webview_configuration`) | `AddWebResourceRequestedFilterWithRequestSourceKinds` before first navigation; `check_network_request` in the handler; keep it allocation-light | `WebKitUserContentFilterStore`, `webkit_user_content_manager_add_filter`; later a web-process extension for what JSON cannot express |
| 37 | **Space Routing rules**: ordered rules (`contains`, `equal-to` after normalizing scheme, `www.` and trailing slash, case-insensitive `regex`), target Space, most recent Space or Little Window, separate default for external links, loop guard; decided before the webview exists so the right store is used; "isolated" Spaces keep tabs inside their sites | Zen `ZenSpaceRoutingManager.sys.mjs`; Vivaldi Workspace Rules; Multi-Account Containers `assignManager.js`; Vieb `s:usematching`; Tridactyl `autocontainers.ts` | wry `with_navigation_handler` (cancel, reopen in target Space), `with_new_window_req_handler` | Same | Same |
| 38 | **Split view as a tree** of row or column nodes with percentage sizes; collapse single-child nodes and merge same-direction nodes; cap at 4 panes; Tab Tiling from a selection | Zen `ZenViewSplitter.mjs`; Vivaldi Tab Tiling; Firefox `TabSplitViewState.sys.mjs` | N child webviews, `set_bounds` | Same | Same |
| 39 | **Window sync**: the sidebar is global; the live page moves to whichever window activates it; other windows show a snapshot | Zen `ZenWindowSync.sys.mjs` | wry `reparent` | Same | Same (focus spike) |
| 40 | **Space Lock** with OS auth after N idle minutes (default 5); also the gate for agent vault use | Zen `ZenSpaceLock.sys.mjs` | `LAContext` | `UserConsentVerifier` | polkit or none |
| 41 | **Fire / Burn a Space or a domain** honoring a fireproof list; Shred: delayed per-site forget when the last tab closes, finished at next launch if killed; temporary Spaces wiped at startup | DDG `Fire.swift`, `WebsiteDataStore.swift`, `FireproofDomains.swift`; Brave iOS `TabManager.swift`; Vieb `index.js` temp partitions | `WKWebsiteDataStore.removeData`, iterate `WKHTTPCookieStore` | `Profile.ClearBrowsingDataAsync` | `webkit_website_data_manager_clear` / `_remove` |
| 42 | **Little Window** for external links, promotable into a Space; remembers size per screen | Zen `ZenLittleWindow.sys.mjs` | New small window + one webview | Same | Same |
| 43 | **Web panels**: `{id, type, url, icon, space, zoom, user_agent, width}`, mobile UA toggle, floating mode, auto-unload | Floorp `panel-sidebar/utils/type.ts`; Vivaldi; Brave | Extra webview, wry `with_user_agent` | Same | Same |
| 44 | **Per-site settings** resolved most-specific-domain-wins: JS, images, autoplay, UA, zoom, blocker level, permissions (allow, block, ask, allow once, until tab closes) | qutebrowser `configutils.py`; luakit `domain_props.lua`; Tridactyl `seturl`; Vieb `permission*`; Cromite site settings | `WKWebpagePreferences.allowsContentJavaScript` per navigation; `WKUIDelegate` media decisions | `IsScriptEnabled` per webview set before navigating; `PermissionRequested` | `WebKitSettings` per view; `permission-request` |
| 45 | **Security levels per Space or site**: Standard, Safer (JS off on http, no media autoplay), Safest (JS off, Lockdown) | Tor `SecurityLevel.sys.mjs` | `isLockdownModeEnabled` (14+), JS per navigation | JS per view; JIT only per environment | `WebKitSettings`; JIT process-wide |
| 46 | **Reader mode and agent `read`**: Readability + DOMPurify in an isolated world, `isProbablyReaderable` gate, rendered on our custom scheme, private Spaces use an in-memory cache, decision memory per URL and domain (never auto-redirect a homepage) | Firefox iOS `ReaderMode.js`, `ReaderModeSchemeHandler`; Min `readerDecision.js`; Epiphany `ephy-reader-handler.c` | Isolated world + custom protocol | Page world + custom protocol | Script world + custom protocol |
| 47 | **Full-text history search**: extract page text in our script world on load, index locally | Min `fullTextSearch.js`, `textExtractor.js` | `tantivy` or SQLite FTS5 | Same | Same |
| 48 | **Tracking-parameter stripping** in the navigation handler with conditional rules (keep `mkt_tok` on unsubscribe paths), "copy clean link", HTTPS-first with exceptions, GPC | Brave `query_filter/browser/utils.cc`; Min `globalParamsToRemove`; LibreWolf strip list | Navigation handler; `make-https` rule | Navigation handler; `Sec-GPC` via `WebResourceRequested` | Navigation handler |
| 49 | **Cookie banners**: bundled Hush list (MIT) as content rules, optional autoconsent (MPL-2.0) | Epiphany `third-party/hush`; DDG autoconsent | Content rules | Request blocking or CSS injection | Content rules |
| 50 | **Password manager CLI adapters** (Bitwarden, 1Password) so users keep their vault; built-in TOTP | Min `bitwarden.js`, `onePassword.js`; Nyxt `mode/authenticator.lisp` | Spawn CLIs from Rust; `totp-rs` | Same | Same |
| 51 | **iCloud Passwords backend** (macOS 14+) after user approval; keep our own vault as the fallback (helper protocol is not public) | Waterfox `icloudpasswords/ApplePasswordManager.sys.mjs` | Apple helper | n/a | n/a |
| 52 | **Recording**: rrweb DOM recording plus our tool log for replay; video via window capture; injected cursor overlay and action captions | agent-browser `recording.rs`, `recording-cursor.js`; BrowserOS replay viewer | rrweb; ScreenCaptureKit | rrweb; Windows Graphics Capture or CDP `Page.startScreencast` | rrweb; PipeWire portal or `get_snapshot` loop |
| 53 | **Macros and command chains** recorded as JSON, shared format with agent replay and demo recording; `composite`-style pipes in the CLI | Vivaldi Command Chains; qutebrowser `macro-record`; Vieb recordings; Tridactyl `composite` | Pure Rust | Same | Same |
| 54 | **Event bus** for rules and agents: `tab.created`, `nav.committed`, `load.finished`, `history.state` (hook `pushState`/`replaceState`/`popstate`, never poll), `download.*`, `dialog.opened`, `auth.required` | vimb `autocmd.c`; Tridactyl autocmd `HistoryState` | wry handlers + init script | Same | Same |
| 55 | **Code-mode `run` tool** beside the discrete tools: a script against a typed SDK, sandboxed in `agentd`, not in the page | BrowserOS `run.ts`; Browser Use `cli_mcp.py` | `rquickjs` | Same | Same |
| 56 | **Tab snapshot store** (low-resolution WebP or HEIC) for hover previews, peek backdrop, sleeping tabs and the Space switcher, with cleanup | DDG `TabSnapshotStore.swift`; Zen hover previews | `takeSnapshot` | `CapturePreview` | `get_snapshot` |
| 57 | **Multi-device sync over the cloud folder**: each device writes only its own directory (`devices/<id>/log-<seq>.bin` + snapshots), typed records (`space`, `tab`, `folder`, `split`, `route`, `pinned`, `archive_item`, `setting`), last-writer-wins by hybrid logical clock, tombstones 90 days, fractional indexing for ordered lists, UUIDs never reused, per-Space opt-in, "never delete user data on wipe"; key shown as 24 words or QR | Zen `ZenSpacesSyncModel.sys.mjs`; Floorp `ADR-001-workspace-tab-sync.md`; Firefox `sync15/key_bundle.rs`; Brave `brave_sync/crypto/crypto.cc` | Pure Rust | Same | Same |
| 58 | **Importers**: Arc (`StorableSidebar.json` Spaces, pins, folders), Zen, Chromium (keychain "Safe Storage" key or DPAPI `Local State`), Firefox (key4.db + logins.json), Safari, HTML bookmarks | Helium importers (read for format, write our own); DDG `DataImport/` | Native readers | Same | Same |
| 59 | **External drivers for power users**: CDP port on Windows, WebDriver on Linux (`--automation-mode`), our protocol only on macOS | Epiphany `ephy-main.c`, `ephy-embed-shell.c` | Not available | wry `with_additional_browser_args("--remote-debugging-port=...")` | `webkit_web_context_set_automation_allowed` + WebKitWebDriver |
| 60 | **Evals harness**: fixture server, fake LLM, grader, leak check, budgets | Nanobrowser fixtures; BrowserOS `neo-evals` | CI | CI | CI |

### 3.3 P2: later or optional

| # | Feature | Learn from | Notes for system webviews |
|---|---|---|---|
| 61 | Boosts (per-site CSS and JS, Zap element picker, shareable) | Zen `boosts/`, Arc | `with_initialization_script` per origin; shadow-root styles via CSSOM on strict-CSP sites (Nyxt) |
| 62 | Live folders (GitHub PRs, issues, RSS) fetched with the Space's cookies, rescheduled after wake | Zen `ZenLiveFoldersManager.sys.mjs`, `ZenContainerFetch.sys.mjs` | Fetch in a hidden webview in the Space's store |
| 63 | Compact mode with hover tolerance outside the window | Zen `ZenMouseTracker.h` | `NSEvent.addGlobalMonitorForEvents`, `GetCursorPos` polling |
| 64 | Tree tabs mode, tab stacks | Brave `tree_tab_model.cc`, Waterfox `TreeTabsService.sys.mjs` | App state |
| 65 | WebMCP: document-start shim for `document.modelContext.registerTool`, tools surfaced through our MCP behind the same consent gate | Brave `web_mcp_injector.h`; agent-browser `webmcp.rs` | Main-world init script |
| 66 | Web extensions | DDG `WebExtensionManager+macOS.swift` | macOS 15.4+ `WKWebExtensionController`; WebView2 `AddBrowserExtension` (optional uBO Lite as separate program); none on Linux |
| 67 | Per-Space proxy (VPN, Tor via `arti` with one SOCKS username per Space) | Multi-Account Containers VPN; Tor `TorDomainIsolator.sys.mjs` | macOS 14+ `proxyConfigurations`; Windows needs a separate environment; Linux network session proxy. Never market as Tor-grade anonymity |
| 68 | Action cache (resolved selectors per site, replay without the LLM, invalidate on miss) and scheduled agents | Stagehand; BrowserOS schedules | Pure Rust |
| 69 | Hidden webview as a compute engine (WASM translation, local models) | Firefox iOS `TranslationsEngine.swift`; Brave `background_web_contents.h` | One shared hidden webview with a custom scheme |
| 70 | Freeze tier, per-tab memory view, site data manager per Space | Chromium freezing; Ladybird `TabPerformanceMonitor`; Servo `site_data_manager.rs` | WebView2 has real numbers via `GetProcessExtendedInfos`; others estimate |
| 71 | Keyschemes (CUA default, vi and Emacs optional), pointer mode, history tree, search across all tabs including sleeping tabs' stored text | Nyxt, Vieb, Nyxt 3 history-tree | Our keymap and data model |
| 72 | Letterboxing for privacy Spaces | Tor, Mullvad `RFPHelper.sys.mjs` | We own the frame; only meaningful with other uniformity |
| 73 | "Install site as app" windows | Epiphany `ephy-web-app-utils.c`; Vieb Erwic; Floorp PWA | Portal DynamicLauncher, helper app bundle, shortcut with args |

---

## 4. Tab sleeping and auto-archive: the heuristics to copy

This merges Ladybird (`TabDiscarder.cpp`, `DiscardBlockers.h`, `ViewImplementation.cpp`), Chromium (`cannot_discard_reason.h`, `discard_eligibility_policy.cc`, `memory_saver_mode_policy.cc`, `urgent_page_discarding_policy.cc`, `page_discarding_helper.cc`, `background_tab_loading_policy.h`), Firefox (`TabUnloader.sys.mjs`, `AvailableMemoryWatcher*.cpp`), DuckDuckGo (`TabSuspensionService.swift`, `TabSuspensionExtension.swift`, content-scope-scripts `tab-suspension.js`), Floorp (`tab-auto-unload/index.ts`, `idle-memory-reclaim/index.ts`), Vieb (`tabs.js`, `pagelayout.js`) and Helium (`memory-saving-by-default.patch`, `infinite-tab-freezing.patch`, `pins/hibernate-on-close.patch`).

### 4.1 Lifecycle tiers

```
Live(Foreground) <-> Live(Hidden, throttled) -> Frozen (WebView2 only) -> Asleep (webview destroyed) -> Archived (out of the sidebar)
                                                                              ^
                                    restored tabs start Asleep; the lazy loader wakes a budgeted few
```

| Tier | What happens | macOS | Windows | Linux |
|---|---|---|---|---|
| Hidden | Removed from the window or `set_visible(false)`; engine throttles timers and rAF | WebKit throttling; also `setAllMediaPlaybackSuspended` if not audible; agent tabs set `with_background_throttling(Disabled)` | Hidden controllers throttle | Hidden widgets throttle |
| Frozen | After 5 min hidden: CPU stops, state kept | Not available | `ICoreWebView2_3::TrySuspend` (requires `IsVisible = false`); do not combine with `MemoryUsageTargetLevel` | Not available |
| Asleep | Save state, destroy webview, sidebar shows dimmed favicon | `interactionState` + `takeSnapshot` | Our back list + current URL + `CapturePreview` | Serialized `WebKitWebViewSessionState` + `get_snapshot` |
| Archived | Record moves to the archive, still searchable | Pure Rust | Same | Same |

Before going Asleep, collect scroll position and non-password form values from the isolated-world collector with a 1 s budget (Ladybird `time_to_save_session_history_entry_states`). On wake, rebuild the webview in the same Space store, apply the blob, then restore scroll and form data after `DOMContentLoaded`.

### 4.2 Blockers (a bitmask per tab)

Ladybird's structure (blockers grouped by which discard reasons they apply to), extended with Chromium's reasons, DuckDuckGo's page veto and our agent-specific ones.

| Group | Blockers | Applies to |
|---|---|---|
| Hard (never overridden, except "Close") | `NotRestorable` (no URL, internal error page), `Visible` (foreground, in a split pane, in a peek), `CurrentTabOfSpace`, `Loading`, `DevToolsOpen`, `AwaitingPermissionPrompt`, `AgentLeased` (an agent task holds the tab), `Recording`, `EphemeralSpace` (sleeping would lose the only copy of its state; ask instead) | All reasons |
| Activity (skipped for an explicit user "Sleep") | `PlayingAudio` (muted counts as playing, as DuckDuckGo does), `RecentlyPlayedAudio` (60 s), `CapturingCamera`, `CapturingMic`, `SharingDisplay`, `UsingLocation`, `PictureInPicture`, `Fullscreen`, `DownloadInProgress`, `UserEdits` (focus or `input` in a field or contenteditable while visible; cleared on commit or submit), `PdfViewer` | Timer and pressure |
| Inactivity only | `TitleChangedWhileHidden`, `FaviconChangedWhileHidden` (a chat or mail tab doing work), `NotificationsGranted`, `UserExcluded` (URL patterns, also "always keep active"), `Pinned` (see 4.5), `RevisitedOften` (more than 15 revisits, Chromium `num_revisits`) | Timer only |

Do not use `beforeunload` as a signal: Ladybird's comment notes that many pages register it unconditionally. Use real edit tracking instead.

How each signal is read:

| Signal | macOS | Windows | Linux |
|---|---|---|---|
| Audio | `requestMediaPlaybackState` (12+) or a JS media probe (`!paused && !muted`); avoid private `_isPlayingAudio` | `IsDocumentPlayingAudio` + changed event | `is-playing-audio` |
| Camera, mic | KVO `cameraCaptureState`, `microphoneCaptureState` | Our permission handler + JS `MediaStreamTrack` hooks | `camera-capture-state`, `microphone-capture-state` |
| Display capture | `displayCaptureState` or JS hook on `getDisplayMedia` | JS hook | `display-capture-state` |
| PiP, fullscreen | JS `enterpictureinpicture`, `fullscreenchange` | Same + `ContainsFullScreenElementChanged` | JS |
| User edits | Isolated-world listener posting `canBeSuspended` (DuckDuckGo `tab-suspension.js` pattern) | Same, in page world with token | Script world |
| Title or favicon changed while hidden | wry `with_document_title_changed_handler` + favicon from JS | Same | Same |
| DevTools | wry `is_devtools_open` | Track our own `OpenDevToolsWindow` calls | wry `is_devtools_open` |

### 4.3 Triggers and defaults

| Trigger | Rule | Source |
|---|---|---|
| Idle timer (proactive) | Per-tab deadline starts on hide, cancels on show. One global 5 s ticker runs only while at least one tab is hidden (zero wakeups otherwise). Re-arm for the remainder after system sleep. Modes: Off, Conservative (2 h), Balanced (30 min, default), Aggressive (10 min). Per-Space override | Ladybird `did_hide_a_tab()`; Chromium per-tab timer with suspend-aware re-arm; Vieb `suspendtimeout`; DDG 10 min cutoff |
| Memory pressure (urgent) | On a critical signal, sleep **one** tab that has been hidden at least 10 min and has no hard or activity blocker, then re-check on the next tick (memory returns as processes exit). Keep sleeping on a timer while pressure persists | Ladybird critical path; Chromium `kSustainedPMUrgentDiscarding`; Firefox one tab per call; Floorp "process memory does not drop immediately" |
| Memory threshold (optional) | Sum WebContent RSS every 30 s; above a user threshold (default off, 2048 MB when on), sleep one tab per interval | Floorp `memoryThresholdMB` |
| Idle user | When the user is idle and RSS is above a floor: sleep hidden tabs older than the Balanced cutoff, set WebView2 `MemoryUsageTargetLevel = Low` on hidden views, drop snapshot caches | Floorp `idle-memory-reclaim` |
| Manual | Sleep tab, Sleep others, Sleep folder, Sleep Space, "Sleep all other Spaces" on Space switch (optional). Ignores activity blockers, never hard ones | Zen `unloadWorkspace`, `unloadAllOtherWorkspaces`; Helium hibernate command; Vivaldi workspace hibernation |
| Pinned Cmd+W | `unload-switch` and `reset-unload-switch` behaviors put a pin to sleep immediately | Zen `onCloseTabShortcut` |

Pressure sources:
- macOS: `DispatchSource.makeMemoryPressureSource(eventMask: .critical)` (warning also logged), plus a 10 s poll while pressured (Firefox `AvailableMemoryWatcherMac.cpp`).
- Windows: `CreateMemoryResourceNotification(LowMemoryResourceNotification)` plus `GlobalMemoryStatusEx`; optionally watch commit charge (Chromium `kDiscardOnCommitLimit`).
- Linux: PSI `/proc/pressure/memory` (`some avg10` threshold), fallback `MemAvailable` from `/proc/meminfo`.

### 4.4 Ordering

1. Filter out tabs with blockers for the current reason.
2. Weight: pinned +2, recently loading +8 (Firefox weights; tabs that are never discardable are already filtered).
3. Sort by weight, then by `hidden_since` (least recently seen first).
4. Break ties by "sleeping this frees a whole process" where the platform tells us the mapping: WebView2 `GetProcessExtendedInfos` (real), Linux `/proc/<pid>` of children (estimate), macOS only through private `_webProcessIdentifier`, so skip there in release builds. Exclude the 10 most recently used tabs from this reweighting (Firefox `MIN_TABS_COUNT`).
5. Footprint when unknown: assume 80 MiB per tab (Chromium default).

### 4.5 Decisions where sources disagree

| Question | Options seen | Decision |
|---|---|---|
| Can pinned tabs sleep? | Never (DuckDuckGo, Ladybird); weight only (Firefox); yes, hibernate on close (Helium) | Exempt from the idle timer, eligible under pressure with weight +2, and slept on explicit Cmd+W behaviors. Pins are cheap to reload and come back to their pinned URL anyway |
| Default idle time | 10 min (DDG, under pressure only), 15 to 30 min (system-webview report), 60 min (engines report), 2 to 6 h (Chromium) | Balanced 30 min. System-webview tabs share memory with the whole OS and wake fast thanks to `interactionState`; Chromium's hours are tuned for its own heavier tabs |
| Destroy vs throttle on macOS | `inactiveSchedulingPolicy = .suspend` light sleep vs destroy | Hidden tabs get WebKit's default throttling; Asleep always destroys. `.suspend` keeps the WebContent process alive and frees little |
| One tab or a batch under pressure | One per tick (Ladybird, Firefox, Floorp); batch older than cutoff (DuckDuckGo) | One per tick, ticks every 5 s while pressure lasts. A batch overshoots and kills tabs the user will want back |

### 4.6 Restore budget

- On launch every tab is Asleep. Only the selected tab of each visible Space is created (Helium `kDeferUntilActivation`, Firefox `restore_on_demand`).
- Then warm up to 20 tabs, of which up to 10 adjacent to the selected one, at most 3 loading at once, paused while the user navigates (DuckDuckGo `TabLazyLoader`). Stop when free memory drops below 150 MB, never warm tabs unused for 30 days (Chromium). On machines with 8 GB or less, lower the cap to 4 (Chromium `kMinTabsToLoad`).
- If the last two launches crashed during restore, start everything Asleep and show "Restore session" (crash-loop guard).

### 4.7 Agent rules

- `AgentLeased` is a hard blocker. An idle agent releases its lease after N minutes (default 10), so a forgotten agent does not pin memory forever.
- Agent tabs never enter the Frozen tier.
- Parallel agent tabs per Space are capped by a memory budget that uses the same ordering: when the cap is hit, new agent tabs wait in a queue (Tridactyl `tabqueue`) rather than evicting the user's tabs.

### 4.8 Auto-archive (Arc's Today tabs)

- Separate from sleeping. Unpinned Today tabs not selected for `archive_after` (per Space: 12 h default, 24 h, 7 d, 30 d, never) move to the Archive.
- Never archive tabs with `AgentLeased`, `UserEdits`, `PlayingAudio`, a `deliverable` or `handoff` mark, or tabs in a split with a pinned tab.
- The archive keeps URL, title, favicon, snapshot and state blob for 30 days, then deletes the blob and keeps the record, searchable in the command bar.
- Evaluate once per hour and on wake; remove in one batch and persist once (Firefox iOS removes without flushing per tab, then saves once).
- Restore from the archive goes to the Space it came from, Asleep, then selected.

---

## 5. Reusable crates and libraries

Verify each license at the pinned version when adding it; the values below are what the surveys found or what the projects publish. "Use" means our intended use.

### 5.1 Rust crates

| Crate | License | Use |
|---|---|---|
| `wry` | Apache-2.0 OR MIT | Webview layer on all three platforms |
| `tao` (or our own windowing) | Apache-2.0 OR MIT | Windows and event loop that wry targets |
| `objc2` and related framework crates | MIT | Raw WKWebView APIs (`interactionState`, `WKContentWorld`, capture-state KVO, `takeSnapshot`, `WKContentRuleListStore`) |
| `webview2-com`, `windows` | MIT; MIT OR Apache-2.0 | Raw WebView2 APIs (`TrySuspend`, `CallDevToolsProtocolMethod`, `WebResourceRequested`, `GetProcessExtendedInfos`) |
| `webkit2gtk` | MIT | Raw WebKitGTK APIs (session state, filter store, script worlds) |
| `adblock` (adblock-rust 0.14) | MPL-2.0 | Filter engine, Apple JSON export (`content-blocking` feature), cosmetic filters. Unmodified dependency; publish any changes to its files |
| `rmcp` | Apache-2.0 (some older parts MIT) | MCP server, stdio and streamable HTTP |
| `tokio`, `serde`, `serde_json` | MIT; MIT OR Apache-2.0 | Runtime and wire format |
| `schemars` | MIT | JSON Schema for MCP tools from the command registry |
| `clap` | MIT OR Apache-2.0 | CLI generated from the same registry |
| `interprocess` | Verify (published as permissive multi-license) | Unix socket and named pipe transport |
| `axum` | MIT | Optional loopback HTTP endpoint |
| `zstd`, `lz4_flex` | MIT (zstd C lib BSD); MIT | Session and backup compression |
| `tempfile` | MIT OR Apache-2.0 | Atomic writes (`NamedTempFile::persist`) |
| `rusqlite` (+ `bundled-sqlcipher`) | MIT (SQLCipher BSD-3) | History, archive, vault DB in WAL mode |
| `keyring` | MIT OR Apache-2.0 | Keychain, Credential Manager, Secret Service |
| `security-framework` | MIT OR Apache-2.0 | macOS Keychain with access control |
| `aes-gcm`, `chacha20poly1305` | MIT OR Apache-2.0 | Vault item and sync record encryption |
| `age` | MIT OR Apache-2.0 | Backup bundle encryption |
| `totp-rs` | MIT | TOTP codes in the vault |
| `bip39` | CC0-1.0 | 24-word recovery and pairing code |
| `url`, `idna`, `psl` or `publicsuffix` | MIT OR Apache-2.0 | WHATWG URL parsing, eTLD+1 for origin checks and allowlists |
| `similar` | Apache-2.0 | Bounded snapshot diffs (Myers) |
| `nucleo` | MPL-2.0 | Fuzzy matching in the command bar (MPL: keep as an unmodified dependency, or use `fuzzy-matcher`, MIT) |
| `tantivy` | MIT | Full-text history search (or SQLite FTS5, no extra crate) |
| `notify` | Verify by version (CC0-1.0 in older, MIT OR Apache-2.0 in newer) | Reload data files on external change |
| `fs4` or `fd-lock` | MIT OR Apache-2.0 | `flock` on shared files |
| `rquickjs` | MIT | Sandboxed code-mode `run` tool |
| `automerge`, `loro`, `yrs` | MIT | Only if last-writer-wins sync proves insufficient |
| `dogear` | Apache-2.0 | Bookmark tree merging if we sync bookmarks |
| `arti` | MIT OR Apache-2.0 | Optional Tor Space as an in-process SOCKS proxy (P2) |
| `cargo-pgo` (tool) | MIT OR Apache-2.0 | PGO builds |
| Mozilla `application-services` (`sync15`, `logins`, `places`, `tabs`) | MPL-2.0 (rc_crypto parts ISC) | Reference only; pulls NSS, heavy build. Read `key_bundle.rs` for record crypto design |

### 5.2 JavaScript assets we can ship (injected scripts)

| Library | License | Use |
|---|---|---|
| Playwright `packages/injected/src/ariaSnapshot.ts`, `roleUtils.ts` | Apache-2.0 | Accessibility snapshot and roles in our probe |
| agent-browser `cli/src/native/dom_walk.rs` (embedded JS) and `recording-cursor.js` | Apache-2.0 | DOM walk without CDP (iframes, open shadow roots, forms with shadowing names); cursor overlay for recordings |
| Nanobrowser `guards.ts`, `redact.ts` | Apache-2.0 | Port to Rust: loop guards and redaction |
| Tridactyl `lib/dom.ts` listener tracking, hint name generators | Apache-2.0 | JS-clickable element detection (bounded at 1000, pruned every 100) |
| Vimium hint label algorithm | MIT | Port to Rust instead of porting qutebrowser's GPL version |
| `@mozilla/readability` | Apache-2.0 | Reader mode and agent `read` |
| DOMPurify | MPL-2.0 OR Apache-2.0 | Sanitize page and reader output |
| rrweb | MIT | DOM recording for demos and replays |
| Dark Reader | MIT | Optional forced dark mode |
| Hush | MIT | Cookie-banner rules (WebKit JSON) |
| DuckDuckGo `duckduckgo-autofill`, `content-scope-scripts` | Apache-2.0 | Form detection and fill; page-veto and other page features |
| DuckDuckGo autoconsent | MPL-2.0 | Optional consent clicking, as a separate file |
| Gecko `FormAutofillHeuristics`, `FieldScanner`, `fathom.mjs`, `NewPasswordModel`, `PasswordGenerator` (via Firefox iOS `Assets/CC_Script/`) | MPL-2.0 | Alternative form classifier; keep as separate MPL files with headers |
| Min tracking-parameter table (`main/filtering.js`) | Apache-2.0 | Seed for parameter stripping |
| Brave `adblock-lists` (query filter, lists), `adblock-resources` (scriptlets, redirects) | MPL-2.0 | Lists and scriptlet resources as separate data files |

### 5.3 Data and tools with restrictions

| Item | License | Rule |
|---|---|---|
| EasyList, EasyPrivacy | GPL-3.0 OR CC BY-SA 3.0 (data) | Download at runtime; never compile into the binary |
| uBlock Origin lists and scriptlets, `bnema/ublock-webkit-filters` | GPL-3.0 | Download at runtime as separately licensed data, or skip; prefer Brave's MPL resources |
| uBlock Origin Lite | GPL-3.0 | Only as an optional WebView2 extension the user installs (aggregation) |
| DuckDuckGo Tracker Radar and tracker-blocklists, Disconnect lists | CC BY-NC-SA 4.0 | Never use |
| DuckDuckGo bang list | Check before bundling | Ship our own curated list if unclear |
| ffmpeg | LGPL or GPL by build | Call as an external process; prefer VideoToolbox and the OS encoders |

---

## 6. Pitfalls to avoid

### 6.1 Architecture

1. **Forking or bundling an engine** for anything: RFP, farbling in Blink, CNAME uncloaking, DoH inside the webview, codecs, DRM. Every fork in the survey pays a rebase tax, and Verso was archived for this reason.
2. **Electron or any bundled Chromium "just for the UI".** Our UI is one small webview on a custom scheme.
3. **Designing agents around CDP or private WebKit automation** (`_WKAutomationSession`). WKWebView has no public CDP. The injected probe plus native input is the primary path everywhere; CDP is a WebView2 optimization only.
4. **WebKitGTK web-process extensions as a design pillar.** They have no macOS or Windows equivalent. Use them only for optional Linux extras.
5. **Embedding a language runtime for configuration** (Python, Lisp, Lua). Declarative TOML plus external scripts and skills.
6. **Assuming WebView2 can restore back/forward history.** It cannot; keep our own list and document "URL-only restore" on Windows.
7. **One user-data folder per Space on Windows** or one process per window (Surf). Use WebView2 profiles in one environment.
8. **Private SPI without availability tests and a public fallback** (`_webProcessIdentifier`, `_isPlayingAudio`).

### 6.2 Tabs and memory

9. **Sleeping a tab that is playing media, capturing, in PiP, loading, edited, or driven by an agent.** This is the classic "my call died" bug; the blocker list in section 4.2 exists to prevent it.
10. **Using `beforeunload` as an "unsaved input" signal.** Too noisy; track real edits.
11. **Sleeping several tabs per pressure event,** or sleeping tab by tab without regard to processes when the platform tells us the mapping.
12. **Eagerly restoring every tab at launch.** The single largest startup RAM cost.
13. **Burner or ephemeral stores for agent tasks that are meant to reuse the user's sessions,** and the opposite: letting agents into sensitive Spaces without an explicit, time-boxed grant.

### 6.3 Data

14. **Live SQLite or session files inside iCloud Drive or Dropbox.** They corrupt mid-sync. Write sealed, versioned bundles.
15. **Several devices writing the same sync file** (conflict copies). One writer per file.
16. **Overwrite-only sync** (Tridactyl `firefoxsync*`). Merge per record with tombstones.
17. **`PRAGMA synchronous=OFF`** (luakit). Use WAL with `NORMAL`.
18. **Loading downloaded binary adblock caches.** Only load caches we wrote, keyed by our build id.
19. **Syncing cookies across devices by default,** or the vault through our own sync channel.

### 6.4 Agents and security

20. **Unauthenticated automation ports** (Nyxt MCP with eval, DuckDuckGo's debug server). Socket permissions or a token, Origin check, typed tools, eval gated.
21. **Fire-and-forget IPC** (qutebrowser) and **results polled from a file** (Vieb `--execute`). Request and response with ids.
22. **Synthetic DOM events as the only input path.** They are `isTrusted=false`, popup-blocked and ignored by many sites.
23. **Secrets visible to the model,** full unredacted URLs in tool output, agents acting on internal pages, `file:` URLs or private Spaces, and agents able to change their own permission policy.
24. **Polling for SPA URL changes.** Hook the History API.
25. **Unbounded listener tracking** (Vieb's strong `Map`). WeakMap or a capped, pruned set.
26. **Screenshot-first agents and in-browser planner/navigator splits.** Text snapshots and diffs are cheaper; Nanobrowser dropped multi-agent for one loop.
27. **Fetch/XHR patching as the main blocker** (Brave uses it only as a supplement). It adds latency and misses workers and `<img>`.

### 6.5 Product and license

28. **Spaces that share cookies by default** (Zen's default).
29. **Fingerprint-uniformity claims** we cannot keep on system webviews. JS farbling, if ever offered, is opt-in per Space with its limits stated.
30. **Disabling JIT, WebGL or WebRTC globally** (Cromite defaults). It contradicts "fast".
31. **Built-in mail, calendar, feeds, wallets, news, rewards** (Vivaldi, Brave). Out of scope and memory-hungry.
32. **Telemetry on by default** and remote kill switches as a core dependency (DuckDuckGo privacy-config, BrowserOS, Browser Use).
33. **Copying GPL or AGPL code** (BrowserOS, Helium, Cromite, qutebrowser, Vieb, luakit, vimb, Epiphany, Lightpanda, uBO), even "translated". Read for ideas, write from a spec.
34. **Bundling CC BY-NC-SA lists** or GPL-derived compiled filter JSON in the binary.
35. **Modal vim UX as the default** for an Arc-like product. Optional keyscheme only.
36. **Chromium Web Store CRX conversion hacks** (Floorp). Extensions only where the engine supports them.

---

## 7. Decisions on conflicts between reports

| Topic | Conflict | Decision |
|---|---|---|
| Minimum macOS | Isolated Spaces need macOS 14 (`WKWebsiteDataStore(forIdentifier:)`); `checkVisibility` needs Safari 17.4; `interactionState` needs 12 | Require macOS 14+. Feature-detect `checkVisibility` and fall back to bounding rect plus computed style |
| Session format | Snapshot (Firefox, Zen) vs command log (Chromium) | Snapshot. Our sessions are small; a log adds complexity for no gain |
| Agents in the user's Space vs a separate agent profile | Brave Leo uses a separate "AI browsing" profile; BrowserOS and Browser Use act in the user's sessions | Both: a Sandbox Space per run is the default for unknown agents; "use my Work Space" is an explicit, time-boxed grant with an activity log and a sidebar indicator |
| Snapshot code to start from | agent-browser `dom_walk.rs` vs Playwright `ariaSnapshot.ts` | Playwright `ariaSnapshot.ts` + `roleUtils.ts` for roles and names (closest to the format agents know), agent-browser's walker for frames, shadow roots and shadowed form properties. Both Apache-2.0 |
| Blocking on Windows | adblock-rust in `WebResourceRequested` vs uBO Lite extension | adblock-rust by default (one engine across platforms); uBO Lite as a user-installed option |
| Form classifier | duckduckgo-autofill (Apache-2.0) vs Gecko FormAutofill (MPL-2.0) | duckduckgo-autofill first (permissive, already has Apple and Windows interfaces); Gecko modules as a fallback in a separate MPL directory |
| Local sync format | CRDT (automerge, yrs) vs last-writer-wins records | LWW per record with HLC and tombstones; CRDT only if conflicts prove common |
| Compression | lz4 (Firefox, Zen, Floorp) vs zstd | zstd for backups and the session file; read lz4 only for imports |

---

## 8. Open spikes before committing

1. **Overlay stacking**: can a transparent overlay webview sit above page webviews with correct input routing on WebView2 (windowed vs visual hosting) and WebKitGTK (`GtkOverlay`)? Fallback is Min's placeholder.
2. **Background agent tabs**: does a hidden but "visible" host window avoid throttling on Windows and Linux, and do `CapturePreview` and `get_snapshot` work there?
3. **Trusted input on WKWebView**: which interactions (click, type, drag, file drop) work with synthesized `NSEvent`s when the window is not key?
4. **WebView2 isolated worlds for init scripts**: confirm none exist; if so, protect the bridge with a per-page nonce and builtins captured at document start.
5. **Strict CSP**: does a closed shadow root styled through CSSOM, created by a user script, render reliably on GitHub and banking sites in WKWebView and WebKitGTK?
6. **Per-tab process mapping on macOS** without private API, for process-aware sleeping. Fallback: total RSS of the process tree plus least-recently-seen ordering.
7. **WebView2 history**: is any acceptable rebuild possible (for example replaying `pushState` for same-origin SPAs), or do we ship URL-only restore?
8. **iCloud Drive placeholders**: reading other devices' sync logs when files are evicted (`.icloud` placeholders) needs `NSFileCoordinator` and download requests; measure latency.
9. **Passkeys in WKWebView**: apply early for the `com.apple.developer.web-browser.public-key-credential` entitlement.

---

## 9. Sources

All file-level links are in the five source reports in this directory, which pin commits or default branches as of 2026-12-24. The primary repositories:

- Zen https://github.com/zen-browser/desktop, Floorp https://github.com/Floorp-Projects/Floorp, Firefox https://github.com/mozilla-firefox/firefox, Firefox iOS https://github.com/mozilla-mobile/firefox-ios, application-services https://github.com/mozilla/application-services, Multi-Account Containers https://github.com/mozilla/multi-account-containers
- Chromium https://chromium.googlesource.com/chromium/src, Ungoogled https://github.com/ungoogled-software/ungoogled-chromium, Thorium https://github.com/Alex313031/thorium, Cromite https://github.com/uazo/cromite, Helium https://github.com/imputnet/helium
- Brave https://github.com/brave/brave-core, adblock-rust https://github.com/brave/adblock-rust, go-sync https://github.com/brave/go-sync
- LibreWolf https://codeberg.org/librewolf/settings, Tor Browser https://gitlab.torproject.org/tpo/applications/tor-browser, Mullvad Browser https://gitlab.torproject.org/tpo/applications/mullvad-browser, Waterfox https://github.com/BrowserWorks/Waterfox
- DuckDuckGo https://github.com/duckduckgo/apple-browsers, content-scope-scripts https://github.com/duckduckgo/content-scope-scripts, duckduckgo-autofill https://github.com/duckduckgo/duckduckgo-autofill
- Epiphany https://gitlab.gnome.org/GNOME/epiphany, Surf https://git.suckless.org/surf, Min https://github.com/minbrowser/min
- qutebrowser https://github.com/qutebrowser/qutebrowser, Nyxt https://github.com/atlas-engineer/nyxt, Vieb https://github.com/Jelmerro/Vieb, luakit https://github.com/luakit/luakit, vimb https://github.com/fanglingsu/vimb, Tridactyl https://github.com/tridactyl/tridactyl
- Ladybird https://github.com/LadybirdBrowser/ladybird, Servo https://github.com/servo/servo, Verso https://github.com/versotile-org/verso, Lightpanda https://github.com/lightpanda-io/browser
- BrowserOS https://github.com/browseros-ai/BrowserOS, Nanobrowser https://github.com/nanobrowser/nanobrowser, Browser Use https://github.com/browser-use/browser-use, agent-browser https://github.com/vercel-labs/agent-browser, Playwright https://github.com/microsoft/playwright, Playwright MCP https://github.com/microsoft/playwright-mcp, chrome-devtools-mcp https://github.com/ChromeDevTools/chrome-devtools-mcp, Stagehand https://github.com/browserbase/stagehand, Steel https://github.com/steel-dev/steel-browser
- wry https://github.com/tauri-apps/wry, rmcp https://github.com/modelcontextprotocol/rust-sdk, rrweb https://github.com/rrweb-io/rrweb
- Vivaldi (product reference only) https://vivaldi.com/blog/desktop/releases, https://help.vivaldi.com/desktop/tabs/workspaces/

Caveats carried over from the source reports: Arc, Dia and Vivaldi UI behavior come from product documentation, not source. Some WebView2 interface numbers and WebKit minimum OS versions were taken from vendor docs and must be confirmed in the spikes above. BrowserOS benchmark numbers are self-reported. Crate licenses marked "verify" must be checked at the version we pin.
