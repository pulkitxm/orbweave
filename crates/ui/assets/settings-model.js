(function (root) {
  'use strict';

  const option = (value, label) => ({ value, label });

  const SECTIONS = root.OrbSettingsFields;

  const PLATFORMS = { macos: 'macOS', windows: 'Windows', linux: 'Linux' };

  const TARGETS = [
    option('local', 'This computer'),
    option('icloud', 'iCloud Drive'),
    option('one_drive', 'OneDrive'),
    option('dropbox', 'Dropbox'),
    option('google_drive', 'Google Drive'),
    option('box', 'Box'),
    option('folder', 'Folder'),
    option('github', 'GitHub'),
  ];

  const TARGET_DETAILS = {
    folder: { name: 'path', label: 'Backup folder', choose: true, error: 'Choose a folder' },
    github: { name: 'repo', label: 'GitHub repository', placeholder: 'owner/repository', error: 'Enter a repository as owner/repository' },
  };

  const CHANNELS = [option('stable', 'Stable'), option('beta', 'Beta'), option('nightly', 'Nightly')];

  const SEARCH_ABOVE = 8;

  const ADDRESS_FIELDS = [
    { key: 'name', label: 'Full name', parts: ['given-name', 'family-name'], mark: ' ' },
    { key: 'organization', label: 'Company' },
    { key: 'street-address', label: 'Street address', parts: ['address-line1', 'address-line2', 'address-line3'], mark: '\n', lines: true },
    { key: 'address-level2', label: 'City' },
    { key: 'address-level1', label: 'State or region' },
    { key: 'postal-code', label: 'Postal code' },
    { key: 'country', label: 'Country', parts: ['country-name'], mark: ' ' },
    { key: 'tel', label: 'Phone' },
    { key: 'email', label: 'Email' },
  ];

  const NAME_DIGITS = 8;

  const EVERY_SPACE = '*';

  const FILLER = new Set('a all an and are as at be before by can change disable do does each enable every for from go goes how i in instead into is it its me my new of off on one or our set so stop than that the then they this to turn up use want what when where which with you your'.split(' '));

  const PLACES = [['title', 10], ['words', 7], ['near', 3], ['rest', 1]];

  const SHORTCUT_WORDS = {
    'space.create': 'incognito inprivate private browsing window secret',
    'zoom.in': 'bigger larger text size',
    'zoom.out': 'smaller text size',
    'zoom.reset': 'normal text size',
  };

  function get(object, key) {
    return key.split('.').reduce((value, part) => (value == null ? undefined : value[part]), object);
  }

  function field(key) {
    for (const section of SECTIONS) {
      const found = section.fields.find((f) => f.key === key);
      if (found) return found;
    }
    return null;
  }

  function coerce(spec, raw) {
    switch (spec.type) {
      case 'toggle':
        return { ok: true, value: raw === true || raw === 'true' || raw === 'on' };
      case 'number': {
        const n = typeof raw === 'number' ? raw : Number(String(raw).trim());
        if (String(raw).trim() === '' || !isFinite(n)) return { ok: false, error: 'Enter a number' };
        const rounded = Math.round(n);
        if (rounded < spec.min || rounded > spec.max) return { ok: false, error: 'Between ' + spec.min + ' and ' + spec.max };
        return { ok: true, value: rounded };
      }
      case 'select': {
        const match = spec.options.find((o) => String(o.value) === String(raw));
        return match ? { ok: true, value: match.value } : { ok: false, error: 'Unknown choice' };
      }
      case 'text': {
        const value = String(raw == null ? '' : raw).trim();
        return { ok: true, value: value === '' && spec.nullable ? null : value };
      }
      case 'engine':
        return typeof raw === 'string' && raw ? { ok: true, value: raw } : { ok: false, error: 'Pick an engine' };
      case 'target': {
        if (!raw || typeof raw !== 'object' || !TARGETS.some((t) => t.value === raw.kind)) return { ok: false, error: 'Unknown destination' };
        const detail = TARGET_DETAILS[raw.kind];
        if (!detail) return { ok: true, value: { kind: raw.kind } };
        const text = String(raw[detail.name] || '').trim();
        const valid = raw.kind === 'github' ? /^[\w.-]+\/[\w.-]+$/.test(text) : text;
        return valid ? { ok: true, value: { kind: raw.kind, [detail.name]: text } } : { ok: false, error: detail.error };
      }
      default:
        return { ok: false, error: 'Read only' };
    }
  }

  function works(spec, platform) {
    return !spec.on || (spec.on.length > 0 && !platform) || spec.on.includes(platform);
  }

  function hint(spec, platform) {
    const note = (spec.notes || {})[platform];
    const missing = !spec.on || !spec.on.length ? 'Not available yet.' : 'Not available on ' + (PLATFORMS[platform] || platform) + '.';
    return [spec.hint, note || (works(spec, platform) ? '' : missing)].filter(Boolean).join(' ');
  }

  function splitWords(text) {
    const words = [];
    const rest = text.replace(/\s*((?:"[^"]*"|'[^']*'|[^\s"'])+)/g, (_, word) => {
      words.push(word.replace(/"([^"]*)"|'([^']*)'/g, (_all, double, single) => (double == null ? single : double)));
      return '';
    });
    return rest.trim() ? [] : words;
  }

  function joinWords(words) {
    return words.map((word) => (/^[^\s"']+$/.test(word) ? word : word.includes('"') ? "'" + word + "'" : '"' + word + '"')).join(' ');
  }

  function parseColumn(column, raw) {
    const text = String(raw == null ? '' : raw).trim();
    if (column.kind === 'words') return splitWords(text);
    if (column.kind === 'site' || column.kind === 'origin') {
      const address = /^[a-z]+:\/\//i.test(text) ? text : 'https://' + text;
      const host = root.OrbFormat.siteKey(address);
      if (!host || /\s/.test(host)) return '';
      return column.kind === 'site' ? host : address.toLowerCase().split('/').slice(0, 3).join('/');
    }
    return column.pattern && !new RegExp(column.pattern).test(text) ? '' : text;
  }

  function showColumn(column, value, spaces) {
    if (column.kind === 'words') return joinWords(value);
    if (column.kind === 'origin') return siteName(value);
    if (column.kind === 'select') return (column.options.find((o) => o.value === value) || { label: value }).label;
    if (column.kind !== 'space') return value;
    if (value === EVERY_SPACE) return 'Every Space';
    return ((spaces || []).find((space) => space.id === value) || { name: 'Deleted Space ' + value }).name;
  }

  function listRecords(spec, value) {
    const [first, second] = spec.columns;
    if (spec.shape === 'records') return value || [];
    if (spec.shape === 'strings') return (value || []).map((item) => ({ [first.name]: item }));
    return Object.keys(value || {})
      .sort(compare)
      .map((name) => ({ [first.name]: name, [second.name]: value[name] }));
  }

  function listValue(spec, records) {
    const [first, second] = spec.columns;
    if (spec.shape === 'records') return records;
    if (spec.shape === 'strings') return records.map((record) => record[first.name]);
    return Object.fromEntries(records.map((record) => [record[first.name], record[second.name]]));
  }

  function listRows(spec, value, spaces) {
    return listRecords(spec, value).map((record) => {
      const [title, ...rest] = spec.columns.map((column) => showColumn(column, record[column.name], spaces));
      return { id: record[spec.columns[0].name], title, detail: rest.join(', '), on: spec.switch ? !!record[spec.switch] : null };
    });
  }

  function listAdd(spec, value, raw) {
    const record = {};
    for (const column of spec.columns) {
      const parsed = parseColumn(column, raw[column.name]);
      if (!parsed.length) return { ok: false, field: column.name, error: column.error };
      record[column.name] = parsed;
    }
    if (spec.switch) record[spec.switch] = true;
    const first = spec.columns[0].name;
    const records = listRecords(spec, value);
    if (spec.shape !== 'map' && records.some((other) => other[first] === record[first])) return { ok: false, field: first, error: 'Already on the list' };
    return { ok: true, value: listValue(spec, records.concat([record])) };
  }

  function listRemove(spec, value, id) {
    const first = spec.columns[0].name;
    return listValue(spec, listRecords(spec, value).filter((record) => record[first] !== id));
  }

  function listSwitch(spec, value, id, on) {
    const first = spec.columns[0].name;
    return listValue(spec, listRecords(spec, value).map((record) => (record[first] === id ? Object.assign({}, record, { [spec.switch]: on }) : record)));
  }

  function tokens(text) {
    return String(text || '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  }

  function searchTerms(query) {
    const all = tokens(query);
    const telling = all.filter((term) => !FILLER.has(term));
    return telling.length ? telling : all;
  }

  function matchAt(words, term) {
    const stem = term.length > 3 ? term.replace(/s$/, '') : term;
    if (words.some((word) => word === term || word === stem)) return 1;
    return words.some((word) => word.startsWith(stem)) ? 0.8 : 0;
  }

  function rate(entry, query) {
    const terms = searchTerms(query);
    const places = PLACES.map(([name, worth]) => ({ worth, words: tokens(entry[name]) }));
    const best = terms.map((term) => Math.max(...places.map(({ worth, words }) => worth * matchAt(words, term))));
    const phrase = tokens(query).join(' ');
    const whole = places.find(({ words }) => (' ' + words.join(' ')).includes(' ' + phrase));
    const exact = places[0].words.join(' ') === phrase;
    return {
      hits: best.filter((worth) => worth > 0).length,
      score: best.reduce((sum, worth) => sum + worth, 0) / Math.max(1, terms.length) + (phrase && whole ? whole.worth : 0) + (phrase && exact ? places[0].worth : 0),
    };
  }

  function leastHits(query, ratings) {
    const terms = searchTerms(query).length;
    const most = Math.max(0, ...ratings.map((rating) => rating.hits));
    return Math.max(most, Math.ceil(terms / 2));
  }

  function same(a, b) {
    if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return a === b;
    const names = Object.keys(a);
    return Array.isArray(a) === Array.isArray(b) && names.length === Object.keys(b).length && names.every((name) => name in b && same(a[name], b[name]));
  }

  function changed(spec, settings) {
    const value = get(settings, spec.key);
    if (!('default' in spec) || value === undefined || same(value, spec.default)) return false;
    return spec.type !== 'engine' || (settings.search_engines || []).some((engine) => engine.keyword === spec.default);
  }

  function defaultText(spec, settings) {
    const value = spec.default;
    const named = (list, key, name) => (list.find((entry) => entry[key] === value) || {})[name] || '';
    switch (spec.type) {
      case 'toggle':
        return value ? 'On' : 'Off';
      case 'number':
        return [value, spec.unit].filter((part) => part != null).join(' ');
      case 'select':
        return named(spec.options, 'value', 'label');
      case 'engine':
        return named((settings && settings.search_engines) || [], 'keyword', 'name');
      case 'target':
        return TARGETS.find((target) => target.value === value.kind).label;
      case 'list':
        return value.map ? value.map((record) => record.name).join(', ') || 'Empty' : 'Empty';
      default:
        return spec.placeholder || 'Empty';
    }
  }

  function placeText(titles) {
    if (!titles.length) return 'No section';
    return titles.length > 3 ? titles.length + ' sections' : titles.length > 1 ? titles.slice(0, -1).join(', ') + ' and ' + titles[titles.length - 1] : titles[0];
  }

  function matchText(count, titles, close) {
    if (!count) return '0 matches';
    return count + (close ? ' close' : '') + (count === 1 ? ' match in ' : ' matches in ') + placeText(titles);
  }

  function changesText(count) {
    return 'Show ' + count + (count === 1 ? ' changed setting' : ' changed settings');
  }

  function command(key, value) {
    return { command: 'settings.set', args: { key, value } };
  }

  function relativeTime(ms, now) {
    if (typeof ms !== 'number') return 'Never';
    const seconds = Math.max(0, Math.round((now - ms) / 1000));
    if (seconds < 60) return 'Just now';
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return minutes + ' min ago';
    const hours = Math.round(minutes / 60);
    if (hours < 48) return hours + (hours === 1 ? ' hour ago' : ' hours ago');
    return Math.round(hours / 24) + ' days ago';
  }

  function deviceLine(device, now) {
    const name = (PLATFORMS[device.os] || 'Unknown system') + ' ' + device.id;
    const when = typeof device.writtenMs === 'number' ? ', shared ' + relativeTime(device.writtenMs, now).toLowerCase() : '';
    return name + (device.thisDevice ? ' (this machine)' : '') + when + (device.problem ? '. Skipped: ' + device.problem : '');
  }

  function syncState(sync, now) {
    if (!sync || !sync.on) return null;
    const off = sync.boostsOff || [];
    return {
      state: sync.running ? 'Syncing...' : 'Last sync: ' + relativeTime(sync.lastSyncMs, now).toLowerCase(),
      running: !!sync.running,
      error: sync.lastError || '',
      needsCode: !!sync.needsCode,
      devices: (sync.devices || []).map((device) => deviceLine(device, now)),
      boosts: off.length ? 'Boosts from another machine, off until you turn them on: ' + off.join(', ') : '',
    };
  }

  function syncNote(value) {
    return value && value.recoveryCode ? 'Save this recovery code, it is shown once. Your other machines ask for it: ' + value.recoveryCode : '';
  }

  function updateNotes(status) {
    const error = status && status.error ? status.error.message : '';
    const install = (status && status.install) || {};
    const managed = install.self_update === false && install.command;
    const note = managed ? 'Update with: ' + install.command : status && status.available ? status.available.version + ' is available' : '';
    return { error, note };
  }

  function defaultNote(status, answer) {
    if (status && status.default) return { done: true, hint: 'Links from other apps open in orbweave.' };
    if (answer && answer.opened_settings) return { done: false, hint: 'Choose Orbweave in the settings page that opened.' };
    return { done: false, hint: 'Links from other apps open in another browser.' };
  }

  function siteName(origin) {
    return String(origin || '').replace(/^https:\/\//, '');
  }

  function lastUsed(ms, now) {
    return typeof ms === 'number' ? 'last used ' + relativeTime(ms, now).toLowerCase() : 'never used';
  }

  function savedLogins(settings, query) {
    const passkeys = (get(settings, 'page.passkeys') || []).map((entry) => ({ id: entry.id, origin: entry.rp, username: entry.username, last_used_ms: entry.last_used_ms, passkey: true }));
    const all = (get(settings, 'page.vault') || []).concat(passkeys);
    const searchable = all.length > SEARCH_ABOVE;
    const wanted = searchable ? String(query || '').trim().toLowerCase() : '';
    const logins = all
      .map((entry) => ({ id: entry.id, site: siteName(entry.origin), username: entry.username || '', used: entry.last_used_ms, passkey: !!entry.passkey }))
      .filter((login) => (login.site + '\n' + login.username).toLowerCase().includes(wanted))
      .sort((a, b) => compare(a.site, b.site) || compare(a.username, b.username));
    return { total: all.length, searchable, logins };
  }

  function compare(a, b) {
    return a < b ? -1 : a > b ? 1 : 0;
  }

  function newLogin(site, username, password) {
    const origin = site.trim();
    if (!origin) return { ok: false, field: 'site', error: 'Enter the address of the site' };
    if (!password) return { ok: false, field: 'password', error: 'Enter a password' };
    return { ok: true, args: { origin, username: username.trim(), password } };
  }

  function newBoost(name, domain, css, js) {
    if (!name.trim()) return { ok: false, field: 'name', error: 'Give the Boost a name' };
    const site = parseColumn({ kind: 'site' }, domain);
    if (!site) return { ok: false, field: 'domain', error: 'Enter a site such as example.com' };
    if (!css.trim() && !js.trim()) return { ok: false, field: 'css', error: 'Write some CSS or JavaScript' };
    const args = { name: name.trim(), domain: site };
    if (css.trim()) args.css = css;
    if (js.trim()) args.js = js;
    return { ok: true, args };
  }

  function addressValues(fields) {
    const values = {};
    for (const spec of ADDRESS_FIELDS) {
      const parts = (spec.parts || []).map((part) => fields[part]).filter(Boolean);
      values[spec.key] = fields[spec.key] || parts.join(spec.mark);
    }
    return values;
  }

  function savedAddresses(settings) {
    const profiles = get(settings, 'page.profiles') || {};
    return Object.keys(profiles)
      .sort(compare)
      .map((name) => {
        const values = addressValues(profiles[name]);
        const detail = ['name', 'street-address', 'address-level2', 'email'].map((key) => values[key].replace(/\s*\n\s*/g, ', ')).filter(Boolean);
        return { name, values, detail: detail.join(', ') || 'No address yet' };
      });
  }

  function newAddress(settings, title, values, editing) {
    const profiles = get(settings, 'page.profiles') || {};
    const name = title.trim();
    if (!name) return { ok: false, field: 'title', error: 'Give the address a name, such as Home' };
    if (name !== editing && Object.keys(profiles).includes(name)) return { ok: false, field: 'title', error: 'An address with this name is already saved' };
    const fields = Object.assign({}, editing == null ? {} : profiles[editing]);
    const before = addressValues(fields);
    for (const spec of ADDRESS_FIELDS) {
      const value = values[spec.key].trim();
      if (value === before[spec.key].trim()) continue;
      for (const part of spec.parts || []) delete fields[part];
      if (value) fields[spec.key] = value;
      else delete fields[spec.key];
    }
    if (!Object.keys(fields).length) return { ok: false, field: 'name', error: 'Fill in at least one field' };
    return { ok: true, args: { name, fields }, replaces: editing != null && editing !== name ? editing : null };
  }

  function savedCards(settings) {
    return (get(settings, 'page.cards') || []).map((card) => ({
      id: card.id,
      title: 'Card ending in ' + card.last4,
      name: card.name || '',
      expiry: String(card.exp_month).padStart(2, '0') + '/' + card.exp_year,
      used: card.last_used_ms,
    }));
  }

  function newCard(number, name, expiry, editing) {
    const refuse = (field, error) => ({ ok: false, field, error });
    if (!number.trim() && editing == null) return refuse('number', 'Enter the card number');
    if (number.trim() && !/^\d{12,19}$/.test(number.replace(/[\s-]/g, ''))) return refuse('number', 'Enter the card number with digits only');
    if (name.replace(/\D/g, '').length >= NAME_DIGITS) return refuse('name', 'The name cannot hold a number');
    if (!/^\s*(0?[1-9]|1[0-2])\s*\/\s*(\d{2}|\d{4})\s*$/.test(expiry)) return refuse('expiry', 'Enter the expiry date as MM/YYYY');
    const args = { name: name.trim(), expiry: expiry.trim() };
    if (number.trim()) args.cardNumber = number.trim();
    if (editing != null) args.id = editing;
    return { ok: true, args };
  }

  function cardNote(status) {
    return { added: 'Card added', updated: 'Card updated', unchanged: 'This card is already saved' }[status] || '';
  }

  function savedNote(status) {
    return { added: 'Login added', updated: 'Login updated', unchanged: 'This login is already saved' }[status] || '';
  }

  function importNote(counts) {
    return 'Passwords imported: ' + ['added', 'updated', 'unchanged', 'skipped'].map((name) => (counts[name] || 0) + ' ' + name).join(', ');
  }

  function exportNote(result) {
    return result.logins + (result.logins === 1 ? ' login' : ' logins') + ' exported to ' + result.path;
  }

  root.OrbSettingsModel = {
    SECTIONS,
    TARGETS,
    TARGET_DETAILS,
    EVERY_SPACE,
    CHANNELS,
    works,
    hint,
    splitWords,
    joinWords,
    listRows,
    listAdd,
    listRemove,
    listSwitch,
    SHORTCUT_WORDS,
    searchTerms,
    rate,
    leastHits,
    changed,
    defaultText,
    matchText,
    changesText,
    placeText,
    get,
    field,
    coerce,
    command,
    relativeTime,
    syncState,
    syncNote,
    updateNotes,
    defaultNote,
    siteName,
    lastUsed,
    savedLogins,
    newLogin,
    newBoost,
    ADDRESS_FIELDS,
    savedAddresses,
    newAddress,
    savedCards,
    newCard,
    cardNote,
    savedNote,
    importNote,
    exportNote,
  };
})(globalThis);
