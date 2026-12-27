(function () {
  'use strict';
  const G = globalThis.OrbGesture;
  const Th = globalThis.OrbTheme;
  const Fm = globalThis.OrbFormat;
  const S = globalThis.OrbSettingsModel;

  test('site keys match the browser for Shields', () => {
    eq(Fm.siteKey('https://www.Example.com:8443/a?b#c'), 'example.com');
    eq(Fm.siteKey('http://user:pw@shop.test/'), 'shop.test');
    eq(Fm.siteKey('http://[::1]:8080/'), '[::1]');
    eq(Fm.siteKey('orbweave://settings'), '');
    eq(Fm.siteKey('about:blank'), '');
  });

  test('swipe fires once per gesture past the threshold', () => {
    const swipe = G.createSwipe({ threshold: 100, idle: 200 });
    eq(swipe.feed(40, 0, 0), 0);
    eq(swipe.progress(), 0.4);
    eq(swipe.feed(70, 0, 10), 1);
    eq(swipe.feed(200, 0, 20), 0);
    eq(swipe.feed(-120, 0, 500), -1);
  });

  test('vertical scrolling cancels a swipe', () => {
    const swipe = G.createSwipe({ threshold: 100, idle: 200 });
    eq(swipe.feed(5, 40, 0), 0);
    eq(swipe.feed(150, 0, 10), 0);
  });

  test('neighbor stops at the ends', () => {
    eq(G.neighbor(['a', 'b', 'c'], 'b', 1), 'c');
    eq(G.neighbor(['a', 'b', 'c'], 'a', -1), null);
    eq(G.neighbor(['a'], 'x', 1), null);
  });

  test('theme parses, mixes and sanitizes colors', () => {
    eq(Th.parseHex('#abc'), [170, 187, 204]);
    eq(Th.parseHex('red'), null);
    eq(Th.parseHex('#12345g'), null);
    eq(Th.toHex([300, -2, 16]), '#ff0010');
    eq(Th.safeColor('url(x)', '#000000'), '#000000');
    eq(Th.safeColor('#FFF', '#000000'), '#ffffff');
  });

  test('theme vars carry the Space color and marks that stay visible', () => {
    eq(Th.themeVars({ color: '#7C6CF2' })['--space-color'], '#7c6cf2');
    const looks = [
      ['--space-mark-light', [244, 244, 245], [0, 0, 0], 0.08, 0.1],
      ['--space-mark-dark', [25, 25, 28], [255, 255, 255], 0.12, 0.13],
    ];
    const steps = [0, 51, 102, 153, 204, 255];
    for (const r of steps) for (const g of steps) for (const b of steps) {
      const vars = Th.themeVars({ color: Th.toHex([r, g, b]) });
      for (const [name, surface, ink, tint, fill] of looks) {
        const under = Th.mix(Th.mix(surface, [r, g, b], tint), ink, fill);
        ok(Th.contrast(Th.parseHex(vars[name]), under) >= 3, name + ' for ' + vars['--space-color']);
      }
    }
    eq(Th.themeVars(null)['--space-color'], '#7c6cf2');
    eq(Th.themeVars({ color: 'url(x)' })['--space-color'], '#7c6cf2');
  });

  test('motion follows the setting first and the OS for system', () => {
    eq(Th.motion('system', false), 'full');
    eq(Th.motion('system', true), 'reduce');
    eq(Th.motion(undefined, true), 'reduce');
    eq(Th.motion('full', true), 'full');
    eq(Th.motion('reduced', false), 'reduce');
    eq(Th.motion('off', false), 'off');
    const doc = { documentElement: { dataset: {} } };
    let setting = 'off';
    const apply = Th.watchMotion(doc, () => setting);
    apply();
    eq(doc.documentElement.dataset.motion, 'off');
    eq(Th.animates(doc), false);
    setting = 'full';
    apply();
    eq(doc.documentElement.dataset.motion, 'full');
    eq(Th.animates(doc), true);
  });

  test('url display helpers', () => {
    eq(Fm.hostOf('https://www.example.com/a?b'), 'example.com');
    eq(Fm.hostOf('orbweave://settings'), 'settings');
    eq(Fm.hostOf('about:blank'), 'about:blank');
    eq(Fm.displayUrl('https://user@example.com:8080/'), 'example.com:8080');
    eq(Fm.displayUrl('https://example.com/a/b'), 'example.com/a/b');
    eq(Fm.displayTitle({ title: '  ', url: 'https://x.dev/' }), 'x.dev');
    eq(Fm.displayTitle({ title: '', url: '' }), 'New tab');
  });

  test('the lock shows only for an https page that opened', () => {
    eq(Fm.security('https://a.test/', false), 'secure');
    eq(Fm.security('https://a.test/', true), 'none');
    eq(Fm.security('http://a.test/', false), 'insecure');
    const state = { spaces: [{ id: 's', pinned: [], today: [{ type: 'tab', id: 't', url: 'https://a.test/' }] }], tabs: { t: { failed: true } } };
    eq(OrbTree.findTab(state, 't').failed, true);
    eq(Fm.security('http://localhost:80/', false), 'none');
    eq(Fm.security('orbweave://chrome/start.html', false), 'none');
  });

  test('url detection', () => {
    ok(Fm.looksLikeUrl('example.com'));
    ok(Fm.looksLikeUrl('localhost:3000/x'));
    ok(Fm.looksLikeUrl('10.0.0.1'));
    ok(Fm.looksLikeUrl('https://a.b'));
    ok(!Fm.looksLikeUrl('how to cook'));
    ok(!Fm.looksLikeUrl('javascript:alert(1)'));
    ok(!Fm.looksLikeUrl('hello'));
  });

  test('byte and download captions', () => {
    eq(Fm.bytes(0), '0 B');
    eq(Fm.bytes(1536), '1.50 KB');
    eq(Fm.bytes(250 * 1024 * 1024), '250 MB');
    eq(Fm.bytes(1.24 * 1024 * 1024 * 1024), '1.24 GB');
    eq(Fm.bytes(-1), '');
    eq(Fm.fraction(5, 10), 0.5);
    eq(Fm.fraction(5, 0), null);
    eq(Fm.downloadCaption({ state: 'in_progress', received: 1024, total: 2048 }), '1.00 of 2.00 KB');
    eq(Fm.downloadCaption({ state: 'in_progress', received: 512, total: 2048 }), '512 B of 2.00 KB');
    eq(Fm.downloadCaption({ state: 'in_progress', received: 50, total: 100, started_ms: 0 }, 120000), '2 min left, 50 of 100 B');
    eq(Fm.downloadCaption({ state: 'failed', error: 'Disk full' }), 'Disk full');
    eq(Fm.downloadCaption({ state: 'done', total: 2048 }), '2.00 KB');
    eq(Fm.initials('research agent'), 'RA');
    eq(Fm.initials(''), '?');
  });

  test('names truncate in the middle and keep their extension', () => {
    eq(Fm.middle('short.pdf', 20), 'short.pdf');
    const cut = Fm.middle('a-very-long-report-name-for-the-quarter.pdf', 20);
    eq(cut.length, 20);
    ok(cut.endsWith('ter.pdf'));
    ok(cut.includes('\u2026'));
  });

  test('counts and times round for reading', () => {
    eq(Fm.count(999), '999');
    eq(Fm.count(1234), '1.2K');
    eq(Fm.count(12345), '12K');
    eq(Fm.ago(0, 30 * 1000), 'Just now');
    eq(Fm.ago(0, 3 * 3600 * 1000), '3 hours ago');
    eq(Fm.ago(0, 30 * 3600 * 1000), 'Yesterday');
    eq(Fm.timeLeft(10, 100, 1000), 'Under 1 min left');
    eq(Fm.timeLeft(100, 100, 1000), '');
  });

  test('settings fields are addressable by key', () => {
    eq(S.field('appearance.sidebar_width').type, 'number');
    eq(S.field('appearance.mode').type, 'select');
    eq(S.field('nope'), null);
    eq(S.get({ a: { b: { c: 3 } } }, 'a.b.c'), 3);
    eq(S.get({}, 'a.b'), undefined);
    const keys = S.SECTIONS.flatMap((s) => s.fields.map((f) => f.key));
    eq(new Set(keys).size, keys.length);
  });

  test('settings values are coerced before settings.set', () => {
    eq(S.coerce(S.field('appearance.sidebar_width'), '300'), { ok: true, value: 300 });
    eq(S.coerce(S.field('appearance.sidebar_width'), '480').ok, false);
    eq(S.coerce(S.field('appearance.sidebar_width'), '').ok, false);
    eq(S.coerce(S.field('tabs.archive_after_hours'), '168'), { ok: true, value: 168 });
    eq(S.coerce(S.field('appearance.sidebar_side'), 'top').ok, false);
    eq(S.coerce(S.field('privacy.block_trackers'), true), { ok: true, value: true });
    eq(S.coerce(S.field('general.user_agent'), '  '), { ok: true, value: null });
    eq(S.coerce(S.field('general.new_tab_url'), ' x '), { ok: true, value: 'x' });
    eq(S.coerce(S.field('backup.target'), { kind: 'folder', path: ' /b ' }), { ok: true, value: { kind: 'folder', path: '/b' } });
    eq(S.coerce(S.field('backup.target'), { kind: 'folder' }).ok, false);
    eq(S.coerce(S.field('backup.target'), { kind: 'icloud', path: 'x' }), { ok: true, value: { kind: 'icloud' } });
    eq(S.command('a.b', 1), { command: 'settings.set', args: { key: 'a.b', value: 1 } });
  });

  test('update notes keep install hints apart from errors', () => {
    const managed = { state: 'up_to_date', install: { self_update: false, command: 'brew upgrade orbweave' } };
    eq(S.updateNotes(managed), { error: '', note: 'Update with: brew upgrade orbweave' });
    eq(S.updateNotes({ available: { version: '0.2.0' }, install: { self_update: true } }), { error: '', note: '0.2.0 is available' });
    eq(S.updateNotes({ error: { message: 'offline' }, install: { self_update: true } }), { error: 'offline', note: '' });
    eq(S.updateNotes({ state: 'up_to_date' }), { error: '', note: '' });
    eq(S.updateNotes(null), { error: '', note: '' });
  });

  test('relative backup time', () => {
    eq(S.relativeTime(null, 0), 'Never');
    eq(S.relativeTime(0, 30 * 1000), 'Just now');
    eq(S.relativeTime(0, 5 * 60 * 1000), '5 min ago');
    eq(S.relativeTime(0, 3600 * 1000), '1 hour ago');
    eq(S.relativeTime(0, 72 * 3600 * 1000), '3 days ago');
  });
})();
