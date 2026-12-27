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
  let capture = null;
  const flags = { inputs: false, menu: !!config.menu };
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

  function onMenu(event) {
    if (!flags.menu || !(event.isTrusted || window.__orbweaveInput === true) || event.defaultPrevented || event.shiftKey) return;
    event.preventDefault();
    native(menuTarget(event));
  }

  function attach() {
    for (const type of ["click", "change", "keydown"]) document.addEventListener(type, onInput, true);
    window.addEventListener("contextmenu", onMenu, false);
  }
  attach();
})
