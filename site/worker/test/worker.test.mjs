import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { describe, test } from "node:test";
import worker from "../index.mjs";
import { createHandler } from "../routes.mjs";
import { KEYS as EMBEDDED_KEYS } from "../keys.mjs";
import { KEYS, KEY_A, NOW, SOURCE, artifact, call, envelopeFor, fakeLimiter, memoryAssets, memorySource, samplePayload, testKey } from "./helpers.mjs";

const VERSIONS = { stable: "0.4.2", beta: "0.5.0-beta.1", nightly: "0.5.0-nightly.20261224" };
const BUILDS = { stable: 42, beta: 50, nightly: 61 };

function channelPayload(channel, overrides = {}) {
  return samplePayload({ channel, version: VERSIONS[channel], build: BUILDS[channel], ...overrides });
}

function manifestsFor(payloads) {
  const files = {};
  for (const [channel, payload] of Object.entries(payloads)) {
    files[`${channel}.json`] = typeof payload === "string" || payload instanceof Uint8Array || payload instanceof Error || payload.status ? payload : envelopeFor(payload);
  }
  return files;
}

function setup(payloads = { stable: channelPayload("stable"), beta: channelPayload("beta"), nightly: channelPayload("nightly") }, options = {}) {
  let now = options.now ?? NOW;
  const assets = memoryAssets({ "/index.html": "<h1>orbweave</h1>" });
  const source = memorySource(manifestsFor(payloads));
  const env = { ASSETS: assets, ...(options.env ?? {}) };
  const handler = createHandler({ keys: options.keys ?? KEYS, now: () => now, fetcher: source.fetch });
  return { handler, env, assets, source, setNow: (ms) => (now = ms), get: (path, init) => call(handler, env, path, init) };
}

const etagOf = (text) => `"${createHash("sha256").update(text).digest("hex")}"`;

function assertJsonHeaders(headers, cache) {
  assert.equal(headers.get("Content-Type"), "application/json; charset=utf-8");
  assert.equal(headers.get("Access-Control-Allow-Origin"), "*");
  assert.equal(headers.get("X-Content-Type-Options"), "nosniff");
  assert.equal(headers.get("Cache-Control"), cache);
}

function assertError(result, status, code, param) {
  assert.equal(result.status, status, result.text);
  assert.equal(result.body.error.code, code);
  assert.equal(typeof result.body.error.message, "string");
  assert.equal(result.body.error.param, param);
  assert.deepEqual(Object.keys(result.body), ["error"]);
  assertJsonHeaders(result.headers, "no-store");
}

const check = (query) => `/api/v1/update/check?${new URLSearchParams(query)}`;

describe("routing", () => {
  test("the entry module exports only the default handler", async () => {
    assert.deepEqual(Object.keys(await import("../index.mjs")), ["default"]);
    assert.equal(typeof worker.fetch, "function");
  });

  test("non-api paths fall through to the assets", async () => {
    const { get, assets } = setup();
    const result = await get("/index.html");
    assert.equal(result.status, 200);
    assert.equal(result.text, "<h1>orbweave</h1>");
    const missing = await get("/docs/nowhere/");
    assert.equal(missing.status, 404);
    assert.equal(missing.text, "<h1>404</h1>");
    assert.deepEqual(assets.log, ["GET /index.html", "GET /docs/nowhere/"]);
  });

  test("unknown api paths are a JSON 404", async () => {
    const { get } = setup();
    for (const path of ["/api", "/api/", "/api/v1", "/api/v1/update", "/api/v1/update/check/", "/api/v2/update/check", "/api/v1/flags"]) {
      assertError(await get(path), 404, "not_found", null);
    }
  });

  test("manifest paths with an unknown channel are unknown_channel", async () => {
    const { get } = setup();
    for (const name of ["canary.json", "stable", "STABLE.json", "stable.json.bak", "", "stable/x.json"]) {
      assertError(await get(`/api/v1/update/manifest/${name}`), 404, "unknown_channel", "channel");
    }
  });

  test("manifest paths with an unknown channel never reach the source", async () => {
    const { get, source, assets } = setup();
    await get("/api/v1/update/manifest/canary.json");
    assert.deepEqual(source.log, []);
    assert.deepEqual(assets.log, []);
  });
});

