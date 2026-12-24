import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { hexToBytes, isPublicKeyHex } from "../envelope.mjs";
import { KEYS } from "../keys.mjs";

const wrangler = JSON.parse(readFileSync(new URL("../../wrangler.json", import.meta.url), "utf8"));

test("the site Worker runs first for API paths except the three channel manifests", () => {
  assert.equal(wrangler.name, "orbweave-site");
  assert.equal(wrangler.main, "worker/index.mjs");
  assert.equal(wrangler.assets.binding, "ASSETS");
  assert.deepEqual(wrangler.assets.run_worker_first, [
    "/api/*",
    "!/api/v1/update/manifest/stable.json",
    "!/api/v1/update/manifest/beta.json",
    "!/api/v1/update/manifest/nightly.json",
  ]);
  assert.equal(wrangler.assets.not_found_handling, "404-page");
});

test("the update limiter allows 60 requests per 60 seconds", () => {
  assert.deepEqual(wrangler.ratelimits, [{ name: "UPDATE_LIMITER", namespace_id: "7101", simple: { limit: 60, period: 60 } }]);
});

test("the Worker keeps no logs and adds no storage bindings", () => {
  assert.deepEqual(wrangler.observability, { enabled: false });
  for (const key of ["kv_namespaces", "r2_buckets", "d1_databases", "analytics_engine_datasets", "durable_objects"]) {
    assert.equal(wrangler[key], undefined, key);
  }
});

test("embedded keys use year-letter ids and 65-byte uncompressed points", () => {
  for (const [id, hex] of Object.entries(KEYS)) {
    assert.match(id, /^\d{4}[a-z]$/);
    assert.equal(isPublicKeyHex(hex), true, id);
  }
});

test("the current and next release keys are embedded, frozen, and valid P-256 points", async () => {
  assert.deepEqual(Object.keys(KEYS), ["2026a", "2027a"]);
  assert.equal(Object.isFrozen(KEYS), true);
  assert.notEqual(KEYS["2026a"], KEYS["2027a"]);
  for (const hex of Object.values(KEYS)) {
    const key = await crypto.subtle.importKey("raw", hexToBytes(hex), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    assert.equal(key.type, "public");
  }
});

test("the browser embeds the same keys as the Worker", () => {
  const rust = readFileSync(new URL("../../../crates/update/src/keys.rs", import.meta.url), "utf8");
  const start = rust.indexOf("pub const KEYS");
  const table = rust.slice(start, rust.indexOf("];", start));
  const embedded = {};
  for (const [, id, body] of table.matchAll(/\(\s*"([^"]+)",\s*\[([^\]]*)\]/g)) {
    const bytes = [...body.matchAll(/0x([0-9a-f]{2})/g)].map((m) => m[1]);
    assert.equal(bytes.length, 65, id);
    embedded[id] = bytes.join("");
  }
  assert.deepEqual(embedded, { ...KEYS });
});

const workflow = (name) => readFileSync(new URL(`../../../.github/workflows/${name}`, import.meta.url), "utf8");

test("the signing secrets reach only the step that signs", () => {
  const text = workflow("update-manifest.yml");
  const steps = text.split(/\n      - /);
  const holders = steps.filter((step) => step.includes("secrets.UPDATE_SIGNING_KEY"));
  assert.equal(holders.length, 1);
  assert.match(holders[0], /^name: build, sign and verify\n/);
  assert.doesNotMatch(text.slice(0, text.indexOf("\n    steps:")), /secrets\./);
});

test("resign and rollout rebuild only on a verified manifest of the same channel", () => {
  const text = workflow("update-manifest.yml");
  for (const mode of ["publish", "rollout", "resign"]) {
    assert.match(text, new RegExp(`make-manifest\\.mjs" ${mode} --channel "\\$channel"`), mode);
  }
  assert.match(text, /stable \| beta \| nightly\) ;;/);
});

test("a site deploy never drops the manifests because the branch could not be fetched", () => {
  const text = workflow("site.yml");
  assert.match(text, /git ls-remote --exit-code --heads origin update-manifests/);
  assert.match(text, /elif \[ "\$status" -eq 2 \]; then/);
  assert.match(text, /refusing to deploy without manifests" >&2\n\s+exit 1/);
  assert.doesNotMatch(text, /if git fetch[^\n]*update-manifests; then/);
});
