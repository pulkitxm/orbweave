(function () {
  'use strict';
  load('tests/js/dom.js');

  const before = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const doc = globalThis.FakeDom.createDocument();
  doc.readyState = 'loading';
  Object.defineProperty(globalThis, 'document', { value: doc, configurable: true, writable: true });
  load('assets/ui.js');
  if (before) Object.defineProperty(globalThis, 'document', before);
  else delete globalThis.document;

  const { promptCard } = globalThis.OrbChrome;

  function tagged(node, tag) {
    return node.all((child) => child.tagName === tag);
  }

  function card(kind, username) {
    return promptCard({ id: 'p7', tab: 't1', kind, origin: 'https://example.com', message: '', default: null, label: '', username });
  }

  function answers(act) {
    const sent = [];
    const host = globalThis.orbweaveHost;
    globalThis.orbweaveHost = (text) => sent.push(JSON.parse(text));
    act();
    globalThis.orbweaveHost = host;
    return sent.map((message) => [message.command, message.args]);
  }

  function press(node, label) {
    const button = tagged(node, 'button').find((b) => b.textContent === label);
    return answers(() => button.fire('click'));
  }

  test('the save password card names the site and the user and offers three answers', () => {
    const node = card('save_password', 'ada');
    eq(tagged(node, 'p').map((p) => p.textContent), ['Save your password for example.com?', 'ada']);
    eq(tagged(node, 'button').map((b) => b.textContent), ['Never for this site', 'Not now', 'Save']);
    eq(node.attributes['aria-describedby'], 'prompt-p7-text');
    eq(press(node, 'Save'), [['permission.respond', { prompt: 'p7', allow: true }]]);
    eq(press(node, 'Not now'), [['permission.respond', { prompt: 'p7', allow: false }]]);
    eq(press(node, 'Never for this site'), [['permission.respond', { prompt: 'p7', allow: false, remember: true }]]);
  });

  test('a known login is offered as an update', () => {
    const node = card('update_password', '');
    eq(tagged(node, 'p').map((p) => p.textContent), ['Update your password for example.com?']);
    eq(node.attributes['aria-describedby'], undefined);
    eq(press(node, 'Update'), [['permission.respond', { prompt: 'p7', allow: true }]]);
  });

  test('a login being saved says so and takes no second answer', () => {
    const node = promptCard({ id: 'p7', tab: 't1', kind: 'save_password', origin: 'https://example.com', message: '', username: 'ada', saving: true });
    eq(tagged(node, 'button').map((b) => [b.textContent, b.attributes['aria-disabled']]), [['Saving\u2026', 'true']]);
    eq(answers(() => tagged(node, 'button')[0].fire('click')), []);
    eq(answers(() => node.fire('keydown', { key: 'Escape' })), []);
  });

  test('a login that was not saved says why and can be tried again', () => {
    const why = 'The password was not saved: the keyring did not answer in time';
    const node = promptCard({ id: 'p7', tab: 't1', kind: 'save_password', origin: 'https://example.com', message: why, username: 'ada', saving: false });
    eq(tagged(node, 'p').map((p) => p.textContent), ['Save your password for example.com?', 'ada', why]);
    eq(node.attributes['aria-describedby'], 'prompt-p7-text prompt-p7-why');
    eq(press(node, 'Save'), [['permission.respond', { prompt: 'p7', allow: true }]]);
  });

  test('a password card never asks for focus and Escape only skips it', () => {
    const node = card('save_password', 'ada');
    ok(tagged(node, 'button').every((b) => !('data-focus' in b.attributes) && !('autofocus' in b.attributes)));
    eq(answers(() => node.fire('keydown', { key: 'Escape' })), [['permission.respond', { prompt: 'p7', allow: false }]]);
    eq(answers(() => node.fire('keydown', { key: 'Enter' })), []);
  });

  test('a page dialog offers its default answer to the keyboard', () => {
    const focused = (kind) => card(kind).all((child) => 'data-focus' in child.attributes).map((child) => child.textContent || child.tagName.toLowerCase());
    eq(focused('alert'), ['OK']);
    eq(focused('confirm'), ['Continue']);
    eq(focused('beforeunload'), ['Leave page']);
    eq(focused('prompt'), ['input']);
    eq(focused('permission'), []);
  });

  test('every card names its prompt, so a new one is told from the one already answered', () => {
    eq(['alert', 'permission', 'save_password'].map((kind) => card(kind).attributes['data-id']), ['p7', 'p7', 'p7']);
  });

  test('a site is allowed once, allowed every time or blocked, and Escape keeps nothing', () => {
    const node = promptCard({ id: 'p8', kind: 'permission', origin: 'https://example.com', message: 'camera', label: 'camera', asker: 'page', keeps: true });
    eq(tagged(node, 'button').map((b) => b.textContent), ['Block', 'Allow', 'Allow every time']);
    eq(press(node, 'Allow'), [['permission.respond', { prompt: 'p8', allow: true }]]);
    eq(press(node, 'Allow every time'), [['permission.respond', { prompt: 'p8', allow: true, remember: true }]]);
    eq(press(node, 'Block'), [['permission.respond', { prompt: 'p8', allow: false, remember: true }]]);
    eq(answers(() => node.fire('keydown', { key: 'Escape' })), [['permission.respond', { prompt: 'p8', allow: false }]]);
    eq(node.attributes['aria-describedby'], 'prompt-p8-text');
  });

  test('a click that was meant for the page does not answer a question that just appeared', () => {
    const { now } = Date;
    let time = 1000;
    Date.now = () => time;
    const node = promptCard({ id: 'p8', kind: 'permission', origin: 'https://example.com', message: 'camera', label: 'camera', asker: 'page', keeps: true });
    const click = () => answers(() => tagged(node, 'button')[2].fire('click', { detail: 1 }));
    eq(click(), []);
    time += 500;
    eq(click(), [['permission.respond', { prompt: 'p8', allow: true, remember: true }]]);
    Date.now = now;
  });

  test('a page inside the page is named and its answer is not kept', () => {
    const title = (asker) => tagged(promptCard({ id: 'p8', kind: 'permission', origin: 'https://other.test', label: 'location', asker, keeps: false }), 'p').map((p) => p.textContent);
    eq(title('frame'), ['other.test, inside this page, wants to use your location']);
    eq(title('page_or_frame'), ['other.test, or a page inside it, wants to use your location']);
  });

  test('other cards keep their answers', () => {
    const node = promptCard({ id: 'p8', kind: 'permission', origin: 'https://example.com', message: 'camera', label: 'camera' });
    eq(tagged(node, 'p').map((p) => p.textContent), ['example.com wants to use your camera']);
    eq(tagged(node, 'button').map((b) => b.textContent), ['Block', 'Allow camera']);
    eq(press(node, 'Block'), [['permission.respond', { prompt: 'p8', allow: false }]]);
  });
})();
