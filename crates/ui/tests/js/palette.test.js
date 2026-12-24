(function () {
  'use strict';
  const P = globalThis.OrbPalette;

  const response = {
    query: 'gi',
    items: [
      { kind: 'history', id: 'h1', title: 'Git book', subtitle: 'git-scm.com', score: 40, matches: [0, 1], command: 'tab.open', args: { url: 'https://git-scm.com' } },
      { kind: 'tab', id: 't1', title: 'GitHub', subtitle: 'github.com', score: 90, matches: [0, 1], command: 'tab.activate', args: { id: 't1' } },
      { kind: 'action', id: 'a1', title: 'Toggle sidebar', score: 10, matches: [], command: 'sidebar.toggle' },
      { kind: 'tab', id: 't2', title: 'Gitea', score: 95, matches: [1, 0, 0, -3], command: 'tab.activate', args: { id: 't2' } },
      { kind: 'bogus', title: 'x', command: 'x' },
      { kind: 'tab', title: 'no command' },
    ],
  };

  test('responses are validated and invalid items dropped', () => {
    const out = P.normalizeResponse(response);
    eq(out.query, 'gi');
    eq(out.items.length, 4);
    eq(out.items[3].matches, [0, 1]);
    eq(out.items[2].args, {});
    eq(P.normalizeResponse(null).items, []);
  });

  test('groups follow the fixed order and sort by score', () => {
    const groups = P.group(P.normalizeResponse(response).items);
    eq(groups.map((g) => g.kind), ['tab', 'history', 'action']);
    eq(groups[0].items.map((i) => i.id), ['t2', 't1']);
  });

  test('build appends a web search when the core sent none', () => {
    const built = P.build(response, 'gi', { keyword: 'ddg', name: 'DuckDuckGo' });
    const last = built.flat[built.flat.length - 1];
    eq(last.kind, 'search');
    eq(last.subtitle, 'Search DuckDuckGo');
    eq(last.args, { query: 'gi', engine: 'ddg' });
    eq(built.groups.map((g) => g.kind), ['tab', 'history', 'action', 'search']);
  });

  test('url like queries offer to open the address first', () => {
    const items = P.fallbackItems('example.com/docs', null);
    eq(items.map((i) => i.subtitle), ['Open address', 'Search the web']);
    eq(items[0].args, { url: 'https://example.com/docs' });
    eq(P.fallbackItems('  ', null), []);
  });

  test('addresses with a port open with a scheme', () => {
    eq(P.fallbackItems('localhost:3000', null)[0].args, { url: 'http://localhost:3000' });
    eq(P.fallbackItems('10.0.0.2:8080/x', null)[0].args, { url: 'http://10.0.0.2:8080/x' });
    eq(P.fallbackItems('example.com:8443', null)[0].args, { url: 'https://example.com:8443' });
    eq(P.fallbackItems('about:blank', null)[0].args, { url: 'about:blank' });
    eq(P.fallbackItems('how to', null).map((i) => i.subtitle), ['Search the web']);
  });

  test('segments merge adjacent matched characters', () => {
    eq(P.segments('GitHub', [0, 1, 3]), [
      { text: 'Gi', match: true },
      { text: 't', match: false },
      { text: 'H', match: true },
      { text: 'ub', match: false },
    ]);
    eq(P.segments('', [0]), []);
  });

  test('selection wraps and groups can be jumped', () => {
    eq(P.move(0, -1, 5), 4);
    eq(P.move(4, 1, 5), 0);
    eq(P.move(-1, 1, 5), 0);
    eq(P.move(-1, -1, 5), 4);
    eq(P.move(0, 1, 0), -1);
    const groups = [{ items: [1, 2] }, { items: [3] }, { items: [4, 5, 6] }];
    eq(P.jumpGroup(groups, 0, 1), 2);
    eq(P.jumpGroup(groups, 4, 1), 0);
    eq(P.jumpGroup(groups, 2, -1), 0);
  });

  test('sequencer discards stale responses', () => {
    const seq = P.createSequencer();
    const first = seq.next();
    const second = seq.next();
    ok(!seq.isCurrent(first));
    ok(seq.isCurrent(second));
  });
})();
