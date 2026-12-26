(function (root) {
  'use strict';

  function signature(value) {
    if (value === null || typeof value !== 'object') return JSON.stringify(value);
    if (Array.isArray(value)) return '[' + value.map(signature).join(',') + ']';
    const keys = Object.keys(value).sort();
    return '{' + keys.map((k) => JSON.stringify(k) + ':' + signature(value[k])).join(',') + '}';
  }

  function diffKeyed(previous, next) {
    const before = new Map();
    previous.forEach((item, index) => before.set(item.key, { item, index }));
    const seen = new Set();
    const added = [];
    const changed = [];
    const moved = [];
    next.forEach((item, index) => {
      seen.add(item.key);
      const old = before.get(item.key);
      if (!old) {
        added.push(item.key);
        return;
      }
      if (old.item.sig !== item.sig) changed.push(item.key);
      if (old.index !== index) moved.push(item.key);
    });
    const removed = previous.filter((item) => !seen.has(item.key)).map((item) => item.key);
    return { added, removed, changed, moved, same: !added.length && !removed.length && !changed.length && !moved.length };
  }

  function withSignatures(items, pick) {
    for (const item of items) {
      item.sig = undefined;
      item.sig = pick ? signature(pick(item)) : JSON.stringify(item);
    }
    return items;
  }

  function createKeyedList(container, create, update) {
    const nodes = new Map();
    let previous = [];
    function apply(next, place) {
      const delta = diffKeyed(previous, next);
      for (const key of delta.removed) {
        const node = nodes.get(key);
        if (node) node.remove();
        nodes.delete(key);
      }
      const changed = new Set(delta.changed);
      const before = new Map(previous.map((p) => [p.key, p]));
      let cursor = place ? null : container.firstChild;
      next.forEach((item, index) => {
        let node = nodes.get(item.key);
        if (!node) {
          node = create(item);
          nodes.set(item.key, node);
          update(node, item, null);
        } else if (changed.has(item.key)) {
          update(node, item, before.get(item.key) || null);
        }
        if (place) {
          place(node, item, index);
          if (node.parentNode !== container) container.appendChild(node);
        } else {
          if (node !== cursor) container.insertBefore(node, cursor);
          else cursor = cursor.nextSibling;
        }
      });
      previous = next;
      return delta;
    }
    return { apply, node: (key) => nodes.get(key), clear: () => apply([]) };
  }

  root.OrbDiff = { signature, diffKeyed, withSignatures, createKeyedList };
})(globalThis);
