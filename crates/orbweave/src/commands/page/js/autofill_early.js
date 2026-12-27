(function (config) {
  "use strict";
  if (typeof document === "undefined" || window !== window.top) return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers[config.handler];
  if (!handler) return;
  const HOOK = config.channel + ":autofill";
  if (typeof window[HOOK] === "function") {
    window[HOOK].attach();
    return;
  }

  const GESTURE_LIFE = 1000;
  const WATCHED = [
    "pointerdown", "pointerup", "pointermove", "mousedown", "mouseup", "click", "dblclick", "auxclick", "contextmenu",
    "keydown", "keyup", "focusin", "input", "focusout", "scroll", "resize", "pagehide", "beforetoggle",
  ];
  const DROPS = ["input", "focusout", "scroll", "resize", "pagehide"];
  let asked = false;

  function early(answer) {
    if (early.answer) early.answer(answer);
  }

  function textual(el) {
    return !!el && el.nodeType === 1 && (el.localName === "input" || el.localName === "textarea");
  }

  function focused(field) {
    return field.isConnected && field.getRootNode().activeElement === field;
  }

  function want(field) {
    if (!textual(field)) return;
    early.field = field;
    if (asked) return;
    asked = true;
    handler.postMessage(JSON.stringify({ ow: "env", k: "autofill", ask: "script" }));
  }

  function watch(event) {
    if (early.handle) {
      early.handle(event);
      return;
    }
    if (DROPS.includes(event.type)) {
      if (event.isTrusted || event.type !== "input") early.field = null;
      return;
    }
    if (!event.isTrusted) return;
    const field = event.composedPath()[0];
    if (event.type === "pointerdown" || event.type === "click") early.gesture = performance.now();
    if (event.type === "click" && textual(field) && focused(field)) want(field);
    if (event.type === "focusin" && performance.now() - early.gesture < GESTURE_LIFE) want(field);
    if (event.type === "keyup" && event.key === "Escape") early.field = null;
    if (event.type !== "keydown" || event.isComposing) return;
    if (event.key === "Tab") early.gesture = performance.now();
    if (event.key === "ArrowDown" && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) want(field);
  }

  function note(event) {
    const field = event.composedPath()[0];
    if (event.isTrusted && field && field.localName === "select") early.changed.add(field);
  }

  function attach() {
    for (const type of WATCHED) window.addEventListener(type, watch, true);
    window.addEventListener("change", note, true);
  }

  Object.assign(early, { attach, textual, focused, changed: new WeakSet(), gesture: -Infinity, field: null, handle: null, answer: null });
  Object.defineProperty(window, HOOK, { value: early, enumerable: false, configurable: false, writable: false });
  attach();
})
