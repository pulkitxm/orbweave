(function () {
  'use strict';
  const D = globalThis.OrbDiff;

  test('signature is independent of key order', () => {
    eq(D.signature({ b: 1, a: [1, { d: 2, c: null }] }), D.signature({ a: [1, { c: null, d: 2 }], b: 1 }));
    ok(D.signature({ a: 1 }) !== D.signature({ a: 2 }));
  });

  test('diff reports added, removed, changed and moved keys', () => {
    const before = D.withSignatures([{ key: 'a', t: 1 }, { key: 'b', t: 1 }, { key: 'c', t: 1 }]);
    const after = D.withSignatures([{ key: 'c', t: 1 }, { key: 'a', t: 2 }, { key: 'd', t: 1 }]);
    const delta = D.diffKeyed(before, after);
    eq(delta.added, ['d']);
    eq(delta.removed, ['b']);
    eq(delta.changed, ['a']);
    eq(delta.moved, ['c', 'a']);
    ok(!delta.same);
  });

  test('identical lists are reported as same', () => {
    const rows = D.withSignatures([{ key: 'x', v: 1 }]);
    eq(D.withSignatures(rows.map((row) => Object.assign({}, row)))[0].sig, rows[0].sig);
    ok(D.diffKeyed(rows, D.withSignatures([{ key: 'x', v: 1 }])).same);
  });

  test('a single tab change updates only that row', () => {
    const T = globalThis.OrbTree;
    const state = globalThis.Fixtures.state();
    const pick = (r) => r;
    const first = D.withSignatures(T.flatten(state), pick);
    state.tabs.t_docs = Object.assign({}, state.tabs.t_docs, { title: 'Docs (2)' });
    const second = D.withSignatures(T.flatten(state), pick);
    const delta = D.diffKeyed(first, second);
    eq(delta.changed, ['tab:t_docs']);
    eq(delta.added, []);
    eq(delta.moved, []);
  });

  test('keyed list patches a fake container in place', () => {
    const container = globalThis.Fixtures.fakeContainer();
    let created = 0;
    let updated = 0;
    const list = D.createKeyedList(
      container,
      (item) => {
        created += 1;
        return container.make(item.key);
      },
      (node, item) => {
        updated += 1;
        node.text = item.v;
      },
    );
    list.apply(D.withSignatures([{ key: 'a', v: 1 }, { key: 'b', v: 1 }]));
    eq(container.keys(), ['a', 'b']);
    list.apply(D.withSignatures([{ key: 'b', v: 2 }, { key: 'a', v: 1 }, { key: 'c', v: 1 }]));
    eq(container.keys(), ['b', 'a', 'c']);
    eq(created, 3);
    eq(updated, 4);
    list.apply(D.withSignatures([{ key: 'c', v: 1 }]));
    eq(container.keys(), ['c']);
  });
})();
