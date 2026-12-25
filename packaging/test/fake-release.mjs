import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

export const ROOT = join(import.meta.dirname, "..", "..");

export function sha256(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function fakeUnixBinary(path, version) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `#!/bin/sh\necho "orbweave ${version}"\n`);
  chmodSync(path, 0o755);
}

function fakeWindowsBinary(path, version) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `MZ fake orbweave ${version}\n`);
}

const ALL_TARGETS = ["macos", "linux-x64", "linux-arm64", "windows-x64", "windows-arm64"];

function zipDir(cwd, out, name) {
  try {
    execFileSync("zip", ["-q", "-r", "-y", out, name], { cwd, stdio: "pipe" });
  } catch {
    execFileSync("tar", ["--format", "zip", "-cf", out, name], { cwd, stdio: "pipe" });
  }
}

export function buildRelease(version, { targets = process.platform === "win32" ? ["windows-x64", "windows-arm64"] : ALL_TARGETS } = {}) {
  const work = mkdtempSync(join(tmpdir(), "orbweave-release-"));
  const assets = join(work, "assets");
  mkdirSync(assets, { recursive: true });
  for (const target of targets) {
    if (target === "macos") {
      const name = `orbweave-${version}-macos-universal`;
      const app = join(work, "app", "Orbweave.app");
      fakeUnixBinary(join(app, "Contents", "MacOS", "orbweave"), version);
      writeFileSync(join(app, "Contents", "Info.plist"), "<plist/>\n");
      zipDir(join(work, "app"), join(assets, `${name}.app.zip`), "Orbweave.app");
      fakeUnixBinary(join(assets, name), version);
      const dir = join(work, "mac", name);
      fakeUnixBinary(join(dir, "bin", "orbweave"), version);
      execFileSync("tar", ["-czf", join(assets, `${name}.tar.gz`), "-C", join(work, "mac"), name]);
    } else if (target.startsWith("linux")) {
      const binary = join(work, target, "orbweave");
      fakeUnixBinary(binary, version);
      execFileSync("sh", [join(ROOT, "packaging", "scripts", "bundle-linux.sh"), version, target, binary, assets]);
    } else {
      const name = `orbweave-${version}-${target}`;
      const dir = join(work, "win", name);
      fakeWindowsBinary(join(dir, "orbweave.exe"), version);
      writeFileSync(join(dir, "LICENSE.txt"), "MIT\n");
      zipDir(join(work, "win"), join(assets, `${name}.zip`), name);
      fakeWindowsBinary(join(assets, `${name}.exe`), version);
      writeFileSync(join(assets, `${name}.msi`), "fake msi\n");
    }
  }
  const names = readdirSync(assets).sort();
  writeFileSync(join(assets, "SHA256SUMS"), names.map((name) => `${sha256(join(assets, name))}  ${name}\n`).join(""));
  return { work, assets, names };
}

export async function serveReleases(releases, { latest } = {}) {
  const requests = [];
  const server = createServer((req, res) => {
    requests.push(req.url);
    const url = new URL(req.url, "http://localhost");
    const parts = url.pathname.split("/").filter(Boolean);
    if (parts[0] === "latest") {
      if (!latest) {
        res.writeHead(302, { Location: "/" });
        res.end();
        return;
      }
      res.writeHead(302, { Location: `/tag/v${latest}` });
      res.end();
      return;
    }
    if (parts[0] === "tag" || parts.length === 0) {
      res.writeHead(200, { "Content-Type": "text/html" });
      res.end("<html></html>");
      return;
    }
    if (parts[0] === "download" && parts.length === 3) {
      const version = parts[1].replace(/^v/, "");
      const assets = releases[version];
      const path = assets && join(assets, parts[2]);
      if (path && existsSync(path)) {
        const body = readFileSync(path);
        res.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Length": body.length });
        res.end(body);
        return;
      }
    }
    res.writeHead(404);
    res.end("not found");
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}
