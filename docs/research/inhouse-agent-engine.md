# In-house page automation engine (replacing Playwright and CDP clients)

Status: research and design, December 2026. Scope: the JavaScript runtime we inject into every page, the Rust driver that talks to it on WKWebView, WebView2 and WebKitGTK, and the native escape hatches for things page JavaScript cannot do. Dependency policy applies: only OS binding crates plus serde/serde_json. No wry, tao, tokio, playwright or any automation library.

API names below were checked against the local crate sources (`objc2-web-kit 0.3.2`, `objc2-app-kit 0.3.2`, `webview2-com-sys 0.39.1`, `webkit2gtk-sys 3.1.0`). Items marked **(verify)** are behaviours I am not certain about and that need a spike before we depend on them. The CLI is written as `browser` below; in the product it is `orbweave`.

---

## 1. Decisions at a glance

| Topic | Decision |
|---|---|
| Where the engine runs | One JS "agent" instance per frame, inside an isolated script world. A second, tiny "page shim" runs in the page (main) world only for things that must be observed there: fetch/XHR, console, `attachShadow`. |
| macOS isolation | `WKContentWorld::worldWithName("agent")`, `WKUserScript ... inContentWorld`, `callAsyncJavaScript:arguments:inFrame:inContentWorld:completionHandler:`. macOS 11.0+. |
| Windows isolation | Primary: CDP isolated world through `ICoreWebView2::CallDevToolsProtocolMethod` (`Page.addScriptToEvaluateOnNewDocument` with `worldName`, `Runtime.addBinding` with `executionContextName`, `Runtime.callFunctionOn`). In-process API, no remote debugging port, no CDP client library. Fallback: main-world closure with captured intrinsics (obscurity only). |
| Linux isolation | `webkit_user_script_new_for_world` (WebKitGTK 2.22+), `webkit_web_view_call_async_javascript_function` with `world_name` (2.40+). Target GTK3 `webkit2gtk-4.1` first; GTK4 `webkitgtk-6.0` lacks public input synthesis. |
| Cross-origin iframes | Each frame gets its own agent via all-frames user scripts. macOS: address frames with `WKFrameInfo` captured from `WKScriptMessage::frameInfo`. Windows: CDP target sessions (`Target.setAutoAttach` + `CallDevToolsProtocolMethodForSession`). Linux: relay through the parent agent with `postMessage`. Frame-to-iframe-element mapping uses one universal `postMessage` handshake. |
| Snapshot | Accessibility-style tree over the flat tree (open shadow roots, slots, same-origin frames inlined synchronously, cross-origin frames spliced by native). Stable refs from a `WeakMap<Element, string>`. Compact indented text format, viewport mode, and diff mode returned after every action. |
| Input | Default: synthetic DOM events from the agent world (fast, works in hidden tabs). Escalate to native trusted input when the action needs user activation, CSS `:hover`, real keyboard defaults, or when a post-action effect check sees nothing happen. |
| Native trusted input | macOS: `NSEvent` constructed with `mouseEventWithType...` / `keyEventWithType...` and sent straight to the `WKWebView` responder methods, plus `NSTextInputClient::insertText_replacementRange`. Windows: CDP `Input.dispatchMouseEvent`, `Input.dispatchKeyEvent`, `Input.insertText` (and `ICoreWebView2CompositionController::SendMouseInput` when composition hosting is used). Linux GTK3: `gdk_event_new` + `gtk_widget_event`. Never `SendInput`, `CGEventPost` or XTest: they move the real cursor. |
| Network | Page shim wraps `fetch`, `XMLHttpRequest`, `sendBeacon`, `WebSocket`, `EventSource`; agent reads `PerformanceObserver` resource entries; native signals where they exist (WebView2 `WebResourceRequested` / `WebResourceResponseReceived`). Network idle is computed in Rust. |
| Dialogs, file chooser, popups | Native delegates, never JS overrides: `WKUIDelegate`, `add_ScriptDialogOpening`, `script-dialog` / `run-file-chooser` signals. |
| Screenshots of elements | Agent returns a rect in top-level viewport CSS px, native captures (macOS `WKSnapshotConfiguration::setRect` captures just that rect; Windows CDP `Page.captureScreenshot` clip or `CapturePreview` + WIC crop; Linux `webkit_web_view_get_snapshot` + cairo sub-surface). |

---

## 2. Architecture

```
            Rust (UI thread)                              Web content process
+-------------------------------------------+   +-----------------------------------------+
| CommandRegistry (CLI / MCP / UI share it) |   |  frame N                                 |
|   page.snapshot, page.click, ...          |   |  +-----------------+  +---------------+  |
| Engine                                    |   |  | agent world     |  | page world    |  |
|   RefTable, FrameRegistry, Waiters        |<->|  |  agent.js       |  |  shim.js      |  |
|   NetworkLedger, ConsoleRing, DialogQueue |   |  |  (snapshot,     |  |  (fetch/XHR,  |  |
| PageDriver trait                          |   |  |   actions,      |  |   console,    |  |
|   mac::WkDriver / win::Wv2Driver /        |   |  |   markdown)     |  |   attachShadow)| |
|   gtk::WkGtkDriver                        |   |  +-----------------+  +---------------+  |
+-------------------------------------------+   +-----------------------------------------+
```

* `agent.js` and `shim.js` are plain ES2020 files in the repo, minified at build time by our own tiny build step (or shipped unminified; ~40 KB is fine), embedded with `include_str!`. Native prepends a per-tab config literal: `const __CFG = {nonce:"...", tab:"t3", world:"agent"};`. The nonce comes from OS randomness (`SecRandomCopyBytes`, `BCryptGenRandom`, `getrandom(2)`).
* All calls are request/response with a numeric id. Rust is single-threaded on the UI thread (all three webviews require it); completion is callback based with our own small oneshot future type, no async runtime.

### 2.1 Driver trait (Rust)

```rust
pub struct FrameKey(pub u32);

pub enum EvalError { FrameGone, Timeout, Js { message: String, stack: Option<String> }, Bridge(String) }

pub trait PageDriver {
    fn call_agent(&self, frame: FrameKey, method: &str, args: serde_json::Value,
                  done: Box<dyn FnOnce(Result<serde_json::Value, EvalError>)>);
    fn snapshot_png(&self, clip_css: Option<RectF>, done: Box<dyn FnOnce(Result<Vec<u8>, String>)>);
    fn native_mouse(&self, ev: MouseInput) -> Result<(), String>;
    fn native_key(&self, ev: KeyInput) -> Result<(), String>;
    fn native_insert_text(&self, text: &str) -> Result<(), String>;
    fn arm_file_chooser(&self, paths: Vec<std::path::PathBuf>);
    fn arm_dialog_policy(&self, policy: DialogPolicy);
}

pub struct MouseInput { pub kind: MouseKind, pub x_css: f64, pub y_css: f64, pub button: Button, pub click_count: u8, pub modifiers: Modifiers, pub wheel: (f64, f64) }
pub enum MouseKind { Move, Down, Up, Wheel }
pub struct KeyInput { pub kind: KeyKind, pub key: String, pub code: String, pub text: Option<String>, pub modifiers: Modifiers, pub mac_keycode: u16, pub windows_vk: u16, pub gdk_keyval: u32 }
```

Agent method set (JSON in, JSON out): `hello`, `snapshot`, `resolve`, `actionable`, `click`, `fill`, `type`, `press`, `select`, `check`, `hover`, `drag`, `scroll`, `setFiles`, `rect`, `markdown`, `waitFor`, `frameHandshake`, `eval`.

---

## 3. Injection and isolation per platform

### 3.1 macOS (WKWebView), minimum macOS 11.0

| Need | API (objc2 name) | Min |
|---|---|---|
| Agent world | `WKContentWorld::worldWithName(&NSString, mtm)` | 11.0 |
| Page world (shim) | `WKContentWorld::pageWorld(mtm)` | 11.0 |
| Inject at document start, all frames | `WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(src, WKUserScriptInjectionTime::AtDocumentStart, false, world)` then `WKUserContentController::addUserScript` | 11.0 |
| Agent to native (with reply) | `WKUserContentController::addScriptMessageHandlerWithReply_contentWorld_name` (JS: `window.webkit.messageHandlers.agent.postMessage(x)` returns a Promise) | 11.0 |
| Shim to native | `addScriptMessageHandler_contentWorld_name(handler, pageWorld, "t_<nonce>")` | 11.0 |
| Native to agent in a frame | `WKWebView::callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(body, Some(&NSDictionary), Some(&WKFrameInfo), &world, block)` | 11.0 |
| Frame handle | `WKScriptMessage::frameInfo()` gives `Retained<WKFrameInfo>`; `WKFrameInfo::isMainFrame()`, `securityOrigin()`, `request()` | 11.0 |

Notes:

* The user script must be added to the `WKUserContentController` of the shared `WKWebViewConfiguration` before the view is created, so it runs in every new document, background tabs included.
* `callAsyncJavaScript` wraps the body as an async function: write `return await __agent.dispatch(method, args)`. Arguments arrive as JS values from the `NSDictionary` (NSString, NSNumber, NSArray, NSDictionary, NSNull). Return values come back as `NSString/NSNumber/NSArray/NSDictionary/NSNull`; we return one JSON string to avoid converting nested Cocoa collections.
* If the frame navigated away, the completion error is `WKErrorDomain` code `WKErrorJavaScriptInvalidFrameTarget` (macOS 11). Map to `EvalError::FrameGone` and drop the frame from the registry.
* Isolation quality: strong. The agent world has its own globals and prototypes; page monkey patches of `Element.prototype`, `JSON`, `Array.prototype` etc. do not affect it. The DOM is shared, events dispatched by the agent are visible to page listeners (with `isTrusted === false`).

### 3.2 Windows (WebView2)

**Option B (recommended): CDP isolated world through the in-process API.** `ICoreWebView2::CallDevToolsProtocolMethod(methodName, parametersAsJson, handler)` and `GetDevToolsProtocolEventReceiver(eventName)` are part of the base `ICoreWebView2` interface. This is an OS webview API, not a dependency, and needs no `--remote-debugging-port`.

Bootstrap per webview:

```text
1. Page.enable {}
2. Runtime.addBinding { name: "__agentPost", executionContextName: "agent" }   (verify: executionContextName is experimental)
3. Page.addScriptToEvaluateOnNewDocument { source: AGENT_JS, worldName: "agent", runImmediately: true }  (runImmediately: verify availability in the installed runtime)
4. ICoreWebView2::AddScriptToExecuteOnDocumentCreated(SHIM_JS)   (main world, all frames)
5. Target.setAutoAttach { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }
   -> Target.attachedToTarget gives sessionId per out-of-process iframe;
      repeat steps 1 to 3 on each session with ICoreWebView2_11::CallDevToolsProtocolMethodForSession(sessionId, ...)
```

* The agent calls `__agentPost(JSON.stringify({op:"hello", ...}))`. The `Runtime.bindingCalled` event payload includes `executionContextId`, so native learns the context id of each frame's agent world without `Runtime.enable`. Avoiding `Runtime.enable` matters because it is a widely used bot-detection signal (the `console.debug(errorWithGetter)` trick). This is the same technique the "patched Playwright" projects use.
* Native to agent: `Runtime.callFunctionOn { functionDeclaration: "function(m,a){return __agent.dispatch(m,a)}", executionContextId, arguments:[{value:m},{value:a}], awaitPromise:true, returnByValue:true }`. `Runtime.evaluate` with `contextId` also works.
* A world created with `worldName` gets a fresh context on each navigation; the hello handshake re-registers it.
* Bonus capabilities from the same channel: `DOM.setFileInputFiles`, `Page.captureScreenshot` with `clip`, `Input.*` trusted events, `DOM.getFrameOwner`, `DOM.describeNode { pierce: true }` for closed shadow roots.

**Option A (fallback): main-world closure.** `AddScriptToExecuteOnDocumentCreated` runs before page scripts, in all frames. The IIFE captures pristine intrinsics first (`Function.prototype.call`, `Reflect.apply`, `WeakMap`, `Map`, `JSON.stringify`, property descriptors for `Node.prototype.childNodes`, `Element.prototype.getAttribute`, `EventTarget.prototype.dispatchEvent`, the `value` setters, `document.createTreeWalker`, ...), keeps all state in closure variables, and listens on `window.chrome.webview.addEventListener("message", ...)` for commands sent with `ICoreWebView2::PostWebMessageAsJson` (or `ICoreWebView2Frame2::PostWebMessageAsJson` for frames). Limits: the page also receives every `chrome.webview` message, can read the command stream, can spoof replies, and can detect the agent. Use it only if CDP is unavailable (for example, a managed policy disabling DevTools: `DeveloperToolsAvailability` policy; **verify** whether that policy also blocks `CallDevToolsProtocolMethod`).

