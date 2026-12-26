(function (root) {
  'use strict';

  const HEIGHTS = { header: 34, folder: 32, tab: 32, divider: 40 };
  const TAB_FIELDS = ['title', 'url', 'favicon', 'loading', 'progress', 'audible', 'muted', 'sleeping', 'owner', 'background', 'can_go_back', 'can_go_forward'];

  function activeSpace(state) {
    if (!state || !Array.isArray(state.spaces) || !state.spaces.length) return null;
    return state.spaces.find((s) => s.id === state.active_space) || state.spaces[0];
  }

  function mergeTab(node, runtime) {
    const out = { id: node.id, pinned_url: node.pinned_url || null };
    for (const field of TAB_FIELDS) {
      const live = runtime ? runtime[field] : undefined;
      out[field] = live !== undefined && live !== null ? live : node[field] !== undefined ? node[field] : null;
    }
    out.loading = !!out.loading;
    out.audible = !!out.audible;
    out.muted = !!out.muted;
    out.sleeping = !!out.sleeping;
    out.background = !!out.background;
    out.progress = typeof out.progress === 'number' ? out.progress : 0;
    return out;
  }

  function findNode(nodes, id) {
    for (const node of nodes || []) {
      if (node.id === id) return node;
      if (node.type === 'folder') {
        const inner = findNode(node.children, id);
        if (inner) return inner;
      }
    }
    return null;
  }

  function findTab(state, id) {
    if (!state || !id) return null;
    for (const space of state.spaces || []) {
      const node = findNode(space.pinned, id) || findNode(space.today, id);
      if (node && node.type !== 'folder') return Object.assign(mergeTab(node, (state.tabs || {})[id]), { space: space.id });
    }
    const runtime = (state.tabs || {})[id];
    return runtime ? Object.assign(mergeTab({ id }, runtime), { space: null }) : null;
  }

  function activeTab(state) {
    const space = activeSpace(state);
    return space && space.active_tab ? findTab(state, space.active_tab) : null;
  }

  function countTabs(nodes) {
    let total = 0;
    for (const node of nodes || []) total += node.type === 'folder' ? countTabs(node.children) : 1;
    return total;
  }

  function flatten(state, options) {
    const space = activeSpace(state);
    if (!space) return [];
    const runtime = (state && state.tabs) || {};
    const agents = new Map(((state && state.agents) || []).map((a) => [a.id, a]));
    const editing = options && options.editing;
    const rows = [{ key: 'header:' + space.id, kind: 'header', id: space.id, name: space.name, icon: space.icon || '' }];
    function walk(nodes, section, parent, depth, ancestors) {
      (nodes || []).forEach((node, index) => {
        const base = { section, parent, index, depth, ancestors, size: nodes.length };
        if (node.type === 'folder') {
          rows.push(
            Object.assign(base, {
              key: 'folder:' + node.id,
              kind: 'folder',
              id: node.id,
              name: node.name || 'Folder',
              collapsed: !!node.collapsed,
              count: (node.children || []).length,
              tabs: countTabs(node.children),
              owner: node.owner || null,
              color: node.color || null,
              editing: editing === node.id,
            }),
          );
          if (!node.collapsed) walk(node.children, section, node.id, depth + 1, ancestors.concat(node.id));
          return;
        }
        const tab = mergeTab(node, runtime[node.id]);
        const agent = tab.owner ? agents.get(tab.owner) : null;
        rows.push(
          Object.assign(base, tab, {
            key: 'tab:' + node.id,
            kind: 'tab',
            active: space.active_tab === node.id,
            drifted: section === 'pinned' && !!tab.pinned_url && !!tab.url && tab.pinned_url !== tab.url,
            agent: agent ? { id: agent.id, name: agent.name || agent.id, color: agent.color || null, status: agent.status || '' } : tab.owner ? { id: tab.owner, name: tab.owner, color: null, status: '' } : null,
          }),
        );
      });
    }
    walk(space.pinned, 'pinned', null, 0, []);
    rows.push({ key: 'divider', kind: 'divider', id: 'divider', section: 'today', depth: 0 });
    walk(space.today, 'today', null, 0, []);
    return rows;
  }

  function heightOf(row) {
    return HEIGHTS[row.kind] || HEIGHTS.tab;
  }

  function rootCount(rows, section) {
    return rows.filter((r) => (r.kind === 'tab' || r.kind === 'folder') && r.depth === 0 && r.section === section).length;
  }

  function slot(row, where) {
    if (where === 'into') return { section: row.section, folder: row.id, index: row.count };
    if (where === 'into-start') return { section: row.section, folder: row.id, index: 0 };
    return { section: row.section, folder: row.parent, index: where === 'before' ? row.index : row.index + 1 };
  }

  function dropTarget(rows, drag, overIndex, fraction) {
    let target;
    let hint;
    if (overIndex >= rows.length || overIndex < 0) {
      target = { section: 'today', folder: null, index: rootCount(rows, 'today') };
      hint = { row: rows.length - 1, edge: 'bottom' };
    } else {
      const row = rows[overIndex];
      if (row.id === drag.id || (row.ancestors && row.ancestors.includes(drag.id))) return null;
      if (row.kind === 'header') {
        target = { section: 'pinned', folder: null, index: 0 };
        hint = { row: overIndex, edge: 'bottom' };
      } else if (row.kind === 'divider') {
        target = fraction < 0.5 ? { section: 'pinned', folder: null, index: rootCount(rows, 'pinned') } : { section: 'today', folder: null, index: 0 };
        hint = { row: overIndex, edge: fraction < 0.5 ? 'top' : 'bottom' };
      } else if (row.kind === 'folder') {
        const open = !row.collapsed && row.count > 0;
        if (fraction < 0.25) {
          target = slot(row, 'before');
          hint = { row: overIndex, edge: 'top' };
        } else if (fraction > 0.75) {
          target = open ? slot(row, 'into-start') : slot(row, 'after');
          hint = { row: overIndex, edge: 'bottom' };
        } else {
          target = slot(row, 'into');
          hint = { row: overIndex, edge: 'inside' };
        }
      } else {
        const before = fraction < 0.5;
        target = slot(row, before ? 'before' : 'after');
        hint = { row: overIndex, edge: before ? 'top' : 'bottom' };
      }
    }
    if (target.section === drag.section && target.folder === drag.parent) {
      if (drag.index < target.index) target.index -= 1;
      if (target.index === drag.index) return null;
    }
    return Object.assign(target, { hint });
  }

  function isItem(row) {
    return row.kind === 'tab' || row.kind === 'folder';
  }

  function labelOf(row) {
    return String(row.kind === 'folder' ? row.name : root.OrbFormat.displayTitle(row)).toLowerCase();
  }

  function startingWith(items, at, text) {
    const wanted = text.toLowerCase();
    const same = wanted.length > 1 && Array.from(wanted).every((letter) => letter === wanted[0]);
    const lead = same ? wanted[0] : wanted;
    const from = wanted.length > 1 && !same ? at : at + 1;
    for (let step = 0; step < items.length; step += 1) {
      const row = items[(Math.max(0, from) + step) % items.length];
      if (labelOf(row).startsWith(lead)) return row;
    }
    return null;
  }

  function neighbor(rows, key, pressed) {
    const items = rows.filter(isItem);
    const at = items.findIndex((row) => row.key === key);
    if (at === -1) return null;
    const row = items[at];
    if (pressed === 'ArrowDown') return items[at + 1] || null;
    if (pressed === 'ArrowUp') return items[at - 1] || null;
    if (pressed === 'Home') return items[0];
    if (pressed === 'End') return items[items.length - 1];
    if (pressed === 'ArrowLeft') return row.parent ? items.find((other) => other.id === row.parent) || null : null;
    if (pressed === 'ArrowRight') return items[at + 1] && items[at + 1].parent === row.id ? items[at + 1] : null;
    return null;
  }

  function survivor(before, after, key) {
    const alive = new Set(after.filter(isItem).map((row) => row.key));
    if (alive.has(key)) return key;
    const items = before.filter(isItem);
    const at = items.findIndex((row) => row.key === key);
    if (at === -1) return null;
    const folder = items[at].ancestors.slice().reverse().find((id) => alive.has('folder:' + id) && after.some((row) => row.id === id && row.collapsed));
    if (folder) return 'folder:' + folder;
    const found = items.slice(at + 1).concat(items.slice(0, at).reverse()).find((row) => alive.has(row.key));
    return found ? found.key : null;
  }

  function tabStop(rows, key) {
    const items = rows.filter(isItem);
    const found = items.find((row) => row.key === key) || items.find((row) => row.kind === 'tab' && row.active) || items[0];
    return found ? found.key : null;
  }

  root.OrbTree = { HEIGHTS, activeSpace, mergeTab, findNode, findTab, activeTab, countTabs, flatten, heightOf, rootCount, dropTarget, isItem, startingWith, neighbor, survivor, tabStop };
})(globalThis);
