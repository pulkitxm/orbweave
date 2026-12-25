(function () {
  'use strict';
  const A = globalThis.OrbAgents;
  const F = globalThis.Fixtures;

  test('summaries list each agent with the tabs it owns', () => {
    const state = F.state();
    state.tabs.t_agent = { id: 't_agent', owner: 'a_1', loading: true };
    state.tabs.t_bg = { id: 't_bg', owner: 'a_1', background: true };
    state.agents.push({ id: 'a_2', name: 'Idle helper', tabs: [] });
    const list = A.summaries(state);
    eq(list.map((a) => a.id), ['a_1', 'a_2']);
    eq(list[0].tabs, ['t_agent', 't_bg']);
    eq(list[0].caption, '2 tabs');
    eq(list[0].working, true);
    eq(list[1].tabs, []);
    eq(list[1].working, false);
    eq(A.summaries(null), []);
  });

  test('agents without an id are skipped', () => {
    const state = F.state();
    state.agents = [{ id: 'a_3', tabs: ['t_news'] }, { name: 'no id' }];
    const list = A.summaries(state);
    eq(list.length, 1);
    eq(list[0].name, 'a_3');
    eq(list[0].caption, '1 tab');
  });

  test('the activity view follows the agent settings', () => {
    const state = F.state();
    ok(A.visible(state));
    state.settings.agents = { enabled: true, show_activity: false };
    ok(!A.visible(state));
    state.settings.agents = { enabled: false, show_activity: true };
    ok(!A.visible(state));
  });

  test('the driver of a tab is its owner or the agent focused on it', () => {
    const state = F.state();
    state.tabs.t_agent = { id: 't_agent', owner: 'a_1' };
    eq(A.driver(state, 't_agent'), { id: 'a_1', name: 'Research agent' });
    eq(A.driver(state, 't_news'), null);
    state.agents[0].current = 't_news';
    eq(A.driver(state, 't_news'), { id: 'a_1', name: 'Research agent' });
    state.tabs.t_docs.owner = 'a_gone';
    eq(A.driver(state, 't_docs'), { id: 'a_gone', name: 'a_gone' });
    eq(A.driver(state, null), null);
  });
})();
