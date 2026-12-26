(function (root) {
  'use strict';

  const { POINTERS, open } = root.LayoutFrame;
  const { check, snapshot, shifts } = root.LayoutMeasure;

  const LONG = 'A page title that keeps growing while the page is still loading and never fits in the sidebar';
  const ICON = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#4263eb"/></svg>');

  function live(state, id, extra) {
    state.tabs[id] = Object.assign({}, state.tabs[id], extra);
  }

  function node(ui) {
    return ui.core.find(ui.core.state.window.active_tab).node;
  }

  const CHANGES = {
    'a tab starts loading': (ui) => ui.change((state) => live(state, node(ui).id, { loading: true, progress: 0.1 })),
    'loading moves on': (ui) => ui.change((state) => live(state, node(ui).id, { loading: true, progress: 0.7, can_go_back: true, can_go_forward: true })),
    'the icon arrives': (ui) => ui.change((state) => live(state, node(ui).id, { favicon: ICON })),
    'the icon goes missing': (ui) => ui.change((state) => live(state, node(ui).id, { favicon: null })),
    'the title grows': (ui) => ui.change((state) => live(state, node(ui).id, { title: LONG })),
    'loading ends': (ui) => ui.change((state) => live(state, node(ui).id, { loading: false, progress: 1 })),
    'sound starts': (ui) => ui.change((state) => live(state, node(ui).id, { audible: true })),
    'a tab falls asleep': (ui) => ui.change((state) => ui.core.visible(ui.core.active()).slice(1, 6).forEach((id) => live(state, id, { state: 'asleep', sleeping: true }))),
    'a folder count changes': (ui) =>
      ui.change((state) => {
        const folder = state.spaces[0].pinned.find((entry) => entry.collapsed);
        for (let i = 0; i < 120; i += 1) folder.children.push({ type: 'tab', id: 'inside' + i, url: 'https://example.com/', title: 'Inside' });
      }),
    'an agent reports a long status': (ui) => ui.change((state) => (state.agents[0].status = LONG)),
    'an agent reports a short status': (ui) => ui.change((state) => (state.agents[0].status = 'Reading')),
    'a download moves on': (ui) => ui.change((state) => Object.assign(state.downloads[0], { received: 52000000 })),
    'a download has a long time left': (ui) => ui.change((state) => Object.assign(state.downloads[0], { received: 100000, started_ms: Date.now() - 600000 })),
    'the find count grows': (ui) => ui.change((state) => (state.find[node(ui).id] = { text: 'orb', current: 1234, total: 98765 })),
    'the find count shrinks': (ui) => ui.change((state) => (state.find[node(ui).id] = { text: 'orb', current: 0, total: 0 })),
    'a favorite gets a badge': (ui) => ui.change((state) => (state.favorites[0].badge = 12)),
    'the update notice changes': (ui) => ui.change((state) => (state.update.pill = { label: LONG, tone: 'red', command: 'update.restart' })),
  };

  const STAGES = {
    plain: async () => {},
    find: async (ui) => {
      ui.chrome.openFind();
      const field = ui.find('.find-field');
      field.value = 'orb';
      field.dispatchEvent(new ui.view.Event('input'));
    },
    downloads: async (ui) => ui.core.deliver({ type: 'downloads' }),
  };

  async function nothingMoves(problems) {
    let ran = 0;
    const looks = ['agents=2&update', 'agents=2&update&width=200', 'agents=2&update&text=200'];
    for (const [query, kind] of POINTERS.flatMap((pointer) => looks.map((look) => [look, pointer]))) {
      for (const stage of Object.keys(STAGES)) {
        const ui = await open(query, 1000, 900, kind);
        await STAGES[stage](ui);
        await ui.advance();
        for (const change of Object.keys(CHANGES)) {
          const before = snapshot(ui.view);
          await CHANGES[change](ui);
          shifts(before, snapshot(ui.view)).forEach((shift) => problems.push(query + ' ' + kind + ' ' + stage + ', ' + change + ': ' + shift));
          ran += 1;
        }
        check(ui.view).forEach((problem) => problems.push(query + ' ' + kind + ' ' + stage + ' at the end: ' + problem));
        ui.close();
      }
    }
    return ran;
  }

  root.LayoutSteady = { nothingMoves };
})(globalThis);
