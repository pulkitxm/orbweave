(function (root) {
  'use strict';

  const doc = root.document;
  const Model = root.OrbSettingsModel;
  const Icons = root.OrbIcons;
  const bridge = root.orbweave;

  const view = { settings: null, update: null, controls: new Map(), errors: new Map(), sections: new Map(), engines: null, updates: null, active: Model.SECTIONS[0].id };

  function h(tag, props, children) {
    const node = doc.createElement(tag);
    for (const key of Object.keys(props || {})) {
      const value = props[key];
      if (value == null || value === false) continue;
      if (key === 'class') node.className = value;
      else if (key === 'text') node.textContent = value;
      else if (key === 'icon') node.appendChild(Icons.icon(doc, value));
      else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
      else node.setAttribute(key, value === true ? '' : value);
    }
    for (const child of [].concat(children || [])) {
      if (child != null && child !== false) node.appendChild(typeof child === 'string' ? doc.createTextNode(child) : child);
    }
    return node;
  }

  function submit(spec, raw) {
    const result = Model.coerce(spec, raw);
    const error = view.errors.get(spec.key);
    if (error) error.textContent = result.ok ? '' : result.error;
    if (!result.ok) return;
    const current = Model.get(view.settings, spec.key);
    if (JSON.stringify(current) === JSON.stringify(result.value)) return;
    const message = Model.command(spec.key, result.value);
    bridge.fire(message.command, message.args);
  }

  function control(spec) {
    switch (spec.type) {
      case 'toggle': {
        const input = h('input', { type: 'checkbox', role: 'switch', 'aria-label': spec.label });
        input.addEventListener('change', () => submit(spec, input.checked));
        return { node: h('label', { class: 'switch' }, [input, h('span', { class: 'knob' })]), set: (v) => (input.checked = !!v), input };
      }
      case 'number': {
        const input = h('input', { type: 'number', min: String(spec.min), max: String(spec.max), step: '1', 'aria-label': spec.label });
        input.addEventListener('change', () => submit(spec, input.value));
        const node = h('span', { class: 'number' }, [input, spec.unit ? h('span', { class: 'unit', text: spec.unit }) : null]);
        return { node, set: (v) => (input.value = v == null ? '' : String(v)), input };
      }
      case 'select': {
        const select = h('select', { 'aria-label': spec.label }, spec.options.map((o) => h('option', { value: String(o.value), text: o.label })));
        select.addEventListener('change', () => submit(spec, select.value));
        return { node: select, set: (v) => (select.value = String(v)), input: select };
      }
      case 'text': {
        const input = h('input', { type: 'text', placeholder: spec.placeholder, spellcheck: 'false', 'aria-label': spec.label });
        input.addEventListener('change', () => submit(spec, input.value));
        return { node: input, set: (v) => (input.value = v == null ? '' : String(v)), input };
      }
      case 'engine': {
        const select = h('select', { 'aria-label': spec.label });
        select.addEventListener('change', () => submit(spec, select.value));
        const set = (v) => {
          const engines = (view.settings && view.settings.search_engines) || [];
          const key = JSON.stringify(engines.map((e) => [e.keyword, e.name]));
          if (select.dataset.key !== key) {
            select.dataset.key = key;
            select.replaceChildren.apply(select, engines.map((e) => h('option', { value: e.keyword, text: e.name })));
          }
          select.value = v || '';
        };
        return { node: select, set, input: select };
      }
      case 'target': {
        const kind = h('select', { 'aria-label': spec.label }, Model.TARGETS.map((t) => h('option', { value: t.value, text: t.label })));
        const path = h('input', { type: 'text', placeholder: 'Folder path', spellcheck: 'false', 'aria-label': 'Backup folder' });
        const send = () => submit(spec, { kind: kind.value, path: path.value });
        kind.addEventListener('change', () => {
          path.hidden = kind.value !== 'folder';
          if (kind.value !== 'folder') send();
          else path.focus();
        });
        path.addEventListener('change', send);
        const set = (v) => {
          const value = v || { kind: 'local' };
          kind.value = value.kind;
          path.hidden = value.kind !== 'folder';
          if (doc.activeElement !== path) path.value = value.path || '';
        };
        return { node: h('span', { class: 'target' }, [kind, path]), set, input: kind };
      }
      case 'time': {
        const label = h('span', { class: 'value' });
        const now = h('button', { class: 'btn', type: 'button', text: 'Back Up Now', onclick: () => bridge.fire('backup.run', {}) });
        return { node: h('span', { class: 'target' }, [label, now]), set: (v) => (label.textContent = Model.relativeTime(v, Date.now())), input: null };
      }
      default:
        return { node: h('span'), set: () => {}, input: null };
    }
  }

  function fieldRow(spec) {
    const c = control(spec);
    const error = h('span', { class: 'error', 'aria-live': 'polite' });
    view.controls.set(spec.key, c);
    view.errors.set(spec.key, error);
    return h('div', { class: 'field field-' + spec.type }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: spec.label }), spec.hint ? h('div', { class: 'field-hint', text: spec.hint }) : null, error]),
      h('div', { class: 'field-control' }, [c.node]),
    ]);
  }

  function engineList() {
    view.engines = h('div', { class: 'engines' });
    return h('section', { class: 'section', id: 'section-engines' }, [h('h2', { text: 'Search Engines' }), h('p', { class: 'section-hint', text: 'Type a keyword and a space in the command bar to search with that engine.' }), view.engines]);
  }

  function renderEngines() {
    const engines = (view.settings && view.settings.search_engines) || [];
    const current = view.settings && view.settings.general && view.settings.general.default_search;
    const key = JSON.stringify([engines, current]);
    if (view.engines.dataset.key === key) return;
    view.engines.dataset.key = key;
    view.engines.replaceChildren.apply(
      view.engines,
      engines.map((e) =>
        h('div', { class: 'engine' }, [
          h('span', { class: 'keyword', text: e.keyword }),
          h('span', { class: 'engine-text' }, [h('span', { class: 'engine-name', text: e.name }), h('span', { class: 'engine-url', text: e.url })]),
          e.keyword === current
            ? h('span', { class: 'pill', text: 'Default' })
            : h('button', { class: 'btn', type: 'button', text: 'Make Default', onclick: () => bridge.fire('settings.set', { key: 'general.default_search', value: e.keyword }) }),
        ]),
      ),
    );
  }

  function updatesSection() {
    const version = h('span', { class: 'value' });
    const channel = h('select', { 'aria-label': 'Update channel' }, Model.CHANNELS.map((o) => h('option', { value: o.value, text: o.label })));
    channel.addEventListener('change', () => bridge.fire('update.settings.set', { channel: channel.value }));
    const warning = h('div', { class: 'field-hint', text: 'Nightly builds are untested and may break.' });
    const automatic = h('input', { type: 'checkbox', role: 'switch', 'aria-label': 'Automatic updates' });
    automatic.addEventListener('change', () => bridge.fire('update.settings.set', { automatic: automatic.checked }));
    const checked = h('span', { class: 'value' });
    const result = h('span', { class: 'error', 'aria-live': 'polite' });
    const check = h('button', { class: 'btn', type: 'button', text: 'Check Now', onclick: () => bridge.fire('update.check', {}) });
    const relaunch = h('button', { class: 'btn', type: 'button', text: 'Relaunch to Update', onclick: () => bridge.fire('update.apply', {}) });
    const row = (label, hint, control) =>
      h('div', { class: 'field' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), hint]), h('div', { class: 'field-control' }, control)]);
    view.updates = { version, channel, warning, automatic, checked, result, check, relaunch };
    return h('section', { class: 'section', id: 'section-updates' }, [
      h('h2', { text: 'Updates' }),
      h('div', { class: 'card' }, [
        row('Version', null, [version]),
        row('Channel', warning, [channel]),
        row('Automatic updates', null, [h('label', { class: 'switch' }, [automatic, h('span', { class: 'knob' })])]),
        row('Last checked', result, [h('span', { class: 'target' }, [checked, check, relaunch])]),
      ]),
    ]);
  }

  function renderUpdates() {
    const u = view.updates;
    const status = view.update;
    if (!u) return;
    if (!status) {
      u.version.textContent = 'Unknown';
      u.relaunch.hidden = true;
      return;
    }
    const current = status.current || {};
    u.version.textContent = (current.version || '') + (current.build ? ' (' + current.build + ')' : '');
    if (doc.activeElement !== u.channel) u.channel.value = status.channel || 'stable';
    u.warning.hidden = u.channel.value !== 'nightly';
    u.automatic.checked = !!status.automatic;
    const parsed = status.last_checked_at ? Date.parse(status.last_checked_at) : NaN;
    const at = isNaN(parsed) ? null : parsed;
    u.checked.textContent = status.state === 'checking' ? 'Checking...' : Model.relativeTime(at, Date.now());
    u.checked.title = status.last_checked_at || '';
    u.check.disabled = status.state === 'checking' || status.state === 'downloading';
    u.relaunch.hidden = status.state !== 'ready';
    const error = status.error;
    const managed = status.install && status.install.self_update === false && status.install.command;
    u.result.textContent = error ? error.message : managed ? 'Update with: ' + status.install.command : status.available ? status.available.version + ' is available' : '';
  }

  function build() {
    Icons.install(doc);
    const nav = h('nav', { class: 'nav' }, [h('div', { class: 'nav-title', text: 'Settings' })]);
    const main = h('main', { class: 'content' });
    const sections = Model.SECTIONS.concat([
      { id: 'engines', title: 'Search Engines', icon: 'search', fields: null },
      { id: 'updates', title: 'Updates', icon: 'download', fields: null },
    ]);
    for (const section of sections) {
      const link = h('button', { class: 'nav-item', type: 'button', icon: section.icon, onclick: () => jump(section.id) }, [h('span', { text: section.title })]);
      link.dataset.id = section.id;
      nav.appendChild(link);
      view.sections.set(section.id, link);
      if (!section.fields) {
        main.appendChild(section.id === 'updates' ? updatesSection() : engineList());
        continue;
      }
      main.appendChild(h('section', { class: 'section', id: 'section-' + section.id }, [h('h2', { text: section.title }), h('div', { class: 'card' }, section.fields.map(fieldRow))]));
    }
    main.addEventListener('scroll', () => spy(main), { passive: true });
    doc.body.append(nav, main);
    view.main = main;
    markNav();
  }

  function jump(id) {
    const target = doc.getElementById('section-' + id);
    if (target) target.scrollIntoView({ behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth', block: 'start' });
    view.active = id;
    markNav();
  }

  function spy(main) {
    let current = view.active;
    for (const id of view.sections.keys()) {
      const node = doc.getElementById('section-' + id);
      if (node && node.offsetTop - main.scrollTop < 120) current = id;
    }
    if (current !== view.active) {
      view.active = current;
      markNav();
    }
  }

  function markNav() {
    view.sections.forEach((link, id) => link.classList.toggle('active', id === view.active));
  }

  function applyMode() {
    const mode = (view.settings && view.settings.appearance && view.settings.appearance.mode) || 'system';
    const dark = mode === 'dark' || (mode === 'system' && root.matchMedia && root.matchMedia('(prefers-color-scheme: dark)').matches);
    doc.documentElement.dataset.mode = dark ? 'dark' : 'light';
  }

  function render() {
    applyMode();
    view.controls.forEach((c, key) => {
      if (c.input && doc.activeElement === c.input && c.input.type !== 'checkbox') return;
      c.set(Model.get(view.settings, key));
    });
    renderEngines();
    renderUpdates();
  }

  function start() {
    build();
    bridge.on('state', (message) => {
      if (!message.state || !message.state.settings) return;
      view.settings = message.state.settings;
      view.update = (message.state.update && message.state.update.status) || null;
      render();
    });
    bridge.send({ type: 'ready' });
    if (root.location && root.location.hash === '#updates') jump('updates');
  }

  root.OrbSettingsPage = { start, view };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
