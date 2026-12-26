(function (root) {
  'use strict';

  const doc = root.document;
  const [, faults, address] = /^#([a-z,]*);(.*)$/s.exec(root.location.hash) || ['', '', ''];
  const site = /^[a-z]+:\/\/([^/?#]+)/i.exec(address);

  doc.documentElement.dataset.faults = faults.replaceAll(',', ' ');
  doc.addEventListener('DOMContentLoaded', () => {
    doc.title = site ? site[1] : address;
    doc.getElementById('address').textContent = address;
  });
})(globalThis);
