(function (root) {
  'use strict';

  const doc = root.document;
  const bridge = root.orbweave;
  let settings = null;
  const back = doc.getElementById('back');
  const open = doc.getElementById('open');

  function choose(choice) {
    return () => bridge.send({ type: 'warning', choice });
  }

  if (open) doc.getElementById('host').textContent = decodeURIComponent(root.location.hash.slice(1));
  doc.querySelectorAll('[data-choice]').forEach((button) => button.addEventListener('click', choose(button.dataset.choice)));
  doc.addEventListener('keydown', (event) => {
    const leaves = event.key === 'Escape';
    if (!leaves && (event.key !== 'Enter' || !open || event.target !== open)) return;
    event.preventDefault();
    if (leaves && !event.repeat) choose('back')();
  });
  const facts = Array.from(doc.querySelectorAll('h1, p')).filter((node) => root.getComputedStyle(node).display !== 'none');
  facts.forEach((node, at) => (node.id = node.id || 'fact-' + at));
  back.setAttribute('aria-describedby', facts.map((node) => node.id).join(' '));
  back.focus();

  const applyMotion = root.OrbTheme.watchMotion(doc, () => (settings && settings.appearance.motion) || 'system');
  applyMotion();
  bridge.on('state', (message) => {
    settings = message.state.settings;
    applyMotion();
  });
  bridge.send({ type: 'ready' });
})(globalThis);
