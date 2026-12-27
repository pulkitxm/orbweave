import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildIco, pngSize } from "../scripts/ico.mjs";
import {
  RELEASE_FILES,
  TEMPLATES,
  changeNotes,
  channelOf,
  fill,
  parseSums,
  productCode,
  pypiVersion,
  releaseNotes,
  render,
  srcinfo,
  variables,
} from "../scripts/render.mjs";

const VERSION = "1.2.3";

function fakeSums(version) {
  return RELEASE_FILES
    .map((suffix) => `${createHash("sha256").update(suffix).digest("hex")}  orbweave-${version}-${suffix}`)
    .join("\n");
}

function renderAll(version = VERSION) {
  const out = mkdtempSync(join(tmpdir(), "orbweave-render-"));
  const written = render({ version, sums: parseSums(fakeSums(version)), date: "2026-12-24", out });
  return { out, written, read: (path) => readFileSync(join(out, path), "utf8") };
}

test("channels follow the tag", () => {
  assert.equal(channelOf("1.2.3"), "stable");
  assert.equal(channelOf("1.2.3-beta.4"), "beta");
  assert.equal(channelOf("1.2.3-nightly.20261224"), "nightly");
  assert.throws(() => channelOf("1.2.3-rc.1"), /not beta or nightly/);
  assert.throws(() => channelOf("v1.2.3"), /not semver/);
  assert.throws(() => channelOf("1.2"), /not semver/);
});

test("PyPI versions map prereleases to PEP 440", () => {
  assert.equal(pypiVersion("1.2.3"), "1.2.3");
  assert.equal(pypiVersion("1.2.3-beta.4"), "1.2.3b4");
  assert.equal(pypiVersion("1.2.3-nightly.20261224"), "1.2.3.dev20261224");
  assert.throws(() => pypiVersion("1.2.3-beta"), /beta\.<n>/);
  assert.throws(() => pypiVersion("1.2.3-rc.1"), /not beta or nightly/);
});

test("wrapper versions match the workspace version", () => {
  const root = join(import.meta.dirname, "..", "..");
  const read = (...parts) => readFileSync(join(root, ...parts), "utf8").replaceAll("\r\n", "\n");
  const cargo = read("Cargo.toml");
  const workspace = /^\[workspace\.package\]\nversion = "([^"]+)"$/m.exec(cargo)[1];
  const npm = JSON.parse(read("packages", "npm", "package.json")).version;
  const pypi = /^version = "([^"]+)"$/m.exec(read("packages", "pypi", "pyproject.toml"))[1];
  assert.equal(npm, workspace);
  assert.equal(pypi, pypiVersion(workspace));
});

test("SHA256SUMS parses text and binary markers and rejects junk", () => {
  const sha = "a".repeat(64);
  const sums = parseSums(`${sha}  orbweave-1.2.3-linux-x64.tar.gz\n${sha} *orbweave-1.2.3-windows-x64.zip\n`);
  assert.equal(sums.get("orbweave-1.2.3-linux-x64.tar.gz"), sha);
  assert.equal(sums.get("orbweave-1.2.3-windows-x64.zip"), sha);
  assert.throws(() => parseSums("nothex  file\n"), /SHA256SUMS line/);
});

test("every asset needs a checksum", () => {
  const sums = parseSums(fakeSums(VERSION));
  sums.delete(`orbweave-${VERSION}-windows-arm64.msi`);
  assert.throws(() => variables({ version: VERSION, sums, date: "2026-12-24" }), /windows-arm64\.msi/);
});

test("a release without one of its files is not rendered", () => {
  const out = mkdtempSync(join(tmpdir(), "orbweave-render-"));
  for (const suffix of RELEASE_FILES) {
    const sums = parseSums(fakeSums(VERSION));
    sums.delete(`orbweave-${VERSION}-${suffix}`);
    assert.throws(
      () => render({ version: VERSION, sums, date: "2026-12-24", out }),
      (error) => error.message.endsWith(`no entry for orbweave-${VERSION}-${suffix}`),
      suffix,
    );
  }
  assert.equal(RELEASE_FILES.length, 14);
  assert.equal(new Set(RELEASE_FILES).size, RELEASE_FILES.length);
});

test("unknown placeholders fail instead of leaking", () => {
  assert.equal(fill("a @VERSION@ b", { VERSION: "1" }), "a 1 b");
  assert.throws(() => fill("@NOPE@", {}), /no value for @NOPE@/);
});

