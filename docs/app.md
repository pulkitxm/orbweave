# orbweave app

This is the contract for the `orbweave` binary crate: how the processes fit together, how a command travels from a click, a terminal or an agent to a handler, which slice owns which file, and the full command catalogue. `docs/architecture.md` describes the crates underneath. The site pages under `site/pages/docs/` are the user-facing reference; where they name a tool, flag or error, the code uses the same name.

## Process roles

One binary. `crates/orbweave/src/role.rs` picks the role from the arguments.

| Invocation | Role |
|---|---|
| `orbweave` | Start the browser: one window with the chrome UI and the restored (or a blank) tab. |
| `orbweave <url> ...` | Start the browser with these tabs, or hand them to the browser that already runs for this data directory and exit 0. |
| `orbweave serve [--agents-only] [--headless[=mode]] [--listen <addr>]` | Start the browser for agents. `--agents-only` opens no window until a human command asks for one. |
| `orbweave <words> ...` | CLI client. Parses the words against the registry, finds the running browser through `endpoint.json` (starting `orbweave serve --agents-only` when none runs, unless `--no-launch`), sends one `orbweave/run` request, prints the result. |
| `orbweave mcp [--profile core\|full] [--packs a,b]` | MCP stdio bridge. Sends a hello line, then pipes newline-delimited JSON-RPC between stdin/stdout and the browser's local socket. |
| `orbweave version`, `orbweave --version` | Print the version. Never touches the browser. |

Global flags are taken out before the command words are parsed: `--json`, `--no-launch` and `--hidden` anywhere, and `--agent <id>`, `--instance <name>`, `--data-dir <path>`, `--remote <url>` and `--token-file <path>` before the first command word. `--data-dir` takes an absolute path and wins over `ORBWEAVE_DATA_DIR`; OS backup jobs set up from a non-default data directory or instance run with it, and their job names carry a short tag of that directory so instances never share a job. `orbweave open <url>` is the CLI alias of `tab open`; the other short aliases (`snap`, `close`, `tabs`, `ask`, `events`) come with their commands.

### Run files

Every OS uses the same layout under the data directory (`~/Library/Application Support/orbweave` on macOS, `%APPDATA%\orbweave` on Windows, `~/.local/share/orbweave` on Linux, or `ORBWEAVE_DATA_DIR`):

| File | Purpose |
|---|---|
| `run/instance.lock` | Held by the running browser. A second browser launch that cannot take it hands its URLs over and exits. |
| `run/endpoint.json` | PID, version, IPC name, and the HTTP address when the HTTP listener is on. A client trusts it only while the PID is alive and the lock is held. |
| `run/token` | Bearer token for HTTP, mode 0600. Created on start, replaced if it is a link or readable by others, rotated by `orbweave agents token rotate`, which also closes open streams. |
| `run/orbweave.sock` | The IPC socket on macOS and Linux (a short path under the temp directory when the full path is too long). Windows uses the named pipe `\\.\pipe\orbweave-<digest>`. |

`XDG_RUNTIME_DIR` is not used. The local HTTP API is loopback only and plain HTTP. It does not start when the token file cannot be written. The run directory must not be a symbolic link. The only unauthenticated routes are `GET /healthz` and `GET /readyz`. A non-loopback listener needs `--listen` and its own tokens, read only by default.

### Hidden mode

`ORBWEAVE_HIDDEN=1` or `--hidden` starts the browser for tests and automation: windows open offscreen behind other windows, nothing takes focus, the app never becomes active and stays out of the Dock (accessory activation policy on macOS). `ORBWEAVE_WATCH_PID=<pid>` makes the browser exit when that process dies, so a crashed test run never leaves a browser behind. Both are inherited by any browser that a CLI call starts.

## The browser process

### Main thread state machine

All browser state lives on the main thread in one `Browser` value (`browser/mod.rs`), kept in a thread local. Nothing else owns state.

- `browser::with(app, |browser, app| ...)` is the only way in. If a call is already running (a handler that triggers a platform callback), the job is queued and runs right after the current one, so there is no reentrancy.
- After each job, `Browser::flush` sends every ready chrome window the whole `state` once and then one `patch` with what changed (`browser/patch.rs`), and schedules a debounced save.
- Platform events arrive through `browser::handle` and are routed in `Browser::on_event`:

| Event | Goes to |
|---|---|
| `Ready` | start-up: proxy and timers, then each slice's `on_start` (browse installs menus), the main window unless agents only, the URLs from the command line, and last `surfaces::on_start` (IPC server and `endpoint.json`) |
| `ChromeMessage` | `browser/windows.rs`: `ready`, `layout`, `invoke` |
| `WindowResized`, `WindowCloseRequested` | `browser/windows.rs` |
| `OpenUrls` | new human tabs in the main window |
| `ThemeChanged` | stored, pushed to the chrome |
| `QuitRequested` | `surfaces::on_quit`, final save, quit |
| `Dialog`, `PermissionRequested`, `FileChooser` | `page::on_*` for agent and background tabs, `browse::on_*` for the user's tabs. The defaults dismiss, deny, and choose nothing. |
| `Event::Browse(..)`, `Data`, `Surfaces`, `Page`, `Env` | the slice's `on_platform` |
| everything else | `browser/tabs.rs` keeps title, URL, progress and load waiters current, then every slice's `on_event` |

### Dispatch

Every command, from every surface, goes through `dispatch::dispatch(app, browser, caller, id, args, responder)`:

1. Look up the spec and handler in the catalogue. An unknown id is a usage error.
2. Agents only reach commands with a CLI, MCP or HTTP surface.
3. Validate the arguments against the spec. Defaults are filled in; a bad argument is a usage error (exit 2).
4. `commands/surfaces/policy.rs` decides, for agents only:
   - the Space comes from the `space` argument, else from the `tab` argument, else the active Space;
   - agent access is the Space's `agent_access` or the default (`full`); with agents disabled it is `off`;
   - `Admin` is never granted to agents; `off` denies everything; `read_only` allows only `Read`; `Sensitive` returns `approval_required` while confirm sensitive is on (the default). Only `Sensitive` goes through approval.
5. `commands/surfaces/audit.rs` records the agent call, allowed or denied.
6. The handler runs with `Ctx { app, browser, caller }` and answers once through its `Responder`. A handler may keep the responder and answer later (after a load, a timer or a reply from the page). Dropping it unanswered reports an internal error.

### Agent scripts and the storage of a site

Agents send their own JavaScript with `evaluate`, with `js` in `wait.for`, `wait.any` and `watch.create`, with `init.script`, and as markup in a canned `route` response or in `html` of `paste`, which a page may insert as it is. Steps of `run`, `parallel` and `macro.run` call the same commands. Extraction takes locators, not code, and boosts are for the person only (`boost.*` is Admin, `boosts` is a reserved setting).

