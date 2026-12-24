# Open-source browsers on system webviews: what to adopt and how they do it

Research date: 2026-12-24. All source links point at the default branch as of that date (`main` for DuckDuckGo, Firefox iOS, Epiphany and wry; `master` for brave-core and adblock-rust). Line numbers drift, so links are to files and the text names the function or symbol to search for.

Our target: a Rust desktop browser on `wry` (WKWebView on macOS, WebView2 on Windows, WebKitGTK via `webkit2gtk` 4.1 on Linux), Arc-like UI (Spaces with isolated cookie stores, vertical sidebar, pinned/today tabs, folders, command bar, split view, peek), agent-first (CLI, MCP, skills, background tabs reusing the user's sessions, parallel tabs, form fill, keychain vault sign-in, demo recording), tab sleeping, auto-archive, and backups to iCloud/cloud folders. License: MIT OR Apache-2.0.

Browsers surveyed:

| Browser | Repo | License | Engine | Language |
|---|---|---|---|---|
| DuckDuckGo for macOS (and iOS, same monorepo) | [duckduckgo/apple-browsers](https://github.com/duckduckgo/apple-browsers) (the old [duckduckgo/macos-browser](https://github.com/duckduckgo/macos-browser) is archived) | Apache-2.0 | WKWebView | Swift |
| GNOME Web (Epiphany) | [GNOME/epiphany](https://gitlab.gnome.org/GNOME/epiphany) | GPL-3.0-or-later | WebKitGTK 6.0 (GTK4) | C |
| Surf | [git.suckless.org/surf](https://git.suckless.org/surf) | MIT/X Consortium | WebKitGTK (webkit2gtk) | C |
| Firefox for iOS (plus Focus iOS in `focus-ios/`) | [mozilla-mobile/firefox-ios](https://github.com/mozilla-mobile/firefox-ios) | MPL-2.0 | WKWebView | Swift + JS, Rust components |
| Brave for iOS | [brave/brave-core `ios/`](https://github.com/brave/brave-core/tree/master/ios/brave-ios) (old [brave/brave-ios](https://github.com/brave/brave-ios) archived 2024-03) | MPL-2.0 | WKWebView, wrapped by Chromium's `ios/web` layer | Swift + C++ + Rust (adblock-rust) |

An appendix covers other open-source browsers built on system or embeddable WebKit (Nyxt, Luakit, vimb, qutebrowser, Min, Focus).

---

## 1. TL;DR: the 20 things to take

| # | Adopt | From | Priority | Works on |
|---|---|---|---|---|
| 1 | Data-only "unloaded tab" model: a tab is a struct (URL, title, favicon, serialized session state, snapshot id) and gets a real webview only when selected | DDG `UnloadedTab`, Firefox `Tab.createWebview`, Brave `createWebView/deleteWebView`, Epiphany delayed loads | P0 | All three |
| 2 | Tab sleeping = destroy the webview, keep serialized back/forward state + a PNG snapshot, with an eligibility checklist (not pinned, not playing audio, not using mic/camera/PiP, not loading, no focused form field, not PDF, inactive > N min) | DDG `TabSuspensionExtension` + C-S-S `tab-suspension.js` | P0 | All three (WebView2 can also `TrySuspend` instead) |
| 3 | Lazy session restore with a budget: restore selected tab first, then at most 20 tabs, 10 adjacent, 3 concurrent | DDG `TabLazyLoader` | P0 | All three |
| 4 | One isolated data store per Space: `WKWebsiteDataStore(forIdentifier:)`, WebView2 profile, WebKitGTK `WebContext` with its own data dir | DDG Fire Window, Epiphany web-app profiles, Surf, wry APIs | P0 | All three |
| 5 | Ad/tracker blocking compiled to the WebKit content-blocker JSON format with `adblock-rust` (`content-blocking` feature), cached by identifier+version in the rule store, same JSON for WKContentRuleListStore and WebKitGTK `UserContentFilterStore`; adblock-rust engine at request time on WebView2 | Brave `ContentBlockerManager`, Epiphany `ephy-filters-manager.c`, Firefox `ContentBlocker` | P0 | mac+Linux declarative; Windows via `WebResourceRequested` |
| 6 | Per-site "shields off" via an appended `ignore-previous-rules` rule with `if-domain`, and "standard mode" via an `ignore-previous-rules` rule for `first-party` | Firefox `ContentBlocker+Safelist.swift`, Brave `ContentBlockerManager.modify` | P0 | mac+Linux |
| 7 | Localhost-only automation server with WebDriver-shaped endpoints (`/navigate`, `/execute`, `/screenshot`, `/getWindowHandles`, `/newWindow`, `/clearWebsiteData`) bound to the loopback interface | DDG `AutomationServerCore.swift` | P0 (add auth token) | All three |
| 8 | Agent tool catalog design: stable ordered tool list, per-tool permission mode (`auto`/`ask`, user override `allow`/`deny`), per-site grants, output clipping (title 256, url 1280, content 3000 code points), URL redaction, private/burner tabs and internal pages excluded, skills listed by metadata and loaded on demand (`loadUserSkill`) | DDG `SharedPackages/AIChat/.../BrowserTools/` | P0 | All three (pure Rust) |
| 9 | Headless/background agent webviews: offscreen 1024x1024 webview, non-persistent or Space store, cookies injected, per-job timeouts, bounded concurrency, debug window toggle, HTML+snapshot capture on failure | DDG Data Broker Protection `WebViewHandler.swift`, `BrokerJobExecutionConfig.swift` | P0 | All three |
| 10 | Declarative action DSL for agents (navigate, click, fill-form, extract, expectation, condition, scroll, captcha, user-assist) executed by an injected script | DDG content-scope-scripts `broker-protection/actions` | P1 | All three |
| 11 | Form heuristics: reuse Gecko FormAutofill + Fathom password model JS (MPL-2.0, file-level) or DDG `duckduckgo-autofill` (Apache-2.0, already has a WebView2 interface) | Firefox `Assets/CC_Script/`, DDG autofill | P0 | All three |
| 12 | Vault: SQLCipher DB, random L1 key in OS keychain, L2 key wrapped, AES-GCM per field, PBKDF2 for password-derived keys | DDG `SecureStorage` | P0 | All three (Keychain, DPAPI/Credential Manager, libsecret) |
| 13 | Message bridge hardening: isolated content world for privileged scripts, per-launch security token in every message, frozen helper `$()` wrappers, validate `frameInfo.securityOrigin` | Brave `RequestBlockingScript.js`, DDG `UserScriptMessaging`, Firefox `__firefox__.js` | P0 | mac (content worlds), Linux (script worlds), Windows (no worlds: rely on token + origin) |
| 14 | Crash/hang handling: auto-reload on web-process termination with a crash indicator; unresponsive-process dialog with "stop" that terminates the process; handle "exceeded memory limit" as a distinct reason | DDG `TabCrashRecoveryExtension`, Epiphany `ephy-web-view.c` | P0 | All three |
| 15 | Memory pressure trigger: OS pressure source, measure per-web-process footprint, report reclaimed MB | DDG `MemoryPressureReporter`, `TabSuspensionService` | P1 | All three (sources differ) |
| 16 | Auto-close/auto-archive by `lastExecutedTime` with day/week/month options | Firefox `TabManagerImplementation` | P0 | All three (pure Rust) |
| 17 | Readability reader mode in an isolated world, `isProbablyReaderable` gate, serve rendered reader HTML from a custom scheme, private tabs use memory cache | Firefox `ReaderMode.js` + `ReaderModeSchemeHandler`, Epiphany `ephy-reader-handler.c` | P1 | All three |
| 18 | Same Readability + DOMPurify extraction as the page-to-text API for agents (Firefox `Summarizer.js`) | Firefox | P0 | All three |
| 19 | Hidden webview as a compute engine (WASM/Workers) bridged to page webviews: on-device translation (Bergamot) | Firefox `Translations/Engine` | P2 | All three |
| 20 | Data import: Chromium (keychain "Safe Storage" key), Firefox (key4.db ASN.1 + logins.json), Safari bookmarks/history, HTML bookmarks; export bookmarks HTML and logins CSV | DDG `DataImport/`, `DataExport/` | P1 | All three |

Top things to avoid: DuckDuckGo tracker blocklists and Disconnect lists (CC BY-NC-SA 4.0, not usable commercially and share-alike), copying any Epiphany code (GPL-3.0), relying on WebKit private SPI without availability tests, WebKitGTK web-process extensions (no equivalent on the other two), and unauthenticated automation ports.

---

## 2. Platform capability matrix (what transfers, and the API to use)

This is the lens for every "feasibility" note below. "wry" means exposed directly by wry ([src/lib.rs](https://github.com/tauri-apps/wry/blob/dev/src/lib.rs)); "native" means reachable through wry's escape hatches `WebViewExtMacOS::webview()/manager()`, `WebViewExtWindows::webview()/controller()/environment()`, `WebViewExtUnix::webview()`.

| Capability | WKWebView (macOS) | WebView2 (Windows) | WebKitGTK (Linux, webkit2gtk 4.1 in wry) |
|---|---|---|---|
| Isolated persistent cookie store per Space | `WKWebsiteDataStore(forIdentifier:)` macOS 14+; wry `WebViewBuilderExtDarwin::with_data_store_identifier`, `fetch_data_store_identifiers`, `remove_data_store` | Profiles: wry `WebViewBuilderExtWindows::with_profile_name` (or separate user data folder via `WebContext::new(Some(dir))`) | Separate `WebKitWebContext` + `WebKitWebsiteDataManager` per data dir: wry `WebContext::new(Some(dir))` (Surf does exactly this) |
| Ephemeral store | `.nonPersistent()`; wry `with_incognito` | InPrivate profile; wry `with_incognito` | `webkit_web_context_new_ephemeral()`; wry `with_incognito` |
| Serialize back/forward list | `WKWebView.interactionState` (macOS 12+), native | No API. Persist your own history list from `HistoryChanged`/`NavigationCompleted`; restore current URL only | `webkit_web_view_get_session_state` / `webkit_web_view_session_state_serialize` / `restore_session_state`, native |
| Suspend without destroying | `WKPreferences.inactiveSchedulingPolicy = .suspend` (macOS 14+); wry `with_background_throttling(BackgroundThrottlingPolicy::Suspend)` sets exactly this (`Disabled` maps to `.none`, see `src/wkwebview/mod.rs`) | `ICoreWebView2_3::TrySuspend/Resume` (webview must be hidden), `ICoreWebView2_19::MemoryUsageTargetLevel = Low` | No suspend API: destroy view and keep session state, or `webkit_web_view_terminate_web_process` |
| Declarative content blocking | `WKContentRuleListStore` compile/lookup, `WKUserContentController.add(contentRuleList)` via `manager()` | None (only `AddWebResourceRequestedFilter` + `WebResourceRequested` callback, or built-in `PreferredTrackingPreventionLevel`) | `WebKitUserContentFilterStore` (same JSON format as Safari), `webkit_user_content_manager_add_filter` |
| User scripts | wry `with_initialization_script(_for_main_only)`; native `WKUserScript` with `WKContentWorld` | wry init script (`AddScriptToExecuteOnDocumentCreated`); no isolated worlds | wry init script; native `WebKitUserScript` with world name (`webkit_user_script_new_for_world`) |
| Page to native messages | wry `with_ipc_handler` (single channel); native `WKScriptMessageHandlerWithReply` per name/world | wry ipc; native `WebMessageReceived` | wry ipc; native `script-message-received::<name>` |
| Evaluate JS with result | wry `evaluate_script_with_callback`; native `callAsyncJavaScript(in:contentWorld:)` | wry; native `ExecuteScript` | wry; native `webkit_web_view_evaluate_javascript(world_name)` |
| Custom scheme (internal pages, reader, agent assets) | wry `with_custom_protocol` / `with_asynchronous_custom_protocol` | wry (served as `http(s)://<scheme>.localhost`, see `with_https_scheme`) | wry |
| Screenshot | native `takeSnapshot(with: WKSnapshotConfiguration)` | native `CapturePreview` or CDP `Page.captureScreenshot` | native `webkit_web_view_get_snapshot` |
| Trusted input events for agents | NSEvent synthesized into the view (`mouseDown:`/`keyDown:`), no CDP | CDP `Input.dispatchMouseEvent/KeyEvent` via `CallDevToolsProtocolMethod` (trusted) | WebKit automation session (WebDriver) or synthesized GDK events |
| External automation protocol | none public (Web Inspector only via `isInspectable`) | CDP via `--remote-debugging-port` (wry `with_additional_browser_args`) | W3C WebDriver via `WebKitWebDriver` + `webkit_web_context_set_automation_allowed` (Epiphany `--automation-mode`) |
| Web process id / memory | private `_webProcessIdentifier` (DDG reads it via KVC) + `proc_pid_rusage` | `ICoreWebView2Environment8::GetProcessInfos` (+ extended info mapping frames) | no per-view pid API; read `/proc/<pid>/smaps` of children (Epiphany `ephy-smaps.c`) |
| Crash signal | `webViewWebContentProcessDidTerminate` | `ProcessFailed` | `web-process-terminated` (reason: crashed / exceeded memory limit / by API) |
| WebExtensions | `WKWebExtensionController` macOS 15.4+ (DDG ships it) | `AddBrowserExtension` on profile; wry `with_browser_extensions_enabled`, `with_extensions_path` | none native; Epiphany implements a WebExtension subset itself |
| Built-in password autosave / autofill | no | `IsPasswordAutosaveEnabled`, `IsGeneralAutofillEnabled`; wry `with_general_autofill_enabled` | no |

---

## 3. DuckDuckGo browser for macOS

### 3.1 License, engine, layout

- License: Apache-2.0 (code). Repo [duckduckgo/apple-browsers](https://github.com/duckduckgo/apple-browsers) holds `macOS/`, `iOS/` and `SharedPackages/` (BrowserServicesKit, SecureStorage, AutomationServer, AIChat, DataBrokerProtectionCore, WebExtensions, UserScript, ...).
- Engine: WKWebView, plus a few private WebKit SPI calls guarded by availability unit tests ([WKWebViewPrivateMethodsAvailabilityTests.swift](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/UnitTests/Tab/WKWebViewPrivateMethodsAvailabilityTests.swift)).
- JS lives in separate Apache-2.0 repos pulled as packages: [content-scope-scripts](https://github.com/duckduckgo/content-scope-scripts) (privacy, page context, tab suspension, Duck Player, broker protection; has `apple`, `windows`, `android`, `extension-mv3` entry points), [duckduckgo-autofill](https://github.com/duckduckgo/duckduckgo-autofill) (has `AppleDeviceInterface`, `WindowsInterface`, `AndroidInterface`), [TrackerRadarKit](https://github.com/duckduckgo/TrackerRadarKit), [sync_crypto](https://github.com/duckduckgo/sync_crypto); [autoconsent](https://github.com/duckduckgo/autoconsent) is MPL-2.0.
- Data: [tracker-blocklists](https://github.com/duckduckgo/tracker-blocklists) and [tracker-radar](https://github.com/duckduckgo/tracker-radar) are CC BY-NC-SA 4.0 (not reusable for us). [privacy-configuration](https://github.com/duckduckgo/privacy-configuration) is Apache-2.0 (logos excluded).

### 3.2 Notable features (exhaustive list from the source tree)

Tabs and windows: pinned tabs shared across windows ([PinnedTabsManager.swift](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/PinnedTabs/Model/PinnedTabsManager.swift)), vertical tab sidebar ([TabBar/TabSidebar/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/TabBar/TabSidebar)), tab drag and drop, tab crash indicator and recovery, tab snapshots, tab suspension on memory pressure, lazy tab loading on restore, recently closed tabs and windows, session restore with prompt after unclean exit ([StateRestoration/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/StateRestoration)), hovered-link tooltip, find in page, popup handling with blocked-popup popover, new-window policy decisions, autoplay policy per site, web notifications, downloads manager with resume data, PDF detection, print.

Privacy: tracker blocking via WKContentRuleList (Tracker Radar), Click-to-Load for social embeds, surrogates, HTTPS upgrade via Bloom filter ("Smarter Encryption", [SmarterEncryption/](https://github.com/duckduckgo/apple-browsers/tree/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/SmarterEncryption)), cookie-popup management (autoconsent), GPC, fingerprinting protections (content-scope-scripts), referrer trimming, ad-click attribution exemptions, privacy dashboard and stats, malicious site protection, YouTube ad blocking ([AdBlocking/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/AdBlocking)), unprotected domains, broken-site reporting.

Fire: Fire button (burn all, burn a domain, burn selected history visits), Fire Windows (burner windows with in-memory store), Fireproof sites, burn on exit, AI chat history clearing.

Identity: password manager (logins, identities, credit cards, notes), save/update prompts, password generation, passkey handling, Bitwarden integration, password manager extension detection, Email Protection (`@duck.com` aliases), device authentication lock, passwords status-bar menu.

Data portability: import from Chrome/Chromium family (bookmarks, history, favicons, top sites, extensions, logins with Keychain "Safe Storage" key prompt), Firefox (bookmarks, history, logins via key4.db/ASN.1), Safari (bookmarks, history, favicons, zipped export archive), HTML bookmarks, CSV logins; export bookmarks HTML and logins CSV ([DataImport/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/DataImport), [DataExport/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/DataExport)).

Sync and Backup: end-to-end encrypted sync of bookmarks, favorites, credentials, credit cards, identities, settings; QR/recovery code pairing; sync audit log ([Sync/](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/Sync)).

Media: Duck Player (YouTube via `youtube-nocookie.com/embed` rendered in a `duck://player/<id>` page), PiP awareness.

AI and automation: Duck.ai chat in a sidebar, page-context extraction, browser tools callable by the AI (open/switch/close tabs, read tab content, find/highlight in page, search history/bookmarks/downloads, bookmark/pin tab, load skill), local models (llama and Apple Foundation Models engines), WebDriver-style automation server, Data Broker Protection (background web automation that scans and opts out of people-search sites).

Other: WKWebExtension support with Chrome Web Store install flow and native messaging hosts (macOS 15.4+), VPN, subscription pages, remote messaging, new tab page with privacy stats, app health (memory/startup/hang reporting).

### 3.3 How the notable features are implemented

**Tab model and lazy restore.** Non-selected restored tabs are [`UnloadedTab`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Model/UnloadedTab.swift) ("Lightweight data-only representation of a tab that has not yet been materialized"): `content`, `title`, `favicon`, `lastSelectedAt`, `interactionStateData` (the WKWebView back/forward blob), `tabSnapshotIdentifier`, plus pass-through state for extensions. `materialize()` builds a real `Tab` only on selection. [`AnyTab`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Model/AnyTab.swift) is the `.loaded`/`.unloaded` enum the tab collection stores. [`TabLazyLoader`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabLazyLoader/TabLazyLoader.swift) waits for the current tab to finish loading, then preloads recently selected tabs with hard caps: `maxNumberOfLazyLoadedTabs = 20`, `maxNumberOfLazyLoadedAdjacentTabs = 10`, `maxNumberOfConcurrentlyLoadedTabs = 3`, and switches to "adjacent first" when more than 20 URL tabs are open.

**Tab suspension (sleeping).** Three pieces:
1. [`TabSuspensionService`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/ViewModel/TabSuspensionService.swift) listens to `.memoryPressureCritical` (posted by [`MemoryPressureReporter`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AppHealth/MemoryPressureReporter.swift) from `DispatchSource.makeMemoryPressureSource(eventMask: .critical)`), walks every non-burner window, and suspends tabs whose `lastSelectedAt` is older than `tabInactivityPeriod` (default 10 minutes, overridable by remote config). It sums the web-process memory of each suspended tab (pid from the private `webProcessIdentifier`) and reports reclaimed MB.
2. [`TabSuspensionExtension.canBeSuspended`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabExtensions/TabSuspensionExtension.swift) is the eligibility checklist: feature on, URL content only, http/https only, not Duck.ai, domain not excepted in remote config, not pinned, no active AI chat in the tab, not loading, not playing audio (muted counts as playing, deliberately), mic and camera idle, no PiP, not a PDF, and the page has not reported "cannot suspend". It also tracks `lastSuspensionState` (same URL/path/host/domain after resume) to measure how often a resume lands back on the same page.
3. The page side: content-scope-scripts [`tab-suspension.js`](https://github.com/duckduckgo/content-scope-scripts/blob/main/injected/src/features/tab-suspension.js) sends `canBeSuspended: false` on a user `focusin` into an INPUT/TEXTAREA/SELECT/IFRAME/contentEditable while the document is visible; native receives it via [`TabSuspensionUserScript`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/ViewModel/TabSuspensionUserScript.swift). The flag resets on `didCommit` and `navigationDidFinish`.
`TabCollectionViewModel.suspendTab(at:)` ([TabCollectionViewModel.swift](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/TabBar/ViewModel/TabCollectionViewModel.swift)) refuses the selected tab and burner tabs, then replaces the loaded tab with `.unloaded(loadedTab.makeSuspendedTab())`, releasing the WKWebView. Resume happens on selection by materializing. [`TabSnapshotExtension`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/TabExtensions/TabSnapshotExtension.swift) renders and persists a snapshot image per tab so suspended or unloaded tabs still show a preview.

**Isolated stores (Fire Windows).** [`BurnerMode`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Model/BurnerMode.swift) is `.regular` or `.burner(websiteDataStore: .nonPersistent())`: each Fire Window gets its own in-memory store shared by its tabs and popups. [`FireWindowSession`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/MainWindow/FireWindowSession.swift) tracks the lifetime of the windows that share the store, and [`WKWebsiteDataStore+FireWindowSession`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/MainWindow/WKWebsiteDataStore+FireWindowSession.swift) attaches the session to the store with an associated object so downloads can resolve it before a window exists. This is the same shape we need for Spaces, but persistent (`forIdentifier:`).

**Fire button.** [`Fire.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Fire/Model/Fire.swift) orchestrates: close tabs, burn history, favicons, permissions, downloads, recently closed, then website data via [`WebsiteDataStore.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Services/WebsiteDataStore.swift): remove all "safely removable" types with `removeData(ofTypes:modifiedSince: .distantPast)`, then local storage and IndexedDB only for non-fireproof records, then iterate `WKHTTPCookieStore.allCookies()` and delete cookies not matching a fireproof domain. [`FireproofDomains`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Fireproofing/Model/FireproofDomains.swift) stores the allowlist.

**Content blocking.** [`ContentBlockerRulesManager`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/ContentBlocking/ContentBlockerRulesManager.swift) builds rules from the Tracker Data Set with TrackerRadarKit, compiles into `WKContentRuleListStore`, and on launch first tries `lookupCachedRulesLists()`, then a `LastCompiledRulesStore` of identifiers from the previous run, before compiling from scratch. Stale lists are removed by diffing `getAvailableContentRuleListIdentifiers` against current identifiers. Identifiers encode the TDS etag plus hashes of temp list, allowlist and unprotected sites. [`ContentBlockerRulesSourceManager`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/ContentBlocking/ContentBlockerRulesSourceManager.swift) records `brokenSources` when compilation fails and falls back to the embedded TDS. [`AutomationServer`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Automation/AutomationServer.swift) exposes `isContentBlockerReady` so test drivers wait for rules.

**User scripts and messaging.** [`UserScripts.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/UserScripts/UserScripts.swift) registers about 30 scripts per tab; content-scope-scripts is injected twice (`contentScopeUserScript` in the page world and `contentScopeUserScriptIsolated` in an isolated world) with an explicit allowlist of features allowed in the non-isolated world. Messaging goes through [`UserScriptMessaging`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/UserScript/Sources/UserScript/UserScriptMessaging.swift): a broker dispatches `featureName` + `method` to `Subfeature` handlers with a `messageOriginPolicy`.

**Autofill and vault.** [`AutofillUserScript`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/BrowserServicesKit/Autofill/AutofillUserScript.swift) bridges duckduckgo-autofill to the vault; an overlay variant renders the credential picker in a separate WKWebView popover (`ContentOverlayPopover`). Storage is [`SecureStorage`](https://github.com/duckduckgo/apple-browsers/tree/main/SharedPackages/SecureStorage/Sources/SecureStorage): GRDB with SQLCipher (`usePassphrase` in [SecureStorageDatabaseProvider.swift](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/SecureStorage/Sources/SecureStorage/SecureStorageDatabaseProvider.swift)), an L1 key and an encrypted L2 key in the Keychain ([SecureStorageKeyStoreProvider.swift](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/SecureStorage/Sources/SecureStorage/SecureStorageKeyStoreProvider.swift)), AES-GCM field encryption and PBKDF2 for password-derived keys ([SecureStorageCryptoProvider.swift](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/SecureStorage/Sources/SecureStorage/SecureStorageCryptoProvider.swift)).

**Duck Player.** [`DuckURLSchemeHandler`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Tab/Navigation/DuckURLSchemeHandler.swift) serves internal pages on `duck://` (player, history, new tab, favicons, settings pages); [`DuckPlayerURLExtension`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/DuckPlayer/DuckPlayerURLExtension.swift) maps `duck://player/<id>` to `https://www.youtube-nocookie.com/embed/<id>`, and [`YoutubeOverlayUserScript`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/YoutubePlayer/YoutubeOverlayUserScript.swift) offers the switch on youtube.com. Pattern to copy: internal UI as HTML served from a custom scheme handler.

**WebExtensions.** [`WebExtensionManager+macOS.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/WebExtensions/WebExtensionManager+macOS.swift) is `@available(macOS 15.4, *)` and uses `WKWebExtensionController`; [`Tab+WKWebExtensionTab.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/WebExtensions/Tab+WKWebExtensionTab.swift) and [`MainWindowController+WKWebExtensionWindow.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/WebExtensions/MainWindowController+WKWebExtensionWindow.swift) adapt the browser's tab and window model; native messaging is in [`NativeMessaging/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/WebExtensions/NativeMessaging).

### 3.4 Performance and memory techniques

- Data-only unloaded tabs, lazy loader caps (20/10/3), selected tab first.
- Suspension on critical memory pressure with eligibility rules and page veto.
- Persisted snapshots so the tab strip and sidebar never need a live webview.
- Rule lists compiled once and looked up by identifier on launch; last-compiled identifiers persisted; stale lists deleted.
- [`MemoryUsageMonitor`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AppHealth/MemoryUsageMonitor.swift) samples `task_info(TASK_VM_INFO).phys_footprint` every 3 s (the number Activity Monitor shows), plus startup profiling and hang watchdog in [`AppHealth/`](https://github.com/duckduckgo/apple-browsers/tree/main/macOS/DuckDuckGo/AppHealth).
- Burner tabs are never suspended (suspension would lose their in-memory state).

### 3.5 Sync and backup

E2E encrypted, server-hosted by DuckDuckGo: [`DDGSync`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/DDGSync/DDGSync.swift) with libsodium-based [`Crypter`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/BrowserServicesKit/Sources/DDGSync/internal/Crypter.swift) (`seal`/`unseal`, via the `sync_crypto` C library), a sync queue, per-type adapters (`SyncBookmarksAdapter`, `SyncCredentialsAdapter`, `SyncCreditCardsAdapter`, `SyncIdentitiesAdapter`, `SyncSettingsAdapter`), QR or recovery-code pairing, metadata DB. There is no file-based or iCloud backup; "backup" means a second device or the recovery code. Export exists (bookmarks HTML, logins CSV).

### 3.6 Agent and automation hooks

- **Automation server** ([`AutomationServerCore.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AutomationServer/Sources/AutomationServer/AutomationServerCore.swift), [`BrowserAutomationProvider.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AutomationServer/Sources/AutomationServer/BrowserAutomationProvider.swift), macOS adapter [`AutomationServer.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Automation/AutomationServer.swift)): `NWListener` bound to `::1` (dual-stack loopback), default port 8788 or `automationPort` user default, per-connection actor queue with 1 MB request cap and strict `Content-Length` parsing. Routes: `/navigate`, `/execute` (runs `callAsyncJavaScript(script, arguments:, in: nil, contentWorld: .page)`), `/getUrl`, `/getWindowHandles`, `/getWindowHandle`, `/switchToWindow`, `/newWindow`, `/closeWindow`, `/screenshot` (`WKSnapshotConfiguration` with optional rect, PNG), `/contentBlockerReady`, `/clearWebsiteData`, `/shutdown`. Gated to debug/review builds and has no authentication ([LaunchOptionsHandler.swift](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/Automation/LaunchOptionsHandler.swift)). A Python driver lives at [macOS/scripts/crossbench/ddg-automation.py](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/scripts/crossbench/ddg-automation.py).
- **AI browser tools** ([SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/](https://github.com/duckduckgo/apple-browsers/tree/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools)): [`BrowserToolCatalog`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/BrowserToolCatalog.swift) keeps registration order stable ("so it stays stable across launches"), gates tools by remote config, reports disabled tools as `unavailable`. Tools: `ListOpenTabs`, `OpenTab`, `SwitchToTab`, `CloseTabs`, `ReadTabContent`, `FindInPage`, `HighlightInPage`, `SearchHistory`, `SearchBookmarks`, `SearchDownloads`, `BookmarkTab`, `PinTab`, `LoadUserSkill`. [`BrowserToolPermissions`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/BrowserToolPermissions.swift) has per-tool `ask`/`allow`/`deny` over a default mode (`ask` for reading a tab, `auto` for loading a skill). [`BrowserToolOutputLimits`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/BrowserToolOutputLimits.swift) clips by Unicode scalar (title 256, url 1280, content 3000, snippet 100, query 1000) and redacts URLs. [`ReadTabContentBrowserTool`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/ReadTabContentBrowserTool.swift) refuses burner contexts, returns `truncated` and `fullContentLength`, rejects non-HTML documents. [`BrowserToolPageAccess.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AIChat/BrowserTools/BrowserToolPageAccess.swift) scopes every tool to the owner window and excludes non-http(s) tabs ("a file URL names a local path that can include the user's name"). [`LoadUserSkillBrowserTool`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/AIChat/Sources/AIChat/Shared/BrowserTools/LoadUserSkillBrowserTool.swift): `skills/list` sends only metadata; the body is loaded through the tool when needed. Site-level grants in [`BrowserToolSitePermissions.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/macOS/DuckDuckGo/AIChat/BrowserTools/BrowserToolSitePermissions.swift).
- **Background web automation (Data Broker Protection)**: [`WebViewHandler.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/DataBrokerProtectionCore/Sources/DataBrokerProtectionCore/CCF/WebViewHandler.swift) creates a 1024x1024 WKWebView on a `.nonPersistent()` store, optionally inside a debug `NSWindow`, injects cookies through `httpCookieStore.setCookie`, executes steps, can `takeSnaphost` and `saveHTML` for diagnostics. [`BrokerJobExecutionConfig.swift`](https://github.com/duckduckgo/apple-browsers/blob/main/SharedPackages/DataBrokerProtectionCore/Sources/DataBrokerProtectionCore/Operations/QueueManaging/BrokerJobExecutionConfig.swift) bounds concurrency (2 jobs on different brokers), spaces jobs on the same broker by 2 s, and sets scan/opt-out/CSS-action timeouts (3 to 10 min, 60 s per action). The actions are a JSON DSL executed by content-scope-scripts [`broker-protection/actions/`](https://github.com/duckduckgo/content-scope-scripts/tree/main/injected/src/features/broker-protection/actions): `navigate`, `extract`, `click`, `fill-form`, `expectation`, `condition`, `scroll`, `captcha-callback`, `user-assist`, `execute-script`.

### 3.7 Adopt / avoid

| Item | Priority | Feasibility on system webviews |
|---|---|---|
| `UnloadedTab`-style data-only tabs + materialize on select | P0 | All. Pure Rust model; store wry-independent state |
| Lazy restore budget (20/10/3, selected first, wait for its load) | P0 | All |
| Suspension checklist + page veto script + 10 min inactivity + memory-pressure trigger + "suspend after N minutes" timer (DDG only triggers on pressure; we add a timer for Arc-like sleeping) | P0 | All. macOS mic/camera via `microphoneCaptureState`/`cameraCaptureState`, audio via private `_isPlayingAudio` or JS `HTMLMediaElement` probe; WebView2 `IsDocumentPlayingAudio`; WebKitGTK `is-playing-audio` property |
| Persisted tab snapshots for sidebar previews, peek and sleeping tabs | P0 | All (screenshot APIs in section 2) |
| Fire-style "clear this Space" and per-domain burn honoring a fireproof list | P1 | All. WebView2 `Profile.ClearBrowsingDataAsync`; WebKitGTK `webkit_website_data_manager_clear/remove` |
| Rule list caching by identifier + version, stale cleanup, fallback to bundled list on compile failure | P0 | mac + Linux |
| Isolated-world injection with an allowlist of page-world features | P0 | mac + Linux; Windows has one world |
| Subfeature message broker (`featureName` + `method` + origin policy) | P0 | All (implement over wry IPC or native handlers) |
| AutomationServer shape (WebDriver-lite over loopback) | P0 | All. Add a random bearer token written to a 0600 file, and per-Space scoping |
| BrowserTools catalog conventions (stable order, permission modes, clipping, redaction, private exclusion, window scoping, skills by metadata) | P0 | All |
| Headless job runner with timeouts and bounded concurrency | P0 | All. On macOS keep hidden webviews in an offscreen window and set `inactiveSchedulingPolicy = .none` so timers are not throttled |
| Action DSL (broker-protection style) | P1 | All |
| duckduckgo-autofill as the form detection and fill layer (Apache-2.0, has a Windows interface) | P1 | All |
| SecureStorage design (SQLCipher + keychain L1/L2) | P0 | All; on Windows wrap keys with DPAPI, on Linux libsecret |
| Data import readers (Chromium keychain key, Firefox key4.db) | P1 | All; Windows Chromium uses DPAPI-protected `Local State` key instead |
| Private SPI availability unit tests | P0 | macOS (and any private WebView2/WebKitGTK knobs) |
| WKWebExtension support | P2 | macOS 15.4+ only; WebView2 has its own; Linux none |

Avoid: DDG tracker blocklists and Tracker Radar data (CC BY-NC-SA 4.0); unauthenticated automation port; burner-style in-memory stores for agent tabs that must reuse the user's sessions (agents should run in the Space's persistent store, optionally a cloned ephemeral copy for risky tasks).

---

## 4. GNOME Web (Epiphany)

### 4.1 License, engine

GPL-3.0-or-later ([header in every file](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-filters-manager.c)). WebKitGTK 6.0 / GTK4 / libadwaita. We can study, not copy.

### 4.2 Notable features

Tabs via `AdwTabView`/`AdwTabOverview` ([src/ephy-tab-view.c](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/ephy-tab-view.c)) with pinned tabs; session restore with optional delayed loading; crash recovery and "unresponsive page" dialog; web apps (site-specific browsers installed as desktop apps, each with its own profile and process, plus "additional URLs" allowed to stay in-app); reader mode (Readability); adblock via WebKit content filters; cookie-banner blocking (bundled Hush list, MIT); Intelligent Tracking Prevention toggle and privacy report; Firefox Sync (bookmarks, history, passwords, open tabs); synced tabs dialog; password manager on libsecret with password generation; form autofill (addresses/cards) ([lib/autofill/](https://gitlab.gnome.org/GNOME/epiphany/-/tree/main/lib/autofill)); bookmarks with tags, import/export (HTML, Firefox, Chrome); passwords import/export; history service on SQLite with hosts/urls/visits tables; overview (most visited with thumbnails from a snapshot service); search engines with OpenSearch autodiscovery; GNOME Shell search provider; web-app provider D-Bus service for GNOME Software; WebExtensions (MV2 subset: alarms, browserAction, commands, cookies, downloads, menus, notifications, pageAction, runtime, storage, tabs, windows); permissions manager; client certificates; downloads; view-source handler with highlight.js; mouse gestures; incognito mode, private instance, kiosk mode, automation mode (WebDriver), lockdown settings, `about:memory` from smaps, profile migrator.

### 4.3 How notable features are implemented

**Content filters.** [`ephy-filters-manager.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-filters-manager.c): a `WebKitUserContentFilterStore` in the profile dir; each filter has a sidecar `.filterinfo` file (source URI, checksum, last update). Lists are re-downloaded every 24 h, or every 28 days on metered connections (`ADBLOCK_FILTER_UPDATE_FREQUENCY_METERED`). Compiled filters are loaded with `webkit_user_content_filter_store_load`, saved with `_save`, removed with `_remove`, and applied per view by `webkit_user_content_manager_remove_all_filters` + `add_filter`. Cookie-banner blocking is a bundled resource `/org/gnome/epiphany/hush.json` (from [third-party/hush](https://gitlab.gnome.org/GNOME/epiphany/-/tree/main/third-party/hush), MIT, [oblador/hush](https://github.com/oblador/hush)) loaded through the same path. Default lists in the gschema are uBlock-derived WebKit JSON from [bnema/ublock-webkit-filters](https://github.com/bnema/ublock-webkit-filters) (GPL-3.0, split at 150k rules into parts). The same JSON format works in WKContentRuleListStore, so one compiler output serves macOS and Linux.

**Session restore.** [`ephy-session.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/ephy-session.c) stores each tab's `WebKitWebViewSessionState` (`webkit_web_view_session_state_serialize`) in XML, marks crashed tabs (`crashed="true"`), saves on a 1 s idle timeout, and on restore calls `ephy_embed_set_delayed_load_request(embed, request, state)` when `restore-session-delaying-loads` is on, so background tabs load only when shown. It refuses to overwrite a good session after a crash-on-startup.

**Crash and hang handling.** [`ephy-web-view.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-web-view.c) maps `WEBKIT_WEB_PROCESS_CRASHED`, `WEBKIT_WEB_PROCESS_EXCEEDED_MEMORY_LIMIT` and `WEBKIT_WEB_PROCESS_TERMINATED_BY_API` to error pages, and on `is-web-process-responsive == FALSE` shows a dialog whose "stop" calls `webkit_web_view_terminate_web_process`, re-checking every 5 s.

**Profiles, web apps and isolation.** [`ephy-embed-shell.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-embed-shell.c) creates one `WebKitNetworkSession` per process: `webkit_network_session_new(profile_dir, cache_dir)` or `_new_ephemeral()` for incognito/automation, and sets ITP. It sandboxes the web process with `webkit_web_context_add_path_to_sandbox` for profile/cache/config dirs. [`ephy-web-app-utils.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/lib/ephy-web-app-utils.c): every web app has its own profile dir and GApplication id; desktop file and icon are installed through the xdg-desktop-portal DynamicLauncher (`xdp_portal_dynamic_launcher_install/uninstall`), so it works in Flatpak.

**Reader mode.** [`ephy-web-view.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-web-view.c) evaluates `Readability-readerable.js` in a dedicated script world (`EPHY_READER_SCRIPT_WORLD_NAME`) after load to decide if reader is available; [`ephy-reader-handler.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-reader-handler.c) serves `ephy-reader:<url>` via `webkit_uri_scheme_request_finish`, running `Readability.js` in the same isolated world and sanitizing output (the code comments on the XSS risk of Readability output).

**Passwords and autofill.** Form focus and submit are detected in a WebKit web-process extension ([embed/web-process-extension/](https://gitlab.gnome.org/GNOME/epiphany/-/tree/main/embed/web-process-extension), `ephy.js`, `ephy_autofill.js`) and sent to the UI process as script messages (`web_process_extension_password_manager_save_received_cb` and friends in `ephy-embed-shell.c`). Storage is libsecret with schema `org.epiphany.FormPassword` keyed by origin, target origin, username/password field names ([ephy-password-manager.c](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/lib/sync/ephy-password-manager.c)).

**WebExtensions without engine support.** [`ephy-web-extension-manager.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/webextension/ephy-web-extension-manager.c) runs background pages as `WebKitWebView`s with `web-extension-mode = MANIFESTV2` and `webkit_web_view_set_cors_allowlist(host_permissions)`; APIs are implemented in C per namespace, for example [`api/tabs.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/webextension/api/tabs.c) implements `executeScript`, `sendMessage`, `create`, `query`, `insertCSS`, `remove`, `removeCSS`, `get`, `getZoom`, `setZoom`, `update`, `reload`.

**Automation.** [`ephy-main.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/ephy-main.c) `--automation-mode` starts a private instance; [`ephy-embed-shell.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/embed/ephy-embed-shell.c) calls `webkit_web_context_set_automation_allowed(TRUE)` and uses `webkit_web_context_get_network_session_for_automation`; [`ephy-shell.c`](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/src/ephy-shell.c) handles `automation-started` and the session's `create-web-view` signal to hand WebDriver a new browser tab. With `WebKitWebDriver`, Selenium/WebDriver clients can drive it.

### 4.4 Performance and memory

Delayed loads for restored tabs; one web process per view with WebKitGTK process model; memory-limit termination reason surfaced; `about:memory` built by walking `/proc/<pid>/smaps` (Rss, Pss) of children ([lib/ephy-smaps.c](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/lib/ephy-smaps.c)); filter updates throttled on metered networks; snapshot service for thumbnails ([lib/ephy-snapshot-service.c](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/lib/ephy-snapshot-service.c)).

### 4.5 Sync and backup

Firefox Sync client written in C ([lib/sync/](https://gitlab.gnome.org/GNOME/epiphany/-/tree/main/lib/sync)): Firefox Accounts OAuth tokens, token server, Sync 1.5 storage with a request queue and retry, crypto in [ephy-sync-crypto.c](https://gitlab.gnome.org/GNOME/epiphany/-/blob/main/lib/sync/ephy-sync-crypto.c), synchronizable managers for bookmarks, history, passwords and open tabs, and extension storage. No file backup.

### 4.6 Agent hooks

WebDriver automation mode; D-Bus services (search provider, web-app provider); WebExtension `tabs.executeScript`. No agent-specific API.

### 4.7 Adopt / avoid

| Item | Priority | Feasibility |
|---|---|---|
| Filter sidecar metadata (source, checksum, last update) + 24 h refresh, 28 days on metered | P0 | All (metered: macOS `NWPath.isExpensive`, Windows `NetworkCostType`, Linux NetworkManager metered) |
| Bundled Hush (MIT) as cookie-banner baseline | P1 | mac + Linux declarative; Windows needs request blocking or CSS injection |
| Delayed-load restore, crash markers in session file, don't clobber session after startup crash | P0 | All |
| Unresponsive-process dialog with terminate | P0 | All (WebView2 `ProcessFailed` with `RenderProcessUnresponsive`) |
| Reader mode in an isolated world, served from a custom scheme | P1 | All |
| Web apps as separate processes with their own profile (our "Space as app" or "pop out site") | P2 | All; Linux via portal DynamicLauncher, macOS via helper app bundle, Windows via shortcut with args |
| `--automation-mode` that exposes WebKitGTK's native WebDriver on Linux, and the same flag spawning CDP on Windows | P1 | Linux native, Windows native, macOS needs our own server |
| `--profile DIR` and private instance flags for agent sandboxes | P0 | All |
| Firefox Sync compatibility | P2 | All (prefer Mozilla's Rust crates, section 6) |

Avoid: copying any code (GPL-3.0); web-process extensions as the mechanism for page logic (WebKitGTK only); GPL-3.0 converted filter lists bundled in our binary (download at runtime or generate our own from EasyList/uBO sources with adblock-rust).

---

## 5. Surf (suckless)

### 5.1 License, engine

MIT/X Consortium ([LICENSE](https://git.suckless.org/surf/file/LICENSE.html)). WebKitGTK (webkit2gtk), GTK3. Two C files: [surf.c](https://git.suckless.org/surf/file/surf.c.html) (about 2,100 lines) and [webext-surf.c](https://git.suckless.org/surf/file/webext-surf.c.html), configured at compile time via [config.def.h](https://git.suckless.org/surf/file/config.def.h.html).

### 5.2 Notable features

One window per process, no built-in tabs (run inside `tabbed` via XEmbed `-e xid`); URL bar and find are `dmenu` prompts; IPC through X11 window properties `_SURF_URI`, `_SURF_GO`, `_SURF_FIND`; per-URI parameter overrides by regex (`uriparams`, for example disable JavaScript on a domain); site-specific stylesheets (`styles[]`); per-site certificate pinning (`certs[]`); user script `~/.surf/script.js`; text cookie file and cookie policies; ephemeral mode; toggles for JavaScript, images, WebGL (off by default), DNS prefetch (off), disk cache, caret browsing, spell check, site quirks, smooth scrolling, dark mode, kiosk, fullscreen, strict TLS, inspector, geolocation/mic/webcam (off), media requires user gesture (on), PDF.js viewer; downloads and link plumbing via shell commands (`DOWNLOAD`, `PLUMB` macros); keyboard scrolling via a web-process extension over a `socketpair`.

### 5.3 How notable features are implemented

- `newview()` in surf.c builds a `WebKitSettings` from the parameter table, then either `webkit_web_context_new_ephemeral()` or `webkit_web_context_new_with_website_data_manager(webkit_website_data_manager_new(...base dirs...))`, sets cache model, cookie persistent storage and accept policy, preferred and spell languages. That is the minimal recipe for an isolated profile on webkit2gtk 4.1 (what wry uses).
- `SETPROP` in config.def.h runs `xprop` to read a property, pipes it through `dmenu`, and writes it back; surf reacts to `PropertyNotify` and loads the URL. The browser is fully scriptable by any external process that can set an X property.
- Parameters carry a priority so a per-URI override wins over the global default until navigation leaves the pattern.

### 5.4 Performance and memory

Nothing beyond WebKitGTK itself: no history DB, no bookmarks, no extension host, no sync. WebGL and DNS prefetch off by default, `WEBKIT_CACHE_MODEL_DOCUMENT_VIEWER` when disk cache is off. It is the floor for "how small can a system-webview browser be", and the reference for which knobs cost memory.

### 5.5 Sync and backup

None; config is a header file, cookies a text file.

### 5.6 Agent hooks

External control through X properties and `-e` embedding; everything else is shell scripts. The idea that transfers: the browser is a small, addressable process that a script can drive with one-line commands.

### 5.7 Adopt / avoid

| Item | Priority | Feasibility |
|---|---|---|
| Per-site parameter overrides by pattern (JS off, images off, UA, zoom, autoplay, block level) as one generic "site settings" table consulted at navigation | P1 | All (most knobs exist on all three; WebGL toggle only on WebKitGTK and via private prefs on macOS) |
| Site-specific CSS/JS injection ("boosts") keyed by URL pattern | P1 | All (init scripts + `WKUserStyleSheet`-equivalents; on Windows inject `<style>` from script) |
| Every UI command reachable from an external one-liner (our `browser open --space work url`) | P0 | All |
| Conservative defaults: DNS prefetch off, WebGL policy per site, mic/cam/geolocation off until asked | P1 | All |

Avoid: X11-only IPC and compile-time configuration; one-process-per-window (multiplies baseline memory, the opposite of what we want with many tabs).

---

## 6. Firefox for iOS (and Focus iOS)

### 6.1 License, engine

MPL-2.0 ([mozilla-mobile/firefox-ios](https://github.com/mozilla-mobile/firefox-ios)), WKWebView. Firefox Focus/Klar now lives in the same repo under [`focus-ios/`](https://github.com/mozilla-mobile/firefox-ios/tree/main/focus-ios). Sync, logins, history, remote settings and suggest come from Mozilla's Rust [application-services](https://github.com/mozilla/application-services) (MPL-2.0, `components/logins/Cargo.toml` declares `license = "MPL-2.0"`; `rc_crypto` contains ISC-licensed code from ring), shipped to iOS via [rust-components-swift](https://github.com/mozilla/rust-components-swift) and visible as generated bindings in [MozillaRustComponents/.../Generated/](https://github.com/mozilla-mobile/firefox-ios/tree/main/MozillaRustComponents/Sources/MozillaRustComponentsWrapper/Generated) (`logins`, `places`, `sync15`, `syncmanager`, `tabs`, `fxa_client`, `autofill`, `remote_settings`, `suggest`, `search`, `push`, `relay`, `nimbus`, `merino`, `viaduct`).

### 6.2 Notable features

Tab tray with tab groups (colors, editor, picker, toolbar button), private tabs, synced/remote tabs, send tab, tab peek, recently closed, auto-close tabs after a day/week/month, session restore per tab, Enhanced Tracking Protection (standard/strict, Disconnect lists from Remote Settings, safelist per site, tracker stats), custom ad-blocker list via Remote Settings, reader mode (fonts, themes, sizes) and reading list cache, night mode (Dark Reader), no-image mode, find in page, page zoom, desktop/mobile UA switch, password manager (logins in application-services), password generator, Relay email masks, credit card and address autofill (ported Gecko FormAutofill), on-device translations (Bergamot WASM), page summarizer, web-compat reporter with screenshots, downloads with live activities, print, PDF/temporary documents, internal `internal://` scheme for home/error pages, popup throttling, app-launch policies, Firefox Accounts.

### 6.3 How notable features are implemented

**Engine abstraction.** [BrowserKit/Sources/WebEngine/](https://github.com/mozilla-mobile/firefox-ios/tree/main/BrowserKit/Sources/WebEngine) defines `Engine` (`createView`, `createSession`, `warmEngine`, `idleEngine`, `clearCaches`, `clearCookies`, `clearOfflineWebsiteData`) and [`EngineSession`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/WebEngine/EngineSession.swift) (`load`, `reload`, `goBack/Forward`, `goToHistory`, `getBackListItems`, `restore(state:)`, `close`, tracking-protection switches, zoom, find), with a WKWebView implementation in [`WKWebview/`](https://github.com/mozilla-mobile/firefox-ios/tree/main/BrowserKit/Sources/WebEngine/WKWebview) and a [`SampleBrowser`](https://github.com/mozilla-mobile/firefox-ios/tree/main/SampleBrowser) consumer. [`WKSessionLifecycleManager`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/WebEngine/WKWebview/WKSessionLifecycleManager.swift) deactivates a session by ending editing, removing accessibility labels and `removeFromSuperview()`. Policy deciders are a chain ([`WKPolicyDeciderFactory`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/WebEngine/WKWebview/Policy/WKPolicyDeciderFactory.swift): app launch, data scheme, HTTP scheme, local request). This is the closest prior art to the engine trait we need over three webviews.

**Tab lifecycle and persistence.** [`Tab.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/TabManagement/Tab.swift): `createWebview(with restoreSessionData:configuration:)` creates the WKWebView lazily and `restore(_:interactionState:)` assigns `webView.interactionState`; `close()` does explicit cleanup "because deinit may be delayed by retain cycles". [`TabManagerImplementation.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/TabManagement/TabManagerImplementation.swift) saves `webView.interactionState` through [`TabSessionStore`](https://github.com/mozilla-mobile/firefox-ios/blob/main/BrowserKit/Sources/TabDataStore/TabSessionStore.swift), which writes one file per tab (`tab-<uuid>`) with `.atomicWrite` and garbage-collects files of closed tabs (`deleteUnusedTabSessionData(keeping:)`); tab metadata, windows and groups are separate Codable files in [TabDataStore/](https://github.com/mozilla-mobile/firefox-ios/tree/main/BrowserKit/Sources/TabDataStore) (`TabData`, `WindowData`, `TabGroupData`). Auto-close: tabs whose `lastExecutedTime` is before the cutoff (one day, one week, one month) are removed without flushing per tab, then persisted once. Private tabs use a separate configuration ([TabConfigurationProvider.swift](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/TabManagement/TabConfigurationProvider.swift)) whose store is reset only when no window has private tabs left (`hasNoPrivateTabsAcrossWindows`).

**Content blocking.** [`ContentBlocker.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/ContentBlocker/ContentBlocker.swift): Disconnect category lists (advertising, analytics, social, cryptomining, fingerprinting, plus cookie-blocking variants) delivered by Remote Settings; "basic" vs "strict" sets; each list's SHA-256 is stored so lists only recompile when changed; on startup `lookUpContentRuleList(forIdentifier:)` is tried first; the per-site safelist is appended to every list JSON as a final rule ([ContentBlocker+Safelist.swift](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/ContentBlocker/ContentBlocker+Safelist.swift)):
```json
{"action": {"type": "ignore-previous-rules"}, "trigger": {"url-filter": ".*", "if-domain": ["*example.com"]}}
```
The list generator ([ContentBlockingGenerator/](https://github.com/mozilla-mobile/firefox-ios/tree/main/BrowserKit/Sources/ContentBlockingGenerator)) turns the Disconnect entity list into rules with `"load-type":["third-party"]` and `unless-domain` set to the entity's own domains, so a company's trackers are not blocked on its own sites. [`TrackingProtectionStats.js`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/UserContent/UserScripts/AllFrames/AtDocumentStart/TrackingProtectionStats.js) observes resource loads in-page to count blocked trackers (WKWebView gives no block callback).

**User scripts layout.** Scripts are organized by injection target in the filesystem: [`UserScripts/AllFrames/AtDocumentStart`](https://github.com/mozilla-mobile/firefox-ios/tree/main/firefox-ios/Client/Frontend/UserContent/UserScripts/AllFrames/AtDocumentStart) (ContextMenu, DownloadHelper, LoginsHelper, NoImageMode, TrackingProtectionStats), `AllFrames/AtDocumentEnd`, `MainFrame/AtDocumentStart` (ReaderMode, Summarizer, TranslationsEntrypoint, JSON-LD, language sample), `MainFrame/AtDocumentEnd` (Metadata, ErrorPage), plus feature folders for night mode, autofill and a proxy-leak guard. `__firefox__.js` provides a frozen helper namespace for scripts.

**Logins.** [`LoginsHelper.js`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/UserContent/UserScripts/AllFrames/AtDocumentStart/LoginsHelper.js) (port of Gecko's LoginManager content code) finds password fields, captures submit, posts `{type: "submit"|"request"|field focus}` to `loginsManagerMessageHandler`, fills with `setUserInput` that dispatches `input`/`change`; [`LoginsHelper.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/TabContentsScripts/LoginsHelper.swift) uses `message.frameInfo.securityOrigin` and `isMainFrame` to decide, prompts to save/update, and fills through `evaluateJavascriptInDefaultContentWorld`. Storage is the Rust `logins` component (encrypted DB, key in Keychain).

**Form autofill and password generation.** [`Assets/CC_Script/`](https://github.com/mozilla-mobile/firefox-ios/tree/main/firefox-ios/Client/Assets/CC_Script) vendors Gecko's desktop modules: `FormAutofillHeuristics.sys.mjs`, `FieldScanner.sys.mjs`, `HeuristicsRegExp.sys.mjs`, `CreditCardRuleset.sys.mjs`, `fathom.mjs`, `NewPasswordModel.sys.mjs`, `LoginFormFactory.sys.mjs`, `PasswordGenerator.sys.mjs`, `PasswordRulesParser.sys.mjs`, address/phone parsers, with iOS overrides (`*.ios.mjs`, `Overrides.ios.js`) and a `CC_Python_Update.py` sync script. This is the most battle-tested open-source form classifier that runs on any webview.

**Reader mode.** [`ReaderMode.js`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/UserContent/UserScripts/MainFrame/AtDocumentStart/ReaderMode.js) imports `isProbablyReaderable` and `Readability` from `@mozilla/readability` (Apache-2.0), posts `ReaderModeStateChange` and `ReaderContentParsed`. [`ReaderModeSchemeHandler`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/Reader/SchemeHandler/ReaderModeSchemeHandler.swift) is a `WKURLSchemeHandler` with a tiny router; private tabs use `MemoryReaderModeCache`, normal tabs `DiskReaderModeCache`.

**Page-to-text for AI.** [`Summarizer.js`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/UserContent/UserScripts/MainFrame/AtDocumentStart/Summarizer.js): serialize the document, sanitize with DOMPurify (`WHOLE_DOCUMENT`), parse into a detached document, run Readability, take `textContent`, collapse whitespace; detect recipe JSON-LD and gated content first.

**Translations.** [`TranslationsEngine.swift`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/Translations/Engine/TranslationsEngine.swift) owns one hidden WKWebView with a custom scheme handler that loads the Bergamot WASM engine (`translations-engine.worker.js`, `bergamot-translator.js`); page webviews talk to it through a `Bridge` with handler names `left` (page) and `right` (engine) and a `window.receive` function. A hidden webview as a shared compute process is a reusable trick for any WASM workload (local models, OCR, diffing).

**Night mode.** [`DarkReader.js`](https://github.com/mozilla-mobile/firefox-ios/tree/main/firefox-ios/Client/Frontend/UserContent/UserScripts/AllFrames/NightModeAtDocumentStart) (Dark Reader, MIT) injected at document start in all frames.

### 6.4 Performance and memory

Lazy webview creation; one session file per tab with atomic writes and GC; screenshots loaded lazily for the tab tray (`restoreScreenshot(for:)`); content rule lists recompiled only on hash change; private reader cache in memory; `warmEngine`/`idleEngine` hooks in the engine abstraction.

### 6.5 Sync and backup

Firefox Accounts + Sync 1.5 through application-services `sync15`/`syncmanager`: bookmarks/history (`places`), logins, credit cards/addresses (`autofill`), open tabs (`tabs`), send tab (`push`). E2E encrypted with keys derived from the account (kB). No file backup.

### 6.6 Agent hooks

None exposed. Useful internals: `Summarizer.js` extraction, the `EngineSession` command surface, the JS form heuristics.

### 6.7 Adopt / avoid

| Item | Priority | Feasibility |
|---|---|---|
| `Engine`/`EngineSession` trait with three backends (our Rust `WebEngine` trait over wry + native handles) | P0 | All |
| One session-state file per tab, atomic write, GC of orphans | P0 | All (WKWebView `interactionState`, WebKitGTK serialized session state, WebView2 our own history JSON) |
| Auto-close/auto-archive by `lastExecutedTime` with day/week/month presets; Arc semantics: archive instead of delete, pinned exempt | P0 | All |
| Safelist via appended `ignore-previous-rules` + `if-domain`; entity-aware `unless-domain` | P0 | mac + Linux; Windows checks the same tables in the request callback |
| Hash-gated recompilation | P0 | mac + Linux |
| Script folders by frame/time, one manifest | P0 | All. Windows cannot restrict to main frame natively: guard with `if (window.top !== window) return` |
| Vendor Gecko FormAutofill/Fathom/PasswordGenerator modules (MPL-2.0 file-level, keep headers, publish modifications to those files) | P0 | All |
| Readability + DOMPurify extraction for reader mode and the agent `read_page` tool | P0 | All |
| application-services crates (`logins`, `places`, `sync15`, `tabs`, `autofill`) as Rust dependencies if we want Firefox Sync | P2 | All, but they pull NSS via `rc_crypto`; heavy build |
| Hidden-webview compute engine (Bergamot translations) | P2 | All |
| Dark Reader for forced dark mode | P2 | All |

Avoid: Disconnect lists (CC BY-NC-SA 4.0 per [disconnectme/disconnect-tracking-protection LICENSE](https://github.com/disconnectme/disconnect-tracking-protection); Mozilla has its own arrangement); Redux-style state middleware everywhere (heavy for our needs); counting blocked trackers with page JS when we can count natively on Windows/Linux.

---

## 7. Brave for iOS

### 7.1 License, engine

MPL-2.0. Code now lives at [brave-core/ios/brave-ios](https://github.com/brave/brave-core/tree/master/ios/brave-ios) (Swift), on top of Chromium's `ios/web_view` ("CWV", see [Sources/Web/Chromium/](https://github.com/brave/brave-core/tree/master/ios/brave-ios/Sources/Web/Chromium)), which still renders with WKWebView. Ad blocking uses [brave/adblock-rust](https://github.com/brave/adblock-rust) (MPL-2.0).

### 7.2 Notable features

Shields per site (ad/tracker blocking standard vs aggressive, cosmetic filtering, scriptlets, fingerprint "farbling", HTTPS upgrade, cookie blocking, GPC, de-AMP, debouncing of tracking redirects, query-parameter filtering, YouTube quality and background play), custom filter lists by URL, custom scriptlets, filter list catalog with regional lists, privacy reports and shield stats; Shred (forget site data on close, with delay), clear data, manage website data; private tabs (optionally persistent); tab grid with search, tab groups, tab bar, synced tabs, recently closed; Playlist (save media for offline); reader mode; night mode; Brave Translate; Leo AI with page and PDF context; Brave Wallet (injected providers); Brave Sync (sync chain code, bookmarks, passwords, open tabs, send tab to self); password manager with privacy lock and AutoFill credential provider extension; Brave News, VPN, Talk.

### 7.3 How notable features are implemented

**Network-level blocking via compiled rule lists.** [`ContentBlockerManager.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/ContentBlockerManager.swift): filter lists are converted to WebKit content-blocker JSON with `AdblockEngine.contentBlockerRules(fromFilterSet:)` (adblock-rust's [`content_blocking.rs`](https://github.com/brave/adblock-rust/blob/master/src/content_blocking.rs), feature `content-blocking`), compiled per mode, identifiers `<type>-standard` and `<type>-aggressive`, and cached with versions (version string or date). `maxContentBlockerSize = 150_000` rules per list. "Standard" mode truncates to 149,999 and appends:
```json
{"action": {"type": "ignore-previous-rules"}, "trigger": {"url-filter": ".*", "load-type": ["first-party"]}}
```
so first-party ads are allowed; "aggressive" blocks them. A test path compiles slices to find broken rules and their line numbers. Bundled generic lists ship as JSON ([Lists/](https://github.com/brave/brave-core/tree/master/ios/brave-ios/Sources/Brave/WebFilters/ContentBlocker/Lists): block-ads, block-cookies, block-trackers, mixed-content-upgrade).

**Engine checks for what the rule list misses.** [`AdblockRustEngine.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/AdblockRustEngine.swift) `shouldBlock(requestURL:sourceURL:resourceType:isAggressive:)` computes third-party by base domain and skips first-party in standard mode. [`GroupedAdBlockEngine.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/WebFilters/AdBlock/GroupedAdBlockEngine.swift) wraps engines per group, `serialize()`s them to disk and reloads with `AdblockEngine(serializedData:)` for fast startup, and caches cosmetic models and generated user scripts per frame URL. [`RequestBlockingScript.js`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/UserContent/UserScripts/Scripts_Dynamic/Scripts/Paged/RequestBlockingScript.js) patches `fetch` and `XMLHttpRequest`, asks native via `postNativeMessage` (with `SECURITY_TOKEN`), caches answers per URL, and rejects blocked fetches with `TypeError('Load failed')`; [`RequestBlockingTabHelper.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/Helpers/RequestBlockingTabHelper.swift) answers using the per-site shield level.

**Cosmetic filtering and scriptlets.** [`CosmeticFilteringTabHelper.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/Helpers/CosmeticFilteringTabHelper.swift) and [`CosmeticFiltersScriptHandler.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/UserContent/UserScripts/Scripts_Dynamic/ScriptHandlers/Paged/CosmeticFiltersScriptHandler.swift): a page script collects class and id names (with a MutationObserver), sends them to native, adblock-rust returns hidden selectors (`selectorsForCosmeticRules`), and CSS is injected; this runs in a dedicated world [`WKContentWorld.cosmeticFiltersSandbox`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Shields/WKContentWorld+Sandbox.swift). Scriptlets come from the engine's resources ([`ScriptletsTabHelper.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/Helpers/ScriptletsTabHelper.swift)). [`UserScriptType.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/UserScripts/UserScriptType.swift) orders injection: farbling, domain scripts, site-state listener, cosmetic, GPC, then engine scripts; [`ScriptFactory.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/UserScripts/ScriptFactory.swift) caches built `WKUserScript`s.

**Farbling.** [`FarblingProtectionScript.js`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/UserContent/UserScripts/Scripts_Dynamic/Scripts/Paged/FarblingProtectionScript.js) multiplies audio analyser output by a per-eTLD+1, per-session fudge factor and similarly perturbs other APIs; [`FarblingProtectionHelper.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/UserScripts/FarblingProtectionHelper.swift) derives the seed.

**Shred / forget on close.** [`TabManager.swift`](https://github.com/brave/brave-core/blob/master/ios/brave-ios/Sources/Brave/Frontend/Browser/TabManager.swift): when the last tab of a site closes, a cancellable `Task` sleeps for a delay, deletes the closed tab's webview ("a closed tab's live WebView keeps writing Local Storage after it is deleted"), then `deleteDataRecords(forDomains:)` for the base domain and optionally all cache types. Pending shreds run at next startup if the app was killed. Tabs restore from `SessionTab.interactionState`; `createWebView()` runs for the selected tab only; `reset()` deletes all created webviews when configuration changes.

**Message security.** Scripts are wrapped in `window.__firefox__.execute(function($) { ... })` (inherited from Firefox iOS), where `$()` freezes functions so pages cannot monkey-patch them, and every native message carries a `securityToken` generated per launch.

### 7.4 Performance and memory

Serialized adblock engines, cached compiled rule lists per mode and version, cached user scripts and cosmetic models per frame, FIFO caches for stats, standard/aggressive variants precompiled so toggling shields does not recompile, only the selected tab owns a webview at restore.

### 7.5 Sync and backup

Brave Sync v2 (Chromium sync protocol on Brave servers) joined with a sync chain code (24 words or QR); bookmarks, passwords, open tabs, send tab to self ([Frontend/Sync/](https://github.com/brave/brave-core/tree/master/ios/brave-ios/Sources/Brave/Frontend/Sync)). No file backup.

### 7.6 Agent hooks

Leo reads page/PDF context ([AIChat/Context/](https://github.com/brave/brave-core/tree/master/ios/brave-ios/Sources/AIChat/Context)); no external automation API on iOS.

### 7.7 Adopt / avoid

| Item | Priority | Feasibility |
|---|---|---|
| `adblock-rust` as the single filter engine: `content-blocking` output for WKContentRuleListStore and WebKitGTK `UserContentFilterStore`; `Engine::check_network_request` in WebView2 `WebResourceRequested`; cosmetic selectors for all three | P0 | All. Rust crate, MPL-2.0 used as a dependency is compatible with MIT/Apache distribution |
| Standard vs aggressive precompiled variants with the first-party `ignore-previous-rules` trick | P0 | mac + Linux |
| 150k-rule split per list; slice compile to find bad rules | P0 | mac + Linux (WebKit limit) |
| Serialized engine cache on disk | P0 | All |
| Cosmetic filtering via class/id collection in an isolated world | P1 | mac + Linux isolated; Windows page world |
| fetch/XHR patch for blocking on platforms without native hooks | P2 | Only if needed; WebView2 has native request interception, WebKit has rule lists |
| Shred: delayed per-site forget on close, completed at next launch | P1 | All |
| Security token + frozen `$()` helpers in every injected script | P0 | All |
| Per-eTLD+1 farbling seeds | P2 | All (privacy feature, not core) |

Avoid: relying on Chromium `ios/web` (not available to us); Wallet/crypto injection; patching fetch/XHR as the primary blocker (adds latency to every request and is bypassable by workers and `<img>`).

---

## 8. Cross-cutting design for our browser (how to build each requested feature)

### 8.1 Spaces with isolated cookie stores (P0)

- Model: `Space { id: Uuid, name, color, icon, store: StoreId, pinned: Vec<TabId>, folders, today: Vec<TabId> }`.
- macOS: `with_data_store_identifier(space.id.as_bytes())` (needs macOS 14). Listing and deleting stores: `WebViewExtDarwin::fetch_data_store_identifiers` / `remove_data_store`. All webviews of a Space share the identifier, so agents in background tabs reuse the user's logins automatically.
- Windows: one `ICoreWebView2Environment` per app, one profile per Space (`with_profile_name(space.id)`), which isolates cookies, storage, cache and permissions while sharing the browser process (much cheaper than one user data folder per Space).
- Linux: one `WebContext::new(Some(spaces_dir/<id>))` per Space (separate `WebKitWebsiteDataManager`, as Surf `newview()` and Epiphany web apps do). Note wry's Linux backend is webkit2gtk 4.1, where the data manager hangs off `WebKitWebContext`; WebKitGTK 6.0's `WebKitNetworkSession` would be the GTK4 equivalent.
- "Clear Space" and per-domain burn: DDG `WebsiteDataStore` algorithm (remove safe types, then filter cookies against a keep list).

### 8.2 Sidebar, pinned/today tabs, folders, peek, split view, command bar

- Tabs as data (DDG `UnloadedTab`), webviews as a pool. Peek: a short-lived webview in the Space's store, shown over the current tab; promote to a tab by moving the webview, not reloading. Firefox's [`TabPeekState`](https://github.com/mozilla-mobile/firefox-ios/blob/main/firefox-ios/Client/Frontend/Browser/Tabs/State/TabPeekState.swift) uses snapshots for preview; we can do the same for hover previews in the sidebar from persisted snapshots (DDG `TabSnapshotExtension`).
- Split view: two child webviews in one window (wry `with_bounds` + `set_bounds`), each a full tab.
- Command bar: Surf's "every command reachable externally" plus a fuzzy index over tabs/history/bookmarks (Epiphany uses `dzl-fuzzy-mutable-index`, [lib/contrib/](https://gitlab.gnome.org/GNOME/epiphany/-/tree/main/lib/contrib); in Rust use `nucleo` or `fuzzy-matcher`).
- Internal UI pages (settings, history, new tab, reader) served from a custom scheme (DDG `duck://`, Firefox `internal://`), with wry `with_asynchronous_custom_protocol`.

### 8.3 Tab sleeping and auto-archive (P0)

- Sleep = DDG eligibility checklist + page veto script, triggered by both inactivity timer (Arc-like, default 15 to 30 min, per-Space setting) and OS memory pressure (macOS `DispatchSource` memory pressure, Windows `CreateMemoryResourceNotification`, Linux PSI `/proc/pressure/memory`).
- Mechanism per platform: macOS destroy webview after saving `interactionState` + snapshot (or `inactiveSchedulingPolicy = .suspend` for light sleep); Windows `TrySuspend` first (keeps state, frees CPU and some memory) and destroy for deep sleep with our own history list; Linux destroy and keep `WebKitWebViewSessionState`.
- Never sleep: pinned (configurable), audio/mic/camera/PiP, loading, focused form, agent-owned tabs with an active task.
- Auto-archive: Firefox's `lastExecutedTime` cutoff, but archive (keep record, searchable in command bar) rather than delete; Today tabs archive after 12 h/24 h/7 d; pinned exempt.
- Restore budget: DDG `TabLazyLoader` constants.

### 8.4 Content blocking (P0)

Pipeline: download EasyList/EasyPrivacy/uBO lists at runtime (do not bundle GPL-licensed derived JSON), build with adblock-rust, emit (a) content-blocker JSON split at 150k rules for macOS/Linux with Firefox-style safelist rule and Brave-style standard/aggressive variants, (b) a serialized `Engine` for WebView2 request checks and for cosmetic selectors on all platforms. Store a sidecar with source URL, checksum, version, last update (Epiphany), recompile only on change (Firefox), look up compiled lists by identifier at startup and delete stale ones (DDG). Bundle Hush (MIT) for cookie banners, optionally autoconsent (MPL-2.0) for consent clicking.

### 8.5 Agent-first: CLI, MCP, skills, background and parallel tabs

- Transport: a loopback server (DDG AutomationServer) plus a Unix socket / named pipe for the CLI. Require a bearer token stored in a 0600 file in the profile dir; refuse non-loopback binds. Everything the UI can do is a command (Surf), and the MCP server is a thin adapter over the same command set.
- Tool surface (from DDG BrowserTools, extended): `spaces.list`, `tabs.list/open/switch/close/pin/move`, `page.read` (Readability + DOMPurify text, Firefox `Summarizer.js`), `page.find/highlight`, `page.snapshot` (screenshot), `page.eval` (isolated world where available), `page.act` (DSL below), `history.search`, `bookmarks.search/add`, `downloads.search`, `vault.fill` (never returns secrets to the agent), `record.start/stop`, `skills.list/load`. Stable order, JSON Schema inputs, permission mode per tool (`auto`/`ask`) with user overrides and per-site grants, output clipping and URL redaction, private Spaces and internal pages excluded, every call scoped to a Space.
- Background tabs: offscreen webviews in the Space's persistent store, created through the same pool as UI tabs, never slept while a task runs, with per-task timeouts and a concurrency cap (DDG DBP: 2 per site, configurable global cap), and a "show me" toggle that reparents the webview into a window (wry `reparent`). On macOS set `inactiveSchedulingPolicy = .none` for agent tabs (wry `with_background_throttling(BackgroundThrottlingPolicy::Disabled)`) so hidden pages are not throttled.
- Actions: a declarative DSL modeled on DDG broker-protection actions (`navigate`, `click`, `fill`, `extract`, `expect`, `condition`, `scroll`, `wait`, `user_assist`) executed by an injected script; for sites that reject untrusted events, fall back to trusted input: WebView2 CDP `Input.*`, WebKitGTK automation session, macOS synthesized `NSEvent`s on the WKWebView.
- External drivers: expose CDP on Windows (`with_additional_browser_args("--remote-debugging-port=...")`) and WebDriver on Linux (Epiphany `--automation-mode` recipe) for Playwright/Selenium users; our own protocol is the only option on macOS.
- Skills: list metadata, load body on demand (DDG `LoadUserSkill`); store as files in the profile so users can edit them.

### 8.6 Forms, keychain vault, sign-in (P0)

- Detection: vendor Gecko `FormAutofillHeuristics`/`FieldScanner`/`fathom`/`NewPasswordModel`/`LoginFormFactory`/`PasswordGenerator` (MPL-2.0 files, kept separate, headers intact) or duckduckgo-autofill (Apache-2.0, already has Apple and Windows interfaces). Fill with the `setUserInput` pattern (set value, dispatch `input` and `change`), as Firefox `LoginsHelper.js` does.
- Decisions on native side using frame origin (`frameInfo.securityOrigin`, `isMainFrame`), never trusting page-supplied origin.
- Storage: DDG SecureStorage design in Rust: SQLCipher (`rusqlite` with `bundled-sqlcipher`), random L1 key in OS keychain (`keyring` crate: Keychain, Credential Manager, Secret Service), encrypted L2 key, AES-GCM fields. Agent sign-in uses `vault.fill(tab, login_id)` so the secret goes native to page and never through the model.
- WebView2's built-in password autosave should be off (it would store outside our vault): `IsPasswordAutosaveEnabled = false`.

### 8.7 Demo recording

DDG `/screenshot` uses `WKSnapshotConfiguration`; for video use ScreenCaptureKit on macOS (window capture of our own window or an offscreen layer), CDP `Page.startScreencast` on WebView2, and `webkit_web_view_get_snapshot` frames or PipeWire on Linux. Overlay cursor and click markers from the action log so recordings show what the agent did.

### 8.8 Backups with iCloud/cloud folders (P1)

None of the surveyed browsers do file backups; all rely on server sync. Our approach: SQLite online backup (`VACUUM INTO` or the backup API) of history/bookmarks/sessions plus vault export encrypted with a user key (age or XChaCha20-Poly1305) into a user-chosen folder (iCloud Drive, Dropbox, OneDrive), rotated snapshots, never the live DB in the synced folder. Per-tab session files (Firefox `TabSessionStore`) and DDG-style exports (bookmarks HTML, logins CSV) cover portability. Website data stores (cookies) are not portable across machines and should not be backed up by default.

### 8.9 Robustness (P0)

Crash auto-reload with indicator (DDG `TabCrashRecoveryExtension`), "exceeded memory limit" reason (Epiphany), unresponsive dialog with terminate, crash markers in the session file and no clobbering after a startup crash (Epiphany), atomic writes (Firefox), private-API availability tests (DDG).

---

## 9. License compatibility summary (for a MIT OR Apache-2.0 project)

| Source | License | Reuse verdict |
|---|---|---|
| DuckDuckGo apple-browsers code | Apache-2.0 | OK to port/copy with NOTICE and attribution; compatible with Apache-2.0, and with MIT distribution as long as Apache terms are kept for those files |
| content-scope-scripts, duckduckgo-autofill, TrackerRadarKit, sync_crypto, privacy-configuration (code/config) | Apache-2.0 | OK (logos excluded) |
| autoconsent | MPL-2.0 | OK as a separate JS file/dependency; modifications to its files must be published |
| DDG tracker-blocklists, tracker-radar | CC BY-NC-SA 4.0 | Not OK (non-commercial, share-alike) |
| Disconnect tracking protection list | CC BY-NC-SA 4.0 | Not OK |
| Firefox for iOS Swift/JS (including Gecko CC_Script modules) | MPL-2.0 | File-level reuse OK: keep the MPL header, keep those files separate, publish changes to them; our other files stay MIT/Apache |
| application-services crates | MPL-2.0 (+ ISC in rc_crypto) | OK as Cargo dependencies; NSS build dependency |
| @mozilla/readability | Apache-2.0 | OK |
| DOMPurify | MPL-2.0 or Apache-2.0 (dual) | OK |
| Fathom | MPL-2.0 | OK (file-level) |
| Bergamot translator | MPL-2.0 | OK (file-level/dependency) |
| Dark Reader | MIT | OK |
| Brave iOS Swift/JS | MPL-2.0 | File-level reuse OK |
| adblock-rust | MPL-2.0 | OK as Cargo dependency; modifications to its files published |
| brave/adblock-lists, adblock-resources (scriptlets) | MPL-2.0 | OK to download/ship as separate files |
| Hush cookie-banner list | MIT | OK |
| EasyList / EasyPrivacy | GPL-3.0 or CC BY-SA 3.0 (dual) | Download at runtime; do not compile into the binary |
| uBlock Origin lists, bnema/ublock-webkit-filters | GPL-3.0 | Download at runtime only; do not bundle |
| GNOME Web (Epiphany) | GPL-3.0-or-later | Study only, no code reuse |
| Surf | MIT | OK, small enough to just reimplement ideas |
| wry | Apache-2.0 OR MIT | Our base |

---

## 10. Things to avoid (consolidated)

1. Bundling CC BY-NC-SA lists (DuckDuckGo Tracker Radar/blocklists, Disconnect) or GPL-derived compiled JSON in the binary.
2. Copying Epiphany (GPL-3.0) code; WebKitGTK web-process extensions as a design pillar (no macOS/Windows equivalent).
3. Automation endpoints without auth or bound beyond loopback (DDG's server is debug-only for this reason).
4. Private WebKit SPI without availability tests and a public fallback (DDG pattern: unit tests that fail when a selector disappears).
5. Patching `fetch`/XHR as the main ad blocker (Brave uses it only as a supplement).
6. One process per window (Surf) or one user data folder per Space on Windows (use profiles).
7. Burner/ephemeral stores for agent tasks that are supposed to use the user's sessions.
8. Putting live SQLite databases inside iCloud/Dropbox folders.
9. Returning secrets or full unredacted URLs to agents; letting agents act on private tabs or internal pages.
10. Assuming back/forward state can be serialized on WebView2 (it cannot; keep our own history).

---

## Appendix A: other open-source browsers on system or embeddable WebKit

| Browser | License | Engine | Worth a look for |
|---|---|---|---|
| [Nyxt](https://github.com/atlas-engineer/nyxt) | BSD-3-Clause ([licenses/SOURCE-LICENSE](https://github.com/atlas-engineer/nyxt/blob/master/licenses/SOURCE-LICENSE)) | WebKitGTK (Electron port in progress) | Fully programmable browser (Common Lisp REPL), command-driven UI, "modes" per site, prompt buffer; closest in spirit to an agent-scriptable browser; code reuse OK |
| [Luakit](https://github.com/luakit/luakit) | GPL-3.0 | WebKitGTK | Lua-scriptable framework, per-site settings; study only |
| [vimb](https://github.com/fanglingsu/vimb) | GPL-3.0 | WebKitGTK | Keyboard-driven, tiny; study only |
| [qutebrowser](https://github.com/qutebrowser/qutebrowser) | GPL-3.0 | QtWebEngine (Chromium) | Command bar UX, userscripts with env-var IPC, adblock via adblock-rust Python bindings; study only |
| [Min](https://github.com/minbrowser/min) | Apache-2.0 | Electron | Minimal UI, tasks (like Spaces), reading list, ad blocking; code reuse OK but not a system webview |
| [Firefox Focus iOS](https://github.com/mozilla-mobile/firefox-ios/tree/main/focus-ios) | MPL-2.0 | WKWebView | Single-tab "erase" model, content-blocker-only architecture |

## Appendix B: source links used

- DuckDuckGo: https://github.com/duckduckgo/apple-browsers (files linked inline), https://github.com/duckduckgo/content-scope-scripts, https://github.com/duckduckgo/duckduckgo-autofill, https://github.com/duckduckgo/tracker-blocklists/blob/main/LICENSE
- Epiphany: https://gitlab.gnome.org/GNOME/epiphany (files linked inline), https://github.com/bnema/ublock-webkit-filters, https://github.com/oblador/hush
- Surf: https://git.suckless.org/surf/file/surf.c.html, https://git.suckless.org/surf/file/config.def.h.html
- Firefox iOS: https://github.com/mozilla-mobile/firefox-ios (files linked inline), https://github.com/mozilla/application-services, https://github.com/disconnectme/disconnect-tracking-protection
- Brave iOS: https://github.com/brave/brave-core/tree/master/ios/brave-ios (files linked inline), https://github.com/brave/adblock-rust/blob/master/src/content_blocking.rs
- wry: https://github.com/tauri-apps/wry/blob/dev/src/lib.rs, https://github.com/tauri-apps/wry/blob/dev/src/web_context.rs
