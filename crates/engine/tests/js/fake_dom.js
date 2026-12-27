const FakeDom = (() => {
  const VOID = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);
  const RAW = new Set(["script", "style", "textarea", "title"]);
  const BLOCKS = new Set([
    "address", "article", "aside", "blockquote", "details", "dialog", "div", "dl", "fieldset", "figure", "footer", "form",
    "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "main", "nav", "ol", "p", "pre", "section", "table", "ul",
  ]);
  const HIDDEN_TAGS = new Set(["head", "script", "style", "template", "meta", "link", "title", "noscript", "datalist"]);
  const ENTITIES = { amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'", nbsp: "\u00a0", mdash: "-", hellip: "..." };

  function decode(text) {
    return text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (match, body) => {
      if (body[0] === "#") return String.fromCodePoint(body[1] === "x" || body[1] === "X" ? parseInt(body.slice(2), 16) : Number(body.slice(1)));
      return Object.prototype.hasOwnProperty.call(ENTITIES, body) ? ENTITIES[body] : match;
    });
  }

  class Event {
    constructor(type, init) {
      const options = init || {};
      this.type = type;
      this.bubbles = !!options.bubbles;
      this.cancelable = !!options.cancelable;
      this.composed = !!options.composed;
      this.defaultPrevented = false;
      this.target = null;
      this.currentTarget = null;
      this.isTrusted = false;
      this.propagationStopped = false;
      for (const key of Object.keys(options)) if (!(key in this)) this[key] = options[key];
    }
    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true;
    }
    stopPropagation() {
      this.propagationStopped = true;
    }
    stopImmediatePropagation() {
      this.propagationStopped = true;
    }
  }
  const details = new WeakMap();
  class CustomEvent extends Event {
    constructor(type, init) {
      super(type, init);
      details.set(this, init && "detail" in init ? init.detail : null);
    }
    get detail() {
      return details.get(this);
    }
  }
  class MouseEvent extends Event {}
  class PointerEvent extends MouseEvent {}
  class KeyboardEvent extends Event {}
  class InputEvent extends Event {}
  class WheelEvent extends MouseEvent {}
  class DragEvent extends MouseEvent {}

  class EventTarget {
    constructor() {
      this.listeners = new Map();
    }
    addEventListener(type, listener) {
      if (!this.listeners.has(type)) this.listeners.set(type, []);
      this.listeners.get(type).push(listener);
    }
    removeEventListener(type, listener) {
      const list = this.listeners.get(type) || [];
      const index = list.indexOf(listener);
      if (index !== -1) list.splice(index, 1);
    }
    dispatchEvent(event) {
      event.target = this;
      event.currentTarget = this;
      for (const listener of (this.listeners.get(event.type) || []).slice()) {
        listener.call(this, event);
        if (event.propagationStopped) break;
      }
      return !event.defaultPrevented;
    }
  }

  class Node extends EventTarget {
    constructor(doc, nodeType) {
      super();
      this.ownerDocument = doc;
      this.nodeType = nodeType;
      this.childNodes = [];
      this.parentNode = null;
    }
    get parentElement() {
      return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null;
    }
    get firstChild() {
      return this.childNodes[0] || null;
    }
    get isConnected() {
      let node = this;
      while (node) {
        if (node.nodeType === 9) return true;
        node = node.parentNode || node.host || null;
      }
      return false;
    }
    get textContent() {
      if (this.nodeType === 3) return this.data;
      return this.childNodes.map((child) => (child.nodeType === 3 || child.nodeType === 1 ? child.textContent : "")).join("");
    }
    set textContent(value) {
      for (const child of this.childNodes) child.parentNode = null;
      this.childNodes = [];
      if (value) this.appendChild(this.ownerDocument.createTextNode(String(value)));
    }
    get children() {
      return this.childNodes.filter((child) => child.nodeType === 1);
    }
    appendChild(child) {
      if (child.parentNode) child.parentNode.removeChild(child);
      child.parentNode = this;
      this.childNodes.push(child);
      return child;
    }
    insertBefore(child, reference) {
      if (!reference) return this.appendChild(child);
      if (child.parentNode) child.parentNode.removeChild(child);
      const index = this.childNodes.indexOf(reference);
      child.parentNode = this;
      this.childNodes.splice(index, 0, child);
      return child;
    }
    removeChild(child) {
      const index = this.childNodes.indexOf(child);
      if (index !== -1) this.childNodes.splice(index, 1);
      child.parentNode = null;
      return child;
    }
    remove() {
      if (this.parentNode) this.parentNode.removeChild(this);
    }
    getRootNode() {
      let node = this;
      while (node.parentNode) node = node.parentNode;
      return node;
    }
    dispatchEvent(event) {
      event.target = this;
      const path = [];
      for (let node = this; node; node = node.parentNode || (event.composed ? node.host : null) || null) path.push(node);
      for (const node of event.bubbles ? path : [this]) {
        event.currentTarget = node;
        for (const listener of (node.listeners.get(event.type) || []).slice()) listener.call(node, event);
        if (event.propagationStopped) break;
      }
      const prevented = event.defaultPrevented;
      const doc = this.nodeType === 9 ? this : this.ownerDocument;
      if (!prevented && doc) doc.activate(this, event);
      return !prevented;
    }
    querySelectorAll(selector) {
      const out = [];
      const matchers = Selector.parse(selector);
      const visit = (node) => {
        for (const child of node.childNodes) {
          if (child.nodeType !== 1) continue;
          if (matchers.some((matcher) => matcher(child, this))) out.push(child);
          visit(child);
        }
      };
      visit(this);
      return out;
    }
    querySelector(selector) {
      return this.querySelectorAll(selector)[0] || null;
    }
    getElementById(id) {
      let found = null;
      const visit = (node) => {
        for (const child of node.childNodes) {
          if (found) return;
          if (child.nodeType === 1) {
            if (child.getAttribute("id") === id) found = child;
            else visit(child);
          }
        }
      };
      visit(this);
      return found;
    }
  }

  class Text extends Node {
    constructor(doc, data) {
      super(doc, 3);
      this.data = data;
    }
    get nodeName() {
      return "#text";
    }
  }

  class ShadowRoot extends Node {
    constructor(doc, host, mode) {
      super(doc, 11);
      this.host = host;
      this.mode = mode;
    }
    get activeElement() {
      const active = this.ownerDocument.focused;
      return active && active.getRootNode() === this ? active : null;
    }
    elementFromPoint() {
      return null;
    }
  }

  class Element extends Node {
    constructor(doc, name) {
      super(doc, 1);
      this.localName = name.toLowerCase();
      this.attributes = new Map();
      this.shadowRoot = null;
      this.style = {};
      this.state = {};
    }
    get tagName() {
      return this.localName.toUpperCase();
    }
    get nodeName() {
      return this.tagName;
    }
    get id() {
      return this.getAttribute("id") || "";
    }
    get className() {
      return this.getAttribute("class") || "";
    }
    getAttribute(name) {
      const key = name.toLowerCase();
      return this.attributes.has(key) ? this.attributes.get(key) : null;
    }
    hasAttribute(name) {
      return this.attributes.has(name.toLowerCase());
    }
    setAttribute(name, value) {
      this.attributes.set(name.toLowerCase(), String(value));
    }
    removeAttribute(name) {
      this.attributes.delete(name.toLowerCase());
    }
    attachShadow(init) {
      this.shadowRoot = new ShadowRoot(this.ownerDocument, this, init.mode);
      return this.shadowRoot;
    }
    assignedNodes() {
      const root = this.getRootNode();
      if (!root.host) return [];
      const name = this.getAttribute("name");
      return root.host.childNodes.filter((child) => (name ? child.nodeType === 1 && child.getAttribute("slot") === name : !(child.nodeType === 1 && child.hasAttribute("slot"))));
    }
    get assignedSlot() {
      return null;
    }
    matches(selector) {
      return Selector.parse(selector).some((matcher) => matcher(this, null));
    }
    closest(selector) {
      for (let node = this; node && node.nodeType === 1; node = node.parentNode) if (node.matches(selector)) return node;
      return null;
    }
    get isContentEditable() {
      for (let node = this; node && node.nodeType === 1; node = node.parentNode) {
        const value = node.getAttribute("contenteditable");
        if (value === "" || value === "true") return true;
        if (value === "false") return false;
      }
      return false;
    }
    getBoundingClientRect() {
      const raw = this.getAttribute("data-rect");
      if (this.ownerDocument.defaultView.getComputedStyle(this).display === "none") return rect(0, 0, 0, 0);
      if (raw) {
        const [x, y, width, height] = raw.split(",").map(Number);
        return rect(x, y, width, height);
      }
      return rect(10, 10, 100, 20);
    }
    getClientRects() {
      const box = this.getBoundingClientRect();
      return box.width || box.height ? [box] : [];
    }
    get innerHTML() {
      return this.childNodes.map(serialize).join("");
    }
    focus() {
      this.ownerDocument.focused = this;
    }
    blur() {
      if (this.ownerDocument.focused === this) this.ownerDocument.focused = null;
    }
    click() {
      this.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    }
    scrollIntoView() {
      return undefined;
    }
    get value() {
      if (this.localName === "select") {
        const chosen = this.options.find((option) => option.selected);
        return chosen ? chosen.value : "";
      }
      if (this.localName === "option") return this.getAttribute("value") != null ? this.getAttribute("value") : this.textContent.trim();
      if ("value" in this.state) return this.state.value;
      if (this.localName === "textarea") return this.textContent;
      return this.getAttribute("value") || "";
    }
    set value(next) {
      if (this.localName === "select") {
        for (const option of this.options) option.selected = option.value === next;
        return;
      }
      this.state.value = String(next);
    }
    get type() {
      if (this.localName === "input") return (this.getAttribute("type") || "text").toLowerCase();
      if (this.localName === "button") return (this.getAttribute("type") || "submit").toLowerCase();
      if (this.localName === "select") return this.hasAttribute("multiple") ? "select-multiple" : "select-one";
      return "";
    }
    get checked() {
      return "checked" in this.state ? this.state.checked : this.hasAttribute("checked");
    }
    set checked(next) {
      this.state.checked = !!next;
    }
    get selected() {
      if ("selected" in this.state) return this.state.selected;
      if (this.hasAttribute("selected")) return true;
      const select = this.closest("select");
      if (select && !select.hasAttribute("multiple")) {
        const options = select.options;
        if (!options.some((option) => option.hasAttribute("selected") || option.state.selected)) return options[0] === this;
      }
      return false;
    }
    set selected(next) {
      const select = this.closest("select");
      if (next && select && !select.hasAttribute("multiple")) for (const option of select.options) option.state.selected = false;
      this.state.selected = !!next;
    }
    get selectedIndex() {
      return this.options.findIndex((option) => option.selected);
    }
    set selectedIndex(index) {
      this.options.forEach((option, at) => (option.selected = at === index));
    }
    get options() {
      return this.querySelectorAll("option");
    }
    get label() {
      return this.getAttribute("label") || this.textContent.trim();
    }
    get multiple() {
      return this.hasAttribute("multiple");
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    get required() {
      return this.hasAttribute("required");
    }
    get readOnly() {
      return this.hasAttribute("readonly");
    }
    get indeterminate() {
      return !!this.state.indeterminate;
    }
    get maxLength() {
      return this.hasAttribute("maxlength") ? Number(this.getAttribute("maxlength")) : -1;
    }
    get href() {
      const raw = this.getAttribute("href");
      return raw == null ? "" : new URL(raw, this.ownerDocument.baseURI).href;
    }
    get form() {
      return this.closest("form");
    }
    get elements() {
      return this.querySelectorAll("input, select, textarea, button");
    }
    get labels() {
      if (!["input", "select", "textarea", "button", "meter", "output", "progress"].includes(this.localName)) return undefined;
      const found = [];
      const id = this.getAttribute("id");
      const root = this.getRootNode();
      if (id && root.querySelectorAll) for (const label of root.querySelectorAll("label")) if (label.getAttribute("for") === id) found.push(label);
      for (let node = this.parentNode; node && node.nodeType === 1; node = node.parentNode) {
        if (node.localName === "label" && !node.hasAttribute("for") && found.indexOf(node) === -1) found.push(node);
      }
      return found;
    }
    get selectionStart() {
      return this.state.selection ? this.state.selection[0] : String(this.value).length;
    }
    get selectionEnd() {
      return this.state.selection ? this.state.selection[1] : String(this.value).length;
    }
    setSelectionRange(start, end) {
      this.state.selection = [start, end];
    }
    select() {
      this.state.selection = [0, String(this.value).length];
    }
    setRangeText(replacement, start, end) {
      const current = String(this.value);
      this.state.value = current.slice(0, start) + replacement + current.slice(end);
      const at = start + replacement.length;
      this.state.selection = [at, at];
    }
    get contentDocument() {
      return this.frameDocument || null;
    }
    get clientLeft() {
      return 0;
    }
    get clientTop() {
      return 0;
    }
  }

  function rect(x, y, width, height) {
    return { x, y, left: x, top: y, width, height, right: x + width, bottom: y + height };
  }

  function serialize(node) {
    if (node.nodeType === 3) return node.data;
    const attrs = Array.from(node.attributes).map(([key, value]) => " " + key + "=\"" + value + "\"").join("");
    if (VOID.has(node.localName)) return "<" + node.localName + attrs + ">";
    return "<" + node.localName + attrs + ">" + node.childNodes.map(serialize).join("") + "</" + node.localName + ">";
  }

  const Selector = (() => {
    function compound(source) {
      const tests = [];
      const pattern = /([a-z][a-z0-9-]*|\*)|#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:([~^$*|]?=)"?([^"\]]*)"?)?\]|:(scope|disabled|checked|user-invalid|first-child)/gi;
      let consumed = 0;
      let match;
      while ((match = pattern.exec(source))) {
        if (match.index !== consumed) throw new Error("unsupported selector " + source);
        consumed = pattern.lastIndex;
        const [, tagName, idName, className, attrName, operator, attrValue, pseudoName] = match;
        if (tagName) {
          const tag = tagName.toLowerCase();
          if (tag !== "*") tests.push((el) => el.localName === tag);
        } else if (idName) tests.push((el) => el.getAttribute("id") === idName);
        else if (className) tests.push((el) => (el.getAttribute("class") || "").split(/\s+/).includes(className));
        else if (attrName) {
          const name = attrName;
          const wanted = attrValue;
          tests.push((el) => {
            const value = el.getAttribute(name);
            if (value == null) return false;
            if (!operator) return true;
            if (operator === "=") return value === wanted;
            if (operator === "~=") return value.split(/\s+/).includes(wanted);
            if (operator === "^=") return value.startsWith(wanted);
            if (operator === "$=") return value.endsWith(wanted);
            if (operator === "*=") return value.includes(wanted);
            return value === wanted || value.startsWith(wanted + "-");
          });
        } else if (pseudoName) {
          const pseudo = pseudoName.toLowerCase();
          if (pseudo === "disabled") tests.push((el) => el.hasAttribute("disabled") || !!el.closest("fieldset[disabled]"));
          else if (pseudo === "checked") tests.push((el) => !!el.checked);
          else if (pseudo === "user-invalid") tests.push(() => false);
          else if (pseudo === "first-child") tests.push((el) => !el.parentNode || el.parentNode.children[0] === el);
          else tests.push((el, scope) => el === scope);
        }
      }
      if (consumed !== source.length) throw new Error("unsupported selector " + source);
      return (el, scope) => tests.every((test) => test(el, scope));
    }
    function chain(source) {
      const tokens = source.trim().replace(/\s*>\s*/g, " > ").split(/\s+/);
      const steps = [];
      let relation = "descendant";
      for (const token of tokens) {
        if (token === ">") {
          relation = "child";
          continue;
        }
        steps.push({ test: compound(token), relation });
        relation = "descendant";
      }
      return (el, scope) => {
        const matchAt = (node, index) => {
          if (!steps[index].test(node, scope)) return false;
          if (index === 0) return true;
          if (steps[index].relation === "child") {
            const parent = node.parentNode;
            return !!parent && parent.nodeType === 1 && matchAt(parent, index - 1);
          }
          for (let parent = node.parentNode; parent && parent.nodeType === 1; parent = parent.parentNode) if (matchAt(parent, index - 1)) return true;
          return false;
        };
        return matchAt(el, steps.length - 1);
      };
    }
    function parse(selector) {
      return selector.split(",").map((part) => chain(part));
    }
    return { parse };
  })();

  class MutationObserver {
    constructor(callback) {
      this.callback = callback;
    }
    observe(node) {
      this.node = node;
      (node.observers ||= new Set()).add(this.callback);
    }
    disconnect() {
      this.node.observers.delete(this.callback);
    }
  }

  const visualViewport = new EventTarget();

  class Window extends EventTarget {
    constructor(doc, options) {
      super();
      this.document = doc;
      this.innerWidth = options.width || 1280;
      this.innerHeight = options.height || 720;
      this.devicePixelRatio = 2;
      this.scrollX = 0;
      this.scrollY = 0;
      this.screenX = 0;
      this.screenY = 0;
      this.frameElement = null;
      this.location = { href: doc.URL };
      this.visualViewport = visualViewport;
      Object.assign(this, { Event, CustomEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, WheelEvent, DragEvent });
    }
    getComputedStyle(el) {
      const declared = {};
      for (const part of (el.getAttribute("style") || "").split(";")) {
        const at = part.indexOf(":");
        if (at > 0) declared[part.slice(0, at).trim().toLowerCase()] = part.slice(at + 1).trim();
      }
      let display = declared.display || (BLOCKS.has(el.localName) ? "block" : "inline");
      if (HIDDEN_TAGS.has(el.localName) || (el.hasAttribute("hidden") && !declared.display)) display = "none";
      let visibility = declared.visibility;
      if (!visibility) {
        visibility = "visible";
        for (let node = el.parentNode; node && node.nodeType === 1; node = node.parentNode) {
          const inherited = this.getComputedStyle(node).visibility;
          if (inherited !== "visible") {
            visibility = inherited;
            break;
          }
          break;
        }
      }
      return { display, visibility, cursor: declared.cursor || "auto", opacity: declared.opacity || "1", overflow: declared.overflow || "visible", overflowX: "", overflowY: "" };
    }
    scrollBy(dx, dy) {
      this.scrollX += dx;
      this.scrollY += dy;
    }
    requestAnimationFrame(callback) {
      return setTimeout(callback, 0);
    }
  }

  class Document extends Node {
    constructor(url, options) {
      super(null, 9);
      this.ownerDocument = null;
      this.URL = url;
      this.baseURI = url;
      this.readyState = "complete";
      this.focused = null;
      this.defaultView = new Window(this, options || {});
      this.activations = [];
    }
    get documentElement() {
      return this.childNodes.find((child) => child.nodeType === 1) || null;
    }
    get body() {
      const html = this.documentElement;
      return html ? html.children.find((child) => child.localName === "body") || null : null;
    }
    get head() {
      const html = this.documentElement;
      return html ? html.children.find((child) => child.localName === "head") || null : null;
    }
    get title() {
      const title = this.querySelector("title");
      return title ? title.textContent.trim() : "";
    }
    get activeElement() {
      let active = this.focused;
      while (active && active.getRootNode() !== this) {
        const root = active.getRootNode();
        active = root.host || null;
      }
      return active || this.body;
    }
    get scrollingElement() {
      return this.documentElement;
    }
    createElement(name) {
      const el = new Element(this, name);
      return el;
    }
    createElementNS(namespace, name) {
      return new Element(this, name);
    }
    createTextNode(data) {
      return new Text(this, data);
    }
    elementFromPoint() {
      return this.pointTarget || null;
    }
    getSelection() {
      return null;
    }
    execCommand() {
      return false;
    }
    activate(target, event) {
      if (event.type !== "click") return;
      this.activations.push(target);
      let node = target;
      if (node.localName === "label") {
        const id = node.getAttribute("for");
        const control = id ? this.getElementById(id) : node.querySelector("input, select, textarea, button");
        if (control && control !== target) {
          control.click();
          return;
        }
      }
      if (node.localName === "input" && node.type === "checkbox") {
        node.checked = !node.checked;
        node.dispatchEvent(new Event("input", { bubbles: true }));
        node.dispatchEvent(new Event("change", { bubbles: true }));
      } else if (node.localName === "input" && node.type === "radio") {
        node.checked = true;
        node.dispatchEvent(new Event("change", { bubbles: true }));
      }
    }
  }

  function parse(html, url, options) {
    const doc = new Document(url || "https://fixture.test/page", options);
    const stack = [doc];
    const current = () => stack[stack.length - 1];
    const closeUntil = (names) => {
      for (let index = stack.length - 1; index > 0; index--) {
        if (names.includes(stack[index].localName)) {
          stack.length = index;
          return true;
        }
        if (["ul", "ol", "table", "div", "section", "form", "body"].includes(stack[index].localName)) return false;
      }
      return false;
    };
    let at = 0;
    while (at < html.length) {
      if (html.startsWith("<!--", at)) {
        const end = html.indexOf("-->", at);
        at = end === -1 ? html.length : end + 3;
        continue;
      }
      if (html.startsWith("<!", at)) {
        at = html.indexOf(">", at) + 1;
        continue;
      }
      if (html[at] === "<" && html[at + 1] === "/") {
        const end = html.indexOf(">", at);
        const name = html.slice(at + 2, end).trim().toLowerCase();
        for (let index = stack.length - 1; index > 0; index--) {
          if (stack[index].localName === name) {
            const closing = stack[index];
            stack.length = index;
            if (closing.localName === "template" && closing.getAttribute("shadowrootmode")) {
              const host = closing.parentNode;
              const root = host.attachShadow({ mode: closing.getAttribute("shadowrootmode") });
              for (const child of closing.childNodes.slice()) root.appendChild(child);
              host.removeChild(closing);
            }
            break;
          }
        }
        at = end + 1;
        continue;
      }
      if (html[at] === "<" && /[a-z]/i.test(html[at + 1] || "")) {
        const tagPattern = /^<([a-z][a-z0-9-]*)((?:\s+[^\s=>/]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?)*)\s*(\/?)>/i;
        const match = tagPattern.exec(html.slice(at));
        if (!match) {
          current().appendChild(doc.createTextNode("<"));
          at++;
          continue;
        }
        const name = match[1].toLowerCase();
        if (name === "li") closeUntil(["li"]);
        if (name === "dt" || name === "dd") closeUntil(["dt", "dd"]);
        if (name === "tr") closeUntil(["tr"]);
        if (name === "td" || name === "th") closeUntil(["td", "th"]);
        if (name === "option") closeUntil(["option"]);
        if (BLOCKS.has(name) || name === "li") {
          const top = current();
          if (top.localName === "p") stack.pop();
        }
        const el = doc.createElement(name);
        const attrPattern = /([^\s=>/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
        let attr;
        while ((attr = attrPattern.exec(match[2]))) {
          const value = attr[2] != null ? attr[2] : attr[3] != null ? attr[3] : attr[4] != null ? attr[4] : "";
          el.setAttribute(attr[1], decode(value));
        }
        current().appendChild(el);
        at += match[0].length;
        if (RAW.has(name)) {
          const close = html.toLowerCase().indexOf("</" + name, at);
          const end = close === -1 ? html.length : close;
          const body = html.slice(at, end);
          if (body) el.appendChild(doc.createTextNode(name === "script" || name === "style" ? body : decode(body)));
          at = close === -1 ? html.length : html.indexOf(">", close) + 1;
          continue;
        }
        if (!VOID.has(name) && !match[3]) stack.push(el);
        continue;
      }
      const next = html.indexOf("<", at + 1);
      const end = next === -1 ? html.length : next;
      const chunk = html.slice(at, end);
      if (chunk) current().appendChild(doc.createTextNode(decode(chunk)));
      at = end;
    }
    if (!doc.documentElement) doc.appendChild(doc.createElement("html"));
    const htmlEl = doc.documentElement;
    if (!htmlEl.children.some((child) => child.localName === "body")) {
      const body = doc.createElement("body");
      for (const child of htmlEl.childNodes.slice()) if (!(child.nodeType === 1 && child.localName === "head")) body.appendChild(child);
      htmlEl.appendChild(body);
    }
    return doc;
  }

  function fixElements(doc) {
    const visit = (node) => {
      for (const child of node.childNodes) {
        if (child.nodeType !== 1) continue;
        child.ownerDocument = doc;
        if (child.shadowRoot) visit(child.shadowRoot);
        visit(child);
      }
    };
    visit(doc);
  }

  class URLShim {
    constructor(raw, base) {
      const source = String(raw).trim();
      const absolute = /^([a-z][a-z0-9+.-]*):(.*)$/i.exec(source);
      if (absolute) {
        this.assign(absolute[1].toLowerCase() + ":", absolute[2]);
        return;
      }
      if (base == null) throw new TypeError("Invalid URL: " + source);
      const root = new URLShim(base);
      if (source.startsWith("//")) {
        this.assign(root.protocol, source);
        return;
      }
      let path = root.pathname;
      let search = root.search;
      let hash = "";
      let rest = source;
      const hashAt = rest.indexOf("#");
      if (hashAt !== -1) {
        hash = rest.slice(hashAt);
        rest = rest.slice(0, hashAt);
      }
      const queryAt = rest.indexOf("?");
      if (queryAt !== -1) {
        search = rest.slice(queryAt);
        rest = rest.slice(0, queryAt);
      } else if (rest) search = "";
      if (rest.startsWith("/")) path = rest;
      else if (rest) path = path.slice(0, path.lastIndexOf("/") + 1) + rest;
      const segments = [];
      for (const segment of path.split("/")) {
        if (segment === "..") segments.pop();
        else if (segment !== ".") segments.push(segment);
      }
      path = segments.join("/") || "/";
      this.assign(root.protocol, "//" + root.host + path + search + hash);
    }
    assign(protocol, rest) {
      this.protocol = protocol;
      const hierarchical = rest.startsWith("//");
      let remainder = hierarchical ? rest.slice(2) : rest;
      let hostPart = "";
      if (hierarchical) {
        const end = remainder.search(/[/?#]/);
        hostPart = end === -1 ? remainder : remainder.slice(0, end);
        remainder = end === -1 ? "" : remainder.slice(end);
      }
      const hashAt = remainder.indexOf("#");
      this.hash = hashAt === -1 ? "" : remainder.slice(hashAt);
      if (hashAt !== -1) remainder = remainder.slice(0, hashAt);
      const queryAt = remainder.indexOf("?");
      this.search = queryAt === -1 ? "" : remainder.slice(queryAt);
      if (queryAt !== -1) remainder = remainder.slice(0, queryAt);
      this.pathname = hierarchical ? remainder || "/" : remainder;
      this.host = hostPart.toLowerCase();
      this.hostname = this.host.split(":")[0];
      this.origin = hierarchical ? protocol + "//" + this.host : "null";
      this.href = protocol + (hierarchical ? "//" + this.host : "") + this.pathname + this.search + this.hash;
    }
    toString() {
      return this.href;
    }
  }

  function installRuntime() {
    globalThis.visualViewport = visualViewport;
    globalThis.MutationObserver = MutationObserver;
    if (typeof globalThis.URL !== "function") globalThis.URL = URLShim;
    if (typeof globalThis.console !== "object") globalThis.console = { log: print, info: print, warn: print, error: print, debug: print, trace: print, assert: () => undefined };
    if (typeof globalThis.clearTimeout !== "function") {
      const nativeTimeout = globalThis.setTimeout;
      const live = new Set();
      let sequence = 0;
      globalThis.setTimeout = (callback, ms) => {
        const id = ++sequence;
        live.add(id);
        nativeTimeout(() => {
          if (live.delete(id)) callback();
        }, ms || 0);
        return id;
      };
      globalThis.clearTimeout = (id) => void live.delete(id);
      globalThis.setInterval = (callback, ms) => {
        const id = ++sequence;
        live.add(id);
        const tick = () => {
          if (!live.has(id)) return;
          callback();
          nativeTimeout(tick, ms || 0);
        };
        nativeTimeout(tick, ms || 0);
        return id;
      };
      globalThis.clearInterval = globalThis.clearTimeout;
    }
    globalThis.EventTarget = EventTarget;
  }
  installRuntime();

  function install(doc) {
    fixElements(doc);
    globalThis.document = doc;
    globalThis.window = doc.defaultView;
    globalThis.location = doc.defaultView.location;
    globalThis.innerWidth = doc.defaultView.innerWidth;
    globalThis.innerHeight = doc.defaultView.innerHeight;
    globalThis.getComputedStyle = (el) => doc.defaultView.getComputedStyle(el);
    Object.assign(globalThis, { Event, CustomEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, WheelEvent, DragEvent });
    return doc;
  }

  return { parse, install, Document, Element, Event, CustomEvent, EventTarget };
})();
