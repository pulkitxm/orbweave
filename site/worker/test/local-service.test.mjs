import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { service } from "../tools/local-service.mjs";
import { KEYS, envelopeFor, samplePayload } from "./helpers.mjs";

const ASSET = "/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-0.4.2-linux-x64";
const BYTES = Buffer.from("0123456789");
const at = (days) => new Date(Date.now() + days * 86_400_000).toISOString().replace(/\.\d+Z$/, "Z");
const envelope = envelopeFor(samplePayload({ issued_at: at(-1), expires_at: at(7) }));
let dir;
let server;
let base;

function fault(value) {
  writeFileSync(join(dir, "fault.json"), JSON.stringify(value));
}

async function body(path, headers = {}) {
  const response = await fetch(base + path, { headers, redirect: "manual" });
  return { status: response.status, headers: response.headers, bytes: Buffer.from(await response.arrayBuffer()) };
}

before(async () => {
  dir = mkdtempSync(join(tmpdir(), "local-service-"));
  mkdirSync(join(dir, "manifest"));
  mkdirSync(join(dir, "download", "v0.4.2"), { recursive: true });
  writeFileSync(join(dir, "manifest", "stable.json"), envelope);
  writeFileSync(join(dir, "download", "v0.4.2", "orbweave-0.4.2-linux-x64"), BYTES);
  writeFileSync(join(dir, "page.html"), "<p>sign in</p>");
  server = createServer(service({ dir, keys: KEYS }));
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  base = `http://127.0.0.1:${server.address().port}`;
});

after(() => {
  server.closeAllConnections();
  server.close();
  rmSync(dir, { recursive: true });
});

test("serves the manifest through the real handler, and assets whole or resumed", async () => {
  fault({});
  const manifest = await body("/api/v1/update/manifest/stable.json");
  assert.equal(manifest.status, 200);
  assert.deepEqual(manifest.bytes, Buffer.from(envelope));
  assert.deepEqual((await body(ASSET)).bytes, BYTES);
  const rest = await body(ASSET, { Range: "bytes=4-" });
  assert.equal(rest.status, 206);
  assert.equal(rest.headers.get("content-range"), "bytes 4-9/10");
  assert.deepEqual(rest.bytes, BYTES.subarray(4));
  assert.equal((await body("/pulkitxm/orbweave/releases/download/v0.4.2/none")).status, 404);
  assert.equal((await body("/pulkitxm/orbweave/releases/download/..%2f..%2fpage.html")).status, 404);
});

test("each fault does what it says", async () => {
  fault({ raw: "page.html" });
  assert.equal((await body("/api/v1/update/manifest/stable.json")).bytes.toString(), "<p>sign in</p>");
  fault({ corrupt: 3 });
  const changed = (await body(ASSET)).bytes;
  assert.equal(changed.length, BYTES.length);
  assert.notDeepEqual(changed, BYTES);
  fault({ size: 6 });
  assert.equal((await body(ASSET)).bytes.length, 6);
  fault({ status: 500 });
  assert.equal((await body(ASSET)).status, 500);
  fault({ redirect: "https://cdn.test/x" });
  assert.equal((await body(ASSET)).headers.get("location"), "https://cdn.test/x");
  fault({ cut: 5 });
  await assert.rejects(body(ASSET));
});
