(function (config) {
  "use strict";
  const channel = String((config && config.channel) || "");
  if (!channel || typeof document === "undefined") return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers[String(config.handler || "agent")];
  if (!handler) return;
  const hook = channel + ":agent";
  if (typeof window[hook] === "function") {
    window[hook]({ again: true });
    return;
  }
  const bus = window.visualViewport;
  const top = window === window.top;
  const FORWARDED = { req: true, res: true, fail: true, body: true, ws: true, timing: true };
  const flags = { inputs: !!config.inputs, menu: !!config.menu };
  Object.defineProperty(window, hook, {
    value: (next) => {
      if (!next || typeof next !== "object") return;
      if (next.again) {
        attach();
        return;
      }
      flags.inputs = !!next.inputs;
      flags.menu = !!next.menu;
      if (next.settings) control({ type: "configure", config: next.settings });
    },
    enumerable: false,
    configurable: false,
    writable: false,
  });

  function native(record) {
    record.ow = "env";
    record.top = top;
    try {
      handler.postMessage(JSON.stringify(record));
    } catch (error) {
      return;
    }
  }

  function control(message) {
    try {
      bus.dispatchEvent(new CustomEvent(channel + ":control", { detail: JSON.stringify(message) }));
    } catch (error) {
      return;
    }
  }

  bus.addEventListener(
    channel,
    (event) => {
      let record;
      try {
        record = JSON.parse(String(event.detail));
      } catch (error) {
        return;
      }
      if (!record || typeof record !== "object") return;
      if (record.k === "hello") {
        control({ type: "hello" });
        return;
      }
      if (!FORWARDED[record.k]) return;
      native(record);
    },
  );
  control({ type: "hello" });

  const ROLES = { a: "link", button: "button", select: "combobox", textarea: "textbox", h1: "heading", h2: "heading", h3: "heading", img: "img", summary: "button" };
  const INPUT_ROLES = { button: "button", submit: "button", reset: "button", checkbox: "checkbox", radio: "radio", range: "slider", search: "searchbox" };

  function clean(text, max) {
    return String(text || "").replace(/\s+/g, " ").trim().slice(0, max || 80);
  }

  function roleOf(el) {
    const explicit = el.getAttribute("role");
    if (explicit) return explicit.split(/\s+/)[0];
    const tag = el.localName;
    if (tag === "a") return el.hasAttribute("href") ? "link" : null;
    if (tag === "input") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "hidden") return null;
      return INPUT_ROLES[type] || "textbox";
    }
    return ROLES[tag] || null;
  }

  function labelOf(el) {
    if (el.labels && el.labels.length) return clean(el.labels[0].innerText || el.labels[0].textContent);
    const labelled = el.getAttribute("aria-labelledby");
    if (labelled) {
      const text = labelled.split(/\s+/).map((id) => document.getElementById(id)).filter(Boolean).map((node) => node.textContent).join(" ");
      if (clean(text)) return clean(text);
    }
    const aria = el.getAttribute("aria-label");
    if (aria) return clean(aria);
    return "";
  }

  function nameOf(el) {
    const label = labelOf(el);
    if (label) return label;
    if (el.localName === "input" && /^(submit|button|reset)$/i.test(el.type || "")) return clean(el.value);
    if (el.localName === "img") return clean(el.getAttribute("alt"));
    const text = clean(el.innerText || el.textContent);
    if (text) return text;
    return clean(el.getAttribute("title") || el.getAttribute("placeholder"));
  }

  function quote(text) {
    return '"' + String(text).replace(/\\/g, "\\\\").replace(/"/g, '\\"') + '"';
  }

  function cssPath(el) {
    if (el.id && /^[A-Za-z][\w-]*$/.test(el.id) && document.querySelectorAll("#" + el.id).length === 1) return "#" + el.id;
    const parts = [];
    let node = el;
    while (node && node.nodeType === 1 && node !== document.documentElement && parts.length < 6) {
      let part = node.localName;
      if (node.id && /^[A-Za-z][\w-]*$/.test(node.id)) {
        parts.unshift("#" + node.id);
        break;
      }
      const parent = node.parentElement;
      if (parent) {
        const same = Array.prototype.filter.call(parent.children, (child) => child.localName === node.localName);
        if (same.length > 1) part += ":nth-of-type(" + (same.indexOf(node) + 1) + ")";
      }
      parts.unshift(part);
      node = parent;
    }
    return parts.join(" > ");
  }

  function interactive(el) {
    let node = el;
    while (node && node.nodeType === 1) {
      const tag = node.localName;
      if (tag === "button" || tag === "a" || tag === "input" || tag === "select" || tag === "textarea" || tag === "summary" || tag === "label") return node;
      const role = node.getAttribute("role");
      if (role && /^(button|link|checkbox|radio|tab|menuitem|option|switch|textbox|combobox)$/.test(role)) return node;
      if (node.hasAttribute("onclick") || node.hasAttribute("data-testid")) return node;
      node = node.parentElement;
    }
    return el;
  }

  function locators(el) {
    const list = [];
    const role = roleOf(el);
    const name = nameOf(el);
    const field = /^(input|textarea|select)$/.test(el.localName);
    if (role && name) list.push("role:" + role + " " + quote(name));
    const label = labelOf(el);
    if (field && label) list.push("label:" + label);
    for (const attr of ["data-testid", "data-test", "data-qa"]) {
      const value = el.getAttribute(attr);
      if (value) {
        list.push("testid:" + value);
        break;
      }
    }
    const placeholder = el.getAttribute("placeholder");
    if (field && placeholder) list.push("placeholder:" + clean(placeholder));
    const text = clean(el.innerText || el.textContent, 60);
    if (!field && text && text.length <= 40) list.push("text:" + quote(text));
    if (field && el.name) list.push("css:" + el.localName + "[name=" + quote(el.name) + "]");
    list.push("css:" + cssPath(el));
    return list;
  }

  function point(event, el) {
    if (event && (event.clientX || event.clientY)) return { x: event.clientX, y: event.clientY };
    const rect = el.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
  }

  function secret(el) {
    const type = (el.getAttribute("type") || "").toLowerCase();
    const auto = (el.getAttribute("autocomplete") || "").toLowerCase();
    const cardLike = /^\d{13,19}$/.test(String(el.value || "").replace(/[\s-]/g, ""));
    return type === "password" || cardLike || /one-time-code|cc-number|cc-csc|new-password|current-password/.test(auto);
  }

  function fieldName(el) {
    const raw = el.getAttribute("autocomplete") && !/^(on|off)$/i.test(el.getAttribute("autocomplete")) ? el.getAttribute("autocomplete") : el.name || labelOf(el) || el.id || el.getAttribute("placeholder") || "value";
    const name = String(raw).toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "");
    return name || "value";
  }

  function rectOf(el) {
    const rect = el.getBoundingClientRect();
    return { x: Math.round(rect.left), y: Math.round(rect.top), width: Math.round(rect.width), height: Math.round(rect.height) };
  }

  function onClick(event) {
    if (!flags.inputs) return;
    const target = event.target && event.target.nodeType === 1 ? interactive(event.target) : null;
    if (!target) return;
    const tag = target.localName;
    const type = (target.getAttribute("type") || "").toLowerCase();
    if (tag === "select" || (tag === "input" && !/^(button|submit|reset|image|checkbox|radio)$/.test(type)) || tag === "textarea") return;
    const where = point(event, target);
    native({ k: "input", kind: tag === "input" && /^(checkbox|radio)$/.test(type) ? "check" : "click", checked: !!target.checked, x: where.x, y: where.y, rect: rectOf(target), locators: locators(target), label: nameOf(target), trusted: event.isTrusted, t: Date.now() });
  }

  function onChange(event) {
    if (!flags.inputs) return;
    const el = event.target;
    if (!el || el.nodeType !== 1) return;
    const tag = el.localName;
    const type = (el.getAttribute("type") || "").toLowerCase();
    if (tag === "input" && /^(checkbox|radio|button|submit|reset|file)$/.test(type)) return;
    if (tag !== "input" && tag !== "textarea" && tag !== "select") return;
    const where = point(null, el);
    if (tag === "select") {
      const labels = Array.prototype.filter.call(el.options, (option) => option.selected).map((option) => clean(option.label || option.text));
      native({ k: "input", kind: "select", labels, x: where.x, y: where.y, rect: rectOf(el), locators: locators(el), field: fieldName(el), t: Date.now() });
      return;
    }
    native({ k: "input", kind: "fill", value: secret(el) ? null : String(el.value), secret: secret(el), x: where.x, y: where.y, rect: rectOf(el), locators: locators(el), field: fieldName(el), t: Date.now() });
  }

  function onKey(event) {
    if (!flags.inputs || event.repeat) return;
    const el = event.target && event.target.nodeType === 1 ? event.target : null;
    const masked = el && secret(el);
    const parts = [];
    if (event.metaKey) parts.push("Meta");
    if (event.ctrlKey) parts.push("Control");
    if (event.altKey) parts.push("Alt");
    if (event.shiftKey && String(event.key).length > 1) parts.push("Shift");
    const key = masked && String(event.key).length === 1 ? "*" : String(event.key);
    if (key === "Meta" || key === "Control" || key === "Alt" || key === "Shift") return;
    parts.push(key);
    const named = String(event.key).length > 1 || parts.length > 1;
    native({ k: "input", kind: "key", key: parts.join("+"), named, inField: !!(el && /^(input|textarea)$/.test(el.localName)), locators: named && el ? locators(el) : [], t: Date.now() });
  }

  function menuTarget(event) {
    const node = event.target && event.target.nodeType === 1 ? event.target : event.target && event.target.parentElement;
    const near = (selector) => (node && node.closest ? node.closest(selector) : null);
    const link = near("a[href]");
    const image = near("img");
    const editable = near("input, textarea, select, [contenteditable]:not([contenteditable='false'])");
    const selection = window.getSelection ? String(window.getSelection()).trim().slice(0, 2000) : "";
    return {
      k: "menu",
      link: link ? String(link.href) : null,
      linkText: link ? clean(link.innerText || link.textContent, 200) : null,
      image: image ? String(image.currentSrc || image.src || "") : null,
      selection,
      editable: !!editable,
    };
  }

  function onMenu(event) {
    if (!flags.menu || !(event.isTrusted || window.__orbweaveInput === true) || event.defaultPrevented || event.shiftKey) return;
    event.preventDefault();
    native(menuTarget(event));
  }

  function attach() {
    document.addEventListener("click", onClick, true);
    document.addEventListener("change", onChange, true);
    document.addEventListener("keydown", onKey, true);
    window.addEventListener("contextmenu", onMenu, false);
  }
  attach();
})
