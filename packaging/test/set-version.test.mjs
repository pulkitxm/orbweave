import assert from "node:assert/strict";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { setVersion, workspaceVersion } from "../scripts/set-version.mjs";
import { ROOT } from "./fake-release.mjs";

const FILES = ["Cargo.toml", "Cargo.lock", "packages/npm/package.json", "packages/pypi/pyproject.toml"];

function copy({ crlf = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), "orbweave-version-"));
  for (const path of FILES) {
    mkdirSync(join(root, path, ".."), { recursive: true });
    cpSync(join(ROOT, path), join(root, path));
    if (crlf) {
      const text = readFileSync(join(root, path), "utf8").replaceAll("\r\n", "\n");
      writeFileSync(join(root, path), text.replaceAll("\n", "\r\n"));
    }
  }
  return { root, read: (path) => readFileSync(join(root, path), "utf8").replaceAll("\r\n", "\n") };
}

test("a nightly version reaches the workspace, every path dependency, the lock file and both wrappers", () => {
  const { root, read } = copy();
  const before = workspaceVersion(read("Cargo.toml"));
  setVersion("0.9.0-nightly.20261225", root);
  const cargo = read("Cargo.toml");
  assert.equal(workspaceVersion(cargo), "0.9.0-nightly.20261225");
  const deps = [...cargo.matchAll(/^orbweave-[a-z]+ = \{ path = "[^"]+", version = "([^"]+)" \}$/gm)].map((m) => m[1]);
  assert.ok(deps.length >= 9);
  assert.ok(deps.every((v) => v === "0.9.0-nightly.20261225"), deps.join(","));
  assert.match(cargo, /^serde = \{ version = "1", features = \["derive"\] \}$/m);
  const lock = read("Cargo.lock");
  for (const block of lock.split("\n[[package]]\n").slice(1)) {
    const version = /^version = "([^"]+)"$/m.exec(block)[1];
    if (/^source = /m.test(block)) {
      assert.notEqual(version, "0.9.0-nightly.20261225", block);
    } else {
      assert.equal(version, "0.9.0-nightly.20261225", block);
    }
  }
  assert.ok(lock.includes(`name = "orbweave"\nversion = "0.9.0-nightly.20261225"`));
  assert.equal(JSON.parse(read("packages/npm/package.json")).version, "0.9.0-nightly.20261225");
  assert.match(read("packages/pypi/pyproject.toml"), /^version = "0\.9\.0\.dev20261225"$/m);
  assert.notEqual(before, "0.9.0-nightly.20261225");
});

test("only the version line of package.json changes", () => {
  const { root, read } = copy();
  const original = readFileSync(join(ROOT, "packages/npm/package.json"), "utf8").replaceAll("\r\n", "\n");
  setVersion("0.9.0-beta.2", root);
  const changed = read("packages/npm/package.json").split("\n");
  const diff = original.split("\n").filter((line, i) => line !== changed[i]);
  assert.equal(diff.length, 1);
  assert.match(diff[0], /"version"/);
});

test("Windows line endings survive", () => {
  const { root } = copy({ crlf: true });
  setVersion("0.9.0", root);
  const cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  assert.ok(cargo.includes('version = "0.9.0"\r\n'));
  assert.doesNotMatch(cargo, /[^\r]\n/);
});

test("invalid versions are refused", () => {
  const { root } = copy();
  assert.throws(() => setVersion("v1.2.3", root), /not semver/);
  assert.throws(() => setVersion("1.2.3-rc.1", root), /not beta or nightly/);
});
