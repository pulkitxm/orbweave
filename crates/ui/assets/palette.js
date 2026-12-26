(function (root) {
  'use strict';

  const GROUPS = [
    { kind: 'top', title: 'Top result' },
    { kind: 'go', title: 'Go to' },
    { kind: 'search', title: 'Search' },
    { kind: 'tab', title: 'Tabs' },
    { kind: 'favorite', title: 'Favorites' },
    { kind: 'history', title: 'History' },
    { kind: 'space', title: 'Spaces' },
    { kind: 'command', title: 'Commands' },
    { kind: 'setting', title: 'Settings' },
  ];
  const PER_GROUP = 6;
  const RECENT = 8;
  const SITES = ['tab', 'favorite', 'history'];
  const SITE_LETTERS = 2;
  const tabLists = new WeakMap();

  function words(query) {
    return String(query || '')
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
  }

  function match(text, terms) {
    const source = String(text || '');
    const lower = source.toLowerCase();
    if (!terms.length) return { score: 0, matches: [] };
    let score = 0;
    const marks = [];
    for (const term of terms) {
      const at = lower.indexOf(term);
      if (at === -1) return null;
      score += at === 0 ? 30 : /[\s./:_-]/.test(lower[at - 1] || '') ? 20 : 10;
      for (let i = at; i < at + term.length; i += 1) marks.push(i);
    }
    score += Math.max(0, 10 - Math.floor(source.length / 20));
    return { score, matches: Array.from(new Set(marks)).sort((a, b) => a - b) };
  }

  function best(item, terms) {
    const title = match(item.title, terms);
    const subtitle = match(item.subtitle, terms);
    if (!title && !subtitle) {
      const joined = match(item.title + ' ' + item.subtitle, terms);
      return joined ? { score: joined.score - 5, matches: [] } : null;
    }
    if (title && (!subtitle || title.score >= subtitle.score)) return { score: title.score + 5, matches: title.matches };
    return { score: subtitle.score, matches: [] };
  }

  function engines(state) {
    const settings = (state && state.settings) || {};
    const space = state && state.active_space;
    return (settings.search_engines || []).filter((e) => !e.space || e.space === space);
  }

  function defaultEngine(state) {
    const list = engines(state);
    const wanted = state && state.settings && state.settings.general && state.settings.general.default_search;
    const scoped = list.find((e) => e.space && e.space === (state && state.active_space));
    return scoped || list.find((e) => e.keyword === wanted) || list[0] || null;
  }

  function searchUrl(engine, text) {
    if (!engine || typeof engine.url !== 'string') return null;
    return engine.url.split('%s').join(encodeURIComponent(text));
  }

  function resolve(state, query) {
    const text = String(query || '').trim();
    if (!text) return null;
    const format = root.OrbFormat;
    const url = format ? format.toUrl(text) : null;
    if (url) return { kind: 'url', url, title: text };
    const space = text.indexOf(' ');
    if (space > 0) {
      const keyword = text.slice(0, space).toLowerCase();
      const rest = text.slice(space + 1).trim();
      const engine = engines(state).find((e) => e.keyword.toLowerCase() === keyword);
      if (engine && rest) return { kind: 'search', url: searchUrl(engine, rest), title: rest, engine };
    }
    const engine = defaultEngine(state);
    const target = searchUrl(engine, text);
    return target ? { kind: 'search', url: target, title: text, engine } : null;
  }

  function openItem(url, mode, tab) {
    if (mode === 'current' && tab) return { command: 'navigate', args: { url, tab } };
    return { command: 'tab.open', args: { url, background: false } };
  }

  function allTabs(state) {
    const out = [];
    const walk = (nodes, space) => {
      for (const node of nodes || []) {
        if (node.type === 'folder') walk(node.children, space);
        else out.push({ node, space });
      }
    };
    for (const space of (state && state.spaces) || []) {
      walk(space.pinned, space);
      walk(space.today, space);
    }
    return out;
  }

  function listTabs(state) {
    const runtime = (state && state.tabs) || {};
    const multi = ((state && state.spaces) || []).length > 1;
    return allTabs(state).map(({ node, space }) => {
      const live = runtime[node.id] || {};
      const title = live.title || node.title || live.url || node.url || 'New tab';
      const url = live.url || node.url || '';
      const host = root.OrbFormat ? root.OrbFormat.displayUrl(url) : url;
      const item = {
        kind: 'tab',
        id: 'tab:' + node.id,
        title,
        url,
        subtitle: multi ? host + ' \u00b7 ' + space.name : host,
        favicon: live.favicon || node.favicon || null,
        icon: 'tabs',
        recent: node.last_active_ms || 0,
        command: 'tab.show',
        args: { tab: node.id },
      };
      return { item, text: (item.title + ' ' + item.subtitle).toLowerCase() };
    });
  }

  function knownTabs(state) {
    if (!state) return [];
    if (!tabLists.has(state)) tabLists.set(state, listTabs(state));
    return tabLists.get(state);
  }

  function tabItems(state, terms, current) {
    return knownTabs(state)
      .filter(({ item, text }) => item.args.tab !== current && terms.every((term) => text.includes(term)))
      .map(({ item }) => Object.assign({}, item, terms.length ? best(item, terms) || { score: -1 } : { score: item.recent / 1e13, matches: [] }))
      .filter((item) => item.score >= 0);
  }

  function favoriteItems(state, terms, mode, tab) {
    return ((state && state.favorites) || [])
      .map((f) => Object.assign({ kind: 'favorite', id: 'favorite:' + f.id, title: f.title || f.url, url: f.url, subtitle: f.url, favicon: f.favicon || null, icon: 'star' }, openItem(f.url, mode, tab)))
      .map((item) => Object.assign(item, best(item, terms) || { score: -1 }))
      .filter((item) => item.score >= 0 && terms.length);
  }

  function historyItems(hits, terms, mode, tab) {
    return (hits || [])
      .map((hit) => Object.assign({ kind: 'history', id: 'history:' + hit.url, title: hit.title || hit.url, url: hit.url, subtitle: hit.url, icon: 'reset' }, openItem(hit.url, mode, tab)))
      .map((item, index) => Object.assign(item, best(item, terms) || { score: 0, matches: [] }, { order: index }));
  }

  function spaceItems(state, terms, mode, tab) {
    const list = (state && state.spaces) || [];
    return list
      .filter((s) => mode === 'move' || s.id !== state.active_space)
      .map((s) => {
        const move = mode === 'move';
        return {
          kind: 'space',
          id: 'space:' + s.id,
          title: move ? 'Move tab to ' + s.name : 'Switch to ' + s.name,
          subtitle: s.name,
          icon: 'tabs',
          command: move ? 'tab.move' : 'space.switch',
          args: move ? { tab, space: s.id } : { space: s.id },
        };
      })
      .map((item) => Object.assign(item, terms.length ? best(item, terms) || { score: -1 } : { score: 0, matches: [] }))
      .filter((item) => item.score >= 0 && (terms.length || mode === 'move'));
  }

  function commandItems(commands, terms) {
    if (!terms.length) return [];
    return (commands || [])
      .filter((c) => c && typeof c.id === 'string' && typeof c.title === 'string')
      .map((c) => ({
        kind: 'command',
        id: 'command:' + c.id + ':' + JSON.stringify(c.args || {}),
        title: c.title,
        subtitle: c.summary || '',
        icon: 'palette',
        shortcut: c.shortcut || null,
        command: c.id,
        args: c.args || {},
      }))
      .map((item) => {
        const title = match(item.title, terms);
        const id = match(item.command, terms);
        if (title) return Object.assign(item, { score: title.score + 5, matches: title.matches });
        if (id) return Object.assign(item, { score: id.score, matches: [] });
        return Object.assign(item, { score: -1 });
      })
      .filter((item) => item.score >= 0);
  }

  function settingItems(terms) {
    if (!terms.length) return [];
    return (root.OrbSettingsFields || [])
      .flatMap((section) => section.fields.map((field) => ({ kind: 'setting', id: 'setting:' + field.key, title: field.label, subtitle: section.title, key: field.key, icon: 'gear', command: 'settings.show', args: { setting: field.key } })))
      .map((item) => Object.assign(item, best(item, terms) || match(item.key, terms) || { score: -1 }, match(item.title, terms) ? {} : { matches: [] }))
      .filter((item) => item.score >= 0);
  }

  function goItems(state, query, mode, tab) {
    const target = resolve(state, query);
    if (!target) return [];
    if (target.kind === 'url') {
      return [Object.assign({ kind: 'go', id: 'go:' + target.url, title: target.title, subtitle: mode === 'current' ? 'Open here' : 'Open in a new tab', icon: 'globe', score: 1000, matches: [] }, openItem(target.url, mode, tab))];
    }
    return [
      Object.assign(
        { kind: 'search', id: 'search:' + target.url, title: target.title, subtitle: 'Search ' + (target.engine && target.engine.name ? target.engine.name : 'the web'), icon: 'search', score: 0, matches: [] },
        openItem(target.url, mode, tab),
      ),
    ];
  }

  function group(items, limit) {
    const cap = limit || PER_GROUP;
    const kinds = new Map(GROUPS.map((g) => [g.kind, []]));
    items.forEach((item, order) => kinds.has(item.kind) && kinds.get(item.kind).push({ item, order }));
    const out = [];
    for (const g of GROUPS) {
      const list = kinds
        .get(g.kind)
        .sort((a, b) => b.item.score - a.item.score || (a.item.order || 0) - (b.item.order || 0) || a.order - b.order)
        .slice(0, cap)
        .map((x) => x.item);
      if (list.length) out.push({ kind: g.kind, title: g.title, items: list });
    }
    return out;
  }

  function topResult(items, terms) {
    if (terms.length !== 1 || terms[0].length < SITE_LETTERS || items.some((item) => item.kind === 'go')) return null;
    const typed = items.filter((item) => SITES.includes(item.kind) && root.OrbFormat.siteKey(item.url).startsWith(terms[0]));
    typed.sort((a, b) => SITES.indexOf(a.kind) - SITES.indexOf(b.kind) || b.score - a.score);
    return typed[0] || null;
  }

  function build(input) {
    const state = input.state || null;
    const query = String(input.query || '');
    const mode = input.mode || 'new_tab';
    const tab = input.tab || null;
    const terms = words(query);
    let items;
    if (mode === 'move') {
      items = spaceItems(state, terms, mode, tab);
    } else if (!terms.length) {
      items = tabItems(state, terms, tab).sort((a, b) => b.recent - a.recent).slice(0, RECENT);
    } else {
      items = goItems(state, query, mode, tab)
        .concat(tabItems(state, terms, tab))
        .concat(favoriteItems(state, terms, mode, tab))
        .concat(historyItems(input.history, terms, mode, tab))
        .concat(spaceItems(state, terms, mode, tab))
        .concat(commandItems(input.commands, terms))
        .concat(settingItems(terms));
    }
    const seen = new Set();
    const unique = items.filter((item) => {
      const key = item.command + JSON.stringify(item.args);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
    const top = topResult(unique, terms);
    const groups = group(unique.map((item) => (item === top ? Object.assign({}, item, { kind: 'top' }) : item)));
    const flat = [];
    groups.forEach((g) => g.items.forEach((item) => flat.push(item)));
    return { groups, flat };
  }

  function segments(text, matches) {
    const marks = new Set(matches || []);
    const chars = Array.from(text || '');
    const out = [];
    chars.forEach((ch, i) => {
      const hit = marks.has(i);
      const last = out[out.length - 1];
      if (last && last.match === hit) last.text += ch;
      else out.push({ text: ch, match: hit });
    });
    return out;
  }

  function move(index, delta, count) {
    if (count <= 0) return -1;
    if (index < 0) return delta > 0 ? 0 : count - 1;
    return Math.min(count - 1, Math.max(0, index + delta));
  }

  function createSequencer() {
    let latest = 0;
    return {
      next() {
        latest += 1;
        return latest;
      },
      isCurrent(seq) {
        return seq === latest;
      },
    };
  }

  root.OrbPalette = { GROUPS, words, match, engines, defaultEngine, searchUrl, resolve, build, group, segments, move, createSequencer };
})(globalThis);
