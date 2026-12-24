# Open-source privacy browsers and Chromium/Firefox forks: what to adopt

Research date: 2026-12-24. Scope: Brave, LibreWolf, Ungoogled Chromium, Mullvad Browser, Tor Browser, Thorium, Cromite, Helium, Waterfox. For each one: license, engine, notable features, how those features are built (with source links), performance and memory techniques, sync and backup, agent and automation hooks, and what we should ADOPT or AVOID for a Rust browser built on system webviews via wry (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux).

Method: I read the actual source trees (GitHub API for brave-core, Helium, Cromite, Thorium, Waterfox, ungoogled-chromium, adblock-rust, wry; GitLab API for Tor Browser and Mullvad Browser; Codeberg for LibreWolf; chromium.googlesource.com and the Firefox GitHub mirror for upstream policies) and the official docs for each webview. File paths below are real paths I checked on the default branch at research time. Branch-pinned links (Tor, Mullvad) will rot when those projects cut new branches, but the paths stay stable.

Priority legend: **P0** = ship in v1, **P1** = soon after v1, **P2** = later or optional. Feasibility legend per platform: **M** = macOS WKWebView, **W** = Windows WebView2, **L** = Linux WebKitGTK. "Yes" = public API, "Partial" = workable with caveats, "No" = not possible without bundling an engine.

---

## 1. TL;DR

1. **adblock-rust is directly reusable and is already the engine in two of the surveyed browsers (Brave and Waterfox).** It is MPL-2.0, a plain Rust crate (`adblock` 0.14.0, edition 2024), and has a `content-blocking` feature that converts ABP/uBO rules into Apple's content-blocker JSON. That one JSON format works on both WKWebView (`WKContentRuleListStore`) and WebKitGTK (`WebKitUserContentFilterStore`, since 2.24). On WebView2 we call `Engine::check_network_request` from the `WebResourceRequested` event. Cosmetic filtering and scriptlets come from `Engine::url_cosmetic_resources` and are injected as user scripts on all three platforms. Brave iOS has shipped this hybrid design for years (`ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/ContentBlockerManager.swift`, which enforces a 150,000 rule cap per list).
2. **Memory: one adblock engine for the whole app, loaded zero-copy.** The FlatBuffers rewrite in adblock-rust (Brave reported about 75% less engine memory) lets `Engine::deserialize_from_owner` run directly on an mmapped cache file. Keep one engine shared across all Spaces and tabs.
3. **Tab sleeping: copy the eligibility rules, not the engine.** Chromium's `CannotDiscardReason` enum (30 reasons) and Firefox's `TabUnloader` weights give us a tested policy. On system webviews, "discard" means destroying the webview after saving `WKWebView.interactionState` (M) or `webkit_web_view_get_session_state` (L), plus a snapshot. On W we get a real intermediate state through `TrySuspend` and `MemoryUsageTargetLevel`.
4. **Arc-like pins: Helium already built them on Chromium and the design maps well to us.** Persistent pins shared across windows that *hibernate when closed* instead of closing, a pinned URL that the pin can reset to, lazy session restore that never loads background tabs, and Memory Saver on by default (`patches/helium/core/pins/*`, `lazy-session-restore.patch`, `memory-saving-by-default.patch`). Brave does the same "one live webview, placeholders in other windows" pattern in `shared_pinned_tab_service.cc`. wry's `reparent` API makes that pattern cheap for us.
5. **Spaces = per-Space data stores, which every engine supports.** M: `WKWebsiteDataStore(forIdentifier:)` (macOS 14+, exposed by wry as `with_data_store_identifier`). W: WebView2 *profiles* inside one shared environment (wry `with_profile_name`), which share one browser process. L: one network session or `WebContext` data directory per Space. Brave's new Containers (`components/containers`, per-container `StoragePartition`, plus temporary containers) and Firefox containers (LibreWolf turns them on) confirm the UX.
6. **Agents: Brave's Leo "content agent" is the closest prior art.** It has a dedicated "AI browsing" profile, a tool set of click/type/scroll/drag/select/navigate/tab-management/wait with targets given as `{document_identifier, content_node_id}` or viewport coordinates, a "requires user interaction" flag for sensitive tools, and WebMCP injection (`document.modelContext.registerTool`). We should copy the tool schema and the consent model. Our differentiator is reusing the user's own Space sessions *by explicit grant*, instead of forcing a separate profile.
7. **Sync and backup: go local-first, with encrypted snapshots to a cloud folder.** Chromium's built-in local sync backend, Helium's "sync vault" with a pluggable storage provider, and Brave's seed-word sync chain all point the same way: the data model is the product, and the transport can be a file in iCloud Drive or Dropbox. Do not run a sync server in v1.
8. **Do not chase Tor/Mullvad-grade fingerprint uniformity.** It needs engine patches (RFP, letterboxing inside Gecko) that system webviews cannot take. Lean on what the engines already do (WebKit ITP and partitioning, WebView2 tracking prevention), add network-level protections we control, and offer optional letterboxing and per-site "lockdown" levels.
9. **License hygiene.** Reuse code from: adblock-rust, brave-core, Brave lists and resources, Tor/Mullvad/LibreWolf/Waterfox, and Mozilla application-services (all MPL-2.0, file-level copyleft). Ungoogled Chromium and Thorium are BSD-3. arkenfox is MIT. **Do not copy code** from Helium, Cromite, uBlock Origin, uBO Lite or AdGuard SafariConverterLib (all GPL-3.0). Read them for ideas only, or load them as separate programs where allowed.

---

## 2. What system webviews can and cannot do (reference matrix)

Every ADOPT item below is judged against this matrix.

| Capability | macOS WKWebView | Windows WebView2 | Linux WebKitGTK | wry exposure |
|---|---|---|---|---|
| Declarative network blocking | `WKContentRuleListStore` + `WKUserContentController.add(_:)` (Safari content-blocker JSON, about 150k rules per list, several lists allowed) | None natively; use `WebResourceRequested` | `WebKitUserContentFilterStore` (2.24+) + `webkit_user_content_manager_add_filter`, same JSON format | macOS: `with_webview_configuration` lets us pass our own `WKWebViewConfiguration`. Others: platform handles |
| Imperative per-request blocking | No public per-subresource hook (only navigation policy) | `AddWebResourceRequestedFilterWithRequestSourceKinds` (ICoreWebView2_22, covers service workers, shared workers and cross-origin iframes) + `WebResourceRequested`, with deferral | Web process extension `WebKitWebPage::send-request` signal (return TRUE to block) | Linux: `with_extensions_path` loads web process extensions |
| User scripts (document start, all frames, isolated world) | `WKUserScript` + `WKContentWorld` (11+) | `AddScriptToExecuteOnDocumentCreated`, `ExecuteScriptWithResult` | `WebKitUserScript`, `webkit_web_view_evaluate_javascript` with world name | `with_initialization_script` |
| User stylesheets | Via script, or `css-display-none` content rules | Via script | `WebKitUserStyleSheet` (public) | n/a |
| Per-Space cookie/storage isolation | `WKWebsiteDataStore(forIdentifier:)` (14+), `.nonPersistent()` | Profiles (`ICoreWebView2ControllerOptions.ProfileName`, `IsInPrivateModeEnabled`) in one environment | Separate `WebKitNetworkSession` / data dirs | `with_data_store_identifier` (M), `with_profile_name` / `with_environment` (W), `WebContext` (L), `with_incognito` |
| Per-Space proxy (Tor/VPN per Space) | `WKWebsiteDataStore.proxyConfigurations` (14+, SOCKS5/HTTP CONNECT) | Per environment only (`--proxy-server` in `AdditionalBrowserArguments`), so a separate environment and browser process | `webkit_network_session_set_proxy_settings` | `with_additional_browser_args` (W) |
| Save/restore back-forward history for sleeping tabs | `WKWebView.interactionState` (12+) | No API; keep URL plus our own history list | `webkit_web_view_get_session_state` + `webkit_web_view_session_state_serialize` | Platform handles |
| Suspend without destroying | Not public. Hidden views are throttled by WebKit. `setAllMediaPlaybackSuspended` / `pauseAllMediaPlayback` (12+) | `TrySuspend` / `Resume` (view must be hidden), or `MemoryUsageTargetLevel = Low` (ICoreWebView2_19), not both | Not public | `set_visible` |
| Renderer crash or kill notification | `webViewWebContentProcessDidTerminate` | `ProcessFailed` | `web-process-terminated` | `with_on_web_content_process_terminate_handler` (M) |
| Engine tracking protection | ITP and third-party storage partitioning by default | `PreferredTrackingPreventionLevel` (none/basic/balanced/strict) | `webkit_network_session_set_itp_enabled` | Platform handles |
| Per-navigation hardening | `WKWebpagePreferences.allowsContentJavaScript`, `isLockdownModeEnabled` (14+) | JS off via `ICoreWebView2Settings.IsScriptEnabled`, JIT off only per environment (`--js-flags=--jitless`) | `WebKitSettings` per view (JS, WebGL, media) | Platform handles |
| Automation protocol | Web Inspector (`isInspectable`, 13.3+). No public automation protocol, so drive it ourselves via JS plus native events | **Full CDP**: `CallDevToolsProtocolMethod`, or `--remote-debugging-port` so Playwright `connectOverCDP` works | WebKit WebDriver (`webkit_web_context_set_automation_allowed`) and Web Inspector | `with_devtools` |
| Browser extensions | No (Safari Web Extensions only work in Safari) | **Yes**: `AreBrowserExtensionsEnabled` + `ICoreWebView2Profile7.AddBrowserExtension` (MV3, e.g. uBO Lite) | No WebExtensions (web process extensions are native) | `with_browser_extensions_enabled`, `with_extensions_path` (W) |
| Screenshots and recording | `takeSnapshot`, `createPDF`, ScreenCaptureKit on our own window | `CapturePreview`, CDP `Page.captureScreenshot`, `Page.startScreencast` | `webkit_web_view_get_snapshot` | n/a |

---

## 3. adblock-rust deep dive: can it work with system webviews? Yes. Here is how.

### 3.1 Facts about the crate