Relevant WebView2 interfaces and approximate SDK versions (verify exact numbers when pinning `webview2-com`):

| API | Interface | SDK |
|---|---|---|
| `AddScriptToExecuteOnDocumentCreated`, `ExecuteScript`, `CallDevToolsProtocolMethod`, `add_WebMessageReceived`, `add_ScriptDialogOpening`, `CapturePreview` | `ICoreWebView2` | 1.0.622+ |
| `add_FrameCreated` (first-level iframes) | `ICoreWebView2_4` | 1.0.705 |
| `ICoreWebView2Frame2::ExecuteScript`, `PostWebMessageAsJson`, `add_WebMessageReceived` | `ICoreWebView2Frame2` | 1.0.1072 |
| `CallDevToolsProtocolMethodForSession` | `ICoreWebView2_11` | 1.0.1245 |
| `ExecuteScriptWithResult` | `ICoreWebView2_21` | 1.0.2210 |
| Nested `add_FrameCreated` | `ICoreWebView2Frame7` | ~1.0.2420 |
| `SendMouseInput`, `SendPointerInput` | `ICoreWebView2CompositionController` | 1.0.774 |

### 3.3 Linux (WebKitGTK)

| Need | API | Min |
|---|---|---|
| Agent script in named world, all frames | `webkit_user_script_new_for_world(src, WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES, WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START, "agent", NULL, NULL)` + `webkit_user_content_manager_add_script` | 2.22 |
| Shim in default world | `webkit_user_script_new(...)` | 2.6 |
| Agent to native | `webkit_user_content_manager_register_script_message_handler_in_world(ucm, "agent", "agent")` (2.22); with reply: `..._register_script_message_handler_with_reply(ucm, name, world)` (2.40) | 2.22 / 2.40 |
| Native to agent | `webkit_web_view_call_async_javascript_function(view, body, len, args GVariant a{sv}, "agent", source_uri, cancellable, cb, data)` + `_finish` returning `JSCValue` | 2.40 |
| Older fallback | `webkit_web_view_run_javascript_in_world` (deprecated in 2.40) | 2.22 |

Gap: the UI-process API has no "evaluate in frame X". Options:

1. **Relay (v1, recommended):** native always calls the main-frame agent; it forwards to child agents with `postMessage` along the frame chain (section 8.3). Child agents reply directly to native through their own `window.webkit.messageHandlers.agent` (the handler exists in subframes of the same world; **verify**), including their `frameKey` in the payload because GTK script messages carry no frame info.
2. **Web process extension (v2):** a Rust `cdylib` loaded via `webkit_web_context_set_web_extensions_directory` (GTK3) or `webkit_web_context_set_web_process_extensions_directory` (6.0). It gets `WebKitWebPage`, iterates frames, and calls `webkit_frame_get_js_context_for_script_world`. More work, more power (also gives `send-request` for network logging).

Requires WebKitGTK 2.40 for the clean path (Ubuntu 22.04 backports ship 2.44+; Debian 12 ships 2.44+ via security updates; verify per distro).

### 3.4 Agent bootstrap (all platforms)

```js
(() => {
  if (globalThis.__agent) return;
  const CFG = __CFG;
  const W = { WeakMap, Map, WeakRef, JSON, Math, Date, Promise, Set };
  const post = (() => {
    if (globalThis.webkit?.messageHandlers?.agent) {
      const h = webkit.messageHandlers.agent;
      return (msg) => h.postMessage(W.JSON.stringify(msg));
    }
    if (typeof __agentPost === "function") return (msg) => __agentPost(W.JSON.stringify(msg));
    throw new Error("no bridge");
  })();

  const agent = {
    frameKey: null, epoch: 0,
    async dispatch(method, args) {
      const fn = METHODS[method];
      if (!fn) throw new Error("unknown method " + method);
      return W.JSON.stringify(await fn(args ?? {}));
    },
  };
  Object.defineProperty(globalThis, "__agent", { value: agent });

  const hello = () => post({ op: "hello", tab: CFG.tab, url: location.href, top: window === top, ready: document.readyState });
  hello();
  document.addEventListener("DOMContentLoaded", () => post({ op: "dom", url: location.href }), { once: true });
})();
```

In an isolated world `__agent` lives on the agent world's global only; the page cannot see it. Native answers `hello` (macOS reply handler, GTK reply handler, or Windows by calling `setFrameKey` back) with `{frameKey, epoch}`.

---

## 4. Element refs

Goals: short (2 to 4 chars), stable across snapshots while the element lives, never reused within a document, rejected cleanly when stale.

```js
const refOf = new W.WeakMap();
const elOf = new W.Map();
let seq = 0;
function ref(el) {
  let r = refOf.get(el);
  if (!r) {
    r = agent.prefix + "e" + (++seq);
    refOf.set(el, r);
    elOf.set(r, { w: new W.WeakRef(el), fp: fingerprint(el) });
  }
  return r;
}
function deref(r) {
  const rec = elOf.get(r);
  if (!rec) throw err("unknown_ref", r);
  const el = rec.w.deref();
  if (el && el.isConnected) return el;
  const again = refind(rec.fp);
  if (again) return again;
  throw err("stale_ref", r + " is detached; take a new snapshot");
}
```

* `prefix` is `""` for the main frame and `"f3"` for frame key 3, so frame refs look like `f3e12`. Native routes a ref to its frame by prefix.
* `epoch` increments per document (each new agent instance). Snapshots print the epoch; native rejects a ref from an older epoch with `stale_ref` before calling into JS.
* `fingerprint(el)` = `{role, name, landmarkPath, nth}`, where `nth` is the index among elements with the same role and name under the same nearest landmark. `refind` recomputes it for candidates of that role and returns a match only if exactly one exists. This rescues the common React case where a re-render replaced the node. The response then says `e6 re-resolved to e44`.
* `elOf` holds `WeakRef`s; prune dead entries every 500 refs.
* WebView2 option A has no `WeakRef` worry (Chromium has it); `WeakRef` in Safari is 14.1+, fine for macOS 11+ with updated Safari (WKWebView follows the installed Safari version).

---

## 5. Roles and accessible names (compact HTML-AAM and accname 1.2)

### 5.1 Implicit role table (subset that matters for agents)

```js
const IMPLICIT = {
  a: (e) => (e.hasAttribute("href") ? "link" : null),
  area: (e) => (e.hasAttribute("href") ? "link" : null),
  article: () => "article", aside: () => "complementary",
  button: () => "button", details: () => "group", summary: () => "button",
  dialog: () => "dialog", fieldset: () => "group", figure: () => "figure",
  footer: (e) => (inSectioning(e) ? null : "contentinfo"),
  header: (e) => (inSectioning(e) ? null : "banner"),
  form: (e) => (hasName(e) ? "form" : null),
  section: (e) => (hasName(e) ? "region" : null),
  h1: () => "heading", h2: () => "heading", h3: () => "heading", h4: () => "heading", h5: () => "heading", h6: () => "heading",
  hr: () => "separator", img: (e) => (e.getAttribute("alt") === "" ? "presentation" : "img"),
  input: inputRole, li: () => "listitem", main: () => "main", menu: () => "list",
  meter: () => "meter", nav: () => "navigation", ol: () => "list", ul: () => "list",
  optgroup: () => "group", option: () => "option", output: () => "status",
  progress: () => "progressbar", search: () => "search",
  select: (e) => (e.multiple || e.size > 1 ? "listbox" : "combobox"),
  table: () => "table", tbody: () => "rowgroup", thead: () => "rowgroup", tfoot: () => "rowgroup",
  td: () => "cell", th: thRole, tr: () => "row", textarea: () => "textbox",
  dt: () => "term", dd: () => "definition", iframe: () => "iframe",
};
function inputRole(e) {
  const t = (e.getAttribute("type") || "text").toLowerCase();
  if (t === "hidden") return null;
  if (["button", "submit", "reset", "image"].includes(t)) return "button";
  if (t === "checkbox") return "checkbox";
  if (t === "radio") return "radio";
  if (t === "range") return "slider";
  if (t === "number") return "spinbutton";
  if (t === "search") return e.hasAttribute("list") ? "combobox" : "searchbox";
  if (["text", "email", "tel", "url", ""].includes(t)) return e.hasAttribute("list") ? "combobox" : "textbox";
  if (t === "password") return "textbox";
  return "textbox";
}
function roleOf(e) {
  const explicit = e.getAttribute("role");
  if (explicit) {
    const first = explicit.trim().split(/\s+/)[0];
    if ((first === "none" || first === "presentation") && isFocusable(e)) return IMPLICIT[e.localName]?.(e) ?? null;
    return first;
  }
  if (e.isContentEditable && e.contentEditable !== "inherit") return "textbox";
  return IMPLICIT[e.localName]?.(e) ?? null;
}
```

`password` is marked `textbox` with a `secret` flag; its value is never printed.

### 5.2 Accessible name (compact)

Steps from accname 1.2, in order, with the rarely relevant branches dropped (CSS generated content is included via `::before`/`::after` only when cheap: skipped in v1).

```js
const NAME_FROM_CONTENT = new W.Set(["button","cell","checkbox","columnheader","gridcell","heading","link",
  "menuitem","menuitemcheckbox","menuitemradio","option","radio","row","rowheader","switch","tab",
  "tooltip","treeitem","listitem","term","legend","caption"]);

function accName(el, role) {
  return clamp(norm(nameOf(el, role, { visited: new W.Set(), top: true, viaRef: false })), 120);
}

function nameOf(el, role, ctx) {
  if (ctx.visited.has(el)) return "";
  ctx.visited.add(el);
  if (!ctx.viaRef && isHidden(el)) return "";
  const lb = !ctx.viaRef && el.getAttribute("aria-labelledby");
  if (lb) {
    const root = el.getRootNode();
    const parts = lb.split(/\s+/).map((id) => root.getElementById?.(id) ?? document.getElementById(id))
      .filter(Boolean).map((n) => nameOf(n, roleOf(n), { ...ctx, viaRef: true, top: false }));
    const s = norm(parts.join(" "));
    if (s) return s;
  }
  if (ctx.top || isEmbeddedControl(el)) {
    const v = embeddedValue(el, role);
    if (!ctx.top && v != null) return v;
  }
  const al = el.getAttribute("aria-label");
  if (al && al.trim()) return al;
  if (role !== "presentation" && role !== "none") {
    const n = nativeName(el, ctx);
    if (n) return n;
  }
  if (!ctx.top || NAME_FROM_CONTENT.has(role) || ctx.viaRef) {
    const t = textOfChildren(el, ctx);
    if (t) return t;
  }
  return el.getAttribute("title") || el.getAttribute("placeholder") || el.getAttribute("aria-placeholder") || "";
}

function nativeName(el, ctx) {
  const tag = el.localName;
  if (tag === "input" || tag === "textarea" || tag === "select" || tag === "meter" || tag === "progress" || tag === "output") {
    const t = (el.type || "").toLowerCase();
    if (["button","submit","reset"].includes(t)) return el.value || (t === "submit" ? "Submit" : t === "reset" ? "Reset" : "");
    if (t === "image") return el.alt || el.value || "Submit";
    const labels = el.labels ? [...el.labels] : [];
    if (labels.length) return labels.map((l) => textOfChildren(l, { ...ctx, skip: el })).join(" ");
    return "";
  }
  if (tag === "img" || tag === "area") return el.getAttribute("alt") || "";
  if (tag === "fieldset") { const lg = el.querySelector(":scope > legend"); return lg ? textOfChildren(lg, ctx) : ""; }
  if (tag === "table") { const c = el.querySelector(":scope > caption"); return c ? textOfChildren(c, ctx) : ""; }
  if (tag === "figure") { const c = el.querySelector(":scope > figcaption"); return c ? textOfChildren(c, ctx) : ""; }
  if (tag === "svg") { const t = el.querySelector(":scope > title"); return t ? t.textContent : ""; }
  if (tag === "iframe") return el.getAttribute("title") || "";
  return "";
}

function textOfChildren(el, ctx) {
  let out = "";
  for (const c of flatChildren(el)) {
    if (c === ctx.skip) continue;
    if (c.nodeType === 3) out += c.data;
    else if (c.nodeType === 1) {
      if (!ctx.viaRef && isHidden(c)) continue;
      const r = roleOf(c);
      const piece = isEmbeddedControl(c) ? (embeddedValue(c, r) ?? "") : nameOf(c, r, { ...ctx, top: false });
      out += isBlock(c) ? " " + piece + " " : piece;
    }
  }
  return out;
}
const norm = (s) => s.replace(/\s+/g, " ").trim();
const clamp = (s, n) => (s.length > n ? s.slice(0, n - 3) + "..." : s);
```