A script world hides variables, not storage. `WKContentWorld` on macOS, the isolated world on Windows and the script world on Linux all share the document with the page, so a script in any of them can read `localStorage`, `sessionStorage` and IndexedDB, open a frame or a worker of the same site, send a request with the person's cookies, or add a script element that the page then runs itself. Taking storage out of the agent world would leave the last way open, so there is no complete wall on any of the three engines, and the rule is the same on all of them:

- In a Space that keeps sign-ins, an agent's script waits for the person's approval, once per site, Space and task. The question names the site and says that scripts can read what it keeps. **Allow for this task** covers every script command on that site in that Space until the agent is stopped; **Allow once** covers one call.
- A Space keeps sign-ins unless it is temporary (`ephemeral`). A temporary Space counts too once it was forked or loaded from a saved session, a saved login or card was filled there, a tab of it was handed to the person or taken over, or real keys or a paste went into a field for a name, an email address, a password or a code there (`keeps_sign_ins` in `commands/env/storage.rs`, `page/js/hand.js`). Native input of an agent looks like the person's and counts too. A sign-in without typing, such as a scanned code, counts only after a handoff or a takeover.
- The site is the origin the page itself reports, not the address in the tab, so a blank window counts as the site whose storage it can reach. The script carries the site it was allowed on and does nothing on another one. A wait that follows the page to another site asks again; a watcher or a canned response stays on its site.
- `evaluate` with `world: page` asks in every Space, after the `page.page_world_eval` grant. `init.script` is Sensitive, and its question says that it runs on every site.
- The approval follows the Space's confirm setting: `never` asks nothing, `always` asks in temporary Spaces too. A remote token without the `full` scope runs no scripts where they would need approval.
- Cookies stay off limits in the agent world (`document.cookie` throws). This is a reminder to use `cookies.get`, not a wall.

The rule lives in `commands/page/scripts.rs` and `scripts_ask` in `commands/surfaces/policy.rs`. Any new command that runs code from an agent goes through `scripts::allow`.

`Caller` is `Human(Surface)` (chrome window, menu, shortcut, terminal, handoff) or `Agent { id, client, connection }`. The CLI counts as human only when stdin and stdout are a terminal and no agent marker is set (`ORBWEAVE_AGENT`, `--agent`, or a known agent environment variable).

### Errors

A command error is `{code, message, hint}`. Only these 16 codes exist: `not_found`, `ambiguous`, `not_actionable`, `stale_ref`, `timeout`, `dialog_open`, `captcha`, `needs_human`, `approval_required`, `denied_by_policy`, `paused_by_user`, `killed_by_user`, `lease_conflict`, `unsupported_on_platform`, `resource_limit`, `navigation_failed`. The CLI prints one stderr line, `code: message; try <hint>`. MCP returns the same line as an error result.

| Exit code | Meaning |
|---|---|
| 0 | success |
| 1 | command error |
| 2 | usage error |
| 3 | not running and `--no-launch` |
| 4 | `denied_by_policy`, `killed_by_user`, or a denied approval |
| 5 | `timeout` |
| 130 | interrupted |

### Threads

| Thread | Job |
|---|---|
| main | the platform run loop and all state |
| `timers` | one heap of deadlines; fires jobs back on the main thread (`browser.timers.after(delay, job)`) |
| `ipc-accept` | accepts local socket connections |
| `ipc-connection` (one per client) | reads the hello line, then runs `mcp::Server::serve_stream`; each call crosses to the main thread through `Proxy::send` and waits on a channel |
| `watch-parent` | only with `ORBWEAVE_WATCH_PID`; waits for that process to end |

### Connections

The first line a client sends on the socket may be a hello notification:

```json
{"jsonrpc":"2.0","method":"orbweave/hello","params":{"client":"cli","agent":null,"human":false,"profile":"core","packs":[]}}
```

Without it the connection is a plain MCP client with the core profile. After the hello the stream is MCP JSON-RPC. Vendor methods that need no `initialize`:

| Method | Params | Result |
|---|---|---|
| `orbweave/run` | `{id, args}` | `{"ok": value}` or `{"error": {code, message, hint}}` or `{"usage": text}` |
| `orbweave/open` | `{urls}` | `{"ok": true}`; opens human tabs (used by the URL handoff) |
| `orbweave/ping` | none | `{pid, version}` |

The MCP core profile lists 20 tools; `full` lists every command; packs add groups (see `server/profiles.rs`). Agent identity: `--agent <id>` or `ORBWEAVE_AGENT`, else the agent detected from the environment (`claude-code`, `codex`, `cursor`, `gemini`), else `cli` for CLI calls and `<client>#<connection>` for MCP sessions. CLI calls with the same identity share their tabs (`tabs list --scope mine`).

### Tabs, hosts and windows

- Tab ids are short and stable: `t1`, `t2`, and so on. State loaded from disk is renumbered once on start.
- `Browser::open_tab(app, OpenTab { url, space, background, owner, section })` adds the tab to the Space and creates its webview. Background tabs live in one offscreen host per Space (1280 by 800); the user's tabs live in the main window's content rect, which the chrome reports through `layout`.
- `Browser::when_loaded(app, tab, waiter)` runs the waiter after the next `LoadFinished` or `LoadFailed`.
- `Browser::close_tab` and `Browser::release_webview` (sleep) free the webview and fail its waiters.
- `lifecycle::relieve` handles `BrowseEvent::MemoryPressure`: low pressure sleeps a quarter of the tabs that may sleep, critical pressure all of them, longest hidden first.
- A page that holds unsent input is not put to sleep by the timer or by memory pressure, and is not archived.
- Each Space has its own data store (`Store::Persistent(store_key_bytes(key))`, or `Store::Ephemeral(n)` for ephemeral Spaces). Agent tabs share the Space's logins.
- `page::user_scripts` supplies the early scripts each tab webview gets (the page shim and a start script). The agent runtime comes with the first call, the autofill list with the first field a person uses, and input capture with a recording.
- Built-in pages (`orbweave://settings`, `library`, `start`, `tasks` and `import`) call commands as the person, so agents cannot use page tools on them, not even in a tab of their own (`env/dangerous.rs`). Agents also cannot open `orbweave://import` (`surfaces/policy.rs`), because imports are for people only.

### Persistence and events

- `browser.changed()` marks the chrome and the store dirty. The save runs 800 ms later on a timer, and once more on quit. Background tabs and ephemeral Spaces are never written.
- `browser.events.emit(kind, data)` appends to a ring of the last 1000 events with cursors `c1`, `c2`, ... and sends to subscribers. The `events.*` commands and the HTTP event stream read from it.

### The command bar

`crates/ui/assets/palette.js` builds the list from the text, the state and the history hits. Return takes the first row, so the first row follows one rule:

