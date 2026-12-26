(function (root) {
  'use strict';
  load('tests/js/dom.js');

  const NAMES = ['document', 'orbweave', 'OrbIcons', 'location', 'addEventListener', 'setTimeout', 'clearTimeout'];

  root.settingsPage = (sectionId, secret, revealed) => (pageSettings, body) => {
    const before = NAMES.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
    const calls = [];
    const timers = new Map();
    const replies = {
      'shortcuts.list': () => ({ shortcuts: [] }),
      ...revealed,
      'clipboard.copy': (args) => ({ text: args.text }),
    };
    const windowEvents = {};
    let onState = null;
    let nextTimer = 1;
    const doc = globalThis.FakeDom.createDocument();
    const fakes = {
      document: doc,
      OrbIcons: { install() {}, icon: () => doc.createElement('svg') },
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
      state: (next) => {
        onState({ state: next });
        drainMicrotasks();
      },
      settings: (next) => page.state({ settings: { page: next } }),
      section: () => doc.getElementById(sectionId),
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
      submit: (label) => {
        page.find(label).fire('submit');
        drainMicrotasks();
      },
      sent: (command) => calls.filter((call) => call.command === command).map((call) => call.args),
      leaks: () => (doc.dump() + doc.body.dump() + JSON.stringify(globalThis.OrbSettingsPage.view.settings)).includes(secret),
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
  };
})(globalThis);
