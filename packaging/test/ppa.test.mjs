import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { SERIES, packageVersion, render, write } from "../ppa/debian.mjs";

const DATE = new Date(Date.UTC(2026, 0, 2, 3, 4, 5));

test("every series renders with its own version suffix and Rust toolchain", () => {
  for (const [series, { release, rust }] of Object.entries(SERIES)) {
    const files = render("1.2.3", series, DATE);
    assert.ok(files.changelog.startsWith(`orbweave (1.2.3-1~ubuntu${release}) ${series}; urgency=medium\n`), series);
    assert.ok(files.control.includes(`cargo-${rust}, rustc-${rust}`), series);
    assert.ok(files.rules.includes(`/usr/lib/rust-${rust}/bin`), series);
    assert.equal(packageVersion("1.2.3", series), `1.2.3-1~ubuntu${release}`);
  }
});

test("series are listed oldest first so package versions only grow", () => {
  const releases = Object.values(SERIES).map(({ release }) => release.split(".").map(Number));
  const sorted = [...releases].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  assert.deepEqual(releases, sorted);
});

test("the rules build offline from vendored crates and mark the install as apt", () => {
  const { rules } = render("1.2.3", "noble", DATE);
  assert.match(rules, /^\tdh \$@$/m);
  assert.match(rules, /^\tcargo build --release --locked --offline --package orbweave \$\(VENDORED\)$/m);
  assert.match(rules, /^export ORBWEAVE_INSTALL_SOURCE := apt$/m);
  assert.match(rules, /source\.crates-io\.replace-with="vendored-sources"/);
  assert.doesNotMatch(rules, /^ {2,}\S/m);
});

test("the package needs the WebKitGTK 6.0 runtime and the libraries orbweave opens at run time", () => {
  const { control } = render("1.2.3", "noble", DATE);
  const depends = /^Depends: (.*)$/m.exec(control)[1];
  for (const name of ["libwebkitgtk-6.0-4", "libgtk-4-1", "glib-networking", "libsecret-1-0", "libgcrypt20", "libsoup-3.0-0"]) {
    assert.ok(depends.includes(name), name);
  }
  assert.match(control, /^Build-Depends: .*libwebkitgtk-6\.0-dev/m);
  assert.match(control, /^Architecture: amd64 arm64$/m);
});

test("the changelog date is RFC 2822 and the copyright carries the MIT text", () => {
  const files = render("1.2.3", "noble", DATE);
  assert.ok(files.changelog.includes("  Fri, 02 Jan 2026 03:04:05 +0000\n"));
  assert.match(files.copyright, /^ Permission is hereby granted/m);
  assert.match(files.copyright, /^License: CC0-1\.0\n \S/m);
  assert.equal(files["source/format"], "3.0 (quilt)\n");
});

test("the maintainer scripts register and remove the browser alternatives", () => {
  const files = render("1.2.3", "noble", DATE);
  assert.match(files["orbweave.postinst"], /update-alternatives --install \/usr\/bin\/x-www-browser x-www-browser \/usr\/bin\/orbweave 40/);
  assert.match(files["orbweave.prerm"], /update-alternatives --remove x-www-browser \/usr\/bin\/orbweave/);
  const debian = join(mkdtempSync(join(tmpdir(), "orbweave-debian-")), "debian");
  write(files, debian);
  if (process.platform !== "win32") {
    for (const name of ["rules", "orbweave.postinst", "orbweave.prerm"]) {
      assert.ok(statSync(join(debian, name)).mode & 0o100, `${name} is executable`);
    }
  }
});

test("prereleases and unknown series are refused", () => {
  assert.throws(() => render("1.2.3-beta.1", "noble", DATE), /stable versions/);
  assert.throws(() => render("v1.2.3", "noble", DATE), /stable versions/);
  assert.throws(() => render("1.2.3", "jammy", DATE), /unknown series/);
});

test("the package lets the page sandbox run where the system blocks user namespaces", () => {
  const { control, rules } = render("1.2.3", "noble", DATE);
  assert.match(control, /^Build-Depends: .*dh-apparmor/m);
  assert.match(rules, /^\tinstall .* packaging\/linux\/orbweave\.apparmor \$\(PACKAGE\)\/etc\/apparmor\.d\/orbweave$/m);
  assert.match(rules, /^\tdh_apparmor --package=orbweave --profile-name=orbweave$/m);
  const profile = readFileSync(join(import.meta.dirname, "..", "linux", "orbweave.apparmor"), "utf8");
  assert.match(profile, /^profile orbweave \/usr\/bin\/orbweave flags=\(unconfined\) \{\n {2}userns,$/m);
});
