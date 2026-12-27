(function (root) {
  'use strict';

  const doc = root.document;
  const core = root.MockCore;

  function fakePage() {
    const page = doc.createElement('div');
    page.className = 'mock-page';
    const lines = [
      ['h1', 'Roadmap 2027'],
      ['p', 'Spaces, pinned tabs and an agent-first command surface. Every action in the chrome is a registry command, so agents and people share one vocabulary.'],
      ['h2', 'Next up'],
      ['p', 'Split view, peek, tab sleeping on real timers, and prompts that speak for the site.'],
    ];
    for (const [tag, text] of lines) {
      const node = doc.createElement(tag);
      node.textContent = text;
      page.appendChild(node);
    }
    const grid = doc.createElement('div');
    grid.className = 'mock-grid';
    for (let i = 0; i < 6; i += 1) grid.appendChild(doc.createElement('span'));
    page.appendChild(grid);
    const peek = doc.createElement('div');
    peek.className = 'mock-page mock-peek';
    peek.innerHTML = '<h1>Orb-weaver spider</h1><p>Orb-weavers build spiral wheel-shaped webs in gardens, fields and forests.</p>';
    doc.body.append(page, peek);
    const place = (node, rect, show) => {
      node.hidden = !show || !rect;
      if (!rect) return;
      node.style.left = rect.x + 'px';
      node.style.top = rect.y + 'px';
      node.style.width = rect.width + 'px';
      node.style.height = rect.height + 'px';
    };
    core.onMessage((message) => {
      if (message.type !== 'layout') return;
      place(page, message.content, !!core.active().active_tab);
      place(peek, message.peek, !!message.peek);
    });
  }

  function scenario() {
    const p = core.params;
    const chrome = root.OrbChrome;
    const later = (fn, ms) => setTimeout(fn, ms || 150);
    if (p.has('palette')) later(() => chrome.openPalette(p.get('palette') || '', p.get('mode') || 'new_tab'));
    if (p.has('find')) {
      later(() => {
        chrome.openFind();
        const field = doc.querySelector('.find-field');
        field.value = p.get('find') || 'orb';
        field.dispatchEvent(new Event('input'));
      });
    }
    if (p.has('downloads')) later(() => core.deliver({ type: 'downloads' }));
    if (p.has('peek')) later(() => {
      core.state.window.peek = 't_peek';
      core.state.window.peek_mode = p.get('peek') === 'pip' ? 'pip' : 'panel';
      core.state.tabs.t_peek = { id: 't_peek', url: 'https://wiki.example.org/wiki/Orb-weaver_spider', title: 'Orb-weaver spider' };
      core.pushState();
    });
    if (p.has('split')) later(() => {
      const s = core.active();
      const count = Math.max(2, Number(p.get('split')) || 2);
      const others = core.visible(s).filter((id) => id !== s.active_tab);
      s.splits = [{ id: 'v1', tabs: [s.active_tab].concat(others.slice(0, count - 1)), layout: p.get('layout') || 'columns', focused: 0 }];
      core.pushState();
    });
    if (p.has('toast')) later(() => core.deliver({ type: 'toast', text: p.get('toast') || 'Link copied' }));
    if (p.has('empty')) {
      Object.assign(core.active(), { pinned: [], today: [], active_tab: null });
      core.state.favorites = [];
    }
    if (p.has('downloaded')) later(() => {
      const file = { download: 'd_new', name: p.get('downloaded') || 'report.pdf', state: 'in_progress', received: 1, total: 2 };
      core.state.downloads.unshift(file);
      core.pushState();
      Object.assign(file, { state: 'done', received: 2 });
      core.pushState();
    });
    if (p.has('menu')) {
      later(() => {
        const row = doc.querySelectorAll('.row-tab')[3] || doc.querySelector('.row-tab');
        if (!row) return;
        const box = row.getBoundingClientRect();
        row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: box.left + 60, clientY: box.top + 16 }));
      }, 900);
    }
    if (p.has('rename')) later(() => doc.querySelector('.row-folder').dispatchEvent(new MouseEvent('dblclick', { bubbles: true })), 200);
  }

  function boot() {
    fakePage();
    scenario();
  }

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', boot);
  else boot();
})(globalThis);