describe("manifest endpoint", () => {
  const manifest = (channel) => `/api/v1/update/manifest/${channel}.json`;

  function assertManifestHeaders(headers, etag) {
    assertJsonHeaders(headers, "public, max-age=300, must-revalidate");
    assert.equal(headers.get("ETag"), etag);
  }

  for (const channel of ["stable", "beta", "nightly"]) {
    test(`the verified ${channel} envelope is served byte for byte`, async () => {
      const { get, source, assets } = setup();
      const result = await get(manifest(channel));
      const published = source.store.get(`${channel}.json`);
      assert.equal(result.status, 200);
      assert.equal(result.text, published);
      assertManifestHeaders(result.headers, etagOf(published));
      assert.match(result.headers.get("ETag"), /^"[0-9a-f]{64}"$/);
      assert.equal(result.body.signatures[0].key_id, "2026a");
      assert.deepEqual(assets.log, []);
    });
  }

  test("the source is the update-manifests branch on GitHub with five minutes of edge caching", async () => {
    const { get, source } = setup();
    await get(manifest("beta"));
    await get(check({ channel: "nightly", target: "linux-x64", build: "1" }));
    assert.equal(SOURCE, "https://raw.githubusercontent.com/pulkitxm/orbweave/update-manifests/manifest/");
    assert.deepEqual(source.log, [
      { url: `${SOURCE}beta.json`, init: { cf: { cacheTtl: 300, cacheEverything: true } } },
      { url: `${SOURCE}nightly.json`, init: { cf: { cacheTtl: 300, cacheEverything: true } } },
    ]);
  });

  test("If-None-Match with the current ETag is a 304 without a body", async () => {
    const { get, source } = setup();
    const etag = etagOf(source.store.get("stable.json"));
    for (const header of [etag, `W/${etag}`, `"other", ${etag}`, `"a",W/${etag} , "b"`, "*"]) {
      const result = await get(manifest("stable"), { headers: { "If-None-Match": header } });
      assert.equal(result.status, 304, header);
      assert.equal(result.text, "");
      assertManifestHeaders(result.headers, etag);
    }
  });

  test("If-None-Match with another ETag gets the full envelope", async () => {
    const { get, source } = setup();
    for (const header of ['"stable-1"', "", etagOf("other"), `W/"x"`]) {
      const result = await get(manifest("stable"), { headers: { "If-None-Match": header } });
      assert.equal(result.status, 200, header);
      assert.equal(result.text, source.store.get("stable.json"));
    }
  });

  test("a republished envelope gets a new ETag and the old one stops matching", async () => {
    const { get, source } = setup();
    const before = (await get(manifest("stable"))).headers.get("ETag");
    source.store.set("stable.json", envelopeFor(channelPayload("stable", { build: 43, rollout_percent: 50 })));
    const after = await get(manifest("stable"), { headers: { "If-None-Match": before } });
    assert.equal(after.status, 200);
    assert.notEqual(after.headers.get("ETag"), before);
    assert.equal(after.headers.get("ETag"), etagOf(source.store.get("stable.json")));
  });

  test("HEAD returns the manifest headers without a body", async () => {
    const { get, source } = setup();
    const etag = etagOf(source.store.get("stable.json"));
    const ok = await get(manifest("stable"), { method: "HEAD" });
    assert.equal(ok.status, 200);
    assert.equal(ok.text, "");
    assertManifestHeaders(ok.headers, etag);
    const cached = await get(manifest("stable"), { method: "HEAD", headers: { "If-None-Match": etag } });
    assert.equal(cached.status, 304);
    assert.equal(cached.text, "");
    const missing = await setup({}).get(manifest("stable"), { method: "HEAD" });
    assert.equal(missing.status, 503);
    assert.equal(missing.text, "");
    assertJsonHeaders(missing.headers, "no-store");
  });

  test("a channel with nothing published is JSON no_release, not the HTML 404 page", async () => {
    const { get } = setup({ stable: channelPayload("stable") });
    for (const channel of ["beta", "nightly"]) {
      const result = await get(manifest(channel));
      assertError(result, 503, "no_release", "channel");
      assert.equal(result.headers.get("Retry-After"), "3600");
      assert.equal(result.headers.get("ETag"), null);
    }
  });

  test("an envelope that does not verify against the embedded keys is never served", async () => {
    const unsigned = JSON.parse(envelopeFor(channelPayload("stable")));
    unsigned.signatures = [];
    const cases = [
      [envelopeFor(channelPayload("stable"), [testKey("2026a")])],
      [envelopeFor(channelPayload("stable"), [{ ...KEY_A, keyId: "2030a" }])],
      [JSON.stringify(unsigned)],
      [envelopeFor(channelPayload("beta"))],
      [envelopeFor(channelPayload("stable", { schema: 2 }))],
      ["not json"],
      ["<html>rate limited</html>"],
      [envelopeFor(channelPayload("stable")), {}],
    ];
    for (const [body, keys] of cases) {
      const result = await setup({ stable: body }, { keys }).get(manifest("stable"));
      assertError(result, 503, "manifest_invalid", null);
      assert.equal(result.headers.get("Retry-After"), "300");
      assert.equal(result.headers.get("ETag"), null);
      assert.doesNotMatch(result.text, /signatures/);
    }
  });

  test("an oversize or non-UTF-8 envelope is manifest_invalid", async () => {
    const big = `${envelopeFor(channelPayload("stable"))}${" ".repeat(65536)}`;
    assertError(await setup({ stable: big }).get(manifest("stable")), 503, "manifest_invalid", null);
    const text = envelopeFor(channelPayload("stable"));
    const bytes = new Uint8Array([...new TextEncoder().encode(text.slice(0, -1)), 0xff, 0x7d]);
    const result = await setup({ stable: bytes }).get(manifest("stable"));
    assertError(result, 503, "manifest_invalid", null);
    assert.match(result.body.error.message, /UTF-8/);
  });

  test("an expired but verified envelope is still served for the browser to judge", async () => {
    const result = await setup(undefined, { now: Date.parse("2027-02-01T00:00:00Z") }).get(manifest("stable"));
    assert.equal(result.status, 200);
  });

  test("source failures other than 404 are manifest_unavailable", async () => {
    for (const failure of [{ status: 500 }, { status: 502 }, { status: 403 }, { status: 429 }, { status: 301 }, new Error("dns")]) {
      const ctx = setup({ stable: failure });
      for (const path of [manifest("stable"), check({ channel: "stable", target: "linux-x64", build: "41" })]) {
        const result = await ctx.get(path);
        assertError(result, 503, "manifest_unavailable", null);
        assert.equal(result.headers.get("Retry-After"), "60");
      }
    }
  });

  test("the default handler fetches GitHub through the global fetch and trusts only the embedded keys", async () => {
    const original = globalThis.fetch;
    const seen = [];
    try {
      globalThis.fetch = async (url, init) => {
        seen.push({ url, init });
        return new Response(envelopeFor(channelPayload("stable")), { status: 200 });
      };
      const result = await call(worker, {}, manifest("stable"));
      assertError(result, 503, "manifest_invalid", null);
    } finally {
      globalThis.fetch = original;
    }
    assert.deepEqual(seen, [{ url: `${SOURCE}stable.json`, init: { cf: { cacheTtl: 300, cacheEverything: true } } }]);
    assert.notDeepEqual(EMBEDDED_KEYS, KEYS);
  });
});

