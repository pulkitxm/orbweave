(function (root) {
  'use strict';

  const { POINTERS, open, pointer, press } = root.LayoutFrame;
  const { check } = root.LayoutMeasure;

  const WINDOWS = [
    [480, 600],
    [640, 420],
    [720, 600],
    [1000, 700],
    [1440, 900],
    [2560, 1300],
  ];
  const SIDEBARS = ['width=200', 'width=240', 'width=400&right', 'hidden'];
  const QUICK = [
    [420, 320],
    [480, 640],
    [1000, 700],
  ];
  const TEXT = ['text=100', 'text=200'];
  const CROWD = 'awkward&spaces=12&agents=6&update&many=300';
  const CONTENT = ['single', CROWD, CROWD + '&prompts'];
  const LONG_WORD = 'unbroken'.repeat(30);

  const SURFACES = {
    rows: async (ui) => {
      await ui.change((state) => {
        const tab = ui.core.active().pinned.find((entry) => entry.type === 'tab');
        if (!tab) return;
        tab.pinned_url = 'https://example.com/pinned';
        state.tabs[tab.id] = Object.assign({}, state.tabs[tab.id], { audible: true, state: 'asleep' });
      });
      ui.all('.row-tab').slice(0, 4).forEach((row) => row.focus());
      ui.find('.row-tab').querySelector('[data-action]').focus();
    },
    rename: async (ui) => {
      const folder = ui.find('.row-folder');
      if (folder) pointer(ui, folder, 'dblclick');
    },
    find: async (ui) => {
      ui.chrome.openFind();
      const field = ui.find('.find-field');
      field.value = 'orb';
      field.dispatchEvent(new ui.view.Event('input'));
      await ui.advance();
      await ui.change((state) => (state.find[state.window.active_tab] = { text: 'orb', current: 1234, total: 12345 }));
    },
    downloads: async (ui) => {
      await ui.change((state) => state.downloads.push({ download: 'd4', name: LONG_WORD + '.zip', state: 'failed', error: 'Could not write to ' + LONG_WORD, received: 0 }));
      ui.core.deliver({ type: 'downloads' });
    },
    palette: async (ui) => ui.chrome.openPalette('o', 'new_tab'),
    noresults: async (ui) => ui.chrome.openPalette(LONG_WORD, 'move'),
    clear: async (ui) => {
      ui.core.deliver({ type: 'clear', whole: ['cookies', 'storage', 'permissions'] });
      await ui.advance();
      ui.all('.check input:not(:checked)').forEach((input) => input.click());
    },
    sites: async (ui) => {
      await ui.change((state) => {
        const origin = new URL(ui.core.find(state.window.active_tab).node.url).origin;
        ui.core.active().site_permissions = { [origin]: { camera: true, notifications: false, 'local-fonts': true } };
      });
      press(ui, ui.find('.url-shields'));
    },
    toast: async (ui) => ui.core.deliver({ type: 'toast', text: LONG_WORD + ' ' + 'could not be saved because the disk is full. '.repeat(4), error: true }),
    downloaded: async (ui) => {
      const file = { download: 'd_new', name: LONG_WORD + '.zip', state: 'in_progress', received: 1, total: 2 };
      await ui.change((state) => state.downloads.unshift(file));
      await ui.change((state) => (state.downloads[0] = Object.assign({}, file, { state: 'done' })));
    },
    empty: async (ui) => ui.change((state) => Object.assign(state.spaces.find((space) => space.id === state.active_space), { pinned: [], today: [], active_tab: null })),
    peek: async (ui) => ui.change((state) => Object.assign(state.window, { peek: state.window.active_tab, peek_mode: 'panel' })),
    pip: async (ui) => ui.change((state) => Object.assign(state.window, { peek: state.window.active_tab, peek_mode: 'pip' })),
    split: async (ui) => {
      const space = ui.core.active();
      const tabs = ui.core.visible(space).slice(0, 4);
      if (tabs.length < 2) return;
      await ui.change((state) => {
        space.splits = [{ id: 'v1', tabs, layout: 'columns', focused: 0 }];
        state.prompts.push({ id: 'over', tab: tabs[1], kind: 'permission', origin: 'https://' + LONG_WORD.slice(0, 60) + '.test', message: 'camera', label: 'Camera' });
      });
    },
    insecure: async (ui) =>
      ui.change((state) => {
        const tab = ui.core.find(state.window.active_tab).node;
        tab.url = 'http://' + LONG_WORD.slice(0, 60) + '.test/';
        delete (state.tabs[tab.id] || {}).url;
      }),
  };

  const BUSY_AT_MOST = 500;

  async function clear(ui, saved) {
    const { chrome, core } = ui;
    if (chrome.ui.find.open) press(ui, ui.find('.find-bar [aria-label="Close find"]'));
    if (chrome.ui.palette.open || chrome.ui.clear || chrome.ui.menu) pointer(ui, ui.find('.backdrop'), 'pointerdown');
    if (chrome.ui.downloadsOpen) pointer(ui, ui.find('.page-area'), 'pointerdown');
    if (ui.view.document.activeElement) ui.view.document.activeElement.blur();
    Object.assign(core.state, JSON.parse(saved));
    core.pushState();
    await ui.advance(5000);
  }

  async function surfaces(part, parts) {
    const problems = [];
    let ran = 0;
    let rested = performance.now();
    const windows = WINDOWS.flatMap((size) => SIDEBARS.map((sidebar) => [...size, sidebar])).concat(QUICK.map((size) => [...size, 'mode=quick']));
    const looks = windows.flatMap(([width, height, sidebar]) => TEXT.flatMap((text) => CONTENT.map((content) => ({ width, height, sidebar, query: [content, sidebar, text].join('&') }))));
    for (const { width, height, sidebar, query } of looks.filter((look, at) => at % parts === part)) {
      const ui = await open(query, width, height);
      const saved = JSON.stringify(ui.core.state);
      for (const [kind, surface] of POINTERS.flatMap((pointer) => Object.keys(SURFACES).map((name) => [pointer, name]))) {
        if (ui.view.document.documentElement.dataset.pointer !== kind) await ui.use(kind);
        if (sidebar !== 'mode=quick' && (sidebar === 'hidden' || width < 720)) ui.core.deliver({ type: 'focus', target: 'sidebar' });
        await ui.advance();
        await SURFACES[surface](ui);
        await ui.advance();
        check(ui.view).forEach((problem) => problems.push([width + 'x' + height, query, surface, kind].join(' ') + ': ' + problem));
        ran += 1;
        await clear(ui, saved);
        if (performance.now() - rested > BUSY_AT_MOST) {
          await new Promise((resolve) => setTimeout(resolve));
          rested = performance.now();
        }
      }
      ui.close();
    }
    return { ran, problems };
  }

  root.LayoutScenes = { surfaces };
})(globalThis);
