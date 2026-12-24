import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { checkVersion, pypiVersion } from "./render.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

export function workspaceVersion(cargoToml) {
  const block = /^\[workspace\.package\]\n([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(cargoToml);
  const match = block && /^version = "([^"]+)"$/m.exec(block[1]);
  if (!match) {
    throw new Error("Cargo.toml has no version under [workspace.package]");
  }
  return match[1];
}

export function setCargoToml(text, version) {
  let seen = false;
  const out = text.replace(/^(\[workspace\.package\]\n[\s\S]*?^version = ")[^"]+(")/m, (_, head, tail) => {
    seen = true;
    return `${head}${version}${tail}`;
  });
  if (!seen) {
    throw new Error("Cargo.toml has no version under [workspace.package]");
  }
  return out.replace(/^(orbweave-[a-z]+ = \{ path = "[^"]+", version = ")[^"]+(" \})$/gm, `$1${version}$2`);
}

export function setCargoLock(text, version) {
  return text
    .split("\n[[package]]\n")
    .map((block) => {
      if (!/^name = "/m.test(block) || /^source = /m.test(block)) {
        return block;
      }
      return block.replace(/^version = "[^"]+"$/m, `version = "${version}"`);
    })
    .join("\n[[package]]\n");
}

export function setPackageJson(text, version) {
  JSON.parse(text);
  if (!/^  "version": "[^"]+",$/m.test(text)) {
    throw new Error("package.json has no top-level version");
  }
  return text.replace(/^  "version": "[^"]+",$/m, `  "version": "${version}",`);
}

export function setPyproject(text, version) {
  return text.replace(/^version = "[^"]+"$/m, `version = "${pypiVersion(version)}"`);
}

export function setVersion(version, root = ROOT) {
  checkVersion(version);
  const edits = [
    ["Cargo.toml", setCargoToml],
    ["Cargo.lock", setCargoLock],
    ["packages/npm/package.json", setPackageJson],
    ["packages/pypi/pyproject.toml", setPyproject],
  ];
  for (const [path, edit] of edits) {
    const file = join(root, path);
    const text = readFileSync(file, "utf8");
    const crlf = text.includes("\r\n");
    const edited = edit(crlf ? text.replaceAll("\r\n", "\n") : text, version);
    writeFileSync(file, crlf ? edited.replaceAll("\n", "\r\n") : edited);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    const [version] = process.argv.slice(2);
    if (!version) {
      throw new Error("usage: set-version.mjs <version>");
    }
    setVersion(version);
  } catch (e) {
    process.stderr.write(`set-version: ${e.message}\n`);
    process.exit(1);
  }
}
