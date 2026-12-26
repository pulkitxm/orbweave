(function (root) {
  'use strict';

  const doc = root.document;
  const bridge = root.orbweave;
  let settings = null;
  const reload = doc.getElementById('reload');

  if (root.location.hash === '#hung') {
    doc.getElementById('heading').textContent = 'This page does not respond';
    doc.getElementById('detail').textContent = 'It comes back by itself when it answers again. Reload it to stop waiting; anything typed into it is lost.';
  }
  reload.addEventListener('click', () => bridge.send({ type: 'stopped', choice: 'reload' }));
  reload.focus();

  const applyMotion = root.OrbTheme.watchMotion(doc, () => (settings && settings.appearance.motion) || 'system');
  applyMotion();
  bridge.on('state', (message) => {
    settings = message.state.settings;
    applyMotion();
  });
  bridge.send({ type: 'ready' });
})(globalThis);
