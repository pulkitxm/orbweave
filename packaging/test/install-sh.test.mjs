import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, realpathSync, writeFileSync } from "node:fs";
import { platform, tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { ROOT, buildRelease, serveReleases } from "./fake-release.mjs";

const run = promisify(execFile);
const SCRIPT = join(ROOT, "site", "static", "install.sh");
const SHELLS = ["sh", "dash", "bash"].filter((shell) => {
  try {
    return existsSync(`/bin/${shell}`) || existsSync(`/usr/bin/${shell}`);
  } catch {
    return false;
  }
});
const supported = (platform() === "darwin" || platform() === "linux") && process.getuid() !== 0;
const linux = supported && platform() === "linux";

let server;
let releases;

before(async () => {
  if (!supported) {
    return;
  }
  releases = {
    "1.2.3": buildRelease("1.2.3").assets,
    "1.3.0-beta.1": buildRelease("1.3.0-beta.1").assets,
  };
  server = await serveReleases(releases, { latest: "1.2.3" });
});

after(async () => {
  await server?.close();
});

function sandbox() {
  const home = mkdtempSync(join(tmpdir(), "orbweave-home-"));
  return {
    home,
    env: {
      HOME: home,
      PATH: process.env.PATH,
      ORBWEAVE_RELEASES_URL: server.url,
      ORBWEAVE_APP_DIR: join(home, "Applications"),
      XDG_DATA_HOME: join(home, ".local", "share"),
    },
  };
}

async function install(shell, env, args = []) {
  try {
    const { stdout, stderr } = await run(shell, [SCRIPT, ...args], { env });
    return { code: 0, stdout, stderr };
  } catch (e) {
    return { code: e.code, stdout: e.stdout, stderr: e.stderr };
  }
}

function linuxTarget() {
  return process.arch === "arm64" ? "linux-arm64" : "linux-x64";
}

for (const shell of SHELLS) {
  test(`${shell}: installs the latest release and links the command`, { skip: !supported }, async () => {
    const { home, env } = sandbox();
    const result = await install(shell, env);
    assert.equal(result.code, 0, result.stderr);
    assert.match(result.stdout, /Downloading orbweave 1\.2\.3/);
    assert.match(result.stdout, /Verified SHA-256 [0-9a-f]{64}/);
    assert.match(result.stdout, /Add .*\.local\/bin to your PATH/);
    const link = join(home, ".local", "bin", "orbweave");
    assert.ok(lstatSync(link).isSymbolicLink());
    const { stdout } = await run(link, ["--version"]);
    assert.equal(stdout.trim(), "orbweave 1.2.3");
    if (platform() === "darwin") {
      const exe = join(home, "Applications", "Orbweave.app", "Contents", "MacOS", "orbweave");
      assert.equal(realpathSync(link), realpathSync(exe));
      assert.ok(!existsSync(join(home, "Applications", "Orbweave.app.previous")));
    } else {
      const exe = join(home, ".local", "share", "orbweave", "bin", "orbweave");
      assert.equal(readlinkSync(link), exe);
      const receipt = JSON.parse(readFileSync(join(home, ".local", "share", "orbweave", "bin", "install.json"), "utf8"));
      assert.deepEqual(receipt, { schema: 1, source: "direct", layout: "bin", channel: "stable" });
      const desktop = readFileSync(join(home, ".local", "share", "applications", "page.pulkit.orbweave.desktop"), "utf8");
      assert.match(desktop, new RegExp(`^Exec=${exe} %U$`, "m"));
      assert.ok(existsSync(join(home, ".local", "share", "icons", "hicolor", "256x256", "apps", "page.pulkit.orbweave.png")));
      assert.ok(existsSync(join(home, ".local", "share", "metainfo", "page.pulkit.orbweave.metainfo.xml")));
    }
  });
}

test("a data folder with spaces and shell characters is quoted in the desktop file", { skip: !linux }, async () => {
  const { home, env } = sandbox();
  const data = join(home, "my data & more");
  const result = await install("sh", { ...env, XDG_DATA_HOME: data });
  assert.equal(result.code, 0, result.stderr);
  const exe = join(data, "orbweave", "bin", "orbweave");
  const desktop = readFileSync(join(data, "applications", "page.pulkit.orbweave.desktop"), "utf8");
  assert.ok(desktop.includes(`\nExec="${exe}" %U\n`), desktop);
  assert.ok(desktop.includes(`\nExec="${exe}" --new-window`), desktop);
  const { stdout } = await run(exe, ["--version"]);
  assert.equal(stdout.trim(), "orbweave 1.2.3");
});

test("installs a pinned beta and replaces the previous install", { skip: !supported }, async () => {
  const { home, env } = sandbox();
  assert.equal((await install("sh", env)).code, 0);
  const result = await install("sh", { ...env, PATH: `${join(home, ".local", "bin")}:${env.PATH}` }, ["--version", "1.3.0-beta.1"]);
  assert.equal(result.code, 0, result.stderr);
  assert.match(result.stdout, /Next steps:\n  orbweave --version/);
  const { stdout } = await run(join(home, ".local", "bin", "orbweave"), ["--version"]);
  assert.equal(stdout.trim(), "orbweave 1.3.0-beta.1");
  if (platform() === "linux") {
    const receipt = JSON.parse(readFileSync(join(home, ".local", "share", "orbweave", "bin", "install.json"), "utf8"));
    assert.equal(receipt.channel, "beta");
  }
});

test("ORBWEAVE_VERSION and --bin-dir are honoured", { skip: !supported }, async () => {
  const { home, env } = sandbox();
  const bin = join(home, "tools");
  const result = await install("sh", { ...env, ORBWEAVE_VERSION: "1.3.0-beta.1" }, ["--bin-dir", bin]);
  assert.equal(result.code, 0, result.stderr);
  const { stdout } = await run(join(bin, "orbweave"), ["--version"]);
  assert.equal(stdout.trim(), "orbweave 1.3.0-beta.1");
});

function withCommand(env, name, body) {
  const dir = mkdtempSync(join(tmpdir(), "orbweave-bin-"));
  writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`);
  chmodSync(join(dir, name), 0o755);
  return { ...env, PATH: `${dir}:${env.PATH}` };
}

test("uninstall leaves the home folder as it was, upgrades included", { skip: !linux }, async () => {
  const { home, env } = sandbox();
  mkdirSync(join(home, ".local", "share", "icons"), { recursive: true });
  const before = readdirSync(home, { recursive: true }).sort();
  assert.equal((await install("sh", env)).code, 0);
  assert.equal((await install("sh", env, ["--version", "1.3.0-beta.1"])).code, 0);
  for (const left of ["new", "previous", "copying", "transaction.json", "history.json", "lock", "starting", "quit"]) {
    writeFileSync(join(home, ".local", "share", "orbweave", "bin", `.orbweave.${left}`), "");
  }
  const result = await install("sh", env, ["--uninstall"]);
  assert.equal(result.code, 0, result.stderr);
  assert.match(result.stdout, /Removed orbweave/);
  assert.deepEqual(readdirSync(home, { recursive: true }).sort(), before);
  const again = await install("sh", env, ["--uninstall"]);
  assert.notEqual(again.code, 0);
  assert.match(again.stderr, /found no orbweave/);
});

test("uninstall turns off its backup jobs and stops being the default browser", { skip: !linux || existsSync("/usr/share/applications/page.pulkit.orbweave.desktop") }, async () => {
  const { home, env } = sandbox();
  const exe = join(home, ".local", "share", "orbweave", "bin", "orbweave");
  const units = join(home, ".config", "systemd", "user");
  const table = join(home, "crontab");
  const calls = join(home, "calls");
  mkdirSync(units, { recursive: true });
  for (const [name, program] of [["orbweave-backup-daily", exe], ["orbweave-backup-other", "/usr/bin/orbweave"]]) {
    writeFileSync(join(units, `${name}.service`), `[Service]\nExecStart="${program}" "backup" "run"\n`);
    writeFileSync(join(units, `${name}.timer`), "[Timer]\nOnCalendar=daily\n");
  }
  writeFileSync(table, `0 1 * * * /bin/true\n# orbweave-backup:daily\n0 2 * * * ${exe} backup run\n# orbweave-backup:other\n0 3 * * * /usr/bin/orbweave backup run\n`);
  const apps = join(home, ".config", "mimeapps.list");
  writeFileSync(apps, "[Default Applications]\ntext/html=page.pulkit.orbweave.desktop;fox.desktop;\nx-scheme-handler/https=page.pulkit.orbweave.desktop\nimage/png=viewer.desktop\n");
  writeFileSync(join(home, ".config", "gnome-mimeapps.list"), "[Default Applications]\ntext/html=page.pulkit.orbweave.desktop;\n");
  const tools = withCommand(
    withCommand(env, "systemctl", `echo "$*" >> "${calls}"`),
    "crontab",
    `case "$1" in -l) cat "${table}" ;; -r) rm "${table}" ;; *) cat "$1" > "${table}.new"; mv "${table}.new" "${table}" ;; esac`,
  );
  assert.equal((await install("sh", tools)).code, 0);
  const result = await install("sh", tools, ["--uninstall"]);
  assert.equal(result.code, 0, result.stderr);
  assert.match(result.stdout, /Turned off the scheduled backups/);
  assert.deepEqual(readdirSync(units).sort(), ["orbweave-backup-other.service", "orbweave-backup-other.timer"]);
  assert.equal(readFileSync(calls, "utf8"), "--user disable --now orbweave-backup-daily.timer\n--user daemon-reload\n");
  assert.equal(readFileSync(table, "utf8"), "0 1 * * * /bin/true\n# orbweave-backup:other\n0 3 * * * /usr/bin/orbweave backup run\n");
  assert.equal(readFileSync(apps, "utf8"), "[Default Applications]\ntext/html=fox.desktop;\nimage/png=viewer.desktop\n");
  assert.ok(!existsSync(join(home, ".config", "gnome-mimeapps.list")));
});

