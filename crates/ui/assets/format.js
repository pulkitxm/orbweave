(function (root) {
  'use strict';

  const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];

  function splitUrl(url) {
    if (typeof url !== 'string' || url === '') return { scheme: '', host: '', rest: '' };
    const schemeEnd = url.indexOf(':');
    if (schemeEnd < 1) return { scheme: '', host: url, rest: '' };
    const scheme = url.slice(0, schemeEnd).toLowerCase();
    let tail = url.slice(schemeEnd + 1);
    if (tail.startsWith('//')) tail = tail.slice(2);
    const cut = tail.search(/[/?#]/);
    const authority = cut === -1 ? tail : tail.slice(0, cut);
    const rest = cut === -1 ? '' : tail.slice(cut);
    const host = authority.slice(authority.lastIndexOf('@') + 1);
    return { scheme, host, rest };
  }

  function hostOf(url) {
    const parts = splitUrl(url);
    if (parts.scheme === 'about' || parts.scheme === 'data') return url;
    if (parts.scheme === 'orbweave') return parts.host;
    return parts.host.replace(/^www\./, '');
  }

  function displayUrl(url) {
    const parts = splitUrl(url);
    if (!parts.host) return url || '';
    const host = hostOf(url);
    const rest = parts.rest === '/' ? '' : parts.rest;
    return host + rest;
  }

  function displayTitle(tab) {
    if (!tab) return '';
    if (tab.title && tab.title.trim()) return tab.title.trim();
    return displayUrl(tab.url) || 'New Tab';
  }

  function bytes(n) {
    if (typeof n !== 'number' || !isFinite(n) || n < 0) return '';
    let value = n;
    let unit = 0;
    while (value >= 1024 && unit < UNITS.length - 1) {
      value /= 1024;
      unit += 1;
    }
    const digits = unit === 0 || value >= 100 ? 0 : 1;
    return value.toFixed(digits) + ' ' + UNITS[unit];
  }

  function fraction(received, total) {
    if (!total || total <= 0) return null;
    return Math.min(1, Math.max(0, received / total));
  }

  function downloadCaption(download) {
    if (download.state === 'failed') return download.error || 'Failed';
    if (download.state === 'cancelled') return 'Cancelled';
    if (download.state === 'done') return bytes(download.total || download.received);
    const got = bytes(download.received || 0);
    return download.total ? got + ' of ' + bytes(download.total) : got;
  }

  function looksLikeUrl(text) {
    const value = (text || '').trim();
    if (!value || /\s/.test(value)) return false;
    if (hasScheme(value)) return /^(https?|file|about|orbweave|data):/i.test(value);
    if (/^localhost(:\d+)?(\/|$)/i.test(value)) return true;
    if (/^\d{1,3}(\.\d{1,3}){3}(:\d+)?(\/|$)/.test(value)) return true;
    return /^[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}(:\d+)?(\/.*)?$/i.test(value);
  }

  function hasScheme(value) {
    return /^[a-z][a-z0-9+.-]*:/i.test(value) && !/^[a-z0-9.-]+:\d+/i.test(value);
  }

  function toUrl(text) {
    const value = (text || '').trim();
    if (!looksLikeUrl(value)) return null;
    if (hasScheme(value)) return value;
    const local = /^(localhost|\d{1,3}(\.\d{1,3}){3})(:\d+)?(\/|$)/i.test(value);
    return (local ? 'http://' : 'https://') + value;
  }

  function initials(name) {
    const words = String(name || '').trim().split(/\s+/).filter(Boolean);
    if (!words.length) return '?';
    if (words.length === 1) return words[0].slice(0, 1).toUpperCase();
    return (words[0][0] + words[1][0]).toUpperCase();
  }

  root.OrbFormat = { splitUrl, hostOf, displayUrl, displayTitle, bytes, fraction, downloadCaption, looksLikeUrl, toUrl, initials };
})(globalThis);
