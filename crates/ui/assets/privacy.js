(function (root) {
  'use strict';

  const SPANS = [
    { value: '1h', label: 'Last hour', from: 'from the last hour' },
    { value: '1d', label: 'Last 24 hours', from: 'from the last 24 hours' },
    { value: '7d', label: 'Last 7 days', from: 'from the last 7 days' },
    { value: '4w', label: 'Last 4 weeks', from: 'from the last 4 weeks' },
    { value: '', label: 'All time', from: '' },
  ];
  const KINDS = [
    { id: 'history', label: 'History', types: ['history'], loses: 'forgets the pages you visited' },
    { id: 'archive', label: 'Closed tabs', types: ['archive'], loses: 'empties the archive of closed tabs' },
    { id: 'cookies', label: 'Cookies and site data', types: ['cookies', 'storage'], loses: 'signs you out of sites' },
    { id: 'cache', label: 'Cache', types: ['cache'], loses: 'makes sites load slower the next time' },
    { id: 'permissions', label: 'Site permissions', types: ['permissions'], loses: 'makes sites ask again for the camera and the like' },
  ];
  const TYPE_NAMES = { history: 'history', archive: 'closed tabs', cookies: 'cookies', storage: 'site data', cache: 'cache', permissions: 'site permissions' };
  const STAYS = 'saved passwords, favorites, downloads and open tabs stay';
  const EVERY_SPACE = '*';
  const COMMON = ['camera', 'microphone', 'geolocation', 'notifications'];
  const NAMES = { geolocation: 'Location', device_info: 'Device information' };
  const ICONS = { camera: 'camera', microphone: 'mic', geolocation: 'location', notifications: 'bell' };
  const ANSWERS = [
    { value: 'ask', label: 'Ask each time' },
    { value: 'allow', label: 'Allow every time' },
    { value: 'block', label: 'Block' },
  ];

  function join(words) {
    return words.length < 2 ? words.join('') : words.slice(0, -1).join(', ') + ' and ' + words[words.length - 1];
  }

  function sentence(text) {
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  function firstChoice(space) {
    return { since: SPANS[0].value, kinds: ['history'], space };
  }

  function chosen(choice) {
    return KINDS.filter((kind) => choice.kinds.includes(kind.id));
  }

  function typesOf(choice) {
    return chosen(choice).flatMap((kind) => kind.types);
  }

  function goesFurther(choice, whole) {
    return choice.since ? typesOf(choice).filter((type) => whole.includes(type)) : [];
  }

  function consequence(choice, whole) {
    const limited = choice.since && !whole.includes('cookies') ? ' you used in that time' : '';
    const loses = chosen(choice).map((kind) => kind.loses + (kind.id === 'cookies' ? limited : ''));
    return loses.length ? 'This ' + join(loses) + '; ' + STAYS + '.' : 'Choose what to clear.';
  }

  function warning(choice, whole) {
    const names = goesFurther(choice, whole).map((type) => TYPE_NAMES[type]);
    return names.length ? sentence(join(names)) + ' cannot be limited in time here, so older ones are cleared too.' : '';
  }

  function request(choice, whole) {
    const args = { types: typesOf(choice) };
    if (choice.since) args.since = choice.since;
    if (goesFurther(choice, whole).length) args.evenOlder = true;
    if (choice.space === EVERY_SPACE) args.everySpace = true;
    else args.space = choice.space;
    return args;
  }

  function finished(result, choice, place) {
    const older = result.older || [];
    const span = SPANS.find((one) => one.value === choice.since);
    const limited = result.types.filter((type) => !older.includes(type)).map((type) => TYPE_NAMES[type]);
    const parts = [];
    if (limited.length) parts.push(join(limited) + (span.from ? ' ' + span.from : ''));
    if (older.length) parts.push('all ' + join(older.map((type) => TYPE_NAMES[type])));
    return 'Cleared ' + parts.join(', and ') + ' in ' + place;
  }

  function permissionName(kind) {
    return NAMES[kind] || sentence(kind.replace(/[_-]/g, ' '));
  }

  function permissionIcon(kind) {
    return ICONS[kind] || 'key';
  }

  function secureOrigin(url) {
    const match = /^(https?):\/\/([^/?#]*)/i.exec(String(url || ''));
    if (!match) return '';
    const scheme = match[1].toLowerCase();
    const host = match[2].slice(match[2].lastIndexOf('@') + 1).toLowerCase().replace(scheme === 'https' ? /:443$/ : /:80$/, '');
    const name = host.replace(/:\d+$/, '');
    const local = /^(localhost|.+\.localhost|\[::1\]|127\.\d{1,3}\.\d{1,3}\.\d{1,3})$/.test(name);
    return name && (scheme === 'https' || local) ? scheme + '://' + host : '';
  }

  function answerWord(allow) {
    return allow == null ? 'ask' : allow ? 'allow' : 'block';
  }

  function answersFor(space, origin) {
    const kept = ((space && space.site_permissions) || {})[origin] || {};
    const kinds = COMMON.concat(Object.keys(kept).filter((kind) => !COMMON.includes(kind)));
    return kinds.map((kind) => ({ kind, answer: answerWord(kept[kind]) }));
  }

  function keptAnswers(spaces) {
    return spaces.flatMap((space) =>
      Object.keys(space.site_permissions || {}).flatMap((site) =>
        Object.keys(space.site_permissions[site]).map((kind) => ({ site, space: space.id, spaceName: space.name, kind, answer: answerWord(space.site_permissions[site][kind]) })),
      ),
    );
  }

  root.OrbPrivacy = { SPANS, KINDS, ANSWERS, EVERY_SPACE, firstChoice, typesOf, consequence, warning, request, finished, permissionName, permissionIcon, secureOrigin, answersFor, keptAnswers };
})(globalThis);
