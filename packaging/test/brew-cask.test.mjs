import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { after, test } from "node:test";
import { ASSETS as ASSET_SUFFIXES, fill, variables } from "../scripts/render.mjs";
import { ROOT, sha256 } from "./fake-release.mjs";

const ASSETS = process.env.ORBWEAVE_ASSETS;
const VERSION = process.env.ORBWEAVE_ASSETS_VERSION;
const TAP = "orbweave-ci/local";
const skip =
  !ASSETS || !VERSION || process.env.ORBWEAVE_BREW_CASK !== "1"
    ? "set ORBWEAVE_ASSETS, ORBWEAVE_ASSETS_VERSION and ORBWEAVE_BREW_CASK=1; this installs into the machine's Homebrew"
    : false;

const env = { ...process.env, HOMEBREW_NO_AUTO_UPDATE: "1", HOMEBREW_NO_ANALYTICS: "1", HOMEBREW_NO_INSTALL_CLEANUP: "1" };

function brew(...args) {
  return execFileSync("brew", args, { env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
}

let installed = false;
let appdir = null;

after(() => {
  if (skip) {
    return;
  }
  if (installed) {
    brew("uninstall", "--cask", `${TAP}/orbweave`);
  }
  try {
    brew("untap", TAP);
  } catch {}
  if (appdir) {
    rmSync(appdir, { recursive: true, force: true });
  }
});

test("the Homebrew cask installs the built release and links the orbweave command", { skip }, () => {
  const dir = resolve(ASSETS);
  const present = new Set(readdirSync(dir));
  const sums = new Map();
  for (const suffix of Object.values(ASSET_SUFFIXES)) {
    const name = `orbweave-${VERSION}-${suffix}`;
    sums.set(name, present.has(name) ? sha256(join(dir, name)) : "0".repeat(64));
  }
  const template = readFileSync(join(ROOT, "packaging", "homebrew", "orbweave.rb"), "utf8");
  const cask = fill(template, variables({ version: VERSION, sums, date: "2026-12-25" })).replaceAll(
    "https://github.com/pulkitxm/orbweave/releases/download/v#{version}",
    `file://${dir}`,
  );

  brew("tap-new", "--no-git", TAP);
  const tapDir = join(brew("--repository").trim(), "Library", "Taps", "orbweave-ci", "homebrew-local");
  mkdirSync(join(tapDir, "Casks"), { recursive: true });
  writeFileSync(join(tapDir, "Casks", "orbweave.rb"), cask);

  const args = ["install", "--cask"];
  appdir = process.platform === "darwin" ? mkdtempSync(join(tmpdir(), "orbweave-appdir-")) : null;
  if (appdir) {
    args.push(`--appdir=${appdir}`);
  }
  brew(...args, `${TAP}/orbweave`);
  installed = true;

  if (appdir) {
    const app = join(appdir, "Orbweave.app");
    assert.ok(existsSync(join(app, "Contents", "MacOS", "orbweave")), "the cask moved Orbweave.app into the app dir");
    execFileSync("xattr", ["-dr", "com.apple.quarantine", app]);
  }
  const command = join(brew("--prefix").trim(), "bin", "orbweave");
  const out = execFileSync(command, ["--version"], { encoding: "utf8" });
  assert.match(out, new RegExp(`\\b${VERSION.replace(/\./g, "\\.")}\\b`));

  const info = JSON.parse(brew("info", "--cask", "--json=v2", `${TAP}/orbweave`)).casks[0];
  assert.equal(Boolean(info.auto_updates), process.platform === "darwin");
});
