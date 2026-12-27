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
    awkward: params.has('awkward'),
    single: params.has('single'),
    update: params.has('update'),
    spaces: Number(params.get('spaces')) || 0,
    agents: Number(params.get('agents')) || 0,
    width: Number(params.get('width')) || 0,
    motion: params.get('motion'),
    platform: params.get('platform'),
  };
  if (params.has('text')) root.document.documentElement.style.fontSize = params.get('text') + '%';
  const state = root.MockState.state(options);
  const log = [];
  const listeners = [];

  const COMMANDS = [
    { id: 'palette.open', title: 'New tab', summary: 'Open the command bar', shortcut: options.platform && options.platform !== 'macos' ? 'Ctrl+T' : 'Cmd+T' },
    { id: 'sidebar.toggle', title: 'Show or hide sidebar', summary: 'Hide or show the sidebar', shortcut: 'Cmd+Shift+B' },
    { id: 'tab.reopen', title: 'Reopen closed tab', summary: 'Bring back the last closed tab', shortcut: 'Cmd+Shift+T' },
    { id: 'tab.copy.url', title: 'Copy link', summary: 'Copy the address of the current tab', shortcut: 'Cmd+Shift+C' },
    { id: 'settings.show', title: 'Settings', summary: 'Show the settings page', shortcut: 'Cmd+,' },
    { id: 'library.show', title: 'Show library', summary: 'History, downloads and archived tabs', shortcut: 'Cmd+Y' },
    { id: 'data.clear.show', title: 'Clear browsing data', summary: 'Choose what to clear, how far back and in which Space', shortcut: 'Cmd+Shift+Backspace' },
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
    if (args.folder) list = (find(args.folder) || { node: { children: list } }).node.children;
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

  function visible(space) {
    const out = [];
    const walk = (nodes) => nodes.forEach((n) => (n.type === 'folder' ? walk(n.children) : out.push(n.id)));
    walk(space.pinned);
    walk(space.today);
    return out;
  }

  function splitWith(tab) {
    return state.spaces.flatMap((s) => s.splits || []).find((split) => split.tabs.includes(tab)) || null;
  }

  function settle() {
    for (const s of state.spaces) {
      const known = visible(s);
      for (const split of s.splits || []) split.tabs = split.tabs.filter((id) => known.includes(id));
      s.splits = (s.splits || []).filter((split) => split.tabs.length > 1);
      for (const split of s.splits) split.focused = Math.max(0, split.tabs.indexOf(s.active_tab));
      if (!known.includes(s.active_tab)) s.active_tab = null;
    }
    const w = state.window;
    w.active_tab = active().active_tab;
    w.page = w.active_tab;
    const split = w.active_tab && splitWith(w.active_tab);
    w.shown = split ? split.tabs.slice() : w.active_tab ? [w.active_tab] : [];
    if (w.peek && !find(w.peek) && !state.tabs[w.peek]) w.peek = null;
    const alive = new Set(allTabs().map((t) => t.node.id).concat(w.peek || []));
    state.prompts = state.prompts.filter((p) => !p.tab || alive.has(p.tab));
    for (const id of Object.keys(state.find)) if (!alive.has(id)) delete state.find[id];
  }

  function show(id) {
    const hit = find(id);
    if (!hit || !hit.space) return;
    state.active_space = hit.space.id;
    hit.space.active_tab = id;
  }

  function drop(id) {
    const hit = find(id);
    if (!hit || !hit.space) return;
    const order = visible(hit.space);
    const at = order.indexOf(id);
    if (hit.space.active_tab === id) hit.space.active_tab = order[at + 1] || order[at - 1] || null;
    take(id);
    delete state.tabs[id];
  }

  let made = 0;
  function fresh(prefix) {
    made += 1;
    return prefix + made;
  }

  function openTab(args) {
    const s = active();
    const url = args.url || 'orbweave://start';
    const node = { type: 'tab', id: fresh('n'), url, title: args.title || url.replace(/^https?:\/\//, ''), favicon: null };
    s.today.unshift(node);
    state.tabs[node.id] = { id: node.id, loading: true, progress: 0.1 };
    if (!args.background) show(node.id);
    return { tab: node.id };
  }

  function release(folder) {
    for (const s of state.spaces) {
      for (const list of lists(s)) {
        const from = (nodes) => {
          const at = nodes.findIndex((n) => n.id === folder);
          if (at !== -1) return nodes.splice(at, 1, ...nodes[at].children);
          return nodes.filter((n) => n.type === 'folder').some((n) => from(n.children));
        };
        if (from(list)) return;
      }
    }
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
      case 'tab.show':
        show(args.tab);
        return { tab: args.tab };
      case 'tab.open':
        return openTab(args);
      case 'tab.duplicate': {
        const hit = find(args.tab);
        return hit && hit.space ? openTab({ url: hit.node.url, title: hit.node.title }) : {};
      }
      case 'tab.close':
      case 'tab.archive':
        drop(args.tab);
        return {};
      case 'today.clear':
        s.today.filter((n) => n.type === 'tab').forEach((n) => drop(n.id));
        return {};
      case 'navigate':
        Object.assign(find(args.tab).node, { url: args.url, title: args.url });
        state.tabs[args.tab] = Object.assign({}, state.tabs[args.tab], { url: args.url, title: args.url, loading: true, progress: 0.2 });
        return {};
      case 'tab.sleep':
        state.tabs[args.tab] = Object.assign({}, state.tabs[args.tab], { state: 'asleep', sleeping: true });
        return {};
      case 'split.create':
        s.splits = (s.splits || []).filter((split) => !split.tabs.some((id) => args.tabs.includes(id)));
        s.splits.push({ id: fresh('v'), tabs: args.tabs.slice(), layout: 'columns', focused: 0 });
        return {};
      case 'split.add': {
        const split = (s.splits || []).find((entry) => entry.id === args.split);
        if (!split || split.tabs.length > 3 || split.tabs.includes(args.tab)) throw new Error('A split holds four tabs');
        split.tabs.push(args.tab);
        return {};
      }
      case 'favorite.add': {
        const { node } = find(args.tab);
        state.favorites.push({ id: fresh('fav'), url: node.url, title: node.title, favicon: node.favicon });
        return {};
      }
      case 'favorite.remove':
        state.favorites = state.favorites.filter((f) => f.id !== args.favorite);
        return {};
      case 'folder.delete':
        release(args.folder);
        return {};
      case 'space.create':
        state.spaces.push({ id: fresh('s'), name: args.name, icon: '', theme: { color: '#7c6cf2' }, active_tab: null, pinned: [], today: [] });
        state.active_space = state.spaces[state.spaces.length - 1].id;
        return {};
      case 'peek.expand': {
        const live = state.tabs[state.window.peek] || {};
        const known = find(state.window.peek);
        const opened = known ? { tab: state.window.peek } : openTab({ url: live.url || 'https://wiki.example.org/', title: live.title });
        show(opened.tab);
        state.window.peek = null;
        return opened;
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
        const folder = { type: 'folder', id: fresh('f'), name: args.name || 'New folder', collapsed: false, children: [] };
        s.pinned.push(folder);
        return { folder: folder.id, name: folder.name, collapsed: false, tabs: [] };
      }
      case 'space.reorder': {
        const from = state.spaces.findIndex((other) => other.id === args.space);
        state.spaces.splice(args.index, 0, state.spaces.splice(from, 1)[0]);
        return { order: state.spaces.map((other) => other.id) };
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
        if (!args.tab) state.tabs.t_peek = { id: 't_peek', url: args.url, title: args.url };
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
      case 'data.clear.show':
        setTimeout(() => deliver({ type: 'clear', whole: ['cookies', 'storage', 'permissions'] }), 0);
        return {};
      case 'data.clear': {
        if (params.has('failing')) throw new Error('everything else was cleared, but not cookies in Personal');
        return { spaces: [args.space || s.id], types: args.types, older: args.evenOlder ? args.types.filter((type) => ['cookies', 'storage', 'permissions'].includes(type)) : [], sites: [], visits: 12, permissions: 0 };
      }
      case 'site.permissions.set': {
        const at = state.spaces.find((space) => space.id === args.space);
        const kept = (at.site_permissions = at.site_permissions || {});
        const answers = Object.assign({}, kept[args.site], { [args.permission]: args.answer === 'allow' });
        if (args.answer === 'ask') delete answers[args.permission];
        kept[args.site] = answers;
        return {};
      }
      case 'site.permissions.reset': {
        const kept = state.spaces.find((space) => space.id === args.space).site_permissions || {};
        if (args.permission) delete (kept[args.site] || {})[args.permission];
        else delete kept[args.site];
        return {};
      }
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
    settle();
    deliver({ type: 'state', state });
  }

  function host(text) {
    const message = JSON.parse(text);
    log.push(message);
    listeners.forEach((fn) => fn(message));
    if (message.type === 'ready') {
      setTimeout(() => deliver({ type: 'commands', commands: COMMANDS }), 0);
      return params.has('late') ? undefined : setTimeout(pushState, 0);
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
  root.MockCore = { state, log, deliver, pushState, find, fresh, visible, active, handle, onMessage: (fn) => listeners.push(fn), options, params };
})(globalThis);