test("a system that blocks the page sandbox gets a profile for this install", { skip: !linux || existsSync("/etc/apparmor.d/bwrap-userns-restrict") || existsSync("/.dockerenv") }, async () => {
  const { home, env } = sandbox();
  const blocked = withCommand(env, "cat", `case "$1" in /proc/sys/kernel/apparmor_*) echo 1 ;; *) exec /bin/cat "$@" ;; esac`);
  const result = await install("sh", blocked);
  assert.equal(result.code, 0, result.stderr);
  const bin = join(home, ".local", "share", "orbweave", "bin");
  assert.match(result.stdout, /blocks the sandbox[\s\S]*sudo cp '.*apparmor-profile' .* && sudo apparmor_parser -r/);
  assert.ok(readFileSync(join(bin, "apparmor-profile"), "utf8").includes(`"${join(bin, "orbweave")}" flags=(unconfined) {\n  userns,\n}`));
  assert.equal((await install("sh", blocked, ["--uninstall"])).code, 0);
  assert.ok(!existsSync(bin));
});

test("uninstall keeps browser data and an orbweave command from elsewhere", { skip: !linux }, async () => {
  const { home, env } = sandbox();
  assert.equal((await install("sh", env)).code, 0);
  const data = join(home, ".local", "share", "orbweave", "spaces.json");
  writeFileSync(data, "{}\n");
  const other = join(home, "other");
  mkdirSync(other);
  writeFileSync(join(other, "orbweave"), "someone else\n");
  assert.equal((await install("sh", env, ["--uninstall", "--bin-dir", other])).code, 0);
  assert.equal(readFileSync(data, "utf8"), "{}\n");
  assert.equal(readFileSync(join(other, "orbweave"), "utf8"), "someone else\n");
  assert.ok(!existsSync(join(home, ".local", "share", "orbweave", "bin")));
});

