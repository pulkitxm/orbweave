(function (config) {
  "use strict";
  const host = globalThis;
  if (host.__orbweave && typeof host.__orbweave.run === "function") return host.__orbweave;
  const channel = String((config && config.channel) || "");

  const refuseCookies = () => {
    throw new Error("scripts in the agent world cannot use cookies; use cookies_get");
  };
  if (typeof Document === "function") Object.defineProperty(Document.prototype, "cookie", { get: refuseCookies, set: refuseCookies, enumerable: true, configurable: false });
  if ("cookieStore" in host) Object.defineProperty(host, "cookieStore", { get: refuseCookies, enumerable: true, configurable: false });

  const ELEMENT_NODE = 1;
  const TEXT_NODE = 3;
  const DOCUMENT_NODE = 9;
  const FRAGMENT_NODE = 11;
  const NAME_MAX = 100;
  const VALUE_MAX = 60;
  const TEXT_MAX = 200;
  const ACTION_TIMEOUT = 2000;
  const WAIT_TIMEOUT = 5000;
  const LOG_LIMIT = 1000;
  const SNAPSHOT_KEEP = 8;

  const errors = (() => {
    function fail(code, message) {
      return { code, message: String(message) };
    }
    function normalize(error, fallbackCode) {
      if (error && typeof error === "object" && typeof error.code === "string" && typeof error.message === "string") return error;
      const message = error && typeof error === "object" && "message" in error ? String(error.message) : String(error);
      return fail(fallbackCode, message);
    }
    return { fail, normalize };
  })();
  const fail = errors.fail;

  const text = (() => {
    function norm(value) {
      return String(value == null ? "" : value)
        .replace(/\s+/g, " ")
        .trim();
    }
    function sliceWhole(value, end) {
      const code = value.charCodeAt(end - 1);
      return value.slice(0, code >= 0xd800 && code <= 0xdbff ? end - 1 : end);
    }
    function clip(value, limit) {
      return value.length > limit ? sliceWhole(value, Math.max(0, limit - 3)) + "..." : value;
    }
    function quote(value) {
      return JSON.stringify(value);
    }
    function matcher(pattern, exact) {
      const source = String(pattern);
      const slash = source.lastIndexOf("/");
      if (source.length > 2 && source[0] === "/" && slash > 0) {
        let expression;
        try {
          expression = new RegExp(source.slice(1, slash), source.slice(slash + 1).replace(/[gy]/g, ""));
        } catch (error) {
          throw fail("invalid_args", "bad pattern " + source + ": " + error.message);
        }
        return (value) => expression.test(value);
      }
      const wanted = norm(source).toLowerCase();
      if (exact) return (value) => norm(value).toLowerCase() === wanted;
      return (value) => norm(value).toLowerCase().includes(wanted);
    }
    function globMatcher(pattern) {
      const source = String(pattern);
      const slash = source.lastIndexOf("/");
      if (source.length > 2 && source[0] === "/" && slash > 0) return matcher(source, false);
      if (!source.includes("*")) return (value) => value.includes(source);
      const escaped = source
        .split("*")
        .map((piece) => piece.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
        .join(".*");
      const expression = new RegExp("^" + escaped + "$");
      return (value) => expression.test(value);
    }
    return { norm, clip, sliceWhole, quote, matcher, globMatcher };
  })();
  const norm = text.norm;
  const clip = text.clip;

  function attempt(action, fallback) {
    try {
      return action();
    } catch (error) {
      return fallback;
    }
  }

  const clock = {
    now: () => (host.performance && typeof performance.now === "function" ? performance.now() : Date.now()),
    halts: 0,
    unlessHalted: (start) => {
      const started = clock.halts;
      return new Promise((resolve, reject) =>
        start(() => (clock.halts === started ? resolve() : reject(fail("paused_by_user", "the user stopped this action")))),
      );
    },
    sleep: (ms) => clock.unlessHalted((finish) => setTimeout(finish, ms)),
    frame: () =>
      clock.unlessHalted((finish) => {
        if (typeof host.requestAnimationFrame === "function") host.requestAnimationFrame(finish);
        setTimeout(finish, 50);
      }),
  };

  const args = (() => {
    function object(value, name) {
      if (value == null) return {};
      if (typeof value !== "object" || Array.isArray(value)) throw fail("invalid_args", name + " must be an object");
      return value;
    }
    function string(source, key, fallback) {
      const value = source[key];
      if (value == null) return fallback;
      if (typeof value !== "string") throw fail("invalid_args", key + " must be a string");
      return value;
    }
    function number(source, key, fallback) {
      const value = source[key];
      if (value == null) return fallback;
      if (typeof value !== "number" || !Number.isFinite(value)) throw fail("invalid_args", key + " must be a number");
      return value;
    }
    function flag(source, key, fallback) {
      const value = source[key];
      if (value == null) return fallback;
      if (typeof value !== "boolean") throw fail("invalid_args", key + " must be a boolean");
      return value;
    }
    function list(source, key) {
      const value = source[key];
      if (value == null) return null;
      if (!Array.isArray(value)) throw fail("invalid_args", key + " must be an array");
      return value;
    }
    return { object, string, number, flag, list };
  })();

  const dom = (() => {
    const own = new WeakSet();
    function viewOf(node) {
      const doc = node && (node.nodeType === DOCUMENT_NODE ? node : node.ownerDocument);
      return (doc && doc.defaultView) || host;
    }
    function docOf(node) {
      return node.nodeType === DOCUMENT_NODE ? node : node.ownerDocument;
    }
    function style(el, cache) {
      if (cache && cache.has(el)) return cache.get(el);
      let computed = null;
      try {
        computed = viewOf(el).getComputedStyle(el);
      } catch (error) {
        computed = null;
      }
      const result = computed || { display: "", visibility: "", cursor: "", opacity: "1" };
      if (cache) cache.set(el, result);
      return result;
    }
    function frameDocument(frame) {
      try {
        const doc = frame.contentDocument;
        return doc && doc.documentElement ? doc : null;
      } catch (error) {
        return null;
      }
    }
    function isFrame(el) {
      return el.localName === "iframe" || el.localName === "frame";
    }
    function flatChildren(node) {
      if (node.nodeType === ELEMENT_NODE) {
        if (node.shadowRoot) return Array.from(node.shadowRoot.childNodes);
        if (node.localName === "slot" && typeof node.assignedNodes === "function") {
          const assigned = node.assignedNodes({ flatten: true });
          if (assigned.length) return Array.from(assigned);
        }
      }
      return Array.from(node.childNodes || []);
    }
    function flatParent(node) {
      if (node.assignedSlot) return node.assignedSlot;
      if (node.parentNode && node.parentNode.nodeType === FRAGMENT_NODE && node.parentNode.host) return node.parentNode.host;
      return node.parentNode;
    }
    function contains(ancestor, node) {
      for (let current = node; current; current = flatParent(current)) if (current === ancestor) return true;
      return false;
    }
    function deepActive(doc) {
      let active = doc.activeElement;
      for (;;) {
        if (!active) return null;
        if (active.shadowRoot && active.shadowRoot.activeElement) {
          active = active.shadowRoot.activeElement;
          continue;
        }
        if (isFrame(active)) {
          const inner = frameDocument(active);
          if (inner && inner.activeElement && inner.activeElement !== inner.body) {
            active = inner.activeElement;
            continue;
          }
        }
        return active;
      }
    }
    function eachElement(scope, visit) {
      const stack = [scope];
      while (stack.length) {
        const node = stack.pop();
        if (node.nodeType === ELEMENT_NODE) {
          if (own.has(node)) continue;
          if (visit(node) === false) return;
        }
        const pending = [];
        const kids = node.children || [];
        for (let i = 0; i < kids.length; i++) pending.push(kids[i]);
        if (node.nodeType === ELEMENT_NODE) {
          if (node.shadowRoot) pending.unshift(node.shadowRoot);
          if (isFrame(node)) {
            const inner = frameDocument(node);
            if (inner) pending.push(inner.documentElement);
          }
        } else if (node.nodeType === DOCUMENT_NODE && !node.children && node.documentElement) {
          pending.push(node.documentElement);
        }
        for (let i = pending.length - 1; i >= 0; i--) stack.push(pending[i]);
      }
    }
    function queryAll(selector, scope, enough) {
      const parts = selector.split(">>>").map((part) => part.trim());
      if (parts.some((part) => !part)) throw fail("invalid_args", "bad selector " + selector);
      let roots = [scope];
      for (let index = 0; index < parts.length; index++) {
        const next = [];
        const seen = new Set();
        for (const root of roots) {
          const base = index === 0 ? root : root.shadowRoot;
          if (!base) continue;
          const found = index === 0 && parts.length === 1 ? deepSelect(base, parts[index], enough) : select(base, parts[index]);
          for (const el of found) {
            if (seen.has(el)) continue;
            seen.add(el);
            next.push(el);
          }
        }
        roots = next;
      }
      return roots;
    }
    function select(base, selector) {
      try {
        return Array.from(base.querySelectorAll(selector));
      } catch (error) {
        throw fail("invalid_args", "bad selector " + selector + ": " + error.message);
      }
    }
    function deepSelect(scope, selector, enough) {
      const found = select(scope, selector).filter((el) => !own.has(el));
      if (enough && found.length >= enough) return found;
      const nested = [];
      eachElement(scope, (el) => {
        if (el.shadowRoot) nested.push(el.shadowRoot);
        if (isFrame(el)) {
          const inner = frameDocument(el);
          if (inner) nested.push(inner);
        }
      });
      const seen = new Set(found);
      for (const root of nested) {
        for (const el of select(root, selector)) {
          if (seen.has(el) || own.has(el)) continue;
          seen.add(el);
          found.push(el);
        }
      }
      return found;
    }
    function frameOffset(doc) {
      let x = 0;
      let y = 0;
      let view = doc.defaultView;
      while (view) {
        let frame = null;
        try {
          frame = view.frameElement;
        } catch (error) {
          frame = null;
        }
        if (!frame) break;
        const rect = frame.getBoundingClientRect();
        const frameStyle = style(frame, null);
        x += rect.left + (frame.clientLeft || 0) + (parseFloat(frameStyle.paddingLeft) || 0);
        y += rect.top + (frame.clientTop || 0) + (parseFloat(frameStyle.paddingTop) || 0);
        view = viewOf(frame);
      }
      return { x, y };
    }
    function topView(doc) {
      let view = doc.defaultView || host;
      for (;;) {
        let frame = null;
        try {
          frame = view.frameElement;
        } catch (error) {
          frame = null;
        }
        if (!frame) return view;
        view = viewOf(frame);
      }
    }
    function isEditable(el) {
      if (el.isContentEditable) return true;
      const value = el.getAttribute && el.getAttribute("contenteditable");
      return value === "" || value === "true" || value === "plaintext-only";
    }
    return { own, viewOf, docOf, style, frameDocument, isFrame, flatChildren, flatParent, contains, deepActive, eachElement, queryAll, frameOffset, topView, isEditable };
  })();

  const refs = (() => {
    const refOf = new WeakMap();
    const records = new Map();
    const nodeIds = new WeakMap();
    let refSequence = 0;
    let nodeSequence = 0;
    const weak = typeof WeakRef === "function";
    const REF_PATTERN = /^(f\d+)?e\d+$/;
    function isRef(value) {
      return typeof value === "string" && REF_PATTERN.test(value);
    }
    function nodeId(el) {
      let id = nodeIds.get(el);
      if (!id) {
        id = ++nodeSequence;
        nodeIds.set(el, id);
      }
      return id;
    }
    function refFor(el, hint) {
      let ref = refOf.get(el);
      if (!ref) {
        ref = "e" + ++refSequence;
        refOf.set(el, ref);
        const print = hint ? { tag: el.localName, role: hint.role, name: hint.name } : roles.fingerprint(el);
        const doc = el.ownerDocument;
        records.set(ref, { holder: weak ? new WeakRef(el) : el, print, doc: weak && doc ? new WeakRef(doc) : doc, node: nodeId(el) });
        if (refSequence % 500 === 0) prune();
      }
      return ref;
    }
    function existing(el) {
      return refOf.get(el) || null;
    }
    function prune() {
      for (const [ref, record] of records) {
        if (!held(record)) records.delete(ref);
      }
    }
    function held(record) {
      return weak ? record.holder.deref() : record.holder;
    }
    function printKey(tag, role, name) {
      return [tag, role || "", name].join("\n");
    }
    function adopt(nodes) {
      const live = new Map();
      for (const node of nodes) {
        const key = printKey(node.el.localName, node.role, node.name);
        live.set(key, (live.get(key) || 0) + 1);
      }
      const fresh = nodes.filter((node) => node.name && !refOf.has(node.el) && live.get(printKey(node.el.localName, node.role, node.name)) === 1);
      if (!fresh.length) return;
      const lost = new Map();
      for (const [ref, record] of records) {
        const el = held(record);
        if ((el && el.isConnected) || !record.print.name) continue;
        const key = printKey(record.print.tag, record.print.role, record.print.name);
        lost.set(key, lost.has(key) ? null : ref);
      }
      for (const node of fresh) {
        const ref = lost.get(printKey(node.el.localName, node.role, node.name));
        const record = ref ? records.get(ref) : null;
        const doc = record && (weak && record.doc ? record.doc.deref() : record.doc);
        if (!record || doc !== node.el.ownerDocument) continue;
        release(ref, held(record));
        record.holder = weak ? new WeakRef(node.el) : node.el;
        refOf.set(node.el, ref);
        nodeIds.set(node.el, record.node);
      }
    }
    function release(ref, el) {
      if (!el || refOf.get(el) !== ref) return;
      refOf.delete(el);
      nodeIds.delete(el);
    }
    function resume(floor) {
      refSequence = Math.max(refSequence, floor);
    }
    function deref(ref) {
      if (!isRef(ref)) throw fail("invalid_args", "bad ref " + ref);
      const record = records.get(ref);
      if (!record) throw fail("not_found", "unknown ref @" + ref);
      const el = held(record);
      if (el && el.isConnected) return el;
      const doc = weak && record.doc ? record.doc.deref() : record.doc;
      const again = doc ? roles.refind(record.print, doc) : null;
      if (again) {
        release(ref, el);
        record.holder = weak ? new WeakRef(again) : again;
        if (!refOf.has(again)) refOf.set(again, ref);
        return again;
      }
      throw fail("detached", "@" + ref + " (" + [record.print.role || record.print.tag, record.print.name ? text.quote(record.print.name) : ""].join(" ").trim() + ") is no longer on the page");
    }
    return { isRef, nodeId, refFor, existing, adopt, resume, issued: () => refSequence, deref };
  })();

  const roles = (() => {
    const named = (el) => !!(norm(el.getAttribute("aria-label")) || norm(el.getAttribute("aria-labelledby")) || norm(el.getAttribute("title")));
    const SECTIONING = new Set(["article", "aside", "main", "nav", "section"]);
    function inSectioning(el) {
      for (let node = el.parentElement; node; node = node.parentElement) {
        if (SECTIONING.has(node.localName)) return true;
        const role = node.getAttribute("role");
        if (role === "article" || role === "complementary" || role === "main" || role === "navigation" || role === "region") return true;
      }
      return false;
    }
    function inputRole(el) {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "hidden") return null;
      if (type === "button" || type === "submit" || type === "reset" || type === "image") return "button";
      if (type === "checkbox") return el.hasAttribute("switch") ? "switch" : "checkbox";
      if (type === "radio") return "radio";
      if (type === "range") return "slider";
      if (type === "number") return "spinbutton";
      if (type === "file") return "button";
      if (type === "search") return el.hasAttribute("list") ? "combobox" : "searchbox";
      if (type === "color" || type === "date" || type === "datetime-local" || type === "month" || type === "time" || type === "week") return "textbox";
      return el.hasAttribute("list") ? "combobox" : "textbox";
    }
    function cellRole(el) {
      for (let node = el.parentElement; node; node = node.parentElement) {
        if (node.localName === "table") {
          const role = node.getAttribute("role");
          return role === "grid" || role === "treegrid" ? "gridcell" : "cell";
        }
      }
      return "cell";
    }
    function headerRole(el) {
      const scope = (el.getAttribute("scope") || "").toLowerCase();
      if (scope === "row" || scope === "rowgroup") return "rowheader";
      if (scope === "col" || scope === "colgroup") return "columnheader";
      const row = el.parentElement;
      if (row && row.parentElement && row.parentElement.localName === "tbody") {
        const cells = row.children;
        if (cells.length > 1 && cells[0] === el) {
          for (let i = 1; i < cells.length; i++) if (cells[i].localName === "td") return "rowheader";
        }
      }
      return "columnheader";
    }
    const IMPLICIT = {
      a: (el) => (el.hasAttribute("href") ? "link" : null),
      area: (el) => (el.hasAttribute("href") ? "link" : null),
      article: () => "article",
      aside: () => "complementary",
      blockquote: () => "blockquote",
      button: () => "button",
      caption: () => "caption",
      datalist: () => "listbox",
      dd: () => "definition",
      details: () => "group",
      dialog: () => "dialog",
      dt: () => "term",
      fieldset: () => "group",
      figure: () => "figure",
      footer: (el) => (inSectioning(el) ? null : "contentinfo"),
      form: (el) => (named(el) ? "form" : null),
      h1: () => "heading",
      h2: () => "heading",
      h3: () => "heading",
      h4: () => "heading",
      h5: () => "heading",
      h6: () => "heading",
      header: (el) => (inSectioning(el) ? null : "banner"),
      hr: () => "separator",
      iframe: () => "iframe",
      frame: () => "iframe",
      img: (el) => (el.getAttribute("alt") === "" && !named(el) ? "presentation" : "img"),
      input: inputRole,
      li: () => "listitem",
      main: () => "main",
      menu: () => "list",
      meter: () => "meter",
      nav: () => "navigation",
      ol: () => "list",
      optgroup: () => "group",
      option: () => "option",
      output: () => "status",
      p: () => "paragraph",
      progress: () => "progressbar",
      search: () => "search",
      section: (el) => (named(el) ? "region" : null),
      select: (el) => (el.hasAttribute("multiple") || Number(el.getAttribute("size")) > 1 ? "listbox" : "combobox"),
      summary: () => "button",
      svg: (el) => (named(el) || Array.from(el.children || []).some((child) => child.localName === "title") ? "img" : null),
      table: () => "table",
      tbody: () => "rowgroup",
      td: cellRole,
      textarea: () => "textbox",
      tfoot: () => "rowgroup",
      th: headerRole,
      thead: () => "rowgroup",
      tr: () => "row",
      ul: () => "list",
    };
    function isFocusable(el) {
      if (el.hasAttribute("tabindex")) return true;
      const tag = el.localName;
      if (tag === "a" || tag === "area") return el.hasAttribute("href");
      if (tag === "button" || tag === "input" || tag === "select" || tag === "textarea") return !el.hasAttribute("disabled");
      if (tag === "summary" || tag === "iframe") return true;
      return dom.isEditable(el);
    }
    function implicit(el) {
      const make = Object.prototype.hasOwnProperty.call(IMPLICIT, el.localName) ? IMPLICIT[el.localName] : null;
      return make ? make(el) : null;
    }
    function roleOf(el) {
      const explicit = el.getAttribute("role");
      if (explicit && explicit.trim()) {
        const first = explicit.trim().split(/\s+/)[0].toLowerCase();
        if (first === "none" || first === "presentation") return isFocusable(el) ? implicit(el) : "presentation";
        return first;
      }
      if (dom.isEditable(el)) {
        const parent = el.parentElement;
        if (!parent || !dom.isEditable(parent)) return "textbox";
      }
      return implicit(el);
    }
    function level(el) {
      const aria = Number(el.getAttribute("aria-level"));
      if (aria >= 1) return Math.floor(aria);
      const match = /^h([1-6])$/.exec(el.localName);
      return match ? Number(match[1]) : 2;
    }
    function fingerprint(el) {
      const role = roleOf(el);
      return { tag: el.localName, role, name: names.accessibleName(el, role) };
    }
    function refind(print, doc) {
      if (!print || !print.name || !doc || !doc.documentElement) return null;
      const found = [];
      dom.eachElement(doc.documentElement, (el) => {
        if (el.localName !== print.tag) return;
        const role = roleOf(el);
        if (role === print.role && names.accessibleName(el, role) === print.name) found.push(el);
        if (found.length > 1) return false;
      });
      return found.length === 1 ? found[0] : null;
    }
    return { roleOf, level, isFocusable, fingerprint, refind };
  })();

  const visibility = (() => {
    function closedDetails(el) {
      const parent = el.parentElement;
      return !!parent && parent.localName === "details" && !parent.hasAttribute("open") && el.localName !== "summary";
    }
    function hiddenSubtree(el, cache) {
      if (el.getAttribute("aria-hidden") === "true") return true;
      if (el.hasAttribute("inert")) return true;
      if (closedDetails(el)) return true;
      return dom.style(el, cache).display === "none";
    }
    function hiddenByStyle(el, cache) {
      for (let node = el; node && node.nodeType === ELEMENT_NODE; node = node.parentElement) {
        if (dom.style(node, cache).display === "none" || closedDetails(node)) return true;
      }
      return hiddenSelf(el, cache);
    }
    function hiddenSelf(el, cache) {
      const value = dom.style(el, cache).visibility;
      return value === "hidden" || value === "collapse";
    }
    function hiddenForName(el, cache) {
      for (let node = el; node && node.nodeType === ELEMENT_NODE; node = node.parentElement) {
        if (hiddenSubtree(node, cache)) return true;
      }
      return hiddenSelf(el, cache);
    }
    function hasBox(el) {
      const rects = el.getClientRects ? el.getClientRects() : [];
      for (let i = 0; i < rects.length; i++) if (rects[i].width > 0 && rects[i].height > 0) return true;
      return false;
    }
    function isVisible(el, cache) {
      if (!el.isConnected) return false;
      if (typeof el.checkVisibility === "function") {
        try {
          if (!el.checkVisibility({ visibilityProperty: true })) return false;
        } catch (error) {
          if (hiddenByStyle(el, cache)) return false;
        }
      } else if (hiddenByStyle(el, cache)) return false;
      if (dom.style(el, cache).display === "contents") return Array.from(el.children || []).some((child) => isVisible(child, cache));
      return hasBox(el);
    }
    function inViewport(el, margin) {
      const view = dom.viewOf(el);
      const rect = el.getBoundingClientRect();
      const width = view.innerWidth || 0;
      const height = view.innerHeight || 0;
      if (rect.bottom < -margin) return "above";
      if (rect.top > height + margin) return "below";
      if (rect.right < -margin || rect.left > width + margin) return "side";
      return "inside";
    }
    return { hiddenSubtree, hiddenSelf, hiddenForName, isVisible, inViewport };
  })();

  const names = (() => {
    const NAME_FROM_CONTENT = new Set([
      "button", "cell", "checkbox", "columnheader", "gridcell", "heading", "link", "menuitem", "menuitemcheckbox", "menuitemradio",
      "option", "radio", "rowheader", "switch", "tab", "tooltip", "treeitem", "caption", "term",
    ]);
    const EMBEDDED = new Set(["textbox", "searchbox", "combobox", "listbox", "slider", "spinbutton"]);
    const BLOCK = new Set([
      "address", "article", "aside", "blockquote", "br", "dd", "details", "dialog", "div", "dl", "dt", "fieldset", "figcaption", "figure",
      "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main", "nav", "ol", "p", "pre", "section", "summary",
      "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul",
    ]);
    function byId(el, id) {
      const root = el.getRootNode ? el.getRootNode() : el.ownerDocument;
      const found = root && typeof root.getElementById === "function" ? root.getElementById(id) : null;
      return found || (el.ownerDocument ? el.ownerDocument.getElementById(id) : null);
    }
    function labelsOf(el) {
      if (el.labels && el.labels.length) return Array.from(el.labels);
      const found = [];
      for (let node = el.parentElement; node; node = node.parentElement) {
        if (node.localName === "label") {
          found.push(node);
          break;
        }
      }
      return found;
    }
    function optionLabel(option) {
      return norm(option.getAttribute("label") || option.label || option.textContent);
    }
    function embeddedValue(el, role) {
      if (role === "textbox" || role === "searchbox") {
        if (el.localName === "input" || el.localName === "textarea") return String(el.value == null ? "" : el.value);
        return norm(el.innerText == null ? el.textContent : el.innerText);
      }
      if (role === "combobox" || role === "listbox") {
        if (el.localName === "select") {
          const chosen = Array.from(el.options || []).filter((option) => option.selected);
          return chosen.map(optionLabel).join(", ");
        }
        if (el.localName === "input") return String(el.value == null ? "" : el.value);
        return "";
      }
      if (role === "slider" || role === "spinbutton") {
        return el.getAttribute("aria-valuetext") || el.getAttribute("aria-valuenow") || String(el.value == null ? "" : el.value);
      }
      return null;
    }
    function nativeName(el, context) {
      const tag = el.localName;
      if (tag === "input" || tag === "textarea" || tag === "select" || tag === "meter" || tag === "progress" || tag === "output") {
        const type = (el.getAttribute("type") || "").toLowerCase();
        if (tag === "input" && (type === "button" || type === "submit" || type === "reset")) {
          const value = el.getAttribute("value");
          if (value) return value;
          return type === "submit" ? "Submit" : type === "reset" ? "Reset" : "";
        }
        if (tag === "input" && type === "image") return el.getAttribute("alt") || el.getAttribute("value") || "Submit";
        const labels = labelsOf(el);
        if (labels.length) return labels.map((label) => contentText(label, { ...context, top: false })).join(" ");
        return "";
      }
      if (tag === "img" || tag === "area") return el.getAttribute("alt") || "";
      if (tag === "fieldset" || tag === "table" || tag === "figure") {
        const wanted = tag === "fieldset" ? "legend" : tag === "table" ? "caption" : "figcaption";
        const child = Array.from(el.children || []).find((node) => node.localName === wanted);
        return child ? contentText(child, { ...context, top: false }) : "";
      }
      if (tag === "svg") {
        const title = Array.from(el.children || []).find((node) => node.localName === "title");
        return title ? title.textContent : "";
      }
      if (tag === "iframe" || tag === "frame") return el.getAttribute("title") || "";
      if (tag === "option") return el.getAttribute("label") || "";
      return "";
    }
    function contentText(el, context) {
      let out = "";
      for (const child of dom.flatChildren(el)) {
        if (child.nodeType === TEXT_NODE) {
          out += child.data;
          continue;
        }
        if (child.nodeType !== ELEMENT_NODE || context.visited.has(child) || dom.own.has(child)) continue;
        if (child.localName === "script" || child.localName === "style" || child.localName === "template") continue;
        if (!context.viaRef && visibility.hiddenForName(child, context.styles)) continue;
        const role = roles.roleOf(child);
        let piece;
        if (EMBEDDED.has(role)) {
          context.visited.add(child);
          piece = embeddedValue(child, role) || "";
        } else {
          piece = compute(child, role, { ...context, top: false });
        }
        out += BLOCK.has(child.localName) ? " " + piece + " " : piece;
      }
      return out;
    }
    function compute(el, role, context) {
      if (context.visited.has(el)) return "";
      context.visited.add(el);
      if (!context.top && !context.viaRef && visibility.hiddenForName(el, context.styles)) return "";
      const labelledBy = context.viaRef ? null : el.getAttribute("aria-labelledby");
      if (labelledBy && labelledBy.trim()) {
        const parts = labelledBy
          .trim()
          .split(/\s+/)
          .map((id) => byId(el, id))
          .filter(Boolean)
          .map((node) => compute(node, roles.roleOf(node), { ...context, visited: context.visited, top: false, viaRef: true }));
        const joined = norm(parts.join(" "));
        if (joined) return joined;
      }
      if (!context.top && EMBEDDED.has(role)) {
        const value = embeddedValue(el, role);
        if (value != null) return value;
      }
      const label = el.getAttribute("aria-label");
      if (label && label.trim()) return label;
      if (role !== "presentation" && role !== "none") {
        const native = norm(nativeName(el, context));
        if (native) return native;
      }
      if (!context.top || context.viaRef || NAME_FROM_CONTENT.has(role)) {
        const content = norm(contentText(el, context));
        if (content) return content;
      }
      const tag = el.localName;
      const fallback = el.getAttribute("title") || (tag === "input" || tag === "textarea" ? el.getAttribute("placeholder") : "") || el.getAttribute("aria-placeholder");
      return fallback || "";
    }
    function accessibleName(el, role, styles) {
      const resolved = role === undefined ? roles.roleOf(el) : role;
      return clip(norm(compute(el, resolved, { visited: new Set(), top: true, viaRef: false, styles: styles || new Map() })), NAME_MAX);
    }
    function contentName(el, styles) {
      return clip(norm(contentText(el, { visited: new Set([el]), top: false, viaRef: false, styles: styles || new Map() })), NAME_MAX);
    }
    return { accessibleName, contentName, embeddedValue, labelsOf, optionLabel, NAME_FROM_CONTENT, EMBEDDED, BLOCK };
  })();

  const states = (() => {
    const CHECKABLE = new Set(["checkbox", "radio", "switch", "menuitemcheckbox", "menuitemradio"]);
    const SELECTABLE = new Set(["option", "tab", "row", "gridcell", "treeitem"]);
    function matches(el, selector) {
      try {
        return typeof el.matches === "function" && el.matches(selector);
      } catch (error) {
        return false;
      }
    }
    function isDisabled(el) {
      const tag = el.localName;
      if (tag === "button" || tag === "input" || tag === "select" || tag === "textarea" || tag === "option" || tag === "optgroup" || tag === "fieldset") {
        if (el.hasAttribute("disabled") || matches(el, ":disabled")) return true;
      }
      for (let node = el; node && node.nodeType === ELEMENT_NODE; node = node.parentElement) {
        if (node.getAttribute("aria-disabled") === "true") return true;
      }
      return false;
    }
    function checkedState(el, role) {
      if (el.localName === "input" && (el.type === "checkbox" || el.type === "radio")) {
        if (el.indeterminate) return "mixed";
        return el.checked ? "checked" : "unchecked";
      }
      const aria = el.getAttribute("aria-checked");
      if (aria === "true") return "checked";
      if (aria === "mixed") return "mixed";
      return CHECKABLE.has(role) ? "unchecked" : null;
    }
    function isReadOnly(el) {
      if (el.getAttribute("aria-readonly") === "true") return true;
      return (el.localName === "input" || el.localName === "textarea") && (el.readOnly === true || el.hasAttribute("readonly"));
    }
    function statesOf(el, role, active) {
      const out = [];
      if (isDisabled(el)) out.push("disabled");
      if (CHECKABLE.has(role)) {
        const checked = checkedState(el, role);
        if (checked === "checked" || checked === "mixed") out.push(checked);
      }
      if (SELECTABLE.has(role)) {
        if ((el.localName === "option" && el.selected) || el.getAttribute("aria-selected") === "true") out.push("selected");
      }
      const expanded = el.getAttribute("aria-expanded");
      if (expanded === "true") out.push("expanded");
      else if (expanded === "false") out.push("collapsed");
      else if (el.localName === "summary" && el.parentElement && el.parentElement.localName === "details") {
        out.push(el.parentElement.hasAttribute("open") ? "expanded" : "collapsed");
      }
      const pressed = el.getAttribute("aria-pressed");
      if (pressed === "true") out.push("pressed");
      else if (pressed === "mixed") out.push("mixed");
      if (el.required === true || el.hasAttribute("required") || el.getAttribute("aria-required") === "true") out.push("required");
      if (names.EMBEDDED.has(role) && isReadOnly(el)) out.push("readonly");
      const invalid = el.getAttribute("aria-invalid");
      if ((invalid && invalid !== "false") || matches(el, ":user-invalid")) out.push("invalid");
      if (el.localName === "input" && (el.getAttribute("type") || "").toLowerCase() === "password") out.push("secret");
      if (active && el === active) out.push("focused");
      return out;
    }
    return { statesOf, isDisabled, isReadOnly, checkedState };
  })();

  const snapshot = (() => {
    const SKIP = new Set(["script", "style", "noscript", "template", "head", "meta", "link", "title", "base"]);
    const INTERACTIVE = new Set([
      "button", "link", "textbox", "searchbox", "combobox", "checkbox", "radio", "switch", "slider", "spinbutton", "menuitem",
      "menuitemcheckbox", "menuitemradio", "option", "tab", "treeitem", "listbox",
    ]);
    const LANDMARKS = new Set(["banner", "main", "navigation", "complementary", "contentinfo", "search", "form", "region"]);
    const ALWAYS = new Set(["heading", "dialog", "alertdialog", "alert", "iframe"]);
    const CONTAINERS = new Set([
      "list", "listitem", "table", "row", "group", "radiogroup", "tablist", "tabpanel", "menu", "menubar", "tree", "grid", "treegrid",
      "toolbar", "article", "feed", "figure", "status", "log", "note", "tooltip", "definition", "term", "blockquote",
    ]);
    const LEAVES = new Set(["img", "cell", "columnheader", "rowheader", "gridcell", "progressbar", "meter", "separator", "timer", "marquee"]);
    const VALUED = new Set(["textbox", "searchbox", "combobox", "spinbutton", "slider", "listbox"]);
    const OPAQUE = new Set(["textarea", "select", "input", "img", "svg", "video", "audio", "canvas", "math", "datalist", "object", "embed"]);
    const LABELLED = new Set(["row", "listitem", "article"]);
    const LABEL_MAX = 80;
    const NOTES_MAX = 2000;
    const NOTES_SHOWN = 6;
    const DIFF_REPEAT = 5;
    const store = new Map();
    let sequence = 0;

    function cursorPointer(el, cache) {
      return dom.style(el, cache).cursor === "pointer";
    }
    function isInteractive(el, role, cache) {
      if (role && INTERACTIVE.has(role)) return true;
      if (dom.isEditable(el)) {
        const parent = el.parentElement;
        return !parent || !dom.isEditable(parent);
      }
      const tabindex = el.getAttribute("tabindex");
      if (tabindex != null && tabindex.trim() !== "" && Number(tabindex) >= 0) return true;
      if (el.hasAttribute("onclick")) return true;
      if (role == null && el.localName !== "label" && el.localName !== "body" && el.localName !== "html" && cursorPointer(el, cache)) {
        const parent = el.parentElement;
        return !parent || !cursorPointer(parent, cache);
      }
      return false;
    }
    function shortHref(el) {
      const raw = el.getAttribute("href");
      if (raw == null) return null;
      if (/^\s*javascript:/i.test(raw)) return null;
      let href = raw;
      try {
        const base = dom.docOf(el).baseURI;
        const url = new URL(raw, base);
        const page = new URL(base);
        if (url.origin === page.origin) {
          href = url.pathname + url.search + url.hash;
          if (url.pathname === page.pathname && url.search === page.search && url.hash) href = url.hash;
        } else href = url.host + url.pathname + url.search + url.hash;
      } catch (error) {
        href = raw;
      }
      return clip(href, 80);
    }
    function frameHost(frame) {
      const src = frame.getAttribute("src") || "";
      try {
        return new URL(src, dom.docOf(frame).baseURI).host || src.split(":")[0] || "opaque";
      } catch (error) {
        return "opaque";
      }
    }
    function makeNode(el, role, interactive, ctx) {
      const node = { kind: "el", el, id: refs.nodeId(el), role, label: role || "generic", name: "", value: null, states: [], extra: [], ref: null, children: [] };
      if (role === "heading") node.label = "h" + roles.level(el);
      else if (!role && interactive) node.label = el.hasAttribute("onclick") || cursorPointer(el, ctx.styles) ? "clickable" : "focusable";
      node.name = names.accessibleName(el, role, ctx.styles);
      if (!node.name && interactive && !role) node.name = names.contentName(el, ctx.styles);
      node.wanted = interactive || role === "iframe" || ctx.options.refsAll;
      if (VALUED.has(role)) {
        const value = names.embeddedValue(el, role);
        const secret = el.localName === "input" && (el.getAttribute("type") || "").toLowerCase() === "password";
        if (value) node.value = secret ? "***" : clip(String(value), VALUE_MAX);
        if (node.value != null && node.name && node.value === node.name) node.value = null;
      }
      node.states = states.statesOf(el, role || null, ctx.active);
      if (role === "link") {
        const href = shortHref(el);
        if (href) node.extra.push(href);
      }
      if (node.states.includes("invalid")) {
        const problem = describedBy(el, ctx.styles);
        if (problem) node.extra.push("error=" + text.quote(clip(problem, 120)));
      }
      return node;
    }
    function describedBy(el, styles) {
      const ids = ((el.getAttribute("aria-errormessage") || "") + " " + (el.getAttribute("aria-describedby") || "")).split(/\s+/).filter(Boolean);
      const root = el.getRootNode ? el.getRootNode() : el.ownerDocument;
      const parts = [];
      for (const id of ids) {
        const node = root && typeof root.getElementById === "function" ? root.getElementById(id) : null;
        if (node && visibility.isVisible(node, styles)) parts.push(norm(node.textContent));
      }
      return parts.filter(Boolean).join(" ");
    }
    function announces(el, role) {
      if (role === "alert" || role === "status") return true;
      const live = role ? null : el.getAttribute("aria-live");
      return live === "polite" || live === "assertive";
    }
    function tidy(list, ctx) {
      const out = [];
      for (const item of list) {
        if (item.kind === "text") {
          if (!item.quiet) out.push(item);
          else if (ctx.notes.length < NOTES_MAX) ctx.notes.push(clip(norm(item.text), TEXT_MAX));
          continue;
        }
        const said = norm(item.children.filter((child) => child.kind === "text").map((child) => child.text).join(" "));
        const wordless = () => item.children.filter((child) => child.kind !== "text");
        if (item.announces) {
          if (said && item.name && item.name !== said) item.value = clip(said, TEXT_MAX);
          else if (said) item.name = clip(said, TEXT_MAX);
          if (said.length <= TEXT_MAX || ctx.options.interactive) item.children = wordless();
          if (!said && !item.children.length) continue;
        } else if (ctx.options.interactive && said && !item.name && LABELLED.has(item.role)) {
          item.name = clip(said, LABEL_MAX);
          item.children = wordless();
        }
        item.children = tidy(item.children, ctx);
        ctx.kept.push(item);
        out.push(item);
      }
      return out;
    }
    function keepStructural(role, children, options) {
      if (!role) return false;
      if (LANDMARKS.has(role)) return role === "form" || role === "region" ? children.length > 0 : true;
      if (ALWAYS.has(role)) return true;
      if (CONTAINERS.has(role)) return children.length > 0;
      if (LEAVES.has(role)) return !options.interactive;
      return false;
    }
    function collect(node, ctx) {
      if (node.nodeType === TEXT_NODE) {
        if (ctx.options.outline) return [];
        const value = String(node.data).replace(/\s+/g, " ");
        if (!value) return [];
        const parent = node.parentElement;
        if (value !== " " && ctx.options.viewport && parent && placeOf(parent, ctx) !== "inside") return [];
        return [{ kind: "text", text: value, quiet: ctx.options.interactive }];
      }
      if (node.nodeType === DOCUMENT_NODE) return collect(node.body || node.documentElement, ctx);
      if (node.nodeType === FRAGMENT_NODE) return collectChildren(node, ctx);
      if (node.nodeType !== ELEMENT_NODE) return [];
      const el = node;
      if (SKIP.has(el.localName) || dom.own.has(el)) return [];
      if (visibility.hiddenSubtree(el, ctx.styles)) return [];
      const role = roles.roleOf(el);
      const frame = dom.isFrame(el);
      let children;
      let crossOrigin = false;
      if (frame) {
        const inner = dom.frameDocument(el);
        if (inner) children = ctx.options.viewport && placeOf(el, ctx) !== "inside" ? [] : collect(inner, ctx);
        else {
          children = [];
          crossOrigin = true;
        }
      } else children = OPAQUE.has(el.localName) ? [] : collectChildren(el, ctx);
      if (el.localName === "label" && labelsControl(el)) children = children.filter((child) => child.kind !== "text");
      if (visibility.hiddenSelf(el, ctx.styles)) return children;
      if (role === "presentation" || role === "none") return children;
      if (ctx.options.outline) {
        if (!(role && (LANDMARKS.has(role) || role === "heading" || role === "dialog" || role === "alertdialog"))) return children;
        const made = makeNode(el, role, false, ctx);
        made.children = children;
        return [made];
      }
      const interactive = isInteractive(el, role, ctx.styles);
      const spoken = announces(el, role) && (role || ctx.options.interactive);
      const solid = ctx.options.interactive && !spoken ? children.filter((child) => !child.quiet) : children;
      let keep = interactive || (spoken && !role ? children.length > 0 : keepStructural(role, solid, ctx.options));
      if (keep && ctx.options.viewport && (interactive || LEAVES.has(role) || role === "heading")) {
        const place = placeOf(el, ctx);
        if (place !== "inside") {
          if (interactive && place === "above") ctx.above++;
          if (interactive && place !== "above") ctx.below++;
          keep = false;
        }
      }
      if (!keep) return children;
      const made = makeNode(el, role, interactive, ctx);
      if (spoken) {
        made.announces = true;
        if (!role) made.label = "status";
      }
      if (interactive || VALUED.has(role)) children = children.filter((child) => !child.quiet);
      if (frame && crossOrigin) made.extra.push("cross-origin", frameHost(el));
      if (names.NAME_FROM_CONTENT.has(role) && made.name) made.children = children.filter((child) => child.kind !== "text");
      else made.children = made.name ? children.filter((child) => child.kind !== "text" || norm(child.text) !== made.name) : children;
      if (role === "list") made.extra.push("items=" + children.filter((child) => child.kind === "el" && child.role === "listitem").length);
      if (el.localName === "select") made.extra.push("options=" + (el.options ? el.options.length : 0));
      return [made];
    }
    function placeOf(el, ctx) {
      let place = ctx.places.get(el);
      if (!place) {
        place = visibility.inViewport(el, 100);
        ctx.places.set(el, place);
      }
      return place;
    }
    function labelsControl(label) {
      if (label.hasAttribute("for")) return true;
      let found = false;
      dom.eachElement(label, (el) => {
        if (el !== label && (el.localName === "input" || el.localName === "select" || el.localName === "textarea" || el.localName === "button")) found = true;
        return !found;
      });
      return found;
    }
    function collectChildren(node, ctx) {
      const out = [];
      for (const child of dom.flatChildren(node)) {
        const block = child.nodeType === ELEMENT_NODE && names.BLOCK.has(child.localName);
        let first = true;
        for (const item of collect(child, ctx)) {
          const last = out[out.length - 1];
          const joinable = item.kind === "text" && last && last.kind === "text" && !last.sealed && !(block && first);
          if (joinable) last.text += item.text;
          else out.push(item.kind === "text" ? { kind: "text", text: item.text, quiet: item.quiet } : item);
          first = false;
        }
        if (block && out.length && out[out.length - 1].kind === "text") out[out.length - 1].sealed = true;
      }
      const cleaned = [];
      for (const item of out) {
        if (item.kind !== "text") {
          cleaned.push(item);
          continue;
        }
        if (norm(item.text)) cleaned.push({ kind: "text", text: item.text, sealed: item.sealed, quiet: item.quiet });
      }
      return cleaned;
    }
    function build(root, options) {
      const doc = dom.docOf(root);
      const ctx = { options, styles: new Map(), places: new Map(), active: dom.deepActive(doc), above: 0, below: 0, notes: [], kept: [] };
      const nodes = tidy(collect(root, ctx), ctx);
      const wanted = ctx.kept.filter((node) => node.wanted);
      if (root === doc.body && doc === document) refs.adopt(wanted);
      for (const node of ctx.kept) node.id = refs.nodeId(node.el);
      const order = (list) => {
        for (const node of list) {
          if (node.kind !== "el") continue;
          if (node.wanted) node.ref = refs.refFor(node.el, { role: node.role, name: node.name });
          order(node.children);
        }
      };
      order(nodes);
      return { nodes, above: ctx.above, below: ctx.below, notes: ctx.notes };
    }
    function partsOf(node) {
      const parts = [node.label];
      if (node.name) parts.push(text.quote(node.name));
      if (node.ref) parts.push("@" + node.ref);
      if (node.value != null) parts.push("=" + text.quote(node.value));
      for (const state of node.states) parts.push(state);
      for (const extra of node.extra) parts.push(extra);
      return parts;
    }
    function shape(node, depth) {
      if (node.kind !== "el") return node.kind;
      if (depth >= 2 || !node.children.length) return node.label;
      return node.label + "(" + node.children.map((child) => shape(child, depth + 1)).join(",") + ")";
    }
    function collapse(list, repeat) {
      if (!repeat || repeat <= 0 || list.length <= repeat + 1) return list;
      const out = [];
      let index = 0;
      while (index < list.length) {
        const item = list[index];
        if (item.kind !== "el") {
          out.push(item);
          index++;
          continue;
        }
        const key = shape(item, 0);
        let end = index + 1;
        while (end < list.length && list[end].kind === "el" && shape(list[end], 0) === key) end++;
        const run = end - index;
        if (run > repeat + 1) {
          for (let i = index; i < index + repeat; i++) out.push(list[i]);
          out.push({ kind: "more", count: run - repeat, label: item.label });
        } else for (let i = index; i < end; i++) out.push(list[i]);
        index = end;
      }
      return out;
    }
    function countNodes(list) {
      let total = 0;
      for (const item of list) total += 1 + (item.children ? countNodes(item.children) : 0);
      return total;
    }
    function render(nodes, options) {
      const lines = [];
      const entries = new Map();
      const maxDepth = options.maxDepth;
      const maxLines = options.maxLines;
      let omitted = 0;
      let refCount = 0;
      const register = (list, parent) => {
        for (const item of list) {
          if (item.kind !== "el") continue;
          entries.set(item.id, { parts: partsOf(item), parent, ref: item.ref });
          register(item.children, item.id);
        }
      };
      register(nodes, null);
      const walk = (list, depth) => {
        for (const item of collapse(list, options.repeat)) {
          if (lines.length >= maxLines) {
            omitted += 1 + (item.children ? countNodes(item.children) : 0);
            continue;
          }
          const indent = " ".repeat(depth);
          if (item.kind === "text") {
            const value = norm(item.text);
            if (value) lines.push(indent + text.quote(clip(value, options.textMax)));
            continue;
          }
          if (item.kind === "more") {
            lines.push(indent + "... " + item.count + " more " + item.label);
            continue;
          }
          const parts = partsOf(item);
          if (item.ref) refCount++;
          if (item.children.length && depth + 1 >= maxDepth) {
            lines.push(indent + parts.join(" ") + " (+" + countNodes(item.children) + ")");
            continue;
          }
          lines.push(indent + parts.join(" "));
          walk(item.children, depth + 1);
        }
      };
      walk(nodes, 0);
      return { lines, entries, omitted, refCount };
    }
    function anchorOf(entries, id) {
      const entry = entries.get(id);
      if (!entry) return null;
      return entry.ref ? "@" + entry.ref : entry.parts.slice(0, 2).join(" ");
    }
    function unfocused(parts) {
      return parts.filter((part) => part !== "focused");
    }
    function sameElsewhere(previous, current) {
      const waiting = new Map();
      for (const [id, entry] of previous) {
        if (current.has(id) || entry.ref) continue;
        const line = entry.parts.join(" ");
        if (!waiting.has(line)) waiting.set(line, []);
        waiting.get(line).push(id);
      }
      const paired = new Set();
      for (const [id, entry] of current) {
        if (previous.has(id) || entry.ref) continue;
        const twins = waiting.get(entry.parts.join(" "));
        if (!twins || !twins.length) continue;
        paired.add(id);
        paired.add(twins.shift());
      }
      return paired;
    }
    function folder(entries, sign) {
      const seen = new Map();
      const hidden = new Set();
      return {
        folds(id, entry) {
          if (entry.parent != null && hidden.has(entry.parent)) {
            hidden.add(id);
            return true;
          }
          const key = entry.parent + " " + entry.parts[0];
          const group = seen.get(key) || { count: 0, label: entry.parts[0], parent: entry.parent };
          group.count++;
          seen.set(key, group);
          if (group.count <= DIFF_REPEAT) return false;
          hidden.add(id);
          return true;
        },
        lines() {
          const out = [];
          for (const group of seen.values()) {
            if (group.count <= DIFF_REPEAT) continue;
            const anchor = group.parent == null ? null : anchorOf(entries, group.parent);
            out.push(sign + " ... " + (group.count - DIFF_REPEAT) + " more " + group.label + (anchor ? " in " + anchor : ""));
          }
          return out;
        },
      };
    }
    function diff(previous, current) {
      const lines = [];
      let added = 0;
      let changed = 0;
      let removed = 0;
      const addedDepth = new Map();
      const paired = sameElsewhere(previous, current);
      const adding = folder(current, "+");
      const removing = folder(previous, "-");
      for (const [id, entry] of current) {
        if (paired.has(id)) continue;
        const old = previous.get(id);
        if (!old) {
          added++;
          if (adding.folds(id, entry)) continue;
          const parentDepth = entry.parent != null && addedDepth.has(entry.parent) ? addedDepth.get(entry.parent) : -1;
          const depth = parentDepth + 1;
          addedDepth.set(id, depth);
          let line = "+ " + " ".repeat(depth) + entry.parts.join(" ");
          if (depth === 0 && entry.parent != null) {
            const anchor = anchorOf(current, entry.parent);
            if (anchor) line += " in " + anchor;
          }
          lines.push(line);
          continue;
        }
        const before = unfocused(old.parts);
        const after = unfocused(entry.parts);
        if (before.join(" ") !== after.join(" ")) {
          changed++;
          const gone = before.filter((part) => after.indexOf(part) === -1);
          lines.push("~ " + entry.parts.join(" ") + (gone.length ? " (was " + gone.join(" ") + ")" : ""));
        }
      }
      lines.push(...adding.lines());
      for (const [id, entry] of previous) {
        if (current.has(id) || paired.has(id)) continue;
        if (entry.parent != null && previous.has(entry.parent) && !current.has(entry.parent) && !paired.has(entry.parent)) continue;
        removed++;
        if (removing.folds(id, entry)) continue;
        lines.push("- " + entry.parts.join(" "));
      }
      lines.push(...removing.lines());
      return { lines, added, changed, removed };
    }
    function spokenSince(previous, current, lines) {
      const known = new Set(previous);
      const shown = lines.join("\n");
      const fresh = [];
      for (const note of current) {
        if (known.has(note) || shown.includes(text.quote(note))) continue;
        known.add(note);
        fresh.push(note);
      }
      const out = fresh.slice(0, NOTES_SHOWN).map((note) => "+ text " + text.quote(clip(note, 120)));
      if (fresh.length > NOTES_SHOWN) out.push("+ ... " + (fresh.length - NOTES_SHOWN) + " more text");
      return { lines: out, count: fresh.length };
    }
    function remember(id, entries) {
      store.set(id, entries);
      while (store.size > SNAPSHOT_KEEP) store.delete(store.keys().next().value);
    }
    function shortUrl(raw) {
      const value = String(raw || "");
      const bare = value.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "");
      const query = bare.indexOf("?");
      if (query === -1) return bare;
      const hash = bare.indexOf("#", query);
      const search = hash === -1 ? bare.slice(query) : bare.slice(query, hash);
      return search.length > 40 ? bare.slice(0, query) : bare;
    }
    function header(id, doc, extra) {
      const view = doc.defaultView || host;
      const scrolling = doc.scrollingElement || doc.documentElement;
      const title = norm(doc.title);
      const parts = ["page", "s" + id];
      if (title) parts.push(text.quote(clip(title, 80)));
      parts.push(shortUrl(doc.URL || (view.location && view.location.href) || ""));
      parts.push(Math.round(view.innerWidth || 0) + "x" + Math.round(view.innerHeight || 0));
      if (scrolling) parts.push("y=" + Math.round(scrolling.scrollTop || 0) + "/" + Math.round(scrolling.scrollHeight || 0));
      if (extra) parts.push(extra);
      return parts.join(" ");
    }
    function budget(lines, maxTokens, built) {
      if (!maxTokens) return { lines, folded: [] };
      const limit = Math.max(40, maxTokens * 4);
      let used = 0;
      let cut = lines.length;
      for (let index = 0; index < lines.length; index++) {
        used += lines[index].length + 1;
        if (used > limit) {
          cut = index;
          break;
        }
      }
      if (cut >= lines.length) return { lines, folded: [] };
      const folded = [];
      const shown = new Set(lines.slice(0, cut).join("\n").match(/@(?:f\d+)?e\d+/g) || []);
      const visit = (list) => {
        for (const item of list) {
          if (folded.length >= 5) return;
          if (item.kind !== "el") continue;
          const ref = item.ref ? "@" + item.ref : null;
          if (ref && !shown.has(ref) && item.children.length) folded.push(ref);
          else visit(item.children);
        }
      };
      visit(built.nodes);
      return { lines: lines.slice(0, cut), folded };
    }
    function options(input) {
      return {
        interactive: args.flag(input, "interactive", false),
        viewport: args.flag(input, "viewport_only", false),
        refsAll: args.flag(input, "all_refs", false),
        maxDepth: Math.max(1, args.number(input, "max_depth", 40)),
        maxLines: Math.max(1, args.number(input, "max_lines", 1500)),
        repeat: Math.max(0, args.number(input, "repeat", 5)),
        textMax: Math.max(10, args.number(input, "text_max", TEXT_MAX)),
        outline: args.flag(input, "outline", false),
        maxTokens: Math.max(0, args.number(input, "max_tokens", 0)),
      };
    }
    function take(input) {
      const opts = options(input);
      if (opts.outline) {
        opts.interactive = true;
        opts.refsAll = true;
      }
      const root = targets.scope(input) || document.body || document.documentElement;
      const doc = dom.docOf(root);
      const built = build(root, opts);
      const rendered = render(built.nodes, opts);
      const id = ++sequence;
      const base = args.number(input, "diff_from", null);
      const footer = [];
      if (rendered.omitted) footer.push("# truncated: " + rendered.omitted + " more nodes, narrow with selector, ref, max_depth or viewport_only");
      if (opts.viewport && (built.above || built.below)) footer.push("# offscreen interactive: " + built.above + " above, " + built.below + " below");
      const fitted = budget(rendered.lines, opts.maxTokens, built);
      if (fitted.lines.length < rendered.lines.length) {
        rendered.lines = fitted.lines;
        footer.push("(collapsed to fit " + opts.maxTokens + " tokens" + (fitted.folded.length ? ": within " + fitted.folded.join(", ") + " to expand" : "") + ")");
        rendered.omitted = Math.max(rendered.omitted, 1);
      }
      remember(id, { entries: rendered.entries, notes: built.notes });
      const result = { id, url: String(doc.URL || ""), title: norm(doc.title), refs: rendered.refCount, lines: rendered.lines.length, truncated: rendered.omitted > 0, diff: false, base: null, text: "" };
      if (base != null) {
        const previous = store.get(base);
        if (previous) {
          const delta = diff(previous.entries, rendered.entries);
          const said = spokenSince(previous.notes, built.notes, delta.lines);
          delta.added += said.count;
          delta.lines.push(...said.lines);
          const small = delta.lines.length <= Math.max(10, rendered.lines.length * 0.4);
          if (small) {
            const summary = delta.lines.length ? "(+" + delta.added + " ~" + delta.changed + " -" + delta.removed + ")" : "(no changes)";
            result.diff = true;
            result.base = base;
            result.text = ["diff s" + base + "->s" + id + " " + summary].concat(delta.lines, footer).join("\n");
            return result;
          }
          result.text = [header(id, doc, "full (diff too large)")].concat(rendered.lines, footer).join("\n");
          return result;
        }
        result.text = [header(id, doc, "full (s" + base + " unknown)")].concat(rendered.lines, footer).join("\n");
        return result;
      }
      result.text = [header(id, doc, "")].concat(rendered.lines, footer).join("\n");
      return result;
    }
    function describe(el) {
      const role = roles.roleOf(el);
      const styles = new Map();
      const node = makeNode(el, role, isInteractive(el, role, styles), { options: { refsAll: false }, styles, active: null });
      node.ref = refs.refFor(el, { role, name: node.name });
      if (!node.name && node.value == null) node.name = clip(names.contentName(el, styles), VALUE_MAX);
      return partsOf(node).join(" ");
    }
    const PLACES = new Set(["row", "listitem", "article", "dialog", "alertdialog", "form", "group", "region", "figure", "tabpanel", "treeitem", "search", "navigation"]);
    function placeName(el, own) {
      const styles = new Map();
      for (let node = dom.flatParent(el); node; node = dom.flatParent(node)) {
        if (node.nodeType !== ELEMENT_NODE) continue;
        const role = roles.roleOf(node);
        if (!role || !PLACES.has(role)) continue;
        const heading = typeof node.querySelector === "function" ? node.querySelector("h1,h2,h3,h4,h5,h6,[role=heading]") : null;
        const name = names.accessibleName(node, role, styles) || (heading ? norm(heading.textContent) : "") || clip(names.contentName(node, styles), VALUE_MAX);
        if (name && name !== own) return role + " " + text.quote(name);
      }
      return "";
    }
    function describeAll(list) {
      const lines = list.map(describe);
      const bare = lines.map((line) => line.replace(/ @(f\d+)?e\d+/, ""));
      return lines.map((line, index) => {
        if (bare.filter((other) => other === bare[index]).length < 2) return line;
        const place = placeName(list[index], names.accessibleName(list[index]));
        return place ? line + " in " + place : line;
      });
    }
    function resume(floor) {
      sequence = Math.max(sequence, floor);
    }
    const MEANINGFUL = new Set(["dialog", "alertdialog", "alert", "banner", "navigation", "main", "complementary", "contentinfo", "form", "region", "menu", "listbox", "tooltip"]);
    function meaningful(el) {
      for (let node = el; node; node = dom.flatParent(node)) {
        if (node.nodeType !== ELEMENT_NODE) continue;
        const role = roles.roleOf(node);
        if ((role && (MEANINGFUL.has(role) || INTERACTIVE.has(role))) || isInteractive(node, role, null)) return node;
        if (node.localName === "body" || node.localName === "html") break;
      }
      return el;
    }
    return { take, build, render, diff, partsOf, collapse, describe, describeAll, resume, issued: () => sequence, meaningful, isInteractive, options };
  })();

  const targets = (() => {
    const PREFIX = /^(role|label|text|placeholder|testid|css|xy):([\s\S]*)$/;
    const REF = /^@?((?:f\d+)?e\d+)$/;
    const QUOTED = /^("[^"]+"|'[^']+')$/;
    const ANCHORS = 30;
    function unquote(value) {
      const trimmed = String(value).trim();
      if (trimmed.length >= 2 && (trimmed[0] === '"' || trimmed[0] === "'") && trimmed[trimmed.length - 1] === trimmed[0]) {
        if (trimmed[0] === '"') {
          try {
            return JSON.parse(trimmed);
          } catch (error) {
            return trimmed.slice(1, -1);
          }
        }
        return trimmed.slice(1, -1);
      }
      return trimmed;
    }
    function loose(value) {
      const trimmed = String(value).trim();
      if (trimmed[0] === "~") return { value: unquote(trimmed.slice(1)), exact: false };
      return { value: unquote(trimmed), exact: true };
    }
    function parse(raw) {
      let rest = String(raw == null ? "" : raw).trim();
      if (!rest) throw fail("invalid_args", "target is empty");
      const spec = { raw: rest, kind: "query", value: rest, name: null, exact: false, nth: null, within: null, x: null, y: null };
      for (let changed = true; changed; ) {
        changed = false;
        const nth = /\s*>>\s*nth=(\d+)\s*$/.exec(rest);
        if (nth) {
          spec.nth = parseInt(nth[1], 10);
          rest = rest.slice(0, nth.index).trim();
          changed = true;
        }
        const cut = rest.lastIndexOf(" within ");
        const scoped = cut > 0 ? rest.slice(cut + 8).trim() : "";
        if (REF.test(scoped) || QUOTED.test(scoped) || PREFIX.test(scoped)) {
          const ref = REF.exec(scoped);
          spec.within = ref ? ref[1] : scoped;
          rest = rest.slice(0, cut).trim();
          changed = true;
        }
      }
      const ref = REF.exec(rest);
      if (ref) {
        spec.kind = "ref";
        spec.value = ref[1];
        return spec;
      }
      const prefixed = PREFIX.exec(rest);
      if (!prefixed) {
        spec.value = unquote(rest);
        return spec;
      }
      spec.kind = prefixed[1];
      const body = prefixed[2].trim();
      if (spec.kind === "role") {
        const space = body.search(/\s/);
        spec.value = (space === -1 ? body : body.slice(0, space)).toLowerCase();
        if (!spec.value) throw fail("invalid_args", "role target needs a role such as role:button");
        if (space !== -1) {
          const named = loose(body.slice(space + 1));
          spec.name = named.value;
          spec.exact = named.exact;
        }
        return spec;
      }
      if (spec.kind === "xy") {
        const parts = body.split(/[\s,]+/).map(Number);
        if (parts.length !== 2 || !parts.every((part) => Number.isFinite(part))) throw fail("invalid_args", "xy target needs two numbers such as xy:420,318");
        spec.x = parts[0];
        spec.y = parts[1];
        return spec;
      }
      if (spec.kind === "css") {
        spec.value = body;
        return spec;
      }
      const named = loose(body);
      spec.value = named.value;
      spec.exact = spec.kind === "testid" ? true : named.exact && spec.kind !== "text" && spec.kind !== "label";
      spec.strict = named.exact;
      return spec;
    }
    function given(source) {
      return source.ref != null || source.selector != null || source.target != null;
    }
    function resolve(source, label) {
      const ref = args.string(source, "ref", null);
      if (ref != null) return refs.deref(ref.replace(/^@/, ""));
      const selector = args.string(source, "selector", null);
      if (selector != null) {
        const nth = args.number(source, "nth", 0);
        if (!Number.isInteger(nth) || nth < 0) throw fail("invalid_args", "nth must be a non-negative integer");
        const found = dom.queryAll(selector, document, nth + 1);
        if (!found.length) throw fail("not_found", "no element matches " + selector);
        if (nth >= found.length) throw fail("not_found", selector + " matched " + found.length + " elements, nth " + nth + " is out of range");
        return found[nth];
      }
      const target = args.string(source, "target", null);
      if (target != null) return locate(parse(target), source);
      throw fail("invalid_args", (label || "target") + " needs a target such as @e12, label:Email or css:#id");
    }
    function scopeOf(spec, source) {
      const base = source && source.within != null ? within(source) : document.documentElement;
      if (!spec.within) return base;
      const ref = REF.exec(spec.within);
      return ref ? refs.deref(ref[1]) : around(spec, base);
    }
    function around(spec, base) {
      const outer = parse(spec.within);
      const inner = Object.assign({}, spec, { within: null, nth: null });
      const anchors = finder.collect(outer, base).slice(0, ANCHORS);
      if (!anchors.length) throw fail("not_found", "no element matches " + spec.within + finder.nearby(outer, base));
      let best = null;
      for (const anchor of anchors) {
        let steps = 0;
        for (let node = anchor; node; node = dom.flatParent(node)) {
          if (node.nodeType !== ELEMENT_NODE) continue;
          if (best && steps >= best.steps) break;
          if (finder.collect(inner, node).length) {
            best = { node, steps };
            break;
          }
          steps++;
        }
      }
      if (!best) throw fail("not_found", "no element matches " + spec.raw + finder.nearby(spec, base));
      return best.node;
    }
    function matching(source) {
      try {
        const target = args.string(source, "target", null);
        const spec = target == null || source.ref != null || source.selector != null ? null : parse(target);
        if (!spec || spec.kind === "ref" || spec.kind === "xy" || spec.nth != null) return [resolve(source)];
        return finder.collect(spec, scopeOf(spec, source));
      } catch (error) {
        const normalized = errors.normalize(error, "internal");
        if (normalized.code === "invalid_args") throw normalized;
        return [];
      }
    }
    function locate(spec, source) {
      if (spec.kind === "ref") return refs.deref(spec.value);
      if (spec.kind === "xy") {
        const hit = input.hitAt(document, spec.x, spec.y);
        if (!hit) throw fail("not_found", "nothing at " + spec.x + "," + spec.y);
        const rect = hit.getBoundingClientRect();
        if (source && source.position == null) source.position = { x: spec.x - rect.left, y: spec.y - rect.top };
        return hit;
      }
      const found = finder.collect(spec, scopeOf(spec, source));
      if (spec.nth != null) {
        if (spec.nth >= found.length) throw fail("not_found", spec.raw + " matched " + found.length + " elements, nth=" + spec.nth + " is out of range");
        return found[spec.nth];
      }
      if (!found.length) throw fail("not_found", "no element matches " + spec.raw + finder.nearby(spec, scopeOf(spec, source)));
      if (found.length > 1) {
        throw fail("ambiguous", spec.raw + " matched " + found.length + " elements: " + snapshot.describeAll(found.slice(0, 4)).join("; ") + (found.length > 4 ? "; and " + (found.length - 4) + " more" : ""));
      }
      return found[0];
    }
    function scope(source) {
      if (!given(source)) return null;
      return resolve(source);
    }
    function within(source) {
      const value = args.string(source, "within", null);
      if (value == null) return document.documentElement;
      if (refs.isRef(value.replace(/^@/, ""))) return refs.deref(value.replace(/^@/, ""));
      if (PREFIX.test(value)) return locate(parse(value), null);
      const found = dom.queryAll(value, document);
      if (!found.length) throw fail("not_found", "no element matches " + value);
      return found[0];
    }
    return { resolve, scope, scopeOf, matching, within, parse, given, locate };
  })();

  const finder = (() => {
    const TEST_ATTRIBUTES = ["data-testid", "data-test-id", "data-test", "data-qa", "data-cy"];
    const CONTROLS = new Set(["input", "select", "textarea"]);
    const FIND_PATIENCE = 3000;
    function ownTextMatches(el, test) {
      if (!test(el.textContent || "")) return false;
      for (const child of Array.from(el.children || [])) if (test(child.textContent || "")) return false;
      return true;
    }
    function labelText(el, styles) {
      const parts = [];
      const aria = el.getAttribute("aria-label");
      if (aria) parts.push(aria);
      if (el.getAttribute("aria-labelledby")) parts.push(names.accessibleName(el, roles.roleOf(el), styles));
      for (const label of names.labelsOf(el)) parts.push(label.textContent || "");
      return parts;
    }
    function eachCandidate(scope, visit) {
      dom.eachElement(scope, (el) => {
        if (dom.own.has(el)) return;
        const tag = el.localName;
        if (tag === "script" || tag === "style" || tag === "head" || tag === "template") return;
        return visit(el);
      });
    }
    function bestOf(found, test, exactTest) {
      if (!exactTest) return found;
      const exact = found.filter(exactTest);
      return exact.length ? exact : found;
    }
    function collect(spec, scope) {
      const styles = new Map();
      const visible = (el) => visibility.isVisible(el, styles);
      const found = [];
      if (spec.kind === "css") {
        const all = dom.queryAll(spec.value, scope);
        const shown = all.filter(visible);
        return shown.length ? shown : all;
      }
      if (spec.kind === "query") return ranked(spec.value, scope, styles).map((hit) => hit.el);
      const exactTest = spec.value == null ? null : text.matcher(spec.value, true);
      const looseTest = spec.value == null ? null : text.matcher(spec.value, false);
      eachCandidate(scope, (el) => {
        if (!visible(el)) return;
        if (spec.kind === "role") {
          const role = roles.roleOf(el);
          if (role !== spec.value) return;
          if (spec.name != null && !text.matcher(spec.name, spec.exact)(names.accessibleName(el, role, styles))) return;
          found.push(el);
          return;
        }
        if (spec.kind === "label") {
          if (!(CONTROLS.has(el.localName) || dom.isEditable(el))) return;
          if (labelText(el, styles).some((value) => looseTest(value))) found.push(el);
          return;
        }
        if (spec.kind === "text") {
          if (ownTextMatches(el, looseTest)) found.push(el);
          return;
        }
        if (spec.kind === "placeholder") {
          if (looseTest(el.getAttribute("placeholder") || el.getAttribute("aria-placeholder") || "")) found.push(el);
          return;
        }
        if (spec.kind === "testid") {
          if (TEST_ATTRIBUTES.some((attribute) => el.getAttribute(attribute) === spec.value)) found.push(el);
        }
      });
      if (spec.kind === "label") return bestOf(found, looseTest, (el) => labelText(el, styles).some((value) => exactTest(value)));
      if (spec.kind === "text") return bestOf(found, looseTest, (el) => exactTest(el.textContent || ""));
      if (spec.kind === "placeholder") return bestOf(found, looseTest, (el) => exactTest(el.getAttribute("placeholder") || ""));
      return found;
    }
    function ranked(query, scope, styles) {
      const exact = text.matcher(query, true);
      const partial = text.matcher(query, false);
      const tiers = [[], [], [], [], [], []];
      const reasons = ["name", "name, partial", "label", "placeholder", "text", "text, partial"];
      eachCandidate(scope, (el) => {
        if (!visibility.isVisible(el, styles)) return;
        const role = roles.roleOf(el);
        const interactive = snapshot.isInteractive(el, role, styles);
        if (interactive) {
          const name = names.accessibleName(el, role, styles);
          if (name && exact(name)) return void tiers[0].push(el);
          if (name && partial(name)) return void tiers[1].push(el);
          if ((CONTROLS.has(el.localName) || dom.isEditable(el)) && labelText(el, styles).some((value) => partial(value))) return void tiers[2].push(el);
          if (partial(el.getAttribute("placeholder") || "")) return void tiers[3].push(el);
          return;
        }
        if (ownTextMatches(el, exact)) tiers[4].push(el);
        else if (ownTextMatches(el, partial)) tiers[5].push(el);
      });
      if (tiers[0].length || tiers[1].length) tiers[5] = [];
      const out = [];
      tiers.forEach((list, index) => {
        for (const el of list) out.push({ el, why: reasons[index] });
      });
      return out;
    }
    function similar(spec, scope) {
      const wanted = norm(spec.name || spec.value || "").toLowerCase();
      if (!wanted) return [];
      const words = wanted.split(" ").filter((word) => word.length > 2);
      if (!words.length) return [];
      const styles = new Map();
      const hits = [];
      eachCandidate(scope, (el) => {
        if (hits.length >= 3) return false;
        const role = roles.roleOf(el);
        if (!snapshot.isInteractive(el, role, styles) || !visibility.isVisible(el, styles)) return;
        const name = norm(names.accessibleName(el, role, styles)).toLowerCase();
        if (name && words.some((word) => name.includes(word))) hits.push(el);
      });
      return hits.map((el) => snapshot.describe(el));
    }
    function nearby(spec, scope) {
      const lines = similar(spec, scope);
      return lines.length ? "; did you mean " + lines.join(" or ") : "";
    }
    function listed(hits) {
      const lines = snapshot.describeAll(hits.map((hit) => hit.el));
      return hits.map((hit, index) => ({ ref: refs.refFor(hit.el), line: lines[index], why: hit.why }));
    }
    function findQuery(input) {
      const query = args.string(input, "query", "");
      const limit = Math.max(1, args.number(input, "limit", 5));
      const spec = targets.parse(query);
      if (spec.kind === "ref") {
        const el = refs.deref(spec.value);
        return { matches: [{ ref: refs.refFor(el), line: snapshot.describe(el), why: "ref" }], total: 1 };
      }
      if (spec.kind === "query") {
        const hits = ranked(spec.value, targets.scopeOf(spec, input), new Map());
        const picked = spec.nth != null ? hits.slice(spec.nth, spec.nth + 1) : hits;
        return { matches: listed(picked.slice(0, limit)), total: picked.length };
      }
      if (spec.kind === "xy") {
        const el = targets.locate(spec, {});
        return { matches: [{ ref: refs.refFor(el), line: snapshot.describe(el), why: "point" }], total: 1 };
      }
      const found = collect(spec, targets.scopeOf(spec, input));
      const picked = spec.nth != null ? found.slice(spec.nth, spec.nth + 1) : found;
      return { matches: listed(picked.slice(0, limit).map((el) => ({ el, why: spec.kind }))), total: picked.length };
    }
    async function findSoon(input) {
      const started = clock.now();
      telemetry.watchResources();
      for (;;) {
        const result = find(input);
        if (result.total) return result;
        if (telemetry.settled() || clock.now() - started >= FIND_PATIENCE) {
          if (input.query != null) result.near = similar(targets.parse(args.string(input, "query", "")), document.documentElement);
          return result;
        }
        await clock.sleep(100);
      }
    }
    function find(input) {
      if (input.query != null) return findQuery(input);
      const role = args.string(input, "role", null);
      const name = args.string(input, "name", null);
      const textQuery = args.string(input, "text", null);
      const label = args.string(input, "label", null);
      const placeholder = args.string(input, "placeholder", null);
      const testId = args.string(input, "test_id", null);
      const css = args.string(input, "css", null);
      const exact = args.flag(input, "exact", false);
      const limit = Math.max(1, args.number(input, "limit", 10));
      const includeHidden = args.flag(input, "include_hidden", false);
      if (role == null && name == null && textQuery == null && label == null && placeholder == null && testId == null && css == null) {
        throw fail("invalid_args", "find needs at least one of role, name, text, label, placeholder, test_id, css");
      }
      const scope = targets.within(input);
      const styles = new Map();
      const nameTest = name == null ? null : text.matcher(name, exact);
      const textTest = textQuery == null ? null : text.matcher(textQuery, exact);
      const labelTest = label == null ? null : text.matcher(label, exact);
      const placeholderTest = placeholder == null ? null : text.matcher(placeholder, exact);
      const candidates = [];
      if (css != null) for (const el of dom.queryAll(css, scope)) candidates.push(el);
      else dom.eachElement(scope, (el) => void candidates.push(el));
      const found = [];
      for (const el of candidates) {
        if (dom.own.has(el)) continue;
        const tag = el.localName;
        if (tag === "script" || tag === "style" || tag === "head" || tag === "template") continue;
        const elRole = roles.roleOf(el);
        if (role != null && elRole !== role.toLowerCase()) continue;
        if (testId != null && !TEST_ATTRIBUTES.some((attribute) => el.getAttribute(attribute) === testId)) continue;
        if (placeholderTest && !placeholderTest(el.getAttribute("placeholder") || el.getAttribute("aria-placeholder") || "")) continue;
        if (labelTest) {
          const control = CONTROLS.has(tag) || dom.isEditable(el);
          if (!control || !labelText(el, styles).some((value) => labelTest(value))) continue;
        }
        if (textTest && !ownTextMatches(el, textTest)) continue;
        let accessible = null;
        if (nameTest) {
          accessible = names.accessibleName(el, elRole, styles);
          if (!nameTest(accessible)) continue;
        }
        if (!includeHidden && !visibility.isVisible(el, styles)) continue;
        found.push(el);
      }
      const matches = found.slice(0, limit).map((el) => ({ ref: refs.refFor(el), line: snapshot.describe(el) }));
      return { matches, total: found.length };
    }
    return { find, findSoon, collect, nearby, ranked };
  })();

  const input = (() => {
    const BUTTONS = { left: 0, middle: 1, right: 2 };
    const BUTTON_MASK = [1, 4, 2];
    const MODIFIER_NAMES = {
      shift: "shift", control: "ctrl", ctrl: "ctrl", alt: "alt", option: "alt", meta: "meta", cmd: "meta", command: "meta",
    };
    const hovered = new WeakMap();
    function isMac() {
      const nav = host.navigator;
      return !!(nav && /mac|iphone|ipad/i.test(String(nav.platform || nav.userAgent || "")));
    }
    function modifiers(list) {
      const out = { ctrl: false, shift: false, alt: false, meta: false };
      for (const raw of list || []) {
        const key = String(raw).toLowerCase();
        if (key === "controlormeta") out[isMac() ? "meta" : "ctrl"] = true;
        else if (MODIFIER_NAMES[key]) out[MODIFIER_NAMES[key]] = true;
        else throw fail("invalid_args", "unknown modifier " + raw);
      }
      return out;
    }
    function mouseEvent(el, type, x, y, init) {
      const view = dom.viewOf(el);
      const pointer = type.startsWith("pointer");
      const boundary = type === "mouseenter" || type === "mouseleave" || type === "pointerenter" || type === "pointerleave";
      const Constructor = pointer && typeof view.PointerEvent === "function" ? view.PointerEvent : view.MouseEvent;
      const mods = init.mods || {};
      const options = {
        bubbles: !boundary,
        cancelable: !boundary,
        composed: !boundary,
        view,
        clientX: x,
        clientY: y,
        screenX: x + (view.screenX || 0),
        screenY: y + (view.screenY || 0),
        button: init.button || 0,
        buttons: init.buttons || 0,
        detail: init.detail || 0,
        ctrlKey: !!mods.ctrl,
        shiftKey: !!mods.shift,
        altKey: !!mods.alt,
        metaKey: !!mods.meta,
      };
      if (pointer) Object.assign(options, { pointerId: 1, pointerType: "mouse", isPrimary: true, width: 1, height: 1, pressure: init.buttons ? 0.5 : 0 });
      return new Constructor(type, options);
    }
    function fire(el, type, x, y, init) {
      return el.dispatchEvent(mouseEvent(el, type, x, y, init || {}));
    }
    function hitAt(doc, x, y) {
      let hit = doc.elementFromPoint(x, y);
      while (hit && hit.shadowRoot && typeof hit.shadowRoot.elementFromPoint === "function") {
        const inner = hit.shadowRoot.elementFromPoint(x, y);
        if (!inner || inner === hit) break;
        hit = inner;
      }
      return hit;
    }
    function hoverTo(target, x, y, mods) {
      const doc = target.ownerDocument;
      const previous = hovered.get(doc);
      if (previous && previous !== target && previous.isConnected) {
        fire(previous, "pointerout", x, y, { mods });
        fire(previous, "pointerleave", x, y, { mods });
        fire(previous, "mouseout", x, y, { mods });
        fire(previous, "mouseleave", x, y, { mods });
      }
      if (previous !== target) {
        fire(target, "pointerover", x, y, { mods });
        fire(target, "pointerenter", x, y, { mods });
        fire(target, "mouseover", x, y, { mods });
        fire(target, "mouseenter", x, y, { mods });
      }
      fire(target, "pointermove", x, y, { mods });
      fire(target, "mousemove", x, y, { mods });
      hovered.set(doc, target);
    }
    function focusFromClick(target) {
      for (let node = target; node; node = dom.flatParent(node)) {
        if (node.nodeType !== ELEMENT_NODE) continue;
        if (roles.isFocusable(node) && !states.isDisabled(node)) {
          if (typeof node.focus === "function") node.focus({ preventScroll: true });
          return;
        }
      }
      const doc = target.ownerDocument;
      const active = doc && doc.activeElement;
      if (active && active !== doc.body && typeof active.blur === "function") active.blur();
    }
    function pick(el, x, y) {
      const hit = hitAt(el.ownerDocument, x, y);
      return hit && dom.contains(el, hit) ? hit : el;
    }
    function click(el, x, y, options) {
      const target = pick(el, x, y);
      const button = options.button || 0;
      const mask = BUTTON_MASK[button] || 1;
      const count = options.count || 1;
      const mods = options.mods;
      hoverTo(target, x, y, mods);
      for (let detail = 1; detail <= count; detail++) {
        const pointerDown = fire(target, "pointerdown", x, y, { button, buttons: mask, detail, mods });
        const mouseDown = pointerDown && fire(target, "mousedown", x, y, { button, buttons: mask, detail, mods });
        if (mouseDown && detail === 1 && button === 0) focusFromClick(target);
        fire(target, "pointerup", x, y, { button, buttons: 0, detail, mods });
        if (pointerDown) fire(target, "mouseup", x, y, { button, buttons: 0, detail, mods });
        if (button === 0) fire(target, "click", x, y, { button, detail, mods });
        else if (button === 2) fire(target, "contextmenu", x, y, { button, buttons: 0, detail, mods });
        else fire(target, "auxclick", x, y, { button, detail, mods });
      }
      if (count === 2 && button === 0) fire(target, "dblclick", x, y, { button, detail: 2, mods });
      return target;
    }
    const NAMED_KEYS = {
      Enter: ["Enter", 13], Tab: ["Tab", 9], Escape: ["Escape", 27], Backspace: ["Backspace", 8], Delete: ["Delete", 46],
      ArrowLeft: ["ArrowLeft", 37], ArrowUp: ["ArrowUp", 38], ArrowRight: ["ArrowRight", 39], ArrowDown: ["ArrowDown", 40],
      Home: ["Home", 36], End: ["End", 35], PageUp: ["PageUp", 33], PageDown: ["PageDown", 34], Insert: ["Insert", 45],
      Space: ["Space", 32], Shift: ["ShiftLeft", 16], Control: ["ControlLeft", 17], Alt: ["AltLeft", 18], Meta: ["MetaLeft", 91],
    };
    const ALIASES = { esc: "Escape", return: "Enter", del: "Delete", up: "ArrowUp", down: "ArrowDown", left: "ArrowLeft", right: "ArrowRight", space: "Space" };
    function keyInfo(name) {
      if (name.length === 1) {
        const upper = name.toUpperCase();
        let code = "";
        if (/[a-z]/i.test(name)) code = "Key" + upper;
        else if (/[0-9]/.test(name)) code = "Digit" + name;
        else if (name === " ") code = "Space";
        const keyCode = /[a-z0-9]/i.test(name) ? upper.charCodeAt(0) : name === " " ? 32 : 0;
        return { key: name, code, keyCode, printable: true };
      }
      const alias = ALIASES[name.toLowerCase()];
      const canonical = alias || name;
      if (/^F([1-9]|1[0-2])$/.test(canonical)) return { key: canonical, code: canonical, keyCode: 111 + Number(canonical.slice(1)), printable: false };
      const named = NAMED_KEYS[canonical];
      if (!named) throw fail("invalid_args", "unknown key " + name);
      if (canonical === "Space") return { key: " ", code: "Space", keyCode: 32, printable: true };
      return { key: canonical, code: named[0], keyCode: named[1], printable: false };
    }
    function parseCombo(combo) {
      const source = String(combo);
      if (!source) throw fail("invalid_args", "empty key");
      const pieces = source === "+" ? ["+"] : source.endsWith("++") ? source.slice(0, -2).split("+").concat("+") : source.split("+");
      const keyName = pieces.pop();
      const mods = modifiers(pieces);
      return { info: keyInfo(keyName), mods };
    }
    function keyEvent(el, type, info, mods) {
      const view = dom.viewOf(el);
      return new view.KeyboardEvent(type, {
        key: info.key,
        code: info.code,
        keyCode: info.keyCode,
        which: info.keyCode,
        charCode: type === "keypress" ? info.key.charCodeAt(0) : 0,
        bubbles: true,
        cancelable: true,
        composed: true,
        view,
        ctrlKey: !!mods.ctrl,
        shiftKey: !!mods.shift,
        altKey: !!mods.alt,
        metaKey: !!mods.meta,
      });
    }
    function inputEvent(el, type, inputType, data) {
      const view = dom.viewOf(el);
      const Constructor = typeof view.InputEvent === "function" ? view.InputEvent : view.Event;
      return new Constructor(type, { bubbles: true, cancelable: type === "beforeinput", composed: true, inputType, data });
    }
    function plainEvent(el, type) {
      const view = dom.viewOf(el);
      return new view.Event(type, { bubbles: true });
    }
    function setNative(el, property, value) {
      for (let proto = Object.getPrototypeOf(el); proto; proto = Object.getPrototypeOf(proto)) {
        const descriptor = Object.getOwnPropertyDescriptor(proto, property);
        if (descriptor && descriptor.set) {
          descriptor.set.call(el, value);
          return;
        }
      }
      el[property] = value;
    }
    function isTextField(el) {
      if (el.localName === "textarea") return true;
      if (el.localName !== "input") return false;
      const type = (el.getAttribute("type") || "text").toLowerCase();
      return !["checkbox", "radio", "file", "button", "submit", "reset", "image", "hidden", "range", "color"].includes(type);
    }
    function insertText(el, value, inputType) {
      const current = String(el.value == null ? "" : el.value);
      let start = null;
      let end = null;
      try {
        start = el.selectionStart;
        end = el.selectionEnd;
      } catch (error) {
        start = null;
      }
      if (start == null) {
        start = current.length;
        end = current.length;
      }
      let insert = value;
      const limit = Number(el.maxLength);
      if (limit >= 0 && el.hasAttribute && el.hasAttribute("maxlength")) insert = insert.slice(0, Math.max(0, limit - (current.length - (end - start))));
      if (!insert && value) return false;
      try {
        if (typeof el.setRangeText !== "function") throw fail("unsupported", "no setRangeText");
        el.setRangeText(insert, start, end, "end");
      } catch (error) {
        setNative(el, "value", current.slice(0, start) + insert + current.slice(end));
      }
      el.dispatchEvent(inputEvent(el, "input", inputType, insert));
      return true;
    }
    function deleteText(el, forward) {
      const current = String(el.value == null ? "" : el.value);
      let start = current.length;
      let end = current.length;
      try {
        if (el.selectionStart != null) {
          start = el.selectionStart;
          end = el.selectionEnd;
        }
      } catch (error) {
        start = current.length;
      }
      if (start === end) {
        if (forward) end = Math.min(current.length, end + 1);
        else start = Math.max(0, start - 1);
      }
      if (start === end) return;
      const inputType = forward ? "deleteContentForward" : "deleteContentBackward";
      if (!el.dispatchEvent(inputEvent(el, "beforeinput", inputType, null))) return;
      try {
        el.setRangeText("", start, end, "end");
      } catch (error) {
        setNative(el, "value", current.slice(0, start) + current.slice(end));
      }
      el.dispatchEvent(inputEvent(el, "input", inputType, null));
    }
    function selectContents(el) {
      const doc = el.ownerDocument;
      const selection = doc.getSelection ? doc.getSelection() : null;
      if (!selection || !doc.createRange) return null;
      const range = doc.createRange();
      range.selectNodeContents(el);
      selection.removeAllRanges();
      selection.addRange(range);
      return range;
    }
    function caretToEnd(el) {
      const range = selectContents(el);
      if (range && typeof range.collapse === "function") range.collapse(false);
    }
    function fillEditable(el, value) {
      if (typeof el.focus === "function") el.focus({ preventScroll: true });
      const range = selectContents(el);
      const doc = el.ownerDocument;
      let done = false;
      try {
        done = value ? doc.execCommand("insertText", false, value) : doc.execCommand("delete", false);
      } catch (error) {
        done = false;
      }
      if (!done) {
        const inputType = value ? "insertText" : "deleteContentBackward";
        if (!el.dispatchEvent(inputEvent(el, "beforeinput", inputType, value || null))) return;
        if (range) range.deleteContents();
        else el.textContent = "";
        if (value) {
          const node = doc.createTextNode(value);
          if (range) range.insertNode(node);
          else el.appendChild(node);
        }
        el.dispatchEvent(inputEvent(el, "input", inputType, value || null));
      }
    }
    function fill(el, value) {
      if (dom.isEditable(el) && !isTextField(el)) {
        fillEditable(el, value);
        return;
      }
      if (el.localName === "select") throw fail("invalid_args", "use select for <select> elements");
      if (el.localName !== "input" && el.localName !== "textarea") throw fail("not_editable", "element is not a text field or contenteditable");
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (["checkbox", "radio"].includes(type)) throw fail("invalid_args", "use check or uncheck for " + type + " inputs");
      if (type === "file") throw fail("invalid_args", "use upload for file inputs");
      if (["button", "submit", "reset", "image", "hidden"].includes(type)) throw fail("not_editable", "input type " + type + " cannot be filled");
      if (typeof el.focus === "function") el.focus({ preventScroll: true });
      if (isTextField(el) && typeof el.select === "function") attempt(() => el.select());
      const inputType = value ? "insertReplacementText" : "deleteContentBackward";
      if (!el.dispatchEvent(inputEvent(el, "beforeinput", inputType, value || null))) return;
      setNative(el, "value", value);
      if (value && String(el.value) !== value && type !== "email" && type !== "password") {
        if (type === "number" || type === "date" || type === "time" || type === "datetime-local" || type === "month" || type === "week" || type === "color" || type === "range") {
          throw fail("invalid_args", "input type " + type + " rejected value " + JSON.stringify(value));
        }
      }
      el.dispatchEvent(inputEvent(el, "input", inputType, value || null));
      el.dispatchEvent(plainEvent(el, "change"));
    }
    function typeChar(el, ch) {
      if (ch === "\n") {
        press(el, "Enter");
        return;
      }
      const info = ch.length === 1 ? keyInfo(ch) : { key: ch, code: "", keyCode: 0, printable: true };
      const mods = { shift: ch !== ch.toLowerCase() };
      if (!el.dispatchEvent(keyEvent(el, "keydown", info, mods))) {
        el.dispatchEvent(keyEvent(el, "keyup", info, mods));
        return;
      }
      el.dispatchEvent(keyEvent(el, "keypress", info, mods));
      const editable = dom.isEditable(el) && !isTextField(el);
      if (el.dispatchEvent(inputEvent(el, "beforeinput", "insertText", ch))) {
        if (editable) {
          let done = false;
          try {
            done = el.ownerDocument.execCommand("insertText", false, ch);
          } catch (error) {
            done = false;
          }
          if (!done) {
            el.appendChild(el.ownerDocument.createTextNode(ch));
            el.dispatchEvent(inputEvent(el, "input", "insertText", ch));
          }
        } else if (isTextField(el)) insertText(el, ch, "insertText");
      }
      el.dispatchEvent(keyEvent(el, "keyup", info, mods));
    }
    function tabbables(doc) {
      const list = [];
      const styles = new Map();
      dom.eachElement(doc.documentElement, (el) => {
        if (!roles.isFocusable(el) || states.isDisabled(el)) return;
        const index = Number(el.getAttribute("tabindex") || (el.tabIndex == null ? 0 : el.tabIndex));
        if (index < 0) return;
        if (!visibility.isVisible(el, styles)) return;
        list.push({ el, index });
      });
      const positive = list.filter((item) => item.index > 0).sort((a, b) => a.index - b.index);
      return positive.concat(list.filter((item) => item.index === 0)).map((item) => item.el);
    }
    function moveFocus(el, backwards) {
      const doc = el.ownerDocument;
      const list = tabbables(doc);
      if (!list.length) return;
      const index = list.indexOf(el);
      const next = index === -1 ? list[0] : list[(index + (backwards ? -1 : 1) + list.length) % list.length];
      next.focus({ preventScroll: false });
    }
    function implicitSubmit(el) {
      const form = el.form;
      if (!form) return false;
      const submitter = Array.from(form.elements || []).find((item) => (item.type === "submit" || item.type === "image" || (item.localName === "button" && !item.getAttribute("type"))) && !item.disabled);
      if (submitter) {
        submitter.click();
        return true;
      }
      const fields = Array.from(form.elements || []).filter((item) => isTextField(item) && item.localName === "input");
      if (fields.length !== 1) return false;
      if (typeof form.requestSubmit === "function") form.requestSubmit();
      else if (form.dispatchEvent(new (dom.viewOf(el).Event)("submit", { bubbles: true, cancelable: true }))) form.submit();
      return true;
    }
    function emulate(el, info, mods) {
      const key = info.key;
      const text = isTextField(el);
      const editable = dom.isEditable(el) && !text;
      if ((mods.ctrl || mods.meta) && key.toLowerCase() === "a") {
        if (text && typeof el.select === "function") el.select();
        else if (editable) selectContents(el);
        return;
      }
      if (mods.ctrl || mods.meta || mods.alt) return;
      const role = roles.roleOf(el);
      if (key === "Enter") {
        if (el.localName === "textarea") insertText(el, "\n", "insertLineBreak");
        else if (editable) el.ownerDocument.execCommand("insertParagraph", false);
        else if (el.localName === "input" && text) implicitSubmit(el);
        else if (role === "button" || role === "link" || role === "checkbox" || role === "menuitem" || role === "tab" || role === "option") el.click();
        return;
      }
      if (key === " ") {
        if (text) insertText(el, " ", "insertText");
        else if (editable) el.ownerDocument.execCommand("insertText", false, " ");
        else if (role === "button" || role === "checkbox" || role === "switch" || role === "radio") el.click();
        return;
      }
      if (key === "Tab") {
        moveFocus(el, !!mods.shift);
        return;
      }
      if (key === "Backspace" || key === "Delete") {
        if (text) deleteText(el, key === "Delete");
        else if (editable) el.ownerDocument.execCommand(key === "Delete" ? "forwardDelete" : "delete", false);
        return;
      }
      if (text && (key === "ArrowLeft" || key === "ArrowRight" || key === "Home" || key === "End")) {
        try {
          const length = String(el.value).length;
          const at = key === "Home" ? 0 : key === "End" ? length : Math.max(0, Math.min(length, el.selectionStart + (key === "ArrowLeft" ? -1 : 1)));
          el.setSelectionRange(at, at);
        } catch (error) {
          return;
        }
        return;
      }
      if (el.localName === "select" && (key === "ArrowDown" || key === "ArrowUp")) {
        const next = el.selectedIndex + (key === "ArrowDown" ? 1 : -1);
        if (next >= 0 && next < el.options.length) {
          el.selectedIndex = next;
          el.dispatchEvent(plainEvent(el, "input"));
          el.dispatchEvent(plainEvent(el, "change"));
        }
        return;
      }
      if (info.printable && key.length === 1) {
        if (text) insertText(el, key, "insertText");
        else if (editable) el.ownerDocument.execCommand("insertText", false, key);
      }
    }
    function press(el, combo) {
      const parsed = parseCombo(combo);
      const info = parsed.info;
      const mods = parsed.mods;
      const allowed = el.dispatchEvent(keyEvent(el, "keydown", info, mods));
      if (allowed && info.printable && !mods.ctrl && !mods.meta) {
        el.dispatchEvent(keyEvent(el, "keypress", info, mods));
        if (el.dispatchEvent(inputEvent(el, "beforeinput", "insertText", info.key))) emulate(el, info, mods);
      } else if (allowed) emulate(el, info, mods);
      el.dispatchEvent(keyEvent(el, "keyup", info, mods));
    }
    return { BUTTONS, modifiers, fire, hitAt, hoverTo, click, fill, typeChar, press, parseCombo, keyInfo, inputEvent, plainEvent, setNative, isTextField, focusFromClick, caretToEnd };
  })();

  const actionability = (() => {
    const BACKOFF = [0, 20, 50, 100, 100, 250, 500];
    const FINAL_PATIENCE = 500;
    function rectKey(rect) {
      return [rect.left, rect.top, rect.width, rect.height].map((value) => Math.round(value * 10)).join(",");
    }
    function actionPoint(el, position) {
      const rect = el.getBoundingClientRect();
      if (position) return { x: rect.left + position.x, y: rect.top + position.y };
      const view = dom.viewOf(el);
      const rects = el.getClientRects ? Array.from(el.getClientRects()) : [rect];
      const width = view.innerWidth || Infinity;
      const height = view.innerHeight || Infinity;
      const box = rects.find((item) => item.width > 0 && item.height > 0 && item.right > 0 && item.bottom > 0 && item.left < width && item.top < height) || rect;
      return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
    }
    function outside(el, point) {
      const view = dom.viewOf(el);
      return point.x < 0 || point.y < 0 || point.x > (view.innerWidth || 0) || point.y > (view.innerHeight || 0);
    }
    function scrollIntoView(el) {
      try {
        el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      } catch (error) {
        el.scrollIntoView({ block: "center", inline: "center" });
      }
    }
    function labelTarget(el, styles) {
      for (const label of names.labelsOf(el)) if (visibility.isVisible(label, styles)) return label;
      return null;
    }
    function hitCheck(el, point) {
      const hit = input.hitAt(el.ownerDocument, point.x, point.y);
      if (!hit) return { ok: false, code: "not_visible", message: "nothing at the action point, element may be off screen" };
      if (dom.contains(el, hit)) return { ok: true };
      for (let node = hit; node; node = dom.flatParent(node)) {
        if (node.localName === "label" && names.labelsOf(el).indexOf(node) !== -1) return { ok: true };
      }
      return { ok: false, code: "covered", message: "covered by " + snapshot.describe(snapshot.meaningful(hit)) + " at (" + Math.round(point.x) + "," + Math.round(point.y) + ")" };
    }
    async function check(el, needs, options) {
      if (!el.isConnected) return { ok: false, code: "detached", message: "element is detached" };
      const styles = new Map();
      let target = el;
      if (needs.visible && !visibility.isVisible(el, styles)) {
        const label = needs.label ? labelTarget(el, styles) : null;
        if (!label) return { ok: false, code: "not_visible", message: snapshot.describe(el) + " is not visible" };
        target = label;
      }
      if (needs.enabled && states.isDisabled(el)) return { ok: false, code: "not_enabled", message: snapshot.describe(el) + " is disabled" };
      if (needs.editable) {
        const editable = input.isTextField(el) || dom.isEditable(el) || el.localName === "select";
        if (!editable) return { ok: false, code: "not_editable", message: snapshot.describe(el) + " is not editable" };
        if (states.isReadOnly(el)) return { ok: false, code: "not_editable", message: snapshot.describe(el) + " is read-only", final: true };
      }
      if (!needs.point) return { ok: true, target, point: null };
      let point = actionPoint(target, options.position);
      if (outside(target, point)) {
        scrollIntoView(target);
        point = actionPoint(target, options.position);
      }
      if (needs.stable) {
        const before = rectKey(target.getBoundingClientRect());
        await clock.frame();
        if (!target.isConnected) return { ok: false, code: "detached", message: "element was removed" };
        if (rectKey(target.getBoundingClientRect()) !== before) return { ok: false, code: "not_stable", message: snapshot.describe(el) + " is still moving" };
        point = actionPoint(target, options.position);
      }
      if (needs.hit) {
        const hit = hitCheck(target, point);
        if (!hit.ok) return hit;
      }
      return { ok: true, target, point };
    }
    async function wait(source, needs) {
      const timeout = Math.max(0, args.number(source, "timeout_ms", ACTION_TIMEOUT));
      const force = args.flag(source, "force", false);
      const readPosition = () => {
        const position = source.position == null ? null : args.object(source.position, "position");
        if (position && (typeof position.x !== "number" || typeof position.y !== "number")) throw fail("invalid_args", "position needs numeric x and y");
        return position;
      };
      readPosition();
      const started = clock.now();
      let last = null;
      for (let attempt = 0; ; attempt++) {
        let el = null;
        try {
          el = targets.resolve(source);
          const position = readPosition();
          if (force) {
            if (!needs.point) return { el, target: el, point: null };
            const point = actionPoint(el, position);
            if (outside(el, point)) scrollIntoView(el);
            return { el, target: el, point: actionPoint(el, position) };
          }
          const result = await check(el, needs, { position });
          if (result.ok) return { el, target: result.target, point: result.point };
          last = result;
        } catch (error) {
          const normalized = errors.normalize(error, "internal");
          if (normalized.code === "invalid_args") throw normalized;
          if (normalized.code === "not_found" && source.ref != null) throw normalized;
          if (normalized.code === "ambiguous" || normalized.code === "paused_by_user") throw normalized;
          last = normalized;
        }
        if (clock.now() - started >= (last.final ? Math.min(timeout, FINAL_PATIENCE) : timeout)) throw fail(last.code, last.message);
        await clock.sleep(BACKOFF[Math.min(attempt, BACKOFF.length - 1)]);
      }
    }
    return { wait, actionPoint, scrollIntoView, check };
  })();

  const geometry = (() => {
    function rectOf(el) {
      const rect = el.getBoundingClientRect();
      const offset = dom.frameOffset(dom.docOf(el));
      return { x: rect.left + offset.x, y: rect.top + offset.y, width: rect.width, height: rect.height };
    }
    function pointOf(el, point) {
      const offset = dom.frameOffset(dom.docOf(el));
      return { x: point.x + offset.x, y: point.y + offset.y };
    }
    function viewportInfo(doc) {
      const view = dom.topView(doc);
      return { dpr: view.devicePixelRatio || 1, scroll: { x: view.scrollX || 0, y: view.scrollY || 0 }, viewport: { width: view.innerWidth || 0, height: view.innerHeight || 0 } };
    }
    return { rectOf, pointOf, viewportInfo };
  })();

  const telemetry = (() => {
    const consoleLog = [];
    const requests = new Map();
    const dialogs = [];
    let consoleSequence = 0;
    let droppedConsole = 0;
    let droppedNetwork = 0;
    let lastActivity = 0;
    let observer = null;
    let policy = { mode: "native", prompt_text: null };
    function control(message) {
      if (!channel || typeof document === "undefined") return;
      try {
        document.dispatchEvent(new CustomEvent(channel + ":control", { detail: JSON.stringify(message) }));
      } catch (error) {
        return;
      }
    }
    function receive(record) {
      if (!record || typeof record !== "object") return;
      if (record.k === "hello") {
        control({ type: "hello" });
        if (policy.mode !== "native") control({ type: "dialogs", policy });
        return;
      }
      if (record.k === "console") {
        consoleLog.push({ seq: ++consoleSequence, level: String(record.level), text: String(record.text), t: record.t, source: record.source || null, line: record.line || null, stack: record.stack || null });
        if (consoleLog.length > LOG_LIMIT) {
          consoleLog.shift();
          droppedConsole++;
        }
        return;
      }
      if (record.k === "req") {
        lastActivity = clock.now();
        requests.set(record.id, { id: record.id, type: record.type, method: record.method, url: record.url, status: null, start: record.t, end: null, duration_ms: null, size: null, error: null });
        if (requests.size > LOG_LIMIT) {
          requests.delete(requests.keys().next().value);
          droppedNetwork++;
        }
        return;
      }
      if (record.k === "res" || record.k === "fail") {
        lastActivity = clock.now();
        const entry = requests.get(record.id);
        if (!entry) return;
        entry.end = record.t;
        entry.duration_ms = Math.max(0, record.t - entry.start);
        if (record.k === "res") {
          entry.status = record.status;
          entry.size = record.size;
        } else entry.error = record.error || "failed";
        return;
      }
      if (record.k === "dialog") {
        dialogs.push({ kind: record.kind, message: record.message, default: record.default == null ? null : record.default, mode: record.mode, result: record.result === undefined ? null : record.result, t: record.t });
        if (dialogs.length > 100) dialogs.shift();
      }
    }
    function onEvent(event) {
      let record;
      try {
        record = JSON.parse(String(event.detail));
      } catch (error) {
        return;
      }
      receive(record);
    }
    function install() {
      if (!channel || typeof document === "undefined" || typeof document.addEventListener !== "function") return;
      document.addEventListener(channel, onEvent, true);
      control({ type: "hello" });
    }
    function inflight() {
      const now = Date.now();
      let count = 0;
      for (const entry of requests.values()) if (entry.end == null && now - entry.start < 10000) count++;
      return count;
    }
    function watchResources() {
      if (observer || typeof host.PerformanceObserver !== "function") return;
      try {
        observer = new PerformanceObserver(() => (lastActivity = clock.now()));
        observer.observe({ type: "resource", buffered: false });
      } catch (error) {
        observer = null;
      }
    }
    function quietFor() {
      return clock.now() - lastActivity;
    }
    function settled() {
      const state = document.readyState;
      return state !== "loading" && state !== "interactive" && inflight() === 0 && quietFor() >= 250;
    }
    function readConsole(source) {
      const level = args.string(source, "level", null);
      const since = args.number(source, "since", 0);
      const limit = Math.max(1, args.number(source, "limit", 200));
      const contains = args.string(source, "filter", null);
      const order = { debug: 0, log: 1, info: 1, trace: 1, warn: 2, error: 3, pageerror: 3 };
      let entries = consoleLog.filter((entry) => entry.seq > since);
      if (level) entries = entries.filter((entry) => (order[entry.level] == null ? 1 : order[entry.level]) >= (order[level] == null ? 1 : order[level]));
      if (contains) entries = entries.filter((entry) => entry.text.includes(contains));
      const total = entries.length;
      entries = entries.slice(-limit);
      const result = { entries, total, dropped: droppedConsole, last: consoleSequence };
      if (args.flag(source, "clear", false)) {
        consoleLog.length = 0;
        droppedConsole = 0;
      }
      return result;
    }
    function readNetwork(source) {
      const since = args.number(source, "since", 0);
      const limit = Math.max(1, args.number(source, "limit", 200));
      const contains = args.string(source, "filter", null);
      const failedOnly = args.flag(source, "failed_only", false);
      let entries = Array.from(requests.values()).filter((entry) => entry.id > since);
      if (contains) entries = entries.filter((entry) => entry.url.includes(contains));
      if (failedOnly) entries = entries.filter((entry) => entry.error || (entry.status != null && entry.status >= 400));
      const total = entries.length;
      const result = { entries: entries.slice(-limit).map((entry) => Object.assign({}, entry, { pending: entry.end == null })), total, inflight: inflight(), dropped: droppedNetwork };
      if (args.flag(source, "clear", false)) {
        for (const [id, entry] of requests) if (entry.end != null) requests.delete(id);
        droppedNetwork = 0;
      }
      return result;
    }
    function dialogOp(source) {
      const mode = args.string(source, "policy", null);
      if (mode != null) {
        if (mode !== "native" && mode !== "accept" && mode !== "dismiss") throw fail("invalid_args", "policy must be native, accept or dismiss");
        policy = { mode, prompt_text: args.string(source, "prompt_text", null) };
        control({ type: "dialogs", policy });
      }
      const result = { policy: policy.mode, prompt_text: policy.prompt_text, history: dialogs.slice() };
      if (args.flag(source, "clear", false)) dialogs.length = 0;
      return result;
    }
    return { install, receive, inflight, watchResources, quietFor, settled, readConsole, readNetwork, dialogOp };
  })();

  const waiting = (() => {
    const ROUTE_PATIENCE = 400;
    let address = String(location.href);
    function routeShown() {
      const words = () => (document.body ? document.body.textContent : "");
      const moved = String(location.href) !== address;
      address = String(location.href);
      const before = moved ? words() : null;
      const since = clock.now();
      return () => !moved || clock.now() - since >= ROUTE_PATIENCE || words() !== before;
    }
    function inState(found, state, styles) {
      const pick = (test) => {
        const el = found.find(test);
        return el ? { ref: refs.refFor(el) } : null;
      };
      if (state === "detached") return found.length ? null : { ref: null };
      if (state === "hidden") return found.some((el) => visibility.isVisible(el, styles)) ? null : { ref: null };
      if (state === "attached") return pick(() => true);
      if (state === "enabled") return pick((el) => !states.isDisabled(el));
      if (state === "disabled") return pick((el) => states.isDisabled(el));
      return pick((el) => visibility.isVisible(el, styles));
    }
    function textPresent(doc, test, styles) {
      const root = doc.body || doc.documentElement;
      if (!root) return null;
      let found = null;
      const roots = new Map();
      const holds = (node) => {
        if (!roots.has(node)) roots.set(node, test((node.nodeType === DOCUMENT_NODE ? node.body || node.documentElement : node).textContent || ""));
        return roots.get(node);
      };
      dom.eachElement(root, (el) => {
        if (found) return false;
        if (!holds(el.getRootNode())) return;
        if (el.localName === "script" || el.localName === "style") return;
        for (const child of Array.from(el.childNodes || [])) {
          if (child.nodeType === TEXT_NODE && test(child.data) && visibility.isVisible(el, styles)) {
            found = el;
            return false;
          }
        }
        if (test(el.textContent || "") && !Array.from(el.children || []).some((child) => test(child.textContent || "")) && visibility.isVisible(el, styles)) found = el;
      });
      return found;
    }
    function conditions(source) {
      const list = [];
      const state = args.string(source, "state", null);
      if (state != null && !["attached", "detached", "visible", "hidden", "enabled", "disabled"].includes(state)) throw fail("invalid_args", "unknown state " + state);
      if (targets.given(source)) {
        const wanted = state || "visible";
        list.push({
          label: (source.ref || source.selector || source.target) + " " + wanted,
          test: (styles) => inState(targets.matching(source), wanted, styles),
        });
      }
      const wantedText = args.string(source, "text", null);
      if (wantedText != null) {
        const test = text.matcher(wantedText, false);
        list.push({
          label: "text " + JSON.stringify(wantedText),
          test: (styles) => {
            const el = textPresent(document, test, styles);
            return el ? { ref: refs.refFor(el) } : null;
          },
        });
      }
      const goneText = args.string(source, "text_gone", null);
      if (goneText != null) {
        const test = text.matcher(goneText, false);
        list.push({ label: "text gone " + JSON.stringify(goneText), test: (styles) => (textPresent(document, test, styles) ? null : {}) });
      }
      const url = args.string(source, "url", null);
      if (url != null) {
        const test = text.globMatcher(url);
        list.push({ label: "url " + url, test: () => (test(String(location.href)) ? { url: String(location.href) } : null) });
      }
      const load = args.string(source, "load", null);
      if (load != null) {
        if (load !== "domcontentloaded" && load !== "load") throw fail("invalid_args", "load must be domcontentloaded or load");
        list.push({ label: "load " + load, test: () => ((load === "load" ? document.readyState === "complete" : document.readyState !== "loading") ? {} : null) });
      }
      if (args.flag(source, "network_idle", false)) {
        const idle = Math.max(0, args.number(source, "idle_ms", 500));
        telemetry.watchResources();
        const shown = routeShown();
        list.push({
          label: "network idle " + idle + "ms",
          test: () => (document.readyState === "complete" && telemetry.inflight() === 0 && telemetry.quietFor() >= idle && shown() ? {} : null),
        });
      }
      const expression = args.string(source, "function", null);
      if (expression != null) {
        let predicate;
        try {
          predicate = new Function("return (" + expression + ")");
        } catch (error) {
          throw fail("invalid_args", "function does not compile: " + error.message);
        }
        list.push({ label: "function", test: () => (predicate() ? {} : null) });
      }
      if (!list.length) {
        const ms = args.number(source, "ms", null);
        if (ms == null) throw fail("invalid_args", "wait needs ref, selector, text, text_gone, url, load, network_idle, function or ms");
        list.push({ label: "time", delay: ms });
      }
      return list;
    }
    function wait(source) {
      const list = conditions(source);
      const started = clock.now();
      if (list.length === 1 && list[0].delay != null) return clock.sleep(list[0].delay).then(() => ({ elapsed_ms: Math.round(clock.now() - started) }));
      const timeout = Math.max(0, args.number(source, "timeout_ms", WAIT_TIMEOUT));
      return new Promise((resolve, reject) => {
        let observer = null;
        let interval = null;
        let timer = null;
        let finished = false;
        let pending = list.map((item) => item.label);
        const finish = (value, error) => {
          if (finished) return;
          finished = true;
          if (observer) observer.disconnect();
          clearInterval(interval);
          clearTimeout(timer);
          if (error) reject(error);
          else resolve(value);
        };
        const evaluate = () => {
          if (finished) return;
          const styles = new Map();
          const merged = { elapsed_ms: 0 };
          const missing = [];
          try {
            for (const item of list) {
              const outcome = item.test(styles);
              if (!outcome) missing.push(item.label);
              else Object.assign(merged, outcome);
            }
          } catch (error) {
            finish(null, errors.normalize(error, "internal"));
            return;
          }
          pending = missing;
          if (!missing.length) {
            merged.elapsed_ms = Math.round(clock.now() - started);
            finish(merged, null);
          }
        };
        if (typeof host.MutationObserver === "function" && document.documentElement) {
          observer = new MutationObserver(evaluate);
          observer.observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
        }
        interval = setInterval(evaluate, 100);
        timer = setTimeout(() => finish(null, fail("timeout", "waited " + timeout + "ms for " + pending.join(", "))), timeout);
        evaluate();
      });
    }
    return { wait };
  })();

  const markdown = (() => {
    const SKIP = new Set(["script", "style", "noscript", "template", "svg", "canvas", "head", "meta", "link", "title", "object", "embed", "audio", "video", "map"]);
    const CLEAN = new Set(["nav", "aside", "footer", "form", "button", "input", "select", "textarea", "dialog", "menu"]);
    const SPACED = new Set(["label", "button", "input", "select", "textarea", "img"]);
    const POSITIVE = /article|body|content|entry|hentry|main|page|post|text|blog|story/i;
    const NEGATIVE = /comment|footer|footnote|masthead|nav|related|share|sidebar|sponsor|ad-|advert|promo|cookie|banner|modal|menu|social|subscribe|newsletter|breadcrumb/i;
    function hidden(el, styles) {
      return visibility.hiddenSubtree(el, styles) || visibility.hiddenSelf(el, styles);
    }
    function textLength(el) {
      return norm(el.textContent).length;
    }
    function linkDensity(el) {
      const total = textLength(el);
      if (!total) return 0;
      let links = 0;
      for (const link of Array.from(el.querySelectorAll("a"))) links += textLength(link);
      return links / total;
    }
    function classWeight(el) {
      let weight = 0;
      const hint = (el.getAttribute("class") || "") + " " + (el.getAttribute("id") || "");
      if (!hint.trim()) return 0;
      if (NEGATIVE.test(hint)) weight -= 25;
      if (POSITIVE.test(hint)) weight += 25;
      return weight;
    }
    function baseScore(el) {
      const tag = el.localName;
      if (tag === "div" || tag === "article" || tag === "main" || tag === "section") return 5;
      if (tag === "pre" || tag === "td" || tag === "blockquote") return 3;
      if (tag === "form" || tag === "ol" || tag === "ul" || tag === "dl" || tag === "li") return -3;
      if (/^h[1-6]$/.test(tag) || tag === "th") return -5;
      return 0;
    }
    function score(doc) {
      const body = doc.body || doc.documentElement;
      const scores = new Map();
      const credit = (el, amount) => {
        if (!el || el.nodeType !== ELEMENT_NODE) return;
        if (!scores.has(el)) scores.set(el, baseScore(el) + classWeight(el));
        scores.set(el, scores.get(el) + amount);
      };
      for (const block of Array.from(body.querySelectorAll("p, pre, td, li, blockquote"))) {
        const content = norm(block.textContent);
        if (content.length < 25) continue;
        const points = 1 + content.split(",").length - 1 + Math.min(Math.floor(content.length / 100), 3);
        credit(block.parentElement, points);
        if (block.parentElement) credit(block.parentElement.parentElement, points / 2);
      }
      let best = null;
      let bestScore = 0;
      for (const [el, value] of scores) {
        const adjusted = value * (1 - linkDensity(el));
        scores.set(el, adjusted);
        if (adjusted > bestScore) {
          best = el;
          bestScore = adjusted;
        }
      }
      if (!best) return [body];
      const parent = best.parentElement;
      if (!parent) return [best];
      const threshold = Math.max(10, bestScore * 0.2);
      const chosen = [];
      for (const sibling of Array.from(parent.children)) {
        if (sibling === best) chosen.push(sibling);
        else if (scores.has(sibling) && scores.get(sibling) >= threshold && !NEGATIVE.test((sibling.getAttribute("class") || "") + " " + (sibling.getAttribute("id") || ""))) chosen.push(sibling);
      }
      return chosen;
    }
    function mainContent(doc, styles) {
      const body = doc.body || doc.documentElement;
      const articles = Array.from(body.querySelectorAll("article")).filter((el) => !hidden(el, styles));
      if (articles.length === 1 && textLength(articles[0]) >= 200) return [articles[0]];
      for (const selector of ["[itemprop=articleBody]", "main", "[role=main]"]) {
        const found = Array.from(body.querySelectorAll(selector)).filter((el) => !hidden(el, styles));
        if (found.length === 1 && textLength(found[0]) >= 200) return [found[0]];
      }
      return score(doc);
    }
    function shortUrl(raw, base) {
      if (!raw) return "";
      try {
        const url = new URL(raw, base);
        const page = new URL(base);
        if (url.origin === page.origin) return url.pathname + url.search + url.hash;
        return url.href;
      } catch (error) {
        return raw;
      }
    }
    function writer() {
      const parts = [];
      let last = "\n";
      let pendingSpace = false;
      let tight = 0;
      let marked = false;
      const push = (piece) => {
        marked = false;
        parts.push(piece);
        last = piece[piece.length - 1];
      };
      const trailingNewlines = () => {
        let count = 0;
        for (let index = parts.length - 1; index >= 0; index--) {
          const piece = parts[index];
          let at = piece.length - 1;
          while (at >= 0 && piece[at] === "\n") {
            count++;
            at--;
          }
          if (at >= 0) return count;
        }
        return count;
      };
      return {
        text(value) {
          let piece = value.replace(/\s+/g, " ");
          if (!piece) return;
          if (piece[0] === " ") {
            pendingSpace = true;
            piece = piece.slice(1);
          }
          if (!piece) return;
          const trailing = piece.endsWith(" ");
          if (trailing) piece = piece.slice(0, -1);
          if (pendingSpace && last !== "\n" && last !== " ") push(" ");
          push(piece);
          pendingSpace = trailing;
        },
        raw(value) {
          if (!value) return;
          if (pendingSpace && last !== "\n" && last !== " " && value[0] !== "\n") push(" ");
          pendingSpace = false;
          push(value);
        },
        item(marker, write) {
          this.newline(1);
          this.raw(marker);
          marked = true;
          tight++;
          write();
          tight--;
          marked = false;
        },
        space() {
          pendingSpace = true;
        },
        newline(wanted) {
          if (marked) return;
          const count = tight ? 1 : wanted;
          pendingSpace = false;
          while (parts.length) {
            const piece = parts[parts.length - 1];
            const trimmed = piece.replace(/[ \t]+$/, "");
            if (trimmed === piece) break;
            if (trimmed) {
              parts[parts.length - 1] = trimmed;
              break;
            }
            parts.pop();
          }
          if (!parts.length) {
            last = "\n";
            return;
          }
          const have = trailingNewlines();
          if (count > have) push("\n".repeat(count - have));
          last = "\n";
        },
        toString() {
          return parts.join("");
        },
      };
    }
    function inline(el, ctx) {
      const out = writer();
      walk(el, out, ctx);
      return norm(out.toString().replace(/\n+/g, " "));
    }
    function escapeCell(value) {
      return value.replace(/\|/g, "\\|");
    }
    function table(el, ctx) {
      const rows = [];
      let headerRow = null;
      for (const row of Array.from(el.querySelectorAll("tr"))) {
        let owner = row.parentElement;
        while (owner && owner.localName !== "table") owner = owner.parentElement;
        if (owner !== el) continue;
        const cells = Array.from(row.children).filter((cell) => cell.localName === "td" || cell.localName === "th");
        if (!cells.length) continue;
        const values = cells.map((cell) => escapeCell(inline(cell, ctx)));
        const isHeader = cells.every((cell) => cell.localName === "th") || (row.parentElement && row.parentElement.localName === "thead");
        if (isHeader && !headerRow && !rows.length) headerRow = values;
        else rows.push(values);
      }
      if (!headerRow && !rows.length) return "";
      const header = headerRow || rows.shift();
      const width = Math.max(header.length, ...rows.map((row) => row.length));
      const pad = (row) => row.concat(Array(Math.max(0, width - row.length)).fill(""));
      const lines = ["| " + pad(header).join(" | ") + " |", "|" + Array(width).fill(" --- ").join("|") + "|"];
      for (const row of rows) lines.push("| " + pad(row).join(" | ") + " |");
      return lines.join("\n");
    }
    function list(el, out, ctx, ordered) {
      let index = Number(el.getAttribute("start")) || 1;
      const indent = "  ".repeat(ctx.depth);
      for (const item of dom.flatChildren(el)) {
        if (item.nodeType !== ELEMENT_NODE || item.localName !== "li" || hidden(item, ctx.styles)) continue;
        out.item(indent + (ordered ? index++ + ". " : "- "), () => walk(item, out, Object.assign({}, ctx, { depth: ctx.depth + 1 })));
      }
      out.newline(ctx.depth ? 1 : 2);
    }
    function walk(node, out, ctx) {
      for (const child of dom.flatChildren(node)) {
        if (child.nodeType === TEXT_NODE) {
          out.text(child.data);
          continue;
        }
        if (child.nodeType !== ELEMENT_NODE) continue;
        const tag = child.localName;
        if (SKIP.has(tag) || dom.own.has(child) || hidden(child, ctx.styles)) continue;
        if (ctx.clean && CLEAN.has(tag)) continue;
        if (ctx.clean && child.getAttribute("role") === "navigation") continue;
        const heading = /^h([1-6])$/.exec(tag);
        if (heading) {
          const content = inline(child, ctx);
          if (content) {
            out.newline(2);
            out.raw("#".repeat(Number(heading[1])) + " " + content);
            out.newline(2);
          }
        } else if (tag === "br") out.newline(1);
        else if (tag === "hr") {
          out.newline(2);
          out.raw("---");
          out.newline(2);
        } else if (tag === "a") {
          const content = inline(child, ctx);
          const href = child.getAttribute("href");
          if (!content) continue;
          if (!href || /^\s*javascript:/i.test(href)) out.text(content);
          else out.raw("[" + content + "](" + (ctx.refs ? refs.refFor(child) : shortUrl(href, ctx.base)) + ")");
        } else if (tag === "strong" || tag === "b") {
          const content = inline(child, ctx);
          if (content) out.raw("**" + content + "**");
        } else if (tag === "em" || tag === "i") {
          const content = inline(child, ctx);
          if (content) out.raw("_" + content + "_");
        } else if (tag === "del" || tag === "s") {
          const content = inline(child, ctx);
          if (content) out.raw("~~" + content + "~~");
        } else if (tag === "code") {
          const content = (child.textContent || "").replace(/\s+/g, " ").trim();
          if (content) out.raw("`" + content.replace(/`/g, "'") + "`");
        } else if (tag === "pre") {
          const codeChild = Array.from(child.children || []).find((item) => item.localName === "code");
          const classes = ((codeChild && codeChild.getAttribute("class")) || child.getAttribute("class") || "").split(/\s+/);
          const language = (classes.find((name) => name.startsWith("language-")) || "").slice(9);
          out.newline(2);
          out.raw("```" + language + "\n" + String(child.textContent || "").replace(/\n+$/, "") + "\n```");
          out.newline(2);
        } else if (tag === "ul" || tag === "ol") {
          if (!ctx.depth) out.newline(2);
          list(child, out, ctx, tag === "ol");
        } else if (tag === "blockquote") {
          const inner = writer();
          walk(child, inner, ctx);
          const content = inner.toString().trim();
          if (content) {
            out.newline(2);
            out.raw(content.split("\n").map((line) => (line ? "> " + line : ">")).join("\n"));
            out.newline(2);
          }
        } else if (tag === "table") {
          const rendered = table(child, ctx);
          if (rendered) {
            out.newline(2);
            out.raw(rendered);
            out.newline(2);
          }
        } else if (tag === "img") {
          const alt = norm(child.getAttribute("alt"));
          if (ctx.images && alt) out.raw("![" + alt + "](" + shortUrl(child.getAttribute("src") || "", ctx.base) + ")");
        } else if (tag === "dt") {
          const content = inline(child, ctx);
          if (content) {
            out.newline(1);
            out.raw("**" + content + "**");
            out.newline(1);
          }
        } else if (tag === "dd") {
          out.newline(1);
          out.raw(": ");
          walk(child, out, ctx);
          out.newline(1);
        } else if (tag === "iframe" || tag === "frame") {
          const inner = dom.frameDocument(child);
          if (inner && inner.body) {
            out.newline(2);
            walk(inner.body, out, Object.assign({}, ctx, { base: inner.baseURI }));
            out.newline(2);
          } else {
            const title = norm(child.getAttribute("title")) || "untitled";
            let origin = "";
            try {
              origin = new URL(child.getAttribute("src") || "", ctx.base).host;
            } catch (error) {
              origin = "";
            }
            out.newline(2);
            out.raw("[iframe: " + title + (origin ? " (" + origin + ")" : "") + "]");
            out.newline(2);
          }
        } else if (names.BLOCK.has(tag) && tag !== "td" && tag !== "th") {
          out.newline(tag === "div" || tag === "section" || tag === "article" || tag === "main" || tag === "header" || tag === "footer" || tag === "nav" || tag === "aside" ? 1 : 2);
          walk(child, out, ctx);
          out.newline(tag === "div" || tag === "section" || tag === "article" || tag === "main" || tag === "header" || tag === "footer" || tag === "nav" || tag === "aside" ? 1 : 2);
        } else if (tag === "td" || tag === "th" || SPACED.has(tag)) {
          out.space();
          walk(child, out, ctx);
          out.space();
        } else walk(child, out, ctx);
      }
    }
    function tidy(value) {
      const fences = [];
      const masked = value.replace(/```[\s\S]*?```/g, (block) => {
        fences.push(block);
        return "\u0000" + (fences.length - 1) + "\u0000";
      });
      const cleaned = masked
        .split("\n")
        .map((line) => line.replace(/[ \t]+$/, ""))
        .join("\n")
        .replace(/\n{3,}/g, "\n\n")
        .trim();
      return cleaned.replace(/\u0000(\d+)\u0000/g, (match, index) => fences[Number(index)]);
    }
    function convert(roots, options) {
      const out = writer();
      const ctx = { styles: new Map(), refs: !!options.refs, images: !!options.images, clean: !!options.clean, depth: 0, base: options.base };
      for (const root of roots) {
        out.newline(2);
        if (root.nodeType === ELEMENT_NODE && root.localName !== "body" && root.localName !== "html") {
          const holder = { childNodes: [root], nodeType: FRAGMENT_NODE };
          walk(holder, out, ctx);
        } else walk(root, out, ctx);
      }
      return tidy(out.toString());
    }
    function chunk(value, offset, max) {
      const start = Math.max(0, Math.min(offset, value.length));
      if (value.length - start <= max) return { content: value.slice(start), next: null };
      let end = start + max;
      const boundary = value.lastIndexOf("\n\n", end);
      if (boundary > start + max * 0.5) end = boundary;
      return { content: value.slice(start, end).trim(), next: end };
    }
    function extract(doc, source, root) {
      const readability = args.flag(source, "readability", true);
      const maxChars = Math.max(100, args.number(source, "max_chars", 20000));
      const offset = Math.max(0, args.number(source, "offset", 0));
      const styles = new Map();
      const roots = root ? [root] : readability ? mainContent(doc, styles) : [doc.body || doc.documentElement];
      const full = convert(roots, { refs: args.flag(source, "refs", false), images: args.flag(source, "images", false), clean: readability && !root, base: doc.baseURI });
      const hasTitle = full.startsWith("# ") || full.includes("\n# ");
      const titled = !root && readability && norm(doc.title) && !hasTitle ? "# " + norm(doc.title) + "\n\n" + full : full;
      const piece = chunk(titled, offset, maxChars);
      return { markdown: piece.content, length: titled.length, offset, next_offset: piece.next, truncated: piece.next != null };
    }
    function plainText(root, maxChars, offset) {
      const out = writer();
      const ctx = { styles: new Map() };
      const visit = (node) => {
        for (const child of dom.flatChildren(node)) {
          if (child.nodeType === TEXT_NODE) {
            out.text(child.data);
            continue;
          }
          if (child.nodeType !== ELEMENT_NODE) continue;
          const tag = child.localName;
          if (SKIP.has(tag) || dom.own.has(child) || hidden(child, ctx.styles)) continue;
          if (tag === "br") {
            out.newline(1);
            continue;
          }
          if (tag === "iframe" || tag === "frame") {
            const inner = dom.frameDocument(child);
            if (inner && inner.body) visit(inner.body);
            continue;
          }
          const block = names.BLOCK.has(tag) && tag !== "td" && tag !== "th";
          if (block) out.newline(1);
          else if (tag === "td" || tag === "th") out.space();
          visit(child);
          if (block) out.newline(1);
          else if (tag === "td" || tag === "th") out.space();
        }
      };
      if (root.nodeType === ELEMENT_NODE && root.localName !== "body") visit({ childNodes: [root], nodeType: FRAGMENT_NODE });
      else visit(root);
      const value = tidy(out.toString().replace(/\n{2,}/g, "\n"));
      const piece = chunk(value, offset, maxChars);
      return { text: piece.content, length: value.length, offset, next_offset: piece.next, truncated: piece.next != null };
    }
    return { extract, convert, plainText, mainContent, chunk, tidy };
  })();

  const extraction = (() => {
    const SECRET_AUTOCOMPLETE = /password|cc-number|cc-csc|one-time-code/;
    function rootFor(source) {
      return targets.scope(source) || document.body || document.documentElement;
    }
    function links(source) {
      const root = rootFor(source);
      const filter = args.string(source, "filter", null);
      const limit = Math.max(1, args.number(source, "limit", 200));
      const test = filter == null ? null : text.matcher(filter, false);
      const seen = new Set();
      const out = [];
      let total = 0;
      dom.eachElement(root, (el) => {
        if ((el.localName !== "a" && el.localName !== "area") || !el.hasAttribute("href")) return;
        const raw = el.getAttribute("href");
        if (/^\s*javascript:/i.test(raw)) return;
        let href = raw;
        try {
          href = new URL(raw, dom.docOf(el).baseURI).href;
        } catch (error) {
          href = raw;
        }
        const label = names.accessibleName(el, "link");
        if (test && !test(label) && !test(href)) return;
        const key = href + "\u0000" + label;
        if (seen.has(key)) return;
        seen.add(key);
        total++;
        if (out.length < limit) out.push({ text: label, href, ref: refs.refFor(el) });
      });
      return { links: out, total };
    }
    function cellText(cell) {
      return norm(markdown.plainText(cell, 100000, 0).text.replace(/\n/g, " "));
    }
    function tables(source) {
      const root = rootFor(source);
      const maxRows = Math.max(1, args.number(source, "max_rows", 100));
      const out = [];
      const styles = new Map();
      dom.eachElement(root, (el) => {
        if (el.localName !== "table" || out.length >= 20) return;
        if (!visibility.isVisible(el, styles)) return;
        let headers = [];
        const rows = [];
        let total = 0;
        for (const row of Array.from(el.querySelectorAll("tr"))) {
          let owner = row.parentElement;
          while (owner && owner.localName !== "table") owner = owner.parentElement;
          if (owner !== el) continue;
          const cells = Array.from(row.children).filter((cell) => cell.localName === "td" || cell.localName === "th");
          if (!cells.length) continue;
          const values = cells.map(cellText);
          const headerRow = cells.every((cell) => cell.localName === "th") || (row.parentElement && row.parentElement.localName === "thead");
          if (headerRow && !headers.length && !rows.length) headers = values;
          else {
            total++;
            if (rows.length < maxRows) rows.push(values);
          }
        }
        const caption = Array.from(el.children).find((child) => child.localName === "caption");
        out.push({ ref: refs.refFor(el), caption: caption ? norm(caption.textContent) : null, headers, rows, total_rows: total });
      });
      return { tables: out };
    }
    function maskValue(el) {
      const type = (el.getAttribute("type") || "").toLowerCase();
      const autocomplete = (el.getAttribute("autocomplete") || "").toLowerCase();
      const value = String(el.value == null ? "" : el.value);
      if (!value) return "";
      if (type === "password" || SECRET_AUTOCOMPLETE.test(autocomplete)) return "***";
      return clip(value, 200);
    }
    function describeField(el, styles) {
      const tag = el.localName;
      const type = tag === "input" ? (el.getAttribute("type") || "text").toLowerCase() : tag === "select" ? (el.hasAttribute("multiple") ? "select-multiple" : "select") : tag === "textarea" ? "textarea" : "contenteditable";
      const role = roles.roleOf(el);
      const field = {
        ref: refs.refFor(el),
        type,
        name: el.getAttribute("name") || null,
        id: el.getAttribute("id") || null,
        label: names.accessibleName(el, role, styles) || null,
        autocomplete: el.getAttribute("autocomplete") || null,
        placeholder: el.getAttribute("placeholder") || null,
        required: el.hasAttribute("required") || el.getAttribute("aria-required") === "true",
        disabled: states.isDisabled(el),
        visible: visibility.isVisible(el, styles),
        value: tag === "select" ? null : type === "contenteditable" ? clip(norm(el.textContent), 200) : type === "checkbox" || type === "radio" ? el.getAttribute("value") || "on" : maskValue(el),
      };
      if (type === "checkbox" || type === "radio") field.checked = !!el.checked;
      if (tag === "select") {
        const options = Array.from(el.options || []);
        field.options = options.slice(0, 50).map((option) => ({ value: option.value, label: names.optionLabel(option), selected: !!option.selected }));
        if (options.length > 50) field.more_options = options.length - 50;
      }
      let invalid = el.getAttribute("aria-invalid") === "true";
      let message = null;
      try {
        if (el.validity && !el.validity.valid && el.value) {
          invalid = true;
          message = el.validationMessage || null;
        }
      } catch (error) {
        message = null;
      }
      if (invalid) {
        field.invalid = true;
        if (message) field.message = message;
      }
      return field;
    }
    function isField(el) {
      const tag = el.localName;
      if (tag === "select" || tag === "textarea") return true;
      if (tag === "input") {
        const type = (el.getAttribute("type") || "text").toLowerCase();
        return !["hidden", "submit", "button", "reset", "image"].includes(type);
      }
      return dom.isEditable(el) && !(el.parentElement && dom.isEditable(el.parentElement));
    }
    function isSubmit(el) {
      if (el.localName === "button") return (el.getAttribute("type") || "submit").toLowerCase() === "submit";
      if (el.localName === "input") {
        const type = (el.getAttribute("type") || "").toLowerCase();
        return type === "submit" || type === "image";
      }
      return false;
    }
    function forms(source) {
      const root = rootFor(source);
      const includeHidden = args.flag(source, "include_hidden", false);
      const styles = new Map();
      const groups = new Map();
      const order = [];
      const groupFor = (el) => {
        let form = el.form || null;
        if (!form) for (let node = el.parentElement; node; node = node.parentElement) if (node.localName === "form") form = node;
        const key = form || "none";
        if (!groups.has(key)) {
          const entry = form
            ? { ref: refs.refFor(form), name: form.getAttribute("name") || form.getAttribute("aria-label") || form.getAttribute("id") || null, action: form.getAttribute("action") || null, method: (form.getAttribute("method") || "get").toLowerCase(), fields: [], submit: [] }
            : { ref: null, name: null, action: null, method: null, fields: [], submit: [] };
          groups.set(key, entry);
          order.push(entry);
        }
        return groups.get(key);
      };
      dom.eachElement(root, (el) => {
        if (isSubmit(el)) {
          if (!includeHidden && !visibility.isVisible(el, styles)) return;
          groupFor(el).submit.push({ ref: refs.refFor(el), name: names.accessibleName(el, "button", styles), disabled: states.isDisabled(el) });
          return;
        }
        if (!isField(el)) return;
        const field = describeField(el, styles);
        if (!includeHidden && !field.visible && !(el.labels && Array.from(el.labels).some((label) => visibility.isVisible(label, styles)))) return;
        groupFor(el).fields.push(field);
      });
      return { forms: order.filter((group) => group.fields.length || group.submit.length) };
    }
    function meta(source) {
      const doc = document;
      const map = {};
      let count = 0;
      for (const tag of Array.from(doc.querySelectorAll("meta"))) {
        const key = tag.getAttribute("property") || tag.getAttribute("name") || tag.getAttribute("itemprop");
        const content = tag.getAttribute("content");
        if (!key || content == null || count >= 60) continue;
        if (!(key in map)) count++;
        map[key] = clip(content, 500);
      }
      const jsonLd = [];
      for (const script of Array.from(doc.querySelectorAll("script[type=\"application/ld+json\"]")).slice(0, 10)) {
        try {
          jsonLd.push(JSON.parse(script.textContent || "null"));
        } catch (error) {
          continue;
        }
      }
      const canonical = doc.querySelector("link[rel=canonical]");
      const feeds = Array.from(doc.querySelectorAll("link[rel=alternate]"))
        .filter((link) => /rss|atom|json/i.test(link.getAttribute("type") || ""))
        .map((link) => ({ title: link.getAttribute("title") || null, href: link.href || link.getAttribute("href") }));
      const keep = args.flag(source, "json_ld", true);
      return {
        title: norm(doc.title),
        url: String(doc.URL || ""),
        lang: doc.documentElement ? doc.documentElement.getAttribute("lang") : null,
        description: map.description || map["og:description"] || null,
        canonical: canonical ? canonical.href || canonical.getAttribute("href") : null,
        meta: map,
        json_ld: keep ? jsonLd : [],
        feeds,
      };
    }
    const ACCESSOR = /^(text|html|value|href|src|number|exists|attr:[^\s@]+)$/;
    function accessor(spec) {
      const at = spec.lastIndexOf("@");
      const read = at >= 0 ? spec.slice(at + 1).trim() : "";
      if (at < 0 || !ACCESSOR.test(read)) return { selector: spec.trim(), read: "text" };
      return { selector: spec.slice(0, at).trim(), read };
    }
    function read(el, how) {
      if (how === "text") return norm(markdown.plainText(el, 100000, 0).text);
      if (how === "html") return clip(String(el.innerHTML || ""), 5000);
      if (how === "value") return el.value == null ? null : String(el.value);
      if (how === "href" || how === "src") {
        const raw = el.getAttribute(how);
        if (raw == null) return null;
        try {
          return new URL(raw, dom.docOf(el).baseURI).href;
        } catch (error) {
          return raw;
        }
      }
      if (how === "number") {
        const cleaned = norm(el.textContent).replace(/[^0-9.,-]/g, "");
        const normalized = /,\d{1,2}$/.test(cleaned) && !/\.\d{1,2}$/.test(cleaned) ? cleaned.replace(/\./g, "").replace(",", ".") : cleaned.replace(/,/g, "");
        const value = parseFloat(normalized);
        return Number.isFinite(value) ? value : null;
      }
      if (how === "exists") return true;
      if (how.startsWith("attr:")) return el.getAttribute(how.slice(5));
      throw fail("invalid_args", "unknown accessor @" + how);
    }
    function pickFields(scope, specs) {
      const record = {};
      for (const key of Object.keys(specs)) {
        const spec = specs[key];
        if (typeof spec !== "string") throw fail("invalid_args", "field " + key + " must be a selector string");
        const parsed = accessor(spec);
        const found = parsed.selector ? dom.queryAll(parsed.selector, scope)[0] : scope;
        record[key] = found ? read(found, parsed.read) : parsed.read === "exists" ? false : null;
      }
      return record;
    }
    function fields(source) {
      const specs = args.object(source.fields, "fields");
      if (!Object.keys(specs).length) throw fail("invalid_args", "fields needs at least one entry");
      const listSelector = args.string(source, "list", null);
      const root = rootFor(source);
      if (listSelector == null) return { record: pickFields(root, specs) };
      const limit = Math.max(1, args.number(source, "limit", 100));
      const items = dom.queryAll(listSelector, root);
      return { records: items.slice(0, limit).map((item) => pickFields(item, specs)), total: items.length };
    }
    function extract(source) {
      const kind = args.string(source, "kind", "markdown");
      if (kind === "markdown") return markdown.extract(document, source, targets.scope(source));
      if (kind === "text") return markdown.plainText(rootFor(source), Math.max(100, args.number(source, "max_chars", 20000)), Math.max(0, args.number(source, "offset", 0)));
      if (kind === "links") return links(source);
      if (kind === "tables") return tables(source);
      if (kind === "forms") return forms(source);
      if (kind === "meta") return meta(source);
      if (kind === "fields") return fields(source);
      throw fail("invalid_args", "kind must be text, markdown, links, tables, forms, meta or fields");
    }
    return { extract, forms, describeField, isField };
  })();

  const smartFill = (() => {
    const TRUE_WORDS = new Set(["true", "yes", "on", "1", "checked", "y"]);
    function matchField(key, fields) {
      const wanted = norm(key).toLowerCase();
      const tiers = [
        (field) => field.ref === key,
        (field) => (field.autocomplete || "").toLowerCase().split(/\s+/).indexOf(wanted) !== -1,
        (field) => (field.name || "").toLowerCase() === wanted || (field.id || "").toLowerCase() === wanted,
        (field) => norm(field.label).toLowerCase() === wanted,
        (field) => norm(field.placeholder).toLowerCase() === wanted,
        (field) => norm(field.label).toLowerCase().includes(wanted) || (field.name || "").toLowerCase().includes(wanted),
      ];
      for (const tier of tiers) {
        const hits = fields.filter(tier);
        if (hits.length) return hits;
      }
      return [];
    }
    function truthy(value) {
      return value === true || TRUE_WORDS.has(String(value).toLowerCase());
    }
    function missingRequired(field, siblings) {
      if (!field.required) return false;
      if (field.type === "checkbox") return !field.checked;
      if (field.type === "radio") {
        const group = field.name ? siblings.filter((other) => other.type === "radio" && other.name === field.name) : [field];
        return group[0] === field && !group.some((other) => other.checked);
      }
      if (field.type === "select" || field.type === "select-multiple") return !(field.options || []).some((option) => option.selected && option.value !== "");
      return !field.value;
    }
    return { matchField, truthy, missingRequired };
  })();

  const highlight = (() => {
    const overlays = new WeakMap();
    function overlayFor(doc) {
      let overlay = overlays.get(doc);
      if (overlay && overlay.host.isConnected) return overlay;
      const holder = doc.createElement("div");
      dom.own.add(holder);
      holder.setAttribute("style", "position:fixed;inset:0;pointer-events:none;z-index:2147483647;contain:strict;");
      const shadow = holder.attachShadow({ mode: "closed" });
      const box = doc.createElement("div");
      box.setAttribute("style", "position:fixed;box-sizing:border-box;border:2px solid #7c5cff;border-radius:4px;background:rgba(124,92,255,0.12);display:none;transition:all 120ms ease-out;");
      const tag = doc.createElement("div");
      tag.setAttribute("style", "position:absolute;left:-2px;top:-22px;font:600 11px/18px -apple-system,system-ui,sans-serif;color:#fff;background:#7c5cff;border-radius:3px;padding:0 6px;white-space:nowrap;");
      box.appendChild(tag);
      const cursor = doc.createElement("div");
      cursor.setAttribute("style", "position:fixed;width:18px;height:18px;margin:-2px 0 0 -2px;display:none;transition:left 160ms ease-out,top 160ms ease-out;");
      const svgNamespace = "http://www.w3.org/2000/svg";
      const icon = doc.createElementNS(svgNamespace, "svg");
      icon.setAttribute("width", "18");
      icon.setAttribute("height", "18");
      icon.setAttribute("viewBox", "0 0 18 18");
      const arrow = doc.createElementNS(svgNamespace, "path");
      arrow.setAttribute("d", "M2 2 L2 15 L6 11 L9 17 L11 16 L8 10 L14 10 Z");
      arrow.setAttribute("fill", "#111");
      arrow.setAttribute("stroke", "#fff");
      arrow.setAttribute("stroke-width", "1.2");
      icon.appendChild(arrow);
      cursor.appendChild(icon);
      shadow.appendChild(box);
      shadow.appendChild(cursor);
      (doc.documentElement || doc.body).appendChild(holder);
      overlay = { host: holder, box, tag, cursor, timer: 0 };
      overlays.set(doc, overlay);
      return overlay;
    }
    function clear(doc) {
      const overlay = overlays.get(doc);
      if (overlay) {
        clearTimeout(overlay.timer);
        overlay.host.remove();
        overlays.delete(doc);
      }
    }
    function show(source) {
      if (args.flag(source, "clear", false)) {
        clear(document);
        return { cleared: true };
      }
      const el = targets.resolve(source);
      const doc = el.ownerDocument;
      const rect = el.getBoundingClientRect();
      const overlay = overlayFor(doc);
      const color = args.string(source, "color", "#7c5cff");
      if (!/^#[0-9a-f]{3,8}$|^[a-z]+$/i.test(color)) throw fail("invalid_args", "color must be a hex value or a color name");
      const label = args.string(source, "label", null);
      overlay.box.style.borderColor = color;
      overlay.tag.style.background = color;
      overlay.box.style.left = rect.left - 3 + "px";
      overlay.box.style.top = rect.top - 3 + "px";
      overlay.box.style.width = rect.width + 6 + "px";
      overlay.box.style.height = rect.height + 6 + "px";
      overlay.box.style.display = "block";
      overlay.tag.textContent = label || "";
      overlay.tag.style.display = label ? "block" : "none";
      if (args.flag(source, "cursor", true)) {
        overlay.cursor.style.left = rect.left + rect.width / 2 + "px";
        overlay.cursor.style.top = rect.top + rect.height / 2 + "px";
        overlay.cursor.style.display = "block";
      } else overlay.cursor.style.display = "none";
      const duration = Math.max(0, args.number(source, "duration_ms", 1500));
      clearTimeout(overlay.timer);
      if (duration > 0) overlay.timer = setTimeout(() => clear(doc), duration);
      return { ref: refs.refFor(el), rect: geometry.rectOf(el) };
    }
    return { show, clear };
  })();

  const serialize = (() => {
    function safe(value, depth, seen) {
      if (value === null || value === undefined) return null;
      const kind = typeof value;
      if (kind === "string") return value.length > 100000 ? text.sliceWhole(value, 100000) : value;
      if (kind === "number") return Number.isFinite(value) ? value : null;
      if (kind === "boolean") return value;
      if (kind === "bigint") return String(value);
      if (kind === "function" || kind === "symbol") return null;
      if (value.nodeType === ELEMENT_NODE && typeof value.getAttribute === "function") return { ref: refs.refFor(value), element: snapshot.describe(value) };
      if (value.nodeType) return { node: String(value.nodeName) };
      if (seen.indexOf(value) !== -1) return "[Circular]";
      if (depth > 20) return "[Deep]";
      seen.push(value);
      let out;
      if (Array.isArray(value) || (typeof value.length === "number" && typeof value.item === "function")) out = Array.from(value).slice(0, 10000).map((item) => safe(item, depth + 1, seen));
      else if (value instanceof Map) out = Array.from(value.entries()).slice(0, 10000).map((pair) => [safe(pair[0], depth + 1, seen), safe(pair[1], depth + 1, seen)]);
      else if (value instanceof Set) out = Array.from(value).slice(0, 10000).map((item) => safe(item, depth + 1, seen));
      else if (value instanceof Date) out = value.toISOString();
      else if (value instanceof Error) out = { name: value.name, message: value.message };
      else {
        out = {};
        for (const key of Object.keys(value).slice(0, 10000)) out[key] = safe(value[key], depth + 1, seen);
      }
      seen.pop();
      return out;
    }
    return { safe: (value) => safe(value, 0, []) };
  })();

  const inspect = (() => {
    const KEY_ATTRIBUTES = ["id", "name", "type", "href", "src", "alt", "title", "placeholder", "value", "for", "action", "method", "role", "aria-label", "aria-expanded", "aria-checked", "aria-selected", "aria-disabled", "aria-invalid", "autocomplete", "data-testid"];
    const CLEAN_KEEP = new Set(["id", "name", "type", "href", "src", "alt", "title", "placeholder", "for", "action", "method", "role", "value", "checked", "selected", "disabled", "required", "colspan", "rowspan"]);
    const CLEAN_DROP = new Set(["script", "style", "noscript", "template", "svg", "link", "meta"]);
    function maskedValue(el) {
      if (el.localName === "input" && (el.getAttribute("type") || "").toLowerCase() === "password") return el.value ? "***" : "";
      return el.value == null ? null : clip(String(el.value), 200);
    }
    async function describe(source) {
      const el = targets.resolve(source);
      const styles = new Map();
      const role = roles.roleOf(el);
      const attributes = {};
      for (const name of KEY_ATTRIBUTES) {
        if (!el.hasAttribute || !el.hasAttribute(name)) continue;
        attributes[name] = name === "value" ? maskedValue(el) : clip(String(el.getAttribute(name)), 200);
      }
      const visible = visibility.isVisible(el, styles);
      const verdict = await actionability.check(el, { visible: true, enabled: true, point: true, hit: true }, { position: null });
      return {
        ref: refs.refFor(el),
        line: snapshot.describe(el),
        tag: el.localName,
        role: role || null,
        name: names.accessibleName(el, role, styles),
        attributes,
        rect: geometry.rectOf(el),
        visible,
        in_viewport: visibility.inViewport(el, 0) === "inside",
        enabled: !states.isDisabled(el),
        editable: input.isTextField(el) || dom.isEditable(el),
        value: el.value == null ? null : maskedValue(el),
        states: states.statesOf(el, role || null, dom.deepActive(dom.docOf(el))),
        actionable: !!verdict.ok,
        reason: verdict.ok ? null : verdict.message,
      };
    }
    function searchText(source) {
      const query = args.string(source, "query", null);
      if (!query) throw fail("invalid_args", "search_text needs query");
      const limit = Math.max(1, args.number(source, "limit", 10));
      let pattern;
      if (args.flag(source, "regex", false)) {
        try {
          pattern = new RegExp(query, "gi");
        } catch (error) {
          throw fail("invalid_args", "bad regex " + query + ": " + error.message);
        }
      } else pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi");
      const root = targets.scope(source) || document.body || document.documentElement;
      const styles = new Map();
      const matches = [];
      let total = 0;
      const walker = document.createTreeWalker(root, 4);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const parent = node.parentElement;
        if (!parent || dom.own.has(parent) || ["script", "style", "noscript", "template"].includes(parent.localName)) continue;
        const data = String(node.data);
        pattern.lastIndex = 0;
        let found = pattern.exec(data);
        if (!found) continue;
        if (!visibility.isVisible(parent, styles)) continue;
        while (found) {
          total++;
          if (matches.length < limit) {
            const block = norm(parent.closest ? (parent.closest("p,li,td,th,dd,dt,h1,h2,h3,h4,h5,h6,label,button,a,div") || parent).textContent : data);
            const at = Math.max(0, block.toLowerCase().indexOf(found[0].toLowerCase()));
            const start = Math.max(0, at - 80);
            const context = (start > 0 ? "..." : "") + block.slice(start, at + found[0].length + 80) + (at + found[0].length + 80 < block.length ? "..." : "");
            let near = null;
            for (let current = parent; current && current !== document.body; current = current.parentElement) {
              if (snapshot.isInteractive(current, roles.roleOf(current), styles)) {
                near = current;
                break;
              }
            }
            if (!near) {
              const scopeEl = parent.closest ? parent.closest("li,tr,article,section,form,div") : null;
              if (scopeEl) dom.eachElement(scopeEl, (el) => {
                if (snapshot.isInteractive(el, roles.roleOf(el), styles) && visibility.isVisible(el, styles)) {
                  near = el;
                  return false;
                }
              });
            }
            matches.push({ match: found[0], context, ref: refs.refFor(parent), near: near ? snapshot.describe(near) : null });
          }
          if (!pattern.global) break;
          found = pattern.exec(data);
        }
      }
      return { matches, total };
    }
    function frames() {
      const out = [];
      let counter = 0;
      const visit = (doc, parent, depth) => {
        for (const frame of Array.from(doc.querySelectorAll("iframe,frame"))) {
          counter++;
          const id = "f" + counter;
          const inner = dom.frameDocument(frame);
          const rect = frame.getBoundingClientRect();
          let url = frame.getAttribute("src") || "about:blank";
          try {
            url = new URL(url, doc.baseURI).href;
          } catch (error) {
            url = String(url);
          }
          let origin = null;
          try {
            origin = inner ? inner.location.origin : new URL(url).origin;
          } catch (error) {
            origin = null;
          }
          out.push({ id, parent, url: inner ? String(inner.URL) : url, origin, name: frame.getAttribute("name") || frame.getAttribute("title") || null, width: Math.round(rect.width), height: Math.round(rect.height), reachable: !!inner, ref: refs.refFor(frame) });
          if (inner && depth < 5) visit(inner, id, depth + 1);
        }
      };
      visit(document, null, 0);
      return { main: { url: String(location.href), origin: String(location.origin) }, frames: out };
    }
    function cleanCopy(el) {
      const copy = el.cloneNode(true);
      const strip = (node) => {
        for (const child of Array.from(node.childNodes)) {
          if (child.nodeType === 8) {
            child.remove();
            continue;
          }
          if (child.nodeType !== ELEMENT_NODE) continue;
          if (CLEAN_DROP.has(child.localName)) {
            child.remove();
            continue;
          }
          for (const attribute of Array.from(child.attributes)) {
            if (!CLEAN_KEEP.has(attribute.name) && !attribute.name.startsWith("aria-")) child.removeAttribute(attribute.name);
          }
          if (child.localName === "input" && (child.getAttribute("type") || "").toLowerCase() === "password") child.removeAttribute("value");
          strip(child);
        }
      };
      if (copy.nodeType === ELEMENT_NODE && copy.localName === "input" && (copy.getAttribute("type") || "").toLowerCase() === "password") copy.removeAttribute("value");
      strip(copy);
      return copy;
    }
    function html(source) {
      const el = targets.scope(source) || document.documentElement;
      const maxChars = Math.max(100, args.number(source, "max_chars", 20000));
      const clean = args.flag(source, "clean", false);
      const markup = String((clean ? cleanCopy(el) : el).outerHTML || "");
      const tidy = clean ? markup.replace(/>\s+</g, "><").replace(/\s{2,}/g, " ") : markup;
      return { html: tidy.slice(0, maxChars), length: tidy.length, truncated: tidy.length > maxChars };
    }
    function pageInfo() {
      const scrolling = document.scrollingElement || document.documentElement;
      const active = dom.deepActive(document);
      return {
        url: String(location.href),
        title: norm(document.title),
        ready_state: document.readyState,
        scroll: { x: Math.round(host.scrollX || 0), y: Math.round(host.scrollY || 0), width: scrolling ? scrolling.scrollWidth : 0, height: scrolling ? scrolling.scrollHeight : 0 },
        viewport: { width: host.innerWidth || 0, height: host.innerHeight || 0, dpr: host.devicePixelRatio || 1 },
        frames: document.querySelectorAll("iframe,frame").length,
        focused: active && active !== document.body ? snapshot.describe(active) : null,
        visibility: document.visibilityState || null,
      };
    }
    function originOf(el) {
      try {
        return dom.docOf(el).location.origin;
      } catch (error) {
        return null;
      }
    }
    function origin(source) {
      const el = targets.resolve(source);
      return { ref: refs.refFor(el), origin: originOf(el), top: String(location.origin), secret: el.localName === "input" && (el.getAttribute("type") || "").toLowerCase() === "password" };
    }
    return { describe, searchText, frames, html, pageInfo, origin, originOf };
  })();

  const helpers = (() => {
    const REJECT = /\b(reject( all)?|decline( all)?|deny|refuse|disagree|only (necessary|essential|required)|(necessary|essential|required) only|use necessary|continue without accepting|ablehnen|refuser|rechazar)\b/i;
    const ACCEPT = /\b(accept( all)?|agree|allow( all)?|got it|i understand|ok(ay)?|consent|akzeptieren|accepter|aceptar)\b/i;
    const CLOSE = /^(x|×|✕|✖|close|dismiss|no,? thanks|not now|maybe later|skip|cancel)$/i;
    const COOKIE_SELECTORS = ["#onetrust-banner-sdk", "#onetrust-consent-sdk", "#CybotCookiebotDialog", ".cc-window", ".cookie-banner", "#cookie-banner", "#cookiebanner", ".fc-consent-root", "#truste-consent-track", "[id^=sp_message_container]", "#usercentrics-root", ".qc-cmp2-container", "[aria-label*=cookie i]", "[id*=cookie i]", "[class*=cookie i]", "[id*=consent i]", "[class*=consent i]", "[id*=gdpr i]", "[class*=gdpr i]"];
    const NEWSLETTER = /newsletter|subscribe|sign up for|join our|mailing list|get \d+% off/i;
    function clickables(scope, styles) {
      const out = [];
      dom.eachElement(scope, (el) => {
        const role = roles.roleOf(el);
        if ((role === "button" || role === "link" || el.localName === "button" || (el.localName === "input" && /^(button|submit)$/i.test(el.type || ""))) && visibility.isVisible(el, styles)) out.push(el);
      });
      return out;
    }
    function labelOf(el, styles) {
      return norm(names.accessibleName(el, roles.roleOf(el), styles) || el.textContent || el.value || "");
    }
    function press(el) {
      const point = actionability.actionPoint(el, null);
      input.click(el, point.x, point.y, { button: 0, count: 1, mods: {} });
    }
    function covering(el, styles) {
      const view = dom.viewOf(el);
      const rect = el.getBoundingClientRect();
      const style = dom.style(el, styles);
      const area = rect.width * rect.height;
      const screen = (view.innerWidth || 1) * (view.innerHeight || 1);
      return (style.position === "fixed" || style.position === "sticky" || style.position === "absolute") && area > screen * 0.05;
    }
    function cookieBanners(styles) {
      const seen = new Set();
      const out = [];
      for (const selector of COOKIE_SELECTORS) {
        let found = [];
        try {
          found = Array.from(document.querySelectorAll(selector));
        } catch (error) {
          found = [];
        }
        for (const el of found) {
          if (seen.has(el) || !visibility.isVisible(el, styles)) continue;
          if (out.some((other) => other.contains(el) || el.contains(other))) continue;
          if (!/cookie|consent|privacy|gdpr|tracking/i.test(el.textContent || "")) continue;
          if (!clickables(el, styles).length) continue;
          seen.add(el);
          out.push(el);
        }
      }
      return out;
    }
    function modals(styles) {
      const out = [];
      dom.eachElement(document.documentElement, (el) => {
        if (dom.own.has(el)) return;
        const role = roles.roleOf(el);
        const modal = role === "dialog" || role === "alertdialog" || el.getAttribute("aria-modal") === "true" || (el.localName === "dialog" && el.hasAttribute("open"));
        if (!modal || !visibility.isVisible(el, styles)) return;
        if (out.some((other) => other.contains(el))) return;
        out.push(el);
      });
      return out;
    }
    function closeButton(container, styles) {
      const buttons = clickables(container, styles);
      return buttons.find((el) => CLOSE.test(labelOf(el, styles)) || /close|dismiss/i.test(el.getAttribute("aria-label") || "") || /close|dismiss/i.test(String(el.className || ""))) || null;
    }
    function blocker(styles, tried) {
      const view = document.defaultView || host;
      let found = null;
      for (let node = input.hitAt(document, (view.innerWidth || 0) / 2, (view.innerHeight || 0) / 2); node; node = dom.flatParent(node)) {
        if (node.nodeType === ELEMENT_NODE && node.localName !== "body" && node.localName !== "html" && covering(node, styles)) found = node;
      }
      return found && !tried.has(found) && !found.querySelector("main") ? found : null;
    }
    async function overlays(source) {
      const kinds = args.list(source, "kinds") || ["all"];
      const consent = args.string(source, "consent", "reject");
      const want = (kind) => kinds.includes("all") || kinds.includes(kind);
      const closed = [];
      const tried = new Set();
      const waiting = () => {
        const styles = new Map();
        const open = (want("cookies") ? cookieBanners(styles) : []).concat(want("modals") || want("newsletter") ? modals(styles) : []);
        return open.some((el) => !tried.has(el));
      };
      for (let round = 0; round < 4; round++) {
        const before = closed.length;
        await sweep(want, consent, closed, tried);
        if (closed.length === before) break;
        for (let look = 0; look < 12 && !waiting(); look++) await clock.sleep(50);
      }
      const left = new Map();
      const remaining = (want("cookies") ? cookieBanners(left).length : 0) + (want("modals") ? modals(left).filter((el) => covering(el, left)).length : 0);
      return { closed, remaining };
    }
    async function sweep(want, consent, closed, tried) {
      const styles = new Map();
      if (want("cookies")) {
        for (const banner of cookieBanners(styles)) {
          if (tried.has(banner)) continue;
          tried.add(banner);
          const buttons = clickables(banner, styles);
          const preferred = consent === "accept" ? ACCEPT : REJECT;
          let button = buttons.find((el) => preferred.test(labelOf(el, styles)));
          let action = consent === "accept" ? "accepted" : "rejected";
          if (!button) {
            button = closeButton(banner, styles);
            action = "closed";
          }
          if (!button) {
            closed.push({ kind: "cookies", ref: refs.refFor(banner), action: "not_closed", reason: "no " + (consent === "accept" ? "accept" : "reject") + " or close button" });
            continue;
          }
          press(button);
          closed.push({ kind: "cookies", ref: refs.refFor(banner), action, button: labelOf(button, styles) });
        }
      }
      if (want("modals") || want("newsletter")) {
        await clock.frame();
        const fresh = new Map();
        for (const modal of modals(fresh)) {
          const newsletter = NEWSLETTER.test(modal.textContent || "");
          const kind = newsletter ? "newsletter" : "modals";
          if (!want(kind)) continue;
          if (tried.has(modal)) continue;
          tried.add(modal);
          const button = closeButton(modal, fresh);
          if (button) {
            press(button);
            closed.push({ kind, ref: refs.refFor(modal), action: "closed", button: labelOf(button, fresh) });
            continue;
          }
          const target = dom.deepActive(document) || document.body;
          input.press(target, "Escape");
          await clock.frame();
          closed.push({ kind, ref: refs.refFor(modal), action: modal.isConnected && visibility.isVisible(modal, new Map()) ? "not_closed" : "closed", button: "Escape" });
        }
      }
      const cover = want("modals") && !closed.length ? blocker(new Map(), tried) : null;
      const button = cover ? closeButton(cover, new Map()) || clickables(cover, new Map()).find((el) => REJECT.test(labelOf(el, new Map()))) : null;
      if (button) {
        tried.add(cover);
        press(button);
        closed.push({ kind: "modals", ref: refs.refFor(cover), action: "closed", button: labelOf(button, new Map()) });
      }
      await clock.frame();
    }
    function annotate(source) {
      const layerId = "__orbweave_marks";
      const old = document.getElementById(layerId);
      if (old) old.remove();
      if (args.flag(source, "clear", false)) return { count: 0, cleared: true };
      const root = document.body || document.documentElement;
      const styles = new Map();
      const layer = document.createElement("div");
      layer.id = layerId;
      layer.setAttribute("style", "position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none;");
      dom.own.add(layer);
      let count = 0;
      dom.eachElement(root, (el) => {
        if (count >= 300) return false;
        const role = roles.roleOf(el);
        if (!snapshot.isInteractive(el, role, styles) || !visibility.isVisible(el, styles) || visibility.inViewport(el, 0) !== "inside") return;
        const rect = el.getBoundingClientRect();
        const badge = document.createElement("div");
        badge.textContent = refs.refFor(el, { role, name: names.accessibleName(el, role, styles) });
        badge.setAttribute("style", "position:fixed;left:" + Math.max(0, rect.left - 2) + "px;top:" + Math.max(0, rect.top - 2) + "px;font:700 11px/14px -apple-system,system-ui,sans-serif;color:#fff;background:#d6336c;border-radius:3px;padding:0 3px;box-shadow:0 0 0 1px #fff;");
        const box = document.createElement("div");
        box.setAttribute("style", "position:fixed;left:" + rect.left + "px;top:" + rect.top + "px;width:" + rect.width + "px;height:" + rect.height + "px;outline:2px solid #d6336c;outline-offset:-1px;");
        dom.own.add(badge);
        dom.own.add(box);
        layer.appendChild(box);
        layer.appendChild(badge);
        count++;
      });
      (document.documentElement || root).appendChild(layer);
      return { count, cleared: false };
    }
    async function paste(source) {
      const el = targets.given(source) ? (await actionability.wait(source, { visible: true, enabled: true })).el : dom.deepActive(document) || document.body;
      if (typeof el.focus === "function") el.focus({ preventScroll: true });
      const plain = args.string(source, "text", null);
      const rich = args.string(source, "html", null);
      const files = args.list(source, "files") || [];
      const view = dom.viewOf(el);
      let data = null;
      try {
        data = new view.DataTransfer();
        if (plain != null) data.setData("text/plain", plain);
        if (rich != null) data.setData("text/html", rich);
        for (const file of files) {
          const bytes = Uint8Array.from(atob(String(file.base64 || "")), (c) => c.charCodeAt(0));
          data.items.add(new view.File([bytes], String(file.name || "file"), { type: String(file.mime || "application/octet-stream") }));
        }
      } catch (error) {
        data = null;
      }
      let handled = false;
      try {
        const event = new view.ClipboardEvent("paste", { bubbles: true, cancelable: true, composed: true, clipboardData: data });
        handled = !el.dispatchEvent(event);
      } catch (error) {
        handled = false;
      }
      if (!handled && plain != null) {
        if (input.isTextField(el)) {
          const start = el.selectionStart == null ? String(el.value).length : el.selectionStart;
          const end = el.selectionEnd == null ? start : el.selectionEnd;
          const next = String(el.value).slice(0, start) + plain + String(el.value).slice(end);
          input.setNative(el, "value", next);
          attempt(() => el.setSelectionRange(start + plain.length, start + plain.length));
          el.dispatchEvent(input.inputEvent(el, "input", "insertFromPaste", plain));
          el.dispatchEvent(input.plainEvent(el, "change"));
        } else if (dom.isEditable(el)) {
          attempt(() => el.ownerDocument.execCommand("insertText", false, plain));
        }
      }
      return { ref: refs.refFor(el), handled_by_page: handled, value: el.value == null ? clip(norm(el.textContent), 200) : el.localName === "input" && el.type === "password" ? "***" : String(el.value) };
    }
    function captchaPresent(styles) {
      const frames = Array.from(document.querySelectorAll("iframe")).filter((frame) => /recaptcha|hcaptcha|turnstile|challenges\.cloudflare|arkoselabs|funcaptcha|captcha/i.test(frame.getAttribute("src") || "") && visibility.isVisible(frame, styles));
      if (frames.length) return true;
      return Array.from(document.querySelectorAll(".g-recaptcha,.h-captcha,.cf-turnstile,[data-sitekey],#captcha,[id*=captcha i],[class*=captcha i]")).some((el) => visibility.isVisible(el, styles));
    }
    function authProbe() {
      const styles = new Map();
      const fields = [];
      dom.eachElement(document.documentElement, (el) => {
        if (el.localName !== "input" || !visibility.isVisible(el, styles) || states.isDisabled(el)) return;
        fields.push(el);
      });
      const type = (el) => (el.getAttribute("type") || "text").toLowerCase();
      const auto = (el) => (el.getAttribute("autocomplete") || "").toLowerCase();
      const hint = (el) => [el.getAttribute("name"), el.getAttribute("id"), el.getAttribute("placeholder"), el.getAttribute("aria-label"), names.accessibleName(el, roles.roleOf(el), styles)].join(" ").toLowerCase();
      const password = fields.find((el) => type(el) === "password" && !/new-password/.test(auto(el))) || fields.find((el) => type(el) === "password") || null;
      const username = fields.find((el) => /username|email/.test(auto(el))) || fields.find((el) => type(el) === "email") || fields.find((el) => ["text", "email", "tel"].includes(type(el)) && /user|email|login|account|phone|identifier/.test(hint(el))) || null;
      const otpSingle = fields.find((el) => /one-time-code/.test(auto(el)) || (["text", "tel", "number"].includes(type(el)) && /otp|one.?time|2fa|two.?factor|totp|verification|security code|auth.?code|\bcode\b/.test(hint(el))));
      const boxes = fields.filter((el) => ["text", "tel", "number"].includes(type(el)) && el.maxLength === 1);
      const otp = boxes.length >= 4 ? boxes : otpSingle ? [otpSingle] : [];
      let error = null;
      dom.eachElement(document.body || document.documentElement, (el) => {
        if (error) return false;
        const role = roles.roleOf(el);
        if (!(role === "alert" || /error|invalid|alert|danger/i.test(String(el.className || "") + " " + (el.id || "")))) return;
        if (!visibility.isVisible(el, styles)) return;
        const value = norm(el.textContent);
        if (value && /incorrect|invalid|wrong|failed|doesn.?t match|not match|try again|unable to sign|not recognized/i.test(value)) error = clip(value, 200);
      });
      const exits = clickables(document.body || document.documentElement, styles).filter((el) => /^(log ?out|sign ?out|log off)$/i.test(labelOf(el, styles)));
      const accountMenu = Array.from(document.querySelectorAll("[aria-label*=account i],[aria-label*=profile i],[data-testid*=avatar i],[class*=avatar i]")).some((el) => visibility.isVisible(el, styles));
      const scope = password ? password.form || document.body : username ? username.form || document.body : otp.length ? otp[0].form || document.body : null;
      let next = null;
      if (scope) {
        const buttons = clickables(scope, styles).filter((el) => !states.isDisabled(el));
        next = buttons.find((el) => (el.type || "").toLowerCase() === "submit") || buttons.find((el) => /sign ?in|log ?in|continue|next|submit|verify/i.test(labelOf(el, styles))) || null;
      }
      return {
        url: String(location.href),
        origin: String(location.origin),
        document: api.document,
        password: password ? refs.refFor(password) : null,
        username: username ? refs.refFor(username) : null,
        username_value: username && username.value ? String(username.value) : null,
        otp: otp.map((el) => refs.refFor(el)),
        captcha: captchaPresent(styles),
        error,
        signed_in: !password && !otp.length && (exits.length > 0 || accountMenu),
        logout: exits.length ? refs.refFor(exits[0]) : null,
        next: next ? refs.refFor(next) : null,
      };
    }
    async function submit(source) {
      const el = targets.resolve(source);
      const form = el.localName === "form" ? el : el.form || (el.closest ? el.closest("form") : null);
      const invalid = [];
      if (form) {
        for (const field of Array.from(form.elements || [])) {
          if (field.willValidate && !field.checkValidity()) invalid.push({ ref: refs.refFor(field), label: names.accessibleName(field, roles.roleOf(field)) || field.name || null, message: field.validationMessage || "invalid" });
        }
      }
      if (invalid.length && !(el.localName !== "form" && el.formNoValidate)) return { submitted: false, form: form ? refs.refFor(form) : null, invalid };
      if (el.localName === "form") {
        const button = Array.from(el.querySelectorAll("button,input[type=submit],input[type=image]")).find((candidate) => (candidate.getAttribute("type") || "submit").toLowerCase() === "submit") || null;
        if (typeof el.requestSubmit === "function") el.requestSubmit(button || undefined);
        else el.submit();
        return { submitted: true, form: refs.refFor(el), invalid: [] };
      }
      const found = await actionability.wait(source, { visible: true, enabled: true, stable: true, point: true, hit: true });
      input.click(found.target, found.point.x, found.point.y, { button: 0, count: 1, mods: {} });
      return { submitted: true, form: form ? refs.refFor(form) : null, button: refs.refFor(el), invalid: [] };
    }
    function formErrors(source) {
      const root = targets.scope(source) || document.body || document.documentElement;
      const styles = new Map();
      const out = [];
      dom.eachElement(root, (el) => {
        if (!extraction.isField(el)) return;
        let message = null;
        let invalid = el.getAttribute("aria-invalid") === "true";
        try {
          if (el.validity && !el.validity.valid && (el.value || el.matches(":user-invalid") || el.dataset.orbweaveTouched)) {
            invalid = true;
            message = el.validationMessage || null;
          }
        } catch (error) {
          message = null;
        }
        const described = (el.getAttribute("aria-describedby") || el.getAttribute("aria-errormessage") || "").split(/\s+/).filter(Boolean).map((id) => document.getElementById(id)).filter((node) => node && visibility.isVisible(node, styles)).map((node) => norm(node.textContent)).filter(Boolean);
        if (described.length && (invalid || el.getAttribute("aria-errormessage"))) message = described.join(" ");
        if (!invalid) return;
        out.push({ ref: refs.refFor(el), label: names.accessibleName(el, roles.roleOf(el), styles) || el.getAttribute("name") || null, message: message || "invalid" });
      });
      const alerts = [];
      dom.eachElement(root, (el) => {
        if (roles.roleOf(el) !== "alert" || !visibility.isVisible(el, styles)) return;
        const value = norm(el.textContent);
        if (value) alerts.push(clip(value, 200));
      });
      return { errors: out, alerts };
    }
    function lists(source) {
      const root = targets.scope(source) || document.body || document.documentElement;
      const limit = Math.max(1, args.number(source, "limit", 20));
      const styles = new Map();
      const groups = [];
      dom.eachElement(root, (el) => {
        const kids = Array.from(el.children || []).filter((child) => !SKIP_TAGS.has(child.localName) && visibility.isVisible(child, styles));
        if (kids.length < 3) return;
        const signature = (child) => child.localName + "." + String(child.className || "").split(/\s+/).filter(Boolean).sort().slice(0, 2).join(".");
        const counts = new Map();
        for (const child of kids) counts.set(signature(child), (counts.get(signature(child)) || 0) + 1);
        let best = null;
        for (const [key, count] of counts) if (!best || count > best[1]) best = [key, count];
        if (!best || best[1] < 3) return;
        const items = kids.filter((child) => signature(child) === best[0] && norm(child.textContent).length > 2);
        if (items.length < 3) return;
        const textSize = items.reduce((sum, item) => sum + Math.min(400, norm(item.textContent).length), 0);
        groups.push({ el, items, score: items.length * Math.min(200, textSize / items.length) });
      });
      groups.sort((a, b) => b.score - a.score);
      const picked = [];
      for (const group of groups) {
        if (picked.some((other) => other.el.contains(group.el) || group.el.contains(other.el))) continue;
        picked.push(group);
        if (picked.length >= 3) break;
      }
      return {
        lists: picked.map((group) => ({
          ref: refs.refFor(group.el),
          count: group.items.length,
          items: group.items.slice(0, limit).map((item) => {
            const heading = item.querySelector("h1,h2,h3,h4,h5,h6,[role=heading]");
            const link = item.querySelector("a[href]");
            const image = item.querySelector("img[src]");
            const record = { title: clip(norm((heading || link || item).textContent), 160) };
            if (link) record.link = link.href;
            if (image) record.image = image.src;
            const body = clip(norm(item.textContent), 240);
            if (body !== record.title) record.text = body;
            return record;
          }),
        })),
      };
    }
    const SKIP_TAGS = new Set(["script", "style", "template", "noscript", "link", "meta"]);
    function perf() {
      const perfApi = host.performance;
      if (!perfApi || typeof perfApi.getEntriesByType !== "function") return { supported: false };
      const nav = perfApi.getEntriesByType("navigation")[0] || null;
      const paints = {};
      for (const entry of perfApi.getEntriesByType("paint")) paints[entry.name] = Math.round(entry.startTime);
      const resources = perfApi.getEntriesByType("resource");
      let bytes = 0;
      for (const entry of resources) bytes += entry.transferSize || 0;
      const lcpEntries = typeof perfApi.getEntriesByType === "function" ? perfApi.getEntriesByType("largest-contentful-paint") : [];
      const shifts = perfApi.getEntriesByType("layout-shift");
      const unsupported = [];
      const lcp = lcpEntries.length ? Math.round(lcpEntries[lcpEntries.length - 1].startTime) : null;
      if (lcp == null) unsupported.push("lcp");
      const cls = shifts.length ? shifts.reduce((sum, entry) => sum + (entry.hadRecentInput ? 0 : entry.value || 0), 0) : null;
      if (cls == null) unsupported.push("cls");
      unsupported.push("inp", "long_tasks");
      const memory = perfApi.memory ? { used: perfApi.memory.usedJSHeapSize, total: perfApi.memory.totalJSHeapSize } : null;
      if (!memory) unsupported.push("js_heap");
      return {
        supported: true,
        navigation: nav ? { type: nav.type, ttfb: Math.round(nav.responseStart), dom_content_loaded: Math.round(nav.domContentLoadedEventEnd), load: Math.round(nav.loadEventEnd), duration: Math.round(nav.duration), status: nav.responseStatus || null, transfer_size: nav.transferSize || 0 } : null,
        paint: { first_paint: paints["first-paint"] == null ? null : paints["first-paint"], first_contentful_paint: paints["first-contentful-paint"] == null ? null : paints["first-contentful-paint"] },
        lcp,
        cls,
        js_heap: memory,
        resources: { count: resources.length, transfer_bytes: bytes },
        dom_nodes: document.getElementsByTagName("*").length,
        unsupported,
      };
    }
    function parseColor(value) {
      const match = /rgba?\(([^)]+)\)/.exec(String(value || ""));
      if (!match) return null;
      const parts = match[1].split(/[\s,/]+/).filter(Boolean).map(Number);
      return { r: parts[0], g: parts[1], b: parts[2], a: parts.length > 3 ? parts[3] : 1 };
    }
    function luminance(color) {
      const channel = (value) => {
        const c = value / 255;
        return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
      };
      return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
    }
    function background(el, styles) {
      for (let node = el; node && node.nodeType === ELEMENT_NODE; node = node.parentElement) {
        const style = dom.style(node, styles);
        if (style.backgroundImage && style.backgroundImage !== "none") return null;
        const color = parseColor(style.backgroundColor);
        if (color && color.a > 0.95) return color;
      }
      return { r: 255, g: 255, b: 255, a: 1 };
    }
    function a11y(source) {
      const root = targets.scope(source) || document.documentElement;
      const only = args.list(source, "rules");
      const styles = new Map();
      const found = new Map();
      const RULES = {
        "image-alt": "serious", "button-name": "critical", "link-name": "serious", "label": "critical", "html-lang": "serious", "document-title": "serious",
        "duplicate-id": "minor", "heading-order": "moderate", "color-contrast": "serious", "aria-hidden-focus": "serious", "tabindex": "serious", "frame-title": "serious",
      };
      const report = (rule, el) => {
        if (only && !only.includes(rule)) return;
        if (!found.has(rule)) found.set(rule, []);
        found.get(rule).push(el);
      };
      if (!document.documentElement.getAttribute("lang")) report("html-lang", document.documentElement);
      if (!norm(document.title)) report("document-title", document.documentElement);
      const ids = new Map();
      let lastLevel = 0;
      dom.eachElement(root, (el) => {
        if (dom.own.has(el)) return;
        const tag = el.localName;
        if (el.id) {
          if (ids.has(el.id)) report("duplicate-id", el);
          else ids.set(el.id, el);
        }
        const visible = visibility.isVisible(el, styles);
        const role = roles.roleOf(el);
        if (tag === "img" && !el.hasAttribute("alt") && role !== "presentation" && role !== "none" && visible) report("image-alt", el);
        if ((tag === "iframe" || tag === "frame") && !norm(el.getAttribute("title")) && visible) report("frame-title", el);
        if (role === "button" && visible && !names.accessibleName(el, role, styles)) report("button-name", el);
        if (role === "link" && visible && !names.accessibleName(el, role, styles)) report("link-name", el);
        if (extraction.isField(el) && visible && !(el.localName === "input" && /^(hidden|submit|button|reset|image)$/i.test(el.type || "")) && !names.accessibleName(el, role, styles)) report("label", el);
        if (role === "heading" && visible) {
          const level = roles.level(el);
          if (lastLevel && level > lastLevel + 1) report("heading-order", el);
          lastLevel = level;
        }
        const tabindex = Number(el.getAttribute("tabindex"));
        if (Number.isFinite(tabindex) && tabindex > 0) report("tabindex", el);
        if (el.getAttribute("aria-hidden") === "true") {
          dom.eachElement(el, (inner) => {
            if (roles.isFocusable(inner) && !states.isDisabled(inner)) {
              report("aria-hidden-focus", inner);
              return false;
            }
          });
        }
        if (visible && (!only || only.includes("color-contrast"))) {
          const own = Array.from(el.childNodes || []).some((child) => child.nodeType === TEXT_NODE && norm(child.data));
          if (own) {
            const style = dom.style(el, styles);
            const fore = parseColor(style.color);
            const back = background(el, styles);
            if (fore && back && fore.a > 0.5) {
              const a = luminance(fore);
              const b = luminance(back);
              const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
              const size = parseFloat(style.fontSize) || 16;
              const bold = Number(style.fontWeight) >= 700;
              const large = size >= 24 || (bold && size >= 18.66);
              if (ratio < (large ? 3 : 4.5)) report("color-contrast", el);
            }
          }
        }
      });
      const violations = [];
      for (const [rule, elements] of found) {
        violations.push({ rule, impact: RULES[rule] || "moderate", count: elements.length, refs: elements.slice(0, 3).map((el) => refs.refFor(el)) });
      }
      const order = { critical: 0, serious: 1, moderate: 2, minor: 3 };
      violations.sort((a, b) => order[a.impact] - order[b.impact] || b.count - a.count);
      return { violations, rules: Object.keys(RULES).length };
    }
    async function scrollUntil(source) {
      const until = args.string(source, "until", "end");
      const max = Math.max(1, args.number(source, "max", 10));
      const scroller = targets.given(source) ? targets.resolve(source) : document.scrollingElement || document.documentElement;
      const page = scroller === document.scrollingElement || scroller === document.documentElement || scroller === document.body;
      const countItems = () => (page ? document.body || document.documentElement : scroller).getElementsByTagName("*").length;
      const startItems = countItems();
      let steps = 0;
      let stalled = 0;
      let found = null;
      while (steps < max) {
        if (until !== "end") {
          try {
            const el = targets.locate(targets.parse(until), {});
            if (el && visibility.isVisible(el, new Map())) {
              actionability.scrollIntoView(el);
              found = el;
              break;
            }
          } catch (error) {
            found = null;
          }
        }
        const before = scroller.scrollHeight;
        const top = page ? host.scrollY : scroller.scrollTop;
        if (page) host.scrollTo(0, (document.scrollingElement || document.documentElement).scrollHeight);
        else scroller.scrollTop = scroller.scrollHeight;
        steps++;
        await clock.sleep(250);
        const started = clock.now();
        while (clock.now() - started < 1500 && (telemetry.inflight() > 0 || telemetry.quietFor() < 200)) await clock.sleep(50);
        const moved = (page ? host.scrollY : scroller.scrollTop) !== top;
        if (scroller.scrollHeight === before && !moved) {
          stalled++;
          if (stalled >= 2 && until === "end") break;
        } else stalled = 0;
      }
      return {
        steps,
        reached: until === "end" ? stalled >= 2 || steps < max : !!found,
        target: found ? refs.refFor(found) : null,
        items_loaded: Math.max(0, countItems() - startItems),
        y: Math.round(page ? host.scrollY : scroller.scrollTop),
        height: scroller.scrollHeight,
      };
    }
    return { overlays, annotate, paste, authProbe, submit, formErrors, lists, perf, a11y, scrollUntil };
  })();

  const operations = (() => {
    const SUGGEST_PATIENCE = 1500;
    const PAINT_PATIENCE = 1500;
    const POINTER = { visible: true, enabled: true, stable: true, point: true, hit: true };
    function mouseOptions(source) {
      const button = args.string(source, "button", "left");
      if (!(button in input.BUTTONS)) throw fail("invalid_args", "button must be left, middle or right");
      return { button: input.BUTTONS[button], mods: input.modifiers(args.list(source, "modifiers") || []) };
    }
    async function painted() {
      const shown = () => typeof host.performance.getEntriesByType !== "function" || performance.getEntriesByType("paint").some((entry) => entry.name === "first-contentful-paint");
      while (host.performance && clock.now() < PAINT_PATIENCE && !shown()) await clock.frame();
    }
    function nativeReply(found) {
      return Object.assign({ ref: refs.refFor(found.el), point: geometry.pointOf(found.target, found.point), rect: geometry.rectOf(found.target) }, geometry.viewportInfo(dom.docOf(found.el)));
    }
    async function pointer(source, count) {
      const options = mouseOptions(source);
      const native = args.flag(source, "native", false);
      if (native) await painted();
      const found = await actionability.wait(source, POINTER);
      if (native) return nativeReply(found);
      input.click(found.target, found.point.x, found.point.y, { button: options.button, count, mods: options.mods });
      return { ref: refs.refFor(found.el), point: geometry.pointOf(found.target, found.point) };
    }
    async function hover(source) {
      const options = mouseOptions(source);
      const found = await actionability.wait(source, { visible: true, stable: true, point: true, hit: true });
      if (args.flag(source, "native", false)) return nativeReply(found);
      input.hoverTo(found.target, found.point.x, found.point.y, options.mods);
      return { ref: refs.refFor(found.el), point: geometry.pointOf(found.target, found.point) };
    }
    async function focus(source) {
      const found = await actionability.wait(source, { visible: false, enabled: true });
      if (typeof found.el.focus !== "function") throw fail("invalid_args", "element cannot take focus");
      found.el.focus({ preventScroll: false });
      const active = dom.deepActive(found.el.ownerDocument);
      return { ref: refs.refFor(found.el), focused: active === found.el };
    }
    function reportValue(el) {
      if (dom.isEditable(el) && !input.isTextField(el)) return clip(String(el.innerText == null ? el.textContent : el.innerText).trim(), 200);
      const type = (el.getAttribute("type") || "").toLowerCase();
      if (type === "password") return el.value ? "***" : "";
      return String(el.value == null ? "" : el.value);
    }
    async function fill(source) {
      const value = args.string(source, "value", null);
      if (value == null) throw fail("invalid_args", "fill needs value");
      const found = await actionability.wait(source, { visible: true, enabled: true, editable: true });
      const expected = args.object(source.expect, "expect");
      if (expected.top != null && (expected.top !== String(location.origin) || expected.origin !== inspect.originOf(found.el))) {
        throw fail("detached", "the page moved to another site");
      }
      if (args.flag(source, "private", false)) attempt(() => found.el.style.setProperty("-webkit-text-security", "disc", "important"));
      await typeAhead(found.el, () => input.fill(found.el, value));
      return { ref: refs.refFor(found.el), value: reportValue(found.el) };
    }
    function suggests(el) {
      return input.isTextField(el) && roles.roleOf(el) === "combobox" && !el.hasAttribute("list") && !states.isReadOnly(el);
    }
    function optionsOf(owner, styles) {
      const controls = owner.getAttribute("aria-controls") || owner.getAttribute("aria-owns");
      const scope = (controls && owner.ownerDocument.getElementById(controls.split(/\s+/)[0])) || owner.ownerDocument.documentElement;
      const options = [];
      dom.eachElement(scope, (el) => {
        if (roles.roleOf(el) === "option" && el.localName !== "option" && visibility.isVisible(el, styles)) options.push(el);
      });
      return options;
    }
    async function typeAhead(el, change) {
      const listing = () => optionsOf(el, new Map()).map((option) => norm(option.textContent)).join("\n");
      const before = suggests(el) ? listing() : null;
      await change();
      if (before == null || !el.value) return;
      const started = clock.now();
      for (let now = listing(); (!now || now === before) && clock.now() - started < SUGGEST_PATIENCE; now = listing()) await clock.sleep(50);
    }
    async function clear(source) {
      const found = await actionability.wait(source, { visible: true, enabled: true, editable: true });
      input.fill(found.el, "");
      return { ref: refs.refFor(found.el), value: reportValue(found.el) };
    }
    async function type(source) {
      const value = args.string(source, "text", null);
      if (value == null) throw fail("invalid_args", "type needs text");
      const delay = Math.max(0, args.number(source, "delay_ms", 0));
      let el;
      if (targets.given(source)) {
        el = (await actionability.wait(source, { visible: true, enabled: true, editable: true })).el;
        if (dom.deepActive(el.ownerDocument) !== el && typeof el.focus === "function") el.focus({ preventScroll: true });
        if (input.isTextField(el)) attempt(() => el.setSelectionRange(String(el.value).length, String(el.value).length));
        else input.caretToEnd(el);
      } else el = dom.deepActive(document) || document.body;
      await typeAhead(el, async () => {
        for (const ch of Array.from(value)) {
          input.typeChar(el, ch);
          if (delay) await clock.sleep(delay);
        }
      });
      return { ref: refs.refFor(el), value: reportValue(el) };
    }
    async function press(source) {
      const key = args.string(source, "key", null);
      if (!key) throw fail("invalid_args", "press needs key");
      const sequence = key.split(" ").filter(Boolean);
      if (!sequence.length) throw fail("invalid_args", "press needs a key name such as Enter, Space or Control+A");
      let el;
      if (targets.given(source)) {
        el = (await actionability.wait(source, { visible: false, enabled: true })).el;
        if (dom.deepActive(el.ownerDocument) !== el && typeof el.focus === "function") el.focus({ preventScroll: true });
      }
      for (const combo of sequence) {
        const target = el && dom.deepActive(el.ownerDocument) === el ? el : dom.deepActive(document) || document.body;
        input.press(target, combo);
        el = null;
      }
      const active = dom.deepActive(document);
      return { focused: active && active !== document.body ? refs.refFor(active) : null };
    }
    function optionMatches(option, wanted) {
      const label = names.optionLabel(option);
      return wanted.some((item) => item === option.value || item === label) || wanted.some((item) => item.toLowerCase() === label.toLowerCase() || item.toLowerCase() === String(option.value).toLowerCase());
    }
    async function select(source) {
      const indices = args.list(source, "indices");
      const raw = source.values != null ? args.list(source, "values") : source.value != null ? [args.string(source, "value", "")] : indices ? indices.map(String) : null;
      if (!raw || !raw.length) throw fail("invalid_args", "select needs values, value or indices");
      const wanted = raw.map((item) => {
        if (typeof item !== "string") throw fail("invalid_args", "values must be strings");
        return item;
      });
      const found = await actionability.wait(source, { visible: true, enabled: true });
      const el = found.el;
      if (el.localName === "select") {
        const options = Array.from(el.options || []);
        const chosen = [];
        for (const [position, option] of options.entries()) {
          const hit = indices ? indices.some((index) => Number(index) === position) : optionMatches(option, wanted);
          const on = hit && !option.disabled && (el.multiple || !chosen.length);
          if (el.multiple || on) option.selected = on;
          if (on) chosen.push(option);
        }
        if (!chosen.length) throw fail("no_option", "no option matches " + wanted.join(", ") + "; options are: " + options.slice(0, 20).map(names.optionLabel).join(" | "));
        if (!el.multiple) input.setNative(el, "value", chosen[0].value);
        el.dispatchEvent(input.plainEvent(el, "input"));
        el.dispatchEvent(input.plainEvent(el, "change"));
        return { ref: refs.refFor(el), values: chosen.map((option) => option.value), labels: chosen.map(names.optionLabel) };
      }
      const role = roles.roleOf(el);
      if (role !== "combobox" && role !== "listbox" && role !== "button") throw fail("invalid_args", "select needs a <select>, combobox or listbox");
      if (role !== "listbox") {
        const opened = await actionability.wait(Object.assign({}, source), POINTER);
        input.click(opened.target, opened.point.x, opened.point.y, { button: 0, count: 1, mods: {} });
      }
      const picked = [];
      for (const item of wanted) {
        const timeout = args.number(source, "timeout_ms", ACTION_TIMEOUT);
        const option = suggests(el) ? await suggested(el, item, timeout) : await findOption(el, item, timeout);
        const optionRef = refs.refFor(option);
        const reached = await actionability.wait({ ref: optionRef, timeout_ms: args.number(source, "timeout_ms", ACTION_TIMEOUT) }, POINTER);
        input.click(reached.target, reached.point.x, reached.point.y, { button: 0, count: 1, mods: {} });
        picked.push(names.accessibleName(option, "option"));
      }
      return { ref: refs.refFor(el), values: picked, labels: picked };
    }
    async function suggested(el, wanted, timeout) {
      try {
        return await findOption(el, wanted, 200);
      } catch (error) {
        if (error.code === "paused_by_user") throw error;
        input.fill(el, wanted);
        return findOption(el, wanted, timeout);
      }
    }
    async function findOption(owner, wanted, timeout) {
      const started = clock.now();
      const test = text.matcher(wanted, true);
      const loose = text.matcher(wanted, false);
      for (;;) {
        const styles = new Map();
        const options = optionsOf(owner, styles);
        const exact = options.find((el) => test(names.accessibleName(el, "option", styles)));
        const partial = exact || options.find((el) => loose(names.accessibleName(el, "option", styles)));
        if (partial) return partial;
        if (clock.now() - started >= timeout) {
          const listed = options.slice(0, 20).map((el) => names.accessibleName(el, "option", styles));
          throw fail("no_option", "no option matches " + wanted + (listed.length ? "; options are: " + listed.join(" | ") : "; no visible options"));
        }
        await clock.sleep(50);
      }
    }
    function isChecked(el) {
      return states.checkedState(el, roles.roleOf(el)) === "checked";
    }
    async function setChecked(source, want) {
      if (args.flag(source, "native", false)) await painted();
      const found = await actionability.wait(source, { visible: true, enabled: true, stable: true, point: true, hit: true, label: true });
      const el = found.el;
      const role = roles.roleOf(el);
      if (!["checkbox", "radio", "switch", "menuitemcheckbox", "menuitemradio"].includes(role) && !(el.localName === "input" && (el.type === "checkbox" || el.type === "radio"))) {
        throw fail("invalid_args", snapshot.describe(el) + " is not a checkbox, radio or switch");
      }
      if (isChecked(el) === want) return { ref: refs.refFor(el), checked: want, changed: false };
      if (!want && role === "radio") throw fail("invalid_args", "a radio button cannot be unchecked directly, check another option");
      if (args.flag(source, "native", false)) return nativeReply(found);
      input.click(found.target, found.point.x, found.point.y, { button: 0, count: 1, mods: {} });
      if (isChecked(el) !== want) throw fail("not_changed", snapshot.describe(el) + " did not change after the click; the page may need native input");
      return { ref: refs.refFor(el), checked: want, changed: true };
    }
    function scrollerOf(el) {
      for (let node = el; node; node = node.parentElement) {
        if (node.localName === "body" || node.localName === "html") return null;
        const style = dom.style(node, null);
        const overflow = String(style.overflowY || "") + String(style.overflowX || "") + String(style.overflow || "");
        if (/auto|scroll|overlay/.test(overflow) && (node.scrollHeight > node.clientHeight || node.scrollWidth > node.clientWidth)) return node;
      }
      return null;
    }
    function position(scroller, doc) {
      const view = doc.defaultView || host;
      const page = !scroller || scroller === doc.scrollingElement || scroller === doc.documentElement || scroller === doc.body;
      const target = page ? doc.scrollingElement || doc.documentElement : scroller;
      return {
        x: Math.round(page ? view.scrollX || 0 : target.scrollLeft),
        y: Math.round(page ? view.scrollY || 0 : target.scrollTop),
        width: Math.round(page ? view.innerWidth || 0 : target.clientWidth),
        height: Math.round(page ? view.innerHeight || 0 : target.clientHeight),
        scroll_width: Math.round(target.scrollWidth || 0),
        scroll_height: Math.round(target.scrollHeight || 0),
      };
    }
    async function scroll(source) {
      const dx = args.number(source, "dx", 0);
      const dy = args.number(source, "dy", 0);
      const to = args.string(source, "to", null);
      if (to != null && !["top", "bottom", "left", "right", "into_view"].includes(to)) throw fail("invalid_args", "to must be top, bottom, left, right or into_view");
      const hasTarget = targets.given(source);
      const el = hasTarget ? targets.resolve(source) : null;
      const doc = el ? el.ownerDocument : document;
      if (el && (to === "into_view" || (!dx && !dy && to == null))) {
        actionability.scrollIntoView(el);
        return Object.assign({ ref: refs.refFor(el), rect: geometry.rectOf(el) }, position(null, doc));
      }
      const scroller = el ? scrollerOf(el) : null;
      const view = doc.defaultView || host;
      const page = !scroller;
      const target = page ? doc.scrollingElement || doc.documentElement : scroller;
      const wheelTarget = el || doc.elementFromPoint((view.innerWidth || 0) / 2, (view.innerHeight || 0) / 2) || doc.body;
      if (wheelTarget && (dx || dy)) {
        try {
          wheelTarget.dispatchEvent(new view.WheelEvent("wheel", { deltaX: dx, deltaY: dy, deltaMode: 0, bubbles: true, cancelable: true, composed: true }));
        } catch (error) {
          wheelTarget.dispatchEvent(new view.Event("wheel", { bubbles: true }));
        }
      }
      if (to === "top") target.scrollTop = 0;
      else if (to === "bottom") target.scrollTop = target.scrollHeight;
      else if (to === "left") target.scrollLeft = 0;
      else if (to === "right") target.scrollLeft = target.scrollWidth;
      else if (page) view.scrollBy(dx, dy);
      else {
        target.scrollLeft += dx;
        target.scrollTop += dy;
      }
      await clock.frame();
      return position(scroller, doc);
    }
    function bytes(base64) {
      let binary;
      try {
        binary = atob(base64);
      } catch (error) {
        throw fail("invalid_args", "file content is not valid base64");
      }
      const out = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i);
      return out;
    }
    function transfer(view, files) {
      const data = new view.DataTransfer();
      for (const file of files) {
        if (!file || typeof file.name !== "string" || typeof file.base64 !== "string") throw fail("invalid_args", "each file needs name and base64");
        const options = { type: typeof file.mime === "string" ? file.mime : "application/octet-stream" };
        if (typeof file.last_modified === "number") options.lastModified = file.last_modified;
        data.items.add(new view.File([bytes(file.base64)], file.name, options));
      }
      return data;
    }
    function isFileInput(el) {
      return el.localName === "input" && (el.getAttribute("type") || "").toLowerCase() === "file";
    }
    function fileInputs(scope) {
      const found = [];
      dom.eachElement(scope, (el) => {
        if (isFileInput(el) && !states.isDisabled(el)) found.push(el);
      });
      return found;
    }
    function ownFileInput(el) {
      if (isFileInput(el)) return el;
      if (el.localName === "label" && el.control && isFileInput(el.control)) return el.control;
      return fileInputs(el)[0] || null;
    }
    function nearFileInput(el) {
      for (let node = dom.flatParent(el); node; node = dom.flatParent(node)) {
        if (node.nodeType !== ELEMENT_NODE) continue;
        const found = fileInputs(node);
        if (found.length) return found.length === 1 ? found[0] : null;
      }
      return null;
    }
    async function upload(source) {
      const files = args.list(source, "files");
      if (!files || !files.length) throw fail("invalid_args", "upload needs files");
      const mode = args.string(source, "mode", "auto");
      const found = await actionability.wait(source, { visible: false, enabled: true });
      const el = found.el;
      const view = dom.viewOf(el);
      const data = transfer(view, files);
      const attach = (field) => {
        if (files.length > 1 && !field.multiple) throw fail("invalid_args", "this file input accepts a single file");
        field.files = data.files;
        field.dispatchEvent(input.plainEvent(field, "input"));
        field.dispatchEvent(input.plainEvent(field, "change"));
        return { ref: refs.refFor(field), mode: "input", files: Array.from(field.files).map((file) => file.name) };
      };
      const own = mode === "drop" ? null : ownFileInput(el);
      if (own) return attach(own);
      if (mode !== "input") {
        const rect = el.getBoundingClientRect();
        const x = rect.left + rect.width / 2;
        const y = rect.top + rect.height / 2;
        const drag = (type) => el.dispatchEvent(new view.DragEvent(type, { bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, dataTransfer: data }));
        drag("dragenter");
        if (!drag("dragover")) {
          drag("drop");
          return { ref: refs.refFor(el), mode: "drop", accepted: true, files: files.map((file) => file.name) };
        }
        drag("dragleave");
      }
      const near = mode === "drop" ? null : nearFileInput(el);
      if (near) return attach(near);
      throw fail("not_actionable", snapshot.describe(el) + " takes no files and no single file input belongs to it");
    }
    async function drag(source) {
      const from = args.object(source.from, "from");
      const to = args.object(source.to, "to");
      const timeout = args.number(source, "timeout_ms", ACTION_TIMEOUT);
      const strategy = args.string(source, "strategy", "auto");
      if (!["auto", "html5", "pointer"].includes(strategy)) throw fail("invalid_args", "strategy must be auto, html5 or pointer");
      const steps = Math.max(1, Math.min(50, args.number(source, "steps", 10)));
      const start = await actionability.wait(Object.assign({ timeout_ms: timeout }, from), POINTER);
      const end = await actionability.wait(Object.assign({ timeout_ms: timeout }, to), { visible: true, point: true });
      const src = start.target;
      const dst = end.target;
      const p0 = start.point;
      const p1 = end.point;
      const view = dom.viewOf(src);
      const html5 = strategy === "html5" || (strategy === "auto" && (src.getAttribute("draggable") === "true" || src.localName === "img" || (src.localName === "a" && src.hasAttribute("href"))));
      if (html5) {
        const data = new view.DataTransfer();
        const fireDrag = (type, target, point) => target.dispatchEvent(new view.DragEvent(type, { bubbles: true, cancelable: true, composed: true, clientX: point.x, clientY: point.y, dataTransfer: data }));
        input.fire(src, "pointerdown", p0.x, p0.y, { buttons: 1 });
        input.fire(src, "mousedown", p0.x, p0.y, { buttons: 1, detail: 1 });
        const started = fireDrag("dragstart", src, p0);
        if (!started) return { strategy: "html5", accepted: false, cancelled: true };
        fireDrag("drag", src, p0);
        fireDrag("dragenter", dst, p1);
        const accepted = !fireDrag("dragover", dst, p1);
        if (accepted) fireDrag("drop", dst, p1);
        else fireDrag("dragleave", dst, p1);
        fireDrag("dragend", src, p1);
        return { strategy: "html5", accepted, from: refs.refFor(start.el), to: refs.refFor(end.el) };
      }
      input.hoverTo(src, p0.x, p0.y, {});
      input.fire(src, "pointerdown", p0.x, p0.y, { buttons: 1, detail: 1 });
      input.fire(src, "mousedown", p0.x, p0.y, { buttons: 1, detail: 1 });
      let current = src;
      for (let step = 1; step <= steps; step++) {
        const x = p0.x + ((p1.x - p0.x) * step) / steps;
        const y = p0.y + ((p1.y - p0.y) * step) / steps;
        const under = input.hitAt(src.ownerDocument, x, y) || dst;
        if (under !== current) {
          input.fire(current, "pointerout", x, y, { buttons: 1 });
          input.fire(current, "mouseout", x, y, { buttons: 1 });
          input.fire(under, "pointerover", x, y, { buttons: 1 });
          input.fire(under, "mouseover", x, y, { buttons: 1 });
          current = under;
        }
        input.fire(under, "pointermove", x, y, { buttons: 1 });
        input.fire(under, "mousemove", x, y, { buttons: 1 });
        await clock.frame();
      }
      const last = input.hitAt(src.ownerDocument, p1.x, p1.y) || dst;
      input.fire(last, "pointerup", p1.x, p1.y, { buttons: 0, detail: 1 });
      input.fire(last, "mouseup", p1.x, p1.y, { buttons: 0, detail: 1 });
      return { strategy: "pointer", from: refs.refFor(start.el), to: refs.refFor(end.el) };
    }
    async function evaluate(source, compiled) {
      let fn = compiled;
      if (typeof fn !== "function") {
        const body = args.string(source, "body", null);
        if (body == null) throw fail("invalid_args", "eval needs body");
        const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
        try {
          fn = new AsyncFunction("args", "resolve", body);
        } catch (error) {
          throw fail("eval_error", "body does not compile: " + (error && error.message));
        }
      }
      const resolve = (ref) => refs.deref(String(ref).replace(/^@/, ""));
      const swap = (value, depth) => {
        if (typeof value === "string" && /^@(f\d+)?e\d+$/.test(value)) return resolve(value);
        if (depth > 3 || value == null || typeof value !== "object") return value;
        if (Array.isArray(value)) return value.map((item) => swap(item, depth + 1));
        const out = {};
        for (const key of Object.keys(value)) out[key] = swap(value[key], depth + 1);
        return out;
      };
      let value;
      try {
        value = await fn(source.args === undefined ? null : swap(source.args, 0), resolve);
      } catch (error) {
        const normalized = errors.normalize(error, "eval_error");
        throw fail(normalized.code === "eval_error" || !normalized.code ? "eval_error" : normalized.code, normalized.message);
      }
      return { value: serialize.safe(value) };
    }
    function rect(source) {
      const list = args.list(source, "refs");
      const doc = document;
      const scrollFirst = args.flag(source, "scroll_into_view", false);
      const elements = list ? list.map((ref) => refs.deref(String(ref))) : [targets.resolve(source)];
      if (scrollFirst && elements.length) actionability.scrollIntoView(elements[0]);
      const rects = elements.map((el) => Object.assign({ ref: refs.refFor(el) }, geometry.rectOf(el)));
      return Object.assign({ rects }, geometry.viewportInfo(doc));
    }
    const SECRET_AUTOCOMPLETE = /\b(current-password|new-password|cc-number|cc-csc|one-time-code)\b/;
    function isSecret(field) {
      return field.type === "password" || SECRET_AUTOCOMPLETE.test((field.autocomplete || "").toLowerCase());
    }
    function matchField(source) {
      const key = args.string(source, "key", null);
      if (key == null) throw fail("invalid_args", "match_field needs key");
      const fields = [];
      for (const form of extraction.forms(source).forms) for (const field of form.fields) fields.push(field);
      const hits = smartFill.matchField(key.replace(/^@/, ""), fields);
      return { key, field: hits.length ? Object.assign({ secret: isSecret(hits[0]) }, hits[0]) : null, candidates: hits.length };
    }
    async function forms(source) {
      const values = source.values == null ? null : args.object(source.values, "values");
      const secretsAllowed = args.list(source, "secrets_allowed") || [];
      const described = extraction.forms(source);
      if (!values) return described;
      const fields = [];
      for (const form of described.forms) for (const field of form.fields) fields.push(field);
      const results = [];
      const filled = [];
      for (const key of Object.keys(values)) {
        const value = values[key];
        const hits = smartFill.matchField(key.replace(/^@/, ""), fields);
        if (!hits.length) {
          results.push({ key, status: "not_found" });
          continue;
        }
        if (isSecret(hits[0]) && !secretsAllowed.includes(key)) {
          results.push({ key, ref: hits[0].ref, status: "use_vault", message: "secret fields take a vault reference such as vault:example.com/password" });
          continue;
        }
        try {
          const field = hits[0].type === "radio" ? hits.find((hit) => norm(hit.label).toLowerCase() === norm(value).toLowerCase() || hit.value === String(value)) || null : hits[0];
          if (!field) {
            results.push({ key, status: "not_found", message: "no radio option " + value });
            continue;
          }
          if (field.type === "checkbox") await setChecked({ ref: field.ref }, smartFill.truthy(value));
          else if (field.type === "radio") await setChecked({ ref: field.ref }, true);
          else if (field.type === "select" || field.type === "select-multiple") await select({ ref: field.ref, values: Array.isArray(value) ? value.map(String) : [String(value)] });
          else if (field.type === "file") throw fail("invalid_args", "use upload for file inputs");
          else if (suggests(refs.deref(field.ref))) await complete(refs.deref(field.ref), String(value));
          else await fill({ ref: field.ref, value: String(value) });
          filled.push(field.ref);
          results.push({ key, ref: field.ref, status: "filled" });
        } catch (error) {
          const normalized = errors.normalize(error, "internal");
          if (normalized.code === "paused_by_user") throw error;
          results.push({ key, ref: hits[0].ref, status: "error", code: normalized.code, message: normalized.message });
        }
      }
      const after = extraction.forms(source);
      const missing = [];
      const touched = after.forms.filter((form) => form.fields.some((field) => filled.includes(field.ref)));
      const relevant = touched.length ? touched : after.forms;
      for (const form of relevant) for (const field of form.fields) if (smartFill.missingRequired(field, form.fields)) missing.push(field.ref);
      return { results, missing_required: missing, submit: submitFor(relevant, filled) };
    }
    async function complete(el, value) {
      const ref = refs.refFor(el);
      await fill({ ref, value });
      if (optionsOf(el, new Map()).length) await select({ ref, value });
    }
    function submitFor(groups, filled) {
      const count = (form) => form.fields.filter((field) => filled.includes(field.ref)).length;
      const form = groups.filter((group) => group.submit.length).sort((a, b) => count(b) - count(a))[0];
      if (!form) return null;
      const last = form.fields.map((field) => field.ref).filter((ref) => filled.includes(ref)).pop();
      if (form.ref || !last) return form.submit[0].ref;
      for (let node = refs.deref(last); node; node = dom.flatParent(node)) {
        const button = form.submit.find((item) => dom.contains(node, refs.deref(item.ref)));
        if (button) return button.ref;
      }
      return null;
    }
    return {
      snapshot: (source) => snapshot.take(source),
      find: (source) => finder.findSoon(source),
      click: (source) => pointer(source, 1),
      dblclick: (source) => pointer(source, 2),
      hover,
      focus,
      fill,
      type,
      clear,
      press,
      select,
      check: (source) => setChecked(source, true),
      uncheck: (source) => setChecked(source, false),
      scroll,
      upload,
      drag,
      wait: (source) => waiting.wait(source),
      extract: (source) => extraction.extract(source),
      eval: evaluate,
      rect,
      console: (source) => telemetry.readConsole(source),
      network: (source) => telemetry.readNetwork(source),
      dialogs: (source) => telemetry.dialogOp(source),
      forms,
      match_field: matchField,
      highlight: (source) => highlight.show(source),
      describe: (source) => inspect.describe(source),
      search_text: (source) => inspect.searchText(source),
      frames: () => inspect.frames(),
      html: (source) => inspect.html(source),
      page_info: () => inspect.pageInfo(),
      origin: (source) => inspect.origin(source),
      overlays: (source) => helpers.overlays(source),
      annotate: (source) => helpers.annotate(source),
      paste: (source) => helpers.paste(source),
      auth_probe: () => helpers.authProbe(),
      submit: (source) => helpers.submit(source),
      form_errors: (source) => helpers.formErrors(source),
      lists: (source) => helpers.lists(source),
      perf: () => helpers.perf(),
      a11y: (source) => helpers.a11y(source),
      scroll_until: (source) => helpers.scrollUntil(source),
    };
  })();

  async function run(request, compiled) {
    if (!request || typeof request !== "object") throw fail("invalid_args", "request must be an object with op and args");
    const op = request.op;
    if (typeof op !== "string" || !Object.prototype.hasOwnProperty.call(operations, op)) throw fail("unknown_op", "unknown op " + String(op));
    const source = args.object(request.args, "args");
    try {
      return await operations[op](source, compiled);
    } catch (error) {
      throw errors.normalize(error, "internal");
    }
  }

  function resume(refFloor, snapshotFloor) {
    refs.resume(refFloor);
    snapshot.resume(snapshotFloor);
  }
  const halt = () => {
    clock.halts += 1;
  };
  const api = { run, resume, halt, mark: () => [refs.issued(), snapshot.issued()], version: 1, document: String(Math.random()) };
  try {
    Object.defineProperty(host, "__orbweave", { value: api, configurable: false, enumerable: false, writable: false });
  } catch (error) {
    host.__orbweave = api;
  }
  telemetry.install();
  return {
    run,
    internals: { text, roles, names, states, snapshot, markdown, smartFill, telemetry, input, refs, dom, visibility, serialize, targets },
  };
})