test("MSI product codes are stable GUIDs per version and arch", () => {
  const x64 = productCode("1.2.3", "x64");
  assert.match(x64, /^[0-9A-F]{8}-[0-9A-F]{4}-5[0-9A-F]{3}-[89AB][0-9A-F]{3}-[0-9A-F]{12}$/);
  assert.equal(x64, productCode("1.2.3", "x64"));
  assert.notEqual(x64, productCode("1.2.3", "arm64"));
  assert.notEqual(x64, productCode("1.2.4", "x64"));
});

test("render fills every template with no placeholder left", () => {
  const { written, read } = renderAll();
  assert.deepEqual(written, [...TEMPLATES.map(([, to]) => to), "aur/.SRCINFO", "notes.md"]);
  for (const path of written) {
    const text = read(path);
    assert.doesNotMatch(text, /@[A-Z0-9_]+@/, path);
    assert.doesNotMatch(text, /\u2014/, path);
  }
});

test("the cask points at the app zip and both Linux tarballs", () => {
  const { read } = renderAll();
  const cask = read("homebrew/orbweave.rb");
  const sums = parseSums(fakeSums(VERSION));
  assert.match(cask, /version "1\.2\.3"/);
  assert.ok(cask.includes(`sha256 "${sums.get("orbweave-1.2.3-macos-universal.app.zip")}"`));
  assert.ok(cask.includes(`sha256 "${sums.get("orbweave-1.2.3-linux-x64.tar.gz")}"`));
  assert.ok(cask.includes(`sha256 "${sums.get("orbweave-1.2.3-linux-arm64.tar.gz")}"`));
  assert.ok(cask.includes('app "Orbweave.app"'));
  assert.ok(cask.includes("orbweave-#{version}-macos-universal.app.zip"));
});

test("only the macOS cask auto updates, so brew upgrade still updates the Linux binary", () => {
  const cask = renderAll().read("homebrew/orbweave.rb");
  const macos = /^  on_macos do\n([\s\S]*?)^  end$/m.exec(cask);
  assert.ok(macos, "the cask has an on_macos block");
  assert.match(macos[1], /^    auto_updates true$/m);
  assert.equal(cask.match(/auto_updates/g).length, 1);
});

test("the scoop manifest is valid JSON with both architectures", () => {
  const { read } = renderAll();
  const manifest = JSON.parse(read("scoop/orbweave.json"));
  const sums = parseSums(fakeSums(VERSION));
  assert.equal(manifest.version, VERSION);
  assert.equal(manifest.architecture["64bit"].hash, sums.get("orbweave-1.2.3-windows-x64.zip"));
  assert.equal(manifest.architecture.arm64.hash, sums.get("orbweave-1.2.3-windows-arm64.zip"));
  assert.equal(manifest.architecture.arm64.extract_dir, "orbweave-1.2.3-windows-arm64");
  assert.equal(manifest.bin, "orbweave.exe");
  assert.match(manifest.autoupdate.architecture["64bit"].url, /\$version/);
});

test("winget manifests carry uppercase hashes and product codes", () => {
  const { read } = renderAll();
  const installer = read("winget/Pulkitxm.Orbweave.installer.yaml");
  const sums = parseSums(fakeSums(VERSION));
  assert.ok(installer.includes(`InstallerSha256: "${sums.get("orbweave-1.2.3-windows-x64.msi").toUpperCase()}"`));
  assert.ok(installer.includes(`ProductCode: "{${productCode(VERSION, "arm64")}}"`));
  assert.match(installer, /Scope: user/);
  assert.match(installer, /ReleaseDate: "2026-12-24"/);
  for (const [name, type] of [["Pulkitxm.Orbweave.yaml", "version"], ["Pulkitxm.Orbweave.installer.yaml", "installer"], ["Pulkitxm.Orbweave.locale.en-US.yaml", "defaultLocale"]]) {
    const text = read(`winget/${name}`);
    assert.equal(text.split("\n")[0], `# yaml-language-server: $schema=https://aka.ms/winget-manifest.${type}.1.10.0.schema.json`);
    assert.ok(text.includes(`ManifestType: ${type}\n`));
    assert.match(text, /^PackageIdentifier: Pulkitxm\.Orbweave$/m);
    assert.match(text, /^PackageVersion: "1\.2\.3"$/m);
    assert.match(text, /^ManifestVersion: 1\.10\.0$/m);
  }
});

test("chocolatey installs the portable zip for the running architecture", () => {
  const { read } = renderAll();
  const nuspec = read("chocolatey/orbweave.nuspec");
  assert.match(nuspec, /<version>1\.2\.3<\/version>/);
  const install = read("chocolatey/tools/chocolateyinstall.ps1");
  const sums = parseSums(fakeSums(VERSION));
  assert.ok(install.includes(sums.get("orbweave-1.2.3-windows-x64.zip")));
  assert.ok(install.includes(sums.get("orbweave-1.2.3-windows-arm64.zip")));
  assert.ok(install.includes("orbweave-1.2.3-windows-$arch"));
});

