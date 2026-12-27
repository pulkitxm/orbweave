(function (config) {
  "use strict";
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers[String(config.handler || "agent")];
  if (!handler) return;
  const NAMES = /user|login|email|account|identifier|passw/i;
  const TOKENS = ["username", "email", "current-password", "new-password", "one-time-code"];
  let told = false;

  function signsIn(el) {
    if (!el || el.localName !== "input") return false;
    if (el.type === "password" || el.type === "email") return true;
    const tokens = (el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
    return tokens.some((token) => TOKENS.includes(token)) || NAMES.test(el.name + " " + el.id);
  }

  function tell(event) {
    if (told || !event.isTrusted || !signsIn(event.composedPath()[0])) return;
    told = true;
    handler.postMessage(JSON.stringify({ ow: "env", k: "hand" }));
  }

  window.addEventListener("keydown", (event) => {
    if (event.key.length === 1 || event.key === "Enter" || event.isComposing) tell(event);
  }, true);
  window.addEventListener("paste", tell, true);
})