1. **An open tab** comes first, marked Already open, when the text has three or more characters and the title or the address of the tab begins with it. Return goes to that tab, in whatever Space it is. Capitals, repeated spaces, `https://`, `http://` and `www.` make no difference. Of several such tabs the last one used wins. The current tab and empty new tabs are never offered.
2. A text that is a whole address gives way only to a tab that shows exactly that page, so `example.com` still opens the front page while `example.com/today` is open.
3. A favorite, then a page from the history, comes first when one word of three or more characters begins the name of its site.
4. Everything else starts with Go to for an address and Search for the rest. That includes a shorter text, a word from the middle of a title and an engine keyword followed by words.

When a tab, favorite or page comes first, Search or Go to is the next row, so Down and Return searches.

An empty field lists the recent tabs of the active Space only, so Return never leaves the Space. A Space without tabs lists nothing.

## Slices and file ownership

The work is split into five slices. A slice edits only the files it owns. Shared files are changed only by the app owner; a slice that needs a change there asks for it.

| Slice | Scope |
|---|---|
| browse | human browsing and the chrome UI restyled to `docs/design.md`: tabs, navigation, history, bookmarks, downloads UI, find, zoom, print, dialogs, permissions, session restore, sleep and archive, shortcuts and menus |
| data | Spaces, settings, cookies and site data, import, backups (targets, OS schedules, session backups), automatic update wiring |
| surfaces | IPC and HTTP servers, run files, CLI client, MCP stdio and HTTP, profiles and packs, events, skills, setup, meta tools, safety, human collaboration, multi-agent |
| page | agent tools areas A, B, C, D, E, F, G, H, J, N and W: reading, snapshots, finding, acting, forms, auth, screenshots, waits, scripts |
| env | agent tools areas I, K, L, M, O, P, Q and V: network, storage, emulation, recording, macros, watchers, dev tools, headless and remote |

| Path | Owner |
|---|---|
| `Cargo.toml`, `Cargo.lock`, `crates/orbweave/Cargo.toml`, `xtask/**` | app |
| `crates/orbweave/src/{main,lib,error,command,catalogue,dispatch}.rs` | app |
| `crates/orbweave/src/browser/{mod,timers}.rs`, `crates/orbweave/src/commands/mod.rs` | app |
| `crates/orbweave/tests/support/**`, `crates/orbweave/tests/{e2e_app,catalogue}.rs` | app |
| `docs/app.md`, `docs/architecture.md` | app |
| `crates/core/src/lib.rs`, `crates/sys/src/lib.rs` | app |
| `crates/platform/src/{lib,types,hidden}.rs`, `crates/platform/src/slices/mod.rs`, `crates/platform/src/macos/mod.rs`, `crates/platform/src/unsupported/mod.rs` | app |
| `crates/orbweave/src/browser/{windows,tabs}.rs` | browse |
| `crates/ui/**` | browse |
| `crates/core/src/{state,settings_browse,history,lifecycle}.rs` | browse |
| `crates/orbweave/src/browser/persist.rs` | data |
| `crates/orbweave/src/browser/hosts.rs` | page |
| `crates/core/src/{settings,store,space_policy}.rs`, `crates/backup/**`, `crates/update/**`, `policy/allowed-crates.txt` | data |
| `crates/orbweave/src/{role,server/**,client/**}`, `crates/orbweave/src/browser/{agents,events}.rs` | surfaces |
| `crates/orbweave/src/commands/surfaces/{policy,audit}.rs` | surfaces |
| `crates/net/**`, `crates/registry/**`, `crates/sys/src/paths.rs`, `crates/core/src/settings_agents.rs` | surfaces |
| `crates/engine/**`, `crates/core/src/settings_page.rs`, `crates/sys/src/hmac.rs` | page |
| `crates/core/src/settings_env.rs` | env |
| `crates/orbweave/src/commands/<slice>/**` | that slice |
| `crates/orbweave/tests/e2e_<slice>.rs`, `crates/orbweave/tests/<slice>/**` | that slice |
| `crates/platform/src/macos/<slice>.rs`, `crates/platform/src/macos/<slice>_*.rs` | that slice |
| `crates/platform/src/unsupported/<slice>.rs`, `crates/platform/src/unsupported/<slice>_*.rs` | that slice |
| `crates/platform/src/slices/<slice>.rs` | that slice |
| `site/pages/docs/**` for the slice's own pages | that slice |

Every file not listed belongs to the slice whose scope it serves; when in doubt, ask the app owner before editing. Existing platform files under `crates/platform/src/macos/` that are not slice files (`app.rs`, `window.rs`, `webview.rs`, `runtime.rs` and so on) are app files: a slice adds new behaviour as `impl App` blocks and helpers in its own `macos/<slice>.rs` or `macos/<slice>_*.rs`, with the matching unsupported fallback in `unsupported/<slice>.rs` returning `unsupported_on_platform`.

### What each slice gets

- `crates/orbweave/src/commands/<slice>/mod.rs` with:
  - `pub struct State` (stored as `browser.<slice>`);
  - `pub fn groups() -> Vec<Group>` and `pub fn commands() -> Vec<Command>` that `catalogue.rs` assembles;
  - hooks `on_start`, `on_event`, `on_platform` (and for browse and page the dialog, permission and file chooser hooks; for surfaces `on_quit`).
- `crates/platform/src/slices/<slice>.rs` with an empty `<Slice>Event` enum, carried by `Event::<Slice>(..)` and delivered to `on_platform`. Add variants there for platform callbacks the slice needs.
- `crates/platform/src/macos/<slice>.rs` and `crates/platform/src/unsupported/<slice>.rs` with an empty `impl super::App {}`.
- `crates/orbweave/tests/e2e_<slice>.rs`.
- `crates/core/src/settings_<slice>.rs` (browse, page, env) for the slice's settings section; data owns the `Settings` struct itself.

### Adding a command

1. Pick the id from the catalogue below. Ids are dotted lowercase words; the MCP tool name is the id with dots turned into underscores; the CLI path is the id split at the dots.
2. In `commands/<slice>/`, write a `CommandSpec` and a handler `fn(&mut Ctx<'_>, Value, Responder)`, and return `Command::new(spec, handler)` from `commands()`. Add `.with_text(fn(&Value) -> String)` for the human text output; without it the CLI prints pretty JSON.
3. Parameter names are lowerCamelCase (`waitUntil`, `maxChars`); the CLI flag is kebab case (`--wait-until`). A required target is positional; an optional target is a flag (`--target @e12`, `--within @e10`). A single required scalar is positional (`fill label:Email ada@example.com`). Arrays and booleans are flags. Screenshots take `--output <file>.jpg` and default to JPEG.
4. Register any new group in `groups()`.
5. Set `permission` from the catalogue. Never give an agent-reachable command `Admin` unless it is meant for the user only.
6. Answer through the responder exactly once. Long work keeps the responder and finishes from a waiter, a timer or a `Reply` callback.
7. Add unit tests next to the code and an e2e test in `tests/e2e_<slice>.rs`. `tests/catalogue.rs` fails when a registered id is missing from this document or sits in another slice.

