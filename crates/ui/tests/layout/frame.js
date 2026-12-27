(function (root) {
  'use strict';

  const KEPT = 2000;

  const POINTERS = { mouse: 'fine', touch: 'coarse' };
  const DRAWN_ROWS = '.row:nth-child(-n + 12) { content-visibility: visible !important; }';
  const pinned = new WeakMap();

  function pointerRules(doc) {
    const rules = Array.from(doc.styleSheets).flatMap((sheet) => Array.from(sheet.cssRules));
    return rules.filter((rule) => rule.media && rule.media.mediaText.includes('pointer:')).map((rule) => ({ media: rule.media, wants: rule.media.mediaText.includes('coarse') ? 'coarse' : 'fine' }));
  }

  function usePointer(view, kind) {
    const rules = pinned.get(view) || pointerRules(view.document);
    pinned.set(view, rules);
    for (const { media, wants } of rules) media.mediaText = wants === POINTERS[kind] ? 'all' : 'not all';
    view.document.documentElement.dataset.pointer = kind;
    if (view.OrbChrome) view.OrbChrome.ui.coarse.dispatchEvent(new view.Event('change'));
  }

  async function open(query, width, height, kind) {
    const frame = root.document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;border:0;width:' + width + 'px;height:' + height + 'px';
    const loaded = new Promise((resolve) => frame.addEventListener('load', resolve, { once: true }));
    frame.src = '../../dev/preview.html?clock&motion=off&' + query;
    root.document.body.appendChild(frame);
    await loaded;
    const view = frame.contentWindow;
    view.document.hasFocus = () => true;
    view.document.head.appendChild(view.document.createElement('style')).textContent = DRAWN_ROWS;
    usePointer(view, kind || 'mouse');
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
      async use(next) {
        usePointer(view, next);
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
    return !node.dispatchEvent(new ui.view.KeyboardEvent('keydown', Object.assign({ key: pressed, bubbles: true, cancelable: true }, extra)));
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

  root.LayoutFrame = { POINTERS: Object.keys(POINTERS), open, usePointer, pointer, key, press, report };
})(globalThis);
