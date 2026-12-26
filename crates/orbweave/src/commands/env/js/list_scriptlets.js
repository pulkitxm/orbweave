(function (rules) {
  "use strict";
  if (!rules.length) return;
  const token = Math.random().toString(36).slice(2);
  const noop = function () {};

  function matcher(text) {
    if (!text) return () => true;
    const parts = /^\/(.+)\/([a-z]*)$/s.exec(text);
    if (!parts) return (value) => value.includes(text);
    const pattern = new RegExp(parts[1], parts[2].replace(/[gy]/g, ""));
    return (value) => pattern.test(value);
  }

  function signed(text) {
    const negated = text.startsWith("!");
    const matches = matcher(negated ? text.slice(1) : text);
    return (value) => matches(value) !== negated;
  }

  function abort() {
    throw new ReferenceError(token);
  }

  let quiet = false;
  function silence() {
    if (quiet) return;
    quiet = true;
    addEventListener(
      "error",
      (event) => {
        if (!String(event.message).includes(token)) return;
        event.stopImmediatePropagation();
        event.preventDefault();
      },
      true,
    );
  }

  function trap(owner, path, install) {
    const dot = path.indexOf(".");
    if (dot < 0) {
      install(owner, path);
      return;
    }
    const name = path.slice(0, dot);
    const rest = path.slice(dot + 1);
    const holds = (value) => value !== null && (typeof value === "object" || typeof value === "function");
    let value = owner[name];
    if (holds(value)) {
      trap(value, rest, install);
      return;
    }
    const existing = Object.getOwnPropertyDescriptor(owner, name);
    if (existing && !existing.configurable) return;
    Object.defineProperty(owner, name, {
      configurable: true,
      enumerable: true,
      get: () => value,
      set(next) {
        value = next;
        if (holds(next)) trap(next, rest, install);
      },
    });
  }

  function define(owner, name, get, set) {
    const existing = Object.getOwnPropertyDescriptor(owner, name);
    if (existing && !existing.configurable) return;
    Object.defineProperty(owner, name, { configurable: true, get, set });
  }

  function wrap(owner, name, apply) {
    if (typeof owner[name] === "function") owner[name] = new Proxy(owner[name], { apply });
  }

  const CONSTANTS = {
    undefined: () => undefined,
    null: () => null,
    true: () => true,
    false: () => false,
    "": () => "",
    "''": () => "",
    emptyStr: () => "",
    emptyArr: () => [],
    emptyArray: () => [],
    "[]": () => [],
    emptyObj: () => ({}),
    "{}": () => ({}),
    noopFunc: () => noop,
    noopCallback: () => () => noop,
    trueFunc: () => () => true,
    falseFunc: () => () => false,
    noopPromiseResolve: () => () => Promise.resolve(new Response()),
    noopPromiseReject: () => () => Promise.reject(new Error()),
    yes: () => "yes",
    no: () => "no",
  };

  function constant(text) {
    if (Object.hasOwn(CONSTANTS, text)) return { value: CONSTANTS[text]() };
    if (/^-?\d+(\.\d+)?$/.test(text) && Math.abs(Number(text)) <= 32767) return { value: Number(text) };
    return null;
  }

  const STORED = ["true", "false", "yes", "no", "y", "n", "ok", "on", "off", "accept", "accepted", "reject", "rejected", "allow", "deny", "necessary", "required", "dismiss", "hide", "hidden", "essential", "approved", "checked", "closed"];
  const storable = (value) => STORED.includes(value.toLowerCase()) || (/^\d+$/.test(value) && Number(value) <= 32767);

  function timers(name, [needle = "", delay = ""]) {
    if (!needle && !delay) return;
    const matches = signed(needle);
    const unless = delay.startsWith("!");
    const wanted = delay ? Number(delay.replace("!", "")) : null;
    wrap(window, name, (target, self, args) => {
      const timed = wanted === null || (Number(args[1] || 0) === wanted) !== unless;
      if (timed && matches(String(args[0]))) args[0] = noop;
      return Reflect.apply(target, self, args);
    });
  }

  function requestMatcher(text) {
    const parts = text.trim().split(/\s+/).map((part) => {
      const at = /^(url|method|mode|credentials|cache|redirect|referrer|body):/.exec(part);
      return at ? [at[1], matcher(part.slice(at[0].length))] : ["url", matcher(part)];
    });
    return (details) => parts.every(([name, matches]) => matches(String(details[name] ?? "")));
  }

  const bodyOf = (name) => ({ emptyObj: "{}", emptyArr: "[]", true: "true", false: "false" })[name] || "";

  function present(root, path) {
    return targets(root, path.split(".")).length > 0;
  }

  function targets(root, [name, ...rest]) {
    if (root === null || typeof root !== "object") return [];
    const names = name === "[]" ? (Array.isArray(root) ? Object.keys(root) : []) : name === "*" || name === "{}" ? Object.keys(root) : Object.hasOwn(root, name) ? [name] : [];
    if (!rest.length) return names.map((found) => [root, found]);
    return names.flatMap((found) => targets(root[found], rest));
  }

  function afterLoading(act, watch) {
    const run = () => {
      act();
      if (!watch) return;
      let timer = 0;
      new MutationObserver(() => {
        if (!timer) timer = setTimeout(() => ((timer = 0), act()), 100);
      }).observe(document, { childList: true, subtree: true, attributes: true });
    };
    if (document.readyState === "loading") addEventListener("DOMContentLoaded", run, { once: true });
    else run();
  }

  const cookieNames = () => document.cookie.split(";").map((pair) => pair.split("=")[0].trim()).filter(Boolean);

  const SCRIPTLETS = {
    "abort-on-property-read"(path) {
      silence();
      trap(window, path, (owner, name) => define(owner, name, abort, noop));
    },
    "abort-on-property-write"(path) {
      silence();
      trap(window, path, (owner, name) => {
        const value = owner[name];
        define(owner, name, () => value, abort);
      });
    },
    "abort-current-script"(path, needle = "", source = "") {
      silence();
      const inText = matcher(needle);
      const inSource = matcher(source);
      const check = () => {
        const script = document.currentScript;
        if (!(script instanceof HTMLScriptElement)) return;
        if (source ? !script.src || !inSource(script.src) : script.src) return;
        if (inText(script.textContent)) abort();
      };
      trap(window, path, (owner, name) => {
        const existing = Object.getOwnPropertyDescriptor(owner, name);
        let value = owner[name];
        define(
          owner,
          name,
          function () {
            check();
            return existing && existing.get ? existing.get.call(this) : value;
          },
          function (next) {
            check();
            if (existing && existing.set) existing.set.call(this, next);
            else value = next;
          },
        );
      });
    },
    "set-constant"(path, text) {
      const made = constant(text);
      if (!made) return;
      trap(window, path, (owner, name) => {
        const current = owner[name];
        const comparable = current !== undefined && current !== null && made.value !== undefined && made.value !== null;
        if (comparable && typeof current !== typeof made.value) return;
        define(owner, name, () => made.value, noop);
      });
    },
    "prevent-setTimeout": (...args) => timers("setTimeout", args),
    "prevent-setInterval": (...args) => timers("setInterval", args),
    "prevent-addEventListener"(type = "", needle = "") {
      if (!type && !needle) return;
      const byType = matcher(type);
      const byHandler = matcher(needle);
      wrap(EventTarget.prototype, "addEventListener", (target, self, args) => {
        const handler = args[1] && typeof args[1] === "object" ? args[1].handleEvent : args[1];
        if (byType(String(args[0])) && byHandler(String(handler))) return undefined;
        return Reflect.apply(target, self, args);
      });
    },
    "prevent-fetch"(wanted = "", body = "") {
      if (!wanted) return;
      const matches = requestMatcher(wanted);
      wrap(window, "fetch", (target, self, args) => {
        const [input, init] = args;
        const request = input instanceof Request ? input : { url: String(input), method: "GET" };
        const details = { url: request.url, method: request.method, ...(init || {}) };
        if (!matches(details)) return Reflect.apply(target, self, args);
        const response = new Response(bodyOf(body), { status: 200, statusText: "OK" });
        Object.defineProperty(response, "url", { value: details.url });
        return Promise.resolve(response);
      });
    },
    "prevent-xhr"(wanted = "", body = "") {
      if (!wanted) return;
      const matches = requestMatcher(wanted);
      const caught = new WeakMap();
      wrap(XMLHttpRequest.prototype, "open", (target, self, args) => {
        const details = { method: String(args[0]), url: String(args[1]) };
        if (matches(details)) caught.set(self, details);
        else caught.delete(self);
        return Reflect.apply(target, self, args);
      });
      wrap(XMLHttpRequest.prototype, "send", (target, self, args) => {
        if (!caught.has(self)) return Reflect.apply(target, self, args);
        const text = bodyOf(body);
        const response = self.responseType === "json" ? JSON.parse(text || "null") : text;
        const answers = { readyState: 4, status: 200, statusText: "OK", responseURL: caught.get(self).url, response };
        if (self.responseType === "" || self.responseType === "text") answers.responseText = text;
        for (const [name, value] of Object.entries(answers)) Object.defineProperty(self, name, { configurable: true, value });
        setTimeout(() => ["readystatechange", "load", "loadend"].forEach((name) => self.dispatchEvent(new Event(name))), 1);
        return undefined;
      });
    },
    "prevent-window-open"(pattern = "") {
      const old = pattern === "0" || pattern === "1";
      const matches = old ? () => true : signed(pattern);
      wrap(window, "open", (target, self, args) => (matches(String(args[0] ?? "")) ? null : Reflect.apply(target, self, args)));
    },
    "json-prune"(paths = "", needed = "") {
      const remove = paths.split(/\s+/).filter(Boolean);
      const required = needed.split(/\s+/).filter(Boolean);
      const prune = (root) => {
        if (required.every((path) => present(root, path))) {
          remove.forEach((path) => targets(root, path.split(".")).forEach(([owner, name]) => delete owner[name]));
        }
        return root;
      };
      wrap(JSON, "parse", (target, self, args) => prune(Reflect.apply(target, self, args)));
      wrap(Response.prototype, "json", (target, self, args) => Reflect.apply(target, self, args).then(prune));
    },
    "remove-attr"(names, selector = "", when = "") {
      const all = names.split(/\s*\|\s*/).filter(Boolean);
      const query = selector || all.map((name) => `[${CSS.escape(name)}]`).join(",");
      afterLoading(() => document.querySelectorAll(query).forEach((node) => all.forEach((name) => node.removeAttribute(name))), when.includes("stay"));
    },
    "remove-class"(names, selector = "", when = "") {
      const all = names.split(/\s*\|\s*/).filter(Boolean);
      const query = selector || all.map((name) => `.${CSS.escape(name)}`).join(",");
      afterLoading(
        () => document.querySelectorAll(query).forEach((node) => all.some((name) => node.classList.contains(name)) && node.classList.remove(...all)),
        when.includes("stay"),
      );
    },
    "remove-cookie"(needle = "") {
      const matches = matcher(needle);
      const labels = location.hostname.split(".");
      const domains = labels.slice(0, -1).map((_, index) => `; domain=.${labels.slice(index).join(".")}`);
      const remove = () => {
        for (const name of cookieNames().filter(matches)) {
          for (const domain of ["", ...domains]) document.cookie = `${name}=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/${domain}`;
        }
      };
      remove();
      addEventListener("DOMContentLoaded", remove);
      addEventListener("beforeunload", remove);
    },
    "set-cookie"(name, value, path = "/") {
      if (!storable(value) || cookieNames().includes(name)) return;
      document.cookie = `${encodeURIComponent(name)}=${value}${path === "none" ? "" : "; path=/"}`;
    },
    "set-local-storage-item"(name, value) {
      if (value === "$remove$") localStorage.removeItem(name);
      else if (storable(value) || ["", "null", "undefined", "[]", "{}"].includes(value)) localStorage.setItem(name, value);
      else if (value === "emptyArr") localStorage.setItem(name, "[]");
      else if (value === "emptyObj") localStorage.setItem(name, "{}");
    },
  };

  for (const { call } of rules) {
    try {
      SCRIPTLETS[call[0]](...call.slice(1));
    } catch (_) {}
  }
})
