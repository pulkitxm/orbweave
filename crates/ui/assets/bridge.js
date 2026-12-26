(function (root) {
  'use strict';

  const listeners = new Map();
  const pending = new Map();
  const queue = [];
  let nextId = 1;
  let state = null;

  function channel() {
    const handlers = root.webkit && root.webkit.messageHandlers;
    if (handlers && handlers.chrome) return (text) => handlers.chrome.postMessage(text);
    if (root.chrome && root.chrome.webview) return (text) => root.chrome.webview.postMessage(text);
    if (typeof root.orbweaveHost === 'function') return (text) => root.orbweaveHost(text);
    return null;
  }

  function post(message) {
    const deliver = channel();
    const text = JSON.stringify(message);
    if (deliver) {
      while (queue.length) deliver(queue.shift());
      deliver(text);
    } else {
      queue.push(text);
    }
  }

  function allocateId() {
    const id = nextId;
    nextId += 1;
    return id;
  }

  function send(message) {
    const out = Object.assign({}, message);
    if (out.type === 'invoke' && out.id == null) out.id = allocateId();
    post(out);
    return out.id;
  }

  function invoke(command, args) {
    return new Promise((resolve, reject) => {
      const id = allocateId();
      pending.set(id, { resolve, reject });
      send({ type: 'invoke', id, command, args: args || {} });
    });
  }

  function fire(command, args) {
    send({ type: 'invoke', command, args: args || {} });
  }

  function on(type, handler) {
    if (!listeners.has(type)) listeners.set(type, new Set());
    listeners.get(type).add(handler);
    return () => listeners.get(type).delete(handler);
  }

  function patched(before, changes) {
    const fresh = new Set();
    const own = (value) => {
      if (fresh.has(value)) return value;
      const copy = Array.isArray(value) ? value.slice() : Object.assign({}, value);
      fresh.add(copy);
      return copy;
    };
    const after = own(before);
    for (const change of changes) {
      const key = change.at[change.at.length - 1];
      let node = after;
      for (const step of change.at.slice(0, -1)) node = node[step] = own(node[step]);
      if (change.put) {
        node[key] = own(node[key]);
        node[key].splice(change.from, change.cut, ...change.put);
      } else if ('value' in change) node[key] = change.value;
      else delete node[key];
    }
    return after;
  }

  function receive(input) {
    let message = input;
    if (typeof input === 'string') {
      try {
        message = JSON.parse(input);
      } catch (error) {
        return false;
      }
    }
    if (!message || typeof message.type !== 'string') return false;
    if (message.type === 'patch') {
      if (!state) return false;
      message = { type: 'state', state: patched(state, message.changes) };
    }
    if (message.type === 'state') state = message.state;
    if (message.type === 'result' && pending.has(message.id)) {
      const waiter = pending.get(message.id);
      pending.delete(message.id);
      if (message.ok) waiter.resolve(message.value);
      else waiter.reject(message.error || { message: 'failed' });
    }
    const set = listeners.get(message.type);
    if (set) set.forEach((handler) => handler(message));
    return true;
  }

  root.orbweave = { send, invoke, fire, on, receive };
})(globalThis);
