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

  test('an empty query never offers a tab of another Space', () => {
    const state = F.state();
    const elsewhere = { type: 'tab', id: 't_elsewhere', url: 'https://plans.test/', title: 'Plans', last_active_ms: 99 };
    state.spaces.find((space) => space.id === 's_work').today.push(elsewhere);
    const offers = (query, mode) => P.build({ state, query, mode, tab: null }).flat.some((item) => item.args.tab === 't_elsewhere');
    for (const mode of ['new_tab', 'current']) for (const query of ['', '  ']) eq([mode, query, offers(query, mode)], [mode, query, false]);
    ok(offers('plans', 'new_tab'));
    state.active_space = 's_work';
    eq(P.build({ state, query: '', tab: null }).flat[0].args, { tab: 't_elsewhere' });
    state.spaces.push({ id: 's_new', name: 'New', pinned: [], today: [] });
    state.active_space = 's_new';
    eq(P.build({ state, query: '', tab: null }).flat, []);
  });

  test('an empty new tab is not offered as a place to go back to', () => {
    const state = F.state();
    state.tabs.t_docs.url = 'orbweave://chrome/start.html';
    const tabs = (query) => P.build({ state, query, tab: 't_news' }).flat.filter((item) => item.command === 'tab.show');
    ok(!tabs('').some((item) => item.args.tab === 't_docs'));
    ok(tabs('').length > 0);
    ok(tabs('docs').every((item) => !item.subtitle.includes('start.html')));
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

  test('a page that is open is listed once, as its tab', () => {
    const state = F.state();
    const tab = P.build({ state, query: 'docs', tab: 't_news' }).flat.find((item) => item.command === 'tab.show');
    const history = [{ url: tab.url, title: tab.title }, { url: 'https://docs.example.com/old', title: 'Old docs' }];
    const built = P.build({ state, query: 'docs', tab: 't_news', history });
    eq(built.flat.filter((item) => item.kind === 'history').map((item) => item.url), ['https://docs.example.com/old']);
    ok(built.flat.some((item) => item.command === 'tab.show' && item.url === tab.url));
    state.favorites = [{ id: 'f_docs', url: tab.url, title: 'Docs' }, { id: 'f_old', url: 'https://docs.example.com/old', title: 'Old docs' }];
    const favorites = P.build({ state, query: 'docs', tab: 't_news' }).flat.filter((item) => item.kind === 'favorite');
    eq(favorites.map((item) => item.subtitle), ['docs.example.com/old']);
  });

  test('pages found for earlier words leave as soon as the words no longer fit', () => {
    const state = F.state();
    const history = [{ url: 'https://docs.example.com/old', title: 'Old docs' }, { url: 'https://door.test/', title: 'Doors' }];
    const pages = (query) => P.build({ state, query, tab: 't_news', history }).flat.filter((item) => item.kind === 'history').map((item) => item.title);
    eq(pages('do'), ['Doors', 'Old docs']);
    eq(pages('doc old'), ['Old docs']);
    eq(pages('https://door'), ['Doors']);
    eq(pages('dock'), []);
  });

  test('Enter searches unless the words start a known address', () => {
    const state = F.state();
    const first = (query) => P.build({ state, query, tab: 't_news', history: [{ url: 'https://www.github.com/', title: 'GitHub' }] }).flat[0];
    eq(first('git').args.url, 'https://www.github.com/');
    for (const query of ['g', 'gi', 'hub', 'git help', 'sleep', 'roadmap', 'old docs']) eq([query, first(query).kind], [query, 'search']);
  });

  function withTabs(tabs) {
    const state = F.state();
    state.tabs = {};
    state.spaces[0].pinned = [];
    state.spaces[0].today = tabs.map(([title, url, last_active_ms], i) => ({ type: 'tab', id: 't' + i, title, url, last_active_ms }));
    return (query, extra) => P.build(Object.assign({ state, query, tab: 'here' }, extra)).flat;
  }

  test('the start of the title or address of an open tab offers that tab first and the search next', () => {
    const list = withTabs([['Weather report', 'https://www.sky.example.com/today']]);
    for (const query of ['wea', 'WEATHER', 'weather  rep', 'sky', 'www.sky', 'https://sky.exa', 'sky.example.com/today', 'https://www.sky.example.com/today/']) {
      const found = list(query, { history: [{ url: 'https://www.sky.example.com/today', title: 'Weather report' }] });
      eq([query, found[0].command, found[0].args, found[0].mark], [query, 'tab.show', { tab: 't0' }, 'Already open']);
      ok(['search', 'go'].includes(found[1].kind), query + ' is followed by ' + found[1].kind);
      eq(found.filter((item) => item.url === 'https://www.sky.example.com/today' && item.kind !== 'go').length, 1);
    }
    eq(list('wea', { mode: 'current' })[0].command, 'tab.show');
  });

  test('a short text, a match further in, a keyword search and the current tab leave the search first', () => {
    const list = withTabs([['Weather report', 'https://sky.example.com/today'], ['cr serde json', 'https://notes.test/']]);
    for (const query of ['w', 'we', 'report', 'today', 'example', 'weather tomorrow', 'cr serde', 'https', 'www', 'com']) {
      eq([query, list(query)[0].kind], [query, 'search']);
      ok(list(query).every((item) => !item.mark), query);
    }
    eq(list('weather', { tab: 't0' })[0].kind, 'search');
  });

  test('a page of the browser itself is offered by its title, without its inner address', () => {
    const settings = withTabs([['Settings', 'orbweave://chrome/settings.html#privacy']])('settings').find((item) => item.command === 'tab.show');
    ok(!settings.subtitle.includes('settings.html'));
  });

  test('a whole address goes there unless exactly that page is open', () => {
    const list = withTabs([['Weather report', 'https://sky.example.com/today']]);
    for (const query of ['sky.example.com', 'sky.example.com/', 'sky.example.com/to', 'sky.example.com/today/hours', 'http://other.test/']) eq([query, list(query)[0].kind], [query, 'go']);
  });

  test('of several open tabs that match, the last one used is offered', () => {
    const list = withTabs([['Weather one', 'https://one.test/', 3], ['Weather two', 'https://two.test/', 9], ['Weather three', 'https://three.test/', 5]]);
    eq(list('weather')[0].title, 'Weather two');
    eq(list('weather').filter((item) => item.kind === 'tab').length, 2);
    eq(list('weather').filter((item) => item.mark).length, 1);
  });

  test('commands and settings are found by the words people use', () => {
    const state = F.state();
    const privately = { ephemeral: true, switch: true };
    const commands = [
      { id: 'history.nav', args: { action: 'back', wait: false }, title: 'Back', summary: 'Back' },
      { id: 'history.show', title: 'Show history', summary: 'Open the history page in a tab' },
      { id: 'space.create', args: {}, title: 'Create Space', summary: 'Create a Space with its own logins and site data' },
      { id: 'space.create', args: privately, title: 'New private Space', summary: 'New private Space' },
      { id: 'tab.close', title: 'Close tab', summary: 'Close a tab' },
    ];
    const found = (query, kind) => P.build({ state, query, tab: 't_news', commands }).flat.filter((item) => item.kind === kind);
    eq(found('incognito', 'command').map((item) => item.args), [privately]);
    eq(found('history', 'command').map((item) => item.command), ['history.show']);
    eq(found('close tab', 'command')[0].command, 'tab.close');
    eq(found('private', 'command')[0].subtitle, '');
    ok(found('dark mode', 'setting').some((item) => item.key === 'appearance.mode'), 'dark mode finds the appearance');
    eq(found('zzz', 'command'), []);
    eq(found('ory', 'command'), []);
    eq(found('mode', 'setting').some((item) => item.key === 'appearance.mode'), true);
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
