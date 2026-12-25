(function (root) {
  'use strict';

  const FALLBACK = { color: '#7c6cf2', accent: '#f26c9c' };

  function parseHex(value) {
    if (typeof value !== 'string') return null;
    const hex = value.trim().replace(/^#/, '');
    if (!/^[0-9a-fA-F]{3}$|^[0-9a-fA-F]{6}$/.test(hex)) return null;
    const full = hex.length === 3 ? hex.split('').map((c) => c + c).join('') : hex;
    return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16));
  }

  function toHex(rgb) {
    return '#' + rgb.map((c) => Math.round(Math.min(255, Math.max(0, c))).toString(16).padStart(2, '0')).join('');
  }

  function mix(a, b, amount) {
    return a.map((c, i) => c + (b[i] - c) * amount);
  }

  function luminance(rgb) {
    const linear = rgb.map((c) => {
      const s = c / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
  }

  function safeColor(value, fallback) {
    const rgb = parseHex(value);
    return rgb ? toHex(rgb) : fallback;
  }

  function themeVars(theme) {
    const base = parseHex(theme && theme.color) || parseHex(FALLBACK.color);
    return { '--space-color': toHex(base) };
  }

  function motion(setting, osReduces) {
    if (setting === 'full') return 'full';
    if (setting === 'reduced') return 'reduce';
    if (setting === 'off') return 'off';
    return osReduces ? 'reduce' : 'full';
  }

  function watchMotion(doc, current) {
    const query = root.matchMedia ? root.matchMedia('(prefers-reduced-motion: reduce)') : null;
    const apply = () => {
      const next = motion(current(), !!(query && query.matches));
      if (doc.documentElement.dataset.motion !== next) doc.documentElement.dataset.motion = next;
    };
    if (query && query.addEventListener) query.addEventListener('change', apply);
    return apply;
  }

  function animates(doc) {
    return doc.documentElement.dataset.motion !== 'reduce' && doc.documentElement.dataset.motion !== 'off';
  }

  root.OrbTheme = { parseHex, toHex, mix, luminance, safeColor, themeVars, motion, watchMotion, animates };
})(globalThis);
