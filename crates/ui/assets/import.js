(function (root) {
  'use strict';

  const doc = root.document;
  const Icons = root.OrbIcons;
  const Format = root.OrbFormat;
  const Theme = root.OrbTheme;
  const bridge = root.orbweave;

  const BROWSERS = {
    arc: { name: 'Arc', command: 'import.arc', brings: 'Spaces, tabs and favorites', file: 'Choose the file Arc exports, named Arc Data Export.md, or StorableSidebar.json from its folder in Application Support.' },
    brave: { name: 'Brave', command: 'import.brave', brings: 'Bookmarks', file: 'Choose the file named Bookmarks in a Brave profile folder.' },
    chrome: { name: 'Chrome', command: 'import.chrome', brings: 'Bookmarks', file: 'Choose the file named Bookmarks in a Chrome profile folder.' },
    edge: { name: 'Edge', command: 'import.edge', brings: 'Favorites', file: 'Choose the file named Bookmarks in an Edge profile folder.' },
    firefox: { name: 'Firefox', command: 'import.firefox', brings: 'Bookmarks', file: 'Choose a bookmark backup, a file that ends in .jsonlz4 or .json.' },
    safari: { name: 'Safari', command: 'import.safari', brings: 'Bookmarks and Reading List', file: 'Choose Bookmarks.plist from the Safari folder in Library.' },
  };
  const COUNTS = [
    ['pinnedLinks', 'pinned tab', 'pinned tabs'],
    ['folders', 'folder', 'folders'],
    ['todayLinks', 'Today tab', 'Today tabs'],
  ];

  const view = { state: null, found: null, busy: false, file: { browser: 'chrome', path: '' } };

  function plural(count, one, many) {
    return Format.count(count) + ' ' + (count === 1 ? one : many);
  }

  function whole(value) {
    return Number.isInteger(value) && value >= 0 ? value : null;
  }

  function profileName(source) {
    if (source.browser === 'safari' || source.browser === 'arc') return '';
    if (source.browser === 'firefox') return source.profile.replace(/^[^.]*\./, '');
    return source.profile === 'Default' ? 'Default profile' : source.profile;
  }

  function cards(sources, platform) {
    const known = (sources || []).filter((source) => BROWSERS[source.browser]);
    const list = known.map((source) => ({
      browser: source.browser,
      title: BROWSERS[source.browser].name,
      detail: [profileName(source), BROWSERS[source.browser].brings].filter(Boolean).join(', '),
      args: { profile: source.profile },
    }));
    if (platform === 'macos' && !known.some((source) => source.browser === 'safari')) {
      list.push({ browser: 'safari', title: BROWSERS.safari.name, detail: BROWSERS.safari.brings, args: {} });
    }
    return list;
  }

  function spaceRows(value) {
    return ((value && value.spaces) || []).map((space) => {
      const links = whole(space.links) || 0;
      const parts = COUNTS.map(([key, one, many]) => (whole(space[key]) ? plural(space[key], one, many) : '')).filter(Boolean);
      return {
        id: space.space,
        name: space.name || 'Untitled Space',
        icon: space.icon || '',
        color: Theme.safeColor(space.color, null),
        created: space.created !== false,
        links,
        detail: parts.join(', ') || plural(links, 'link', 'links'),
      };
    });
  }

  function summary(value) {
    const links = whole(value && value.links) || 0;
    const favorites = whole(value && value.favorites) || 0;
    return { links, favorites, any: links > 0 };
  }

  function destination(rows) {
    return rows.find((row) => row.created) || rows[0] || null;
  }

  function cleanPath(text) {
    return String(text || '').trim().replace(/^(["'])(.*)\1$/, '$2').trim();
  }

  function pathProblem(path) {
    if (!path) return 'Enter the full path of the file';
    if (!/^(\/|[a-z]:[\\/]|\\\\)/i.test(path)) return 'Enter the full path, starting from the top folder';
    if (/\.html?$/i.test(path)) return 'orbweave cannot read bookmarks saved as HTML. Choose the file described here instead';
    return '';
  }

  function reason(error) {
    const body = (error && error.error) || error || {};
    return String(body.message || body.usage || body.internal || '');
  }

  function explain(error, browser, platform, fromFile) {
    const { name, file } = BROWSERS[browser];
    const said = reason(error);
    const missing = /was not found on this computer|no \S+ profile named|os error (2|3)\)/i.test(said);
    const refused = /permission denied|operation not permitted|access is denied|os error (1|5|13)\)/i.test(said);
    if (browser === 'safari' && platform === 'macos' && (refused || (missing && !fromFile))) {
      return {
        title: 'macOS keeps Safari bookmarks private',
        text: 'Open System Settings, then Privacy & Security, then Full Disk Access, and turn on orbweave. Quit and open orbweave again, then try once more. You can turn the access off after the import.',
      };
    }
    if (refused) {
      return { title: 'orbweave is not allowed to read this file', text: 'Copy the file to a folder you own, such as Documents, then choose the copy by its path.' };
    }
    if (missing && fromFile) return { title: 'There is no file at this path', text: 'Check the path for typing mistakes. ' + file };
    if (missing) return { title: name + ' bookmarks were not found', text: 'Open ' + name + ' once so that it saves its bookmarks, or choose a file by its path.' };
    if (/os error 21\)/i.test(said)) return { title: 'This path is a folder', text: file };
    if (said.startsWith('import: ')) {
      return { title: 'This file could not be read as ' + name + ' bookmarks', text: (fromFile ? 'Check that the browser matches the file. ' + file : 'Open ' + name + ' once so that it saves the file again, then try once more.') + ' Details: ' + said.replace(/^import: /, '') };
    }
    return { title: 'The import did not work', text: 'Nothing was changed. Try again.' + (said ? ' Details: ' + said : '') };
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
      if (child != null && child !== false) node.appendChild(child);
    }
    return node;
  }

  function setStatus(text) {
    Format.tell(view.status, text);
  }

  function button(text, onclick, primary) {
    return h('button', { class: primary ? 'btn primary' : 'btn', type: 'button', text, onclick });
  }

  function tile(name, icon, color) {
    const node = h('span', { class: 'tile', 'aria-hidden': 'true', text: icon || Format.initials(name).slice(0, 1) });
    if (color) node.style.setProperty('--tile', color);
    return node;
  }

  function heading(text) {
    return h('h2', { id: 'step-title', tabindex: '-1', text });
  }

  function show(name, nodes, focus) {
    view.step.dataset.step = name;
    view.step.replaceChildren(...nodes.filter(Boolean));
    if (focus) doc.getElementById('step-title').focus();
  }

  function problem(told) {
    return h('div', { class: 'card problem', role: 'alert', icon: 'warning' }, [h('div', {}, [h('b', { text: told.title }), h('p', { text: told.text })])]);
  }

  function call(origin, dryRun) {
    return bridge.invoke(BROWSERS[origin.browser].command, Object.assign({}, origin.args, { dryRun }));
  }

  function work(origin, dryRun, done, failed) {
    if (view.busy) return;
    view.busy = true;
    const name = BROWSERS[origin.browser].name;
    view.step.setAttribute('aria-busy', 'true');
    setStatus((dryRun ? 'Reading ' + name : 'Importing from ' + name) + '\u2026');
    const finish = (then) => (value) => {
      view.busy = false;
      view.step.removeAttribute('aria-busy');
      setStatus('');
      then(value);
    };
    call(origin, dryRun).then(finish(done), finish(failed));
  }

  function told(origin, error) {
    return explain(error, origin.browser, view.state && view.state.platform, !!origin.args.file);
  }

  function preview(origin) {
    work(origin, true, (value) => renderPreview(origin, value), (error) => renderChoose(told(origin, error), true));
  }

  function run(origin, value) {
    work(origin, false, (result) => renderResult(origin, result), (error) => renderPreview(origin, value, told(origin, error)));
  }

  function placed(row, imported) {
    if (row.created) return 'New Space';
    if (!row.links) return 'Nothing new';
    return imported ? 'Added to this Space' : 'Adds to this Space';
  }

  function contents(value, imported) {
    const { favorites } = summary(value);
    const rows = spaceRows(value).map((row) =>
      h('li', { class: 'item', 'data-space': row.name }, [
        tile(row.name, row.icon, row.color),
        h('span', { class: 'item-main' }, [h('span', { class: 'item-title', text: row.name }), h('span', { class: 'item-sub tabular', text: row.detail })]),
        h('span', { class: 'item-meta', text: placed(row, imported) }),
      ]),
    );
    if (favorites) {
      rows.push(
        h('li', { class: 'item', id: 'favorites' }, [
          h('span', { class: 'tile', icon: 'star', 'aria-hidden': 'true' }),
          h('span', { class: 'item-main' }, [h('span', { class: 'item-title', text: 'Favorites' }), h('span', { class: 'item-sub tabular', text: plural(favorites, 'favorite', 'favorites') })]),
          h('span', { class: 'item-meta', text: 'Shared by all Spaces' }),
        ]),
      );
    }
    return h('ul', { class: 'list', role: 'list' }, rows);
  }

  function renderPreview(origin, value, error) {
    const name = BROWSERS[origin.browser].name;
    const { links, any } = summary(value);
    const back = button('Back', () => renderChoose(null, true));
    if (!any) {
      show('preview', [heading('Nothing new in ' + name), h('div', { class: 'list empty' }, [h('b', { text: 'There is nothing to import' }), h('span', { text: 'There are no links here, or they are all in orbweave already.' }), back])], true);
      return;
    }
    show(
      'preview',
      [
        heading('What comes over from ' + name),
        error && problem(error),
        contents(value, false),
        h('p', { class: 'hint', text: 'Nothing has changed yet. Imported tabs do not load until you open them.' }),
        h('div', { class: 'actions' }, [button('Import ' + plural(links, 'link', 'links'), () => run(origin, value), true), back]),
      ],
      true,
    );
  }

  function renderResult(origin, value) {
    const { links } = summary(value);
    const target = destination(spaceRows(value));
    show(
      'result',
      [
        heading(plural(links, 'link', 'links') + ' imported from ' + BROWSERS[origin.browser].name),
        contents(value, true),
        h('div', { class: 'actions' }, [
          target && button('Go to ' + target.name, () => bridge.invoke('space.switch', { space: target.id }).catch((error) => setStatus(reason(error) || 'The Space did not open')), true),
          button('Import something else', () => {
            renderChoose(null, true);
            load();
          }),
        ]),
      ],
      true,
    );
  }

  function sourceCard(card) {
    return h('li', {}, [
      h('button', { class: 'card source', type: 'button', 'data-browser': card.browser, onclick: () => preview({ browser: card.browser, args: card.args }) }, [
        tile(card.title, '', null),
        h('span', { class: 'item-main' }, [h('span', { class: 'item-title', text: card.title }), h('span', { class: 'item-sub', text: card.detail })]),
        Icons.icon(doc, 'chevron'),
      ]),
    ]);
  }

  function foundPart() {
    if (view.found && view.found.error) {
      return [h('div', { class: 'list empty' }, [h('b', { text: 'The browsers on this computer did not load' }), h('span', { text: view.found.error }), button('Retry', load)])];
    }
    if (!view.found) return [];
    const list = cards(view.found.sources, view.state && view.state.platform);
    if (list.length) return [h('ul', { class: 'sources', role: 'list' }, list.map(sourceCard))];
    return [
      h('div', { class: 'list empty' }, [
        h('b', { text: 'No other browsers found' }),
        h('span', { text: 'orbweave looks for Arc, Brave, Chrome, Edge, Firefox and Safari. You can still choose a file.' }),
        button('Look again', load),
      ]),
    ];
  }

  function filePart() {
    const hint = h('p', { class: 'hint', id: 'file-hint', text: BROWSERS[view.file.browser].file });
    const error = h('p', { class: 'hint wrong', id: 'file-error', role: 'alert' });
    const options = Object.keys(BROWSERS).map((id) => h('option', { value: id, text: BROWSERS[id].name, selected: id === view.file.browser }));
    const select = h('select', { id: 'file-browser', 'aria-label': 'Browser the file is from' }, options);
    const path = h('input', { type: 'text', id: 'file-path', placeholder: 'Full path of the file', 'aria-label': 'Full path of the file', 'aria-describedby': 'file-hint file-error', spellcheck: 'false', autocomplete: 'off' });
    path.value = view.file.path;
    select.addEventListener('change', () => {
      view.file.browser = select.value;
      hint.textContent = BROWSERS[select.value].file;
    });
    const typed = () => {
      view.file.path = path.value;
      Format.tell(error, '');
      path.removeAttribute('aria-invalid');
    };
    path.addEventListener('input', typed);
    const choose = async () => {
      try {
        const chosen = await bridge.invoke('settings.choose', { key: 'bookmarks.import' });
        if (!chosen.path) return;
        path.value = chosen.path;
        typed();
      } catch (failed) {
        Format.tell(error, reason(failed));
      }
    };
    const submit = (event) => {
      event.preventDefault();
      const file = cleanPath(path.value);
      const wrong = pathProblem(file);
      Format.tell(error, wrong);
      if (!wrong) return preview({ browser: view.file.browser, args: { file } });
      path.setAttribute('aria-invalid', 'true');
      path.focus();
    };
    return h('section', { class: 'part', 'aria-labelledby': 'file-title' }, [
      h('h2', { id: 'file-title', text: 'Choose a file' }),
      h('form', { class: 'card file', onsubmit: submit }, [h('div', { class: 'file-row' }, [select, path, h('button', { class: 'btn', type: 'button', onclick: choose, text: 'Choose' }), h('button', { class: 'btn', type: 'submit', text: 'Preview' })]), hint, error]),
    ]);
  }

  function renderChoose(error, focus) {
    view.foundNode = h('div', { id: 'found' }, foundPart());
    show('choose', [h('section', { class: 'part', 'aria-labelledby': 'step-title' }, [heading('Found on this computer'), error && problem(error), view.foundNode]), filePart()], focus);
  }

  function renderFound() {
    if (view.step.dataset.step !== 'choose') return;
    const inside = view.foundNode.contains(doc.activeElement);
    view.foundNode.replaceChildren(...foundPart());
    if (inside) doc.getElementById('step-title').focus();
  }

  function load() {
    bridge
      .invoke('import.list', {})
      .then((value) => ({ sources: (value && value.sources) || [] }), (error) => ({ error: reason(error) || 'Try again in a moment.' }))
      .then((found) => {
        view.found = found;
        renderFound();
      });
  }

  function start() {
    Icons.install(doc);
    view.status = h('div', { class: 'status', role: 'status', 'aria-live': 'polite' });
    view.step = h('div', { class: 'step' });
    doc.body.appendChild(
      h('main', { class: 'column', id: 'main' }, [
        h('h1', { text: 'Import from another browser' }),
        h('p', { class: 'intro', text: 'Choose a browser to see what comes over. Nothing changes until you press Import. History, cookies and passwords stay where they are.' }),
        view.status,
        view.step,
      ]),
    );
    renderChoose(null, false);
    const applyMotion = Theme.watchMotion(doc, () => (view.state && view.state.settings.appearance.motion) || 'system');
    bridge.on('state', (message) => {
      const first = !view.state;
      view.state = message.state;
      applyMotion();
      if (first) load();
    });
    bridge.send({ type: 'ready' });
  }

  root.OrbImportPage = { cards, spaceRows, summary, destination, cleanPath, pathProblem, reason, explain };

  if (!doc) return;
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
