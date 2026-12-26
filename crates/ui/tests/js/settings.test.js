(function (root) {
  'use strict';
  load('tests/js/settings-page.js');
  const S = root.OrbSettingsModel;
  const FIELDS = root.OrbSettingsFields.flatMap((section) => section.fields);
  const NAMED = ['aria-label', 'aria-labelledby'];

  const SAMPLES = {
    toggle: () => true,
    number: (spec) => spec.min,
    select: (spec) => spec.options[0].value,
    text: () => '',
    folder: () => null,
    engine: () => 'ddg',
    target: () => ({ kind: 'local' }),
    time: () => null,
    panel: (spec) => (spec.key === 'general.shortcuts' || spec.key === 'page.profiles' ? {} : []),
    list: (spec) => (spec.shape === 'map' ? {} : []),
  };

  function defaults(changes) {
    const settings = {};
    for (const spec of FIELDS) {
      const path = spec.key.split('.');
      const last = path.pop();
      const at = path.reduce((node, name) => (node[name] = node[name] || {}), settings);
      at[last] = changes && spec.key in changes ? changes[spec.key] : SAMPLES[spec.type](spec);
    }
    return settings;
  }

  function open(changes, body, platform) {
    root.settingsPage('main', 'unused')({}, (page) => {
      page.state({ settings: defaults(changes), platform: platform || 'linux', spaces: [{ id: 's1', name: 'Home' }, { id: 's2', name: 'Work' }] });
      body(page);
    });
  }

  const node = (page, key) => page.doc.getElementById('field-' + key.replace(/\./g, '-'));
  const shown = (page, key) => {
    for (let at = node(page, key); at; at = at.parentNode) if (at.getAttribute('data-miss') !== null) return false;
    return true;
  };
  const type = (page, text) => {
    const box = page.find('Search settings');
    box.value = text;
    box.fire('input');
  };
  const spec = (key) => FIELDS.find((field) => field.key === key);

  const defaultRow = (page) => page.doc.body.all((n) => n.className === 'field' && n.textContent.includes('Default browser'))[0];

  test('the default browser row follows the system and asks to change it', () => {
    const answers = { 'default.browser.status': () => ({ default: false }), 'default.browser.set': () => ({ default: false, opened_settings: true }) };
    root.settingsPage('general', 'unused', answers)({}, (page) => {
      drainMicrotasks();
      const row = defaultRow(page);
      ok(!row.hidden && row.textContent.includes('open in another browser'), row.textContent);
      page.press('Make default');
      drainMicrotasks();
      eq(page.sent('default.browser.set').length, 1);
      ok(row.textContent.includes('settings page that opened'), row.textContent);
      page.replies['default.browser.status'] = () => ({ default: true });
      page.windowEvents.focus();
      drainMicrotasks();
      ok(row.textContent.includes('open in orbweave'), row.textContent);
      ok(row.all((n) => n.tagName === 'button')[0].hidden);
    });
  });

  test('the default browser row hides where the system cannot say', () => {
    root.settingsPage('general', 'unused', { 'default.browser.status': () => ({ error: 'unsupported' }) })({}, (page) => {
      drainMicrotasks();
      ok(defaultRow(page).hidden);
    });
  });

  test('every setting has a named control with help text', () => {
    open(null, (page) => {
      for (const field of FIELDS) {
        const at = node(page, field.key);
        ok(at, 'no control for ' + field.key);
        ok(at.textContent.includes(field.hint) || at.dump().includes(field.hint), 'no help text for ' + field.key);
        for (const input of at.all((n) => ['input', 'select', 'textarea'].includes(n.tagName) && !n.hidden)) {
          ok(NAMED.some((name) => input.getAttribute(name)), 'a control of ' + field.key + ' has no name');
        }
      }
    });
  });

  test('buttons and forms that do the same thing have their own names', () => {
    const engines = [{ keyword: 'a', name: 'Alpha', url: 'https://a.test/%s' }, { keyword: 'b', name: 'Beta', url: 'https://b.test/%s' }, { keyword: 'c', name: 'Gamma', url: 'https://c.test/%s' }];
    open(null, (page) => {
      const settings = Object.assign(defaults(), { search_engines: engines });
      settings.general.default_search = 'a';
      page.state({ settings, platform: 'linux', spaces: [] });
      for (const tag of ['button', 'form']) {
        const names = page.doc.body.all((n) => n.tagName === tag && n.getAttribute('aria-label')).map((n) => n.getAttribute('aria-label'));
        eq(names.filter((name, at) => names.indexOf(name) !== at), []);
      }
    });
  });

  test('focus stays on a control when its list is drawn again', () => {
    const engines = [{ keyword: 'a', name: 'Alpha', url: 'https://a.test/%s' }, { keyword: 'b', name: 'Beta', url: 'https://b.test/%s' }];
    const settings = (list) => Object.assign(defaults(), { search_engines: list });
    open(null, (page) => {
      page.state({ settings: settings(engines), platform: 'linux', spaces: [] });
      page.find('Make default: Beta').focus();
      page.state({ settings: settings(engines.concat({ keyword: 'c', name: 'Gamma', url: 'https://c.test/%s' })), platform: 'linux', spaces: [] });
      eq(page.doc.activeElement.getAttribute('aria-label'), 'Make default: Beta');
      page.state({ settings: settings(engines.slice(0, 1)), platform: 'linux', spaces: [] });
      eq(page.doc.activeElement.getAttribute('aria-label'), 'Search engines');
    });
  });

  test('deleting all history asks twice and forgets the first press when focus leaves', () => {
    open(null, (page) => {
      const button = page.doc.body.all((n) => n.tagName === 'button' && n.textContent === 'Delete all history')[0];
      button.fire('click');
      eq([button.textContent, root.OrbSettingsPage.view.said.textContent], ['Delete all history now', 'Press again to delete all history']);
      button.fire('blur');
      eq([button.textContent, page.sent('history.clear').length], ['Delete all history', 0]);
      button.fire('click');
      button.fire('click');
      eq(page.sent('history.clear').length, 1);
    });
  });

  test('typing a word shows matching settings from every section', () => {
    open(null, (page) => {
      type(page, 'spell');
      eq(shown(page, 'general.spell_check'), true);
      eq(shown(page, 'tabs.max_awake_tabs'), false);
      type(page, 'history');
      eq(shown(page, 'privacy.record_history'), true);
      eq(shown(page, 'backup.include_history'), true);
      eq(shown(page, 'appearance.mode'), false);
      type(page, 'tabs.max_awake_tabs');
      eq(shown(page, 'tabs.max_awake_tabs'), true);
      type(page, 'zzz');
      eq(root.OrbSettingsPage.view.unmatched.hidden, false);
      page.find('Search settings').fire('keydown', { key: 'Escape' });
      eq(root.OrbSettingsPage.view.unmatched.hidden, true);
      eq(FIELDS.filter((field) => !shown(page, field.key)), []);
    });
  });

  test('one section shows at a time and search looks in all of them', () => {
    open(null, (page) => {
      const { sections, links, picker } = root.OrbSettingsPage.view;
      const visible = () => Array.from(sections).filter(([, at]) => at.getAttribute('data-away') === null && at.getAttribute('data-miss') === null).map(([id]) => id);
      const current = () => Array.from(links).filter(([, link]) => link.getAttribute('aria-current') === 'page').map(([id]) => id);
      eq([visible(), current(), picker.value], [['general'], ['general'], 'general']);
      links.get('privacy').fire('click');
      eq([visible(), current(), picker.value], [['privacy'], ['privacy'], 'privacy']);
      type(page, 'include history');
      eq([visible(), current()], [['backups'], []]);
      eq(links.get('tabs').getAttribute('data-none'), '');
      links.get('privacy').fire('click');
      eq([visible(), page.find('Search settings').value], [['privacy'], '']);
      globalThis.location.hash = '#tabs.max_awake_tabs';
      page.windowEvents.hashchange();
      eq(visible(), ['tabs']);
      picker.value = 'agents';
      picker.fire('change');
      eq(globalThis.location.hash, '#agents');
    });
  });

  test('a setting waits for the one it depends on', () => {
    const held = (key) => root.OrbSettingsPage.view.controls.get(key).box.getAttribute('inert') !== null;
    for (const field of FIELDS.filter((at) => at.needs)) eq(spec(field.needs).type, 'toggle');
    open({ 'tabs.sleep_enabled': false }, (page) => {
      eq([held('tabs.sleep_after_minutes'), held('tabs.archive_keep_days')], [true, false]);
      page.state({ settings: defaults({}), platform: 'linux', spaces: [] });
      eq(held('tabs.sleep_after_minutes'), false);
    });
  });

  test('forms stay closed until they are needed', () => {
    open(null, (page) => {
      const form = page.find('Add Boost');
      eq(form.hidden, true);
      page.press('Add Boost');
      eq([form.hidden, page.doc.activeElement === page.find('Boost name')], [false, true]);
      page.find('Boost name').value = 'Quiet';
      form.fire('keydown', { key: 'Escape' });
      eq([form.hidden, page.find('Boost name').value], [true, '']);
    });
  });

  test('a setting that does nothing here is off limits and says why', () => {
    open(null, (page) => {
      ok(root.OrbSettingsPage.view.controls.get('privacy.webrtc').box.getAttribute('inert') !== null);
      ok(node(page, 'privacy.webrtc').textContent.includes('Not needed on Linux'));
      eq(root.OrbSettingsPage.view.controls.get('privacy.safe_browsing').box.getAttribute('inert'), null);
    }, 'linux');
    open(null, () => eq(root.OrbSettingsPage.view.controls.get('privacy.webrtc').box.getAttribute('inert'), null), 'windows');
    ok(S.hint({ hint: 'Soon.', on: ['macos'] }, 'windows').endsWith('Not available on Windows.'));
    ok(S.hint({ hint: 'Soon.', on: [] }, 'macos').endsWith('Not available yet.'));
    eq(S.works(spec('backup.sync_settings'), 'linux'), true);
    ok(S.hint(spec('privacy.block_third_party_cookies'), 'macos').endsWith('Always on in macOS.'));
  });

  test('the backups section shows the state of settings sync', () => {
    const sync = {
      on: true,
      running: false,
      lastSyncMs: Date.now(),
      lastError: null,
      needsCode: false,
      devices: [
        { id: 'd1', os: 'linux', thisDevice: true, writtenMs: Date.now() },
        { id: 'd2', os: 'macos', thisDevice: false, writtenMs: null, problem: 'the file is damaged or incomplete' },
      ],
      boostsOff: ['Quiet'],
    };
    open(null, (page) => {
      const row = root.OrbSettingsPage.view.syncRow;
      const settings = root.OrbSettingsPage.view.settings;
      eq(row.node.hidden, true);
      page.state({ settings, sync });
      eq(row.node.hidden, false);
      const text = row.node.textContent;
      for (const part of ['Last sync: just now', 'Linux d1 (this machine)', 'macOS d2. Skipped: the file is damaged or incomplete', 'turn them on: Quiet']) ok(text.includes(part), part + ' in ' + text);
      eq(row.code.hidden, true);
      page.replies['backup.sync'] = () => ({ sync, recoveryCode: 'abcd-1234' });
      row.now.fire('click');
      drainMicrotasks();
      eq(page.sent('backup.sync'), [{}]);
      ok(row.node.textContent.includes('abcd-1234'));
      page.state({ settings, sync: Object.assign({}, sync, { needsCode: true, lastError: 'enter the recovery code' }) });
      ok(row.node.textContent.includes('enter the recovery code'));
      eq(row.code.hidden, false);
      row.code.value = ' wxyz-5678 ';
      row.now.fire('click');
      drainMicrotasks();
      eq(page.sent('backup.sync').pop(), { password: 'wxyz-5678' });
      eq(row.code.value, '');
      page.state({ settings, sync: Object.assign({}, sync, { running: true }) });
      eq(row.now.getAttribute('aria-disabled'), 'true');
      const sent = page.sent('backup.sync').length;
      row.now.fire('click');
      eq(page.sent('backup.sync').length, sent);
      page.state({ settings, sync: { on: false } });
      eq(row.node.hidden, true);
    });
  });

  test('the recovery code is shown when asked for and after the backup that makes it', () => {
    open(null, (page) => {
      const code = page.find('Your recovery code');
      eq(code.textContent, '');
      page.replies['backup.code'] = () => ({ recoveryCode: 'abcd-1234' });
      page.press('Show code');
      eq(code.textContent, 'abcd-1234');
      page.press('Hide code');
      eq(code.textContent, '');
      page.replies['backup.run'] = () => ({ name: 'one', recoveryCode: 'efgh-5678' });
      page.press('Back up now');
      eq(code.textContent, 'efgh-5678');
    });
  });

  test('lists are edited in the page', () => {
    open({ 'agents.space_confirm': { s2: 'always' } }, (page) => {
      const list = node(page, 'agents.space_confirm');
      ok(list.textContent.includes('Work') && list.textContent.includes('Always'));
      page.find('Space for the approval rule').value = '*';
      page.find('When to ask').value = 'never';
      page.submit('Add rule, ' + spec('agents.space_confirm').label);
      eq(page.sent('settings.set').pop(), { key: 'agents.space_confirm', value: { s2: 'always', '*': 'never' } });
      page.click('Remove Work');
      eq(page.sent('settings.set').pop(), { key: 'agents.space_confirm', value: {} });
    });
  });

  test('a wrong list entry is explained next to the list', () => {
    open(null, (page) => {
      const list = spec('env.watch_commands');
      page.find('Command name').value = 'a b';
      page.submit('Add command, ' + list.label);
      eq(page.sent('settings.set'), []);
      ok(node(page, 'env.watch_commands').textContent.includes(list.columns[0].error));
      eq(page.find('Command name').getAttribute('aria-invalid'), 'true');
    });
  });

  test('a folder setting shows its folder and opens the system dialog', () => {
    open({ 'general.downloads_dir': '/home/ada/web' }, (page) => {
      const row = node(page, 'general.downloads_dir');
      ok(row.textContent.includes('/home/ada/web'));
      eq(row.all((n) => n.tagName === 'input').length, 0);
      const choose = page.find('Choose Downloads folder');
      let finish = null;
      page.replies['settings.choose'] = () => ({ wait: (resolve) => (finish = resolve) });
      page.click('Choose Downloads folder');
      page.click('Choose Downloads folder');
      eq(page.sent('settings.choose'), [{ key: 'general.downloads_dir' }]);
      eq(choose.getAttribute('aria-disabled'), 'true');
      finish({ key: 'general.downloads_dir' });
      drainMicrotasks();
      eq(choose.getAttribute('aria-disabled'), null);
      page.replies['settings.choose'] = () => ({ error: 'there is no folder at /home/ada/web' });
      page.click('Reveal Downloads folder');
      eq(page.sent('settings.choose').pop(), { key: 'general.downloads_dir', reveal: true });
      ok(row.textContent.includes('there is no folder at /home/ada/web'));
      page.click('Use default Downloads folder');
      eq(page.sent('settings.set'), [{ key: 'general.downloads_dir', value: null }]);
    });
    open(null, (page) => {
      ok(node(page, 'env.recordings_dir').textContent.includes('Agent files folder'));
      eq(['Reveal', 'Use default'].map((name) => page.find(name + ' Recordings folder').hidden), [true, true]);
    });
  });

  test('upload folders are added with the system dialog', () => {
    open({ 'page.upload_roots': ['/srv/a'] }, (page) => {
      const label = spec('page.upload_roots').label;
      page.click('Add folder ' + label);
      eq(page.sent('settings.choose'), [{ key: 'page.upload_roots' }]);
      page.click('Remove /srv/a');
      eq(page.sent('settings.set'), [{ key: 'page.upload_roots', value: [] }]);
    });
  });

  test('a backup folder is chosen, not typed', () => {
    open(null, (page) => {
      const kind = page.find('Destination');
      const shows = (name) => !page.find(name).hidden;
      eq(['Choose Destination', 'Reveal Destination'].map(shows), [false, false]);
      page.replies['settings.choose'] = () => ({ key: 'backup.target' });
      kind.value = 'folder';
      kind.fire('change');
      drainMicrotasks();
      eq([page.sent('settings.choose'), page.sent('settings.set')], [[{ key: 'backup.target' }], []]);
      eq(kind.value, 'local');
      page.state({ settings: defaults({ 'backup.target': { kind: 'folder', path: '/nas/orbweave' } }), platform: 'linux', spaces: [] });
      eq([kind.value, shows('Choose Destination'), shows('Reveal Destination')], ['folder', true, true]);
      ok(node(page, 'backup.target').textContent.includes('/nas/orbweave'));
    });
  });

  test('list values keep their stored shape', () => {
    const lists = spec('privacy.filter_lists');
    const one = [{ name: 'easylist', url: 'https' + '://example.com/a.txt', enabled: true }];
    const two = S.listAdd(lists, one, { name: 'mine', url: 'https' + '://example.com/b.txt' }).value;
    eq(two[1], { name: 'mine', url: 'https' + '://example.com/b.txt', enabled: true });
    eq(S.listSwitch(lists, two, 'mine', false)[1].enabled, false);
    eq(S.listRemove(lists, two, 'easylist').length, 1);
    eq(S.listAdd(lists, one, { name: 'easylist', url: 'https' + '://example.com/b.txt' }).error, 'Already on the list');
    eq(S.listAdd(spec('privacy.shields_off'), [], { site: 'https' + '://www.Example.com/page' }).value, ['example.com']);
    eq(S.listAdd(spec('page.never_save'), [], { site: 'shop.test' }).value, ['https' + '://shop.test']);
    const watch = S.listAdd(spec('env.watch_commands'), {}, { name: 'say', command: 'say "page changed" -v 1' }).value;
    eq(watch, { say: ['say', 'page changed', '-v', '1'] });
    eq(S.splitWords(S.joinWords(['a b', "it's", 'x="y z"'])), ['a b', "it's", 'x="y z"']);
    eq(S.splitWords('say "open'), []);
  });

  test('backups can go to GitHub', () => {
    const target = spec('backup.target');
    eq(S.coerce(target, { kind: 'github', repo: 'example/backups' }).value, { kind: 'github', repo: 'example/backups' });
    eq(S.coerce(target, { kind: 'github', repo: 'backups' }).ok, false);
  });

  test('Boosts are added and removed in the page', () => {
    const boosts = [{ id: 'x1', name: 'Quiet', domain: 'news.test', css: 'a{}', js: '', enabled: true }];
    open({ boosts }, (page) => {
      page.click('Remove Quiet');
      eq(page.sent('settings.set'), []);
      page.click('Remove Boost now Quiet');
      eq(page.sent('settings.set').pop(), { key: 'boosts', value: [] });
    });
    eq(S.newBoost('Quiet', 'https' + '://news.test/a', 'a{}', '').args, { name: 'Quiet', domain: 'news.test', css: 'a{}' });
    eq(S.newBoost('Quiet', 'news.test', '', '').field, 'css');
  });

  test('a link to one setting puts the focus on it', () => {
    open(null, (page) => {
      type(page, 'zzz');
      globalThis.location.hash = '#appearance.mode';
      page.windowEvents.hashchange();
      eq(page.find('Search settings').value, '');
      ok(page.doc.activeElement === root.OrbSettingsPage.view.controls.get('appearance.mode').input);
    });
  });

  test('a focused choice follows a change made elsewhere', () => {
    open({ 'appearance.mode': 'light' }, (page) => {
      const input = root.OrbSettingsPage.view.controls.get('appearance.mode').input;
      input.focus();
      page.state({ settings: defaults({ 'appearance.mode': 'dark' }), platform: 'linux', spaces: [] });
      eq(input.value, 'dark');
    });
  });

  test('the command bar finds a setting and opens it', () => {
    const built = root.OrbPalette.build({ state: root.Fixtures.state(), query: 'light or dark' });
    const group = built.groups.find((g) => g.kind === 'setting');
    eq(group.items[0].command, 'settings.show');
    eq(group.items[0].args, { setting: 'appearance.mode' });
    eq(root.OrbPalette.build({ state: root.Fixtures.state(), query: '' }).groups.some((g) => g.kind === 'setting'), false);
    for (const field of FIELDS) {
      const items = root.OrbPalette.build({ state: root.Fixtures.state(), query: field.key }).flat;
      ok(items.some((item) => item.kind === 'setting' && item.args.setting === field.key), field.key + ' is not in the command bar');
    }
  });
})(globalThis);
