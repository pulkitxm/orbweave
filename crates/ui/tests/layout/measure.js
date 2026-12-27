(function (root) {
  'use strict';

  const CONTROLS = 'button, input, select, textarea, a, summary, [role="treeitem"], [role="option"]';
  const OVERLAYS = '.menu, .palette, .dialog, .peek-card, .downloads, .prompts.floating, .toast';
  const LAYERS = '.menu, .palette, .dialog, .peek-card, .downloads, .prompts.floating, .sidebar, .lane, .toasts, .quick-bar, .skip';
  const LEAST = { mouse: 24, touch: 44 };
  const SLACK = 1;

  let styles = new Map();
  let rects = new Map();

  function kept(store, node, read) {
    if (!store.has(node)) store.set(node, read());
    return store.get(node);
  }

  function styleOf(node) {
    return kept(styles, node, () => {
      const { display, position, overflowX, overflowY, textOverflow } = getComputedStyle(node);
      return { display, position, overflowX, overflowY, textOverflow };
    });
  }

  function rectOf(node) {
    return kept(rects, node, () => node.getBoundingClientRect());
  }

  function name(node) {
    const text = (node.getAttribute('aria-label') || node.textContent || '').trim().slice(0, 32);
    const own = node.tagName.toLowerCase() + (typeof node.className === 'string' && node.className ? '.' + node.className.split(' ').join('.') : '');
    return own + (text ? ' "' + text + '"' : '');
  }

  function shown(node) {
    return node.checkVisibility({ contentVisibilityAuto: true, visibilityProperty: true }) && !node.closest('.visually-hidden, svg');
  }

  function scrolls(style, axis) {
    return ['auto', 'scroll'].includes(style['overflow' + axis]);
  }

  function clips(style, axis) {
    return style['overflow' + axis] !== 'visible';
  }

  function box(rect) {
    return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
  }

  function meet(a, b) {
    return { left: Math.max(a.left, b.left), top: Math.max(a.top, b.top), right: Math.min(a.right, b.right), bottom: Math.min(a.bottom, b.bottom) };
  }

  function empty(area) {
    return area.right - area.left <= SLACK || area.bottom - area.top <= SLACK;
  }

  function around(node, app) {
    const out = [];
    let at = node;
    for (;;) {
      const position = styleOf(at).position;
      if (position === 'fixed') return out;
      let next = at.parentElement;
      if (position === 'absolute') while (next && next !== app && styleOf(next).position === 'static') next = next.parentElement;
      if (!next || next === app) return out;
      out.push(next);
      at = next;
    }
  }

  function visibleArea(node, app) {
    let area = box(rectOf(node));
    for (const parent of around(node, app)) {
      const style = styleOf(parent);
      const rect = rectOf(parent);
      if (clips(style, 'X')) area = meet(area, { left: rect.left, right: rect.right, top: -Infinity, bottom: Infinity });
      if (clips(style, 'Y')) area = meet(area, { left: -Infinity, right: Infinity, top: rect.top, bottom: rect.bottom });
    }
    return area;
  }

  function hasText(node) {
    return Array.from(node.childNodes).some((child) => child.nodeType === 3 && child.data.trim());
  }

  function extent(node) {
    if (!hasText(node)) return box(rectOf(node));
    const range = node.ownerDocument.createRange();
    range.selectNodeContents(node);
    const style = styleOf(node);
    const rect = range.getBoundingClientRect();
    const own = rectOf(node);
    if (style.textOverflow === 'ellipsis' && clips(style, 'X')) return { left: own.left, right: own.right, top: rect.top, bottom: rect.bottom };
    return box(rect);
  }

  function escapes(node, app, problems) {
    const inner = extent(node);
    const parents = (hasText(node) ? [node] : []).concat(around(node, app));
    let free = { X: false, Y: false };
    for (const parent of parents) {
      const style = styleOf(parent);
      const rect = rectOf(parent);
      const cut = parent !== node && styleOf(node).display === 'inline' && style.textOverflow === 'ellipsis' && clips(style, 'X');
      free = { X: free.X || cut || scrolls(style, 'X'), Y: free.Y || scrolls(style, 'Y') };
      const past = [];
      if (!free.X && (inner.left < rect.left - SLACK || inner.right > rect.right + SLACK)) past.push('sideways');
      const lines = hasText(node) && parent === node;
      if (!free.Y && !lines && (inner.top < rect.top - SLACK || inner.bottom > rect.bottom + SLACK)) past.push('down');
      if (past.length) return problems.push(name(node) + ' runs ' + past.join(' and ') + ' past ' + name(parent));
      if (free.X && free.Y) return undefined;
    }
    return undefined;
  }

  function reachable(control, app, least) {
    const parents = around(control, app);
    return !parents.some((parent) => {
      const style = styleOf(parent);
      return (scrolls(style, 'Y') || scrolls(style, 'X')) && (parent.clientHeight < least || parent.clientWidth < least);
    });
  }

  function containment(app, nodes, problems) {
    for (const node of nodes) {
      if (node.matches('.resizer, .url-progress, .swatch, .icon, .switch input') || node.closest('.panes')) continue;
      escapes(node, app, problems);
    }
  }

  function targets(app, controls, least, problems) {
    for (const control of controls) {
      const rect = rectOf(control);
      if (rect.width < least - 0.5 || rect.height < least - 0.5) problems.push(name(control) + ' is ' + Math.round(rect.width) + ' by ' + Math.round(rect.height));
      if (!reachable(control, app, least)) problems.push(name(control) + ' sits in a scroll area too small to show it');
    }
  }

  function overlaps(app, controls, problems) {
    const areas = controls.map((control) => ({ control, layer: control.closest(LAYERS), area: visibleArea(control, app) })).filter((entry) => !empty(entry.area));
    areas.sort((a, b) => a.area.top - b.area.top);
    areas.forEach((one, at) => {
      for (let next = at + 1; next < areas.length && areas[next].area.top < one.area.bottom; next += 1) {
        const other = areas[next];
        if (one.layer !== other.layer || one.control.contains(other.control) || other.control.contains(one.control)) continue;
        if (one.control.matches('.space-btn') && other.control.matches('.space-btn')) continue;
        if (!empty(meet(one.area, other.area))) problems.push(name(one.control) + ' overlaps ' + name(other.control));
      }
    });
  }

  function insideWindow(view, app, problems) {
    for (const overlay of app.querySelectorAll(OVERLAYS)) {
      if (!shown(overlay)) continue;
      const rect = rectOf(overlay);
      if (rect.left < 0 || rect.top < 0 || rect.right > view.innerWidth || rect.bottom > view.innerHeight) {
        problems.push(name(overlay) + ' leaves the window: ' + [rect.left, rect.top, rect.right, rect.bottom].map(Math.round));
      }
    }
  }

  function sidewaysScroll(view, nodes, problems) {
    const page = view.document.scrollingElement;
    if (page.scrollWidth > view.innerWidth) problems.push('the window scrolls sideways');
    for (const node of nodes.filter((node) => !node.matches('.spaces'))) {
      const style = styleOf(node);
      if (!node.matches('input') && scrolls(style, 'X') && node.scrollWidth > node.clientWidth) problems.push(name(node) + ' scrolls sideways');
      if (node.scrollLeft && !node.matches('input')) problems.push(name(node) + ' is scrolled sideways');
    }
  }

  function check(view) {
    styles = new Map();
    rects = new Map();
    const app = view.document.getElementById('app') || view.document.body;
    const nodes = Array.from(app.querySelectorAll('*')).filter(shown);
    const controls = nodes.filter((node) => node.matches(CONTROLS));
    const problems = [];
    containment(app, nodes, problems);
    targets(app, controls, LEAST[view.document.documentElement.dataset.pointer || 'mouse'], problems);
    overlaps(app, controls, problems);
    insideWindow(view, app, problems);
    sidewaysScroll(view, nodes, problems);
    return Array.from(new Set(problems));
  }

  function snapshot(view) {
    const places = new Map();
    const landmarks = CONTROLS + ', .sidebar > *, .section-label, .title, .url-icon, .favicon, .agent-row, .download, .prompt, .palette, .menu, .find-bar, .agent-bar, .pane, .panes';
    for (const node of view.document.getElementById('app').querySelectorAll(landmarks)) {
      if (!shown(node)) continue;
      const rect = node.getBoundingClientRect();
      const sizes = node.matches('.title, .section-label, input') ? [] : [rect.width, rect.height];
      places.set(node, { name: name(node), at: [rect.left, rect.top].concat(sizes).map((n) => Math.round(n * 10) / 10) });
    }
    return places;
  }

  function shifts(before, after) {
    const out = [];
    for (const [node, place] of before) {
      const next = after.get(node);
      if (next && String(next.at) !== String(place.at)) out.push(place.name + ' moved from ' + place.at + ' to ' + next.at);
    }
    return out;
  }

  root.LayoutMeasure = { check, snapshot, shifts, shown, name };
})(globalThis);
