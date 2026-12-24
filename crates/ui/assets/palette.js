(function (root) {
  'use strict';

  const GROUPS = [
    { kind: 'tab', title: 'Tabs' },
    { kind: 'history', title: 'History' },
    { kind: 'bookmark', title: 'Bookmarks' },
    { kind: 'action', title: 'Actions' },
    { kind: 'search', title: 'Search' },
  ];
  const KINDS = new Set(GROUPS.map((g) => g.kind));
  const PER_GROUP = 6;

  function normalizeItem(raw) {
    if (!raw || typeof raw !== 'object' || !KINDS.has(raw.kind)) return null;
    if (typeof raw.title !== 'string' || typeof raw.command !== 'string' || !raw.command) return null;
    const matches = Array.isArray(raw.matches) ? raw.matches.filter((i) => Number.isInteger(i) && i >= 0) : [];
    return {
      kind: raw.kind,
      id: typeof raw.id === 'string' ? raw.id : raw.kind + ':' + raw.title,
      title: raw.title,
      subtitle: typeof raw.subtitle === 'string' ? raw.subtitle : '',
      favicon: typeof raw.favicon === 'string' ? raw.favicon : null,
      icon: typeof raw.icon === 'string' ? raw.icon : null,
      shortcut: typeof raw.shortcut === 'string' ? raw.shortcut : null,
      score: typeof raw.score === 'number' ? raw.score : 0,
      matches: Array.from(new Set(matches)).sort((a, b) => a - b),
      command: raw.command,
      args: raw.args && typeof raw.args === 'object' ? raw.args : {},
    };
  }

  function normalizeResponse(value) {
    const items = value && Array.isArray(value.items) ? value.items.map(normalizeItem).filter(Boolean) : [];
    return { query: value && typeof value.query === 'string' ? value.query : '', items };
  }

  function fallbackItems(query, engine) {
    const text = (query || '').trim();
    if (!text) return [];
    const out = [];
    const format = root.OrbFormat;
    if (format && format.looksLikeUrl(text)) {
      const url = /^[a-z][a-z0-9+.-]*:/i.test(text) ? text : 'https://' + text;
      out.push({ kind: 'search', id: 'open:' + url, title: text, subtitle: 'Open address', icon: 'globe', score: 0, matches: [], command: 'tab.open', args: { url } });
    }
    const name = engine && engine.name ? engine.name : 'the web';
    out.push({
      kind: 'search',
      id: 'search:' + text,
      title: text,
      subtitle: 'Search ' + name,
      icon: 'search',
      score: 0,
      matches: [],
      command: 'tab.open',
      args: { query: text, engine: engine && engine.keyword ? engine.keyword : null },
    });
    return out;
  }

  function group(items, limit) {
    const cap = limit || PER_GROUP;
    const buckets = new Map(GROUPS.map((g) => [g.kind, []]));
    items.forEach((item, order) => buckets.get(item.kind).push({ item, order }));
    const out = [];
    for (const g of GROUPS) {
      const list = buckets
        .get(g.kind)
        .sort((a, b) => b.item.score - a.item.score || a.order - b.order)
        .slice(0, cap)
        .map((x) => x.item);
      if (list.length) out.push({ kind: g.kind, title: g.title, items: list });
    }
    return out;
  }

  function build(response, query, engine) {
    const normalized = normalizeResponse(response);
    const hasSearch = normalized.items.some((i) => i.kind === 'search');
    const items = hasSearch ? normalized.items : normalized.items.concat(fallbackItems(query, engine));
    const groups = group(items);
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
    return (((index + delta) % count) + count) % count;
  }

  function jumpGroup(groups, index, direction) {
    let start = 0;
    const starts = groups.map((g) => {
      const s = start;
      start += g.items.length;
      return s;
    });
    if (!starts.length) return -1;
    let current = 0;
    starts.forEach((s, i) => {
      if (index >= s) current = i;
    });
    const next = (current + direction + starts.length) % starts.length;
    return starts[next];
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

  root.OrbPalette = { GROUPS, normalizeItem, normalizeResponse, fallbackItems, group, build, segments, move, jumpGroup, createSequencer };
})(globalThis);
