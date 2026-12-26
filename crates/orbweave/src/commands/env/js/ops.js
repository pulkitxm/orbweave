const ops = (() => {
  "use strict";
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const clean = (text) => String(text || "").replace(/\s+/g, " ").trim();

  function unquote(text) {
    const value = String(text).trim();
    if (value.length >= 2 && value[0] === '"' && value[value.length - 1] === '"') return value.slice(1, -1).replace(/\\"/g, '"').replace(/\\\\/g, "\\");
    return value;
  }

  function visible(el) {
    if (!el || !el.isConnected) return false;
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) return false;
    const style = getComputedStyle(el);
    return style.visibility !== "hidden" && style.display !== "none";
  }

  function all(selector, root) {
    const out = [];
    const walk = (scope) => {
      let found;
      try {
        found = scope.querySelectorAll(selector);
      } catch (error) {
        throw Object.assign(new Error("invalid selector " + selector), { code: "not_found" });
      }
      for (const el of found) out.push(el);
      for (const host of scope.querySelectorAll("*")) if (host.shadowRoot) walk(host.shadowRoot);
    };
    walk(root || document);
    return out;
  }

  function labelText(el) {
    if (el.labels && el.labels.length) return clean(el.labels[0].innerText || el.labels[0].textContent);
    const aria = el.getAttribute("aria-label");
    if (aria) return clean(aria);
    const labelled = el.getAttribute("aria-labelledby");
    if (labelled) return clean(labelled.split(/\s+/).map((id) => document.getElementById(id)).filter(Boolean).map((node) => node.textContent).join(" "));
    return "";
  }

  function roleOf(el) {
    const explicit = el.getAttribute("role");
    if (explicit) return explicit.split(/\s+/)[0];
    const tag = el.localName;
    if (tag === "a") return el.hasAttribute("href") ? "link" : null;
    if (tag === "button" || tag === "summary") return "button";
    if (tag === "select") return "combobox";
    if (tag === "textarea") return "textbox";
    if (tag === "img") return "img";
    if (/^h[1-6]$/.test(tag)) return "heading";
    if (tag === "input") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      const roles = { button: "button", submit: "button", reset: "button", checkbox: "checkbox", radio: "radio", range: "slider", search: "searchbox", hidden: null };
      return Object.prototype.hasOwnProperty.call(roles, type) ? roles[type] : "textbox";
    }
    return null;
  }

  function nameOf(el) {
    const label = labelText(el);
    if (label) return label;
    if (el.localName === "input" && /^(submit|button|reset)$/i.test(el.type || "")) return clean(el.value);
    if (el.localName === "img") return clean(el.getAttribute("alt"));
    const text = clean(el.innerText || el.textContent);
    return text || clean(el.getAttribute("title") || el.getAttribute("placeholder"));
  }

  function smallest(candidates) {
    return candidates.filter((el) => !candidates.some((other) => other !== el && el.contains(other)));
  }

  function find(locator) {
    const raw = String(locator || "");
    const at = raw.indexOf(":");
    const kind = at > 0 ? raw.slice(0, at) : "text";
    const value = at > 0 ? raw.slice(at + 1) : raw;
    if (kind === "css") return all(value.trim());
    if (kind === "testid") {
      const id = unquote(value);
      return all("[data-testid],[data-test],[data-qa]").filter((el) => [el.getAttribute("data-testid"), el.getAttribute("data-test"), el.getAttribute("data-qa")].indexOf(id) !== -1);
    }
    if (kind === "label") {
      const wanted = unquote(value).toLowerCase();
      return all("input,textarea,select,[contenteditable=true],[role=textbox],[role=combobox],[role=checkbox]").filter((el) => labelText(el).toLowerCase() === wanted);
    }
    if (kind === "placeholder") {
      const wanted = unquote(value).toLowerCase();
      return all("[placeholder]").filter((el) => clean(el.getAttribute("placeholder")).toLowerCase() === wanted);
    }
    if (kind === "role") {
      const match = /^\s*([\w-]+)\s*(~?)\s*(.*)$/.exec(value);
      if (!match) return [];
      const role = match[1];
      const fuzzy = match[2] === "~";
      const name = match[3] ? unquote(match[3]).toLowerCase() : null;
      return all("*").filter((el) => {
        if (roleOf(el) !== role) return false;
        if (name === null) return true;
        const actual = nameOf(el).toLowerCase();
        return fuzzy ? actual.indexOf(name) !== -1 : actual === name;
      });
    }
    if (kind === "text") {
      const wanted = unquote(value).toLowerCase();
      return smallest(all("body *").filter((el) => clean(el.innerText || el.textContent).toLowerCase().indexOf(wanted) !== -1));
    }
    if (kind === "xy") {
      const parts = value.split(",").map(Number);
      const el = document.elementFromPoint(parts[0], parts[1]);
      return el ? [el] : [];
    }
    return [];
  }

  function resolve(locators) {
    const tried = [];
    for (const locator of locators || []) {
      let found = [];
      try {
        found = find(locator).filter(visible);
      } catch (error) {
        tried.push(locator + " (invalid)");
        continue;
      }
      if (found.length === 1) return { el: found[0], matched: locator };
      if (found.length > 1) {
        tried.push(locator + " (" + found.length + " matches)");
        continue;
      }
      tried.push(locator + " (no match)");
    }
    for (const locator of locators || []) {
      try {
        const found = find(locator).filter(visible);
        if (found.length > 1) return { el: found[0], matched: locator + " >> nth=0" };
      } catch (error) {
        continue;
      }
    }
    throw Object.assign(new Error("no locator matched: " + tried.join(", ")), { code: "not_found" });
  }

  function fire(el, type) {
    el.dispatchEvent(new Event(type, { bubbles: true }));
  }

  function setValue(el, value) {
    const proto = el.localName === "textarea" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, "value");
    if (setter && setter.set) setter.set.call(el, value);
    else el.value = value;
  }

  function pointer(el) {
    const rect = el.getBoundingClientRect();
    const init = { bubbles: true, cancelable: true, clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2, view: window };
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) {
      const Ctor = type.startsWith("pointer") && typeof PointerEvent === "function" ? PointerEvent : MouseEvent;
      el.dispatchEvent(new Ctor(type, init));
    }
  }

  async function step(args) {
    const tool = String(args.tool || "");
    if (tool === "press" && !(args.locators && args.locators.length)) {
      press(document.activeElement || document.body, String(args.key || args.keys || "Enter"));
      return { ok: true, matched: null };
    }
    const { el, matched } = resolve(args.locators);
    el.scrollIntoView({ block: "center", inline: "center" });
    if (args.pace) await sleep(Number(args.pace));
    if (tool === "click" || tool === "hover") {
      if (tool === "hover") {
        el.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
        return { ok: true, matched };
      }
      pointer(el);
      if (typeof el.focus === "function") el.focus();
      el.click();
      return { ok: true, matched };
    }
    if (tool === "fill" || tool === "type") {
      const value = String(args.value == null ? "" : args.value);
      if (typeof el.focus === "function") el.focus();
      if (el.isContentEditable) {
        el.textContent = value;
        fire(el, "input");
        return { ok: true, matched };
      }
      const delay = Number(args.typingDelay) || 0;
      if (delay > 0) {
        setValue(el, "");
        for (const ch of value) {
          setValue(el, el.value + ch);
          fire(el, "input");
          await sleep(delay);
        }
      } else {
        setValue(el, value);
        fire(el, "input");
      }
      fire(el, "change");
      return { ok: true, matched };
    }
    if (tool === "select") {
      const wanted = (args.labels || args.values || []).map((item) => String(item).toLowerCase());
      let selected = 0;
      for (const option of el.options || []) {
        const hit = wanted.indexOf(clean(option.label || option.text).toLowerCase()) !== -1 || wanted.indexOf(String(option.value).toLowerCase()) !== -1;
        option.selected = hit;
        if (hit) selected++;
      }
      if (!selected) throw Object.assign(new Error("no option matched " + wanted.join(", ")), { code: "not_found" });
      fire(el, "input");
      fire(el, "change");
      return { ok: true, matched };
    }
    if (tool === "set_checked" || tool === "check") {
      const wanted = args.checked !== false;
      if (!!el.checked !== wanted) el.click();
      return { ok: true, matched };
    }
    if (tool === "press") {
      if (typeof el.focus === "function") el.focus();
      press(el, String(args.key || args.keys || "Enter"));
      return { ok: true, matched };
    }
    throw Object.assign(new Error("macros cannot replay " + tool + " inside the page"), { code: "not_actionable" });
  }

  function press(el, combo) {
    const parts = combo.split("+");
    const key = parts.pop();
    const init = { key, bubbles: true, cancelable: true, metaKey: parts.indexOf("Meta") !== -1, ctrlKey: parts.indexOf("Control") !== -1, altKey: parts.indexOf("Alt") !== -1, shiftKey: parts.indexOf("Shift") !== -1 };
    const allowed = el.dispatchEvent(new KeyboardEvent("keydown", init));
    el.dispatchEvent(new KeyboardEvent("keyup", init));
    if (allowed && key === "Enter" && el.form && /^(input)$/.test(el.localName)) {
      if (typeof el.form.requestSubmit === "function") el.form.requestSubmit();
      else el.form.submit();
    }
  }

  function watch(args) {
    if (args.site && args.site !== String(self.origin)) throw new Error("the page is on " + self.origin + ", and the script was allowed on " + args.site);
    if (args.js) {
      const value = Function('"use strict"; return (' + String(args.js) + ");")();
      return { present: !!value, value: value === undefined ? null : value };
    }
    if (args.text) {
      const body = document.body ? document.body.innerText : "";
      const present = body.indexOf(String(args.text)) !== -1;
      return { present, value: present ? String(args.text) : null };
    }
    const locator = args.selector ? "css:" + args.selector : args.target;
    const found = find(locator).filter(visible);
    if (!found.length) return { present: false, value: null };
    if (String(found[0].type).toLowerCase() === "password") return { present: true, value: found[0].value ? "***" : "" };
    return { present: true, value: clean(found[0].innerText || found[0].textContent || found[0].value || "") };
  }

  function storageArea(type) {
    return type === "session" ? window.sessionStorage : window.localStorage;
  }

  function storageGet(args) {
    const area = storageArea(args.type);
    const max = Number(args.maxChars) || 2000;
    const keys = args.keys && args.keys.length ? args.keys : Array.from({ length: area.length }, (_, index) => area.key(index));
    const entries = {};
    const truncated = [];
    for (const key of keys) {
      const value = area.getItem(key);
      if (value === null) continue;
      if (value.length > max) {
        entries[key] = value.slice(0, max);
        truncated.push(key);
      } else entries[key] = value;
    }
    return { origin: location.origin, entries, truncated, total: area.length };
  }

  function storageSet(args) {
    const area = storageArea(args.type);
    if (args.clear) area.clear();
    let count = 0;
    for (const key of Object.keys(args.entries || {})) {
      const value = args.entries[key];
      if (value === null) area.removeItem(key);
      else area.setItem(key, typeof value === "string" ? value : JSON.stringify(value));
      count++;
    }
    return { origin: location.origin, count };
  }

  function localAll() {
    const items = [];
    for (let index = 0; index < localStorage.length; index++) {
      const name = localStorage.key(index);
      items.push({ name, value: localStorage.getItem(name) });
    }
    return { origin: location.origin, localStorage: items };
  }

  function plain(value, depth) {
    if (value === null || value === undefined) return null;
    if (value instanceof Date) return value.toISOString();
    if (typeof Blob === "function" && value instanceof Blob) return "[blob " + value.size + " bytes]";
    if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return "[binary " + value.byteLength + " bytes]";
    if (Array.isArray(value)) return value.map((item) => plain(item, depth + 1));
    if (typeof value === "object") {
      if (depth > 8) return "[object]";
      const out = {};
      for (const key of Object.keys(value)) out[key] = plain(value[key], depth + 1);
      return out;
    }
    if (typeof value === "bigint") return String(value);
    return value;
  }

  async function idbDump(args) {
    if (typeof indexedDB === "undefined") throw Object.assign(new Error("IndexedDB is not available"), { code: "unsupported_on_platform" });
    if (typeof indexedDB.databases === "function") {
      const list = await indexedDB.databases();
      if (!list.some((item) => item.name === args.db)) throw Object.assign(new Error("no database " + args.db + " on " + location.origin), { code: "not_found" });
    }
    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open(args.db);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    try {
      if (!db.objectStoreNames.contains(args.store)) throw Object.assign(new Error("no store " + args.store + " in " + args.db), { code: "not_found" });
      const transaction = db.transaction(args.store, "readonly");
      const store = transaction.objectStore(args.store);
      const limit = Math.max(1, Number(args.limit) || 50);
      const [rows, keys, count] = await Promise.all([
        new Promise((resolve, reject) => {
          const request = store.getAll(null, limit);
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        }),
        new Promise((resolve, reject) => {
          const request = store.getAllKeys(null, limit);
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        }),
        new Promise((resolve, reject) => {
          const request = store.count();
          request.onsuccess = () => resolve(request.result);
          request.onerror = () => reject(request.error);
        }),
      ]);
      return { origin: location.origin, rows: rows.map((value, index) => ({ key: plain(keys[index], 0), value: plain(value, 0) })), count };
    } finally {
      db.close();
    }
  }

  async function request(args) {
    const init = { method: String(args.method || "GET").toUpperCase(), headers: args.headers || {}, credentials: "include" };
    if (args.body != null && init.method !== "GET" && init.method !== "HEAD") init.body = typeof args.body === "string" ? args.body : JSON.stringify(args.body);
    const response = await fetch(args.url, init);
    const headers = {};
    response.headers.forEach((value, name) => (headers[name] = value));
    const text = await response.text();
    const max = Number(args.maxBytes) || 8192;
    const full = !!args.full;
    return {
      status: response.status,
      statusText: response.statusText,
      url: response.url,
      headers,
      mime: response.headers.get("content-type"),
      size: text.length,
      body: full ? text : text.slice(0, max),
      truncated: !full && text.length > max,
    };
  }

  return { step, watch, storageGet, storageSet, localAll, idbDump, request, find: (args) => find(args.locator).filter(visible).length };
})();
