(function (config) {
  "use strict";
  const channel = String((config && config.channel) || "");
  if (!channel) return;
  const win = window;
  const bus = win.visualViewport;
  const dispatch = EventTarget.prototype.dispatchEvent;
  const listen = EventTarget.prototype.addEventListener;
  const NativeCustomEvent = CustomEvent;
  const detailOf = Object.getOwnPropertyDescriptor(CustomEvent.prototype, "detail").get;
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const apply = Reflect.apply;
  const NativeURL = URL;
  const clock = Date.now;
  const refuse = Event.prototype.preventDefault;
  const MAX_TEXT = 2000;
  const held = { __proto__: null, console: log(1000), sent: log(1000), dialog: log(100) };
  let connected = false;
  let sequence = 0;
  let policy = { mode: "native", prompt_text: null };

  function log(limit) {
    return { __proto__: null, limit, last: 0, items: { __proto__: null } };
  }

  function hold(record, detail) {
    if (record.k === "res" || record.k === "fail") {
      const sent = held.sent.items[record.id % held.sent.limit];
      if (sent && sent.at === record.id) sent.end = detail;
      return;
    }
    const kept = held[record.k === "req" ? "sent" : record.k];
    kept.last += 1;
    kept.items[kept.last % kept.limit] = { __proto__: null, at: kept.last, detail, end: null };
  }

  function lost(kind) {
    const { limit, last } = held[kind];
    return last > limit ? last - limit : 0;
  }

  function release(kind) {
    const { items, limit, last } = held[kind];
    for (let at = lost(kind) + 1; at <= last; at++) {
      const { detail, end } = items[at % limit];
      post(detail);
      if (end) post(end);
    }
    held[kind] = null;
  }

  function post(detail) {
    try {
      apply(dispatch, bus, [new NativeCustomEvent(channel, { __proto__: null, detail })]);
    } catch (error) {
      return;
    }
  }

  function emit(record) {
    let detail;
    try {
      detail = stringify({ __proto__: null, ...record });
    } catch (error) {
      return;
    }
    if (connected) post(detail);
    else hold(record, detail);
  }

  function onControl(event) {
    let message;
    try {
      message = parse(apply(detailOf, event, []));
    } catch (error) {
      return;
    }
    if (!message || typeof message !== "object") return;
    if (message.type === "hello") {
      if (connected) return;
      connected = true;
      post(stringify({ __proto__: null, k: "dropped", console: lost("console"), network: lost("sent") }));
      release("console");
      release("sent");
      release("dialog");
    } else if (message.type === "dialogs" && message.policy && typeof message.policy === "object") {
      const mode = message.policy.mode;
      if (mode === "native" || mode === "accept" || mode === "dismiss") {
        policy = { mode, prompt_text: typeof message.policy.prompt_text === "string" ? message.policy.prompt_text : null };
      }
    }
  }

  if (!apply(dispatch, bus, [new NativeCustomEvent(channel + ":again", { __proto__: null, cancelable: true })])) return;
  apply(listen, bus, [channel + ":control", onControl]);
  apply(listen, bus, [
    channel + ":again",
    (event) => {
      apply(refuse, event, []);
      watch();
    },
  ]);

  function absolute(raw) {
    try {
      return new NativeURL(String(raw), win.document.baseURI).href.slice(0, MAX_TEXT);
    } catch (error) {
      return String(raw).slice(0, MAX_TEXT);
    }
  }

  function headerSize(headers) {
    try {
      const length = headers.get("content-length");
      if (length == null) return null;
      const value = Number(length);
      return Number.isFinite(value) ? value : null;
    } catch (error) {
      return null;
    }
  }

  function describe(value, depth, seen) {
    if (value === null) return "null";
    const kind = typeof value;
    if (kind === "string") return depth === 0 ? value.slice(0, 500) : stringify(value.slice(0, 200));
    if (kind === "number" || kind === "boolean" || kind === "bigint") return String(value);
    if (kind === "undefined") return "undefined";
    if (kind === "symbol") return value.toString();
    if (kind === "function") return "[function " + (value.name || "anonymous") + "]";
    if (value instanceof Error) {
      const stack = typeof value.stack === "string" ? " " + value.stack.split("\n").slice(0, 3).join(" | ") : "";
      return (value.name || "Error") + ": " + value.message + stack.slice(0, 400);
    }
    if (typeof Node === "function" && value instanceof Node) {
      if (value.nodeType !== 1) return "[" + value.nodeName + "]";
      const id = value.id ? "#" + value.id : "";
      const cls = typeof value.className === "string" && value.className ? "." + value.className.trim().split(/\s+/).join(".") : "";
      return "<" + value.localName + id + cls + ">";
    }
    if (seen.indexOf(value) !== -1) return "[Circular]";
    if (depth >= 2) return Array.isArray(value) ? "[Array(" + value.length + ")]" : "[Object]";
    seen.push(value);
    let text;
    try {
      if (Array.isArray(value)) {
        const items = value.slice(0, 20).map((item) => describe(item, depth + 1, seen));
        if (value.length > 20) items.push("... " + (value.length - 20) + " more");
        text = "[" + items.join(", ") + "]";
      } else {
        const keys = Object.keys(value);
        const items = keys.slice(0, 20).map((key) => key + ": " + describe(value[key], depth + 1, seen));
        if (keys.length > 20) items.push("... " + (keys.length - 20) + " more");
        text = "{" + items.join(", ") + "}";
      }
    } catch (error) {
      text = "[Object]";
    }
    seen.pop();
    return text;
  }

  function format(args) {
    const parts = [];
    for (let i = 0; i < args.length; i++) parts.push(describe(args[i], 0, []));
    return parts.join(" ").slice(0, MAX_TEXT);
  }

  let capturing = false;

  function captureConsole(level, args) {
    if (capturing) return;
    capturing = true;
    try {
      if (level === "assert") {
        if (!args[0]) emit({ k: "console", level: "error", text: "Assertion failed: " + format(args.slice(1)), t: clock() });
      } else {
        emit({ k: "console", level, text: format(args), t: clock() });
      }
    } catch (error) {
      emit({ k: "console", level: level === "assert" ? "error" : level, text: "[unserializable console arguments]", t: clock() });
    } finally {
      capturing = false;
    }
  }

  const consoleObject = win.console;
  if (consoleObject) {
    for (const level of ["log", "info", "warn", "error", "debug", "trace", "assert"]) {
      const original = consoleObject[level];
      if (typeof original !== "function") continue;
      consoleObject[level] = function () {
        captureConsole(level, Array.prototype.slice.call(arguments));
        return apply(original, this, arguments);
      };
    }
  }

  function onError(event) {
    if (!event || event.target !== win) return;
    const stack = event.error && typeof event.error.stack === "string" ? event.error.stack.slice(0, MAX_TEXT) : null;
    emit({ k: "console", level: "pageerror", text: String(event.message || "error").slice(0, MAX_TEXT), source: event.filename ? String(event.filename).slice(0, MAX_TEXT) : null, line: event.lineno || null, stack, t: clock() });
  }

  function onRejection(event) {
    emit({ k: "console", level: "pageerror", text: "Unhandled rejection: " + describe(event && event.reason, 0, []), t: clock() });
  }

  function onLeave(event) {
    if (policy.mode !== "accept") return;
    event.stopImmediatePropagation();
    emit({ k: "dialog", kind: "beforeunload", message: "", mode: policy.mode, result: true, t: clock() });
  }

  function watch() {
    apply(listen, win, ["error", onError, true]);
    apply(listen, win, ["unhandledrejection", onRejection]);
    apply(listen, win, ["beforeunload", onLeave, true]);
  }
  watch();
  new MutationObserver(watch).observe(win.document, { __proto__: null, childList: true });

  const originalFetch = win.fetch;
  if (typeof originalFetch === "function") {
    win.fetch = function fetch(input, init) {
      const id = ++sequence;
      let method = "GET";
      let url = "";
      try {
        const fromRequest = input && typeof input === "object" && "url" in input;
        method = String((init && init.method) || (fromRequest && input.method) || "GET").toUpperCase();
        url = absolute(fromRequest ? input.url : input);
      } catch (error) {
        url = "";
      }
      emit({ k: "req", id, type: "fetch", method, url, t: clock() });
      let pending;
      try {
        pending = apply(originalFetch, this, arguments);
      } catch (error) {
        emit({ k: "fail", id, error: String(error).slice(0, 200), t: clock() });
        throw error;
      }
      return pending.then(
        (response) => {
          emit({ k: "res", id, status: response.status, size: headerSize(response.headers), t: clock() });
          return response;
        },
        (error) => {
          emit({ k: "fail", id, error: String(error).slice(0, 200), t: clock() });
          throw error;
        },
      );
    };
  }

  const XHR = win.XMLHttpRequest;
  if (typeof XHR === "function") {
    const xhrOpen = XHR.prototype.open;
    const xhrSend = XHR.prototype.send;
    const requests = new WeakMap();
    XHR.prototype.open = function open(method, url) {
      requests.set(this, { method: String(method || "GET").toUpperCase(), url: absolute(url) });
      return apply(xhrOpen, this, arguments);
    };
    XHR.prototype.send = function send() {
      const id = ++sequence;
      const meta = requests.get(this) || { method: "GET", url: "" };
      const xhr = this;
      let failure = null;
      emit({ k: "req", id, type: "xhr", method: meta.method, url: meta.url, t: clock() });
      for (const kind of ["error", "abort", "timeout"]) apply(listen, xhr, [kind, () => (failure = kind), { __proto__: null, once: true }]);
      apply(listen, xhr, [
        "loadend",
        () => {
          if (failure || !xhr.status) {
            emit({ k: "fail", id, error: failure || "network error", t: clock() });
            return;
          }
          let size = null;
          try {
            const body = xhr.response;
            if (typeof body === "string") size = body.length;
            else if (body && typeof body.byteLength === "number") size = body.byteLength;
            else if (body && typeof body.size === "number") size = body.size;
          } catch (error) {
            size = null;
          }
          emit({ k: "res", id, status: xhr.status, size, t: clock() });
        },
        { __proto__: null, once: true },
      ]);
      return apply(xhrSend, this, arguments);
    };
  }

  const nav = win.navigator;
  if (nav && typeof nav.sendBeacon === "function") {
    const beacon = nav.sendBeacon;
    nav.sendBeacon = function sendBeacon(url) {
      const id = ++sequence;
      const now = clock();
      emit({ k: "req", id, type: "beacon", method: "POST", url: absolute(url), t: now });
      const queued = apply(beacon, this, arguments);
      emit(queued ? { k: "res", id, status: 0, size: null, t: now } : { k: "fail", id, error: "beacon rejected", t: now });
      return queued;
    };
  }

  function dialogText(value) {
    return value === undefined ? "" : String(value).slice(0, MAX_TEXT);
  }

  const originalAlert = win.alert;
  const originalConfirm = win.confirm;
  const originalPrompt = win.prompt;

  if (typeof originalAlert === "function") {
    win.alert = function alert(message) {
      const mode = policy.mode;
      emit({ k: "dialog", kind: "alert", message: dialogText(message), mode, result: null, t: clock() });
      if (mode === "native") return apply(originalAlert, this, arguments);
      return undefined;
    };
  }

  if (typeof originalConfirm === "function") {
    win.confirm = function confirm(message) {
      const mode = policy.mode;
      if (mode === "native") {
        const answer = apply(originalConfirm, this, arguments);
        emit({ k: "dialog", kind: "confirm", message: dialogText(message), mode, result: answer, t: clock() });
        return answer;
      }
      const answer = mode === "accept";
      emit({ k: "dialog", kind: "confirm", message: dialogText(message), mode, result: answer, t: clock() });
      return answer;
    };
  }

  if (typeof originalPrompt === "function") {
    win.prompt = function prompt(message, fallback) {
      const mode = policy.mode;
      if (mode === "native") {
        const answer = apply(originalPrompt, this, arguments);
        emit({ k: "dialog", kind: "prompt", message: dialogText(message), default: fallback == null ? null : dialogText(fallback), mode, result: answer !== null, t: clock() });
        return answer;
      }
      const answer = mode === "accept" ? (policy.prompt_text != null ? policy.prompt_text : fallback == null ? "" : String(fallback)) : null;
      emit({ k: "dialog", kind: "prompt", message: dialogText(message), default: fallback == null ? null : dialogText(fallback), mode, result: answer, t: clock() });
      return answer;
    };
  }
})