- Repo: https://github.com/brave/adblock-rust. License **MPL-2.0**. Crate `adblock` **0.14.0**, edition 2024 ([Cargo.toml](https://github.com/brave/adblock-rust/blob/master/Cargo.toml)).
- Cargo features: `default = [embedded-domain-resolver, full-regex-handling, single-thread]`, plus `content-blocking` (Apple JSON export), `resource-assembler` (parses uBO-format resources), `css-validation` (validates cosmetic selectors with `cssparser` and `selectors`), `debug-info`. `single-thread` is faster and smaller but makes `Engine` neither `Send` nor `Sync`. Disabling `embedded-domain-resolver` lets you plug your own public-suffix resolver, which saves binary size.
- Source layout ([src/](https://github.com/brave/adblock-rust/tree/master/src)): `engine.rs`, `blocker.rs`, `cosmetic_filter_cache.rs`, `cosmetic_filter_cache_builder.rs`, `content_blocking.rs`, `lists.rs`, `request.rs`, `regex_manager.rs`, `optimizer.rs`, `network_filter_list.rs`, `flatbuffers/`, `data_format/`, `filters/`, `resources/`, `url_parser/`.
- Public API that matters to us ([engine.rs](https://github.com/brave/adblock-rust/blob/master/src/engine.rs)):
  - `Engine::new_with_filter_set(FilterSet)`. This drops the list sources to reduce peak memory.
  - `check_network_request(&Request) -> BlockerResult`. `BlockerResult` has `filter`, `exception`, `important`, `redirect`, `rewritten_url`, and `should_block()`. `Request::new(url, source_url, request_type, method)` is in [request.rs](https://github.com/brave/adblock-rust/blob/master/src/request.rs).
  - `get_csp_directives(&Request)` gives CSP injection for `$csp` rules.
  - `url_cosmetic_resources(url) -> UrlSpecificResources` gives `hide_selectors`, `procedural_actions`, `exceptions`, `injected_script` (assembled scriptlets) and `generichide`.
  - `hidden_class_id_selectors(classes, ids, exceptions)` gives generic cosmetic hiding, driven by a page-side MutationObserver that reports new classes and ids.
  - `use_resources(...)` / `use_resource_storage(...)` loads redirect and scriptlet resources.
  - `serialize()` / `deserialize()` / `unsafe deserialize_from_owner(T)`. The serialized format is a **local, architecture-specific cache** with a checksum. It skips FlatBuffer verification when the crate version matches. `deserialize_from_owner` uses the bytes **in place** (for example from an mmapped file) as long as they are 8-byte aligned. Never load a cache you did not write.
- `FilterSet::new(debug)` + `add_filter_list(...)` + `into_content_blocking() -> Result<(Vec<CbRule>, Vec<String>), ()>` (needs `debug = true`) produces correctly ordered Apple rules and the list of rules it could not convert ([lists.rs](https://github.com/brave/adblock-rust/blob/master/src/lists.rs)).
- Memory work: FlatBuffers and a zero-copy format moved the roughly 100k default filters out of heap structures. Brave reports about 75% lower engine memory (around 45 MB saved by default) from v1.85 ([Brave post](https://brave.com/privacy-updates/36-adblock-memory-reduction), [engineer write-up](https://shivankaul.com/blog/adblock-memory-reduction)).

### 3.2 What `content_blocking.rs` converts and drops

From [src/content_blocking.rs](https://github.com/brave/adblock-rust/blob/master/src/content_blocking.rs):

- Types: `CbRule { action, trigger }`, `CbType` (`Block`, `BlockCookies`, `CssDisplayNone`, `IgnorePreviousRules`, `MakeHttps`), `CbTrigger` (`url_filter`, `if_domain`/`unless_domain`, `resource_type`, `load_type`, `if_top_url`/`unless_top_url`), `CbRuleEquivalent` (one rule, or `SplitDocument` for rules that must become two).
- Network rules: `domain=` becomes `if-domain`/`unless-domain` (punycoded, `*`-prefixed). Exceptions become `ignore-previous-rules`. Resource types map image, media, script, style-sheet, document (subdocument), raw (xhr), font, popup. Object, ping, websocket and "other" have no equivalent.
- Cosmetic rules: become `css-display-none` with `url-filter: ".*"` and host lists.
- **Rejected** (the engine must still handle these at runtime): `$redirect`, `$generichide`, `$csp`, `$removeparam`, full regex rules and regexes using `{n,m}`, `from=`/`to=` aliasing, regex `domain=`, entity (`example.*`) rules, `:style()`, scriptlets (`+js()`), procedural cosmetics (`:has-text` and similar), non-ASCII output, and rules with both `if-domain` and `unless-domain`.
- `ignore_previous_fp_documents()` approximates ABP's "never block the first-party top document" behaviour.

### 3.3 Recommended architecture (P0)

```
filter lists (EasyList, EasyPrivacy, uBO filters, Brave lists, regional)
        |
        v
  [list updater: ETag, signature or checksum, atomic swap]  (pattern: Brave ad_block_component_filters_provider.cc, Waterfox ListUpdates.sys.mjs)
        |
        +--> FilterSet(debug=true) --into_content_blocking()--> Apple JSON, split into chunks of 150k or fewer
        |         |-- M: WKContentRuleListStore.compileContentRuleList(identifier = list@version)
        |         '-- L: WebKitUserContentFilterStore.save(identifier = list@version)
        |
        '--> Engine (single, process-wide, mmapped serialized cache)
                  |-- W: WebResourceRequested -> check_network_request -> 403 / stub / redirect resource
                  |-- all: url_cosmetic_resources(url) -> hide CSS + scriptlets at document start
                  |-- all: hidden_class_id_selectors(...) via MutationObserver bridge (generic cosmetics)
                  '-- all: navigation policy -> check_network_request(type=document) -> "blocked page" interstitial
```

Per-platform details:

- **macOS (Yes).** Compile once per list version and cache by identifier, as Brave iOS does (`ContentBlockerManager.swift`: `compileRuleList`, `loadRuleList`, `missingModes`, a 150_000 cap, and a "standard" mode that appends an `ignore-previous-rules` rule for `load-type: first-party`). Attach the compiled lists to each Space's `WKUserContentController`. Per-site "Shields off" works by adding a small allowlist rule list with `ignore-previous-rules` and `if-top-url`, so we do not rebuild the big list. Cosmetic and scriptlet injection goes in as `WKUserScript` at `.atDocumentStart`, `forMainFrameOnly: false`. Scriptlets must run in `.page` (main world). Our bridge code runs in a private `WKContentWorld`. Brave iOS reference: `CosmeticFilteringTabHelper.swift`, `ScriptletsTabHelper.swift`, `components/cosmetic_filters/resources/data/content_cosmetic_ios.js`.
- **Linux (Yes).** Same JSON goes into `WebKitUserContentFilterStore`. For anything the JSON cannot express, a small web process extension (`.so`, loaded via wry `with_extensions_path`) can link the adblock-rust engine through a C ABI and veto requests in `send-request`. That second step is P1.
- **Windows (Yes, imperative).** Register `AddWebResourceRequestedFilterWithRequestSourceKinds("*", ALL, ALL_SOURCES)` **before** the first navigation. In the handler, build `Request::new(uri, top_frame_url, map(ResourceContext), method)`. If `should_block()`, return a 403 or a redirect resource from `use_resources`. Keep the handler synchronous and allocation-light, because every request crosses into our process. Measure it. Alternative and fallback: load **uBlock Origin Lite (MV3)** as a WebView2 browser extension (`with_browser_extensions_enabled`). It is GPL-3.0, but loaded as a separate program it is plain aggregation. Treat it as an optional "power user" path, not the default.
- **Stats and categories.** Waterfox's README shows the practical way to count blocked ads, trackers and popups when the engine does not report which list matched ([blocker/README.md](https://github.com/BrowserWorks/Waterfox/blob/current/waterfox/browser/components/blocker/README.md)).
- **Caches.** Copy Waterfox's rules: put the app build id in the cache filename, rebuild on mismatch, swap the old engine only after the new one has loaded its resources, and never load downloaded binary engines.

Minimal Rust sketch (shape only, not final code):

```rust
use adblock::{lists::{FilterSet, ParseOptions}, request::Request, Engine};

fn build(lists: &[String]) -> (Engine, Vec<adblock::content_blocking::CbRule>) {
    let mut set = FilterSet::new(true);
    for l in lists {
        set.add_filter_list(l.clone(), ParseOptions::default());
    }
    let (cb_rules, _unconverted) = set.clone().into_content_blocking().expect("debug set");
    (Engine::new_with_filter_set(set), cb_rules)
}

fn should_block(engine: &Engine, url: &str, top: &str, kind: &str) -> bool {
    Request::new(url, top, kind, "GET")
        .map(|r| engine.check_network_request(&r).should_block())
        .unwrap_or(false)
}
```

### 3.4 Licensing for adblocking assets

- adblock-rust, [brave/adblock-lists](https://github.com/brave/adblock-lists) and [brave/adblock-resources](https://github.com/brave/adblock-resources) are MPL-2.0. A crate dependency is fine. If we modify crate files, we must publish those files under MPL.
- uBO scriptlets and redirect resources come from [gorhill/uBlock](https://github.com/gorhill/uBlock) and are **GPL-3.0**. Waterfox bundles them as data (`assets/resources/ubo-scriptlets.json`). The safer path for an MIT/Apache app: download them at runtime as a separately licensed data file (or ship them as a separate, clearly GPL-licensed resource bundle), never compile them into our binary, and prefer Brave's MPL resources where they overlap.
- EasyList and EasyPrivacy are GPL-3.0 / CC BY-SA 3.0 dual-licensed **data**, downloaded and updated at runtime. That is standard practice.

---

## 4. Per-browser surveys

### 4.1 Brave

**License:** MPL-2.0 ([brave-core](https://github.com/brave/brave-core), [brave-browser](https://github.com/brave/brave-browser)). Chromium parts are BSD-3. **Engine:** Chromium/Blink, with brave-core applied as a set of `chromium_src` overrides and patches.

**Notable features (exhaustive list from the `components/` tree):**

- *Shields:* network adblocking (adblock-rust), cosmetic filtering, scriptlets, per-site toggles, standard and aggressive modes, custom filters and custom scriptlets, filter list catalog and subscriptions, a "blocked domain" interstitial for first-party tracker domains, stub responses for blocked resources, localhost and private-network protections.
- *Fingerprinting "farbling":* per-session, per-eTLD+1 deterministic noise for canvas pixels, audio channels, WebGL extension lists, `hardwareConcurrency` and similar integers, user agent, fonts, and so on. Plus webcompat exceptions.
- *Storage and tracking:* ephemeral third-party storage, "forget me when I close this site", query parameter stripping (with conditional rules), debouncing (skip redirect trackers), De-AMP, HTTPS by default with an exceptions list, Global Privacy Control, Request-OTR (suggest private mode for sensitive sites), URL sanitizer ("copy clean link"), image metadata stripper, email aliases, PSST (a guided "fix my privacy settings on site X" flow), cookie notice blocking via lists, Windows Recall blocking.
- *Network:* private windows with Tor, Oblivious HTTP client, decentralized DNS (ENS/Unstoppable), Brave VPN.
- *Tabs and UI:* vertical tabs (expand on hover, floating), tree tabs, tab groups, **shared pinned tabs across windows**, split view, MRU tab cycling, a "closing last tab" controller, sidebar with web panels, Commander (command palette), Containers (Firefox-style, including temporary containers), Speedreader (reader mode), Playlist, Wayback Machine prompts, Brave Talk, Brave News, NTP backgrounds and sponsored images.
- *AI:* Leo chat (page and PDF and file context, history search, code execution, memory tool, BYOM with Ollama and local models, `local_ai`, `history_embeddings`), the **content agent** ("AI browsing" profile, actor tools), and **WebMCP** injection.
- *Business and other:* Rewards and Ads, Wallet (and the Zcash core in a background web contents), P3A privacy-preserving analytics, Web Discovery Project, Brave Search integration, Brave Origin (paid, no-telemetry policy bundle).

**How the notable features are implemented (source links):**

| Feature | Where | How |
|---|---|---|
| Adblock service | [`components/brave_shields/core/browser/ad_block_service.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/browser/ad_block_service.cc), [`ad_block_engine.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/browser/ad_block_engine.cc), [`ad_block_component_filters_provider.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/browser/ad_block_component_filters_provider.cc), [`ad_block_dat_cache_manager.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/browser/ad_block_dat_cache_manager.cc), [`ad_block_subscription_service_manager.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/browser/ad_block_subscription_service_manager.cc) | Lists arrive as component-updater CRX payloads. Engines are built per "filters provider" (default, regional, custom, subscriptions, localhost) and cached as serialized DAT files. Vendored crate at `third_party/rust/chromium_crates_io/vendor/adblock-v0_14`. |
| Blocked-domain interstitial | [`components/brave_shields/content/browser/domain_block_navigation_throttle.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/content/browser/domain_block_navigation_throttle.cc) | A navigation throttle checks top-level documents against the engine and shows an interstitial with "proceed". |
| Stub responses | [`adblock_stub_response.cc`](https://github.com/brave/brave-core/blob/master/components/brave_shields/content/browser/adblock_stub_response.cc) | Blocked requests can get a typed empty response so pages do not break. |
| Cosmetic filters | `components/cosmetic_filters/` (renderer agent + `content_cosmetic*.js`) | The renderer asks the browser for `url_cosmetic_resources`. A MutationObserver feeds classes and ids to `hidden_class_id_selectors`. |
| Farbling | [`third_party/blink/renderer/core/farbling/brave_session_cache.cc`](https://github.com/brave/brave-core/blob/master/third_party/blink/renderer/core/farbling/brave_session_cache.cc), [`components/brave_shields/core/common/farbling_prng.h`](https://github.com/brave/brave-core/blob/master/components/brave_shields/core/common/farbling_prng.h) | `BraveSessionCache` holds a session key per execution context and seeds a PRNG per eTLD+1. Exposes `PerturbPixels`, `FarbleAudioChannel`, `FarbledInteger`, `FarbledUserAgent`, `AllowFontFamily`, `CreateWebGLFarbledExtensionHandler`. "Maximum" mode is being removed (TODO in the header). |
| Ephemeral storage | [`components/ephemeral_storage/ephemeral_storage_service.cc`](https://github.com/brave/brave-core/blob/master/components/ephemeral_storage/ephemeral_storage_service.cc) | Third-party storage is keyed to the first party and cleaned up after the last tab of that site closes (with a delay). The same service backs "forget me on close". |
| Query stripping | [`components/query_filter/browser/utils.cc`](https://github.com/brave/brave-core/blob/master/components/query_filter/browser/utils.cc), [`query_filter_throttle.cc`](https://github.com/brave/brave-core/blob/master/components/query_filter/browser/query_filter_throttle.cc) | Rules come via a component. Custom tokenizer keeps parameter order. `kConditionalQueryStringTrackers` strips `mkt_tok` and similar unless the path contains `unsubscribe`. `kExemptedHostnames` includes `urldefense.com`. Applied on navigation only, not on subresources. |
| Debounce | [`components/debounce/core/browser/debounce_service.cc`](https://github.com/brave/brave-core/blob/master/components/debounce/core/browser/debounce_service.cc), `debounce_rule.cc` | Rules extract the real destination from known redirect URLs (a parameter or base64 value) and navigate there directly. |
| De-AMP | `components/de_amp/` | A body sniffer finds the canonical link on AMP pages and redirects to it. |
| GPC, HTTPS upgrade, Request-OTR, URL sanitizer | `components/global_privacy_control/`, `components/https_upgrade_exceptions/`, `components/request_otr/`, `components/url_sanitizer/` | Mostly small, list-driven navigation throttles and header injectors. |
| PSST | [`components/psst/README.md`](https://github.com/brave/brave-core/blob/master/components/psst/README.md) | Per-site "user script" checks sign-in and returns settings URLs. After consent, a "policy script" walks those URLs, keeping task state in sessionStorage across navigations. Never runs in private or Tor windows. A good template for scripted agent "recipes". |
| Containers | [`components/containers/core/browser/containers_service.cc`](https://github.com/brave/brave-core/blob/master/components/containers/core/browser/containers_service.cc), [`temporary_container.cc`](https://github.com/brave/brave-core/blob/master/components/containers/core/browser/temporary_container.cc), [`components/containers/content/browser/storage_partition_utils.cc`](https://github.com/brave/brave-core/blob/master/components/containers/content/browser/storage_partition_utils.cc), `docs/containers/session_persistence.md` | Each container maps to its own `StoragePartition`. Temporary containers use a `t-` id prefix and a random BIP-39 two-word name. Session restore keeps the container id. |
| Vertical tabs | [`browser/ui/views/frame/vertical_tabs/vertical_tab_strip_region_view.cc`](https://github.com/brave/brave-core/blob/master/browser/ui/views/frame/vertical_tabs/vertical_tab_strip_region_view.cc), `vertical_tab_strip_container_view.cc`, `browser/ui/tabs/vertical_tab_controller.cc` | The region view supports collapsed, expanded and floating-on-hover states and reuses the upstream tab strip model. |
| Tree tabs | [`browser/ui/tabs/tree_tab_model.cc`](https://github.com/brave/brave-core/blob/master/browser/ui/tabs/tree_tab_model.cc), `tree_tab_session_manager.cc` | A `TreeTabNode` keeps level, height and collapsed state next to the `TabStripModel`. |
| Shared pinned tabs | [`browser/ui/tabs/shared_pinned_tab_service.cc`](https://github.com/brave/brave-core/blob/master/browser/ui/tabs/shared_pinned_tab_service.cc) | One **shared** WebContents per pinned tab. Inactive windows get **dummy contents** placeholders, and activating the pin in a window moves the real contents there. |
| Split view, MRU cycling | `browser/ui/tabs/brave_split_tab_menu_model.cc`, `browser/ui/tabs/tab_cycling_controller.cc` | Builds on upstream split view. Ctrl+Tab in most-recently-used order. |
| Commander | `components/commander/` | Command palette inside the omnibox. |
| Sync v2 | [`components/brave_sync/crypto/crypto.cc`](https://github.com/brave/brave-core/blob/master/components/brave_sync/crypto/crypto.cc), [`time_limited_words.cc`](https://github.com/brave/brave-core/blob/master/components/brave_sync/time_limited_words.cc), `qr_code_data.cc`, server [brave/go-sync](https://github.com/brave/go-sync) (MPL-2.0) | A random 32-byte seed is shown as a **BIP39** mnemonic (`PassphraseFromBytes32`). `HKDFSha512` derives Ed25519 signing keys. The time-limited extra word makes codes expire. NaCl secretbox handles encryption. Uses the Chromium sync protocol against Brave's own Go server, and the data is end-to-end encrypted with a passphrase derived from the seed. |
| Leo chat | [`components/ai_chat/core/browser/conversation_handler.cc`](https://github.com/brave/brave-core/blob/master/components/ai_chat/core/browser/conversation_handler.cc), `ai_chat_service.cc`, `engine/`, `ollama/`, `associated_content_manager.cc`, `tab_tracker_service.cc` | Conversation state machine, a model service with remote and local engines, and associated content (page text, PDF, files, multiple tabs). |
| Leo tools | [`components/ai_chat/core/browser/tools/tools.md`](https://github.com/brave/brave-core/blob/master/components/ai_chat/core/browser/tools/tools.md), `tool.h`, `tool_provider.h`, `memory_storage_tool.cc` | There are three tool kinds: self-executing, "requires user interaction before handling" (the agent loop pauses until `UseTool(id)`), and externally executed. The docs say to write verbose descriptions to avoid over- or under-eager tool use. |
| Content agent | [`browser/ai_chat/tools/README.md`](https://github.com/brave/brave-core/blob/master/browser/ai_chat/tools/README.md), `click_tool.cc`, `type_tool.cc`, `scroll_tool.cc`, `drag_and_release_tool.cc`, `move_mouse_tool.cc`, `select_tool.cc`, `navigation_tool.cc`, `tab_management_tool.cc`, `wait_tool.cc`, `history_search_tool.cc`, `code_execution_tool.cc`, [`target_util.h`](https://github.com/brave/brave-core/blob/master/browser/ai_chat/tools/target_util.h), `content_agent_tool_provider.cc` | Built on Chromium's actor framework: a Task owns one or more tabs, and tools act on one of them. `target` is **either** `{document_identifier, content_node_id}` (preferred) **or** `{x, y}` in CSS pixels. `click_type` is left or right, `click_count` is single or double. |
| Agent profile | [`browser/ai_chat/ai_chat_agent_profile_manager.cc`](https://github.com/brave/brave-core/blob/master/browser/ai_chat/ai_chat_agent_profile_manager.cc) | The agent runs in a **separate profile** named "AI browsing" with a pink theme color, so it never sees the user's cookies unless the user signs in there. |
| WebMCP | [`browser/ai_chat/web_mcp_injection/web_mcp_injector.h`](https://github.com/brave/brave-core/blob/master/browser/ai_chat/web_mcp_injection/web_mcp_injector.h), `components/web_mcp/` | Component-delivered rules inject scripts that call `document.modelContext.registerTool(...)` in the page main world. The tools then flow into the normal agent tool pipeline. |
| Background compute host | [`components/background_web_contents/core/background_web_contents.h`](https://github.com/brave/brave-core/blob/master/components/background_web_contents/core/background_web_contents.h) | A hidden web environment hosts compute workers (local models, wallet core). The comment says an iOS version would use a WKWebView. |
| Speedreader | `components/speedreader/rust/lib` | A Rust distiller using `lol_html`, `html5ever`, `kuchikiki` and an internal `readability` crate (MPL-2.0). |
| Windows Recall | `components/windows_recall/windows_recall.cc` | A local-state pref `kWindowsRecallDisabled` (default true on Windows 11) gates excluding browser windows from Recall snapshots. Brave has described this as reusing the exclusion Chromium applies to private windows. I did not trace the exact Win32 call. |

**Performance and memory techniques:** adblock FlatBuffers zero-copy engine, plus sharing resources between engine instances (about 2 MB more saved on desktop). Upstream Memory Saver and tab discarding. Blocking itself saves a lot of bandwidth and CPU. `brave_perf_predictor` estimates time saved.

**Sync and backup:** Sync v2 as above (bookmarks, history, passwords, open tabs, settings, extensions). There is no file backup. Profile import from other browsers.

**Agent and automation hooks:** Leo agent tools, WebMCP, the separate agent profile, CDP via `--remote-debugging-port` (inherited from Chromium), and enterprise policies.

**ADOPT:**

| Item | Priority | M | W | L | Notes |
|---|---|---|---|---|---|
| adblock-rust hybrid engine (section 3) | P0 | Yes | Yes | Yes | Biggest single win. |
| Shared pinned tabs across windows: one live webview, placeholders elsewhere, reparent on focus | P0 | Yes | Yes | Yes | wry `reparent` exists on all three. Copy the "shared contents vs dummy contents" model. |
| Query stripping with Brave's list and conditional rules, applied in the navigation handler (cancel, then load the stripped URL) | P0 | Yes | Yes | Yes | Same list LibreWolf uses (`brave-lists/query-filter.json`). |
| Debounce known redirect trackers in the navigation handler | P1 | Yes | Yes | Yes | List-driven. |
| HTTPS-first upgrade with an exceptions list | P0 | Yes (`make-https` content rule or navigation upgrade) | Yes | Yes | Fall back to http with an interstitial. |
| GPC: `navigator.globalPrivacyControl` via document-start script, plus the `Sec-GPC` header | P1 | Partial (header only on navigations we start) | Yes (header via `WebResourceRequested`) | Partial | |
| Ephemeral and "forget this site on close" | P1 | Yes (`WKWebsiteDataStore.removeData` filtered by record) | Yes (CookieManager plus CDP `Storage.clearDataForOrigin`) | Yes | Engines already partition third-party storage. We only add the cleanup trigger. |
| Temporary Spaces (Brave temporary containers) | P0 | Yes (`.nonPersistent()` or a fresh identifier) | Yes (`IsInPrivateModeEnabled` or a throwaway profile) | Yes | Great for agent scratch work. |
| Agent tool schema: target by node id or coordinates, three tool kinds, "requires user interaction" gate | P0 | Yes | Yes | Yes | Port the design, not the code. |
| WebMCP consumption (page-declared tools) | P2 | Yes | Yes | Yes | Inject a `document.modelContext` shim and surface registered tools over our MCP server. |
| PSST-style scripted site recipes (user script, then consent, then policy script walking URLs) | P2 | Yes | Yes | Yes | Template for "skills" that agents run. |
| Commander-style command bar | P0 | Yes | Yes | Yes | Native UI, our own. |
| BIP39 seed or QR pairing for device linking (if we ever sync) | P2 | Yes | Yes | Yes | `bip39` crate; HKDF-SHA512 and Ed25519 as in `crypto.cc`. |
| Reader or distiller for agent page text (Speedreader) | P1 | Yes | Yes | Yes | Either inject Readability.js (Apache-2.0) or run a Rust distiller on fetched HTML. |
| Windows Recall exclusion for private Spaces and agent windows | P1 | n/a | Yes (`SetWindowDisplayAffinity` `WDA_EXCLUDEFROMCAPTURE` or the Recall exclusion API) | n/a | Confirm the exact API before building. |

**AVOID:** farbling as a default (needs Blink patches; JS shims are detectable, miss workers on WKWebView, and break sites). Also Rewards, Ads, Wallet, News, Talk, VPN, IPFS-style bundles (bloat, which goes against "tiny"). Tor windows in v1. A custom sync server in v1. Separate-profile-only agents: we want agents to *optionally* reuse a Space's sessions, with the agent-profile style as the safe default for unknown agents.

**License note:** MPL-2.0. We can port logic. Any file we copy keeps its MPL header and stays MPL, which is fine inside an MIT/Apache project.

---

### 4.2 LibreWolf

**License:** MPL-2.0 (Firefox). **Engine:** Gecko. Source: [codeberg.org/librewolf/source](https://codeberg.org/librewolf/source) (patches) and [codeberg.org/librewolf/settings](https://codeberg.org/librewolf/settings) (prefs).

**Notable features:** no telemetry or studies; uBlock Origin preinstalled; ETP **strict** (dFPI, strict lists, shims, query stripping); `privacy.resistFingerprinting` on by default (RFP, with a rounded 1600x900 new-window size; letterboxing available but off); delete cookies and site data on shutdown by default (history kept); disk cache disabled; form history off; session store privacy level 2; Brave's query-strip list; cookie banner auto-reject (mode 1); HTTPS-only including local; cross-origin referrer trimming; WebRTC proxy-only behind a proxy; SOCKS remote DNS; DNS prefetch and speculative connections off; Local Network Access checks; GPC on; WebGPU off (WebGL kept); safe browsing download checks off; password manager and autofill off by default; Firefox containers enabled with UI; Firefox Sync disabled but one click to enable; no built-in auto-update; optional "extension firewall"; content-script resource isolation; ML features off; a LibreWolf settings pane.

**How implemented:** essentially everything is an AutoConfig file, [`librewolf.cfg`](https://codeberg.org/librewolf/settings/src/branch/master/librewolf.cfg) (836 lines), organized as `[CATEGORY] / [SECTION]` blocks using `defaultPref` (user can change), `pref` (reset each start) and `lockPref`. Examples: `browser.contentblocking.category = "strict"`, `privacy.sanitize.sanitizeOnShutdown = true`, `browser.cache.disk.enable = false`, `privacy.query_stripping.strip_list = "..."` (a comment cites Brave's list and `utils.cc`), `cookiebanners.service.mode = 1`, `network.http.referer.XOriginTrimmingPolicy = 2`, `privacy.resistFingerprinting = true`, `privacy.window.maxInnerWidth = 1600`, `identity.fxaccounts.enabled = false`, `signon.rememberSignons = false`, `privacy.userContext.enabled = true`. uBO is installed through `policies.json` (enterprise policies).

**Performance and memory:** inherits Firefox (Fission, tab unloading on low memory; see section 5). Disabling the disk cache trades speed for privacy.

**Sync and backup:** Firefox Sync (opt-in). Nothing else.

**Agent and automation hooks:** Firefox Remote Agent (WebDriver BiDi, Marionette), `policies.json`, AutoConfig. LibreWolf adds nothing agent-specific.

**ADOPT:**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| A single, documented "privacy defaults" profile file (our equivalent of `librewolf.cfg`), human-readable and versioned, so users and agents can read and override it | P0 | M/W/L Yes | A TOML or JSON settings layer with `default` / `locked` semantics. |
| Clear-on-quit per Space (cookies and site data, keep history), with an allowlist | P1 | Yes on all | `WKWebsiteDataStore.removeData`, WebView2 `ClearBrowsingData`, WebKitGTK `webkit_website_data_manager_clear`. |
| Cookie banner auto-reject | P1 | Yes on all (script) | LibreWolf uses Gecko's cookiebanners service. For us: cosmetic lists (EasyList Cookie) plus a rules engine such as DuckDuckGo [autoconsent](https://github.com/duckduckgo/autoconsent) (MPL-2.0) injected at document start. |
| Referrer trimming cross-origin | P2 | M Partial (`<meta>` cannot be forced; WebKit already trims cross-site referrers), W Yes (header rewrite), L Partial | Engines already default to `strict-origin-when-cross-origin`. |
| Speculative connection and prefetch kill-switch | P2 | W Yes (`--disable-features=...` args), M/L No public knob | Low value. |
| Containers UX lessons (color, icon, "always open site X in Space Y") | P0 | Yes | Firefox Multi-Account Containers is the UX baseline for Spaces. |

**AVOID:** RFP-style uniformity (impossible on system webviews), disabling the disk cache by default (hurts our speed goal), turning the password manager off (we *want* a vault, for agents).

**License:** MPL-2.0. The cfg is pref data. Copying pref ideas is fine.

---

### 4.3 Ungoogled Chromium

**License:** BSD-3-Clause ([repo](https://github.com/ungoogled-software/ungoogled-chromium)). **Engine:** Chromium.

**Notable features:** removes Google integration (Safe Browsing, GCM, Gaia, domain reliability, host detection, network time, crash reporter, webstore URLs, AI features). Blocks internal requests to Google at runtime. Strips binaries from the source. Has a large set of opt-in flags: `--fingerprinting-canvas-image-data-noise`, `--fingerprinting-canvas-measuretext-noise`, `--fingerprinting-client-rects-noise` (from Bromite), `--force-punycode-hostnames`, `--popups-to-tabs`, `--disable-beforeunload`, `--keep-old-history`, `--omnibox-autocomplete-filtering`, `--close-confirmation`, `--close-window-with-last-tab=never`, `--custom-ntp`, `--hide-tab-close-buttons`, `--scroll-tabs`, `--tab-hover-cards`, `--http-accept-header` + `--disable-grease-tls` (to look like Tor Browser), `--max-connections-per-host`, and features `MinimalReferrers`, `NoCrossOriginReferrers`, `NoReferrers`, `ReducedSystemInfo`, `RemoveClientHints`, `SpoofWebGLInfo`, `IncreaseIncognitoStorageQuota`, `ClearDataOnExit`, `DisableLinkDrag`, `DisableQRGenerator`. Also a "No Search" omnibox provider, a custom suggestions URL field, no URL elision, no intranet redirect detector, no Zone Identifier on Windows downloads, and ManifestV2 kept.

**How implemented:**
- *Domain substitution:* [`utils/domain_substitution.py`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/utils/domain_substitution.py) with [`domain_substitution.list`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/domain_substitution.list) and `domain_regex.list` rewrite Google domains in the source into non-existent `*.qjz9zk` domains. Then [`patches/core/ungoogled-chromium/block-trk-and-subdomains.patch`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/patches/core/ungoogled-chromium/block-trk-and-subdomains.patch) makes the network stack refuse `trk:` and `qjz9zk` URLs. That is a fail-safe: if a new Google call appears, it cannot connect.
- *Binary pruning:* [`pruning.list`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/pruning.list), see [`docs/design.md`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/docs/design.md).
- *Patch set:* `patches/core/ungoogled-chromium/*.patch` (e.g. `disable-gaia.patch`, `disable-gcm.patch`, `disable-ai.patch`, `doh-changes.patch`, `extensions-manifestv2.patch`, `replace-google-search-engine-with-nosearch.patch`) and `patches/extra/` for the flags. All flags are listed in [`docs/flags.md`](https://github.com/ungoogled-software/ungoogled-chromium/blob/master/docs/flags.md).

**Performance and memory:** nothing special beyond Chromium. Less background networking.

**Sync and backup:** none (Google sync is disabled and not replaced).

**Agent and automation hooks:** standard Chromium CDP and ChromeDriver.

**ADOPT:**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| "Zero phone-home" rule enforced by tests: our app makes no network calls except list updates, update checks and user-initiated traffic, all on an allowlist; CI fails on unknown hosts | P0 | Yes (our own Rust code) | The equivalent of domain substitution for our code. Use a central `reqwest` client with a host allowlist. |
| Flags as first-class, discoverable settings (`browser://flags` style) with descriptions | P1 | Yes | Useful for agents too (`cli flags ls`). |
| Popups-to-tabs, close-window-with-last-tab=never, close confirmation, keep-old-history, no URL elision | P1 | Yes on all (our UI) | Cheap wins. |
| Force punycode hostnames option | P2 | Yes (our URL bar rendering) | Anti-phishing. |
| Client hints and Accept-header normalization | P2 | W Partial (`--disable-features=UserAgentClientHint`), M/L No | Low priority. |

**AVOID:** domain substitution and binary pruning (we do not compile an engine), and disabling Safe Browsing-like protections (on M/L the OS engine owns Safe Browsing: WebKit uses its own safe browsing service; WebView2 uses SmartScreen and can toggle it via `IsReputationCheckingRequired`).

**License:** BSD-3. Free to port with attribution.

---

### 4.4 Mullvad Browser

**License:** MPL-2.0. **Engine:** Gecko (Firefox ESR). Built by the Tor Project for Mullvad: "Tor Browser without the Tor network" ([mullvad.net/browser](https://mullvad.net/en/browser); source [gitlab.torproject.org/tpo/applications/mullvad-browser](https://gitlab.torproject.org/tpo/applications/mullvad-browser)).

**Notable features:** permanent private browsing (`browser.privatebrowsing.autostart = true`); RFP **locked on** with no exempted domains; letterboxing on (vertically centered, gradient background, no size memory); First-Party Isolation; WebGL2 off; WebGPU off; WebXR off; WebAuthn off; SharedArrayBuffer off even with COOP/COEP; strict WebRTC (`relay_only`, `no_host`, `default_address_only`, obfuscated host addresses); DNS prefetch off; **DoH forced** (`network.trr.mode = 3`) to `https://doh-mullvad.quad9.net/dns-query`; uBlock Origin, NoScript and the Mullvad extension bundled; Tor Browser's security levels; spoofed `en-US` locale; no telemetry; a "fingerprint uniformity" philosophy (avoid extra blocking that makes users unique).

**How implemented:** prefs in [`browser/app/profile/001-base-profile.js`](https://gitlab.torproject.org/tpo/applications/mullvad-browser/-/blob/mullvad-browser-160.0a1-17.0-2/browser/app/profile/001-base-profile.js) (shared base with Tor, 1175 lines) and [`000-mullvad-browser.js`](https://gitlab.torproject.org/tpo/applications/mullvad-browser/-/blob/mullvad-browser-160.0a1-17.0-2/browser/app/profile/000-mullvad-browser.js) (DoH provider list, update URLs). Letterboxing lives in `toolkit/components/resistfingerprinting/RFPHelper.sys.mjs` and `content/letterboxing.css`. RFP itself is upstream Firefox (`nsRFPService.cpp`, `RFPTargets.inc`).

**Performance and memory:** same as Firefox ESR. Always-private means nothing is persisted, so no disk growth.

**Sync and backup:** deliberately none.

**Agent and automation hooks:** none beyond Gecko's (Marionette and BiDi are disabled in release builds).

**ADOPT:**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| "Private Space" type: non-persistent store, no history, no session restore, burned on close | P0 | M Yes (`.nonPersistent()`), W Yes (`IsInPrivateModeEnabled`), L Yes (ephemeral session) | wry `with_incognito`. |
| Letterboxing option for privacy Spaces: snap the webview frame to multiples of 200x100 CSS px inside the window, centered, with our chrome color in the margins | P2 | Yes on all (we own the frame) | Cheap because we control layout. Only useful combined with other uniformity, so keep it optional. |
| Per-Space DoH or proxy: route a Space through a SOCKS5h proxy (Mullvad, Tor via arti, corporate) so DNS goes through it | P1 | M Yes (`proxyConfigurations`, 14+), W Partial (separate environment and process), L Yes | We cannot set DoH inside WKWebView or WebKitGTK. A proxy with remote DNS gets the same privacy property. |
| WebRTC leak hardening for privacy Spaces | P2 | W Yes (`--force-webrtc-ip-handling-policy=disable_non_proxied_udp`), M Partial (WebKit hides host candidates by default; no public knob), L Partial | |

**AVOID:** RFP and uniformity claims we cannot deliver on system webviews. Being honest beats a false sense of anonymity. Also forcing DoH ourselves (not possible on M/L).

**License:** MPL-2.0.

---

### 4.5 Tor Browser

**License:** MPL-2.0 (plus Tor itself, BSD-3). **Engine:** Gecko ESR. Source: [gitlab.torproject.org/tpo/applications/tor-browser](https://gitlab.torproject.org/tpo/applications/tor-browser).

**Notable features:** routes everything through Tor; **per-first-party circuit isolation**; "New Identity" and "New Tor circuit for this site"; circuit display; onion services and Onion-Location; bridges and pluggable transports (obfs4, Snowflake, meek, WebTunnel), Connect Assist; **security levels** (Standard, Safer, Safest); NoScript managed by the security level; RFP and letterboxing (originated here and upstreamed); FPI; HTTPS-only; downloads warnings; no disk history; Tor control port integration.

**How implemented:**
- *Circuit isolation:* [`toolkit/components/tor-launcher/TorDomainIsolator.sys.mjs`](https://gitlab.torproject.org/tpo/applications/tor-browser/-/blob/tor-browser-160.0a1-17.0-2/toolkit/components/tor-launcher/TorDomainIsolator.sys.mjs). It "replaces the default SOCKS proxy with one that authenticates to the SOCKS server (the tor client process) with a username (the first party domain and userContextId) and a nonce password". Tor (with `IsolateSOCKSAuth`) builds a separate circuit for each username+password pair. `newCircuitForBrowser()` rotates the nonce for one domain. New Identity clears all nonces. There is a catch-all circuit for requests with no first party.
- *Tor process and control:* `TorProcess.sys.mjs`, `TorControlPort.sys.mjs`, `TorProvider.sys.mjs`, `TorBootstrapRequest.sys.mjs` in the same directory.
- *Security levels:* [`toolkit/components/securitylevel/SecurityLevel.sys.mjs`](https://gitlab.torproject.org/tpo/applications/tor-browser/-/blob/tor-browser-160.0a1-17.0-2/toolkit/components/securitylevel/SecurityLevel.sys.mjs). A pref table per level: `javascript.options.ion` and `baselinejit` (JIT off at Safer and above), `asmjs` off, `mathml.disabled`, `svg.disabled` at Safest. It also sends a NoScript policy per level over extension messaging (Safer: script/media blocked on http; Safest: scripts blocked everywhere).
- *New Identity:* `browser/components/newidentity/`.
- *Letterboxing and RFP:* `toolkit/components/resistfingerprinting/RFPHelper.sys.mjs`, `nsRFPService.cpp`, `RFPTargets.inc`.

**Performance and memory:** Tor latency dominates. No special memory work.

**Sync and backup:** none, by design.

**Agent and automation hooks:** the Tor control port is the only programmable surface. The browser itself disables remote automation.

**ADOPT:**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| Per-Space "security level" with three presets: Standard; Safer (JS off on http, no JIT where possible, block media autoplay); Safest (JS off, Lockdown) | P1 | M Yes (`WKWebpagePreferences.allowsContentJavaScript` and `isLockdownModeEnabled` per navigation, macOS 14+), W Partial (JS toggle per view; JIT only per environment), L Yes (WebKitSettings JS/WebGL/media per view; JIT only process-wide) | Gives agents a safe mode for untrusted sites, too. |
| "New identity" equals Burn Space: wipe the data store, close tabs, new proxy credentials | P1 | Yes on all | Our UI verb is "Burn". |
| Optional Tor Space via [arti](https://gitlab.torproject.org/tpo/core/arti) (Rust, MIT/Apache-2.0) as an in-process SOCKS proxy, with **per-Space** isolation (one SOCKS username per Space) | P2 | M Yes (14+ `proxyConfigurations` with SOCKS auth), W Partial (own environment), L Yes | Per-*site* isolation like TorDomainIsolator is not possible, because proxies are per data store, not per request. Per-Space isolation is the honest maximum. Do not market it as Tor Browser-grade anonymity. |
| Onion-Location header to offer the .onion version | P2 | Partial (needs response headers: W yes, M/L via navigation response policy) | Only with a Tor Space. |

**AVOID:** claiming anonymity, a NoScript dependency, bundling tor or pluggable transports in v1.

**License:** MPL-2.0. TorDomainIsolator logic could be ported file-level if ever needed.

---

### 4.6 Thorium

**License:** BSD-3-Clause ([repo](https://github.com/Alex313031/thorium)). **Engine:** Chromium.

**Notable features:** performance-tuned builds (ThinLTO, PGO, SIMD profiles from SSE2 to AVX-512, with `check_simd.py` to pick a build); `thorium://` alias; optional "Thorium 2024" UI (translucent inactive tabs, rectangular tabs, custom widths); many tab controls (Tab Search position, Ctrl+Tab MRU, scrollable tabs, hover activation, double-click or right-click to close, new tab to the left); multi-column bookmark menus; restored download shelf; parallel downloading on by default; full URLs on the downloads page; "search selection with other engines" submenu; close confirmation and close-window-with-last-tab; restored FTP; HEVC, AC-3 and E-AC-3, MPEG-2 codecs; VAAPI; Widevine where allowed; JPEG XL; GPC on; Privacy Sandbox off; DoH kept on managed devices; ECH toggle; clear data on exit; classic uBO preinstalled; MV2 support and raised DNR limits; CRX file installer; extensions on Android; GDI text rendering on Windows; ChromeDriver and `thorium_shell` shipped; `pak` resource tool.

**How implemented:** a Chromium patch series [`patch_scripts/series/series`](https://github.com/Alex313031/thorium/blob/main/patch_scripts/series/series) with ownership notes in [`docs/PATCHES.md`](https://github.com/Alex313031/thorium/blob/main/docs/PATCHES.md). Build flags live in [`args.gn`](https://github.com/Alex313031/thorium/blob/main/args.gn) and `win_args.gn`. Replacement sources live under `src/`. Custom LLVM builds come from `infra/build_llvm.py`.

**Performance and memory:** compiler-level only (LTO, PGO, `-march` style SIMD targets). Parallel downloading.

**Sync and backup:** Google sync is not available (no API keys). Nothing added.

**Agent and automation hooks:** ships **ChromeDriver**, so Selenium and WebDriver work out of the box. Standard CDP.

**ADOPT:**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| Release profile: `lto = "fat"` (or thin for build time), `codegen-units = 1`, `panic = "abort"`, `strip = true`, `opt-level = 3` for hot crates and `"s"` elsewhere; PGO with `cargo-pgo`, then BOLT on Linux | P0 | Yes on all | Our CPU cost is mostly UI and IPC, not rendering. PGO on the sidebar, command bar and adblock check paths is still worth it. |
| Per-arch builds: universal2 on macOS; x86-64-v2 baseline plus an optional x86-64-v3 build on Windows and Linux | P2 | Yes | Only if profiling shows SIMD-heavy hot paths (adblock matching mostly uses `memchr`, which already does runtime dispatch). |
| Parallel or segmented downloads in our download manager | P2 | M Partial (WKDownload is the engine's), W Partial, L Partial | Only for downloads we hand off to our own downloader. |
| "Search selection with other engines" context submenu, MRU Ctrl+Tab, close confirmation | P1 | Yes | UI. |
| Ship a WebDriver-compatible endpoint for automation | P1 | W Yes (CDP passthrough), L Partial (WebKitWebDriver), M No public protocol, so it must be our own MCP/CLI | See section 7. |

**AVOID:** codec, DRM and MV2 work (the OS engine owns codecs and DRM: WKWebView has FairPlay and the system codecs, WebView2 ships the Edge codecs and PlayReady), GDI rendering hacks.

**License:** BSD-3.

---

### 4.7 Cromite

**License:** GPL-3.0 ([repo](https://github.com/uazo/cromite)). **Engine:** Chromium (Bromite successor). Platforms: Android, Windows, Linux. It also ships a Cromite **SystemWebView** for Android.

**Notable features** (from [`docs/FEATURES.md`](https://github.com/uazo/cromite/blob/master/docs/FEATURES.md); the most relevant are kept):
- *Anti-fingerprinting:* Battery, Client Hints, ComputePressure, Beacon/FetchLater, FedCM, Idle Detection, WebGPU, Gamepad, WebGL (off by default), WebRTC (off by default), MIDI, SpeechSynthesis, Bluetooth disabled; canvas, client rects, media and AudioBuffer/AnalyserNode noise; partitioned MediaDevice ids; overridden `navigator.language`, `connection`, `deviceMemory` and CPU; **custom or random timezone**; **Viewport Protection** site setting; keyboard layout API mitigation; local fonts blocked on Windows; incognito-detection hardening; TLS resumption off; `:visited` disabled.
- *Tracking:* all cookies partitioned by top frame; partitioned Blink memory cache, blob URLs and HSTS; cross-origin referrer removal; `window.name` cleared on cross-origin navigation; auth header removed on cross-origin redirect; service and shared workers off in third-party iframes.
- *Privacy:* ignores enterprise policies; site engagement off (so permissions are not auto-granted); Reporting API off; preconnect and prerender off; browser AI and segmentation off; BackForwardCache off; Privacy Sandbox off; text fragments off; DNT and GPC on; CORS preflight cache cleared on restart.
- *Enhancements:* **built-in adblock**; `chrome://proxy` page; **internal firewall** that blocks unauthorized calls made by the browser itself; site settings for autoplay, cookies, JS, images and adblock; **JIT site settings**; user-agent customization; always-incognito mode and user scripts (Android); MV2 (desktop); HEVC and JXL.
- *Security:* StrictOriginIsolation and SitePerProcess; JIT off by default; DoH secure mode; CT enforced; ACG and CIG on Windows; network service sandbox.

**How implemented:** a flat patch directory [`build/patches/`](https://github.com/uazo/cromite/tree/master/build/patches): `Bromite-subresource-adblocker.patch` (repurposes Chromium's `subresource_filter` with an indexed ruleset compiled from a user-chosen list), `Eyeo-Adblock-for-Cromite.patch` (integrates eyeo's Chromium SDK), `Internal-firewall.patch`, `Timezone-customization.patch`, `Viewport-Protection-flag.patch`, `JIT-site-settings.patch`, `Add-webRTC-site-settings.patch`, `Multiple-fingerprinting-mitigations.patch`, `Fonts-fingerprinting-mitigation.patch`, `Experimental-user-scripts-support.patch`, `Add-an-always-incognito-mode.patch`, `Hardening-against-incognito-mode-detection.patch`, `webRTC-do-not-expose-local-IP-addresses.patch`.

**Performance and memory:** desktop enables Chromium's HighEfficiencyMode (Memory Saver) by default. Android disables the LowEndDeviceMode experiment on 4 to 6 GB devices.

**Sync and backup:** Google Sync removed. Bookmark import and export (Android).

**Agent and automation hooks:** devtools remote endpoints and custom protocols are *disabled* on desktop. Not agent-friendly by design.

**ADOPT (ideas only, GPL):**

| Item | Priority | Feasibility | Notes |
|---|---|---|---|
| Per-site permission matrix (JS, images, autoplay, adblock, WebRTC, popups) as a first-class "Site settings" panel | P1 | M Yes (WKWebpagePreferences per navigation, content rules), W Yes, L Yes | Agents can query and set it too. |
| Internal firewall for our own process (same as the ungoogled item) | P0 | Yes | Our Rust HTTP client allowlist. |
| Memory Saver on by default | P0 | Yes | See section 5. |
| Timezone override per Space | P2 | No on M/L (no API; a JS shim is leaky), W Yes via CDP `Emulation.setTimezoneOverride` | Skip unless Windows-only. |
| Do not auto-grant permissions by engagement; offer "allow once / until tab closes / always" | P1 | M Yes (`WKUIDelegate` media capture decisions), W Yes (`PermissionRequested`), L Yes (`permission-request`) | Good agent-safety primitive too. |

**AVOID:** copying any patch (GPL-3.0), and disabling WebGL, WebRTC or JIT by default (breaks the modern web and contradicts "fast").

**License:** GPL-3.0. **Not compatible with code reuse.** Ideas only.

---

### 4.8 Helium (imput)

**License:** GPL-3.0 for Helium's own code and patches. Imported ungoogled-chromium code stays BSD-3 ([repo](https://github.com/imputnet/helium), platform repos [helium-macos](https://github.com/imputnet/helium-macos), [helium-linux](https://github.com/imputnet/helium-linux), [helium-windows](https://github.com/imputnet/helium-windows)). **Engine:** Chromium. Originally branched from ungoogled-chromium, and it borrows from Brave, Bromite, Inox, Debian and Iridium. It is the most relevant Chromium fork for our UX goals: compact, Arc-like, privacy-first.

**Notable features** (from the [`patches/series`](https://github.com/imputnet/helium/blob/main/patches/series) file):
- *Tabs and layout:* vertical, compact, horizontal and dynamic layouts; **zen mode**; centered or minimal location bar; rounded frame corners; native macOS frame materials; **split view** with a drop target; **persistent pins** (pin state, pin sync across windows, pins inside splits, drag-to-pin, a pinned URL, "open links outside", **hibernate on close**); containers (Brave's patches plus Helium UI and settings); MRU tab cycling (from Brave); close tabs to the left; copy URL; mute; hibernate tab from the context menu; tab favicon retention; page zoom indicator.
- *Search:* **native !bangs** in the omnibox (offline, with a bangs UI); clean omnibox suggestions; Kagi image search; restored Google option; engine defaults.
- *Privacy:* uBlock Origin installed as a **component** with Helium defaults, **CNAME (DNS) uncloaking** and selector tokens; **Helium services**, a self-hostable proxy for extension downloads, bangs, filter lists, updates and crash reports (`proxy-extension-downloads.patch`, `spoof-extension-downloader-platform.patch`); **noise** fingerprinting protection (canvas, audio, hardwareConcurrency, per-partition, shown in page info); GPC pref; DNS providers; split ClientHello; ECH flag; clear data on exit; page preloading disabled; payment APIs, FedCM bubble and non-standard auth disabled; password manager disabled; Google features removed; crash reporter privacy tweaks; WebRTC default handling policy.
- *Performance:* **Memory Saver enabled by default**; **infinite tab freezing** enabled; **lazy session restore** (restored tabs stay unloaded until activated); low-power framerate flag; top-chrome WebUI preload disabled; unused paks, WebUI and resources removed.
- *Sync:* a **local or custom sync backend** with a "sync vault" engine backend and an extension API (`syncVaultProvider`) that lets an extension act as the storage provider for encrypted sync data; in-memory loopback server; history expiration threshold; bookmark tombstone collection.
- *Import:* **Arc importer** and **Zen importer**, plus Chrome importer files (from Brave).
- *Platform:* Sparkle 2 updater (macOS), a Windows updater, AppleScript tab select command, "change keychain name", Lockdown-mode ImageIO handling, Widevine with a consent prompt, translation through a provider API.

**How implemented (selected):**

| Feature | Patch | Mechanism |
|---|---|---|
| Memory Saver default | [`patches/helium/core/memory-saving-by-default.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/memory-saving-by-default.patch) | Flips `kMemorySaverModeState` default to `kEnabled` in `components/performance_manager/user_tuning/prefs.cc` (aggressiveness stays `kMedium`). |
| Infinite tab freezing | [`infinite-tab-freezing.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/infinite-tab-freezing.patch) | Enables `kInfiniteTabsFreezing` (with `kInfiniteTabsFreezing_NumProtectedTabs`) in `components/performance_manager/features.cc`: background tabs are frozen (no JS timers, no CPU) instead of left running. |
| Lazy session restore | [`lazy-session-restore.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/lazy-session-restore.patch) | Adds `RestoredTabLoadPolicy::{kLoadIfVisible, kDeferUntilActivation}` and `AddDeferredTab(url, title, pin)` to `browser_tabrestore.cc`, adjusts `background_tab_loading_policy.cc`, and restores cached favicons without loading the tab. |
| Hibernate pins on close | [`pins/hibernate-on-close.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/pins/hibernate-on-close.patch), [`hibernate-tab-context-menu.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/hibernate-tab-context-menu.patch) | `TabStripModelDelegate` intercepts user closes. Persistent pins are discarded (hibernated) with their whole split instead of closed. A window never closes just because only hibernated pins are left. The user's "Hibernate" command can discard protected tabs, while URGENT discards respect protections (audio, calls, unsaved input). |
| Persistent pins pref | `pins/persistent-pins-pref.patch`, `pins/pin-sync.patch`, `pins/pinned-url.patch` | A boolean pref: "all windows share their pinned tabs, which are hibernated instead of closed". |
| Sync vault and provider API | [`sync/provider/api.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/sync/provider/api.patch), `sync/vault-store.patch`, `sync/vault-engine-backend.patch`, `sync/service-backends.patch`, `sync/loopback-server-in-memory.patch` | Adds an MV3 permission `syncVaultProvider` ("Act as a storage provider for your encrypted browser synchronization data"), a `SyncVaultStore` in `components/sync/engine/sync_vault/`, and backend selection (account, local roaming, custom). Chromium's LoopbackServer runs in memory and the encrypted vault is persisted by the provider. |
| Native bangs | [`add-native-bangs.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/add-native-bangs.patch) | Extends `TemplateURL` data and the keyword provider so `!g foo` resolves locally, with no round trip to DuckDuckGo. |
| Extension proxy | [`proxy-extension-downloads.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/proxy-extension-downloads.patch) | Rewrites webstore and update URLs to Helium services, so Google does not see the extension list or IP. |
| Noise | [`noise/core.patch`](https://github.com/imputnet/helium/blob/main/patches/helium/core/noise/core.patch) and `noise/canvas.patch`, `audio.patch`, `hardware-concurrency.patch` | A new content setting plus a per-page seed plumbed through `frame.mojom` and `page.mojom` into documents **and workers**, cleared by `browsing_data_remover`. |
| Clear on exit | `clear-data-on-exit.patch` | Uses `chrome_browsing_data_lifetime_manager.cc` on profile shutdown. |

**Performance and memory:** Memory Saver by default, infinite freezing, lazy restore, removed WebUI preloads and resources, low-power framerate.

**Sync and backup:** custom, encrypted, provider-pluggable sync (above), plus importers from Arc and Zen.

**Agent and automation hooks:** Chromium CDP; an AppleScript tab-select command on macOS (`helium/macos/applescript-tab-select-command.patch`). Nothing agentic.

**ADOPT (ideas only, GPL):**

| Item | Priority | M | W | L | Notes |
|---|---|---|---|---|---|
| Pins hibernate on close, have a "home" URL with a reset action, and are shared across windows | P0 | Yes | Yes | Yes | Arc parity. Implement on our own tab model. |
| Lazy session restore: restore as "deferred tabs" (title, favicon, URL, saved history blob), create the webview only on activation | P0 | Yes | Yes | Yes | The single biggest startup RAM saver for us. |
| Memory Saver on by default plus a user "Sleep tab" command that can override protections | P0 | Yes | Yes | Yes | Section 5. |
| "Freeze" tier before discard | P1 | M Partial (hidden views are throttled; we can also `setAllMediaPlaybackSuspended`), W Yes (`TrySuspend`), L Partial | | | |
| Native !bangs and quick search keywords in the command bar, offline | P0 | Yes | Yes | Yes | Bang data from DuckDuckGo's public bang list. Check its license before bundling; or ship our own curated list. |
| Arc importer (sidebar Spaces, pins, folders from Arc's `StorableSidebar.json`) and Zen importer | P1 | Yes | Yes | Yes | Huge for user acquisition of Arc refugees. Read Helium's patch for the file format, then write our own parser. |
| Self-hostable "services" endpoint (list updates, update feed, crash reports) with no tracking | P1 | Yes | Yes | Yes | Mirrors Helium services. Keeps the zero phone-home rule auditable. |
| CNAME uncloaking for the blocker | P2 | No (system webviews expose no DNS) | No | No | AVOID on system webviews. |
| Provider-pluggable encrypted sync (vault plus provider) | P1 | Yes | Yes | Yes | See section 6. Our provider is a cloud folder. |
| Zen mode (hide all chrome) and a compact layout | P1 | Yes | Yes | Yes | UI. |

**AVOID:** copying patches (GPL-3.0), and reproducing the uBO-as-component approach (not possible on M/L; on W it is optional via extensions).

**License:** GPL-3.0. **Do not copy code.** Imported ungoogled code is BSD-3.

---

### 4.9 Waterfox

**License:** MPL-2.0 (Firefox-based; GitHub shows NOASSERTION because the tree mixes licenses) ([repo](https://github.com/BrowserWorks/Waterfox), default branch `current`). **Engine:** Gecko (ESR model). Owned by BrowserWorks Ltd (independent again since 2023). Funded by search partnerships and an optional private search subscription.

**Notable features:** built-in ad blocking on by default, **built on adblock-rs 0.14**, with list management, site exceptions, per-tab stats, "My Filters" in uBO syntax, a blocked-page interstitial and `$popup` handling; **private tabs inside normal windows** (separate container, cleared when the last private tab closes); **tree tabs** (nesting, collapsing, dragging branches); horizontal or vertical tabs; tab grouping; status bar; Nova, Proton and Photon chrome themes; colour palettes; Oblivious DNS (DoH over an Oblivious HTTP relay); **iCloud Passwords integration** on macOS; no telemetry; Firefox extension compatibility; importers; Android app.

**How implemented:**

| Feature | Where | How |
|---|---|---|
| Blocker | [`waterfox/browser/components/blocker/README.md`](https://github.com/BrowserWorks/Waterfox/blob/current/waterfox/browser/components/blocker/README.md), `WaterfoxBlockerXPCOM.cpp`, `WaterfoxBlockerService.sys.mjs`, `internal/EngineCache.sys.mjs`, `internal/ListUpdates.sys.mjs`, `internal/Resources.sys.mjs` | `AdBlockingPolicy` captures private mode and permissions on the main thread. A native `ContentClassifierService` owns the engine and checks **detached request snapshots on a background queue**. HTTP channels get cancelled before connecting. Top-frame documents redirect to `blockedPage.xhtml`, where "Load anyway" sets a session permission. Private windows use separate `waterfox-blocker-pb` permissions. Engine CSP is applied in response observers. Cosmetic filters: the child actor asks the parent for resources and injects scriptlets into the main world. Caches use DAT v11, are named with the build id, are checked with SeaHash, swap atomically, and rebuild via `cloneRules()` when only resources change. Scriptlets come from uBO plus Brave resources and are parsed as data with Acorn. Trusted scriptlets are gated by a permission bit per list. |
| iCloud Passwords | [`waterfox/browser/components/icloudpasswords/`](https://github.com/BrowserWorks/Waterfox/tree/current/waterfox/browser/components/icloudpasswords) (`ICloudPasswords.sys.mjs`, `ApplePasswordManager.sys.mjs`, `ApplePasswordCrypto.sys.mjs`, `pinDialog.*`) | Talks to Apple's password manager helper (the same native host Apple's iCloud Passwords Chrome extension uses, macOS 14 Sonoma or later). States are `disconnected / connecting / locked / pairing / ready`. Pairing uses a PIN. It supports OTP and save, and validates the origin. It locks on sleep, on quit and when the last private context exits. |
| Private tab | `waterfox/browser/components/privatetab/PrivateTab.sys.mjs` | A private container (userContext) inside a normal window. |
| Tree tabs | `waterfox/browser/components/tabbrowser/TreeTabsService.sys.mjs`, `TreeTabsStore.sys.mjs`, `TreeTabsUI.sys.mjs`, `TreeTabsGroups.sys.mjs`, `TreeTabsBookmarks.sys.mjs` | A separate store of parent/child relations next to tabbrowser. Can be saved as bookmarks. |
| Status bar, tab features, grouping | `statusbar/`, `tabfeatures/TabFeatures.sys.mjs`, `tabgrouping/TabGrouping.sys.mjs` | |

**Performance and memory:** Gecko defaults plus Firefox's TabUnloader. Blocker matching runs off the main thread.

**Sync and backup:** Firefox Sync (Mozilla accounts).

**Agent and automation hooks:** Gecko Remote Agent (BiDi) and enterprise policies.

**ADOPT:**

| Item | Priority | M | W | L | Notes |
|---|---|---|---|---|---|
| Copy Waterfox's adblock operational rules: off-main-thread matching, atomic engine swap, a build-id cache name, a blocked-document interstitial with session "load anyway", separate private-Space exceptions, trusted-scriptlet permission bits per list, My Filters as plain text | P0 | Yes | Yes | Yes | MPL-2.0, so we could even port the JS logic to Rust file-by-file. |
| iCloud Passwords as one vault backend on macOS (alongside our own Keychain-backed vault) | P1 | Yes (macOS 14+) | n/a | n/a | Lets agents sign in with the user's existing Apple passwords after user approval. Study `ApplePasswordManager.sys.mjs`. Apple's helper protocol is not a public API, so keep a fallback. |
| Private tab inside a normal Space (ephemeral store for one tab) | P1 | Yes (a non-persistent store per tab) | Yes (InPrivate controller) | Yes | |
| Tree tabs as an optional sidebar mode | P2 | Yes | Yes | Yes | Arc users prefer folders. Trees are a power-user option. |
| Status bar with hovered link, full URL and progress | P2 | Yes | Yes | Yes | wry exposes hover via JS. |

**AVOID:** search-partner revenue mechanics, and theme proliferation.

**License:** MPL-2.0. File-level reuse is OK.

---

## 5. Memory saver and tab discarding: synthesis and our policy

### 5.1 Prior art

**Chromium** ([`cannot_discard_reason.h`](https://chromium.googlesource.com/chromium/src.git/+/HEAD/chrome/browser/performance_manager/policies/cannot_discard_reason.h), [`discard_eligibility_policy.cc`](https://chromium.googlesource.com/chromium/src.git/+/HEAD/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc), [`page_discarding_helper.cc`](https://chromium.googlesource.com/chromium/src.git/+/HEAD/chrome/browser/performance_manager/policies/page_discarding_helper.cc), [`user_tuning/prefs.cc`](https://chromium.googlesource.com/chromium/src.git/+/HEAD/components/performance_manager/user_tuning/prefs.cc)):
- 30 `CannotDiscardReason`s: `kNotATab, kAlreadyDiscarded, kDiscardAttempted, kNoMainFrame, kVisible, kAudible, kRecentlyAudible, kRecentlyVisible, kPictureInPicture, kPdf, kNotWebOrInternal, kInvalidURL, kOptedOut, kNotificationsEnabled, kExtensionProtected, kCapturingVideo, kCapturingAudio, kBeingMirrored, kCapturingWindow, kCapturingDisplay, kConnectedToBluetooth, kConnectedToUSB, kActiveTab, kPinnedTab, kDevToolsOpen, kBackgroundActivity, kFormInteractions, kUserEdits, kGlicShared, kWebApp`.
- Results are **Disallowed** (hard stops: not a tab, already discarded, no main frame) or **Protected** (soft: visible, audible, PiP, capturing, form edits, pinned, and so on). URGENT (memory pressure) discards skip the notification and background-activity checks. PROACTIVE and SUGGESTED discards apply them. EXTERNAL (user or extension) discards skip all protections. There is a time window for "recently visible" and `kTabAudioProtectionTime` for "recently audible".
- Memory Saver has three aggressiveness modes (moderate, balanced, maximum, stored as 0/1/2), a `kMemorySaverModeTimeBeforeDiscardInMinutes` pref, and a heuristic policy that discards background tabs once they have been hidden for a minimum time **and** available memory is below a threshold. Separately, *freezing* stops background tabs' CPU before any discard.

**Firefox** ([`browser/components/tabbrowser/TabUnloader.sys.mjs`](https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs)):
- Triggered by the low-memory watcher when `browser.tabs.unloadOnLowMemory` is true. Skips tabs used within `browser.tabs.min_inactive_duration_before_unload`.
- Weights: selected or undiscardable = `NEVER_DISCARD` (100000); PiP, playing media, WebRTC, private = `NEVER_DISCARD`; loading = 8; pinned = 2. Sort by weight, then by `lastAccessed`. Then refine the lowest-weight group by **process uniqueness** (`uniqueCount`, which tabs would actually free a process) and **estimated memory**. The `MIN_TABS_COUNT = 10` most recent tabs are left out of the reweighting.
- Unload is `prepareDiscardBrowser` then `discardBrowser`. One tab at a time, retried until memory recovers.

**Helium:** Memory Saver on by default, infinite freezing on, lazy restore, hibernate pins on close, and a manual "Hibernate" that can override protections (Section 4.8).

### 5.2 Our policy (P0), mapped to system webviews

States per tab: `Live -> Throttled -> Frozen (W only) -> Sleeping (webview destroyed) -> Archived (removed from the sidebar, kept in archive)`.

1. **Throttled** (all platforms, immediate on hide): `set_visible(false)` or remove from the window. WebKit throttles timers and rAF in hidden views. M: also `setAllMediaPlaybackSuspended(true)` if not audible.
2. **Frozen** (W): after 5 minutes hidden, `TrySuspend` (requires `IsVisible = false`). Resume on show. Do not mix with `MemoryUsageTargetLevel`.
3. **Sleeping**: destroy the webview, keep `{url, title, favicon, snapshot.png, history_blob}`. `history_blob` is `interactionState` (M) or a serialized `WebKitWebViewSessionState` (L). On W, keep our own back/forward list from navigation events. Restore creates a webview with the Space's data store and applies the blob before loading.
4. **Eligibility** (port of Chromium protections, so no GPL concerns): never sleep a tab that is active in any window or visible in a split or peek; audible or audible in the last N seconds; in PiP or fullscreen; capturing camera, mic or screen; has a form with user edits (track via a tiny document-start script that flags `input` events and clears on submit); has `beforeunload` registered; is **being driven by an agent task**; has devtools open; is in a privacy Space with no persistence (sleeping would lose its state, so ask instead). Pinned tabs: allowed to sleep (like Helium; pins are cheap to reload), but with weight 2, as in Firefox.
5. **Ordering:** sort by weight, then `last_active`. Break ties with the WebContent process RSS when we can read it (M: count WebContent processes per webview via `_webProcessIdentifier`, which is private SPI and should be avoided; W: `ICoreWebView2_19` or `BrowserProcessId` plus the process info API; L: `/proc`).
6. **Triggers:** (a) a time-based "sleep after X minutes" (defaults 30 / 60 / 120 for maximum / balanced / moderate); (b) a memory-pressure listener (M: `DispatchSource.makeMemoryPressureSource`; W: `MEMORY_RESOURCE_NOTIFICATION` low-memory events; L: PSI `/proc/pressure/memory`), which runs the URGENT path one tab at a time; (c) the user command "Sleep tab / Sleep others", which overrides protections except active media capture.
7. **Crash and kill recovery:** handle `webViewWebContentProcessDidTerminate`, `ProcessFailed` and `web-process-terminated` by turning the tab into Sleeping and showing a "tap to reload" state, never an error page.
8. **Lazy restore:** on launch every tab is Sleeping. Only the active tab per window is created (Helium `kDeferUntilActivation`).
9. **Auto-archive (Arc's "today" tabs):** unpinned tabs not touched for 12 hours (configurable) move to the Archive with their snapshot and history blob. Use the same eligibility rules (never archive an agent-driven tab or one with unsaved edits).

---

## 6. Sync and backup: synthesis

| Browser | Approach | Lesson |
|---|---|---|
| Brave | Chromium sync protocol against its own Go server ([go-sync](https://github.com/brave/go-sync), MPL-2.0). BIP39 seed "sync chain" plus a time-limited word. E2EE. | Device pairing via words or QR is good UX. Running a server is real work. |
| Helium | Local or custom backend. Encrypted **sync vault** persisted by a pluggable provider (an extension with the `syncVaultProvider` permission). In-memory loopback server. | Separate the *data model and merge* from the *storage transport*. The transport can be any blob store. |
| Chromium (upstream) | `--enable-local-sync-backend` / `LoopbackServer` writes a protobuf file, meant for roaming profiles (used by Helium's "local roaming" option). | A file-based sync backend is a valid design even inside Chromium. |
| Firefox forks (LibreWolf, Waterfox; Tor and Mullvad have none) | Firefox Sync: Mozilla accounts plus [syncstorage-rs](https://github.com/mozilla-services/syncstorage-rs) (MPL-2.0, Rust, self-hostable). Client components in [mozilla/application-services](https://github.com/mozilla/application-services) (MPL-2.0 Rust: `places`, `logins`, `tabs`, `sync15`, `sync_manager`, `fxcontainers`, `remote_settings`, `webext-storage`). | **Reusable Rust code.** The `logins` component (encrypted login store) and `places` (history and bookmarks schema) are worth evaluating as libraries, even without Mozilla sync. |
| Tor, Mullvad | None. | Privacy Spaces should be excluded from sync and backup. |

**Recommendation:**
- **P0 Local-first store.** One SQLite database per profile (Spaces, folders, pins, tab and archive metadata, history, settings), WAL mode, with `VACUUM INTO` for consistent snapshots. Secrets live in the OS keychain, never in SQLite.
- **P0 Backup** = a periodic encrypted snapshot (`age` format via the `age` crate, MIT/Apache; key in the Keychain or a passphrase) written atomically to a user-chosen folder. The defaults are iCloud Drive (`~/Library/Mobile Documents/com~apple~CloudDocs/<App>/`), Dropbox, OneDrive or Google Drive desktop folders. Keep N generations. Restore is "pick a snapshot". This is Helium's vault idea with a folder as the provider.
- **P1 Multi-device sync** = the same snapshot folder plus a per-device append-only change log (CRDT-ish, last-writer-wins per field with Lamport clocks) merged on read. Still serverless, still works over iCloud Drive. Device pairing with a BIP39 or QR code that carries the encryption key (Brave pattern).
- **P2** optional self-hostable server, only if folder sync proves flaky.
- Never sync cookies across devices by default. Cookie stores are per device and per Space. An "export Space sessions" feature for agents on another machine is a separate, explicit, encrypted export.

---

## 7. Agent and automation hooks: synthesis

| Browser | Hooks |
|---|---|
| Brave | Leo agent (actor tools, target schema, agent profile, user-interaction gate), WebMCP injection, PSST scripted flows, CDP. |
| Chromium forks (Ungoogled, Thorium, Helium) | CDP `--remote-debugging-port`, ChromeDriver (Thorium ships it), AppleScript on macOS (Helium adds tab select). Cromite *disables* remote devtools. |
| Firefox forks (LibreWolf, Waterfox, Tor, Mullvad) | WebDriver BiDi and Marionette (disabled in Tor and Mullvad), `policies.json`, AutoConfig, Tor control port. |

**What we should build (P0 unless noted):**
1. **One automation core in Rust, three surfaces:** CLI (`orbweave tabs ls`, `open`, `snapshot`, `click`, ...), an MCP server (stdio and a local socket), and "skills" (scripted recipes, like PSST's user script then policy script).
2. **Tool schema from Brave:** `navigate, click, type, select, scroll, drag, move_mouse, wait, tab_open/close/list/switch, screenshot, get_page_text (distilled), get_dom_snapshot (node ids), fill_form, history_search`. Targets are `{frame_id, node_id}` or `{x, y}`, never both. Mark sensitive tools (submit payment, send message, use vault credential, download) as **requires user interaction**, as in `tools.md`.
3. **Engine plumbing per platform:**
   - W: use CDP directly (`CallDevToolsProtocolMethod`, `Input.dispatchMouseEvent` for trusted events, `Accessibility.getFullAXTree`, `DOM.getDocument`). Optionally expose a CDP port so Playwright can attach (P1).
   - M: there is no public protocol. Use `callAsyncJavaScript` in a private `WKContentWorld` for DOM snapshots and node ids, so page scripts cannot see or tamper with the agent. Synthesize **trusted** input by sending `NSEvent`s to the WKWebView (mouse and keyboard), because JS-dispatched events have `isTrusted = false` and many sites reject them. Screenshots via `takeSnapshot`.
   - L: `webkit_web_view_evaluate_javascript` in a named world. Trusted input via GDK event synthesis, or WebKit's automation session (WebDriver) when enabled (P1).
4. **Background tabs reusing the user's sessions:** an agent task gets a *grant* to one Space (its data store). Agent tabs are real webviews attached to an off-screen or hidden host window: hidden views are throttled, so give agent tabs a "keep running" flag that keeps them in a 1x1 visible host or an occluded window (M), or `IsVisible = true` off-screen (W). Brave's safer default is a separate agent profile. We offer both: "Agent Space" (isolated, default) and "Use my Work Space" (explicit grant, time-boxed, with an activity log and a visible indicator in the sidebar).
5. **Parallelism:** many agent tabs share one process-wide adblock engine. Exempt agent tabs from sleeping while a task runs, and cap concurrent agent tabs per Space by memory budget, reusing the section 5 ordering.
6. **Vault sign-in:** agent requests `use_credential(site)`. The user approves (Touch ID / Windows Hello / polkit). We fill fields from the Keychain (M: `security-framework` crate; W: Credential Manager / DPAPI; L: Secret Service via `secret-service` or `oo7`). An optional iCloud Passwords backend follows the Waterfox approach. Passkeys in WKWebView need Apple's web-browser public-key-credential entitlement (`ASAuthorizationWebBrowserPublicKeyCredentialManager`). Apply early. P1.
7. **WebMCP (P2):** a document-start shim exposing `document.modelContext.registerTool`. Collect page-registered tools and surface them through our MCP server, behind the same consent gate.
8. **Demo recording (P1):** M: ScreenCaptureKit filtered to our window, plus a cursor overlay and click highlights rendered by us. W: CDP `Page.startScreencast` or Windows Graphics Capture. L: PipeWire portal. Record the agent's action log alongside so we can caption steps.

---

## 8. Consolidated ADOPT / AVOID list

### ADOPT

| # | Feature | From | Priority | M | W | L |
|---|---|---|---|---|---|---|
| 1 | adblock-rust hybrid blocker (content rules on WebKit, request interception on WebView2, cosmetic and scriptlets everywhere), one mmapped engine | Brave, Waterfox, Brave iOS | P0 | Yes | Yes | Yes |
| 2 | Spaces as isolated data stores; temporary or private Spaces | Brave containers, Firefox containers (LibreWolf), Mullvad | P0 | Yes (14+) | Yes | Yes |
| 3 | Tab lifecycle (throttle, freeze, sleep, archive) with Chromium protections and Firefox weighting | Chromium, Firefox, Helium | P0 | Yes | Yes | Yes |
| 4 | Lazy session restore | Helium | P0 | Yes | Yes | Yes |
| 5 | Pins: shared across windows, hibernate on close, reset to pinned URL | Helium, Brave | P0 | Yes | Yes | Yes |
| 6 | Query stripping, HTTPS-first | Brave, LibreWolf | P0 | Yes | Yes | Yes |
| 7 | Zero phone-home allowlist and internal firewall for our own process | Ungoogled, Cromite, Helium services | P0 | Yes | Yes | Yes |
| 8 | Command bar with offline !bangs | Helium, Brave Commander | P0 | Yes | Yes | Yes |
| 9 | Agent tool schema, consent gate, isolated agent Space plus explicit grants | Brave Leo | P0 | Yes | Yes | Yes |
| 10 | Local-first SQLite plus encrypted snapshots to iCloud or cloud folders | Helium vault, Chromium local backend | P0 | Yes | Yes | Yes |
| 11 | Release build tuning (LTO, PGO, abort on panic, strip) | Thorium | P0 | Yes | Yes | Yes |
| 12 | Debounce, GPC, cookie-banner auto-reject (lists plus autoconsent) | Brave, LibreWolf | P1 | Yes/Partial | Yes | Yes/Partial |
| 13 | Forget site on close, clear Space on quit | Brave, LibreWolf, Ungoogled | P1 | Yes | Yes | Yes |
| 14 | Security levels per Space or site (JS off, Lockdown) | Tor, Cromite JIT settings | P1 | Yes | Partial | Yes |
| 15 | Per-site settings matrix and "allow once" permissions | Cromite | P1 | Yes | Yes | Yes |
| 16 | Arc and Zen importers | Helium | P1 | Yes | Yes | Yes |
| 17 | iCloud Passwords backend for the vault | Waterfox | P1 | Yes | n/a | n/a |
| 18 | Per-Space proxy (VPN or Tor-via-arti) | Tor, Mullvad | P1 / P2 | Yes (14+) | Partial | Yes |
| 19 | Reader distillation for agent page text | Brave Speedreader | P1 | Yes | Yes | Yes |
| 20 | Self-hostable services endpoint | Helium | P1 | Yes | Yes | Yes |
| 21 | Optional uBO Lite on Windows | Thorium and Helium idea, WebView2 extensions | P2 | No | Yes | No |
| 22 | Letterboxing for privacy Spaces | Tor, Mullvad | P2 | Yes | Yes | Yes |
| 23 | Tree tabs mode | Brave, Waterfox | P2 | Yes | Yes | Yes |
| 24 | WebMCP consumption | Brave | P2 | Yes | Yes | Yes |
| 25 | Privacy-preserving opt-in metrics (STAR, threshold aggregation) | Brave P3A | P2 | Yes | Yes | Yes |

### AVOID

- Bundling or patching an engine for anything (RFP, farbling in Blink, CNAME uncloaking, DoH inside the webview, codec or DRM work). It breaks the "tiny, system webview" premise.
- Fingerprint-uniformity marketing. We cannot match Tor or Mullvad on system webviews.
- JS-shim farbling on by default (detectable, breaks sites, misses workers on WebKit). If ever offered, make it per-Space and opt-in, and document its limits.
- Disabling JIT, WebGL or WebRTC globally (Cromite defaults). It hurts speed and compatibility.
- Brave's crypto, rewards, ads, news and VPN surface area.
- A sync server in v1.
- Copying GPL code: Helium, Cromite, uBO, uBO Lite, AdGuard SafariConverterLib.
- Loading downloaded binary adblock caches (adblock-rust and Waterfox both warn against it).

---

## 9. License compatibility for code reuse (our project: MIT / Apache-2.0)

| Project | License | Reuse verdict |
|---|---|---|
| adblock-rust (`adblock` crate) | MPL-2.0 | **Yes**, as a dependency. If we modify its files, those files stay MPL and their source must be published. |
| brave-core, brave/adblock-lists, brave/adblock-resources, brave/go-sync | MPL-2.0 | **Yes, file-level.** Ported or copied files keep the MPL header. Our other files stay MIT/Apache. |
| Tor Browser, Mullvad Browser, LibreWolf, Waterfox | MPL-2.0 (Gecko) | **Yes, file-level**, same rules. Mostly JS and prefs, so ideas transfer more than code. |
| Mozilla application-services, syncstorage-rs, uniffi-rs | MPL-2.0 | **Yes**, as Rust crates. |
| DuckDuckGo autoconsent | MPL-2.0 | **Yes**, as a separate JS asset. |
| Ungoogled Chromium, Thorium, Chromium | BSD-3-Clause | **Yes**, with attribution. |
| arkenfox user.js | MIT | **Yes**. |
| Helium | GPL-3.0 (imported ungoogled parts BSD-3) | **No code reuse.** Ideas only. |
| Cromite (Bromite) | GPL-3.0 | **No code reuse.** Ideas only. |
| uBlock Origin, uBO Lite, AdGuard SafariConverterLib | GPL-3.0 | **No linking or embedding.** uBO Lite may be *loaded* as a separate extension on WebView2 (aggregation). uBO scriptlets only as separately distributed data, if at all. |
| EasyList, EasyPrivacy | GPL-3.0 / CC BY-SA 3.0 (data) | Download at runtime as data. Do not relicense. |

---

## 10. Appendix: other open-source browsers worth mining (pointers only)

The goal is to consider all popular open-source browsers. The list above was the scope of this report. These others are directly relevant to our architecture and deserve their own pass:

- **DuckDuckGo for macOS and iOS** ([duckduckgo/apple-browsers](https://github.com/duckduckgo/apple-browsers), Apache-2.0): a production **WKWebView** browser. It has tracker blocking via WKContentRuleList, a Fire button (burn data), autoconsent cookie-pop-up management, Duck Player, and an email protection autofill. It is the closest architectural sibling for our macOS build, and Apache-2.0 makes its code reusable.
- **Firefox and Zen / Floorp** (MPL-2.0): Zen is the open-source Arc-like UX reference (workspaces, essentials, split view, compact mode, glance or peek). Helium ships a Zen importer, so the data model is documented by code.
- **Chromium upstream** (BSD-3): split view, tab groups sync, Memory Saver, and the actor framework that Brave's agent uses (`chrome/browser/actor`).
- **Min** (Apache-2.0, Electron): minimal UI, tasks (Spaces-like), built-in blocking.
- **Nyxt** (BSD-3, WebKitGTK): keyboard-driven and fully programmable. Prior art for a scriptable browser on WebKitGTK.
- **qutebrowser** (GPL-3.0, QtWebEngine): keyboard UX and userscripts. Ideas only.
- **Ladybird** (BSD-2) and **Servo** (MPL-2.0): independent engines. Not usable as system webviews, but worth watching as future wry-like backends (Servo already has embedding work).
- Not open source, for context only: Arc, Dia, Vivaldi UI, Orion, Opera, Edge.

---

## 11. Sources

- adblock-rust: https://github.com/brave/adblock-rust (Cargo.toml, src/engine.rs, src/content_blocking.rs, src/lists.rs, src/blocker.rs, src/request.rs, src/cosmetic_filter_cache.rs)
- Brave adblock memory reduction: https://brave.com/privacy-updates/36-adblock-memory-reduction , https://shivankaul.com/blog/adblock-memory-reduction , https://www.theregister.com/2026/01/06/brave_refurbishes_rust_adblocking_engine/
- brave-core: https://github.com/brave/brave-core (paths cited inline), Brave iOS content blocker: https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/ContentBlockerManager.swift
- brave/go-sync: https://github.com/brave/go-sync ; brave/adblock-resources: https://github.com/brave/adblock-resources ; brave/adblock-lists: https://github.com/brave/adblock-lists
- WKContentRuleList limits: https://developer.apple.com/forums/thread/734111 , https://bugs.webkit.org/show_bug.cgi?id=205719
- WebKitGTK UserContentFilterStore: https://webkitgtk.org/reference/webkitgtk/stable/class.UserContentFilterStore.html
- WebView2 request interception: https://learn.microsoft.com/en-us/microsoft-edge/webview2/how-to/webresourcerequested ; ICoreWebView2_22: https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_22 ; extensions: https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile7 ; memory: https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2.memoryusagetargetlevel
- wry API: https://github.com/tauri-apps/wry/blob/dev/src/lib.rs
- Chromium discarding: https://chromium.googlesource.com/chromium/src.git/+/HEAD/chrome/browser/performance_manager/policies/cannot_discard_reason.h , https://chromium.googlesource.com/chromium/src.git/+/HEAD/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc , https://chromium.googlesource.com/chromium/src.git/+/HEAD/components/performance_manager/user_tuning/prefs.cc , https://support.google.com/chrome/answer/12929150
- Firefox TabUnloader: https://github.com/mozilla-firefox/firefox/blob/main/browser/components/tabbrowser/TabUnloader.sys.mjs
- LibreWolf settings: https://codeberg.org/librewolf/settings/src/branch/master/librewolf.cfg
- Ungoogled Chromium: https://github.com/ungoogled-software/ungoogled-chromium (README, docs/flags.md, docs/design.md, patches/core/ungoogled-chromium/)
- Mullvad Browser: https://mullvad.net/en/browser , https://gitlab.torproject.org/tpo/applications/mullvad-browser
- Tor Browser: https://gitlab.torproject.org/tpo/applications/tor-browser (TorDomainIsolator.sys.mjs, SecurityLevel.sys.mjs, RFPHelper.sys.mjs)
- Thorium: https://github.com/Alex313031/thorium (README, docs/PATCHES.md, args.gn)
- Cromite: https://github.com/uazo/cromite (README, docs/FEATURES.md, build/patches/)
- Helium: https://github.com/imputnet/helium (README, patches/series, patches/helium/core/*)
- Waterfox: https://www.waterfox.com/ , https://github.com/BrowserWorks/Waterfox (waterfox/browser/components/*)
- Mozilla application-services: https://github.com/mozilla/application-services ; syncstorage-rs: https://github.com/mozilla-services/syncstorage-rs
- DuckDuckGo apple-browsers: https://github.com/duckduckgo/apple-browsers ; autoconsent: https://github.com/duckduckgo/autoconsent
- arti: https://gitlab.torproject.org/tpo/core/arti
