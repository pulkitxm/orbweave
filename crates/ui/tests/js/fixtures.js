(function (root) {
  'use strict';

  function state() {
    return {
      active_space: 's_home',
      platform: 'macos',
      favorites: [{ id: 'f_mail', url: 'https://mail.example.com', title: 'Mail' }],
      agents: [{ id: 'a_1', name: 'Research agent', color: '#22a06b', status: 'Reading pricing' }],
      spaces: [
        {
          id: 's_home',
          name: 'Home',
          icon: 'H',
          theme: { color: '#7c6cf2', accent: '#f26c9c' },
          active_tab: 't_docs',
          pinned: [
            { type: 'tab', id: 't_docs', url: 'https://docs.example.com/guide', pinned_url: 'https://docs.example.com/', title: 'Docs' },
            {
              type: 'folder',
              id: 'f_work',
              name: 'Work',
              collapsed: false,
              children: [
                { type: 'tab', id: 't_board', url: 'https://board.example.com', title: 'Board' },
                { type: 'folder', id: 'f_inner', name: 'Inner', collapsed: true, children: [{ type: 'tab', id: 't_hidden', url: 'https://h.example.com', title: 'Hidden' }] },
              ],
            },
          ],
          today: [
            { type: 'tab', id: 't_news', url: 'https://news.example.com', title: 'News' },
            { type: 'tab', id: 't_agent', url: 'https://shop.example.com', title: 'Shop', owner: 'a_1', background: true },
          ],
        },
        { id: 's_work', name: 'Work', icon: 'W', theme: { color: '#2f9e8f' }, pinned: [], today: [] },
      ],
      tabs: {
        t_docs: { id: 't_docs', title: 'Docs', url: 'https://docs.example.com/guide', loading: true, progress: 0.4 },
        t_news: { id: 't_news', title: 'News', url: 'https://news.example.com', audible: true, sleeping: false },
        t_board: { id: 't_board', title: 'Board', url: 'https://board.example.com', sleeping: true },
      },
      settings: {
        appearance: { sidebar_width: 260 },
        general: { default_search: 'ddg' },
        search_engines: [
          { keyword: 'ddg', name: 'DuckDuckGo', url: 'https://duckduckgo.com/?q=%s' },
          { keyword: 'cr', name: 'Crates', url: 'https://crates.io/search?q=%s' },
          { keyword: 'wk', name: 'Work wiki', url: 'https://wiki.example.com/?s=%s', space: 's_work' },
        ],
      },
    };
  }

  function fakeContainer() {
    const children = [];
    const container = {
      get firstChild() {
        return children[0] || null;
      },
      make(key) {
        const node = {
          key,
          parentNode: null,
          get nextSibling() {
            const i = children.indexOf(node);
            return i === -1 ? null : children[i + 1] || null;
          },
          remove() {
            const i = children.indexOf(node);
            if (i !== -1) children.splice(i, 1);
            node.parentNode = null;
          },
        };
        return node;
      },
      insertBefore(node, ref) {
        const existing = children.indexOf(node);
        if (existing !== -1) children.splice(existing, 1);
        const at = ref ? children.indexOf(ref) : -1;
        if (at === -1) children.push(node);
        else children.splice(at, 0, node);
        node.parentNode = container;
      },
      appendChild(node) {
        container.insertBefore(node, null);
      },
      keys() {
        return children.map((c) => c.key);
      },
    };
    return container;
  }

  root.Fixtures = { state, fakeContainer };
})(globalThis);
