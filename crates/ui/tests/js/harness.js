(function (root) {
  'use strict';

  const cases = [];

  function canonical(value) {
    if (value === undefined) return 'undefined';
    if (value === null || typeof value !== 'object') return JSON.stringify(value);
    if (Array.isArray(value)) return '[' + value.map(canonical).join(',') + ']';
    return '{' + Object.keys(value).sort().map((k) => JSON.stringify(k) + ':' + canonical(value[k])).join(',') + '}';
  }

  function test(name, body) {
    cases.push({ name, body });
  }

  function ok(condition, message) {
    if (!condition) throw new Error(message || 'expected a truthy value');
  }

  function eq(actual, expected, message) {
    const a = canonical(actual);
    const b = canonical(expected);
    if (a !== b) throw new Error((message ? message + ': ' : '') + 'expected ' + b + ' but got ' + a);
  }

  function run() {
    let passed = 0;
    let failed = 0;
    for (const c of cases) {
      try {
        c.body();
        passed += 1;
      } catch (error) {
        failed += 1;
        print('FAIL ' + c.name + ': ' + (error && error.message ? error.message : error));
      }
    }
    print('js tests: ' + passed + ' passed, ' + failed + ' failed');
  }

  root.test = test;
  root.ok = ok;
  root.eq = eq;
  root.runTests = run;
})(globalThis);
