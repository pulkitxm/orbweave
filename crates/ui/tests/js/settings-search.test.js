(function (root) {
  'use strict';
  load('tests/js/settings-page.js');
  const FIELDS = root.OrbSettingsFields.flatMap((section) => section.fields);
  const NAMES = [
    ['palette.open', 'New tab'],
    ['space.create', 'New private Space'],
    ['find.in.page', 'Find in page'],
    ['zoom.in', 'Zoom in'],
    ['zoom.out', 'Zoom out'],
    ['zoom.reset', 'Actual size'],
    ['history.show', 'Show history'],
    ['downloads.show', 'Show downloads'],
    ['tab.archive', 'Archive tab'],
    ['settings.show', 'Settings'],
    ['agents.show', 'Show agent activity'],
    ['tab.copy.clean', 'Copy clean link'],
    ['tab.save', 'Save page as PDF'],
    ['mute', 'Mute or unmute tab'],
  ];

  const WANTED = {
    'default search engine': ['general.default_search'],
    'use google instead of duckduckgo': ['general.default_search'],
    'where downloads go': ['general.downloads_dir'],
    'ask where to save each file before downloading': ['general.ask_where_to_save'],
    'block ads on one site': ['privacy.shields_off'],
    'ad blocker': ['privacy.block_trackers'],
    'clear cookies': ['privacy.forget_on_close'],
    'clear browsing data': ['Browsing history'],
    'cookie banners': ['privacy.block_cookie_notices'],
    'saved passwords': ['page.vault'],
    'import passwords from chrome': ['Import passwords'],
    'password manager': ['page.vault', 'page.save_passwords'],
    'text size': ['Text size'],
    'page zoom': ['Text size', 'Zoom in'],
    'dark theme': ['appearance.mode'],
    'continue where you left off': ['general.restore_session'],
    'home page': ['general.new_tab_url'],
    notifications: ['Site permissions'],
    'camera and microphone': ['Site permissions'],
    'keyboard shortcuts': ['general.shortcuts'],
    backup: ['backup.auto'],
    'what agents may do': ['agents.default_access'],
    'turn off ai': ['agents.enabled'],
    incognito: ['New private Space'],
    extensions: ['boosts'],
    'memory saver': ['tabs.sleep_enabled'],
    'set as default browser': ['Default browser'],
    'import bookmarks': ['Import from another browser'],
    'payment methods': ['page.cards'],
    'autofill address': ['page.autofill_addresses', 'page.profiles'],
    'vertical tabs on the right': ['appearance.sidebar_side'],
    'auto archive': ['tabs.archive_enabled'],
    shields: ['privacy.block_trackers'],
    'always use secure connections': ['privacy.https_upgrade'],
    'do not track': ['privacy.global_privacy_control'],
    'fraudulent website warning': ['privacy.safe_browsing'],
    'stop videos from playing': ['privacy.autoplay'],
    'sync my devices': ['backup.sync_settings'],
    'check for updates': ['Last checked'],
    spelling: ['general.spell_check'],
  };

  function shipped(changes) {
    const settings = { search_engines: [{ keyword: 'ddg', name: 'DuckDuckGo', url: 'https://ddg.test/?q=%s' }] };
    for (const spec of FIELDS) {
      const path = spec.key.split('.');
      const last = path.pop();
      const at = path.reduce((node, name) => (node[name] = node[name] || {}), settings);
      if (!(last in at)) at[last] = 'default' in spec ? spec.default : null;
    }
    settings.vault = [];
    return Object.assign(settings, changes);
  }

  function open(body) {
    const shortcuts = NAMES.map(([key, title]) => ({ key, title, shortcut: 'Ctrl+K', default: 'Ctrl+K' }));
    root.settingsPage('main', 'unused', { 'shortcuts.list': () => ({ shortcuts }), 'default.browser.status': () => ({ default: false }) })({}, (page) => {
      page.state({ settings: shipped(), platform: 'linux', spaces: [{ id: 's1', name: 'Home' }] });
      drainMicrotasks();
      body(page, root.OrbSettingsPage.view);
    });
  }

  const has = (node, name) => typeof node.className === 'string' && node.className.split(' ').includes(name);
  const gone = (node) => node.hidden || ['data-miss', 'data-away'].some((name) => node.getAttribute && node.getAttribute(name) !== null);
  const labels = (node) => node.all((n) => has(n, 'field-label'));

  function results(node) {
    if (gone(node)) return [];
    if (has(node, 'panel')) return [[node.getAttribute('data-key')].concat(node.all((n) => has(n, 'field') && !gone(n) && !gone(n.parentNode)).flatMap(labels).map((n) => n.textContent))];
    if (has(node, 'field') || has(node, 'field-group')) return [[node.getAttribute('data-key'), labels(node)[0].textContent]];
    return Array.from(node.childNodes).flatMap(results);
  }

  function type(page, text) {
    const box = page.find('Search settings');
    box.value = text;
    box.fire('input');
    return box;
  }

  test('forty things people look for are the first or second result', () => {
    eq(Object.keys(WANTED).length, 40);
    open((page, view) => {
      const missed = [];
      for (const [words, wanted] of Object.entries(WANTED)) {
        type(page, words);
        const found = results(view.content);
        const at = found.findIndex((names) => names.some((name) => wanted.includes(name)));
        if (at < 0 || at > 1) missed.push(words + ': ' + JSON.stringify(found.slice(0, 3)));
      }
      eq(missed, []);
    });
  });

  test('sections and settings return to their places when the search ends', () => {
    open((page, view) => {
      const order = () => view.content.all((n) => n.getAttribute('data-key')).map((n) => n.getAttribute('data-key'));
      const before = order();
      type(page, 'passwords');
      ok(JSON.stringify(order()) !== JSON.stringify(before), 'the best match comes first');
      type(page, '');
      eq(order(), before);
    });
  });

  test('enter in the search moves to the first result', () => {
    open((page) => {
      type(page, 'dark theme').fire('keydown', { key: 'Enter' });
      eq(page.doc.activeElement.getAttribute('aria-label'), 'Light or dark');
      type(page, 'extensions').fire('keydown', { key: 'Enter' });
      eq(page.doc.activeElement.textContent, 'Add Boost');
    });
  });

  test('changed settings are marked, counted and listed until the search ends', () => {
    open((page, view) => {
      const row = page.doc.getElementById('field-tabs-sleep_enabled');
      ok(view.changes.hidden && row.getAttribute('data-changed') === null, 'nothing has changed yet');
      const settings = shipped();
      settings.tabs.sleep_enabled = !settings.tabs.sleep_enabled;
      page.state({ settings, platform: 'linux', spaces: [] });
      eq([view.changes.hidden, view.changes.textContent, row.getAttribute('data-changed')], [false, 'Show 1 changed setting', '']);
      view.changes.fire('click');
      eq([results(view.content), view.query.value, view.changes.hidden], [[['tabs.sleep_enabled', labels(row)[0].textContent]], 'changed', true]);
      page.state({ settings: shipped(), platform: 'linux', spaces: [] });
      eq([row.getAttribute('data-changed'), gone(row)], [null, false]);
      type(page, 'changed');
      eq([view.unmatched.hidden, view.unmatched.childNodes[0].textContent], [false, 'Every setting is at its default']);
    });
  });
})(globalThis);
