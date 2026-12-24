import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { ROOT, buildRelease, serveReleases } from "./fake-release.mjs";

const run = promisify(execFile);
const unix = process.platform !== "win32";

function has(command) {
  try {
    execFileSync(command, ["--version"], { stdio: "pipe", shell: process.platform === "win32" });
    return true;
  } catch {
    return false;
  }
}

const VERSION = JSON.parse(execFileSync(process.execPath, ["-p", "JSON.stringify(require('./packages/npm/package.json').version)"], { cwd: ROOT, encoding: "utf8" }));

let server;

before(async () => {
  if (!unix) {
    return;
  }
  server = await serveReleases({ [VERSION]: buildRelease(VERSION).assets }, { latest: VERSION });
});

after(async () => {
  await server?.close();
});

test("the packed npm package installs globally and runs the release binary", { skip: !unix || !has("npm") }, async () => {
  const out = mkdtempSync(join(tmpdir(), "orbweave-npm-pack-"));
  execFileSync("npm", ["pack", "--silent", "--pack-destination", out], { cwd: join(ROOT, "packages", "npm"), stdio: "pipe" });
  const [tarball] = readdirSync(out).filter((name) => name.endsWith(".tgz"));
  assert.ok(tarball, "npm pack wrote a tarball");
  const listing = execFileSync("tar", ["-tzf", join(out, tarball)], { encoding: "utf8" }).split("\n").filter(Boolean).sort();
  assert.deepEqual(listing, [
    "package/README.md",
    "package/bin/orbweave.js",
    "package/lib/binary.js",
    "package/lib/postinstall.js",
    "package/lib/run.js",
    "package/package.json",
  ]);
  const prefix = mkdtempSync(join(tmpdir(), "orbweave-npm-prefix-"));
  const env = {
    ...process.env,
    ORBWEAVE_RELEASES_URL: server.url,
    npm_config_cache: join(prefix, "cache"),
    npm_config_update_notifier: "false",
    npm_config_fund: "false",
    npm_config_audit: "false",
  };
  await run("npm", ["install", "--global", "--prefix", prefix, join(out, tarball)], { env });
  const { stdout } = await run(join(prefix, "bin", "orbweave"), ["--version"], { env });
  assert.equal(stdout.trim(), `orbweave ${VERSION}`);
  const installed = readdirSync(join(prefix, "lib", "node_modules", "@pulkitxm", "orbweave", "vendor", VERSION));
  assert.deepEqual(installed, ["orbweave"]);
});

test("the built wheel runs the release binary through uvx", { skip: !unix || !has("uv") }, async () => {
  const out = mkdtempSync(join(tmpdir(), "orbweave-wheel-"));
  execFileSync("uv", ["build", "--wheel", "--out-dir", out], { cwd: join(ROOT, "packages", "pypi"), stdio: "pipe" });
  const [wheel] = readdirSync(out).filter((name) => name.endsWith(".whl"));
  assert.equal(wheel, `orbweave-${VERSION}-py3-none-any.whl`);
  const home = mkdtempSync(join(tmpdir(), "orbweave-uv-"));
  const env = {
    ...process.env,
    ORBWEAVE_RELEASES_URL: server.url,
    UV_CACHE_DIR: join(home, "cache"),
    UV_TOOL_DIR: join(home, "tools"),
    UV_TOOL_BIN_DIR: join(home, "bin"),
  };
  const { stdout, stderr } = await run("uvx", ["--from", join(out, wheel), "orbweave", "--version"], { env });
  assert.equal(stdout.trim(), `orbweave ${VERSION}`);
  assert.match(stderr, new RegExp(`downloading orbweave-${VERSION.replace(/\./g, "\\.")}-`));
  await run("uv", ["tool", "install", join(out, wheel)], { env });
  const second = await run(join(home, "bin", "orbweave"), ["--version"], { env });
  assert.equal(second.stdout.trim(), `orbweave ${VERSION}`);
});
