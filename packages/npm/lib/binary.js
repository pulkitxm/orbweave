import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const PACKAGE_DIR = join(dirname(fileURLToPath(import.meta.url)), "..");
export const DEFAULT_RELEASES = "https://github.com/pulkitxm/orbweave/releases";

export function packageVersion(dir = PACKAGE_DIR) {
  return JSON.parse(readFileSync(join(dir, "package.json"), "utf8")).version;
}

export function targetFor(platform = process.platform, arch = process.arch) {
  if (platform === "darwin" && (arch === "arm64" || arch === "x64")) {
    return { target: "macos-universal", exe: "orbweave" };
  }
  if (platform === "linux" && (arch === "x64" || arch === "arm64")) {
    return { target: `linux-${arch}`, exe: "orbweave" };
  }
  if (platform === "win32" && (arch === "x64" || arch === "arm64")) {
    return { target: `windows-${arch}`, exe: "orbweave.exe" };
  }
  throw new Error(`orbweave has no build for ${platform} ${arch}; it ships macOS, Windows and Linux builds for x64 and arm64`);
}

export function assetName(version, target) {
  return `orbweave-${version}-${target}${target.startsWith("windows-") ? ".exe" : ""}`;
}

export function expectedSha(sums, name) {
  for (const line of sums.split("\n")) {
    const match = /^([0-9a-f]{64}) [ *](.+)$/.exec(line.trim());
    if (match && match[2] === name) {
      return match[1];
    }
  }
  return null;
}

function cacheRoot() {
  if (process.env.ORBWEAVE_NPM_CACHE) {
    return process.env.ORBWEAVE_NPM_CACHE;
  }
  if (process.platform === "win32") {
    return join(process.env.LOCALAPPDATA ?? join(homedir(), "AppData", "Local"), "orbweave", "npm");
  }
  if (process.platform === "darwin") {
    return join(homedir(), "Library", "Caches", "orbweave", "npm");
  }
  return join(process.env.XDG_CACHE_HOME ?? join(homedir(), ".cache"), "orbweave", "npm");
}

function writable(dir) {
  try {
    mkdirSync(dir, { recursive: true });
    const probe = join(dir, `.probe-${process.pid}`);
    writeFileSync(probe, "");
    rmSync(probe);
    return true;
  } catch {
    return false;
  }
}

export function binaryPath({ version = packageVersion(), platform = process.platform, arch = process.arch } = {}) {
  const { exe } = targetFor(platform, arch);
  const local = join(PACKAGE_DIR, "vendor", version, exe);
  if (existsSync(local)) {
    return local;
  }
  const cached = join(cacheRoot(), version, exe);
  if (existsSync(cached)) {
    return cached;
  }
  return writable(join(PACKAGE_DIR, "vendor", version)) ? local : cached;
}

async function download(url) {
  const response = await fetch(url, { redirect: "follow" });
  if (!response.ok) {
    throw new Error(`GET ${url} answered ${response.status}`);
  }
  return Buffer.from(await response.arrayBuffer());
}

export async function ensureBinary({ version = packageVersion(), log = () => {} } = {}) {
  if (process.env.ORBWEAVE_BINARY) {
    return process.env.ORBWEAVE_BINARY;
  }
  const path = binaryPath({ version });
  if (existsSync(path)) {
    return path;
  }
  const releases = (process.env.ORBWEAVE_RELEASES_URL ?? DEFAULT_RELEASES).replace(/\/+$/, "");
  if (!/^https?:\/\//.test(releases)) {
    throw new Error("ORBWEAVE_RELEASES_URL must be an http or https URL");
  }
  const { target } = targetFor();
  const name = assetName(version, target);
  const base = `${releases}/download/v${version}`;
  log(`orbweave: downloading ${name}`);
  const sums = (await download(`${base}/SHA256SUMS`)).toString("utf8");
  const expected = expectedSha(sums, name);
  if (!expected) {
    throw new Error(`SHA256SUMS of v${version} has no entry for ${name}`);
  }
  const body = await download(`${base}/${name}`);
  const actual = createHash("sha256").update(body).digest("hex");
  if (actual !== expected) {
    throw new Error(`checksum mismatch for ${name}: expected ${expected}, got ${actual}`);
  }
  mkdirSync(dirname(path), { recursive: true });
  const partial = `${path}.${process.pid}.part`;
  writeFileSync(partial, body);
  chmodSync(partial, 0o755);
  renameSync(partial, path);
  return path;
}
