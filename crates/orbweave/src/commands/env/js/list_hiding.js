(function (rules) {
  "use strict";
  if (!rules.length) return;
  const PAUSE = 100;
  const hidden = new Map();
  const styles = rules.filter((rule) => rule.act && rule.act.style && rule.steps.length === 1 && rule.steps[0][0] === "css");
  const scripted = rules.filter((rule) => !styles.includes(rule));

  function matcher(text) {
    const parts = /^\/(.+)\/([a-z]*)$/s.exec(text);
    if (parts) {
      const pattern = new RegExp(parts[1], parts[2].replace(/[gy]/g, ""));
      return (value) => pattern.test(value);
    }
    return (value) => value.includes(text);
  }

  function styleMatcher(text) {
    const parts = /^\/(.+)\/([a-z]*)$/s.exec(text);
    return parts ? matcher(text) : (value) => value === text;
  }

  function children(node, selector) {
    if (node === document) return node.querySelectorAll(selector);
    const start = selector.trimStart();
    if (start === selector && !/^[>+~]/.test(selector)) return node.matches(selector) ? [node] : [];
    if (!node.parentElement) return /^[+~]/.test(start) ? [] : node.querySelectorAll(`:scope ${start}`);
    const place = Array.prototype.indexOf.call(node.parentElement.children, node) + 1;
    return node.parentElement.querySelectorAll(`:scope > :nth-child(${place}) ${start}`);
  }

  const MAKERS = {
    css: (selector) => (node) => children(node, selector),
    text(needle) {
      const matches = matcher(needle);
      return (node) => (matches(node.textContent) ? [node] : []);
    },
    up(target) {
      if (typeof target === "string") {
        return (node) => [node.parentElement && node.parentElement.closest(target)];
      }
      return (node) => {
        let at = node;
        for (let count = 0; at && count < target; count += 1) at = at.parentElement;
        return [at];
      };
    },
    style(property, value, pseudo) {
      const matches = styleMatcher(value);
      return (node) => {
        const style = getComputedStyle(node, pseudo || null);
        return matches(style.getPropertyValue(property)) ? [node] : [];
      };
    },
    xpath(expression) {
      return (node) => {
        const found = document.evaluate(expression, node, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
        const nodes = [];
        for (let index = 0; index < found.snapshotLength; index += 1) nodes.push(found.snapshotItem(index));
        return nodes.filter((item) => item instanceof Element);
      };
    },
    long: (length) => (node) => (node.textContent.length >= length ? [node] : []),
    path(needle) {
      const matches = matcher(needle);
      return (node) => (matches(location.pathname + location.search) ? [node] : []);
    },
    has(lists) {
      const inner = lists.map((steps) => finder(steps, true));
      return (node) => (inner.some((find) => find(node).length) ? [node] : []);
    },
    not(lists) {
      const inner = lists.map((steps) => finder(steps, false));
      return (node) => (inner.some((find) => find(node).length) ? [] : [node]);
    },
  };

  function finder(steps, below) {
    const made = steps.map(([name, ...args], index) => {
      const nested = below && index === 0 && name === "css";
      return MAKERS[name](...(nested ? [` ${args[0]}`] : args));
    });
    const scoped = below && steps[0][0] !== "css";
    return (root) => {
      let nodes = scoped || (root === document && !["css", "xpath"].includes(steps[0][0])) ? Array.from(root.querySelectorAll("*")) : [root];
      for (const step of made) {
        const next = new Set();
        for (const node of nodes) for (const found of step(node)) if (found) next.add(found);
        if (!next.size) return [];
        nodes = Array.from(next);
      }
      return nodes;
    };
  }

  const active = [];
  for (const rule of scripted) {
    try {
      active.push({ find: finder(rule.steps, false), act: rule.act });
    } catch (_) {}
  }

  function put(node, name, value) {
    if (!node.style) return;
    if (!hidden.has(node)) hidden.set(node, new Map());
    const saved = hidden.get(node);
    if (!saved.has(name)) saved.set(name, [node.style.getPropertyValue(name), node.style.getPropertyPriority(name)]);
    if (node.style.getPropertyValue(name) !== value || node.style.getPropertyPriority(name) !== "important") {
      node.style.setProperty(name, value, "important");
    }
  }

  function declarations(text) {
    const probe = document.createElement("i");
    probe.style.cssText = text;
    return Array.from(probe.style, (name) => [name, probe.style.getPropertyValue(name)]);
  }

  function pass() {
    const kept = new Set();
    for (const rule of active) {
      let nodes = [];
      try {
        nodes = rule.find(document);
      } catch (_) {
        rule.broken = true;
      }
      for (const node of nodes) {
        if (node === document.documentElement || node === document.body) continue;
        if (rule.act === "remove") {
          node.remove();
          continue;
        }
        kept.add(node);
        const wanted = rule.act ? declarations(rule.act.style) : [["display", "none"]];
        wanted.forEach(([name, value]) => put(node, name, value));
      }
    }
    for (const [node, saved] of hidden) {
      if (kept.has(node)) continue;
      saved.forEach(([value, priority], name) => {
        if (value) node.style.setProperty(name, value, priority);
        else node.style.removeProperty(name);
      });
      hidden.delete(node);
    }
  }

  let timer = 0;
  let pause = PAUSE;
  function run() {
    timer = 0;
    const started = performance.now();
    pass();
    pause = Math.min(5000, Math.max(PAUSE, (performance.now() - started) * 20));
  }

  function start() {
    run();
    new MutationObserver(() => {
      if (!timer) timer = setTimeout(run, pause);
    }).observe(document, { childList: true, subtree: true, characterData: true });
  }

  if (styles.length) {
    const sheet = new CSSStyleSheet();
    for (const rule of styles) {
      try {
        sheet.insertRule(`${rule.steps[0][1]} {${rule.act.style}}`);
      } catch (_) {}
    }
    const attach = () => {
      if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    };
    attach();
    addEventListener("DOMContentLoaded", attach, { once: true });
  }
  if (!active.length) return;
  if (document.readyState === "loading") addEventListener("DOMContentLoaded", start, { once: true });
  else start();
})