### Writing an e2e test

```rust
#![cfg(target_os = "macos")]

mod support;

use support::{Browser, Fixture};

#[test]
fn opening_a_page_returns_its_title() {
    let fixture = Fixture::start();
    let browser = Browser::launch();
    let opened = browser.json(&["tab", "open", &fixture.url("/page/hello")]);
    assert_eq!(opened["title"], "hello");
}
```

- `Fixture::start()` serves `/`, `/page/<name>` (title `<name>`) and `/form` on `127.0.0.1` with `orbweave-net`. Add routes in your own test file by building a `Router` the same way.
- `Browser::launch()` runs the real binary with a fresh temporary data directory, `ORBWEAVE_HIDDEN=1` and `ORBWEAVE_WATCH_PID`, waits for a live `endpoint.json`, and kills the browser on drop. Launches are serialized inside a test binary.
- `browser.cli(&[...])` returns status, stdout and stderr; `browser.json(&[...])` adds `--json`, asserts success and parses stdout; `browser.mcp(&[...flags], &[requests])` drives `orbweave mcp`.
- CLI calls from tests are agent calls (no terminal), so they go through policy like a real agent.

## Fixed decisions

- Agent access per Space is `off`, `read_only` or `full` (default `full`), serialized in exactly those words. Confirm sensitive is on by default.
- Permission classes are `Read`, `Interact`, `Navigate`, `Manage`, `Sensitive` and `Admin`. Only `Sensitive` goes through approval. `Admin` is never granted to agents.
- Agent controls on the CLI: `orbweave agents list`, `orbweave agents stop --all`, `orbweave agents token rotate`.
- Skills install to `~/.agents/skills/orbweave/` (shared by agents that read it) and `~/.claude/skills/orbweave/`.
- MCP core profile: `session_info`, `tabs_list`, `tab_open`, `tab_close`, `navigate`, `read`, `snapshot`, `find`, `act`, `form_fill`, `auth_login`, `screenshot`, `wait_for`, `run`, `parallel`, `ask_human`, `handoff`, `events_wait`, `evaluate`, `tools_enable`. Packs: `forms`, `network`, `recording`, `macros`, `watchers`, `storage`, `dev`, `multiagent`, `vault`.
- Linux encryption is libgcrypt AES-256-GCM with an AF_ALG fallback.
- The registry's built-in words `help`, `completions`, `mcp` and `version` stay reserved on the CLI. The `help` tool is answered by the built-in `orbweave help`; surfaces teaches parity that exception. `open` is the alias for `tab open`.

## Command catalogue

Every command the browser will have, with its owner. Profile is `core` for the 20 tools of the MCP core profile, a pack name for pack tools, and `full` for the rest. Source names the documentation that defines the command: `tools <area> <phase>` is a row of the agent tool reference; other names are pages of the user guide.

| Slice | Commands |
|---|---|
| browse | 92 |
| data | 52 |
| surfaces | 30 |
| page | 85 |
| env | 45 |
| total | 304 |

### browse (92 commands)

