(function (root) {
  'use strict';

  const { usePointer } = root.LayoutFrame;
  const { check, name, shown } = root.LayoutMeasure;

  const WIDTHS = {
    mouse: [480, 560, 640, 720, 760, 900, 1000, 1280, 1440, 1920, 2560],
    touch: [480, 760, 1440],
  };
  const HEIGHT = 800;
  const TEXT = [100, 200];
  const WIDE_LETTERS = '* { letter-spacing: 0.12em !important; }';
  const WAIT = 5000;
  const LEAST_REMS = 6;
  const LONG_WORD = 'unbroken'.repeat(30);
  const LONG_NAME = 'A Space with a name that goes on for much longer than anyone would like';
  const TITLES = ['Short', LONG_WORD, 'A title made of many ordinary words that is far too long to fit on one line of this list'];
  const HOUR = 3600000;

  function entries(more) {
    return Array.from({ length: 40 }, (_, at) => ({
      item: 'r' + at,
      entry: 'e' + at,
      url: 'https://' + (at % 3 ? 'example.com/' : 'long.test/') + LONG_WORD + at,
      title: TITLES[at % TITLES.length],
      space: at % 2 ? 's_personal' : 's_work',
      last_ms: Date.now() - at * 5 * HOUR,
      added_ms: Date.now() - at * 5 * HOUR,
      archived_ms: Date.now() - at * 5 * HOUR,
      visits: 1,
      read: at % 4 === 0 && !(more && more.unread),
    }));
  }

  function paged(args) {
    return { entries: args.offset ? [] : entries(args) };
  }

  const IMPORTED = {
    links: 12345,
    favorites: 1234,
    spaces: TITLES.concat(LONG_NAME).map((title, at) => ({ space: 's' + at, name: title, icon: '', color: '#2f9e8f', links: 1234, pinnedLinks: 1000, folders: 200, todayLinks: 34, created: at !== 1 })),
  };

  const REPLIES = {
    'history.search': paged,
    'reading.list': paged,
    'archive.search': paged,
    'import.arc': () => IMPORTED,
    'import.list': () => ({ sources: ['arc', 'brave', 'chrome', 'edge', 'firefox', 'safari'].map((browser, at) => ({ browser, profile: at === 2 ? LONG_WORD : 'Default', path: '/x' })) }),
    'default.browser.status': () => ({ default: false, supported: true }),
    'vault.reveal': () => ({ password: LONG_WORD }),
    'card.reveal': () => ({ number: '4111 1111 1111 1111' }),
    'backup.code': () => ({ recoveryCode: LONG_WORD.slice(0, 80) }),
    'settings.choose': () => ({ path: '/home/ada/' + LONG_WORD + '.csv' }),
  };

  function pause() {
    return new Promise((resolve) => setTimeout(resolve, 20));
  }

  async function until(what, ready) {
    const end = Date.now() + WAIT;
    while (!ready()) {
      if (Date.now() > end) throw new Error('waited for ' + what);
      await pause();
    }
  }

  async function open(page, text, prepare) {
    const frame = root.document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;border:0;width:1000px;height:' + HEIGHT + 'px';
    const loaded = new Promise((resolve) => frame.addEventListener('load', resolve, { once: true }));
    frame.src = '../../dev/' + page + '-preview.html?awkward&motion=off&text=' + text;
    root.document.body.appendChild(frame);
    await loaded;
    const view = frame.contentWindow;
    if (text === 200) view.document.head.appendChild(view.document.createElement('style')).textContent = WIDE_LETTERS;
    const base = view.orbweaveHost;
    view.orbweaveHost = (sent) => {
      const message = JSON.parse(sent);
      const reply = message.type === 'invoke' && REPLIES[message.command];
      if (!reply) return base(sent);
      return setTimeout(() => view.MockCore.deliver({ type: 'result', id: message.id, ok: true, value: reply(message.args || {}) }), 0);
    };
    const ui = {
      view,
      state: view.MockCore.state,
      push: () => view.MockCore.pushState(),
      all: (selector) => Array.from(view.document.querySelectorAll(selector)).filter(shown),
      find: (selector) => view.document.querySelector(selector),
      press: (label) => {
        const node = ui.all('button').find((button) => (button.getAttribute('aria-label') || button.textContent).startsWith(label));
        if (!node) throw new Error('no button named ' + label);
        node.click();
      },
      width: (width) => (frame.style.width = width + 'px'),
      close: () => frame.remove(),
    };
    await pause();
    await prepare(ui);
    ui.push();
    await pause();
    return ui;
  }

  function spaces(ui) {
    ui.state.spaces.find((space) => space.id === 's_work').name = LONG_NAME;
    ui.state.downloads.push({ download: 'long', name: LONG_WORD + '.zip', state: 'failed', error: 'Could not write to ' + LONG_WORD, received: 0 });
  }

  function pane(id, ready) {
    return async (ui) => {
      ui.view.location.hash = '#' + id;
      await until(id, () => ui.find('.side-nav a[aria-current]').hash === '#' + id && ready(ui));
    };
  }

  const LIBRARY = {
    reading: pane('reading', (ui) => ui.all('.item .btn').some((node) => node.textContent === 'Mark unread')),
    archive: pane('archive', (ui) => ui.all('.item .btn').some((node) => node.textContent === 'Restore')),
    downloads: pane('downloads', (ui) => ui.all('.item progress').length > 0),
    history: pane('history', (ui) => ui.all('.item').length > 1 && !ui.all('.item .btn').length),
  };

  function filled(ui) {
    spaces(ui);
    const { settings } = ui.state;
    const list = (key) => {
      const [part, own] = key.split('.');
      settings[part] = settings[part] || {};
      return (value) => (settings[part][own] = value);
    };
    for (const field of ui.view.OrbSettingsModel.SECTIONS.flatMap((section) => section.fields)) {
      const put = list(field.key);
      if (field.type === 'toggle') put(!field.default);
      if (field.type === 'number') put(field.max);
      if (field.type === 'text' || field.type === 'folder') put('/home/ada/' + LONG_WORD);
    }
    settings.backup.enabled = true;
    settings.backup.auto = true;
    settings.backup.target = { kind: 'folder', path: '/nas/' + LONG_WORD };
    settings.privacy.shields_off = ['example.com', LONG_WORD + '.test'];
    settings.search_engines.push({ keyword: 'long', name: LONG_NAME, url: 'https://long.test/' + LONG_WORD + '?q=%s', space: 's_work' });
    settings.general.default_search = 'long';
    settings.boosts = TITLES.map((title, at) => ({ id: 'b' + at, name: title, domain: LONG_WORD + '.test', enabled: !at }));
    ui.state.update.status = { state: 'ready', channel: 'nightly', automatic: true, current: { version: '0.1.3-nightly.20261226', build: LONG_WORD.slice(0, 40) }, last_checked_at: new Date().toISOString() };
  }

  function section(id, act) {
    return async (ui) => {
      ui.view.location.hash = '#' + id;
      await until(id, () => ui.all('#section-' + id).length === 1 && ui.all('.section').length === 1);
      if (act) await act(ui);
      await pause();
    };
  }

  function search(words, ready) {
    return async (ui) => {
      const field = ui.find('.settings-search');
      field.value = words;
      field.dispatchEvent(new ui.view.Event('input'));
      await until(words, () => ready(ui));
    };
  }

  const SETTINGS = {
    general: section('general'),
    appearance: section('appearance'),
    tabs: section('tabs'),
    search: section('search', (ui) => ui.press('Add engine')),
    shortcuts: section('shortcuts', (ui) => until('the shortcuts', () => ui.all('.keys').length > 3)),
    boosts: section('boosts', (ui) => ui.press('Add Boost')),
    privacy: section('privacy'),
    passwords: section('passwords', async (ui) => {
      ui.press('Add login');
      ui.press('Choose a file: Export');
    }),
    autofill: section('autofill', (ui) => {
      ui.press('Add address');
      ui.press('Add card');
    }),
    agents: section('agents'),
    backups: section('backups', (ui) => ui.press('Show code')),
    updates: section('updates'),
    found: search('a', (ui) => ui.all('.section').length > 5),
    missing: search('missing'.repeat(30), (ui) => ui.all('.empty').length === 1 && !ui.all('.section').length),
  };

  const START = {
    full: async (ui) => {
      spaces(ui);
      ui.state.favorites = TITLES.map((title, at) => ({ id: 'f' + at, url: 'https://example.com/' + at, title, favicon: null }));
      ui.state.archive = entries().map((entry) => Object.assign(entry, { space: ui.state.active_space }));
      ui.state.spaces[0].reading = [{ id: 'r1' }];
      ui.push();
      await until('three lists', () => ui.all('.section').length === 3);
    },
    empty: async (ui) => {
      ui.state.favorites = [];
      ui.state.archive = [];
      ui.state.spaces.forEach((space) => Object.assign(space, { pinned: [], reading: [] }));
      ui.push();
      await until('the offer', () => ui.find('#import'));
    },
  };

  function step(id) {
    return (ui) => until(id, () => ui.find('.step').dataset.step === id && !ui.find('[aria-busy]'));
  }

  const IMPORT = {
    choose: (ui) => until('the browsers', () => ui.all('.source').length > 3),
    refused: async (ui) => {
      ui.all('[data-browser=chrome]')[0].click();
      await until('the reason', () => ui.all('.problem').length === 1);
    },
    preview: async (ui) => {
      ui.all('[data-browser=arc]')[0].click();
      await step('preview')(ui);
    },
    result: async (ui) => {
      ui.press('Import 12');
      await step('result')(ui);
    },
  };

  const PAGES = [
    ['library', spaces, LIBRARY],
    ['settings', filled, SETTINGS],
    ['start', () => {}, START],
    ['import', () => {}, IMPORT],
  ];

  function cramped(ui, text) {
    const least = (LEAST_REMS * 16 * text) / 100;
    return ui
      .all('.item-main, .field-text')
      .filter((node) => node.getBoundingClientRect().width < least)
      .map((node) => name(node) + ' is only ' + Math.round(node.getBoundingClientRect().width) + ' wide');
  }

  async function pages() {
    const problems = [];
    let ran = 0;
    for (const [page, prepare, looks] of PAGES) {
      for (const text of TEXT) {
        const ui = await open(page, text, prepare);
        for (const look of Object.keys(looks)) {
          try {
            await looks[look](ui);
          } catch (error) {
            problems.push([page, look, text].join(' ') + ': ' + error);
            continue;
          }
          for (const [kind, width] of Object.entries(WIDTHS).flatMap(([pointer, widths]) => widths.map((wide) => [pointer, wide]))) {
            usePointer(ui.view, kind);
            ui.width(width);
            ui.view.document.body.getBoundingClientRect();
            await pause();
            const at = [page, look, 'text ' + text, 'width ' + width, kind].join(' ');
            check(ui.view).concat(cramped(ui, text)).forEach((problem) => problems.push(at + ': ' + problem));
            ran += 1;
          }
        }
        ui.close();
      }
    }
    return { ran, problems };
  }

  root.LayoutPages = { pages, open, until, spaces, filled, SETTINGS, LIBRARY };
})(globalThis);
