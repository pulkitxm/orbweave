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

  const TOP_LANE = 44;
  const FOOT_LANE = 56;
  const TOAST_MS = 4000;
  const DRAG_SLOP = 4;
  const FIND_DEBOUNCE = 120;
  const HISTORY_DEBOUNCE = 80;
  const QUICK_BAR = 40;
  const PAGE_RADIUS = 10;
  const FOLDER_COLORS = ['gray', 'red', 'orange', 'yellow', 'green', 'teal', 'blue', 'purple', 'pink'];
  const DIALOG_BUTTONS = {
    alert: [{ label: 'Dismiss', allow: true, primary: true }],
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
    toasts: [],
    find: { open: false, tab: null, timer: 0 },
    downloadsOpen: false,
    menu: null,
    dismissed: new Set(),
    palette: { open: false, mode: 'new_tab', query: '', model: { groups: [], flat: [] }, selected: 0, history: [], seq: Palette.createSequencer(), timer: 0, opener: null },
    rows: [],
    drag: null,
    suppressClick: false,
    urlEditing: false,
    swipe: Gesture.createSwipe({ threshold: 90, idle: 220 }),
  };

  const el = {};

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
    const props = Object.assign({ class: 'icon-btn', type: 'button', 'aria-label': label, title: tooltip(label, extra && extra.command), icon }, extra && extra.props);
    if (onclick) props.onclick = onclick;
    return h('button', props);
  }

  function fire(command, args) {
    bridge.fire(command, args || {});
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
    const glyph = { Ctrl: '\u2303', Opt: '\u2325', Alt: '\u2325', Shift: '\u21e7', Cmd: '\u2318' };
    const keys = parts.filter((p) => !(p in order));
    const mods = parts.filter((p) => p in order).sort((a, b) => order[a] - order[b]);
    return mods.map((m) => glyph[m]).join('') + keys.join('');
  }

  function shortcutFor(command, args) {
    const wanted = JSON.stringify(args || {});
    const entry = ui.commands.find((c) => c.id === command && JSON.stringify(c.args || {}) === wanted);
    return entry && entry.shortcut ? chord(entry.shortcut) : '';
  }

  function tooltip(label, command) {
    const keys = command ? shortcutFor(command) : '';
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

  function faviconNode(url, label) {
    if (url && /^(data:|https?:|orbweave:)/.test(url)) {
      const img = h('img', { class: 'favicon', src: url, alt: '', 'aria-hidden': 'true', draggable: 'false' });
      img.addEventListener('error', () => img.replaceWith(letterNode(label)));
      return img;
    }
    return letterNode(label);
  }

  function letterNode(label) {
    return h('span', { class: 'favicon letter', 'aria-hidden': 'true', text: Format.initials(label).slice(0, 1) });
  }

  function build() {
    Icons.install(doc);
    el.app = h('div', { id: 'app', 'data-kind': ui.kind });
    el.back = iconButton('back', 'Go back', () => nav('back'), { command: 'history.nav' });
    el.forward = iconButton('forward', 'Go forward', () => nav('forward'));
    el.reload = iconButton('reload', 'Reload page', (event) => (activeTab() && activeTab().loading ? tabCommand('tab.stop') : nav(event.shiftKey ? 'hard_reload' : 'reload')));
    el.top = h('div', { class: 'sidebar-top' }, [
      h('span', { class: 'traffic', 'aria-hidden': 'true' }),
      iconButton('sidebar', 'Toggle sidebar', () => fire('sidebar.toggle'), { command: 'sidebar.toggle' }),
      h('span', { class: 'spacer' }),
      el.back,
      el.forward,
      el.reload,
    ]);
    el.top.addEventListener('pointerdown', dragWindow);
    el.urlIcon = h('span', { class: 'url-icon' });
    el.urlInput = h('input', { class: 'url-input', type: 'text', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Address' });
    el.urlProgress = h('span', { class: 'url-progress', 'aria-hidden': 'true' });
    el.urlSecurity = h('span', { class: 'url-security' });
    el.shields = iconButton('shield', 'Shields', openShields, { props: { class: 'icon-btn url-shields' } });
    el.url = h('div', { class: 'url-pill' }, [el.urlIcon, el.urlSecurity, el.urlInput, el.shields, el.urlProgress]);
    el.prompts = h('div', { class: 'prompts', 'aria-live': 'polite' });
    el.favorites = h('div', { class: 'favorites', role: 'list', 'aria-label': 'Favorites' });
    el.tree = h('div', { class: 'tree', role: 'tree', 'aria-label': 'Tabs' });
    el.treeWrap = h('div', { class: 'tree-wrap' }, [el.tree]);
    el.newTab = h('button', { class: 'new-tab', type: 'button', title: tooltip('New tab', 'palette.open'), icon: 'plus', onclick: () => openPalette('', 'new_tab') }, [h('span', { text: 'New tab' })]);
    el.agents = h('div', { class: 'agents', 'aria-label': 'Agents' });
    el.downloadsButton = iconButton('download', 'Show downloads', () => toggleDownloads(), { command: 'downloads.show', props: { 'aria-haspopup': 'dialog', 'aria-expanded': 'false' } });
    el.spaces = h('div', { class: 'spaces', role: 'toolbar', 'aria-label': 'Spaces' });
    el.foot = h('div', { class: 'sidebar-foot' }, [
      el.downloadsButton,
      el.spaces,
      iconButton('plus', 'Create Space', () => createSpace()),
      iconButton('gear', 'Open settings', () => fire('settings.show'), { command: 'settings.show' }),
    ]);
    el.downloads = h('div', { class: 'downloads float', role: 'dialog', 'aria-label': 'Downloads', hidden: true });
    el.resizer = h('div', { class: 'resizer', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': 'Resize sidebar' });
    el.update = h('button', { class: 'update-pill', type: 'button', hidden: true });
    el.update.addEventListener('click', () => {
      const command = el.update.dataset.command;
      if (command === 'settings.show') fire('settings.show', { section: 'updates' });
      else if (command) fire(command);
    });
    el.sidebar = h('aside', { class: 'sidebar', 'aria-label': 'Sidebar' }, [el.top, el.url, el.prompts, el.favorites, el.treeWrap, el.newTab, el.agents, el.update, el.foot, el.downloads, el.resizer]);
    el.agentBar = h('div', { class: 'agent-bar', role: 'status', hidden: true });
    el.findField = h('input', { type: 'search', class: 'find-field', placeholder: 'Find in page', 'aria-label': 'Find in page', spellcheck: 'false' });
    el.findCount = h('span', { class: 'find-count tabular', 'aria-live': 'polite' });
    el.findBar = h('div', { class: 'find-bar float', role: 'search', hidden: true }, [
      el.findField,
      el.findCount,
      iconButton('up', 'Previous match', () => findStep(true)),
      iconButton('down', 'Next match', () => findStep(false), { command: 'find.next' }),
      iconButton('close', 'Close find bar', () => closeFind()),
    ]);
    el.lane = h('div', { class: 'lane' }, [el.agentBar, el.findBar]);
    el.panes = h('div', { class: 'panes', 'aria-hidden': 'true' });
    el.toastBox = h('div', { class: 'toasts' });
    el.quickBar = h('div', { class: 'quick-bar' }, [
      h('span', { class: 'traffic', 'aria-hidden': 'true' }),
      (el.quickHost = h('span', { class: 'quick-host' })),
      h('button', { class: 'btn small', type: 'button', text: 'Open in main window', onclick: () => fire('peek.expand') }),
      iconButton('close', 'Close window', () => fire('window.close'), { command: 'window.close' }),
    ]);
    el.quickBar.addEventListener('pointerdown', dragWindow);
    el.page = h('div', { class: 'page-area' }, [el.lane, el.panes, el.toastBox]);
    el.backdrop = h('div', { class: 'backdrop', hidden: true });
    el.peek = h('div', { class: 'peek-card', role: 'dialog', 'aria-label': 'Peek', hidden: true });
    el.paletteField = h('input', {
      class: 'palette-field',
      type: 'text',
      role: 'combobox',
      'aria-expanded': 'true',
      'aria-controls': 'palette-list',
      'aria-autocomplete': 'list',
      spellcheck: 'false',
      autocomplete: 'off',
      placeholder: 'Search tabs, history or commands',
    });
    el.paletteClear = iconButton('close', 'Clear search', () => {
      el.paletteField.value = '';
      queryPalette();
      el.paletteField.focus();
    });
    el.paletteList = h('div', { class: 'palette-list', id: 'palette-list', role: 'listbox', 'aria-label': 'Results' });
    el.palette = h('div', { class: 'palette float', role: 'dialog', 'aria-label': 'Command bar', hidden: true }, [h('div', { class: 'palette-head', icon: 'search' }, [el.paletteField, el.paletteClear]), el.paletteList]);
    el.menu = h('div', { class: 'menu float', role: 'menu', hidden: true });
    el.status = h('div', { class: 'visually-hidden', role: 'status', 'aria-live': 'polite' });
    el.app.append(el.sidebar, el.page, el.quickBar, el.backdrop, el.peek, el.palette, el.menu, el.status);
    doc.body.appendChild(el.app);
    ui.rowList = Diff.createKeyedList(el.tree, createRow, updateRow);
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
    const count = ((ui.state && ui.state.spaces) || []).length + 1;
    fire('space.create', { name: 'Space ' + count });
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
    if (ui.palette.open) refreshPalette();
    relayout();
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
      el.reload.setAttribute('aria-label', loading ? 'Stop loading' : 'Reload page');
      el.reload.title = loading ? tooltip('Stop loading', 'tab.stop') : 'Reload page';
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
    const insecure = /^http:/i.test(url) && !/^http:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/i.test(url);
    const icon = insecure ? 'warning' : /^https:/i.test(url) ? 'lock' : 'globe';
    setHidden(el.url, appearance().show_url_bar === false);
    if (el.urlIcon.dataset.icon !== icon) {
      el.urlIcon.dataset.icon = icon;
      el.urlIcon.replaceChildren(Icons.icon(doc, icon));
    }
    setAttr(el.urlIcon, 'aria-label', insecure ? 'Not secure' : icon === 'lock' ? 'Secure connection' : 'Page');
    setText(el.urlSecurity, insecure ? 'Not secure' : '');
    setHidden(el.urlSecurity, !insecure);
    const site = Format.siteKey(url);
    setHidden(el.shields, !site);
    setData(el.shields, 'state', shieldsUp(site) ? 'up' : 'down');
    setAttr(el.shields, 'aria-label', (shieldsUp(site) ? 'Shields up on ' : 'Shields down on ') + site);
    const shown = !url ? '' : url.startsWith('orbweave:') ? Format.displayTitle(tab) : Format.hostOf(url);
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
        { label: 'Privacy settings', icon: 'gear', run: () => fire('settings.show', { section: 'privacy' }) },
      ],
      event && event.currentTarget,
    );
  }

  function beginUrlEdit() {
    const tab = activeTab();
    ui.urlEditing = true;
    el.urlInput.value = (tab && tab.url) || '';
    el.urlInput.select();
  }

  function endUrlEdit() {
    ui.urlEditing = false;
    renderUrl();
  }

  function submitUrl() {
    const target = Palette.resolve(ui.state, el.urlInput.value);
    const tab = activeId();
    if (!target) return;
    if (tab) fire('navigate', { url: target.url, tab });
    else fire('tab.open', { url: target.url, background: false });
    el.urlInput.blur();
  }

  function renderPrompts() {
    const tab = activeId();
    const all = (ui.state && ui.state.prompts) || [];
    const fromAgents = all.filter((p) => Agents.fromAgent(p) && !ui.dismissed.has(p.id));
    const list = fromAgents.concat(all.filter((p) => !Agents.fromAgent(p) && p.tab === tab));
    const key = JSON.stringify(list);
    if (el.prompts.dataset.key === key) return;
    el.prompts.dataset.key = key;
    const hadFocus = el.prompts.contains(doc.activeElement);
    fill(el.prompts, list.map((p) => (Agents.fromAgent(p) ? agentCard(p) : promptCard(p))));
    const deny = el.prompts.querySelector('[data-focus]');
    if (deny && (hadFocus || !el.prompts.dataset.focused)) {
      el.prompts.dataset.focused = '1';
      deny.focus();
    }
    if (!deny) delete el.prompts.dataset.focused;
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
    if (options.length) return [dismiss].concat(options.map((o) => h('button', { class: 'btn small primary', type: 'button', text: o, onclick: () => respond(o) })));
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
      h('p', { id: id + '-title', class: 'prompt-title' }, [h('b', { text: name }), lead]),
      h('p', { id: id + '-text', class: 'prompt-text', text: prompt.summary || 'perform a sensitive action' }),
    ];
    if (prompt.detail) children.push(h('details', { class: 'prompt-detail' }, [h('summary', { text: 'Show command' }), h('code', { class: 'mono', text: prompt.detail })]));
    children.push(h('div', { class: 'prompt-actions' }, agentActions(prompt)));
    const card = h('div', { class: 'prompt', role: 'alertdialog', 'aria-labelledby': id + '-title', 'aria-describedby': id + '-text', 'data-kind': prompt.kind }, children);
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

  function promptCard(prompt) {
    const id = 'prompt-' + prompt.id;
    const origin = Format.hostOf(prompt.origin || '') || 'This page';
    const children = [];
    let field = null;
    if (prompt.kind === 'permission') {
      children.push(h('p', { id: id + '-title', class: 'prompt-title' }, [h('b', { text: origin }), ' wants to use your ' + (prompt.label || 'device').toLowerCase()]));
    } else if (prompt.kind === 'save_password' || prompt.kind === 'update_password') {
      const lead = prompt.kind === 'save_password' ? 'Save your password for ' : 'Update your password for ';
      children.push(h('p', { id: id + '-title', class: 'prompt-title' }, [lead, h('b', { text: origin }), '?']));
      if (prompt.username) children.push(h('p', { id: id + '-text', class: 'prompt-text', text: prompt.username }));
    } else {
      children.push(h('p', { id: id + '-title', class: 'prompt-title' }, [h('b', { text: origin }), prompt.kind === 'beforeunload' ? ' asks if you want to leave' : ' says']));
      if (prompt.message) children.push(h('p', { id: id + '-text', class: 'prompt-text', text: prompt.message }));
      if (prompt.kind === 'prompt') {
        field = h('input', { type: 'text', class: 'prompt-field', 'aria-label': 'Answer' });
        field.value = prompt.default || '';
        children.push(field);
      }
    }
    const buttons =
      prompt.kind === 'permission'
        ? [
            { label: 'Block', allow: false },
            { label: 'Allow ' + (prompt.label || 'access').toLowerCase(), allow: true },
          ]
        : DIALOG_BUTTONS[prompt.kind] || DIALOG_BUTTONS.alert;
    const answer = (allow, remember) => {
      const args = { prompt: prompt.id, allow };
      if (remember) args.remember = true;
      if (field && allow) args.text = field.value;
      fire('permission.respond', args);
    };
    const actions = h(
      'div',
      { class: 'prompt-actions' },
      buttons.map((b) => h('button', { class: 'btn small' + (b.primary && prompt.kind !== 'permission' ? ' primary' : ''), type: 'button', text: b.label, onclick: () => answer(b.allow, b.remember) })),
    );
    children.push(actions);
    const card = h('div', { class: 'prompt', role: 'alertdialog', 'aria-labelledby': id + '-title', 'aria-describedby': prompt.message || prompt.username ? id + '-text' : null, 'data-kind': prompt.kind }, children);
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
    fill(el.favorites, list.map((f) => {
        const label = f.title || Format.hostOf(f.url);
        const tile = h('button', { class: 'favorite', type: 'button', role: 'listitem', title: label, 'aria-label': 'Open ' + label, 'data-id': f.id }, [faviconNode(f.favicon, label)]);
        tile.addEventListener('click', () => fire('tab.open', { url: f.url, background: false }));
        tile.addEventListener('contextmenu', (event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, [
            { label: 'Open', icon: 'globe', run: () => fire('tab.open', { url: f.url, background: false }) },
            { label: 'Open in peek', icon: 'expand', run: () => fire('peek', { url: f.url }) },
            { label: 'Copy link', icon: 'link', run: () => copyText(f.url) },
            null,
            { label: 'Remove from favorites', icon: 'trash', danger: true, run: () => fire('favorite.remove', { favorite: f.id }) },
          ]);
        });
        return tile;
      }),
    );
  }

  function copyText(text) {
    if (root.navigator && root.navigator.clipboard && root.navigator.clipboard.writeText) {
      root.navigator.clipboard.writeText(text).then(() => toast('Link copied'), () => toast('Copy did not work', true));
    }
  }

  function renderTree() {
    if (ui.editing && doc.activeElement && doc.activeElement.classList.contains('rename')) return;
    const rows = Tree.flatten(ui.state, { editing: ui.editing });
    const agents = ui.state.agents || [];
    const activity = Agents.visible(ui.state);
    ui.rows = Diff.withSignatures(
      rows.map((row) => Object.assign({}, row, { visible: true, activity, agentsKey: agents.length })),
      null,
    );
    ui.rowList.apply(ui.rows);
    const tabs = ui.rows.filter((r) => r.kind === 'tab');
    setData(el.tree, 'state', tabs.length ? 'content' : 'empty');
    if (!el.treeEmpty) {
      el.treeEmpty = h('div', { class: 'empty tree-empty' }, [h('b', { text: 'No tabs in this Space yet' }), h('span', { text: 'Open a page to start.' }), h('button', { class: 'btn small', type: 'button', text: 'New tab', onclick: () => openPalette('', 'new_tab') })]);
      el.treeWrap.appendChild(el.treeEmpty);
    }
    setHidden(el.treeEmpty, tabs.length > 0);
  }

  function createRow(row) {
    const node = h('div', { class: 'row row-' + row.kind });
    node.dataset.key = row.key;
    return node;
  }

  function updateRow(node, row) {
    setAttr(node, 'class', 'row row-' + row.kind);
    setData(node, 'id', row.id);
    setData(node, 'kind', row.kind);
    if (row.kind === 'header') return renderHeader(node, row);
    if (row.kind === 'divider') return renderDivider(node);
    if (row.kind === 'folder') return renderFolder(node, row);
    return renderTabRow(node, row);
  }

  function renderHeader(node, row) {
    node.removeAttribute('role');
    node.replaceChildren(h('span', { class: 'section-label', text: row.name || 'Pinned' }), iconButton('folder', 'Create folder', () => newFolder('pinned'), { props: { class: 'icon-btn small' } }));
  }

  function renderDivider(node) {
    node.removeAttribute('role');
    node.replaceChildren(h('span', { class: 'section-label', text: 'Today' }), h('button', { class: 'section-action', type: 'button', text: 'Clear', title: 'Archive every tab in Today', onclick: () => fire('today.clear') }));
  }

  function renderFolder(node, row) {
    node.setAttribute('role', 'treeitem');
    node.setAttribute('aria-expanded', String(!row.collapsed));
    node.setAttribute('aria-level', String(row.depth + 1));
    node.style.setProperty('--depth', row.depth);
    node.dataset.color = row.color || '';
    node.tabIndex = -1;
    const name = row.editing
      ? h('input', { class: 'rename', type: 'text', 'aria-label': 'Folder name', value: row.name })
      : h('span', { class: 'title', text: row.name });
    const children = [
      h('span', { class: 'chevron', icon: 'chevron', 'aria-hidden': 'true' }),
      h('span', { class: 'folder-icon', icon: row.owner && row.owner !== 'user' ? 'agent' : 'folder', 'aria-hidden': 'true' }),
      name,
      row.owner && row.owner !== 'user' ? h('span', { class: 'visually-hidden', text: 'Agent group' }) : null,
      h('span', { class: 'count tabular', text: String(row.tabs) }),
    ];
    fill(node, children);
    if (row.editing) {
      root.setTimeout(() => {
        const input = node.querySelector('.rename');
        if (input) {
          input.focus();
          input.select();
        }
      }, 0);
    }
  }

  function renderTabRow(node, row) {
    const title = Format.displayTitle(row);
    const live = (ui.state.tabs || {})[row.id] || {};
    const asleep = live.state === 'asleep' && !row.active;
    const working = !!(row.agent && row.activity);
    const muteTip = row.muted ? 'Unmute tab' : tooltip('Mute tab', 'mute');
    const closeTip = tooltip('Close tab', 'tab.close');
    setAttr(node, 'role', 'treeitem');
    setAttr(node, 'aria-selected', String(!!row.active));
    setAttr(node, 'aria-level', String(row.depth + 1));
    setAttr(node, 'aria-label', title);
    setAttr(node, 'title', title);
    setStyle(node, '--depth', String(row.depth));
    if (node.tabIndex !== (row.active ? 0 : -1)) node.tabIndex = row.active ? 0 : -1;
    const look = JSON.stringify([row.favicon, Format.initials(title).slice(0, 1), working, row.audible, row.muted, asleep, row.drifted, muteTip, closeTip]);
    if (node.dataset.look === look) return setText(node.childNodes[1], title);
    node.dataset.look = look;
    const children = [faviconNode(row.favicon, title), h('span', { class: 'title', text: title })];
    if (working) children.push(h('span', { class: 'state', icon: 'agent', title: 'Agent working' }, [h('span', { class: 'visually-hidden', text: 'Agent working' })]));
    if (row.audible || row.muted) {
      children.push(
        h('button', {
          class: 'icon-btn small state-btn',
          type: 'button',
          'data-action': 'mute',
          'aria-label': row.muted ? 'Unmute tab' : 'Mute tab',
          title: muteTip,
          icon: row.muted ? 'muted' : 'speaker',
        }),
      );
    }
    if (asleep) children.push(h('span', { class: 'state', icon: 'moon', title: 'Sleeping' }, [h('span', { class: 'visually-hidden', text: 'Sleeping' })]));
    if (row.drifted) children.push(h('button', { class: 'icon-btn small', type: 'button', 'data-action': 'reset', 'aria-label': 'Go back to pinned page', title: 'Go back to pinned page', icon: 'reset' }));
    children.push(h('button', { class: 'icon-btn small close', type: 'button', 'data-action': 'close', 'aria-label': 'Close tab', title: closeTip, icon: 'close' }));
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
    ui.editing = null;
    const name = input.value.trim();
    const row = ui.rows.find((r) => r.id === id);
    if (id && name && row && name !== row.name) fire('folder.rename', { folder: id, name });
    renderTree();
  }

  function tabMenu(row) {
    const others = ((ui.state && ui.state.spaces) || []).filter((s) => s.id !== ui.state.active_space);
    const live = (ui.state.tabs || {})[row.id] || {};
    const pinned = row.section === 'pinned';
    const items = [
      { label: pinned ? 'Unpin tab' : 'Pin tab', icon: 'pin', keys: shortcutFor('tab.pin'), run: () => fire(pinned ? 'tab.unpin' : 'tab.pin', { tab: row.id }) },
      { label: 'Duplicate tab', icon: 'duplicate', keys: shortcutFor('tab.duplicate'), run: () => fire('tab.duplicate', { tab: row.id }) },
      { label: 'Add to favorites', icon: 'star', run: () => fire('favorite.add', { tab: row.id }) },
      { label: 'Open in split view', icon: 'split', run: () => splitWith(row.id), disabled: row.id === activeId() },
      { label: 'Open in peek', icon: 'expand', run: () => fire('peek', { tab: row.id }) },
      null,
      { label: 'Copy link', icon: 'link', keys: shortcutFor('tab.copy.url'), run: () => fire('tab.copy.url', { tab: row.id }) },
      { label: 'Copy as Markdown link', icon: 'link', keys: shortcutFor('tab.copy.markdown'), run: () => fire('tab.copy.markdown', { tab: row.id }) },
      { label: row.muted ? 'Unmute tab' : 'Mute tab', icon: row.muted ? 'speaker' : 'muted', keys: shortcutFor('mute'), run: () => fire('mute', { tab: row.id, muted: !row.muted }) },
      { label: live.keep_awake ? 'Let tab sleep' : 'Keep tab awake', icon: 'moon', run: () => fire('tab.keep.awake', { tab: row.id, state: live.keep_awake ? 'off' : 'on' }) },
      { label: 'Put tab to sleep', icon: 'moon', run: () => fire('tab.sleep', { tab: row.id }), disabled: live.state === 'asleep' },
    ];
    if (live.owner) {
      const takeover = Agents.takeoverItem(ui.state, row.id, live.owner);
      items.push(null, { label: takeover.label, icon: takeover.icon, run: () => fire(takeover.command, takeover.args) });
    }
    if (pinned) items.push({ label: 'Go back to pinned page', icon: 'reset', keys: shortcutFor('tab.reset'), run: () => fire('tab.reset', { tab: row.id }) });
    if (others.length) {
      items.push(null);
      for (const s of others) items.push({ label: 'Move to ' + s.name, icon: 'move', run: () => fire('tab.move', { tab: row.id, space: s.id }) });
    }
    items.push(null);
    items.push({ label: 'Archive tab', icon: 'archive', run: () => fire('tab.archive', { tab: row.id }) });
    items.push({ label: 'Close tab', icon: 'close', danger: true, keys: shortcutFor('tab.close'), run: () => fire('tab.close', { tab: row.id }) });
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
      items.push({ label: color[0].toUpperCase() + color.slice(1), swatch: color, checked: row.color === color, run: () => fire('folder.color', { folder: row.id, color }) });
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
    if (row.kind === 'tab') openMenu(event.clientX, event.clientY, tabMenu(row));
    else if (row.kind === 'folder') openMenu(event.clientX, event.clientY, folderMenu(row));
    else if (row.kind === 'header') openMenu(event.clientX, event.clientY, [{ label: 'Create folder', icon: 'folder', run: () => newFolder('pinned') }]);
    else openMenu(event.clientX, event.clientY, [{ label: 'Archive every tab in Today', icon: 'archive', run: () => fire('today.clear') }, { label: 'Put other tabs to sleep', icon: 'moon', run: () => fire('tabs.sleep.others') }]);
  }

  function openMenu(x, y, items, opener) {
    closeMenu();
    const nodes = [];
    for (const item of items) {
      if (!item) {
        if (nodes.length && nodes[nodes.length - 1].className !== 'menu-sep') nodes.push(h('div', { class: 'menu-sep', role: 'separator' }));
        continue;
      }
      const lead = item.swatch ? h('span', { class: 'swatch', 'data-color': item.swatch, 'aria-hidden': 'true' }) : item.icon ? Icons.icon(doc, item.icon) : h('span', { class: 'menu-gap' });
      const node = h(
        'button',
        {
          class: 'menu-item' + (item.danger ? ' danger' : ''),
          type: 'button',
          role: item.checked != null ? 'menuitemradio' : 'menuitem',
          'aria-checked': item.checked != null ? String(!!item.checked) : null,
          'aria-disabled': item.disabled ? 'true' : null,
          tabindex: '-1',
        },
        [lead, h('span', { class: 'menu-label', text: item.label }), item.checked ? Icons.icon(doc, 'check') : null, item.keys ? h('kbd', { text: item.keys }) : null],
      );
      node.addEventListener('click', () => {
        if (item.disabled) return;
        closeMenu();
        item.run();
      });
      nodes.push(node);
    }
    if (nodes.length && nodes[nodes.length - 1].className === 'menu-sep') nodes.pop();
    fill(el.menu, nodes);
    el.menu.hidden = false;
    const width = el.menu.offsetWidth;
    const left = Math.max(4, Math.min(x, ui.viewport.width - width - 4));
    const top = Math.max(4, Math.min(y, ui.viewport.height - el.menu.offsetHeight - 4));
    el.menu.style.left = left + 'px';
    el.menu.style.top = top + 'px';
    const sidebarRight = ui.layout && ui.layout.mode !== 'hidden' && ui.layout.side === 'left' ? ui.layout.sidebarWidth : 0;
    const spills = left + width > sidebarRight || (ui.layout && ui.layout.side === 'right');
    ui.menu = { overlay: spills, opener: opener || doc.activeElement };
    const first = el.menu.querySelector('.menu-item:not([aria-disabled])');
    if (first) first.focus();
    relayout();
  }

  function closeMenu() {
    if (!ui.menu) return;
    const opener = ui.menu.opener;
    ui.menu = null;
    el.menu.hidden = true;
    el.menu.replaceChildren();
    relayout();
    if (opener && opener.focus && doc.contains(opener)) opener.focus();
  }

  function menuKey(event) {
    const items = Array.from(el.menu.querySelectorAll('.menu-item:not([aria-disabled])'));
    const index = items.indexOf(doc.activeElement);
    if (event.key === 'Escape') {
      event.preventDefault();
      closeMenu();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const next = items[(index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length];
      if (next) next.focus();
    } else if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault();
      const next = event.key === 'Home' ? items[0] : items[items.length - 1];
      if (next) next.focus();
    }
  }

  function beginPointer(event) {
    if (event.button !== 0 || event.target.closest('button, input')) return;
    const row = rowOf(event);
    if (!row || row.kind !== 'tab') return;
    ui.drag = { row, x: event.clientX, y: event.clientY, moved: false, target: null };
  }

  function movePointer(event) {
    const drag = ui.drag;
    if (!drag) return;
    if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < DRAG_SLOP) return;
    if (!drag.moved) {
      drag.moved = true;
      el.app.classList.add('dragging');
      const node = el.tree.querySelector('[data-key="' + drag.row.key + '"]');
      if (node) node.classList.add('drag-source');
    }
    drag.target = dropAt(event.clientX, event.clientY);
    showDropHint(drag.target);
  }

  function dropAt(x, y) {
    const hit = doc.elementFromPoint(x, y);
    if (!hit) return null;
    const spaceButton = hit.closest('.space-btn');
    if (spaceButton) return { kind: 'space', space: spaceButton.dataset.id, node: spaceButton };
    if (hit.closest('.favorites')) return { kind: 'favorite', node: el.favorites };
    const node = hit.closest('.row');
    if (!node && hit.closest('.tree-wrap')) {
      return { kind: 'tree', target: Tree.dropTarget(ui.rows, ui.drag.row, ui.rows.length, 0) };
    }
    if (!node) return null;
    const index = ui.rows.findIndex((r) => r.key === node.dataset.key);
    const rect = node.getBoundingClientRect();
    const target = Tree.dropTarget(ui.rows, ui.drag.row, index, (y - rect.top) / Math.max(1, rect.height));
    return target ? { kind: 'tree', target } : null;
  }

  function showDropHint(found) {
    el.app.querySelectorAll('.drop-top, .drop-bottom, .drop-inside').forEach((n) => n.classList.remove('drop-top', 'drop-bottom', 'drop-inside'));
    if (!found) return;
    if (found.node) return found.node.classList.add('drop-inside');
    const hint = found.target && found.target.hint;
    if (!hint || !ui.rows[hint.row]) return;
    const node = el.tree.querySelector('[data-key="' + ui.rows[hint.row].key + '"]');
    if (node) node.classList.add('drop-' + hint.edge);
  }

  function endPointer() {
    const drag = ui.drag;
    ui.drag = null;
    if (!drag || !drag.moved) return;
    ui.suppressClick = true;
    el.app.classList.remove('dragging');
    showDropHint(null);
    el.tree.querySelectorAll('.drag-source').forEach((n) => n.classList.remove('drag-source'));
    const found = drag.target;
    if (found && found.kind === 'space') fire('tab.move', { tab: drag.row.id, space: found.space });
    else if (found && found.kind === 'favorite') fire('favorite.add', { tab: drag.row.id });
    else if (found && found.kind === 'tree' && found.target) {
      const t = found.target;
      const args = { tab: drag.row.id, section: t.section, index: t.index };
      if (t.folder) args.folder = t.folder;
      fire('tab.move', args);
    }
    schedule();
  }

  function renderAgents() {
    const list = Agents.visible(ui.state) ? Agents.summaries(ui.state) : [];
    const key = JSON.stringify(list);
    if (el.agents.dataset.key === key) return;
    el.agents.dataset.key = key;
    el.agents.hidden = !list.length;
    if (!list.length) return el.agents.replaceChildren();
    el.agents.replaceChildren(
      h('div', { class: 'section-row' }, [h('span', { class: 'section-label', text: 'Agents' }), h('button', { class: 'section-action danger', type: 'button', text: 'Stop all', onclick: () => fire('agents.stop', { all: true }) })]),
      ...list.map((agent) =>
        h('div', { class: 'agent-row' }, [
          h('span', { class: 'agent-icon', icon: 'agent', 'aria-hidden': 'true' }),
          h('span', { class: 'agent-text' }, [h('span', { class: 'title', text: agent.name }), h('span', { class: 'caption tabular', text: agent.working ? 'Working, ' + agent.caption : agent.caption })]),
          agent.tabs.length ? iconButton('expand', 'Peek at agent tab', () => fire('peek', { tab: agent.current || agent.tabs[agent.tabs.length - 1] }), { props: { class: 'icon-btn small' } }) : null,
          agent.paused
            ? iconButton('play', 'Resume agent', () => fire('agents.resume', { id: agent.id }), { props: { class: 'icon-btn small' } })
            : iconButton('pause', 'Pause agent', () => fire('agents.pause', { id: agent.id }), { props: { class: 'icon-btn small' } }),
          iconButton('stop', 'Stop agent', () => fire('agents.stop', { id: agent.id }), { props: { class: 'icon-btn small' } }),
        ]),
      ),
    );
  }

  function renderSpaces() {
    const list = (ui.state && ui.state.spaces) || [];
    const key = JSON.stringify(list.map((s) => [s.id, s.name, s.icon, s.theme, s.id === ui.state.active_space]));
    if (el.spaces.dataset.key === key) return;
    el.spaces.dataset.key = key;
    fill(el.spaces, list.map((s) => {
        const current = s.id === ui.state.active_space;
        const button = h('button', { class: 'space-btn', type: 'button', 'data-id': s.id, 'aria-label': s.name, title: s.name, 'aria-current': current ? 'true' : null, tabindex: current ? '0' : '-1' }, [
          h('span', { class: 'space-glyph', text: (s.icon || Format.initials(s.name)).slice(0, 2) }),
        ]);
        button.style.setProperty('--space-color', Theme.themeVars(s.theme)['--space-color']);
        button.addEventListener('click', () => fire('space.switch', { space: s.id }));
        return button;
      }),
    );
  }

  function toggleDownloads(force) {
    const open = force == null ? !ui.downloadsOpen : !!force;
    if (open === ui.downloadsOpen) return;
    ui.downloadsOpen = open;
    el.downloads.hidden = !open;
    el.downloadsButton.setAttribute('aria-expanded', String(open));
    renderDownloads(true);
    if (open) {
      const first = el.downloads.querySelector('button');
      if (first) first.focus();
    } else {
      el.downloadsButton.focus();
    }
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
    const key = JSON.stringify(list);
    if (!forced && el.downloads.dataset.key === key) return;
    el.downloads.dataset.key = key;
    const now = Date.now();
    const head = h('div', { class: 'popover-head' }, [h('span', { class: 'section-label', text: 'Downloads' }), list.length ? h('button', { class: 'section-action', type: 'button', text: 'Clear list', onclick: () => fire('downloads.clear') }) : null]);
    if (!list.length) {
      el.downloads.dataset.state = 'empty';
      return el.downloads.replaceChildren(head, h('div', { class: 'empty' }, [h('b', { text: 'No downloads yet' }), h('span', { text: 'Files you download show up here.' }), h('button', { class: 'btn small', type: 'button', text: 'Show history', onclick: () => fire('library.show') })]));
    }
    el.downloads.dataset.state = 'content';
    const rows = list.slice(0, 20).map((d) => {
      const actions = [];
      if (d.state === 'done') {
        actions.push(iconButton('globe', 'Open ' + d.name, () => fire('download.open', { download: d.download }), { props: { class: 'icon-btn small' } }));
        actions.push(iconButton('folderopen', 'Show in folder', () => fire('download.reveal', { download: d.download }), { props: { class: 'icon-btn small' } }));
      }
      if (d.state === 'failed') actions.push(iconButton('reload', 'Retry download', () => fire('download.retry', { download: d.download }), { props: { class: 'icon-btn small' } }));
      const fraction = Format.fraction(d.received, d.total);
      return h('div', { class: 'download', 'data-state': d.state }, [
        h('span', { class: 'download-icon', icon: d.state === 'failed' ? 'warning' : 'file', 'aria-hidden': 'true' }),
        h('span', { class: 'download-text' }, [
          h('span', { class: 'title', title: d.name, text: Format.middle(d.name, 34) }),
          d.state === 'in_progress' ? h('progress', { max: '1', value: fraction == null ? null : String(fraction), 'aria-label': 'Downloading ' + d.name }) : null,
          h('span', { class: 'caption tabular', text: (d.state === 'failed' ? 'Failed: ' : '') + Format.downloadCaption(d, now) }),
        ]),
        h('span', { class: 'download-actions' }, actions),
      ]);
    });
    el.downloads.replaceChildren(head, h('div', { class: 'download-list' }, rows));
  }

  function renderFind() {
    const tab = activeId();
    if (ui.find.open && ui.find.tab !== tab) closeFind(true);
    const search = ui.find.tab && ui.state && ui.state.find ? ui.state.find[ui.find.tab] : null;
    setHidden(el.findBar, !ui.find.open);
    if (!ui.find.open) return;
    if (!search || !el.findField.value) {
      el.findCount.textContent = '';
      el.findCount.dataset.none = 'false';
      return;
    }
    el.findCount.textContent = search.total ? search.current + ' of ' + search.total : 'No matches';
    el.findCount.dataset.none = String(!search.total);
  }

  function openFind(tab) {
    const id = tab || activeId();
    if (!id) return;
    ui.find.open = true;
    ui.find.tab = id;
    const search = ui.state && ui.state.find ? ui.state.find[id] : null;
    if (search && !el.findField.value) el.findField.value = search.text;
    renderFind();
    relayout();
    el.findField.focus();
    el.findField.select();
  }

  function closeFind(silent) {
    if (!ui.find.open) return;
    const tab = ui.find.tab;
    ui.find.open = false;
    ui.find.tab = null;
    root.clearTimeout(ui.find.timer);
    el.findBar.hidden = true;
    if (tab && !silent) fire('find.close', { tab });
    relayout();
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
    el.agentBar.replaceChildren(
      h('span', { class: 'agent-icon', icon: 'agent', 'aria-hidden': 'true' }),
      h('span', { class: 'agent-bar-text', text: 'Agent is using this tab' }),
      h('span', { class: 'agent-bar-name', text: driver.name }),
      h('button', { class: 'btn small', type: 'button', text: 'View steps', onclick: () => fire('agents.show', {}) }),
      driver.paused
        ? h('button', { class: 'btn small', type: 'button', text: 'Resume', onclick: () => fire('agents.resume', { id: driver.id }) })
        : h('button', { class: 'btn small', type: 'button', text: 'Take over', onclick: () => fire('agents.take.over', { tab }) }),
      h('button', { class: 'btn small danger', type: 'button', text: 'Stop', onclick: () => fire('agents.stop', { id: driver.id }) }),
    );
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
    if (el.peek.dataset.key !== key) {
      el.peek.dataset.key = key;
      el.peek.hidden = !info;
      if (info) {
        el.peek.dataset.mode = info.mode;
        el.peek.replaceChildren(
          h('div', { class: 'peek-head' }, [
            h('span', { class: 'peek-host', text: Format.hostOf(info.tab.url) || Format.displayTitle(info.tab) }),
            iconButton('expand', 'Open in new tab', () => fire('peek.expand'), { command: 'peek.expand', props: { class: 'icon-btn small' } }),
            info.mode === 'panel' ? iconButton('split', 'Open in split view', () => peekToSplit(), { props: { class: 'icon-btn small' } }) : null,
            iconButton('close', 'Close peek', () => fire('peek.close'), { command: 'peek.close', props: { class: 'icon-btn small' } }),
          ]),
        );
        if (!wasOpen) ui.peekOpener = doc.activeElement;
      } else if (wasOpen && ui.peekOpener && ui.peekOpener.focus && doc.contains(ui.peekOpener)) {
        ui.peekOpener.focus();
      }
    }
    setHidden(el.backdrop, !((info && info.mode === 'panel') || ui.palette.open || (ui.layout && ui.layout.mode === 'overlay')));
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

  function openPalette(query, mode) {
    ui.palette.mode = mode || 'new_tab';
    ui.palette.opener = ui.palette.open ? ui.palette.opener : doc.activeElement;
    ui.palette.open = true;
    ui.palette.history = [];
    el.palette.hidden = false;
    el.palette.dataset.mode = ui.palette.mode;
    const tab = activeTab();
    let value = query || '';
    if (!value && ui.palette.mode === 'current' && tab) value = tab.url || '';
    el.paletteField.value = value;
    el.paletteField.placeholder = ui.palette.mode === 'move' ? 'Move tab to a Space' : ui.palette.mode === 'current' ? 'Search or enter address' : 'Search tabs, history or commands';
    queryPalette();
    relayout();
    el.paletteField.focus();
    el.paletteField.select();
  }

  function closePalette() {
    if (!ui.palette.open) return;
    ui.palette.open = false;
    el.palette.hidden = true;
    root.clearTimeout(ui.palette.timer);
    relayout();
    renderPeek();
    const opener = ui.palette.opener;
    ui.palette.opener = null;
    if (opener && opener.focus && doc.contains(opener) && opener !== doc.body) opener.focus();
  }

  function queryPalette() {
    const query = el.paletteField.value;
    ui.palette.query = query;
    ui.palette.selected = 0;
    el.paletteClear.hidden = !query;
    refreshPalette();
    root.clearTimeout(ui.palette.timer);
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
    const model = Palette.build({ state: ui.state, query: ui.palette.query, mode: ui.palette.mode, tab: activeId(), commands: ui.commands, history: ui.palette.history });
    const chosen = ui.palette.selected > 0 && ui.palette.model.flat[ui.palette.selected];
    ui.palette.model = model;
    ui.palette.selected = Math.max(0, chosen ? model.flat.findIndex((item) => item.id === chosen.id) : 0);
    renderPaletteList();
  }

  function renderPaletteList() {
    const model = ui.palette.model;
    const query = ui.palette.query.trim();
    if (!model.flat.length) {
      el.paletteList.dataset.state = 'empty';
      el.paletteField.removeAttribute('aria-activedescendant');
      if (!query) return el.paletteList.replaceChildren();
      return el.paletteList.replaceChildren(
        h('div', { class: 'empty palette-empty' }, [
          h('span', { text: 'No results for "' + query + '"' }),
          h('button', {
            class: 'btn small',
            type: 'button',
            text: 'Clear search',
            onclick: () => {
              el.paletteField.value = '';
              queryPalette();
              el.paletteField.focus();
            },
          }),
        ]),
      );
    }
    el.paletteList.dataset.state = 'content';
    let index = 0;
    const children = [];
    for (const group of model.groups) {
      const label = 'group-' + group.kind;
      children.push(h('div', { class: 'palette-group-label', id: label, role: 'presentation', text: group.title }));
      for (const item of group.items) {
        children.push(resultNode(item, index));
        index += 1;
      }
    }
    fill(el.paletteList, children);
    markSelection();
  }

  function resultNode(item, index) {
    const title = h('span', { class: 'title' }, Palette.segments(item.title, item.matches).map((s) => (s.match ? h('mark', { text: s.text }) : doc.createTextNode(s.text))));
    const lead = item.favicon ? faviconNode(item.favicon, item.title) : Icons.icon(doc, item.icon || 'globe');
    const node = h('div', { class: 'result', role: 'option', id: 'result-' + index, 'aria-selected': 'false' }, [
      lead,
      h('span', { class: 'result-text' }, [title, item.subtitle ? h('span', { class: 'subtitle', text: item.subtitle }) : null]),
      item.shortcut ? h('kbd', { text: chord(item.shortcut) }) : null,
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
    closePalette();
    if (item.command === 'find.in.page') return openFind();
    if (item.command === 'palette.open') return openPalette('', (item.args && item.args.mode) || 'new_tab');
    fire(item.command, item.args);
  }

  function toast(text, error) {
    if (!text) return;
    const entry = { id: Math.random().toString(36).slice(2), text: String(text), error: !!error };
    ui.toasts = [entry];
    renderToasts();
    relayout();
    entry.timer = root.setTimeout(() => dismissToast(entry.id), TOAST_MS);
  }

  function dismissToast(id) {
    const before = ui.toasts.length;
    ui.toasts = ui.toasts.filter((t) => t.id !== id);
    if (ui.toasts.length === before) return;
    renderToasts();
    relayout();
  }

  function renderToasts() {
    fill(el.toastBox, ui.toasts.map((t) => {
        const node = h('div', { class: 'toast' + (t.error ? ' error' : ''), role: t.error ? 'alert' : 'status' }, [t.error ? Icons.icon(doc, 'warning') : null, h('span', { text: t.text })]);
        node.addEventListener('pointerenter', () => root.clearTimeout(t.timer));
        node.addEventListener('pointerleave', () => (t.timer = root.setTimeout(() => dismissToast(t.id), TOAST_MS)));
        return node;
      }),
    );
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
    const lane = quick ? QUICK_BAR : ui.find.open || !el.agentBar.hidden ? TOP_LANE : 0;
    const foot = ui.toasts.length ? FOOT_LANE : 0;
    const framed = !quick && appearance().page_frame !== false;
    const radius = framed && ui.state.platform !== 'windows' ? PAGE_RADIUS : 0;
    const look = quick ? Object.assign({}, appearance(), { sidebar_hidden: true }) : appearance();
    const layout = Layout.compute({ width: ui.viewport.width, height: ui.viewport.height, appearance: look, revealed: ui.revealed && !quick, sidebarWidth: ui.localWidth, framed, lane, foot });
    const slide = Layout.slides(ui.layout, layout) ? slideMs() : 0;
    ui.layout = layout;
    const c = layout.content;
    setStyle(el.app, '--sidebar-w', layout.sidebarWidth + 'px');
    setStyle(el.app, '--content-x', c.x + 'px');
    setStyle(el.app, '--content-w', c.width + 'px');
    setStyle(el.app, '--frame', layout.frame + 'px');
    setStyle(el.app, '--page-radius', radius + 'px');
    setStyle(el.app, '--lane-h', lane + 'px');
    setStyle(el.app, '--foot-h', foot + 'px');
    setData(el.app, 'sidebar', quick ? 'hidden' : layout.mode);
    setData(el.app, 'side', layout.side);
    setData(el.app, 'empty', String(!activeId()));
    setData(el.app, 'framed', String(framed));
    setData(el.app, 'layered', String(ui.state.platform !== 'windows'));
    renderPanes(c);
    const info = peekInfo();
    let peek = null;
    if (info) {
      const frame = Layout.peekFrame(ui.viewport.width, ui.viewport.height, info.mode);
      setStyle(el.app, '--peek-x', frame.card.x + 'px');
      setStyle(el.app, '--peek-y', frame.card.y + 'px');
      setStyle(el.app, '--peek-w', frame.card.width + 'px');
      setStyle(el.app, '--peek-h', frame.card.height + 'px');
      peek = frame.web;
    }
    const overlay = ui.palette.open || !!(ui.menu && ui.menu.overlay);
    setHidden(el.backdrop, !((info && info.mode === 'panel') || ui.palette.open || layout.mode === 'overlay'));
    const message = Layout.message(layout, overlay, peek, slide, radius, quick ? 0 : Layout.buttons(layout, ui.viewport.width));
    if (!Layout.sameMessage(message, ui.sent)) {
      ui.sent = message;
      bridge.send(message);
    }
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
    const width = ui.localWidth || appearance().sidebar_width || Layout.DEFAULT_SIDEBAR;
    const sign = appearance().sidebar_side === 'right' ? -1 : 1;
    el.app.classList.add('resizing');
    const move = (e) => {
      ui.localWidth = Layout.clampSidebarWidth(width + (e.clientX - start) * sign);
      relayout();
    };
    const up = () => {
      root.removeEventListener('pointermove', move);
      root.removeEventListener('pointerup', up);
      el.app.classList.remove('resizing');
      if (ui.localWidth != null) fire('settings.set', { key: 'appearance.sidebar_width', value: ui.localWidth });
    };
    root.addEventListener('pointermove', move);
    root.addEventListener('pointerup', up);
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
    if (event.target.classList.contains('rename')) {
      if (event.key === 'Enter') {
        event.preventDefault();
        commitRename(event.target);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        ui.editing = null;
        renderTree();
      }
      return;
    }
    const nodes = Array.from(el.tree.querySelectorAll('[role="treeitem"]'));
    const index = nodes.indexOf(doc.activeElement);
    if (index === -1) return;
    const row = ui.rows.find((r) => r.key === nodes[index].dataset.key);
    let next = null;
    if (event.key === 'ArrowDown') next = nodes[index + 1];
    else if (event.key === 'ArrowUp') next = nodes[index - 1];
    else if (event.key === 'Home') next = nodes[0];
    else if (event.key === 'End') next = nodes[nodes.length - 1];
    else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (row && row.kind === 'tab') fire('tab.show', { tab: row.id });
      else if (row && row.kind === 'folder') fire('folder.collapse', { folder: row.id, collapsed: !row.collapsed });
      return;
    } else if ((event.key === 'ArrowLeft' || event.key === 'ArrowRight') && row && row.kind === 'folder') {
      event.preventDefault();
      fire('folder.collapse', { folder: row.id, collapsed: event.key === 'ArrowLeft' });
      return;
    } else if ((event.key === 'Delete' || event.key === 'Backspace') && row && row.kind === 'tab') {
      event.preventDefault();
      fire('tab.close', { tab: row.id });
      return;
    } else if (event.key === 'F2' && row && row.kind === 'folder') {
      event.preventDefault();
      startRename(row.id);
      return;
    }
    if (next) {
      event.preventDefault();
      nodes.forEach((n) => (n.tabIndex = -1));
      next.tabIndex = 0;
      next.focus();
    }
  }

  function focusSidebar() {
    if (ui.layout && ui.layout.mode === 'hidden') {
      ui.revealed = true;
      relayout();
    }
    const target = el.tree.querySelector('[aria-selected="true"]') || el.tree.querySelector('[role="treeitem"]') || el.urlInput;
    if (target) target.focus();
  }

  function onKey(event) {
    if (ui.menu) return menuKey(event);
    if (event.key !== 'Escape') return;
    if (ui.palette.open) return;
    if (ui.downloadsOpen) return toggleDownloads(false);
    if (ui.find.open && el.findBar.contains(doc.activeElement)) return closeFind();
    if (peekInfo()) return fire('peek.close');
    if (ui.revealed) {
      ui.revealed = false;
      relayout();
    }
  }

  function wire() {
    el.tree.addEventListener('click', onTreeClick);
    el.tree.addEventListener('dblclick', (event) => {
      const row = rowOf(event);
      if (row && row.kind === 'folder' && !event.target.closest('input')) startRename(row.id);
    });
    el.tree.addEventListener('auxclick', (event) => {
      const row = rowOf(event);
      if (event.button === 1 && row && row.kind === 'tab') fire('tab.close', { tab: row.id });
    });
    el.tree.addEventListener('contextmenu', onTreeContext);
    el.tree.addEventListener('keydown', treeKey);
    el.tree.addEventListener('focusout', (event) => {
      if (event.target.classList && event.target.classList.contains('rename')) commitRename(event.target);
    });
    el.tree.addEventListener('pointerdown', beginPointer);
    root.addEventListener('pointermove', movePointer);
    root.addEventListener('pointerup', endPointer);
    root.addEventListener('pointercancel', endPointer);
    el.sidebar.addEventListener('wheel', onWheel, { passive: true });
    el.resizer.addEventListener('pointerdown', beginResize);
    el.urlInput.addEventListener('focus', beginUrlEdit);
    el.urlInput.addEventListener('blur', endUrlEdit);
    el.urlInput.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        submitUrl();
      } else if (event.key === 'Escape') {
        event.preventDefault();
        const tab = activeTab();
        const full = (tab && tab.url) || '';
        if (el.urlInput.value !== full) {
          el.urlInput.value = full;
          el.urlInput.select();
        } else {
          el.urlInput.blur();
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
        if (el.findField.value) {
          el.findField.value = '';
          findQuery();
        } else {
          closeFind();
        }
      }
    });
    el.backdrop.addEventListener('pointerdown', () => {
      if (ui.palette.open) closePalette();
      else if (peekInfo()) fire('peek.close');
      else if (ui.revealed) {
        ui.revealed = false;
        relayout();
      }
    });
    doc.addEventListener('pointerdown', (event) => {
      if (ui.menu && !event.target.closest('.menu')) closeMenu();
      if (ui.downloadsOpen && !event.target.closest('.downloads') && !event.target.closest('.sidebar-foot')) toggleDownloads(false);
    });
    doc.addEventListener('keydown', onKey);
    root.addEventListener('resize', () => {
      ui.viewport = { width: root.innerWidth, height: root.innerHeight };
      closeMenu();
      relayout();
    });
    root.addEventListener('blur', () => closeMenu());
    bridge.on('state', (message) => {
      const before = ui.state ? !!appearance().sidebar_hidden : null;
      ui.state = message.state;
      const after = !!appearance().sidebar_hidden;
      if (before !== null && before !== after && ui.viewport.width < Layout.NARROW) ui.revealed = !after;
      else if (before !== after && after) ui.revealed = false;
      schedule();
    });
    bridge.on('commands', (message) => {
      ui.commands = Array.isArray(message.commands) ? message.commands : [];
      if (ui.palette.open) refreshPalette();
    });
    bridge.on('toast', (message) => toast(message.text || message.message, !!message.error));
    bridge.on('palette', (message) => openPalette(message.query || '', message.mode || 'new_tab'));
    bridge.on('find', (message) => openFind(message.tab));
    bridge.on('downloads', () => toggleDownloads(true));
    bridge.on('focus', (message) => {
      if (message.target === 'sidebar') focusSidebar();
    });
  }

  function start() {
    build();
    wire();
    bridge.send({ type: 'ready' });
  }

  root.OrbChrome = { start, openPalette, openFind, toast, promptCard, updateRow, ui };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
