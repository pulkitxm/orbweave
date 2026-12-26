(function (root) {
  'use strict';

  const params = new URLSearchParams(root.location.search);
  const options = {
    dark: params.has('dark'),
    light: params.has('light'),
    hidden: params.has('hidden'),
    right: params.has('right'),
    prompts: params.has('prompts'),
    many: params.has('many') ? Number(params.get('many')) || 2000 : 0,
  };
  const state = root.MockState.state(options);
  const log = [];
  const listeners = [];

  const COMMANDS = [
    { id: 'sidebar.toggle', title: 'Toggle sidebar', summary: 'Hide or show the sidebar', shortcut: 'Cmd+S' },
    { id: 'tab.reopen', title: 'Reopen closed tab', summary: 'Bring back the last closed tab', shortcut: 'Cmd+Shift+T' },
    { id: 'tab.copy.url', title: 'Copy URL', summary: 'Copy the address of the current tab', shortcut: 'Cmd+Shift+C' },
    { id: 'settings.show', title: 'Open settings', summary: 'Show the settings page', shortcut: 'Cmd+,' },
    { id: 'library.show', title: 'Show library', summary: 'History, downloads and archived tabs', shortcut: 'Cmd+Y' },
    { id: 'find.in.page', title: 'Find in page', summary: 'Search the text of this page', shortcut: 'Cmd+F' },
    { id: 'tabs.sleep.others', title: 'Sleep other tabs', summary: 'Free memory from tabs you are not using' },
  ];
  const HISTORY = [
    { title: 'Orb-weaver spider - Wiki', url: 'https://wiki.example.org/wiki/Orb-weaver_spider', space: 's_personal', last_ms: Date.now() - 3600000, visits: 3 },
    { title: 'Rust 2024 edition guide', url: 'https://docs.example.dev/edition-guide', space: 's_work', last_ms: Date.now() - 7200000, visits: 9 },
    { title: 'WKWebView reference', url: 'https://developer.example.com/wkwebview', space: 's_work', last_ms: Date.now() - 86400000, visits: 2 },
    { title: 'Lisbon weather in March', url: 'https://weather.example.com/lisbon', space: 's_trip', last_ms: Date.now() - 3 * 86400000, visits: 1 },
  ];

  function allTabs() {
    const out = [];
    const walk = (nodes, space) => nodes.forEach((n) => (n.type === 'folder' ? walk(n.children, space) : out.push({ node: n, space })));
    state.spaces.forEach((s) => {
      walk(s.pinned, s);
      walk(s.today, s);
    });
    return out;
  }

  function lists(space) {
    return [space.pinned, space.today];
  }

  function take(id) {
    const from = (nodes) => {
      const i = nodes.findIndex((n) => n.id === id);
      if (i !== -1) return nodes.splice(i, 1)[0];
      for (const n of nodes) if (n.type === 'folder') {
        const got = from(n.children);
        if (got) return got;
      }
      return null;
    };
    for (const s of state.spaces) for (const l of lists(s)) {
      const got = from(l);
      if (got) return { node: got, space: s };
    }
    return null;
  }

  function find(id) {
    for (const t of allTabs()) if (t.node.id === id) return t;
    let folder = null;
    const walk = (nodes) => nodes.forEach((n) => {
      if (n.type === 'folder') {
        if (n.id === id) folder = n;
        walk(n.children);
      }
    });
    state.spaces.forEach((s) => lists(s).forEach(walk));
    return folder ? { node: folder } : null;
  }

  function move(args) {
    const target = state.spaces.find((s) => s.id === args.space);
    if (!target) return false;
    const taken = take(args.id);
    if (!taken) return false;
    let list = args.section === 'pinned' ? target.pinned : target.today;
    if (args.folder) list = find(args.folder).node.children;
    const at = args.index == null ? list.length : Math.min(args.index, list.length);
    if (taken.node.type === 'tab') taken.node.pinned_url = args.section === 'pinned' ? taken.node.pinned_url || taken.node.url : null;
    list.splice(at, 0, taken.node);
    return true;
  }

  function setPath(key, value) {
    const parts = key.split('.');
    let at = state.settings;
    while (parts.length > 1) at = at[parts.shift()];
    at[parts[0]] = value;
  }

  function active() {
    return state.spaces.find((s) => s.id === state.active_space);
  }

  function toast(text) {
    setTimeout(() => deliver({ type: 'toast', text }), 30);
  }

  function handle(command, args) {
    const s = active();
    switch (command) {
      case 'history.search': {
        const q = (args.query || '').toLowerCase();
        return { entries: HISTORY.filter((h) => !q || (h.title + ' ' + h.url).toLowerCase().includes(q)) };
      }
      case 'reading.list':
        return { entries: HISTORY.slice(1, 3).map((entry, at) => ({ item: 'r' + at, url: entry.url, title: entry.title, space: entry.space, added_ms: entry.last_ms, read: at === 1 && !args.unread })) };
      case 'tabs.list':
        return { tabs: allTabs().map(({ node, space }) => Object.assign({ tab: node.id, title: node.title, url: node.url, space: space.id, sleeping: false }, state.tabs[node.id])) };
      case 'import.list':
        return {
          sources: [
            { browser: 'arc', profile: 'Default', path: '/x/StorableSidebar.json' },
            { browser: 'chrome', profile: 'Default', path: '/x/Default/Bookmarks' },
            { browser: 'chrome', profile: 'Profile 1', path: '/x/Profile 1/Bookmarks' },
            { browser: 'firefox', profile: 'abc123.default-release', path: '/x/b.jsonlz4' },
          ],
        };
      case 'import.chrome':
        throw new Error('import: could not read /x/Default/Bookmarks: Permission denied (os error 13)');
      case 'import.arc':
        return {
          browser: 'arc',
          profile: 'Default',
          dryRun: args.dryRun,
          links: 74,
          favorites: 6,
          spaces: [
            { space: 's1', name: 'Work', icon: '\u{1f4bc}', color: '#2f9e8f', links: 41, pinnedLinks: 29, folders: 5, todayLinks: 12, created: false },
            { space: 's2', name: 'Research', icon: '\u{1f52d}', color: '#d9480f', links: 21, pinnedLinks: 21, folders: 3, todayLinks: 0, created: true },
            { space: 's3', name: 'Lisbon trip', icon: '', color: '#7c6cf2', links: 6, pinnedLinks: 4, folders: 0, todayLinks: 2, created: true },
          ],
        };
      case 'perf.metrics':
        return { memory_bytes: 4e7 + args.tab.length * 13e6, cpu_ms: Date.now() % 5000 };
      case 'archive.search':
        return { entries: state.archive };
      case 'tab.show': {
        const hit = find(args.tab);
        if (hit && hit.space) {
          state.active_space = hit.space.id;
          hit.space.active_tab = args.tab;
          state.window.active_tab = args.tab;
          state.window.shown = [args.tab];
        }
        return { tab: args.tab };
      }
      case 'tab.close': {
        const taken = take(args.tab);
        if (taken && taken.space.active_tab === args.tab) taken.space.active_tab = null;
        return {};
      }
      case 'tab.move': {
        const hit = find(args.tab);
        const space = args.space || (hit && hit.space && hit.space.id) || s.id;
        return { moved: move({ id: args.tab, space, section: args.section || 'today', folder: args.folder || null, index: args.index }) };
      }
      case 'tab.pin':
      case 'tab.unpin':
        return { moved: move({ id: args.tab, space: s.id, section: command === 'tab.pin' ? 'pinned' : 'today', folder: null, index: command === 'tab.pin' ? null : 0 }) };
      case 'mute':
        state.tabs[args.tab] = Object.assign({}, state.tabs[args.tab], { muted: args.muted });
        return {};
      case 'folder.collapse':
        find(args.folder).node.collapsed = args.collapsed;
        return {};
      case 'folder.rename':
        find(args.folder).node.name = args.name;
        return {};
      case 'folder.color':
        find(args.folder).node.color = args.color;
        return {};
      case 'folder.create': {
        const folder = { type: 'folder', id: 'f' + Date.now(), name: args.name || 'New folder', collapsed: false, children: [] };
        s.pinned.push(folder);
        return { folder: folder.id, name: folder.name, collapsed: false, tabs: [] };
      }
      case 'space.switch':
        state.active_space = args.space;
        return {};
      case 'settings.set':
        setPath(args.key, args.value);
        return {};
      case 'sidebar.toggle':
        state.settings.appearance.sidebar_hidden = !state.settings.appearance.sidebar_hidden;
        return {};
      case 'tab.copy.url':
        toast('Link copied');
        return {};
      case 'find.in.page':
        state.find[args.tab] = { text: args.text, current: args.text.length > 6 ? 0 : 3, total: args.text.length > 6 ? 0 : 12 };
        return {};
      case 'find.next':
      case 'find.previous': {
        const f = state.find[args.tab];
        if (f && f.total) f.current = command === 'find.next' ? (f.current % f.total) + 1 : ((f.current + f.total - 2) % f.total) + 1;
        return {};
      }
      case 'find.close':
        delete state.find[args.tab];
        return {};
      case 'peek':
        state.window.peek = args.tab || 't_peek';
        state.window.peek_mode = args.mode || 'panel';
        return {};
      case 'peek.close':
        state.window.peek = null;
        return {};
      case 'agents.pause':
      case 'agents.resume': {
        const agent = state.agents.find((a) => a.id === args.id);
        if (agent) agent.paused = command === 'agents.pause';
        return {};
      }
      case 'agents.take.over': {
        const live = state.tabs[args.tab] || {};
        const agent = state.agents.find((a) => a.id === live.owner);
        if (agent) agent.paused = true;
        return {};
      }
      case 'agents.stop':
        state.agents = args.all ? [] : state.agents.filter((a) => a.id !== args.id);
        return {};
      case 'approval.respond':
      case 'ask.respond':
      case 'handoff.done':
        state.prompts = state.prompts.filter((p) => p.id !== args.id);
        return {};
      case 'permission.respond':
        state.prompts = state.prompts.filter((p) => p.id !== args.prompt);
        toast(args.allow ? 'Allowed' : 'Blocked');
        return {};
      case 'downloads.clear':
        state.downloads = state.downloads.filter((d) => d.state === 'in_progress');
        return {};
      case 'shortcuts.list':
        return { shortcuts: COMMANDS.map((c) => ({ key: c.id, command: c.id, title: c.title, group: 'tabs', shortcut: c.shortcut || '', default: c.shortcut || '' })) };
      default:
        return { echoed: command };
    }
  }

  function deliver(message) {
    root.orbweave.receive(JSON.parse(JSON.stringify(message)));
  }

  function pushState() {
    deliver({ type: 'state', state });
  }

  function host(text) {
    const message = JSON.parse(text);
    log.push(message);
    listeners.forEach((fn) => fn(message));
    if (message.type === 'ready') {
      setTimeout(() => deliver({ type: 'commands', commands: COMMANDS }), 0);
      return setTimeout(pushState, 0);
    }
    if (message.type !== 'invoke') return;
    setTimeout(() => {
      let value;
      try {
        value = handle(message.command, message.args || {});
      } catch (error) {
        return deliver({ type: 'result', id: message.id, ok: false, error: { message: String(error) } });
      }
      deliver({ type: 'result', id: message.id, ok: true, value });
      if (!/\.(search|list)$/.test(message.command)) pushState();
    }, 0);
  }

  root.orbweaveHost = host;
  root.MockCore = { state, log, deliver, pushState, onMessage: (fn) => listeners.push(fn), options, params };
})(globalThis);