describe("check parameters", () => {
  const base = { channel: "stable", target: "linux-x64", build: "41" };
  const cases = [
    [{ channel: undefined }, "channel"],
    [{ channel: "" }, "channel"],
    [{ channel: "canary" }, "channel"],
    [{ channel: "Stable" }, "channel"],
    [{ target: undefined }, "target"],
    [{ target: "" }, "target"],
    [{ target: "macos-intel" }, "target"],
    [{ target: "darwin" }, "target"],
    [{ target: "linux-riscv64" }, "target"],
    [{ build: undefined }, "build"],
    [{ build: "" }, "build"],
    [{ build: "-1" }, "build"],
    [{ build: "1.5" }, "build"],
    [{ build: "1e3" }, "build"],
    [{ build: "abc" }, "build"],
    [{ build: " 4" }, "build"],
    [{ build: "0x10" }, "build"],
    [{ build: "9007199254740992" }, "build"],
    [{ build: "99999999999999999999" }, "build"],
    [{ kind: "dmg" }, "kind"],
    [{ kind: "APP_ZIP" }, "kind"],
  ];
  for (const [overrides, param] of cases) {
    test(`invalid ${param}: ${JSON.stringify(overrides)}`, async () => {
      const query = { ...base, ...overrides };
      for (const key of Object.keys(query)) {
        if (query[key] === undefined) {
          delete query[key];
        }
      }
      assertError(await setup().get(check(query)), 400, "invalid_parameter", param);
    });
  }

  test("unknown parameters are ignored and the largest build is accepted", async () => {
    const { get } = setup();
    const result = await get(check({ ...base, build: "9007199254740991", install_id: "x", os_build: "y" }));
    assert.equal(result.status, 200);
    assert.equal(result.body.status, "up_to_date");
    assert.equal(result.body.current.build, Number.MAX_SAFE_INTEGER);
  });
});

