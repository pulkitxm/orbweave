import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { buildRelease, serveReleases } from "../../../packaging/test/fake-release.mjs";
import { assetName, expectedSha, targetFor } from "../lib/binary.js";

const run = promisify(execFile);
const PACKAGE = join(import.meta.dirname, "..");
const unix = process.platform !== "win32";

let server;
let releases;

before(async () => {
  releases = { "1.2.3": buildRelease("1.2.3").assets };
  server = await serveReleases(releases, { latest: "1.2.3" });
});

after(async () => {
  await server?.close();
});

function copyPackage(version = "1.2.3") {
  const dir = mkdtempSync(join(tmpdir(), "orbweave-npm-"));
  cpSync(PACKAGE, dir, { recursive: true, filter: (src) => !src.includes("vendor") && !src.endsWith("test") });
  const manifest = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  writeFileSync(join(dir, "package.json"), JSON.stringify({ ...manifest, version }, null, 2));
  return dir;
}

async function orbweave(dir, args, env = {}) {
  try {
    const result = await run(process.execPath, [join(dir, "bin", "orbweave.js"), ...args], {
      env: { ...process.env, ORBWEAVE_RELEASES_URL: server.url, ORBWEAVE_NPM_CACHE: join(dir, "cache"), ...env },
    });
    return { code: 0, ...result };
  } catch (e) {
    return { code: e.code, stdout: e.stdout, stderr: e.stderr };
  }
}

test("targets and asset names match the release", () => {
  assert.deepEqual(targetFor("darwin", "arm64"), { target: "macos-universal", exe: "orbweave" });
  assert.deepEqual(targetFor("darwin", "x64"), { target: "macos-universal", exe: "orbweave" });
  assert.deepEqual(targetFor("linux", "arm64"), { target: "linux-arm64", exe: "orbweave" });
  assert.deepEqual(targetFor("win32", "x64"), { target: "windows-x64", exe: "orbweave.exe" });
  assert.throws(() => targetFor("freebsd", "x64"), /no build for freebsd/);
  assert.throws(() => targetFor("linux", "ia32"), /no build for linux ia32/);
  assert.equal(assetName("1.2.3", "linux-x64"), "orbweave-1.2.3-linux-x64");
  assert.equal(assetName("1.2.3", "windows-arm64"), "orbweave-1.2.3-windows-arm64.exe");
});

test("SHA256SUMS lookup is exact", () => {
  const sums = `${"a".repeat(64)}  orbweave-1.2.3-linux-x64.tar.gz\n${"b".repeat(64)} *orbweave-1.2.3-linux-x64\n`;
  assert.equal(expectedSha(sums, "orbweave-1.2.3-linux-x64"), "b".repeat(64));
  assert.equal(expectedSha(sums, "orbweave-1.2.3-linux"), null);
});

test("first run downloads, verifies and runs the release binary", { skip: !unix }, async () => {
  const dir = copyPackage();
  const first = await orbweave(dir, ["--version"]);
  assert.equal(first.code, 0, first.stderr);
  assert.equal(first.stdout.trim(), "orbweave 1.2.3");
  assert.match(first.stderr, /downloading orbweave-1\.2\.3-/);
  assert.ok(existsSync(join(dir, "vendor", "1.2.3", "orbweave")));
  const before = server.requests.length;
  const second = await orbweave(dir, ["--version"]);
  assert.equal(second.stdout.trim(), "orbweave 1.2.3");
  assert.equal(second.stderr, "");
  assert.equal(server.requests.length, before);
});

test("exit codes pass through", { skip: !unix }, async () => {
  const dir = copyPackage();
  const fake = join(dir, "fake.sh");
  writeFileSync(fake, '#!/bin/sh\necho "args: $*"\nexit 7\n', { mode: 0o755 });
  const result = await orbweave(dir, ["tab", "open", "https://example.com"], { ORBWEAVE_BINARY: fake });
  assert.equal(result.code, 7);
  assert.equal(result.stdout.trim(), "args: tab open https://example.com");
});

test("a tampered download is refused", async () => {
  const tampered = buildRelease("6.6.6").assets;
  const sums = join(tampered, "SHA256SUMS");
  writeFileSync(sums, readFileSync(sums, "utf8").replace(/^[0-9a-f]{64}(  orbweave-6\.6\.6-[a-z0-9-]+(\.exe)?)$/gm, `${"0".repeat(64)}$1`));
  releases["6.6.6"] = tampered;
  const dir = copyPackage("6.6.6");
  const result = await orbweave(dir, ["--version"]);
  assert.equal(result.code, 1);
  assert.match(result.stderr, /checksum mismatch/);
  assert.ok(!existsSync(join(dir, "vendor", "6.6.6", process.platform === "win32" ? "orbweave.exe" : "orbweave")));
});

test("a missing release explains where else to get orbweave", async () => {
  const dir = copyPackage("0.0.1");
  const result = await orbweave(dir, ["--version"]);
  assert.equal(result.code, 1);
  assert.match(result.stderr, /answered 404/);
  assert.match(result.stderr, /docs\/install/);
});

test("the package has no dependencies", () => {
  const manifest = JSON.parse(readFileSync(join(PACKAGE, "package.json"), "utf8"));
  assert.equal(manifest.dependencies, undefined);
  assert.equal(manifest.optionalDependencies, undefined);
  assert.equal(manifest.bin.orbweave, "bin/orbweave.js");
});
