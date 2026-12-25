(function (root) {
  'use strict';

  const APPROVAL_CHOICES = [
    { decision: 'always_deny', label: 'Always deny', allow: false },
    { decision: 'deny', label: 'Deny', allow: false },
    { decision: 'allow_task', label: 'Allow for this task', allow: true },
    { decision: 'allow_once', label: 'Allow once', allow: true, primary: true },
  ];

  function choice(decision) {
    return APPROVAL_CHOICES.find((c) => c.decision === decision) || null;
  }

  function approvalArgs(prompt, decision) {
    const picked = choice(decision);
    if (!prompt || !picked) return null;
    return { id: prompt.id, decision: picked.decision, allow: picked.allow };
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
    const walk = (nodes) => {
      for (const node of nodes || []) {
        if (node.type === 'folder') walk(node.children);
        else add((runtime[node.id] && runtime[node.id].owner) || node.owner, node.id);
      }
    };
    for (const space of (state && state.spaces) || []) {
      walk(space.pinned);
      walk(space.today);
    }
    for (const id of Object.keys(runtime)) add(runtime[id] && runtime[id].owner, id);
    return owned;
  }

  function caption(agent) {
    if (agent.paused) return 'Paused';
    return typeof agent.status === 'string' && agent.status.trim() ? agent.status.trim() : 'Idle';
  }

  function summaries(state) {
    const owned = ownedTabs(state);
    return ((state && state.agents) || [])
      .filter((agent) => agent && typeof agent.id === 'string')
      .map((agent) => {
        const tabs = owned.get(agent.id) || [];
        const paused = !!agent.paused;
        const working = !paused && typeof agent.status === 'string' && agent.status.trim() !== '';
        return {
          key: agent.id,
          id: agent.id,
          name: agent.name || agent.id,
          color: agent.color || null,
          paused,
          working,
          caption: caption(agent),
          tabs,
        };
      });
  }

  function agentFor(state, id) {
    return ((state && state.agents) || []).find((a) => a && a.id === id) || null;
  }

  function takeoverItem(state, tabId, ownerId) {
    const agent = agentFor(state, ownerId);
    const name = (agent && agent.name) || ownerId;
    if (agent && agent.paused) return { label: 'Resume ' + name, icon: 'play', command: 'agents.resume', args: { id: ownerId } };
    return { label: 'Take over from ' + name, icon: 'hand', command: 'agents.take.over', args: { tab: tabId } };
  }

  root.OrbAgents = { APPROVAL_CHOICES, choice, approvalArgs, visible, ownedTabs, caption, summaries, agentFor, takeoverItem };
})(globalThis);
