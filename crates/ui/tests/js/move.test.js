(function () {
  'use strict';
  const T = globalThis.OrbTree;

  const step = (key, down, change) => {
    const state = Fixtures.state();
    if (change) change(state);
    const target = T.stepTarget(T.flatten(state, {}), key, down);
    return target && [target.section, target.folder, target.index];
  };

  test('a tab moves past its neighbor and stops at the ends', () => {
    eq(step('tab:t_agent', false), ['today', null, 0]);
    eq(step('tab:t_news', true), ['today', null, 1]);
    eq(step('tab:t_agent', true), null);
    eq(step('tab:t_docs', false), null);
  });

  test('a tab moves between Today and Pinned', () => {
    eq(step('tab:t_news', false), ['pinned', null, 2]);
    eq(step('tab:t_docs', true, (state) => state.spaces[0].pinned.splice(1)), ['today', null, 0]);
  });

  test('a tab moves into an open folder and out of it again', () => {
    eq(step('tab:t_docs', true), ['pinned', 'f_work', 0]);
    eq(step('tab:t_board', false), ['pinned', null, 1]);
    const last = (state) => state.spaces[0].pinned[1].children.pop() && state.spaces[0].pinned.push({ type: 'tab', id: 't_end', url: 'https://end.example.com', title: 'End' });
    eq(step('tab:t_board', true, last), ['pinned', null, 2]);
    eq(step('tab:t_end', false, last), ['pinned', 'f_work', 1]);
  });

  test('an empty folder takes its first tab from either side', () => {
    const empty = (state) => (state.spaces[0].pinned = [{ type: 'tab', id: 't_a', title: 'A' }, { type: 'folder', id: 'f_new', name: 'New', collapsed: false, children: [] }, { type: 'tab', id: 't_b', title: 'B' }]);
    eq(step('tab:t_a', true, empty), ['pinned', 'f_new', 0]);
    eq(step('tab:t_b', false, empty), ['pinned', 'f_new', 0]);
  });

  test('folders and unknown rows do not move', () => {
    eq([step('folder:f_work', true), step('tab:gone', true)], [null, null]);
  });
})();