| Registry id | Permission | CLI | MCP tool | Profile | Source |
|---|---|---|---|---|---|
| `app.quit` | Admin | `orbweave app quit` | `app_quit` | full | safety |
| `archive.restore` | Manage | `orbweave archive restore` | `archive_restore` | full | tab-lifecycle |
| `archive.search` | Read | `orbweave archive search` | `archive_search` | full | tools B P2 |
| `boost.add` | Admin | `orbweave boost add` | `boost_add` | full | command-bar |
| `boost.off` | Admin | `orbweave boost off` | `boost_off` | full | command-bar |
| `boost.on` | Admin | `orbweave boost on` | `boost_on` | full | command-bar |
| `boosts.list` | Read | `orbweave boosts list` | `boosts_list` | full | command-bar |
| `clipboard.copy` | Admin | `orbweave clipboard copy` | `clipboard_copy` | full | shortcuts |
| `download.open` | Admin | `orbweave download open` | `download_open` | full | downloads-history |
| `download.retry` | Manage | `orbweave download retry` | `download_retry` | full | downloads-history |
| `download.reveal` | Manage | `orbweave download reveal` | `download_reveal` | full | downloads-history |
| `downloads.clear` | Manage | `orbweave downloads clear` | `downloads_clear` | full | downloads-history |
| `downloads.show` | Manage | `orbweave downloads show` | `downloads_show` | full | downloads-history |
| `engine.add` | Admin | `orbweave engine add` | `engine_add` | full | search-engines |
| `engine.remove` | Admin | `orbweave engine remove` | `engine_remove` | full | search-engines |
| `engine.set` | Admin | `orbweave engine set` | `engine_set` | full | search-engines |
| `engines.list` | Read | `orbweave engines list` | `engines_list` | full | search-engines |
| `favorite.add` | Manage | `orbweave favorite add` | `favorite_add` | full | sidebar |
| `favorite.remove` | Manage | `orbweave favorite remove` | `favorite_remove` | full | sidebar |
| `favorites.list` | Read | `orbweave favorites list` | `favorites_list` | full | sidebar |
| `find.close` | Read | `orbweave find close` | `find_close` | full | shortcuts |
| `find.in.page` | Read | `orbweave find in page` | `find_in_page` | full | tools W P2 |
| `find.next` | Read | `orbweave find next` | `find_next` | full | shortcuts |
| `find.previous` | Read | `orbweave find previous` | `find_previous` | full | shortcuts |
| `folder.collapse` | Manage | `orbweave folder collapse` | `folder_collapse` | full | sidebar |
| `folder.color` | Manage | `orbweave folder color` | `folder_color` | full | sidebar |
| `folder.create` | Manage | `orbweave folder create` | `folder_create` | full | sidebar |
| `folder.delete` | Manage | `orbweave folder delete` | `folder_delete` | full | sidebar |
| `folder.rename` | Manage | `orbweave folder rename` | `folder_rename` | full | sidebar |
| `group.close` | Manage | `orbweave group close` | `group_close` | full | sidebar |
| `group.create` | Manage | `orbweave group create` | `group_create` | full | tools B P1 |
| `history.clear` | Sensitive | `orbweave history clear` | `history_clear` | full | downloads-history |
| `history.nav` | Navigate | `orbweave history nav` | `history_nav` | full | tools B P0 |
| `history.search` | Read | `orbweave history search` | `history_search` | full | tools B P1 |
| `history.show` | Manage | `orbweave history show` | `history_show` | full | downloads-history |
| `library.show` | Manage | `orbweave library show` | `library_show` | full | shortcuts |
| `mute` | Manage | `orbweave mute` | `mute` | full | tools M P1 |
| `palette.open` | Manage | `orbweave palette open` | `palette_open` | full | command-bar |
| `peek` | Manage | `orbweave peek` | `peek` | full | tools A P1 |
| `peek.close` | Manage | `orbweave peek close` | `peek_close` | full | split-view |
| `peek.expand` | Manage | `orbweave peek expand` | `peek_expand` | full | split-view |
| `permission.respond` | Admin | `orbweave permission respond` | `permission_respond` | full | privacy |
| `reading.add` | Manage | `orbweave reading add` | `reading_add` | full | downloads-history |
| `reading.list` | Read | `orbweave reading list` | `reading_list` | full | downloads-history |
| `reading.mark` | Manage | `orbweave reading mark` | `reading_mark` | full | downloads-history |
| `reading.remove` | Manage | `orbweave reading remove` | `reading_remove` | full | downloads-history |
| `reading.show` | Manage | `orbweave reading show` | `reading_show` | full | downloads-history |
| `settings.show` | Manage | `orbweave settings show` | `settings_show` | full | shortcuts |
| `shortcuts.list` | Read | `orbweave shortcuts list` | `shortcuts_list` | full | shortcuts |
| `shortcuts.reset` | Admin | `orbweave shortcuts reset` | `shortcuts_reset` | full | shortcuts |
| `shortcuts.set` | Admin | `orbweave shortcuts set` | `shortcuts_set` | full | shortcuts |
| `shortcuts.unset` | Admin | `orbweave shortcuts unset` | `shortcuts_unset` | full | shortcuts |
| `sidebar.focus` | Manage | `orbweave sidebar focus` | `sidebar_focus` | full | sidebar |
| `sidebar.toggle` | Manage | `orbweave sidebar toggle` | `sidebar_toggle` | full | sidebar |
| `split.add` | Manage | `orbweave split add` | `split_add` | full | split-view |
| `split.close` | Manage | `orbweave split close` | `split_close` | full | split-view |
| `split.create` | Manage | `orbweave split create` | `split_create` | full | split-view |
| `split.focus.next` | Manage | `orbweave split focus next` | `split_focus_next` | full | split-view |
| `split.focus.previous` | Manage | `orbweave split focus previous` | `split_focus_previous` | full | split-view |
| `split.remove` | Manage | `orbweave split remove` | `split_remove` | full | split-view |
| `tab.archive` | Manage | `orbweave tab archive` | `tab_archive` | full | tab-lifecycle |
| `tab.copy.clean` | Admin | `orbweave tab copy clean` | `tab_copy_clean` | full | privacy |
| `tab.copy.markdown` | Admin | `orbweave tab copy markdown` | `tab_copy_markdown` | full | shortcuts |
| `tab.copy.url` | Admin | `orbweave tab copy url` | `tab_copy_url` | full | shortcuts |
| `tab.duplicate` | Manage | `orbweave tab duplicate` | `tab_duplicate` | full | shortcuts |
| `tab.goto` | Manage | `orbweave tab goto` | `tab_goto` | full | shortcuts |
| `tab.keep.awake` | Manage | `orbweave tab keep awake` | `tab_keep_awake` | full | tab-lifecycle |
| `tab.move` | Manage | `orbweave tab move` | `tab_move` | full | tools B P2 |
| `tab.next` | Manage | `orbweave tab next` | `tab_next` | full | shortcuts |
| `tab.pin` | Manage | `orbweave tab pin` | `tab_pin` | full | shortcuts |
| `tab.previous` | Manage | `orbweave tab previous` | `tab_previous` | full | shortcuts |
| `tab.print` | Sensitive | `orbweave tab print` | `tab_print` | full | shortcuts |
| `tab.reader` | Interact | `orbweave tab reader` | `tab_reader` | full | shortcuts |
| `tab.reopen` | Manage | `orbweave tab reopen` | `tab_reopen` | full | shortcuts |
| `tab.reset` | Manage | `orbweave tab reset` | `tab_reset` | full | shortcuts |
| `tab.save` | Sensitive | `orbweave tab save` | `tab_save` | full | shortcuts |
| `tab.sleep` | Manage | `orbweave tab sleep` | `tab_sleep` | full | tab-lifecycle |
| `tab.stop` | Interact | `orbweave tab stop` | `tab_stop` | full | shortcuts |
| `tab.translate` | Interact | `orbweave tab translate` | `tab_translate` | full | owner request |
| `tab.unpin` | Manage | `orbweave tab unpin` | `tab_unpin` | full | shortcuts |
| `tab.view.source` | Read | `orbweave tab view source` | `tab_view_source` | full | shortcuts |
| `tab.wake` | Manage | `orbweave tab wake` | `tab_wake` | full | tab-lifecycle |
| `tabs.sleep.others` | Manage | `orbweave tabs sleep others` | `tabs_sleep_others` | full | command-bar |
| `tasks.show` | Manage | `orbweave tasks show` | `tasks_show` | full | tab-lifecycle |
| `today.clear` | Manage | `orbweave today clear` | `today_clear` | full | shortcuts |
| `window.close` | Manage | `orbweave window close` | `window_close` | full | shortcuts |
| `window.fullscreen` | Manage | `orbweave window fullscreen` | `window_fullscreen` | full | shortcuts |
| `window.new` | Manage | `orbweave window new` | `window_new` | full | shortcuts |
| `window.quick` | Manage | `orbweave window quick` | `window_quick` | full | shortcuts |
| `zoom.in` | Manage | `orbweave zoom in` | `zoom_in` | full | shortcuts |
| `zoom.out` | Manage | `orbweave zoom out` | `zoom_out` | full | shortcuts |
| `zoom.reset` | Manage | `orbweave zoom reset` | `zoom_reset` | full | shortcuts |

### data (52 commands)