`embeddedValue` returns the current value for textbox (`el.value`), combobox (`selectedOptions[0]?.label`), slider/spinbutton (`aria-valuetext || aria-valuenow || value`), else `null`. `isBlock` uses `getComputedStyle(c).display` only when cheap (cache per element per snapshot). Accuracy target: matches Chromium's computed name on the common cases (labels, aria-label, aria-labelledby, button content, alt, title). Measure against Chromium's accessibility tree with a fixture corpus (section 20).

### 5.3 States printed

`disabled` (native disabled, inside `fieldset[disabled]` except first legend, or `aria-disabled=true`), `checked` / `mixed` (`.checked`, `.indeterminate`, `aria-checked`), `selected`, `expanded` / `collapsed` (`aria-expanded`, `<details open>`), `pressed` (`aria-pressed`), `required`, `readonly`, `invalid` (`aria-invalid` or `:invalid` after interaction via `el.matches(":user-invalid")` where supported), `focused` (deep `document.activeElement` through shadow roots), heading `level`, `href` for links (path-relative to the page origin to save tokens), value `="..."` for fields (passwords print `=***`).

---

## 6. Snapshot traversal

### 6.1 Flat tree walk

```js
function* flatChildren(node) {
  if (node.nodeType === 1) {
    const sr = openRoot(node);
    if (sr) { yield* sr.childNodes; return; }
    if (node.localName === "slot") {
      const a = node.assignedNodes();
      if (a.length) { yield* a; return; }
    }
  }
  yield* node.childNodes;
}
function openRoot(el) { return el.shadowRoot || forcedRoots.get(el) || null; }
```

### 6.2 Pruning and node classes

For each element, in this order:

1. Skip `script, style, noscript, template, head, meta, link`.
2. Hidden: `el.checkVisibility({ visibilityProperty: true, contentVisibilityAuto: true })` when available (Chromium 121+ for these option names, Safari 17.4+); fallback: `getComputedStyle(el).display === "none"`, `visibility` hidden or collapse, zero-size box with no visible descendants, `hidden` attribute, `aria-hidden="true"`, `inert`. `aria-hidden` subtrees are skipped unless they contain the focused element.
3. Interactive: role in an interactive set, or `tabindex >= 0`, or has `onclick` attribute, or `cursor: pointer` computed style on an element whose parent is not also pointer (the "div with a click handler" heuristic; Playwright MCP does not do this, Browser Use does; keep it, it pays off on SPAs), or `contenteditable`.
4. Structural roles kept: landmarks, `heading`, `list` (prints child count), `table`/`row`/`cell` (compact grid form), `dialog`, `alert`, `group` with a name, `img` with a name, `iframe`.
5. Everything else (generic `div`/`span`): not printed; children are hoisted to the parent. Adjacent text runs merge into one quoted text line, truncated at 160 chars (option `--text full`).

Limits (defaults, all overridable): max 1500 lines, max depth 40, lists longer than 25 items print the first 20 then `(+137 more listitem)`, tables longer than 30 rows likewise. When the budget is exceeded the snapshot ends with `(truncated: 412 nodes omitted, use --viewport or --root e12)`.

### 6.3 Viewport mode

`snapshot({mode: "viewport"})` prints only nodes whose `getBoundingClientRect()` intersects `[0,0,innerWidth,innerHeight]` (expanded by 100 px), plus their ancestors on the path (landmarks, dialogs) so structure stays readable. At the end it summarizes what is outside: `below: 3 buttons, 22 links, 4 textboxes | above: 1 heading`. Use `IntersectionObserver` only for long-lived watching; for one-shot snapshots synchronous rects are simpler and fast enough (rect reads force one layout, then reads are cached until the next mutation).

### 6.4 Performance budget

On a 5,000-element page the walk should take under 30 ms in JavaScriptCore. Main costs are `getComputedStyle` and rects: compute them lazily only for candidate nodes (after role and tag checks), and cache in a per-snapshot `Map`. No `MutationObserver` incremental tree in v1: full recompute plus a diff against the previous snapshot is simpler and fast enough. Revisit if profiling says otherwise.

---

## 7. Snapshot text format

### 7.1 Full snapshot example

```
# t3 ep7 #42 "Checkout - Acme" https://shop.example/checkout vp1280x720 y340/2400 focus=e3
banner
 e1 link "Acme" /
 search
  e2 searchbox "Search products"
navigation "Main"
 list 4
  e7 link "Women" /w
  e8 link "Men" /m
  e9 link "Sale" /sale
  e10 link "Help" /help
main
 h1 "Checkout"
 h2 "Shipping address"
 e3 textbox "Full name" ="Ada Lovelace" focused
 e4 combobox "Country" ="India" opts=5
 e5 checkbox "Save this address" checked
 group "Delivery speed"
  e11 radio "Standard (free)" checked
  e12 radio "Express (+$9)"
 "Orders placed before 2pm ship today."
 e6 button "Continue to payment" disabled
 iframe f2 "Secure card payment" x-origin pay.example
  f2e1 textbox "Card number" required
  f2e2 textbox "MM / YY" required
  f2e3 textbox "CVC" required
contentinfo
 list 12 collapsed e30
# below: 2 buttons, 14 links
```

Grammar per line: `<indent><ref>? <role-or-hN> "<name>"? <value>? <states...> <href>?`. One space of indent per level (indentation is the cheapest structure marker in BPE tokenizers). Roles keep ARIA spelling so the model's prior knowledge applies; headings print as `h1`..`h6`. Strings are JSON-escaped only when they contain `"` or newlines.

Rough token cost: 5 to 9 tokens per line, so 150 to 400 lines (a typical app page) is 1.5k to 3.5k tokens. Compared with the YAML style (`- button "Continue" [ref=e6] [disabled]`) this saves the `- `, brackets and `ref=` per line; estimate 25 to 35 percent fewer tokens (measure with the benchmarking plan).

### 7.2 Diff snapshot (returned after every action)

```
# t3 ep7 #43 since #42
~ e3 textbox "Full name" ="Ada L" focused
~ e6 button "Continue to payment"
+ e31 alert "Card number is incomplete" in main after e6
- e12
```

* `~` changed (role, name, value, or states differ), `+` added with an anchor (`in <parent-ref-or-landmark> after <sibling-ref>`), `-` removed.
* Header carries the previous and new snapshot numbers. Native keeps the last snapshot per tab (map `ref -> {sig, parent, prevSibling}`); diff computation happens in JS against the copy stored in the agent world (same document) or in Rust when the epoch changed (navigation: the response is a full snapshot with `# navigated` in the header).
* If the diff exceeds 40 percent of the full snapshot's size, send the full snapshot instead.
* Diffs ignore pure text churn (timers, tickers) for nodes that are not interactive, unless `--text-changes` is set.

### 7.3 Interaction with refs on non-interactive nodes

Interactive nodes always get refs. Headings, images, named regions, dialogs, alerts, table cells get refs only with `--refs all` (useful for screenshots and assertions). Text lines never get refs; `page.find_text "Orders placed"` returns the nearest ref.

---

## 8. Iframes

### 8.1 Same-origin frames

Same-origin child frames have their own agent instance (the user script runs in all frames), and in the same world the parent agent can reach the child's agent global directly: `iframe.contentWindow.__agent` (agent world globals of same-origin frames are mutually reachable within the world; **verify** on WebKit and on CDP worlds, it is the documented behaviour for Chromium extension isolated worlds). The parent calls `child.__agent.snapshotSync(opts)` and inlines the result. One native round trip, refs owned by the child (prefix `f<k>`), events created in the child's realm.

If the child agent is not there yet (frame still loading, or `about:blank` / `srcdoc` frames where user scripts may not run; **verify** WebKit behaviour for `about:blank` children), the parent walks `iframe.contentDocument` itself and assigns refs in its own namespace.

### 8.2 Cross-origin frames

The parent prints a placeholder `iframe f2 "title" x-origin host`, and native splices the child snapshot at that line. Native needs (a) a way to call the child agent and (b) the mapping from child frame to the `<iframe>` element in the parent.

(a) Calling the child:

* macOS: child agent `hello` arrives via `WKScriptMessage`, whose `frameInfo()` we keep in the `FrameRegistry` as `Retained<WKFrameInfo>`. Later calls use `callAsyncJavaScript...inFrame: Some(&frame_info)`.
* Windows: OOPIFs are separate CDP targets; `Target.attachedToTarget` gives a `sessionId`; the agent `hello` arrives on that session's `Runtime.bindingCalled` with `executionContextId`. Calls use `CallDevToolsProtocolMethodForSession(sessionId, "Runtime.callFunctionOn", ...)`. Same-site cross-origin frames may share the parent process; they then appear as separate execution contexts in the same session (still fine).
* Linux: relay through the parent (8.3).

(b) Mapping, universal handshake:

```js
METHODS.frameHandshake = ({}) => {
  const out = [];
  for (const f of document.querySelectorAll("iframe, frame")) {
    let tok = frameTok.get(f);
    if (!tok) { tok = CFG.nonce + ":" + (++frameSeq); frameTok.set(f, tok); }
    try { f.contentWindow?.postMessage({ __agentHandshake: tok }, "*"); } catch {}
    out.push({ tok, ref: ref(f), rect: rectOf(f) });
  }
  return out;
};
window.addEventListener("message", (ev) => {
  const t = ev.data && ev.data.__agentHandshake;
  if (typeof t === "string" && ev.source === parent) post({ op: "frameParentToken", token: t, frameKey: agent.frameKey });
}, true);
```

Native joins `frameParentToken` messages with the parent's handshake list. Known cost: the child page's own `message` listeners also see the handshake object (some sites log or choke on unknown messages). Acceptable; it is sent once per frame per document.

### 8.3 Linux relay

Native calls the main-frame agent with `{target: "f5", method, args, id}`. Each agent forwards to the child whose handshake token maps to the next hop, using `postMessage({__agentCmd: ...})`. The target agent executes and posts the result directly to native with `id`. Security note: a hostile child page can observe and replay relayed commands to its own frame. Impact is limited to its own frame, which that page already controls; native treats child results as untrusted data anyway.

### 8.4 Coordinates across frames

Child rects are in the child viewport. To convert to top-level viewport CSS px, add for each ancestor iframe: `iframeRect.left + iframe.clientLeft + paddingLeft` (same for top), ignoring CSS transforms on the iframe (rare; note as limitation). Native composes offsets from handshake rects, refreshing them at action time.

Hit testing for a child element also requires the parent to confirm that the iframe element itself is not covered at the translated point (cookie banners over a payment iframe). Native runs `actionable` in the child, then `hitCheck(iframeRef, x', y')` in each ancestor.

---

## 9. Shadow DOM

* **Open roots:** `el.shadowRoot` from the agent world; traversal in 6.1. `elementFromPoint` retargets to the host, so descend: `while (hit.shadowRoot) { const inner = hit.shadowRoot.elementFromPoint(x, y); if (!inner || inner === hit) break; hit = inner; }`.
* **Closed roots:** the page shim (page world, document start, all frames) patches `attachShadow` to create the root as open while presenting it as closed to the page:

```js
const origAttach = Element.prototype.attachShadow;
const forced = new WeakSet();
Element.prototype.attachShadow = function (init) {
  if (init && init.mode === "closed") {
    const root = origAttach.call(this, { ...init, mode: "open" });
    forced.add(root);
    return root;
  }
  return origAttach.call(this, init);
};
const srDesc = Object.getOwnPropertyDescriptor(Element.prototype, "shadowRoot");
Object.defineProperty(Element.prototype, "shadowRoot", {
  ...srDesc, get() { const r = srDesc.get.call(this); return r && forced.has(r) ? null : r; },
});
const modeDesc = Object.getOwnPropertyDescriptor(ShadowRoot.prototype, "mode");
Object.defineProperty(ShadowRoot.prototype, "mode", {
  ...modeDesc, get() { return forced.has(this) ? "closed" : modeDesc.get.call(this); },
});
```

