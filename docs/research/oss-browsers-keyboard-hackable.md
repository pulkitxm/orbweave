# Keyboard-driven and hackable open-source browsers: what to adopt

Survey of qutebrowser, Nyxt, Vieb, luakit, vimb and Tridactyl, read at the source level, with an eye to our browser: Rust, system webviews through wry (WKWebView, WebView2, WebKitGTK), Arc-like UI, and agent-first automation (CLI, MCP, skills).

Date: 2026-12-24. Every claim about a browser's implementation comes from a shallow clone of its default branch at the commit listed below. Links point at those commits, so line numbers stay valid.

| Project | Commit read | Date of commit |
|---|---|---|
| qutebrowser (v3.7.0) | [`a2a9c9d`](https://github.com/qutebrowser/qutebrowser/tree/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c) | 2026-11-02 |
| Nyxt (5.x) | [`5ca1d0f`](https://github.com/atlas-engineer/nyxt/tree/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc) | 2026-12-21 |
| Nyxt 3.12.0 (for features removed since) | [`3.12.0`](https://github.com/atlas-engineer/nyxt/tree/3.12.0) | tag |
| Vieb (12.12.1, Electron 45) | [`10c639a`](https://github.com/Jelmerro/Vieb/tree/10c639a0511d3ed3db515fc40174bb4d077cf487) | 2026-11-26 |
| luakit | [`f796017`](https://github.com/luakit/luakit/tree/f796017791d53cfafd368b6e893137b0868daa9a) | 2026-05-28 |
| vimb | [`a5917c9`](https://github.com/fanglingsu/vimb/tree/a5917c9cce2727a605935c891617891182f0e402) | 2026-12-22 |
| Tridactyl | [`cc7db8d`](https://github.com/tridactyl/tridactyl/tree/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4) | 2026-12-21 |
| wry 0.58.2 (our engine layer, for feasibility) | [`135609e`](https://github.com/tauri-apps/wry/tree/135609ef42eaa1a8b4a68805447625215b09231a) | main |

---

## 1. TL;DR

1. **Use one typed command registry for everything.** It should generate the command bar, the CLI, the MCP tool schemas, help and keybindings. Tridactyl builds its command metadata from typed doc comments, Nyxt's `define-command` does the same job, and so does qutebrowser's `@cmdutils.register` with argument parsing driven by function signatures. **P0.**
2. **Use one hint engine for humans and agents.** It runs as an injected script in every frame and does three things. It finds clickable elements with CSS selectors plus `addEventListener` tracking (Vieb, Tridactyl). It filters them for visibility with an `IntersectionObserver` (Vieb). It hands out stable element ids (qutebrowser's `serialize_elem`, Nyxt's `nyxt-identifier`). Humans see labels; agents get the same element list as refs. **P0.**
3. **Click like qutebrowser.** Use JS `click()` only when the page does not need a user gesture, `focus()` for editable fields, and a native, trusted mouse event at the element's centre otherwise. Synthetic DOM events are `isTrusted=false` and many sites ignore them, so agents need the native path. **P0.**
4. **Sleep tabs like Vieb.** Swap the live webview for a placeholder that keeps the URL, title, favicon and serialized navigation history. Add lazy restore (qutebrowser `session.lazy_restore`, Vieb `suspendonrestore`) and a per-tab idle timer with an ignore list (Vieb `suspendtimeout` and `suspendtimeoutignore`). **P0.**
5. **Make persistence crash-safe and friendly to cloud folders.** Autosave on a throttle (qutebrowser saves at most once a minute) and keep a recovery file whose presence signals a crash (qutebrowser `_autosave`, luakit `recovery_session`). Back up corrupt files on read (Nyxt `on-read-error 'backup`) and reload files that change on disk (Nyxt `on-external-modification 'reload`). **P0.**
6. **Map Spaces to Vieb containers and Tridactyl `autocontain`, plus Nyxt's web-context table.** That means one isolated data store per Space, URL rules that send a site to a Space, and throwaway temporary Spaces that are wiped at startup. **P0.**
7. **Copy Nyxt's command bar ideas:** several sources at once, multi-select ("marks"), a preview action on the highlighted suggestion (this is our Peek), and fuzzy search on tab switch. **P0/P1.**
8. **Build the automation surface on these models.** qutebrowser userscripts get context through env vars and send commands back over a FIFO. Tridactyl's `composite` pipes the output of one command into the next, and `tabopenwait` waits for load. Vieb's `--execute` runs a command in the running instance and prints the result. Nyxt now ships an MCP server. **P0**, but do it with authentication and request/response semantics. Several of these projects get that wrong (see section 9).
9. **Licenses.** qutebrowser, Vieb, luakit and vimb are GPL-3.0: read them, never copy code. Nyxt is BSD-3-Clause and Tridactyl is Apache-2.0, so their code can be reused with attribution.

---

## 2. License and engine matrix

| Browser | License (verified in repo) | Language | Engine | Code reuse in an MIT/Apache-2.0 project |
|---|---|---|---|---|
| qutebrowser | GPL-3.0-or-later ([LICENSE](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/LICENSE)) | Python, PyQt | QtWebEngine (Chromium); legacy QtWebKit | **No.** Ideas only, clean-room reimplementation. |
| Nyxt | BSD-3-Clause for source, CC BY-SA for assets ([licenses/SOURCE-LICENSE](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/licenses/SOURCE-LICENSE), [ASSET-LICENSE](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/licenses/ASSET-LICENSE)) | Common Lisp, Parenscript for in-page JS | **CEF (Chromium) is now the default** (`NYXT_RENDERER ?= cef` in [makefile](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/makefile#L14)); WebKitGTK through `nyxt/gtk` | **Yes**, with the BSD notice. Assets (icons, images) are CC BY-SA: do not reuse them. |
| Vieb | GPL-3.0-or-later ([package.json](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/package.json#L18)) | JavaScript, Electron 45 | Chromium (Electron `<webview>`) | **No.** Its dependencies, Ghostery adblocker (MPL-2.0), Readability (Apache-2.0) and Dark Reader (MIT), can be used directly. |
| luakit | GPL-3.0 ([COPYING.GPLv3](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/COPYING.GPLv3)) | C and Lua | WebKitGTK (WebKit2 API plus a web-process extension) | **No.** |
| vimb | GPL-3.0 ([LICENSE](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/LICENSE)) | C | WebKitGTK (6.0 API, `WebKitUserMessage` IPC) | **No.** |
| Tridactyl | Apache-2.0 ([LICENSE](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/LICENSE)); vendored qrcode is MIT | TypeScript (WebExtension) | Firefox (Gecko), WebExtension APIs only | **Yes**, keeping the license and NOTICE. Most code is tied to the WebExtension API, so the hint and DOM utilities are the useful parts. |

Related permissive sources worth knowing:
- **Vimium** (MIT) is where qutebrowser and Tridactyl got their "scattered" hint-label algorithm. Port from Vimium, or from the description in this report, rather than from qutebrowser.
- **adblock-rust** (Brave, MPL-2.0, Rust) is what qutebrowser uses through `python-adblock` ([braveadblock.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/components/braveadblock.py#L140)). For us it is a Cargo dependency, and MPL-2.0 file-level copyleft is fine as long as we do not modify its files. Its `content-blocking` feature converts filter lists into the Apple/WebKit content-blocker JSON that `WKContentRuleListStore` and WebKitGTK's `WebKitUserContentFilterStore` both accept.

---

## 3. qutebrowser

**License:** GPL-3.0-or-later. **Engine:** QtWebEngine (Chromium). **Config:** `config.py` (Python) plus `autoconfig.yml`. **Status:** mature and active (v3.7.0).

### 3.1 Notable features

- **Modal keyboard UI:** normal, insert, hint, command, caret, passthrough, prompt, register and yesno modes ([keyinput/](https://github.com/qutebrowser/qutebrowser/tree/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/keyinput)). Insert mode can switch on and off automatically when an editable element gains or loses focus (`input.insert_mode.auto_enter`, `auto_leave`).
- **Command line with completion** for commands, settings, URLs (history, bookmarks, quickmarks), tabs, sessions and help ([completion/models](https://github.com/qutebrowser/qutebrowser/tree/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/completion/models)). It has command history, readline editing (`rl-*`), `cmd-repeat`, `cmd-later` (run after a delay), `cmd-run-with-count`, `cmd-edit` (edit the command in `$EDITOR`) and `;;` chaining.
- **About 200 commands**, including `open`, `tab-*` (`tab-give` and `tab-take` move tabs between windows), `hint`, `spawn` (with `--userscript`), `jseval` (with `--world`, `--file`, `--quiet`), `click-element`, `fake-key`, `insert-text`, `screenshot`, `macro-record` and `macro-run`, `session-save`/`load`/`delete`, `download-*`, `navigate` (prev/next/up/increment), `undo`, `view-source`, `devtools`, `print`, `set`, `bind`, `config-cycle`, `config-source`, `config-write-py` and `adblock-update`. The full list is in [doc/help/commands.asciidoc](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/doc/help/commands.asciidoc).
- **Hints** with 16 targets: normal, current, tab, tab-fg, tab-bg, window, yank, yank-primary, run, fill, hover, download, userscript, spawn, delete and right-click ([hints.py `Target`](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/hints.py#L38)). There are hint groups (all, links, images, media, url, inputs) set by CSS selectors in [configdata.yml](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/config/configdata.yml#L1803). Labels can be letters, numbers or dictionary words. Other options: `--rapid` (stay in hint mode), `--first`, auto-follow on a unique match, and filtering by typed text in number mode.
- **Userscripts**: any executable gets context through `QUTE_*` env vars and sends commands back through `$QUTE_FIFO` ([doc/userscripts.asciidoc](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/doc/userscripts.asciidoc), [commands/userscripts.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/commands/userscripts.py)). It ships password-manager userscripts for pass, Bitwarden, 1Password, KeePassXC and LastPass, plus readability, mpv and others ([misc/userscripts](https://github.com/qutebrowser/qutebrowser/tree/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/misc/userscripts)).
- **Greasemonkey** scripts with `@run-at` start, end and idle, `@include`/`@match`/`@exclude`, `@require` and a custom `@qute-js-world`, plus GM_* APIs: getValue, setValue, xmlhttpRequest, addStyle, openInTab, setClipboard, registerMenuCommand, info and others ([greasemonkey.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/greasemonkey.py), [greasemonkey_wrapper.js](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/javascript/greasemonkey_wrapper.js)).
- **Per-URL settings**: 57 settings accept a URL pattern (`:set -u '*://example.com/*' content.javascript.enabled false`). Implemented as `ScopedValue` lists resolved by `get_for_url` ([configutils.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/config/configutils.py#L193)).
- **Sessions** as human-readable YAML. Each tab stores its full back/forward history with title, URL, original URL, last visit, zoom, scroll position, pinned state and active flag ([sessions.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/sessions.py#L173)).
- **Blocking**: Brave's adblock engine (Rust) plus a hosts-file blocker ([hostblock.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/components/hostblock.py)).
- **Other features**: quickmarks and bookmarks as plain-text files, marks (`set-mark`, `jump-mark`), caret/visual selection, an external editor for text fields (`edit-text`), private windows, built-in pdf.js, `qute://` internal pages, a keyhint popup that shows possible continuations of a partial key chord, and dark mode through Chromium flags.

### 3.2 How the notable parts are implemented

- **Hint label generation.** `_hint_scattered` works out the label length needed for N elements over an alphabet, gives the shortest labels to as many elements as fit, then `_shuffle_hints` spreads labels with the same first letter across the page ([hints.py L456-L567](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/hints.py#L456)). `_hint_linear` produces labels of one fixed length. `WordHinter` builds labels from words in the element's text, attributes and URL. This is a pure function and should be a pure Rust function in our code (port from Vimium, which is MIT).
- **Labels are native Qt widgets, not page DOM.** `HintLabel(QLabel)` is placed over the web view at the element's position ([hints.py L72](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/hints.py#L72)). The page cannot style, detect or block them, and CSP does not apply. The cost is repositioning on scroll and resize.
- **Element discovery and the element handle registry.** [webelem.js](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/javascript/webelem.js#L55) runs the selector query, recurses into same-origin iframes and open shadow roots (`find_shadow_roots`), filters with `is_visible` (bounding rect plus computed CSS), and `serialize_elem` stores each element in an array, returning its index as an id along with tag, rects, value and attributes. Python then refers to elements only by id. That id-based registry is the model for agent element refs.
- **Click strategy.** `AbstractWebElement.click` picks a path ([webelem.py L402](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/webelem.py#L402)). A link that does not need a user gesture gets JS `.click()`. An editable element gets JS `focus()` and insert mode. Everything else, and opening in a new tab or window, gets **native `QMouseEvent` move, press and release at the element's centre**, sent to the render widget with modifier keys standing for the target (Ctrl for a new tab, Ctrl+Shift for a background tab, and so on) ([webelem.py L331](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/webelem.py#L331)). Links that should open elsewhere are opened directly from the resolved href (`_click_href`). Keyboard input is faked the same way in `fake_key_press` ([browsertab.py L1249](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/browsertab.py#L1249)).
- **Single-instance IPC.** A `QLocalServer` (a Unix socket, or a named pipe on Windows) is named from an md5 of the user name and basedir, so each profile/basedir gets its own socket ([ipc.py L55](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/ipc.py#L55)). A message is one JSON line, `{args, target_arg, protocol_version, cwd}`, and is checked against `PROTOCOL_VERSION` ([ipc.py L301](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/ipc.py#L301)). Arguments starting with `:` run as commands, so `qutebrowser ':open -t example.com'` drives the running instance. **There is no response channel.** It is fire-and-forget.
- **Userscript runner.** It writes the page HTML and text to temp files (`QUTE_HTML`, `QUTE_TEXT`), creates a FIFO on POSIX (on Windows, a temp file read after the process exits), sets about 20 `QUTE_*` variables (`QUTE_URL`, `QUTE_TITLE`, `QUTE_SELECTED_TEXT`, `QUTE_MODE=hints|command`, `QUTE_COUNT`, `QUTE_TAB_INDEX` and others), and runs each line written to the FIFO as a qutebrowser command ([userscripts.py L222](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/commands/userscripts.py#L222)).
- **Completion filtering.** For lists, each space-separated term becomes a regex lookahead, `^(?=.*foo)(?=.*bar)`, so all terms must match in any order, and input is capped at 5000 characters to avoid a crash ([listcategory.py L41](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/completion/models/listcategory.py#L41)). For history it runs SQL `(url LIKE ? OR title LIKE ?) AND ...` per term against a **separate `CompletionHistory` table** (one row per URL, indexed on `last_atime`) and `ORDER BY last_atime DESC LIMIT n` ([histcategory.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/completion/models/histcategory.py#L78), [history.py L132](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/history.py#L132)).
- **Greasemonkey injection.** Metadata is parsed into `GreasemonkeyScript`, and each script is wrapped with GM_* shims and registered per run-at timing ([greasemonkey.py L356](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/browser/greasemonkey.py#L356)). Scripts can choose their JS world.

### 3.3 Performance and memory techniques

- `session.lazy_restore`: a restored tab loads only when it gets focus ([configdata.yml L128](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/config/configdata.yml#L128)). On restore, a tab is built from its saved history and the load is deferred.
- `qt.chromium.process_model` (process-per-site-instance, process-per-site, single-process) and `qt.chromium.low_end_device_mode` (auto below 1 GB free) ([configdata.yml L248-L295](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/config/configdata.yml#L248)). We can't set these on system webviews (see section 10).
- Autosave is throttled to once per 60 s (`throttle.Throttle(self._save_autosave, 60 * 1000)`, [sessions.py L143](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/sessions.py#L143)). Other saveables use a dirty flag plus an interval timer ([savemanager.py](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/savemanager.py#L109)).
- History completion uses a denormalized table and LIMIT queries, so the command bar stays fast with large histories.
- The adblock engine is serialized to a cache file and deserialized at startup, so filter lists are not parsed on every launch (`read_cache`, [braveadblock.py L242](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/components/braveadblock.py#L242)).

### 3.4 Sync and backup

There is no built-in sync. Everything is plain files (`config.py`, `autoconfig.yml`, `quickmarks`, `bookmarks/urls`, `sessions/*.yml`) plus SQLite for history, so users sync with dotfile repositories. The `_autosave` session file is deleted on clean shutdown, so finding it at startup means the last run crashed ([sessions.py L67-L81](https://github.com/qutebrowser/qutebrowser/blob/a2a9c9dd88e659107c70f2fa9a9968ea4a9e643c/qutebrowser/misc/sessions.py#L67)).

### 3.5 Agent and automation hooks

The IPC socket (commands in, no results out), userscripts (env vars plus FIFO), `jseval` (no return value to the caller), `click-element` (by id, css, position or focused element), `fake-key`, `insert-text`, `screenshot`, `macro-record`, and `cmd-later`. It is a good human scripting model but a weak agent model, because nothing comes back as structured results.

### 3.6 Adopt or avoid

| Item | Decision | Priority | Feasibility on system webviews |
|---|---|---|---|
| Hint label algorithm (scattered, linear, word) | ADOPT (port from Vimium, MIT) | P0 | Pure Rust, no engine dependency. |
| Element-id registry (`serialize_elem` idea) | ADOPT as agent element refs | P0 | Injected JS on all three engines. |
| Click strategy: JS click, focus, then native event | ADOPT | P0 | macOS: synthesize `NSEvent` mouse events and send them to the WKWebView. Windows: CDP `Input.dispatchMouseEvent` through `CallDevToolsProtocolMethod` (trusted). Linux: synthesize GDK events on the widget. See section 10. |
| Userscript env-var contract (`QUTE_*`) | ADOPT, but return results over our socket instead of a FIFO | P0 | No engine dependency. |
| Single-instance socket named by hash of user and profile, with `protocol_version` | ADOPT | P0 | Unix socket on macOS and Linux, named pipe on Windows. |
| Fire-and-forget IPC with no response | AVOID | n/a | Use JSON-RPC with ids and results. |
| Per-URL scoped settings | ADOPT (JS on/off, UA, zoom, autoplay, permissions, Space routing) | P1 | Varies (section 10): WKWebView can set JS per navigation through `WKWebpagePreferences`; WebView2 and WebKitGTK use per-webview settings applied before navigating. |
| Throttled autosave plus crash marker file | ADOPT | P0 | No engine dependency. |
| Lazy restore | ADOPT | P0 | No engine dependency: just don't create the webview until it is needed. |
| Separate denormalized completion table plus LIMIT | ADOPT (SQLite FTS5 is better for fuzzy search) | P0 | No engine dependency. |
| Greasemonkey compatibility layer | ADOPT later | P2 | WKUserScript only offers document start and end timing, so emulate `document-idle` with `requestIdleCallback`. GM_xmlhttpRequest needs our IPC to bypass CORS. |
| Hint labels as native overlay widgets | CONSIDER: only for hostile or strict-CSP pages, as a fallback | P2 | Possible with a transparent overlay webview or native layer, but it has to track scrolling. |
| Python config as code | AVOID (startup cost, security, needs an embedded interpreter) | n/a | Use declarative TOML/JSON plus external scripts. |

---

## 4. Nyxt

**License:** BSD-3-Clause (source). **Engine:** CEF (Chromium) by default, WebKitGTK optional ([nyxt.asd L282-L346](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/nyxt.asd#L282)). **Language:** Common Lisp, with in-page JS written in Parenscript. **Status:** active. Version 5.x removed many 3.x modes (history-tree, auto-rules, macro-edit, remembrance, watch and others), so 3.12.0 links are given where relevant.

### 4.1 Notable features

- **Buffers, not tabs.** Buffer classes form a hierarchy: `buffer`, `modable-buffer`, `input-buffer`, `document-buffer`, `context-buffer`, `network-buffer`, `web-buffer` and `nosave-buffer` (incognito) ([buffer.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/buffer.lisp#L26)). The prompt buffer, status buffer, message buffer and panels are buffers too, so the UI is HTML rendered by the same engine.
- **Prompt buffer (the command bar)** ([prompt-buffer.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/prompt-buffer.lisp), commands in [mode/prompt-buffer.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/prompt-buffer.lisp)):
  - **Several sources at once**, with an optional **composite source** that lists the top suggestions from each source together (`composite-source-p`, [prompt-buffer.lisp L41](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/prompt-buffer.lisp#L41)), and moving between sources (`next-source`, `previous-source`).
  - **Marks (multi-select)**: `toggle-mark-forwards`, `mark-all`, `unmark-all`, `toggle-mark-all`, so one command can run on many suggestions, for example opening ten bookmarks or closing five tabs.
  - **`actions-on-return`**: a list of actions per source, and `set-action-on-return` lets the user pick a different action for the current suggestion.
  - **`actions-on-current-suggestion`**: runs as the highlight moves, as a live preview. The buffer switcher uses it to preview the target buffer ([buffer.lisp L1145](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/buffer.lisp#L1145)).
  - Suggestions are tables of attributes, with a toggle for which attributes to show (`toggle-attributes-display`), plus `filter-preprocessor` and `filter-postprocessor` hooks, hidden input for passwords (`invisible-input-p`) and per-prompt history.
  - Fuzzy matching comes from the separate [prompter](https://github.com/atlas-engineer/prompter) library (BSD-3).
- **Hints** run through the prompt buffer: every hint becomes a suggestion you can fuzzy-filter by its text, not just by its label ([mode/hint.lisp `query-hints`](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/hint.lisp#L951)). Options include alphabet, selector, x-placement and showing the hint scope. Element types (`a`, `button`, `input`, `textarea`) each get their own suggestion attributes.
- **Modes** are per-buffer bundles of behaviour and keybindings. Modes in 5.x include annotate, autofill, authenticator (TOTP), blocker, bookmark, bookmarklets, buffer-listing, cruise-control (auto-scroll), document, download, emacs, expedition (step through a chosen list of URLs), file-manager, help, hint, history, input-edit, keyscheme, minimap, no-image, no-sound, outline, passthrough, password, process (re-run an action when a file or directory changes), reading-line, repeat (`repeat-every`, `repeat-times`), search-buffer (incremental search **across several buffers**), small-web (Gemini and Gopher), spell-check, style, terminal, user-script, vi and visual ([source/mode](https://github.com/atlas-engineer/nyxt/tree/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode)).
- **Keyschemes**: CUA, Emacs and vi bindings are interchangeable keyschemes, not hard-wired modes ([keyscheme.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/keyscheme.lisp)).
- **Auto-rules (3.x)**: URL predicates that turn modes on or off, with "remember the modes I set for this site" (`save-non-default-modes-for-future-visits`) ([auto-rules.lisp at 3.12.0](https://github.com/atlas-engineer/nyxt/blob/3.12.0/source/auto-rules.lisp#L58)). In 5.x the URL matchers remain (`match-host`, `match-domain`, `match-regex` in [urls.lisp L661](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/urls.lisp#L661)).
- **History tree (3.x)**: per-buffer branching history that survives across sessions ([mode/history-tree.lisp at 3.12.0](https://github.com/atlas-engineer/nyxt/blob/3.12.0/source/mode/history-tree.lisp), library [atlas-engineer/history-tree](https://github.com/atlas-engineer/history-tree), BSD-3). In 5.x it was replaced by a flat global history vector ([history.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/history.lisp)).
- **Password managers**: KeePassXC and pass back ends ([libraries/password-manager](https://github.com/atlas-engineer/nyxt/tree/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/libraries/password-manager)), with `copy-password`, `copy-username` and `save-new-password` ([mode/password.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/password.lisp)).
- **Authenticator**: a built-in TOTP generator (Base32 secrets, HMAC-SHA1, compatible with the Authenticator extension) with `copy-authenticator-code` and `paste-authenticator-code` ([mode/authenticator.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/authenticator.lisp)).
- **Autofill**: named snippets, static or computed by a function ([mode/autofill.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/autofill.lisp)).
- **Introspection**: `describe-*` commands, a built-in manual, and an inspector. The whole browser can be changed at runtime.
- **MCP server (new)**: `nyxt --mcp` or the `start-mcp-server` command ([mcp.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mcp.lisp), flags in [start.lisp L99](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/start.lisp#L99)).
- **Remote execution**: `nyxt --remote --eval '(...)'` sends Lisp to a running instance over a Unix socket, which only works if `remote-execution-p` is on ([start.lisp L107](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/start.lisp#L107)).

### 4.2 How the notable parts are implemented

- **The MCP server is hand-written.** It is HTTP (Streamable-HTTP style JSON-RPC) on `127.0.0.1` with a random port (`port 0`). The URL is written to `<socket>.mcp` next to the instance socket so launchers can find it without parsing logs ([mcp.lisp L46-L68](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mcp.lisp#L46)). An `Mcp-Session-Id` is handed out at initialize. Tool results are clipped to 100k characters (`mcp-clip`), bodies are capped at 8 MiB, and eval is serialized with a lock. The tools introspect the **Lisp image**: eval, compile-form, compile-file, load-file, macroexpand, describe-symbol, arglist, find-definition, apropos, completions, callees, class-info, methods, disassemble, trace/untrace, packages, threads, log and messages ([mcp.lisp L331-L614](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mcp.lisp#L331)). There are no browser-level tools such as "click" or "snapshot". The agent writes Lisp against Nyxt's API instead. In the server code we read we found **no bearer token and no Origin check**, only the loopback bind ([mcp.lisp L1140-L1161](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mcp.lisp#L1140)). Since eval is exposed, any local process, and perhaps a web page through a simple cross-origin request, could run arbitrary code. Treat that as a pattern to avoid.
- **Hints, in-page.** Labels are drawn inside a **shadow root** on a host element `#nyxt-hints`. `nyxt-hint-origin` measures where the shadow root's CSS origin sits, to handle quirks mode and safe-area insets. `nyxt-hint-layout` repositions badges on scroll, throttled to one `requestAnimationFrame` (`nyxt-hint-on-scroll`). Off-screen badges are queued and drawn in batches (`nyxt-hint-draw-pending limit`), and element details for the prompt are loaded lazily (`fetch-hint-details`). Styles are set through the CSSOM (`style.setProperty(..., "important")`), not through style attributes ([mode/hint.lisp L255-L480](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/mode/hint.lisp#L255)). Elements get a `nyxt-identifier` attribute, which works as a stable handle.
- **Isolation by web context.** The GTK renderer keeps a table from context name to `WebKitWebContext`. All `nosave-buffer`s share one ephemeral context, everything else uses "default" ([renderer/gtk.lisp L56-L76](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/renderer/gtk.lisp#L56)). That is the Spaces primitive.
- **Data files through [nfiles](https://github.com/atlas-engineer/nfiles) (BSD-3)** ([user-files.lisp](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/user-files.lisp#L15)):
  - Every file is a `gpg-file`: transparent GPG encryption when the path ends in `.gpg`.
  - `on-external-modification 'reload`: a file changed on disk (by sync, an editor or another instance) is reloaded.
  - `on-read-error 'backup` and `on-deserialization-error 'backup`: a corrupt file is moved aside, not lost and not fatal.
  - Profiles (`nyxt-profile`, plus a temp-directory profile) decide where every file lives. `nyxt-remote-file` can fetch content from a URL.
  - Data is stored as readable s-expressions (history entries are `(:url "..." :title "...")`).
- **Commands.** `define-command` and `define-command-global` create typed, documented commands that appear in the command prompt, can be bound to keys and can be described. Configuration is `define-configuration` on classes ([configuration.lisp L289](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/configuration.lisp#L289)).

### 4.3 Performance and memory techniques

Hints are drawn only in the viewport and in batches, with layout tied to rAF. Data files load lazily through nfiles. Incognito buffers share one ephemeral context. A recent-distinct-history cap (`recent-distinct-history-entries 512`) bounds the global history prompt ([buffer.lisp L1276](https://github.com/atlas-engineer/nyxt/blob/5ca1d0f400b23f17930cc785b23f1f35bcce6fbc/source/buffer.lisp#L1276)). Nyxt is not light overall (a Lisp image plus CEF), so copy the techniques, not the architecture.

### 4.4 Sync and backup

There is no cloud sync, but nfiles gives the right building blocks: reload on external change, backup on corruption, optional GPG encryption, and remote-URL-backed files.

### 4.5 Agent and automation hooks

The MCP server (Lisp eval and introspection), `--remote --eval`, the whole Lisp API (every command is a function), the process, repeat and expedition modes, and per-buffer modes.

### 4.6 Adopt or avoid

| Item | Decision | Priority | Feasibility |
|---|---|---|---|
| Multi-source command bar with a composite "top N from each source" view | ADOPT | P0 | Our UI, no engine dependency. |
| Marks (multi-select) and running one command on many items | ADOPT | P1 | Our UI. Useful for agents too ("close these 7 tabs"). |
| `actions-on-current-suggestion` preview, which becomes Peek | ADOPT | P1 | Preview by showing an existing webview or creating one lazily. Watch memory. |
| Per-suggestion choice of action (`set-action-on-return`) | ADOPT (Tab-key action menu) | P1 | Our UI. |
| Hints as fuzzy-searchable suggestions (filter by text, not just label) | ADOPT | P0 | Injected JS returns text, and the Rust or UI layer does the fuzzy matching (nucleo or skim crates). |
| Shadow-root hint host, CSSOM styling, rAF re-layout, batched drawing, viewport only | ADOPT | P0 | Works in all three engines. WKWebView and WebKitGTK support closed shadow roots and CSSOM. Check strict-CSP sites (section 10). |
| nfiles policies: reload on external change, backup on corruption, profiles | ADOPT | P0 | `notify` crate for file watching, atomic writes. |
| Optional encryption of data files | ADOPT the idea, using the OS keychain plus age or XChaCha20 rather than GPG | P2 | Use the `keyring` crate and the `age` crate. |
| Context table by name (Spaces) plus a shared ephemeral context for incognito | ADOPT | P0 | macOS 14+: `with_data_store_identifier` ([wry lib.rs L1648](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L1648)). Windows: a separate WebView2 user-data folder or profile per Space. Linux: a separate `WebContext` data directory per Space (`new_with_web_context`, [L931](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L931)). |
| Search across many tabs (`search-buffers`) | ADOPT as an agent and command-bar tool | P2 | Injected JS per tab; sleeping tabs need a stored text snapshot. |
| Expedition (step through a list of URLs) | ADOPT as "work through this list" for agents | P2 | No engine dependency. |
| Built-in TOTP authenticator | ADOPT inside the vault | P1 | `totp-rs` crate; secrets in the Keychain. |
| Keyschemes (CUA default, vi and Emacs optional) | ADOPT | P2 | Our keymap layer. |
| MCP that only exposes language eval | AVOID | n/a | Expose typed browser tools (section 8). |
| MCP with no auth and no Origin check | AVOID | n/a | Require a token, validate Origin, prefer a Unix socket or stdio bridge. |
| Writing the MCP endpoint next to the instance socket | ADOPT | P0 | Endpoint file for discovery (`<profile>/run/mcp.json`, mode 0600). |
| Branching history tree | CONSIDER | P2 | Our own data model. The engines only expose linear back/forward lists. |

---

## 5. Vieb

**License:** GPL-3.0-or-later. **Engine:** Electron 45, which means Chromium `<webview>` tags with `persist:` session partitions. **Config:** `viebrc` (Vim-like `set` and `map`). **Status:** very active.

### 5.1 Notable features

- Vim modes: normal, insert, command, search, **explore** (URL bar), **follow** (hints), **pointer** (a virtual keyboard-driven mouse cursor that can hover, drag and right-click; [pointer.js](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/pointer.js)) and visual.
- **Containers**: per-tab session partitions with colours and names (`containercolors`, `containernames`, `containernewtab`, `containersplitpage`, `containerstartuppage`, `containerkeeponreopen`, `containershowname`). Special values are `s:usecurrent`, `s:usematching` (pick the container from rules matching the URL), `s:external` and `temp<N>` (throwaway) ([settings.js L95-L103](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/settings.js#L95)).
- **Split layout**: `:split`, `:vsplit`, `:only`, `:close`, `:hide`, with `splitbelow` and `splitright`. Several pages are visible at once in a tiling layout ([pagelayout.js](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/pagelayout.js)).
- **Tab suspension**: `suspendbackgroundtab` (background tabs open suspended), `suspendonrestore` (all, regular or none), `suspendtimeout` (auto-sleep after idle) with `suspendtimeoutignore` (tab ranges that never sleep, such as pinned or audible tabs) ([settings.js L392-L396](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/settings.js#L392)).
- **Fine-grained permissions**: about 20 `permission*` settings (camera, microphone, clipboard read, display capture, notifications, HID, MIDI, persistent storage and others), each allow, block or ask, plus `permissionsallowed` and `permissionsasked` URL lists ([settings.js L257-L297](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/settings.js#L257)).
- **Erwic** ("Easily Run Websites In Containers"): a JSON file defines a fixed set of web apps with their own name, icon, data folder, containers, per-page scripts and permissions, as a replacement for Franz, Rambox or Slack desktop ([Erwic.md](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/Erwic.md)).
- **Macros** recorded to a `recordings` JSON file and replayed by register key ([actions.js L1662](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/actions.js#L1662)). Marks for scroll position, pointer position and URLs, which can be restored.
- Built-in adblocker ([Ghostery](https://github.com/ghostery/adblocker), MPL-2.0), Readability reader view, Dark Reader, markdown viewer, a file browser, `:screenshot` and `:screencopy`, `:hardcopy`/`:print`, `:runjsinpage`, `:makedefault` (become the default browser), `:mkviebrc` (export config), and vertical-tab themes (`verticaltabs.css`) ([app/colors](https://github.com/Jelmerro/Vieb/tree/10c639a0511d3ed3db515fc40174bb4d077cf487/app/colors)).
- Example configs that imitate other browsers and extensions (qutebrowser, Tridactyl, Vimium, Surfingkeys, Pentadactyl, Vivaldi, Chromium) ([app/examples](https://github.com/Jelmerro/Vieb/tree/10c639a0511d3ed3db515fc40174bb4d077cf487/app/examples)).
- **`--execute`**: runs a Vieb command in the running instance and prints the result ([index.js L116](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/index.js#L116)).

### 5.2 How the notable parts are implemented

- **Suspending a tab** ([tabs.js L169 `suspendTab`](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/tabs.js#L169)): skip visible tabs unless forced, close devtools, mark the tab `suspended`, clear crashed and media-playing state, then replace the `<webview>` with a plain `<div class="webview">`. The div copies the shared attributes, the `src`, and the **serialized navigation history** (`getRestoreConfig` into a `navigation-history` attribute). `unsuspendPage` ([L1160](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/tabs.js#L1160)) does the reverse. New background tabs start as placeholders with a title and favicon from history, so they cost almost nothing until they are shown ([tabs.js L1490](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/tabs.js#L1490)).
- **The idle timer**: each relayout starts a `setTimeout` for every non-visible tab and clears it when the tab becomes visible. When a timer fires, it checks `suspendtimeoutignore` ranges and either suspends the tab or re-arms itself ([pagelayout.js L149-L181](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/pagelayout.js#L149)).
- **Containers** are `webview.setAttribute("partition", "persist:" + name)` after the main process creates the session ([tabs.js L1190](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/renderer/tabs.js#L1190)). Temporary partitions (`temp*`) are deleted from disk at startup ([index.js L495](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/index.js#L495)).
- **Finding clickable elements** ([preload/follow.js](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/preload/follow.js)):
  - `getAllFollowLinks` ([L258](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/preload/follow.js#L258)) takes all elements, keeps those passing `el.checkVisibility({opacityProperty, visibilityProperty})`, then sorts them into url (`a`), click inputs (checkbox, radio, button, label), text inputs (`inputs-insert`), elements with mouse listeners, media and images (including CSS `background-image` read through `computedStyleMap`).
  - **Visibility is batched with one `IntersectionObserver`** ([L315](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/preload/follow.js#L315)). All candidates are observed, and the first callback delivers every intersection rect at once, which avoids N forced layouts. Results are sorted top to bottom, then left to right.
  - **JS-listener detection**: `trackEventListeners` ([L414](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/preload/follow.js#L414)) wraps `EventTarget.prototype.addEventListener` and `removeEventListener` in the **main world** and keeps per-element counts of click, mousedown and mouseup listeners. Elements with real JS handlers become hintable even without `onclick` attributes or ARIA roles. Caveat: the counts live in a strong `Map`, so detached elements stay in memory. Use a `WeakMap`, or bound the set as Tridactyl does.
- **`--execute`** ([index.js L888-L940](https://github.com/Jelmerro/Vieb/blob/10c639a0511d3ed3db515fc40174bb4d077cf487/app/index.js#L888)): uses Electron's `requestSingleInstanceLock(extraData)`, so the second instance hands `{command}` to the first and the first runs it. The output is the first instance's **notifications**, written to `appData/.tmp-execute-output` and separated by triple tabs. The caller **polls that file until `--execute-dur` (default 5 s) or `--execute-count` messages**. This is a clever hack, but racy, time-based and lossy.

### 5.3 Performance and memory techniques

Placeholder tabs (background and restored tabs stay unloaded), idle-timeout sleeping with exceptions, one `IntersectionObserver` per hint pass, temporary containers deleted at startup, and media tabs that can be exempted from sleeping.

### 5.4 Sync and backup

Plain JSON and text files in the datafolder (history, recordings, marks, viebrc). `:mkviebrc` exports the live configuration as a file. The datafolder can be relocated with `--datafolder`, which makes it easy to keep in a synced folder. There is no built-in sync.

### 5.5 Agent and automation hooks

`--execute` (commands in, notifications out), `:runjsinpage`, `:call` and `:command` (custom commands), macros, and `--erwic` JSON for reproducible app setups.

### 5.6 Adopt or avoid

| Item | Decision | Priority | Feasibility |
|---|---|---|---|
| Placeholder tab sleeping (keep URL, title, favicon, nav history; destroy the engine view) | ADOPT | P0 | **macOS 12+**: save `WKWebView.interactionState` before destroying the view and restore it into a new WKWebView, which restores back/forward history. **Linux**: `webkit_web_view_get_session_state` and `restore_session_state`. **Windows**: no public history-restore API. Either `TrySuspendAsync` (keeps the view, frees memory) plus `MemoryUsageTargetLevel=Low`, or destroy the view and restore only the current URL, keeping our own back list. |
| Lazy restore of background and restored tabs | ADOPT | P0 | No engine dependency. |
| Idle auto-sleep with ignore rules (pinned, audible, agent-owned, has unsaved form input) | ADOPT | P0 | Audio detection: injected JS that watches media elements. WebView2 has `IsDocumentPlayingAudio`. |
| Containers with colours, `s:usematching` rules, temporary containers wiped at startup | ADOPT (Spaces, plus temporary "agent sandboxes") | P0 | See the Nyxt row on data stores. Temporary data stores on macOS: create with a fresh UUID, delete with `remove_data_store` ([wry lib.rs L2550](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L2550)). |
| `IntersectionObserver` batch visibility, `checkVisibility()` | ADOPT | P0 | `checkVisibility` is in Safari 17.4+, so older macOS needs a fallback. Check the oldest macOS we support. |
| addEventListener wrapper to find JS-clickable elements | ADOPT with a WeakMap and a cap | P0 | Needs a **main-world** script at document start in all frames. wry: `with_initialization_script_for_main_only(js, false)` ([L1043](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L1043)). Windows always injects into subframes. |
| Fine-grained per-site permission settings | ADOPT | P1 | wry `with_permission_handler`. Platform coverage differs: WebView2 has a full PermissionRequested event; WKWebView has a media-capture delegate (macOS 12+); WebKitGTK has `permission-request`. |
| Split view as a tiling layout | ADOPT | P0 | Several child webviews per window (`build_as_child` plus `set_bounds`). |
| Pointer mode (virtual cursor) | ADOPT for accessibility and for agent hover/drag | P2 | Same native event path as clicks. |
| Erwic-style JSON-defined app windows | ADOPT as "web apps" (site, Space, icon, and the window it opens in) | P2 | No engine dependency. |
| Config export (`:mkviebrc`) | ADOPT: `browser config export` | P1 | No engine dependency. |
| `--execute` returning results through a polled notification file with a timeout | AVOID | n/a | Use socket request/response with correlation ids and streamed events. |

---

## 6. luakit

**License:** GPL-3.0. **Engine:** WebKitGTK. **Language:** C core, with the whole UI and behaviour in Lua. **Status:** maintained, with slow releases.

### 6.1 Notable features

- **The whole browser chrome is Lua.** Widgets (window, notebook, box, entry, label, webview, overlay, paned, stack) are Lua objects ([widgets/](https://github.com/luakit/luakit/tree/f796017791d53cfafd368b6e893137b0868daa9a/widgets)), and modules can be swapped out ([lib/](https://github.com/luakit/luakit/tree/f796017791d53cfafd368b6e893137b0868daa9a/lib)). For example, `vertical_tabs.lua` adds vertical tabs and `tabgroups.lua` adds tab groups.
- Modes and binds, command history, completion, readline, follow (hints), `follow_selected`, `go_input` (focus the first input), `go_next_prev` and `go_up` (rel=next and URL arithmetic), quickmarks, bookmarks (SQLite), history (SQLite), downloads, undo-close, tab history menu, tab order rules, sessions with crash recovery, noscript, adblock (ABP lists matched in the web process), styles (user CSS per domain), userscripts (Greasemonkey subset), formfiller, proxy, `domain_props` (per-domain settings), `luakit://` chrome pages (history, bookmarks, downloads, settings, log, help, introspector), PDF viewer, gopher, markdown, and view-source.
- **Formfiller DSL** ([formfiller.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/formfiller.lua)): `on "example.com" { form "profile1" { method="post", action="/login", input { name="username", value="..." }, input { name="password", ... }, submit=true, autofill=false } }`. Forms are matched by method, action, id and class. There are several profiles per site, `submit` can be a button index, inputs can be focused or selected, and values can be Lua functions (for example to call a password store).
- **domain_props**: settings that cascade from least to most specific domain (`all`, then `youtube.com`, then `m.youtube.com`) ([domain_props.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/domain_props.lua)).
- **Unique instance**: links opened from other programs go to the running instance ([unique_instance.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/unique_instance.lua), [clib/unique.c](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/clib/unique.c)). Profiles are chosen with `-p`.

### 6.2 How the notable parts are implemented

- **Two-process Lua.** The UI process runs `lib/*.lua`. A WebKit **web-process extension** ([extension/](https://github.com/luakit/luakit/tree/f796017791d53cfafd368b6e893137b0868daa9a/extension)) embeds a second Lua state that runs the `*_wm.lua` modules **next to the DOM**. The two sides talk over named `ipc_channel`s with `emit_signal` and `add_signal` ([common/ipc.c](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/common/ipc.c)). DOM work such as hint discovery, adblock matching or form filling happens in the web process with no round trip per element.
- **The follow web module** ([follow_wm.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/follow_wm.lua#L11)) has evaluators for click, focus, uri, desc, src and parent_href. Click resolves the topmost element at the hint's centre with `element_from_point`, then calls the DOM `click()`. One important detail: **WebKit refuses to open a new window for `<a target=_blank>` unless a real user gesture triggered it**, so luakit sends that case to the UI process (`click_a_target_blank`), which opens the tab itself. Our agents will hit the same popup-blocker rule and must handle it the same way.
- **Label and pattern makers can be swapped** (`select.label_maker`, `follow.pattern_maker`: match the label, match the label or text by regex, and so on), and Cyrillic alphabets are supported ([follow.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/follow.lua)).
- **The JS-to-Lua bridge for internal pages**: `luakit.register_function(pattern, name, fn)` exposes promise-returning Lua functions only to pages whose URL matches `pattern` ([chrome_wm.lua L20](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/chrome_wm.lua#L20)). This is the right security model for our internal pages: an IPC allow-list per origin.
- **Sessions** ([session.lua](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/session.lua#L25)): `session` and `recovery_session` files. On load, the session file is renamed to `recovery_session` in an idle callback, so if the browser crashes before the next save, the recovery file is restored instead.
- **WebKit context**: one `WebKitWebsiteDataManager`, `WEBKIT_PROCESS_MODEL_MULTIPLE_SECONDARY_PROCESSES` ([web_context.c L109](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/web_context.c#L109)), and an `is-ephemeral` webview for private tabs ([widgets/webview.c L1386](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/widgets/webview.c#L1386)).
- **History and bookmarks** in SQLite with `PRAGMA synchronous = OFF` and `secure_delete = 1` ([history.lua L34](https://github.com/luakit/luakit/blob/f796017791d53cfafd368b6e893137b0868daa9a/lib/history.lua#L34)).

### 6.3 Performance and memory

DOM logic lives in the web process (fewer IPC hops), the browser is written in C, and the shared web context and process model are WebKit defaults. `synchronous=OFF` makes writes fast, but a crash or power loss can corrupt the database.

### 6.4 Sync and backup

There is none beyond plain files, SQLite and the recovery session.

### 6.5 Agent and automation hooks

The full Lua API (in-process only), `luakit.spawn`, and unique-instance URL passing. There is no external command socket for arbitrary commands.

### 6.6 Adopt or avoid

| Item | Decision | Priority | Feasibility |
|---|---|---|---|
| Doing DOM work next to the page (batch in page, return one result) | ADOPT: each injected-JS call should do a whole operation and return compact JSON | P0 | wry `evaluate_script_with_callback` plus `window.ipc.postMessage`. Our system webviews have no general web-process extension point except on WebKitGTK. |
| Routing `target=_blank` and `window.open` through the host | ADOPT | P0 | wry `with_new_window_req_handler`. macOS needs `with_webview_configuration` so popups share the opener's configuration ([L1693](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L1693)). |
| A formfiller-like declarative profile per site (fields, submit button, multiple identities) | ADOPT as the vault's "login recipe" | P1 | Injected JS plus native typing for sites that reject `isTrusted=false` input. |
| Most-specific-domain-wins settings cascade | ADOPT | P1 | No engine dependency. |
| A JS bridge for internal pages allowed only for certain URL patterns | ADOPT | P0 | Check the frame origin in the IPC handler before dispatching. Serve internal pages from a custom protocol. |
| Session plus recovery file rotation | ADOPT | P0 | No engine dependency. |
| `PRAGMA synchronous=OFF` | AVOID. Use WAL with `synchronous=NORMAL`. | n/a | No engine dependency. |
| A UI built from scriptable widgets in an embedded language | AVOID for v1 | n/a | Too much surface area. Our extension point is commands, events and external processes. |

---

## 7. vimb

**License:** GPL-3.0. **Engine:** WebKitGTK 6. **Language:** C. **Status:** active, small and focused.

### 7.1 Notable features

- Vim-like ex commands: `open`, `tabopen`, `set`, `nmap`/`imap`/`cmap` and noremap variants, `normal`, `eval`, `hardcopy`, `save`, `source`, `register`, `shellcmd`, `bma`/`bmr` (bookmarks with tags), `cleardata`, and **the read-it-later queue `qpush`, `qpop`, `qunshift`, `qclear`** ([ex.c](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/ex.c)).
- **Autocmds**: `autocmd` and `augroup` on LoadStarting, LoadStarted, LoadCommitted, LoadFinished, DownloadStarted, DownloadFinished and DownloadFailed, with URL patterns ([autocmd.c L48](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/autocmd.c#L48)).
- `shellcmd` with the env vars `VIMB_URI`, `VIMB_TITLE`, `VIMB_PID`, `VIMB_SELECTION` and `VIMB_DOWNLOAD_PATH` ([main.c L1923](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/main.c#L1923), [ex.c L1386](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/ex.c#L1386)).
- Hint settings: `hint-keys`, `hint-keys-same-length`, `hint-follow-last`, `hint-match-element` (filter by element text), `hint-timeout` and `x-hint-command` ([setting.c L114-L196](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/setting.c#L114)).
- Search shortcuts, protocol handlers, `--cmd` (run ex commands before the first load), `--profile`, `--incognito` (user data read-only) and `--config` ([main.c L3409](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/main.c#L3409)).
- CSS-themable UI (`completion-css`, `input-css`, `status-css` and so on).

### 7.2 How the notable parts are implemented

- **Hints across cross-origin frames** ([scripts/hints.js L1-L10](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/scripts/hints.js#L1)): the script runs in **every frame inside an isolated script world**. The top frame coordinates. It builds its own hints, works out which parts of child frames are visible, and asks those frames to hint only their visible region (with offsets and a label budget). Frames of different origins cannot talk to each other, so messages go through a **bridge object the web-process extension exposes only in that isolated world** (`vimbBridge`). Pages can't read or forge those messages; all they ever see is an opaque binding token. Frames without the script never answer and time out to `null` (`bindFrames`, [L157](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/scripts/hints.js#L157)).
- **IPC to the web extension** uses the `WebKitUserMessage` API, replacing D-Bus in the GTK 6 port ([ext-proxy.c L28](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/ext-proxy.c#L28)).
- **Safe sharing of flat files between instances**: history, bookmarks, the queue and closed tabs are text files locked with `flock(LOCK_EX)` on every read or write ([file-storage.c L99](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/file-storage.c#L99), [util.c L205](https://github.com/fanglingsu/vimb/blob/a5917c9cce2727a605935c891617891182f0e402/src/util.c#L205)).

### 7.3 Performance and memory

It is a minimal C binary, with hints only inside visible frame regions, `scroll_observer.js`, and a history cap (`history-max-items`).

### 7.4 Sync and backup

Plain locked text files, which suit syncing because they diff and merge well.

### 7.5 Agent and automation hooks

`--cmd`, autocmds, `shellcmd` with env vars, and `eval`. There is no remote-control socket.

### 7.6 Adopt or avoid

| Item | Decision | Priority | Feasibility |
|---|---|---|---|
| Hints in every frame, coordinated by the top frame, with labels budgeted to visible regions | ADOPT | P1 (P0 for agents on iframe-heavy apps such as Stripe Checkout and embedded login forms) | **macOS**: a `WKUserScript` with `forMainFrameOnly:false` reaches cross-origin frames, script messages carry `frameInfo`, and `evaluateJavaScript(_:in:in:)` targets a frame and content world (macOS 11+), through `WebViewExtMacOS::manager()` and objc2. **Windows**: `CoreWebView2Frame` (FrameCreated, `ExecuteScript`, `PostWebMessage` per frame). **Linux**: `WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES` plus `webkit_script_world`. wry only offers "all frames" injection and `window.ipc`, so the per-frame routing must go through platform handles. |
| A bridge visible only in an isolated world | ADOPT where the platform allows | P1 | macOS (`WKContentWorld`) and Linux (script worlds): yes. WebView2: we know of no isolated-world API for injected scripts, so assume page JS can see ours and sign messages with a per-page secret nonce. Verify. |
| A read-it-later queue (`qpush`/`qpop`) | ADOPT, merged into Today tabs and archive ("send to later") | P2 | No engine dependency. |
| Page lifecycle autocmds | ADOPT as an event bus (section 8) | P1 | wry `with_on_page_load_handler`, navigation handler, download handlers. |
| `flock` on shared files | ADOPT for files in cloud folders and for multiple instances | P1 | `fs4` or `fd-lock` crates. |

---

## 8. Tridactyl (concepts)

**License:** Apache-2.0. **Engine:** Firefox (WebExtension). It is not a browser, but it has the most complete command language and the best automation ideas of the group.

### 8.1 Notable features

- **242 exported ex commands** in [src/excmds.ts](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts), including `open`, `tabopen`, `tabopenwait`, `tabqueue`, `tabdiscard`, `tabmove`, `tabsort`, `tabdetach`, `tabgrab`, `winmerge`, the tab group commands (`tgroupcreate`, `tgroupswitch` and others), the container commands (`containercreate`, `containerclose`, `recontain`, `autocontain`), `hint`, `composite`, `js`/`jsb`, `fillinput`, `keyfeed`, `autocmd`, `seturl`/`unseturl`, `bind`/`bindurl`, `command` (aliases), `mktridactylrc`, `source`, `native`, `exclaim` (shell), `editor`, `profilecreate`/`profilelaunch`, `reader`, `ttsread`, `firefoxsyncpush`/`pull`, `sleep`, `repeat`, `perfdump` and `perfhistogram`.
- **`composite`** ([L4107](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L4107)): `cmd1 | cmd2` passes the return value of the first as the last argument of the next, and `;` sequences commands without passing values. For example, `composite hint -qpipe a href | tabqueue` opens every chosen link in turn.
- **`hint`** ([L5655](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L5655), docs above it):
  - `-pipe <selector> <attr>` returns a value to the pipeline.
  - `-W <excmd>` runs a command on the hinted URL.
  - `-JF <js>` runs JS on the element.
  - `-c <selector>` sets custom selectors, and `-J` skips JS-event elements.
  - `-f <text>` and `-fr <regex>` hint by text.
  - `-q*` is rapid mode, which returns an array.
  - **`-!` acts on every hint without asking.**
  - `-V` includes elements outside the viewport.
  - `;d` opens in discarded background tabs.
  - Options `hintnames` (short, uniform, numeric, words), `hintfiltermode` (simple, vimperator, vimperator-reflow) and `hintdelay`.
- **`autocmd`** events ([L4950](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L4950)): DocStart, DocLoad, DocEnd, DocFocus, DocBlur, TriStart, TabEnter, TabLeft, Fullscreen*, **HistoryState** (cheap same-document navigation), UriChange (a polling timer the docs warn about for battery), ModeEnter/ModeLeave, and every webRequest event.
- **`autocontain`**: a domain regex sends the page to a named container, and `auconcreatecontainer` creates missing containers ([lib/autocontainers.ts](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/lib/autocontainers.ts)).
- **`seturl`** ([L4839](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L4839)): any setting can be overridden per URL pattern.
- **`tabopenwait`** ([L2967](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L2967)): opens a tab and resolves once its DOM has loaded, for scripting.
- **`tabqueue`** ([L3095](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L3095)): opens the next URL in the background only after the previous tab has been visited. This is just-in-time loading.
- **Native messenger** ([native/native_main.py `handleMessage`](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/native/native_main.py#L394)): a small helper process with the verbs version, getconfig, run, eval, read, write, writerc, mkdir, move, temp, env and list_dir. It powers `:editor`, `:exclaim`, rc files and `TriStart` per hostname.

### 8.2 How the notable parts are implemented

- **Generated command metadata**: the build runs typedoc over `excmds.ts` and emits `.metadata.generated.json` and `.ts` with command names, parameters, types and docs ([scripts/build.sh L57-L65](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/scripts/build.sh#L57), [lib/metadata.ts](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/lib/metadata.ts)). Argument conversion, completions and `:help` all read it. `//#content` and `//#background` comments mark where each command runs, and macros generate the message plumbing ([scripts/excmds_macros.py](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/scripts/excmds_macros.py)).
- **JS-listener tracking with bounds and pruning** ([lib/dom.ts L617-L700](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/lib/dom.ts#L617)): `hintworthy_js_elems` is capped at `MAX_HINTWORTHY_JS_ELEMS = 1000`, dead or disconnected nodes are pruned every 100 additions, and `registerEvListenerAction` treats its inputs as hostile (it verifies a real `Node` with `Node.prototype.hasChildNodes.apply`).
- **Hint names** use generator functions (`hintnames_short`, `hintnames_uniform`, `hintnames_numeric`, `hintnames_words`), and the filter modes are simple and vimperator-style text filtering with reflow ([content/hinting.ts L630-L1265](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/content/hinting.ts#L630)). `changeHintablesToLargestChild` moves a hint to the biggest clickable child.
- **Config sync**: `firefoxsyncpush` and `firefoxsyncpull` copy the config object to and from `browser.storage.sync`. They **overwrite and never merge** ([excmds.ts L4932](https://github.com/tridactyl/tridactyl/blob/cc7db8d13d5e1d0bb3d1f0ceeaf1be8ec9481db4/src/excmds.ts#L4932)). `mktridactylrc` writes the live config as an rc file.

### 8.3 Performance and memory

Bounded listener tracking, discarded background tabs (`tabdiscard`, `;d`), just-in-time `tabqueue`, documentation steering users from the polling UriChange to the event-driven HistoryState, and built-in `perfdump`/`perfhistogram` instrumentation.

### 8.4 Agent and automation hooks

This is the richest set: pipelines, `tabopenwait`, `sleep`, `js` with access to `tri.excmds`, `fillinput <selector> <text>`, `keyfeed`, `hint -pipe`, `hint -!`, autocmds, and the native messenger.

### 8.5 Adopt or avoid

| Item | Decision | Priority | Feasibility |
|---|---|---|---|
| Command metadata generated from typed definitions, used by completion, help, CLI and MCP | ADOPT. In Rust: one `Command` trait plus `serde` argument structs plus `schemars` for JSON Schema, `clap` for the CLI, and doc comments for help. | P0 | No engine dependency. |
| `composite` pipes plus `;` sequencing | ADOPT in the command bar and CLI (`browser run 'hint --pipe a href \| tab open --queue'`) | P1 | No engine dependency. |
| `tabopenwait`, which becomes "open and wait for a load state" (`domcontentloaded`, `load`, `networkidle`, or a selector) | ADOPT | P0 | wry page-load handler plus injected readiness probes. WebView2 also has `NavigationCompleted`. |
| `tabqueue` just-in-time loading | ADOPT for "open all" from folders or search results | P1 | No engine dependency. |
| `hint -!` (act on all matches) and `-pipe` (return values) | ADOPT: the agent equivalent is `query(selector \| text) -> refs`, then `act(refs)` | P0 | Injected JS. |
| Bounded, pruned, defensive listener tracking | ADOPT. Our code can copy Tridactyl's under Apache-2.0 with attribution. | P0 | Main-world init script. |
| `autocontain` domain regex to container | ADOPT as Space routing rules | P0 | Navigation handler that cancels and reopens in the right Space's webview. |
| `seturl` per-URL override of any setting | ADOPT (same as qutebrowser `-u`) | P1 | See section 10. |
| HistoryState rather than polling | ADOPT: hook `pushState`/`replaceState`/`popstate` in the init script, never poll | P0 | Injected JS. |
| Native-messenger-style helper verbs (read, write, run) | AVOID as a generic "run anything" channel. Expose narrow, permissioned verbs to agents. | n/a | n/a |
| Sync that overwrites instead of merging | AVOID. Use per-record merge with last-writer-wins timestamps or CRDT-lite. | n/a | n/a |

---

## 9. Cross-cutting synthesis by our feature area

### 9.1 Command bar

| Capability | Best source | Our design |
|---|---|---|
| Multi-source results with grouped sections | Nyxt sources plus composite source | Sources: open tabs (all Spaces), history (FTS5), bookmarks and pinned, commands, settings, Spaces, agent tasks, actions on the current page. |
| Matching every term in any order | qutebrowser regex lookahead, Nyxt fuzzy | `nucleo` (the fuzzy matcher from Helix) for in-memory sources, SQLite FTS5 plus recency and frequency for history. |
| Multi-select and one action on many | Nyxt marks | Shift+Enter or Space to mark, then act. |
| Live preview | Nyxt `actions-on-current-suggestion` | Peek preview of the highlighted tab or link. Throttle it and reuse warm webviews. |
| Alternate actions per suggestion | Nyxt `set-action-on-return`, qutebrowser hint targets | Tab opens an action menu: open, open in split, open in Space X, copy, archive, hand to agent. |
| Typed arguments and inline help | Tridactyl metadata, qutebrowser cmdutils | Generated from the command registry. |
| Pipes and chaining | Tridactyl composite, qutebrowser `;;` | Power-user syntax, the same grammar as the CLI. |
| Cap and timeout on huge input | qutebrowser 5000-character cap | Cap the input, cancel stale queries. |

### 9.2 Link hints

Recommended pipeline, all in one main-world init script injected into every frame:
1. **Candidates** = CSS selectors (qutebrowser's list is a good start: `a, area, textarea, select, input:not([type=hidden]), button, frame, iframe, img, link, summary, [contenteditable], [onclick], [onmousedown], [role=link|option|button|tab|checkbox|switch|menuitem*|treeitem], [aria-haspopup], [ng-click], [tabindex]:not([tabindex="-1"])`) plus **elements with JS click listeners** (Vieb and Tridactyl wrapper, WeakMap or capped set) plus open shadow roots (qutebrowser `find_shadow_roots`).
2. **Visibility** = `checkVisibility()` prefilter, then **one IntersectionObserver pass** (Vieb). Optionally check `elementsFromPoint` at the centre to catch occluded elements. Hint the viewport only by default (Nyxt, Tridactyl `-V` to override).
3. **Retarget** to the largest clickable child (Tridactyl).
4. **Labels** = Vimium-style scattered labels by default, numeric or word as options. Draw in a **closed shadow root** with CSSOM styles, rAF re-layout and batched drawing (Nyxt).
5. **Filter** by label prefix or by fuzzy element text (Nyxt, luakit, vimb `hint-match-element`). Allow rapid mode (`--rapid`, `-q`) and act-on-all (`-!`).
6. **Frames** = top-frame coordination with per-frame budgets (vimb).
7. **Act** = qutebrowser click strategy, plus host-side handling of `target=_blank` (luakit).

**The same pipeline is the agent's `snapshot` tool.** Steps 1 to 3 plus an accessible name and role per element produce a compact list of `{ref, role, name, value, rect, frame}`. Agents act by ref. This is the main reuse between human and agent features.

### 9.3 Scripting

| Layer | Source | Our design |
|---|---|---|
| External scripts with context in env vars | qutebrowser `QUTE_*`, vimb `VIMB_*` | `BROWSER_SOCKET`, `BROWSER_TOKEN`, `BROWSER_TAB_ID`, `BROWSER_SPACE`, `BROWSER_URL`, `BROWSER_TITLE`, `BROWSER_SELECTION`, `BROWSER_HTML_FILE`, `BROWSER_TEXT_FILE`, `BROWSER_MODE`. Scripts call the same CLI, and the CLI returns JSON. |
| Userscripts and styles per site | qutebrowser and luakit Greasemonkey, Nyxt user-script mode | P2. The subset to support: `@match`, `@run-at`, `GM_addStyle`, `GM_get/setValue`. |
| Bookmarklets | Nyxt `define-bookmarklet-command` | Commands that run a JS snippet, defined in config. P2. |
| Embedded language config | Nyxt Lisp, luakit Lua, qutebrowser Python | **AVOID in v1.** Use declarative TOML plus external scripts plus skills. |
| Macros | qutebrowser `macro-record`, Vieb recordings | Record command and input events into a replayable script (JSON). Agents and the demo recorder share the format. P1. |

### 9.4 Automation and agent-friendliness

The table compares the closest thing each project has to an agent API.

| | qutebrowser | Nyxt | Vieb | luakit | vimb | Tridactyl |
|---|---|---|---|---|---|---|
| Control a running instance | socket, commands only | socket `--remote --eval`, plus MCP | `--execute` | unique-instance URLs | none | native messenger (from the extension) |
| Results returned | no | yes (eval result, MCP) | notifications polled from a file | n/a | n/a | yes (inside the extension) |
| Event stream | no | hooks (in-process) | no | signals (in-process) | autocmds (in-process) | autocmds (in-process) |
| Element refs | internal ids | `nyxt-identifier` | no | no | no | `-pipe` values |
| Trusted input | yes (Qt events) | renderer-dependent | Electron `sendInputEvent` | DOM `click()` on the topmost element at the hint centre (`element_from_point`) | no | `;x` via xdotool (Linux) |
| Auth on the control channel | per-user socket path | **none found on MCP** | OS single-instance lock | n/a | n/a | WebExtension sandbox |

Our design, with each idea credited to its source:
- **One JSON-RPC core over a Unix domain socket** (named pipe on Windows). The socket is named per profile (qutebrowser hash) and has file mode 0600. Every request carries an id and gets a result or error, and there is a separate subscribe channel for events (vimb and Tridactyl autocmd events: `tab.created`, `nav.committed`, `load.finished`, `history.state`, `download.*`, `dialog.opened`, `auth.required`).
- **The CLI** is a thin client of that socket (Vieb `--execute` done properly). **MCP** runs as a stdio server spawned by the agent host that bridges to the socket, so no TCP listener is open by default. If HTTP MCP is offered, it gets a bearer token plus an Origin allow-list, and an endpoint discovery file (Nyxt) with 0600 permissions.
- **Typed tools, not eval**: `tabs.list`, `tab.open(url, space, background, wait: load-state)` (Tridactyl `tabopenwait`), `page.snapshot` (the hint pipeline), `page.act(ref, action)` (qutebrowser click strategy), `page.fill(ref, text)` / `page.fill_form(recipe)` (luakit formfiller, Tridactyl `fillinput`), `page.type` (native keys), `page.extract(selector, attr)` (Tridactyl `-pipe`), `page.find_text` across tabs (Nyxt `search-buffers`), `page.screenshot`, `page.pdf`, `vault.fill_login(origin)`, `record.start/stop`. `page.eval` exists but sits behind a per-Space permission.
- **Agent tabs**: agents run in separate "agent" tabs that reuse a Space's data store, so they share the user's sessions. They are not slept while an agent holds them (Vieb `suspendtimeoutignore`). Popups and new tabs are routed through the host (luakit `target=_blank`). There are concurrency limits per Space.

---

## 10. Feasibility notes for system webviews (things these Chromium and WebKitGTK browsers take for granted)

| Need | macOS (WKWebView) | Windows (WebView2) | Linux (WebKitGTK) | wry today |
|---|---|---|---|---|
| Isolated cookie stores (Spaces) | `WKWebsiteDataStore(forIdentifier:)`, macOS 14+ | Separate user-data folders (one environment each) or named **profiles** within one environment | `WebKitWebsiteDataManager` or `NetworkSession` per data directory | `with_data_store_identifier` (Darwin, 14+), `fetch_data_store_identifiers` and `remove_data_store` ([lib.rs L1648](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L1648), [L2544](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L2544)); `WebContext` with a data directory on Windows and Linux. |
| Background tabs that keep running for agents | `WKPreferences.inactiveSchedulingPolicy = .none` (macOS 14+). Without it, hidden views get throttled or suspended. | Hidden WebView2 follows Chromium background throttling. `AdditionalBrowserArguments` (for example `--disable-background-timer-throttling`) applies to the whole environment. **Verify** the behaviour when `IsVisible=false`. | Hidden widgets throttle timers and rendering. **Verify**; keeping agent views mapped in an off-screen window may be needed. | `with_background_throttling(Disabled)` maps to `WKInactiveSchedulingPolicy::None` ([wkwebview/mod.rs L553](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/wkwebview/mod.rs#L553)); documented for macOS 14+ and iOS 17+ only. |
| Sleep or restore with history | `interactionState` (macOS 12+) | `TrySuspendAsync`/`Resume`, `MemoryUsageTargetLevel`. No history restore. | `get/restore_session_state` | Not wrapped. Use platform handles (`WebViewExtMacOS::webview()`, `WebViewExtWindows::webview()`, `WebViewExtUnix::webview()`). |
| Trusted input (agents, hard sites) | Synthesize `NSEvent` mouse and key events into the view. JS events are `isTrusted=false`. | CDP `Input.dispatchMouseEvent` and `Input.dispatchKeyEvent` through `CallDevToolsProtocolMethodAsync` | Synthesize GDK events on the widget | Not wrapped. Build it per platform. |
| Rich page introspection | No CDP. Use injected JS, `takeSnapshot`, `createPDF`, `createWebArchiveData`. | **Full CDP** (DOM, Accessibility tree, Page.captureScreenshot, Network) | Injected JS, `webkit_web_view_get_snapshot` | `evaluate_script_with_callback`, `print`. Build the rest per platform. |
| Script in all frames | `WKUserScript(forMainFrameOnly:false)` | Always all frames; `CoreWebView2Frame` APIs | `INJECT_ALL_FRAMES` | `with_initialization_script_for_main_only(js, false)` |
| Isolated JS world for our scripts | `WKContentWorld` (macOS 11+) | **No public isolated-world API that we know of. Verify.** | `webkit_script_world_new_with_name` | Not wrapped. Main world only. Use `manager()` (WKUserContentController) on macOS for content worlds. |
| Content blocking | `WKContentRuleListStore` (Safari JSON) | `WebResourceRequested` filter (in-process matching with adblock-rust) | `WebKitUserContentFilterStore` (same Safari JSON) | Not wrapped. adblock-rust `content-blocking` feature produces the JSON for both WebKit back ends. |
| JS on or off per site | `WKWebpagePreferences.allowsContentJavaScript` per navigation (macOS 11+) | `Settings.IsScriptEnabled` per webview, set before navigating | `WebKitSettings` per webview | `with_javascript_disabled` at build time only. |
| CSP and injected UI | User scripts are not blocked by page CSP, but `<style>` elements inserted into a strict-CSP page may be. Use CSSOM `style.setProperty` or constructable stylesheets inside a shadow root (Nyxt's approach) and **verify on strict-CSP sites**. A native or overlay layer (qutebrowser's approach) is the fallback. | Same advice | Same advice | n/a |
| Popups and `target=_blank` from synthetic clicks | Popup blocker requires a user gesture, so route through the host | Same | Same (the luakit comment) | `with_new_window_req_handler`, plus `with_webview_configuration` on macOS. |
| Process model and memory knobs | None public. WebKit manages its processes. Use `with_on_web_content_process_terminate_handler` to recover crashed tabs. | `MemoryUsageTargetLevel`, process info APIs | `WebKitMemoryPressureSettings`, process model | Process-terminate handler on Darwin ([L1662](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L1662)); `with_related_view` on Linux to share a web process ([L2105](https://github.com/tauri-apps/wry/blob/135609ef42eaa1a8b4a68805447625215b09231a/src/lib.rs#L2105)). |

---

## 11. Consolidated ADOPT backlog

### P0 (foundational, design them in from day one)

1. **Command registry**: typed args (serde plus schemars), generating the command bar, CLI (clap), MCP tool schemas, help and keybindings. Sources: Tridactyl metadata, Nyxt `define-command`, qutebrowser `cmdutils.register`.
2. **JSON-RPC control socket** per profile (0600), with results and an event subscription. The CLI is a client; MCP is a stdio bridge. HTTP MCP, if offered, needs a token and an Origin check. Sources: qutebrowser IPC (naming, protocol_version), Vieb `--execute` (UX), Nyxt MCP (discovery file).
3. **Hint and snapshot engine** in a main-world init script for all frames: selectors plus listener tracking (bounded, defensive), checkVisibility plus IntersectionObserver, largest-child retargeting, element refs, closed shadow root badges with CSSOM and rAF, and Vimium-style labels in Rust. Sources: qutebrowser, Vieb, Tridactyl, Nyxt.
4. **Act strategy**: JS click for plain links, focus for editable fields, native trusted events otherwise, and host-routed popups. Sources: qutebrowser `webelem.click`, luakit `follow_wm`.
5. **Spaces = data stores**, with URL routing rules (`autocontain`, `s:usematching`), temporary Spaces wiped at startup, and a shared ephemeral store for private windows. Sources: Vieb, Tridactyl, Nyxt.
6. **Tab sleeping and lazy restore**: placeholder state (URL, title, favicon, nav state blob), idle timer with exemptions (pinned, audible, agent-held, dirty forms), lazy restore. Sources: Vieb, qutebrowser.
7. **Persistence**: atomic writes, throttled autosave, crash-recovery file, backup on corruption, reload on external change, WAL SQLite (never `synchronous=OFF`), FTS5 history plus a denormalized completion table. Sources: qutebrowser, luakit, Nyxt nfiles.
8. **Open and wait for a load state**, and History API hooks instead of polling. Source: Tridactyl.
9. **Multi-source command bar** with a composite view and fuzzy matching on every term. Sources: Nyxt, qutebrowser.
10. **JS bridge for internal pages, allowed per origin.** Source: luakit `register_function`.

### P1

- Marks (multi-select) and a preview action, which together give Peek and alternate actions per suggestion (Nyxt).
- Per-URL settings cascade, most specific wins (qutebrowser `-u`, luakit `domain_props`, Tridactyl `seturl`).
- Per-site permission policy with allow, block and ask lists (Vieb).
- Login recipes and form-fill profiles in the vault, plus a TOTP generator (luakit formfiller, Nyxt authenticator, Nyxt and qutebrowser password-manager integrations).
- Event bus and autocmd-style hooks for user rules (vimb, Tridactyl).
- Pipes in the command bar and CLI (Tridactyl `composite`).
- Macro recording shared with demo recording and agent replay (qutebrowser, Vieb).
- Just-in-time queue for "open all" (Tridactyl `tabqueue`).
- Cross-origin iframe hinting through per-frame platform APIs (vimb).
- Config export (`mkviebrc`, `mktridactylrc`, `config-write-py`) to a TOML file a user can sync.
- File locking for shared state in cloud folders (vimb `flock`).

### P2

- Greasemonkey subset and per-site user CSS (qutebrowser, luakit, Nyxt).
- Keyschemes: CUA default, vi and Emacs optional (Nyxt).
- Pointer mode (Vieb).
- Web-app windows defined in JSON (Vieb Erwic).
- Read-it-later queue merged into Today and archive (vimb `qpush`).
- Expedition, stepping through a URL list (Nyxt).
- Search across all tabs, including stored text of sleeping tabs (Nyxt `search-buffers`).
- Branching history view (Nyxt 3 history-tree).
- Optional encryption of data files at rest (Nyxt gpg-file idea, using age and the Keychain).
- Native overlay hint labels as a fallback for strict-CSP pages (qutebrowser `HintLabel`).

---

## 12. AVOID list

1. **Copying GPL code** from qutebrowser, Vieb, luakit or vimb. Read it for ideas, then reimplement from a written spec. Algorithms such as hint labels should be ported from MIT Vimium or written from this report's description.
2. **An unauthenticated localhost control channel that exposes eval** (the Nyxt MCP as read). Require a token or socket permissions, check Origin, and expose typed tools.
3. **Fire-and-forget IPC** (qutebrowser) and **results polled from a file with a timeout** (Vieb `--execute`). Use request/response with ids.
4. **Polling for SPA URL changes** (Tridactyl UriChange). Hook the History API.
5. **Unbounded listener tracking** (Vieb's strong `Map`). Use a WeakMap or a capped and pruned set (Tridactyl).
6. **`PRAGMA synchronous=OFF`** (luakit), and **live SQLite files inside iCloud or Dropbox folders**, which corrupt when synced mid-write. Back up snapshots with SQLite's online backup API or `VACUUM INTO` to the cloud folder instead.
7. **Overwrite-only sync** (Tridactyl `firefoxsync*`). Merge per record.
8. **Embedding a full language runtime for configuration** (Python, Lisp, Lua) in v1. It costs startup time, memory and security review. Use declarative config plus external scripts and skills.
9. **Making modal vim UX the default** for an Arc-like product. Offer it as an optional keyscheme; the command bar and hints work without modes.
10. **Assuming Chromium-only knobs** such as process model, low-end-device mode or CDP everywhere. Only WebView2 has CDP, and WKWebView has no public process controls.
11. **Relying on synthetic DOM events for agents.** They are `isTrusted=false`, popup-blocked and ignored by many sites. Use the native input path.

---

## 13. License reuse summary

| Source | Can we copy code into an MIT OR Apache-2.0 repo? | Conditions |
|---|---|---|
| Nyxt (BSD-3-Clause) | Yes | Keep the copyright notice and license text in a NOTICE or third-party file. Do not use the "Nyxt" name for endorsement. Assets are CC BY-SA: do not reuse. |
| Tridactyl (Apache-2.0) | Yes | Keep the license and notices and state any changes. The vendored qrcode is MIT. |
| nfiles, prompter, history-tree (Atlas Engineer, BSD-3) | Yes | Same as Nyxt. |
| adblock-rust (MPL-2.0) | Yes, as a dependency | File-level copyleft: if we change its files, publish those changes. |
| Ghostery adblocker (MPL-2.0) | Yes, as a dependency (JS) | Same. Mostly irrelevant to us if we use adblock-rust. |
| Vimium (MIT) | Yes | Keep the MIT notice. |
| qutebrowser, Vieb, luakit, vimb (GPL-3.0) | **No** | Ideas and behaviour only. Do not translate their code line by line. |

---

## 14. Open questions to verify with prototypes

1. Does a WebView2 instance with `IsVisible=false` keep timers and network running well enough for agent tasks? Measure with and without `--disable-background-timer-throttling` (which applies to the whole environment, so all Spaces in it).
2. Does a WebKitGTK webview that isn't mapped throttle as badly as WKWebView without `inactiveSchedulingPolicy`? Is an off-screen mapped window needed?
3. On strict-CSP sites (GitHub, banking), does a closed shadow root styled through CSSOM render reliably in WKWebView and WebKitGTK when created by a user script?
4. What is the oldest macOS we support? `checkVisibility` needs Safari 17.4, data store identifiers need macOS 14, and `interactionState` needs macOS 12.
5. Does WebView2 expose isolated worlds for `AddScriptToExecuteOnDocumentCreated`? If not, protect our bridge with a per-page nonce and capture builtins at document start.
6. How reliable is native `NSEvent` injection into a WKWebView in a background, non-key window, which is the case for agent tabs?