| Registry id | Permission | CLI | MCP tool | Profile | Source |
|---|---|---|---|---|---|
| `backup.code` | Admin | `orbweave backup code` | `backup_code` | full | backups |
| `backup.list` | Read | `orbweave backup list` | `backup_list` | full | backups |
| `backup.prune` | Sensitive | `orbweave backup prune` | `backup_prune` | full | backups |
| `backup.restore` | Sensitive | `orbweave backup restore` | `backup_restore` | full | backups |
| `backup.run` | Manage | `orbweave backup run` | `backup_run` | full | backups |
| `backup.schedule.list` | Read | `orbweave backup schedule list` | `backup_schedule_list` | full | backups |
| `backup.schedule.remove` | Sensitive | `orbweave backup schedule remove` | `backup_schedule_remove` | full | backups |
| `backup.schedule.set` | Sensitive | `orbweave backup schedule set` | `backup_schedule_set` | full | backups |
| `backup.status` | Read | `orbweave backup status` | `backup_status` | full | backups |
| `backup.sync` | Manage | `orbweave backup sync` | `backup_sync` | full | backups |
| `backup.target.add` | Sensitive | `orbweave backup target add` | `backup_target_add` | full | backups |
| `backup.target.remove` | Sensitive | `orbweave backup target remove` | `backup_target_remove` | full | backups |
| `backup.targets` | Read | `orbweave backup targets` | `backup_targets` | full | backups |
| `backup.verify` | Read | `orbweave backup verify` | `backup_verify` | full | backups |
| `data.clear` | Sensitive | `orbweave data clear` | `data_clear` | full | downloads-history |
| `data.clear.show` | Manage | `orbweave data clear show` | `data_clear_show` | full | downloads-history |
| `default.browser.remove` | Admin | `orbweave default browser remove` | `default_browser_remove` | full | install |
| `default.browser.set` | Admin | `orbweave default browser set` | `default_browser_set` | full | install |
| `default.browser.status` | Read | `orbweave default browser status` | `default_browser_status` | full | install |
| `import.arc` | Admin | `orbweave import arc` | `import_arc` | full | import |
| `import.brave` | Admin | `orbweave import brave` | `import_brave` | full | import |
| `import.chrome` | Admin | `orbweave import chrome` | `import_chrome` | full | import |
| `import.edge` | Admin | `orbweave import edge` | `import_edge` | full | import |
| `import.firefox` | Admin | `orbweave import firefox` | `import_firefox` | full | import |
| `import.list` | Read | `orbweave import list` | `import_list` | full | import |
| `import.safari` | Admin | `orbweave import safari` | `import_safari` | full | import |
| `import.show` | Admin | `orbweave import show` | `import_show` | full | import |
| `settings.choose` | Admin | `orbweave settings choose` | `settings_choose` | full | tab-lifecycle |
| `settings.get` | Read | `orbweave settings get` | `settings_get` | full | tab-lifecycle |
| `settings.reset` | Sensitive | `orbweave settings reset` | `settings_reset` | full | tab-lifecycle |
| `settings.set` | Sensitive | `orbweave settings set` | `settings_set` | full | tab-lifecycle |
| `site.data.clear` | Sensitive | `orbweave site data clear` | `site_data_clear` | storage | tools L P2 |
| `site.permissions` | Read | `orbweave site permissions` | `site_permissions` | full | privacy |
| `site.permissions.list` | Read | `orbweave site permissions list` | `site_permissions_list` | full | privacy |
| `site.permissions.reset` | Admin | `orbweave site permissions reset` | `site_permissions_reset` | full | privacy |
| `site.permissions.set` | Admin | `orbweave site permissions set` | `site_permissions_set` | full | privacy |
| `space.access` | Admin | `orbweave space access` | `space_access` | full | spaces |
| `space.create` | Manage | `orbweave space create` | `space_create` | full | tools B P1 |
| `space.delete` | Manage | `orbweave space delete` | `space_delete` | full | tools B P2 |
| `space.next` | Manage | `orbweave space next` | `space_next` | full | spaces |
| `space.previous` | Manage | `orbweave space previous` | `space_previous` | full | spaces |
| `space.reorder` | Manage | `orbweave space reorder` | `space_reorder` | full | spaces |
| `space.set` | Manage | `orbweave space set` | `space_set` | full | spaces |
| `space.switch` | Manage | `orbweave space switch` | `space_switch` | full | spaces |
| `spaces.list` | Read | `orbweave spaces list` | `spaces_list` | full | tools B P0 |
| `update.apply` | Admin | `orbweave update apply` | `update_apply` | full | updates (docs/updates.md) |
| `update.check` | Read | `orbweave update check` | `update_check` | full | updates (docs/updates.md) |
| `update.download` | Manage | `orbweave update download` | `update_download` | full | updates (docs/updates.md) |
| `update.rollback` | Admin | `orbweave update rollback` | `update_rollback` | full | updates (docs/updates.md) |
| `update.settings.get` | Manage | `orbweave update settings get` | `update_settings_get` | full | updates (docs/updates.md) |
| `update.settings.set` | Manage | `orbweave update settings set` | `update_settings_set` | full | updates (docs/updates.md) |
| `update.status` | Read | `orbweave update status` | `update_status` | full | updates (docs/updates.md) |

### surfaces (30 commands)

| Registry id | Permission | CLI | MCP tool | Profile | Source |
|---|---|---|---|---|---|
| `agents.list` | Read | `orbweave agents list` | `agents_list` | multiagent | tools U P2 |
| `agents.pause` | Admin | `orbweave agents pause` | `agents_pause` | full | shortcuts |
| `agents.resume` | Admin | `orbweave agents resume` | `agents_resume` | full | shortcuts |
| `agents.show` | Manage | `orbweave agents show` | `agents_show` | full | shortcuts |
| `agents.stop` | Admin | `orbweave agents stop` | `agents_stop` | full | shortcuts |
| `agents.take.over` | Admin | `orbweave agents take over` | `agents_take_over` | full | shortcuts |
| `agents.token.rotate` | Admin | `orbweave agents token rotate` | `agents_token_rotate` | full | safety |
| `approval.respond` | Admin | `orbweave approval respond` | `approval_respond` | full | safety |
| `approval.wait` | Read | `orbweave approval wait` | `approval_wait` | full | tools S P0 |
| `ask.human` | Read | `orbweave ask human` | `ask_human` | core | tools T P0 |
| `ask.respond` | Admin | `orbweave ask respond` | `ask_respond` | full | safety |
| `audit.read` | Read | `orbweave audit read` | `audit_read` | full | tools S P0 |
| `audit.show` | Admin | `orbweave audit show` | `audit_show` | full | safety |
| `capabilities` | Read | `orbweave capabilities` | `capabilities` | full | tools X P0 |
| `doctor` | Read | `orbweave doctor` | `doctor` | full | tools X P1 |
| `events.read` | Read | `orbweave events read` | `events_read` | watchers | tools R P1 |
| `events.wait` | Read | `orbweave events wait` | `events_wait` | core | tools R P0 |
| `handoff` | Read | `orbweave handoff` | `handoff` | core | tools T P0 |
| `handoff.done` | Admin | `orbweave handoff done` | `handoff_done` | full | safety |
| `help` | Read | `orbweave help` | `help` | full | tools X P1 |
| `notify` | Read | `orbweave notify` | `notify` | full | tools T P1 |
| `permissions.get` | Read | `orbweave permissions get` | `permissions_get` | full | tools S P0 |
| `skills.install` | Admin | `orbweave skills install` | `skills_install` | full | skills |
| `skills.uninstall` | Admin | `orbweave skills uninstall` | `skills_uninstall` | full | skills |
| `status.set` | Read | `orbweave status set` | `status_set` | full | tools T P1 |
| `tab.claim` | Manage | `orbweave tab claim` | `tab_claim` | multiagent | tools U P1 |
| `tab.release` | Manage | `orbweave tab release` | `tab_release` | multiagent | tools U P1 |
| `tab.transfer` | Manage | `orbweave tab transfer` | `tab_transfer` | multiagent | tools U P2 |
| `tools.enable` | Read | `orbweave tools enable` | `tools_enable` | core | tools X P1 |
| `wait.resume` | Read | `orbweave wait resume` | `wait_resume` | full | tools T P1 |

