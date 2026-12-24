(function (root) {
  'use strict';

  const FALLBACK = { color: '#7c6cf2', accent: '#f26c9c' };
  const WHITE = [255, 255, 255];
  const NIGHT = [18, 18, 24];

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

  function themeVars(theme, dark) {
    const base = parseHex(theme && theme.color) || parseHex(FALLBACK.color);
    const accent = parseHex(theme && theme.accent) || base;
    const ground = dark ? NIGHT : WHITE;
    const strength = dark ? 0.72 : 0.62;
    const start = mix(base, ground, strength);
    const end = mix(accent, ground, strength + 0.06);
    const middle = mix(start, end, 0.5);
    return {
      '--space-start': toHex(start),
      '--space-end': toHex(end),
      '--space-mid': toHex(middle),
      '--space-color': toHex(base),
      '--space-accent': toHex(accent),
      '--space-ink': luminance(middle) > 0.45 ? '#1d1b22' : '#f4f2f8',
    };
  }

  root.OrbTheme = { parseHex, toHex, mix, luminance, safeColor, themeVars };
})(globalThis);
