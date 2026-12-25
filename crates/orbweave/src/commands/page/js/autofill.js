(function (config) {
  "use strict";
  const channel = String((config && config.channel) || "");
  if (!channel || typeof document === "undefined" || window !== window.top) return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers[String(config.handler || "agent")];
  if (!handler) return;

  const CHOICE_DELAY = 500;
  const GESTURE_LIFE = 1000;
  const EDGE = 8;
  const GAP = 4;
  const USERNAME = /user|e ?mail|log ?in|sign ?in|account|phone|identifier/;
  const CODE = /\bt?otp|\b(mfa|2fa)\b|\bone time (code|pass\w*|pin)\b|\btwo (factor|step)\b|\bverification code\b|\bauth\w* code\b/;
  const CSS = `
:host { color-scheme: light dark; }
.panel { box-sizing: border-box; width: 100%; max-height: 280px; overflow-y: auto; padding: 4px; border: 1px solid #e4e4e7; border-radius: 8px; background: #ffffff; color: #18181b; font: 13px/18px system-ui, sans-serif; text-align: start; box-shadow: 0 8px 24px rgb(0 0 0 / 0.16); cursor: default; user-select: none; -webkit-user-select: none; }
.site { padding: 4px 8px; color: #52525b; font-size: 12px; line-height: 16px; overflow-wrap: anywhere; }
.row { padding: 6px 8px; border-radius: 6px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; unicode-bidi: isolate; }
.row[aria-selected="true"] { background: rgb(0 0 0 / 0.1); outline: 2px solid #4f46e5; outline-offset: -2px; }
.status { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
@media (prefers-color-scheme: dark) {
  .panel { border-color: #2a2a2e; background: #232327; color: #ededef; }
  .site { color: #a1a1aa; }
  .row[aria-selected="true"] { background: rgb(255 255 255 / 0.13); outline-color: #818cf8; }
}
`;

  let gesture = -Infinity;
  let pending = null;
  let open = null;

  function send(record) {
    record.ow = "env";
    record.k = "autofill";
    try {
      handler.postMessage(JSON.stringify(record));
    } catch (error) {
      return;
    }
  }

  function kindOf(el) {
    return (el.getAttribute("type") || "text").toLowerCase();
  }

  function autoOf(el) {
    return (el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
  }

  function hintOf(el) {
    const labels = Array.from(el.labels || []).map((label) => label.textContent);
    return [el.getAttribute("name"), el.id, el.getAttribute("placeholder"), el.getAttribute("aria-label"), ...labels]
      .join(" ")
      .replace(/([a-z])([A-Z])/g, "$1 $2")
      .replace(/[^A-Za-z0-9]+/g, " ")
      .toLowerCase();
  }

  function usable(el) {
    return !el.disabled && !el.readOnly && el.getClientRects().length > 0;
  }

  function codeTarget(field, fields) {
    const auto = autoOf(field);
    const named = ["text", "tel", "number"].includes(kindOf(field)) && !auto.some((token) => /^(cc-|username|email)/.test(token)) && CODE.test(hintOf(field));
    if (!auto.includes("one-time-code") && !named) return null;
    const boxes = fields.filter((el) => el.maxLength === 1 && ["text", "tel", "number", "password"].includes(kindOf(el)));
    return { code: boxes.length >= 4 && boxes.includes(field) ? boxes : [field] };
  }

  function loginTarget(field, fields) {
    const secrets = fields.filter((el) => kindOf(el) === "password");
    const known = secrets.filter((el) => !autoOf(el).includes("new-password"));
    const password = known.find((el) => autoOf(el).includes("current-password")) || (secrets.length === 1 ? known[0] : null) || null;
    const before = password ? fields.slice(0, fields.indexOf(password)) : fields;
    const texts = before.filter((el) => ["text", "email", "tel"].includes(kindOf(el)));
    let username = texts.find((el) => autoOf(el).includes("username")) || null;
    if (!password && (secrets.length || !username)) return null;
    if (!username) username = texts.find((el) => autoOf(el).includes("email") || kindOf(el) === "email") || texts.reverse().find((el) => USERNAME.test(hintOf(el))) || null;
    if (field !== username && field !== password) return null;
    return { username, password };
  }

  function targetOf(field) {
    if (!field || field.nodeType !== 1 || field.localName !== "input" || !usable(field)) return null;
    const fields = Array.from(field.getRootNode().querySelectorAll("input")).filter((el) => el.form === field.form && usable(el));
    return codeTarget(field, fields) || loginTarget(field, fields);
  }

  function focused(field) {
    return field.isConnected && field.getRootNode().activeElement === field;
  }

  function ask(field) {
    if ((open && open.field === field) || (pending && pending.field === field)) return;
    close();
    const target = targetOf(field);
    if (!target) return;
    pending = { field, target };
    send({ ask: "list", code: !!target.code });
  }

  function close() {
    pending = null;
    if (!open) return;
    const { host } = open;
    open = null;
    host.remove();
  }

  function container(field) {
    for (let node = field; node; node = node.parentNode || node.host) {
      if (node.nodeType === 1 && node.matches("dialog[open], [popover]")) return node;
    }
    return document.body || document.documentElement;
  }

  function otherLayers(field, host) {
    const found = [];
    for (const selector of [":popover-open", ":modal", ":fullscreen"]) {
      try {
        found.push(...document.querySelectorAll(selector));
      } catch (error) {
        continue;
      }
    }
    const inside = (layer) => {
      for (let node = field; node; node = node.parentNode || node.host) if (node === layer) return true;
      return false;
    };
    return found.filter((layer) => layer !== host && !inside(layer));
  }

  function element(name, className, text) {
    const el = document.createElement(name);
    if (className) el.className = className;
    if (text) el.textContent = text;
    return el;
  }

  function place(host, name, value) {
    host.style.setProperty(name, value, "important");
  }

  function show(field, target, logins) {
    const anchor = field.getBoundingClientRect();
    if (anchor.bottom < 0 || anchor.top > innerHeight || anchor.right < 0 || anchor.left > innerWidth) return;
    if (otherLayers(field, null).length) return;
    const host = element("div");
    const shadow = host.attachShadow({ mode: "closed" });
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(CSS);
    shadow.adoptedStyleSheets = [sheet];
    const title = (target.code ? "One-time code for " : "Saved logins for ") + location.host;
    const panel = element("div", "panel");
    const list = element("div");
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-label", title);
    const rows = logins.map((login) => {
      const row = element("div", "row", String(login.username || "") || "No user name");
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", "false");
      list.append(row);
      return row;
    });
    const status = element("div", "status");
    status.setAttribute("role", "status");
    panel.append(element("div", "site", title), list);
    shadow.append(panel, status);
    const width = Math.min(Math.max(anchor.width, 240), 360, innerWidth - 2 * EDGE);
    const left = Math.max(EDGE, Math.min(anchor.left, innerWidth - width - EDGE));
    const base = { all: "initial", display: "block", position: "fixed", margin: "0", "z-index": "2147483647", width: width + "px", left: left + "px", top: "0px" };
    for (const [name, value] of Object.entries(base)) place(host, name, value);
    host.popover = "manual";
    container(field).append(host);
    if (typeof host.showPopover === "function") host.showPopover();
    const space = innerHeight - 2 * EDGE;
    if (panel.offsetHeight > space) panel.style.maxHeight = space + "px";
    const height = panel.offsetHeight;
    const above = anchor.top - GAP - height;
    const below = anchor.bottom + GAP;
    const top = below + height > innerHeight - EDGE && above >= EDGE ? above : below;
    place(host, "top", Math.max(EDGE, Math.min(top, innerHeight - height - EDGE)) + "px");
    const rect = panel.getBoundingClientRect();
    open = { field, target, logins, host, shadow, panel, rows, status, rect, active: -1, shown: performance.now() };
    const count = logins.length === 1 ? "1 login" : logins.length + " logins";
    setTimeout(() => announce(title + ". " + count + ". Press the down arrow to choose."), 100);
  }

  function announce(text) {
    if (open) open.status.textContent = text;
  }

  function activate(index, spoken) {
    if (!open || open.active === index) return;
    open.active = index;
    open.rows.forEach((row, at) => row.setAttribute("aria-selected", String(at === index)));
    if (!spoken) return;
    open.rows[index].scrollIntoView({ block: "nearest" });
    announce(open.rows[index].textContent + ", " + (index + 1) + " of " + open.rows.length);
  }

  function clearStyle(el) {
    const style = getComputedStyle(el);
    const none = (value) => !value || value === "none";
    return (
      Number(style.opacity) === 1 &&
      style.visibility === "visible" &&
      none(style.filter) &&
      none(style.clipPath) &&
      none(style.maskImage || style.webkitMaskImage) &&
      (!style.mixBlendMode || style.mixBlendMode === "normal")
    );
  }

  function exposed() {
    const { field, host, panel, rect, shown } = open;
    if (performance.now() - shown < CHOICE_DELAY || !host.isConnected || !focused(field)) return false;
    if (otherLayers(field, host).length) return false;
    const now = panel.getBoundingClientRect();
    if (["left", "top", "width", "height"].some((side) => Math.abs(now[side] - rect[side]) > 1)) return false;
    for (const pseudo of ["::before", "::after"]) {
      if (!["none", "normal", ""].includes(getComputedStyle(host, pseudo).content)) return false;
    }
    for (let node = host; node; node = node.parentNode || node.host) {
      if (node.nodeType === 1 && !clearStyle(node)) return false;
    }
    const root = host.getRootNode();
    for (let across = 0; across <= 4; across++) {
      for (let down = 0; down <= 8; down++) {
        const x = rect.left + 6 + ((rect.width - 12) * across) / 4;
        const y = rect.top + 6 + ((rect.height - 12) * down) / 8;
        if (root.elementFromPoint(x, y) !== host) return false;
      }
    }
    return true;
  }

  async function choose(index) {
    if (!open || !open.logins[index] || !exposed()) return;
    const { target, logins } = open;
    gesture = -Infinity;
    close();
    const names = Object.keys(target).filter((name) => target[name]);
    const found = await __orbweave.run({ op: "eval", args: {} }, async () => names.map((name) => target[name]));
    const fields = {};
    names.forEach((name, at) => {
      const value = found.value[at];
      fields[name] = Array.isArray(value) ? value.map((item) => item.ref) : value.ref;
    });
    send({ ask: "fill", id: logins[index].id, fields, loaded: String(performance.timeOrigin) });
  }

  function swallow(event) {
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function onPointer(event) {
    if (!open || event.composedPath()[0] !== open.host) {
      if (event.isTrusted && (event.type === "pointerdown" || event.type === "click")) gesture = performance.now();
      return;
    }
    swallow(event);
    if (!event.isTrusted) return;
    const hit = open.shadow.elementFromPoint(event.clientX, event.clientY);
    const index = open.rows.indexOf(hit);
    if (index < 0) return;
    if (event.type === "pointermove") activate(index, false);
    if (event.type === "click" && event.button === 0) choose(index);
  }

  function onKey(event) {
    if (!event.isTrusted || event.isComposing) return;
    const field = event.composedPath()[0];
    if (event.key === "Tab") gesture = performance.now();
    const plain = !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
    if (!plain) return;
    if (!open || !open.host.isConnected || open.field !== field) {
      if (event.key === "ArrowDown") {
        close();
        ask(field);
      }
      return;
    }
    const count = open.rows.length;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      swallow(event);
      const step = event.key === "ArrowDown" ? 1 : -1;
      activate(open.active < 0 ? (step > 0 ? 0 : count - 1) : (open.active + step + count) % count, true);
    } else if (event.key === "Escape") {
      swallow(event);
      close();
    } else if (event.key === "Enter" && open.active >= 0) {
      swallow(event);
      choose(open.active);
    } else if (event.key === "Enter") {
      close();
    }
  }

  for (const type of ["pointerdown", "pointerup", "pointermove", "mousedown", "mouseup", "click", "dblclick", "auxclick", "contextmenu"]) {
    window.addEventListener(type, onPointer, true);
  }
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("keyup", (event) => event.isTrusted && event.key === "Escape" && close(), true);
  window.addEventListener(
    "click",
    (event) => {
      const field = event.composedPath()[0];
      if (event.isTrusted && field && field.nodeType === 1 && field.localName === "input" && focused(field)) ask(field);
    },
    true,
  );
  window.addEventListener(
    "focusin",
    (event) => {
      if (event.isTrusted && performance.now() - gesture < GESTURE_LIFE) ask(event.composedPath()[0]);
    },
    true,
  );
  window.addEventListener("input", (event) => event.isTrusted && close(), true);
  for (const type of ["focusout", "scroll", "resize", "pagehide"]) window.addEventListener(type, close, true);
  window.addEventListener("beforetoggle", (event) => open && event.composedPath()[0] !== open.host && close(), true);

  Object.defineProperty(window, channel + ":autofill", {
    value: (answer) => {
      if (!pending || !answer || !Array.isArray(answer.logins) || !answer.logins.length) return;
      const { field, target } = pending;
      pending = null;
      if (!!answer.code === !!target.code && focused(field)) show(field, target, answer.logins);
    },
    enumerable: false,
    configurable: false,
    writable: false,
  });
})
