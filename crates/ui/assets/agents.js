(function (root) {
  'use strict';

  const APPROVAL_CHOICES = [
    { decision: 'always_deny', label: 'Always deny', allow: false },
    { decision: 'deny', label: 'Deny', allow: false },
    { decision: 'allow_task', label: 'Allow for this task', allow: true },
    { decision: 'allow_once', label: 'Allow once', allow: true, primary: true },
  ];

  const AGENT_PROMPTS = ['approval', 'question', 'handoff'];

  function choice(decision) {
    return APPROVAL_CHOICES.find((c) => c.decision === decision) || null;
  }

  function approvalArgs(prompt, decision) {
    const picked = choice(decision);
    if (!prompt || !picked) return null;
    return { id: prompt.id, decision: picked.decision, allow: picked.allow };
  }

  function fromAgent(prompt) {
    return !!prompt && AGENT_PROMPTS.includes(prompt.kind);
  }

  function visible(state) {
    const policy = (state && state.settings && state.settings.agents) || {};
    return policy.enabled !== false && policy.show_activity !== false;
  }

  function ownedTabs(state) {
    const owned = new Map();
    const add = (owner, id) => {
      if (!owner) return;
      if (!owned.has(owner)) owned.set(owner, []);
      const list = owned.get(owner);
      if (!list.includes(id)) list.push(id);
    };
    const runtime = (state && state.tabs) || {};
    for (const id of Object.keys(runtime)) add(runtime[id] && runtime[id].owner, id);
    for (const agent of (state && state.agents) || []) for (const id of agent.tabs || []) add(agent.id, id);
    return owned;
  }

  function caption(agent, tabs) {
    if (agent.paused) return 'Paused';
    if (typeof agent.status === 'string' && agent.status.trim()) return agent.status.trim();
    return tabs.length === 1 ? '1 tab' : tabs.length + ' tabs';
  }

  function summaries(state) {
    const owned = ownedTabs(state);
    const runtime = (state && state.tabs) || {};
    return ((state && state.agents) || [])
      .filter((agent) => agent && typeof agent.id === 'string')
      .map((agent) => {
        const tabs = owned.get(agent.id) || [];
        const paused = !!agent.paused;
        const working = !paused && tabs.some((id) => runtime[id] && runtime[id].loading);
        return {
          key: agent.id,
          id: agent.id,
          name: agent.name || agent.id,
          current: agent.current || agent.current_tab || null,
          paused,
          working,
          caption: caption(agent, tabs),
          tabs,
        };
      });
  }

  function agentFor(state, id) {
    return ((state && state.agents) || []).find((a) => a && a.id === id) || null;
  }

  function driver(state, tabId) {
    if (!tabId) return null;
    const live = state && state.tabs && state.tabs[tabId];
    const owner = live && live.owner;
    const agents = (state && state.agents) || [];
    const byOwner = owner ? agents.find((a) => a.id === owner) : null;
    const byCurrent = agents.find((a) => (a.current || a.current_tab) === tabId);
    const agent = byOwner || byCurrent;
    if (agent) return { id: agent.id, name: agent.name || agent.id, paused: !!agent.paused };
    return owner ? { id: owner, name: owner, paused: false } : null;
  }

  function takeoverItem(state, tabId, ownerId) {
    const agent = agentFor(state, ownerId);
    const name = (agent && agent.name) || ownerId;
    if (agent && agent.paused) return { label: 'Resume ' + name, icon: 'play', command: 'agents.resume', args: { id: ownerId } };
    return { label: 'Take over from ' + name, icon: 'hand', command: 'agents.take.over', args: { tab: tabId } };
  }

  function spaceNews(before, after) {
    if (before.active_space === after.active_space) return [];
    const space = (after.spaces || []).find((s) => s.id === after.active_space);
    return space ? ['Space: ' + space.name] : [];
  }

  function downloadNews(before, after) {
    const known = new Map((before.downloads || []).map((d) => [d.download, d.state]));
    return (after.downloads || [])
      .filter((d) => known.get(d.download) !== d.state)
      .map((d) => {
        if (d.state === 'done') return d.name + ' downloaded';
        if (d.state === 'failed') return d.name + ' did not download' + (d.error ? ': ' + d.error : '');
        return d.state === 'in_progress' ? 'Downloading ' + d.name : '';
      });
  }

  function agentNews(before, after) {
    if (!visible(after)) return [];
    const name = (agent) => agent.name || agent.id;
    const was = new Map((before.agents || []).map((agent) => [agent.id, agent]));
    const now = new Set((after.agents || []).map((agent) => agent.id));
    const changed = (after.agents || []).map((agent) => {
      const old = was.get(agent.id);
      if (!old) return name(agent) + ' started';
      if (!!old.paused === !!agent.paused) return '';
      return name(agent) + (agent.paused ? ' paused' : ' resumed');
    });
    return changed.concat((before.agents || []).filter((agent) => !now.has(agent.id)).map((agent) => name(agent) + ' stopped'));
  }

  function updateNews(before, after) {
    const label = (state) => (state.update && state.update.pill && state.update.pill.label) || '';
    return label(after) === label(before) ? [] : [label(after)];
  }

  function news(before, after) {
    if (!before || !after) return [];
    return [spaceNews, downloadNews, agentNews, updateNews].flatMap((read) => read(before, after)).filter(Boolean);
  }

  root.OrbAgents = { APPROVAL_CHOICES, choice, approvalArgs, fromAgent, visible, ownedTabs, caption, summaries, agentFor, driver, takeoverItem, news };
})(globalThis);
