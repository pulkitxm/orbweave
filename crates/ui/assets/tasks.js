(function (root) {
  'use strict';

  const doc = root.document;
  const Icons = root.OrbIcons;
  const Format = root.OrbFormat;
  const bridge = root.orbweave;

  const REFRESH = 2000;
  const MISSING = 'Not measured';
  const COLUMNS = [
    { key: 'title', title: 'Tab', first: 'ascending' },
    { key: 'space', title: 'Space', first: 'ascending' },
    { key: 'state', title: 'State', first: 'ascending' },
    { key: 'memory', title: 'Memory', first: 'descending', number: true },
    { key: 'cpu', title: 'CPU', first: 'descending', number: true },
  ];

  const view = { state: null, tabs: null, usage: new Map(), pending: new Set(), rows: new Map(), heads: new Map(), sort: { key: 'title', order: 'ascending' }, timer: 0, frame: 0, last: -Infinity, seq: 0 };

  function amount(value) {
    return typeof value === 'number' && isFinite(value) && value >= 0 ? value : null;
  }

  function usageOf(metrics, before, now) {
    const spent = amount(metrics && metrics.cpu_ms);
    const known = spent != null && before && before.spent != null && spent >= before.spent && now > before.at;
    return { memory: amount(metrics && metrics.memory_bytes), cpu: known ? ((spent - before.spent) / (now - before.at)) * 100 : null, spent, at: now };
  }

  function builtIn(tab) {
    return /^(orbweave|about):/i.test(tab.url || '');
  }

  function measurable(tab) {
    return !tab.sleeping && !builtIn(tab);
  }

  function rowsOf(tabs, spaces, usage) {
    const names = new Map((spaces || []).map((s) => [s.id, s.name]));
    return (tabs || []).map((tab) => {
      const used = (!tab.sleeping && usage.get(tab.tab)) || {};
      return {
        id: tab.tab,
        title: Format.displayTitle(tab),
        detail: (builtIn(tab) ? 'Built-in page' : Format.displayUrl(tab.url)) + (tab.owner ? ', opened by ' + tab.owner : ''),
        space: names.get(tab.space) || '',
        state: tab.sleeping ? 'Asleep' : 'Awake',
        memory: amount(used.memory),
        cpu: amount(used.cpu),
      };
    });
  }

  function compare(a, b) {
    return typeof a === 'number' ? a - b : a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' });
  }

  function sorted(rows, sort) {
    const direction = sort.order === 'descending' ? -1 : 1;
    return rows.slice().sort((a, b) => {
      const [x, y] = [a[sort.key], b[sort.key]];
      if (x == null || y == null) return (x == null) - (y == null) || compare(a.title, b.title) || compare(a.id, b.id);
      return compare(x, y) * direction || compare(a.title, b.title) || compare(a.id, b.id);
    });
  }

  function nextSort(sort, key) {
    if (sort.key === key) return { key, order: sort.order === 'ascending' ? 'descending' : 'ascending' };
    return { key, order: COLUMNS.find((c) => c.key === key).first };
  }

  function memoryText(value) {
    return value == null ? MISSING : Format.bytes(value);
  }

  function cpuText(value) {
    return value == null ? MISSING : value.toFixed(1) + '%';
  }

  function delay(last, now) {
    return Math.max(0, last + REFRESH - now);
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

  function setText(node, text) {
    if (node.textContent !== text) node.textContent = text;
  }

  function visible() {
    return doc.visibilityState === 'visible';
  }

  function schedule() {
    root.clearTimeout(view.timer);
    view.timer = visible() ? root.setTimeout(refresh, delay(view.last, root.performance.now())) : 0;
  }

  function refresh() {
    if (!visible()) return;
    view.last = root.performance.now();
    const seq = (view.seq += 1);
    bridge
      .invoke('tabs.list', { scope: 'all' })
      .then((value) => {
        if (seq !== view.seq) return;
        view.tabs = (value && value.tabs) || [];
        const open = new Set(view.tabs.map((tab) => tab.tab));
        for (const id of view.usage.keys()) if (!open.has(id)) view.usage.delete(id);
        view.tabs.filter((tab) => tab.sleeping).forEach((tab) => view.pending.delete(tab.tab));
        view.tabs.filter(measurable).forEach(measure);
        render();
      })
      .catch((error) => {
        if (seq === view.seq) renderError(error);
      })
      .then(() => {
        if (seq === view.seq) schedule();
      });
  }

  function measure(tab) {
    const id = tab.tab;
    if (view.pending.has(id)) return;
    view.pending.add(id);
    bridge
      .invoke('perf.metrics', { tab: id })
      .catch(() => null)
      .then((metrics) => {
        view.pending.delete(id);
        view.usage.set(id, usageOf(metrics, view.usage.get(id), root.performance.now()));
        renderSoon();
      });
  }

  function renderSoon() {
    if (view.frame || !visible()) return;
    view.frame = root.requestAnimationFrame(() => {
      view.frame = 0;
      render();
    });
  }

  function sleep(row) {
    bridge
      .invoke('tab.sleep', { tab: row.id })
      .then(() => {
        view.seq += 1;
        view.tabs = view.tabs.map((tab) => (tab.tab === row.id ? Object.assign({}, tab, { sleeping: true }) : tab));
        view.usage.delete(row.id);
        settle(row.title + ' is asleep', row.id);
      })
      .catch(failed);
  }

  function close(row) {
    const order = Array.from(view.body.children).map((node) => node.dataset.tab);
    const at = order.indexOf(row.id);
    bridge
      .invoke('tab.close', { tab: row.id })
      .then(() => {
        view.seq += 1;
        view.tabs = view.tabs.filter((tab) => tab.tab !== row.id);
        view.usage.delete(row.id);
        settle(row.title + ' is closed', order[at + 1] || order[at - 1]);
      })
      .catch(failed);
  }

  function settle(message, neighbour) {
    Format.tell(view.status, message);
    render();
    if (doc.activeElement === doc.body || doc.activeElement.hidden) {
      const cells = view.rows.get(neighbour);
      (cells ? cells.close : view.heads.get(view.sort.key).button).focus();
    }
    schedule();
  }

  function failed(error) {
    Format.tell(view.status, (error && error.message) || 'That did not work');
  }

  function rowNode(id) {
    const cells = {
      title: h('span', { class: 'item-title', dir: 'auto' }),
      detail: h('span', { class: 'item-sub' }),
      space: h('td'),
      state: h('td'),
      memory: h('td'),
      cpu: h('td'),
      row: null,
    };
    cells.sleep = h('button', { class: 'btn small', type: 'button', text: 'Sleep', onclick: () => sleep(cells.row) });
    cells.close = h('button', { class: 'btn small', type: 'button', text: 'Close', onclick: () => close(cells.row) });
    cells.node = h('tr', { 'data-tab': id }, [
      h('th', { scope: 'row' }, [h('span', { class: 'item-main' }, [cells.title, cells.detail])]),
      cells.space,
      cells.state,
      cells.memory,
      cells.cpu,
      h('td', {}, [h('span', { class: 'row-actions' }, [cells.sleep, cells.close])]),
    ]);
    return cells;
  }

  function updateRow(cells, row) {
    cells.row = row;
    cells.node.dataset.state = row.state.toLowerCase();
    setText(cells.title, row.title);
    cells.title.title = row.title;
    setText(cells.detail, row.detail);
    setText(cells.space, row.space);
    setText(cells.state, row.state);
    setText(cells.memory, memoryText(row.memory));
    setText(cells.cpu, cpuText(row.cpu));
    cells.memory.className = row.memory == null ? 'number missing' : 'number';
    cells.cpu.className = row.cpu == null ? 'number missing' : 'number';
    cells.sleep.setAttribute('aria-label', 'Sleep ' + row.title);
    cells.close.setAttribute('aria-label', 'Close ' + row.title);
    cells.sleep.hidden = row.state === 'Asleep' || row.id === (view.state && view.state.page_tab);
  }

  function render() {
    if (!view.tabs) return;
    const rows = sorted(rowsOf(view.tabs, view.state && view.state.spaces, view.usage), view.sort);
    const awake = rows.filter((row) => row.state === 'Awake').length;
    const measured = rows.some((row) => row.memory != null);
    setText(view.summary, rows.length + (rows.length === 1 ? ' tab, ' : ' tabs, ') + awake + ' awake.' + (measured ? ' Memory and CPU are for the process behind each page. Pages of one site can share a process.' : ''));
    const open = new Set(rows.map((row) => row.id));
    for (const [id, cells] of view.rows) {
      if (open.has(id)) continue;
      cells.node.remove();
      view.rows.delete(id);
    }
    const focused = doc.activeElement;
    rows.forEach((row, index) => {
      if (!view.rows.has(row.id)) view.rows.set(row.id, rowNode(row.id));
      const cells = view.rows.get(row.id);
      updateRow(cells, row);
      cells.memory.hidden = cells.cpu.hidden = !measured;
      if (view.body.children[index] !== cells.node) view.body.insertBefore(cells.node, view.body.children[index] || null);
    });
    if (focused !== doc.activeElement && view.body.contains(focused)) focused.focus();
    for (const [key, head] of view.heads) {
      if (key === view.sort.key) head.cell.setAttribute('aria-sort', view.sort.order);
      else head.cell.removeAttribute('aria-sort');
      head.icon.setAttribute('href', view.sort.order === 'ascending' ? '#i-up' : '#i-down');
      if (key === 'memory' || key === 'cpu') head.cell.hidden = !measured;
    }
    view.table.hidden = !rows.length;
    view.notice.replaceChildren(...(rows.length ? [] : [h('div', { class: 'empty' }, [h('b', { text: 'No open tabs' }), h('span', { text: 'Tabs you open show up here.' })])]));
  }

  function renderError(error) {
    view.table.hidden = true;
    setText(view.summary, '');
    view.notice.replaceChildren(h('div', { class: 'empty' }, [h('b', { text: 'The tabs did not load' }), h('span', { text: (error && error.message) || 'They are tried again every few seconds.' })]));
  }

  function headCell(column) {
    const button = h('button', { class: 'sort', type: 'button', text: column.title, icon: 'up' });
    button.addEventListener('click', () => {
      view.sort = nextSort(view.sort, column.key);
      render();
    });
    const cell = h('th', { scope: 'col', class: column.number ? 'number' : null }, [button]);
    view.heads.set(column.key, { cell, button, icon: button.querySelector('use') });
    return cell;
  }

  function build() {
    Icons.install(doc);
    view.summary = h('p', { class: 'summary tabular' });
    view.status = h('div', { class: 'status', role: 'status', 'aria-live': 'polite' });
    view.body = h('tbody');
    const head = h('tr', {}, COLUMNS.map(headCell).concat(h('th', { scope: 'col' }, [h('span', { class: 'visually-hidden', text: 'Actions' })])));
    view.table = h('div', { class: 'table', hidden: true }, [h('table', { 'aria-labelledby': 'title' }, [h('thead', {}, [head]), view.body])]);
    view.notice = h('div');
    doc.body.appendChild(h('main', { class: 'column', id: 'main' }, [h('h1', { id: 'title', text: 'Task manager' }), view.summary, view.status, view.table, view.notice]));
    doc.addEventListener('visibilitychange', schedule);
  }

  function start() {
    const applyMotion = root.OrbTheme.watchMotion(doc, () => (view.state && view.state.settings.appearance.motion) || 'system');
    applyMotion();
    build();
    bridge.on('state', (message) => {
      view.state = message.state;
      applyMotion();
      if (visible()) render();
    });
    bridge.send({ type: 'ready' });
    schedule();
  }

  root.OrbTasksPage = { REFRESH, usageOf, measurable, rowsOf, sorted, nextSort, memoryText, cpuText, delay };

  if (!doc) return;
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', start);
  else start();
})(globalThis);
