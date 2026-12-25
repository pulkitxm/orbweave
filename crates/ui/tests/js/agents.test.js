(function () {
  'use strict';
  const A = globalThis.OrbAgents;
  const F = globalThis.Fixtures;

  test('approval choices cover once, task, deny and always deny', () => {
    eq(A.APPROVAL_CHOICES.map((c) => c.decision).sort(), ['allow_once', 'allow_task', 'always_deny', 'deny']);
    eq(A.APPROVAL_CHOICES.filter((c) => c.primary).map((c) => c.decision), ['allow_once']);
  });

  test('approval args carry the decision and an allow flag', () => {
    const prompt = { id: 'p_1', kind: 'approval' };
    eq(A.approvalArgs(prompt, 'allow_task'), { id: 'p_1', decision: 'allow_task', allow: true });
    eq(A.approvalArgs(prompt, 'always_deny'), { id: 'p_1', decision: 'always_deny', allow: false });
    eq(A.approvalArgs(prompt, 'sometimes'), null);
    eq(A.approvalArgs(null, 'deny'), null);
  });

  test('approvals, questions and handoffs come from agents and site prompts do not', () => {
    ok(A.fromAgent({ kind: 'approval' }));
    ok(A.fromAgent({ kind: 'question' }));
    ok(A.fromAgent({ kind: 'handoff' }));
    ok(!A.fromAgent({ kind: 'permission' }));
    ok(!A.fromAgent({ kind: 'alert' }));
    ok(!A.fromAgent(null));
  });

  test('summaries list each agent with the tabs it owns', () => {
    const state = F.state();
    state.tabs.t_agent = { id: 't_agent', owner: 'a_1', loading: true };
    state.tabs.t_bg = { id: 't_bg', owner: 'a_1', background: true };
    state.agents.push({ id: 'a_2', name: 'Idle helper', tabs: [], paused: true });
    const list = A.summaries(state);
    eq(list.map((a) => a.id), ['a_1', 'a_2']);
    eq(list[0].tabs, ['t_agent', 't_bg']);
    eq(list[0].caption, 'Reading pricing');
    eq(list[0].working, true);
    eq(list[1].tabs, []);
    eq(list[1].caption, 'Paused');
    eq(list[1].working, false);
    eq(A.summaries(null), []);
  });

  test('agents without an id are skipped and a blank status shows the tab count', () => {
    const state = F.state();
    state.agents = [{ id: 'a_3', tabs: ['t_news'], status: '  ' }, { name: 'no id' }];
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
    eq(A.driver(state, 't_agent'), { id: 'a_1', name: 'Research agent', paused: false });
    eq(A.driver(state, 't_news'), null);
    state.agents[0].current_tab = 't_news';
    eq(A.driver(state, 't_news'), { id: 'a_1', name: 'Research agent', paused: false });
    state.tabs.t_docs.owner = 'a_gone';
    eq(A.driver(state, 't_docs'), { id: 'a_gone', name: 'a_gone', paused: false });
    eq(A.driver(state, null), null);
  });

  test('take over turns into resume while the agent is paused', () => {
    const state = F.state();
    eq(A.takeoverItem(state, 't_agent', 'a_1').command, 'agents.take.over');
    eq(A.takeoverItem(state, 't_agent', 'a_1').args, { tab: 't_agent' });
    state.agents[0].paused = true;
    const resume = A.takeoverItem(state, 't_agent', 'a_1');
    eq(resume.command, 'agents.resume');
    eq(resume.args, { id: 'a_1' });
    eq(A.takeoverItem(state, 't_x', 'a_gone').label, 'Take over from a_gone');
  });
})();
