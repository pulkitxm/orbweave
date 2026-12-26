(function (root) {
  'use strict';

  const doc = root.document;
  const bridge = root.orbweave;
  let settings = null;

  function choose(choice) {
    return () => bridge.send({ type: 'warning', choice });
  }

  doc.getElementById('host').textContent = decodeURIComponent(root.location.hash.slice(1));
  doc.getElementById('back').addEventListener('click', choose('back'));
  doc.getElementById('open').addEventListener('click', choose('open'));
  doc.getElementById('back').focus();

  const applyMotion = root.OrbTheme.watchMotion(doc, () => (settings && settings.appearance.motion) || 'system');
  bridge.on('state', (message) => {
    settings = message.state.settings;
    applyMotion();
  });
  bridge.send({ type: 'ready' });
})(globalThis);
