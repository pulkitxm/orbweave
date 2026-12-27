(function () {
  'use strict';
  const T = globalThis.OrbTree;
  const L = globalThis.OrbLayout;
  const A = globalThis.OrbAgents;
  const Lib = globalThis.OrbLibraryPage;

  const rowsOf = (state) => T.flatten(state, {});
  const work = (state) => state.spaces[0].pinned[1];

  test('every row knows its place among its siblings', () => {
    const rows = rowsOf(Fixtures.state()).filter(T.isItem);
    eq(rows.map((row) => [row.key, row.depth + 1, row.index + 1, row.size]), [
      ['tab:t_docs', 1, 1, 2],
      ['folder:f_work', 1, 2, 2],
      ['tab:t_board', 2, 1, 2],
      ['folder:f_inner', 2, 2, 2],
      ['tab:t_news', 1, 1, 2],
      ['tab:t_agent', 1, 2, 2],
    ]);
  });

  test('arrow keys walk the tab tree and stop at its ends', () => {
    const rows = rowsOf(Fixtures.state());
    const go = (key, pressed) => (T.neighbor(rows, key, pressed) || {}).key || null;
    eq(go('tab:t_docs', 'ArrowDown'), 'folder:f_work');
    eq(go('tab:t_docs', 'ArrowUp'), null);
    eq(go('folder:f_inner', 'ArrowDown'), 'tab:t_news');
    eq(go('folder:f_work', 'ArrowRight'), 'tab:t_board');
    eq(go('folder:f_inner', 'ArrowRight'), null);
    eq(go('tab:t_board', 'ArrowLeft'), 'folder:f_work');
    eq(go('tab:t_docs', 'ArrowLeft'), null);
    eq(go('tab:t_board', 'Home'), 'tab:t_docs');
    eq(go('tab:t_board', 'End'), 'tab:t_agent');
    eq(go('tab:gone', 'ArrowDown'), null);
  });

  test('typing finds the next row that starts with the text', () => {
    const items = rowsOf(Fixtures.state()).filter(T.isItem);
    const find = (at, text) => (T.startingWith(items, at, text) || {}).key || null;
    eq(find(0, 'w'), 'folder:f_work');
    eq(find(1, 'wo'), 'folder:f_work');
    eq(find(5, 'd'), 'tab:t_docs');
    eq(find(0, 'zz'), null);
    eq(find(0, 'bb'), 'tab:t_board');
  });

  test('focus moves to a neighbor when its row goes away', () => {
    const state = Fixtures.state();
    const before = rowsOf(state);
    eq(T.survivor(before, before, 'tab:t_news'), 'tab:t_news');
    state.spaces[0].today.shift();
    eq(T.survivor(before, rowsOf(state), 'tab:t_news'), 'tab:t_agent');
    work(state).collapsed = true;
    eq(T.survivor(before, rowsOf(state), 'tab:t_board'), 'folder:f_work');
    state.spaces[0].today = [];
    eq(T.survivor(before, rowsOf(state), 'tab:t_agent'), 'folder:f_work');
    eq(T.survivor(before, rowsOf(state), 'tab:unknown'), null);
  });

  test('the tree has one tab stop, the open tab unless focus moved', () => {
    const rows = rowsOf(Fixtures.state());
    eq(T.tabStop(rows, null), 'tab:t_docs');
    eq(T.tabStop(rows, 'folder:f_work'), 'folder:f_work');
    eq(T.tabStop(rows, 'tab:gone'), 'tab:t_docs');
    eq(T.tabStop([], null), null);
  });

  test('favorites move by row and column', () => {
    eq(L.gridStep(0, 8, 5, 'ArrowRight'), 1);
    eq(L.gridStep(0, 8, 5, 'ArrowLeft'), -1);
    eq(L.gridStep(1, 8, 5, 'ArrowDown'), 6);
    eq(L.gridStep(4, 8, 5, 'ArrowDown'), -1);
    eq(L.gridStep(6, 8, 5, 'ArrowUp'), 1);
    eq([L.gridStep(3, 8, 5, 'Home'), L.gridStep(3, 8, 5, 'End'), L.gridStep(3, 8, 5, 'a')], [0, 7, -1]);
  });

  test('menus wrap and find items by their first letter', () => {
    const labels = ['Open', 'Copy link', 'Copy title', 'Close'];
    eq([L.menuStep(labels, 3, 'ArrowDown'), L.menuStep(labels, 0, 'ArrowUp')], [0, 3]);
    eq([L.menuStep(labels, 2, 'Home'), L.menuStep(labels, 0, 'End')], [0, 3]);
    eq([L.menuStep(labels, 0, 'c'), L.menuStep(labels, 1, 'c'), L.menuStep(labels, 3, 'C')], [1, 2, 1]);
    eq([L.menuStep(labels, 0, 'z'), L.menuStep(labels, 0, ' '), L.menuStep(labels, 0, 'Shift')], [-1, -1, -1]);
  });

  test('the peek bar grows with the text size', () => {
    eq(L.peekFrame(1200, 800, 'panel', 40).web.y, 88);
    eq(L.peekFrame(1200, 800, 'panel', 80).web.y, 128);
    const { card, web } = L.peekFrame(1200, 800, 'pip', 64);
    eq([web.y - card.y, web.height + web.y], [64, card.y + card.height]);
  });

  test('changes in the background are read out once', () => {
    const before = Object.assign(Fixtures.state(), { downloads: [{ download: 'd1', name: 'a.pdf', state: 'in_progress', received: 1 }] });
    const next = (change) => {
      const after = JSON.parse(JSON.stringify(before));
      change(after);
      return A.news(before, after);
    };
    eq(A.news(null, before), []);
    eq(next(() => {}), []);
    eq(next((s) => (s.downloads[0].received = 9)), []);
    eq(next((s) => (s.downloads[0].state = 'done')), []);
    eq(next((s) => (s.active_space = 's_work')), ['Space: Work']);
    eq(next((s) => (s.agents[0].paused = true)), ['Research agent paused']);
    eq(next((s) => (s.agents = [])).length, A.visible(Object.assign({}, before, { agents: [] })) ? 1 : 0);
    eq(next((s) => (s.update = { pill: { label: 'Relaunch to update' } })), ['Relaunch to update']);
  });

  test('a download that ends is told once, and not when an agent asked for it', () => {
    const before = Object.assign(Fixtures.state(), { downloads: [{ download: 'd1', tab: 't_news', name: 'a.pdf', state: 'in_progress', received: 1 }] });
    const after = (change, tab) => Object.assign({}, before, { tabs: { t_agent: { id: 't_agent', owner: 'a_1' } }, downloads: [Object.assign({}, before.downloads[0], change, tab ? { tab } : {})] });
    const told = (next, from) => A.finishedDownloads(from || before, next);
    eq(told(after({ received: 9 })), []);
    eq(told(after({ state: 'done' })), [{ download: 'd1', name: 'a.pdf', failed: false, text: 'a.pdf downloaded' }]);
    eq(told(after({ state: 'failed', error: 'no space' })), [{ download: 'd1', name: 'a.pdf', failed: true, text: 'a.pdf did not download: no space' }]);
    eq(told(after({ state: 'done' }), after({ state: 'done' })), []);
    eq(told(after({ state: 'done' }, 't_agent')), []);
    eq(A.finishedDownloads(null, after({ state: 'done' })), []);
  });

  const NOW = new Date(2027, 0, 10, 12).getTime();
  const visit = (n, at) => ({ url: 'https://example.com/' + n, title: 'Page ' + n, space: 's1', last_ms: at == null ? NOW - n * 1000 : at });
  const visits = (from, count) => Array.from({ length: count }, (_, i) => visit(from + i));

  test('long history is cut into small blocks under one day', () => {
    const log = Lib.createLog();
    const first = Lib.place(log, visits(0, Lib.BLOCK + 5), NOW);
    eq([log.days.length, first.size, log.count], [1, 2, Lib.BLOCK + 5]);
    const more = Lib.place(log, visits(Lib.BLOCK, 10), NOW);
    eq([more.size, log.count], [1, Lib.BLOCK + 10]);
    ok(Lib.allBlocks(log).every((block) => block.entries.length <= Lib.BLOCK));
    Lib.place(log, [visit('old', NOW - 86400000)], NOW);
    eq(log.days.map((day) => day.label), ['Today', 'Yesterday']);
  });

  test('100000 history entries are placed page by page without losing any', () => {
    const log = Lib.createLog();
    for (let from = 0; from < 100000; from += Lib.PAGE) Lib.place(log, visits(from, Lib.PAGE), NOW);
    eq(log.count, 100000);
    eq(Lib.allBlocks(log).reduce((sum, block) => sum + block.entries.length, 0), 100000);
  });

  test('removing a page drops its visits and empty days', () => {
    const log = Lib.createLog();
    Lib.place(log, [visit(1), visit(2), visit(3, NOW - 86400000)], NOW);
    eq(Lib.withoutUrl(log, 'https://example.com/3').size, 1);
    eq([log.days.length, log.count], [1, 2]);
    Lib.place(log, [visit(3, NOW - 86400000)], NOW);
    eq(log.count, 3);
  });

  test('the command bar searches 2000 tabs and never offers the current one', () => {
    const state = Fixtures.state();
    state.spaces[0].today = Array.from({ length: 2000 }, (_, i) => ({ type: 'tab', id: 'n' + i, title: 'Note ' + i, url: 'https://notes.test/' + i }));
    const titles = (query, tab) => globalThis.OrbPalette.build({ state, query, tab }).flat.filter((item) => item.command === 'tab.show').map((item) => item.title);
    eq(titles('note 1999', 'n1'), ['Note 1999']);
    eq(titles('note 1999', 'n1999'), []);
    eq(titles('notes.test 1998', 'n1'), ['Note 1998']);
    eq(titles('note 1999', 'n1'), ['Note 1999']);
  });

  test('a refresh keeps the older pages that were already loaded', () => {
    const log = Lib.createLog();
    Lib.place(log, visits(0, Lib.PAGE + 40), NOW);
    eq(Lib.older(log, visits(0, Lib.PAGE)).length, 40);
    eq(Lib.older(log, visits(0, 3)), []);
    eq(Lib.older(null, visits(0, Lib.PAGE)), []);
  });

  test('result counts read well', () => {
    eq([Lib.countText(0, true), Lib.countText(1, true), Lib.countText(7, true), Lib.countText(500, false)], ['No results', '1 result', '7 results', '500 or more results']);
  });
})();
