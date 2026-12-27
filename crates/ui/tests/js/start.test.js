(function () {
  'use strict';
  const Start = globalThis.OrbStartPage;

  function state(extra) {
    return Object.assign(Fixtures.state(), extra);
  }

  test('the start page searches with the default engine like the command bar', () => {
    eq(Start.target(state(), 'orb webs').url, 'https://duckduckgo.com/?q=orb%20webs');
    eq(Start.target(state(), 'cr serde').url, 'https://crates.io/search?q=serde');
    for (const query of ['orb webs', 'cr serde', 'example.com', '']) eq(Start.target(state(), query), OrbPalette.resolve(state(), query));
  });

  test('the start page opens addresses as typed', () => {
    eq(Start.target(state(), ' docs.example.com/a ').url, 'https://docs.example.com/a');
    eq(Start.target(state(), '127.0.0.1:8080').url, 'http://127.0.0.1:8080');
    eq(Start.target(state(), '   '), null);
    eq(Start.target(null, 'orb'), null);
  });

  test('the start page belongs to the Space its tab is in', () => {
    eq(Start.spaceOf(state()).id, 's_home');
    const other = state({ page_tab: 't_new' });
    other.spaces[1].today.push({ type: 'folder', id: 'f_x', children: [{ type: 'tab', id: 't_new' }] });
    eq(Start.spaceOf(other).id, 's_work');
    eq(Start.target(other, 'orb').url, 'https://wiki.example.com/?s=orb');
    eq(Start.spaceOf(state({ page_tab: 't_quick' })).id, 's_home');
    eq(Start.spaceOf(null), null);
  });

  test('recently closed tabs come from this Space and skip built-in pages', () => {
    const entry = (n, space, url) => ({ entry: 'a' + n, title: n === 1 ? '' : 'Page ' + n, url, space, archived_ms: n, favicon: null });
    const archive = [entry(1, 's_home', 'https://a.test/'), entry(2, 's_work', 'https://b.test/'), entry(3, 's_home', 'orbweave://start'), entry(4, 's_home', 'about:blank')];
    const recent = Start.recent(state({ archive }));
    eq(recent.map((r) => r.entry), ['a1']);
    eq(recent[0].title, 'https://a.test/');
    const many = Array.from({ length: 20 }, (_, i) => entry(i + 5, 's_home', 'https://c.test/' + i));
    eq(Start.recent(state({ archive: many })).length, 8);
  });

  test('import is offered only while nothing is saved or imported', () => {
    const bare = (extra, space) => Object.assign({ favorites: [], spaces: [Object.assign({ id: 's1', pinned: [], today: [{ type: 'tab', id: 't1' }] }, space)] }, extra);
    ok(Start.untouched(bare()));
    ok(!Start.untouched(null));
    ok(!Start.untouched(bare({ favorites: [{ id: 'v1' }] })));
    ok(!Start.untouched(bare({}, { pinned: [{ type: 'tab', id: 't2' }] })));
    ok(!Start.untouched(bare({}, { reading: [{ item: 'r1' }] })));
  });

  test('an address sent before the page knows its tab opens in that tab', () => {
    load('tests/js/dom.js');
    const names = ['document', 'orbweave', 'OrbIcons', 'OrbTheme', 'OrbStartPage'];
    const before = names.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
    const calls = [];
    let tell = null;
    const doc = globalThis.FakeDom.createDocument();
    const fakes = {
      document: doc,
      orbweave: { invoke: (command, args) => (calls.push({ command, args }), new Promise(() => {})), on: (type, handler) => (tell = handler), send() {} },
      OrbIcons: { install() {}, icon: () => doc.createElement('svg') },
      OrbTheme: { watchMotion: () => () => {} },
      OrbStartPage: null,
    };
    try {
      for (const name of names) Object.defineProperty(globalThis, name, { value: fakes[name], configurable: true, writable: true });
      load('assets/start.js');
      const found = (tag) => doc.body.all((node) => node.tagName === tag)[0];
      const opened = () => calls.filter((call) => call.command !== 'reading.list').map((call) => [call.command, call.args.url, call.args.tab]);
      found('input').value = 'https://typed.test/';
      found('form').fire('submit');
      eq(opened(), []);
      tell({ state: state({ page_tab: 't1' }) });
      tell({ state: state({ page_tab: 't1' }) });
      eq(opened(), [['navigate', 'https://typed.test/', 't1']]);
    } finally {
      for (const [name, descriptor] of before) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor);
        else delete globalThis[name];
      }
    }
  });

  test('empty sections have no items', () => {
    eq(Start.favorites(state({ favorites: [] })), []);
    eq(Start.favorites(null), []);
    eq(Start.recent(state()), []);
    eq(Start.unread([]), []);
  });

  test('favorites and saved pages without a title show their address', () => {
    eq(Start.favorites(state({ favorites: [{ id: 'f1', url: 'https://www.example.com/', title: '' }] }))[0].title, 'example.com');
    eq(Start.unread([{ item: 'r1', url: 'https://a.test/x', title: '', added_ms: 3 }])[0], { key: 'reading:r1', item: 'r1', url: 'https://a.test/x', title: 'https://a.test/x', at: 3 });
  });
})();