Because these overrides live on the page world's prototypes, the agent world (own prototypes) still sees `host.shadowRoot` as the real, now open, root. The page sees `null` and `"closed"`. Remaining observable differences: `event.composedPath()` from outside the host now includes internal nodes, and `Function.prototype.toString` on the patched functions reveals non-native code (mitigate by patching `toString` for these three functions, at the cost of more surface). Declarative shadow DOM (`<template shadowrootmode="closed">`) is created by the parser and cannot be intercepted this way; on Windows use CDP `DOM.describeNode({ pierce: true })` plus `DOM.resolveNode({ executionContextId: agentCtx })`; on macOS and Linux those roots stay opaque (limitation).

* `forcedRoots` in 6.1 is therefore empty on WebKit (the agent reads `shadowRoot` directly) and only used on Windows option A, where agent and page share prototypes: there the shim keeps a `WeakMap<host, root>` the agent reads, because the agent closure is in the same world.
* Focus: deep active element: `let a = document.activeElement; while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;`.

---

## 10. Actionability and auto-waiting

### 10.1 Checks (in order, per action)

| Check | Definition | Applies to |
|---|---|---|
| attached | `deref(ref)` succeeds and `el.isConnected` | all |
| visible | non-empty `getClientRects()`, `checkVisibility()` true, not `opacity: 0` on self or ancestors (opacity check only for click) | click, hover, fill, type, check, select, drag |
| stable | same `getBoundingClientRect()` across two consecutive animation frames; if rAF is throttled (hidden host), fall back to two samples 50 ms apart via `setTimeout` | click, hover, drag, check |
| enabled | not `disabled` (native or via `fieldset[disabled]`), not `aria-disabled="true"` on self or nearest ancestor with an interactive role | click, fill, type, check, select |
| editable | enabled and not `readOnly` / `aria-readonly="true"`, and is input/textarea/contenteditable | fill, type |
| in view | `el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" })` if the target point is outside the viewport; re-check stable | click, hover, drag, screenshot |
| receives events | hit target at the action point is the element or a composed-tree descendant | click, hover, drag, check |

Action point: center of the first rect from `getClientRects()` that intersects the viewport (handles wrapped inline links), unless the caller passes `position: {x, y}` relative to the element.

```js
function hitCheck(el, x, y) {
  let hit = document.elementFromPoint(x, y);
  while (hit && hit.shadowRoot) {
    const inner = hit.shadowRoot.elementFromPoint(x, y);
    if (!inner || inner === hit) break;
    hit = inner;
  }
  if (!hit) return { ok: false, reason: "nothing at point (offscreen?)" };
  for (let n = hit; n; n = n.assignedSlot || n.parentNode || n.host) if (n === el) return { ok: true };
  return { ok: false, reason: "covered", by: describe(hit) };
}
```

`describe(hit)` returns `e40 dialog "Cookie consent"` (assigning a ref if needed) so the model can act on the overlay next. Error strings are written for an LLM: `click e6: covered by e40 dialog "Cookie consent" at (640,412). Close it or use --force.`

### 10.2 Auto-wait loop

```js
async function waitActionable(r, checks, timeoutMs) {
  const backoff = [0, 20, 50, 100, 100, 250, 500];
  const t0 = performance.now();
  for (let i = 0; ; i++) {
    let el, res;
    try { el = deref(r); res = await runChecks(el, checks); } catch (e) { res = { ok: false, reason: e.message }; }
    if (res.ok) return { el, point: res.point };
    if (performance.now() - t0 > timeoutMs) throw err("timeout", r + ": " + res.reason);
    await sleep(backoff[Math.min(i, backoff.length - 1)]);
  }
}
```

Long waits should not hold a native eval open for the whole timeout on WebView2 (CDP calls have their own timeouts) or block other commands. Run the loop in JS with a cap of 2 s per call and let Rust re-issue until the user timeout (default 10 s) expires.

### 10.3 Post-action settle

After an action, Rust waits for the first of: navigation start (native signal) then load; or "quiet": no DOM mutations for 150 ms (agent `MutationObserver` counts mutations, polled) and no in-flight fetch/XHR for 300 ms (network ledger), capped at 2 s; then it takes the diff snapshot. `page.wait` exposes the same primitives explicitly: `--for ref=e31 visible`, `--for text="Order placed"`, `--for network-idle`, `--for url=/thanks`, `--for js="expr"` (agent world), `--for gone=e40`.

---

## 11. Actions (synthetic, agent world)

### 11.1 Click

```js
function mouse(type, x, y, init = {}) {
  const P = type.startsWith("pointer");
  const C = P ? PointerEvent : MouseEvent;
  return new C(type, {
    bubbles: !["mouseenter","mouseleave","pointerenter","pointerleave"].includes(type),
    cancelable: !["mouseenter","mouseleave","pointerenter","pointerleave"].includes(type),
    composed: true, view: window, clientX: x, clientY: y,
    screenX: x + screenX, screenY: y + screenY,
    button: init.button ?? 0, buttons: init.buttons ?? 0, detail: init.detail ?? 0,
    ctrlKey: !!init.ctrl, shiftKey: !!init.shift, altKey: !!init.alt, metaKey: !!init.meta,
    ...(P ? { pointerId: 1, pointerType: "mouse", isPrimary: true, width: 1, height: 1, pressure: init.buttons ? 0.5 : 0 } : {}),
  });
}
async function click(el, x, y, opts) {
  const target = deepHit(x, y) || el;
  hoverTo(target, x, y);
  const down = target.dispatchEvent(mouse("pointerdown", x, y, { buttons: 1 }));
  const mdown = down && target.dispatchEvent(mouse("mousedown", x, y, { buttons: 1, detail: 1 }));
  if (mdown) focusFromClick(target);
  target.dispatchEvent(mouse("pointerup", x, y));
  if (down) target.dispatchEvent(mouse("mouseup", x, y, { detail: 1 }));
  target.dispatchEvent(mouse("click", x, y, { detail: 1 }));
  if (opts.clickCount === 2) { /* repeat down/up/click with detail 2, then dblclick */ }
}
```

* `focusFromClick`: walk up the composed tree to the first focusable element (`tabIndex >= 0` or natively focusable and not disabled) and call `.focus({ preventScroll: true })`; if none, blur the active element. This mirrors the default action of a real mousedown.
* The synthetic `click` event does run activation behaviour: anchors navigate, submit buttons submit, checkboxes toggle, `<label>` forwards to its control, `<summary>` toggles `<details>`. It does not grant user activation (section 12).
* Dispatch to the hit target, not to `el`, so delegated handlers and `event.target` look real.

### 11.2 Fill and type (React, Vue, Angular, Svelte)

Framework value tracking: React installs an instance-level `value` property tracker on inputs in the page world and only emits `onChange` when the DOM value differs from its tracked value at `input` time. Two facts make this simple:

* In an isolated world, `el.value = v` uses the agent world's own `HTMLInputElement.prototype` setter and writes straight to the DOM; React's page-world tracker still holds the old value, sees the difference on the `input` event, and fires `onChange`. So the isolated world gets the "native setter" behaviour for free.
* In a shared world (Windows option A), we must call the prototype setter explicitly to bypass the tracker: `Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set.call(el, v)` (captured at bootstrap). We always use this form; it is correct in both cases.

```js
const valueSetter = (el) => (el instanceof HTMLTextAreaElement ? TA_VALUE_SET : el instanceof HTMLSelectElement ? SEL_VALUE_SET : IN_VALUE_SET);
function setValue(el, v) { valueSetter(el).call(el, v); }

async function fill(el, text) {
  el.focus({ preventScroll: true });
  if (el.isContentEditable) return fillEditable(el, text);
  const bi = new InputEvent("beforeinput", { bubbles: true, cancelable: true, composed: true, inputType: "insertReplacementText", data: text });
  if (!el.dispatchEvent(bi)) return { prevented: true };
  setValue(el, text);
  el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertReplacementText", data: text }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
  return { value: el.value };
}

async function typeText(el, text, delayMs = 0) {
  el.focus({ preventScroll: true });
  for (const ch of text) {
    const k = keyInfo(ch);
    if (!el.dispatchEvent(kbd("keydown", k))) continue;
    el.dispatchEvent(kbd("keypress", k));
    const bi = new InputEvent("beforeinput", { bubbles: true, cancelable: true, composed: true, inputType: "insertText", data: ch });
    if (el.dispatchEvent(bi)) {
      if (el.isContentEditable) document.execCommand("insertText", false, ch);
      else insertAtCaret(el, ch);
      if (!el.isContentEditable) el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertText", data: ch }));
    }
    el.dispatchEvent(kbd("keyup", k));
    if (delayMs) await sleep(delayMs);
  }
}

function insertAtCaret(el, ch) {
  try {
    const s = el.selectionStart ?? el.value.length, e = el.selectionEnd ?? s;
    el.setRangeText(ch, s, e, "end");
  } catch {
    setValue(el, el.value + ch);
  }
}
```

