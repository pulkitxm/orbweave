(function (root) {
  'use strict';

  const doc = root.document;
  const Layout = root.OrbLayout;
  const Diff = root.OrbDiff;
  const Tree = root.OrbTree;
  const Palette = root.OrbPalette;
  const Gesture = root.OrbGesture;
  const Theme = root.OrbTheme;
  const Format = root.OrbFormat;
  const Icons = root.OrbIcons;
  const Agents = root.OrbAgents;
  const bridge = root.orbweave;

  const LANE_HEIGHT = 44;
  const FAVORITES_MAX = 12;
  const TOAST_MS = 2600;
  const REVEAL_DELAY = 70;
  const HIDE_DELAY = 320;
  const DRAG_SLOP = 4;

  const ui = {
    state: null,
    incoming: null,
    frame: 0,
    listOnly: false,
    viewport: { width: root.innerWidth, height: root.innerHeight },
    dark: false,
    themeKey: '',
    activeSpace: null,
    revealed: false,
    revealTimer: 0,
    hideTimer: 0,
    localWidth: null,
    layout: null,
    sent: null,
    editing: null,
    renamedTo: new Map(),
    answered: new Set(),
    pushedPrompts: [],
    toasts: [],
    findOpen: false,
    findResult: null,
    findSeq: Palette.createSequencer(),
    downloadsOpen: false,
    peek: null,
    menu: null,
    palette: { open: false, model: { groups: [], flat: [] }, selected: 0, seq: Palette.createSequencer(), mode: 'search' },
    rows: [],
    rowByKey: new Map(),
    tops: [0],
    drag: null,
    suppressClick: false,
    swipe: Gesture.createSwipe({ threshold: 90, idle: 220 }),
  };

  const el = {};

  function h(tag, props, children) {
    const node = doc.createElement(tag);
    if (props) {
      for (const key of Object.keys(props)) {
        const value = props[key];
        if (value == null || value === false) continue;
        if (key === 'class') node.className = value;
        else if (key === 'text') node.textContent = value;
        else if (key === 'icon') node.appendChild(Icons.icon(doc, value));
        else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
        else node.setAttribute(key, value === true ? '' : value);
      }
    }
    for (const child of [].concat(children || [])) {
      if (child == null || child === false) continue;
      node.appendChild(typeof child === 'string' ? doc.createTextNode(child) : child);
    }
    return node;
  }

  function button(className, icon, title, onclick, extra) {
    return h('button', Object.assign({ class: className, icon, title, 'aria-label': title, type: 'button', onclick }, extra || {}));
  }

  function fire(command, args) {
    bridge.fire(command, args || {});
  }

  function settings() {
    return (ui.state && ui.state.settings) || {};
  }

  function appearance() {
    const base = Object.assign({}, settings().appearance || {});
    if (ui.localWidth != null) base.sidebar_width = ui.localWidth;
    return base;
  }

  function space() {
    return Tree.activeSpace(ui.state);
  }

  function activeTab() {
    return Tree.activeTab(ui.state);
  }

  function defaultEngine() {
    const s = settings();
    const engines = s.search_engines || [];
    const keyword = s.general && s.general.default_search;
    return engines.find((e) => e.keyword === keyword) || engines[0] || null;
  }

  function isMac() {
    const platform = ui.state && ui.state.platform;
    if (platform) return platform === 'macos';
    return /Mac/.test(root.navigator.platform || '');
  }

  function favicon(url, label, className) {
    const box = h('span', { class: 'fav ' + (className || '') });
    const letter = () => {
      box.textContent = '';
      box.appendChild(h('span', { class: 'fav-letter', text: (Format.hostOf(label || '') || label || '?').slice(0, 1).toUpperCase() }));
    };
    if (url) {
      const img = h('img', { src: url, alt: '', decoding: 'async', draggable: 'false' });
      img.addEventListener('error', letter, { once: true });
      box.appendChild(img);
    } else {
      letter();
    }
    return box;
  }

  function build() {
    Icons.install(doc);
    el.app = h('div', { class: 'app', id: 'app' });
    el.toolbar = h('div', { class: 'toolbar' }, [
      h('div', { class: 'traffic' }),
      button('tool', 'sidebar', 'Toggle sidebar', () => fire('settings.set', { key: 'appearance.sidebar_hidden', value: !appearance().sidebar_hidden })),
      h('div', { class: 'toolbar-gap' }),
      (el.back = button('tool', 'back', 'Back', () => fireTab('tab.back'))),
      (el.forward = button('tool', 'forward', 'Forward', () => fireTab('tab.forward'))),
      (el.reload = button('tool', 'reload', 'Reload', () => fireTab(activeTab() && activeTab().loading ? 'tab.stop' : 'tab.reload'))),
    ]);
    el.toolbar.addEventListener('mousedown', (event) => {
      if (event.button === 0 && !event.target.closest('button')) fire('window.drag');
    });
    el.urlHost = h('span', { class: 'url-text' });
    el.urlLock = h('span', { class: 'url-lock', icon: 'lock' });
    el.urlbar = h('div', { class: 'urlbar', role: 'button', tabindex: '0', title: 'Search or enter address' }, [
      el.urlLock,
      el.urlHost,
      button('url-copy', 'link', 'Copy link', (event) => {
        event.stopPropagation();
        fireTab('tab.copy_url');
      }),
    ]);
    el.urlbar.addEventListener('click', () => {
      const tab = activeTab();
      openPalette(tab && tab.url ? tab.url : '', 'edit');
    });
    el.prompts = h('div', { class: 'prompts' });
    el.favorites = h('div', { class: 'favorites' });
    el.list = h('div', { class: 'list', role: 'tree' });
    el.dropLine = h('div', { class: 'drop-line' });
    el.list.appendChild(el.dropLine);
    el.listWrap = h('div', { class: 'list-wrap' }, [el.list]);
    el.agents = h('div', { class: 'agents', hidden: true });
    el.toasts = h('div', { class: 'toasts', 'aria-live': 'polite' });
    el.downloads = h('div', { class: 'popover downloads', hidden: true });
    el.downloadButton = button('tool footer-tool', 'download', 'Downloads', () => toggleDownloads());
    el.downloadBadge = h('span', { class: 'badge' });
    el.downloadButton.appendChild(el.downloadBadge);
    el.spaces = h('div', { class: 'spaces' });
    el.footer = h('footer', { class: 'footer' }, [
      el.downloadButton,
      el.spaces,
      button('tool footer-tool', 'plus', 'New space', () => fire('space.create', {})),
      button('tool footer-tool', 'gear', 'Settings', () => fire('tab.open', { url: 'orbweave://settings' })),
    ]);
    el.footer.addEventListener('mousedown', (event) => {
      if (event.button === 0 && event.target === el.footer) fire('window.drag');
    });
    el.resizer = h('div', { class: 'resizer', title: 'Drag to resize' });
    el.sidebar = h('aside', { class: 'sidebar' }, [el.toolbar, el.urlbar, el.prompts, el.favorites, el.listWrap, el.agents, el.toasts, el.downloads, el.footer, el.resizer]);
    el.lane = h('div', { class: 'lane' });
    el.frame = h('div', { class: 'frame', id: 'frame' });
    el.edge = h('div', { class: 'edge' });
    el.scrim = h('div', { class: 'scrim' });
    el.palette = buildPalette();
    el.peek = buildPeek();
    el.menu = h('div', { class: 'menu', role: 'menu', hidden: true });
    el.ghost = h('div', { class: 'ghost' });
    el.app.append(el.frame, el.lane, el.sidebar, el.edge, el.scrim, el.peek, el.palette, el.menu, el.ghost);
    doc.body.appendChild(el.app);
    ui.favorites = Diff.createKeyedList(el.favorites, createFavorite, updateFavorite);
    ui.spaces = Diff.createKeyedList(el.spaces, createSpaceButton, updateSpaceButton);
    ui.listView = Diff.createKeyedList(el.list, createRow, updateRow);
    wire();
  }

  function fireTab(command, extra) {
    const tab = activeTab();
    if (tab) fire(command, Object.assign({ id: tab.id }, extra || {}));
  }

  function schedule(listOnly) {
    if (!listOnly) ui.listOnly = false;
    else if (!ui.frame) ui.listOnly = true;
    if (ui.frame) return;
    ui.frame = root.requestAnimationFrame(() => {
      ui.frame = 0;
      const only = ui.listOnly;
      ui.listOnly = false;
      if (only) renderList(false);
      else render();
    });
  }

  function render() {
    if (ui.incoming) {
      ui.state = ui.incoming;
      ui.incoming = null;
    }
    if (!ui.state) return;
    const a = settings().appearance || {};
    if (ui.localWidth != null && a.sidebar_width === ui.localWidth && !ui.resizing) ui.localWidth = null;
    applyMode();
    applyTheme();
    renderToolbar();
    renderFavorites();
    renderList(true);
    renderSpaces();
    renderDownloads();
    renderAgents();
    renderPrompts();
    renderLane();
    relayout();
  }

  function applyMode() {
    const a = settings().appearance || {};
    const mode = a.mode || 'system';
    const prefersDark = root.matchMedia && root.matchMedia('(prefers-color-scheme: dark)').matches;
    ui.dark = mode === 'dark' || (mode === 'system' && prefersDark);
    const html = doc.documentElement;
    html.dataset.mode = ui.dark ? 'dark' : 'light';
    html.dataset.platform = isMac() ? 'mac' : 'other';
    const reduce = !!a.reduce_motion || (root.matchMedia && root.matchMedia('(prefers-reduced-motion: reduce)').matches);
    if (reduce) html.dataset.reduceMotion = '';
    else delete html.dataset.reduceMotion;
  }

  function applyTheme() {
    const s = space();
    const theme = (s && s.theme) || null;
    const key = JSON.stringify([theme, ui.dark]);
    if (key === ui.themeKey) return;
    ui.themeKey = key;
    const vars = Theme.themeVars(theme, ui.dark);
    for (const name of Object.keys(vars)) doc.documentElement.style.setProperty(name, vars[name]);
  }

  function renderToolbar() {
    const tab = activeTab();
    el.back.disabled = !(tab && tab.can_go_back);
    el.forward.disabled = !(tab && tab.can_go_forward);
    const loading = !!(tab && tab.loading);
    if (el.reload.dataset.loading !== String(loading)) {
      el.reload.dataset.loading = String(loading);
      el.reload.replaceChildren(Icons.icon(doc, loading ? 'stop' : 'reload'));
      el.reload.title = loading ? 'Stop' : 'Reload';
    }
    const a = settings().appearance || {};
    el.urlbar.hidden = a.show_url_bar === false;
    const url = tab ? tab.url || '' : '';
    el.urlHost.textContent = url ? Format.hostOf(url) : 'Search or enter address';
    el.urlbar.classList.toggle('empty', !url);
    el.urlLock.hidden = !/^https:/i.test(url);
  }

  function renderFavorites() {
    const favorites = ((ui.state && ui.state.favorites) || []).slice(0, FAVORITES_MAX);
    const active = activeTab();
    const items = Diff.withSignatures(
      favorites.map((f) => ({
        key: f.id,
        id: f.id,
        url: f.url,
        title: f.title || Format.hostOf(f.url),
        favicon: f.favicon || null,
        badge: f.badge || null,
        active: !!(active && f.tab_id && f.tab_id === active.id),
        open: !!f.tab_id,
      })),
    );
    el.favorites.hidden = items.length === 0;
    el.favorites.dataset.count = String(items.length);
    ui.favorites.apply(items);
  }

  function createFavorite() {
    const node = h('button', { class: 'favorite', type: 'button' });
    node.addEventListener('click', () => fire('favorite.open', { id: node.dataset.id }));
    node.addEventListener('contextmenu', (event) => {
      event.preventDefault();
      openMenu(event.clientX, event.clientY, [
        { label: 'Copy Link', icon: 'link', command: 'favorite.copy_url', args: { id: node.dataset.id } },
        { label: 'Remove from Favorites', icon: 'trash', command: 'favorite.remove', args: { id: node.dataset.id }, danger: true },
      ]);
    });
    return node;
  }

  function updateFavorite(node, item) {
    node.dataset.id = item.id;
    node.title = item.title;
    node.classList.toggle('active', item.active);
    node.classList.toggle('open', item.open);
    node.replaceChildren(favicon(item.favicon, item.url));
    if (item.badge) node.appendChild(h('span', { class: 'fav-badge', text: String(item.badge) }));
  }

  function renderSpaces() {
    const spaces = (ui.state && ui.state.spaces) || [];
    const current = space();
    if (ui.activeSpace && current && ui.activeSpace !== current.id) {
      const ids = spaces.map((s) => s.id);
      const direction = ids.indexOf(current.id) > ids.indexOf(ui.activeSpace) ? 'next' : 'prev';
      el.listWrap.dataset.slide = '';
      void el.listWrap.offsetWidth;
      el.listWrap.dataset.slide = direction;
    }
    ui.activeSpace = current ? current.id : null;
    ui.spaces.apply(
      Diff.withSignatures(
        spaces.map((s) => ({
          key: s.id,
          id: s.id,
          name: s.name,
          icon: s.icon || '',
          color: Theme.safeColor(s.theme && s.theme.color, '#888888'),
          active: !!current && current.id === s.id,
        })),
      ),
    );
  }

  function createSpaceButton() {
    const node = h('button', { class: 'space-dot', type: 'button' });
    node.addEventListener('click', () => fire('space.activate', { id: node.dataset.id }));
    node.addEventListener('contextmenu', (event) => {
      event.preventDefault();
      openMenu(event.clientX, event.clientY, [
        { label: 'Switch to Space', icon: 'move', command: 'space.activate', args: { id: node.dataset.id } },
        { label: 'Delete Space', icon: 'trash', command: 'space.remove', args: { id: node.dataset.id }, danger: true },
      ]);
    });
    return node;
  }

  function updateSpaceButton(node, item) {
    node.dataset.id = item.id;
    node.title = item.name;
    node.setAttribute('aria-label', item.name);
    node.classList.toggle('active', item.active);
    node.style.setProperty('--dot', item.color);
    const glyph = item.icon && Array.from(item.icon).length <= 2 ? item.icon : Format.initials(item.name);
    node.replaceChildren(h('span', { class: 'space-glyph', text: glyph }));
  }

  function rowPick(row) {
    const out = Object.assign({}, row);
    if (ui.renamedTo.has(row.id) && row.kind === 'folder') {
      if (ui.renamedTo.get(row.id) === row.name) ui.renamedTo.delete(row.id);
      else out.name = ui.renamedTo.get(row.id);
    }
    return out;
  }

  function renderList(rebuild) {
    if (rebuild) {
      const rows = Tree.flatten(ui.state, { editing: ui.editing }).map(rowPick);
      ui.rows = Diff.withSignatures(rows);
      ui.rowByKey = new Map(ui.rows.map((r, i) => [r.key, Object.assign(r, { at: i })]));
      ui.tops = Layout.offsets(ui.rows.map(Tree.heightOf));
      el.list.style.height = ui.tops[ui.tops.length - 1] + 'px';
    }
    const range = Layout.visibleRange(ui.tops, el.listWrap.scrollTop, ui.listHeight || ui.viewport.height, 8);
    const slice = ui.rows.slice(range.start, range.end);
    ui.listView.apply(slice, placeRow);
  }

  function placeRow(node, row) {
    const y = ui.tops[row.at];
    if (node._y !== y) {
      node._y = y;
      node.style.transform = 'translateY(' + y + 'px)';
    }
  }

  function createRow(row) {
    const node = h('div', { class: 'row', role: 'treeitem' });
    node.dataset.kind = row.kind;
    return node;
  }

  function updateRow(node, row) {
    node.dataset.key = row.key;
    node.style.setProperty('--depth', String(row.depth || 0));
    if (row.kind === 'tab') return updateTabRow(node, row);
    if (row.kind === 'folder') return updateFolderRow(node, row);
    if (row.kind === 'divider') return updateDivider(node);
    return updateHeader(node, row);
  }

  function updateTabRow(node, row) {
    node.className = 'row tab';
    node.classList.toggle('active', row.active);
    node.classList.toggle('sleeping', row.sleeping);
    node.classList.toggle('loading', row.loading);
    node.classList.toggle('background', row.background);
    node.classList.toggle('agent', !!row.agent);
    node.setAttribute('aria-selected', row.active ? 'true' : 'false');
    const title = Format.displayTitle(row);
    node.title = row.agent && row.agent.status ? title + '\n' + row.agent.name + ': ' + row.agent.status : title;
    if (row.agent) node.style.setProperty('--agent', Theme.safeColor(row.agent.color, '#3b82f6'));
    else node.style.removeProperty('--agent');
    const lead = row.loading ? h('span', { class: 'fav' }, [h('span', { class: 'spinner' })]) : favicon(row.favicon, row.url);
    if (row.drifted) {
      lead.classList.add('drifted');
      lead.title = 'Back to pinned page';
      lead.dataset.action = 'reset';
    }
    const children = [lead, h('span', { class: 'title', text: title })];
    if (row.drifted) children.splice(1, 0, h('span', { class: 'slash', text: '/' }));
    const meta = h('span', { class: 'meta' });
    if (row.audible || row.muted) {
      meta.appendChild(button('mini audio' + (row.muted ? ' is-muted' : ''), row.muted ? 'muted' : 'speaker', row.muted ? 'Unmute tab' : 'Mute tab', null, { 'data-action': 'mute' }));
    }
    if (row.agent) {
      meta.appendChild(h('span', { class: 'agent-badge' + (row.agent.status ? ' working' : ''), title: row.agent.name, text: Format.initials(row.agent.name) }));
    }
    children.push(meta);
    children.push(button('mini close', 'close', 'Close tab', null, { 'data-action': 'close' }));
    if (row.loading) {
      const bar = h('span', { class: 'progress' });
      bar.style.transform = 'scaleX(' + Math.max(0.08, Math.min(1, row.progress || 0)) + ')';
      children.push(bar);
    }
    node.replaceChildren.apply(node, children);
  }

  function updateFolderRow(node, row) {
    node.className = 'row folder' + (row.collapsed ? ' collapsed' : ' open');
    node.setAttribute('aria-expanded', row.collapsed ? 'false' : 'true');
    node.title = row.name;
    const children = [h('span', { class: 'chev', icon: 'chevron' }), h('span', { class: 'folder-icon', icon: row.collapsed ? 'folder' : 'folderopen' })];
    if (row.editing) {
      const input = h('input', { class: 'rename', value: row.name, spellcheck: 'false', 'aria-label': 'Folder name' });
      children.push(input);
      node.replaceChildren.apply(node, children);
      root.requestAnimationFrame(() => {
        input.focus();
        input.select();
      });
      input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') commitRename(row.id, input.value);
        if (event.key === 'Escape') cancelRename();
        event.stopPropagation();
      });
      input.addEventListener('blur', () => commitRename(row.id, input.value));
      return;
    }
    children.push(h('span', { class: 'title', text: row.name }));
    if (row.collapsed && row.tabs) children.push(h('span', { class: 'count', text: String(row.tabs) }));
    if (row.owner) children.push(h('span', { class: 'agent-badge', text: 'A', title: 'Agent folder' }));
    node.replaceChildren.apply(node, children);
  }

  function updateDivider(node) {
    node.className = 'row divider';
    node.replaceChildren(h('span', { class: 'rule' }), h('span', { class: 'new-tab', icon: 'plus' }, ['New Tab']));
  }

  function updateHeader(node, row) {
    node.className = 'row header';
    const glyph = row.icon && Array.from(row.icon).length <= 2 ? row.icon : '';
    node.replaceChildren(
      glyph ? h('span', { class: 'space-icon', text: glyph }) : null,
      h('span', { class: 'space-name', text: row.name }),
      button('mini add-folder', 'folder', 'New folder', null, { 'data-action': 'new-folder' }),
    );
  }

  function startRename(id) {
    ui.editing = id;
    schedule();
  }

  function commitRename(id, value) {
    if (ui.editing !== id) return;
    ui.editing = null;
    const name = value.trim();
    const row = ui.rowByKey.get('folder:' + id);
    if (name && (!row || row.name !== name)) {
      ui.renamedTo.set(id, name);
      fire('folder.rename', { id, name });
    }
    schedule();
  }

  function cancelRename() {
    ui.editing = null;
    schedule();
  }

  function rowFromEvent(event) {
    const node = event.target.closest('.row');
    return node ? ui.rowByKey.get(node.dataset.key) || null : null;
  }

  function onListClick(event) {
    if (ui.suppressClick) {
      ui.suppressClick = false;
      return;
    }
    const row = rowFromEvent(event);
    if (!row) return;
    const action = event.target.closest('[data-action]');
    const name = action ? action.dataset.action : null;
    if (row.kind === 'tab') {
      if (name === 'close') return fire('tab.close', { id: row.id });
      if (name === 'mute') return fire('tab.mute', { id: row.id, muted: !row.muted });
      if (name === 'reset') return fire('tab.reset', { id: row.id });
      return fire('tab.activate', { id: row.id });
    }
    if (row.kind === 'folder') {
      if (row.editing) return;
      return fire('folder.collapse', { id: row.id, collapsed: !row.collapsed });
    }
    if (row.kind === 'divider') return openPalette('', 'new');
    if (row.kind === 'header' && name === 'new-folder') return fire('folder.create', { space: row.id, section: 'pinned' });
  }

  function tabMenu(row) {
    const spaces = ((ui.state && ui.state.spaces) || []).filter((s) => s.id !== ui.activeSpace);
    const items = [
      { label: row.section === 'pinned' ? 'Unpin Tab' : 'Pin Tab', icon: 'pin', command: 'tab.pin', args: { id: row.id, pinned: row.section !== 'pinned' } },
      { label: 'Add to Favorites', icon: 'star', command: 'favorite.add', args: { tab_id: row.id } },
      { label: 'Duplicate', icon: 'duplicate', command: 'tab.duplicate', args: { id: row.id } },
      { label: 'Copy Link', icon: 'link', command: 'tab.copy_url', args: { id: row.id } },
    ];
    if (row.audible || row.muted) items.push({ label: row.muted ? 'Unmute' : 'Mute', icon: row.muted ? 'speaker' : 'muted', command: 'tab.mute', args: { id: row.id, muted: !row.muted } });
    if (row.drifted) items.push({ label: 'Back to Pinned Page', icon: 'reset', command: 'tab.reset', args: { id: row.id } });
    if (row.agent) items.push(Agents.takeoverItem(ui.state, row.id, row.agent.id));
    if (spaces.length) {
      items.push({ separator: true, label: 'Move to Space' });
      for (const s of spaces) {
        items.push({ label: s.name, glyph: s.icon || Format.initials(s.name), command: 'tab.move', args: { id: row.id, space: s.id, section: 'today', folder: null, index: null } });
      }
    }
    items.push({ separator: true });
    items.push({ label: 'Close Other Tabs', icon: 'tabs', command: 'tab.close_others', args: { id: row.id } });
    items.push({ label: 'Close Tab', icon: 'close', command: 'tab.close', args: { id: row.id }, danger: true });
    return items;
  }

  function folderMenu(row) {
    return [
      { label: 'Rename', icon: 'edit', run: () => startRename(row.id) },
      { label: row.collapsed ? 'Expand' : 'Collapse', icon: 'chevron', command: 'folder.collapse', args: { id: row.id, collapsed: !row.collapsed } },
      { label: 'New Folder Inside', icon: 'folder', command: 'folder.create', args: { space: ui.activeSpace, section: row.section, parent: row.id } },
      { separator: true },
      { label: 'Delete Folder', icon: 'trash', command: 'folder.remove', args: { id: row.id, keep_children: true }, danger: true },
    ];
  }

  function onListContext(event) {
    const row = rowFromEvent(event);
    if (!row) return;
    event.preventDefault();
    if (row.kind === 'tab') openMenu(event.clientX, event.clientY, tabMenu(row));
    else if (row.kind === 'folder') openMenu(event.clientX, event.clientY, folderMenu(row));
    else
      openMenu(event.clientX, event.clientY, [
        { label: 'New Tab', icon: 'plus', run: () => openPalette('', 'new') },
        { label: 'New Folder', icon: 'folder', command: 'folder.create', args: { space: ui.activeSpace, section: 'pinned' } },
        { label: 'Close Today Tabs', icon: 'archive', command: 'space.clear_today', args: { id: ui.activeSpace } },
      ]);
  }

  function openMenu(x, y, items) {
    closeMenu();
    const nodes = [];
    for (const item of items) {
      if (item.separator) {
        nodes.push(h('div', { class: 'menu-sep' }));
        if (item.label) nodes.push(h('div', { class: 'menu-label', text: item.label }));
        continue;
      }
      const lead = item.glyph ? h('span', { class: 'menu-glyph', text: item.glyph }) : Icons.icon(doc, item.icon || 'more');
      const entry = h('button', { class: 'menu-item' + (item.danger ? ' danger' : ''), type: 'button', role: 'menuitem' }, [lead, h('span', { text: item.label })]);
      entry.addEventListener('click', () => {
        closeMenu();
        if (item.run) item.run();
        else fire(item.command, item.args);
      });
      nodes.push(entry);
    }
    el.menu.replaceChildren.apply(el.menu, nodes);
    el.menu.hidden = false;
    const width = 232;
    const height = nodes.reduce((sum, n) => sum + (n.className === 'menu-sep' ? 9 : n.className === 'menu-label' ? 24 : 30), 10);
    const box = sidebarBox();
    const fits = box && box.right - box.left >= width + 8;
    const low = fits ? box.left + 4 : 6;
    const high = fits ? box.right - width - 4 : ui.viewport.width - width - 6;
    const left = Math.max(low, Math.min(x, high));
    const top = Math.max(6, Math.min(y, ui.viewport.height - height - 6));
    el.menu.style.transform = 'translate(' + left + 'px,' + top + 'px)';
    ui.menu = { overlay: !fits || top + height > ui.viewport.height, index: -1 };
    el.menu.classList.add('open');
    relayout();
  }

  function sidebarBox() {
    const layout = ui.layout;
    if (!layout || layout.mode === 'hidden') return null;
    const width = layout.sidebarWidth;
    return layout.side === 'left' ? { left: 0, right: width } : { left: ui.viewport.width - width, right: ui.viewport.width };
  }

  function closeMenu() {
    if (!ui.menu) return;
    ui.menu = null;
    el.menu.hidden = true;
    el.menu.classList.remove('open');
    relayout();
  }

  function menuKey(event) {
    const items = Array.from(el.menu.querySelectorAll('.menu-item'));
    if (event.key === 'Escape') closeMenu();
    else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      ui.menu.index = Palette.move(ui.menu.index, event.key === 'ArrowDown' ? 1 : -1, items.length);
      if (items[ui.menu.index]) items[ui.menu.index].focus();
    } else return;
    event.preventDefault();
  }

  function beginPointer(event) {
    if (event.button !== 0 || event.target.closest('button, input')) return;
    const row = rowFromEvent(event);
    if (!row || (row.kind !== 'tab' && row.kind !== 'folder')) return;
    ui.drag = { row, startX: event.clientX, startY: event.clientY, active: false, target: null, pointer: event.pointerId };
  }

  function movePointer(event) {
    const drag = ui.drag;
    if (!drag) return;
    if (!drag.active) {
      if (Math.abs(event.clientX - drag.startX) + Math.abs(event.clientY - drag.startY) < DRAG_SLOP) return;
      drag.active = true;
      el.app.classList.add('dragging');
      el.ghost.replaceChildren(drag.row.kind === 'tab' ? favicon(drag.row.favicon, drag.row.url) : Icons.icon(doc, 'folder'), h('span', { text: drag.row.kind === 'tab' ? Format.displayTitle(drag.row) : drag.row.name }));
      const node = ui.listView.node(drag.row.key);
      if (node) node.classList.add('dragged');
    }
    el.ghost.style.transform = 'translate(' + (event.clientX + 10) + 'px,' + (event.clientY + 6) + 'px)';
    drag.target = dropAt(event.clientX, event.clientY);
    showDropHint(drag.target);
  }

  function dropAt(x, y) {
    const hit = doc.elementFromPoint(x, y);
    const spaceButton = hit && hit.closest('.space-dot');
    if (spaceButton) return spaceButton.dataset.id === ui.activeSpace ? null : { kind: 'space', space: spaceButton.dataset.id, node: spaceButton };
    if (hit && hit.closest('.favorites') && ui.drag.row.kind === 'tab') return { kind: 'favorite' };
    if (!hit || !hit.closest('.list-wrap')) return null;
    const rect = ui.listRect || el.listWrap.getBoundingClientRect();
    const local = y - rect.top + el.listWrap.scrollTop;
    if (y < rect.top + 24) el.listWrap.scrollTop -= 8;
    else if (y > rect.bottom - 24) el.listWrap.scrollTop += 8;
    const index = local >= ui.tops[ui.tops.length - 1] ? ui.rows.length : Layout.rowAt(ui.tops, local);
    const height = index < ui.rows.length ? ui.tops[index + 1] - ui.tops[index] : 1;
    const fraction = index < ui.rows.length ? (local - ui.tops[index]) / height : 0;
    const r = ui.drag.row;
    const target = Tree.dropTarget(ui.rows, { id: r.id, section: r.section, parent: r.parent, index: r.index }, index, fraction);
    return target ? Object.assign(target, { kind: 'list' }) : null;
  }

  function showDropHint(target) {
    el.app.querySelectorAll('.drop-into').forEach((n) => n.classList.remove('drop-into'));
    el.dropLine.classList.remove('show');
    el.favorites.classList.toggle('drop-into', !!target && target.kind === 'favorite');
    if (!target) return;
    if (target.kind === 'space') return target.node.classList.add('drop-into');
    if (target.kind !== 'list') return;
    const hint = target.hint;
    const row = ui.rows[hint.row];
    if (!row) return;
    if (hint.edge === 'inside') {
      const node = ui.listView.node(row.key);
      if (node) node.classList.add('drop-into');
      return;
    }
    const y = hint.edge === 'top' ? ui.tops[hint.row] : ui.tops[hint.row + 1];
    const depth = target.folder ? (row.kind === 'folder' && hint.edge === 'bottom' && target.folder === row.id ? row.depth + 1 : row.depth) : 0;
    el.dropLine.style.transform = 'translateY(' + (y - 1) + 'px)';
    el.dropLine.style.setProperty('--depth', String(depth));
    el.dropLine.classList.add('show');
  }

  function endPointer() {
    const drag = ui.drag;
    ui.drag = null;
    if (!drag || !drag.active) return;
    ui.suppressClick = true;
    root.setTimeout(() => (ui.suppressClick = false), 0);
    el.app.classList.remove('dragging');
    const node = ui.listView.node(drag.row.key);
    if (node) node.classList.remove('dragged');
    showDropHint(null);
    const target = drag.target;
    if (!target) return;
    const command = drag.row.kind === 'folder' ? 'folder.move' : 'tab.move';
    if (target.kind === 'space') fire(command, { id: drag.row.id, space: target.space, section: 'today', folder: null, index: null });
    else if (target.kind === 'favorite') fire('favorite.add', { tab_id: drag.row.id });
    else fire(command, { id: drag.row.id, space: ui.activeSpace, section: target.section, folder: target.folder, index: target.index });
  }

  function onWheel(event) {
    if (Math.abs(event.deltaX) <= Math.abs(event.deltaY) && !ui.swipeLive) {
      ui.swipe.feed(0, event.deltaY, event.timeStamp);
      return;
    }
    event.preventDefault();
    const direction = ui.swipe.feed(event.deltaX, event.deltaY, event.timeStamp);
    ui.swipeLive = direction === 0;
    if (!direction) return;
    const ids = ((ui.state && ui.state.spaces) || []).map((s) => s.id);
    const target = Gesture.neighbor(ids, ui.activeSpace, direction);
    if (target) fire('space.activate', { id: target });
  }

  function buildPalette() {
    el.paletteInput = h('input', { class: 'palette-input', placeholder: 'Search or enter address', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Command bar' });
    el.paletteResults = h('div', { class: 'palette-results', role: 'listbox' });
    const box = h('div', { class: 'palette', role: 'dialog', 'aria-modal': 'true', hidden: true }, [
      h('div', { class: 'palette-field' }, [Icons.icon(doc, 'search', 'palette-glyph'), el.paletteInput]),
      el.paletteResults,
    ]);
    el.paletteInput.addEventListener('input', () => queryPalette());
    el.paletteInput.addEventListener('keydown', paletteKey);
    el.paletteResults.addEventListener('mousemove', (event) => {
      const item = event.target.closest('.result');
      if (item && Number(item.dataset.index) !== ui.palette.selected) {
        ui.palette.selected = Number(item.dataset.index);
        markSelection(false);
      }
    });
    el.paletteResults.addEventListener('click', (event) => {
      const item = event.target.closest('.result');
      if (item) runResult(Number(item.dataset.index));
    });
    return box;
  }

  function openPalette(query, mode) {
    closeMenu();
    const p = ui.palette;
    p.open = true;
    p.mode = mode || 'search';
    el.palette.hidden = false;
    el.app.classList.add('palette-open');
    el.paletteInput.value = query || '';
    el.paletteInput.placeholder = p.mode === 'new' ? 'Open a new tab' : 'Search or enter address';
    root.requestAnimationFrame(() => {
      el.paletteInput.focus();
      el.paletteInput.select();
    });
    relayout();
    queryPalette();
  }

  function closePalette() {
    const p = ui.palette;
    if (!p.open) return;
    p.open = false;
    el.palette.hidden = true;
    el.app.classList.remove('palette-open');
    relayout();
  }

  function queryPalette() {
    const p = ui.palette;
    const query = el.paletteInput.value;
    const seq = p.seq.next();
    p.userMoved = false;
    renderPalette(Palette.build(p.model.raw || null, query, defaultEngine()), query);
    bridge
      .invoke('palette.query', { query, mode: p.mode, limit: 40 })
      .then((value) => {
        if (!p.seq.isCurrent(seq) || !p.open) return;
        const model = Palette.build(value, query, defaultEngine());
        model.raw = value;
        renderPalette(model, query);
      })
      .catch(() => {});
  }

  function renderPalette(model, query) {
    const p = ui.palette;
    const previousId = p.model.flat[p.selected] && p.model.flat[p.selected].id;
    p.model = model;
    const keep = model.flat.findIndex((item) => item.id === previousId);
    p.selected = p.userMoved && keep >= 0 ? keep : 0;
    let index = 0;
    const nodes = [];
    for (const group of model.groups) {
      nodes.push(h('div', { class: 'result-group', text: group.title }));
      for (const item of group.items) nodes.push(resultNode(item, index++));
    }
    if (!nodes.length) nodes.push(h('div', { class: 'palette-empty', text: 'Type to search tabs, history and actions' }));
    el.paletteResults.replaceChildren.apply(el.paletteResults, nodes);
    markSelection(true);
  }

  function resultNode(item, index) {
    const lead = item.favicon ? favicon(item.favicon, item.subtitle || item.title) : h('span', { class: 'fav glyph', icon: item.icon || kindIcon(item.kind) });
    const title = h('span', { class: 'result-title' });
    for (const part of Palette.segments(item.title, item.matches)) title.appendChild(part.match ? h('mark', { text: part.text }) : doc.createTextNode(part.text));
    const hint = item.shortcut || { tab: 'Switch to Tab', action: 'Run', search: 'Enter' }[item.kind] || 'Open';
    return h('div', { class: 'result', role: 'option', 'data-index': String(index) }, [
      lead,
      h('span', { class: 'result-text' }, [title, item.subtitle ? h('span', { class: 'result-sub', text: item.subtitle }) : null]),
      h('span', { class: 'result-hint', text: hint }),
    ]);
  }

  function kindIcon(kind) {
    return { tab: 'tabs', history: 'reset', bookmark: 'star', action: 'more', search: 'search' }[kind] || 'globe';
  }

  function markSelection(scroll) {
    const nodes = el.paletteResults.querySelectorAll('.result');
    nodes.forEach((n) => {
      const on = Number(n.dataset.index) === ui.palette.selected;
      n.classList.toggle('selected', on);
      n.setAttribute('aria-selected', on ? 'true' : 'false');
      if (on && scroll && n.scrollIntoView) n.scrollIntoView({ block: 'nearest' });
    });
  }

  function paletteKey(event) {
    const p = ui.palette;
    const count = p.model.flat.length;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') p.selected = Palette.move(p.selected, event.key === 'ArrowDown' ? 1 : -1, count);
    else if (event.key === 'Tab') p.selected = Palette.jumpGroup(p.model.groups, p.selected, event.shiftKey ? -1 : 1);
    else if (event.key === 'Escape' && el.paletteInput.value && p.mode !== 'edit') {
      event.preventDefault();
      el.paletteInput.value = '';
      return queryPalette();
    }
    else if (event.key === 'Enter') return runResult(p.selected, event);
    else if (event.key === 'Escape') return closePalette();
    else return;
    event.preventDefault();
    p.userMoved = true;
    markSelection(true);
  }

  function runResult(index, event) {
    const item = ui.palette.model.flat[index];
    if (event) event.preventDefault();
    if (!item) return;
    const args = Object.assign({}, item.args);
    if (ui.palette.mode === 'edit' && item.command === 'tab.open') {
      const tab = activeTab();
      if (tab) {
        closePalette();
        return fire('tab.navigate', Object.assign({ id: tab.id }, args));
      }
    }
    closePalette();
    fire(item.command, args);
  }

  function buildPeek() {
    el.peekTitle = h('span', { class: 'peek-title' });
    el.peekHost = h('span', { class: 'peek-host' });
    el.peekIcon = h('span', { class: 'peek-icon' });
    const bar = h('div', { class: 'peek-bar' }, [
      el.peekIcon,
      h('span', { class: 'peek-text' }, [el.peekTitle, el.peekHost]),
      button('mini', 'expand', 'Open as tab', () => peekCommand('peek.expand')),
      button('mini', 'close', 'Close', () => peekCommand('peek.close')),
    ]);
    return h('div', { class: 'peek', role: 'dialog', 'aria-label': 'Peek', hidden: true }, [bar, h('div', { class: 'peek-page' })]);
  }

  function peekCommand(command) {
    const peek = ui.peek;
    closePeek();
    if (peek) fire(command, { id: peek.tab });
  }

  function openPeek(message) {
    if (!message.tab) return closePeek();
    closeMenu();
    ui.peek = { tab: message.tab, url: message.url || '', title: message.title || '', favicon: message.favicon || null };
    el.peekTitle.textContent = Format.displayTitle({ title: ui.peek.title, url: ui.peek.url });
    el.peekHost.textContent = Format.hostOf(ui.peek.url);
    el.peekIcon.replaceChildren(favicon(ui.peek.favicon, ui.peek.url));
    el.peek.hidden = false;
    el.app.classList.add('peek-open');
    relayout();
  }

  function closePeek() {
    if (!ui.peek) return;
    ui.peek = null;
    el.peek.hidden = true;
    el.app.classList.remove('peek-open');
    relayout();
  }

  function openFind() {
    ui.findOpen = true;
    ui.findResult = null;
    renderLane();
    relayout();
    root.requestAnimationFrame(() => {
      if (el.findInput) {
        el.findInput.focus();
        el.findInput.select();
      }
    });
  }

  function closeFind() {
    if (!ui.findOpen) return;
    ui.findOpen = false;
    fireTab('find.close');
    renderLane();
    relayout();
  }

  function findQuery(backwards) {
    const text = el.findInput.value;
    const tab = activeTab();
    const seq = ui.findSeq.next();
    if (!text || !tab) {
      ui.findResult = null;
      updateFindCount();
      return;
    }
    bridge
      .invoke('find.query', { id: tab.id, text, backwards: !!backwards })
      .then((value) => {
        if (!ui.findSeq.isCurrent(seq) || !ui.findOpen) return;
        ui.findResult = value;
        updateFindCount();
      })
      .catch(() => {});
  }

  function updateFindCount() {
    if (!el.findCount) return;
    const r = ui.findResult;
    let text = '';
    if (r && typeof r.count === 'number') text = r.count ? (r.index || 1) + ' of ' + r.count : 'No matches';
    else if (r && r.found === false) text = 'No matches';
    el.findCount.textContent = text;
    el.findBar.classList.toggle('missing', text === 'No matches');
  }

  function buildFindBar() {
    el.findInput = h('input', { class: 'find-input', placeholder: 'Find on page', spellcheck: 'false', 'aria-label': 'Find on page' });
    el.findCount = h('span', { class: 'find-count' });
    el.findBar = h('div', { class: 'findbar' }, [
      Icons.icon(doc, 'search', 'find-glyph'),
      el.findInput,
      el.findCount,
      button('mini', 'up', 'Previous match', () => findQuery(true)),
      button('mini', 'down', 'Next match', () => findQuery(false)),
      button('mini', 'close', 'Close', () => closeFind()),
    ]);
    el.findInput.addEventListener('input', () => findQuery(false));
    el.findInput.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') findQuery(event.shiftKey);
      else if (event.key === 'Escape') closeFind();
      else return;
      event.preventDefault();
    });
    return el.findBar;
  }

  function prompts() {
    const fromState = (ui.state && ui.state.prompts) || [];
    const seen = new Set(fromState.map((p) => p.id));
    return fromState.concat(ui.pushedPrompts.filter((p) => !seen.has(p.id))).filter((p) => !ui.answered.has(p.id));
  }

  function answer(prompt, decision) {
    ui.answered.add(prompt.id);
    ui.pushedPrompts = ui.pushedPrompts.filter((p) => p.id !== prompt.id);
    if (prompt.kind === 'approval') fire('approval.respond', Agents.approvalArgs(prompt, decision));
    else if (prompt.kind === 'question') fire('ask.respond', decision === 'deny' ? { id: prompt.id, declined: true } : { id: prompt.id, answer: decision });
    else if (prompt.kind === 'handoff') fire('handoff.done', { id: prompt.id, declined: decision === 'deny' });
    else fire('permission.respond', { id: prompt.id, allow: decision === 'allow_once' });
    renderPrompts();
    renderLane();
    relayout();
  }

  const PERMISSION_TEXT = {
    camera: 'use your camera',
    microphone: 'use your microphone',
    location: 'know your location',
    geolocation: 'know your location',
    notifications: 'show notifications',
    clipboard: 'read your clipboard',
    midi: 'use MIDI devices',
    screen: 'share your screen',
  };

  const PERMISSION_ICON = {
    camera: 'camera',
    microphone: 'mic',
    location: 'location',
    geolocation: 'location',
    notifications: 'bell',
    screen: 'tabs',
  };

  function approvalActions(prompt, compact) {
    const choices = compact ? Agents.APPROVAL_CHOICES.filter((c) => c.decision === 'deny' || c.decision === 'allow_once') : Agents.APPROVAL_CHOICES;
    return h(
      'div',
      { class: 'prompt-actions approval-actions' },
      choices.map((c) =>
        h('button', { class: 'btn' + (c.primary ? ' primary' : ''), type: 'button', text: c.label, 'data-focus': c.decision === 'deny', onclick: () => answer(prompt, c.decision) }),
      ),
    );
  }

  function expiredActions(prompt) {
    return h('div', { class: 'prompt-actions' }, [
      h('span', { class: 'prompt-expired', text: 'Expired, nothing was allowed' }),
      h('button', { class: 'btn', type: 'button', text: 'Dismiss', onclick: () => dismissPrompt(prompt) }),
    ]);
  }

  function dismissPrompt(prompt) {
    ui.answered.add(prompt.id);
    renderPrompts();
    renderLane();
  }

  function humanActions(prompt) {
    if (prompt.kind === 'handoff') {
      return h('div', { class: 'prompt-actions' }, [
        h('button', { class: 'btn', type: 'button', text: 'Decline', onclick: () => answer(prompt, 'deny') }),
        h('button', { class: 'btn primary', type: 'button', text: 'Done', onclick: () => answer(prompt, 'done') }),
      ]);
    }
    const options = Array.isArray(prompt.options) ? prompt.options.filter((o) => typeof o === 'string') : [];
    const dismiss = h('button', { class: 'btn', type: 'button', text: 'Dismiss', onclick: () => answer(prompt, 'deny') });
    if (options.length) {
      return h('div', { class: 'prompt-actions' }, [dismiss].concat(options.map((o) => h('button', { class: 'btn primary', type: 'button', text: o, onclick: () => answer(prompt, o) }))));
    }
    const input = h('input', { class: 'prompt-input', type: 'text', 'aria-label': 'Answer' });
    const send = () => answer(prompt, input.value.trim() || (prompt.style === 'confirm' ? 'yes' : ''));
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') send();
    });
    return h('div', { class: 'prompt-actions' }, [input, dismiss, h('button', { class: 'btn primary', type: 'button', text: 'Send', onclick: send })]);
  }

  function humanCard(prompt, compact) {
    const agent = Agents.agentFor(ui.state, prompt.agent) || { name: prompt.agent_name || prompt.agent || 'An agent' };
    const who = prompt.kind === 'handoff' ? agent.name + ' needs your help' : agent.name + ' asks';
    const card = h('div', { class: 'prompt approval ' + prompt.kind + (compact ? ' compact' : ''), role: 'alertdialog' }, [
      h('div', { class: 'prompt-head' }, [h('span', { class: 'agent-badge working', text: Format.initials(agent.name) }), h('span', { class: 'prompt-who', text: who })]),
      h('div', { class: 'prompt-title', text: prompt.summary || '' }),
      humanActions(prompt),
    ]);
    card.style.setProperty('--agent', Theme.safeColor(agent.color, '#3b82f6'));
    return card;
  }

  function promptCard(prompt, compact) {
    if (prompt.kind === 'question' || prompt.kind === 'handoff') return humanCard(prompt, compact);
    const actions =
      prompt.kind === 'approval'
        ? approvalActions(prompt, compact)
        : h('div', { class: 'prompt-actions' }, [
            h('button', { class: 'btn', type: 'button', text: 'Deny', onclick: () => answer(prompt, 'deny') }),
            h('button', { class: 'btn primary', type: 'button', text: 'Allow', onclick: () => answer(prompt, 'allow_once') }),
          ]);
    if (prompt.kind === 'approval') {
      const agent = Agents.agentFor(ui.state, prompt.agent) || { name: prompt.agent_name || prompt.agent || 'An agent' };
      const image = !compact && typeof prompt.image === 'string' && /^data:image\/(png|jpeg|webp);base64,/.test(prompt.image) ? h('img', { class: 'prompt-shot', src: prompt.image, alt: '' }) : null;
      const card = h('div', { class: 'prompt approval' + (compact ? ' compact' : ''), role: 'alertdialog' }, [
        h('div', { class: 'prompt-head' }, [
          h('span', { class: 'agent-badge working', text: Format.initials(agent.name) }),
          h('span', { class: 'prompt-who', text: agent.name + ' wants to' }),
        ]),
        h('div', { class: 'prompt-title', text: prompt.summary || prompt.title || 'perform a sensitive action' }),
        prompt.detail && !compact ? h('details', { class: 'prompt-detail' }, [h('summary', { text: 'Show command' }), h('code', { text: prompt.detail })]) : null,
        image,
        prompt.expired ? expiredActions(prompt) : actions,
      ]);
      card.style.setProperty('--agent', Theme.safeColor(agent.color, '#3b82f6'));
      return card;
    }
    const what = PERMISSION_TEXT[prompt.permission] || 'use ' + (prompt.permission || 'a device feature');
    return h('div', { class: 'prompt permission' + (compact ? ' compact' : ''), role: 'alertdialog' }, [
      h('div', { class: 'prompt-head' }, [Icons.icon(doc, PERMISSION_ICON[prompt.permission] || 'key'), h('span', { class: 'prompt-who', text: Format.hostOf(prompt.origin || '') || 'This site' })]),
      h('div', { class: 'prompt-title', text: 'wants to ' + what }),
      actions,
    ]);
  }

  function sidebarShown() {
    return ui.layout ? ui.layout.mode !== 'hidden' : !appearance().sidebar_hidden;
  }

  function renderPrompts() {
    const list = prompts();
    const key = JSON.stringify(list.map((p) => p.id + (p.expired ? ':expired' : ''))) + sidebarShown();
    if (key === el.prompts.dataset.key) return;
    el.prompts.dataset.key = key;
    el.prompts.replaceChildren.apply(el.prompts, list.map((p) => promptCard(p, false)));
    const deny = el.prompts.querySelector('[data-focus]');
    if (deny) deny.focus();
  }

  function laneWanted() {
    return ui.findOpen || (!sidebarShownFor(computeLayout()) && (prompts().length > 0 || ui.toasts.length > 0));
  }

  function sidebarShownFor(layout) {
    return layout.mode !== 'hidden';
  }

  function renderLane() {
    const parts = [];
    const hidden = ui.layout && ui.layout.mode === 'hidden';
    if (hidden) {
      const list = prompts();
      if (list.length) parts.push(promptCard(list[0], true));
      else if (ui.toasts.length) parts.push(h('div', { class: 'toast', text: ui.toasts[ui.toasts.length - 1].message }));
    }
    if (ui.findOpen) parts.push(el.findBar || buildFindBar());
    el.lane.replaceChildren.apply(el.lane, parts);
    el.lane.classList.toggle('open', parts.length > 0);
  }

  function toast(message) {
    const entry = { message: String(message || ''), id: Math.random() };
    ui.toasts.push(entry);
    renderToasts();
    root.setTimeout(() => {
      ui.toasts = ui.toasts.filter((t) => t !== entry);
      renderToasts();
    }, TOAST_MS);
  }

  function renderToasts() {
    el.toasts.replaceChildren.apply(
      el.toasts,
      ui.toasts.slice(-3).map((t) => h('div', { class: 'toast', icon: 'check' }, [t.message])),
    );
    renderLane();
    relayout();
  }

  function renderAgents() {
    const list = Agents.visible(ui.state) ? Agents.summaries(ui.state) : [];
    const key = Diff.signature(list);
    if (el.agents.dataset.key === key) return;
    el.agents.dataset.key = key;
    el.agents.hidden = list.length === 0;
    if (!list.length) return el.agents.replaceChildren();
    const rows = list.map((agent) => {
      const badge = h('span', { class: 'agent-badge' + (agent.working ? ' working' : ''), text: Format.initials(agent.name) });
      const entry = h('div', { class: 'agent-row' + (agent.paused ? ' paused' : ''), title: agent.name + ': ' + agent.caption }, [
        badge,
        h('span', { class: 'agent-text' }, [h('span', { class: 'agent-name', text: agent.name }), h('span', { class: 'agent-caption', text: agent.caption })]),
        agent.tabs.length ? h('span', { class: 'count', text: String(agent.tabs.length) }) : null,
        agent.tabs.length ? button('mini', 'expand', 'Peek at agent tab', () => fire('tab.peek', { id: agent.tabs[agent.tabs.length - 1] })) : null,
        agent.paused
          ? button('mini', 'play', 'Resume agent', () => fire('agents.resume', { id: agent.id }))
          : button('mini', 'pause', 'Pause agent', () => fire('agents.pause', { id: agent.id })),
        button('mini danger', 'stop', 'Stop agent', () => fire('agents.stop', { id: agent.id })),
      ]);
      entry.style.setProperty('--agent', Theme.safeColor(agent.color, '#3b82f6'));
      return entry;
    });
    el.agents.replaceChildren(
      h('div', { class: 'agents-head' }, [h('span', { text: 'Agents' }), h('button', { class: 'link-btn', type: 'button', text: 'Stop all', onclick: () => fire('agents.stop', { all: true }) })]),
      ...rows,
    );
  }

  function toggleDownloads(force) {
    ui.downloadsOpen = force == null ? !ui.downloadsOpen : force;
    renderDownloads();
  }

  function renderDownloads() {
    const list = (ui.state && ui.state.downloads) || [];
    const active = list.filter((d) => d.state === 'active');
    el.downloadBadge.textContent = active.length ? String(active.length) : '';
    el.downloadBadge.hidden = !active.length;
    const total = active.reduce((sum, d) => sum + (d.total || 0), 0);
    const got = active.reduce((sum, d) => sum + (d.received || 0), 0);
    const fraction = Format.fraction(got, total);
    el.downloadButton.style.setProperty('--ring', fraction == null ? '0' : String(fraction));
    el.downloadButton.classList.toggle('busy', active.length > 0);
    el.downloads.hidden = !ui.downloadsOpen;
    if (!ui.downloadsOpen) return;
    const key = Diff.signature(list);
    if (el.downloads.dataset.key === key) return;
    el.downloads.dataset.key = key;
    const rows = list.map((d) => {
      const frac = Format.fraction(d.received || 0, d.total || 0);
      const actions = [];
      if (d.state === 'active') actions.push(button('mini', 'close', 'Cancel', () => fire('download.cancel', { id: d.id })));
      if (d.state === 'done') actions.push(button('mini', 'folderopen', 'Show in folder', () => fire('download.reveal', { id: d.id })));
      if (d.state === 'failed' || d.state === 'cancelled') actions.push(button('mini', 'reload', 'Retry', () => fire('download.retry', { id: d.id })));
      const bar = h('span', { class: 'dl-bar' }, [h('span', { class: 'dl-fill' })]);
      bar.firstChild.style.transform = 'scaleX(' + (d.state === 'done' ? 1 : frac || 0) + ')';
      const item = h('div', { class: 'dl ' + (d.state || 'active') }, [
        h('span', { class: 'dl-icon', icon: d.state === 'failed' ? 'close' : d.state === 'done' ? 'check' : 'download' }),
        h('span', { class: 'dl-text' }, [h('span', { class: 'dl-name', text: d.name || 'Download' }), h('span', { class: 'dl-caption', text: Format.downloadCaption(d) }), d.state === 'active' ? bar : null]),
        h('span', { class: 'dl-actions' }, actions),
      ]);
      if (d.state === 'done') item.addEventListener('dblclick', () => fire('download.open', { id: d.id }));
      return item;
    });
    el.downloads.replaceChildren(
      h('div', { class: 'popover-head' }, [h('span', { text: 'Downloads' }), list.length ? h('button', { class: 'link-btn', type: 'button', text: 'Clear', onclick: () => fire('downloads.clear') }) : null]),
      rows.length ? h('div', { class: 'dl-list' }, rows) : h('div', { class: 'popover-empty', text: 'No downloads yet' }),
    );
  }

  function computeLayout() {
    return Layout.compute({
      width: ui.viewport.width,
      height: ui.viewport.height,
      appearance: appearance(),
      revealed: ui.revealed,
      lane: 0,
    });
  }

  function relayout() {
    if (!ui.state) return;
    const base = computeLayout();
    ui.layout = base;
    const lane = laneWanted() ? LANE_HEIGHT : 0;
    const layout = lane ? Layout.compute({ width: ui.viewport.width, height: ui.viewport.height, appearance: appearance(), revealed: ui.revealed, lane }) : base;
    ui.layout = layout;
    const style = el.app.style;
    const c = layout.content;
    style.setProperty('--sidebar-w', layout.sidebarWidth + 'px');
    style.setProperty('--inset', layout.inset + 'px');
    style.setProperty('--radius', layout.radius + 'px');
    style.setProperty('--content-x', c.x + 'px');
    style.setProperty('--content-y', c.y + 'px');
    style.setProperty('--content-w', c.width + 'px');
    style.setProperty('--content-h', c.height + 'px');
    style.setProperty('--lane-h', lane + 'px');
    style.setProperty('--edge-w', (layout.side === 'left' ? c.x : ui.viewport.width - c.x - c.width) + 'px');
    el.app.dataset.sidebar = layout.mode;
    el.app.dataset.side = layout.side;
    renderLaneIfNeeded(lane);
    const overlay = ui.palette.open || !!(ui.menu && ui.menu.overlay);
    const peek = ui.peek ? Layout.peekFrame(ui.viewport.width, ui.viewport.height) : null;
    if (peek) {
      style.setProperty('--peek-x', peek.x + 'px');
      style.setProperty('--peek-y', peek.y - Layout.PEEK_BAR + 'px');
      style.setProperty('--peek-w', peek.width + 'px');
      style.setProperty('--peek-h', peek.height + Layout.PEEK_BAR + 'px');
    }
    const message = Layout.message(layout, overlay, peek);
    if (!Layout.sameMessage(message, ui.sent)) {
      ui.sent = message;
      bridge.send(message);
    }
  }

  function renderLaneIfNeeded(lane) {
    const open = lane > 0;
    if (el.lane.classList.contains('open') !== open) renderLane();
  }

  function reveal(on) {
    root.clearTimeout(ui.revealTimer);
    root.clearTimeout(ui.hideTimer);
    if (on) {
      ui.revealTimer = root.setTimeout(() => {
        if (ui.revealed) return;
        ui.revealed = true;
        relayout();
      }, REVEAL_DELAY);
    } else {
      ui.hideTimer = root.setTimeout(() => {
        if (!ui.revealed || ui.menu || ui.drag || ui.downloadsOpen) return;
        ui.revealed = false;
        relayout();
      }, HIDE_DELAY);
    }
  }

  function beginResize(event) {
    if (event.button !== 0) return;
    event.preventDefault();
    const start = event.clientX;
    const width = appearance().sidebar_width || 260;
    const sign = appearance().sidebar_side === 'right' ? -1 : 1;
    ui.resizing = true;
    el.app.classList.add('resizing');
    const move = (e) => {
      ui.localWidth = Layout.clampSidebarWidth(width + (e.clientX - start) * sign);
      relayout();
    };
    const up = () => {
      root.removeEventListener('pointermove', move);
      root.removeEventListener('pointerup', up);
      ui.resizing = false;
      el.app.classList.remove('resizing');
      ui.listRect = null;
      if (ui.localWidth != null) fire('settings.set', { key: 'appearance.sidebar_width', value: ui.localWidth });
    };
    root.addEventListener('pointermove', move);
    root.addEventListener('pointerup', up);
  }

  function onOverlay(message) {
    switch (message.kind) {
      case 'palette':
        return openPalette(message.query || '', message.mode || 'search');
      case 'find':
        return openFind();
      case 'peek':
        return openPeek(message);
      case 'downloads':
        return toggleDownloads(true);
      case 'permission':
      case 'approval':
        if (message.request) {
          ui.pushedPrompts.push(Object.assign({ kind: message.kind }, message.request));
          renderPrompts();
          renderLane();
          relayout();
        }
        return;
      case 'close':
        closePeek();
        closePalette();
        closeMenu();
        closeFind();
        return toggleDownloads(false);
      default:
        return;
    }
  }

  function wire() {
    el.list.addEventListener('click', onListClick);
    el.list.addEventListener('dblclick', (event) => {
      const row = rowFromEvent(event);
      if (row && row.kind === 'folder' && !event.target.closest('input')) startRename(row.id);
    });
    el.list.addEventListener('auxclick', (event) => {
      const row = rowFromEvent(event);
      if (event.button === 1 && row && row.kind === 'tab') fire('tab.close', { id: row.id });
    });
    el.list.addEventListener('contextmenu', onListContext);
    el.list.addEventListener('pointerdown', beginPointer);
    root.addEventListener('pointermove', movePointer);
    root.addEventListener('pointerup', endPointer);
    root.addEventListener('pointercancel', endPointer);
    el.listWrap.addEventListener('scroll', () => schedule(true), { passive: true });
    el.sidebar.addEventListener('wheel', onWheel, { passive: false });
    el.resizer.addEventListener('pointerdown', beginResize);
    el.edge.addEventListener('pointerenter', () => reveal(true));
    el.edge.addEventListener('pointerleave', () => root.clearTimeout(ui.revealTimer));
    el.sidebar.addEventListener('pointerenter', () => root.clearTimeout(ui.hideTimer));
    el.sidebar.addEventListener('pointerleave', () => reveal(false));
    el.scrim.addEventListener('pointerdown', () => {
      if (ui.palette.open) closePalette();
      else if (ui.peek) peekCommand('peek.close');
    });
    el.urlbar.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        el.urlbar.click();
      }
    });
    doc.addEventListener('pointerdown', (event) => {
      if (ui.menu && !event.target.closest('.menu')) closeMenu();
      if (ui.downloadsOpen && !event.target.closest('.downloads') && !event.target.closest('[title="Downloads"]')) toggleDownloads(false);
    });
    doc.addEventListener('keydown', (event) => {
      if (ui.menu) return menuKey(event);
      if (event.key !== 'Escape' || ui.palette.open) return;
      if (ui.downloadsOpen) toggleDownloads(false);
      else if (ui.peek) peekCommand('peek.close');
    });
    root.addEventListener('resize', () => {
      ui.viewport = { width: root.innerWidth, height: root.innerHeight };
      ui.listRect = null;
      ui.listHeight = el.listWrap.clientHeight;
      closeMenu();
      relayout();
      schedule(true);
    });
    root.addEventListener('blur', () => closeMenu());
    if (root.matchMedia) {
      const watch = (query) => {
        const media = root.matchMedia(query);
        const handler = () => {
          ui.themeKey = '';
          schedule();
        };
        if (media.addEventListener) media.addEventListener('change', handler);
        else if (media.addListener) media.addListener(handler);
      };
      watch('(prefers-color-scheme: dark)');
      watch('(prefers-reduced-motion: reduce)');
    }
    bridge.on('state', (message) => {
      ui.incoming = message.state;
      schedule();
    });
    bridge.on('overlay', onOverlay);
    bridge.on('toast', (message) => toast(message.message));
  }

  function start() {
    build();
    ui.listHeight = el.listWrap.clientHeight;
    if (root.ResizeObserver) {
      new root.ResizeObserver(() => {
        ui.listHeight = el.listWrap.clientHeight;
        ui.listRect = null;
        schedule(true);
      }).observe(el.listWrap);
    }
    bridge.send({ type: 'ready' });
  }

  root.OrbChrome = { start, openPalette, openFind, openPeek, toast, ui };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
