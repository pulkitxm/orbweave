(function () {
  'use strict';
  const L = globalThis.OrbLibraryPage;
  const NOW = new Date(2027, 0, 10, 12).getTime();
  const saved = (from, count) => Array.from({ length: count }, (_, at) => ({ item: 'r' + (from + at), url: 'https://example.com/', title: 'Page', space: 's1', added_ms: NOW - (from + at) * 86400000, read: false }));

  test('5000 saved pages form one list in the order they came', () => {
    const log = L.createLog(L.SOURCES.reading);
    for (let from = 0; from < 5000; from += L.PAGE) L.place(log, saved(from, L.PAGE), NOW);
    const entries = L.allBlocks(log).flatMap((block) => block.entries);
    eq([log.count, log.days.length, log.days[0].label], [5000, 1, '']);
    eq([entries[0].item, entries[4999].item], ['r0', 'r4999']);
    ok(L.allBlocks(log).every((block) => block.entries.length <= L.BLOCK));
  });

  test('an entry that moved into the next page is listed once', () => {
    const log = L.createLog(L.SOURCES.reading);
    L.place(log, saved(0, 10), NOW);
    L.place(log, saved(9, 10), NOW);
    eq(log.count, 19);
  });
})();
