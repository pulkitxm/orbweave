(function (root) {
  'use strict';

  const KEPT = 2000;

  function useMouse(doc) {
    for (const rule of Array.from(doc.styleSheets).flatMap((sheet) => Array.from(sheet.cssRules))) {
      const wanted = rule.media ? rule.media.mediaText : '';
      if (wanted.includes('pointer: coarse')) rule.media.mediaText = 'not all';
      else if (wanted.includes('pointer: fine')) rule.media.mediaText = 'all';
    }
  }

  async function open(query, width, height) {
    const frame = root.document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;border:0;width:' + width + 'px;height:' + height + 'px';
    const loaded = new Promise((resolve) => frame.addEventListener('load', resolve, { once: true }));
    frame.src = '../../dev/preview.html?clock&motion=off&' + query;
    root.document.body.appendChild(frame);
    await loaded;
    const view = frame.contentWindow;
    view.document.hasFocus = () => true;
    useMouse(view.document);
    await view.MockClock.advance(1500);
    return {
      view,
      core: view.MockCore,
      chrome: view.OrbChrome,
      find: (selector) => view.document.querySelector(selector),
      all: (selector) => Array.from(view.document.querySelectorAll(selector)),
      advance: (ms) => view.MockClock.advance(ms == null ? 200 : ms),
      async change(edit) {
        edit(view.MockCore.state);
        view.MockCore.pushState();
        await view.MockClock.advance(200);
      },
      async resize(nextWidth, nextHeight) {
        if (view.innerWidth === nextWidth && view.innerHeight === nextHeight) return;
        const resized = new Promise((resolve) => view.addEventListener('resize', resolve, { once: true }));
        frame.style.width = nextWidth + 'px';
        frame.style.height = nextHeight + 'px';
        await resized;
        await view.MockClock.advance(200);
      },
      close: () => frame.remove(),
    };
  }

  function pointer(ui, node, type, extra) {
    const rect = node.getBoundingClientRect();
    const at = { clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2 };
    const Kind = /^(click|contextmenu|dblclick|auxclick)$/.test(type) ? ui.view.MouseEvent : ui.view.PointerEvent;
    node.dispatchEvent(new Kind(type, Object.assign({ bubbles: true, cancelable: true, view: ui.view, buttons: type === 'pointerup' ? 0 : 1 }, at, extra)));
  }

  function key(ui, pressed, extra) {
    const node = ui.view.document.activeElement || ui.view.document.body;
    node.dispatchEvent(new ui.view.KeyboardEvent('keydown', Object.assign({ key: pressed, bubbles: true, cancelable: true }, extra)));
  }

  function press(ui, node) {
    pointer(ui, node, 'pointerdown');
    pointer(ui, node, 'pointerup');
    pointer(ui, node, 'click');
  }

  async function report(suite) {
    let result;
    try {
      result = await suite();
    } catch (error) {
      result = { ran: 0, problems: ['the check stopped: ' + error + ' ' + (error && error.stack)] };
    }
    const node = root.document.createElement('pre');
    node.id = 'report';
    node.hidden = true;
    node.textContent = JSON.stringify({ ran: result.ran, found: result.problems.length, problems: result.problems.slice(0, KEPT) });
    root.document.body.appendChild(node);
  }

  root.LayoutFrame = { open, pointer, key, press, report };
})(globalThis);
