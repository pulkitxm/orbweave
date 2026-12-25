(function () {
  'use strict';
  const T = globalThis.OrbTasksPage;
  const SPACES = [{ id: 's1', name: 'Home' }, { id: 's2', name: 'Work' }];
  const TABS = [
    { tab: 't1', title: 'beta', url: 'https://b.test/', space: 's2', owner: null, sleeping: false },
    { tab: 't2', title: 'Alpha', url: 'https://a.test/', space: 's1', owner: null, sleeping: true },
    { tab: 't10', title: '', url: 'https://c.test/x', space: 's1', owner: 'helper', sleeping: false },
  ];
  const usage = new Map([['t1', { memory: 2048, cpu: null }], ['t2', { memory: 999999, cpu: 5 }], ['t10', { memory: 4096, cpu: 1.25 }]]);
  const rows = () => T.rowsOf(TABS, SPACES, usage);
  const order = (key, dir) => T.sorted(rows(), { key, order: dir }).map((row) => row.id);

  test('task rows name the Space, the state and who opened the tab', () => {
    eq(rows()[0], { id: 't1', title: 'beta', detail: 'b.test', space: 'Work', state: 'Awake', memory: 2048, cpu: null });
    eq(rows()[2].title, 'c.test/x');
    eq(rows()[2].detail, 'c.test/x, opened by helper');
    eq(T.rowsOf([{ tab: 't4', title: 'Library', url: 'orbweave://chrome/library.html', sleeping: false }], [], new Map())[0].detail, 'Built-in page');
    eq(T.rowsOf(null, null, new Map()), []);
  });

  test('a sleeping tab never shows old numbers', () => {
    eq([rows()[1].state, rows()[1].memory, rows()[1].cpu], ['Asleep', null, null]);
  });

  test('task columns sort both ways with missing numbers last', () => {
    eq(order('title', 'ascending'), ['t2', 't1', 't10']);
    eq(order('title', 'descending'), ['t10', 't1', 't2']);
    eq(order('space', 'ascending'), ['t2', 't10', 't1']);
    eq(order('state', 'ascending'), ['t2', 't1', 't10']);
    eq(order('memory', 'ascending'), ['t1', 't10', 't2']);
    eq(order('memory', 'descending'), ['t10', 't1', 't2']);
    eq(order('cpu', 'descending'), ['t10', 't2', 't1']);
  });

  test('a column header flips its own order and starts numbers from the top', () => {
    eq(T.nextSort({ key: 'title', order: 'ascending' }, 'title'), { key: 'title', order: 'descending' });
    eq(T.nextSort({ key: 'title', order: 'descending' }, 'memory'), { key: 'memory', order: 'descending' });
    eq(T.nextSort({ key: 'memory', order: 'descending' }, 'space'), { key: 'space', order: 'ascending' });
  });

  test('CPU is the share of time used between two samples', () => {
    const first = T.usageOf({ memory_bytes: 1536, cpu_ms: 400 }, undefined, 1000);
    eq(first, { memory: 1536, cpu: null, spent: 400, at: 1000 });
    eq(T.usageOf({ memory_bytes: 2048, cpu_ms: 500 }, first, 3000).cpu, 5);
    eq(T.usageOf({ memory_bytes: 2048, cpu_ms: 10 }, first, 3000).cpu, null);
  });

  test('numbers the system does not give read as not measured', () => {
    eq(T.usageOf({ memory_bytes: null, cpu_ms: null }, undefined, 5), { memory: null, cpu: null, spent: null, at: 5 });
    eq(T.usageOf(null, undefined, 5), { memory: null, cpu: null, spent: null, at: 5 });
    eq([T.memoryText(null), T.cpuText(null)], ['Not measured', 'Not measured']);
    eq([T.memoryText(1536), T.cpuText(0)], ['1.50 KB', '0.0%']);
  });

  test('only awake web pages are measured', () => {
    eq(TABS.filter(T.measurable).map((tab) => tab.tab), ['t1', 't10']);
    ok(!T.measurable({ url: 'orbweave://tasks', sleeping: false }));
    ok(!T.measurable({ url: 'about:blank', sleeping: false }));
  });

  test('refreshes stay at least two seconds apart', () => {
    eq(T.REFRESH, 2000);
    eq(T.delay(-Infinity, 50), 0);
    eq(T.delay(1000, 1500), 1500);
    eq(T.delay(1000, 9000), 0);
  });
})();
