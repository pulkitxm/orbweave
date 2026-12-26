(function (root) {
  'use strict';

  const doc = root.document;
  const Icons = root.OrbIcons;
  const Format = root.OrbFormat;
  const bridge = root.orbweave;

  const PANES = [
    { id: 'history', title: 'History', icon: 'history' },
    { id: 'downloads', title: 'Downloads', icon: 'download' },
    { id: 'reading', title: 'Reading list', icon: 'file' },
    { id: 'archive', title: 'Archive', icon: 'archive' },
  ];
  const SOURCES = {
    history: { command: 'history.search', search: 'Search history', render: renderHistory },
    reading: { command: 'reading.list', search: 'Search reading list', render: renderReading },
    archive: { command: 'archive.search', search: 'Search archived tabs', render: renderArchive },
  };
  const CLEAR = { history: 'Delete all history', downloads: 'Clear list' };
  const DEBOUNCE = 120;

  const view = { state: null, pane: 'history', links: new Map(), query: '', timer: 0, seq: 0, title: null, field: null, list: null };

  function fill(node, list) {
    node.replaceChildren(...list.filter((child) => child != null && child !== false));
  }

  function h(tag, props, children) {
    const node = doc.createElement(tag);
    for (const key of Object.keys(props || {})) {
      const value = props[key];
      if (value == null || value === false) continue;
      if (key === 'class') node.className = value;
      else if (key === 'text') node.textContent = value;
      else if (key === 'icon') node.appendChild(Icons.icon(doc, value));
      else if (key.startsWith('on') && typeof value === 'function') node.addEventListener(key.slice(2), value);
      else node.setAttribute(key, value === true ? '' : value);
    }
    for (const child of [].concat(children || [])) {
      if (child != null && child !== false) node.appendChild(typeof child === 'string' ? doc.createTextNode(child) : child);
    }
    return node;
  }

  function iconButton(icon, label, onclick) {
    return h('button', { class: 'icon-btn', type: 'button', 'aria-label': label, title: label, icon, onclick });
  }

  function run(command, args) {
    return bridge.invoke(command, args || {}).catch((error) => {
      setStatus((error && error.message) || 'That did not work');
      throw error;
    });
  }

  function setStatus(text) {
    view.status.textContent = text;
  }

  function spaceName(id) {
    const s = ((view.state && view.state.spaces) || []).find((x) => x.id === id);
    return s ? s.name : '';
  }

  function build() {
    Icons.install(doc);
    const nav = h('nav', { class: 'side-nav', 'aria-label': 'Library' });
    PANES.forEach((pane) => {
      const link = h('a', { href: '#' + pane.id, icon: pane.icon }, [h('span', { text: pane.title })]);
      view.links.set(pane.id, link);
      nav.appendChild(link);
    });
    view.title = h('h2', { id: 'title' });
    view.field = h('input', { type: 'search', class: 'search', 'aria-label': 'Search', spellcheck: 'false' });
    view.field.addEventListener('input', () => {
      view.query = view.field.value;
      schedule();
    });
    view.clear = h('button', { class: 'btn danger', type: 'button', onclick: clearAll });
    view.clear.addEventListener('blur', disarm);
    view.list = h('div', { role: 'region', 'aria-labelledby': 'title' });
    view.status = h('div', { class: 'status', role: 'status', 'aria-live': 'polite' });
    const side = h('div', { class: 'side' }, [h('h1', { text: 'Library' }), nav]);
    const content = h('div', { class: 'content' }, [h('div', { class: 'head' }, [view.title, view.clear]), view.field, view.status, view.list]);
    doc.body.appendChild(h('main', { class: 'layout', id: 'main' }, [side, content]));
    root.addEventListener('hashchange', fromHash);
    doc.addEventListener('visibilitychange', () => {
      if (doc.visibilityState === 'visible') load();
    });
  }

  function fromHash() {
    const id = (root.location.hash || '').replace(/^#/, '');
    select(PANES.some((p) => p.id === id) ? id : view.pane);
  }

  function select(id) {
    if (view.pane !== id) {
      view.field.value = '';
      view.query = '';
      view.list.replaceChildren();
    }
    view.pane = id;
    view.links.forEach((link, key) => {
      if (key === id) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    });
    view.title.textContent = PANES.find((pane) => pane.id === id).title;
    view.field.hidden = !SOURCES[id];
    if (SOURCES[id]) {
      view.field.placeholder = SOURCES[id].search;
      view.field.setAttribute('aria-label', SOURCES[id].search);
    }
    view.clear.hidden = !CLEAR[id];
    view.clear.classList.toggle('danger', id === 'history');
    disarm();
    setStatus('');
    load();
  }

  function disarm() {
    view.clear.dataset.confirm = 'false';
    view.clear.textContent = CLEAR[view.pane] || '';
  }

  function schedule() {
    root.clearTimeout(view.timer);
    view.timer = root.setTimeout(load, DEBOUNCE);
  }

  function load() {
    const seq = (view.seq += 1);
    const query = view.query.trim();
    if (view.pane === 'downloads') return renderDownloads();
    const source = SOURCES[view.pane];
    view.list.setAttribute('aria-busy', 'true');
    bridge
      .invoke(source.command, { query, limit: 200 })
      .then((value) => {
        if (seq !== view.seq) return;
        view.list.removeAttribute('aria-busy');
        source.render((value && value.entries) || [], query);
      })
      .catch((error) => {
        if (seq !== view.seq) return;
        view.list.removeAttribute('aria-busy');
        view.list.dataset.state = 'error';
        view.list.replaceChildren(h('div', { class: 'list empty' }, [h('b', { text: 'This list did not load' }), h('span', { text: (error && error.message) || 'Try again in a moment.' }), h('button', { class: 'btn', type: 'button', text: 'Retry', onclick: load })]));
      });
  }

  function show(rows) {
    fill(view.list, [h('div', { class: 'list' }, rows)]);
  }

  function empty(title, text, action) {
    return h('div', { class: 'list empty' }, [h('b', { text: title }), h('span', { text }), action || null]);
  }

  function renderHistory(entries, query) {
    view.list.dataset.state = entries.length ? 'content' : 'empty';
    if (!entries.length) {
      view.list.replaceChildren(query ? empty('No results for "' + query + '"', 'Try other words.', clearButton()) : empty('No history yet', 'Pages you visit show up here.'));
      return;
    }
    const now = Date.now();
    const days = new Map();
    for (const entry of entries) {
      const day = Format.day(entry.last_ms, now);
      days.set(day, (days.get(day) || []).concat(historyRow(entry)));
    }
    fill(view.list, Array.from(days, ([day, rows]) => h('div', { class: 'day' }, [h('h3', { text: day }), h('div', { class: 'list' }, rows)])));
  }

  function historyRow(entry) {
    return h('div', { class: 'item' }, [
      h('a', { class: 'item-main', href: entry.url, onclick: (event) => open(event, entry.url) }, [
        h('span', { class: 'item-title', text: entry.title || entry.url }),
        h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) }),
      ]),
      h('span', { class: 'item-meta tabular', text: [spaceName(entry.space), Format.time(entry.last_ms)].filter(Boolean).join(', ') }),
      iconButton('trash', 'Remove ' + (entry.title || entry.url) + ' from history', () => run('history.clear', { url: [entry.url] }).then(load).catch(() => {})),
    ]);
  }

  function renderReading(entries, query) {
    view.list.dataset.state = entries.length ? 'content' : 'empty';
    if (!entries.length) {
      view.list.replaceChildren(query ? empty('No results for "' + query + '"', 'Try other words.', clearButton()) : empty('Nothing saved yet', 'Pages you add to the reading list show up here.'));
      return;
    }
    const now = Date.now();
    show(entries.map((entry) =>
        h('div', { class: 'item', 'data-state': entry.read ? 'read' : 'unread' }, [
          h('a', { class: 'item-main', href: entry.url, onclick: (event) => openSaved(event, entry) }, [
            h('span', { class: 'item-title', text: entry.title || entry.url }),
            h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) }),
          ]),
          h('span', { class: 'item-meta tabular', text: Format.ago(entry.added_ms, now) + (spaceName(entry.space) ? ', ' + spaceName(entry.space) : '') }),
          h('button', { class: 'btn', type: 'button', text: entry.read ? 'Mark unread' : 'Mark read', onclick: () => mark(entry, entry.read ? 'unread' : 'read') }),
          iconButton('trash', 'Remove ' + (entry.title || entry.url) + ' from the reading list', () => run('reading.remove', { item: entry.item }).then(load).catch(() => {})),
        ]),
      ),
    );
  }

  function mark(entry, state) {
    return run('reading.mark', { item: entry.item, state }).then(load).catch(() => {});
  }

  function openSaved(event, entry) {
    event.preventDefault();
    run('tab.open', { url: entry.url, space: entry.space, background: false, waitUntil: 'none' })
      .then(() => mark(entry, 'read'))
      .catch(() => {});
  }

  function renderArchive(entries, query) {
    view.list.dataset.state = entries.length ? 'content' : 'empty';
    if (!entries.length) {
      view.list.replaceChildren(query ? empty('No results for "' + query + '"', 'Try other words.', clearButton()) : empty('No archived tabs', 'Tabs you close from Today, and idle ones, are kept here.'));
      return;
    }
    const now = Date.now();
    show(entries.map((entry) =>
        h('div', { class: 'item' }, [
          h('span', { class: 'item-main' }, [h('span', { class: 'item-title', text: entry.title || entry.url }), h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) })]),
          h('span', { class: 'item-meta tabular', text: Format.ago(entry.archived_ms, now) }),
          h('button', { class: 'btn', type: 'button', text: 'Restore', onclick: () => run('archive.restore', { entry: entry.entry }).then(() => setStatus('Tab restored')).then(load).catch(() => {}) }),
        ]),
      ),
    );
  }

  function renderDownloads() {
    const list = (view.state && view.state.downloads) || [];
    view.list.dataset.state = list.length ? 'content' : 'empty';
    if (!list.length) {
      view.list.replaceChildren(empty('No downloads yet', 'Files you download show up here.'));
      return;
    }
    const now = Date.now();
    show(list.map((d) => {
        const actions = [];
        if (d.state === 'done') {
          actions.push(h('button', { class: 'btn', type: 'button', text: 'Open', onclick: () => run('download.open', { download: d.download }).catch(() => {}) }));
          actions.push(h('button', { class: 'btn', type: 'button', text: 'Show in folder', onclick: () => run('download.reveal', { download: d.download }).catch(() => {}) }));
        }
        if (d.state === 'failed') actions.push(h('button', { class: 'btn', type: 'button', text: 'Retry', onclick: () => run('download.retry', { download: d.download }).catch(() => {}) }));
        const fraction = Format.fraction(d.received, d.total);
        return h('div', { class: 'item', 'data-state': d.state }, [
          h('span', { class: 'item-icon', icon: d.state === 'failed' ? 'warning' : 'file', 'aria-hidden': 'true' }),
          h('span', { class: 'item-main' }, [
            h('span', { class: 'item-title', title: d.name, text: Format.middle(d.name, 60) }),
            d.state === 'in_progress' ? h('progress', { max: '1', value: fraction == null ? null : String(fraction), 'aria-label': 'Downloading ' + d.name }) : null,
            h('span', { class: 'item-sub tabular', text: (d.state === 'failed' ? 'Failed: ' : '') + Format.downloadCaption(d, now) }),
          ]),
          h('span', { class: 'item-actions' }, actions),
        ]);
      }),
    );
  }

  function clearButton() {
    return h('button', {
      class: 'btn',
      type: 'button',
      text: 'Clear search',
      onclick: () => {
        view.field.value = '';
        view.query = '';
        load();
        view.field.focus();
      },
    });
  }

  function open(event, url) {
    event.preventDefault();
    run('tab.open', { url, background: false }).catch(() => {});
  }

  function clearAll() {
    if (view.pane === 'downloads') {
      run('downloads.clear', {}).then(() => setStatus('Download list cleared')).catch(() => {});
      return;
    }
    if (view.clear.dataset.confirm !== 'true') {
      view.clear.dataset.confirm = 'true';
      view.clear.textContent = 'Delete all history now';
      return;
    }
    disarm();
    run('history.clear', {})
      .then((value) => setStatus('History deleted: ' + ((value && value.removed) || 0) + ' visits'))
      .then(load)
      .catch(() => {});
  }

  const applyMotion = root.OrbTheme.watchMotion(
    doc,
    () => (view.state && view.state.settings && view.state.settings.appearance && view.state.settings.appearance.motion) || 'system',
  );

  function start() {
    build();
    fromHash();
    bridge.on('state', (message) => {
      view.state = message.state;
      applyMotion();
      if (view.pane === 'downloads') renderDownloads();
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbLibraryPage = { start, view };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
