import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { isPublicKeyHex } from "../envelope.mjs";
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
