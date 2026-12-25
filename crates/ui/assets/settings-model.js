(function (root) {
  'use strict';

  const toggle = (key, label, hint) => ({ key, label, hint: hint || '', type: 'toggle' });
  const number = (key, label, min, max, unit, hint) => ({ key, label, hint: hint || '', type: 'number', min, max, unit: unit || '' });
  const select = (key, label, options, hint) => ({ key, label, hint: hint || '', type: 'select', options });
  const text = (key, label, placeholder, hint) => ({ key, label, hint: hint || '', type: 'text', placeholder: placeholder || '' });
  const option = (value, label) => ({ value, label });

  const SECTIONS = [
    {
      id: 'general',
      title: 'General',
      icon: 'gear',
      fields: [
        { key: 'general.default_search', label: 'Search engine', hint: 'Used by the command bar for plain text.', type: 'engine' },
        toggle('general.restore_session', 'Restore tabs on launch'),
        toggle('general.auto_peek', 'Open links from pinned tabs in peek', 'Links to other sites open over the pinned tab.'),
        toggle('general.system_context_menu', 'Use the system right-click menu', 'Show the web engine menu instead of the orbweave menu. Shift and right-click always shows it.'),
        text('general.new_tab_url', 'New tab page', 'Command bar'),
        toggle('general.ask_where_to_save', 'Ask where to save downloads'),
        toggle('general.spell_check', 'Check spelling as you type'),
        text('general.downloads_dir', 'Downloads folder', 'System Downloads folder'),
      ],
    },
    {
      id: 'appearance',
      title: 'Appearance',
      icon: 'palette',
      fields: [
        select('appearance.sidebar_side', 'Sidebar position', [option('left', 'Left'), option('right', 'Right')]),
        number('appearance.sidebar_width', 'Sidebar width', 200, 400, 'px'),
        toggle('appearance.sidebar_hidden', 'Hide sidebar', 'Show it again with the sidebar shortcut.'),
        toggle('appearance.show_url_bar', 'Show address in sidebar'),
        select('appearance.motion', 'Animations', [option('system', 'Match system'), option('full', 'Full'), option('reduced', 'Reduced'), option('off', 'Off')], 'Reduced keeps fades and drops movement; off removes every animation.'),
      ],
    },
    {
      id: 'tabs',
      title: 'Tabs',
      icon: 'tabs',
      fields: [
        toggle('tabs.sleep_enabled', 'Put inactive tabs to sleep'),
        number('tabs.sleep_after_minutes', 'Sleep after', 1, 720, 'min'),
        number('tabs.max_awake_tabs', 'Most awake tabs', 1, 100),
        toggle('tabs.never_sleep_audible', 'Keep tabs playing audio awake'),
        toggle('tabs.never_sleep_pinned', 'Keep pinned tabs awake'),
        toggle('tabs.archive_enabled', 'Archive idle Today tabs'),
        select('tabs.archive_after_hours', 'Archive after', [option(12, '12 hours'), option(24, '24 hours'), option(168, '7 days'), option(720, '30 days')]),
        number('tabs.archive_keep_days', 'Keep archive for', 1, 365, 'days'),
        toggle('tabs.lazy_restore', 'Load restored tabs when opened'),
      ],
    },
    {
      id: 'privacy',
      title: 'Privacy',
      icon: 'shield',
      fields: [
        toggle('privacy.https_upgrade', 'Upgrade to HTTPS'),
        toggle('privacy.block_trackers', 'Block trackers and ads', 'Shields: EasyList and EasyPrivacy filter lists on every tab.'),
        toggle('privacy.cosmetic_filtering', 'Hide ad placeholders', 'Hide the empty boxes left where ads were blocked.'),
        toggle('privacy.clean_links', 'Remove tracking from links', 'Strip click IDs such as utm_ and fbclid, and skip known tracking redirects.'),
        toggle('privacy.fingerprint_protection', 'Block fingerprinting', 'Give each site slightly different canvas, WebGL and audio readouts so they cannot track you across sites.'),
        toggle('privacy.global_privacy_control', 'Send Global Privacy Control', 'Tell sites not to sell or share your data.'),
        toggle('privacy.trim_referrer', 'Trim the referrer', 'Tell other sites which site you came from, never the full address.'),
        toggle('privacy.block_third_party_cookies', 'Block third-party cookies', 'Stop sites embedded in a page from tracking you with cookies. Always on in macOS.'),
        toggle('privacy.safe_browsing', 'Warn about dangerous sites', 'Show a warning before a reported phishing or malware site opens. macOS only.'),
        toggle('privacy.record_history', 'Record history'),
        toggle('privacy.clear_history_on_exit', 'Clear history on quit'),
      ],
    },
    {
      id: 'passwords',
      title: 'Passwords',
      icon: 'key',
      fields: [
        toggle('page.save_passwords', 'Offer to save passwords', 'Ask after you sign in to a site with a login that is not saved.'),
        toggle('page.autofill_passwords', 'Fill saved passwords', 'Offer your saved logins on sign-in pages.'),
      ],
    },
    {
      id: 'autofill',
      title: 'Addresses and cards',
      icon: 'location',
      fields: [
        toggle('page.autofill_addresses', 'Fill saved addresses', 'Offer your addresses in forms that ask for one.'),
        toggle('page.autofill_cards', 'Fill saved cards', 'Offer your cards on secure payment pages. You always type the security code.'),
      ],
    },
    {
      id: 'agents',
      title: 'Agents',
      icon: 'agent',
      fields: [
        toggle('agents.enabled', 'Allow agents', 'Agents connect through the CLI, MCP or HTTP.'),
        select('agents.default_access', 'Default access', [option('full', 'Full'), option('read_only', 'Read only'), option('off', 'Off')]),
        toggle('agents.confirm_sensitive', 'Ask before sensitive actions'),
        toggle('agents.show_activity', 'Show agent activity'),
        toggle('agents.background_tabs', 'Run agent tabs in the background'),
        number('agents.port', 'HTTP port', 0, 65535, '', '0 picks a free port.'),
      ],
    },
    {
      id: 'backups',
      title: 'Backups',
      icon: 'cloud',
      fields: [
        toggle('backup.auto', 'Back up automatically'),
        number('backup.interval_hours', 'Every', 1, 720, 'hours'),
        { key: 'backup.target', label: 'Destination', hint: '', type: 'target' },
        number('backup.keep', 'Keep', 1, 100, 'backups'),
        toggle('backup.include_sessions', 'Include logins and cookies'),
        toggle('backup.include_history', 'Include history'),
        toggle('backup.encrypt', 'Encrypt backups'),
        toggle('backup.sync_settings', 'Sync settings'),
        { key: 'backup.last_backup_ms', label: 'Last backup', hint: '', type: 'time' },
      ],
    },
  ];

  const TARGETS = [
    option('local', 'This Mac'),
    option('icloud', 'iCloud Drive'),
    option('one_drive', 'OneDrive'),
    option('dropbox', 'Dropbox'),
    option('google_drive', 'Google Drive'),
    option('box', 'Box'),
    option('folder', 'Folder'),
  ];

  const CHANNELS = [option('stable', 'Stable'), option('beta', 'Beta'), option('nightly', 'Nightly')];

  const SEARCH_ABOVE = 8;

  const ADDRESS_FIELDS = [
    { key: 'name', label: 'Full name', parts: ['given-name', 'family-name'], mark: ' ' },
    { key: 'organization', label: 'Company' },
    { key: 'street-address', label: 'Street address', parts: ['address-line1', 'address-line2', 'address-line3'], mark: '\n', lines: true },
    { key: 'address-level2', label: 'City' },
    { key: 'address-level1', label: 'State or region' },
    { key: 'postal-code', label: 'Postal code' },
    { key: 'country', label: 'Country', parts: ['country-name'], mark: ' ' },
    { key: 'tel', label: 'Phone' },
    { key: 'email', label: 'Email' },
  ];

  const NAME_DIGITS = 8;

  function get(object, key) {
    return key.split('.').reduce((value, part) => (value == null ? undefined : value[part]), object);
  }

  function field(key) {
    for (const section of SECTIONS) {
      const found = section.fields.find((f) => f.key === key);
      if (found) return found;
    }
    return null;
  }

  function coerce(spec, raw) {
    switch (spec.type) {
      case 'toggle':
        return { ok: true, value: raw === true || raw === 'true' || raw === 'on' };
      case 'number': {
        const n = typeof raw === 'number' ? raw : Number(String(raw).trim());
        if (String(raw).trim() === '' || !isFinite(n)) return { ok: false, error: 'Enter a number' };
        const rounded = Math.round(n);
        if (rounded < spec.min || rounded > spec.max) return { ok: false, error: 'Between ' + spec.min + ' and ' + spec.max };
        return { ok: true, value: rounded };
      }
      case 'select': {
        const match = spec.options.find((o) => String(o.value) === String(raw));
        return match ? { ok: true, value: match.value } : { ok: false, error: 'Unknown choice' };
      }
      case 'text': {
        const value = String(raw == null ? '' : raw).trim();
        return { ok: true, value: value === '' && /dir$|user_agent$/.test(spec.key) ? null : value };
      }
      case 'engine':
        return typeof raw === 'string' && raw ? { ok: true, value: raw } : { ok: false, error: 'Pick an engine' };
      case 'target': {
        if (!raw || typeof raw !== 'object' || !TARGETS.some((t) => t.value === raw.kind)) return { ok: false, error: 'Unknown destination' };
        if (raw.kind === 'folder') {
          const path = String(raw.path || '').trim();
          return path ? { ok: true, value: { kind: 'folder', path } } : { ok: false, error: 'Choose a folder' };
        }
        return { ok: true, value: { kind: raw.kind } };
      }
      default:
        return { ok: false, error: 'Read only' };
    }
  }

  function command(key, value) {
    return { command: 'settings.set', args: { key, value } };
  }

  function relativeTime(ms, now) {
    if (typeof ms !== 'number') return 'Never';
    const seconds = Math.max(0, Math.round((now - ms) / 1000));
    if (seconds < 60) return 'Just now';
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return minutes + ' min ago';
    const hours = Math.round(minutes / 60);
    if (hours < 48) return hours + (hours === 1 ? ' hour ago' : ' hours ago');
    return Math.round(hours / 24) + ' days ago';
  }

  function updateNotes(status) {
    const error = status && status.error ? status.error.message : '';
    const install = (status && status.install) || {};
    const managed = install.self_update === false && install.command;
    const note = managed ? 'Update with: ' + install.command : status && status.available ? status.available.version + ' is available' : '';
    return { error, note };
  }

  function siteName(origin) {
    return String(origin || '').replace(/^https:\/\//, '');
  }

  function lastUsed(ms, now) {
    return typeof ms === 'number' ? 'last used ' + relativeTime(ms, now).toLowerCase() : 'never used';
  }

  function savedLogins(settings, query) {
    const all = get(settings, 'page.vault') || [];
    const searchable = all.length > SEARCH_ABOVE;
    const wanted = searchable ? String(query || '').trim().toLowerCase() : '';
    const logins = all
      .map((entry) => ({ id: entry.id, site: siteName(entry.origin), username: entry.username || '', used: entry.last_used_ms }))
      .filter((login) => (login.site + '\n' + login.username).toLowerCase().includes(wanted))
      .sort((a, b) => compare(a.site, b.site) || compare(a.username, b.username));
    return { total: all.length, searchable, logins };
  }

  function compare(a, b) {
    return a < b ? -1 : a > b ? 1 : 0;
  }

  function newLogin(site, username, password) {
    const origin = site.trim();
    if (!origin) return { ok: false, field: 'site', error: 'Enter the address of the site' };
    if (!password) return { ok: false, field: 'password', error: 'Enter a password' };
    return { ok: true, args: { origin, username: username.trim(), password } };
  }

  function addressValues(fields) {
    const values = {};
    for (const spec of ADDRESS_FIELDS) {
      const parts = (spec.parts || []).map((part) => fields[part]).filter(Boolean);
      values[spec.key] = fields[spec.key] || parts.join(spec.mark);
    }
    return values;
  }

  function savedAddresses(settings) {
    const profiles = get(settings, 'page.profiles') || {};
    return Object.keys(profiles)
      .sort(compare)
      .map((name) => {
        const values = addressValues(profiles[name]);
        const detail = ['name', 'street-address', 'address-level2', 'email'].map((key) => values[key].replace(/\s*\n\s*/g, ', ')).filter(Boolean);
        return { name, values, detail: detail.join(', ') || 'No address yet' };
      });
  }

  function newAddress(settings, title, values, editing) {
    const profiles = get(settings, 'page.profiles') || {};
    const name = title.trim();
    if (!name) return { ok: false, field: 'title', error: 'Give the address a name, such as Home' };
    if (name !== editing && Object.keys(profiles).includes(name)) return { ok: false, field: 'title', error: 'An address with this name is already saved' };
    const fields = Object.assign({}, editing == null ? {} : profiles[editing]);
    const before = addressValues(fields);
    for (const spec of ADDRESS_FIELDS) {
      const value = values[spec.key].trim();
      if (value === before[spec.key].trim()) continue;
      for (const part of spec.parts || []) delete fields[part];
      if (value) fields[spec.key] = value;
      else delete fields[spec.key];
    }
    if (!Object.keys(fields).length) return { ok: false, field: 'name', error: 'Fill in at least one field' };
    return { ok: true, args: { name, fields }, replaces: editing != null && editing !== name ? editing : null };
  }

  function savedCards(settings) {
    return (get(settings, 'page.cards') || []).map((card) => ({
      id: card.id,
      title: 'Card ending in ' + card.last4,
      name: card.name || '',
      expiry: String(card.exp_month).padStart(2, '0') + '/' + card.exp_year,
      used: card.last_used_ms,
    }));
  }

  function newCard(number, name, expiry, editing) {
    const refuse = (field, error) => ({ ok: false, field, error });
    if (!number.trim() && editing == null) return refuse('number', 'Enter the card number');
    if (number.trim() && !/^\d{12,19}$/.test(number.replace(/[\s-]/g, ''))) return refuse('number', 'Enter the card number with digits only');
    if (name.replace(/\D/g, '').length >= NAME_DIGITS) return refuse('name', 'The name cannot hold a number');
    if (!/^\s*(0?[1-9]|1[0-2])\s*\/\s*(\d{2}|\d{4})\s*$/.test(expiry)) return refuse('expiry', 'Enter the expiry date as MM/YYYY');
    const args = { name: name.trim(), expiry: expiry.trim() };
    if (number.trim()) args.cardNumber = number.trim();
    if (editing != null) args.id = editing;
    return { ok: true, args };
  }

  function cardNote(status) {
    return { added: 'Card added', updated: 'Card updated', unchanged: 'This card is already saved' }[status] || '';
  }

  function savedNote(status) {
    return { added: 'Login added', updated: 'Login updated', unchanged: 'This login is already saved' }[status] || '';
  }

  function importNote(counts) {
    return 'Passwords imported: ' + ['added', 'updated', 'unchanged', 'skipped'].map((name) => (counts[name] || 0) + ' ' + name).join(', ');
  }

  function exportNote(result) {
    return result.logins + (result.logins === 1 ? ' login' : ' logins') + ' exported to ' + result.path;
  }

  root.OrbSettingsModel = {
    SECTIONS,
    TARGETS,
    CHANNELS,
    get,
    field,
    coerce,
    command,
    relativeTime,
    updateNotes,
    siteName,
    lastUsed,
    savedLogins,
    newLogin,
    ADDRESS_FIELDS,
    savedAddresses,
    newAddress,
    savedCards,
    newCard,
    cardNote,
    savedNote,
    importNote,
    exportNote,
  };
})(globalThis);
