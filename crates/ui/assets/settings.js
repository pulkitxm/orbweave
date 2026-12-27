(function (root) {
  'use strict';

  const doc = root.document;
  const Model = root.OrbSettingsModel;
  const Format = root.OrbFormat;
  const Icons = root.OrbIcons;
  const Privacy = root.OrbPrivacy;
  const bridge = root.orbweave;

  const REVEAL_MS = 30000;
  const NAMED_SECTION = 30;
  const CHANGED = 'changed';
  const EXPORT_WARNING = 'Anyone who opens this file can read every password. Delete it when you are done.';

  const view = { sync: null, syncRow: null, settings: null, spaces: [], platform: null, update: null, updates: null, controls: new Map(), errors: new Map(), hints: new Map(), resets: new Map(), sections: new Map(), links: new Map(), at: Model.SECTIONS[0].id, picker: null, query: null, matches: null, said: null, unmatched: null, engines: null, boosts: null, shortcuts: null, shortcutList: null, shortcutRows: new Map(), changes: null, content: null, places: new Map(), seen: new Set(), zoom: null, history: null, passwords: null, addresses: null, cards: null };

  function fill(node, list) {
    node.replaceChildren(...list.filter((child) => child != null && child !== false));
  }

  function h(tag, props, children) {
    const node = doc.createElement(tag);
    for (const key of Object.keys(props || {})) {
      const value = props[key];
      if (value == null || value === false) continue;
      if (key === 'class') node.className = value;
      else if (key === 'text') node.textContent = value;
      else if (key === 'icon') node.appendChild(Icons.icon(doc, value));
      else if (key.startsWith('on') && typeof value === 'function') node.addEventListener(key.slice(2), value);
      else node.setAttribute(key, value === true ? '' : value);
    }
    for (const child of [].concat(children || [])) {
      if (child != null && child !== false) node.appendChild(typeof child === 'string' ? doc.createTextNode(child) : child);
    }
    return node;
  }

  function setText(node, text) {
    if (node.textContent !== text) node.textContent = text;
  }

  function say(text) {
    view.said.replaceChildren();
    Format.tell(view.said, text);
  }

  function setBusy(button, on) {
    if (on) button.setAttribute('aria-disabled', 'true');
    else button.removeAttribute('aria-disabled');
  }

  function isBusy(button) {
    return button.getAttribute('aria-disabled') === 'true';
  }

  function run(command, args, errorNode) {
    if (errorNode) Format.tell(errorNode, '');
    return bridge.invoke(command, args || {}).catch((error) => {
      if (errorNode) Format.tell(errorNode, (error && error.message) || 'That did not work');
      throw error;
    });
  }

  function submit(spec, raw) {
    const result = Model.coerce(spec, raw);
    const error = view.errors.get(spec.key);
    if (error) Format.tell(error, result.ok ? '' : result.error);
    setInvalid(spec.key, !result.ok);
    if (!result.ok) return;
    const current = Model.get(view.settings, spec.key);
    if (JSON.stringify(current) === JSON.stringify(result.value)) return;
    const message = Model.command(spec.key, result.value);
    run(message.command, message.args, error)
      .then(() => setInvalid(spec.key, false))
      .catch(() => setInvalid(spec.key, true));
  }

  function setInvalid(key, invalid) {
    const c = view.controls.get(key);
    if (!c || !c.input) return;
    if (invalid) c.input.setAttribute('aria-invalid', 'true');
    else c.input.removeAttribute('aria-invalid');
  }

  function isInvalid(c) {
    return !!c.input && c.input.getAttribute('aria-invalid') === 'true';
  }

  function forgive(key) {
    Format.tell(view.errors.get(key), '');
    setInvalid(key, false);
  }

  function typed(spec, input) {
    input.addEventListener('input', () => {
      if (isInvalid({ input }) && Model.coerce(spec, input.value).ok) forgive(spec.key);
    });
    input.addEventListener('change', () => submit(spec, input.value));
  }

  function chooser(key, name, errorNode, chosen, text) {
    const button = h('button', { class: 'btn', type: 'button' });
    caption(button, text || 'Choose', name);
    const ask = () => {
      if (isBusy(button)) return Promise.resolve();
      setBusy(button, true);
      return run('settings.choose', { key }, errorNode())
        .then((value) => value && value.path && chosen && chosen(value.path))
        .catch(() => {})
        .then(() => setBusy(button, false));
    };
    button.addEventListener('click', ask);
    return { button, ask };
  }

  function folderParts(spec) {
    const error = () => view.errors.get(spec.key);
    const shown = h('div', { class: 'field-hint mono', dir: 'auto' });
    const { button: choose, ask } = chooser(spec.key, spec.label, error);
    const reveal = h('button', { class: 'btn', type: 'button', onclick: () => run('settings.choose', { key: spec.key, reveal: true }, error()).catch(() => {}) });
    caption(reveal, 'Reveal', spec.label);
    const show = (path) => {
      shown.className = path ? 'field-hint mono' : 'field-hint';
      setText(shown, path || spec.placeholder || '');
      reveal.hidden = !path;
    };
    return { shown, choose, ask, reveal, show };
  }

  function control(spec, describedBy) {
    const aria = { 'aria-label': spec.label, 'aria-describedby': describedBy };
    switch (spec.type) {
      case 'toggle': {
        const input = h('input', Object.assign({ type: 'checkbox', role: 'switch' }, aria));
        input.addEventListener('change', () => submit(spec, input.checked));
        return { node: h('label', { class: 'switch' }, [input, h('span', { class: 'knob' })]), set: (v) => (input.checked = !!v), input };
      }
      case 'number': {
        const input = h('input', Object.assign({ type: 'number', min: String(spec.min), max: String(spec.max), step: '1' }, aria));
        typed(spec, input);
        const node = h('span', { class: 'number' }, [input, spec.unit ? h('span', { class: 'unit', text: spec.unit }) : null]);
        return { node, set: (v) => (input.value = v == null ? '' : String(v)), input };
      }
      case 'select': {
        const select = h('select', aria, spec.options.map((o) => h('option', { value: String(o.value), text: o.label })));
        select.addEventListener('change', () => submit(spec, select.value));
        const set = (v) => {
          if (v != null && !spec.options.concat(Array.from(select.childNodes)).some((o) => o.value === v || o.value === String(v))) select.appendChild(h('option', { value: String(v), text: String(v) }));
          select.value = String(v);
        };
        return { node: select, set, input: select };
      }
      case 'text': {
        const input = h('input', Object.assign({ type: 'text', placeholder: spec.placeholder, spellcheck: 'false' }, aria));
        typed(spec, input);
        return { node: input, set: (v) => (input.value = v == null ? '' : String(v)), input };
      }
      case 'folder': {
        const folder = folderParts(spec);
        return { node: h('span', { class: 'target' }, [folder.reveal, folder.choose]), set: folder.show, input: null, first: folder.choose, shown: folder.shown };
      }
      case 'engine': {
        const select = h('select', aria);
        select.addEventListener('change', () => submit(spec, select.value));
        const set = (v) => {
          const engines = (view.settings && view.settings.search_engines) || [];
          const key = JSON.stringify(engines.map((e) => [e.keyword, e.name]));
          if (select.dataset.key !== key) {
            select.dataset.key = key;
            fill(select, engines.map((e) => h('option', { value: e.keyword, text: e.name })));
          }
          select.value = v || '';
        };
        return { node: select, set, input: select };
      }
      case 'target': {
        const kind = h('select', aria, Model.TARGETS.map((t) => h('option', { value: t.value, text: t.label })));
        const detail = h('input', { type: 'text', spellcheck: 'false' });
        const folder = folderParts(spec);
        const wanted = () => Model.TARGET_DETAILS[kind.value];
        const typed = () => wanted() && !wanted().choose;
        const show = (path) => {
          const picks = !!wanted() && !!wanted().choose;
          detail.hidden = !typed();
          folder.choose.hidden = !picks;
          folder.show(picks ? path : '');
          if (!typed()) return;
          detail.setAttribute('placeholder', wanted().placeholder);
          detail.setAttribute('aria-label', wanted().label);
        };
        const send = () => submit(spec, Object.assign({ kind: kind.value }, wanted() ? { [wanted().name]: detail.value } : {}));
        kind.addEventListener('change', () => {
          show('');
          detail.value = '';
          if (typed()) detail.focus();
          else if (wanted()) folder.ask().then(() => set(Model.get(view.settings, spec.key)));
          else send();
        });
        detail.addEventListener('change', send);
        const set = (v) => {
          if (doc.activeElement === detail) return;
          const value = v || { kind: 'local' };
          kind.value = value.kind;
          show(value.path);
          detail.value = typed() ? value[wanted().name] || '' : '';
        };
        return { node: h('span', { class: 'target stacked' }, [kind, h('span', { class: 'target' }, [detail, folder.reveal, folder.choose])]), set, input: kind, shown: folder.shown };
      }
      case 'time': {
        const label = h('span', { class: 'value' });
        const now = h('button', { class: 'btn', type: 'button', text: 'Back up now', onclick: () => run('backup.run', {}, view.errors.get(spec.key)).then((value) => value && value.recoveryCode && view.showCode(value.recoveryCode)).catch(() => {}) });
        return { node: h('span', { class: 'target' }, [label, now]), set: (v) => (label.textContent = Model.relativeTime(v, Date.now())), input: null };
      }
      default:
        return { node: h('span'), set: () => {}, input: null };
    }
  }

  function fieldId(key) {
    return 'field-' + key.replace(/\./g, '-');
  }

  function fieldText(spec, shown) {
    const id = fieldId(spec.key);
    const error = h('span', { class: 'error', id: id + '-error', 'aria-live': 'polite' });
    const hint = h('div', { class: 'field-hint', id: id + '-hint', text: Model.hint(spec, view.platform) });
    view.errors.set(spec.key, error);
    view.hints.set(spec.key, { spec, hint });
    return h('div', { class: 'field-text' }, [h('div', { class: 'field-label', id: id + '-label', text: spec.label }), hint, shown, error]);
  }

  function resetButton(spec) {
    const button = h('button', { class: 'btn small reset', type: 'button', hidden: true });
    const arm = (confirm) => {
      button.dataset.confirm = String(confirm);
      caption(button, confirm ? 'Reset now' : 'Reset', spec.label);
    };
    button.addEventListener('blur', () => arm(false));
    button.addEventListener('click', () => {
      if (spec.type === 'list' && button.dataset.confirm !== 'true') {
        arm(true);
        return say('Press again to reset ' + spec.label);
      }
      arm(false);
      run('settings.reset', { key: spec.key }, view.errors.get(spec.key))
        .then(() => {
          setInvalid(spec.key, false);
          say(spec.label + ' is back to its default: ' + Model.defaultText(spec, view.settings));
        })
        .catch(() => {});
    });
    arm(false);
    view.resets.set(spec.key, { spec, button });
    return button;
  }

  function renderResets() {
    view.resets.forEach(({ spec, button }, key) => {
      const shown = Model.changed(spec, view.settings);
      const { input, first, row } = view.controls.get(key);
      flag(row, 'data-changed', shown);
      if (!shown && doc.activeElement === button) (input || first).focus();
      button.hidden = !shown;
      button.setAttribute('title', 'Default: ' + Model.defaultText(spec, view.settings));
    });
  }

  function fieldRow(spec) {
    if (spec.type === 'list') return listGroup(spec);
    const id = fieldId(spec.key);
    const c = control(spec, id + '-hint ' + id + '-error');
    c.box = h('div', { class: 'field-control' }, ['default' in spec && resetButton(spec), c.node]);
    view.controls.set(spec.key, c);
    c.row = h('div', { class: 'field field-' + spec.type, id, 'data-key': spec.key }, [fieldText(spec, c.shown), c.box]);
    return c.row;
  }

  function columnInput(column) {
    if (column.kind !== 'space' && column.kind !== 'select') return h('input', { type: 'text', placeholder: column.placeholder || column.label, 'aria-label': column.label, spellcheck: 'false', autocomplete: 'off' });
    return h('select', { 'aria-label': column.label }, (column.options || []).map((o) => h('option', { value: o.value, text: o.label })));
  }

  function spaceOptions(column) {
    const every = column.every ? [h('option', { value: Model.EVERY_SPACE, text: 'Every Space' })] : [];
    return [h('option', { value: '', text: 'Pick a Space' })].concat(every, view.spaces.map((space) => h('option', { value: space.id, text: space.name })));
  }

  function listGroup(spec) {
    const id = fieldId(spec.key);
    const typed = spec.choose ? [] : spec.columns;
    const inputs = Object.fromEntries(typed.map((column) => [column.name, columnInput(column)]));
    const names = Object.keys(inputs);
    const list = h('div', { class: 'list-items', tabindex: '-1', role: 'group', 'aria-label': spec.label });
    const text = fieldText(spec);
    const error = view.errors.get(spec.key);
    const current = () => Model.get(view.settings, spec.key);
    const save = (value) => {
      const message = Model.command(spec.key, value);
      return run(message.command, message.args, error);
    };
    const mark = (wrong) => names.forEach((name) => (name === wrong ? inputs[name].setAttribute('aria-invalid', 'true') : inputs[name].removeAttribute('aria-invalid')));
    const reset = () => typed.forEach((column) => (inputs[column.name].value = column.kind === 'select' ? column.options[0].value : ''));
    const onsubmit = (event) => {
      event.preventDefault();
      const added = Model.listAdd(spec, current(), Object.fromEntries(names.map((name) => [name, inputs[name].value])));
      Format.tell(error, added.ok ? '' : added.error);
      mark(added.field);
      if (!added.ok) return inputs[added.field].focus();
      save(added.value)
        .then(() => {
          reset();
          inputs[names[0]].focus();
        })
        .catch(() => {});
    };
    const itemRow = (item) => {
      const remove = h('button', { class: 'btn danger', type: 'button', onclick: () => save(Model.listRemove(spec, current(), item.id)).catch(() => {}) });
      caption(remove, 'Remove', item.title);
      const input = item.on == null ? null : h('input', { type: 'checkbox', role: 'switch', 'aria-label': 'Turn on ' + item.title });
      if (input) {
        input.checked = item.on;
        input.addEventListener('change', () => save(Model.listSwitch(spec, current(), item.id, input.checked)).catch(() => (input.checked = !input.checked)));
      }
      return h('div', { class: 'field' }, [
        h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: item.title }), item.detail && h('div', { class: 'field-hint mono', text: item.detail })]),
        h('div', { class: 'field-control' }, [input && h('label', { class: 'switch' }, [input, h('span', { class: 'knob' })]), remove]),
      ]);
    };
    const set = (value) => {
      const key = JSON.stringify([value, view.spaces.map((space) => [space.id, space.name])]);
      if (list.dataset.key === key) return;
      list.dataset.key = key;
      for (const column of spec.columns.filter((c) => c.kind === 'space')) {
        const picked = inputs[column.name].value;
        fill(inputs[column.name], spaceOptions(column));
        inputs[column.name].value = picked || '';
      }
      place(list, Model.listRows(spec, value, view.spaces).map(itemRow));
    };
    const choose = spec.choose && chooser(spec.key, spec.label, () => error, null, spec.add).button;
    const form = choose ? h('div', { class: 'list-form' }, [choose]) : h('form', { class: 'list-form', 'aria-label': spec.add + ', ' + spec.label, onsubmit }, names.map((name) => inputs[name]).concat([h('button', { class: 'btn', type: 'submit', text: spec.add, 'aria-label': spec.add + ', ' + spec.label })]));
    const box = h('div', {}, [list, form]);
    reset();
    const row = h('div', { class: 'field-group', id, 'data-key': spec.key, role: 'group', 'aria-labelledby': id + '-label', 'aria-describedby': id + '-hint' }, [h('div', { class: 'field' }, [text, h('div', { class: 'field-control' }, [resetButton(spec)])]), box]);
    view.controls.set(spec.key, { set, input: null, box, row, first: choose || inputs[names[0]] });
    return row;
  }

  function panel(spec, titled) {
    const id = fieldId(spec.key);
    const hint = h('p', { class: 'section-hint', text: spec.hint });
    return h('div', { class: 'panel', id, 'data-key': spec.key, tabindex: '-1', role: 'group', 'aria-label': spec.label }, [titled && h('h3', { text: spec.label }), hint].concat(PANELS[spec.key]()));
  }

  function section(id, title, children) {
    return h('section', { class: 'section', id: 'section-' + id, 'aria-labelledby': 'heading-' + id }, [h('h2', { id: 'heading-' + id, tabindex: '-1', text: title })].concat(children));
  }

  function clearDataRow() {
    const error = message('error');
    const button = h('button', { class: 'btn danger', type: 'button', text: 'Clear browsing data\u2026', onclick: () => run('data.clear.show', {}, error).catch(() => {}) });
    return h('div', { class: 'field', 'data-words': 'clear history delete browsing history erase cookies cache sign out' }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Browsing data' }), h('div', { class: 'field-hint', text: 'Choose what to clear, how far back and in which Space.' }), error]),
      h('div', { class: 'field-control' }, [button]),
    ]);
  }

  function defaultRow() {
    const error = message('error');
    const label = h('div', { class: 'field-label', text: 'Default browser' });
    const hint = h('div', { class: 'field-hint', tabindex: '-1', 'aria-live': 'polite', text: 'Open links from other apps in orbweave.' });
    const button = h('button', { class: 'btn', type: 'button', text: 'Make default', onclick: () => run('default.browser.set', {}, error).then(refresh, () => {}) });
    const row = h('div', { class: 'field', hidden: true, 'data-words': 'set as default browser make default main browser' }, [h('div', { class: 'field-text' }, [label, hint, error]), h('div', { class: 'field-control' }, [button])]);
    const refresh = (answer) =>
      run('default.browser.status', {}).then((status) => {
        const note = Model.defaultNote(status, answer);
        setText(hint, note.hint);
        if (note.done && doc.activeElement === button) hint.focus();
        button.hidden = note.done;
        row.hidden = false;
      }, () => (row.hidden = true));
    root.addEventListener('focus', () => refresh());
    refresh();
    return row;
  }

  function browserRow() {
    const error = message('error');
    const button = h('button', { class: 'btn', type: 'button', text: 'Choose browser', onclick: () => run('import.show', {}, error).catch(() => {}) });
    const text = [h('div', { class: 'field-label', text: 'Import from another browser' }), h('div', { class: 'field-hint', text: 'Bring over bookmarks, and Spaces from Arc. You see what comes over before anything changes.' }), error];
    return h('div', { class: 'field', 'data-words': 'import bookmarks favorites chrome arc brave edge firefox safari switch move bookmarks bar' }, [h('div', { class: 'field-text' }, text), h('div', { class: 'field-control' }, [button])]);
  }

  function codeRow() {
    const error = message('error');
    const code = h('output', { class: 'mono recovery-code', 'aria-label': 'Your recovery code' });
    const button = h('button', { class: 'btn', type: 'button' });
    view.showCode = (value) => {
      setText(code, value);
      setText(button, value ? 'Hide code' : 'Show code');
    };
    button.addEventListener('click', () => {
      if (code.textContent) return view.showCode('');
      run('backup.code', {}, error)
        .then((value) => view.showCode(value.recoveryCode))
        .catch(() => {});
    });
    view.showCode('');
    return h('div', { class: 'field' }, [
      h('div', { class: 'field-text' }, [
        h('div', { class: 'field-label', text: 'Recovery code' }),
        h('div', { class: 'field-hint', text: 'Opens your backups on another machine. Keep it in a password manager: without it they cannot be read if this machine is lost.' }),
        code,
        error,
      ]),
      h('div', { class: 'field-control' }, [button]),
    ]);
  }

  function syncRow() {
    const state = h('div', { class: 'field-hint', 'aria-live': 'polite' });
    const devices = h('div', { class: 'field-hint' });
    const boosts = h('div', { class: 'field-hint' });
    const error = message('error');
    const note = message('note');
    const code = h('input', { type: 'text', class: 'mono', placeholder: 'Recovery code', 'aria-label': 'Recovery code of another machine', spellcheck: 'false', autocomplete: 'off', hidden: true });
    const now = h('button', { class: 'btn', type: 'button', text: 'Sync now' });
    now.addEventListener('click', () => {
      if (isBusy(now)) return;
      const password = code.hidden ? '' : code.value.trim();
      Format.tell(note, '');
      run('backup.sync', password ? { password } : {}, error)
        .then((value) => {
          code.value = '';
          Format.tell(note, Model.syncNote(value));
        })
        .catch(() => {});
    });
    const node = h('div', { class: 'field', hidden: true }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Settings sync' }), state, devices, boosts, note, error]),
      h('div', { class: 'field-control' }, [h('span', { class: 'target' }, [code, now])]),
    ]);
    view.syncRow = { node, state, devices, boosts, error, code, now };
    return node;
  }

  function renderSync() {
    const row = view.syncRow;
    const shown = Model.syncState(view.sync, Date.now());
    row.node.hidden = !shown;
    if (!shown) return;
    Format.tell(row.state, shown.state);
    Format.tell(row.error, shown.error);
    setText(row.boosts, shown.boosts);
    row.code.hidden = !shown.needsCode;
    setBusy(row.now, shown.running);
    fill(row.devices, shown.devices.map((text) => h('div', { text })));
  }

  function engineForm() {
    return entryForm({
      title: 'Add engine',
      fields: [
        { key: 'name', label: 'Engine name' },
        { key: 'keyword', label: 'Keyword' },
        { key: 'url', label: 'Search address, with %s for the words you search', example: 'https:' + '//example.com/search?q=%s', wide: true },
      ],
      values: () => ({}),
      check: (value) => ({ ok: true, args: { keyword: value('keyword').trim(), name: value('name').trim(), url: value('url').trim() } }),
      save: (entry, error) => run('engine.add', entry.args, error).then(() => 'Engine added'),
    }).node;
  }

  function renderEngines() {
    const engines = (view.settings && view.settings.search_engines) || [];
    const current = view.settings && view.settings.general && view.settings.general.default_search;
    const key = JSON.stringify([engines, current]);
    if (view.engines.dataset.key === key) return;
    view.engines.dataset.key = key;
    if (!engines.length) {
      place(view.engines, [h('div', { class: 'empty' }, [h('b', { text: 'No search engines yet' }), h('span', { text: 'Without one, the command bar opens addresses only.' })])]);
      return;
    }
    place(view.engines, engines.map((e) =>
        h('div', { class: 'field engine' }, [
          h('div', { class: 'field-text' }, [
            h('div', { class: 'field-label' }, [h('kbd', { text: e.keyword }), ' ', e.name, e.space ? h('span', { class: 'field-hint', text: ' in one Space' }) : null]),
            h('div', { class: 'field-hint mono', text: e.url }),
          ]),
          h('div', { class: 'field-control' }, [
            e.keyword === current ? h('span', { class: 'badge', text: 'Default' }) : h('button', { class: 'btn danger', type: 'button', text: 'Remove', 'aria-label': 'Remove ' + e.name, onclick: () => run('engine.remove', { keyword: e.keyword }).catch(() => {}) }),
          ]),
        ]),
      ),
    );
  }

  function renderBoosts() {
    const boosts = (view.settings && view.settings.boosts) || [];
    const key = JSON.stringify(boosts.map((b) => [b.id, b.name, b.domain, b.enabled]));
    if (view.boosts.dataset.key === key) return;
    view.boosts.dataset.key = key;
    if (!boosts.length) {
      place(view.boosts, [h('div', { class: 'empty' }, [h('b', { text: 'No Boosts yet' }), h('span', { text: 'Add one for a site you open often.' })])]);
      return;
    }
    place(view.boosts, boosts.map((b) => {
        const input = h('input', { type: 'checkbox', role: 'switch', 'aria-label': 'Turn on ' + b.name });
        input.checked = !!b.enabled;
        input.addEventListener('change', () => run(input.checked ? 'boost.on' : 'boost.off', { boost: b.id }).catch(() => (input.checked = !input.checked)));
        const error = message('error');
        const remove = h('button', { class: 'btn danger', type: 'button' });
        const arm = (confirm) => {
          remove.dataset.confirm = String(confirm);
          caption(remove, confirm ? 'Remove Boost now' : 'Remove', b.name);
        };
        remove.addEventListener('click', () => {
          if (remove.dataset.confirm !== 'true') {
            arm(true);
            return say('Press again to remove ' + b.name);
          }
          arm(false);
          run('settings.set', { key: 'boosts', value: view.settings.boosts.filter((other) => other.id !== b.id) }, error).catch(() => {});
        });
        remove.addEventListener('blur', () => arm(false));
        arm(false);
        return h('div', { class: 'field' }, [
          h('div', { class: 'field-text' }, [h('div', { class: 'field-label', dir: 'auto', text: b.name }), h('div', { class: 'field-hint', text: b.domain }), error]),
          h('div', { class: 'field-control' }, [h('label', { class: 'switch' }, [input, h('span', { class: 'knob' })]), remove]),
        ]);
      }),
    );
  }

  function boostForm() {
    return entryForm({
      title: 'Add Boost',
      fields: [
        { key: 'name', label: 'Boost name' },
        { key: 'domain', label: 'Site', example: 'example.com' },
        { key: 'css', label: 'CSS', lines: true, code: true },
        { key: 'js', label: 'JavaScript', lines: true, code: true },
      ],
      values: () => ({}),
      check: (value) => Model.newBoost(value('name'), value('domain'), value('css'), value('js')),
      save: (entry, error) => run('boost.add', entry.args, error).then(() => 'Boost added'),
    }).node;
  }

  function loadShortcuts() {
    view.shortcuts.dataset.state = view.shortcutList ? 'content' : 'loading';
    return bridge
      .invoke('shortcuts.list', {})
      .then((value) => {
        view.shortcutList = (value && value.shortcuts) || [];
        renderShortcuts();
      })
      .catch(() => {
        view.shortcuts.dataset.state = 'error';
        view.shortcuts.replaceChildren(h('div', { class: 'empty' }, [h('b', { text: 'Shortcuts did not load' }), h('button', { class: 'btn', type: 'button', text: 'Retry', onclick: loadShortcuts })]));
      });
  }

  function renderShortcuts() {
    const list = view.shortcutList || [];
    view.shortcuts.dataset.state = list.length ? 'content' : 'empty';
    const before = view.shortcutRows;
    view.shortcutRows = new Map();
    const rowOf = (s) => {
      const error = h('span', { class: 'error', 'aria-live': 'polite' });
      const input = h('input', { type: 'text', class: 'keys mono', value: s.shortcut || '', placeholder: 'Not set', 'aria-label': 'Keys for ' + s.title, spellcheck: 'false' });
      input.addEventListener('change', () => {
        const keys = input.value.trim();
        const done = keys ? run('shortcuts.set', { key: s.key, shortcut: keys }, error) : run('shortcuts.unset', { key: s.key }, error);
        done.then(loadShortcuts).catch(() => {});
      });
      const changed = (s.shortcut || '') !== (s.default || '');
      const reset = h('button', { class: 'btn small reset', type: 'button', text: 'Reset', title: 'Default: ' + (s.default || 'Not set'), hidden: !changed, 'aria-label': 'Reset ' + s.title, onclick: () => run('shortcuts.reset', { key: s.key }, error).then(loadShortcuts).catch(() => {}) });
      return h('div', { class: 'field', 'data-changed': changed, 'data-words': Model.SHORTCUT_WORDS[s.key] }, [
        h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: s.title }), h('div', { class: 'field-hint mono', text: s.key }), error]),
        h('div', { class: 'field-control' }, [reset, input]),
      ]);
    };
    const rows = list.map((s) => {
      const look = JSON.stringify(s);
      const kept = before.get(s.key);
      const row = kept && kept.look === look ? kept : { look, node: rowOf(s) };
      view.shortcutRows.set(s.key, row);
      return row.node;
    });
    rows.push(h('div', { class: 'field' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Every shortcut' }), h('div', { class: 'field-hint', text: 'Puts back the keys orbweave ships with.' })]), h('div', { class: 'field-control' }, [h('button', { class: 'btn danger', type: 'button', text: 'Reset shortcuts', onclick: () => run('shortcuts.reset', { all: true }).then(loadShortcuts).catch(() => {}) })])]));
    place(view.shortcuts, rows);
    renderZoom();
    sift();
  }

  function stops(node) {
    const inner = Array.from(node.childNodes).flatMap(stops);
    return /^(button|input|select)$/i.test(node.tagName || '') ? [node].concat(inner) : inner;
  }

  function place(list, nodes) {
    if (nodes.length === list.childNodes.length && nodes.every((node, at) => node === list.childNodes[at])) return;
    const active = doc.activeElement;
    const held = list.contains(active);
    const name = held && active !== list ? active.getAttribute('aria-label') : null;
    fill(list, nodes);
    if (held) (list.contains(active) ? active : (name && stops(list).find((node) => node.getAttribute('aria-label') === name)) || list).focus();
  }

  function caption(button, text, subject) {
    const label = text + ' ' + subject;
    if (button.getAttribute('aria-label') === label) return;
    button.textContent = text;
    button.setAttribute('aria-label', label);
  }

  function message(kind) {
    return h('span', { class: kind, 'aria-live': 'polite' });
  }

  function savedRow(spec) {
    const title = h('div', { class: 'field-label' });
    const detail = h('div', { class: 'field-hint' });
    const secret = h('code', { class: 'secret mono', hidden: true });
    const note = message('note');
    const error = message('error');
    const show = h('button', { class: 'btn', type: 'button' });
    const copy = h('button', { class: 'btn', type: 'button' });
    const edit = h('button', { class: 'btn', type: 'button' });
    const remove = h('button', { class: 'btn danger', type: 'button' });
    let subject = '';
    let request = 0;
    let timer = 0;

    const paint = () => {
      caption(show, secret.hidden ? 'Show' : 'Hide', subject);
      caption(copy, 'Copy ' + spec.secret, subject);
      caption(edit, 'Edit', subject);
      caption(remove, remove.dataset.confirm === 'true' ? 'Remove ' + spec.noun + ' now' : 'Remove', subject);
    };
    const hide = () => {
      request += 1;
      root.clearTimeout(timer);
      secret.textContent = '';
      secret.hidden = true;
      paint();
    };
    const arm = (confirm) => {
      remove.dataset.confirm = String(confirm);
      paint();
    };

    show.addEventListener('click', () => {
      const shown = !secret.hidden;
      Format.tell(note, '');
      hide();
      if (shown) return;
      const current = request;
      spec
        .reveal(error)
        .then((text) => {
          if (current !== request) return;
          secret.textContent = text;
          secret.hidden = false;
          timer = root.setTimeout(hide, REVEAL_MS);
          paint();
        })
        .catch(() => {});
    });
    copy.addEventListener('click', () => {
      Format.tell(note, '');
      spec
        .reveal(error)
        .then((text) => run('clipboard.copy', { text }, error))
        .then(() => Format.tell(note, spec.copied))
        .catch(() => {});
    });
    edit.addEventListener('click', () => {
      hide();
      spec.edit();
    });
    remove.addEventListener('click', () => {
      if (remove.dataset.confirm !== 'true') {
        arm(true);
        return say('Press again to remove ' + spec.noun + ' ' + subject);
      }
      arm(false);
      spec.remove(error).catch(() => {});
    });
    remove.addEventListener('blur', () => arm(false));

    const node = h('div', { class: 'field saved-' + spec.noun }, [h('div', { class: 'field-text' }, [title, detail, secret, note, error]), h('div', { class: 'field-control' }, [spec.secret && show, spec.secret && copy, spec.edit && edit, remove])]);
    const update = (entry) => {
      const text = spec.describe(entry);
      subject = text.subject;
      title.textContent = text.title;
      detail.textContent = text.detail;
      paint();
    };
    return { node, update, hide };
  }

  function loginRow(id, { passkey }) {
    return savedRow({
      noun: 'login',
      secret: passkey ? null : 'password',
      copied: 'Password copied',
      reveal: (error) => run('vault.reveal', { id }, error).then((value) => value.password),
      remove: (error) => run('vault.remove', { id }, error),
      describe: (login) => {
        const name = login.username || 'No user name';
        return { subject: 'for ' + name + ' on ' + login.site, title: login.site, detail: (passkey ? 'Agent passkey for ' : '') + name + ', ' + Model.lastUsed(login.used, Date.now()) };
      },
    });
  }

  function cardRow(id) {
    return savedRow({
      noun: 'card',
      secret: 'number',
      copied: 'Number copied',
      reveal: (error) => run('card.reveal', { id }, error).then((value) => value.number),
      remove: (error) => run('card.remove', { id }, error),
      edit: () => view.cards.form.edit(id),
      describe: (card) => {
        const detail = [card.name, 'expires ' + card.expiry, Model.lastUsed(card.used, Date.now())].filter(Boolean).join(', ');
        return { subject: 'for ' + card.title.toLowerCase() + ', ' + card.expiry, title: card.title, detail };
      },
    });
  }

  function addressRow(name) {
    return savedRow({
      noun: 'address',
      remove: (error) => run('profile.remove', { name }, error),
      edit: () => view.addresses.form.edit(name),
      describe: (address) => ({ subject: 'for ' + address.name, title: address.name, detail: address.detail }),
    });
  }

  function entryInput(field) {
    const props = { 'aria-label': field.label, class: field.code ? 'mono' : null, placeholder: field.example, spellcheck: 'false', autocapitalize: 'off', autocomplete: 'off' };
    if (field.lines) return h('textarea', Object.assign({ rows: field.code ? '6' : '3' }, props));
    return h('input', Object.assign({ type: field.type || 'text', inputmode: field.inputmode }, props));
  }

  function entryForm(spec) {
    const error = message('error');
    const note = message('note');
    const opener = h('button', { class: 'btn', type: 'button', icon: 'plus' }, [spec.title]);
    const heading = h('div', { class: 'entry-title' });
    const save = h('button', { class: 'btn primary', type: 'submit' });
    const cancel = h('button', { class: 'btn', type: 'button', text: 'Cancel' });
    const inputs = Object.fromEntries(spec.fields.map((field) => [field.key, entryInput(field)]));
    const all = Object.keys(inputs);
    let editing = null;
    let saving = false;
    const mark = (wrong) => all.forEach((key) => (key === wrong ? inputs[key].setAttribute('aria-invalid', 'true') : inputs[key].removeAttribute('aria-invalid')));
    const load = (id, values) => {
      editing = id;
      all.forEach((key) => (inputs[key].value = values[key] || ''));
      heading.textContent = id == null ? spec.title : 'Edit ' + spec.noun;
      save.textContent = id == null ? spec.title : 'Save changes';
      Format.tell(error, '');
      Format.tell(note, '');
      mark(null);
    };
    const show = (on) => {
      form.hidden = !on;
      opener.hidden = on;
      (on ? inputs[all[0]] : opener).focus();
    };
    const onsubmit = (event) => {
      event.preventDefault();
      if (saving) return;
      Format.tell(note, '');
      const entry = spec.check((key) => inputs[key].value, editing);
      Format.tell(error, entry.ok ? '' : entry.error);
      mark(entry.field);
      if (!entry.ok) return inputs[entry.field].focus();
      saving = true;
      spec
        .save(entry, error)
        .then((done) => {
          load(null, {});
          show(false);
          Format.tell(note, done);
        })
        .catch(() => {})
        .then(() => (saving = false));
    };
    const close = () => {
      load(null, {});
      show(false);
    };
    const edit = (id) => {
      load(id, spec.values(id));
      show(true);
    };
    opener.addEventListener('click', () => {
      load(null, {});
      show(true);
    });
    cancel.addEventListener('click', close);
    const fields = spec.fields.map((field) => h('label', { class: 'entry' + (field.wide || field.lines ? ' wide' : '') }, [h('span', { text: field.label }), inputs[field.key]]));
    const form = h('form', { class: 'card entry-form', 'aria-label': spec.title, hidden: true, onsubmit }, [heading].concat(fields, [error, h('div', { class: 'entry-actions' }, [cancel, save])]));
    form.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape' || event.isComposing || event.defaultPrevented) return;
      event.preventDefault();
      close();
    });
    load(null, {});
    const keep = (ids) => {
      if (editing != null && !saving && !ids.includes(editing)) close();
    };
    return { node: h('div', { class: 'entry-place' }, [opener, note, form]), edit, keep };
  }

  function addressForm() {
    return entryForm({
      title: 'Add address',
      noun: 'address',
      fields: [{ key: 'title', label: 'Name of this address' }].concat(Model.ADDRESS_FIELDS),
      values: (name) => Object.assign({ title: name }, Model.savedAddresses(view.settings).find((address) => address.name === name).values),
      check: (value, editing) => Model.newAddress(view.settings, value('title'), Object.fromEntries(Model.ADDRESS_FIELDS.map((field) => [field.key, value(field.key)])), editing),
      save: (entry, error) =>
        run('profile.set', entry.args, error)
          .then(() => entry.replaces != null && run('profile.remove', { name: entry.replaces }, error))
          .then(() => 'Address saved'),
    });
  }

  function cardForm() {
    return entryForm({
      title: 'Add card',
      noun: 'card',
      fields: [
        { key: 'number', label: 'Card number', inputmode: 'numeric', wide: true },
        { key: 'name', label: 'Name on card' },
        { key: 'expiry', label: 'Expiry date', example: 'MM/YYYY' },
      ],
      values: (id) => Model.savedCards(view.settings).find((card) => card.id === id),
      check: (value, editing) => Model.newCard(value('number'), value('name'), value('expiry'), editing),
      save: (entry, error) => run('card.save', entry.args, error).then((value) => Model.cardNote(value.status)),
    });
  }

  function addressParts() {
    view.addresses = Object.assign(listOf('Saved addresses', ['No saved addresses yet', 'Add one to fill forms with a click.']), { form: addressForm() });
    return [view.addresses.node, view.addresses.form.node];
  }

  function cardParts() {
    view.cards = Object.assign(listOf('Saved cards', ['No saved cards yet', 'The security code is never saved.']), { form: cardForm() });
    return [view.cards.node, view.cards.form.node];
  }

  function renderAutofill() {
    const addresses = Model.savedAddresses(view.settings).map((address) => Object.assign({ id: address.name }, address));
    placeRows(view.addresses, addresses, addressRow);
    view.addresses.form.keep(addresses.map((address) => address.id));
    const cards = Model.savedCards(view.settings);
    placeRows(view.cards, cards, cardRow);
    view.cards.form.keep(cards.map((card) => card.id));
  }

  function loginForm() {
    return entryForm({
      title: 'Add login',
      fields: [
        { key: 'site', label: 'Site', example: 'example.com', wide: true },
        { key: 'username', label: 'User name' },
        { key: 'password', label: 'Password', type: 'password' },
      ],
      values: () => ({}),
      check: (value) => Model.newLogin(value('site'), value('username'), value('password')),
      save: (entry, error) => run('vault.save', entry.args, error).then((value) => Model.savedNote(value.status)),
    }).node;
  }

  function fileRow(key, label, hint, words, action, start, changed) {
    const note = message('note');
    const error = message('error');
    const shown = h('div', { class: 'field-hint', dir: 'auto', text: 'No file chosen' });
    let file = '';
    const button = h('button', { class: 'btn', type: 'button', text: action });
    const say = (text) => Format.tell(note, text);
    const { button: choose } = chooser(key, 'a file: ' + label, () => error, (path) => {
      file = path;
      shown.className = 'field-hint mono';
      setText(shown, path);
      say('');
      if (changed) changed();
    });
    button.addEventListener('click', () => {
      if (isBusy(button)) return;
      say('');
      Format.tell(error, file ? '' : 'Choose a CSV file first');
      if (file) start({ file, button, error, say });
      else choose.focus();
    });
    const node = h('div', { class: 'field file', 'data-words': words }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), h('div', { class: 'field-hint', text: hint }), shown, note, error]), h('div', { class: 'field-control' }, [choose, button])]);
    return { node, button };
  }

  function importRow() {
    const hint = 'Adds every login in a CSV file from another browser or password manager.';
    return fileRow('passwords.import', 'Import passwords', hint, 'import passwords from chrome brave arc safari 1password bitwarden csv', 'Import', ({ file, button, error, say }) => {
      setBusy(button, true);
      run('vault.import', { path: file }, error)
        .then((counts) => say(Model.importNote(counts)))
        .catch(() => {})
        .then(() => setBusy(button, false));
    }).node;
  }

  function exportRow() {
    const row = fileRow('passwords.export', 'Export passwords', 'Writes every saved password to a CSV file that is not encrypted.', 'download passwords csv', 'Export', ({ file, button, error, say }) => {
      if (button.dataset.confirm !== 'true') {
        button.dataset.confirm = 'true';
        button.textContent = 'Export without encryption';
        return say(EXPORT_WARNING);
      }
      disarm();
      setBusy(button, true);
      run('vault.export', { path: file }, error)
        .then((result) => say(Model.exportNote(result)))
        .catch(() => {})
        .then(() => setBusy(button, false));
    }, () => disarm());
    const disarm = () => {
      row.button.dataset.confirm = 'false';
      row.button.textContent = 'Export';
    };
    return row.node;
  }

  function passwordParts() {
    const search = h('input', { type: 'search', class: 'login-search', placeholder: 'Search logins', 'aria-label': 'Search logins', spellcheck: 'false', hidden: true });
    search.addEventListener('input', renderPasswords);
    view.passwords = Object.assign(listOf('Saved passwords', []), { search });
    return [search, view.passwords.node, loginForm(), h('h3', { text: 'Import and export' }), h('div', { class: 'card' }, [importRow(), exportRow()])];
  }

  function engineParts() {
    view.engines = listOf('Search engines').node;
    return [view.engines, engineForm()];
  }

  function shortcutParts() {
    view.shortcuts = listOf('Shortcuts').node;
    return [view.shortcuts];
  }

  function boostParts() {
    view.boosts = listOf('Boosts').node;
    return [view.boosts, boostForm()];
  }

  const PANELS = {
    search_engines: engineParts,
    'page.vault': passwordParts,
    'page.profiles': addressParts,
    'page.cards': cardParts,
    'general.shortcuts': shortcutParts,
    boosts: boostParts,
  };

  function hideSecrets() {
    for (const list of [view.passwords, view.cards]) list.rows.forEach((row) => row.hide());
  }

  function placeRows(list, entries, rowFor) {
    const shown = new Set(entries.map((entry) => entry.id));
    list.rows.forEach((row, id) => {
      if (shown.has(id)) return;
      row.hide();
      list.rows.delete(id);
    });
    const nodes = entries.map((entry) => {
      if (!list.rows.has(entry.id)) list.rows.set(entry.id, rowFor(entry.id, entry));
      const row = list.rows.get(entry.id);
      row.update(entry);
      return row.node;
    });
    if (!nodes.length) {
      const [title, text] = list.none;
      fill(list.empty, [h('b', { text: title }), h('span', { text })]);
      nodes.push(list.empty);
    }
    place(list.node, nodes);
  }

  function listOf(label, none) {
    return { node: h('div', { class: 'card', tabindex: '-1', role: 'group', 'aria-label': label }), rows: new Map(), empty: h('div', { class: 'empty' }), none };
  }

  function renderPasswords() {
    const p = view.passwords;
    const saved = Model.savedLogins(view.settings, p.search.value);
    p.search.hidden = !saved.searchable;
    if (!saved.searchable) p.search.value = '';
    p.none = saved.total ? ['No passwords match', 'Search by site or user name.'] : ['No saved passwords yet', 'Passwords you save are kept in the system keychain.'];
    placeRows(p, saved.logins, loginRow);
  }

  function updatesSection(title) {
    const version = h('span', { class: 'value' });
    const channel = h('select', { 'aria-label': 'Update channel' }, Model.CHANNELS.map((o) => h('option', { value: o.value, text: o.label })));
    channel.addEventListener('change', () => run('update.settings.set', { channel: channel.value }, result).catch(() => {}));
    const warning = h('div', { class: 'field-hint', text: 'Nightly builds are untested and may break.' });
    const automatic = h('input', { type: 'checkbox', role: 'switch', 'aria-label': 'Automatic updates' });
    automatic.addEventListener('change', () => run('update.settings.set', { automatic: automatic.checked }, result).catch(() => {}));
    const checked = h('span', { class: 'value' });
    const result = h('span', { class: 'error', 'aria-live': 'polite' });
    const note = h('div', { class: 'field-hint', 'aria-live': 'polite' });
    const check = h('button', { class: 'btn', type: 'button', text: 'Check now', onclick: () => isBusy(check) || run('update.check', {}, result).catch(() => {}) });
    const relaunch = h('button', { class: 'btn', type: 'button', text: 'Relaunch to update', onclick: () => run('update.apply', {}, result).catch(() => {}) });
    const row = (label, hint, control, words) =>
      h('div', { class: 'field', 'data-words': words }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), hint]), h('div', { class: 'field-control' }, control)]);
    view.updates = { version, channel, warning, automatic, checked, result, note, check, relaunch };
    return section('updates', title, [
      h('div', { class: 'group', role: 'group', 'aria-label': title }, [
        h('div', { class: 'card' }, [
          row('Version', null, [version], 'about orbweave build number'),
          row('Last checked', h('div', {}, [note, result]), [h('span', { class: 'target' }, [checked, relaunch, check])], 'check for updates update now upgrade latest version'),
          row('Automatic updates', h('div', { class: 'field-hint', text: 'Downloads new versions in the background and installs them when you quit.' }), [h('label', { class: 'switch' }, [automatic, h('span', { class: 'knob' })])], 'auto update'),
          row('Channel', warning, [channel], 'beta nightly stable release'),
        ]),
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
    setText(u.checked, status.state === 'checking' ? 'Checking...' : Model.relativeTime(at, Date.now()));
    u.checked.title = status.last_checked_at || '';
    setBusy(u.check, status.state === 'checking' || status.state === 'downloading');
    u.relaunch.hidden = status.state !== 'ready';
    const notes = Model.updateNotes(status);
    Format.tell(u.note, notes.note);
    if (notes.error) Format.tell(u.result, notes.error);
  }

  function hasClass(node, name) {
    return typeof node.className === 'string' && node.className.split(' ').includes(name);
  }

  function units(node) {
    if (hasClass(node, 'field') || hasClass(node, 'field-group')) return [node];
    return Array.from(node.childNodes).flatMap(units);
  }

  function blocks(node) {
    return Array.from(node.childNodes).filter((child) => hasClass(child, 'group') || hasClass(child, 'panel'));
  }

  function labelOf(node) {
    if (hasClass(node, 'field-label')) return node.textContent;
    for (const child of node.childNodes) {
      const found = labelOf(child);
      if (found) return found;
    }
    return '';
  }

  function spaced(node) {
    return node.childNodes.length ? Array.from(node.childNodes, spaced).join(' ') : node.textContent;
  }

  function rating(node, title, near, text) {
    const key = node.getAttribute('data-key') || '';
    const words = [(Model.field(key) || {}).words, node.getAttribute('data-words')].filter(Boolean).join(' ');
    return Model.rate({ title, words, near, rest: text + ' ' + key }, view.query.value);
  }

  function flag(node, name, on) {
    if (on === (node.getAttribute(name) !== null)) return;
    if (on) node.setAttribute(name, '');
    else node.removeAttribute(name);
  }

  function miss(node, missed) {
    flag(node, 'data-miss', missed);
  }

  function ratings() {
    const found = [];
    view.sections.forEach((node, id) => {
      const place = view.links.get(id).textContent;
      const named = Model.rate({ title: place }, view.query.value);
      const whole = named.hits === Model.searchTerms(view.query.value).length;
      for (const block of blocks(node)) {
        const title = block.getAttribute('aria-label');
        const inside = units(block);
        const spec = Model.field(block.getAttribute('data-key') || '');
        const listed = spec && inside.length ? rating(block, title, place, spec.hint) : null;
        for (const unit of inside.length ? inside : [block]) {
          if (unit.hidden) continue;
          let rated = whole ? { hits: named.hits, score: NAMED_SECTION } : rating(unit, labelOf(unit) || title, place + ' ' + title, spaced(unit));
          if (listed && listed.hits >= rated.hits) rated = { hits: listed.hits, score: Math.max(listed.score, rated.score) };
          found.push({ unit, section: node, block, hits: rated.hits, score: rated.score });
        }
      }
    });
    return found;
  }

  function differs(unit) {
    return unit.getAttribute('data-changed') !== null;
  }

  function matching() {
    const all = ratings();
    if (view.query.value.trim().toLowerCase() === CHANGED) {
      const name = (unit) => unit.getAttribute('data-key') || labelOf(unit);
      all.filter(({ unit }) => differs(unit)).forEach(({ unit }) => view.seen.add(name(unit)));
      return { hits: all.filter(({ unit }) => view.seen.has(name(unit))).map((hit) => Object.assign(hit, { score: 0 })), close: false };
    }
    const least = Model.leastHits(view.query.value, all);
    const hits = all.filter((rated) => rated.hits >= least);
    return { hits: hits.concat(needed(hits, all)), close: least < Model.searchTerms(view.query.value).length };
  }

  function needed(hits, all) {
    const shown = new Set(hits.map(({ unit }) => unit));
    return hits.flatMap((hit) => {
      const { needs } = Model.field(hit.unit.getAttribute('data-key') || '') || {};
      const other = needs && Model.get(view.settings, needs) === false && all.find(({ unit }) => unit.getAttribute('data-key') === needs);
      if (!other || shown.has(other.unit)) return [];
      shown.add(other.unit);
      return [Object.assign({}, other, { score: hit.score })];
    });
  }

  function arrange(scores) {
    view.places.forEach((nodes, parent) => {
      const score = (node) => scores.get(node) || 0;
      const wanted = nodes.map((node, at) => ({ node, at })).sort((a, b) => score(b.node) - score(a.node) || a.at - b.at).map(({ node }) => node);
      const now = Array.from(parent.childNodes).filter((node) => nodes.includes(node));
      if (now.some((node, at) => node !== wanted[at])) wanted.forEach((node) => parent.appendChild(node));
    });
  }

  function rememberPlaces() {
    view.places.set(view.content, Array.from(view.sections.values()));
    view.sections.forEach((node) => {
      view.places.set(node, blocks(node));
      for (const block of blocks(node).filter((child) => hasClass(child, 'group'))) {
        const card = Array.from(block.childNodes).pop();
        view.places.set(card, Array.from(card.childNodes));
      }
    });
  }

  function siftPanel(panel, shown) {
    const rows = units(panel);
    const whole = !rows.length || rows.every((row) => shown.has(row) || row.hidden);
    for (const child of panel.childNodes) {
      const inside = units(child);
      if (child.tagName.toLowerCase() !== 'h3' || child !== panel.childNodes[0]) miss(child, inside.length ? !inside.some((row) => shown.has(row)) : !whole);
    }
  }

  function sift(sorted) {
    const searching = !!view.query.value.trim();
    const { hits, close } = searching ? matching() : { hits: [], close: false };
    const scores = new Map();
    for (const { unit, block, section: node, score } of hits) for (const at of [unit, block, node]) scores.set(at, Math.max(score, scores.get(at) || 0));
    flag(view.main, 'data-searching', searching);
    view.sections.forEach((node, id) => {
      const link = view.links.get(id);
      for (const block of blocks(node)) {
        units(block).forEach((unit) => miss(unit, searching && !scores.has(unit)));
        if (hasClass(block, 'panel')) siftPanel(block, searching ? scores : new Set(units(block)));
        miss(block, searching && !scores.has(block));
      }
      miss(node, searching && !scores.has(node));
      flag(link, 'data-none', searching && !scores.has(node));
      flag(node, 'data-away', !searching && id !== view.at);
      if (!searching && id === view.at) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    });
    if (sorted) arrange(scores);
    const titles = Array.from(view.content.childNodes).filter((node) => scores.has(node)).map((node) => node.childNodes[0].textContent);
    setText(view.found, searching ? Model.placeText(titles) : '');
    if (!searching) view.found.remove();
    else if (!view.found.parentNode) view.picker.insertBefore(view.found, view.picker.firstChild);
    view.picker.value = searching ? '' : view.at;
    view.unmatched.hidden = !searching || hits.length > 0;
    const unchanged = view.query.value.trim().toLowerCase() === CHANGED;
    setText(view.unmatched.childNodes[0], unchanged ? 'Every setting is at its default' : 'No settings match "' + view.query.value.trim() + '"');
    view.unmatched.childNodes[1].hidden = unchanged;
    Format.tell(view.matches, searching ? Model.matchText(hits.length, titles, close) : '');
    renderChanges(searching);
  }

  function renderChanges(searching) {
    const count = Array.from(view.sections.values()).flatMap(units).filter(differs).length;
    view.changes.hidden = searching || !count;
    setText(view.changes, Model.changesText(count));
  }

  function search(text) {
    view.query.value = text;
    view.seen.clear();
    sift(true);
  }

  function clearSearch() {
    search('');
  }

  function reachable(node) {
    for (let at = node; at && at.getAttribute; at = at.parentNode) {
      if (at.hidden || ['data-miss', 'data-away', 'inert'].some((name) => at.getAttribute(name) !== null)) return false;
    }
    return true;
  }

  function goToResults() {
    const results = (block) => (units(block).length ? units(block) : [block]);
    const first = Array.from(view.content.childNodes).flatMap(blocks).flatMap(results).find(reachable);
    if (!first) return;
    const { input, first: button } = view.controls.get(first.getAttribute('data-key')) || {};
    const stop = [input, button].concat(stops(first)).find((node) => node && reachable(node));
    if (!stop) first.setAttribute('tabindex', '-1');
    (stop || first).focus();
  }

  function searchField() {
    view.query = h('input', { type: 'search', class: 'settings-search', placeholder: 'Search settings', 'aria-label': 'Search settings', spellcheck: 'false', autocomplete: 'off' });
    view.query.addEventListener('input', () => search(view.query.value));
    view.query.addEventListener('keydown', (event) => {
      if (event.isComposing || !view.query.value) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        return clearSearch();
      }
      if (!view.query.value.trim() || !['Enter', 'ArrowDown'].includes(event.key)) return;
      event.preventDefault();
      goToResults();
    });
    view.matches = h('div', { class: 'status', 'aria-live': 'polite' });
    view.changes = h('button', {
      class: 'btn small changes',
      type: 'button',
      hidden: true,
      onclick: () => {
        view.query.focus();
        search(CHANGED);
      },
    });
    view.unmatched = h('div', { class: 'empty', hidden: true }, [h('b', { tabindex: '-1' }), h('span', { text: 'Try another word, such as tabs or privacy.' })]);
    return [view.query, h('div', { class: 'search-state' }, [view.matches, view.changes])];
  }

  function group(title, rows) {
    return h('div', { class: 'group', role: 'group', 'aria-label': title }, [h('h3', { text: title }), h('div', { class: 'card' }, rows)]);
  }

  function groups(s) {
    const rows = new Map(s.id === 'general' ? [['Other browsers', [defaultRow(), browserRow()]]] : []);
    for (const spec of s.fields.filter((field) => field.type !== 'panel')) rows.set(spec.group, (rows.get(spec.group) || []).concat(fieldRow(spec)));
    if (s.id === 'privacy') rows.get('History and site data').push(clearDataRow());
    if (s.id === 'backups') rows.get('Destination and sync').push(codeRow(), syncRow());
    if (s.id === 'appearance') rows.get('Look').push(textSizeRow());
    if (s.id === 'privacy') rows.get('Sites').push(permissionsRow());
    return Array.from(rows, ([title, list]) => group(title, list));
  }

  function sectionNode(s) {
    if (s.id === 'updates') return updatesSection(s.title);
    const panels = s.fields.filter((spec) => spec.type === 'panel').map((spec) => panel(spec, s.fields.length > 1));
    return section(s.id, s.title, [s.hint && h('p', { class: 'section-hint', text: s.hint })].concat(groups(s), panels));
  }

  function noteRow(label, hint, words, control) {
    return h('div', { class: 'field', 'data-words': words }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), h('div', { class: 'field-hint', text: hint })]), control]);
  }

  function textSizeRow() {
    view.zoom = h('div', { class: 'field-control' });
    return noteRow('Text size', 'Zoom in and out of a page. Each site keeps its own size.', 'page zoom font size bigger larger smaller text magnify', view.zoom);
  }

  function renderZoom() {
    const keys = (view.shortcutList || []).filter((s) => ['zoom.in', 'zoom.out'].includes(s.key) && s.shortcut);
    fill(view.zoom, keys.map((s) => h('kbd', { text: s.shortcut, 'aria-label': s.title + ': ' + s.shortcut })));
  }

  function permissionsRow() {
    view.permissionError = message('error');
    view.permissions = h('div', { class: 'list-items', tabindex: '-1', role: 'group', 'aria-label': 'Site permissions' });
    const hint = 'A site has to ask before it uses your camera, microphone, location or notifications. Answers you keep are listed here, one per site and Space. Private Spaces keep none.';
    const text = h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Site permissions' }), h('div', { class: 'field-hint', text: hint }), view.permissionError]);
    return h('div', { class: 'field-group', 'data-words': 'notifications camera and microphone location access site settings allow block push pop-ups' }, [h('div', { class: 'field' }, [text]), view.permissions]);
  }

  function renderPermissions() {
    const answers = Privacy.keptAnswers(view.spaces);
    const key = JSON.stringify(answers);
    if (view.permissions.dataset.key === key) return;
    view.permissions.dataset.key = key;
    place(view.permissions, answers.map(permissionRow));
  }

  function permissionRow({ site, space, spaceName, kind, answer }) {
    const name = Privacy.permissionName(kind);
    const subject = name + ' for ' + site + ' in ' + spaceName;
    const target = { site, permission: kind, space };
    const select = h('select', { 'aria-label': subject }, Privacy.ANSWERS.filter((one) => one.value !== 'ask').map((one) => h('option', { value: one.value, text: one.label })));
    select.value = answer;
    select.addEventListener('change', () => run('site.permissions.set', Object.assign({ answer: select.value }, target), view.permissionError).catch(() => (select.value = answer)));
    const reset = h('button', { class: 'btn', type: 'button', text: 'Reset', 'aria-label': 'Reset ' + subject, onclick: () => run('site.permissions.reset', target, view.permissionError).catch(() => {}) });
    return h('div', { class: 'field' }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: name }), h('div', { class: 'field-hint', dir: 'auto', text: site + ' in ' + spaceName })]),
      h('div', { class: 'field-control' }, [select, reset]),
    ]);
  }

  function open(id) {
    hideSecrets();
    view.at = id;
    clearSearch();
    view.main.scrollIntoView({ block: 'start' });
  }

  function sectionLink(s) {
    const link = h('a', { href: '#' + s.id, class: s.gap ? 'gap' : null, icon: s.icon }, [h('span', { text: s.title })]);
    link.addEventListener('click', () => open(s.id));
    return link;
  }

  function sectionPicker() {
    view.found = h('option', { value: '', disabled: true });
    const picker = h('select', { class: 'section-picker', 'aria-label': 'Settings section' }, Model.SECTIONS.map((s) => h('option', { value: s.id, text: s.title })));
    picker.addEventListener('change', () => {
      const place = '#' + picker.value;
      if (root.location.hash === place) jumpToHash();
      else root.location.hash = place;
    });
    return picker;
  }

  function build() {
    Icons.install(doc);
    Format.answersEscape(doc);
    view.picker = sectionPicker();
    const nav = h('nav', { class: 'side-nav', 'aria-label': 'Settings sections' });
    const side = h('div', { class: 'side' }, [h('h1', { text: 'Settings' })].concat(searchField(), [view.picker, nav]));
    const content = h('div', { class: 'content' }, [view.unmatched]);
    view.content = content;
    for (const s of Model.SECTIONS) {
      const link = sectionLink(s);
      const node = sectionNode(s);
      view.links.set(s.id, link);
      view.sections.set(s.id, node);
      nav.appendChild(link);
      content.appendChild(node);
    }
    rememberPlaces();
    view.main = h('main', { class: 'page', id: 'main', 'data-loading': true }, [h('div', { class: 'layout' }, [side, content])]);
    view.said = h('div', { class: 'visually-hidden', role: 'status', 'aria-live': 'polite' });
    const skip = h('button', { class: 'btn skip', type: 'button', text: 'Skip to settings', onclick: () => (Array.from(view.content.childNodes).find((node) => view.places.get(view.content).includes(node) && reachable(node)) || view.unmatched).childNodes[0].focus() });
    doc.body.appendChild(skip);
    doc.body.appendChild(view.main);
    doc.body.appendChild(view.said);
    root.addEventListener('hashchange', jumpToHash);
    root.addEventListener('pagehide', hideSecrets);
    doc.addEventListener('visibilitychange', () => {
      if (doc.visibilityState === 'hidden') hideSecrets();
    });
  }

  function jumpToHash() {
    const id = (root.location.hash || '').replace(/^#/, '') || Model.SECTIONS[0].id;
    const at = Model.SECTIONS.find((s) => s.id === id || s.fields.some((spec) => spec.key === id));
    if (!at) return;
    open(at.id);
    if (at.id === id) return;
    const target = doc.getElementById(fieldId(id));
    const setting = view.controls.get(id);
    target.scrollIntoView({ block: 'center' });
    ((setting && (setting.input || setting.first)) || target).focus({ preventScroll: true });
  }

  function renderHints() {
    view.hints.forEach(({ spec, hint }, key) => {
      const text = Model.hint(spec, view.platform);
      if (hint.textContent !== text) hint.textContent = text;
      const waits = spec.needs && Model.get(view.settings, spec.needs) === false;
      flag(view.controls.get(key).box, 'inert', !!waits || !Model.works(spec, view.platform));
    });
  }

  function render() {
    renderHints();
    view.controls.forEach((c, key) => {
      const written = c.input && c.input.type !== 'checkbox' && c.input.tagName.toLowerCase() !== 'select';
      if (written && doc.activeElement === c.input) return;
      const value = Model.get(view.settings, key);
      const known = JSON.stringify(value);
      if (written && isInvalid(c)) {
        if (known === c.known) return;
        forgive(key);
      }
      c.known = known;
      c.set(value);
    });
    renderResets();
    renderEngines();
    renderBoosts();
    renderPermissions();
    renderPasswords();
    renderAutofill();
    renderUpdates();
    renderSync();
    sift();
  }

  const applyMotion = root.OrbTheme.watchMotion(doc, () => (view.settings && view.settings.appearance && view.settings.appearance.motion) || 'system');

  function start() {
    applyMotion();
    build();
    bridge.on('state', (message) => {
      if (!message.state || !message.state.settings) return;
      const first = !view.settings;
      view.settings = message.state.settings;
      view.spaces = message.state.spaces || [];
      view.platform = message.state.platform || null;
      applyMotion();
      view.sync = message.state.sync || null;
      view.update = (message.state.update && message.state.update.status) || null;
      render();
      if (first) {
        view.main.removeAttribute('data-loading');
        jumpToHash();
        if (doc.activeElement === doc.body) view.query.focus({ preventScroll: true });
        loadShortcuts().then(() => (view.query.value ? sift(true) : jumpToHash()));
      }
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbSettingsPage = { start, view };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
