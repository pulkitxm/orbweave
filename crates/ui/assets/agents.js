(function (root) {
  'use strict';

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

  function summaries(state) {
    const owned = ownedTabs(state);
    const runtime = (state && state.tabs) || {};
    return ((state && state.agents) || [])
      .filter((agent) => agent && typeof agent.id === 'string')
      .map((agent) => {
        const tabs = owned.get(agent.id) || [];
        const working = tabs.some((id) => runtime[id] && runtime[id].loading);
        return {
          key: agent.id,
          id: agent.id,
          name: agent.name || agent.id,
          current: agent.current || null,
          working,
          caption: tabs.length === 1 ? '1 tab' : tabs.length + ' tabs',
          tabs,
        };
      });
  }

  function driver(state, tabId) {
    if (!tabId) return null;
    const live = state && state.tabs && state.tabs[tabId];
    const owner = live && live.owner;
    const agents = (state && state.agents) || [];
    const byOwner = owner ? agents.find((a) => a.id === owner) : null;
    const byCurrent = agents.find((a) => a.current === tabId);
    const agent = byOwner || byCurrent;
    if (agent) return { id: agent.id, name: agent.name || agent.id };
    return owner ? { id: owner, name: owner } : null;
  }

  root.OrbAgents = { visible, ownedTabs, summaries, driver };
})(globalThis);
