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
  const flags = { inputs: false, menu: !!config.menu, menuKey: !!config.menuKey };
  let capture = null;
  let byKey = false;
  let own = null;
  Object.defineProperty(window, hook, {
    value: (next) => {
      if (!next || typeof next !== "object") return;
      if (next.again) {
        attach();
        return;
      }
      if (next.capture) capture = capture || next.capture(native, clean);
      flags.inputs = !!next.inputs;
      flags.menu = !!next.menu;
      flags.menuKey = !!next.menuKey;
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

  function clean(text, max) {
    return String(text || "").replace(/\s+/g, " ").trim().slice(0, max || 80);
  }

  function onInput(event) {
    if (flags.inputs && capture) capture(event);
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

  function placeOf(event) {
    let x = event.clientX;
    let y = event.clientY;
    let view = window;
    try {
      while (view !== view.parent) {
        const frame = view.frameElement;
        const rect = frame.getBoundingClientRect();
        x += rect.left + frame.clientLeft;
        y += rect.top + frame.clientTop;
        view = view.parent;
      }
    } catch (error) {
      return { x: 0, y: 0 };
    }
    return { x: x / view.innerWidth, y: y / view.innerHeight };
  }

  function onMenu(event) {
    if (event !== own && (!flags.menu || !(event.isTrusted || window.__orbweaveInput === true))) return;
    if (event.defaultPrevented || (event.shiftKey && !byKey)) return;
    event.preventDefault();
    const record = menuTarget(event);
    if (byKey) record.place = placeOf(event);
    native(record);
  }

  function keyTarget() {
    let node = document.activeElement;
    while (node && node.shadowRoot && node.shadowRoot.activeElement) node = node.shadowRoot.activeElement;
    if (node && node !== document.body && node !== document.documentElement) return { node, rect: node.getBoundingClientRect() };
    const selection = window.getSelection();
    if (selection && !selection.isCollapsed) {
      const focus = selection.focusNode;
      return { node: focus.nodeType === 1 ? focus : focus.parentElement, rect: selection.getRangeAt(0).getBoundingClientRect() };
    }
    return { node: document.body || document.documentElement, rect: { left: 0, bottom: 0 } };
  }

  function openByKey() {
    const { node, rect } = keyTarget();
    const within = (value, length) => Math.max(0, Math.min(value, length - 1));
    const place = { clientX: within(rect.left, window.innerWidth), clientY: within(rect.bottom, window.innerHeight) };
    own = new PointerEvent("contextmenu", { bubbles: true, cancelable: true, composed: true, view: window, ...place });
    node.dispatchEvent(own);
    own = null;
  }

  function onMenuKey(event) {
    if (!(event.isTrusted || window.__orbweaveInput === true)) return;
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey;
    byKey = plain && (event.shiftKey ? event.key === "F10" : event.key === "ContextMenu");
    if (!byKey || !flags.menuKey) return;
    setTimeout(() => {
      if (!event.defaultPrevented) openByKey();
    });
  }

  function onPointer() {
    byKey = false;
  }

  function afterThePage() {
    window.removeEventListener("contextmenu", onMenu, false);
    window.addEventListener("contextmenu", onMenu, false);
  }

  function attach() {
    for (const type of ["click", "change", "keydown"]) document.addEventListener(type, onInput, true);
    window.addEventListener("keydown", onMenuKey, true);
    window.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("contextmenu", afterThePage, true);
    window.addEventListener("contextmenu", onMenu, false);
  }
  attach();
})
