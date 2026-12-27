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
  const Privacy = root.OrbPrivacy;
  const bridge = root.orbweave;

  const LANE_FITS = 880;
  const FOOT_LANE = 56;
  const TOAST_ROOM = 16;
  const TOAST_MS = 4000;
  const FILE_TOAST_MS = 10000;
  const READ_MS = 60;
  const SETTLE_MS = 500;
  const DRAG_SLOP = 4;
  const DRAG_HOLD = 300;
  const FIND_DEBOUNCE = 120;
  const HISTORY_DEBOUNCE = 80;
  const PAGE_RADIUS = 10;
  const TYPING_GAP = 700;
  const INPUT_METHOD_KEY = 229;
  const WIDTH_STEP = 16;
  const SAY_DELAY = 100;
  const COUNT_DELAY = 600;
  const EDGE_REST = 150;
  const FOLDERS_IN_MENU = 5;
  const KEY_NAMES = { Cmd: 'Meta', Ctrl: 'Control', Opt: 'Alt', Up: 'ArrowUp', Down: 'ArrowDown' };
  const FOLDER_COLORS = ['gray', 'red', 'orange', 'yellow', 'green', 'teal', 'blue', 'purple', 'pink'];
  const PAGE_ICONS = { start: 'search', settings: 'gear', library: 'history', tasks: 'tabs', import: 'download' };
  const BLOCKING = ['alert', 'confirm', 'prompt', 'beforeunload'];
  const GOES_TO_PAGE = ['navigate', 'tab.open', 'tab.show', 'settings.show', 'library.show', 'history.show', 'reading.show', 'audit.show', 'tasks.show', 'tab.reopen', 'tab.view.source', 'space.create'];
  const LOCAL_COMMANDS = [
    { id: 'folder.create', title: 'Create folder', summary: 'Keep related tabs together in the sidebar' },
    { id: 'space.set', title: 'Rename Space', summary: 'Give the current Space another name' },
  ];
  const STAYS_HERE = ['sidebar.focus', 'downloads.show', 'agents.show', 'data.clear.show'];
  const DIALOG_BUTTONS = {
    alert: [{ label: 'OK', allow: true, primary: true }],
    confirm: [
      { label: 'Cancel', allow: false },
      { label: 'Continue', allow: true, primary: true },
    ],
    prompt: [
      { label: 'Cancel', allow: false },
      { label: 'Submit', allow: true, primary: true },
    ],
    beforeunload: [
      { label: 'Stay on page', allow: false },
      { label: 'Leave page', allow: true, primary: true },
    ],
    save_password: [
      { label: 'Never for this site', allow: false, remember: true },
      { label: 'Not now', allow: false },
      { label: 'Save', allow: true, primary: true },
    ],
    update_password: [
      { label: 'Never for this site', allow: false, remember: true },
      { label: 'Not now', allow: false },
      { label: 'Update', allow: true, primary: true },
    ],
  };

  const ui = {
    state: null,
    commands: [],
    frame: 0,
    viewport: { width: root.innerWidth, height: root.innerHeight },
    kind: /[?&]mode=quick\b/.test(root.location ? root.location.search : '') ? 'quick' : 'main',
    revealed: false,
    localWidth: null,
    layout: null,
    sent: null,
    editing: null,
    scale: 1,
    size: {},
    coarse: root.matchMedia ? root.matchMedia('(pointer: coarse)') : null,
    said: [],
    sayTimer: 0,
    away: true,
    downloadsOpener: null,
    peekOpener: null,
    peekTab: null,
    afterPeek: null,
    toasts: [],
    find: { open: false, tab: null, timer: 0, teller: 0, told: '', opener: null },
    downloadsOpen: false,
    downloadsUncover: false,
    undocked: false,
    menu: null,
    clear: null,
    dismissed: new Set(),
    palette: { open: false, mode: 'new_tab', query: '', model: { groups: [], flat: [] }, selected: 0, history: [], seq: Palette.createSequencer(), timer: 0, counter: 0, shown: '', opener: null },
    rows: [],
    memory: new WeakMap(),
    at: null,
    moved: null,
    typed: { text: '', time: 0 },
    drag: null,
    hint: null,
    edge: 0,
    hovering: false,
    suppressClick: false,
    urlEditing: false,
    resting: false,
    swipe: Gesture.createSwipe({ threshold: 90, idle: 220 }),
  };

  const el = {};
  const tips = new WeakMap();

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

  function iconButton(icon, label, onclick, extra) {
    const props = Object.assign({ class: 'icon-btn', type: 'button', 'aria-label': label, icon }, extra && extra.props);
    if (onclick) props.onclick = (event) => event.currentTarget.getAttribute('aria-disabled') !== 'true' && onclick(event);
    return setTip(h('button', props), label, extra && extra.command, extra && extra.args);
  }

  function setTip(node, label, command, args) {
    tips.set(node, { label, command, args });
    setAttr(node, 'title', tooltip(label, command, args));
    return node;
  }

  function refreshTips() {
    el.app.querySelectorAll('button').forEach((node) => {
      const tip = tips.get(node);
      if (tip) setAttr(node, 'title', tooltip(tip.label, tip.command, tip.args));
    });
  }

  function refill(container, nodes) {
    const active = doc.activeElement;
    const held = active !== container && container.contains(active);
    const id = held ? active.dataset.id : null;
    fill(container, nodes);
    if (!held) return;
    const buttons = Array.from(container.querySelectorAll('button'));
    const again = buttons.find((button) => id && button.dataset.id === id) || buttons[0];
    if (again) again.focus();
  }

  function setStop(container, stop) {
    container.querySelectorAll('button').forEach((button) => (button.tabIndex = button === stop ? 0 : -1));
  }

  function rove(container) {
    container.addEventListener('focusin', (event) => setStop(container, event.target));
    container.addEventListener('keydown', (event) => {
      const buttons = Array.from(container.querySelectorAll('button'));
      const at = buttons.indexOf(event.target);
      const wrapped = buttons.findIndex((button) => button.offsetTop !== buttons[0].offsetTop);
      const next = buttons[Layout.gridStep(at, buttons.length, wrapped === -1 ? buttons.length : wrapped, event.key)];
      if (at === -1 || !next || event.metaKey || event.ctrlKey || event.altKey) return;
      event.preventDefault();
      next.focus();
    });
  }

  function say(text) {
    if (!text || windowInfo().focused === false) return;
    ui.said.push(text);
    if (ui.sayTimer) return;
    el.status.replaceChildren();
    ui.sayTimer = root.setTimeout(() => {
      ui.sayTimer = 0;
      Format.tell(el.status, ui.said.splice(0).join('. '));
    }, SAY_DELAY);
  }

  function origin() {
    return ui.away || !canFocus(doc.activeElement) ? null : doc.activeElement;
  }

  function focusPage(target) {
    doc.activeElement.blur();
    ui.away = true;
    bridge.send({ type: 'focus', target: target || 'page' });
  }

  function rest(target) {
    if (activeId() || peekHolds() || isModal() || !canFocus(el.urlInput)) return focusPage(target);
    el.urlInput.focus();
    ui.resting = true;
    return takeFocus();
  }

  function isResting() {
    return ui.resting && doc.activeElement === el.urlInput && !el.urlInput.value;
  }

  function followPage() {
    if (ui.menu) return;
    const left = ui.away && windowInfo().focused === false && canFocus(doc.activeElement);
    if (left) bridge.send({ type: 'focus', target: 'tab_unless_held' });
    else if (!origin() || isResting()) rest('tab');
  }

  function dropHidden() {
    if (doc.activeElement === doc.body || canFocus(doc.activeElement)) return;
    if (ui.away) doc.activeElement.blur();
    else focusPage();
  }

  function takeFocus() {
    ui.away = false;
    bridge.send({ type: 'focus', target: 'interface' });
  }

  function canFocus(node) {
    return !!node && node !== doc.body && doc.contains(node) && !node.closest('[inert]') && node.checkVisibility({ visibilityProperty: true });
  }

  function giveBack(opener) {
    const target = opener && [opener, peekHolds() && el.peek].find(canFocus);
    schedule();
    if (!target) return rest();
    target.focus();
    if (ui.away) takeFocus();
    return undefined;
  }

  function fire(command, args) {
    bridge.fire(command, args || {});
  }

  function go(command, args) {
    fire(command, args);
    uncover();
    focusPage();
  }

  function uncover() {
    if (!ui.layout || ui.layout.mode !== 'overlay') return;
    ui.revealed = false;
    relayout();
  }

  function run(command, args) {
    return bridge.invoke(command, args || {}).catch((error) => {
      toast((error && error.message) || 'That did not work', true);
      throw error;
    });
  }

  function isMac() {
    return !ui.state || ui.state.platform === 'macos';
  }

  function chord(text) {
    if (!text) return '';
    const parts = String(text).split('+');
    if (!isMac()) return parts.join('+');
    const order = { Ctrl: 0, Opt: 1, Alt: 1, Shift: 2, Cmd: 3 };
    const glyph = { Ctrl: '\u2303', Opt: '\u2325', Alt: '\u2325', Shift: '\u21e7', Cmd: '\u2318', Up: '\u2191', Down: '\u2193', Left: '\u2190', Right: '\u2192', Backspace: '\u232b' };
    const keys = parts.filter((p) => !(p in order)).map((p) => glyph[p] || p);
    const mods = parts.filter((p) => p in order).sort((a, b) => order[a] - order[b]);
    return mods.map((m) => glyph[m]).join('') + keys.join('');
  }

  function shortcutFor(command, args) {
    const wanted = JSON.stringify(args || {});
    const entry = ui.commands.find((c) => c.id === command && JSON.stringify(c.args || {}) === wanted);
    return (entry && entry.shortcut) || '';
  }

  function keyNames(shortcut) {
    return shortcut ? shortcut.split('+').map((key) => KEY_NAMES[key] || key).join('+') : null;
  }

  function tooltip(label, command, args) {
    const keys = command ? chord(shortcutFor(command, args)) : '';
    return keys ? label + ' (' + keys + ')' : label;
  }

  function settings() {
    return (ui.state && ui.state.settings) || {};
  }

  function appearance() {
    return settings().appearance || {};
  }

  function windowInfo() {
    return (ui.state && ui.state.window) || {};
  }

  function space() {
    return Tree.activeSpace(ui.state);
  }

  function activeId() {
    const w = windowInfo();
    if (w.active_tab) return w.active_tab;
    const s = space();
    return s ? s.active_tab : null;
  }

  function activeTab() {
    return Tree.findTab(ui.state, activeId());
  }

  function splitOf(tabId) {
    const s = space();
    if (!s || !tabId) return null;
    return (s.splits || []).find((split) => split.tabs.includes(tabId)) || null;
  }

  function builtInIcon(url) {
    const page = /^orbweave:\/\/(?:chrome\/)?([a-z]+)/.exec(url || '');
    return (page && PAGE_ICONS[page[1]]) || null;
  }

  function rowIcon(row, title) {
    const own = row.favicon ? null : builtInIcon(row.url);
    return own ? Icons.icon(doc, own, 'favicon') : faviconNode(row.favicon, title);
  }

  function faviconNode(url, label) {
    if (url && /^(data:|https?:|orbweave:)/.test(url)) {
      const img = h('img', { class: 'favicon', src: url, alt: '', 'aria-hidden': 'true', draggable: 'false' });
      img.addEventListener('error', () => img.replaceWith(letterNode(label)));
      return img;
    }
    return letterNode(label);
  }

  function tabLetter(label) {
    return firstLetters(String(label || '').trim(), 1).toUpperCase() || '?';
  }

  function letterNode(label) {
    return h('span', { class: 'favicon letter', 'aria-hidden': 'true', text: tabLetter(label) });
  }

  function build() {
    Icons.install(doc);
    el.app = h('div', { id: 'app', 'data-kind': ui.kind, hidden: true });
    el.back = iconButton('back', 'Back', () => nav('back'), { command: 'history.nav', args: { action: 'back', wait: false } });
    el.forward = iconButton('forward', 'Forward', () => nav('forward'), { command: 'history.nav', args: { action: 'forward', wait: false } });
    el.reload = iconButton('reload', 'Reload', (event) => (activeTab() && activeTab().loading ? tabCommand('tab.stop') : nav(event.shiftKey ? 'hard_reload' : 'reload')));
    el.top = h('div', { class: 'sidebar-top' }, [
      h('span', { class: 'traffic', 'aria-hidden': 'true' }),
      iconButton('sidebar', 'Show or hide sidebar', () => fire('sidebar.toggle'), { command: 'sidebar.toggle' }),
      h('span', { class: 'spacer' }),
      el.back,
      el.forward,
      el.reload,
    ]);
    el.top.addEventListener('pointerdown', dragWindow);
    el.urlIcon = h('span', { class: 'url-icon', role: 'img' });
    el.urlInput = h('input', { class: 'url-input', type: 'text', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Address' });
    el.urlProgress = h('span', { class: 'url-progress', 'aria-hidden': 'true' });
    el.urlSecurity = h('span', { class: 'url-security' });
    el.shields = iconButton('shield', 'Shields', openShields, { props: { class: 'icon-btn url-shields', 'aria-expanded': 'false' } });
    el.url = h('div', { class: 'url-pill' }, [el.urlIcon, el.urlSecurity, el.urlInput, el.shields, el.urlProgress]);
    el.prompts = h('div', { class: 'prompts' });
    el.floating = h('div', { class: 'prompts floating', hidden: '' });
    el.favorites = h('div', { class: 'favorites', role: 'toolbar', 'aria-label': 'Favorites' });
    el.parts = {
      header: h('div', { class: 'tree-part' }),
      pinned: h('div', { class: 'tree-part', role: 'tree', 'aria-label': 'Pinned tabs' }),
      divider: h('div', { class: 'tree-part' }),
      today: h('div', { class: 'tree-part', role: 'tree', 'aria-label': 'Tabs from today' }),
    };
    el.tree = h('div', { class: 'tree' }, Object.values(el.parts));
    el.treeWrap = h('div', { class: 'tree-wrap' }, [el.tree]);
    el.newTab = setTip(h('button', { class: 'new-tab', type: 'button', icon: 'plus', onclick: () => openPalette('', 'new_tab') }, [h('span', { text: 'New tab' })]), 'New tab', 'palette.open');
    el.agents = h('div', { class: 'agents', role: 'group', 'aria-label': 'Agents' });
    el.downloadsButton = iconButton('download', 'Show downloads', () => toggleDownloads(), { command: 'downloads.show', props: { 'aria-expanded': 'false' } });
    el.spaces = h('div', { class: 'spaces', role: 'toolbar', 'aria-label': 'Spaces' });
    el.allSpaces = iconButton('more', 'Show all Spaces', () => listSpaces(), { props: { class: 'icon-btn all-spaces', 'aria-haspopup': 'menu', hidden: true } });
    el.foot = h('div', { class: 'sidebar-foot' }, [
      el.downloadsButton,
      el.spaces,
      el.allSpaces,
      iconButton('plus', 'Create Space', () => createSpace()),
      iconButton('gear', 'Settings', () => go('settings.show'), { command: 'settings.show' }),
    ]);
    el.downloads = h('div', { class: 'downloads float', role: 'dialog', 'aria-label': 'Downloads', hidden: true });
    el.resizer = h('div', {
      class: 'resizer',
      role: 'separator',
      tabindex: '0',
      'aria-orientation': 'vertical',
      'aria-label': 'Resize sidebar',
      'aria-valuemax': String(Layout.MAX_SIDEBAR),
    });
    el.update = h('button', { class: 'update-pill', type: 'button', hidden: true });
    el.update.addEventListener('click', () => {
      const command = el.update.dataset.command;
      if (command === 'settings.show') go('settings.show', { section: 'updates' });
      else if (command) fire(command);
    });
    el.body = h('div', { class: 'sidebar-body' }, [el.prompts, el.favorites, el.treeWrap, el.newTab, el.agents, el.update]);
    el.sidebar = h('aside', { class: 'sidebar', 'aria-label': 'Sidebar' }, [h('h1', { class: 'visually-hidden', text: 'orbweave' }), el.top, el.url, el.body, el.foot, el.downloads, el.resizer]);
    el.agentBar = h('div', { class: 'agent-bar', role: 'group', 'aria-label': 'Agent in this tab', hidden: true });
    el.findField = h('input', { type: 'search', class: 'find-field', placeholder: 'Find in page', 'aria-label': 'Find in page', spellcheck: 'false' });
    el.findCount = h('span', { class: 'find-count tabular' });
    el.findBar = h('div', { class: 'find-bar float', role: 'search', hidden: true }, [
      el.findField,
      el.findCount,
      iconButton('up', 'Find previous', () => findStep(true), { command: 'find.previous' }),
      iconButton('down', 'Find next', () => findStep(false), { command: 'find.next' }),
      iconButton('close', 'Close find', () => closeFind()),
    ]);
    el.lane = h('div', { class: 'lane' }, [el.agentBar, el.findBar]);
    el.panes = h('div', { class: 'panes', 'aria-hidden': 'true' });
    el.toastStatus = h('div', { role: 'status' });
    el.toastAlert = h('div', { role: 'alert' });
    el.toastBox = h('div', { class: 'toasts' }, [el.toastStatus, el.toastAlert]);
    el.quickBar = h('header', { class: 'quick-bar' }, [
      h('span', { class: 'traffic', 'aria-hidden': 'true' }),
      (el.quickHost = h('span', { class: 'quick-host', dir: 'auto' })),
      h('button', { class: 'btn small', type: 'button', text: 'Open in main window', onclick: () => fire('peek.expand') }),
      iconButton('close', 'Close window', () => fire('window.close'), { command: 'window.close' }),
    ]);
    el.quickBar.addEventListener('pointerdown', dragWindow);
    el.start = h('button', { class: 'btn quiet', type: 'button', onclick: () => openPalette('', 'new_tab') });
    el.startBox = h('div', { class: 'page-start', hidden: true }, [el.start]);
    el.page = h('main', { class: 'page-area', 'aria-label': 'Page' }, [el.lane, el.panes, el.startBox, el.toastBox]);
    el.backdrop = h('div', { class: 'backdrop', hidden: true });
    el.peek = h('div', { class: 'peek-card', role: 'dialog', tabindex: '-1', 'aria-label': 'Peek', hidden: true });
    el.paletteField = h('input', {
      class: 'palette-field',
      type: 'text',
      role: 'combobox',
      'aria-label': 'Command bar',
      'aria-expanded': 'false',
      'aria-controls': 'palette-list',
      'aria-autocomplete': 'list',
      spellcheck: 'false',
      autocomplete: 'off',
      placeholder: 'Search or enter address',
    });
    el.paletteClear = iconButton('close', 'Clear search', () => clearPalette());
    el.paletteList = h('div', { class: 'palette-list', id: 'palette-list', role: 'listbox', 'aria-label': 'Results' });
    el.paletteNone = h('div', { class: 'palette-list', hidden: true });
    el.palette = h('div', { class: 'palette float', role: 'dialog', 'aria-modal': 'true', 'aria-label': 'Command bar', hidden: true }, [h('div', { class: 'palette-head', icon: 'search' }, [el.paletteField, el.paletteClear]), el.paletteList, el.paletteNone]);
    el.clear = h('div', { class: 'dialog float', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'clear-title', 'aria-describedby': 'clear-text', tabindex: '-1', hidden: true });
    el.menu = h('div', { class: 'menu float', role: 'menu', hidden: true });
    el.status = h('div', { class: 'visually-hidden', role: 'status', 'aria-live': 'polite' });
    el.ruler = h('div', { hidden: true });
    el.app.append(el.sidebar, el.page, el.quickBar, el.backdrop, el.peek, el.floating, el.palette, el.clear, el.menu, el.status, el.ruler);
    doc.body.appendChild(el.app);
    const cards = (box) => ({ box, list: Diff.createKeyedList(box, (item) => (Agents.fromAgent(item.prompt) ? agentCard(item.prompt) : promptCard(item.prompt)), () => {}), opener: null, focused: null });
    ui.sidebarCards = cards(el.prompts);
    ui.floatingCards = cards(el.floating);
    ui.lists = Object.keys(el.parts).map((part) => [part, Diff.createKeyedList(el.parts[part], createRow, updateRow)]);
  }

  function dragWindow(event) {
    if (event.button !== 0 || event.target.closest('button, input')) return;
    bridge.send({ type: 'drag' });
  }

  function nav(action) {
    const tab = activeId();
    if (tab) fire('history.nav', { action, tab, wait: false });
  }

  function tabCommand(command, extra) {
    const tab = activeId();
    if (tab) fire(command, Object.assign({ tab }, extra || {}));
  }

  function createSpace() {
    run('space.create', { switch: true })
      .then((value) => {
        if (value && value.space) nameSpace(value.space, true);
      })
      .catch(() => {});
  }

  function nameSpace(id, created) {
    reveal();
    if (id !== ui.state.active_space && !created) fire('space.switch', { space: id });
    ui.editing = id;
    ui.created = created ? id : null;
    schedule();
  }

  function moveSpace(s, by) {
    const at = ui.state.spaces.indexOf(ui.state.spaces.find((other) => other.id === s.id));
    const index = at + by;
    if (!ui.state.spaces[index]) return;
    run('space.reorder', { space: s.id, index })
      .then(() => say(s.name + ', ' + (index + 1) + ' of ' + ui.state.spaces.length))
      .catch(() => {});
  }

  function spaceKey(event) {
    const button = event.target.closest('.space-btn');
    const s = button && ui.state.spaces.find((other) => other.id === button.dataset.id);
    if (!s || event.metaKey || event.ctrlKey) return;
    const moves = event.altKey && { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (!moves && (event.key !== 'F2' || event.altKey)) return;
    event.preventDefault();
    if (moves) moveSpace(s, moves);
    else nameSpace(s.id);
  }

  function spaceMenu(s) {
    const at = ui.state.spaces.findIndex((other) => other.id === s.id);
    return [
      { label: 'Rename Space\u2026', icon: 'edit', shortcut: 'F2', run: () => nameSpace(s.id) },
      { label: 'Move earlier', icon: 'back', disabled: at === 0, run: () => moveSpace(s, -1) },
      { label: 'Move later', icon: 'forward', disabled: at === ui.state.spaces.length - 1, run: () => moveSpace(s, 1) },
      null,
      { label: 'Delete Space\u2026', icon: 'trash', danger: true, disabled: ui.state.spaces.length < 2, run: () => confirmDelete(s) },
    ];
  }

  function confirmDelete(s) {
    const at = (el.spaces.querySelector('[data-id="' + s.id + '"]') || el.spaces).getBoundingClientRect();
    openMenu(
      at.left,
      at.top,
      [
        { label: 'Keep Space', icon: 'back', run: () => {} },
        null,
        { label: 'Delete tabs and logins of ' + s.name, icon: 'trash', danger: true, run: () => fire('space.delete', { space: s.id }) },
      ],
      null,
      'Delete ' + s.name,
    );
  }

  function schedule() {
    if (ui.frame) return;
    ui.frame = (root.requestAnimationFrame || ((fn) => root.setTimeout(fn, 16)))(() => {
      ui.frame = 0;
      render();
    });
  }

  function render() {
    if (!ui.state) return;
    setHidden(el.app, false);
    applyTheme();
    renderToolbar();
    renderUrl();
    renderPrompts();
    renderFavorites();
    if (!ui.drag) renderTree();
    renderAgents();
    renderSpaces();
    renderDownloads();
    renderUpdate();
    renderFind();
    renderAgentBar();
    renderPeek();
    renderQuick();
    renderStart();
    if (ui.palette.open) refreshPalette();
    relayout();
    dropHidden();
  }

  function renderStart() {
    setHidden(el.startBox, ui.kind === 'quick' || !!activeId());
    const keys = chord(shortcutFor('palette.open'));
    if (el.startBox.hidden || el.start.dataset.keys === keys) return;
    el.start.dataset.keys = keys;
    fill(el.start, keys ? [h('span', { text: 'Press' }), h('kbd', { text: keys }), h('span', { text: 'to open a tab' })] : [h('span', { text: 'Open a tab' })]);
  }

  const applyMotion = Theme.watchMotion(doc, () => appearance().motion);

  function applyTheme() {
    const s = space();
    const vars = Theme.themeVars(s && s.theme);
    for (const key of Object.keys(vars)) setStyle(el.app, key, vars[key]);
    setData(el.app, 'platform', isMac() ? 'macos' : 'other');
    applyMotion();
  }

  function renderToolbar() {
    const tab = activeTab();
    setDisabled(el.back, !(tab && tab.can_go_back));
    setDisabled(el.forward, !(tab && tab.can_go_forward));
    const loading = !!(tab && tab.loading);
    if (el.reload.dataset.loading !== String(loading)) {
      el.reload.dataset.loading = String(loading);
      el.reload.replaceChildren(Icons.icon(doc, loading ? 'stop' : 'reload'));
      el.reload.setAttribute('aria-label', loading ? 'Stop loading' : 'Reload');
      if (loading) setTip(el.reload, 'Stop loading', 'tab.stop');
      else setTip(el.reload, 'Reload', 'history.nav', { action: 'reload', wait: false });
    }
    setDisabled(el.reload, !tab);
  }

  function setAttr(node, name, value) {
    if (node.getAttribute(name) === value) return;
    if (value === null) node.removeAttribute(name);
    else node.setAttribute(name, value);
  }

  function setText(node, text) {
    if (node.textContent !== text) node.textContent = text;
  }

  function setData(node, key, value) {
    if (node.dataset[key] !== value) node.dataset[key] = value;
  }

  function setHidden(node, off) {
    if (node.hidden !== off) node.hidden = off;
  }

  function setStyle(node, name, value) {
    if (node.style.getPropertyValue(name) !== value) node.style.setProperty(name, value);
  }

  function setDisabled(node, off) {
    setAttr(node, 'aria-disabled', off ? 'true' : null);
  }

  function renderUrl() {
    const tab = activeTab();
    const url = (tab && tab.url) || '';
    const security = Format.security(url, !!tab && tab.failed);
    const insecure = security === 'insecure';
    const icon = { insecure: 'warning', secure: 'lock', none: builtInIcon(url) || (url ? 'globe' : 'search') }[security];
    setHidden(el.url, appearance().show_url_bar === false);
    if (el.urlIcon.dataset.icon !== icon) {
      el.urlIcon.dataset.icon = icon;
      el.urlIcon.replaceChildren(Icons.icon(doc, icon));
    }
    setAttr(el.urlIcon, 'aria-label', 'Secure connection');
    setAttr(el.urlIcon, 'aria-hidden', icon === 'lock' ? null : 'true');
    setText(el.urlSecurity, insecure ? 'Not secure' : '');
    setHidden(el.urlSecurity, !insecure);
    const site = Format.siteKey(url);
    setHidden(el.shields, !site);
    setData(el.shields, 'state', shieldsUp(site) ? 'up' : 'down');
    setAttr(el.shields, 'aria-label', (shieldsUp(site) ? 'Shields up on ' : 'Shields down on ') + site);
    const shown = !addressOf(tab) ? '' : url.startsWith('orbweave:') ? Format.displayTitle(tab) : Format.hostOf(url);
    if (!ui.urlEditing && el.urlInput.value !== shown) el.urlInput.value = shown;
    setAttr(el.urlInput, 'placeholder', 'Search or enter address');
    const progress = tab && tab.loading ? Math.max(0.08, tab.progress || 0) : 0;
    setStyle(el.urlProgress, 'transform', 'scaleX(' + progress + ')');
    setData(el.urlProgress, 'active', tab && tab.loading ? 'true' : 'false');
  }

  function shieldsUp(site) {
    const privacy = settings().privacy || {};
    return blocksLists(privacy) && !(privacy.shields_off || []).includes(site);
  }

  function blocksLists(privacy) {
    return privacy.block_trackers !== false || !!privacy.block_cookie_notices;
  }

  function openShields(event) {
    const tab = activeTab();
    const site = Format.siteKey((tab && tab.url) || '');
    if (!site) return;
    const up = shieldsUp(site);
    const privacy = settings().privacy || {};
    const blocking = blocksLists(privacy);
    const forgets = (privacy.forget_on_close || []).includes(site);
    const rect = el.shields.getBoundingClientRect();
    openMenu(
      rect.left,
      rect.bottom + 4,
      [
        {
          label: up ? 'Shields up on ' + site : 'Shields down on ' + site,
          icon: 'shield',
          checked: up,
          disabled: !blocking,
          run: () => run('shields.site', { site, state: up ? 'down' : 'up' }).then(() => fire('history.nav', { tab: tab.id, action: 'reload' })).catch(() => {}),
        },
        blocking ? null : { label: 'Tracker blocking is off in settings', icon: 'warning', disabled: true, run: () => {} },
        {
          label: 'Forget ' + site + ' when closed',
          icon: 'trash',
          checked: forgets,
          run: () => fire('shields.forget', { site, state: forgets ? 'off' : 'on' }),
        },
        null,
        ...permissionItems(tab),
        null,
        { label: 'Clear cookies of ' + site + '\u2026', icon: 'trash', danger: true, run: () => confirmSiteClear(site) },
        { label: 'Privacy settings', icon: 'gear', run: () => go('settings.show', { section: 'privacy' }) },
      ],
      event && event.currentTarget,
      'Shields',
    );
  }

  function openBelowShields(items, label) {
    const rect = el.shields.getBoundingClientRect();
    openMenu(rect.left, rect.bottom + 4, items, el.shields, label);
  }

  function permissionItems(tab) {
    const here = space();
    const origin = Privacy.secureOrigin(tab.url);
    if (!origin) return [{ label: 'This site asks each time, it is not secure', icon: 'key', disabled: true, run: () => {} }];
    if (here.ephemeral) return [{ label: 'A private Space keeps no permissions', icon: 'key', disabled: true, run: () => {} }];
    const answers = Privacy.answersFor(here, origin);
    const items = answers.map(({ kind, answer }) => ({
      label: Privacy.permissionName(kind) + ': ' + Privacy.ANSWERS.find((one) => one.value === answer).label.toLowerCase(),
      icon: Privacy.permissionIcon(kind),
      run: () => openPermission(here.id, origin, kind, answer),
    }));
    const reset = { label: 'Reset permissions', icon: 'reset', run: () => run('site.permissions.reset', { site: origin, space: here.id }).catch(() => {}) };
    return items.concat(answers.some(({ answer }) => answer !== 'ask') ? reset : null);
  }

  function openPermission(spaceId, site, permission, now) {
    const choice = ({ value, label }) => ({
      label,
      radio: true,
      checked: value === now,
      run: () => run('site.permissions.set', { site, permission, answer: value, space: spaceId }).catch(() => {}),
    });
    const title = Privacy.permissionName(permission) + ' for ' + Format.hostOf(site);
    openBelowShields([{ label: title, icon: Privacy.permissionIcon(permission), disabled: true, run: () => {} }, null].concat(Privacy.ANSWERS.map(choice)), title);
  }

  function confirmSiteClear(site) {
    const spaceId = space().id;
    const clear = () =>
      run('site.data.clear', { origin: site, space: spaceId, types: ['cookies', 'storage'] })
        .then(() => toast('Cleared cookies and site data of ' + site))
        .catch(() => {});
    openBelowShields([{ label: 'Keep cookies', icon: 'back', run: () => {} }, null, { label: 'Clear and sign out of ' + site, icon: 'trash', danger: true, run: clear }], 'Clear cookies of ' + site);
  }

  function addressOf(tab) {
    return Format.addressOf((tab && tab.url) || '');
  }

  function waits(tab) {
    return !!tab && !!tab.url && !addressOf(tab) && !tab.loading;
  }

  function beginUrlEdit() {
    ui.urlEditing = true;
    el.urlInput.value = addressOf(activeTab());
    if (!ui.urlPressed) el.urlInput.select();
  }

  function pressUrl(event) {
    if (event.target !== el.urlInput || event.button) return;
    ui.urlPressed = (ui.away || !ui.urlEditing) && { x: event.clientX, y: event.clientY };
    if (ui.urlPressed) el.urlInput.setSelectionRange(0, 0);
  }

  function releaseUrl(event) {
    const from = ui.urlPressed;
    if (!from) return;
    ui.urlPressed = false;
    const still = Math.hypot(event.clientX - from.x, event.clientY - from.y) < DRAG_SLOP;
    if (still || el.urlInput.selectionStart === el.urlInput.selectionEnd) el.urlInput.select();
  }

  function endUrlEdit() {
    ui.resting = false;
    ui.urlEditing = false;
    ui.urlPressed = false;
    renderUrl();
  }

  function submitUrl() {
    const target = Palette.resolve(ui.state, el.urlInput.value);
    const tab = activeId();
    if (!target) return;
    if (tab) fire('navigate', { url: target.url, tab });
    else fire('tab.open', { url: target.url, background: false });
    uncover();
    focusPage();
  }

  function renderPrompts() {
    const all = (ui.state && ui.state.prompts) || [];
    const fromAgents = all.filter((p) => Agents.fromAgent(p) && !ui.dismissed.has(p.id));
    const place = Layout.placePrompts(all.filter((p) => !Agents.fromAgent(p)), windowInfo(), ui.kind === 'quick' || ui.undocked, activeId());
    const floating = (ui.undocked ? fromAgents : []).concat(place.floating);
    ui.floatingOver = place.over;
    renderCards(ui.sidebarCards, ui.undocked ? [] : fromAgents.concat(place.sidebar));
    renderCards(ui.floatingCards, floating);
    setHidden(el.floating, !floating.length);
  }

  function renderCards(cards, prompts) {
    const box = cards.box;
    const held = box.contains(doc.activeElement);
    const delta = cards.list.apply(prompts.map((prompt) => ({ key: JSON.stringify(prompt), prompt, sig: '' })));
    const first = box.querySelector('[data-focus]');
    const asking = first && first.closest('.prompt').dataset.id;
    if (box === el.floating && prompts.length) setHidden(box, false);
    if (held && !ui.away && !box.contains(doc.activeElement)) {
      giveBack(first || box.querySelector('.prompt') || cards.opener);
    } else if (first && cards.focused !== asking && !isBusy() && !(el.tree.contains(origin()) && prompts.every(Agents.fromAgent))) {
      if (!held || ui.away) cards.opener = origin();
      first.focus();
      if (ui.away && prompts.some(stopsPage)) takeFocus();
    }
    if (!first) cards.focused = null;
    else if (box.contains(doc.activeElement)) cards.focused = asking;
    for (const key of delta.added) {
      const card = cards.list.node(key);
      if (ui.away || !card.contains(doc.activeElement)) say(Array.from(card.querySelectorAll('p'), (line) => line.textContent).join(' '));
    }
  }

  function stopsPage(prompt) {
    return BLOCKING.includes(prompt.kind) && prompt.tab === (peekHolds() ? windowInfo().peek : activeId());
  }

  function placeFloating(over) {
    setStyle(el.floating, '--over-x', over.x + 'px');
    setStyle(el.floating, '--over-y', over.y + 'px');
    setStyle(el.floating, '--over-w', over.width + 'px');
    setStyle(el.floating, '--over-h', over.height + 'px');
    return Math.min(el.floating.offsetHeight, over.height);
  }

  function isModal() {
    return ui.palette.open || !!ui.clear;
  }

  function isBusy() {
    return isModal() || !!ui.menu || !!(origin() && origin().closest('input, .menu'));
  }

  function agentName(prompt) {
    const agent = Agents.agentFor(ui.state, prompt.agent);
    return (agent && agent.name) || prompt.agent_name || prompt.agent || 'An agent';
  }

  function agentActions(prompt) {
    if (prompt.expired) {
      return [
        h('span', { class: 'prompt-text', text: 'Expired, nothing was allowed' }),
        h('button', { class: 'btn small', type: 'button', text: 'Dismiss', onclick: () => dismissPrompt(prompt) }),
      ];
    }
    if (prompt.kind === 'approval') {
      return Agents.APPROVAL_CHOICES.map((c) =>
        h('button', {
          class: 'btn small' + (c.primary ? ' primary' : ''),
          type: 'button',
          text: c.label,
          'data-focus': c.decision === 'deny',
          onclick: () => fire('approval.respond', Agents.approvalArgs(prompt, c.decision)),
        }),
      );
    }
    if (prompt.kind === 'handoff') {
      return [
        h('button', { class: 'btn small', type: 'button', text: 'Decline', onclick: () => fire('handoff.done', { id: prompt.id, declined: true }) }),
        h('button', { class: 'btn small primary', type: 'button', text: 'Done', onclick: () => fire('handoff.done', { id: prompt.id }) }),
      ];
    }
    const respond = (answer) => fire('ask.respond', answer == null ? { id: prompt.id, declined: true } : { id: prompt.id, answer });
    const dismiss = h('button', { class: 'btn small', type: 'button', text: 'Dismiss', onclick: () => respond(null) });
    const options = Array.isArray(prompt.options) ? prompt.options.filter((o) => typeof o === 'string') : [];
    if (options.length) return [dismiss].concat(options.map((o) => h('button', { class: 'btn small', type: 'button', text: o, onclick: () => respond(o) })));
    const field = h('input', { type: 'text', class: 'prompt-field', 'aria-label': 'Answer' });
    const send = () => respond(field.value.trim() || (prompt.style === 'confirm' ? 'yes' : ''));
    field.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') send();
    });
    return [field, dismiss, h('button', { class: 'btn small primary', type: 'button', text: 'Send', onclick: send })];
  }

  function agentCard(prompt) {
    const id = 'prompt-' + prompt.id;
    const name = agentName(prompt);
    const lead = prompt.kind === 'approval' ? ' wants to' : prompt.kind === 'handoff' ? ' needs your help' : ' asks';
    const children = [
      h('p', { class: 'prompt-title' }, [h('b', { dir: 'auto', text: name }), lead]),
      h('p', { id: id + '-text', class: 'prompt-text', dir: 'auto', text: prompt.summary || 'perform a sensitive action' }),
    ];
    if (prompt.detail) children.push(h('details', { class: 'prompt-detail' }, [h('summary', { text: 'Show command' }), h('code', { class: 'mono', text: prompt.detail })]));
    children.push(h('div', { class: 'prompt-actions' }, agentActions(prompt)));
    const card = h('div', { class: 'prompt', role: 'alertdialog', 'aria-live': 'off', tabindex: '-1', 'aria-label': children[0].textContent, 'aria-describedby': id + '-text', 'data-kind': prompt.kind, 'data-id': prompt.id }, children);
    card.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      if (prompt.expired) dismissPrompt(prompt);
      else if (prompt.kind === 'approval') fire('approval.respond', Agents.approvalArgs(prompt, 'deny'));
      else if (prompt.kind === 'handoff') fire('handoff.done', { id: prompt.id, declined: true });
      else fire('ask.respond', { id: prompt.id, declined: true });
    });
    return card;
  }

  function dismissPrompt(prompt) {
    ui.dismissed.add(prompt.id);
    renderPrompts();
  }

  function permissionName(prompt) {
    return (prompt.label || 'device').replace(/^allow /i, '').toLowerCase();
  }

  function permissionTitle(prompt, origin) {
    const page = Format.hostOf((Tree.findTab(ui.state, prompt.tab) || {}).url || '');
    const lead = {
      frame: [h('b', { text: origin }), ', inside ' + (page || 'this page') + ','],
      page_or_frame: [h('b', { text: origin }), ', or a page inside it,'],
    }[prompt.asker] || [h('b', { text: origin })];
    return h('p', { class: 'prompt-title' }, lead.concat(' wants to use your ' + permissionName(prompt)));
  }

  function permissionButtons(prompt) {
    if (!prompt.keeps) return [{ label: 'Block', allow: false }, { label: 'Allow ' + permissionName(prompt), allow: true }];
    return [{ label: 'Block', allow: false, remember: true }, { label: 'Allow every time', allow: true, remember: true }, { label: 'Allow', allow: true }];
  }

  function promptCard(prompt) {
    const id = 'prompt-' + prompt.id;
    const origin = Format.hostOf(prompt.origin || '') || 'This page';
    const children = [];
    let field = null;
    if (prompt.kind === 'permission') {
      children.push(permissionTitle(prompt, origin));
      if (prompt.keeps) children.push(h('p', { id: id + '-text', class: 'prompt-text', text: 'Allow counts once. The other two answers are kept for this site in this Space.' }));
    } else if (prompt.kind === 'save_password' || prompt.kind === 'update_password') {
      const lead = prompt.kind === 'save_password' ? 'Save your password for ' : 'Update your password for ';
      children.push(h('p', { class: 'prompt-title' }, [lead, h('b', { text: origin }), '?']));
      if (prompt.username) children.push(h('p', { id: id + '-text', class: 'prompt-text', dir: 'auto', text: prompt.username }));
      if (prompt.message) children.push(h('p', { id: id + '-why', class: 'prompt-text', text: prompt.message }));
    } else {
      children.push(h('p', { class: 'prompt-title' }, [h('b', { text: origin }), prompt.kind === 'beforeunload' ? ' asks if you want to leave' : ' says']));
      if (prompt.message) children.push(h('p', { id: id + '-text', class: 'prompt-text', dir: 'auto', text: prompt.message }));
      if (prompt.kind === 'prompt') {
        field = h('input', { type: 'text', class: 'prompt-field', 'aria-label': 'Answer', 'data-focus': '' });
        field.value = prompt.default || '';
        children.push(field);
      }
    }
    const buttons =
      prompt.kind === 'permission'
        ? permissionButtons(prompt)
        : DIALOG_BUTTONS[prompt.kind] || DIALOG_BUTTONS.alert;
    const shown = Date.now();
    const meantForPage = (event) => prompt.kind === 'permission' && event.detail > 0 && Date.now() - shown < SETTLE_MS;
    const answer = (allow, remember) => {
      if (prompt.saving) return;
      const args = { prompt: prompt.id, allow };
      if (remember) args.remember = true;
      if (field && allow) args.text = field.value;
      if (!card.contains(doc.activeElement)) card.focus();
      fire('permission.respond', args);
    };
    const dialog = ['alert', 'confirm', 'beforeunload'].includes(prompt.kind);
    const actions = h(
      'div',
      { class: 'prompt-actions' },
      prompt.saving
        ? [h('button', { class: 'btn small', type: 'button', 'aria-disabled': 'true', text: 'Saving\u2026' })]
        : buttons.map((b) => h('button', { class: 'btn small' + (b.primary && prompt.kind !== 'permission' ? ' primary' : ''), type: 'button', 'data-focus': b.primary && dialog ? '' : null, text: b.label, onclick: (event) => meantForPage(event) || answer(b.allow, b.remember) })),
    );
    children.push(actions);
    const described = children.slice(1).map((child) => child.getAttribute('id')).filter(Boolean).join(' ');
    const card = h('div', { class: 'prompt', role: 'alertdialog', 'aria-live': 'off', tabindex: '-1', 'aria-label': children[0].textContent, 'aria-describedby': described || null, 'data-kind': prompt.kind, 'data-id': prompt.id }, children);
    card.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        answer(false);
      } else if (event.key === 'Enter' && field && event.target === field) {
        answer(true);
      }
    });
    return card;
  }

  function renderFavorites() {
    const list = (ui.state && ui.state.favorites) || [];
    const key = JSON.stringify(list);
    if (el.favorites.dataset.key === key) return;
    el.favorites.dataset.key = key;
    el.favorites.hidden = !list.length;
    refill(el.favorites, list.map((f) => {
        const label = Format.displayTitle(f);
        const tile = h('button', { class: 'favorite', type: 'button', title: label, 'aria-label': 'Open ' + label, 'data-id': f.id }, [faviconNode(f.favicon, label)]);
        tile.addEventListener('click', () => go('tab.open', { url: f.url, background: false }));
        tile.addEventListener('contextmenu', (event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, [
            { label: 'Open', icon: 'globe', run: () => go('tab.open', { url: f.url, background: false }) },
            { label: 'Open in peek', icon: 'expand', run: () => fire('peek', { url: f.url }) },
            { label: 'Copy link', icon: 'link', run: () => copyText(f.url) },
            null,
            { label: 'Remove from favorites', icon: 'trash', danger: true, run: () => fire('favorite.remove', { favorite: f.id }) },
          ], tile, label);
        });
        return tile;
      }),
    );
    if (!el.favorites.contains(doc.activeElement)) setStop(el.favorites, el.favorites.querySelector('button'));
  }

  function copyText(text) {
    if (root.navigator && root.navigator.clipboard && root.navigator.clipboard.writeText) {
      root.navigator.clipboard.writeText(text).then(() => toast('Link copied'), () => toast('Copy did not work', true));
    }
  }

  function renderTree() {
    const rows = Tree.flatten(ui.state, { editing: ui.editing, activity: Agents.visible(ui.state), tips: shortcutFor('mute') + ' ' + shortcutFor('tab.close'), memory: ui.memory });
    const field = ui.editing && el.tree.querySelector('.rename');
    const typing = !!field && field === doc.activeElement;
    if (field && !rows.some((row) => row.id === ui.editing)) return commitRename(field);
    const before = ui.rows;
    if (el.treeEmpty && rows.length === before.length && rows.every((row, at) => row.key === before[at].key && row.sig === before[at].sig)) return;
    const held = focusedRow();
    ui.rows = rows;
    for (const [part, list] of ui.lists) {
      const shown = ui.rows.filter((row) => partOf(row) === part);
      setHidden(el.parts[part], !shown.length);
      list.apply(shown);
    }
    const hasTabs = ui.rows.some((r) => r.kind === 'tab');
    setData(el.tree, 'state', hasTabs ? 'content' : 'empty');
    const kept = held && Tree.survivor(before, ui.rows, held.key);
    placeTabStop(kept || null);
    if (typing && ui.editing) field.focus();
    else if (held && !held.node.contains(doc.activeElement) && (kept || ui.at)) focusRow(kept || ui.at);
    if (!el.treeEmpty) {
      el.treeEmpty = h('div', { class: 'empty tree-empty' }, [h('b'), h('span')]);
      el.treeWrap.appendChild(el.treeEmpty);
    }
    const hidden = !!(space() && space().ephemeral);
    setText(el.treeEmpty.childNodes[0], hidden ? 'Private Space' : 'No tabs in this Space yet');
    setText(el.treeEmpty.childNodes[1], hidden ? 'History, cookies and logins are gone when you quit.' : 'Open a page to start.');
    setHidden(el.treeEmpty, hasTabs);
    tellMove();
    return undefined;
  }

  function tellMove() {
    const row = ui.moved && ui.rows.find((r) => r.key === ui.moved.key);
    if (!row || (row.parent === ui.moved.parent && row.section === ui.moved.section && row.index === ui.moved.index)) return;
    const folder = ui.rows.find((r) => r.id === row.parent);
    ui.moved = null;
    say(Format.displayTitle(row) + ', ' + (row.index + 1) + ' of ' + row.size + ' in ' + (folder ? folder.name : row.section === 'pinned' ? 'Pinned' : 'Today'));
  }

  function moveTo(row, target) {
    const args = { tab: row.id, section: target.section, index: target.index };
    if (target.folder) args.folder = target.folder;
    fire('tab.move', args);
  }

  function moveBy(row, down) {
    const target = Tree.stepTarget(ui.rows, row.key, down);
    if (!target) return;
    ui.moved = row;
    moveTo(row, target);
  }

  function partOf(row) {
    return Tree.isItem(row) ? row.section : row.kind;
  }

  function nodeOf(key) {
    for (const [, list] of ui.lists) if (list.node(key)) return list.node(key);
    return null;
  }

  function focusedRow() {
    const node = el.tree.contains(doc.activeElement) ? doc.activeElement.closest('[role="treeitem"]') : null;
    return node ? { node, key: node.dataset.key } : null;
  }

  function placeTabStop(key) {
    const next = Tree.tabStop(ui.rows, key);
    const before = ui.at && nodeOf(ui.at);
    if (before && next !== ui.at) before.tabIndex = -1;
    ui.at = next;
    const node = next && nodeOf(next);
    if (node && node.tabIndex !== 0) node.tabIndex = 0;
  }

  function focusRow(key) {
    placeTabStop(key);
    const node = nodeOf(key);
    if (node) node.focus();
  }

  function createRow(row) {
    const node = h('div', { class: 'row row-' + row.kind });
    node.dataset.key = row.key;
    if (Tree.isItem(row)) node.tabIndex = -1;
    return node;
  }

  function updateRow(node, row, before) {
    if (before && row.look && before.look === row.look) return placeInTree(node, row);
    setAttr(node, 'class', 'row row-' + row.kind);
    setData(node, 'id', row.id);
    setData(node, 'kind', row.kind);
    if (row.kind === 'header') return renderHeader(node, row);
    if (row.kind === 'divider') return renderDivider(node);
    if (row.kind === 'folder') return renderFolder(node, row);
    return renderTabRow(node, row);
  }

  function renderHeader(node, row) {
    const name = row.editing
      ? h('input', { class: 'rename', type: 'text', maxlength: '80', 'aria-label': 'Space name', value: row.name })
      : h('span', { class: 'section-label', role: 'heading', 'aria-level': '2', dir: 'auto', text: row.name || 'Pinned' });
    node.replaceChildren(name, iconButton('newfolder', 'Create folder', () => newFolder('pinned'), { props: { class: 'icon-btn small' } }));
    if (row.editing) editName(node);
  }

  function editName(node) {
    root.setTimeout(() => {
      const input = node.querySelector('.rename');
      if (!input) return;
      input.focus();
      input.select();
      if (ui.away) takeFocus();
    }, 0);
  }

  function renderDivider(node) {
    node.replaceChildren(h('span', { class: 'section-label', role: 'heading', 'aria-level': '2', text: 'Today' }), h('button', { class: 'section-action', type: 'button', text: 'Clear', 'aria-label': 'Clear Today', title: 'Clear Today', onclick: () => fire('today.clear') }));
  }

  function renderFolder(node, row) {
    const agents = row.owner && row.owner !== 'user';
    placeInTree(node, row);
    setAttr(node, 'aria-expanded', String(!row.collapsed));
    setAttr(node, 'aria-label', row.name + ', ' + (row.tabs === 1 ? '1 tab' : row.tabs + ' tabs'));
    setAttr(node, 'aria-description', agents ? 'Agent group' : null);
    setData(node, 'color', row.color || '');
    if (row.editing && node.querySelector('.rename')) return setText(node.querySelector('.count'), String(row.tabs));
    const look = JSON.stringify([row.name, agents, row.tabs, row.editing]);
    if (node.dataset.look === look) return undefined;
    node.dataset.look = look;
    const name = row.editing
      ? h('input', { class: 'rename', type: 'text', 'aria-label': 'Folder name', value: row.name })
      : h('span', { class: 'title', dir: 'auto', text: row.name });
    const children = [
      h('span', { class: 'chevron', icon: 'chevron', 'aria-hidden': 'true' }),
      h('span', { class: 'folder-icon', icon: agents ? 'agent' : 'folder', 'aria-hidden': 'true' }),
      name,
      ' ',
      h('span', { class: 'count tabular', text: String(row.tabs) }),
    ];
    fill(node, children);
    if (row.editing) editName(node);
    return undefined;
  }

  function placeInTree(node, row) {
    setAttr(node, 'role', 'treeitem');
    setAttr(node, 'aria-level', String(row.depth + 1));
    setAttr(node, 'aria-setsize', String(row.size));
    setAttr(node, 'aria-posinset', String(row.index + 1));
    setStyle(node, '--depth', String(row.depth));
  }

  function renderTabRow(node, row) {
    const title = Format.displayTitle(row);
    const live = (ui.state.tabs || {})[row.id] || {};
    const asleep = live.state === 'asleep' && !row.active;
    const working = !!(row.agent && row.activity);
    const muteTip = row.muted ? 'Unmute tab' : tooltip('Mute tab', 'mute');
    const closeTip = tooltip('Close tab', 'tab.close');
    const states = [working && 'Agent working', row.audible && !row.muted && 'Playing sound', row.muted && 'Muted', asleep && 'Sleeping'].filter(Boolean).join(', ');
    placeInTree(node, row);
    setAttr(node, 'aria-selected', String(!!row.active));
    setAttr(node, 'aria-label', title);
    setAttr(node, 'aria-description', states || null);
    setAttr(node, 'title', title);
    const look = JSON.stringify([row.favicon, builtInIcon(row.url), tabLetter(title), working, row.audible, row.muted, asleep, row.drifted, muteTip, closeTip]);
    if (node.dataset.look === look) return setText(node.childNodes[1], title);
    node.dataset.look = look;
    const known = node.childNodes[0];
    const icon = known && row.favicon && known.getAttribute('src') === row.favicon ? known : rowIcon(row, title);
    const children = [icon, h('span', { class: 'title', dir: 'auto', text: title })];
    if (working) children.push(h('span', { class: 'state', icon: 'agent', title: 'Agent working', 'aria-hidden': 'true' }));
    if (row.audible || row.muted) {
      children.push(
        h('button', {
          class: 'icon-btn small state-btn',
          type: 'button',
          tabindex: '-1',
          'data-action': 'mute',
          'aria-label': row.muted ? 'Unmute tab' : 'Mute tab',
          title: muteTip,
          icon: row.muted ? 'muted' : 'speaker',
        }),
      );
    }
    if (asleep) children.push(h('span', { class: 'state', icon: 'moon', title: 'Sleeping', 'aria-hidden': 'true' }));
    if (row.drifted) children.push(h('button', { class: 'icon-btn small', type: 'button', tabindex: '-1', 'data-action': 'reset', 'aria-label': 'Go back to pinned page', title: 'Go back to pinned page', icon: 'reset' }));
    children.push(h('button', { class: 'icon-btn small close', type: 'button', tabindex: '-1', 'data-action': 'close', 'aria-label': 'Close tab', title: closeTip, icon: 'close' }));
    fill(node, children);
  }

  function rowOf(event) {
    const node = event.target.closest('.row');
    if (!node) return null;
    return ui.rows.find((r) => r.key === node.dataset.key) || null;
  }

  function onTreeClick(event) {
    if (ui.suppressClick) {
      ui.suppressClick = false;
      return;
    }
    const row = rowOf(event);
    if (!row) return;
    const action = event.target.closest('[data-action]');
    const name = action ? action.dataset.action : '';
    if (row.kind === 'tab') {
      if (name === 'close') return fire('tab.close', { tab: row.id });
      if (name === 'mute') return fire('mute', { tab: row.id, muted: !row.muted });
      if (name === 'reset') return fire('tab.reset', { tab: row.id });
      if (event.metaKey || event.ctrlKey) return splitWith(row.id);
      if (ui.layout && ui.layout.mode === 'overlay') ui.revealed = false;
      return fire('tab.show', { tab: row.id });
    }
    if (row.kind === 'folder' && !event.target.closest('input')) return fire('folder.collapse', { folder: row.id, collapsed: !row.collapsed });
  }

  function splitWith(tab) {
    const current = activeId();
    if (!current || current === tab) return;
    const split = splitOf(current);
    if (split) fire('split.add', { split: split.id, tab });
    else fire('split.create', { tabs: [current, tab] });
  }

  function newFolder(section) {
    reveal();
    run('folder.create', { name: 'New folder', section })
      .then((value) => {
        if (value && value.folder) {
          ui.editing = value.folder;
          schedule();
        }
      })
      .catch(() => {});
  }

  function startRename(id) {
    ui.editing = id;
    renderTree();
  }

  function commitRename(input) {
    const id = ui.editing;
    if (!id) return;
    ui.editing = null;
    const name = input.value.trim();
    const named = ui.state.spaces.find((s) => s.id === id);
    if (named && !refusesName(id, name) && name && name !== named.name) {
      named.name = name;
      fire('space.set', { space: id, name });
    }
    const folder = ((ui.state && ui.state.spaces) || []).map((s) => Tree.findNode(s.pinned, id) || Tree.findNode(s.today, id)).find(Boolean);
    if (name && folder && name !== folder.name) {
      folder.name = name;
      fire('folder.rename', { folder: id, name });
    }
    renderTree();
    renderSpaces();
  }

  function refusesName(id, name) {
    const other = ui.state.spaces.find((s) => s.id !== id && s.name.toLowerCase() === name.toLowerCase());
    if (other) toast('There is already a Space named ' + other.name, true);
    return !!other;
  }

  function endSpaceName(input, keep) {
    if (keep && refusesName(ui.editing, input.value.trim())) return input.select();
    const created = ui.created === ui.editing;
    ui.created = null;
    if (keep) commitRename(input);
    ui.editing = null;
    renderTree();
    if (created) openPalette('', 'new_tab', null);
    else focusPage();
  }

  function foldersOf(nodes, skip) {
    return (nodes || []).filter((node) => node.type === 'folder').flatMap((node) => (node.id === skip || node.owner ? [] : [node]).concat(foldersOf(node.children, skip)));
  }

  function tabMenu(row) {
    const others = ((ui.state && ui.state.spaces) || []).filter((s) => s.id !== ui.state.active_space);
    const live = (ui.state.tabs || {})[row.id] || {};
    const pinned = row.section === 'pinned';
    const items = [
      { label: pinned ? 'Unpin tab' : 'Pin tab', icon: 'pin', shortcut: shortcutFor('tab.pin'), run: () => fire(pinned ? 'tab.unpin' : 'tab.pin', { tab: row.id }) },
      { label: 'Duplicate tab', icon: 'duplicate', shortcut: shortcutFor('tab.duplicate'), run: () => fire('tab.duplicate', { tab: row.id }) },
      { label: 'Add to favorites', icon: 'star', run: () => fire('favorite.add', { tab: row.id }) },
      { label: 'Open in split view', icon: 'split', run: () => splitWith(row.id), disabled: row.id === activeId() },
      { label: 'Open in peek', icon: 'expand', run: () => fire('peek', { tab: row.id }) },
      null,
      { label: 'Copy link', icon: 'link', shortcut: shortcutFor('tab.copy.url'), run: () => fire('tab.copy.url', { tab: row.id }) },
      { label: 'Copy link as Markdown', icon: 'link', shortcut: shortcutFor('tab.copy.markdown'), run: () => fire('tab.copy.markdown', { tab: row.id }) },
      { label: row.muted ? 'Unmute tab' : 'Mute tab', icon: row.muted ? 'speaker' : 'muted', shortcut: shortcutFor('mute'), run: () => fire('mute', { tab: row.id, muted: !row.muted }) },
      { label: live.keep_awake ? 'Let tab sleep' : 'Keep tab awake', icon: 'moon', run: () => fire('tab.keep.awake', { tab: row.id, state: live.keep_awake ? 'off' : 'on' }) },
      { label: 'Sleep tab', icon: 'moon', run: () => fire('tab.sleep', { tab: row.id }), disabled: live.state === 'asleep' },
    ];
    if (live.owner) {
      const takeover = Agents.takeoverItem(ui.state, row.id, live.owner);
      items.push(null, { label: takeover.label, icon: takeover.icon, run: () => fire(takeover.command, takeover.args) });
    }
    if (pinned) items.push({ label: 'Go back to pinned page', icon: 'reset', shortcut: shortcutFor('tab.reset'), run: () => fire('tab.reset', { tab: row.id }) });
    items.push(null);
    items.push({ label: 'Move up', icon: 'up', shortcut: isMac() ? 'Opt+Up' : 'Alt+Up', disabled: !Tree.stepTarget(ui.rows, row.key, false), run: () => moveBy(row, false) });
    items.push({ label: 'Move down', icon: 'down', shortcut: isMac() ? 'Opt+Down' : 'Alt+Down', disabled: !Tree.stepTarget(ui.rows, row.key, true), run: () => moveBy(row, true) });
    for (const folder of foldersOf(space().pinned, row.parent).concat(foldersOf(space().today, row.parent)).slice(0, FOLDERS_IN_MENU)) {
      items.push({ label: 'Move to ' + (folder.name || 'Folder'), icon: 'folder', run: () => fire('tab.move', { tab: row.id, folder: folder.id }) });
    }
    if (others.length) {
      for (const s of others) items.push({ label: 'Move to ' + s.name, icon: 'move', run: () => fire('tab.move', { tab: row.id, space: s.id }) });
    }
    items.push(null);
    items.push({ label: 'Archive tab', icon: 'archive', run: () => fire('tab.archive', { tab: row.id }) });
    items.push({ label: 'Close tab', icon: 'close', danger: true, shortcut: shortcutFor('tab.close'), run: () => fire('tab.close', { tab: row.id }) });
    return items;
  }

  function folderMenu(row) {
    const group = /^g/.test(row.id);
    const items = [
      { label: 'Rename folder\u2026', icon: 'edit', run: () => startRename(row.id) },
      { label: row.collapsed ? 'Expand folder' : 'Collapse folder', icon: 'chevron', run: () => fire('folder.collapse', { folder: row.id, collapsed: !row.collapsed }) },
      null,
    ];
    for (const color of FOLDER_COLORS) {
      items.push({ label: color[0].toUpperCase() + color.slice(1), swatch: color, radio: true, checked: row.color === color, run: () => fire('folder.color', { folder: row.id, color }) });
    }
    items.push(null);
    if (group) items.push({ label: 'Close group', icon: 'close', danger: true, run: () => fire('group.close', { group: row.id, archive: true }) });
    else items.push({ label: 'Delete folder', icon: 'trash', danger: true, run: () => fire('folder.delete', { folder: row.id, keepTabs: true }) });
    return items;
  }

  function onTreeContext(event) {
    const row = rowOf(event);
    if (!row) return;
    event.preventDefault();
    if (ui.drag && ui.drag.moved) return;
    if (ui.drag && ui.drag.finger) {
      cancelDrag();
      ui.suppressClick = true;
    }
    if (row.kind === 'tab') openMenu(event.clientX, event.clientY, tabMenu(row), null, Format.displayTitle(row));
    else if (row.kind === 'folder') openMenu(event.clientX, event.clientY, folderMenu(row), null, row.name);
    else if (row.kind === 'header') openMenu(event.clientX, event.clientY, [{ label: 'Create folder', icon: 'newfolder', run: () => newFolder('pinned') }].concat(null, spaceMenu(space())));
    else openMenu(event.clientX, event.clientY, [{ label: 'Clear Today', icon: 'archive', run: () => fire('today.clear') }, { label: 'Sleep other tabs', icon: 'moon', run: () => fire('tabs.sleep.others') }]);
  }

  function openMenu(x, y, items, opener, label) {
    closeMenu();
    const nodes = [];
    for (const item of items) {
      if (!item) {
        if (nodes.length && nodes[nodes.length - 1].className !== 'menu-sep') nodes.push(h('div', { class: 'menu-sep', role: 'separator' }));
        continue;
      }
      const lead = item.swatch ? h('span', { class: 'swatch', 'data-color': item.swatch, 'aria-hidden': 'true' }) : item.icon ? Icons.icon(doc, item.icon) : h('span', { class: 'menu-gap', 'aria-hidden': 'true', text: item.glyph || '' });
      const node = h(
        'button',
        {
          class: 'menu-item' + (item.danger ? ' danger' : ''),
          type: 'button',
          role: item.radio ? 'menuitemradio' : item.checked != null ? 'menuitemcheckbox' : 'menuitem',
          'aria-checked': item.checked != null ? String(!!item.checked) : null,
          'aria-disabled': item.disabled ? 'true' : null,
          'aria-keyshortcuts': keyNames(item.shortcut),
          tabindex: '-1',
        },
        [lead, h('span', { class: 'menu-label', dir: 'auto', text: item.label }), item.checked ? Icons.icon(doc, 'check') : null, item.shortcut ? h('kbd', { 'aria-hidden': 'true', text: chord(item.shortcut) }) : null],
      );
      node.addEventListener('click', () => {
        if (item.disabled) return;
        const opener = closeMenu();
        item.run();
        if (!origin() && !ui.away && !ui.editing) giveBack(opener);
      });
      nodes.push(node);
    }
    if (nodes.length && nodes[nodes.length - 1].className === 'menu-sep') nodes.pop();
    fill(el.menu, nodes);
    el.menu.setAttribute('aria-label', label || 'Actions');
    el.menu.style.left = '0';
    el.menu.style.top = '0';
    el.menu.hidden = false;
    const width = el.menu.offsetWidth;
    const left = Math.max(4, Math.min(x, ui.viewport.width - width - 4));
    const top = Math.max(4, Math.min(y, ui.viewport.height - el.menu.offsetHeight - 4));
    el.menu.style.left = left + 'px';
    el.menu.style.top = top + 'px';
    const sidebarRight = ui.layout && ui.layout.mode !== 'hidden' && ui.layout.side === 'left' ? ui.layout.sidebarWidth : 0;
    const spills = left + width > sidebarRight || (ui.layout && ui.layout.side === 'right');
    ui.menu = { overlay: spills, opener: opener || origin() };
    setAttr(el.shields, 'aria-expanded', String(opener === el.shields));
    const first = el.menu.querySelector('.menu-item:not([aria-disabled])');
    if (first) first.focus();
    relayout();
  }

  function closeMenu() {
    if (!ui.menu) return null;
    const opener = ui.menu.opener;
    ui.menu = null;
    setAttr(el.shields, 'aria-expanded', 'false');
    el.menu.hidden = true;
    el.menu.replaceChildren();
    relayout();
    if (canFocus(opener)) opener.focus();
    return opener;
  }

  function menuKey(event) {
    if (event.key === 'Escape' || event.key === 'Tab') {
      event.preventDefault();
      return giveBack(closeMenu());
    }
    const items = Array.from(el.menu.querySelectorAll('.menu-item:not([aria-disabled])'));
    const next = items[Layout.menuStep(items.map((item) => item.querySelector('.menu-label').textContent), items.indexOf(doc.activeElement), event.key)];
    if (!next || event.metaKey || event.ctrlKey || event.altKey) return;
    event.preventDefault();
    next.focus();
  }

  function contextKey(event) {
    if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
    const node = doc.activeElement && doc.activeElement.closest('.row, .favorite, .space-btn, .toast');
    if (!node || doc.activeElement.closest('input')) return;
    event.preventDefault();
    const rect = node.getBoundingClientRect();
    node.dispatchEvent(new root.MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: rect.left + rect.height, clientY: rect.bottom }));
  }

  function beginPointer(event) {
    ui.suppressClick = false;
    if (event.button !== 0 || event.target.closest('button, input')) return;
    const row = rowOf(event);
    if (!row || row.kind !== 'tab') return;
    const finger = event.pointerType === 'touch' || event.pointerType === 'pen';
    const drag = { row, x: event.clientX, y: event.clientY, moved: false, target: null, finger, held: !finger };
    if (finger) drag.timer = root.setTimeout(() => (drag.held = true), DRAG_HOLD);
    ui.drag = drag;
  }

  function movePointer(event) {
    const drag = ui.drag;
    if (drag && !event.buttons) cancelDrag();
    if (!ui.drag) return;
    if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < DRAG_SLOP) return;
    if (!drag.held) return cancelDrag();
    if (!drag.moved) {
      drag.moved = true;
      el.app.classList.add('dragging');
      const node = nodeOf(drag.row.key);
      if (node) node.classList.add('drag-source');
    }
    drag.x = event.clientX;
    drag.y = event.clientY;
    if (!drag.frame) drag.frame = root.requestAnimationFrame(() => aimDrag(drag));
  }

  function holdScroll(event) {
    if (ui.drag && ui.drag.held) event.preventDefault();
  }

  function aimDrag(drag) {
    drag.frame = 0;
    drag.target = dropAt(drag, drag.x, drag.y);
    showDropHint(drag.target);
  }

  function dropAt(drag, x, y) {
    const hit = doc.elementFromPoint(x, y);
    if (!hit) return null;
    const spaceButton = hit.closest('.space-btn');
    if (spaceButton) return { kind: 'space', space: spaceButton.dataset.id, node: spaceButton };
    if (hit.closest('.favorites')) return { kind: 'favorite', node: el.favorites };
    const node = hit.closest('.row');
    if (!node && hit.closest('.tree-wrap')) {
      return { kind: 'tree', target: Tree.dropTarget(ui.rows, drag.row, ui.rows.length, 0) };
    }
    if (!node) return null;
    const index = ui.rows.findIndex((r) => r.key === node.dataset.key);
    const rect = node.getBoundingClientRect();
    const target = Tree.dropTarget(ui.rows, drag.row, index, (y - rect.top) / Math.max(1, rect.height));
    return target ? { kind: 'tree', target } : null;
  }

  function showDropHint(found) {
    const hint = found && found.target && found.target.hint;
    const node = hint ? ui.rows[hint.row] && nodeOf(ui.rows[hint.row].key) : found && found.node;
    const name = hint ? 'drop-' + hint.edge : 'drop-inside';
    const shown = ui.hint;
    if (shown && shown.node === node && shown.name === name) return;
    if (shown) shown.node.classList.remove(shown.name);
    ui.hint = node ? { node, name } : null;
    if (node) node.classList.add(name);
  }

  function cancelDrag() {
    const drag = ui.drag;
    if (!drag) return;
    ui.drag = null;
    root.clearTimeout(drag.timer);
    if (drag.frame) root.cancelAnimationFrame(drag.frame);
    ui.suppressClick = drag.moved;
    el.app.classList.remove('dragging');
    showDropHint(null);
    el.tree.querySelectorAll('.drag-source').forEach((n) => n.classList.remove('drag-source'));
    schedule();
  }

  function endPointer() {
    const drag = ui.drag;
    if (drag && drag.frame) {
      root.cancelAnimationFrame(drag.frame);
      aimDrag(drag);
    }
    cancelDrag();
    const found = drag && drag.moved && Tree.findTab(ui.state, drag.row.id) && drag.target;
    if (found && found.kind === 'space') fire('tab.move', { tab: drag.row.id, space: found.space });
    else if (found && found.kind === 'favorite') fire('favorite.add', { tab: drag.row.id });
    else if (found && found.kind === 'tree' && found.target) moveTo(drag.row, found.target);
  }

  function renderAgents() {
    const list = Agents.visible(ui.state) ? Agents.summaries(ui.state) : [];
    const caption = (agent) => (agent.working ? 'Working, ' + agent.caption : agent.caption);
    const key = JSON.stringify(list.map((agent) => [agent.id, agent.name, agent.paused, agent.tabs, agent.current]));
    if (el.agents.dataset.key !== key) {
      el.agents.dataset.key = key;
      el.agents.hidden = !list.length;
      refill(el.agents, list.length ? [agentsHead()].concat(list.map(agentRow)) : []);
    }
    el.agents.querySelectorAll('.caption').forEach((node, at) => {
      setText(node, caption(list[at]));
      setAttr(node, 'title', caption(list[at]));
    });
  }

  function agentsHead() {
    return h('div', { class: 'section-row' }, [
      h('span', { class: 'section-label', role: 'heading', 'aria-level': '2', text: 'Agents' }),
      h('button', { class: 'section-action danger', type: 'button', text: 'Stop all', 'aria-label': 'Stop all agents', 'data-id': 'all', onclick: () => fire('agents.stop', { all: true }) }),
    ]);
  }

  function agentRow(agent) {
    const button = (icon, label, action, run) => iconButton(icon, label + ' ' + agent.name, run, { props: { class: 'icon-btn small', 'data-id': agent.id + ':' + action } });
    return h('div', { class: 'agent-row' }, [
      h('span', { class: 'agent-icon', icon: 'agent', 'aria-hidden': 'true' }),
      h('span', { class: 'agent-text' }, [h('span', { class: 'title', dir: 'auto', text: agent.name }), h('span', { class: 'caption tabular', dir: 'auto' })]),
      agent.tabs.length ? button('expand', 'Peek at tab of', 'peek', () => fire('peek', { tab: agent.current || agent.tabs[agent.tabs.length - 1] })) : null,
      agent.paused ? button('play', 'Resume', 'pause', () => fire('agents.resume', { id: agent.id })) : button('pause', 'Pause', 'pause', () => fire('agents.pause', { id: agent.id })),
      button('stop', 'Stop', 'stop', () => fire('agents.stop', { id: agent.id })),
    ]);
  }

  const letters = root.Intl && root.Intl.Segmenter ? new root.Intl.Segmenter(undefined, { granularity: 'grapheme' }) : null;

  function firstLetters(text, count) {
    const all = letters ? Array.from(letters.segment(text), (part) => part.segment) : Array.from(text);
    return all.slice(0, count).join('');
  }

  function spaceGlyph(s) {
    const icon = firstLetters(s.icon || '', 2);
    if (icon) return /^[ -~]+$/.test(icon) ? icon : firstLetters(icon, 1);
    const words = String(s.name || '').trim().split(/\s+/).slice(0, 2);
    return words.map((word) => firstLetters(word, 1)).join('').toUpperCase() || '?';
  }

  function crowdSpaces(width) {
    const row = el.spaces.childElementCount * ui.size.spaceStep;
    const more = String(row > width - ui.size.rowTaken);
    const shown = [more, el.spaces.dataset.key].join();
    setData(el.foot, 'crowded', String(row > width - ui.size.footTaken));
    if (el.spaces.dataset.shown === shown) return;
    el.spaces.dataset.shown = shown;
    setData(el.foot, 'more', more);
    setHidden(el.allSpaces, more !== 'true');
    const at = Array.from(el.spaces.children).findIndex((button) => button.hasAttribute('aria-current')) * ui.size.spaceStep;
    const room = el.spaces.clientWidth - ui.size.spaceStep;
    if (at < el.spaces.scrollLeft || at > el.spaces.scrollLeft + room) el.spaces.scrollLeft = at - room / 2;
  }

  function scrollSpaces(event) {
    if (el.foot.dataset.more !== 'true') return;
    event.stopPropagation();
    if (Math.abs(event.deltaX) >= Math.abs(event.deltaY)) return;
    event.preventDefault();
    el.spaces.scrollLeft += event.deltaY;
  }

  function followSpaceKey() {
    const at = Array.from(el.spaces.children).indexOf(doc.activeElement) * ui.size.spaceStep;
    const last = el.spaces.clientWidth - 2 * ui.size.spaceStep;
    if (at >= 0) el.spaces.scrollLeft = Math.min(Math.max(el.spaces.scrollLeft, at - last), at - ui.size.spaceStep);
  }

  function listSpaces() {
    const at = el.allSpaces.getBoundingClientRect();
    const items = ui.state.spaces.map((s) => ({ label: s.name, glyph: spaceGlyph(s), radio: true, checked: s.id === ui.state.active_space, run: () => fire('space.switch', { space: s.id }) }));
    openMenu(at.left, at.top, items, el.allSpaces, 'Spaces');
    const current = el.menu.querySelector('[aria-checked="true"]');
    if (current) current.focus();
  }

  function renderSpaces() {
    const list = (ui.state && ui.state.spaces) || [];
    const key = JSON.stringify(list.map((s) => [s.id, s.name, s.icon, s.theme, s.id === ui.state.active_space]));
    if (el.spaces.dataset.key === key) return;
    el.spaces.dataset.key = key;
    refill(el.spaces, list.map((s) => {
        const current = s.id === ui.state.active_space;
        const button = h('button', { class: 'space-btn', type: 'button', 'data-id': s.id, 'aria-label': s.name, title: s.name, 'aria-current': current ? 'true' : null, tabindex: current ? '0' : '-1' }, [
          h('span', { class: 'space-glyph', 'aria-hidden': 'true', text: spaceGlyph(s) }),
        ]);
        button.style.setProperty('--space-color', Theme.themeVars(s.theme)['--space-color']);
        button.addEventListener('click', () => fire('space.switch', { space: s.id }));
        button.addEventListener('contextmenu', (event) => {
          event.preventDefault();
          if (ui.drag) return;
          openMenu(event.clientX, event.clientY, spaceMenu(s), button, s.name);
        });
        return button;
      }),
    );
  }

  function toggleDownloads(force, quiet) {
    const open = force == null ? !ui.downloadsOpen : !!force;
    if (open && (ui.kind === 'quick' || (quiet && (ui.downloadsOpen || peekHolds() || isBusy())))) return undefined;
    if (open) {
      closeOverlays();
      if (peekHolds()) return afterPeek(() => toggleDownloads(true));
    }
    if (open === ui.downloadsOpen) return open ? focusDownloads(origin()) : undefined;
    if (open) {
      ui.downloadsUncover = !!ui.layout && ui.layout.mode === 'hidden';
      reveal();
    } else if (ui.downloadsUncover && !quiet) uncover();
    const held = el.downloads.contains(doc.activeElement);
    const from = origin();
    ui.downloadsOpen = open;
    el.downloads.hidden = !open;
    el.downloadsButton.setAttribute('aria-expanded', String(open));
    renderDownloads(true);
    if (open && !quiet) focusDownloads(from);
    else if (!open && held && quiet) doc.activeElement.blur();
    else if (!open && held) giveBack(ui.downloadsOpener);
    return undefined;
  }

  function uncoverFocus(event) {
    if (!ui.downloadsOpen || el.downloads.contains(event.target)) return;
    const cover = el.downloads.getBoundingClientRect();
    const node = event.target.getBoundingClientRect();
    if (node.bottom > cover.top && node.top < cover.bottom) toggleDownloads(false, true);
  }

  function focusDownloads(opener) {
    if (!el.downloads.contains(opener)) ui.downloadsOpener = opener;
    (el.downloads.querySelector('.download button') || el.downloads.querySelector('button')).focus();
    takeFocus();
  }

  function renderUpdate() {
    const pill = ui.state && ui.state.update && ui.state.update.pill;
    setHidden(el.update, !pill);
    if (!pill) return;
    const key = [pill.label, pill.tone, pill.command].join('|');
    if (el.update.dataset.key === key) return;
    el.update.dataset.key = key;
    el.update.dataset.tone = pill.tone || 'neutral';
    el.update.dataset.command = pill.command || '';
    el.update.replaceChildren(h('span', { class: 'update-dot', 'aria-hidden': 'true' }), h('span', { class: 'update-label', text: pill.label }));
  }

  function renderDownloads(forced) {
    const list = (ui.state && ui.state.downloads) || [];
    const active = list.filter((d) => d.state === 'in_progress').length;
    setData(el.downloadsButton, 'active', active ? 'true' : 'false');
    setAttr(el.downloadsButton, 'aria-label', active ? 'Show downloads, ' + active + ' in progress' : 'Show downloads');
    if (!ui.downloadsOpen) return;
    const shown = list.slice(0, 20);
    const key = JSON.stringify(shown.map((d) => [d.download, d.name, d.state]));
    if (forced || el.downloads.dataset.key !== key) {
      el.downloads.dataset.key = key;
      el.downloads.dataset.state = list.length ? 'content' : 'empty';
      refill(el.downloads, [downloadsHead(list.length), list.length ? h('div', { class: 'download-list', role: 'list' }, shown.map(downloadRow)) : downloadsEmpty()]);
    }
    const now = Date.now();
    el.downloads.querySelectorAll('.download').forEach((node, at) => updateDownload(node, shown[at], now));
  }

  function downloadsHead(clears) {
    return h('div', { class: 'popover-head' }, [
      h('span', { class: 'section-label', role: 'heading', 'aria-level': '2', text: 'Downloads' }),
      clears ? h('button', { class: 'section-action', type: 'button', text: 'Clear list', 'data-id': 'clear', onclick: () => fire('downloads.clear') }) : null,
    ]);
  }

  function downloadsEmpty() {
    return h('div', { class: 'empty' }, [
      h('b', { text: 'No downloads yet' }),
      h('span', { text: 'Files you download show up here.' }),
      h('button', { class: 'btn small', type: 'button', text: 'Show history', onclick: () => go('library.show') }),
    ]);
  }

  function downloadRow(d) {
    const button = (icon, label, action, command) => iconButton(icon, label, () => fire(command, { download: d.download }), { props: { class: 'icon-btn small', 'data-id': d.download + ':' + action } });
    const actions = [];
    const done = d.state === 'done';
    const opens = { type: 'button', 'aria-label': 'Open ' + d.name + ', ' + Format.downloadCaption(d, Date.now()), 'data-id': d.download + ':open', onclick: () => fire('download.open', { download: d.download }) };
    if (done) actions.push(button('folderopen', 'Show ' + d.name + ' in folder', 'reveal', 'download.reveal'));
    if (d.state === 'failed') actions.push(button('reload', 'Retry ' + d.name, 'retry', 'download.retry'));
    return h('div', { class: 'download', role: 'listitem', 'data-state': d.state }, [
      h('span', { class: 'download-icon', icon: d.state === 'failed' ? 'warning' : 'file', 'aria-hidden': 'true' }),
      h(done ? 'button' : 'span', Object.assign({ class: 'download-text' }, done ? opens : {}), [
        h('span', { class: 'title', title: done ? 'Open ' + d.name : d.name, dir: 'auto', text: Format.middle(d.name, 34) }),
        d.state === 'in_progress' ? h('progress', { max: '1', 'aria-label': 'Downloading ' + d.name }) : null,
        h('span', { class: 'caption tabular' }),
      ]),
      h('span', { class: 'download-actions' }, actions),
    ]);
  }

  function updateDownload(node, d, now) {
    const progress = node.querySelector('progress');
    const fraction = Format.fraction(d.received, d.total);
    if (progress) setAttr(progress, 'value', fraction == null ? null : String(fraction));
    const caption = (d.state === 'failed' ? 'Failed: ' : '') + Format.downloadCaption(d, now);
    setText(node.querySelector('.caption'), caption);
    setAttr(node.querySelector('.caption'), 'title', caption);
  }

  function renderFind() {
    const tab = activeId();
    if (ui.find.open && ui.find.tab !== tab) closeFind(!Tree.findTab(ui.state, ui.find.tab));
    const search = ui.find.tab && ui.state && ui.state.find ? ui.state.find[ui.find.tab] : null;
    setHidden(el.findBar, !ui.find.open);
    if (!ui.find.open) return;
    if (!search || !el.findField.value) {
      setText(el.findCount, '');
      setData(el.findCount, 'none', 'false');
      ui.find.told = '';
      return;
    }
    const waiting = search.total + (search.total === 1 ? ' match' : ' matches');
    setText(el.findCount, search.current ? search.current + ' of ' + search.total : search.total ? waiting : 'No matches');
    setData(el.findCount, 'none', String(!search.total));
    tellFind();
  }

  function tellFind() {
    const found = el.findField.value + ' ' + el.findCount.textContent;
    if (ui.find.told === found) return;
    ui.find.told = found;
    root.clearTimeout(ui.find.teller);
    ui.find.teller = root.setTimeout(() => say(el.findCount.textContent), COUNT_DELAY);
  }

  function openFind(tab, opener) {
    const id = tab || activeId();
    if (!id) return undefined;
    closeOverlays();
    if (peekHolds()) return afterPeek(() => openFind(tab, opener));
    const from = opener === undefined ? origin() : opener;
    if (!el.findBar.contains(from)) ui.find.opener = from;
    ui.find.open = true;
    ui.find.tab = id;
    const search = ui.state && ui.state.find ? ui.state.find[id] : null;
    if (search && !el.findField.value) el.findField.value = search.text;
    renderFind();
    relayout();
    el.findField.focus();
    el.findField.select();
    takeFocus();
    return undefined;
  }

  function closeFind(silent) {
    if (!ui.find.open) return;
    const tab = ui.find.tab;
    ui.find.open = false;
    ui.find.tab = null;
    root.clearTimeout(ui.find.timer);
    root.clearTimeout(ui.find.teller);
    ui.find.told = '';
    const held = el.findBar.contains(doc.activeElement);
    el.findBar.hidden = true;
    if (tab && !silent) fire('find.close', { tab });
    relayout();
    if (held && ui.away) el.findField.blur();
    else if (held) giveBack(ui.find.opener);
    ui.find.opener = null;
  }

  function findQuery() {
    root.clearTimeout(ui.find.timer);
    ui.find.timer = root.setTimeout(() => {
      const text = el.findField.value;
      if (!ui.find.tab) return;
      if (!text) return fire('find.close', { tab: ui.find.tab });
      fire('find.in.page', { tab: ui.find.tab, text, snippets: 0 });
    }, FIND_DEBOUNCE);
  }

  function findStep(backwards) {
    if (!ui.find.tab || !el.findField.value) return;
    fire(backwards ? 'find.previous' : 'find.next', { tab: ui.find.tab });
  }

  function renderAgentBar() {
    const tab = activeId();
    const driver = Agents.visible(ui.state) ? Agents.driver(ui.state, tab) : null;
    const key = driver ? driver.id + ':' + tab + ':' + driver.paused : '';
    if (el.agentBar.dataset.key === key) return;
    el.agentBar.dataset.key = key;
    el.agentBar.hidden = !driver;
    if (!driver) return el.agentBar.replaceChildren();
    say((driver.paused ? 'You have control of this tab, paused: ' : 'Agent is using this tab: ') + driver.name);
    refill(el.agentBar, [
      h('span', { class: 'agent-icon', icon: 'agent', 'aria-hidden': 'true' }),
      h('span', { class: 'agent-bar-text', text: 'Agent is using this tab' }),
      h('span', { class: 'agent-bar-name', dir: 'auto', text: driver.name }),
      h('button', { class: 'btn small', type: 'button', text: 'View steps', 'data-id': 'steps', onclick: () => go('audit.show', {}) }),
      driver.paused
        ? h('button', { class: 'btn small', type: 'button', text: 'Resume', 'data-id': 'control', onclick: () => fire('agents.resume', { id: driver.id }) })
        : h('button', { class: 'btn small', type: 'button', text: 'Take over', 'data-id': 'control', onclick: () => fire('agents.take.over', { tab }) }),
      h('button', { class: 'btn small danger', type: 'button', text: 'Stop', 'data-id': 'stop', onclick: () => fire('agents.stop', { id: driver.id }) }),
    ]);
  }

  function peekInfo() {
    const w = windowInfo();
    if (!w.peek) return null;
    const tab = Tree.findTab(ui.state, w.peek) || { id: w.peek, url: '', title: '' };
    return { tab, mode: w.peek_mode === 'pip' ? 'pip' : 'panel' };
  }

  function renderPeek() {
    const info = peekInfo();
    const key = info ? JSON.stringify([info.tab.id, info.tab.url, info.mode]) : '';
    const wasOpen = !el.peek.hidden;
    const wasPanel = wasOpen && el.peek.dataset.mode === 'panel';
    const from = origin();
    const panel = !!info && info.mode === 'panel';
    const held = el.peek.contains(from);
    if (el.peek.dataset.key !== key) {
      el.peek.dataset.key = key;
      el.peek.hidden = !info;
      if (info) {
        el.peek.dataset.mode = info.mode;
        const host = Format.hostOf(info.tab.url) || Format.displayTitle(info.tab);
        const button = (icon, label, id, run, command) => iconButton(icon, label, run, { command, props: { class: 'icon-btn small', 'data-id': id } });
        el.peek.setAttribute('aria-label', 'Peek, ' + host);
        refill(el.peek, [
          h('div', { class: 'peek-head' }, [
            h('span', { class: 'peek-host', dir: 'auto', text: host }),
            button('expand', 'Open in new tab', 'expand', () => fire('peek.expand'), 'peek.expand'),
            panel ? button('split', 'Open in split view', 'split', () => peekToSplit()) : null,
            button('close', 'Close peek', 'close', () => fire('peek.close'), 'peek.close'),
          ]),
        ]);
      }
    }
    holdBackground();
    if (info) ui.peekTab = info.tab.id;
    if (info && !wasOpen) {
      ui.peekOpener = from;
    } else if (!info && wasOpen) {
      const opener = (wasPanel || !ui.away) && ui.peekTab !== activeId() ? ui.peekOpener : null;
      if (!isModal() && !ui.menu && (held || !origin())) giveBack(opener);
      ui.peekOpener = null;
      const next = ui.afterPeek;
      ui.afterPeek = null;
      if (next) next();
    }
    if (panel && !isModal() && !ui.menu && !el.floating.contains(doc.activeElement) && (!wasPanel || doc.activeElement.closest('[inert]'))) {
      el.peek.focus();
      if (!wasPanel) takeFocus();
    }
    setHidden(el.backdrop, !(panel || isModal() || (ui.layout && ui.layout.mode === 'overlay')));
  }

  function holdBackground() {
    const info = peekInfo();
    const held = info && info.mode === 'panel' ? '' : null;
    setAttr(el.sidebar, 'inert', held);
    setAttr(el.lane, 'inert', held);
  }

  function peekToSplit() {
    const current = activeId();
    run('peek.expand', {})
      .then((value) => {
        const tab = value && value.tab;
        if (current && tab && current !== tab) fire('split.create', { tabs: [current, tab] });
      })
      .catch(() => {});
  }

  function renderQuick() {
    if (ui.kind !== 'quick') return;
    const tab = activeTab();
    setText(el.quickHost, tab ? Format.hostOf(tab.url) || Format.displayTitle(tab) : '');
  }

  function openPalette(query, mode, opener) {
    closeMenu();
    const from = opener === undefined ? hideClear() || origin() : opener;
    const wanted = mode || 'new_tab';
    ui.palette.mode = wanted === 'new_tab' && waits(activeTab()) ? 'current' : wanted;
    ui.palette.opener = ui.palette.open ? ui.palette.opener : from;
    ui.palette.open = true;
    ui.palette.history = [];
    ui.palette.shown = '';
    el.palette.hidden = false;
    el.palette.dataset.mode = ui.palette.mode;
    let value = Format.addressOf(query || '');
    if (!value && ui.palette.mode === 'current') value = addressOf(activeTab());
    el.paletteField.value = value;
    el.paletteField.placeholder = ui.palette.mode === 'move' ? 'Move tab to a Space' : 'Search or enter address';
    queryPalette();
    relayout();
    el.paletteField.focus();
    el.paletteField.select();
    takeFocus();
  }

  function closePalette() {
    if (ui.palette.open) giveBack(hidePalette());
  }

  function hidePalette() {
    const opener = ui.palette.opener;
    ui.palette.open = false;
    el.palette.hidden = true;
    root.clearTimeout(ui.palette.timer);
    root.clearTimeout(ui.palette.counter);
    relayout();
    renderPeek();
    ui.palette.opener = null;
    return opener;
  }

  function openClear(whole) {
    if (ui.clear) return;
    closeMenu();
    const opener = ui.palette.open ? hidePalette() : origin();
    const here = space();
    ui.clear = { whole, opener, busy: false, choice: Privacy.firstChoice(here ? here.id : Privacy.EVERY_SPACE) };
    buildClear();
    el.clear.hidden = false;
    relayout();
    el.clear.querySelector('select').focus();
    if (ui.away) takeFocus();
  }

  function closeClear() {
    if (ui.clear) giveBack(hideClear());
  }

  function hideClear() {
    if (!ui.clear) return null;
    const opener = ui.clear.opener;
    ui.clear = null;
    el.clear.hidden = true;
    el.clear.replaceChildren();
    relayout();
    renderPeek();
    return opener;
  }

  function clearSelect(label, options, value, choose) {
    const select = h('select', {}, options.map((option) => h('option', { value: option.value, dir: 'auto', text: option.label })));
    select.value = value;
    select.addEventListener('change', () => {
      choose(select.value);
      renderClear();
    });
    return h('label', { class: 'dialog-field' }, [h('span', { text: label }), select]);
  }

  function clearCheck(kind) {
    const choice = ui.clear.choice;
    const input = h('input', { type: 'checkbox' });
    input.checked = choice.kinds.includes(kind.id);
    input.addEventListener('change', () => {
      choice.kinds = choice.kinds.filter((id) => id !== kind.id).concat(input.checked ? kind.id : []);
      renderClear();
    });
    return h('label', { class: 'check' }, [input, h('span', { class: 'check-box', icon: 'check', 'aria-hidden': 'true' }), h('span', { class: 'check-label', text: kind.label })]);
  }

  function buildClear() {
    const choice = ui.clear.choice;
    const spaces = ui.state.spaces.map((s) => ({ value: s.id, label: s.name }));
    const places = spaces.length > 1 ? spaces.concat({ value: Privacy.EVERY_SPACE, label: 'All Spaces' }) : spaces;
    el.clearNote = h('p', { class: 'dialog-note', 'aria-live': 'polite' });
    el.clearError = h('p', { class: 'dialog-error', role: 'alert' });
    el.clearText = h('p', { id: 'clear-text', class: 'dialog-text', 'aria-live': 'polite' });
    el.clearButton = h('button', { class: 'btn danger', type: 'button', onclick: clearData });
    fill(el.clear, [
      h('div', { class: 'dialog-body' }, [
        h('h2', { id: 'clear-title', text: 'Clear browsing data' }),
        clearSelect('Time', Privacy.SPANS, choice.since, (value) => (choice.since = value)),
        clearSelect('Space', places, choice.space, (value) => (choice.space = value)),
        h('div', { class: 'checks', role: 'group', 'aria-label': 'What to clear' }, Privacy.KINDS.map(clearCheck)),
        el.clearText,
      ]),
      el.clearNote,
      el.clearError,
      h('div', { class: 'dialog-actions' }, [h('button', { class: 'btn', type: 'button', text: 'Cancel', onclick: closeClear }), el.clearButton]),
    ]);
    renderClear();
  }

  function renderClear() {
    const { choice, whole, busy } = ui.clear;
    setText(el.clearText, Privacy.consequence(choice, whole));
    setText(el.clearNote, Privacy.warning(choice, whole));
    setText(el.clearButton, busy ? 'Clearing\u2026' : 'Clear data');
    setDisabled(el.clearButton, busy || !choice.kinds.length);
  }

  function clearData() {
    const asked = ui.clear;
    const { choice, whole } = asked;
    if (asked.busy || !choice.kinds.length) return;
    const named = ui.state.spaces.find((s) => s.id === choice.space);
    const place = named ? named.name : 'all Spaces';
    asked.busy = true;
    setText(el.clearError, '');
    renderClear();
    const settle = (text, failed) => {
      asked.busy = false;
      if (ui.clear !== asked) return toast(text, failed);
      if (!failed) {
        closeClear();
        return toast(text);
      }
      renderClear();
      return setText(el.clearError, text);
    };
    const { kinds, since } = choice;
    bridge.invoke('data.clear', Privacy.request(choice, whole)).then(
      (result) => settle(Privacy.finished(result, { kinds, since }, place), false),
      (error) => settle((error && error.message) || 'That did not work', true),
    );
  }

  function queryPalette() {
    const query = el.paletteField.value;
    ui.palette.query = query;
    ui.palette.selected = 0;
    el.paletteClear.hidden = !query;
    refreshPalette();
    markSelection();
    root.clearTimeout(ui.palette.timer);
    root.clearTimeout(ui.palette.counter);
    if (query.trim()) ui.palette.counter = root.setTimeout(sayCount, COUNT_DELAY);
    if (!query.trim() || ui.palette.mode === 'move') return;
    const seq = ui.palette.seq.next();
    ui.palette.timer = root.setTimeout(() => {
      bridge
        .invoke('history.search', { query: query.trim(), limit: 8 })
        .then((value) => {
          if (!ui.palette.seq.isCurrent(seq) || !ui.palette.open) return;
          ui.palette.history = (value && value.entries) || [];
          refreshPalette();
        })
        .catch(() => {});
    }, HISTORY_DEBOUNCE);
  }

  function refreshPalette() {
    const model = Palette.build({ state: ui.state, query: ui.palette.query, mode: ui.palette.mode, tab: activeId(), commands: LOCAL_COMMANDS.concat(ui.commands), history: ui.palette.history });
    const chosen = ui.palette.selected > 0 && ui.palette.model.flat[ui.palette.selected];
    ui.palette.model = model;
    ui.palette.selected = Math.max(0, chosen ? model.flat.findIndex((item) => item.id === chosen.id) : 0);
    renderPaletteList();
  }

  function sayCount() {
    const count = ui.palette.model.flat.length;
    say(count === 1 ? '1 result' : count ? count + ' results' : 'No results');
  }

  function renderPaletteList() {
    const model = ui.palette.model;
    const query = ui.palette.query.trim();
    const shown = JSON.stringify([model.groups, model.flat.length ? '' : query]);
    if (ui.palette.shown === shown) return markSelection(false);
    ui.palette.shown = shown;
    setData(el.palette, 'state', model.flat.length || !query ? 'content' : 'empty');
    setHidden(el.paletteList, !model.flat.length);
    setHidden(el.paletteNone, !!model.flat.length || !query);
    setAttr(el.paletteField, 'aria-expanded', String(!!model.flat.length));
    if (!model.flat.length) {
      el.paletteField.removeAttribute('aria-activedescendant');
      el.paletteList.replaceChildren();
      return fill(el.paletteNone, query ? [noResults(query)] : []);
    }
    let index = 0;
    fill(el.paletteList, model.groups.map((group) => {
        const label = 'group-' + group.kind;
        const items = group.items.map((item) => resultNode(item, index++));
        return h('div', { role: 'group', 'aria-labelledby': label }, [h('div', { class: 'palette-group-label', id: label, role: 'presentation', text: group.title })].concat(items));
      }),
    );
    markSelection(false);
  }

  function noResults(query) {
    return h('div', { class: 'empty palette-empty' }, [h('span', { dir: 'auto', text: 'No results for "' + query + '"' }), h('button', { class: 'btn small', type: 'button', text: 'Clear search', onclick: clearPalette })]);
  }

  function clearPalette() {
    el.paletteField.value = '';
    queryPalette();
    el.paletteField.focus();
  }

  function resultNode(item, index) {
    const title = h('span', { class: 'title', dir: 'auto' }, Palette.segments(item.title, item.matches).map((s) => (s.match ? h('mark', { text: s.text }) : doc.createTextNode(s.text))));
    const lead = item.favicon ? faviconNode(item.favicon, item.title) : Icons.icon(doc, item.icon || 'globe');
    const props = { class: 'result', role: 'option', id: 'result-' + index, 'aria-selected': 'false', 'aria-posinset': String(index + 1), 'aria-setsize': String(ui.palette.model.flat.length), 'aria-keyshortcuts': keyNames(item.shortcut) };
    const node = h('div', props, [
      lead,
      h('span', { class: 'result-text' }, [title, item.subtitle ? ' ' : null, item.subtitle ? h('span', { class: 'subtitle', dir: 'auto', text: item.subtitle }) : null]),
      item.mark ? ' ' : null,
      item.mark ? h('span', { class: 'mark', text: item.mark }) : null,
      item.shortcut ? h('kbd', { 'aria-hidden': 'true', text: chord(item.shortcut) }) : null,
    ]);
    node.addEventListener('pointerdown', (event) => event.preventDefault());
    node.addEventListener('click', () => runResult(index));
    node.addEventListener('pointermove', () => {
      if (ui.palette.selected !== index) {
        ui.palette.selected = index;
        markSelection(false);
      }
    });
    return node;
  }

  function markSelection(scroll) {
    const nodes = el.paletteList.querySelectorAll('.result');
    nodes.forEach((node, i) => node.setAttribute('aria-selected', String(i === ui.palette.selected)));
    const current = nodes[ui.palette.selected];
    if (current) {
      el.paletteField.setAttribute('aria-activedescendant', current.id);
      if (scroll !== false && current.scrollIntoView) current.scrollIntoView({ block: 'nearest' });
    }
  }

  function paletteKey(event) {
    const count = ui.palette.model.flat.length;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      ui.palette.selected = Palette.move(ui.palette.selected, event.key === 'ArrowDown' ? 1 : -1, count);
      markSelection();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      runResult(ui.palette.selected);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      if (el.paletteField.value) {
        el.paletteField.value = '';
        queryPalette();
      } else {
        closePalette();
      }
    }
  }

  function runResult(index) {
    const item = ui.palette.model.flat[index];
    if (!item) return;
    const opener = hidePalette();
    if (item.command === 'find.in.page') return openFind(null, opener);
    if (item.command === 'folder.create') return newFolder('pinned');
    if (item.command === 'space.set') return nameSpace(ui.state.active_space);
    if (item.command === 'space.create' && !item.args.ephemeral) return createSpace();
    if (item.command === 'palette.open') return openPalette('', (item.args && item.args.mode) || 'new_tab', opener);
    fire(item.command, item.command === 'tab.close' ? { tab: activeId() } : item.args);
    if (GOES_TO_PAGE.includes(item.command)) uncover();
    if (!STAYS_HERE.includes(item.command)) giveBack(GOES_TO_PAGE.includes(item.command) ? null : opener);
    else if (canFocus(opener)) opener.focus();
    else el.paletteField.blur();
  }

  function toast(text, error, file) {
    if (!text) return;
    const entry = { id: Math.random().toString(36).slice(2), text: String(text), error: !!error, file: file || null };
    const held = holdsToast();
    ui.toasts = [entry];
    renderToasts();
    relayout();
    entry.timer = root.setTimeout(() => dismissToast(entry.id), Math.max(file ? FILE_TOAST_MS : TOAST_MS, entry.text.length * READ_MS));
    if (held) rest();
  }

  function holdsToast() {
    return el.toastBox.contains(origin());
  }

  function useFile(t, command) {
    fire(command, { download: t.file.download });
    dismissToast(t.id);
    rest();
  }

  function fileMenu(event, t) {
    event.preventDefault();
    openMenu(event.clientX, event.clientY, [
      { label: 'Open', icon: 'file', run: () => useFile(t, 'download.open') },
      { label: 'Show in folder', icon: 'folderopen', run: () => useFile(t, 'download.reveal') },
    ], origin(), t.file.name);
  }

  function dismissToast(id) {
    const before = ui.toasts.length;
    ui.toasts = ui.toasts.filter((t) => t.id !== id);
    if (ui.toasts.length === before) return;
    renderToasts();
    relayout();
  }

  function renderToasts() {
    fill(el.toastStatus, ui.toasts.filter((t) => !t.error).map(toastNode));
    fill(el.toastAlert, ui.toasts.filter((t) => t.error).map(toastNode));
  }

  function toastRoom(height) {
    const node = el.toastBox.querySelector('.toast');
    if (!node) return 0;
    setStyle(el.toastBox, '--toast-h', Math.floor(height / 2) - TOAST_ROOM + 'px');
    return Math.max(FOOT_LANE, node.offsetHeight + TOAST_ROOM);
  }

  function toastNode(t) {
    const open = t.file && h('button', { class: 'btn small', type: 'button', text: 'Open', 'aria-label': 'Open ' + t.file.name, onclick: () => useFile(t, 'download.open') });
    const node = h('div', { class: 'toast' + (t.error ? ' error' : '') }, [t.error ? Icons.icon(doc, 'warning') : null, h('span', { dir: 'auto', text: t.text }), open]);
    const stay = () => root.clearTimeout(t.timer);
    const leave = () => {
      stay();
      if (!node.contains(ui.menu ? ui.menu.opener : origin()) && !node.matches(':hover')) t.timer = root.setTimeout(() => dismissToast(t.id), TOAST_MS);
    };
    node.addEventListener('pointerenter', stay);
    node.addEventListener('pointerleave', leave);
    node.addEventListener('focusin', stay);
    node.addEventListener('focusout', () => root.setTimeout(leave));
    if (t.file) node.addEventListener('contextmenu', (event) => fileMenu(event, t));
    return node;
  }

  function measureSizes() {
    const token = (name) => {
      el.ruler.style.width = 'var(' + name + ')';
      return parseFloat(root.getComputedStyle(el.ruler).width);
    };
    const target = token('--target');
    const rowTaken = 2 * (token('--space-2') + token('--space-px2')) + 1;
    ui.scale = Math.max(1, parseFloat(root.getComputedStyle(doc.documentElement).fontSize) / 16 || 1);
    ui.size = {
      lane: token('--lane-row'),
      bar: token('--bar-h'),
      pipBar: token('--pip-bar-h'),
      sidebar: token('--sidebar-min'),
      spaceStep: target + token('--space-px2'),
      rowTaken,
      footTaken: rowTaken + 3 * (target + token('--space-1')),
    };
  }

  function refit() {
    measureSizes();
    if (ui.menu) giveBack(closeMenu());
    relayout();
  }

  function slideMs() {
    if (!Theme.animates(doc)) return 0;
    const value = root.getComputedStyle(el.app).getPropertyValue('--dur-chrome-exit').trim();
    const ms = value.endsWith('ms') ? parseFloat(value) : value.endsWith('s') ? parseFloat(value) * 1000 : 0;
    return Number.isFinite(ms) ? ms : 0;
  }

  function relayout() {
    if (!ui.state) return;
    const quick = ui.kind === 'quick';
    const framed = !quick && appearance().page_frame !== false;
    const look = quick ? Object.assign({}, appearance(), { sidebar_hidden: true }) : appearance();
    const measure = (lane, foot) => Layout.compute({ width: ui.viewport.width, height: ui.viewport.height, appearance: look, revealed: ui.revealed && !quick, sidebarWidth: ui.localWidth, least: ui.size.sidebar, framed, lane, foot });
    const { content: room, mode } = measure(0, 0);
    const undocked = !quick && mode !== 'docked';
    if (ui.undocked !== undocked) {
      ui.undocked = undocked;
      renderPrompts();
    }
    const rows = ui.find.open && !el.agentBar.hidden && room.width < LANE_FITS * ui.scale ? 2 : 1;
    const bar = (quick ? ui.size.bar : 0) + (ui.find.open || !el.agentBar.hidden ? ui.size.lane * rows : 0);
    setStyle(el.page, '--content-x', room.x + 'px');
    setStyle(el.page, '--content-w', room.width + 'px');
    setData(el.lane, 'rows', String(rows));
    const asks = !el.floating.hidden;
    const foot = toastRoom(room.height - bar);
    const info = peekInfo();
    const inPeek = !!info && ui.floatingOver === info.tab.id;
    const above = asks && !inPeek && (quick || undocked);
    const edge = quick ? { x: 0, y: 0, width: ui.viewport.width } : room;
    const lane = bar + (above ? placeFloating({ x: edge.x, y: edge.y + bar, width: edge.width, height: room.height - bar - foot }) : 0);
    const radius = framed && ui.state.platform !== 'windows' ? PAGE_RADIUS : 0;
    const layout = measure(lane, foot);
    const slide = Layout.slides(ui.layout, layout) ? slideMs() : 0;
    const opens = layout.mode === 'overlay' && !!ui.layout && ui.layout.mode !== 'overlay';
    ui.layout = layout;
    const c = layout.content;
    setStyle(el.sidebar, 'width', layout.sidebarWidth + 'px');
    crowdSpaces(layout.sidebarWidth);
    setAttr(el.resizer, 'aria-valuemin', String(ui.size.sidebar));
    setAttr(el.resizer, 'aria-valuenow', String(layout.sidebarWidth));
    setStyle(el.page, '--frame', layout.frame + 'px');
    setStyle(el.page, '--page-radius', radius + 'px');
    setStyle(el.page, '--lane-h', lane + 'px');
    setStyle(el.page, '--foot-h', foot + 'px');
    setData(el.app, 'sidebar', quick ? 'hidden' : layout.mode);
    setData(el.app, 'side', layout.side);
    setData(el.app, 'empty', String(!activeId()));
    setData(el.app, 'framed', String(framed));
    setData(el.app, 'layered', String(ui.state.platform !== 'windows'));
    if (layout.mode === 'docked') ui.revealed = false;
    if (layout.mode !== 'overlay') ui.hovering = false;
    if (layout.mode === 'hidden') leaveSidebar();
    if (opens && !ui.hovering && doc.activeElement === doc.body && doc.hasFocus()) focusSidebar();
    renderPanes(c);
    let peek = null;
    if (info) {
      const frame = Layout.peekFrame(ui.viewport.width, ui.viewport.height, info.mode, info.mode === 'pip' ? ui.size.pipBar : ui.size.bar);
      setStyle(el.peek, '--peek-x', frame.card.x + 'px');
      setStyle(el.peek, '--peek-y', frame.card.y + 'px');
      setStyle(el.peek, '--peek-w', frame.card.width + 'px');
      setStyle(el.peek, '--peek-h', frame.card.height + 'px');
      peek = frame.web;
      if (asks && inPeek) {
        const card = placeFloating(peek);
        peek = Object.assign({}, peek, { y: peek.y + card, height: peek.height - card });
      }
    }
    const shown = windowInfo().shown || [];
    const overPane = asks && !quick && !above && shown.includes(ui.floatingOver);
    setStyle(el.floating, '--page-radius', (above && bar ? 0 : radius) + 'px');
    setData(el.floating, 'over', overPane ? 'pane' : above && undocked ? 'page' : 'window');
    const split = splitOf(activeId());
    if (overPane) placeFloating(Layout.panes(c, split ? split.layout : 'columns', shown.length)[shown.indexOf(ui.floatingOver)]);
    const overlay = isModal() || !!(ui.menu && ui.menu.overlay) || overPane;
    setHidden(el.backdrop, !((info && info.mode === 'panel') || isModal() || layout.mode === 'overlay'));
    const message = Layout.message(layout, overlay, peek, slide, radius, quick ? 0 : Layout.buttons(layout, ui.viewport.width));
    if (!Layout.sameMessage(message, ui.sent)) {
      ui.sent = message;
      bridge.send(message);
    }
  }

  function leaveSidebar() {
    const held = el.sidebar.contains(doc.activeElement);
    if (ui.downloadsOpen) toggleDownloads(false, true);
    if (held && ui.away) doc.activeElement.blur();
    else if (held) focusPage();
  }

  function renderPanes(content) {
    const w = windowInfo();
    const shown = w.shown || [];
    const split = splitOf(activeId());
    const count = split && shown.length > 1 ? shown.length : 0;
    const key = JSON.stringify([content, count, split && split.layout, split && split.focused]);
    if (el.panes.dataset.key === key) return;
    el.panes.dataset.key = key;
    if (!count) return el.panes.replaceChildren();
    const rects = Layout.panes({ x: 0, y: 0, width: content.width, height: content.height }, split.layout, count);
    fill(el.panes, rects.map((r, i) => {
        const node = h('div', { class: 'pane' + (i === split.focused ? ' focused' : '') });
        node.style.cssText = 'left:' + r.x + 'px;top:' + r.y + 'px;width:' + r.width + 'px;height:' + r.height + 'px';
        return node;
      }),
    );
  }

  function beginResize(event) {
    if (event.button !== 0) return;
    event.preventDefault();
    const start = event.clientX;
    const width = ui.layout.sidebarWidth;
    const sign = appearance().sidebar_side === 'right' ? -1 : 1;
    el.app.classList.add('resizing');
    let frame = 0;
    const apply = () => {
      frame = 0;
      relayout();
    };
    const move = (e) => {
      if (!e.buttons) return up();
      ui.localWidth = Layout.clampSidebarWidth(width + (e.clientX - start) * sign, ui.size.sidebar);
      if (!frame) frame = root.requestAnimationFrame(apply);
      return undefined;
    };
    const ends = ['pointerup', 'pointercancel', 'blur'];
    const up = () => {
      if (frame) root.cancelAnimationFrame(frame);
      root.removeEventListener('pointermove', move);
      ends.forEach((type) => root.removeEventListener(type, up));
      el.app.classList.remove('resizing');
      keepWidth();
    };
    root.addEventListener('pointermove', move);
    ends.forEach((type) => root.addEventListener(type, up));
  }

  function keepWidth() {
    if (ui.localWidth === appearance().sidebar_width) ui.localWidth = null;
    relayout();
    if (ui.localWidth != null) fire('settings.set', { key: 'appearance.sidebar_width', value: ui.localWidth });
  }

  function resizeKey(event) {
    const right = appearance().sidebar_side === 'right' ? -1 : 1;
    const step = { ArrowLeft: -WIDTH_STEP * right, ArrowRight: WIDTH_STEP * right }[event.key];
    const ends = { Home: ui.size.sidebar, End: Layout.MAX_SIDEBAR }[event.key];
    if (step == null && ends == null) return;
    event.preventDefault();
    ui.localWidth = Layout.clampSidebarWidth(ends == null ? ui.layout.sidebarWidth + step : ends, ui.size.sidebar);
    keepWidth();
  }

  function onWheel(event) {
    if (Math.abs(event.deltaX) <= Math.abs(event.deltaY)) return;
    const direction = ui.swipe.feed(event.deltaX, event.deltaY, event.timeStamp || Date.now());
    if (!direction) return;
    const ids = ((ui.state && ui.state.spaces) || []).map((s) => s.id);
    const target = Gesture.neighbor(ids, ui.state.active_space, direction);
    if (target) fire('space.switch', { space: target });
  }

  function treeKey(event) {
    const inSpace = event.target.classList.contains('rename') && ui.editing === ui.state.active_space;
    if (inSpace && (event.key === 'Enter' || event.key === 'Escape')) {
      event.preventDefault();
      return endSpaceName(event.target, event.key === 'Enter');
    }
    if (event.target.classList.contains('rename')) {
      if (event.key === 'Enter') {
        event.preventDefault();
        focusRow('folder:' + ui.editing);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        const key = 'folder:' + ui.editing;
        ui.editing = null;
        focusRow(key);
        renderTree();
      }
      return;
    }
    const node = event.target.closest('[role="treeitem"]');
    if (!node || event.metaKey || event.ctrlKey) return;
    if (event.target !== node) return event.altKey || rowButtonKey(event, node);
    const row = ui.rows.find((r) => r.key === node.dataset.key);
    if (!row) return;
    if (event.altKey) {
      if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
      event.preventDefault();
      return moveBy(row, event.key === 'ArrowDown');
    }
    const action = rowKey(row, event);
    if (!action) return;
    event.preventDefault();
    action();
  }

  function rowKey(row, event) {
    const pressed = event.key;
    const folder = row.kind === 'folder';
    const collapse = (collapsed) => () => fire('folder.collapse', { folder: row.id, collapsed });
    if (pressed === 'Enter' || (pressed === ' ' && !isTyping(event))) return folder ? collapse(!row.collapsed) : () => fire('tab.show', { tab: row.id });
    if (pressed === 'ArrowRight' && folder && row.collapsed) return collapse(false);
    if (pressed === 'ArrowLeft' && folder && !row.collapsed) return collapse(true);
    if (pressed === 'ArrowRight' && !folder) return () => rowButtons(nodeOf(row.key))[0].focus();
    if ((pressed === 'Delete' || pressed === 'Backspace') && !folder) return () => fire('tab.close', { tab: row.id });
    if (pressed === 'F2' && folder) return () => startRename(row.id);
    const next = pressed.length === 1 ? typeAhead(row, event) : Tree.neighbor(ui.rows, row.key, pressed);
    return next && next.key !== row.key ? () => focusRow(next.key) : null;
  }

  function isTyping(event) {
    return !!ui.typed.text && event.timeStamp - ui.typed.time < TYPING_GAP;
  }

  function typeAhead(row, event) {
    ui.typed = { text: (isTyping(event) ? ui.typed.text : '') + event.key, time: event.timeStamp };
    const items = ui.rows.filter(Tree.isItem);
    return Tree.startingWith(items, items.indexOf(row), ui.typed.text);
  }

  function rowButtons(node) {
    return Array.from(node.querySelectorAll('[data-action]'));
  }

  function rowButtonKey(event, node) {
    const buttons = rowButtons(node);
    const at = buttons.indexOf(event.target);
    if (at === -1) return;
    const target = event.key === 'ArrowRight' ? buttons[at + 1] : event.key === 'ArrowLeft' ? buttons[at - 1] || node : event.key === 'Escape' ? node : null;
    if (!target) return;
    event.preventDefault();
    event.stopPropagation();
    target.focus();
  }

  function reveal() {
    ui.revealed = true;
    relayout();
  }

  function watchEdge(event) {
    const { mode, side, frame } = ui.layout || {};
    const at = side === 'right' ? ui.viewport.width - event.clientX : event.clientX;
    if (ui.kind === 'quick' || event.pointerType === 'touch' || mode !== 'hidden' || at > frame || peekHolds()) return leaveEdge();
    if (!ui.edge) ui.edge = root.setTimeout(hoverSidebar, EDGE_REST);
    return undefined;
  }

  function leaveEdge() {
    root.clearTimeout(ui.edge);
    ui.edge = 0;
  }

  function hoverSidebar() {
    ui.edge = 0;
    if (!ui.layout || ui.layout.mode !== 'hidden') return;
    ui.hovering = true;
    reveal();
  }

  function leaveHovered() {
    if (!ui.hovering || ui.menu || ui.drag || ui.downloadsOpen || isModal() || doc.activeElement.closest('input')) return;
    ui.revealed = false;
    relayout();
  }

  function closeOverlays() {
    closeMenu();
    closePalette();
    closeClear();
  }

  function peekHolds() {
    const info = peekInfo();
    return !!info && info.mode === 'panel';
  }

  function afterPeek(run) {
    ui.afterPeek = run;
    fire('peek.close');
  }

  function showPage() {
    closeOverlays();
    toggleDownloads(false, true);
    if (peekHolds()) return afterPeek(showPage);
    return focusPage('tab');
  }

  function stepInto(backwards) {
    if (canFocus(doc.activeElement)) return;
    reveal();
    const stops = Array.from(el.app.querySelectorAll('button, input, summary, [tabindex]')).filter((node) => node.tabIndex >= 0 && canFocus(node));
    const stop = stops[backwards ? stops.length - 1 : 0];
    if (stop) stop.focus();
    ui.away = false;
  }

  function focusSidebar() {
    if (ui.kind === 'quick') return undefined;
    closeOverlays();
    if (peekHolds()) return afterPeek(focusSidebar);
    const asked = (!ui.revealed && !el.floating.contains(doc.activeElement) && el.floating.querySelector('[data-focus], .prompt')) || (!el.sidebar.contains(origin()) && !holdsToast() && el.toastBox.querySelector('button'));
    if (canFocus(asked)) {
      asked.focus();
      return ui.away ? takeFocus() : undefined;
    }
    reveal();
    const key = Tree.tabStop(ui.rows, null);
    const prompt = el.prompts.querySelector('[data-focus], .prompt');
    if (prompt) prompt.focus();
    else if (key) focusRow(key);
    else el.urlInput.focus();
    takeFocus();
    return undefined;
  }

  function focusAgents(quiet) {
    if (ui.kind === 'quick') return undefined;
    const first = el.agents.querySelector('.agent-row button');
    if (!first) {
      if (!quiet) giveBack(origin());
      return toast(Agents.visible(ui.state) ? 'No agents are connected' : 'Agent activity is turned off in Settings, Agents');
    }
    if (quiet) return reveal();
    closeOverlays();
    if (peekHolds()) return afterPeek(focusAgents);
    reveal();
    first.focus();
    takeFocus();
    return undefined;
  }

  function keepInside(dialog, event) {
    if (event.key !== 'Tab' || event.defaultPrevented) return;
    const stops = Array.from(dialog.querySelectorAll('input, select, button')).filter((node) => node.offsetParent);
    const at = stops.indexOf(doc.activeElement);
    event.preventDefault();
    stops[(at + (event.shiftKey ? -1 : 1) + stops.length) % stops.length].focus();
  }

  function leaveToInputMethod(event) {
    if (event.isComposing || event.keyCode === INPUT_METHOD_KEY) event.stopImmediatePropagation();
  }

  function onKey(event) {
    const back = event.key === 'Escape' && !event.defaultPrevented;
    if (back) event.preventDefault();
    if (ui.drag && back) return cancelDrag();
    if (ui.menu) return menuKey(event);
    if (ui.palette.open && back) return closePalette();
    if (ui.palette.open) return keepInside(el.palette, event);
    if (ui.clear && back) return closeClear();
    if (ui.clear) return keepInside(el.clear, event);
    contextKey(event);
    if (!back) return;
    if (ui.downloadsOpen) return toggleDownloads(false);
    if (holdsToast()) {
      dismissToast(ui.toasts[0].id);
      return rest();
    }
    if (ui.find.open && el.findBar.contains(doc.activeElement)) return closeFind();
    if (peekInfo()) return fire('peek.close');
    if (ui.revealed) {
      ui.revealed = false;
      relayout();
    }
    rest();
  }

  function wire() {
    el.tree.addEventListener('click', onTreeClick);
    el.tree.addEventListener('dblclick', (event) => {
      const row = rowOf(event);
      if (row && row.kind === 'folder' && !event.target.closest('input')) startRename(row.id);
      if (row && row.kind === 'header' && !event.target.closest('input, button')) nameSpace(row.id);
    });
    el.tree.addEventListener('auxclick', (event) => {
      const row = rowOf(event);
      if (event.button === 1 && row && row.kind === 'tab') fire('tab.close', { tab: row.id });
    });
    el.tree.addEventListener('contextmenu', onTreeContext);
    el.tree.addEventListener('keydown', treeKey);
    el.tree.addEventListener('focusin', (event) => {
      const node = event.target.closest('[role="treeitem"]');
      if (node) placeTabStop(node.dataset.key);
    });
    el.tree.addEventListener('focusout', (event) => {
      if (event.target.classList && event.target.classList.contains('rename')) commitRename(event.target);
    });
    el.tree.addEventListener('pointerdown', beginPointer);
    el.tree.addEventListener('touchmove', holdScroll, { passive: false });
    root.addEventListener('pointermove', movePointer);
    root.addEventListener('pointerup', endPointer);
    root.addEventListener('pointercancel', cancelDrag);
    el.sidebar.addEventListener('focusin', uncoverFocus);
    rove(el.favorites);
    rove(el.spaces);
    el.spaces.addEventListener('keydown', spaceKey);
    el.spaces.addEventListener('keydown', followSpaceKey);
    doc.addEventListener('contextmenu', (event) => event.target.closest('input') || event.preventDefault());
    doc.addEventListener('pointermove', watchEdge);
    doc.documentElement.addEventListener('pointerleave', leaveEdge);
    el.sidebar.addEventListener('pointerleave', leaveHovered);
    el.sidebar.addEventListener('wheel', onWheel, { passive: true });
    el.spaces.addEventListener('wheel', scrollSpaces);
    el.resizer.addEventListener('pointerdown', beginResize);
    el.resizer.addEventListener('keydown', resizeKey);
    root.addEventListener('pointerdown', pressUrl, true);
    for (const type of ['pointerup', 'pointercancel']) root.addEventListener(type, releaseUrl, true);
    el.urlInput.addEventListener('focus', beginUrlEdit);
    el.urlInput.addEventListener('blur', endUrlEdit);
    el.urlInput.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        submitUrl();
      } else if (event.key === 'Escape') {
        const full = addressOf(activeTab());
        if (el.urlInput.value !== full) {
          event.preventDefault();
          el.urlInput.value = full;
          el.urlInput.select();
        } else if (activeId()) {
          event.preventDefault();
          focusPage();
        }
      }
    });
    el.paletteField.addEventListener('input', queryPalette);
    el.paletteField.addEventListener('keydown', paletteKey);
    el.findField.addEventListener('input', findQuery);
    el.findField.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        findStep(event.shiftKey);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        closeFind();
      }
    });
    el.backdrop.addEventListener('pointerdown', () => {
      if (ui.palette.open) closePalette();
      else if (ui.clear) closeClear();
      else if (peekInfo()) fire('peek.close');
      else if (ui.revealed) {
        ui.revealed = false;
        relayout();
      }
    });
    doc.addEventListener('pointerdown', (event) => {
      if (ui.menu && !event.target.closest('.menu')) closeMenu();
      if (ui.downloadsOpen && !event.target.closest('.downloads') && !event.target.closest('.sidebar-foot')) toggleDownloads(false, true);
    });
    root.addEventListener('keydown', leaveToInputMethod, true);
    doc.addEventListener('keydown', onKey);
    root.addEventListener('resize', () => {
      ui.viewport = { width: root.innerWidth, height: root.innerHeight };
      refit();
    });
    if (ui.coarse) ui.coarse.addEventListener('change', refit);
    root.addEventListener('blur', () => {
      closeMenu();
      cancelDrag();
      ui.away = true;
    });
    for (const type of ['keydown', 'pointerdown']) root.addEventListener(type, () => (ui.away = false), true);
    bridge.on('state', (message) => {
      const before = ui.state ? !!appearance().sidebar_hidden : null;
      const width = appearance().sidebar_width;
      Agents.news(ui.state, message.state, chord(shortcutFor('tab.reopen'))).forEach((text) => say(text));
      const finished = Agents.finishedDownloads(ui.state, message.state);
      if (!ui.away) Agents.loadNews(ui.state, message.state, activeId()).forEach((text) => say(text));
      const page = windowInfo().page;
      const platform = ui.state && ui.state.platform;
      ui.state = message.state;
      if (ui.state.platform !== platform) refreshTips();
      finished.forEach((download) => (ui.downloadsOpen ? say(download.text) : toast(download.text, download.failed, download.failed ? null : download)));
      if ((windowInfo().page || page) && windowInfo().page !== page) followPage();
      const after = !!appearance().sidebar_hidden;
      if (appearance().sidebar_width !== width && !el.app.classList.contains('resizing')) ui.localWidth = null;
      if (before !== null && before !== after && ui.viewport.width < Layout.NARROW) ui.revealed = !ui.revealed;
      else if (before !== after && after) ui.revealed = false;
      if (before === null) render();
      else schedule();
    });
    bridge.on('commands', (message) => {
      ui.commands = Array.isArray(message.commands) ? message.commands : [];
      refreshTips();
      schedule();
    });
    bridge.on('toast', (message) => toast(message.text || message.message, !!message.error || message.level === 'error'));
    bridge.on('palette', (message) => openPalette(message.query || '', message.mode || 'new_tab'));
    bridge.on('clear', (message) => openClear(message.whole || []));
    bridge.on('find', (message) => openFind(message.tab));
    bridge.on('downloads', (message) => toggleDownloads(true, message.quiet));
    bridge.on('agents', (message) => focusAgents(!!message.quiet));
    bridge.on('focus', (message) => {
      if (message.target === 'sidebar') focusSidebar();
      else if (message.target === 'page') showPage();
      else if (message.target === 'first' || message.target === 'last') stepInto(message.target === 'last');
    });
  }

  function start() {
    applyMotion();
    build();
    measureSizes();
    wire();
    bridge.send({ type: 'ready' });
  }

  root.OrbChrome = { start, openPalette, openFind, toast, promptCard, updateRow, ui };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
