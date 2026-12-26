(function () {
  'use strict';
  const P = globalThis.OrbPalette;
  const F = globalThis.Fixtures;

  test('addresses open as URLs and plain text searches the default engine', () => {
    const state = F.state();
    eq(P.resolve(state, 'example.com/docs'), { kind: 'url', url: 'https://example.com/docs', title: 'example.com/docs' });
    eq(P.resolve(state, 'localhost:3000').url, 'http://localhost:3000');
    eq(P.resolve(state, 'about:blank').url, 'about:blank');
    const search = P.resolve(state, 'how to cook');
    eq(search.kind, 'search');
    eq(search.url, 'https://duckduckgo.com/?q=how%20to%20cook');
    eq(P.resolve(state, '   '), null);
  });

  test('a keyword and a space search with that engine', () => {
    const state = F.state();
    eq(P.resolve(state, 'cr serde json').url, 'https://crates.io/search?q=serde%20json');
    eq(P.resolve(state, 'cr').url, 'https://duckduckgo.com/?q=cr');
  });

  test('engines limited to a Space apply only there and win as its default', () => {
    const state = F.state();
    eq(P.engines(state).map((e) => e.keyword), ['ddg', 'cr']);
    eq(P.resolve(state, 'wk onboarding').url, 'https://duckduckgo.com/?q=wk%20onboarding');
    state.active_space = 's_work';
    eq(P.resolve(state, 'wk onboarding').url, 'https://wiki.example.com/?s=onboarding');
    eq(P.defaultEngine(state).keyword, 'wk');
  });

  test('an empty query shows recent tabs, newest first', () => {
    const state = F.state();
    state.spaces[0].today[0].last_active_ms = 5;
    state.spaces[0].pinned[0].last_active_ms = 9;
    const built = P.build({ state, query: '', tab: 't_news' });
    eq(built.groups.map((g) => g.kind), ['tab']);
    eq(built.flat[0].args, { tab: 't_docs' });
    ok(!built.flat.some((i) => i.args.tab === 't_news'));
  });

  test('typing groups a known site, search, history and commands in a fixed order', () => {
    const state = F.state();
    const built = P.build({
      state,
      query: 'docs',
      tab: 't_news',
      history: [{ url: 'https://docs.example.com/old', title: 'Old docs' }],
      commands: [{ id: 'library.show', title: 'Show library', summary: 'History and downloads' }, { id: 'history.show', title: 'Show docs history' }],
    });
    eq(built.groups.map((g) => g.kind), ['top', 'search', 'history', 'command']);
    eq(built.flat[0].command, 'tab.show');
    eq(built.groups[1].items[0].subtitle, 'Search DuckDuckGo');
    eq(built.groups[2].items[0].args, { url: 'https://docs.example.com/old', background: false });
    eq(built.groups[3].items.map((i) => i.command), ['history.show']);
  });

  test('Enter searches unless the words start a known address', () => {
    const state = F.state();
    const first = (query) => P.build({ state, query, tab: 't_news', history: [{ url: 'https://www.github.com/', title: 'GitHub' }] }).flat[0];
    eq(first('git').args.url, 'https://www.github.com/');
    for (const query of ['g', 'hub', 'git help', 'sleep', 'roadmap', 'old docs']) eq([query, first(query).kind], [query, 'search']);
  });

  test('the current mode navigates the active tab instead of opening one', () => {
    const state = F.state();
    const built = P.build({ state, query: 'example.org', mode: 'current', tab: 't_docs' });
    eq(built.flat[0].kind, 'go');
    eq(built.flat[0].command, 'navigate');
    eq(built.flat[0].args, { url: 'https://example.org', tab: 't_docs' });
  });

  test('move mode lists Spaces to move the tab to', () => {
    const state = F.state();
    const built = P.build({ state, query: '', mode: 'move', tab: 't_docs' });
    eq(built.flat.map((i) => i.args.space), ['s_home', 's_work']);
    eq(built.flat[1].command, 'tab.move');
    eq(built.flat[1].title, 'Move tab to Work');
    eq(P.build({ state, query: 'wor', mode: 'move', tab: 't_docs' }).flat.length, 1);
  });

  test('other Spaces can be switched to by name', () => {
    const state = F.state();
    const built = P.build({ state, query: 'switch work' });
    const spaces = built.groups.find((g) => g.kind === 'space');
    eq(spaces.items[0].args, { space: 's_work' });
  });

  test('matching scores prefixes higher and records matched characters', () => {
    const a = P.match('GitHub', ['git']);
    const b = P.match('legit', ['git']);
    ok(a.score > b.score);
    eq(a.matches, [0, 1, 2]);
    eq(P.match('GitHub', ['lab']), null);
    eq(P.words('  Two  Words '), ['two', 'words']);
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

  test('selection stops at the ends', () => {
    eq(P.move(0, -1, 5), 0);
    eq(P.move(4, 1, 5), 4);
    eq(P.move(-1, 1, 5), 0);
    eq(P.move(-1, -1, 5), 4);
    eq(P.move(0, 1, 0), -1);
  });

  test('sequencer discards stale responses', () => {
    const seq = P.createSequencer();
    const first = seq.next();
    const second = seq.next();
    ok(!seq.isCurrent(first));
    ok(seq.isCurrent(second));
  });
})();
