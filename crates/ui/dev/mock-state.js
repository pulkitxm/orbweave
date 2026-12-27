(function (root) {
  'use strict';

  function icon(letter, from, to, shape) {
    const radius = shape === 'circle' ? 16 : 7;
    const svg =
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">' +
      '<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="' + from + '"/><stop offset="1" stop-color="' + to + '"/></linearGradient></defs>' +
      '<rect width="32" height="32" rx="' + radius + '" fill="url(#g)"/>' +
      '<text x="16" y="21.5" font-family="-apple-system,Helvetica,Arial" font-size="15" font-weight="700" fill="#fff" text-anchor="middle">' + letter + '</text></svg>';
    return 'data:image/svg+xml,' + encodeURIComponent(svg);
  }

  const SITES = {
    mail: { url: 'https://mail.example.com/inbox', title: 'Inbox (4) - Mail', favicon: icon('M', '#ff6b6b', '#e03131') },
    calendar: { url: 'https://calendar.example.com/week', title: 'Calendar - Week of Dec 21', favicon: icon('31', '#4dabf7', '#1c7ed6') },
    chat: { url: 'https://chat.example.com/team', title: 'Team chat', favicon: icon('C', '#b197fc', '#7048e8', 'circle') },
    music: { url: 'https://music.example.com/now', title: 'Lo-fi beats to focus to', favicon: icon('♪', '#ff8787', '#f06595', 'circle') },
    docs: { url: 'https://docs.example.com/roadmap', title: 'Roadmap 2027 - Docs', favicon: icon('D', '#74c0fc', '#4263eb') },
    code: { url: 'https://code.example.com/orbweave/pulls', title: 'Pull requests · orbweave', favicon: icon('{}', '#495057', '#212529') },
    maps: { url: 'https://maps.example.com/@37.77,-122.41', title: 'Maps', favicon: icon('◉', '#69db7c', '#2f9e44', 'circle') },
    notes: { url: 'https://notes.example.com/', title: 'Notes', favicon: icon('N', '#ffd43b', '#f59f00') },
    news: { url: 'https://news.example.com/', title: 'Front page | Tech News', favicon: icon('Y', '#ffa94d', '#f76707') },
    wiki: { url: 'https://wiki.example.org/wiki/Spider_web', title: 'Spider web - Wiki', favicon: icon('W', '#adb5bd', '#495057', 'circle') },
    design: { url: 'https://design.example.com/file/sidebar', title: 'Sidebar v4 - Design', favicon: icon('◆', '#f783ac', '#ae3ec9') },
    shop: { url: 'https://shop.example.com/cart', title: 'Cart (2 items)', favicon: icon('S', '#63e6be', '#0ca678') },
    flights: { url: 'https://flights.example.com/search', title: 'Flights to Lisbon', favicon: icon('✈', '#4dabf7', '#1971c2', 'circle') },
    recipe: { url: 'https://cook.example.com/miso-soup', title: 'Ten minute miso soup', favicon: icon('R', '#ffc078', '#e8590c') },
    paper: { url: 'https://papers.example.org/abs/2412.01234', title: 'Attention is still all you need', favicon: icon('P', '#e599f7', '#9c36b5') },
    blog: { url: 'https://blog.example.dev/rust-ui', title: 'Writing a UI without a framework', favicon: null },
    video: { url: 'https://video.example.com/watch?v=x', title: 'How spiders build orb webs', favicon: icon('▶', '#ff6b6b', '#c92a2a') },
  };

  const LONG = 'Averyveryverylongtitlewithoutanyspacesthatneverendsandkeepsgoingpastthesidebar'.repeat(3);
  const RIGHT_TO_LEFT = '\u05e9\u05dc\u05d5\u05dd \u05e2\u05d5\u05dc\u05dd, \u05d6\u05d5 \u05db\u05d5\u05ea\u05e8\u05ea \u05d0\u05e8\u05d5\u05db\u05d4 \u05de\u05d0\u05d5\u05d3 \u05e9\u05dc \u05dc\u05e9\u05d5\u05e0\u05d9\u05ea (draft 2)';

  let counter = 0;
  function tab(site, extra) {
    counter += 1;
    const s = SITES[site];
    return Object.assign({ type: 'tab', id: 't_' + site + counter, url: s.url, title: s.title, favicon: s.favicon }, extra || {});
  }

  function nest(depth) {
    const inner = depth ? nest(depth - 1) : tab('blog', { title: 'Deepest tab' });
    return { type: 'folder', id: 'f_nest' + depth, name: 'Level ' + depth, collapsed: false, children: [inner] };
  }

  function oneTab() {
    const only = tab('docs');
    return [{ id: 's_personal', name: 'Personal', icon: '', theme: { color: '#7c6cf2' }, active_tab: only.id, pinned: [], today: [only] }];
  }

  function state(options) {
    counter = 0;
    const opts = options || {};
    const docs = tab('docs', { pinned_url: 'https://docs.example.com/' });
    const code = tab('code', { pinned_url: SITES.code.url });
    const design = tab('design', { pinned_url: SITES.design.url });
    const wiki = tab('wiki', { pinned_url: SITES.wiki.url });
    const paper = tab('paper', { pinned_url: SITES.paper.url });
    const notes = tab('notes', { pinned_url: SITES.notes.url });
    const news = tab('news');
    const video = tab('video');
    const flights = tab('flights', { owner: 'a_trip', background: true });
    const shop = tab('shop', { owner: 'a_trip', background: true });
    const recipe = tab('recipe');
    const blog = tab('blog');
    const music = tab('music');
    const today = [video, flights, shop, news, recipe, blog, music];
    if (opts.awkward) {
      today.splice(1, 0, tab('news', { title: LONG }), tab('wiki', { title: RIGHT_TO_LEFT }), tab('blog', { title: '\u{1f577}\ufe0f Emoji first' }), tab('paper', { favicon: 'data:image/png,broken' }));
      today.push({ type: 'folder', id: 'f_long', name: LONG, collapsed: false, children: [nest(8)] });
    }
    if (opts.many) {
      for (let i = 0; i < opts.many; i += 1) today.push(tab(['news', 'wiki', 'blog', 'paper', 'recipe'][i % 5], { title: 'Background reading #' + (i + 1) }));
    }
    const spaces = opts.single ? oneTab() : [
      {
        id: 's_personal',
        name: 'Personal',
        icon: '✦',
        theme: { color: '#7c6cf2', accent: '#f26c9c' },
        active_tab: docs.id,
        site_permissions: { 'https://docs.example.com': { camera: true, notifications: false }, 'https://maps.example.com': { geolocation: true } },
        pinned: [
          docs,
          code,
          { type: 'folder', id: 'f_research', name: 'Research', collapsed: false, children: [wiki, paper, { type: 'folder', id: 'f_old', name: 'Archive', collapsed: true, children: [tab('blog')] }] },
          { type: 'folder', id: 'f_design', name: 'Design', collapsed: true, children: [design, tab('maps')] },
          notes,
        ],
        today,
      },
      { id: 's_work', name: 'Work', icon: '●', theme: { color: '#2f9e8f', accent: '#5ab0f0' }, active_tab: null, pinned: [tab('calendar')], today: [tab('chat'), tab('mail')] },
      { id: 's_trip', name: 'Lisbon trip', icon: '☀', theme: { color: '#f08c00', accent: '#e8590c' }, active_tab: null, pinned: [], today: [tab('flights'), tab('maps')] },
    ];
    for (let i = spaces.length; i < opts.spaces; i += 1) {
      const icon = ['', '\u{1f1ee}\u{1f1f3}', '\u2605', '\u{1f469}\u200d\u{1f4bb}'][i % 4];
      spaces.push({ id: 's_extra' + i, name: 'Space ' + (i + 1), icon, theme: { color: '#2f9e8f' }, active_tab: null, pinned: [], today: [tab('mail')] });
    }
    const tabs = {};
    tabs[docs.id] = { id: docs.id, url: docs.url, title: docs.title, loading: false, progress: 1, can_go_back: true, can_go_forward: false };
    tabs[news.id] = { id: news.id, loading: true, progress: 0.55 };
    tabs[shop.id] = { id: shop.id, owner: 'a_trip', loading: true };
    tabs[music.id] = { id: music.id, audible: true };
    tabs[video.id] = { id: video.id, audible: true, muted: true };
    tabs[recipe.id] = { id: recipe.id, sleeping: true, state: 'asleep' };
    tabs[blog.id] = { id: blog.id, sleeping: true, state: 'asleep' };
    tabs[paper.id] = { id: paper.id, sleeping: true };
    const favorites = ['mail', 'calendar', 'chat', 'music', 'maps', 'notes', 'shop', 'news'].map((site, i) => ({
      id: 'fav_' + site,
      url: SITES[site].url,
      title: SITES[site].title,
      favicon: SITES[site].favicon,
      tab_id: i < 3 ? 'ft_' + site : null,
      badge: site === 'mail' ? 4 : null,
    }));
    const agents = [{ id: 'a_trip', name: 'Trip planner', tabs: [flights.id, shop.id], current: shop.id }];
    for (let i = 1; i < opts.agents; i += 1) agents.push({ id: 'a_' + i, name: i === 1 ? LONG : 'Helper ' + i, tabs: [], current: i === 1 ? docs.id : null, status: i === 1 ? 'Reading ' + LONG : '' });
    const active = spaces[0].active_tab;
    return {
      platform: opts.platform || 'macos',
      active_space: 's_personal',
      spaces,
      favorites,
      tabs,
      agents,
      prompts: opts.prompts
        ? [
            { id: 'p1', tab: docs.id, kind: 'permission', origin: 'https://docs.example.com', message: 'camera', label: 'Camera', asker: 'page', keeps: true },
            { id: 'p2', tab: docs.id, kind: 'confirm', origin: 'https://docs.example.com', message: 'Discard the draft you started?' },
            { id: 'p3', agent: 'a_trip', kind: 'approval', summary: 'submit the form on ' + (opts.awkward ? LONG : 'flights.example.com'), detail: 'click @e4 ' + LONG },
            { id: 'p4', agent: 'a_trip', kind: 'question', summary: 'Which fare should I take?', options: ['The cheapest fare that still includes one checked bag', opts.awkward ? LONG : 'Flexible'] },
            { id: 'p5', agent: 'a_trip', kind: 'question', summary: 'What is the booking name?' },
            { id: 'p6', tab: docs.id, kind: 'save_password', origin: 'https://docs.example.com', username: 'ada@example.com' },
          ]
        : [],
      downloads: [
        { download: 'd1', name: 'orbweave-0.1.0-arm64.dmg', state: 'in_progress', received: 31457280, total: 52428800, started_ms: Date.now() - 60000 },
        { download: 'd2', name: 'quarterly-report-for-the-board-final.pdf', state: 'done', received: 2411724, total: 2411724 },
        { download: 'd3', name: 'dataset.zip', state: 'failed', error: 'Network error', received: 0 },
      ],
      find: {},
      update: { pill: opts.update ? { label: 'Update ready, relaunch', tone: 'amber', command: 'update.restart' } : null },
      archive: [
        { entry: 'a1', title: 'Ten minute miso soup', url: SITES.recipe.url, space: 's_personal', archived_ms: Date.now() - 86400000 },
        { entry: 'a2', title: 'Flights to Lisbon', url: SITES.flights.url, space: 's_trip', archived_ms: Date.now() - 4 * 86400000 },
      ],
      window: { id: 1, kind: 'main', active_tab: active, shown: [active], peek: null, peek_mode: 'panel', focused: true, fullscreen: false },
      settings: {
        general: { default_search: 'ddg', restore_session: true, new_tab_url: '', downloads_dir: null, ask_where_to_save: false },
        tabs: { sleep_enabled: true, sleep_after_minutes: 15, max_awake_tabs: 10, never_sleep_audible: true, never_sleep_pinned: false, archive_enabled: true, archive_after_hours: 12, archive_keep_days: 30, lazy_restore: true },
        appearance: {
          sidebar_side: opts.right ? 'right' : 'left',
          sidebar_width: opts.width || 240,
          sidebar_hidden: !!opts.hidden,
          show_url_bar: true,
          motion: opts.motion || 'system',
        },
        privacy: { https_upgrade: true, block_trackers: true, global_privacy_control: true, clean_links: true, fingerprint_protection: true, record_history: true, clear_history_on_exit: false, cosmetic_filtering: true, filter_update_hours: 24, shields_off: [], filter_lists: [{ name: "easylist", url: "https://easylist.to/easylist/easylist.txt", enabled: true }, { name: "easyprivacy", url: "https://easylist.to/easylist/easyprivacy.txt", enabled: true }] },
        agents: { enabled: true, port: 0, default_access: 'full', confirm_sensitive: true, show_activity: true, background_tabs: true },
        backup: { auto: true, interval_hours: 24, target: { kind: 'icloud' }, keep: 10, include_sessions: true, include_history: true, encrypt: true, sync_settings: false, last_backup_ms: Date.now() - 3 * 3600 * 1000 },
        search_engines: [
          { keyword: 'ddg', name: 'DuckDuckGo', url: 'https://duckduckgo.com/?q=%s' },
          { keyword: 'g', name: 'Google', url: 'https://www.google.com/search?q=%s' },
          { keyword: 'k', name: 'Kagi', url: 'https://kagi.com/search?q=%s' },
          { keyword: 'w', name: 'Wikipedia', url: 'https://en.wikipedia.org/w/index.php?search=%s' },
        ],
        boosts: [],
      },
    };
  }

  function complete(settings) {
    for (const { key, default: value } of (root.OrbSettingsFields ?? []).flatMap((section) => section.fields)) {
      const [group, name] = key.split('.');
      settings[group] ??= {};
      settings[group][name] ??= value;
    }
  }

  function filled(opts) {
    const made = state(opts);
    complete(made.settings);
    return made;
  }

  root.MockState = { state: filled, SITES };
})(globalThis);
