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

  const ACTIONS = [
    { title: 'Toggle Sidebar', command: 'settings.set', args: { key: 'appearance.sidebar_hidden', value: true }, shortcut: '⌘S' },
    { title: 'New Space', command: 'space.create', args: {} },
    { title: 'Reopen Closed Tab', command: 'tab.reopen', args: {}, shortcut: '⇧⌘T' },
    { title: 'Copy URL', command: 'tab.copy_url', args: {}, shortcut: '⇧⌘C' },
    { title: 'Open Settings', command: 'tab.open', args: { url: 'orbweave://settings' }, shortcut: '⌘,' },
    { title: 'Switch to Dark Mode', command: 'settings.set', args: { key: 'appearance.mode', value: 'dark' } },
    { title: 'Find on Page', command: 'find.open', args: {}, shortcut: '⌘F' },
  ];
  const HISTORY = [
    { title: 'Orb-weaver spider - Wiki', url: 'https://wiki.example.org/wiki/Orb-weaver_spider' },
    { title: 'Rust 2024 edition guide', url: 'https://docs.example.dev/edition-guide' },
    { title: 'WKWebView reference', url: 'https://developer.example.com/wkwebview' },
    { title: 'Lisbon weather in March', url: 'https://weather.example.com/lisbon' },
  ];

  function fuzzy(text, query) {
    const hay = text.toLowerCase();
    const needle = query.toLowerCase().replace(/\s+/g, '');
    if (!needle) return { score: 1, matches: [] };
    const matches = [];
    let at = 0;
    let score = 0;
    let streak = 0;
    for (const ch of needle) {
      const found = hay.indexOf(ch, at);
      if (found === -1) return null;
      streak = found === at ? streak + 1 : 0;
      score += 10 + streak * 6 - Math.min(found - at, 8) + (found === 0 || hay[found - 1] === ' ' ? 12 : 0);
      matches.push(found);
      at = found + 1;
    }
    return { score, matches };
  }

  function allTabs() {
    const out = [];
    const walk = (nodes, space) => nodes.forEach((n) => (n.type === 'folder' ? walk(n.children, space) : out.push({ node: n, space })));
    state.spaces.forEach((s) => {
      walk(s.pinned, s);
      walk(s.today, s);
    });
    return out;
  }

  function paletteQuery(args) {
    const q = (args.query || '').trim();
    const items = [];
    const push = (kind, title, extra) => {
      const hit = fuzzy(title, q);
      if (!hit || (!q && kind !== 'tab' && kind !== 'action')) return;
      items.push(Object.assign({ kind, title, score: hit.score, matches: hit.matches }, extra));
    };
    allTabs()
      .slice(0, q ? 400 : 5)
      .forEach(({ node, space }) => push('tab', node.title, { id: node.id, subtitle: space.name + ' · ' + root.OrbFormat.hostOf(node.url), favicon: node.favicon, command: 'tab.activate', args: { id: node.id } }));
    HISTORY.forEach((h, i) => push('history', h.title, { id: 'h' + i, subtitle: root.OrbFormat.displayUrl(h.url), command: 'tab.open', args: { url: h.url } }));
    state.favorites.forEach((f) => push('bookmark', f.title, { id: 'b' + f.id, subtitle: root.OrbFormat.hostOf(f.url), favicon: f.favicon, command: 'favorite.open', args: { id: f.id } }));
    ACTIONS.slice(0, q ? ACTIONS.length : 3).forEach((a, i) => push('action', a.title, { id: 'a' + i, command: a.command, args: a.args, shortcut: a.shortcut }));
    return { query: q, items };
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

  function handle(command, args) {
    switch (command) {
      case 'palette.query':
        return paletteQuery(args);
      case 'find.query':
        return args.text.length > 2 ? { count: 0, found: false } : { count: 7, index: args.backwards ? 6 : 2 };
      case 'tab.activate': {
        const hit = find(args.id);
        if (hit && hit.space) {
          state.active_space = hit.space.id;
          hit.space.active_tab = args.id;
        }
        return { id: args.id };
      }
      case 'tab.close': {
        const taken = take(args.id);
        if (taken && taken.space.active_tab === args.id) taken.space.active_tab = null;
        return {};
      }
      case 'tab.move':
      case 'folder.move':
        return { moved: move(args) };
      case 'tab.pin': {
        const s = active();
        return { moved: move({ id: args.id, space: s.id, section: args.pinned ? 'pinned' : 'today', folder: null, index: args.pinned ? null : 0 }) };
      }
      case 'tab.mute': {
        state.tabs[args.id] = Object.assign({}, state.tabs[args.id], { muted: args.muted });
        return {};
      }
      case 'folder.collapse': {
        find(args.id).node.collapsed = args.collapsed;
        return {};
      }
      case 'folder.rename': {
        find(args.id).node.name = args.name;
        return {};
      }
      case 'folder.create': {
        const s = state.spaces.find((x) => x.id === args.space) || active();
        const folder = { type: 'folder', id: 'f_' + Date.now(), name: 'New Folder', collapsed: false, children: [] };
        (args.parent ? find(args.parent).node.children : s.pinned).push(folder);
        return { id: folder.id };
      }
      case 'space.activate':
        state.active_space = args.id;
        return {};
      case 'settings.set':
        setPath(args.key, args.value);
        return {};
      case 'tab.copy_url':
        setTimeout(() => deliver({ type: 'toast', message: 'Copied link' }), 30);
        return {};
      case 'find.open':
        setTimeout(() => deliver({ type: 'overlay', kind: 'find' }), 30);
        return {};
      case 'agent.pause':
      case 'agent.resume': {
        const agent = state.agents.find((a) => a.id === args.id);
        if (agent) agent.paused = command === 'agent.pause';
        return {};
      }
      case 'agent.takeover': {
        const owner = (find(args.tab) || {}).node;
        const agent = owner && state.agents.find((a) => a.id === owner.owner);
        if (agent) agent.paused = true;
        return {};
      }
      case 'agent.stop':
        state.agents = state.agents.filter((a) => a.id !== args.id);
        return {};
      case 'agents.stop_all':
        state.agents = [];
        return {};
      case 'tab.peek': {
        const found = find(args.id);
        const tab = found ? Object.assign({}, found.node, state.tabs[args.id]) : {};
        setTimeout(() => deliver({ type: 'overlay', kind: 'peek', tab: args.id, url: tab.url, title: tab.title }), 30);
        return {};
      }
      case 'agent.approval':
      case 'permission.respond':
        state.prompts = state.prompts.filter((p) => p.id !== args.id);
        setTimeout(() => deliver({ type: 'toast', message: args.allow ? 'Allowed' : 'Denied' }), 30);
        return {};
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
    if (message.type === 'ready') return setTimeout(pushState, 0);
    if (message.type !== 'invoke') return;
    setTimeout(() => {
      let value;
      try {
        value = handle(message.command, message.args || {});
      } catch (error) {
        return deliver({ type: 'result', id: message.id, ok: false, error: { message: String(error) } });
      }
      deliver({ type: 'result', id: message.id, ok: true, value });
      if (message.command !== 'palette.query' && message.command !== 'find.query') pushState();
    }, 0);
  }

  root.orbweaveHost = host;
  root.MockCore = { state, log, deliver, pushState, onMessage: (fn) => listeners.push(fn), options, params };
})(globalThis);