describe("check results", () => {
  const defaults = {
    "macos-universal": "app_zip",
    "windows-x64": "msi",
    "windows-arm64": "msi",
    "linux-x64": "bin",
    "linux-arm64": "bin",
  };
  const minOs = { "macos-universal": "26.0", "windows-x64": "10.0.22000", "windows-arm64": "10.0.22000", "linux-x64": null, "linux-arm64": null };

  for (const channel of ["stable", "beta", "nightly"]) {
    for (const [target, kind] of Object.entries(defaults)) {
      test(`update available on ${channel} for ${target}`, async () => {
        const { get, source } = setup();
        const result = await get(check({ channel, target, build: "41", version: "0.4.1" }));
        assert.equal(result.status, 200);
        assertJsonHeaders(result.headers, "public, max-age=60");
        const body = result.body;
        assert.equal(body.schema, 1);
        assert.equal(body.status, "update_available");
        assert.equal(body.channel, channel);
        assert.equal(body.target, target);
        assert.deepEqual(body.current, { build: 41, version: "0.4.1" });
        assert.deepEqual(body.latest, {
          version: VERSIONS[channel],
          build: BUILDS[channel],
          published_at: "2026-12-20T09:00:00Z",
          notes_url: "https://orbweave.pulkit.page/changelog/0.4.2/",
          critical: false,
          rollout_percent: 25,
          minimum_supported_build: 30,
          min_os: minOs[target],
        });
        assert.equal(body.required, false);
        assert.equal(body.artifact.kind, kind);
        assert.equal(body.artifact.url, artifact(target, kind).url);
        assert.equal(body.artifact.size, 18400123);
        assert.equal(body.artifact.sha256, "a".repeat(64));
        assert.equal(body.artifact.signer, target.startsWith("linux") ? null : target.startsWith("macos") ? "ABCDE12345" : "Orbweave");
        assert.deepEqual(Object.keys(body.artifact), ["kind", "url", "size", "sha256", "signer"]);
        assert.deepEqual(body.envelope, JSON.parse(source.store.get(`${channel}.json`)));
      });

      test(`up to date on ${channel} for ${target}`, async () => {
        const { get } = setup();
        for (const build of [BUILDS[channel], BUILDS[channel] + 1]) {
          const result = await get(check({ channel, target, build: String(build) }));
          assert.equal(result.body.status, "up_to_date");
          assert.equal(result.body.artifact, null);
          assert.equal(result.body.required, false);
          assert.equal(result.body.current.version, null);
          assert.equal(result.body.latest.build, BUILDS[channel]);
        }
      });
    }
  }

  test("build 0 asks for the latest", async () => {
    const result = await setup().get(check({ channel: "stable", target: "macos-universal", build: "0" }));
    assert.equal(result.body.status, "update_available");
    assert.equal(result.body.required, true);
  });

  test("kind selects among Windows layouts", async () => {
    const result = await setup().get(check({ channel: "stable", target: "windows-arm64", build: "1", kind: "exe" }));
    assert.equal(result.body.artifact.kind, "exe");
    assert.equal(result.body.artifact.url, artifact("windows-arm64", "exe").url);
  });

  test("a missing artifact for the target or kind is unavailable", async () => {
    const payload = channelPayload("stable", { artifacts: [artifact("macos-universal", "app_zip"), artifact("linux-x64", "bin")] });
    const { get } = setup({ stable: payload });
    for (const query of [
      { target: "linux-arm64" },
      { target: "windows-x64" },
      { target: "linux-x64", kind: "msi" },
      { target: "macos-universal", kind: "exe" },
    ]) {
      const result = await get(check({ channel: "stable", build: "41", ...query }));
      assert.equal(result.status, 200);
      assert.equal(result.body.status, "unavailable", JSON.stringify(query));
      assert.equal(result.body.artifact, null);
      assert.equal(result.body.required, false);
    }
    const upToDate = await get(check({ channel: "stable", target: "linux-arm64", build: "42" }));
    assert.equal(upToDate.body.status, "up_to_date");
  });

  test("rollout 0 pauses the release for everyone", async () => {
    const { get } = setup({ stable: channelPayload("stable", { rollout_percent: 0, critical: true }) });
    const result = await get(check({ channel: "stable", target: "linux-x64", build: "10" }));
    assert.equal(result.body.status, "paused");
    assert.equal(result.body.artifact, null);
    assert.equal(result.body.required, false);
    assert.equal(result.body.latest.rollout_percent, 0);
    const current = await get(check({ channel: "stable", target: "linux-x64", build: "42" }));
    assert.equal(current.body.status, "up_to_date");
  });

  test("a partial rollout is ignored by the check", async () => {
    for (const percent of [1, 25, 99, 100]) {
      const { get } = setup({ stable: channelPayload("stable", { rollout_percent: percent }) });
      const result = await get(check({ channel: "stable", target: "linux-x64", build: "41" }));
      assert.equal(result.body.status, "update_available");
      assert.equal(result.body.latest.rollout_percent, percent);
    }
  });

  test("critical is passed through", async () => {
    const { get } = setup({ stable: channelPayload("stable", { critical: true, rollout_percent: 5 }) });
    const result = await get(check({ channel: "stable", target: "windows-x64", build: "41" }));
    assert.equal(result.body.status, "update_available");
    assert.equal(result.body.latest.critical, true);
    assert.equal(result.body.required, false);
  });

  test("required means the running build is below minimum_supported_build", async () => {
    const { get } = setup();
    const at = async (build) => (await get(check({ channel: "stable", target: "linux-x64", build: String(build) }))).body.required;
    assert.equal(await at(29), true);
    assert.equal(await at(30), false);
    assert.equal(await at(41), false);
    const halted = setup({ stable: channelPayload("stable", { rollout_percent: 0 }) });
    assert.equal((await halted.get(check({ channel: "stable", target: "linux-x64", build: "1" }))).body.required, false);
  });

  test("the response has one fixed shape", async () => {
    const result = await setup().get(check({ channel: "stable", target: "linux-x64", build: "50" }));
    assert.deepEqual(Object.keys(result.body), ["schema", "status", "channel", "target", "current", "latest", "required", "artifact", "envelope"]);
  });
});

