(function () {
  'use strict';
  const bridge = globalThis.orbweave;

  test('messages queue until a host channel exists, then flush in order', () => {
    const sent = [];
    delete globalThis.orbweaveHost;
    bridge.send({ type: 'ready' });
    globalThis.orbweaveHost = (text) => sent.push(JSON.parse(text));
    const id = bridge.send({ type: 'invoke', command: 'tab.open', args: { url: 'https://example.com' } });
    eq(sent.map((m) => m.type), ['ready', 'invoke']);
    eq(sent[1], { type: 'invoke', id, command: 'tab.open', args: { url: 'https://example.com' } });
    ok(Number.isInteger(id) && id > 0);
  });

  test('a host set by a test page wins over the channel of the engine', () => {
    const sent = [];
    globalThis.chrome = { webview: { postMessage: () => sent.push('engine') } };
    globalThis.orbweaveHost = () => sent.push('page');
    bridge.fire('tab.reload');
    delete globalThis.chrome;
    eq(sent, ['page']);
  });

  test('invoke ids increase and fire sends empty args', () => {
    const sent = [];
    globalThis.orbweaveHost = (text) => sent.push(JSON.parse(text));
    bridge.fire('tab.reload');
    bridge.fire('tab.close', { id: 't_1' });
    ok(sent[1].id > sent[0].id);
    eq(sent[0].args, {});
  });

  test('receive dispatches by type and accepts strings', () => {
    const seen = [];
    const off = bridge.on('toast', (m) => seen.push(m.message));
    ok(bridge.receive('{"type":"toast","message":"Copied"}'));
    ok(bridge.receive({ type: 'toast', message: 'Again' }));
    off();
    bridge.receive({ type: 'toast', message: 'Ignored' });
    eq(seen, ['Copied', 'Again']);
    ok(!bridge.receive('not json'));
    ok(!bridge.receive({ nope: 1 }));
  });

  test('results for unknown ids leave pending invokes alone', () => {
    globalThis.orbweaveHost = () => {};
    const outcome = {};
    bridge.invoke('palette.query', { query: 'x' }).then((v) => (outcome.value = v));
    ok(bridge.receive({ type: 'result', id: 999999, ok: true, value: 1 }));
    eq(outcome, {});
  });

  test('a host that answers synchronously still resolves the invoke', () => {
    globalThis.orbweaveHost = (text) => {
      const message = JSON.parse(text);
      if (message.type === 'invoke') bridge.receive({ type: 'result', id: message.id, ok: true, value: { echoed: message.command } });
    };
    const outcome = {};
    bridge.invoke('palette.query', { query: 'x' }).then((v) => (outcome.value = v));
    drainMicrotasks();
    eq(outcome, { value: { echoed: 'palette.query' } });
  });

  test('failed results reject the invoke with the error', () => {
    globalThis.orbweaveHost = (text) => {
      const message = JSON.parse(text);
      bridge.receive({ type: 'result', id: message.id, ok: false, error: { code: 'nope', message: 'denied' } });
    };
    const outcome = {};
    bridge.invoke('tab.close', { id: 't' }).catch((e) => (outcome.error = e));
    drainMicrotasks();
    eq(outcome, { error: { code: 'nope', message: 'denied' } });
  });

  test('a patch changes only the path it names', () => {
    const seen = [];
    const off = bridge.on('state', (message) => seen.push(message.state));
    bridge.receive({ type: 'state', state: { tabs: { a: { title: 'A' }, b: { title: 'B' } }, spaces: [{ today: [{ id: 'a' }, { id: 'b' }] }], dark: false } });
    bridge.receive({
      type: 'patch',
      changes: [
        { at: ['tabs', 'a', 'title'], value: 'New' },
        { at: ['tabs', 'c'], value: { title: 'C' } },
        { at: ['tabs', 'b'] },
        { at: ['spaces', 0, 'today'], from: 0, cut: 1, put: [{ id: 'c' }, { id: 'd' }] },
        { at: ['dark'], value: true },
      ],
    });
    off();
    const [before, after] = seen;
    eq(before.tabs, { a: { title: 'A' }, b: { title: 'B' } });
    eq(after, { tabs: { a: { title: 'New' }, c: { title: 'C' } }, spaces: [{ today: [{ id: 'c' }, { id: 'd' }, { id: 'b' }] }], dark: true });
    ok(after.spaces[0].today[2] === before.spaces[0].today[1]);
  });
})();
