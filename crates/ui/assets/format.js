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

  function addressOf(url) {
    return /^orbweave:\/\/(start|chrome\/start\.html)\/?$/.test(url) ? '' : url;
  }

  function displayTitle(tab) {
    if (!tab) return '';
    if (tab.title && tab.title.trim()) return tab.title.trim();
    return displayUrl(tab.url) || 'New tab';
  }

  function bytes(n) {
    if (typeof n !== 'number' || !isFinite(n) || n < 0) return '';
    let value = n;
    let unit = 0;
    while (value >= 1000 && unit < UNITS.length - 1) {
      value /= 1024;
      unit += 1;
    }
    if (unit === 0) return Math.round(value) + ' B';
    const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
    return value.toFixed(digits) + ' ' + UNITS[unit];
  }

  function middle(text, max) {
    const value = String(text || '');
    if (value.length <= max) return value;
    const dot = value.lastIndexOf('.');
    const tail = dot > 0 && value.length - dot <= 8 ? value.slice(dot - 3) : value.slice(-Math.floor(max / 3));
    return value.slice(0, Math.max(1, max - tail.length - 1)) + '\u2026' + tail;
  }

  function timeLeft(received, total, elapsedMs) {
    if (!total || !received || !elapsedMs || received >= total) return '';
    const seconds = ((total - received) * elapsedMs) / received / 1000;
    if (seconds < 60) return 'Under 1 min left';
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return minutes + ' min left';
    const hours = Math.round(minutes / 60);
    return hours === 1 ? '1 hour left' : hours + ' hours left';
  }

  function count(n) {
    if (typeof n !== 'number' || !isFinite(n)) return '';
    if (n < 1000) return String(n);
    if (n < 10000) return (Math.round(n / 100) / 10).toFixed(1).replace(/\.0$/, '') + 'K';
    return Math.round(n / 1000) + 'K';
  }

  function day(ms, now) {
    const start = (at) => new Date(at).setHours(0, 0, 0, 0);
    const days = Math.round((start(now) - start(ms)) / 86400000);
    if (days <= 0) return 'Today';
    if (days === 1) return 'Yesterday';
    const year = new Date(ms).getFullYear() === new Date(now).getFullYear() ? undefined : 'numeric';
    return new Date(ms).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long', year });
  }

  let clock = null;

  function time(ms) {
    clock = clock || new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
    return clock.format(ms);
  }

  function ago(ms, now) {
    const seconds = Math.max(0, Math.round((now - ms) / 1000));
    if (seconds < 60) return 'Just now';
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return minutes + ' min ago';
    const hours = Math.round(minutes / 60);
    if (hours < 24) return hours === 1 ? '1 hour ago' : hours + ' hours ago';
    const days = Math.round(hours / 24);
    return days === 1 ? 'Yesterday' : days + ' days ago';
  }

  function fraction(received, total) {
    if (!total || total <= 0) return null;
    return Math.min(1, Math.max(0, received / total));
  }

  function downloadCaption(download, now) {
    if (download.state === 'failed') return download.error || 'Failed';
    if (download.state === 'done') return bytes(download.total || download.received);
    const got = bytes(download.received || 0);
    const left = timeLeft(download.received, download.total, typeof download.started_ms === 'number' && now ? now - download.started_ms : 0);
    const whole = bytes(download.total || 0);
    const unit = whole.slice(whole.indexOf(' '));
    const sizes = download.total ? (got.endsWith(unit) ? got.slice(0, -unit.length) : got) + ' of ' + whole : got;
    return left ? left + ', ' + sizes : sizes;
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

  function security(url, failed) {
    if (failed) return 'none';
    if (/^https:/i.test(url)) return 'secure';
    return /^http:/i.test(url) && !/^http:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/i.test(url) ? 'insecure' : 'none';
  }

  function siteKey(url) {
    const match = /^(https?):\/\/([^\/?#]*)/i.exec(String(url || ''));
    if (!match) return '';
    const authority = match[2].slice(match[2].lastIndexOf('@') + 1);
    const host = authority.startsWith('[') ? authority.slice(0, authority.indexOf(']') + 1) : authority.split(':')[0];
    return host.replace(/^(www\.)+/i, '').toLowerCase();
  }

  function tell(node, text) {
    if (node.textContent === text) return;
    const line = root.document.createElement('p');
    line.className = 'told';
    line.textContent = text;
    node.replaceChildren(...(text ? [line] : []));
  }

  function answersEscape(doc) {
    doc.addEventListener('keydown', (event) => {
      const asked = event.key === 'Escape' && !event.defaultPrevented && event.target.closest('[data-confirm="true"]');
      if (!asked) return;
      event.preventDefault();
      asked.blur();
      asked.focus();
    });
  }

  root.OrbFormat = { addressOf, day, time, security, siteKey, splitUrl, hostOf, displayUrl, displayTitle, bytes, middle, timeLeft, count, ago, fraction, downloadCaption, looksLikeUrl, toUrl, initials, tell, answersEscape };
})(globalThis);
