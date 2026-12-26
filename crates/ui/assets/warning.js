(function (root) {
  'use strict';

  const doc = root.document;
  const bridge = root.orbweave;
  let settings = null;
  const back = doc.getElementById('back');

  function choose(choice) {
    return () => bridge.send({ type: 'warning', choice });
  }

  doc.getElementById('host').textContent = decodeURIComponent(root.location.hash.slice(1));
  back.addEventListener('click', choose('back'));
  doc.getElementById('open').addEventListener('click', choose('open'));
  const facts = Array.from(doc.querySelectorAll('h1, p'));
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
