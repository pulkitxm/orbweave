(function (root) {
  'use strict';

  const doc = root.document;
  const core = root.MockCore;

  function fakePage() {
    const frame = doc.getElementById('frame');
    if (!frame) return;
    const log = doc.createElement('div');
    log.className = 'echo';
    const page = doc.createElement('div');
    page.className = 'mock-page';
    const lines = [
      ['h1', 'Roadmap 2027'],
      ['p', 'Spaces, pinned tabs and an agent-first command surface. Every action in the chrome is a registry command, so agents and people share one vocabulary.'],
      ['h2', 'Next up'],
      ['p', 'Hover reveal for the hidden sidebar, smarter tab sleeping, and approvals for sensitive agent actions.'],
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
    frame.append(page, log);
    core.onMessage((message) => {
      if (message.type !== 'invoke' && message.type !== 'layout') return;
      const line = doc.createElement('div');
      line.textContent = message.type === 'invoke' ? message.command + ' ' + JSON.stringify(message.args) : 'layout ' + JSON.stringify(message.content) + (message.overlay ? ' overlay' : '');
      log.prepend(line);
      while (log.childNodes.length > 5) log.lastChild.remove();
    });
  }

  function scenario() {
    const p = core.params;
    const chrome = root.OrbChrome;
    if (p.has('palette')) setTimeout(() => chrome.openPalette(p.get('palette') || '', 'search'), 120);
    if (p.has('find')) setTimeout(() => chrome.openFind(), 120);
    if (p.has('downloads')) setTimeout(() => core.deliver({ type: 'overlay', kind: 'downloads' }), 120);
    if (p.has('peek')) setTimeout(() => core.deliver({ type: 'overlay', kind: 'peek', tab: 't_peek', url: 'https://wiki.example.org/wiki/Orb-weaver_spider', title: 'Orb-weaver spider' }), 120);
    if (p.has('toast')) setTimeout(() => core.deliver({ type: 'toast', message: 'Copied link' }), 120);
    if (p.has('menu')) {
      setTimeout(() => {
        const row = doc.querySelector('.row.tab:nth-child(4)') || doc.querySelector('.row.tab');
        if (!row) return;
        const box = row.getBoundingClientRect();
        row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: box.left + 60, clientY: box.top + 16 }));
      }, 200);
    }
    if (p.has('reveal')) setTimeout(() => doc.querySelector('.edge').dispatchEvent(new PointerEvent('pointerenter')), 120);
    if (p.has('rename')) setTimeout(() => doc.querySelector('.row.folder').dispatchEvent(new MouseEvent('dblclick', { bubbles: true })), 150);
  }

  function boot() {
    fakePage();
    scenario();
  }

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', boot);
  else boot();
})(globalThis);
