(function () {
  'use strict';
  const L = globalThis.OrbLayout;
  const LEAST = 200;

  test('docked sidebar leaves the page flush against the window', () => {
    const out = L.compute({ width: 1440, height: 900, appearance: { sidebar_width: 260 } });
    eq(out.content, { x: 260, y: 0, width: 1180, height: 900 });
    eq(out.mode, 'docked');
  });

  test('a framed page keeps the same edge on every free side', () => {
    const size = { width: 1000, height: 600, framed: true };
    eq(L.compute({ ...size, appearance: { sidebar_width: 240 } }).content, { x: 240, y: 8, width: 752, height: 584 });
    eq(L.compute({ ...size, appearance: { sidebar_width: 240, sidebar_side: 'right' } }).content, { x: 8, y: 8, width: 752, height: 584 });
    eq(L.compute({ ...size, lane: 44, appearance: { sidebar_hidden: true } }).content, { x: 8, y: 52, width: 984, height: 540 });
  });

  test('window buttons follow the sidebar and hide with it', () => {
    const at = (appearance, revealed) => L.buttons(L.compute({ width: 1000, height: 600, revealed, appearance: { sidebar_width: 240, ...appearance } }), 1000);
    eq(at({}), 0);
    eq(at({ sidebar_side: 'right' }), 760);
    eq(at({ sidebar_hidden: true }), null);
    eq(at({ sidebar_hidden: true }, true), 0);
  });

  test('the default sidebar is 240 wide and clamps to 200 to 400', () => {
    eq(L.compute({ width: 1200, height: 800, appearance: {}, least: LEAST }).sidebarWidth, 240);
    eq(L.compute({ width: 1200, height: 800, appearance: { sidebar_width: 9999 }, least: LEAST }).sidebarWidth, 400);
    eq(L.compute({ width: 1200, height: 800, appearance: { sidebar_width: 10 }, least: LEAST }).sidebarWidth, 200);
    eq(L.clampSidebarWidth('abc', LEAST), LEAST);
  });

  test('a right sidebar keeps the page at the leading edge', () => {
    const out = L.compute({ width: 1000, height: 700, appearance: { sidebar_width: 240, sidebar_side: 'right' } });
    eq(out.content, { x: 0, y: 0, width: 760, height: 700 });
  });

  test('a hidden sidebar gives the page the full width and reveals as an overlay', () => {
    const hidden = L.compute({ width: 1000, height: 600, appearance: { sidebar_hidden: true } });
    eq(hidden.mode, 'hidden');
    eq(hidden.content, { x: 0, y: 0, width: 1000, height: 600 });
    const shown = L.compute({ width: 1000, height: 600, revealed: true, appearance: { sidebar_hidden: true } });
    eq(shown.mode, 'overlay');
    eq(shown.content.x, 0);
    ok(L.message(shown, false).overlay);
  });

  test('narrow windows collapse the sidebar', () => {
    eq(L.compute({ width: 700, height: 600, appearance: {} }).mode, 'hidden');
    eq(L.compute({ width: 720, height: 600, appearance: {} }).mode, 'docked');
  });

  test('lanes take room from the top and the bottom of the page', () => {
    const out = L.compute({ width: 1000, height: 600, lane: 44, foot: 56, appearance: {} });
    eq(out.content, { x: 240, y: 44, width: 760, height: 500 });
  });

  test('a live sidebar width wins over the saved one', () => {
    eq(L.compute({ width: 1000, height: 600, sidebarWidth: 300, appearance: { sidebar_width: 240 } }).content.x, 300);
  });

  test('layout messages compare by value', () => {
    const a = L.message(L.compute({ width: 800, height: 600, appearance: {} }), false);
    const b = L.message(L.compute({ width: 800, height: 600, appearance: {} }), false);
    eq(a.type, 'layout');
    eq(a.sidebar, true);
    ok(L.sameMessage(a, b));
    ok(!L.sameMessage(a, L.message(L.compute({ width: 801, height: 600, appearance: {} }), false)));
    ok(!L.sameMessage(a, L.message(L.compute({ width: 800, height: 600, appearance: {} }), true)));
    ok(!L.sameMessage(null, a));
  });

  test('the peek panel is centered, capped at 960 and leaves room for its header', () => {
    const wide = L.peekFrame(2400, 1000, 'panel', 40);
    eq(wide.card, { x: 720, y: 48, width: 960, height: 904 });
    eq(wide.web, { x: 720, y: 88, width: 960, height: 864 });
    const small = L.peekFrame(400, 300, 'panel', 40);
    eq(small.card, { x: 32, y: 48, width: 336, height: 204 });
  });

  test('picture in picture sits in the trailing corner', () => {
    const pip = L.peekFrame(1200, 800, 'pip', 32);
    eq(pip.card, { x: 824, y: 544, width: 360, height: 240 });
    eq(pip.web.y, 576);
  });

  test('an open peek changes the layout message', () => {
    const layout = L.compute({ width: 800, height: 600, appearance: {} });
    const plain = L.message(layout, false);
    const peek = L.message(layout, false, L.peekFrame(800, 600, 'panel', 40).web);
    eq(plain.peek, null);
    ok(!L.sameMessage(plain, peek));
    ok(L.sameMessage(peek, L.message(layout, false, L.peekFrame(800, 600, 'panel', 40).web)));
  });

  test('panes split the content with a gap between them', () => {
    const content = { x: 0, y: 0, width: 1001, height: 600 };
    const columns = L.panes(content, 'columns', 2);
    eq(columns, [
      { x: 0, y: 0, width: 496.5, height: 600 },
      { x: 504.5, y: 0, width: 496.5, height: 600 },
    ]);
    const grid = L.panes({ x: 0, y: 0, width: 801, height: 401 }, 'grid', 3);
    eq(grid.length, 3);
    eq(grid[2].width, 801);
    eq(L.panes(content, 'rows', 1), [content]);
  });

  test('offsets and row lookup handle mixed heights', () => {
    const tops = L.offsets([28, 32, 32, 28, 32]);
    eq(tops, [0, 28, 60, 92, 120, 152]);
    eq(L.rowAt(tops, 0), 0);
    eq(L.rowAt(tops, 28), 1);
    eq(L.rowAt(tops, 5000), 4);
    eq(L.rowAt([0], 3), -1);
  });

  test('every prompt of a page in view has a card, beside the tabs or over its page', () => {
    const ask = (tab) => ({ id: 'p-' + tab, tab });
    const prompts = [ask('hidden'), ask('peeked'), ask('active'), ask('pane'), ask('pane')];
    const ids = (list) => list.map((prompt) => prompt.tab);
    const place = (info, quick) => {
      const found = L.placePrompts(prompts, info, quick, 'active');
      return [ids(found.sidebar), found.over, ids(found.floating)];
    };
    eq(place({ shown: ['active'] }, false), [['active'], null, []]);
    eq(place({ shown: ['active', 'pane'] }, false), [['active'], 'pane', ['pane', 'pane']]);
    eq(place({ shown: ['active', 'pane'], peek: 'peeked' }, false), [['active'], 'peeked', ['peeked']]);
    eq(place({ shown: ['active'] }, true), [[], 'active', ['active']]);
    eq(L.placePrompts([], {}, false, null), { over: null, sidebar: [], floating: [] });
  });

  test('only docking and hiding the sidebar slides the page', () => {
    const docked = L.compute({ width: 1200, height: 800, appearance: {} });
    const hidden = L.compute({ width: 1200, height: 800, appearance: { sidebar_hidden: true } });
    const overlay = L.compute({ width: 1200, height: 800, appearance: { sidebar_hidden: true }, revealed: true });
    ok(L.slides(docked, hidden));
    ok(L.slides(hidden, docked));
    ok(!L.slides(hidden, overlay));
    ok(!L.slides(docked, docked));
    ok(!L.slides(null, docked));
  });

  test('layout messages carry a whole slide duration or zero', () => {
    const layout = L.compute({ width: 800, height: 600, appearance: {} });
    eq(L.message(layout, false, null, 220.4).slide, 220);
    eq(L.message(layout, false, null, 0).slide, 0);
    eq(L.message(layout, false).slide, 0);
  });
})();
