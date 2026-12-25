(function () {
  'use strict';
  load('tests/js/settings-page.js');

  const S = globalThis.OrbSettingsModel;
  const NUMBER = '4242424242424242';
  const withPage = globalThis.settingsPage('section-autofill', NUMBER, { 'card.reveal': () => ({ number: NUMBER }) });
  const rules = (0, eval)(read('../orbweave/src/commands/page/js/fields.js'))();
  const CARD = { id: 'k1', name: 'Ada', last4: '4242', exp_month: 8, exp_year: 2031, last_used_ms: null };
  const HOME = { 'given-name': 'Ada', 'family-name': 'Lovelace', 'address-line1': '12 Example Street', 'address-line2': 'Flat 3', email: 'ada@example.com', 'Shoe size': '38' };
  const FOR_CARD = ' for card ending in 4242, 08/2031';

  function control(attributes, label, localName) {
    const { value = '', ...rest } = attributes;
    return {
      nodeType: 1,
      localName: localName || 'input',
      attributes: rest,
      id: rest.id || '',
      maxLength: rest.maxlength || -1,
      value,
      labels: label ? [{ nodeType: 1, localName: 'label', childNodes: [{ nodeType: 3, textContent: label }] }] : [],
      getAttribute: (name) => (name in rest ? String(rest[name]) : null),
    };
  }

  function select(attributes, options) {
    const el = control(attributes, '', 'select');
    el.options = options.map(([value, label]) => ({ value, label, textContent: label, disabled: false, defaultSelected: false }));
    el.selectedIndex = 0;
    return el;
  }

  const kindOf = (el) => (rules.classify(el) || {}).kind;
  const hinted = (label, more) => kindOf(control(more || {}, label));

  test('autocomplete tokens decide first', () => {
    eq(kindOf(control({ autocomplete: 'section-a shipping street-address' }, 'Email')), 'street-address');
    eq(kindOf(control({ autocomplete: 'billing country-name' })), 'country');
    eq(kindOf(control({ autocomplete: 'cc-number' })), 'cc-number');
    for (const other of ['cc-csc', 'one-time-code', 'username', 'current-password', 'bday', 'fax tel']) eq(kindOf(control({ autocomplete: other }, 'Email')), undefined);
    eq(kindOf(control({ autocomplete: 'off' }, 'Email')), 'email');
  });

  test('labels and names give careful hints', () => {
    const known = {
      'First name': 'given-name', 'Last name': 'family-name', 'Full name': 'name', 'E-mail address': 'email', 'Phone number': 'tel', 'Company name': 'organization',
      'Address line 1': 'address-line1', 'Address line 2': 'address-line2', City: 'address-level2', State: 'address-level1', 'ZIP code': 'postal-code', Country: 'country',
      'Card number': 'cc-number', 'Name on card': 'cc-name', 'Expiry date': 'cc-exp', 'Expiry month': 'cc-exp-month', 'Expiration year': 'cc-exp-year',
    };
    for (const label of Object.keys(known)) eq([label, hinted(label)], [label, known[label]]);
    eq(hinted('', { name: 'firstName' }), 'given-name');
    for (const label of ['Search', 'Gift card number', 'Security code', 'CVC', 'Promo code', 'User name', 'IP address', 'Website', 'Country code', "Mother's maiden name"]) eq([label, hinted(label)], [label, undefined]);
    eq(kindOf(control({ type: 'password' }, 'Email')), undefined);
    ok(rules.security(control({}, 'CVV')) && !rules.security(control({}, 'Card number')));
  });

  test('values take the shape the field asks for', () => {
    const text = (attributes, kind, value) => rules.entryFor(control(attributes), kind, value);
    eq(text({ placeholder: 'MM/YY' }, 'cc-exp', '2031-08'), { op: 'fill', args: { value: '08/31' } });
    eq(text({ placeholder: 'MM / YYYY' }, 'cc-exp', '2031-08').args.value, '08 / 2031');
    eq(text({ maxlength: 4 }, 'cc-exp', '2031-08').args.value, '0831');
    eq(text({ type: 'month' }, 'cc-exp', '2031-08').args.value, '2031-08');
    eq(text({ maxlength: 2 }, 'cc-exp-year', '2031').args.value, '31');
    eq(text({}, 'street-address', '12 Example Street\nFlat 3').args.value, '12 Example Street, Flat 3');
    eq(text({ maxlength: 3 }, 'name', 'Ada Lovelace'), null);
  });

  test('selects pick the matching option', () => {
    globalThis.document = { documentElement: { lang: 'en' } };
    globalThis.navigator = { language: 'en' };
    const index = (el, kind, value) => (rules.entryFor(el, kind, value) || { args: { indices: [-1] } }).args.indices[0];
    const months = select({}, [['', 'Month'], ['0', '07 - July'], ['1', '08 - August']]);
    eq(index(months, 'cc-exp-month', '08'), 2);
    eq(index(select({}, [['', 'Year'], ['30', '30'], ['31', '31']]), 'cc-exp-year', '2031'), 2);
    eq(index(select({}, [['', 'State'], ['CA', 'California'], ['NY', 'New York']]), 'address-level1', 'new york'), 2);
    eq(index(select({}, [['', 'Choose'], ['in', 'India'], ['fr', 'France']]), 'country', 'FR'), 2);
    eq(index(select({}, [['', 'Choose'], ['in', 'India']]), 'country', 'FR'), -1);
    delete globalThis.document;
    delete globalThis.navigator;
  });

  test('the list says in plain words what is filled', () => {
    eq(rules.wordsFor(['cc-number', 'cc-exp-month', 'cc-exp-year', 'cc-name']), ['name on card', 'card number', 'expiry date']);
    eq(rules.wordsFor(['given-name', 'family-name', 'email']), ['name', 'email']);
  });

  test('a changed address keeps what the form does not show', () => {
    const settings = { page: { profiles: { home: HOME, work: {} } } };
    const [home] = S.savedAddresses(settings);
    eq([home.name, home.values.name, home.values['street-address']], ['home', 'Ada Lovelace', '12 Example Street\nFlat 3']);
    eq(home.detail, 'Ada Lovelace, 12 Example Street, Flat 3, ada@example.com');
    const same = S.newAddress(settings, 'home', home.values, 'home');
    eq([same.args, same.replaces], [{ name: 'home', fields: HOME }, null]);
    const edited = S.newAddress(settings, 'flat', { ...home.values, name: 'Grace Hopper', email: '' }, 'home');
    eq(edited.replaces, 'home');
    eq(edited.args.fields, { 'address-line1': '12 Example Street', 'address-line2': 'Flat 3', 'Shoe size': '38', name: 'Grace Hopper' });
    eq(S.newAddress(settings, 'work', home.values, 'home').field, 'title');
    eq(S.newAddress(settings, ' ', home.values, null).field, 'title');
  });

  test('a card form is checked before anything is sent', () => {
    eq(S.newCard('4242 4242 4242 4242', ' Ada ', '08/2031', null).args, { name: 'Ada', expiry: '08/2031', cardNumber: '4242 4242 4242 4242' });
    eq(S.newCard('', 'Ada', '8/31', 'k1').args, { name: 'Ada', expiry: '8/31', id: 'k1' });
    eq(S.newCard('', 'Ada', '08/2031', null).field, 'number');
    eq(S.newCard('4242', 'Ada', '08/2031', null).field, 'number');
    eq(S.newCard('', NUMBER, '08/2031', 'k1').field, 'name');
    eq(S.newCard(NUMBER, 'Ada', '13/2031', null).field, 'expiry');
  });

  test('the section follows passwords and has both toggles', () => {
    withPage({ autofill_addresses: true, autofill_cards: false }, (page) => {
      const ids = page.doc.body.all((node) => node.tagName === 'section').map((node) => node.attributes.id);
      eq(ids.slice(ids.indexOf('section-passwords'), ids.indexOf('section-passwords') + 3), ['section-passwords', 'section-autofill', 'section-shortcuts']);
      eq([page.find('Fill saved addresses').checked, page.find('Fill saved cards').checked], [true, false]);
      ok(page.section().textContent.includes('No saved addresses yet') && page.section().textContent.includes('No saved cards yet'));
    });
  });

  test('a shown card number hides after 30 seconds and when the page is hidden', () => {
    withPage({ cards: [CARD] }, (page) => {
      eq(page.leaks(), false);
      page.click('Show' + FOR_CARD);
      eq(page.by('secret')[0].textContent, NUMBER);
      const [timer] = Array.from(page.timers.values());
      eq(timer.ms, 30000);
      timer.run();
      eq(page.leaks(), false);
      page.click('Show' + FOR_CARD);
      page.windowEvents.pagehide();
      eq(page.leaks(), false);
      page.click('Copy number' + FOR_CARD);
      eq([page.sent('clipboard.copy'), page.leaks()], [[{ text: NUMBER }], false]);
    });
  });

  test('a card is added, edited without its number and removed', () => {
    withPage({ cards: [CARD] }, (page) => {
      page.replies['card.save'] = () => ({ status: 'added' });
      page.find('Card number').value = NUMBER;
      page.find('Name on card').value = 'Ada';
      page.find('Expiry date, MM/YYYY').value = '08/2031';
      page.submit('Add card');
      eq(page.sent('card.save'), [{ name: 'Ada', expiry: '08/2031', cardNumber: NUMBER }]);
      eq([page.find('Card number').value, page.leaks()], ['', false]);
      ok(page.section().textContent.includes('Card added'));
      page.click('Edit' + FOR_CARD);
      eq([page.find('Card number').value, page.find('Name on card').value, page.find('Expiry date, MM/YYYY').value], ['', 'Ada', '08/2031']);
      page.submit('Add card');
      eq(page.sent('card.save')[1], { name: 'Ada', expiry: '08/2031', id: 'k1' });
      page.click('Remove' + FOR_CARD);
      eq(page.sent('card.remove'), []);
      page.click('Remove card now' + FOR_CARD);
      eq(page.sent('card.remove'), [{ id: 'k1' }]);
    });
  });

  test('renaming an address saves the new one before the old one goes', () => {
    withPage({ profiles: { home: HOME } }, (page) => {
      page.click('Edit for home');
      page.find('Name of this address').value = 'flat';
      page.submit('Add address');
      eq(page.sent('profile.set'), [{ name: 'flat', fields: HOME }]);
      eq(page.sent('profile.remove'), [{ name: 'home' }]);
      ok(page.section().textContent.includes('Address saved'));
      page.replies['profile.set'] = () => ({ error: 'that did not work' });
      page.click('Edit for home');
      page.find('Name of this address').value = 'other';
      page.submit('Add address');
      eq(page.sent('profile.remove').length, 1);
      ok(page.section().textContent.includes('that did not work'));
    });
  });

  test('an entry removed elsewhere leaves the form empty', () => {
    withPage({ profiles: { home: HOME }, cards: [CARD] }, (page) => {
      page.click('Edit for home');
      page.settings({ profiles: {}, cards: [CARD] });
      eq(page.find('Full name').value, '');
      page.click('Edit' + FOR_CARD);
      page.press('Cancel');
    });
  });
})();
