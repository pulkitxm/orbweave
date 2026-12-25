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

  test('summaries count owned tabs from the tree and runtime entries', () => {
    const state = F.state();
    state.tabs.t_bg = { id: 't_bg', owner: 'a_1', background: true };
    state.agents.push({ id: 'a_2', name: 'Idle helper', paused: true, status: 'Reading' });
    const list = A.summaries(state);
    eq(list.map((a) => a.id), ['a_1', 'a_2']);
    eq(list[0].tabs, ['t_agent', 't_bg']);
    eq(list[0].caption, 'Reading pricing');
    eq(list[0].working, true);
    eq(list[1].tabs, []);
    eq(list[1].caption, 'Paused');
    eq(list[1].working, false);
  });

  test('agents without a status read as idle', () => {
    const state = F.state();
    state.agents = [{ id: 'a_3', status: '  ' }, { name: 'no id' }];
    const list = A.summaries(state);
    eq(list.length, 1);
    eq(list[0].name, 'a_3');
    eq(list[0].caption, 'Idle');
    eq(A.summaries(null), []);
  });

  test('the activity panel follows the agent settings', () => {
    const state = F.state();
    ok(A.visible(state));
    state.settings.agents = { enabled: true, show_activity: false };
    ok(!A.visible(state));
    state.settings.agents = { enabled: false, show_activity: true };
    ok(!A.visible(state));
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
