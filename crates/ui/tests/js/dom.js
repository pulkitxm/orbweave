(function (root) {
  'use strict';

  class FakeStyle {
    constructor() {
      this.values = {};
    }

    getPropertyValue(name) {
      return this.values[name] || '';
    }

    setProperty(name, value) {
      root.FakeDom.writes += 1;
      this.values[name] = String(value);
    }
  }

  function counted(values) {
    return new Proxy(values, {
      set(target, key, value) {
        root.FakeDom.writes += 1;
        target[key] = String(value);
        return true;
      },
    });
  }

  class FakeNode {
    constructor(tag, text) {
      this.tagName = tag;
      this.data = text || '';
      this.childNodes = [];
      this.parentNode = null;
      this.attributes = {};
      this.dataset = counted({});
      this.style = new FakeStyle();
      this.tabIndex = 0;
      this.listeners = {};
      this.className = '';
      this.value = '';
      this.checked = false;
      this.disabled = false;
    }

    get hidden() {
      return 'hidden' in this.attributes;
    }

    set hidden(on) {
      if (on) this.attributes.hidden = '';
      else delete this.attributes.hidden;
    }

    get textContent() {
      return this.tagName === '#text' ? this.data : this.childNodes.map((child) => child.textContent).join('');
    }

    set textContent(text) {
      this.replaceChildren(...(text ? [new FakeNode('#text', String(text))] : []));
    }

    setAttribute(name, value) {
      root.FakeDom.writes += 1;
      this.attributes[name] = String(value);
    }

    getAttribute(name) {
      return name in this.attributes ? this.attributes[name] : null;
    }

    removeAttribute(name) {
      delete this.attributes[name];
    }

    addEventListener(type, handler) {
      (this.listeners[type] = this.listeners[type] || []).push(handler);
    }

    fire(type, event) {
      const full = Object.assign({ type, preventDefault() {} }, event);
      (this.listeners[type] || []).forEach((handler) => handler(full));
    }

    detach() {
      if (!this.parentNode) return;
      const siblings = this.parentNode.childNodes;
      siblings.splice(siblings.indexOf(this), 1);
      this.parentNode = null;
    }

    get firstChild() {
      return this.childNodes[0] || null;
    }

    remove() {
      this.detach();
    }

    insertBefore(child, next) {
      child.detach();
      child.parentNode = this;
      this.childNodes.splice(next ? this.childNodes.indexOf(next) : this.childNodes.length, 0, child);
      return child;
    }

    appendChild(child) {
      child.detach();
      child.parentNode = this;
      this.childNodes.push(child);
      return child;
    }

    replaceChildren(...children) {
      root.FakeDom.writes += 1;
      const doc = root.document;
      if (doc && doc.activeElement !== this && this.contains(doc.activeElement)) doc.activeElement = doc.body;
      this.childNodes.slice().forEach((child) => child.detach());
      children.forEach((child) => this.appendChild(typeof child === 'string' ? new FakeNode('#text', child) : child));
    }

    contains(node) {
      for (let at = node; at; at = at.parentNode) if (at === this) return true;
      return false;
    }

    focus() {
      if (root.document) root.document.activeElement = this;
    }

    scrollIntoView() {}

    all(match) {
      const found = match(this) ? [this] : [];
      return found.concat(...this.childNodes.map((child) => child.all(match)));
    }

    dump() {
      return JSON.stringify([this.tagName, this.data, this.className, this.value, this.attributes, this.dataset]) + this.childNodes.map((child) => child.dump()).join('');
    }
  }

  function createDocument() {
    const doc = new FakeNode('#document');
    doc.body = new FakeNode('body');
    doc.documentElement = new FakeNode('html');
    doc.activeElement = doc.body;
    doc.readyState = 'complete';
    doc.visibilityState = 'visible';
    doc.createElement = (tag) => new FakeNode(tag);
    doc.createElementNS = (space, tag) => new FakeNode(tag);
    doc.createTextNode = (text) => new FakeNode('#text', text);
    doc.getElementById = (id) => doc.body.all((node) => node.attributes.id === id)[0] || null;
    return doc;
  }

  root.FakeDom = { createDocument, writes: 0 };
})(globalThis);
