(function (root) {
  'use strict';

  const { open, pointer, press } = root.LayoutFrame;
  const { shown } = root.LayoutMeasure;

  const ICON = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#4263eb"/></svg>');

  const OPENERS = {
    'a menu': ['.menu', (ui) => pointer(ui, ui.find('.row-tab'), 'contextmenu')],
    'the command bar': ['.palette', (ui) => ui.core.deliver({ type: 'palette', mode: 'new_tab' })],
    'the find bar': ['.find-bar', (ui) => ui.core.deliver({ type: 'find', tab: ui.core.state.window.active_tab })],
    'downloads': ['.downloads', (ui) => ui.core.deliver({ type: 'downloads' })],
    'the sidebar': ['.sidebar', (ui) => ui.core.deliver({ type: 'focus', target: 'sidebar' })],
    'a peek': ['.peek-card', (ui) => act(ui, 'peek', { url: 'https://example.com/', mode: 'panel' })],
  };

  function act(ui, command, args) {
    ui.core.handle(command, args);
    ui.core.pushState();
  }

  function same(problems, what, seen, wanted) {
    if (String(seen) !== String(wanted)) problems.push(what + ': ' + seen + ' instead of ' + wanted);
  }

  const USES = {
    'one surface opens over another': async (problems) => {
      for (const under of ['a menu', 'the command bar', 'a peek']) {
        for (const over of ['the command bar', 'the find bar', 'downloads', 'the sidebar']) {
          if (under === over) continue;
          const ui = await open('agents=1', 1000, 700);
          OPENERS[under][1](ui);
          await ui.advance();
          OPENERS[over][1](ui);
          await ui.advance();
          const at = ui.view.document.activeElement;
          const what = over + ' opened over ' + under;
          same(problems, what + ', the new one is shown', shown(ui.find(OPENERS[over][0])), true);
          same(problems, what + ', focus is inside it', !!at.closest(OPENERS[over][0]) && !at.closest('[inert]'), true);
          if (under !== 'a peek') same(problems, what + ', the old one is closed', shown(ui.find(OPENERS[under][0])), false);
          ui.close();
        }
      }
    },
    'downloads open while the sidebar is hidden': async (problems) => {
      const ui = await open('hidden', 1000, 700);
      OPENERS.downloads[1](ui);
      await ui.advance();
      same(problems, 'downloads are shown', shown(ui.find('.downloads')) && ui.find('.downloads').getBoundingClientRect().left >= 0, true);
      ui.close();
    },
    'focus on a tab in a hidden sidebar': async (problems) => {
      const ui = await open('hidden&right', 640, 420);
      ui.find('.row-tab').focus();
      ui.find('.row-tab').scrollIntoView();
      same(problems, 'the window scrolled sideways by', ui.find('#app').scrollLeft, 0);
      ui.close();
    },
    'a floating peek turns into a panel': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      act(ui, 'peek', { url: 'https://example.com/', mode: 'pip' });
      await ui.advance();
      ui.find('.url-input').focus();
      await ui.change((state) => (state.window.peek_mode = 'panel'));
      same(problems, 'focus moves to the panel', !!ui.view.document.activeElement.closest('.peek-card'), true);
      ui.close();
    },
    'the sidebar in a narrow window': async (problems) => {
      const ui = await open('agents=1', 640, 700);
      const mode = () => ui.find('#app').dataset.sidebar;
      for (const wanted of ['overlay', 'hidden', 'overlay']) {
        act(ui, 'sidebar.toggle', {});
        await ui.advance();
        same(problems, 'after a toggle the sidebar is', mode(), wanted);
      }
      if (ui.core.state.settings.appearance.sidebar_hidden) await ui.change((state) => (state.settings.appearance.sidebar_hidden = false));
      await ui.resize(1000, 700);
      same(problems, 'in a wide window the sidebar is', mode(), 'docked');
      await ui.resize(640, 700);
      same(problems, 'back in a narrow window the sidebar is', mode(), 'hidden');
      ui.close();
    },
    'the sidebar edge is dragged and let go': async (problems) => {
      for (const end of ['pointerup', 'pointercancel', 'blur']) {
        const ui = await open('agents=1', 1000, 700);
        const edge = ui.find('.resizer');
        pointer(ui, edge, 'pointerdown');
        pointer(ui, edge, 'pointermove', { clientX: 300 });
        if (end === 'blur') ui.view.dispatchEvent(new ui.view.Event('blur'));
        else pointer(ui, edge, end);
        await ui.advance();
        pointer(ui, edge, 'pointermove', { clientX: 380 });
        await ui.advance();
        const width = () => Math.round(ui.find('.sidebar').getBoundingClientRect().width);
        same(problems, 'after ' + end + ' the sidebar matches the setting', width(), ui.core.state.settings.appearance.sidebar_width);
        same(problems, 'after ' + end + ' the drag is over', !ui.find('.resizing'), true);
        await ui.change((state) => (state.settings.appearance.sidebar_width = 210));
        same(problems, 'a width set elsewhere is used after ' + end, width(), 210);
        ui.close();
      }
    },
    'a tab is dragged and let go outside': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const row = ui.all('.row-tab')[1];
      pointer(ui, row, 'pointerdown');
      pointer(ui, ui.find('.space-btn'), 'pointermove');
      await ui.change((state) => (state.tabs[row.dataset.id] = Object.assign({}, state.tabs[row.dataset.id], { title: 'Changed' })));
      pointer(ui, ui.find('.panes'), 'pointermove', { buttons: 0 });
      await ui.advance();
      same(problems, 'a lost release ends the drag', !ui.find('.dragging, .drag-source, .drop-inside'), true);
      same(problems, 'the row shows', ui.all('.row-tab')[1].querySelector('.title').textContent, 'Changed');
      press(ui, ui.all('.row-tab')[2]);
      await ui.advance();
      same(problems, 'the next click opens', ui.core.state.window.active_tab, ui.all('.row-tab')[2].dataset.id);
      ui.close();
    },
    'tabs change while a folder is renamed': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const folder = ui.find('.row-folder').dataset.id;
      pointer(ui, ui.find('.row-folder'), 'dblclick');
      await ui.advance();
      ui.find('.rename').value = 'Half typed';
      const count = ui.all('.row-tab').length;
      act(ui, 'tab.open', { url: 'https://example.com/new', title: 'New', background: true });
      await ui.advance();
      same(problems, 'rows', ui.all('.row-tab').length, count + 1);
      same(problems, 'the text', ui.find('.rename') && ui.find('.rename').value, 'Half typed');
      same(problems, 'focus stays in the field', ui.view.document.activeElement === ui.find('.rename'), true);
      act(ui, 'folder.delete', { folder });
      await ui.advance();
      same(problems, 'the field leaves with its folder', !ui.find('.rename'), true);
      ui.close();
    },
    'the browser changes while the command bar is scrolled': async (problems) => {
      const ui = await open('many=300', 1000, 420);
      ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'e' });
      await ui.advance();
      const list = ui.find('.palette-list');
      list.scrollTop = 120;
      const before = list.scrollTop;
      same(problems, 'the list can scroll', before > 0, true);
      await ui.change((state) => (state.tabs[state.window.active_tab] = Object.assign({}, state.tabs[state.window.active_tab], { loading: true })));
      same(problems, 'the list stays at', list.scrollTop, before);
      ui.close();
    },
    'sound starts in a tab with an icon': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const id = ui.find('.row-tab').dataset.id;
      const set = (extra) => ui.change((state) => (state.tabs[id] = Object.assign({}, state.tabs[id], extra)));
      await set({ favicon: ICON });
      const icon = ui.find('.row-tab .favicon');
      await set({ audible: true });
      same(problems, 'the icon is the same element', ui.find('.row-tab .favicon') === icon, true);
      ui.core.find(id).node.favicon = null;
      await set({ favicon: null, title: 'Alpha' });
      await set({ title: 'Beta' });
      same(problems, 'the letter in place of an icon', ui.find('.row-tab').childNodes[0].textContent, 'B');
      ui.close();
    },
    'an agent reports a failure': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      ui.core.deliver({ type: 'toast', message: 'Could not finish', level: 'error' });
      await ui.advance();
      same(problems, 'the message looks like an error', !!ui.find('.toast.error'), true);
      ui.close();
    },
    'the window opens before the browser answers': async (problems) => {
      const early = await open('late', 1000, 700);
      same(problems, 'the interface shows before it has a state', shown(early.find('#app')), false);
      await early.change(() => {});
      same(problems, 'the interface shows once it has a state', shown(early.find('#app')), true);
      early.close();
    },
  };

  async function every(problems) {
    const names = Object.keys(USES);
    for (const use of names) {
      const found = [];
      await USES[use](found);
      problems.push(...found.map((problem) => use + ': ' + problem));
    }
    return names.length;
  }

  root.LayoutUses = { every };
})(globalThis);
