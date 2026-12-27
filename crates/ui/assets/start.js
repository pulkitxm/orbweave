(function (root) {
  'use strict';

  const doc = root.document;
  const Icons = root.OrbIcons;
  const Format = root.OrbFormat;
  const Palette = root.OrbPalette;
  const bridge = root.orbweave;

  const LIMIT = 8;

  const view = { state: null, reading: [], readingKey: null, shownKey: null, seq: 0, submitted: false };

  function holds(nodes, tab) {
    return (nodes || []).some((node) => (node.type === 'folder' ? holds(node.children, tab) : node.id === tab));
  }

  function spaceOf(state) {
    const spaces = (state && state.spaces) || [];
    const tab = state && state.page_tab;
    return (tab && spaces.find((s) => holds(s.pinned, tab) || holds(s.today, tab))) || spaces.find((s) => s.id === state.active_space) || null;
  }

  function target(state, query) {
    const space = spaceOf(state);
    return Palette.resolve(space ? Object.assign({}, state, { active_space: space.id }) : state, query);
  }

  function isWebPage(url) {
    return /^(https?|file):/i.test(url || '');
  }

  function favorites(state) {
    return ((state && state.favorites) || []).map((f) => ({ key: 'favorite:' + f.id, url: f.url, title: f.title || Format.displayUrl(f.url), favicon: f.favicon || null }));
  }

  function recent(state) {
    const space = spaceOf(state);
    return ((state && state.archive) || [])
      .filter((entry) => space && entry.space === space.id && isWebPage(entry.url))
      .slice(0, LIMIT)
      .map((entry) => ({ key: 'archive:' + entry.entry, entry: entry.entry, url: entry.url, title: entry.title || entry.url, favicon: entry.favicon || null, at: entry.archived_ms }));
  }

  function untouched(state) {
    return !!state && !(state.favorites || []).length && (state.spaces || []).every((space) => !(space.pinned || []).length && !(space.reading || []).length);
  }

  function unread(entries) {
    return entries.map((entry) => ({ key: 'reading:' + entry.item, item: entry.item, url: entry.url, title: entry.title || entry.url, at: entry.added_ms }));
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
      if (child != null && child !== false) node.appendChild(child);
    }
    return node;
  }

  function setStatus(text) {
    Format.tell(view.status, text);
  }

  function failed(error) {
    setStatus((error && error.message) || 'That did not work');
  }

  function go(url) {
    setStatus('');
    const tab = view.state && view.state.page_tab;
    if (tab) bridge.invoke('navigate', { url, tab, waitUntil: 'none', snapshot: false }).catch(failed);
    else bridge.invoke('tab.open', { url, background: false, waitUntil: 'none' }).catch(failed);
  }

  function submit(event) {
    event.preventDefault();
    view.submitted = true;
    openTyped();
  }

  function openTyped() {
    if (!view.submitted || !view.state) return;
    view.submitted = false;
    if (!view.field.value.trim()) return;
    const found = target(view.state, view.field.value);
    if (found) go(found.url);
    else setStatus('No search engine is set up');
  }

  function openFavorite(item) {
    go(item.url);
  }

  function openReading(item) {
    bridge.fire('reading.mark', { item: item.item, state: 'read' });
    go(item.url);
  }

  function restore(item) {
    bridge.invoke('archive.restore', { entry: item.entry }).catch(failed);
  }

  function letter(title) {
    return h('span', { class: 'favicon letter', 'aria-hidden': 'true', text: Format.initials(title).slice(0, 1) });
  }

  function favicon(item) {
    if (!/^(data:|https?:)/.test(item.favicon || '')) return letter(item.title);
    const image = h('img', { class: 'favicon', src: item.favicon, alt: '', referrerpolicy: 'no-referrer', draggable: 'false' });
    image.addEventListener('error', () => image.replaceWith(letter(item.title)));
    return image;
  }

  function link(item, className, open, children) {
    const onclick = (event) => {
      event.preventDefault();
      open(item);
    };
    return h('a', { class: className, href: item.url, title: item.title, 'data-key': item.key, onclick }, children);
  }

  function tile(item) {
    return h('li', {}, [link(item, 'tile', openFavorite, [favicon(item), h('span', { class: 'item-title', dir: 'auto', text: item.title })])]);
  }

  function row(open, icon) {
    return (item) =>
      h('li', { class: 'item' }, [
        icon ? favicon(item) : null,
        link(item, 'item-main', open, [h('span', { class: 'item-title', dir: 'auto', text: item.title }), h('span', { class: 'item-sub', text: Format.displayUrl(item.url) })]),
        h('span', { class: 'item-meta tabular', text: Format.ago(item.at, Date.now()) }),
      ]);
  }

  function offer() {
    return h('div', { class: 'section', id: 'import' }, [
      h('div', { class: 'card offer' }, [
        h('span', { class: 'item-main' }, [h('span', { class: 'item-title', text: 'Bring your bookmarks' }), h('span', { class: 'item-sub', text: 'From Arc, Brave, Chrome, Edge, Firefox or Safari' })]),
        h('a', { class: 'btn', href: 'orbweave://import', 'data-key': 'import', text: 'Import from another browser', onclick: openImport }),
      ]),
    ]);
  }

  function openImport(event) {
    event.preventDefault();
    go('orbweave://import');
  }

  function section(id, title, className, items, render) {
    if (!items.length) return null;
    return h('section', { class: 'section', id, 'aria-labelledby': id + '-title' }, [h('h2', { id: id + '-title', text: title }), h('ul', { class: className, role: 'list' }, items.map(render))]);
  }

  function render() {
    const shown = { empty: untouched(view.state), favorites: favorites(view.state), reading: unread(view.reading), recent: recent(view.state) };
    const key = JSON.stringify(shown);
    if (key === view.shownKey) return;
    view.shownKey = key;
    const focused = view.sections.contains(doc.activeElement) ? doc.activeElement.dataset.key : null;
    const sections = [
      shown.empty && offer(),
      section('favorites', 'Favorites', 'tiles', shown.favorites, tile),
      section('reading', 'Reading list', 'list', shown.reading, row(openReading, false)),
      section('recent', 'Recently closed', 'list', shown.recent, row(restore, true)),
    ];
    view.sections.replaceChildren(...sections.filter(Boolean));
    const again = focused && Array.from(view.sections.querySelectorAll('a')).find((node) => node.dataset.key === focused);
    if (again) again.focus();
    else if (focused) view.field.focus();
  }

  function loadReading() {
    const space = spaceOf(view.state);
    if (!space) return;
    const key = space.id + JSON.stringify(space.reading || []);
    if (key === view.readingKey) return;
    view.readingKey = key;
    const seq = (view.seq += 1);
    bridge
      .invoke('reading.list', { unread: true, space: space.id, limit: LIMIT })
      .then((value) => {
        if (seq !== view.seq) return;
        view.reading = (value && value.entries) || [];
        render();
      })
      .catch((error) => {
        if (seq !== view.seq) return;
        setStatus('The reading list did not load: ' + ((error && error.message) || 'try again in a moment'));
      });
  }

  function build() {
    Icons.install(doc);
    view.field = h('input', { type: 'search', placeholder: 'Search or enter address', 'aria-label': 'Search or enter address', autocomplete: 'off', spellcheck: 'false', enterkeyhint: 'go' });
    view.status = h('div', { class: 'status', role: 'status', 'aria-live': 'polite' });
    view.sections = h('div', { id: 'sections' });
    doc.body.appendChild(
      h('main', { class: 'column start', id: 'main' }, [
        h('h1', { class: 'visually-hidden', text: 'New tab' }),
        h('form', { class: 'start-search', role: 'search', icon: 'search', onsubmit: submit }, [view.field]),
        view.status,
        view.sections,
      ]),
    );
    view.field.focus();
  }

  function start() {
    const applyMotion = root.OrbTheme.watchMotion(doc, () => (view.state && view.state.settings.appearance.motion) || 'system');
    applyMotion();
    build();
    bridge.on('state', (message) => {
      view.state = message.state;
      openTyped();
      applyMotion();
      loadReading();
      render();
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbStartPage = { spaceOf, target, favorites, recent, unread, untouched };

  if (!doc) return;
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
