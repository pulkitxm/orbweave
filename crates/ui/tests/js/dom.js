(function (root) {
  'use strict';

  class FakeNode {
    constructor(tag, text) {
      this.tagName = tag;
      this.data = text || '';
      this.childNodes = [];
      this.parentNode = null;
      this.attributes = {};
      this.dataset = {};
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

    appendChild(child) {
      child.detach();
      child.parentNode = this;
      this.childNodes.push(child);
      return child;
    }

    replaceChildren(...children) {
      const doc = root.document;
      if (doc && doc.activeElement !== this && this.contains(doc.activeElement)) doc.activeElement = doc.body;
      this.childNodes.slice().forEach((child) => child.detach());
      children.forEach((child) => this.appendChild(child));
    }

    contains(node) {
      for (let at = node; at; at = at.parentNode) if (at === this) return true;
      return false;
    }

    focus() {
      root.document.activeElement = this;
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
    doc.createTextNode = (text) => new FakeNode('#text', text);
    doc.getElementById = (id) => doc.body.all((node) => node.attributes.id === id)[0] || null;
    return doc;
  }

  root.FakeDom = { createDocument };
})(globalThis);