test("the AUR package has a matching .SRCINFO", () => {
  const { read } = renderAll();
  const pkgbuild = read("aur/PKGBUILD");
  assert.match(pkgbuild, /^pkgver=1\.2\.3$/m);
  const info = read("aur/.SRCINFO");
  assert.equal(info, srcinfo(pkgbuild));
  assert.match(info, /^pkgbase = orbweave-bin$/m);
  assert.match(info, /^\tpkgver = 1\.2\.3$/m);
  assert.match(info, /^\tdepends = webkitgtk-6\.0$/m);
  assert.match(info, /^\tsource_x86_64 = https:\/\/github\.com\/pulkitxm\/orbweave\/releases\/download\/v1\.2\.3\/orbweave-1\.2\.3-linux-x64\.tar\.gz$/m);
  assert.match(info, /^\toptdepends = gst-libav: H\.264 video$/m);
  assert.match(info, /^pkgname = orbweave-bin$/m);
});

test("AUR versions replace dashes", () => {
  const { read } = renderAll("1.2.3-beta.1");
  assert.match(read("aur/PKGBUILD"), /^pkgver=1\.2\.3_beta\.1$/m);
  assert.match(read("aur/PKGBUILD"), /^_version=1\.2\.3-beta\.1$/m);
});

test("snapcraft gets the version and both architectures", () => {
  const { read } = renderAll();
  const snap = read("snap/snapcraft.yaml");
  assert.match(snap, /^version: "1\.2\.3"$/m);
  assert.match(snap, /^confinement: strict$/m);
  assert.ok(snap.includes("orbweave-1.2.3-linux-x64.tar.gz"));
  assert.ok(snap.includes("orbweave-1.2.3-linux-arm64.tar.gz"));
});

test("release notes list the install commands", () => {
  const notes = releaseNotes(VERSION);
  assert.match(notes, /install\.sh/);
  assert.match(notes, /Open Anyway/);
  assert.match(notes, /ghcr\.io\/pulkitxm\/orbweave:1\.2\.3/);
  assert.ok(notes.startsWith("## Install\n"));
});

test("the change notes of a version open its release notes", () => {
  const packaging = mkdtempSync(join(tmpdir(), "orbweave-notes-"));
  assert.throws(() => changeNotes(VERSION, packaging), /packaging\/notes\/1\.2\.3\.md is missing or empty/);
  mkdirSync(join(packaging, "notes"));
  writeFileSync(join(packaging, "notes", `${VERSION}.md`), "\r\n");
  assert.throws(() => releaseNotes(VERSION, packaging), /missing or empty/);
  writeFileSync(join(packaging, "notes", `${VERSION}.md`), "## What's new\r\n\r\n- Faster.\r\n");
  assert.ok(releaseNotes(VERSION, packaging).startsWith("## What's new\n\n- Faster.\n\n## Install\n"));
});

test("the written change notes are named after a version and say what is new", () => {
  const notes = join(import.meta.dirname, "..", "notes");
  for (const name of readdirSync(notes)) {
    const version = name.replace(/\.md$/, "");
    channelOf(version);
    assert.match(changeNotes(version), /^## What's new\n\n- /, name);
  }
});

test("the ICO writer embeds PNG frames", () => {
  const icons = join(import.meta.dirname, "..", "icons");
  const pngs = ["16.png", "32.png", "256.png"].map((name) => readFileSync(join(icons, name)));
  assert.deepEqual(pngSize(pngs[2]), { width: 256, height: 256 });
  const ico = buildIco(pngs);
  assert.equal(ico.readUInt16LE(2), 1);
  assert.equal(ico.readUInt16LE(4), 3);
  assert.equal(ico.readUInt8(6 + 32), 0);
  const firstOffset = ico.readUInt32LE(6 + 12);
  assert.equal(firstOffset, 6 + 16 * 3);
  assert.equal(ico.subarray(firstOffset, firstOffset + 8).toString("hex"), "89504e470d0a1a0a");
  assert.throws(() => buildIco([readFileSync(join(icons, "512.png"))]), /larger than 256/);
});

test("the committed icon set is complete", () => {
  const icons = readdirSync(join(import.meta.dirname, "..", "icons")).sort();
  assert.deepEqual(icons, ["128.png", "16.png", "256.png", "32.png", "48.png", "512.png", "64.png"]);
  for (const name of icons) {
    const size = Number(name.split(".")[0]);
    assert.deepEqual(pngSize(readFileSync(join(import.meta.dirname, "..", "icons", name))), { width: size, height: size });
  }
});
