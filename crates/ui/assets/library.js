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
    history: { command: 'history.search', order: 'recent', search: 'Search history', title: 'No history yet', text: 'Pages you visit show up here.', key: keyOf, row: historyRow, day: (entry) => entry.last_ms },
    reading: { command: 'reading.list', search: 'Search reading list', title: 'Nothing saved yet', text: 'Pages you add to the reading list show up here.', key: (entry) => entry.item, row: readingRow },
    archive: { command: 'archive.search', search: 'Search archived tabs', title: 'No archived tabs', text: 'Tabs you close from Today, and idle ones, are kept here.', key: (entry) => entry.entry, row: archiveRow },
  };
  const CLEAR = { history: 'Delete all history', downloads: 'Clear list' };
  const DEBOUNCE = 120;
  const PAGE = 500;
  const BLOCK = 25;
  const ROW_HEIGHT = 57;
  const NEAR = '1500px';
  const FAR = '6000px';

  const view = { state: null, pane: 'history', links: new Map(), query: '', timer: 0, seq: 0, title: null, field: null, list: null, log: null, rows: null, more: null, names: '', asked: false, downloads: { shape: '', rows: [] } };

  function createLog(source) {
    return { source: source || SOURCES.history, query: '', days: [], seen: new Set(), count: 0, done: false, loading: false, rowHeight: 0 };
  }

  function keyOf(entry) {
    return entry.space + ' ' + entry.url;
  }

  function place(log, entries, now) {
    const touched = new Set();
    for (const entry of entries) {
      const key = log.source.key(entry);
      if (log.seen.has(key)) continue;
      log.seen.add(key);
      log.count += 1;
      const at = log.source.day ? log.source.day(entry) : null;
      const start = at == null ? null : new Date(at).setHours(0, 0, 0, 0);
      let day = log.days[log.days.length - 1];
      if (!day || day.start !== start) {
        const label = at == null ? '' : Format.day(at, now);
        if (!day || day.label !== label) log.days.push((day = { label, start, blocks: [], node: null, list: null }));
      }
      let block = day.blocks[day.blocks.length - 1];
      if (!block || block.entries.length >= BLOCK) day.blocks.push((block = { day, entries: [], node: null, shown: false }));
      block.entries.push(entry);
      touched.add(block);
    }
    return touched;
  }

  function allBlocks(log) {
    return log ? log.days.flatMap((day) => day.blocks) : [];
  }

  function shownKeys() {
    return view.log ? allBlocks(view.log).flatMap((block) => block.entries.map(view.log.source.key)) : listItems().map((item) => item.dataset.key);
  }

  function older(log, fresh) {
    if (!log || fresh.length < PAGE) return [];
    const oldest = fresh[fresh.length - 1].last_ms;
    return allBlocks(log).flatMap((block) => block.entries.filter((entry) => entry.last_ms < oldest));
  }

  function withoutUrl(log, url) {
    const touched = new Set();
    for (const block of allBlocks(log)) {
      const kept = block.entries.filter((entry) => entry.url !== url);
      if (kept.length === block.entries.length) continue;
      block.entries.filter((entry) => entry.url === url).forEach((entry) => log.seen.delete(keyOf(entry)));
      log.count -= block.entries.length - kept.length;
      block.entries = kept;
      touched.add(block);
    }
    for (const day of log.days) day.blocks = day.blocks.filter((block) => block.entries.length);
    log.days = log.days.filter((day) => day.blocks.length);
    return touched;
  }

  function countText(count, done) {
    return count === 0 ? 'No results' : (done ? count : count + ' or more') + (count === 1 && done ? ' result' : ' results');
  }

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
    view.status.replaceChildren();
    Format.tell(view.status, text);
  }

  function say(text) {
    view.said.replaceChildren();
    root.setTimeout(() => Format.tell(view.said, text), 50);
  }

  function controls(item) {
    return Array.from(item.querySelectorAll('a, button'));
  }

  function listItems() {
    return Array.from(view.list.querySelectorAll('.item'));
  }

  function heldFocus() {
    const node = doc.activeElement;
    const item = view.list.contains(node) ? node.closest('.item') : null;
    return item ? { key: item.dataset.key, at: shownKeys().indexOf(item.dataset.key), control: controls(item).indexOf(node) } : null;
  }

  function restoreFocus(held) {
    if (!held) return;
    const keys = shownKeys();
    const key = keys.includes(held.key) ? held.key : keys[Math.min(held.at, keys.length - 1)];
    const hidden = allBlocks(view.log).find((block) => !block.shown && block.entries.some((entry) => view.log.source.key(entry) === key));
    if (hidden) showBlock(hidden);
    const item = listItems().find((node) => node.dataset.key === key);
    const choices = item ? controls(item) : [];
    const node = choices[Math.min(held.control, choices.length - 1)] || (view.field.hidden ? view.title : view.field);
    node.focus({ preventScroll: node.isConnected && !!item });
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
    view.title = h('h2', { id: 'title', tabindex: '-1' });
    view.field = h('input', { type: 'search', class: 'search', 'aria-label': 'Search', spellcheck: 'false' });
    view.field.addEventListener('input', () => {
      view.query = view.field.value;
      schedule();
    });
    view.clear = h('button', { class: 'btn danger', type: 'button', onclick: clearAll });
    view.clear.addEventListener('blur', disarm);
    view.list = h('div', { role: 'region', 'aria-labelledby': 'title' });
    view.status = h('div', { class: 'status', role: 'status', 'aria-live': 'polite' });
    view.said = h('div', { class: 'visually-hidden', role: 'status', 'aria-live': 'polite' });
    view.end = h('div');
    view.rows = new root.IntersectionObserver(recycle, { rootMargin: NEAR });
    view.more = new root.IntersectionObserver((seen) => seen.some((one) => one.isIntersecting) && loadMore(), { rootMargin: FAR });
    const side = h('div', { class: 'side' }, [h('h1', { text: 'Library' }), nav]);
    const content = h('div', { class: 'content' }, [h('div', { class: 'head' }, [view.title, view.clear]), view.field, view.status, view.said, view.list, view.end]);
    doc.body.appendChild(h('button', { class: 'btn skip', type: 'button', text: 'Skip to content', onclick: () => view.title.focus() }));
    doc.body.appendChild(h('main', { class: 'page', id: 'main' }, [h('div', { class: 'layout' }, [side, content])]));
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
      dropLog();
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
    view.asked = true;
    view.timer = root.setTimeout(load, DEBOUNCE);
  }

  function load() {
    const seq = (view.seq += 1);
    const query = view.query.trim();
    if (view.pane === 'downloads') return renderDownloads();
    const source = SOURCES[view.pane];
    const before = view.log && view.log.query === query ? view.log : null;
    view.list.setAttribute('aria-busy', 'true');
    fetchPages(source, query, before && !source.day ? before.count : PAGE)
      .then(({ entries, done }) => {
        if (seq !== view.seq) return;
        const held = heldFocus();
        view.list.removeAttribute('aria-busy');
        renderLog(source, entries, query, done);
        restoreFocus(held);
        if (view.asked && query) say(countText(entries.length, done));
        view.asked = false;
      })
      .catch((error) => {
        if (seq !== view.seq) return;
        view.list.removeAttribute('aria-busy');
        view.list.dataset.state = 'error';
        dropLog();
        view.list.replaceChildren(h('div', { class: 'list empty', role: 'alert' }, [h('b', { text: 'This list did not load' }), h('span', { text: (error && error.message) || 'Try again in a moment.' }), h('button', { class: 'btn', type: 'button', text: 'Retry', onclick: load })]));
      });
  }

  function fetchPages(source, query, wanted, loaded, skipped) {
    const entries = loaded || [];
    return bridge.invoke(source.command, pageOf(source, query, entries.length + (skipped || 0))).then((value) => {
      const fresh = (value && value.entries) || [];
      const all = entries.concat(fresh);
      const done = fresh.length < PAGE;
      return done || all.length >= wanted ? { entries: all, done } : fetchPages(source, query, wanted, all);
    });
  }

  function pageOf(source, query, offset) {
    return Object.assign({ query, limit: PAGE, offset }, source.order ? { order: source.order } : {});
  }

  function show(rows) {
    fill(view.list, [h('div', { class: 'list', role: 'list', 'aria-labelledby': 'title' }, rows)]);
  }

  function empty(title, text, action) {
    return h('div', { class: 'list empty' }, [h('b', { text: title }), h('span', { text }), action || null]);
  }

  function renderLog(source, entries, query, done) {
    view.list.dataset.state = entries.length ? 'content' : 'empty';
    const before = view.log && view.log.query === query ? view.log : null;
    const kept = source.day ? older(before, entries) : [];
    const top = root.scrollY;
    dropLog();
    if (!entries.length) {
      view.list.replaceChildren(query ? empty('No results for "' + query + '"', 'Try other words.', clearButton()) : empty(source.title, source.text));
      return;
    }
    view.log = createLog(source);
    view.log.query = query;
    view.log.done = done;
    view.list.replaceChildren();
    showPlaced(place(view.log, entries.concat(kept), Date.now()));
    if (before) backTo(top);
    view.more.observe(view.end);
  }

  function backTo(top) {
    root.scrollTo(0, top);
    const near = allBlocks(view.log).filter((block) => {
      const rect = block.node.getBoundingClientRect();
      return !block.shown && rect.bottom > 0 && rect.top < root.innerHeight;
    });
    near.forEach(showBlock);
  }

  function dropLog() {
    view.rows.disconnect();
    view.more.disconnect();
    view.log = null;
  }

  function loadMore() {
    const log = view.log;
    if (!log || log.done || log.loading) return;
    log.loading = true;
    fetchPages(log.source, log.query, 0, null, log.count)
      .then(({ entries, done }) => {
        if (log !== view.log) return;
        log.done = done;
        log.loading = false;
        showPlaced(place(log, entries, Date.now()));
        if (done) sizeLast();
        view.more.unobserve(view.end);
        view.more.observe(view.end);
      })
      .catch(() => {
        log.loading = false;
        if (log === view.log) setStatus('The rest of the list did not load');
      });
  }

  function showPlaced(touched) {
    for (const block of touched) {
      const day = block.day;
      if (!day.node) {
        day.list = h('div', Object.assign({ class: 'list', role: 'list' }, day.label ? { 'aria-label': day.label } : { 'aria-labelledby': 'title' }));
        day.node = h('div', { class: 'day' }, [day.label ? h('h3', { text: day.label }) : null, day.list]);
        view.list.appendChild(day.node);
      }
      if (!block.node) {
        block.node = h('div', { class: 'block' });
        day.list.appendChild(block.node);
        view.rows.observe(block.node);
      }
      if (block.shown || !view.log.rowHeight) showBlock(block);
      else block.node.style.height = block.entries.length * view.log.rowHeight + 'px';
    }
  }

  function sizeOf(day) {
    return view.log.done || day !== view.log.days[view.log.days.length - 1] ? lengthOf(day.blocks) : -1;
  }

  function lengthOf(blocks) {
    return blocks.reduce((sum, one) => sum + one.entries.length, 0);
  }

  function sizeLast() {
    const day = view.log.days[view.log.days.length - 1];
    const size = String(sizeOf(day));
    day.node.querySelectorAll('.item').forEach((item) => item.setAttribute('aria-setsize', size));
  }

  function showBlock(block) {
    const { day, node, entries } = block;
    const first = lengthOf(day.blocks.slice(0, day.blocks.indexOf(block)));
    const size = sizeOf(day);
    if (node.offsetHeight) node.style.height = node.offsetHeight + 'px';
    fill(node, entries.map((entry, at) => row(entry, first + at + 1, size)));
    node.getBoundingClientRect();
    node.style.height = '';
    block.shown = true;
    if (!view.log.rowHeight) view.log.rowHeight = node.offsetHeight / entries.length || ROW_HEIGHT;
  }

  function count(day) {
    day.blocks.filter((block) => block.shown).forEach(showBlock);
  }

  function row(entry, position, size) {
    return h('div', { class: 'item', role: 'listitem', 'aria-posinset': String(position), 'aria-setsize': String(size), 'data-key': view.log.source.key(entry), 'data-state': 'read' in entry ? (entry.read ? 'read' : 'unread') : null }, view.log.source.row(entry));
  }

  function recycle(seen) {
    const blocks = new Map(allBlocks(view.log).map((block) => [block.node, block]));
    for (const one of seen) {
      const block = blocks.get(one.target);
      if (!block || block.shown === one.isIntersecting) continue;
      if (one.isIntersecting) showBlock(block);
      else if (!block.node.contains(doc.activeElement)) {
        block.shown = false;
        block.node.style.height = one.boundingClientRect.height + 'px';
        block.node.replaceChildren();
      }
    }
  }

  function nameSpaces() {
    const names = JSON.stringify(((view.state && view.state.spaces) || []).map((s) => [s.id, s.name]));
    if (view.names === names) return;
    view.names = names;
    const held = heldFocus();
    allBlocks(view.log).filter((block) => block.shown).forEach(showBlock);
    restoreFocus(held);
  }

  function removeVisits(entry) {
    run('history.clear', { url: [entry.url] })
      .then(() => {
        if (!view.log) return load();
        const held = heldFocus();
        const touched = withoutUrl(view.log, entry.url);
        for (const block of touched) {
          if (!block.entries.length) {
            view.rows.unobserve(block.node);
            block.node.remove();
          }
          if (!block.day.blocks.length) block.day.node.remove();
        }
        for (const day of new Set(Array.from(touched, (block) => block.day))) count(day);
        say('Removed ' + (entry.title || entry.url));
        if (!view.log.count) load();
        restoreFocus(held);
      })
      .catch(() => {});
  }

  function historyRow(entry) {
    return [
      h('a', { class: 'item-main', href: entry.url, onclick: (event) => open(event, entry.url) }, [
        h('span', { class: 'item-title', dir: 'auto', text: entry.title || entry.url }),
        h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) }),
      ]),
      h('span', { class: 'item-meta tabular', text: [spaceName(entry.space), Format.time(entry.last_ms)].filter(Boolean).join(', ') }),
      iconButton('trash', 'Remove ' + (entry.title || entry.url) + ' from history', () => removeVisits(entry)),
    ];
  }

  function readingRow(entry) {
    return [
      h('a', { class: 'item-main', href: entry.url, onclick: (event) => openSaved(event, entry) }, [
        h('span', { class: 'item-title', dir: 'auto', text: entry.title || entry.url }),
        h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) }),
      ]),
      h('span', { class: 'item-meta tabular', text: Format.ago(entry.added_ms, Date.now()) + (spaceName(entry.space) ? ', ' + spaceName(entry.space) : '') }),
      h('button', { class: 'btn', type: 'button', text: entry.read ? 'Mark unread' : 'Mark read', 'aria-label': (entry.read ? 'Mark unread: ' : 'Mark read: ') + (entry.title || entry.url), onclick: () => mark(entry, entry.read ? 'unread' : 'read') }),
      iconButton('trash', 'Remove ' + (entry.title || entry.url) + ' from the reading list', () => run('reading.remove', { item: entry.item }).then(() => say('Removed ' + (entry.title || entry.url))).then(load).catch(() => {})),
    ];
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

  function archiveRow(entry) {
    return [
      h('span', { class: 'item-main' }, [h('span', { class: 'item-title', dir: 'auto', text: entry.title || entry.url }), h('span', { class: 'item-sub', text: Format.displayUrl(entry.url) })]),
      h('span', { class: 'item-meta tabular', text: Format.ago(entry.archived_ms, Date.now()) }),
      h('button', { class: 'btn', type: 'button', text: 'Restore', 'aria-label': 'Restore ' + (entry.title || entry.url), onclick: () => run('archive.restore', { entry: entry.entry }).then(() => setStatus('Tab restored')).then(load).catch(() => {}) }),
    ];
  }

  function renderDownloads() {
    const list = (view.state && view.state.downloads) || [];
    view.list.dataset.state = list.length ? 'content' : 'empty';
    if (!list.length) {
      view.list.replaceChildren(empty('No downloads yet', 'Files you download show up here.'));
      return;
    }
    const shape = JSON.stringify(list.map((d) => [d.download, d.state, d.name]));
    if (view.downloads.shape !== shape || !view.list.querySelector('.item')) {
      const held = heldFocus();
      view.downloads.shape = shape;
      show(list.map(downloadRow));
      restoreFocus(held);
    }
    const now = Date.now();
    listItems().forEach((node, at) => updateDownload(node, list[at], now));
  }

  function downloadRow(d) {
    const actions = [];
    if (d.state === 'done') {
      actions.push(h('button', { class: 'btn', type: 'button', text: 'Open', 'aria-label': 'Open ' + d.name, onclick: () => run('download.open', { download: d.download }).catch(() => {}) }));
      actions.push(h('button', { class: 'btn', type: 'button', text: 'Show in folder', 'aria-label': 'Show in folder: ' + d.name, onclick: () => run('download.reveal', { download: d.download }).catch(() => {}) }));
    }
    if (d.state === 'failed') actions.push(h('button', { class: 'btn', type: 'button', text: 'Retry', 'aria-label': 'Retry ' + d.name, onclick: () => run('download.retry', { download: d.download }).catch(() => {}) }));
    return h('div', { class: 'item', role: 'listitem', 'data-key': d.download, 'data-state': d.state }, [
      h('span', { class: 'item-icon', icon: d.state === 'failed' ? 'warning' : 'file', 'aria-hidden': 'true' }),
      h('span', { class: 'item-main' }, [
        h('span', { class: 'item-title', title: d.name, dir: 'auto', text: Format.middle(d.name, 60) }),
        d.state === 'in_progress' ? h('progress', { max: '1', 'aria-label': 'Downloading ' + d.name }) : null,
        h('span', { class: 'item-sub tabular' }),
      ]),
      h('span', { class: 'item-actions' }, actions),
    ]);
  }

  function updateDownload(node, d, now) {
    const progress = node.querySelector('progress');
    const fraction = Format.fraction(d.received, d.total);
    if (progress && fraction == null) progress.removeAttribute('value');
    else if (progress) progress.value = fraction;
    const caption = node.querySelector('.item-sub');
    const text = (d.state === 'failed' ? 'Failed: ' : '') + Format.downloadCaption(d, now);
    if (caption.textContent !== text) caption.textContent = text;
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
      say('Press again to delete all history');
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
    applyMotion();
    build();
    fromHash();
    if (!view.field.hidden) view.field.focus();
    bridge.on('state', (message) => {
      view.state = message.state;
      applyMotion();
      nameSpaces();
      if (view.pane === 'downloads') renderDownloads();
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbLibraryPage = { start, view, SOURCES, createLog, place, older, withoutUrl, countText, allBlocks, PAGE, BLOCK };

  if (!doc) return;
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
