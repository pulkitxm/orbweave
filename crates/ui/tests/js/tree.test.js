(function () {
  'use strict';
  const T = globalThis.OrbTree;
  const F = globalThis.Fixtures;

  const keys = (rows) => rows.map((r) => r.key);
  const row = (rows, key) => rows.find((r) => r.key === key);
  const dragOf = (rows, key) => {
    const r = row(rows, key);
    return { id: r.id, section: r.section, parent: r.parent, index: r.index };
  };

  test('flatten orders header, pinned tree, divider and today', () => {
    const rows = T.flatten(F.state());
    eq(keys(rows), ['header:s_home', 'tab:t_docs', 'folder:f_work', 'tab:t_board', 'folder:f_inner', 'divider', 'tab:t_news', 'tab:t_agent']);
  });

  test('rows carry depth, parent and index within their list', () => {
    const rows = T.flatten(F.state());
    const board = row(rows, 'tab:t_board');
    eq([board.depth, board.parent, board.index, board.section], [1, 'f_work', 0, 'pinned']);
    eq(row(rows, 'folder:f_inner').ancestors, ['f_work']);
    eq(row(rows, 'folder:f_inner').tabs, 1);
    eq(row(rows, 'tab:t_news').index, 0);
  });

  test('runtime fields override persisted tab fields', () => {
    const rows = T.flatten(F.state());
    const docs = row(rows, 'tab:t_docs');
    ok(docs.active);
    ok(docs.loading);
    eq(docs.progress, 0.4);
    ok(docs.drifted);
    ok(row(rows, 'tab:t_board').sleeping);
    ok(row(rows, 'tab:t_news').audible);
  });

  test('agent owned tabs expose the agent', () => {
    const agentRow = row(T.flatten(F.state()), 'tab:t_agent');
    eq(agentRow.agent, { id: 'a_1', name: 'Research agent', color: '#22a06b', status: 'Reading pricing' });
    ok(agentRow.background);
  });

  test('editing flag marks the folder being renamed', () => {
    ok(row(T.flatten(F.state(), { editing: 'f_work' }), 'folder:f_work').editing);
  });

  test('find and active tab helpers', () => {
    const state = F.state();
    eq(T.activeTab(state).id, 't_docs');
    eq(T.findTab(state, 't_hidden').title, 'Hidden');
    eq(T.findTab(state, 'f_work'), null);
    eq(T.activeSpace({ spaces: [] }), null);
    eq(T.flatten({}), []);
  });

  test('dropping a today tab above the first pinned tab', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 1, 0.1);
    eq([target.section, target.folder, target.index], ['pinned', null, 0]);
    eq(target.hint, { row: 1, edge: 'top' });
  });

  test('dropping into the middle of a folder appends to it', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 2, 0.5);
    eq([target.section, target.folder, target.index], ['pinned', 'f_work', 2]);
    eq(target.hint.edge, 'inside');
  });

  test('lower edge of an open folder drops at its first child', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 2, 0.9);
    eq([target.folder, target.index], ['f_work', 0]);
  });

  test('lower edge of a collapsed folder drops after it', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 4, 0.9);
    eq([target.folder, target.index], ['f_work', 2]);
  });

  test('divider halves map to pinned end and today start', () => {
    const rows = T.flatten(F.state());
    const top = T.dropTarget(rows, dragOf(rows, 'tab:t_agent'), 5, 0.2);
    eq([top.section, top.index], ['pinned', 2]);
    const bottom = T.dropTarget(rows, dragOf(rows, 'tab:t_agent'), 5, 0.8);
    eq([bottom.section, bottom.index], ['today', 0]);
  });

  test('moving down within the same list accounts for removal', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 7, 0.9);
    eq([target.section, target.folder, target.index], ['today', null, 1]);
  });

  test('dropping onto its own slot is a no-op', () => {
    const rows = T.flatten(F.state());
    eq(T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 6, 0.2), null);
    eq(T.dropTarget(rows, dragOf(rows, 'tab:t_news'), 7, 0.1), null);
  });

  test('a folder cannot be dropped into itself or its descendants', () => {
    const rows = T.flatten(F.state());
    const drag = dragOf(rows, 'folder:f_work');
    eq(T.dropTarget(rows, drag, 2, 0.5), null);
    eq(T.dropTarget(rows, drag, 3, 0.5), null);
    eq(T.dropTarget(rows, drag, 4, 0.5), null);
    const out = T.dropTarget(rows, drag, 6, 0.9);
    eq([out.section, out.folder, out.index], ['today', null, 1]);
  });

  test('past the end appends to today', () => {
    const rows = T.flatten(F.state());
    const target = T.dropTarget(rows, dragOf(rows, 'tab:t_docs'), rows.length, 0);
    eq([target.section, target.folder, target.index], ['today', null, 2]);
  });

  test('row heights follow kinds', () => {
    eq(T.flatten(F.state()).map(T.heightOf), [34, 32, 32, 32, 32, 40, 32, 32]);
  });

  test('with 300 tabs only the rows that changed are drawn again', () => {
    const memory = new WeakMap();
    const node = (id) => ({ type: 'tab', id, title: id, url: 'https://' + id + '.example.com/' });
    const today = Array.from({ length: 300 }, (value, at) => node('t' + at));
    const state = (changes) => Object.assign({ active_space: 's', tabs: {}, spaces: [{ id: 's', name: 'S', pinned: [], today, active_tab: 't0' }] }, changes);
    const looks = (rows) => new Set(rows.filter(T.isItem).map((r) => r.look));
    const fresh = (rows, known) => rows.filter((r) => T.isItem(r) && !known.has(r.look)).map((r) => r.id);
    const first = T.flatten(state(), { memory });
    const again = T.flatten(state(), { memory });
    ok(again.filter(T.isItem).every((r, at) => r === first.filter(T.isItem)[at]));
    const known = looks(first);
    const space = (changes) => [Object.assign({}, state().spaces[0], changes)];
    eq(fresh(T.flatten(state({ spaces: space({ active_tab: 't9' }) }), { memory }), known), ['t0', 't9']);
    T.flatten(state(), { memory });
    const settled = looks(T.flatten(state(), { memory }));
    const opened = T.flatten(state({ spaces: space({ today: [node('new')].concat(today) }) }), { memory });
    eq(fresh(opened, settled), ['new']);
    eq(opened[opened.length - 1].index, 300);
    eq(fresh(T.flatten(state({ spaces: space({ today: today.slice(1) }) }), { memory }), settled), []);
    eq(fresh(T.flatten(state({ tabs: { t5: { title: 'Loaded' } } }), { memory }), settled), ['t5']);
  });
})();
