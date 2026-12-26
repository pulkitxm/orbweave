(function () {
  'use strict';
  const I = globalThis.OrbImportPage;
  const FOUND = [
    { browser: 'chrome', profile: 'Default', path: '/x/Default/Bookmarks' },
    { browser: 'chrome', profile: 'Profile 1', path: '/x/Profile 1/Bookmarks' },
    { browser: 'firefox', profile: 'abc123.default-release', path: '/x/b.jsonlz4' },
  ];

  test('every browser and profile found gets its own card', () => {
    const cards = I.cards(FOUND, 'linux');
    eq(cards.map((card) => card.title), ['Chrome', 'Chrome', 'Firefox']);
    eq(cards.map((card) => card.detail), ['Default profile, Bookmarks', 'Profile 1, Bookmarks', 'default-release, Bookmarks']);
    eq(cards[2].args, { profile: 'abc123.default-release' });
    eq(I.cards([], 'linux'), []);
    eq(I.cards([{ browser: 'netscape', profile: 'Default' }], 'linux'), []);
  });

  test('Safari is offered on macOS even when macOS hides its file', () => {
    eq(I.cards([], 'macos'), [{ browser: 'safari', title: 'Safari', detail: 'Bookmarks and Reading List', args: {} }]);
    eq(I.cards([{ browser: 'safari', profile: 'Default' }], 'macos').length, 1);
  });

  test('preview rows work with only a name and a link count', () => {
    eq(I.spaceRows({ spaces: [{ space: 's1', name: 'Chrome', links: 1, created: true }] }), [
      { id: 's1', name: 'Chrome', icon: '', color: null, created: true, links: 1, detail: '1 link' },
    ]);
    eq(I.spaceRows(null), []);
  });

  test('preview rows show the icon, color and counts when they are there', () => {
    const [row] = I.spaceRows({ spaces: [{ space: 's1', name: 'Work', icon: 'W', color: '#2F9E8F', links: 9, pinnedLinks: 6, folders: 1, todayLinks: 3, created: true }] });
    eq([row.icon, row.color, row.detail], ['W', '#2f9e8f', '6 pinned tabs, 1 folder, 3 Today tabs']);
    const [bad] = I.spaceRows({ spaces: [{ space: 's1', name: 'Work', color: 'url(x)', links: 0, pinnedLinks: 'many' }] });
    eq([bad.color, bad.detail], [null, '0 links']);
  });

  test('the way on leads to the first new Space', () => {
    const rows = I.spaceRows({ spaces: [{ space: 's1', name: 'Old', created: false }, { space: 's2', name: 'New', created: true }] });
    eq(I.destination(rows).id, 's2');
    eq(I.destination(rows.slice(0, 1)).id, 's1');
    eq(I.destination([]), null);
  });

  test('nothing new means nothing to import', () => {
    eq(I.summary({ links: 0, favorites: 0 }), { links: 0, favorites: 0, any: false });
    eq(I.summary({ links: 3, favorites: 3 }).any, true);
    eq(I.summary(null).any, false);
  });

  test('file paths are cleaned and checked before the import runs', () => {
    eq(I.cleanPath(' "/home/ada/Book marks" '), '/home/ada/Book marks');
    for (const path of ['/home/ada/Bookmarks', 'C:\\Users\\ada\\Bookmarks', 'c:/Bookmarks', '\\\\nas\\Bookmarks']) eq(I.pathProblem(path), '');
    for (const path of ['', 'Bookmarks', '~/Bookmarks', './a.json']) ok(I.pathProblem(path), path);
    ok(I.pathProblem('/home/ada/bookmarks.html').includes('HTML'));
  });

  test('a Safari file that macOS protects leads to Full Disk Access', () => {
    const refused = { message: 'import: could not read /Users/ada/Library/Safari/Bookmarks.plist: Operation not permitted (os error 1)' };
    for (const error of [refused, { message: 'Safari was not found on this computer' }]) {
      const told = I.explain(error, 'safari', 'macos', false);
      ok(told.text.includes('Full Disk Access'), JSON.stringify(told));
    }
    ok(!I.explain(refused, 'safari', 'linux', true).text.includes('Full Disk Access'));
    ok(!I.explain({ message: 'import: could not read /a: No such file or directory (os error 2)' }, 'safari', 'macos', true).text.includes('Full Disk Access'));
  });

  test('errors say what happened and what to do next', () => {
    const title = (message, fromFile) => I.explain({ message }, 'chrome', 'linux', fromFile).title;
    eq(title('import: could not read /a: No such file or directory (os error 2)', true), 'There is no file at this path');
    eq(title('import: could not read /a: Permission denied (os error 13)', true), 'orbweave is not allowed to read this file');
    eq(title('import: could not read /a: Is a directory (os error 21)', true), 'This path is a folder');
    eq(title('no Chrome profile named Profile 9', false), 'Chrome bookmarks were not found');
    eq(title('import: Bookmarks has no roots', true), 'This file could not be read as Chrome bookmarks');
    eq(title('', false), 'The import did not work');
  });

  test('error text is found however the browser wraps it', () => {
    eq(I.reason({ message: 'a' }), 'a');
    eq(I.reason({ error: { code: 'not_found', message: 'b' } }), 'b');
    eq(I.reason({ usage: 'c' }), 'c');
    eq(I.reason({ internal: 'd' }), 'd');
    eq(I.reason(null), '');
  });
})();
