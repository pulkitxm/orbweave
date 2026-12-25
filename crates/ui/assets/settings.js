(function (root) {
  'use strict';

  const doc = root.document;
  const Model = root.OrbSettingsModel;
  const Icons = root.OrbIcons;
  const bridge = root.orbweave;

  const EXTRA = [
    { id: 'search', title: 'Search engines', after: 'general' },
    { id: 'shortcuts', title: 'Shortcuts', after: 'passwords' },
    { id: 'boosts', title: 'Boosts', after: 'shortcuts' },
    { id: 'updates', title: 'Updates', after: 'backups' },
  ];

  const REVEAL_MS = 30000;
  const EXPORT_WARNING = 'Anyone who opens this file can read every password. Delete it when you are done.';

  const view = { settings: null, update: null, updates: null, controls: new Map(), errors: new Map(), links: new Map(), engines: null, boosts: null, shortcuts: null, shortcutList: null, history: null, passwords: null };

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

  function run(command, args, errorNode) {
    if (errorNode) errorNode.textContent = '';
    return bridge.invoke(command, args || {}).catch((error) => {
      if (errorNode) errorNode.textContent = (error && error.message) || 'That did not work';
      throw error;
    });
  }

  function submit(spec, raw) {
    const result = Model.coerce(spec, raw);
    const error = view.errors.get(spec.key);
    if (error) error.textContent = result.ok ? '' : result.error;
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
        input.addEventListener('change', () => submit(spec, input.value));
        const node = h('span', { class: 'number' }, [input, spec.unit ? h('span', { class: 'unit', text: spec.unit }) : null]);
        return { node, set: (v) => (input.value = v == null ? '' : String(v)), input };
      }
      case 'select': {
        const select = h('select', aria, spec.options.map((o) => h('option', { value: String(o.value), text: o.label })));
        select.addEventListener('change', () => submit(spec, select.value));
        return { node: select, set: (v) => (select.value = String(v)), input: select };
      }
      case 'text': {
        const input = h('input', Object.assign({ type: 'text', placeholder: spec.placeholder, spellcheck: 'false' }, aria));
        input.addEventListener('change', () => submit(spec, input.value));
        return { node: input, set: (v) => (input.value = v == null ? '' : String(v)), input };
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
        const now = h('button', { class: 'btn', type: 'button', text: 'Back up now', onclick: () => run('backup.run', {}, view.errors.get(spec.key)).catch(() => {}) });
        return { node: h('span', { class: 'target' }, [label, now]), set: (v) => (label.textContent = Model.relativeTime(v, Date.now())), input: null };
      }
      default:
        return { node: h('span'), set: () => {}, input: null };
    }
  }

  function fieldRow(spec) {
    const id = 'field-' + spec.key.replace(/\./g, '-');
    const error = h('span', { class: 'error', id: id + '-error', 'aria-live': 'polite' });
    const c = control(spec, (spec.hint ? id + '-hint ' : '') + id + '-error');
    view.controls.set(spec.key, c);
    view.errors.set(spec.key, error);
    return h('div', { class: 'field field-' + spec.type }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', id: id + '-label', text: spec.label }), spec.hint ? h('div', { class: 'field-hint', id: id + '-hint', text: spec.hint }) : null, error]),
      h('div', { class: 'field-control' }, [c.node]),
    ]);
  }

  function section(id, title, children) {
    return h('section', { class: 'section', id: 'section-' + id, 'aria-labelledby': 'heading-' + id }, [h('h2', { id: 'heading-' + id, text: title })].concat(children));
  }

  function historyDanger() {
    const error = h('span', { class: 'error', 'aria-live': 'polite' });
    const button = h('button', {
      class: 'btn danger',
      type: 'button',
      text: 'Delete all history',
      onclick: () => {
        if (button.dataset.confirm !== 'true') {
          button.dataset.confirm = 'true';
          button.textContent = 'Delete all history now';
          return;
        }
        button.dataset.confirm = 'false';
        button.textContent = 'Delete all history';
        run('history.clear', {}, error)
          .then((value) => (error.textContent = 'History deleted: ' + ((value && value.removed) || 0) + ' visits'))
          .catch(() => {});
      },
    });
    return h('div', { class: 'field' }, [
      h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Browsing history' }), h('div', { class: 'field-hint', text: 'Removes every visit in every Space.' }), error]),
      h('div', { class: 'field-control' }, [button]),
    ]);
  }

  function engineForm() {
    const error = h('span', { class: 'error', 'aria-live': 'polite' });
    const keyword = h('input', { type: 'text', placeholder: 'Keyword', 'aria-label': 'Keyword', spellcheck: 'false', class: 'short' });
    const name = h('input', { type: 'text', placeholder: 'Name', 'aria-label': 'Engine name', spellcheck: 'false' });
    const url = h('input', { type: 'text', placeholder: 'Search URL with %s for the query', 'aria-label': 'Search URL with %s', spellcheck: 'false' });
    const add = h('button', {
      class: 'btn',
      type: 'button',
      text: 'Add engine',
      onclick: () =>
        run('engine.add', { keyword: keyword.value.trim(), name: name.value.trim(), url: url.value.trim() }, error)
          .then(() => {
            keyword.value = '';
            name.value = '';
            url.value = '';
          })
          .catch(() => {}),
    });
    return h('div', { class: 'engine-form' }, [h('div', { class: 'engine-inputs' }, [keyword, name, url, add]), error]);
  }

  function renderEngines() {
    const engines = (view.settings && view.settings.search_engines) || [];
    const current = view.settings && view.settings.general && view.settings.general.default_search;
    const key = JSON.stringify([engines, current]);
    if (view.engines.dataset.key === key) return;
    view.engines.dataset.key = key;
    if (!engines.length) {
      view.engines.replaceChildren(h('div', { class: 'empty' }, [h('b', { text: 'No search engines yet' }), h('span', { text: 'Add one to search from the command bar.' })]));
      return;
    }
    fill(view.engines, engines.map((e) =>
        h('div', { class: 'field engine' }, [
          h('div', { class: 'field-text' }, [
            h('div', { class: 'field-label' }, [h('kbd', { text: e.keyword }), ' ', e.name, e.space ? h('span', { class: 'field-hint', text: ' in one Space' }) : null]),
            h('div', { class: 'field-hint mono', text: e.url }),
          ]),
          h('div', { class: 'field-control' }, [
            e.keyword === current
              ? h('span', { class: 'badge', text: 'Default' })
              : h('button', { class: 'btn', type: 'button', text: 'Make default', onclick: () => run('engine.set', { keyword: e.keyword, default: true }).catch(() => {}) }),
            e.keyword === current ? null : h('button', { class: 'btn danger', type: 'button', text: 'Remove', onclick: () => run('engine.remove', { keyword: e.keyword }).catch(() => {}) }),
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
      view.boosts.replaceChildren(h('div', { class: 'empty' }, [h('b', { text: 'No Boosts yet' }), h('span', { text: 'A Boost changes how one site looks with your own CSS or JavaScript.' })]));
      return;
    }
    fill(view.boosts, boosts.map((b) => {
        const input = h('input', { type: 'checkbox', role: 'switch', 'aria-label': 'Turn on ' + b.name });
        input.checked = !!b.enabled;
        input.addEventListener('change', () => run(input.checked ? 'boost.on' : 'boost.off', { boost: b.id }).catch(() => (input.checked = !input.checked)));
        return h('div', { class: 'field' }, [
          h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: b.name }), h('div', { class: 'field-hint', text: b.domain })]),
          h('div', { class: 'field-control' }, [h('label', { class: 'switch' }, [input, h('span', { class: 'knob' })])]),
        ]);
      }),
    );
  }

  function loadShortcuts() {
    view.shortcuts.dataset.state = view.shortcutList ? 'content' : 'loading';
    bridge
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
    const rows = list.map((s) => {
      const error = h('span', { class: 'error', 'aria-live': 'polite' });
      const input = h('input', { type: 'text', class: 'keys mono', value: s.shortcut || '', placeholder: 'Not set', 'aria-label': 'Keys for ' + s.title, spellcheck: 'false' });
      input.addEventListener('change', () => {
        const keys = input.value.trim();
        const done = keys ? run('shortcuts.set', { key: s.key, shortcut: keys }, error) : run('shortcuts.unset', { key: s.key }, error);
        done.then(loadShortcuts).catch(() => {});
      });
      const changed = (s.shortcut || '') !== (s.default || '');
      return h('div', { class: 'field' }, [
        h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: s.title }), h('div', { class: 'field-hint mono', text: s.key }), error]),
        h('div', { class: 'field-control' }, [input, changed ? h('button', { class: 'btn', type: 'button', text: 'Restore', onclick: () => run('shortcuts.reset', { key: s.key }, error).then(loadShortcuts).catch(() => {}) }) : null]),
      ]);
    });
    rows.push(h('div', { class: 'field' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: 'Every shortcut' }), h('div', { class: 'field-hint', text: 'Puts back the keys orbweave ships with.' })]), h('div', { class: 'field-control' }, [h('button', { class: 'btn danger', type: 'button', text: 'Restore all shortcuts', onclick: () => run('shortcuts.reset', { all: true }).then(loadShortcuts).catch(() => {}) })])]));
    fill(view.shortcuts, rows);
  }

  function place(list, nodes) {
    if (nodes.length === list.childNodes.length && nodes.every((node, at) => node === list.childNodes[at])) return;
    const active = doc.activeElement;
    const held = list.contains(active);
    fill(list, nodes);
    if (held) (list.contains(active) ? active : list).focus();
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

  function loginRow(id) {
    const site = h('div', { class: 'field-label' });
    const detail = h('div', { class: 'field-hint' });
    const secret = h('code', { class: 'secret mono', hidden: true });
    const note = message('note');
    const error = message('error');
    const show = h('button', { class: 'btn', type: 'button' });
    const copy = h('button', { class: 'btn', type: 'button' });
    const remove = h('button', { class: 'btn danger', type: 'button' });
    let subject = '';
    let request = 0;
    let timer = 0;

    const paint = () => {
      caption(show, secret.hidden ? 'Show' : 'Hide', subject);
      caption(copy, 'Copy password', subject);
      caption(remove, remove.dataset.confirm === 'true' ? 'Remove login now' : 'Remove', subject);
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
      note.textContent = '';
      hide();
      if (shown) return;
      const current = request;
      run('vault.reveal', { id }, error)
        .then((value) => {
          if (current !== request) return;
          secret.textContent = value.password;
          secret.hidden = false;
          timer = root.setTimeout(hide, REVEAL_MS);
          paint();
        })
        .catch(() => {});
    });
    copy.addEventListener('click', () => {
      note.textContent = '';
      run('vault.reveal', { id }, error)
        .then((value) => run('clipboard.copy', { text: value.password }, error))
        .then(() => (note.textContent = 'Password copied'))
        .catch(() => {});
    });
    remove.addEventListener('click', () => {
      if (remove.dataset.confirm !== 'true') return arm(true);
      arm(false);
      run('vault.remove', { id }, error).catch(() => {});
    });
    remove.addEventListener('blur', () => arm(false));

    const node = h('div', { class: 'field login' }, [h('div', { class: 'field-text' }, [site, detail, secret, note, error]), h('div', { class: 'field-control' }, [show, copy, remove])]);
    const update = (login) => {
      const name = login.username || 'No user name';
      subject = 'for ' + name + ' on ' + login.site;
      site.textContent = login.site;
      detail.textContent = name + ', ' + Model.lastUsed(login.used, Date.now());
      paint();
    };
    return { node, update, hide };
  }

  function loginForm() {
    const error = message('error');
    const note = message('note');
    const site = h('input', { type: 'text', placeholder: 'Site', 'aria-label': 'Site', spellcheck: 'false', autocapitalize: 'off', autocomplete: 'off' });
    const username = h('input', { type: 'text', placeholder: 'User name', 'aria-label': 'User name', spellcheck: 'false', autocapitalize: 'off', autocomplete: 'off' });
    const password = h('input', { type: 'password', placeholder: 'Password', 'aria-label': 'Password', autocomplete: 'off' });
    const inputs = { site, password };
    const onsubmit = (event) => {
      event.preventDefault();
      note.textContent = '';
      const login = Model.newLogin(site.value, username.value, password.value);
      error.textContent = login.ok ? '' : login.error;
      for (const name of Object.keys(inputs)) {
        if (login.field === name) inputs[name].setAttribute('aria-invalid', 'true');
        else inputs[name].removeAttribute('aria-invalid');
      }
      if (!login.ok) return inputs[login.field].focus();
      run('vault.save', login.args, error)
        .then((value) => {
          note.textContent = Model.savedNote(value.status);
          for (const input of [site, username, password]) input.value = '';
          site.focus();
        })
        .catch(() => {});
    };
    return h('form', { class: 'engine-form', 'aria-label': 'Add login', onsubmit }, [h('div', { class: 'engine-inputs' }, [site, username, password, h('button', { class: 'btn', type: 'submit', text: 'Add login' })]), note, error]);
  }

  function fileRow(label, hint, action, start) {
    const note = message('note');
    const error = message('error');
    const path = h('input', { type: 'text', placeholder: 'Full path of a CSV file', 'aria-label': label + ' file', spellcheck: 'false', autocomplete: 'off' });
    const button = h('button', { class: 'btn', type: 'button', text: action });
    const say = (text) => (note.textContent = text);
    button.addEventListener('click', () => {
      const file = path.value.trim();
      say('');
      error.textContent = file ? '' : 'Enter the path of a CSV file';
      if (file) path.removeAttribute('aria-invalid');
      else path.setAttribute('aria-invalid', 'true');
      if (file) start({ file, button, error, say });
      else path.focus();
    });
    const node = h('div', { class: 'field file' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), h('div', { class: 'field-hint', text: hint }), note, error]), h('div', { class: 'field-control' }, [path, button])]);
    return { node, path, button };
  }

  function importRow() {
    const hint = 'Adds every login in a CSV file from another browser or password manager.';
    return fileRow('Import passwords', hint, 'Import', ({ file, button, error, say }) => {
      button.disabled = true;
      run('vault.import', { path: file }, error)
        .then((counts) => say(Model.importNote(counts)))
        .catch(() => {})
        .then(() => (button.disabled = false));
    }).node;
  }

  function exportRow() {
    const row = fileRow('Export passwords', 'Writes every saved login to a CSV file that is not encrypted.', 'Export', ({ file, button, error, say }) => {
      if (button.dataset.confirm !== 'true') {
        button.dataset.confirm = 'true';
        button.textContent = 'Export without encryption';
        return say(EXPORT_WARNING);
      }
      disarm();
      button.disabled = true;
      run('vault.export', { path: file }, error)
        .then((result) => say(Model.exportNote(result)))
        .catch(() => {})
        .then(() => (button.disabled = false));
    });
    const disarm = () => {
      row.button.dataset.confirm = 'false';
      row.button.textContent = 'Export';
    };
    row.path.addEventListener('input', disarm);
    return row.node;
  }

  function passwordParts() {
    const search = h('input', { type: 'search', class: 'login-search', placeholder: 'Search logins', 'aria-label': 'Search logins', spellcheck: 'false', hidden: true });
    search.addEventListener('input', renderPasswords);
    const logins = h('div', { class: 'card', tabindex: '-1', role: 'group', 'aria-label': 'Saved logins' });
    const never = h('div', { class: 'card', tabindex: '-1', role: 'group', 'aria-label': 'Sites that are never saved' });
    const neverError = message('error');
    const neverPart = h('div', { hidden: true }, [h('h3', { text: 'Sites that are never saved' }), never, neverError]);
    view.passwords = { search, logins, never, neverError, neverPart, rows: new Map(), empty: h('div', { class: 'empty' }) };
    return [h('h3', { text: 'Saved logins' }), search, logins, loginForm(), neverPart, h('h3', { text: 'Import and export' }), h('div', { class: 'card' }, [importRow(), exportRow()])];
  }

  function hidePasswords() {
    view.passwords.rows.forEach((row) => row.hide());
  }

  function renderPasswords() {
    const p = view.passwords;
    const saved = Model.savedLogins(view.settings, p.search.value);
    p.search.hidden = !saved.searchable;
    if (!saved.searchable) p.search.value = '';
    const shown = new Set(saved.logins.map((login) => login.id));
    p.rows.forEach((row, id) => {
      if (shown.has(id)) return;
      row.hide();
      p.rows.delete(id);
    });
    const nodes = saved.logins.map((login) => {
      if (!p.rows.has(login.id)) p.rows.set(login.id, loginRow(login.id));
      const row = p.rows.get(login.id);
      row.update(login);
      return row.node;
    });
    if (!nodes.length) {
      const [title, text] = saved.total ? ['No logins match', 'Search by site or user name.'] : ['No saved logins yet', 'Passwords you save are kept in the system keychain.'];
      fill(p.empty, [h('b', { text: title }), h('span', { text })]);
      nodes.push(p.empty);
    }
    place(p.logins, nodes);
    renderNeverSaved();
  }

  function renderNeverSaved() {
    const p = view.passwords;
    const sites = Model.get(view.settings, 'page.never_save') || [];
    const key = JSON.stringify(sites);
    if (p.never.dataset.key === key) return;
    p.never.dataset.key = key;
    p.neverPart.hidden = !sites.length;
    place(
      p.never,
      sites.map((site) => {
        const button = h('button', { class: 'btn danger', type: 'button', onclick: () => run('settings.set', { key: 'page.never_save', value: sites.filter((other) => other !== site) }, p.neverError).catch(() => {}) });
        caption(button, 'Remove', Model.siteName(site));
        return h('div', { class: 'field' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: Model.siteName(site) })]), h('div', { class: 'field-control' }, [button])]);
      }),
    );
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
    const check = h('button', { class: 'btn', type: 'button', text: 'Check now', onclick: () => run('update.check', {}, result).catch(() => {}) });
    const relaunch = h('button', { class: 'btn', type: 'button', text: 'Relaunch to update', onclick: () => run('update.apply', {}, result).catch(() => {}) });
    const row = (label, hint, control) =>
      h('div', { class: 'field' }, [h('div', { class: 'field-text' }, [h('div', { class: 'field-label', text: label }), hint]), h('div', { class: 'field-control' }, control)]);
    view.updates = { version, channel, warning, automatic, checked, result, note, check, relaunch };
    return section('updates', title, [
      h('div', { class: 'card' }, [
        row('Version', null, [version]),
        row('Channel', warning, [channel]),
        row('Automatic updates', null, [h('label', { class: 'switch' }, [automatic, h('span', { class: 'knob' })])]),
        row('Last checked', h('div', {}, [note, result]), [h('span', { class: 'target' }, [checked, check, relaunch])]),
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
    const notes = Model.updateNotes(status);
    u.note.textContent = notes.note;
    if (notes.error) u.result.textContent = notes.error;
  }

  function build() {
    Icons.install(doc);
    const nav = h('nav', { class: 'section-nav', 'aria-label': 'Settings sections' });
    const main = h('main', { class: 'column', id: 'main' }, [h('h1', { text: 'Settings' }), nav]);
    const order = [];
    for (const s of Model.SECTIONS) {
      order.push({ id: s.id, title: s.title, fields: s.fields });
      for (const extra of EXTRA.filter((e) => e.after === s.id)) order.push(extra);
      if (s.id === 'passwords') order.push(...EXTRA.filter((e) => e.after === 'shortcuts'));
    }
    for (const s of order) {
      const link = h('a', { href: '#' + s.id, text: s.title });
      view.links.set(s.id, link);
      nav.appendChild(link);
      if (s.id === 'search') {
        view.engines = h('div', { class: 'card' });
        main.appendChild(section('search', s.title, [h('p', { class: 'section-hint', text: 'Type a keyword and a space in the command bar to search with that engine.' }), view.engines, engineForm()]));
      } else if (s.id === 'shortcuts') {
        view.shortcuts = h('div', { class: 'card', 'aria-busy': 'false' });
        main.appendChild(section('shortcuts', s.title, [view.shortcuts]));
      } else if (s.id === 'updates') {
        main.appendChild(updatesSection(s.title));
      } else if (s.id === 'boosts') {
        view.boosts = h('div', { class: 'card' });
        main.appendChild(section('boosts', s.title, [view.boosts]));
      } else {
        const rows = s.fields.map(fieldRow);
        if (s.id === 'privacy') rows.push(historyDanger());
        main.appendChild(section(s.id, s.title, [h('div', { class: 'card' }, rows)].concat(s.id === 'passwords' ? passwordParts() : [])));
      }
    }
    doc.body.appendChild(main);
    root.addEventListener('hashchange', jumpToHash);
    root.addEventListener('pagehide', hidePasswords);
    doc.addEventListener('visibilitychange', () => {
      if (doc.visibilityState === 'hidden') hidePasswords();
    });
  }

  function jumpToHash() {
    const id = (root.location.hash || '').replace(/^#/, '');
    const target = id && doc.getElementById('section-' + id);
    view.links.forEach((link, key) => (key === id ? link.setAttribute('aria-current', 'location') : link.removeAttribute('aria-current')));
    if (target) target.scrollIntoView({ block: 'start' });
  }

  function render() {
    view.controls.forEach((c, key) => {
      if (c.input && doc.activeElement === c.input && c.input.type !== 'checkbox') return;
      c.set(Model.get(view.settings, key));
    });
    renderEngines();
    renderBoosts();
    renderPasswords();
    renderUpdates();
  }

  const applyMotion = root.OrbTheme.watchMotion(doc, () => (view.settings && view.settings.appearance && view.settings.appearance.motion) || 'system');

  function start() {
    build();
    bridge.on('state', (message) => {
      if (!message.state || !message.state.settings) return;
      const first = !view.settings;
      view.settings = message.state.settings;
      applyMotion();
      view.update = (message.state.update && message.state.update.status) || null;
      render();
      if (first) {
        loadShortcuts();
        jumpToHash();
      }
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbSettingsPage = { start, view };

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