test("a system with an older glibc keeps its working install", { skip: !linux }, async () => {
  const { home, env } = sandbox();
  assert.equal((await install("sh", env)).code, 0);
  const old = withCommand(env, "ldd", `[ "$1" = --version ] && exit 0\necho "$1: /lib/libc.so.6: version \\\`GLIBC_2.39' not found (required by $1)" >&2\nexit 1`);
  const result = await install("sh", old, ["--version", "1.3.0-beta.1"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /needs glibc 2\.39 or newer/);
  const { stdout } = await run(join(home, ".local", "bin", "orbweave"), ["--version"]);
  assert.equal(stdout.trim(), "orbweave 1.2.3");
});

test("a musl system is told to use the Docker image", { skip: !linux }, async () => {
  const { home, env } = sandbox();
  const result = await install("sh", withCommand(env, "ldd", 'echo "musl libc (x86_64)" >&2; exit 1'));
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /needs? glibc.*musl.*docker run/);
  assert.deepEqual(readdirSync(home), []);
});

test("a checksum mismatch stops the install", { skip: !supported }, async () => {
  const tampered = buildRelease("9.9.9").assets;
  const target = platform() === "darwin" ? "macos-universal.app.zip" : `${linuxTarget()}.tar.gz`;
  const sums = join(tampered, "SHA256SUMS");
  writeFileSync(
    sums,
    readFileSync(sums, "utf8").replace(new RegExp(`^[0-9a-f]{64}(  orbweave-9\\.9\\.9-${target.replace(/\./g, "\\.")})$`, "m"), `${"0".repeat(64)}$1`),
  );
  releases["9.9.9"] = tampered;
  const { home, env } = sandbox();
  const result = await install("sh", env, ["--version", "9.9.9"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /checksum mismatch/);
  assert.ok(!existsSync(join(home, ".local", "bin", "orbweave")));
});

test("a missing version fails with a clear message", { skip: !supported }, async () => {
  const { env } = sandbox();
  const result = await install("sh", env, ["--version", "0.0.1"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /could not download SHA256SUMS for v0\.0\.1/);
});

test("no release yet fails with a clear message", { skip: !supported }, async () => {
  const empty = await serveReleases({});
  try {
    const { env } = sandbox();
    const result = await install("sh", { ...env, ORBWEAVE_RELEASES_URL: empty.url });
    assert.notEqual(result.code, 0);
    assert.match(result.stderr, /could not find the latest release/);
  } finally {
    await empty.close();
  }
});

test("unknown options print usage", { skip: !supported }, async () => {
  const { env } = sandbox();
  const result = await install("sh", env, ["--frobnicate"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /Usage: install\.sh/);
  assert.match(result.stderr, /unknown option --frobnicate/);
});

test("a non-http releases URL is refused", { skip: !supported }, async () => {
  const { env } = sandbox();
  const result = await install("sh", { ...env, ORBWEAVE_RELEASES_URL: "file:///etc" });
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /must be an http or https URL/);
});
