import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { platform, tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { ROOT, buildRelease, serveReleases } from "./fake-release.mjs";

const run = promisify(execFile);
const SCRIPT = join(ROOT, "site", "static", "install.ps1");
const windows = platform() === "win32";

function available(shell) {
  if (!windows) {
    return false;
  }
  try {
    execFileSync(shell, ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"], { stdio: "pipe" });
    return true;
  } catch {
    return false;
  }
}

const SHELLS = ["powershell", "pwsh"].filter(available);
const ARCH = process.env.PROCESSOR_ARCHITEW6432 === "ARM64" || process.env.PROCESSOR_ARCHITECTURE === "ARM64" ? "arm64" : "x64";

let server;
let releases;

before(async () => {
  if (!windows) {
    return;
  }
  releases = {
    "1.2.3": buildRelease("1.2.3", { targets: ["windows-x64", "windows-arm64"] }).assets,
    "1.3.0-beta.1": buildRelease("1.3.0-beta.1", { targets: ["windows-x64", "windows-arm64"] }).assets,
  };
  server = await serveReleases(releases, { latest: "1.2.3" });
});

after(async () => {
  await server?.close();
});

function sandbox() {
  const dir = mkdtempSync(join(tmpdir(), "orbweave-ps-"));
  return {
    dir: join(dir, "Orbweave"),
    env: {
      ...process.env,
      ORBWEAVE_RELEASES_URL: server.url,
      ORBWEAVE_INSTALL_DIR: join(dir, "Orbweave"),
      ORBWEAVE_NO_MODIFY_PATH: "1",
      ORBWEAVE_NO_SHORTCUT: "1",
      ORBWEAVE_VERSION: "",
    },
  };
}

async function install(shell, env, args = []) {
  try {
    const { stdout, stderr } = await run(shell, ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", SCRIPT, ...args], { env });
    return { code: 0, stdout, stderr };
  } catch (e) {
    return { code: e.code, stdout: e.stdout, stderr: e.stderr };
  }
}

for (const shell of SHELLS) {
  test(`${shell}: installs the latest release with a receipt`, async () => {
    const { dir, env } = sandbox();
    const result = await install(shell, env);
    assert.equal(result.code, 0, result.stderr + result.stdout);
    assert.match(result.stdout, /Downloading orbweave 1\.2\.3 for windows-/);
    assert.match(result.stdout, /Verified SHA-256 [0-9a-f]{64}/);
    assert.match(result.stdout, /Next steps:/);
    const exe = readFileSync(join(dir, "orbweave.exe"), "utf8");
    assert.equal(exe, readFileSync(join(releases["1.2.3"], `orbweave-1.2.3-windows-${ARCH}.exe`), "utf8"));
    const receipt = JSON.parse(readFileSync(join(dir, "install.json"), "utf8"));
    assert.deepEqual(receipt, { schema: 1, source: "direct", layout: "exe", channel: "stable" });
  });

  test(`${shell}: a pinned beta replaces the previous exe`, async () => {
    const { dir, env } = sandbox();
    assert.equal((await install(shell, env)).code, 0);
    const result = await install(shell, { ...env, ORBWEAVE_VERSION: "1.3.0-beta.1" });
    assert.equal(result.code, 0, result.stderr + result.stdout);
    assert.match(readFileSync(join(dir, "orbweave.exe"), "utf8"), /1\.3\.0-beta\.1/);
    assert.ok(!existsSync(join(dir, "orbweave.old.exe")));
    assert.equal(JSON.parse(readFileSync(join(dir, "install.json"), "utf8")).channel, "beta");
  });

  test(`${shell}: -Version works as a parameter`, async () => {
    const { dir, env } = sandbox();
    const result = await install(shell, env, ["-Version", "1.3.0-beta.1"]);
    assert.equal(result.code, 0, result.stderr + result.stdout);
    assert.match(readFileSync(join(dir, "orbweave.exe"), "utf8"), /1\.3\.0-beta\.1/);
  });
}

test("a checksum mismatch stops the install", { skip: SHELLS.length === 0 }, async () => {
  const tampered = buildRelease("9.9.9", { targets: ["windows-x64", "windows-arm64"] }).assets;
  const sums = join(tampered, "SHA256SUMS");
  writeFileSync(sums, readFileSync(sums, "utf8").replace(/^[0-9a-f]{64}(  orbweave-9\.9\.9-windows-(x64|arm64)\.exe)$/gm, `${"0".repeat(64)}$1`));
  releases["9.9.9"] = tampered;
  const { dir, env } = sandbox();
  const result = await install(SHELLS[0], { ...env, ORBWEAVE_VERSION: "9.9.9" });
  assert.notEqual(result.code, 0);
  assert.match(result.stderr + result.stdout, /checksum mismatch/);
  assert.ok(!existsSync(join(dir, "orbweave.exe")));
});

test("an MSI install is left to its own updater", { skip: SHELLS.length === 0 }, async () => {
  const { dir, env } = sandbox();
  assert.equal((await install(SHELLS[0], env)).code, 0);
  writeFileSync(join(dir, "install.json"), '{"schema":1,"source":"direct","layout":"msi","channel":"stable"}\n');
  const result = await install(SHELLS[0], env);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr + result.stdout, /installed with the MSI installer/);
});

test("no release yet fails with a clear message", { skip: SHELLS.length === 0 }, async () => {
  const empty = await serveReleases({});
  try {
    const { env } = sandbox();
    const result = await install(SHELLS[0], { ...env, ORBWEAVE_RELEASES_URL: empty.url });
    assert.notEqual(result.code, 0);
    assert.match(result.stderr + result.stdout, /could not find the latest release/);
  } finally {
    await empty.close();
  }
});

for (const shell of SHELLS) {
  test(`${shell}: the documented irm | iex form installs from the piped script text`, async () => {
    const { dir, env } = sandbox();
    const command = `$ErrorActionPreference = 'Stop'; Get-Content -Raw -LiteralPath '${SCRIPT.replaceAll("'", "''")}' | Invoke-Expression`;
    const { stdout } = await run(shell, ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", command], { env });
    assert.match(stdout, /Verified SHA-256 [0-9a-f]{64}/);
    assert.ok(existsSync(join(dir, "orbweave.exe")));
    assert.equal(JSON.parse(readFileSync(join(dir, "install.json"), "utf8")).layout, "exe");
  });
}