describe("methods and limits", () => {
  test("HEAD returns the same status and headers without a body", async () => {
    const { get } = setup();
    const ok = await get(check({ channel: "stable", target: "linux-x64", build: "41" }), { method: "HEAD" });
    assert.equal(ok.status, 200);
    assert.equal(ok.text, "");
    assertJsonHeaders(ok.headers, "public, max-age=60");
    const bad = await get(check({ channel: "x" }), { method: "HEAD" });
    assert.equal(bad.status, 400);
    assert.equal(bad.text, "");
    assertJsonHeaders(bad.headers, "no-store");
    const missing = await get("/api/nope", { method: "HEAD" });
    assert.equal(missing.status, 404);
    assert.equal(missing.text, "");
  });

  test("other methods are 405 with Allow", async () => {
    const { get } = setup();
    for (const method of ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"]) {
      for (const path of [check({ channel: "stable", target: "linux-x64", build: "1" }), "/api/x", "/api/v1/update/manifest/stable.json"]) {
        const result = await get(path, { method, body: method === "POST" || method === "PUT" || method === "PATCH" ? "{}" : undefined });
        assertError(result, 405, "method_not_allowed", null);
        assert.equal(result.headers.get("Allow"), "GET, HEAD");
      }
    }
  });

  test("the limiter refuses with 429 and Retry-After, keyed by CF-Connecting-IP", async () => {
    const limiter = fakeLimiter((n) => n <= 2);
    const { get } = setup(undefined, { env: { UPDATE_LIMITER: limiter } });
    const path = check({ channel: "stable", target: "linux-x64", build: "41" });
    const headers = { "CF-Connecting-IP": "203.0.113.7" };
    assert.equal((await get(path, { headers })).status, 200);
    assert.equal((await get("/api/v1/update/manifest/stable.json", { headers })).status, 200);
    const refused = await get(path, { headers });
    assertError(refused, 429, "rate_limited", null);
    assert.equal(refused.headers.get("Retry-After"), "60");
    assertError(await get("/api/v1/update/manifest/stable.json", { headers }), 429, "rate_limited", null);
    assert.deepEqual(limiter.keys, ["203.0.113.7", "203.0.113.7", "203.0.113.7", "203.0.113.7"]);
    assert.equal((await get("/index.html", { headers })).status, 200);
    assert.equal(limiter.keys.length, 4);
  });

  test("no limiter binding means no limit, and a failing limiter does not block", async () => {
    const { get } = setup();
    for (let i = 0; i < 100; i++) {
      assert.equal((await get("/api/x")).status, 404);
    }
    const broken = setup(undefined, {
      env: {
        UPDATE_LIMITER: {
          limit() {
            throw new Error("down");
          },
        },
      },
    });
    assert.equal((await broken.get(check({ channel: "stable", target: "linux-x64", build: "41" }))).status, 200);
  });
});

