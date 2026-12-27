(function () {
  'use strict';
  const P = globalThis.OrbPrivacy;
  const LINUX = ['cookies', 'storage', 'permissions'];
  const MAC = ['storage', 'permissions'];
  const WINDOWS = ['permissions'];
  const choice = (since, ...kinds) => ({ since, kinds, space: 's1' });

  test('the dialog starts with the last hour of history in this Space and nothing else', () => {
    eq(P.request(P.firstChoice('s1'), LINUX), { types: ['history'], since: '1h', space: 's1' });
    eq(P.warning(P.firstChoice('s1'), LINUX), '');
  });

  test('one sentence says what is lost and what stays', () => {
    eq(P.consequence(choice('1h', 'history'), LINUX), 'This forgets the pages you visited; saved passwords, favorites, downloads and open tabs stay.');
    ok(P.consequence(choice('', 'history', 'cookies'), LINUX).includes('visited and signs you out of sites; saved passwords'));
    ok(P.consequence(choice('1d', 'cookies'), MAC).includes('sites you used in that time;'));
    ok(!P.consequence(choice('1d', 'cookies'), LINUX).includes('in that time'));
    eq(P.consequence(choice('1h'), LINUX), 'Choose what to clear.');
  });

  test('what cannot be limited in time is said first and only then asked for', () => {
    eq(P.warning(choice('1h', 'history', 'cookies'), LINUX), 'Cookies and site data cannot be limited in time here, so older ones are cleared too.');
    eq(P.warning(choice('1h', 'cookies', 'permissions'), LINUX), 'Cookies, site data and site permissions cannot be limited in time here, so older ones are cleared too.');
    eq(P.warning(choice('1h', 'cookies'), MAC), 'Site data cannot be limited in time here, so older ones are cleared too.');
    eq(P.warning(choice('1h', 'history', 'cookies', 'cache'), WINDOWS), '');
    eq(P.warning(choice('', 'cookies', 'permissions'), LINUX), '');
    for (const whole of [LINUX, MAC, WINDOWS]) {
      for (const span of P.SPANS) {
        for (const kind of P.KINDS) {
          const one = choice(span.value, kind.id);
          eq(!!P.request(one, whole).evenOlder, P.warning(one, whole) !== '', span.value + ' ' + kind.id);
        }
      }
    }
  });

  test('every Space and all time leave the limits out', () => {
    eq(P.request(Object.assign(choice('', 'history', 'cookies'), { space: P.EVERY_SPACE }), LINUX), { types: ['history', 'cookies', 'storage'], everySpace: true });
  });

  test('the answer names what was really cleared', () => {
    const done = (since, types, older, place) => P.finished({ types, older }, { since }, place);
    eq(done('1h', ['history'], [], 'Home'), 'Cleared history from the last hour in Home');
    eq(done('1h', ['history', 'cookies', 'storage'], ['cookies'], 'Home'), 'Cleared history and site data from the last hour, and all cookies in Home');
    eq(done('7d', ['cookies'], ['cookies'], 'all Spaces'), 'Cleared all cookies in all Spaces');
    eq(done('1d', ['history', 'archive'], [], 'Home'), 'Cleared history and closed tabs from the last 24 hours in Home');
    eq(done('', ['history', 'cache'], [], 'Home'), 'Cleared history and cache in Home');
  });

  test('an answer belongs to one secure origin', () => {
    const cases = {
      'https://Meet.test/room?x=1': 'https://meet.test',
      'https://meet.test:443/': 'https://meet.test',
      'https://meet.test:8443/': 'https://meet.test:8443',
      'https://ada@meet.test/': 'https://meet.test',
      'http://127.0.0.1:8080/a': 'http://127.0.0.1:8080',
      'http://localhost/': 'http://localhost',
      'http://[::1]:80/': 'http://[::1]',
      'http://meet.test/': '',
      'http://127.0.0.1.evil.test/': '',
      'about:blank': '',
      'https:///': '',
    };
    for (const url of Object.keys(cases)) eq(P.secureOrigin(url), cases[url], url);
  });

  test('the common permissions are always shown and others once they have an answer', () => {
    const space = { id: 's1', name: 'Home', site_permissions: { 'https://meet.test': { camera: true, 'local-fonts': false } } };
    eq(P.answersFor(space, 'https://meet.test').map(({ kind, answer }) => kind + ' ' + answer), ['camera allow', 'microphone ask', 'geolocation ask', 'notifications ask', 'local-fonts block']);
    ok(P.answersFor(space, 'https://meet.test:8443').every(({ answer }) => answer === 'ask'));
    eq(P.keptAnswers([space, { id: 's2', name: 'Work' }]).map((one) => [one.site, one.space, one.kind, one.answer]), [
      ['https://meet.test', 's1', 'camera', 'allow'],
      ['https://meet.test', 's1', 'local-fonts', 'block'],
    ]);
    eq(['geolocation', 'local-fonts', 'pointer_lock'].map(P.permissionName), ['Location', 'Local fonts', 'Pointer lock']);
  });
})();
