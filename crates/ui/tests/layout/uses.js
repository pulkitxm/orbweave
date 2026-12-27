(function (root) {
  'use strict';

  const { POINTERS, pointer, key, press } = root.LayoutFrame;
  const { check, snapshot, shifts, shown } = root.LayoutMeasure;
  const Pages = root.LayoutPages;

  const ICON = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#4263eb"/></svg>');

  let kind = 'mouse';

  function open(query, width, height) {
    return root.LayoutFrame.open(query, width, height, kind);
  }

  const OPENERS = {
    'a menu': ['.menu', (ui) => pointer(ui, ui.find('.row-tab'), 'contextmenu')],
    'the command bar': ['.palette', (ui) => ui.core.deliver({ type: 'palette', mode: 'new_tab' })],
    'the clear dialog': ['.dialog', (ui) => ui.core.deliver({ type: 'clear', whole: ['cookies', 'storage', 'permissions'] })],
    'the find bar': ['.find-bar', (ui) => ui.core.deliver({ type: 'find', tab: ui.core.state.window.active_tab })],
    'downloads': ['.downloads', (ui) => ui.core.deliver({ type: 'downloads' })],
    'the sidebar': ['.sidebar', (ui) => ui.core.deliver({ type: 'focus', target: 'sidebar' })],
    'a peek': ['.peek-card', (ui) => act(ui, 'peek', { url: 'https://example.com/', mode: 'panel' })],
  };

  function act(ui, command, args) {
    ui.core.handle(command, args);
    ui.core.pushState();
  }

  function sent(ui, command) {
    return ui.core.log.filter((entry) => entry.command === command);
  }

  function same(problems, what, seen, wanted) {
    if (String(seen) !== String(wanted)) problems.push(what + ': ' + seen + ' instead of ' + wanted);
  }

  const USES = {
    'one surface opens over another': async (problems) => {
      for (const under of ['a menu', 'the command bar', 'the clear dialog', 'a peek']) {
        for (const over of ['the command bar', 'the clear dialog', 'the find bar', 'downloads', 'the sidebar']) {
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
    'the clear dialog is used with the keyboard and tells the truth': async (problems) => {
      const ui = await open('single', 1000, 700);
      const opened = () => shown(ui.find('.dialog'));
      const text = (selector) => ui.find(selector).textContent;
      const show = async () => {
        OPENERS['the clear dialog'][1](ui);
        await ui.advance();
      };
      await show();
      const stops = [];
      const controls = ui.all('.dialog select, .dialog input, .dialog button').length;
      for (let at = 0; at <= controls; at += 1) {
        stops.push(ui.view.document.activeElement);
        key(ui, 'Tab');
      }
      same(problems, 'Tab stays in the dialog', stops.every((stop) => stop.closest('.dialog')), true);
      same(problems, 'and comes back to the first control', stops[controls] === stops[0] && new Set(stops).size === controls, true);
      key(ui, 'Escape');
      await ui.advance();
      same(problems, 'Escape closes it', opened(), false);
      same(problems, 'and clears nothing', sent(ui, 'data.clear').length, 0);
      await show();
      same(problems, 'only history is chosen', ui.all('.check input:checked').length, 1);
      same(problems, 'there is no warning for history', text('.dialog-note'), '');
      ui.all('.check').find((node) => node.textContent === 'Cookies and site data').querySelector('input').click();
      same(problems, 'cookies are said to go further back', text('.dialog-note').startsWith('Cookies and site data cannot be limited in time'), true);
      press(ui, ui.find('.dialog .danger'));
      await ui.advance();
      same(problems, 'the dialog closes when it is done', opened(), false);
      const args = sent(ui, 'data.clear').map((entry) => JSON.stringify(entry.args));
      same(problems, 'one request', args, '{"types":["history","cookies","storage"],"since":"1h","evenOlder":true,"space":"s_personal"}');
      same(problems, 'the answer', text('.toast'), 'Cleared history from the last hour, and all cookies and site data in Personal');
      ui.close();
      const failing = await open('single&failing', 1000, 700);
      OPENERS['the clear dialog'][1](failing);
      await failing.advance();
      press(failing, failing.find('.dialog .danger'));
      await failing.advance();
      same(problems, 'a failure keeps the dialog', shown(failing.find('.dialog')), true);
      same(problems, 'and says what is left', failing.find('.dialog-error').textContent.includes('not cookies in Personal'), true);
      failing.close();
    },
    'the site panel changes and resets one permission': async (problems) => {
      const ui = await open('single', 1000, 700);
      const item = (label) => ui.all('.menu-item').find((node) => node.querySelector('.menu-label').textContent.startsWith(label));
      const pick = async (label) => {
        press(ui, item(label));
        await ui.advance();
      };
      press(ui, ui.find('.url-shields'));
      same(problems, 'the camera asks', item('Camera').textContent, 'Camera: ask each time');
      same(problems, 'there is nothing to reset', !!item('Reset permissions'), false);
      await pick('Camera');
      await pick('Allow every time');
      const site = 'https://docs.example.com';
      same(problems, 'the answer is sent', JSON.stringify(sent(ui, 'site.permissions.set').map((entry) => entry.args)), JSON.stringify([{ site, permission: 'camera', answer: 'allow', space: 's_personal' }]));
      press(ui, ui.find('.url-shields'));
      same(problems, 'the answer is shown', item('Camera').textContent, 'Camera: allow every time');
      await pick('Reset permissions');
      same(problems, 'the reset is sent', sent(ui, 'site.permissions.reset').length, 1);
      press(ui, ui.find('.url-shields'));
      await pick('Clear cookies');
      same(problems, 'cookies wait for a second press', sent(ui, 'site.data.clear').length, 0);
      await pick('Clear and sign out');
      same(problems, 'and then go', JSON.stringify(sent(ui, 'site.data.clear')[0].args), JSON.stringify({ origin: 'docs.example.com', space: 's_personal', types: ['cookies', 'storage'] }));
      ui.close();
    },
    'downloads open while the sidebar is hidden': async (problems) => {
      const ui = await open('hidden', 1000, 700);
      OPENERS.downloads[1](ui);
      await ui.advance();
      same(problems, 'downloads are shown', shown(ui.find('.downloads')) && ui.find('.downloads').getBoundingClientRect().left >= 0, true);
      ui.close();
    },
    'the sidebar leaves the page it covers': async (problems) => {
      const ui = await open('hidden', 640, 420);
      const covers = () => ui.view.OrbChrome.ui.layout.mode === 'overlay';
      OPENERS.downloads[1](ui);
      await ui.advance();
      same(problems, 'downloads bring the sidebar', covers(), true);
      ui.view.document.activeElement.dispatchEvent(new ui.view.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await ui.advance();
      same(problems, 'and take it away with Escape', covers(), false);
      OPENERS['the sidebar'][1](ui);
      await ui.advance();
      OPENERS['the command bar'][1](ui);
      await ui.advance();
      const field = ui.find('.palette input');
      field.value = 'example.com';
      field.dispatchEvent(new ui.view.Event('input', { bubbles: true }));
      field.dispatchEvent(new ui.view.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await ui.advance();
      same(problems, 'a page that was asked for is in view', covers(), false);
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
        same(problems, 'a width set elsewhere is used after ' + end, width(), Math.max(210, ui.chrome.ui.size.sidebar));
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
    'a finger scrolls the list, holds a tab and opens its menu': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const finger = { pointerType: 'touch' };
      const [first, second] = ui.all('.row-tab');
      const target = ui.find('.space-btn:not([aria-current])');
      const moves = () => ui.core.log.filter((sent) => sent.command === 'tab.move').length;
      const scrolls = () => {
        const move = new ui.view.Event('touchmove', { bubbles: true, cancelable: true });
        second.dispatchEvent(move);
        return !move.defaultPrevented;
      };
      pointer(ui, second, 'pointerdown', finger);
      same(problems, 'a finger that just landed scrolls', scrolls(), true);
      pointer(ui, target, 'pointermove', finger);
      same(problems, 'a finger that moves at once drags', !!ui.find('.dragging, .drag-source'), false);
      pointer(ui, target, 'pointerup', finger);
      await ui.advance();
      same(problems, 'tabs moved by scrolling', moves(), 0);
      pointer(ui, second, 'pointerdown', finger);
      await ui.advance(400);
      same(problems, 'a finger that held the tab scrolls', scrolls(), false);
      pointer(ui, target, 'pointermove', finger);
      same(problems, 'a finger that held the tab drags', !!ui.find('.dragging'), true);
      pointer(ui, target, 'contextmenu');
      pointer(ui, target, 'pointerup', finger);
      await ui.advance();
      same(problems, 'tabs moved by holding', moves(), 1);
      const active = ui.core.state.window.active_tab;
      const other = [first, ...ui.all('.row-tab')].find((row) => row.isConnected && row.dataset.id !== active);
      pointer(ui, other, 'pointerdown', finger);
      await ui.advance(600);
      pointer(ui, other, 'contextmenu');
      pointer(ui, other, 'pointerup', finger);
      pointer(ui, other, 'click');
      await ui.advance();
      same(problems, 'a long press opens the menu', shown(ui.find('.menu')), true);
      same(problems, 'letting go keeps the tab', ui.core.state.window.active_tab, active);
      check(ui.view).forEach((problem) => problems.push('the menu: ' + problem));
      ui.close();
    },
    'row actions without hover': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const seen = ui.all('.row-tab').filter((row) => shown(row.querySelector('.close'))).length;
      same(problems, 'close buttons in view', seen, kind === 'touch' ? ui.all('.row-tab').length : 0);
      ui.close();
    },
    'the main pointer changes while the browser runs': async (problems) => {
      const other = POINTERS.find((name) => name !== kind);
      for (const [query, surface] of [['agents=1', 'the find bar'], ['agents=1&text=200', 'the find bar'], ['agents=1', 'downloads'], ['agents=1', 'a peek'], ['mode=quick', 'the command bar']]) {
        const ui = await open(query, 1000, 700);
        OPENERS[surface][1](ui);
        await ui.advance();
        const sent = () => JSON.stringify(ui.chrome.ui.sent);
        const before = snapshot(ui.view);
        const first = sent();
        await ui.use(other);
        const what = surface + ' in ' + query;
        same(problems, what + ', the page area follows', sent() !== first, true);
        check(ui.view).forEach((problem) => problems.push(what + ': ' + problem));
        const settled = sent();
        await ui.resize(1001, 700);
        await ui.resize(1000, 700);
        same(problems, what + ', the page area after a resize', sent(), settled);
        await ui.use(kind);
        same(problems, what + ', the page area comes back', sent(), first);
        shifts(before, snapshot(ui.view)).forEach((shift) => problems.push(what + ', back again: ' + shift));
        ui.close();
      }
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
    'a shortcut changes while tabs are open': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const tip = () => ui.find('.row-tab .close').title;
      await ui.change((state) => (state.platform = 'linux'));
      for (const shortcut of ['Ctrl+W', 'Ctrl+Shift+Y']) {
        ui.core.deliver({ type: 'commands', commands: [{ id: 'tab.close', args: {}, title: 'Close tab', shortcut }] });
        await ui.advance();
        same(problems, 'the tip of the close button', tip(), 'Close tab (' + shortcut + ')');
      }
      ui.close();
    },
    'the buttons name their shortcuts': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const nav = (action, shortcut) => ({ id: 'history.nav', args: { action, wait: false }, title: action, shortcut });
      ui.core.deliver({ type: 'commands', commands: [nav('back', 'Alt+Left'), nav('reload', 'Ctrl+R'), { id: 'palette.open', title: 'New tab', shortcut: 'Ctrl+T' }, { id: 'sidebar.toggle', title: 'Show or hide sidebar', shortcut: 'Ctrl+Shift+B' }] });
      await ui.change((state) => (state.platform = 'linux'));
      const tips = ui.all('.sidebar button').map((node) => node.title);
      for (const tip of ['Back (Alt+Left)', 'Reload (Ctrl+R)', 'New tab (Ctrl+T)']) same(problems, 'a button says ' + tip, tips.includes(tip), true);
      same(problems, 'the sidebar button names its shortcut', tips.some((tip) => tip.endsWith('(Ctrl+Shift+B)')), true);
      ui.close();
    },
    'a new tab waits for an address': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      await ui.change((state) => (state.tabs[state.window.active_tab].url = 'orbweave://chrome/start.html'));
      const field = ui.find('.url-input');
      same(problems, 'the address field at rest', field.value, '');
      field.focus();
      await ui.advance();
      same(problems, 'the address field in use', field.value, '');
      ui.core.deliver({ type: 'palette', mode: 'current' });
      await ui.advance();
      same(problems, 'the command bar for this tab', ui.find('.palette input').value, '');
      ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'example.com' });
      await ui.advance(400);
      press(ui, ui.find('.palette [role="option"]'));
      await ui.advance();
      same(problems, 'tabs opened beside an empty one', sent(ui, 'tab.open').length, 0);
      same(problems, 'pages opened in the empty one', sent(ui, 'navigate').length, 1);
      same(problems, 'what the command bar asks for', ui.find('.palette input').placeholder, 'Search or enter address');
      ui.close();
    },
    'the current tab is closed from the command bar': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const tab = ui.core.state.window.active_tab;
      ui.core.deliver({ type: 'commands', commands: [{ id: 'tab.close', title: 'Close tab', summary: 'Close a tab' }] });
      ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'close tab' });
      await ui.advance(400);
      const row = ui.all('.palette [role="option"]').find((node) => node.textContent.includes('Close tab'));
      if (row) press(ui, row);
      await ui.advance();
      same(problems, 'the tab that closes', JSON.stringify((sent(ui, 'tab.close')[0] || {}).args), JSON.stringify({ tab }));
      ui.close();
    },
    'the command bar makes a folder and renames the Space': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const pick = async (query, title) => {
        ui.core.deliver({ type: 'palette', mode: 'new_tab', query });
        await ui.advance(400);
        const row = ui.all('.palette [role="option"]').find((node) => node.textContent.includes(title));
        same(problems, 'the command bar finds ' + title, !!row, true);
        if (row) press(ui, row);
        await ui.advance(400);
        const field = ui.view.document.activeElement;
        same(problems, title + ' ends in a name field', field.classList.contains('rename') && field.getAttribute('aria-label'), title === 'Rename Space' ? 'Space name' : 'Folder name');
        key(ui, 'Escape');
        await ui.advance();
      };
      await pick('create folder', 'Create folder');
      await pick('rename space', 'Rename Space');
      same(problems, 'folders made', sent(ui, 'folder.create').length, 1);
      ui.close();
    },
    'a Space is made and named in one go': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      press(ui, ui.all('.sidebar button').find((node) => node.getAttribute('aria-label') === 'Create Space'));
      await ui.advance();
      same(problems, 'the new Space is shown', (sent(ui, 'space.create')[0] || { args: {} }).args.switch, true);
      ui.close();
    },
    'a Space is renamed and deleted': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const space = ui.core.state.active_space;
      const icon = () => ui.find('.space-btn[data-id="' + space + '"]');
      const choose = async (label) => {
        const item = ui.all('.menu [role="menuitem"]').find((node) => node.textContent.includes(label));
        same(problems, 'the menu offers ' + label, !!item, true);
        if (item) press(ui, item);
        await ui.advance();
      };
      pointer(ui, icon(), 'contextmenu');
      await ui.advance();
      await choose('Rename Space');
      const field = ui.find('.row-header .rename');
      same(problems, 'the name takes the keyboard', !!field && ui.view.document.activeElement === field, true);
      if (field) {
        const other = ui.core.state.spaces.find((s) => s.id !== space).name;
        field.value = other.toUpperCase();
        key(ui, 'Enter');
        await ui.advance();
        same(problems, 'a name that is taken is refused', [(ui.find('.toast.error') || {}).textContent, sent(ui, 'space.set').length], ['There is already a Space named ' + other, 0]);
        same(problems, 'and can be changed at once', ui.view.document.activeElement === field && field.isConnected, true);
        field.value = 'Garden';
        key(ui, 'Enter');
        await ui.advance();
      }
      same(problems, 'the new name', JSON.stringify((sent(ui, 'space.set')[0] || {}).args), JSON.stringify({ space, name: 'Garden' }));
      pointer(ui, icon(), 'contextmenu');
      await ui.advance();
      await choose('Delete Space');
      same(problems, 'nothing is deleted before the second choice', sent(ui, 'space.delete').length, 0);
      same(problems, 'the first choice keeps the Space', ui.view.document.activeElement.textContent.includes('Keep Space'), true);
      ui.close();
    },
    'the pointer rests on the edge of a hidden sidebar': async (problems) => {
      const ui = await open('hidden', 1000, 700);
      const mode = () => ui.find('#app').dataset.sidebar;
      const move = (type, clientX) => pointer(ui, ui.view.document.body, type, { clientX, clientY: 300, pointerType: 'mouse', buttons: 0 });
      move('pointermove', 2);
      move('pointermove', 300);
      await ui.advance(400);
      same(problems, 'a pointer that passes by', mode(), 'hidden');
      move('pointermove', 2);
      await ui.advance(400);
      same(problems, 'a pointer that rests', mode(), 'overlay');
      same(problems, 'the page keeps the keyboard', !!ui.view.document.activeElement.closest('.sidebar'), false);
      ui.find('.sidebar').dispatchEvent(new ui.view.PointerEvent('pointerleave'));
      await ui.advance(400);
      same(problems, 'a pointer that leaves', mode(), 'hidden');
      ui.close();
    },
    'a download ends': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const file = { download: 'd_new', name: 'report.pdf', url: 'https://example.com/report.pdf', state: 'in_progress', received: 1, total: 2 };
      await ui.change((state) => (state.downloads = [file].concat(state.downloads || [])));
      same(problems, 'a download that runs says nothing', !!ui.find('.toast'), false);
      await ui.change((state) => (state.downloads = [Object.assign({}, file, { state: 'done', path: '/tmp/report.pdf' })].concat(state.downloads.slice(1))));
      same(problems, 'the message', (ui.find('.toast > span') || {}).textContent, 'report.pdf downloaded');
      same(problems, 'its one button', ui.all('.toast button').map((node) => node.textContent + ', ' + node.getAttribute('aria-label')), 'Open, Open report.pdf');
      OPENERS.downloads[1](ui);
      await ui.advance();
      same(problems, 'the first download has the keyboard', !!ui.view.document.activeElement.closest('.download'), true);
      same(problems, 'its button opens the file', ui.view.document.activeElement.getAttribute('aria-label'), 'Open report.pdf, 2 B');
      ui.view.document.activeElement.click();
      same(problems, 'the file that opens', sent(ui, 'download.open').map((message) => message.args), [{ download: 'd_new' }]);
      ui.close();
    },
    'the message of a download opens the file': async (problems) => {
      const told = async (query) => {
        const ui = await open(query, 1000, 700);
        const file = { download: 'd_new', name: 'report.pdf', state: 'in_progress', received: 1, total: 2 };
        await ui.change((state) => state.downloads.unshift(file));
        await ui.change((state) => (state.downloads[0] = Object.assign({}, file, { state: 'done' })));
        return ui;
      };
      const asked = (ui, command) => sent(ui, command).map((message) => message.args.download);
      const at = (ui) => ui.view.document.activeElement;
      const last = (ui) => ui.core.log.filter((entry) => entry.type === 'focus').pop().target;

      const clicked = await told('agents=1');
      press(clicked, clicked.find('.toast button'));
      await clicked.advance();
      same(problems, 'a click opens the file', asked(clicked, 'download.open'), 'd_new');
      same(problems, 'and the message leaves', !!clicked.find('.toast'), false);
      same(problems, 'and the page has the keyboard', last(clicked), 'page');
      clicked.close();

      for (const query of ['agents=1', 'agents=1&hidden']) {
        const keys = await told(query);
        OPENERS['the sidebar'][1](keys);
        await keys.advance();
        same(problems, query + ', Focus sidebar goes to the button first', at(keys).getAttribute('aria-label'), 'Open report.pdf');
        await keys.advance(30000);
        same(problems, query + ', the message waits while the button has the keyboard', !!keys.find('.toast'), true);
        OPENERS['the sidebar'][1](keys);
        await keys.advance();
        same(problems, query + ', and then to the sidebar', !!at(keys).closest('.sidebar'), true);
        keys.close();
      }

      const menu = await told('agents=1');
      menu.find('.toast button').focus();
      key(menu, 'F10', { shiftKey: true });
      await menu.advance();
      await menu.advance(30000);
      same(problems, 'the message waits under its menu', !!menu.find('.toast'), true);
      same(problems, 'its menu', menu.all('.menu .menu-label').map((node) => node.textContent), 'Open,Show in folder');
      menu.all('.menu-item')[1].click();
      await menu.advance();
      same(problems, 'the folder that is shown', asked(menu, 'download.reveal'), 'd_new');
      same(problems, 'the message leaves after that', !!menu.find('.toast'), false);
      menu.close();

      const escaped = await told('agents=1');
      escaped.find('.toast button').focus();
      key(escaped, 'Escape');
      await escaped.advance();
      same(problems, 'Escape puts the message away', [!!escaped.find('.toast'), last(escaped)], [false, 'page']);
      escaped.close();

      const left = await told('agents=1');
      await left.advance(9000);
      same(problems, 'the message stays long enough to use', !!left.find('.toast'), true);
      await left.advance(2000);
      same(problems, 'and leaves by itself', !!left.find('.toast'), false);
      left.close();
    },
    'a Space without tabs says how to open one': async (problems) => {
      const keys = { linux: 'Ctrl+T', windows: 'Ctrl+T', macos: '\u2318T' };
      for (const platform of Object.keys(keys)) {
        const ui = await open('platform=' + platform, 1000, 700);
        const line = () => ui.find('.page-start');
        same(problems, platform + ', with a tab', shown(line()), false);
        await ui.change((state) => Object.assign(state.spaces.find((s) => s.id === state.active_space), { pinned: [], today: [], active_tab: null }));
        same(problems, platform + ', the line', Array.from(line().querySelector('button').children, (node) => node.textContent).join(' '), 'Press ' + keys[platform] + ' to open a tab');
        press(ui, line().querySelector('button'));
        await ui.advance();
        same(problems, platform + ', a click opens the command bar', ui.view.document.activeElement.className, 'palette-field');
        key(ui, 'Enter');
        await ui.advance();
        same(problems, platform + ', Return on the empty field goes nowhere', ['tab.show', 'space.switch', 'tab.open'].flatMap((command) => sent(ui, command)).length, 0);
        key(ui, 'Escape');
        await ui.advance();
        line().querySelector('button').focus();
        ui.view.document.activeElement.click();
        await ui.advance();
        same(problems, platform + ', so does the keyboard', shown(ui.find('.palette')), true);
        ui.close();
      }
      const ui = await open('platform=linux', 1000, 700);
      ui.core.deliver({ type: 'commands', commands: [] });
      await ui.change((state) => Object.assign(state.spaces.find((s) => s.id === state.active_space), { pinned: [], today: [], active_tab: null }));
      same(problems, 'without a shortcut', ui.find('.page-start').textContent, 'Open a tab');
      ui.close();
    },
    'a right click on the interface': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const stopped = (node) => {
        const event = new ui.view.MouseEvent('contextmenu', { bubbles: true, cancelable: true });
        node.dispatchEvent(event);
        return event.defaultPrevented;
      };
      same(problems, 'the engine menu on a button', stopped(ui.find('.new-tab')), true);
      same(problems, 'the engine menu in a text field', stopped(ui.find('.url-input')), false);
      ui.close();
    },
    'icons line up along both edges of the sidebar': async (problems) => {
      for (const size of ['', '&text=150']) {
        const ui = await open('platform=linux&agents=2' + size, 1000, 700);
        const middle = (node) => {
          const rect = node.getBoundingClientRect();
          return Math.round(rect.left + rect.width / 2);
        };
        const sameLine = (what, selectors) => {
          const seen = selectors.map((selector) => middle(ui.find(selector)));
          same(problems, what + size, seen, seen.map(() => seen[0]));
        };
        sameLine('the first icons', ['.row-tab .favicon', '.sidebar-top .icon-btn .icon', '.url-icon .icon', '.new-tab .icon', '.agent-row .agent-icon .icon', '.sidebar-foot .icon-btn .icon']);
        sameLine('the last icons', ['.sidebar-top .icon-btn:last-child .icon', '.url-shields .icon', '.row-header .icon-btn .icon', '.agent-row .icon-btn:last-child .icon', '.sidebar-foot .icon-btn:last-child .icon']);
        ui.close();
      }
    },
    'answers to a question fill the card': async (problems) => {
      const ui = await open('prompts', 1000, 700);
      for (const actions of ui.all('.sidebar .prompt-actions')) {
        const lines = new Map();
        for (const button of actions.querySelectorAll('.btn')) {
          const rect = button.getBoundingClientRect();
          const line = lines.get(rect.top) || { left: rect.left, right: rect.right };
          lines.set(rect.top, { left: Math.min(line.left, rect.left), right: Math.max(line.right, rect.right) });
        }
        const whole = actions.getBoundingClientRect();
        for (const line of lines.values()) same(problems, 'a line of answers', [line.left, line.right].map(Math.round), [whole.left, whole.right].map(Math.round));
      }
      ui.close();
    },
    'a question is seen while the sidebar is hidden': async (problems) => {
      const ui = await open('prompts&hidden', 640, 420);
      const box = ui.find('.prompts.floating');
      const page = () => ui.view.OrbChrome.ui.sent.content;
      same(problems, 'every question is over the page', [box.querySelectorAll('.prompt').length, ui.all('.sidebar .prompt').length], [ui.core.state.prompts.length, 0]);
      ui.core.state.prompts = ui.core.state.prompts.filter((prompt) => prompt.kind === 'permission');
      ui.core.pushState();
      await ui.advance();
      ui.view.document.activeElement.blur();
      const start = page();
      same(problems, 'the page starts below them', start.y >= Math.floor(box.getBoundingClientRect().bottom), true);
      ui.core.deliver({ type: 'focus', target: 'sidebar' });
      await ui.advance();
      same(problems, 'the shortcut to the sidebar goes to the question first', box.contains(ui.view.document.activeElement), true);
      ui.core.deliver({ type: 'focus', target: 'sidebar' });
      await ui.advance();
      same(problems, 'and then to the sidebar', !!ui.view.document.activeElement.closest('.sidebar'), true);
      same(problems, 'the page stays where it is', page().y, start.y);
      ui.core.state.prompts = [];
      ui.core.pushState();
      await ui.advance();
      same(problems, 'the page takes the room back', page().y < start.y, true);
      ui.close();
    },
    'the pane in use shows its whole ring': async (problems) => {
      const ui = await open('split=2', 1000, 700);
      same(problems, 'the sidebar paints over it', ui.view.getComputedStyle(ui.find('.sidebar')).backgroundColor, 'rgba(0, 0, 0, 0)');
      ui.close();
    },
    'Spaces stay on one line however many there are': async (problems) => {
      for (const count of [3, 8, 12, 30]) {
        const ui = await open('spaces=' + count, 1000, 700);
        const what = count + ' Spaces, ';
        const row = ui.find('.spaces');
        const whole = (node) => {
          const [inner, outer] = [node.getBoundingClientRect(), row.getBoundingClientRect()];
          return inner.left >= outer.left - 1 && inner.right <= outer.right + 1;
        };
        const current = () => ui.find('.space-btn[aria-current]');
        const lines = () => new Set(ui.all('.space-btn').map((button) => Math.round(button.getBoundingClientRect().top))).size;
        const fits = ui.all('.space-btn').every(whole);
        same(problems, what + 'lines of icons', lines(), 1);
        same(problems, what + 'the menu is offered', shown(ui.find('.all-spaces')), !fits);
        for (const space of [count - 1, Math.floor(count / 2), 0]) {
          act(ui, 'space.switch', { space: ui.core.state.spaces[space].id });
          await ui.advance();
          same(problems, what + 'Space ' + space + ' is current and in view', current().dataset.id === ui.core.state.spaces[space].id && whole(current()), true);
        }
        row.scrollLeft = 10000;
        same(problems, what + 'the current one stays in view when scrolled away', whole(current()), true);
        current().focus();
        for (let step = 1; step < count; step += 1) {
          key(ui, 'ArrowRight');
          const at = ui.view.document.activeElement;
          same(problems, what + 'the arrow reaches Space ' + step, at.dataset.id, ui.core.state.spaces[step].id);
          same(problems, what + 'Space ' + step + ' is in view with the keyboard on it', whole(at), true);
          same(problems, what + 'the current Space covers Space ' + step, at.getBoundingClientRect().left < current().getBoundingClientRect().right - 1, false);
        }
        if (!fits) {
          press(ui, ui.find('.all-spaces'));
          await ui.advance();
          same(problems, what + 'the menu names every Space', ui.all('.menu-item').length, count);
          same(problems, what + 'the menu starts on the current one', ui.view.document.activeElement.getAttribute('aria-checked'), 'true');
          key(ui, 'End');
          ui.view.document.activeElement.click();
          await ui.advance();
          same(problems, what + 'the menu goes to a Space', current().dataset.id, ui.core.state.spaces[count - 1].id);
          same(problems, what + 'that Space is in view', whole(current()), true);
        }
        ui.close();
      }
    },
    'an empty Space offers nothing twice': async (problems) => {
      const ui = await open('single', 1000, 700);
      await ui.change((state) => Object.assign(ui.core.active(), { pinned: [], today: [] }));
      same(problems, 'ways to open a tab', ui.all('.sidebar button').filter((node) => shown(node) && node.textContent === 'New tab').length, 1);
      same(problems, 'a button that clears nothing', shown(ui.find('.section-action')), false);
      ui.close();
    },
    'a private Space has no tabs': async (problems) => {
      const ui = await open('empty', 1000, 700);
      const words = () => ui.find('.tree-empty').textContent;
      const space = (state) => state.spaces.find((s) => s.id === state.active_space);
      await ui.change((state) => Object.assign(space(state), { pinned: [], today: [], ephemeral: true }));
      same(problems, 'it says what is kept', words().includes('gone when you quit'), true);
      await ui.change((state) => (space(state).ephemeral = false));
      same(problems, 'another Space does not', words().includes('gone when you quit'), false);
      ui.close();
    },
    'a tab is moved into a folder from its menu': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      pointer(ui, ui.find('.row-tab'), 'contextmenu');
      await ui.advance();
      const names = ui.all('.menu [role="menuitem"]').map((node) => node.textContent);
      const state = ui.core.state;
      const folder = state.spaces.find((s) => s.id === state.active_space).pinned.find((node) => node.type === 'folder');
      same(problems, 'the menu offers the folder', names.some((name) => name.includes('Move to ' + folder.name)), true);
      ui.close();
    },
    'agent activity is asked for': async (problems) => {
      const asked = async (query, message, before) => {
        const ui = await open(query, 1000, 700);
        if (before) await before(ui);
        const start = ui.core.log.length;
        ui.core.deliver(Object.assign({ type: 'agents' }, message));
        await ui.advance();
        const moves = ui.core.log.slice(start).filter((sent) => sent.type === 'focus').map((sent) => sent.target);
        const inside = !!ui.view.document.activeElement.closest('.agent-row');
        ui.close();
        return moves + ' ' + inside;
      };
      same(problems, 'with an agent the keyboard goes to it', await asked('agents=1', {}), 'interface true');
      same(problems, 'without one the page keeps the keyboard', await asked('agents=1', {}, (ui) => ui.change((state) => (state.agents = []))), 'page false');
      same(problems, 'an agent that asks leaves the keyboard alone', await asked('agents=1', { quiet: true }), ' false');
    },
    'Escape is used by one thing at a time': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const row = ui.find('.row-tab');
      pointer(ui, row, 'pointerdown', { button: 0 });
      pointer(ui, row, 'pointermove', { clientX: 60, clientY: 400 });
      await ui.advance();
      same(problems, 'a tab is dragged', !!ui.chrome.ui.drag, true);
      same(problems, 'a drag uses Escape', key(ui, 'Escape'), true);
      same(problems, 'the drag ends', !!ui.chrome.ui.drag, false);
      ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'zzzz' });
      await ui.advance(600);
      const clear = ui.find('.palette button');
      same(problems, 'the command bar offers a button', !!clear, true);
      if (clear) clear.focus();
      same(problems, 'the command bar uses Escape on its button', key(ui, 'Escape'), true);
      await ui.advance();
      same(problems, 'the command bar is closed', shown(ui.find('.palette')), false);
      ui.close();
    },
    'Escape in the choice to delete a Space goes back to the Space': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const button = ui.find('.space-btn[aria-current]');
      button.focus();
      key(ui, 'F10', { shiftKey: true });
      await ui.advance();
      key(ui, 'End');
      ui.view.document.activeElement.click();
      await ui.advance();
      same(problems, 'the choice is open', ui.find('.menu').getAttribute('aria-label').startsWith('Delete '), true);
      key(ui, 'Escape');
      await ui.advance();
      same(problems, 'the Space has the keyboard', ui.view.document.activeElement === ui.find('.space-btn[aria-current]'), true);
      ui.close();
    },
    'a Space is moved and renamed with keys': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      const order = () => ui.core.state.spaces.map((space) => space.id).join();
      const spaces = order().split(',');
      const button = () => ui.find('.space-btn[data-id="' + spaces[0] + '"]');
      button().focus();
      same(problems, 'the first Space cannot go further', key(ui, 'ArrowUp', { altKey: true }), true);
      await ui.advance();
      same(problems, 'nothing was sent', sent(ui, 'space.reorder').length, 0);
      key(ui, 'ArrowDown', { altKey: true });
      await ui.advance(600);
      same(problems, 'the order', order(), [spaces[1], spaces[0]].concat(spaces.slice(2)).join());
      same(problems, 'the moved Space keeps the keyboard', ui.view.document.activeElement === button(), true);
      same(problems, 'the move is told', ui.all('[role="status"]').map((node) => node.textContent).join(''), 'Personal, 2 of 3');
      key(ui, 'F10', { shiftKey: true });
      await ui.advance();
      const labels = ui.all('.menu [role="menuitem"]').filter((node) => !node.getAttribute('aria-disabled')).map((node) => node.querySelector('.menu-label').textContent);
      same(problems, 'the menu moves it back', labels.includes('Move earlier'), true);
      key(ui, 'Escape');
      await ui.advance();
      key(ui, 'F2');
      await ui.advance();
      same(problems, 'F2 renames the Space', ui.view.document.activeElement.classList.contains('rename'), true);
      ui.close();
    },
    'results and downloads tell their place': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      OPENERS.downloads[1](ui);
      await ui.advance();
      const list = ui.find('.download-list');
      same(problems, 'downloads are a list', list && list.getAttribute('role'), 'list');
      same(problems, 'each download is an item', ui.all('.download').every((node) => node.getAttribute('role') === 'listitem'), true);
      ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'a' });
      await ui.advance(600);
      const results = ui.all('.palette [role="option"]');
      same(problems, 'there are results', results.length > 1, true);
      same(problems, 'each result knows its place', results.map((node) => node.getAttribute('aria-posinset') + '/' + node.getAttribute('aria-setsize')).join(), results.map((_, at) => at + 1 + '/' + results.length).join());
      ui.close();
    },
    'the keyboard never goes behind the downloads': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      OPENERS.downloads[1](ui);
      await ui.advance();
      ui.find('.row-tab').focus();
      same(problems, 'downloads stay open beside the tabs', shown(ui.find('.downloads')), true);
      const area = ui.find('.downloads').getBoundingClientRect();
      const behind = ui.all('.agents button').find((node) => node.getBoundingClientRect().bottom > area.top);
      same(problems, 'a button is behind the downloads', !!behind, true);
      if (behind) behind.focus();
      same(problems, 'downloads close for it', shown(ui.find('.downloads')), false);
      same(problems, 'it keeps the keyboard', ui.view.document.activeElement === behind, true);
      ui.close();
    },
    'keys of an input method stay with the text': async (problems) => {
      const ui = await open('agents=1', 1000, 700);
      for (const [name, pressed] of [['Escape', { isComposing: true }], ['Enter', { keyCode: 229 }], ['ArrowDown', { isComposing: true }]]) {
        ui.core.deliver({ type: 'palette', mode: 'new_tab', query: 'a' });
        await ui.advance(600);
        same(problems, name + ' while composing is left alone', key(ui, name, pressed), false);
        await ui.advance();
        same(problems, 'the command bar stays open after ' + name, shown(ui.find('.palette')), true);
      }
      ui.close();
    },
    'Escape in Settings goes one step back': async (problems) => {
      const ui = await Pages.open('settings', 100, Pages.filled);
      const at = () => ui.view.document.activeElement;
      const field = ui.find('.settings-search');
      field.focus();
      same(problems, 'an empty search leaves Escape alone', key(ui, 'Escape'), false);
      field.value = 'tabs';
      field.dispatchEvent(new ui.view.Event('input'));
      same(problems, 'a search uses Escape', key(ui, 'Escape'), true);
      same(problems, 'the search is empty', field.value, '');
      await Pages.SETTINGS.boosts(ui);
      same(problems, 'the form is open', !!at().closest('.entry-form'), true);
      same(problems, 'the form uses Escape', key(ui, 'Escape'), true);
      same(problems, 'the button that opened it has the keyboard', at().textContent, 'Add Boost');
      const remove = ui.all('.btn.danger').find((node) => node.textContent === 'Remove');
      remove.focus();
      remove.click();
      same(problems, 'the button asks again', remove.dataset.confirm, 'true');
      same(problems, 'the question uses Escape', key(ui, 'Escape'), true);
      same(problems, 'the question is gone', remove.dataset.confirm, 'false');
      same(problems, 'the button keeps the keyboard', at() === remove, true);
      same(problems, 'the next Escape is left alone', key(ui, 'Escape'), false);
      ui.close();
    },
    'Escape in the library goes one step back': async (problems) => {
      const ui = await Pages.open('library', 100, Pages.spaces);
      await Pages.LIBRARY.history(ui);
      const field = ui.find('input.search');
      field.focus();
      same(problems, 'an empty search leaves Escape alone', key(ui, 'Escape'), false);
      field.value = 'word';
      field.dispatchEvent(new ui.view.Event('input'));
      same(problems, 'a search uses Escape', key(ui, 'Escape'), true);
      same(problems, 'the search is empty', field.value, '');
      ui.close();
    },
    'a shortcut comes while the keyboard is on its way to the page': async (problems) => {
      for (const over of ['the command bar', 'the find bar', 'downloads', 'the sidebar', 'agent activity']) {
        const ui = await open('agents=1', 1000, 700);
        ui.core.deliver({ type: 'focus', target: 'page' });
        key(ui, 'E', { ctrlKey: true, shiftKey: true });
        if (over === 'agent activity') ui.core.deliver({ type: 'agents' });
        else OPENERS[over][1](ui);
        await ui.advance();
        const asked = ui.core.log.filter((sent) => sent.type === 'focus').map((sent) => sent.target);
        same(problems, over + ' has the last word on the keyboard', asked.pop(), 'interface');
        ui.close();
      }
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
    for (kind of POINTERS) {
      for (const use of names) {
        const found = [];
        await USES[use](found);
        problems.push(...found.map((problem) => use + ' with ' + kind + ': ' + problem));
      }
    }
    return names.length * POINTERS.length;
  }

  root.LayoutUses = { every };
})(globalThis);
