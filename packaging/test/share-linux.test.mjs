import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { gunzipSync } from "node:zlib";
import { control } from "../ppa/debian.mjs";
import { ROOT } from "./fake-release.mjs";

const skip = process.platform === "win32";
const SCRIPTS = join(ROOT, "packaging", "scripts");
const ID = "page.pulkit.orbweave";
const SIZES = [16, 32, 48, 64, 128, 256, 512];
const COMPLETIONS = ["bash-completion/completions/orbweave", "fish/vendor_completions.d/orbweave.fish", "zsh/site-functions/_orbweave"];
const FILES = [
  `applications/${ID}.desktop`,
  `icons/hicolor/scalable/apps/${ID}.svg`,
  ...SIZES.map((size) => `icons/hicolor/${size}x${size}/apps/${ID}.png`),
  "man/man1/orbweave.1.gz",
  `metainfo/${ID}.metainfo.xml`,
];
const COMPLETING = `if [ "$1" = completions ]; then echo "script for $2"; else echo "Run 'orbweave completions <bash|zsh|fish>'"; fi`;

const read = (...parts) => readFileSync(join(ROOT, ...parts), "utf8");

function scratch() {
  return mkdtempSync(join(tmpdir(), "orbweave-share-"));
}

function fakeBinary(body) {
  const path = join(scratch(), "orbweave");
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
  return path;
}

function filesUnder(folder) {
  return readdirSync(folder, { recursive: true })
    .filter((name) => statSync(join(folder, name)).isFile())
    .sort();
}

function share(body) {
  const out = join(scratch(), "share");
  const result = spawnSync("sh", [join(SCRIPTS, "share-linux.sh"), "1.2.3", "2026-01-02", fakeBinary(body), out], { encoding: "utf8" });
  return { out, ...result };
}

test("the share folder holds every file, readable by everyone", { skip }, () => {
  const { out, status, stderr } = share(COMPLETING);
  assert.equal(status, 0, stderr);
  assert.deepEqual(filesUnder(out), [...FILES, ...COMPLETIONS].sort());
  for (const name of filesUnder(out)) {
    assert.equal(statSync(join(out, name)).mode & 0o777, 0o644, name);
  }
  assert.match(readFileSync(join(out, `metainfo/${ID}.metainfo.xml`), "utf8"), /<release version="1\.2\.3" date="2026-01-02"\/>/);
  assert.equal(gunzipSync(readFileSync(join(out, "man/man1/orbweave.1.gz"))).toString(), read("packaging", "linux", "orbweave.1"));
  for (const [index, shell] of ["bash", "fish", "zsh"].entries()) {
    assert.equal(readFileSync(join(out, COMPLETIONS[index]), "utf8"), `script for ${shell}\n`);
  }
});

test("a program without a completions command gets none, and one that cannot start stops the script", { skip }, () => {
  const without = share('echo "Usage: orbweave"');
  assert.equal(without.status, 0, without.stderr);
  assert.match(without.stderr, /no completions command/);
  assert.deepEqual(filesUnder(without.out), [...FILES].sort());
  assert.notEqual(share("exit 1").status, 0);
});

test("the archive has a fixed list of files, sorted and owned by root under GNU tar", { skip }, () => {
  const out = scratch();
  execFileSync("sh", [join(SCRIPTS, "bundle-linux.sh"), "1.2.3", "linux-x64", fakeBinary(COMPLETING), out], { stdio: "pipe" });
  const name = "orbweave-1.2.3-linux-x64";
  assert.deepEqual(readdirSync(out).sort(), [name, `${name}.tar.gz`]);
  const list = (flags) => execFileSync("tar", [flags, join(out, `${name}.tar.gz`)], { encoding: "utf8" }).trim().split("\n");
  const entries = list("-tzf");
  const expected = ["LICENSE", "README.md", "bin/orbweave", ...[...FILES, ...COMPLETIONS].map((file) => `share/${file}`)];
  assert.deepEqual(
    entries.filter((entry) => !entry.endsWith("/")).sort(),
    expected.map((file) => `${name}/${file}`).sort(),
  );
  if (execFileSync("tar", ["--version"], { encoding: "utf8" }).includes("GNU tar")) {
    assert.deepEqual(entries, [...entries].sort());
    for (const line of list("-tvzf")) {
      assert.match(line, /^\S+ (0\/0|root\/root) /);
    }
  }
});

test("every Linux package names GTK 4 and WebKitGTK 6.0 itself", () => {
  assert.match(control("noble"), /^Depends: .*libgtk-4-1, libwebkitgtk-6\.0-4,/m);
  assert.match(read("packaging", "aur", "PKGBUILD"), /^depends=\('gtk4' 'webkitgtk-6\.0'/m);
  const snap = read("packaging", "snap", "snapcraft.yaml");
  assert.match(snap, /^ {4}extensions: \[gnome\]$/m);
  assert.match(snap, /^ {6}- libwebkitgtk-6\.0-4$/m);
});
