import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { ROOT, serveReleases, sha256 } from "./fake-release.mjs";

const run = promisify(execFile);
const ASSETS = process.env.ORBWEAVE_ASSETS;
const VERSION = process.env.ORBWEAVE_ASSETS_VERSION;
const skip = !ASSETS || !VERSION ? "set ORBWEAVE_ASSETS and ORBWEAVE_ASSETS_VERSION to a folder of built release assets" : false;

let server;
let names = [];

before(async () => {
  if (skip) {
    return;
  }
  names = readdirSync(ASSETS).filter((name) => name.startsWith(`orbweave-${VERSION}-`)).sort();
  const sums = join(ASSETS, "SHA256SUMS");
  if (!existsSync(sums)) {
    writeFileSync(sums, names.map((name) => `${sha256(join(ASSETS, name))}  ${name}\n`).join(""));
  }
  server = await serveReleases({ [VERSION]: ASSETS }, { latest: VERSION });
});

after(async () => {
  await server?.close();
});

test("asset names follow orbweave-<version>-<target><suffix>", { skip }, () => {
  const pattern = new RegExp(
    `^orbweave-${VERSION.replace(/\./g, "\\.")}-(macos-universal(\\.app\\.zip|\\.dmg|\\.tar\\.gz)?|linux-(x64|arm64)(\\.tar\\.gz)?|windows-(x64|arm64)(\\.zip|\\.msi|\\.exe))$`,
  );
  assert.ok(names.length > 0, `no assets for ${VERSION} in ${ASSETS}`);
  for (const name of names) {
    assert.match(name, pattern);
  }
});

test("the raw binary reports the release version", { skip }, async () => {
  const native =
    process.platform === "win32" ? `windows-${process.arch}.exe` : process.platform === "darwin" ? "macos-universal" : `linux-${process.arch}`;
  const own = names.find((name) => name.endsWith(native));
  assert.ok(own, `no raw binary for ${native}`);
  const { stdout } = await run(join(ASSETS, own), ["--version"]);
  assert.match(stdout, new RegExp(`\\b${VERSION.replace(/\./g, "\\.")}\\b`));
});

test("install.sh installs the built release", { skip: skip || process.platform === "win32" }, async () => {
  const home = mkdtempSync(join(tmpdir(), "orbweave-home-"));
  const env = {
    HOME: home,
    PATH: process.env.PATH,
    ORBWEAVE_RELEASES_URL: server.url,
    ORBWEAVE_APP_DIR: join(home, "Applications"),
    XDG_DATA_HOME: join(home, ".local", "share"),
  };
  const { stdout } = await run("sh", [join(ROOT, "site", "static", "install.sh")], { env });
  assert.match(stdout, /Verified SHA-256/);
  const installed = await run(join(home, ".local", "bin", "orbweave"), ["--version"], { env });
  assert.match(installed.stdout, new RegExp(`\\b${VERSION.replace(/\./g, "\\.")}\\b`));
  if (process.platform === "darwin") {
    const plist = join(home, "Applications", "Orbweave.app", "Contents", "Info.plist");
    const short = execFileSync("plutil", ["-extract", "CFBundleShortVersionString", "raw", plist], { encoding: "utf8" }).trim();
    assert.equal(short, VERSION);
    execFileSync("codesign", ["--verify", "--strict", join(home, "Applications", "Orbweave.app")]);
  }
});

test("install.ps1 installs the built release", { skip: skip || process.platform !== "win32" }, async () => {
  const dir = join(mkdtempSync(join(tmpdir(), "orbweave-ps-")), "Orbweave");
  const env = {
    ...process.env,
    ORBWEAVE_RELEASES_URL: server.url,
    ORBWEAVE_INSTALL_DIR: dir,
    ORBWEAVE_NO_MODIFY_PATH: "1",
    ORBWEAVE_NO_SHORTCUT: "1",
    ORBWEAVE_VERSION: "",
  };
  await run("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(ROOT, "site", "static", "install.ps1")], { env });
  const { stdout } = await run(join(dir, "orbweave.exe"), ["--version"]);
  assert.match(stdout, new RegExp(`\\b${VERSION.replace(/\./g, "\\.")}\\b`));
  assert.equal(JSON.parse(readFileSync(join(dir, "install.json"), "utf8")).layout, "exe");
});
