(function () {
  'use strict';
  const A = globalThis.OrbAgents;
  const F = globalThis.OrbFormat;
  if (!globalThis.FakeDom) load('tests/js/dom.js');

  const copy = (state) => JSON.parse(JSON.stringify(state));
  const news = (change, undo) => {
    const before = Fixtures.state();
    const after = copy(before);
    change(after);
    return A.news(before, after, undo);
  };

  test('a closed tab is announced once with the keys that bring it back', () => {
    const archive = (state) => (state.reopens = state.spaces[0].today.shift() && 't_older');
    const close = (state) => (state.reopens = state.spaces[0].today.shift().id);
    eq(news(close, 'Ctrl+Shift+T'), ['News closed, Ctrl+Shift+T to undo']);
    eq(news(archive, 'Ctrl+Shift+T'), ['News closed']);
    eq(news(close, ''), ['News closed']);
    const after = Fixtures.state();
    close(after);
    eq(A.news(after, copy(after), 'Ctrl+Shift+T'), []);
  });

  test('several closed tabs are one announcement', () => {
    const close = (state) => {
      state.spaces[0].today = [];
      state.reopens = state.spaces[0].pinned.shift().id;
    };
    eq(news(close, 'Ctrl+Shift+T'), ['2 tabs closed, Ctrl+Shift+T to reopen the last one']);
  });

  test('moving a tab or closing the tab of an agent says nothing', () => {
    eq(news((state) => state.spaces[1].today.push(state.spaces[0].today.shift()), 'Ctrl+Shift+T'), []);
    eq(news((state) => state.spaces[0].today.pop(), 'Ctrl+Shift+T'), []);
  });

  test('a page is announced when it finishes loading, not while it loads', () => {
    const before = Fixtures.state();
    const further = copy(before);
    further.tabs.t_docs.progress = 0.9;
    const done = copy(before);
    done.tabs.t_docs.loading = false;
    eq(A.loadNews(before, further, 't_docs'), []);
    eq(A.loadNews(before, done, 't_docs'), ['Docs loaded']);
    eq(A.loadNews(done, copy(done), 't_docs'), []);
    eq(A.loadNews(before, done, 't_news'), []);
    eq(A.loadNews(null, done, 't_docs'), []);
  });

  test('a page that did not open is never announced as loaded', () => {
    const before = Fixtures.state();
    const failed = copy(before);
    Object.assign(failed.tabs.t_docs, { loading: false, failed: true });
    const said = A.loadNews(before, failed, 't_docs');
    eq(said, [F.hostOf(globalThis.OrbTree.findTab(failed, 't_docs').url) + ' did not open']);
    eq(A.loadNews(failed, copy(failed), 't_docs'), []);
  });

  test('spoken text is a new element, because WebKitGTK ignores changed text', () => {
    const held = Object.getOwnPropertyDescriptor(globalThis, 'document');
    const doc = globalThis.FakeDom.createDocument();
    Object.defineProperty(globalThis, 'document', { value: doc, configurable: true, writable: true });
    const node = doc.createElement('div');
    F.tell(node, 'Saved');
    const line = node.childNodes[0];
    eq([line.tagName, node.textContent], ['p', 'Saved']);
    F.tell(node, 'Saved');
    ok(node.childNodes[0] === line);
    F.tell(node, 'Removed');
    ok(node.childNodes.length === 1 && node.childNodes[0] !== line);
    F.tell(node, '');
    eq(node.childNodes.length, 0);
    if (held) Object.defineProperty(globalThis, 'document', held);
    else delete globalThis.document;
  });
})();
