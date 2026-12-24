import assert from "node:assert/strict";
import { test } from "node:test";
import { canonicalBytes, canonicalize, isCanonical } from "../tools/canonical.mjs";

test("keys are sorted by byte order at every level with no whitespace", () => {
  assert.equal(canonicalize({ b: 1, a: { d: [3, { z: true, y: null }], c: "x" } }), '{"a":{"c":"x","d":[3,{"y":null,"z":true}]},"b":1}');
  assert.equal(canonicalize({ "\u00e9": 1, z: 2, Z: 3 }), '{"Z":3,"z":2,"\u00e9":1}');
});

test("strings are escaped exactly as JSON.stringify does", () => {
  const text = 'quote " slash \\ newline \n tab \t nul \u0000 snow \u2603';
  assert.equal(canonicalize(text), JSON.stringify(text));
});

test("only safe integers are allowed", () => {
  assert.equal(canonicalize(0), "0");
  assert.equal(canonicalize(Number.MAX_SAFE_INTEGER), "9007199254740991");
  assert.throws(() => canonicalize(1.5), TypeError);
  assert.throws(() => canonicalize(Number.MAX_SAFE_INTEGER + 1), TypeError);
  assert.throws(() => canonicalize(Infinity), TypeError);
  assert.throws(() => canonicalize(() => 1), TypeError);
});

test("absent fields are dropped", () => {
  assert.equal(canonicalize({ a: undefined, b: 1 }), '{"b":1}');
});

test("isCanonical accepts only the canonical form", () => {
  const enc = (s) => new TextEncoder().encode(s);
  assert.equal(isCanonical(canonicalBytes({ b: 1, a: 2 })), true);
  assert.equal(isCanonical(enc('{"b":1,"a":2}')), false);
  assert.equal(isCanonical(enc('{"a": 2}')), false);
  assert.equal(isCanonical(enc('{"a":2}\n')), false);
  assert.equal(isCanonical(enc('{"a":2.0}')), false);
  assert.equal(isCanonical(enc('{"a":1e2}')), false);
  assert.equal(isCanonical(enc('\ufeff{"a":2}')), false);
  assert.equal(isCanonical(enc("{")), false);
  assert.equal(isCanonical(new Uint8Array([0x22, 0xff, 0x22])), false);
});
