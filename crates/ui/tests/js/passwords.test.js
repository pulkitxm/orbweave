(function () {
  'use strict';
  load('tests/js/dom.js');

  const S = globalThis.OrbSettingsModel;
  const SECRET = 'orb-weaver-7';
  const NAMES = ['document', 'orbweave', 'OrbIcons', 'location', 'addEventListener', 'setTimeout', 'clearTimeout'];

  function entry(id, origin, username, used) {
    return { id, origin, username, totp: false, last_used_ms: used == null ? null : used };
  }

  function many(count) {
    return Array.from({ length: count }, (_, n) => entry('c' + n, 'https://site' + n + '.test', 'ada'));
  }

  function withPage(pageSettings, body) {
    const before = NAMES.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
    const calls = [];
    const timers = new Map();
    const replies = {
      'shortcuts.list': () => ({ shortcuts: [] }),
      'vault.reveal': () => ({ password: SECRET }),
      'clipboard.copy': (args) => ({ text: args.text }),
    };
    const windowEvents = {};
    let onState = null;
    let nextTimer = 1;
    const doc = globalThis.FakeDom.createDocument();
    const fakes = {
      document: doc,
      OrbIcons: { install() {} },
      location: { hash: '' },
      addEventListener: (type, handler) => (windowEvents[type] = handler),
      setTimeout: (run, ms) => {
        timers.set(nextTimer, { run, ms });
        return nextTimer++;
      },
      clearTimeout: (id) => timers.delete(id),
      orbweave: {
        invoke: (command, args) => {
          calls.push({ command, args });
          return new Promise((resolve, reject) => {
            const reply = (replies[command] || (() => ({})))(args);
            if (reply && reply.wait) reply.wait(resolve, reject);
            else if (reply && reply.error) reject({ message: reply.error });
            else resolve(reply);
          });
        },
        on: (type, handler) => (onState = handler),
        send() {},
      },
    };
    for (const name of NAMES) Object.defineProperty(globalThis, name, { value: fakes[name], configurable: true, writable: true });
    const page = {
      doc,
      calls,
      timers,
      replies,
      windowEvents,
      settings: (next) => {
        onState({ state: { settings: { page: next } } });
        drainMicrotasks();
      },
      section: () => doc.getElementById('section-passwords'),
      find: (label) => page.section().all((node) => node.attributes['aria-label'] === label)[0],
      by: (name) => page.section().all((node) => node.className.split(' ').includes(name)),
      click: (label) => {
        const node = page.find(label);
        ok(node, 'no control named ' + label);
        node.focus();
        node.fire('click');
        drainMicrotasks();
      },
      press: (text) => {
        const node = page.section().all((n) => n.tagName === 'button' && n.textContent === text)[0];
        ok(node, 'no button ' + text);
        node.fire('click');
        drainMicrotasks();
      },
      add: (site, username, password) => {
        page.find('Site').value = site;
        page.find('User name').value = username;
        page.find('Password').value = password;
        page.find('Add login').fire('submit');
        drainMicrotasks();
      },
      sent: (command) => calls.filter((call) => call.command === command).map((call) => call.args),
      leaks: () => (doc.dump() + doc.body.dump() + JSON.stringify(globalThis.OrbSettingsPage.view.settings)).includes(SECRET),
    };
    try {
      load('assets/settings.js');
      page.settings(pageSettings);
      body(page);
    } finally {
      for (const [name, descriptor] of before) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor);
        else delete globalThis[name];
      }
      delete globalThis.OrbSettingsPage;
    }
  }

  const ADA = entry('c1', 'https://example.com', 'ada');
  const SHOW = 'Show for ada on example.com';
  const HIDE = 'Hide for ada on example.com';

  test('saved logins are sorted and searched only above eight', () => {
    const settings = (vault) => ({ page: { vault } });
    const few = S.savedLogins(settings([entry('c1', 'https://b.test', 'z'), entry('c2', 'http://a.test', 'y'), entry('c3', 'https://b.test', 'a')]), 'nothing');
    eq(few.logins.map((login) => login.id), ['c3', 'c1', 'c2']);
    eq(few.logins[2].site, 'http://a.test');
    eq(few.searchable, false);
    eq(S.savedLogins(settings(many(8))).searchable, false);
    const found = S.savedLogins(settings(many(9)), ' SITE4 ');
    eq([found.searchable, found.total, found.logins.map((login) => login.id)], [true, 9, ['c4']]);
    eq(S.savedLogins(settings(many(9)), 'ada').logins.length, 9);
    eq(S.savedLogins({}, ''), { total: 0, searchable: false, logins: [] });
  });

  test('password notes read well', () => {
    eq(S.lastUsed(null, 0), 'never used');
    eq(S.lastUsed(0, 5 * 60 * 1000), 'last used 5 min ago');
    eq(S.savedNote('updated'), 'Login updated');
    eq(S.importNote({ added: 3, updated: 1, unchanged: 0, skipped: 2 }), 'Passwords imported: 3 added, 1 updated, 0 unchanged, 2 skipped');
    eq(S.exportNote({ path: '/tmp/p.csv', logins: 1 }), '1 login exported to /tmp/p.csv');
    eq(S.exportNote({ path: '/tmp/p.csv', logins: 2 }), '2 logins exported to /tmp/p.csv');
  });

  test('the passwords section follows privacy and has both toggles', () => {
    withPage({ vault: [], save_passwords: true, autofill_passwords: false }, (page) => {
      const ids = page.doc.body.all((node) => node.tagName === 'section').map((node) => node.attributes.id);
      eq(ids[ids.indexOf('section-privacy') + 1], 'section-passwords');
      const save = page.find('Offer to save passwords');
      eq([save.checked, page.find('Fill saved passwords').checked], [true, false]);
      save.checked = false;
      save.fire('change');
      eq(page.sent('settings.set'), [{ key: 'page.save_passwords', value: false }]);
      ok(page.section().textContent.includes('No saved logins yet'));
    });
  });

  test('a shown password hides again after 30 seconds and leaves nothing behind', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.click(SHOW);
      eq(page.sent('vault.reveal'), [{ id: 'c1' }]);
      eq(page.by('secret')[0].textContent, SECRET);
      eq(page.by('secret')[0].hidden, false);
      const [timer] = Array.from(page.timers.values());
      eq(timer.ms, 30000);
      timer.run();
      eq(page.leaks(), false);
      eq(page.by('secret')[0].hidden, true);
      ok(page.find(SHOW));
    });
  });

  test('hiding by hand, hiding the page and leaving it all clear the password', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.click(SHOW);
      page.click(HIDE);
      eq([page.leaks(), page.timers.size], [false, 0]);
      page.click(SHOW);
      page.doc.visibilityState = 'hidden';
      page.doc.fire('visibilitychange');
      eq([page.leaks(), page.timers.size], [false, 0]);
      page.click(SHOW);
      ok(page.leaks());
      page.windowEvents.pagehide();
      eq(page.leaks(), false);
    });
  });

  test('a password that arrives after the page was hidden is dropped', () => {
    withPage({ vault: [ADA] }, (page) => {
      let answer = null;
      page.replies['vault.reveal'] = () => ({ wait: (resolve) => (answer = resolve) });
      page.click(SHOW);
      page.doc.visibilityState = 'hidden';
      page.doc.fire('visibilitychange');
      answer({ password: SECRET });
      drainMicrotasks();
      eq([page.leaks(), page.timers.size], [false, 0]);
    });
  });

  test('new state keeps a shown password and the focus, and a removed login takes it away', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.click(SHOW);
      const focused = page.doc.activeElement;
      page.settings({ vault: [entry('c2', 'https://a.test', 'grace'), ADA] });
      eq(page.by('login').length, 2);
      ok(page.leaks());
      ok(page.doc.activeElement === focused);
      page.settings({ vault: [entry('c2', 'https://a.test', 'grace')] });
      eq([page.leaks(), page.timers.size], [false, 0]);
      eq(page.doc.activeElement.attributes['aria-label'], 'Saved logins');
    });
  });

  test('copying a password never shows it', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.click('Copy password for ada on example.com');
      eq(page.sent('clipboard.copy'), [{ text: SECRET }]);
      eq(page.leaks(), false);
      ok(page.section().textContent.includes('Password copied'));
      page.replies['vault.reveal'] = () => ({ error: 'the keychain refused' });
      page.click('Copy password for ada on example.com');
      eq(page.sent('clipboard.copy').length, 1);
      ok(page.section().textContent.includes('the keychain refused'));
      ok(!page.section().textContent.includes('Password copied'));
    });
  });

  test('removing a login takes a second click', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.click('Remove for ada on example.com');
      eq(page.sent('vault.remove'), []);
      page.find('Remove login now for ada on example.com').fire('blur');
      page.click('Remove for ada on example.com');
      page.click('Remove login now for ada on example.com');
      eq(page.sent('vault.remove'), [{ id: 'c1' }]);
    });
  });

  test('the search field appears above eight logins and filters them', () => {
    withPage({ vault: many(8) }, (page) => {
      const search = page.find('Search logins');
      eq(search.hidden, true);
      page.settings({ vault: many(9) });
      eq(search.hidden, false);
      page.click('Show for ada on site3.test');
      search.value = 'site4';
      search.fire('input');
      eq(page.by('login').length, 1);
      eq(page.leaks(), false);
      search.value = 'nowhere';
      search.fire('input');
      ok(page.section().textContent.includes('No logins match'));
    });
  });

  test('a login is added once it has a site and a password', () => {
    withPage({ vault: [] }, (page) => {
      page.replies['vault.save'] = () => ({ status: 'added' });
      page.add('', 'ada', SECRET);
      eq(page.find('Site').attributes['aria-invalid'], 'true');
      page.add('example.com', 'ada', '');
      eq(page.find('Password').attributes['aria-invalid'], 'true');
      eq(page.sent('vault.save'), []);
      page.add(' example.com ', ' ada ', SECRET);
      eq(page.sent('vault.save'), [{ origin: 'example.com', username: 'ada', password: SECRET }]);
      eq([page.find('Password').value, page.leaks()], ['', false]);
      ok(page.section().textContent.includes('Login added'));
    });
  });

  test('sites that are never saved can be taken off the list', () => {
    withPage({ vault: [], never_save: ['https://bank.test', 'https://shop.test'] }, (page) => {
      page.click('Remove bank.test');
      eq(page.sent('settings.set'), [{ key: 'page.never_save', value: ['https://shop.test'] }]);
      page.settings({ vault: [], never_save: [] });
      eq(globalThis.OrbSettingsPage.view.passwords.neverPart.hidden, true);
    });
  });

  test('importing needs a file and shows the counts', () => {
    withPage({ vault: [] }, (page) => {
      page.replies['vault.import'] = () => ({ added: 2, updated: 1, unchanged: 4, skipped: 0 });
      page.press('Import');
      eq(page.sent('vault.import'), []);
      page.find('Import passwords file').value = ' /tmp/passwords.csv ';
      page.press('Import');
      eq(page.sent('vault.import'), [{ path: '/tmp/passwords.csv' }]);
      ok(page.section().textContent.includes('Passwords imported: 2 added, 1 updated, 4 unchanged, 0 skipped'));
      page.replies['vault.import'] = () => ({ error: 'no such file' });
      page.press('Import');
      ok(page.section().textContent.includes('no such file'));
    });
  });

  test('exporting warns first and shows how many logins were written', () => {
    withPage({ vault: [ADA] }, (page) => {
      page.replies['vault.export'] = (args) => ({ path: args.path, logins: 1 });
      const path = page.find('Export passwords file');
      path.value = '/tmp/passwords.csv';
      page.press('Export');
      eq(page.sent('vault.export'), []);
      ok(page.section().textContent.includes('Anyone who opens this file can read every password.'));
      path.fire('input');
      page.press('Export');
      eq(page.sent('vault.export'), []);
      page.press('Export without encryption');
      eq(page.sent('vault.export'), [{ path: '/tmp/passwords.csv' }]);
      ok(page.section().textContent.includes('1 login exported to /tmp/passwords.csv'));
    });
  });
})();
