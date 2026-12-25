(function (config) {
  "use strict";
  const channel = String((config && config.channel) || "");
  if (!channel || typeof document === "undefined") return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers[String(config.handler || "agent")];
  if (!handler || !sameOriginAsTop() || (config.never || []).includes(location.origin)) return;

  const HOOK = channel + ":login";
  const ERRORS = "[aria-invalid='true'], [role='alert'], [class*='error' i], [id*='error' i], [class*='invalid' i], [class*='alert' i], [class*='danger' i]";
  const SUBMITS = "button:not([type]), button[type='submit'], input[type='submit'], input[type='image']";
  const masked = new WeakSet();
  let submitted = null;

  function sameOriginAsTop() {
    try {
      let frame = window;
      while (frame !== window.top) {
        frame = frame.parent;
        if (frame.location.origin !== location.origin) return false;
      }
      return true;
    } catch (error) {
      return false;
    }
  }

  function tokens(el) {
    return (el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
  }

  function isCode(el) {
    return tokens(el).some((token) => token === "one-time-code" || token.startsWith("cc-"));
  }

  function isPassword(el) {
    if (el.localName !== "input" || isCode(el)) return false;
    if (el.type === "password") masked.add(el);
    return masked.has(el);
  }

  function isName(el) {
    return tokens(el).some((token) => token === "username" || token === "email") || el.type === "email" || /user|login|email|account|identifier/i.test(el.name + " " + el.id);
  }

  function visible(el) {
    return el.isConnected && el.getClientRects().length > 0 && getComputedStyle(el).visibility === "visible";
  }

  function inputs(scope) {
    const list = scope.localName === "form" ? scope.elements : scope.querySelectorAll("input");
    return Array.prototype.filter.call(list, (el) => el.localName === "input");
  }

  function scopeOf(el) {
    if (el.form) return el.form;
    let node = el.parentNode;
    while (node && node.querySelectorAll) {
      if (inputs(node).some(isPassword)) return node;
      node = node.parentNode;
    }
    return el.getRootNode();
  }

  function chosenPassword(list) {
    const filled = list.filter((el) => isPassword(el) && visible(el) && el.value);
    const fresh = filled.filter((el) => tokens(el).includes("new-password"));
    const pool = fresh.length ? fresh : filled;
    if (pool.length < 2) return pool[0] || null;
    const repeated = pool.find((el, index) => pool.slice(index + 1).some((other) => other.value === el.value));
    if (repeated) return repeated;
    return pool === filled && pool.length === 2 ? pool[1] : null;
  }

  function chosenName(list, password) {
    const texts = list.filter((el) => /^(text|email|tel)$/.test(el.type) && !isPassword(el) && !isCode(el) && el.value.trim() && (password || visible(el)));
    const before = password ? texts.filter((el) => el.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING) : [];
    const found = texts.find((el) => tokens(el).includes("username")) || before.filter(isName).pop() || texts.find(isName) || before.filter(visible).pop();
    return found ? found.value.trim() : "";
  }

  function report(el) {
    const list = inputs(el.localName === "form" ? el : scopeOf(el));
    const password = chosenPassword(list);
    if (!password && list.some((field) => isPassword(field) && visible(field))) return;
    const username = chosenName(list, password);
    if (!password && !username) return;
    submitted = password;
    try {
      handler.postMessage(JSON.stringify({ ow: "env", k: "login", username, password: password ? password.value : "" }));
    } catch (error) {
      return;
    }
  }

  function submits(button) {
    if (button.form) {
      if (/^(submit|image)$/.test(button.type)) return true;
      if (button.form.querySelector(SUBMITS)) return false;
    }
    if (button.localName === "input" && button.type !== "button") return false;
    const passwords = inputs(scopeOf(button)).filter((el) => isPassword(el) && visible(el));
    return !passwords.length || passwords.some((el) => el.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING);
  }

  function elementOf(event) {
    const node = event.composedPath()[0];
    return node && node.nodeType === 1 ? node : null;
  }

  function status() {
    const list = inputs(document);
    const load = performance.getEntriesByType("navigation")[0];
    if (submitted) list.push(submitted);
    const found = {
      ready: document.readyState !== "loading",
      field: list.some((el) => isPassword(el) && visible(el)),
      error: Array.prototype.some.call(document.querySelectorAll(ERRORS), (el) => visible(el) && (el.localName === "input" || el.textContent.trim() !== "")),
      failed: !!load && load.responseStatus >= 400,
    };
    for (let index = 0; index < window.length; index += 1) {
      try {
        const inner = window[index][HOOK]();
        found.field = found.field || inner.field;
        found.error = found.error || inner.error;
      } catch (error) {
        continue;
      }
    }
    return found;
  }

  Object.defineProperty(window, HOOK, { value: status, enumerable: false, configurable: false, writable: false });

  window.addEventListener("focusin", (event) => {
    const el = elementOf(event);
    if (el) isPassword(el);
  }, true);

  window.addEventListener("submit", (event) => {
    const form = elementOf(event);
    if (event.isTrusted && form && form.localName === "form") report(form);
  }, true);

  window.addEventListener("keydown", (event) => {
    if (!event.isTrusted || event.key !== "Enter" || event.repeat || event.isComposing) return;
    const el = elementOf(event);
    if (el && el.localName === "input" && (isPassword(el) || isName(el))) report(el);
  }, true);

  window.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    const el = elementOf(event);
    const button = el && el.closest("button, input, [role='button']");
    if (button && submits(button)) report(button);
  }, true);
})