describe("manifest problems", () => {
  const path = check({ channel: "stable", target: "linux-x64", build: "41" });

  async function invalid(body, options) {
    const result = await setup({ stable: body }, options).get(path);
    assertError(result, 503, "manifest_invalid", null);
    assert.equal(result.headers.get("Retry-After"), "300");
    return result;
  }

  test("no manifest published is no_release", async () => {
    const result = await setup({}).get(path);
    assertError(result, 503, "no_release", "channel");
    assert.equal(result.headers.get("Retry-After"), "3600");
  });

  test("unparsable, unsigned, unknown-key, wrong-channel, unknown-schema and expired manifests are manifest_invalid", async () => {
    await invalid("not json");
    await invalid(JSON.stringify({ payload: "e30=", signatures: [] }));
    const unsigned = JSON.parse(envelopeFor(channelPayload("stable")));
    unsigned.signatures = [];
    await invalid(JSON.stringify(unsigned));
    await invalid(envelopeFor(channelPayload("stable"), [testKey("2026a")]));
    await invalid(envelopeFor(channelPayload("stable"), [{ ...KEY_A, keyId: "2030a" }]));
    await invalid(envelopeFor(channelPayload("beta")));
    await invalid(envelopeFor(channelPayload("stable", { schema: 2 })));
    await invalid(envelopeFor(channelPayload("stable", { artifacts: [artifact("linux-x64", "bin", { url: "https://evil.example/x" })] })));
    await invalid(envelopeFor(channelPayload("stable")), { now: Date.parse("2027-01-07T10:00:01Z") });
    await invalid(envelopeFor(channelPayload("stable")), { keys: {} });
  });

  test("a manifest is valid up to its expiry second", async () => {
    const result = await setup(undefined, { now: Date.parse("2027-01-07T10:00:00Z") }).get(path);
    assert.equal(result.status, 200);
  });

  test("verified manifests are memoised by content and expiry is still checked", async () => {
    let reads = 0;
    const counting = new Proxy(KEYS, {
      get(target, property) {
        reads += 1;
        return target[property];
      },
    });
    const ctx = setup(undefined, { keys: counting });
    assert.equal((await ctx.get(path)).body.latest.build, 42);
    assert.equal(reads, 1);
    assert.equal((await ctx.get(path)).body.latest.build, 42);
    assert.equal((await ctx.get("/api/v1/update/manifest/stable.json")).status, 200);
    assert.equal(reads, 1);
    ctx.source.store.set("stable.json", envelopeFor(channelPayload("stable", { build: 43 })));
    assert.equal((await ctx.get(path)).body.latest.build, 43);
    assert.equal(reads, 2);
    ctx.source.store.set("stable.json", "garbage");
    assertError(await ctx.get(path), 503, "manifest_invalid", null);
    ctx.source.store.set("stable.json", envelopeFor(channelPayload("stable", { build: 43 })));
    ctx.setNow(Date.parse("2027-02-01T00:00:00Z"));
    assertError(await ctx.get(path), 503, "manifest_invalid", null);
  });

  test("a manifest removed from the source is no_release again", async () => {
    const ctx = setup();
    assert.equal((await ctx.get(path)).status, 200);
    ctx.source.store.delete("stable.json");
    assertError(await ctx.get(path), 503, "no_release", "channel");
  });
});