### page (85 commands)

| Registry id | Permission | CLI | MCP tool | Profile | Source |
|---|---|---|---|---|---|
| `a11y.audit` | Read | `orbweave a11y audit` | `a11y_audit` | dev | tools W P2 |
| `act` | Interact | `orbweave act` | `act` | core | tools E P0 |
| `archive.page` | Read | `orbweave archive page` | `archive_page` | full | tools D P2 |
| `auth.login` | Sensitive | `orbweave auth login` | `auth_login` | core | tools G P0 |
| `auth.status` | Read | `orbweave auth status` | `auth_status` | vault | tools G P1 |
| `ax.native` | Read | `orbweave ax native` | `ax_native` | dev | tools C P2 |
| `card.fill` | Sensitive | `orbweave card fill` | `card_fill` | vault | sessions-vault |
| `card.remove` | Admin | `orbweave card remove` | `card_remove` | full | sessions-vault |
| `card.reveal` | Admin | `orbweave card reveal` | `card_reveal` | full | sessions-vault |
| `card.save` | Admin | `orbweave card save` | `card_save` | full | sessions-vault |
| `cards.list` | Read | `orbweave cards list` | `cards_list` | vault | sessions-vault |
| `click` | Interact | `orbweave click` | `click` | full | tools E P0 |
| `console.read` | Read | `orbweave console read` | `console_read` | dev | tools J P0 |
| `describe` | Read | `orbweave describe` | `describe` | full | tools C P1 |
| `devtools.console` | Manage | `orbweave devtools console` | `devtools_console` | full | shortcuts |
| `devtools.open` | Manage | `orbweave devtools open` | `devtools_open` | dev | tools W P1 |
| `dialog.handle` | Interact | `orbweave dialog handle` | `dialog_handle` | full | tools J P0 |
| `dialog.policy` | Manage | `orbweave dialog policy` | `dialog_policy` | full | tools J P0 |
| `dismiss.overlays` | Interact | `orbweave dismiss overlays` | `dismiss_overlays` | full | tools E P1 |
| `drag` | Interact | `orbweave drag` | `drag` | full | tools E P1 |
| `errors.read` | Read | `orbweave errors read` | `errors_read` | dev | tools J P0 |
| `evaluate` | Interact | `orbweave evaluate` | `evaluate` | core | tools W P0 |
| `extract` | Read | `orbweave extract` | `extract` | full | tools C P1 |
| `extract.auto` | Read | `orbweave extract auto` | `extract_auto` | full | tools C P1 |
| `fill` | Interact | `orbweave fill` | `fill` | forms | tools E P0 |
| `find` | Read | `orbweave find` | `find` | core | tools C P0 |
| `form.describe` | Read | `orbweave form describe` | `form_describe` | forms | tools F P0 |
| `form.errors` | Read | `orbweave form errors` | `form_errors` | forms | tools F P1 |
| `form.fill` | Interact | `orbweave form fill` | `form_fill` | core | tools F P0 |
| `form.submit` | Interact | `orbweave form submit` | `form_submit` | forms | tools F P1 |
| `frames.list` | Read | `orbweave frames list` | `frames_list` | dev | tools C P1 |
| `highlight` | Interact | `orbweave highlight` | `highlight` | full | tools D P1 |
| `hover` | Interact | `orbweave hover` | `hover` | full | tools E P0 |
| `html` | Read | `orbweave html` | `html` | dev | tools C P1 |
| `http.auth` | Sensitive | `orbweave http auth` | `http_auth` | vault | tools G P1 |
| `init.script` | Sensitive | `orbweave init script` | `init_script` | dev | tools W P2 |
| `keyboard.type` | Interact | `orbweave keyboard type` | `keyboard_type` | full | terminal |
| `links` | Read | `orbweave links` | `links` | full | tools C P1 |
| `map` | Navigate | `orbweave map` | `map` | full | tools N P2 |
| `markdown` | Read | `orbweave markdown` | `markdown` | full | tools C P0 |
| `mouse.click` | Interact | `orbweave mouse click` | `mouse_click` | full | terminal |
| `mouse.wheel` | Interact | `orbweave mouse wheel` | `mouse_wheel` | full | terminal |
| `navigate` | Navigate | `orbweave navigate` | `navigate` | core | tools B P0 |
| `page.info` | Read | `orbweave page info` | `page_info` | full | tools C P0 |
| `parallel` | Navigate | `orbweave parallel` | `parallel` | core | tools N P0 |
| `passkey.agent` | Sensitive | `orbweave passkey agent` | `passkey_agent` | vault | tools G P2 |
| `paste` | Interact | `orbweave paste` | `paste` | full | tools E P1 |
| `pdf` | Read | `orbweave pdf` | `pdf` | full | tools D P1 |
| `perf.metrics` | Read | `orbweave perf metrics` | `perf_metrics` | dev | tools W P2 |
| `permission.set` | Sensitive | `orbweave permission set` | `permission_set` | full | tools J P1 |
| `press` | Interact | `orbweave press` | `press` | full | tools E P0 |
| `profile.remove` | Manage | `orbweave profile remove` | `profile_remove` | forms | sessions-vault |
| `profile.set` | Manage | `orbweave profile set` | `profile_set` | forms | tools F P1 |
| `profiles.list` | Read | `orbweave profiles list` | `profiles_list` | forms | tools F P1 |
| `read` | Navigate | `orbweave read` | `read` | core | tools A P0 |
| `run` | Interact | `orbweave run` | `run` | core | tools N P0 |
| `screenshot` | Read | `orbweave screenshot` | `screenshot` | core | tools D P0 |
| `scroll` | Interact | `orbweave scroll` | `scroll` | full | tools E P0 |
| `search.text` | Read | `orbweave search text` | `search_text` | full | tools C P1 |
| `select` | Interact | `orbweave select` | `select` | forms | tools E P0 |
| `session.info` | Read | `orbweave session info` | `session_info` | core | tools A P0 |
| `set.checked` | Interact | `orbweave set checked` | `set_checked` | forms | tools E P0 |
| `snapshot` | Read | `orbweave snapshot` | `snapshot` | core | tools C P0 |
| `space.resolve` | Read | `orbweave space resolve` | `space_resolve` | full | tools A P1 |
| `tab.clone` | Navigate | `orbweave tab clone` | `tab_clone` | full | tools A P0 |
| `tab.close` | Manage | `orbweave tab close` | `tab_close` | core | tools B P0 |
| `tab.find` | Read | `orbweave tab find` | `tab_find` | full | tools B P0 |
| `tab.open` | Navigate | `orbweave tab open` | `tab_open` | core | tools B P0 |
| `tab.select` | Read | `orbweave tab select` | `tab_select` | full | tools B P0 |
| `tab.show` | Manage | `orbweave tab show` | `tab_show` | full | tools B P1 |
| `tabs.list` | Read | `orbweave tabs list` | `tabs_list` | core | tools B P0 |
| `text` | Read | `orbweave text` | `text` | full | tools C P0 |
| `type` | Interact | `orbweave type` | `type` | full | tools E P0 |
| `upload` | Sensitive | `orbweave upload` | `upload` | forms | tools E P0 |
| `vault.export` | Admin | `orbweave vault export` | `vault_export` | full | sessions-vault |
| `vault.fill` | Sensitive | `orbweave vault fill` | `vault_fill` | vault | tools G P0 |
| `vault.import` | Admin | `orbweave vault import` | `vault_import` | full | sessions-vault |
| `vault.list` | Read | `orbweave vault list` | `vault_list` | vault | tools G P0 |
| `vault.remove` | Admin | `orbweave vault remove` | `vault_remove` | full | sessions-vault |
| `vault.request` | Sensitive | `orbweave vault request` | `vault_request` | vault | tools G P1 |
| `vault.reveal` | Admin | `orbweave vault reveal` | `vault_reveal` | full | sessions-vault |
| `vault.save` | Sensitive | `orbweave vault save` | `vault_save` | vault | sessions-vault |
| `visual.diff` | Read | `orbweave visual diff` | `visual_diff` | full | tools D P2 |
| `wait.any` | Read | `orbweave wait any` | `wait_any` | full | tools H P1 |
| `wait.for` | Read | `orbweave wait for` | `wait_for` | core | tools H P0 |

