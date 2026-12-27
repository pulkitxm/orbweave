(function () {
  'use strict';
  load('tests/js/dom.js');

  const dom = globalThis.FakeDom;
  const before = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const doc = dom.createDocument();
  doc.readyState = 'loading';
  Object.defineProperty(globalThis, 'document', { value: doc, configurable: true, writable: true });
  load('assets/icons.js');
  load('assets/ui.js');
  if (before) Object.defineProperty(globalThis, 'document', before);
  else delete globalThis.document;

  const { updateRow, ui } = globalThis.OrbChrome;

  function tabRow(changes) {
    return Object.assign({ kind: 'tab', id: 't1', depth: 0, title: 'Inbox', url: 'https://example.com/', favicon: 'https://example.com/i.png', active: true }, changes);
  }

  function writes(act) {
    const start = globalThis.FakeDom.writes;
    act();
    return globalThis.FakeDom.writes - start;
  }

  function rendered(row) {
    ui.state = { tabs: {} };
    const node = doc.createElement('div');
    updateRow(node, row);
    return node;
  }

  function buttons(node) {
    return node.all((child) => child.tagName === 'button').map((button) => button.attributes['aria-label']);
  }

  test('a built-in page has an icon of its own instead of a letter', () => {
    const lead = (url) => rendered(tabRow({ url, favicon: null })).childNodes[0];
    for (const [url, icon] of [['orbweave://settings', '#i-gear'], ['orbweave://chrome/start.html', '#i-search'], ['orbweave://library#archive', '#i-history']]) eq(lead(url).childNodes[0].attributes.href, icon);
    eq(lead('https://example.com/').textContent, 'I');
  });

  test('a tab row that did not change is not written again', () => {
    const node = rendered(tabRow());
    eq(writes(() => updateRow(node, tabRow())), 0);
  });

  test('rows tell a screen reader what they are and hold no extra tab stops', () => {
    const tab = rendered(tabRow({ depth: 1, index: 2, size: 5, muted: true }));
    eq(['role', 'aria-level', 'aria-posinset', 'aria-setsize', 'aria-selected', 'aria-description'].map((name) => tab.attributes[name]), ['treeitem', '2', '3', '5', 'true', 'Muted']);
    ok(tab.all((child) => child.tagName === 'button').every((button) => button.attributes.tabindex === '-1'));
    const folder = rendered({ kind: 'folder', id: 'f1', name: 'Trips', depth: 0, index: 0, size: 1, tabs: 1, collapsed: true });
    eq(['role', 'aria-label', 'aria-expanded'].map((name) => folder.attributes[name]), ['treeitem', 'Trips, 1 tab', 'false']);
  });

  test('a new title keeps the elements of the row', () => {
    const node = rendered(tabRow());
    const children = node.childNodes.slice();
    updateRow(node, tabRow({ title: 'Inbox (1)' }));
    ok(node.childNodes.every((child, index) => child === children[index]) && node.childNodes.length === children.length);
    eq(node.childNodes[1].textContent, 'Inbox (1)');
    eq([node.attributes['aria-label'], node.attributes.title], ['Inbox (1)', 'Inbox (1)']);
  });

  test('a row still gains and loses its buttons and icon', () => {
    const node = rendered(tabRow());
    updateRow(node, tabRow({ audible: true }));
    eq(buttons(node), ['Mute tab', 'Close tab']);
    updateRow(node, tabRow({ muted: true }));
    eq(buttons(node), ['Unmute tab', 'Close tab']);
    updateRow(node, tabRow({ favicon: 'https://example.com/new.png' }));
    eq(buttons(node), ['Close tab']);
    eq(node.childNodes[0].attributes.src, 'https://example.com/new.png');
  });

  test('a row that only moved writes its new place and nothing else', () => {
    const row = tabRow({ look: 1, index: 0, size: 300 });
    const node = rendered(row);
    eq(writes(() => updateRow(node, Object.assign({}, row, { title: 'Unseen', index: 1, size: 301 }), row)), 2);
    eq([node.attributes['aria-posinset'], node.attributes['aria-label']], ['2', 'Inbox']);
  });
})();
