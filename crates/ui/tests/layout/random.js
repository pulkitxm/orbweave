(function (root) {
  'use strict';

  const { open, pointer, key, press } = root.LayoutFrame;
  const { check, shown, name } = root.LayoutMeasure;

  const NARROW = 720;
  const SIZES = [
    [480, 600],
    [640, 420],
    [719, 700],
    [720, 700],
    [1000, 700],
    [1440, 900],
  ];
  const WORDS = ['Notes', 'A much longer title than the sidebar can show at once', 'x', '\u05e9\u05dc\u05d5\u05dd', '\u{1f577}\ufe0f web'];

  function seeded(seed) {
    let at = seed >>> 0;
    const next = () => {
      at = (at + 0x6d2b79f5) >>> 0;
      let mixed = Math.imul(at ^ (at >>> 15), at | 1);
      mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
      return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
    };
    return { next, pick: (list) => list[Math.floor(next() * list.length)], under: (count) => Math.floor(next() * count) };
  }

  function overlayOpen(ui) {
    return ui.all('.menu, .palette').some(shown);
  }

  function clickable(ui, node) {
    if (!node || !shown(node) || node.closest('[inert]')) return false;
    if (overlayOpen(ui) && !node.closest('.menu, .palette')) return false;
    if (shown(ui.find('.backdrop')) && !node.closest('.sidebar, .menu, .palette, .peek-card, .prompts.floating')) return false;
    node.scrollIntoView({ block: 'nearest' });
    return true;
  }

  function clickAny(selector) {
    return (ui, dice) => {
      const node = dice.pick(ui.all(selector));
      if (clickable(ui, node)) press(ui, node);
    };
  }

  function drag(ui, dice) {
    const from = dice.pick(ui.all('.row-tab').filter(shown).slice(0, 12));
    if (!clickable(ui, from)) return;
    const to = dice.pick(ui.all('.row, .space-btn, .favorites, .panes').filter(shown).slice(0, 40));
    const rect = to.getBoundingClientRect();
    const at = { clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height * dice.next(), buttons: 1 };
    pointer(ui, from, 'pointerdown');
    pointer(ui, to, 'pointermove', at);
    if (dice.next() < 0.2) return pointer(ui, to, 'pointercancel', at);
    if (dice.next() < 0.2) ui.core.handle('tab.close', { tab: from.dataset.id });
    ui.core.pushState();
    pointer(ui, to, 'pointerup', Object.assign({}, at, { buttons: 0 }));
    const shared = from === to ? from : dice.next() < 0.5 ? ui.find('.sidebar') : null;
    if (shared) pointer(ui, shared, 'click', at);
  }

  function context(selector) {
    return (ui, dice) => {
      const node = dice.pick(ui.all(selector).filter(shown).slice(0, 15));
      if (!clickable(ui, node)) return;
      const rect = node.getBoundingClientRect();
      pointer(ui, node, 'contextmenu', { clientX: rect.left + rect.width * dice.next(), clientY: rect.top + rect.height * dice.next() });
    };
  }

  function state(edit) {
    return (ui, dice) => {
      edit(ui.core, dice);
      ui.core.pushState();
    };
  }

  function anyTab(core, dice) {
    return dice.pick(core.visible(core.active()));
  }

  function live(core, id, extra) {
    if (id) core.state.tabs[id] = Object.assign({}, core.state.tabs[id], extra);
  }

  function typeInto(ui, selector, text) {
    const field = ui.find(selector);
    if (!clickable(ui, field)) return;
    field.focus();
    field.value = text;
    field.dispatchEvent(new ui.view.Event('input', { bubbles: true }));
  }

  const ACTIONS = {
    'click a tab': clickAny('.row-tab'),
    'click a folder': clickAny('.row-folder'),
    'click a row button': (ui, dice) => {
      const row = dice.pick(ui.all('.row-tab').filter(shown).slice(0, 12));
      if (!clickable(ui, row)) return;
      row.focus();
      const button = dice.pick(Array.from(row.querySelectorAll('[data-action]')).filter(shown));
      if (button) press(ui, button);
    },
    'click a Space': clickAny('.space-btn'),
    'click a favorite': clickAny('.favorite'),
    'click a sidebar button': clickAny('.sidebar-top .icon-btn, .row-header .icon-btn, .new-tab, .agent-row .icon-btn, .url-shields, .sidebar-foot > .icon-btn:first-child'),
    'click a prompt button': clickAny('.prompt .btn'),
    'click a peek button': clickAny('.peek-card .icon-btn'),
    'click a find button': clickAny('.find-bar .icon-btn'),
    'click the backdrop': (ui) => {
      const backdrop = ui.find('.backdrop');
      if (shown(backdrop) && !shown(ui.find('.menu'))) press(ui, backdrop);
    },
    'click the page': (ui) => {
      if (!shown(ui.find('.backdrop'))) press(ui, ui.find('.panes'));
    },
    'pick from a menu': clickAny('.menu-item'),
    'pick a result': clickAny('.result'),
    'open a tab menu': context('.row-tab'),
    'open a folder menu': context('.row-folder'),
    'open a section menu': context('.row-header, .row-divider'),
    'open a favorite menu': context('.favorite'),
    'split with a tab': (ui, dice) => {
      const row = dice.pick(ui.all('.row-tab').filter(shown).slice(0, 12));
      if (clickable(ui, row)) pointer(ui, row, 'click', { ctrlKey: true });
    },
    'drag a tab': drag,
    'open the command bar': (ui, dice) => ui.core.deliver({ type: 'palette', mode: dice.pick(['new_tab', 'current', 'move']) }),
    'type in the command bar': (ui, dice) => typeInto(ui, '.palette-field', dice.pick(['a', 'orb', 'example.com', 'nothing matches this'])),
    'open find': (ui) => ui.core.deliver({ type: 'find', tab: ui.core.state.window.active_tab }),
    'type in find': (ui, dice) => typeInto(ui, '.find-field', dice.pick(['orb', 'nothing here'])),
    'type an address': (ui) => typeInto(ui, '.url-input', 'example.com/typed'),
    'rename a folder': (ui, dice) => {
      const folder = dice.pick(ui.all('.row-folder').filter(shown));
      if (clickable(ui, folder)) pointer(ui, folder, 'dblclick');
    },
    'type a folder name': (ui, dice) => typeInto(ui, '.rename', dice.pick(WORDS)),
    'open downloads': (ui) => ui.core.deliver({ type: 'downloads' }),
    'focus the sidebar': (ui) => {
      ui.core.state.settings.appearance.sidebar_hidden = false;
      ui.core.pushState();
      ui.core.deliver({ type: 'focus', target: 'sidebar' });
    },
    'toggle the sidebar': state((core) => core.handle('sidebar.toggle', {})),
    'move the sidebar': state((core, dice) => Object.assign(core.state.settings.appearance, { sidebar_side: dice.pick(['left', 'right']) })),
    'set the sidebar width': state((core, dice) => Object.assign(core.state.settings.appearance, { sidebar_width: dice.pick([200, 240, 320, 400]) })),
    'drag the sidebar edge': (ui, dice) => {
      const edge = ui.find('.resizer');
      if (!clickable(ui, edge)) return;
      const at = { clientX: dice.under(ui.view.innerWidth), buttons: 1 };
      pointer(ui, edge, 'pointerdown');
      pointer(ui, edge, 'pointermove', at);
      pointer(ui, edge, dice.next() < 0.3 ? 'pointercancel' : 'pointerup', Object.assign({}, at, { buttons: 0 }));
    },
    'resize the window': (ui, dice) => ui.resize(...dice.pick(SIZES)),
    'leave the window': (ui) => ui.view.dispatchEvent(new ui.view.Event('blur')),
    'open a tab elsewhere': state((core, dice) => core.handle('tab.open', { url: 'https://example.com/' + dice.under(99), title: dice.pick(WORDS), background: dice.next() < 0.5 })),
    'close a tab elsewhere': state((core, dice) => core.handle('tab.close', { tab: anyTab(core, dice) })),
    'pin a tab elsewhere': state((core, dice) => {
      const tab = anyTab(core, dice);
      if (tab) core.handle(dice.pick(['tab.pin', 'tab.unpin']), { tab });
    }),
    'load a tab': state((core, dice) => live(core, anyTab(core, dice), { loading: dice.next() < 0.5, progress: dice.next(), title: dice.pick(WORDS), audible: dice.next() < 0.3 })),
    'delete a folder elsewhere': state((core, dice) => {
      const folder = dice.pick(core.active().pinned.filter((node) => node.type === 'folder'));
      if (folder) core.handle('folder.delete', { folder: folder.id });
    }),
    'switch Space elsewhere': state((core, dice) => core.handle('space.switch', { space: dice.pick(core.state.spaces).id })),
    'ask for permission': state((core, dice) => {
      const tab = dice.pick([core.state.window.active_tab, core.state.window.peek, anyTab(core, dice)]);
      if (tab && core.state.prompts.length < 3) core.state.prompts.push({ id: core.fresh('p'), tab, kind: dice.pick(['permission', 'confirm', 'prompt', 'alert']), origin: 'https://example.com', message: 'Continue?', label: 'Camera' });
    }),
    'ask from an agent': state((core) => {
      if (core.state.agents.length && core.state.prompts.length < 3) core.state.prompts.push({ id: core.fresh('p'), agent: core.state.agents[0].id, kind: 'approval', summary: 'submit a form' });
    }),
    'peek elsewhere': state((core, dice) => core.handle('peek', { url: 'https://example.com/peek', mode: dice.pick(['panel', 'pip']) })),
    'close peek elsewhere': state((core) => core.handle('peek.close', {})),
    'give an agent a tab': state((core, dice) => {
      if (!core.state.agents.length) core.state.agents.push({ id: 'a_trip', name: 'Trip planner', tabs: [], current: null });
      live(core, anyTab(core, dice), { owner: core.state.agents[0].id });
    }),
    'show a toast': (ui, dice) => ui.core.deliver({ type: 'toast', text: dice.pick(WORDS), error: dice.next() < 0.3 }),
    'press Escape': (ui) => key(ui, 'Escape'),
    'press Enter': (ui) => key(ui, 'Enter'),
    'press an arrow': (ui, dice) => key(ui, dice.pick(['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Home', 'End'])),
    'press Tab in an overlay': (ui) => {
      if (overlayOpen(ui)) key(ui, 'Tab');
    },
    'press Delete on a row': (ui) => {
      if (ui.view.document.activeElement.matches('.row-tab')) key(ui, 'Delete');
    },
    'press F2 on a row': (ui) => key(ui, 'F2'),
    'press the menu key': (ui) => key(ui, 'ContextMenu'),
    'wait': (ui) => ui.advance(4200),
  };

  function expectedRows(core) {
    const rows = [];
    const walk = (nodes, section) =>
      nodes.forEach((node) => {
        const live = core.state.tabs[node.id] || {};
        if (node.type !== 'folder') return rows.push(section + ' tab ' + node.id + ' ' + String(live.title || node.title).trim() + (node.id === core.active().active_tab ? ' selected' : ''));
        rows.push(section + ' folder ' + node.id + ' ' + node.name + (node.collapsed ? ' closed ' : ' open ') + core.visible({ pinned: node.children, today: [] }).length);
        if (!node.collapsed) walk(node.children, section);
        return undefined;
      });
    walk(core.active().pinned, 'Pinned tabs');
    walk(core.active().today, 'Tabs from today');
    return rows;
  }

  function seenRows(ui) {
    return ui.all('.row-tab, .row-folder').map((row) => {
      const section = row.parentElement.getAttribute('aria-label');
      if (row.matches('.row-tab')) return section + ' tab ' + row.dataset.id + ' ' + row.querySelector('.title').textContent + (row.getAttribute('aria-selected') === 'true' ? ' selected' : '');
      const title = row.querySelector('.title');
      const wanted = title ? title.textContent : ui.core.find(row.dataset.id).node.name;
      return section + ' folder ' + row.dataset.id + ' ' + wanted + (row.getAttribute('aria-expanded') === 'true' ? ' open ' : ' closed ') + row.querySelector('.count').textContent;
    });
  }

  function mirrors(ui, problems) {
    const { core } = ui;
    const { state } = core;
    const same = (what, seen, wanted) => String(seen) !== String(wanted) && problems.push(what + ' shows ' + seen + ' and the state says ' + wanted);
    const rows = seenRows(ui);
    const wanted = expectedRows(core);
    const off = rows.length === wanted.length ? rows.findIndex((row, at) => row !== wanted[at]) : Math.min(rows.length, wanted.length);
    if (rows.length !== wanted.length || off !== -1) problems.push('the tree row shows ' + rows[off] + ' and the state says ' + wanted[off]);
    same('the Space row', ui.all('.space-btn').map((b) => b.dataset.id + (b.getAttribute('aria-current') ? '*' : '')), state.spaces.map((s) => s.id + (s.id === state.active_space ? '*' : '')));
    same('the favorites', ui.all('.favorite').map((b) => b.dataset.id), state.favorites.map((f) => f.id));
    same('the peek', shown(ui.find('.peek-card')), !!state.window.peek);
    same('the panes', ui.all('.pane').length, state.window.shown.length > 1 ? state.window.shown.length : 0);
    same('the agents', ui.all('.agent-row').length, state.agents.length);
    const { appearance } = state.settings;
    const width = ui.view.innerWidth;
    const sidebar = ui.find('.sidebar').getBoundingClientRect();
    if (width >= NARROW && !appearance.sidebar_hidden) {
      same('the sidebar width', Math.round(sidebar.width), Math.max(appearance.sidebar_width, ui.chrome.ui.size.sidebar));
      same('the sidebar edge', Math.round(appearance.sidebar_side === 'right' ? width - sidebar.right : sidebar.left), 0);
      same('the sidebar', ui.find('#app').dataset.sidebar, 'docked');
    } else if (ui.find('#app').dataset.sidebar === 'docked') problems.push('the sidebar is docked in a window that has no room for it');
    const asked = state.prompts.filter((p) => !p.tab || p.tab === state.window.active_tab).length;
    const docked = ui.find('#app').dataset.sidebar === 'docked';
    same('the sidebar prompts', ui.all('.sidebar .prompt').length, docked ? asked : 0);
    if (!docked && asked) same('a prompt over the page', shown(ui.find('.prompts.floating')), true);
  }

  function focusHolds(ui, problems) {
    const doc = ui.view.document;
    const at = doc.activeElement;
    const inside = (selector) => problems.push('focus is on ' + name(at) + ' while ' + selector + ' is open');
    if (at && at !== doc.body && (!shown(at) || at.closest('[inert]'))) problems.push('focus is on ' + name(at) + ', which is not shown');
    if (shown(ui.find('.menu')) && !at.closest('.menu')) inside('a menu');
    else if (!shown(ui.find('.menu')) && shown(ui.find('.palette')) && !at.closest('.palette')) inside('the command bar');
    if (ui.all('[role="treeitem"][tabindex="0"]').length > 1) problems.push('more than one tab row takes the Tab key');
    if (!ui.chrome.ui.editing && ui.find('.rename')) problems.push('a rename field is left behind');
  }

  function overlaysHold(ui, problems) {
    const open = (selector) => shown(ui.find(selector));
    const { state } = ui.core;
    if (open('.menu') && open('.palette')) problems.push('a menu and the command bar are open together');
    if (open('.menu') && !ui.find('.menu-item')) problems.push('an empty menu is open');
    if (ui.chrome.ui.downloadsOpen && !open('.downloads')) problems.push('downloads are open where nobody can see them');
    if (ui.find('.dragging, .resizing, .drag-source, .drop-top, .drop-bottom, .drop-inside')) problems.push('a drag is left behind');
    const dims = open('.palette') || (!!state.window.peek && state.window.peek_mode !== 'pip') || ui.find('#app').dataset.sidebar === 'overlay';
    if (open('.backdrop') !== dims) problems.push(dims ? 'the backdrop is missing' : 'the backdrop is left behind');
    if (ui.all('.toast').length > 1) problems.push('toasts pile up');
  }

  async function leavesNothing(ui, problems) {
    for (let step = 0; step < 8; step += 1) {
      key(ui, 'Escape');
      await ui.advance();
    }
    ui.view.document.activeElement.blur();
    pointer(ui, ui.find('.panes'), 'pointerdown');
    pointer(ui, ui.find('.panes'), 'pointerup');
    await ui.advance(5000);
    for (const selector of ['.menu', '.palette', '.downloads', '.peek-card', '.toast', '.backdrop']) {
      const node = ui.find(selector);
      if (node && shown(node)) problems.push(name(node) + ' stays after Escape');
    }
  }

  function broken(ui) {
    const problems = [];
    mirrors(ui, problems);
    focusHolds(ui, problems);
    overlaysHold(ui, problems);
    return problems.concat(check(ui.view));
  }

  async function use(seed, count, kind) {
    const dice = seeded(seed);
    const names = Object.keys(ACTIONS);
    const ui = await open('agents=1' + (seed % 2 ? '&awkward' : ''), 1000, 700, kind);
    const errors = [];
    ui.view.addEventListener('error', (event) => errors.push('error: ' + event.message));
    const steps = [];
    for (let at = 0; at < count; at += 1) {
      const action = dice.pick(names);
      steps.push(action);
      await ACTIONS[action](ui, dice);
      await ui.advance();
      let problems = errors.concat(broken(ui));
      if (!problems.length && at % 50 === 49) await leavesNothing(ui, problems);
      if (problems.length) return { ran: at + 1, problems: problems.map((problem) => kind + ' seed ' + seed + ' step ' + at + ' after ' + steps.slice(-6).join(', ') + ': ' + problem) };
      if (at % 100 === 99) await new Promise((resolve) => setTimeout(resolve, 0));
    }
    ui.close();
    return { ran: count, problems: [] };
  }

  async function many(part, parts, runs) {
    const total = { ran: 0, problems: [] };
    const all = runs.flatMap(({ kind, seeds, count }) => Array.from({ length: seeds }, (_, at) => ({ kind, seed: at + 1, count })));
    for (const { kind, seed, count } of all.filter((run, at) => at % parts === part)) {
      const one = await use(seed, count, kind);
      total.ran += one.ran;
      total.problems.push(...one.problems);
    }
    return total;
  }

  root.LayoutRandom = { many, use };
})(globalThis);