### env (45 commands)

| Registry id | Permission | CLI | MCP tool | Profile | Source |
|---|---|---|---|---|---|
| `api.discover` | Read | `orbweave api discover` | `api_discover` | network | tools I P1 |
| `block` | Manage | `orbweave block` | `block` | network | tools I P0 |
| `caption` | Interact | `orbweave caption` | `caption` | recording | tools O P1 |
| `cookies.delete` | Sensitive | `orbweave cookies delete` | `cookies_delete` | storage | tools L P1 |
| `cookies.get` | Sensitive | `orbweave cookies get` | `cookies_get` | storage | tools L P1 |
| `cookies.set` | Sensitive | `orbweave cookies set` | `cookies_set` | storage | tools L P1 |
| `demo.mode` | Manage | `orbweave demo mode` | `demo_mode` | recording | tools O P1 |
| `download.cancel` | Manage | `orbweave download cancel` | `download_cancel` | full | tools K P2 |
| `download.wait` | Read | `orbweave download wait` | `download_wait` | full | tools K P0 |
| `downloads.keep` | Sensitive | `orbweave downloads keep` | `downloads_keep` | full | safety |
| `downloads.list` | Read | `orbweave downloads list` | `downloads_list` | full | tools K P0 |
| `emulate` | Manage | `orbweave emulate` | `emulate` | full | tools M P1 |
| `fetch` | Sensitive | `orbweave fetch` | `fetch` | network | tools I P1 |
| `file.read` | Read | `orbweave file read` | `file_read` | full | tools K P2 |
| `har.export` | Read | `orbweave har export` | `har_export` | network | tools I P2 |
| `indexeddb.dump` | Sensitive | `orbweave indexeddb dump` | `indexeddb_dump` | storage | tools L P2 |
| `macro.delete` | Manage | `orbweave macro delete` | `macro_delete` | full | skills |
| `macro.list` | Read | `orbweave macro list` | `macro_list` | full | skills |
| `macro.record.start` | Manage | `orbweave macro record start` | `macro_record_start` | macros | tools P P1 |
| `macro.record.stop` | Manage | `orbweave macro record stop` | `macro_record_stop` | macros | tools P P1 |
| `macro.run` | Interact | `orbweave macro run` | `macro_run` | macros | tools P P1 |
| `macro.save` | Manage | `orbweave macro save` | `macro_save` | macros | tools P P1 |
| `marker` | Interact | `orbweave marker` | `marker` | recording | tools O P2 |
| `network.capture` | Manage | `orbweave network capture` | `network_capture` | network | tools I P1 |
| `network.get` | Read | `orbweave network get` | `network_get` | network | tools I P1 |
| `network.log` | Read | `orbweave network log` | `network_log` | network | tools I P0 |
| `record.start` | Sensitive | `orbweave record start` | `record_start` | recording | tools O P1 |
| `record.stop` | Read | `orbweave record stop` | `record_stop` | recording | tools O P1 |
| `route` | Manage | `orbweave route` | `route` | network | tools I P2 |
| `session.fork` | Sensitive | `orbweave session fork` | `session_fork` | storage | tools A P1 |
| `shields.forget` | Sensitive | `orbweave shields forget` | `shields_forget` | full | privacy |
| `shields.site` | Sensitive | `orbweave shields site` | `shields_site` | full | privacy |
| `shields.status` | Read | `orbweave shields status` | `shields_status` | full | privacy |
| `shields.update` | Manage | `orbweave shields update` | `shields_update` | full | privacy |
| `storage.get` | Sensitive | `orbweave storage get` | `storage_get` | storage | tools L P1 |
| `storage.set` | Sensitive | `orbweave storage set` | `storage_set` | storage | tools L P1 |
| `storage.state.export` | Sensitive | `orbweave storage state export` | `storage_state_export` | storage | tools A P1 |
| `storage.state.import` | Sensitive | `orbweave storage state import` | `storage_state_import` | storage | tools A P1 |
| `throttle` | Manage | `orbweave throttle` | `throttle` | network | tools I P2 |
| `trace.start` | Sensitive | `orbweave trace start` | `trace_start` | full | cli |
| `trace.stop` | Read | `orbweave trace stop` | `trace_stop` | full | cli |
| `viewport.set` | Interact | `orbweave viewport set` | `viewport_set` | full | tools D P1 |
| `watch.create` | Manage | `orbweave watch create` | `watch_create` | watchers | tools Q P1 |
| `watch.delete` | Manage | `orbweave watch delete` | `watch_delete` | full | tools Q |
| `watch.list` | Read | `orbweave watch list` | `watch_list` | full | tools Q |
