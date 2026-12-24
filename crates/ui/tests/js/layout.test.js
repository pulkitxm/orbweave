(function () {
  'use strict';
  const L = globalThis.OrbLayout;

  test('docked left sidebar reserves its width and the inset', () => {
    const out = L.compute({ width: 1440, height: 900, appearance: { sidebar_width: 260, page_inset: 8 } });
    eq(out.content, { x: 260, y: 8, width: 1172, height: 884 });
    eq(out.mode, 'docked');
    eq(out.radius, L.FRAME_RADIUS);
  });

  test('right sidebar mirrors the content rect', () => {
    const out = L.compute({ width: 1000, height: 700, appearance: { sidebar_width: 240, page_inset: 10, sidebar_side: 'right' } });
    eq(out.content, { x: 10, y: 10, width: 750, height: 680 });
  });

  test('hidden sidebar keeps a thin edge strip for hover reveal', () => {
    const out = L.compute({ width: 1000, height: 600, appearance: { sidebar_hidden: true, page_inset: 0 } });
    eq(out.mode, 'hidden');
    eq(out.content.x, L.EDGE_STRIP);
    eq(out.radius, 0);
    const wide = L.compute({ width: 1000, height: 600, appearance: { sidebar_hidden: true, page_inset: 12 } });
    eq(wide.content.x, 12);
  });

  test('revealed hidden sidebar floats at full width', () => {
    const out = L.compute({ width: 1000, height: 600, revealed: true, appearance: { sidebar_hidden: true, sidebar_width: 300 } });
    eq(out.mode, 'floating');
    eq(out.content.x, 300);
  });

  test('lane pushes the page down and widths clamp', () => {
    const out = L.compute({ width: 300, height: 200, lane: 40, appearance: { sidebar_width: 9999, page_inset: 99 } });
    eq(out.sidebarWidth, L.MAX_SIDEBAR);
    eq(out.inset, 32);
    eq(out.content, { x: 480, y: 72, width: 0, height: 96 });
    eq(L.clampSidebarWidth('abc'), L.MIN_SIDEBAR);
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

  test('peek frame is centered, capped and leaves room for its bar', () => {
    const wide = L.peekFrame(2400, 1000);
    eq(wide.width, 1100);
    eq(wide.x, 650);
    eq(wide.y, 60 + L.PEEK_BAR);
    eq(wide.height, 1000 - 120 - L.PEEK_BAR);
    const small = L.peekFrame(400, 300);
    eq(small, { x: 18, y: 18 + L.PEEK_BAR, width: 364, height: 300 - 36 - L.PEEK_BAR });
    eq(L.peekFrame(0, 0), { x: 0, y: 52, width: 0, height: 0 });
  });

  test('an open peek marks the layout as an overlay and changes the message', () => {
    const layout = L.compute({ width: 800, height: 600, appearance: {} });
    const plain = L.message(layout, false);
    const peek = L.message(layout, false, L.peekFrame(800, 600));
    eq(plain.peek, null);
    eq(peek.overlay, true);
    eq(peek.peek, L.peekFrame(800, 600));
    ok(!L.sameMessage(plain, peek));
    ok(L.sameMessage(peek, L.message(layout, false, L.peekFrame(800, 600))));
    ok(!L.sameMessage(peek, L.message(layout, false, L.peekFrame(810, 600))));
  });

  test('offsets and row lookup handle mixed heights', () => {
    const tops = L.offsets([34, 32, 32, 40, 32]);
    eq(tops, [0, 34, 66, 98, 138, 170]);
    eq(L.rowAt(tops, 0), 0);
    eq(L.rowAt(tops, 33), 0);
    eq(L.rowAt(tops, 34), 1);
    eq(L.rowAt(tops, 139), 4);
    eq(L.rowAt(tops, 5000), 4);
    eq(L.rowAt([0], 3), -1);
  });

  test('visible range covers the viewport plus overscan', () => {
    const tops = L.offsets(new Array(1000).fill(32));
    eq(L.visibleRange(tops, 0, 320, 2), { start: 0, end: 13 });
    eq(L.visibleRange(tops, 3200, 320, 2), { start: 98, end: 113 });
    eq(L.visibleRange(tops, 999999, 320, 2), { start: 997, end: 1000 });
    eq(L.visibleRange(L.offsets([]), 0, 320), { start: 0, end: 0 });
  });
})();