* `setRangeText` throws for `type=email` and `type=number` (no selection API); the catch appends.
* `maxlength` is enforced by the browser only for real input; enforce it ourselves in `insertAtCaret`.
* `fill` dispatches `change` immediately (Vue `v-model.lazy` and plain forms listen to it). Real browsers fire `change` at commit; dispatching early has not caused trouble in Playwright-style engines.
* `keyCode`/`which` are 0 on synthetic `KeyboardEvent`s for most engines, and we cannot patch them per event from the agent world (properties defined on the agent's event wrapper are invisible to page listeners). Sites that check `e.keyCode === 13` need native keys. Both Chromium and WebKit accept legacy `keyCode` / `which` in `KeyboardEventInit` in some versions; **verify** and pass them when supported.

### 11.3 contenteditable and rich editors

```js
function fillEditable(el, text) {
  el.focus({ preventScroll: true });
  const sel = getSelection(); const r = document.createRange();
  r.selectNodeContents(el); sel.removeAllRanges(); sel.addRange(r);
  const ok = document.execCommand("insertText", false, text);
  if (!ok) {
    const bi = new InputEvent("beforeinput", { bubbles: true, cancelable: true, composed: true, inputType: "insertText", data: text });
    if (el.dispatchEvent(bi)) { r.deleteContents(); r.insertNode(document.createTextNode(text)); el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertText", data: text })); }
  }
}
```

`execCommand("insertText")` is deprecated but implemented in WebKit and Chromium, goes through the editor pipeline, fires `beforeinput`/`input` with `inputType: "insertText"`, and works with ProseMirror, Lexical, Slate, Quill, Draft.js and CodeMirror 6 in practice. Selection inside shadow roots: `getSelection()` in WebKit does not expose ranges inside shadow trees well (**verify**; Safari 17 added `getComposedRanges`). For editors inside shadow roots prefer native `insertText` (12.2). Paste path for large text: `new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true })` with `dt.setData("text/plain", text)` (Chromium honours `clipboardData` in the init dict; WebKit **verify**).

### 11.4 Select, check, hover, scroll

```js
function selectOptions(sel, wanted) {
  const want = new Set(wanted);
  let any = false;
  for (const o of sel.options) { const on = want.has(o.value) || want.has(o.label.trim()); o.selected = on; any ||= on; if (on && !sel.multiple) break; }
  if (!any) throw err("no_option", "options are: " + [...sel.options].slice(0, 20).map((o) => o.label.trim()).join(" | "));
  sel.dispatchEvent(new Event("input", { bubbles: true }));
  sel.dispatchEvent(new Event("change", { bubbles: true }));
}
```

Custom ARIA comboboxes are driven by clicks (open, then click the `option` ref from the next diff snapshot). `check(el, want)`: if `el.checked` (or `aria-checked`) already equals `want`, no-op; else click and verify; error if the state did not change (framework rejected the event, escalate to native).

Hover:

```js
let lastHover = null;
function hoverTo(t, x, y) {
  if (lastHover && lastHover !== t) {
    lastHover.dispatchEvent(mouse("pointerout", x, y)); lastHover.dispatchEvent(mouse("pointerleave", x, y));
    lastHover.dispatchEvent(mouse("mouseout", x, y)); lastHover.dispatchEvent(mouse("mouseleave", x, y));
  }
  if (lastHover !== t) {
    t.dispatchEvent(mouse("pointerover", x, y)); t.dispatchEvent(mouse("pointerenter", x, y));
    t.dispatchEvent(mouse("mouseover", x, y)); t.dispatchEvent(mouse("mouseenter", x, y));
  }
  t.dispatchEvent(mouse("pointermove", x, y)); t.dispatchEvent(mouse("mousemove", x, y));
  lastHover = t;
}
```

Synthetic hover never sets CSS `:hover`. Menus driven purely by CSS `:hover` need native mouse moves. JS-driven menus (most frameworks) work.

Scroll: `el.scrollIntoView(...)` for "scroll to element"; `scroller.scrollBy({ top, behavior: "instant" })` for "scroll by", where `scroller` is the nearest scrollable ancestor of the ref or `document.scrollingElement`. Synthetic `WheelEvent` has no default action, so programmatic scrolling is used; it fires real `scroll` events, which is what infinite-scroll code listens to. Some virtualized lists listen to `wheel` only; send a synthetic `wheel` too, and native wheel if no new content appears.

### 11.5 Drag and drop

Two strategies, chosen by source element:

* HTML5 DnD (source is `draggable="true"`, an `img`, an `a[href]`, or a text selection): one shared `DataTransfer` (constructor available in WebKit 14.1+ and Chromium 60+).

```js
async function html5Drag(src, dst, p0, p1) {
  const dt = new DataTransfer();
  const ev = (type, t, p) => t.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, composed: true, clientX: p.x, clientY: p.y, dataTransfer: dt }));
  ev("dragstart", src, p0);
  ev("drag", src, p0);
  ev("dragenter", dst, p1);
  const accepted = !ev("dragover", dst, p1);
  if (accepted) ev("drop", dst, p1); else ev("dragleave", dst, p1);
  ev("dragend", src, p1);
  return { accepted };
}
```

* Pointer-based libraries (dnd-kit, SortableJS in fallback mode, react-beautiful-dnd, custom sliders): `pointerdown`/`mousedown` at source, 10 interpolated `pointermove`/`mousemove` steps with `buttons: 1` dispatched to the element under each point, then `pointerup`/`mouseup` at the target, with an animation-frame wait between steps. Some libraries require a movement threshold or a delay before activation; parametrize `steps` and `holdMs`.

Native DnD (macOS `mouseDown` + `mouseDragged` NSEvents) starts a real AppKit drag session, which runs a nested event loop and may misbehave in a hidden host window (**verify**; likely avoid native DnD in background tabs).

### 11.6 Keyboard (`press`)

Supported keys: printable characters, `Enter Tab Escape Backspace Delete ArrowUp ArrowDown ArrowLeft ArrowRight Home End PageUp PageDown Space F1..F12` with modifiers (`Control+A`, `Meta+Enter`, `Shift+Tab`). Synthetic key events do not perform default actions, so the agent emulates the important ones when the keydown was not cancelled:

| Key | Emulated default |
|---|---|
| Enter in `input` inside a form | `form.requestSubmit()` (Safari 16+, Chromium 76+) if the form has a submit button or one text field (implicit submission rules) |
| Enter in `textarea` / contenteditable | insert `"\n"` / `execCommand("insertParagraph")` |
| Enter or Space on button, link, checkbox | click sequence |
| Tab / Shift+Tab | focus next/previous element in tab order (compute tabbable list: `tabIndex >= 0`, visible, not disabled, DOM order with positive tabindex first; descend into open shadow roots) |
| Backspace / Delete | edit `value` at caret, then `input` with `inputType: deleteContentBackward/Forward` |
| Arrow keys in text fields | move caret with `setSelectionRange` |
| Arrow keys on `select`, radio group | change selection, fire `input`/`change` |
| Escape | none (pages listen for it) |
| Ctrl/Meta+A in text field | `el.select()` |

Anything beyond this table is a reason to use native keys.

### 11.7 File upload

Agent path (works everywhere, background-safe):

```js
METHODS.setFiles = ({ ref: r, files }) => {
  const input = deref(r);
  if (!(input instanceof HTMLInputElement) || input.type !== "file") throw err("not_file_input", r);
  const dt = new DataTransfer();
  for (const f of files) dt.items.add(new File([b64ToBytes(f.b64)], f.name, { type: f.mime, lastModified: f.mtime }));
  input.files = dt.files;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
  return { count: input.files.length };
};
```

Bytes travel base64 in the call arguments; chunk files above 8 MB with `appendChunk` calls into an agent-side `Map<uploadId, Uint8Array[]>`. MIME type comes from the extension table in Rust (`UTType` on macOS via `UTType::typeWithFilenameExtension` is an OS option). For drop zones (`<div>` with `drop` handler, no input), dispatch `dragenter`/`dragover`/`drop` with the same `DataTransfer`.

Native paths (real files, no bytes over the bridge):

* macOS: arm `WKUIDelegate::webView_runOpenPanelWithParameters_initiatedByFrame_completionHandler` (macOS 10.12) to answer with `NSArray<NSURL>`; then trigger a native click on the input (a synthetic `input.click()` lacks user activation and the panel will not open).
* Windows: CDP `DOM.setFileInputFiles { files: [absPath...], objectId }`, where `objectId` comes from `Runtime.callFunctionOn` in the agent context returning the element with `returnByValue: false`.
* Linux: `run-file-chooser` signal, `webkit_file_chooser_request_select_files(request, paths)`; trigger with native click.

---

## 12. Untrusted events and when native input is needed

Synthetic events have `isTrusted === false` and grant no user activation. What breaks:

| Feature | Synthetic works? |
|---|---|
| Most React/Vue/Angular handlers, links, form submit, checkboxes | yes |
| `window.open` popups, `target=_blank` with some popup blockers | no (needs transient activation) |
| Clipboard write/read, `requestFullscreen`, `navigator.share`, WebAuthn, payment request, file picker via `input.click()`, autoplay with sound | no |
| CSS `:hover`, `:active`, `:focus-visible` heuristics | no |
| Real text selection by drag, native `<select>` popup, context menu | no |
| Sites that check `event.isTrusted` (some payment iframes, captcha widgets, anti-bot scripts, Google sign-in) | no |
| Keyboard defaults beyond the emulation table, IME, `keyCode` checks | no |
| Wheel-only scroll handlers | partially |

Policy: `trusted: "auto" | "always" | "never"` per action (default `auto`). In `auto`, use native input when the action is known to need activation (clicking `a[target=_blank]`, buttons whose handler opens popups is unknowable, so: also when a click produced no DOM mutation, no navigation, no focus change and no network request within 400 ms, retry once with native), when typing into an element inside a closed or shadowed editor, when `press` is outside the emulation table, and for hover menus where the synthetic hover produced no change. Native input requires the element's point to be inside the webview's viewport (scroll into view first) and, for hidden tabs, the host window machinery from the hidden-host track.

### 12.1 macOS native input

```rust
let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
    NSEventType::LeftMouseDown, window_point, NSEventModifierFlags::empty(),
    timestamp, window.windowNumber(), None, 0, 1, 1.0);
web_view.mouseDown(&ev.unwrap());
```

* `location` is in window coordinates (origin bottom-left): convert from CSS px: `p_view = (x_css * zoom, y_css * zoom)`, then `web_view.convertPoint_toView(p, None)`, which handles the flipped view (**verify** `isFlipped` for WKWebView). `timestamp` from `NSProcessInfo::systemUptime`.
* Sequence for click: `mouseMoved` (with `NSEventType::MouseMoved`), `mouseDown`, `mouseUp`. Hover: `mouseMoved` only. Wheel: create with `CGEventCreateScrollWheelEvent2` (CoreGraphics, OS API), wrap with `NSEvent::eventWithCGEvent`, send `scrollWheel`.
* Keys: `keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown, ...)` with the virtual key code (`kVK_Return = 36`, `kVK_Tab = 48`, `kVK_Delete = 51`, `kVK_Escape = 53`, arrows 123 to 126), then `window.makeFirstResponder(Some(&web_view))` once and `web_view.keyDown(&ev)` / `keyUp`. Text: `NSTextInputClient::insertText_replacementRange(&web_view, &NSString, NSRange { location: NSNotFound, length: 0 })` produces trusted `beforeinput`/`input` and works with IME-aware editors.
* Calling responder methods directly (not `NSApplication::postEvent`) keeps everything inside our process, does not move the cursor, and does not need Accessibility permission. WebKit forwards these to the web process as real user events, so they set user activation. **Verify** in a hidden host: WebKit may drop mouse events when the window is not key or not visible; plan a spike with the hidden-host track (an offscreen-positioned, ordered-in window is the likely requirement).

### 12.2 Windows native input

* Preferred: CDP, works in any hosting mode and without a visible window: `Input.dispatchMouseEvent { type: "mouseMoved"|"mousePressed"|"mouseReleased"|"mouseWheel", x, y, button: "left", buttons, clickCount, modifiers, deltaX, deltaY }` (CSS px in the main frame viewport), `Input.dispatchKeyEvent { type: "keyDown"|"keyUp"|"char"|"rawKeyDown", key, code, windowsVirtualKeyCode, nativeVirtualKeyCode, text, unmodifiedText, modifiers }`, `Input.insertText { text }`, `Input.dispatchDragEvent` for native DnD. These are trusted and carry user activation.
* Composition hosting: `ICoreWebView2CompositionController::SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON, 0, POINT{x,y})` (device pixels relative to the visual), wheel via `COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL` with `mouseData` = delta (120 per notch). There is no `SendKeyboardInput`; keyboard goes through CDP or focus plus window messages.
* Never `SendInput` (moves the user's real cursor and types into whatever has focus).

### 12.3 Linux native input (GTK3, webkit2gtk-4.1)

```c
GdkEvent *e = gdk_event_new(GDK_BUTTON_PRESS);
e->button.window = g_object_ref(gtk_widget_get_window(GTK_WIDGET(view)));
e->button.time = GDK_CURRENT_TIME; e->button.x = x; e->button.y = y; e->button.button = 1;
gdk_event_set_device(e, gdk_seat_get_pointer(gdk_display_get_default_seat(gdk_display_get_default())));
gtk_widget_event(GTK_WIDGET(view), e);
gdk_event_free(e);
```

Keys: `GDK_KEY_PRESS` with `keyval`, `hardware_keycode` from `gdk_keymap_get_entries_for_keyval`, `string`, and the seat keyboard device. Works with an offscreen host (`GtkOffscreenWindow`). WebKit may ignore events with `send_event = TRUE`; keep it `FALSE` (**verify**). GTK4 (`webkitgtk-6.0`): `GdkEvent` is immutable and has no public constructor, so no in-process synthesis; JS-only input there (documented limitation, revisit if WebKitGTK adds an automation API; WebKit's own WebDriver uses private API).

---

## 13. Network instrumentation

### 13.1 Page shim (page world, document start, all frames)

```js
(() => {
  const send = makeTelemetryPost();
  let seq = 0;
  const batch = []; let timer = 0;
  const emit = (e) => { batch.push(e); if (!timer) timer = setTimeout(() => { timer = 0; send(batch.splice(0)); }, 50); };
  const now = () => performance.timeOrigin + performance.now();

  const ofetch = window.fetch;
  window.fetch = function (input, init) {
    const id = ++seq;
    const method = (init?.method || input?.method || "GET").toUpperCase();
    const url = String(input?.url ?? input);
    emit({ k: "req", id, t: now(), type: "fetch", method, url: url.slice(0, 2000) });
    return Reflect.apply(ofetch, this, arguments).then(
      (r) => { emit({ k: "res", id, t: now(), status: r.status, len: r.headers.get("content-length") }); return r; },
      (e) => { emit({ k: "fail", id, t: now(), err: String(e).slice(0, 200) }); throw e; });
  };

  const xo = XMLHttpRequest.prototype.open, xs = XMLHttpRequest.prototype.send;
  const meta = new WeakMap();
  XMLHttpRequest.prototype.open = function (m, u) { meta.set(this, { method: String(m).toUpperCase(), url: String(u) }); return Reflect.apply(xo, this, arguments); };
  XMLHttpRequest.prototype.send = function () {
    const id = ++seq, m = meta.get(this) || {};
    emit({ k: "req", id, t: now(), type: "xhr", ...m });
    this.addEventListener("loadend", () => emit({ k: this.status ? "res" : "fail", id, t: now(), status: this.status }), { once: true });
    return Reflect.apply(xs, this, arguments);
  };
})();
```

Also wrap `navigator.sendBeacon` (request only), `WebSocket` (open, close, message counts, no payloads by default), `EventSource` (open/close). Response bodies: opt-in per tab (`network.capture --bodies`), via `r.clone().text()` capped at 64 KB, skipping streams and binary types.

Telemetry transport: macOS `window.webkit.messageHandlers["t_" + nonce]` registered in `pageWorld`; Windows `window.chrome.webview.postMessage` (captured at document start); Linux handler registered in the default world. The page can spoof telemetry; native treats it as advisory data, never as commands.

### 13.2 Agent-side and native signals

* Agent: `new PerformanceObserver(cb).observe({ type: "resource", buffered: true })` gives completed loads of every kind (scripts, images, CSS, fetch) with timings; `responseStatus` exists in Chromium 109+ (Safari **verify**). Entries are per document, so the agent world sees them.
* Navigations: `WKNavigationDelegate` (`didStartProvisionalNavigation`, `didFinishNavigation`, `didFailNavigation`), WebView2 `NavigationStarting` / `NavigationCompleted` / `FrameNavigationStarting`, GTK `load-changed`.
* WebView2 native ledger (precise, includes images, workers, service-worker fetches): `AddWebResourceRequestedFilter(L"*", COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)` + `add_WebResourceRequested` for starts (note: registering a filter makes every matching request round-trip to the UI thread; keep the handler trivial) and `ICoreWebView2_2::add_WebResourceResponseReceived` for ends. Alternative: CDP `Network.enable` events (detectable footprint is lower than `Runtime.enable` but nonzero).
* WebKitGTK 4.1: `resource-load-started` signal plus `WebKitWebResource` `finished` / `failed` signals (removed in 6.0, **verify**).
* macOS has no public per-resource hook outside custom schemes; rely on shim plus PerformanceObserver.

### 13.3 Network idle (in Rust)

`idle(tab, quiet_ms = 500, timeout)`: true when the in-flight set (shim fetch/XHR starts without ends, plus native in-flight where available) has been empty for `quiet_ms`, no new resource entries arrived in that window, and the main frame's `document.readyState` is `complete`. Long-polling and open WebSockets are excluded (requests open longer than 10 s are dropped from the in-flight set and flagged `long-lived`). Not covered: requests from dedicated workers and service workers on macOS/Linux (page shim does not run there).

`page.network` output (token-compact):

```
# t3 network last 20
 12 fetch POST /api/cart 200 143ms 1.2kB
 13 xhr GET /api/rates?c=IN 200 88ms
 14 fetch POST /api/checkout 402 310ms
 15 fetch GET https://pay.example/v1/tokens (pending 2.1s)
```

---

## 14. Console and error capture

Console objects are per world, so capture must happen in the page world shim:

```js
for (const level of ["log", "info", "warn", "error", "debug", "trace", "assert"]) {
  const orig = console[level];
  console[level] = function (...args) {
    if (level !== "assert" || !args[0]) emit({ k: "console", level, t: Date.now(), text: args.map(fmt).join(" ").slice(0, 2000) });
    return Reflect.apply(orig, this, args);
  };
}
addEventListener("error", (e) => emit({ k: "pageerror", msg: e.message, src: e.filename, line: e.lineno, stack: e.error?.stack?.slice(0, 2000) }), true);
addEventListener("unhandledrejection", (e) => emit({ k: "pageerror", msg: "unhandled rejection: " + fmt(e.reason) }));
addEventListener("securitypolicyviolation", (e) => emit({ k: "csp", dir: e.violatedDirective, blocked: e.blockedURI }));
```

`fmt` is a bounded serializer: strings capped at 500 chars, objects to depth 2 and 20 keys, `Error` to `name: message` plus first stack frames, DOM nodes to `<button#id.cls>`, cyclic refs to `[Circular]`. Ring buffer of 1,000 entries per tab in Rust; `page.console --level warn --since #42`. On Windows, CDP `Runtime.consoleAPICalled` would be richer but requires `Runtime.enable`; keep the shim for parity. The shim must keep `console[level].toString()` plausible only if we decide to fight detection (default: no).

---

## 15. Dialogs

A JS `alert` blocks the page's script thread, so any pending agent call in that frame hangs until the dialog is answered. Dialogs are therefore handled natively with a policy, never by overriding `window.alert`:

| Platform | API |
|---|---|
| macOS | `WKUIDelegate::webView_runJavaScriptAlertPanelWithMessage_initiatedByFrame_completionHandler`, `..._runJavaScriptConfirmPanelWithMessage_...` (handler takes `bool`), `..._runJavaScriptTextInputPanelWithPrompt_defaultText_initiatedByFrame_completionHandler` (handler takes `Option<&NSString>`). `beforeunload` has no public delegate (WebKit proceeds without asking; **verify**). |
| Windows | `ICoreWebView2Settings::put_AreDefaultScriptDialogsEnabled(FALSE)`, `add_ScriptDialogOpening`; args: `get_Kind` (`ALERT`, `CONFIRM`, `PROMPT`, `BEFOREUNLOAD`), `get_Message`, `get_DefaultText`, `Accept()`, `put_ResultText`, `GetDeferral()` to answer later. |
| Linux | `script-dialog` signal on `WebKitWebView`; `webkit_script_dialog_get_dialog_type`, `_get_message`, `_confirm_set_confirmed`, `_prompt_set_text`, `webkit_script_dialog_ref` + `_close` to answer asynchronously (2.24+). |

Policy per tab: `dialog.policy accept|dismiss|ask [--text "..."]` (default for agent tabs: `ask` with a 30 s auto-dismiss). `ask` holds the completion handler, records `{kind, message, frame}`, and makes the in-flight action return `blocked by confirm "Delete 3 items?" (use page.dialog accept|dismiss)`. Visible tabs owned by the human show the normal UI. Popups: `WKUIDelegate::webView_createWebViewWithConfiguration_forNavigationAction_windowFeatures`, WebView2 `add_NewWindowRequested`, GTK `create` signal: open as a new tab in the same agent tab group and report `popup t9 opened` in the action result.

---

## 16. Readability-like markdown extraction

Goal: `page.extract --markdown` returns the main content as compact markdown with link refs, under a token budget.

1. Candidate root: first visible of `article`, `[role=main]`, `main`, `[itemprop=articleBody]`; if none or it contains under 200 chars, score blocks.
2. Scoring (simplified Readability): for each `p, pre, td, li, blockquote` with 25+ chars, add to parent `1 + commas + min(len/100, 3)`, half to grandparent. Class/id hints: `+25` for `/article|body|content|entry|main|page|post|text|blog|story/`, `-25` for `/comment|footer|footnote|masthead|nav|related|share|sidebar|sponsor|ad-|promo|cookie|banner|modal/`. Penalize by link density (`linkText / text`), drop nodes above 0.5. Pick the top candidate; include siblings scoring above `max(10, top * 0.2)`.
3. Serialize from the root (flat tree, skipping hidden nodes and `nav, aside, footer, form, button, svg` inside it):

```js
function md(node, out, ctx) {
  for (const c of flatChildren(node)) {
    if (c.nodeType === 3) { out.push(c.data.replace(/\s+/g, " ")); continue; }
    if (c.nodeType !== 1 || isHidden(c) || SKIP.has(c.localName)) continue;
    const t = c.localName;
    if (/^h[1-6]$/.test(t)) out.push("\n\n" + "#".repeat(+t[1]) + " " + norm(c.textContent) + "\n\n");
    else if (t === "p" || t === "div" || t === "section") { out.push("\n\n"); md(c, out, ctx); out.push("\n\n"); }
    else if (t === "br") out.push("\n");
    else if (t === "a" && c.href) { const txt = norm(c.textContent); if (txt) out.push(ctx.refs ? `[${txt}](${ref(c)})` : `[${txt}](${shortUrl(c.href)})`); }
    else if (t === "strong" || t === "b") { out.push("**"); md(c, out, ctx); out.push("**"); }
    else if (t === "em" || t === "i") { out.push("_"); md(c, out, ctx); out.push("_"); }
    else if (t === "code" && c.parentElement?.localName !== "pre") out.push("`" + c.textContent + "`");
    else if (t === "pre") out.push("\n\n```\n" + c.textContent.replace(/\n$/, "") + "\n```\n\n");
    else if (t === "ul" || t === "ol") list(c, out, ctx, t === "ol");
    else if (t === "blockquote") { const inner = []; md(c, inner, ctx); out.push("\n\n" + norm(inner.join("")).replace(/^/gm, "> ") + "\n\n"); }
    else if (t === "table") out.push("\n\n" + tableMd(c) + "\n\n");
    else if (t === "img" && ctx.images && c.alt) out.push(`![${c.alt}](${shortUrl(c.currentSrc || c.src)})`);
    else md(c, out, ctx);
  }
}
```

4. Post-process: collapse 3+ newlines to 2, trim, cut at the budget (`--max-chars 20000`) on a paragraph boundary with `(truncated, 14,200 more chars, use --offset 20000)`.
5. Options: `--refs` (links as refs so the model can click them), `--images`, `--all` (no readability, whole body), `--root e12`.

Same-origin iframes are included inline; cross-origin iframes are listed as `[iframe: title (host)]`.

---

## 17. Element screenshots

1. Agent: `rect(ref)` scrolls into view if needed, waits stable, returns `{x, y, w, h}` in its frame viewport CSS px; native adds frame offsets (8.4) to get top-level viewport CSS px; clamp to the viewport (for elements taller than the viewport, capture the visible part and say so, or use full-page capture and crop).
2. Capture:
   * macOS: `WKSnapshotConfiguration::new`, `setRect(CGRect in web view coordinates, points = CSS px * pageZoom)`, `setAfterScreenUpdates(true)` (10.15+), `setSnapshotWidth(None)` to keep native resolution; `takeSnapshotWithConfiguration_completionHandler` returns `NSImage`; encode via `NSBitmapImageRep::imageRepWithData(tiff)` then `representationUsingType_properties(NSBitmapImageFileType::PNG, ...)`. No manual cropping needed. Output pixel size = rect * backing scale (**verify** when the host window is offscreen and its screen's backing scale differs).
   * Windows: CDP `Page.captureScreenshot { format: "png", clip: { x, y, width, height, scale: 1 }, fromSurface: true, captureBeyondViewport: false }` (clip semantics relative to the document vs the layout viewport: **verify**, Playwright adds scroll offsets). Without CDP: `ICoreWebView2::CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, IStream)` then crop with WIC (`IWICImagingFactory::CreateDecoderFromStream`, `IWICBitmapClipper::Initialize(source, &WICRect)`, PNG encoder), scaling the rect by the device pixel ratio.
   * Linux: `webkit_web_view_get_snapshot(view, WEBKIT_SNAPSHOT_REGION_VISIBLE, WEBKIT_SNAPSHOT_OPTIONS_NONE, ...)` returns `cairo_surface_t` (GTK3; `GdkTexture` in 6.0); crop with `cairo_surface_create_for_rectangle` and write with `cairo_surface_write_to_png_stream`, rect scaled by `gtk_widget_get_scale_factor`.
3. Full page: Windows `captureBeyondViewport: true` with a document-sized clip; Linux `WEBKIT_SNAPSHOT_REGION_FULL_DOCUMENT`; macOS: no public full-page snapshot, so temporarily grow the web view frame height to `document.scrollingElement.scrollHeight` (bounded at 16,384 px) in the hidden host, snapshot, restore. Side effect: `100vh` layouts reflow; fall back to scroll-and-stitch when the page has fixed headers (stitching duplicates them; mark as known artifact).
4. Set-of-marks (annotated screenshot): draw ref boxes and labels natively on the captured bitmap (Core Graphics + Core Text, Direct2D/DirectWrite or WIC, cairo), never by injecting overlay DOM (pages observe mutations).

---

## 18. Command registry mapping

Every command is one registry entry with a JSON schema; the CLI and MCP tool are generated from it. Agent-facing defaults return a diff snapshot after state-changing actions.

| Command | Key args | CLI |
|---|---|---|
| `page.snapshot` | `mode: full\|viewport\|diff`, `root`, `refs: interactive\|all`, `max_lines`, `frames: true` | `browser snapshot --tab t3 --viewport` |
| `page.click` | `ref`, `button`, `click_count`, `modifiers`, `position`, `trusted: auto\|always\|never`, `force`, `timeout_ms` | `browser click e6` |
| `page.fill` | `ref`, `text`, `submit: bool` | `browser fill e3 "Ada Lovelace"` |
| `page.type` | `ref`, `text`, `delay_ms`, `trusted` | `browser type e2 "usb c hub" --delay 30` |
| `page.press` | `key` (`"Control+A"`), `ref?` | `browser press Enter` |
| `page.select` | `ref`, `values[]` | `browser select e4 India` |
| `page.check` / `page.uncheck` | `ref` | `browser check e5` |
| `page.hover` | `ref`, `trusted` | `browser hover e9` |
| `page.drag` | `from`, `to`, `steps`, `strategy: auto\|html5\|pointer` | `browser drag e14 e20` |
| `page.scroll` | `ref?`, `dy`, `dx`, `to: top\|bottom\|ref` | `browser scroll --dy 800` |
| `page.upload` | `ref`, `paths[]`, `native: bool` | `browser upload e17 ./cv.pdf` |
| `page.wait` | `for: visible\|hidden\|text\|url\|network_idle\|js`, `value`, `timeout_ms` | `browser wait --network-idle` |
| `page.extract` | `format: markdown\|text`, `refs`, `max_chars`, `offset`, `root` | `browser extract --md --refs` |
| `page.screenshot` | `ref?`, `full_page`, `marks: bool` | `browser screenshot e6 -o btn.png` |
| `page.console` | `level`, `since` | `browser console --level error` |
| `page.network` | `filter`, `since`, `bodies` | `browser network --filter /api/` |
| `page.dialog` | `action: accept\|dismiss`, `text` / `policy` | `browser dialog accept` |
| `page.eval` | `js` (agent world, returns JSON; off by default for MCP, needs explicit permission) | `browser eval "document.title"` |

Human UI actions (click in the page, typing in the URL bar) are not routed through the page engine; the registry covers browser-level commands. The engine's `page.*` commands are what agents use; a human-facing "inspect element as agent sees it" panel can render the same snapshot.

---

## 19. Background-tab caveats that affect the engine

* `requestAnimationFrame` is paused or throttled when the web view is considered hidden (WKWebView in an ordered-out window, WebView2 with `put_IsVisible(FALSE)`, GTK unmapped widget). The stability check already falls back to timers. Timers themselves get throttled to 1 Hz in hidden pages in Chromium (intensive throttling after 5 minutes) and WebKit; long auto-wait loops should be driven from Rust, which is not throttled.
* `IntersectionObserver` and lazy-loading images may not fire in hidden views, so viewport mode uses synchronous rects, and "scroll to load more" needs the host to report a real viewport size.
* Native trusted input and snapshots both require the view to be laid out and rendering; this depends on the hidden-host design (keep views "visible" to the engine in an offscreen or cloaked window). That track owns the details; this engine only requires `is_rendering(tab) -> bool` from it and refuses native input with a clear error otherwise.

---

## 20. Detection footprint

Visible to the page:

* Synthetic events: `isTrusted === false`.
* Page shim patches: `fetch`, `XMLHttpRequest.prototype.open/send`, `console.*`, `attachShadow`, `shadowRoot` and `mode` getters. Detectable via `Function.prototype.toString`. Option: `--stealth-shim off` disables network/console/closed-shadow capture for sensitive sites (agent world features keep working).
* `postMessage` frame handshake objects.
* Windows option B: CDP attached (`Runtime.enable` avoided; `Page.enable` and `Network.enable` have smaller footprints).

Invisible: the agent world itself on WebKit and CDP worlds, refs, snapshots, markdown extraction, native screenshots, native input (trusted).

---

## 21. Testing plan

* Fixture corpus under `crates/engine/tests/fixtures/`: hand-written HTML pages for labels, aria-labelledby chains, shadow DOM (open, closed, declarative, slotted), same-origin and cross-origin iframes (served from two localhost ports by our own minimal test HTTP server on `std::net::TcpListener`), React 18/19, Vue 3, Svelte 5, Angular controlled inputs, ProseMirror/Lexical editors, dnd-kit and HTML5 DnD lists, dialogs, popups, file inputs, infinite scroll, cookie banner overlays.
* Name and role accuracy: compare our snapshot against Chromium's accessibility tree (CDP `Accessibility.getFullAXTree` on Windows, as a test oracle only) and WebKit's Web Inspector accessibility panel snapshots for a 300-element corpus; target 95 percent name match on interactive nodes.
* Token benchmarks: snapshot size in tokens (count with a fixed tokenizer offline) for 30 real-world page captures, saved as static HTML with synthetic data, versus a YAML-style baseline.
* Each action has a "real input vs synthetic" test: same scenario executed with `trusted: never` and `trusted: always`, asserting identical end state where both are expected to work.

---

## 22. Open questions and uncertainties

1. **(verify)** Same-origin child frames' agent world globals reachable from the parent agent world (`iframe.contentWindow.__agent`) on WKContentWorld and CDP worlds.
2. **(verify)** User scripts injected into `about:blank` and `srcdoc` iframes on WebKit (macOS and GTK). WebKit has had gaps here; fallback is the parent walking `contentDocument`.
3. **(verify)** `Runtime.addBinding` with `executionContextName` and `Page.addScriptToEvaluateOnNewDocument` with `runImmediately` in the WebView2 runtime versions we support (Evergreen runtime is current Chromium, so likely fine).
4. **(verify)** Native NSEvent delivery to WKWebView in a non-key, offscreen host window, including user activation and `:hover`.
5. **(verify)** WKWebView `isFlipped` and coordinate conversion for `WKSnapshotConfiguration::setRect` and NSEvent locations; backing scale of snapshots from offscreen windows.
6. **(verify)** CDP `Page.captureScreenshot` clip coordinate space in current Chromium.
7. **(verify)** WebKitGTK message handlers available in subframes of the named world, and `send_event` handling for synthesized GDK events.
8. **(verify)** Legacy `keyCode`/`which` support in `KeyboardEventInit` per engine.
9. **(verify)** WebKit selection APIs inside shadow trees for contenteditable editors (`getComposedRanges`, Safari 17+).
10. GTK4 / `webkitgtk-6.0` has no public way to synthesize input; decide whether Linux ships GTK3 only for v1 (recommended).
11. Declarative closed shadow roots stay opaque on WebKit.
12. Worker and service-worker network traffic is invisible on macOS and Linux.

---

## 23. Milestones

1. **M1, snapshot only (macOS):** agent world bootstrap, refs, roles and names, full/viewport snapshot, markdown extraction, element screenshots. CLI and MCP `page.snapshot`, `page.extract`, `page.screenshot`.
2. **M2, synthetic actions:** actionability checks, auto-wait, click/fill/type/select/check/hover/scroll/press with emulated defaults, diff snapshots after actions, page shim with network and console, native dialogs and popups.
3. **M3, frames and shadow:** cross-origin frame registry on macOS, handshake mapping, frame-chain hit testing, closed shadow hook, file upload (DataTransfer and native open panel).
4. **M4, native trusted input (macOS)** with the hidden-host track, and the `trusted: auto` escalation heuristic.
5. **M5, Windows:** CDP world bootstrap, OOPIF sessions, CDP input, file inputs, screenshots.
6. **M6, Linux GTK3:** named world, relay routing, GDK input, cairo screenshots.

---

## Verification notes

Adversarial pass over the API claims above. Sources: local cargo registry (`objc2-web-kit 0.3.2`, `objc2-app-kit 0.3.2`, `webview2-com-sys 0.39.1`, `webkit2gtk-sys 3.1.0`, `gtk-sys 0.19.0`, `gdk-sys 0.19.0`, `gtk4-sys 0.11.5`), Apple developer docs JSON (availability), Microsoft Learn WebView2 Win32 reference (introduced versions), the CDP protocol JSON (`ChromeDevTools/devtools-protocol` master), V8 `src/inspector/v8-runtime-agent-impl.cc` and `v8-inspector-impl.cc` (main), Blink `inspector_page_agent.cc` (main), and WebKit `Source/WebKit/UIProcess/API/mac/WKWebViewMac.mm` (main). Legend: CONFIRMED, WRONG (with correction), UNVERIFIED.

### Must-fix findings (change the design)

1. **WRONG: `Runtime.addBinding{executionContextName}` without `Runtime.enable` does not reach future documents.** In V8, `addBinding` installs the binding into contexts that exist at call time (the `forEachContext` path has no enabled check), and stores the name for later. But new contexts get bindings through `V8RuntimeAgentImpl::addBindings(context)`, called from `V8InspectorImpl::contextCreated`, and that function starts with `if (!m_enabled) return;`. So with Runtime disabled, the agent world of every new document (every navigation, every new iframe) has no `__agentPost`, and the `hello` that steps 2 and 3 of the Windows bootstrap rely on never arrives. Corrections, pick one:
   * Recommended: keep `Page.addScriptToEvaluateOnNewDocument{worldName:"agent"}` for document-start injection, and obtain the context id with `Page.createIsolatedWorld{frameId, worldName:"agent"}` on each `Page.frameNavigated` / `Page.frameAttached` (needs `Page.enable`, not `Runtime.enable`). Blink resolves worlds by name (`DOMWrapperWorld::EnsureInspectorIsolatedWorldWithName`), so this returns the context of the same world the document-start script ran in, and the result carries `executionContextId` directly. Note `createIsolatedWorld` clears the world CSP when `contentSecurityPolicy` is omitted. (Same-world reuse: CONFIRMED in source; returned id equals the document-start context: UNVERIFIED by test.)
   * Or re-issue `Runtime.addBinding{name, executionContextName:"agent"}` after each navigation event, and have the agent queue messages until `typeof globalThis[name] === "function"`. This works with the existing-context path but leaves a race window at document start.
   * The "patched Playwright" analogy holds only loosely: those projects call `addBinding` (or create isolated worlds) on demand per frame, not once up front.
2. **WRONG: cross-origin iframes are not all separate CDP targets.** Chromium site isolation is per site (scheme plus eTLD+1), so only cross-site iframes become OOPIF targets. Same-site cross-origin frames (`a.example.com` inside `b.example.com`) stay in the parent target and process. Section 10 already says this; the condensed summary and the frames milestone should say "cross-site" and handle cross-origin same-site frames through the parent session's contexts (with `Page.createIsolatedWorld{frameId}` from finding 1).
3. **WRONG: the WebView2 native ledger does not include workers or every iframe.** `AddWebResourceRequestedFilter` alone does not raise `WebResourceRequested` for service workers, shared workers or different-origin iframes. That requires `ICoreWebView2_22::AddWebResourceRequestedFilterWithRequestSourceKinds(uri, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)` (Win32 SDK 1.0.2365.46), added before the main navigation. Service and shared worker requests are raised for any CoreWebView2 in the same profile that has the filter, so register the worker kinds on exactly one webview per profile and attribute requests through `ICoreWebView2WebResourceRequestedEventArgs2::get_RequestedSourceKind`. CONFIRMED in `webview2-com-sys` (`ICoreWebView2_22`, `COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS`).
4. **WRONG: the WebView2 SDK version table.** Microsoft Learn "Introduced" (Win32 release):
   * `ICoreWebView2_2` (`add_WebResourceResponseReceived`): 1.0.705.50.
   * `ICoreWebView2_4` (`add_FrameCreated`): 1.0.902.49, not 1.0.705.
   * `ICoreWebView2Frame2` (`ExecuteScript`, `PostWebMessageAsJson`): 1.0.1108.44, not 1.0.1072.
   * `ICoreWebView2_11` (`CallDevToolsProtocolMethodForSession`): 1.0.1185.39, not 1.0.1245.
   * `ICoreWebView2_21` (`ExecuteScriptWithResult`): 1.0.2277.86, not 1.0.2210.
   * `ICoreWebView2_22` (source kinds filter): 1.0.2365.46.
   * `ICoreWebView2CompositionController` (`SendMouseInput`, `SendPointerInput`): 1.0.774.44.
   * `ICoreWebView2Frame7` (`add_FrameCreated` for nested frames): 1.0.3240.44.
   * Base `ICoreWebView2` "1.0.622+": UNVERIFIED, and it does not matter because every other row is later.
5. **WRONG (incomplete): `add_ScriptDialogOpening` only fires if `ICoreWebView2Settings::put_AreDefaultScriptDialogsEnabled(FALSE)` was set.** Without it, WebView2 shows its own modal dialog and the agent tab stalls. With a deferral, page scripts stay blocked until `Complete()` is called. CONFIRMED (Microsoft Learn).
6. **Caution: in-page `postMessage` relays are visible to page scripts.** DOM events are world-agnostic, so a `message` event posted by an agent world reaches the page's main-world listeners in the receiving frame too. The page can read any handshake token and post look-alike messages. Mitigation: the parent agent must identify the sender by `event.source` (which cannot be forged) compared against `iframe.contentWindow`, never by the token alone, and Linux command relays should carry only a per-frame nonce issued by Rust and checked by the child agent. CONFIRMED by DOM semantics, not tested per engine.

### macOS (WKWebView)

| Claim | Verdict | Notes |
|---|---|---|
| `WKContentWorld::worldWithName` | CONFIRMED | selector `worldWithName:`; macOS 11.0 / iOS 14.0. |
| `WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld` | CONFIRMED | `initWithSource:injectionTime:forMainFrameOnly:inContentWorld:`; macOS 11.0. |
| `addScriptMessageHandlerWithReply_contentWorld_name` | CONFIRMED | `addScriptMessageHandlerWithReply:contentWorld:name:` takes `&ProtocolObject<dyn WKScriptMessageHandlerWithReply>`, `&WKContentWorld`, `&NSString`; macOS 11.0. One handler per name per world; adding a second with the same name is an error. |
| `callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler` | CONFIRMED | Signature `(&NSString, Option<&NSDictionary<NSString, AnyObject>>, Option<&WKFrameInfo>, &WKContentWorld, Option<&DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>>)`; macOS 11.0. Needs crate features `WKContentWorld`, `WKFrameInfo`, `block2`. |
| `WKScriptMessage::frameInfo()` | CONFIRMED | returns `Retained<WKFrameInfo>`; macOS 10.10. |
| `WKErrorJavaScriptInvalidFrameTarget` | CONFIRMED | `WKErrorCode::JavaScriptInvalidFrameTarget = 12`; macOS 11.0. |
| `WKSnapshotConfiguration::setRect` | CONFIRMED | `setRect(CGRect)`; class available macOS 10.13. Whether a rect outside the visible bounds is captured: UNVERIFIED (scroll first, or use `createPDFWithConfiguration` / native full-page path). |
| WKWebView coordinates flipped | CONFIRMED | `WKWebViewMac.mm` implements `- (BOOL)isFlipped { return YES; }`, so view coordinates are top-left origin; `NSEvent` window locations are bottom-left and must be converted with `convertPoint:toView:`. Snapshot backing scale from an offscreen window: UNVERIFIED. |
| `WKUIDelegate` alert / confirm / text input panels | CONFIRMED | `webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:`, `...ConfirmPanelWithMessage...`, `...TextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:`. |
| `runOpenPanelWithParameters` | CONFIRMED | `webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:`; macOS 10.12. |
| `NSEvent::mouseEventWithType_...` / `keyEventWithType_...` | CONFIRMED | Full names `mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure` and `keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode` (pass `None` for `context`). |
| `web_view.mouseDown` / `keyDown` | CONFIRMED (API) / UNVERIFIED (behaviour) | `NSResponder::mouseDown(&NSEvent)` and `keyDown(&NSEvent)` exist and WKWebView overrides both. Delivery, user activation and `:hover` in a non-key offscreen host window remain untested; `acceptsFirstMouse:` is forwarded to WebKit and may swallow the first click. |
| `NSTextInputClient::insertText_replacementRange` on WKWebView | CONFIRMED at runtime, WRONG as typed API | WKWebView implements `insertText:replacementRange:` and conforms to `NSTextInputClient` / `NSTextInputClient_Async` only in a private category in `WKWebViewMac.mm`. The public header and `objc2-web-kit` do not declare the conformance (no `impl NSTextInputClient for WKWebView`), so call it with `msg_send!` and treat it as undocumented. |
| Worker and service-worker traffic invisible on macOS | CONFIRMED | No public per-request hook outside `WKURLSchemeHandler` for custom schemes. |
| Same-origin `contentWindow.__agent` across the agent world | UNVERIFIED | Expected to work because WebKit hands out per-world window proxies, but untested. |

### Windows (WebView2 and CDP)

| Claim | Verdict | Notes |
|---|---|---|
| `ICoreWebView2::CallDevToolsProtocolMethod`, `GetDevToolsProtocolEventReceiver` in-process, no debugging port | CONFIRMED | Both on base `ICoreWebView2`. Docs warn that CDP calls may complete out of order; chain on completion handlers when order matters. Whether the `DeveloperToolsAvailability` policy blocks it: UNVERIFIED. |
| `Page.addScriptToEvaluateOnNewDocument{worldName, runImmediately}` | CONFIRMED (protocol) | `worldName` and `runImmediately` are both experimental. Support in a given WebView2 runtime (fixed-version runtimes can lag): UNVERIFIED. |
| `Runtime.addBinding{executionContextName}` | CONFIRMED (protocol), WRONG (as used) | Not experimental itself; `executionContextId` is deprecated in favour of `executionContextName`. See must-fix 1 for the `Runtime.enable` gap. |
| `Runtime.bindingCalled` carries `executionContextId` | CONFIRMED | Event is experimental; fields `name`, `payload`, `executionContextId`. Fires without `Runtime.enable` for installed bindings (`bindingCalled` checks only `m_activeBindings`). |
| `Runtime.callFunctionOn{executionContextId}` | CONFIRMED | Numeric ids can repeat across renderer processes. The system-unique `uniqueContextId` (experimental) is only reported by `Runtime.executionContextCreated`, which needs `Runtime.enable`, so without it key contexts by (sessionId, frameId, executionContextId) and refresh them on every navigation. |
| `Runtime.enable` as a bot-detection signal | CONFIRMED as widely reported | The console-serialization getter leak. Whether current Chromium still leaks: UNVERIFIED. |
| `Target.setAutoAttach{flatten:true}` plus `ICoreWebView2_11::CallDevToolsProtocolMethodForSession` | CONFIRMED | Microsoft documents exactly this flow; events carry the session through `ICoreWebView2DevToolsProtocolEventReceivedEventArgs2::get_SessionId`. Re-issue `setAutoAttach` on each child session for nested OOPIFs. |
| Main-world fallback (`AddScriptToExecuteOnDocumentCreated`, `ExecuteScript`) | CONFIRMED | Docs scope `ExecuteScript` to the top-level document and describe no world isolation; `AddScriptToExecuteOnDocumentCreated` runs in child frames too. Frame-targeted main-world execution is `ICoreWebView2Frame2::ExecuteScript`. |
| `Input.dispatchMouseEvent`, `dispatchKeyEvent`, `insertText` | CONFIRMED | `Input.insertText` is experimental. |
| `ICoreWebView2CompositionController::SendMouseInput` | CONFIRMED | Composition hosting only; also `SendPointerInput`. |
| `DOM.setFileInputFiles` | CONFIRMED | Takes `files` plus one of `nodeId`, `backendNodeId`, `objectId`; the `objectId` must come from the CDP session, so the agent element has to be resolved with `Runtime.callFunctionOn` returning a remote object. |
| `Page.captureScreenshot` clip | CONFIRMED (params) / UNVERIFIED (space) | `Viewport{x,y,width,height,scale}` in DIP; `captureBeyondViewport` and `fromSurface` are experimental. Whether `x,y` are document or viewport relative in the shipped runtime: UNVERIFIED. Capture from a hidden (`IsVisible = FALSE`) controller may stall: UNVERIFIED. |
| `CapturePreview` | CONFIRMED (API) | Captures "what WebView is displaying" (viewport only); fails before the first `ContentLoading`. Behaviour when the controller is hidden: undocumented, UNVERIFIED. |
| `add_WebResourceRequested`, `ICoreWebView2_2::add_WebResourceResponseReceived` | CONFIRMED (API) | Coverage claim WRONG, see must-fix 3. |
| `DOM.describeNode{pierce:true}` reaching closed shadow roots | CONFIRMED (protocol) | This also covers declarative closed roots on Windows, which the agent cannot see. |

### Linux (WebKitGTK, GTK3)

| Claim | Verdict | Notes |
|---|---|---|
| `webkit_user_script_new_for_world` (2.22) | CONFIRMED | `(source, injected_frames, injection_time, world_name, allow_list, block_list)`, feature `v2_22`. |
| `webkit_web_view_call_async_javascript_function(.., world_name, ..)` (2.40) | CONFIRMED | `(web_view, body, length, arguments: *mut GVariant, world_name, source_uri, cancellable, callback, user_data)`, feature `v2_40`; no frame parameter, so the "no per-frame targeting from the UI process" claim is CONFIRMED. |
| Message handlers in a world | CONFIRMED | `webkit_user_content_manager_register_script_message_handler_in_world` (2.22) and `..._with_reply` (2.40). Availability in subframes: UNVERIFIED. |
| `webkit2gtk-4.1` is the GTK3 API | CONFIRMED | `webkit2gtk-sys 3.1.0` links `webkit2gtk-4.1`. |
| GTK4 has no public input synthesis | CONFIRMED | `gtk4-sys` has no `gtk_widget_event` or `gdk_event_new`; GTK4 events are read-only. |
| `gdk_event_new` plus `gtk_widget_event` | CONFIRMED (API) | `gdk_event_new(GdkEventType)`, `gtk_widget_event(*mut GtkWidget, *mut GdkEvent) -> gboolean`. Set `window`, `time` and `gdk_event_set_device` or WebKit may drop the event; the widget must be realized, so the hidden host has to be a realized, possibly offscreen, toplevel. `send_event` handling and user activation: UNVERIFIED. |
| `webkit_web_view_get_snapshot` cropped with cairo | CONFIRMED | Regions `WEBKIT_SNAPSHOT_REGION_VISIBLE` and `..._FULL_DOCUMENT` only, no rect, so cropping is required; the GTK3 `_finish` returns `cairo_surface_t` (GTK4 returns a texture). |
| `script-dialog` and `run-file-chooser` signals | CONFIRMED | Present in `webkit2gtk 3.1.0`; file selection through `webkit_file_chooser_request_select_files`. Async answers use `webkit_script_dialog_ref` and `webkit_script_dialog_close`. |
| Worker traffic invisible on Linux | CONFIRMED for the UI-process API | `resource-load-started` does not cover worker fetches (UNVERIFIED for service workers in recent releases). |

### Cross-engine JS claims

| Claim | Verdict | Notes |
|---|---|---|
| Isolated world sees pristine prototypes; closed-root hook works | CONFIRMED by design | The page-world override of `attachShadow`, `Element.prototype.shadowRoot` and `ShadowRoot.prototype.mode` does not touch agent-world prototypes. Declarative `<template shadowrootmode="closed">` bypasses `attachShadow` on every engine; on Windows use CDP `DOM` instead. The override is detectable through `Function.prototype.toString`. |
| Native value setter in an isolated world beats React's value tracker | CONFIRMED by design, UNVERIFIED by test | React defines an own `value` property on the node wrapper in the main world; the agent world gets a separate wrapper and calls the prototype setter directly. The events it dispatches still reach main-world listeners. |
| `checkVisibility` needs a fallback | CONFIRMED | Safari 17.4, Chrome 105. macOS 11 tops out at Safari 16, so the fallback is mandatory for the macOS 11 floor. |
| `getComposedRanges` | CONFIRMED | Safari 17.0, Chromium 137; needs a fallback on older engines. |
| `requestSubmit` for Enter | CONFIRMED with fallback | Safari 16.0; dispatch a `submit` path manually on older WebKit. |
| Legacy `keyCode` in `KeyboardEventInit` | UNVERIFIED | Listed in the UI Events legacy section; per-engine support not tested. |
| Injection into `about:blank` and `srcdoc` | UNVERIFIED | Untested on all three engines. |

### Not changed

Everything already marked (verify) in sections 1 to 23 that is not listed above remains UNVERIFIED. No claim in this pass was tested by running code; CONFIRMED means the symbol, signature or version was found in the named source.
