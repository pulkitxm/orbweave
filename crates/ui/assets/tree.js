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
        const base = { section, parent, index, depth, ancestors };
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

  root.OrbTree = { HEIGHTS, activeSpace, mergeTab, findNode, findTab, activeTab, countTabs, flatten, heightOf, rootCount, dropTarget };
})(globalThis);
