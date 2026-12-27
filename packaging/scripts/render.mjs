import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const PACKAGING = join(dirname(fileURLToPath(import.meta.url)), "..");

export const TEMPLATES = Object.freeze([
  ["homebrew/orbweave.rb", "homebrew/orbweave.rb"],
  ["scoop/orbweave.json", "scoop/orbweave.json"],
  ["winget/Pulkitxm.Orbweave.yaml", "winget/Pulkitxm.Orbweave.yaml"],
  ["winget/Pulkitxm.Orbweave.installer.yaml", "winget/Pulkitxm.Orbweave.installer.yaml"],
  ["winget/Pulkitxm.Orbweave.locale.en-US.yaml", "winget/Pulkitxm.Orbweave.locale.en-US.yaml"],
  ["chocolatey/orbweave.nuspec", "chocolatey/orbweave.nuspec"],
  ["chocolatey/tools/chocolateyinstall.ps1", "chocolatey/tools/chocolateyinstall.ps1"],
  ["chocolatey/tools/chocolateyuninstall.ps1", "chocolatey/tools/chocolateyuninstall.ps1"],
  ["aur/PKGBUILD", "aur/PKGBUILD"],
  ["snap/snapcraft.yaml", "snap/snapcraft.yaml"],
]);

export const ASSETS = Object.freeze({
  SHA_MACOS_APP_ZIP: "macos-universal.app.zip",
  SHA_MACOS_TAR: "macos-universal.tar.gz",
  SHA_LINUX_X64_TAR: "linux-x64.tar.gz",
  SHA_LINUX_ARM64_TAR: "linux-arm64.tar.gz",
  SHA_WINDOWS_X64_ZIP: "windows-x64.zip",
  SHA_WINDOWS_ARM64_ZIP: "windows-arm64.zip",
  SHA_WINDOWS_X64_MSI: "windows-x64.msi",
  SHA_WINDOWS_ARM64_MSI: "windows-arm64.msi",
});

export const RELEASE_FILES = Object.freeze([
  ...Object.values(ASSETS),
  "macos-universal",
  "macos-universal.dmg",
  "linux-x64",
  "linux-arm64",
  "windows-x64.exe",
  "windows-arm64.exe",
]);

const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.]+)?$/;

export function checkVersion(version) {
  if (!VERSION.test(version)) {
    throw new Error(`version ${version} is not semver like 1.2.3 or 1.2.3-beta.1`);
  }
  return version;
}

export function channelOf(version) {
  checkVersion(version);
  const dash = version.indexOf("-");
  if (dash === -1) {
    return "stable";
  }
  const pre = version.slice(dash + 1).split(".")[0];
  if (pre === "beta" || pre === "nightly") {
    return pre;
  }
  throw new Error(`prerelease ${pre} is not beta or nightly`);
}

export function pypiVersion(version) {
  checkVersion(version);
  const [core, pre] = version.split("-");
  if (pre === undefined) {
    return core;
  }
  const [kind, number] = pre.split(".");
  if (!/^\d+$/.test(number ?? "") || pre.split(".").length !== 2) {
    throw new Error(`prerelease ${pre} must be beta.<n> or nightly.<n>`);
  }
  if (kind === "beta") {
    return `${core}b${Number(number)}`;
  }
  if (kind === "nightly") {
    return `${core}.dev${Number(number)}`;
  }
  throw new Error(`prerelease ${pre} is not beta or nightly`);
}

export function parseSums(text) {
  const sums = new Map();
  for (const line of text.split("\n")) {
    if (line.trim() === "") {
      continue;
    }
    const match = /^([0-9a-f]{64}) [ *](.+)$/.exec(line);
    if (!match) {
      throw new Error(`SHA256SUMS line is not "<sha256>  <name>": ${line}`);
    }
    sums.set(match[2], match[1]);
  }
  return sums;
}

export function productCode(version, arch) {
  const hex = createHash("sha256").update(`orbweave msi product ${version} ${arch}`).digest("hex");
  const bytes = hex.slice(0, 32).split("");
  bytes[12] = "5";
  bytes[16] = ((parseInt(bytes[16], 16) & 0x3) | 0x8).toString(16);
  const h = bytes.join("").toUpperCase();
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20, 32)}`;
}

export function variables({ version, sums, date }) {
  checkVersion(version);
  const vars = {
    VERSION: version,
    PKGVER: version.replaceAll("-", "_"),
    DATE: date,
    PRODUCT_CODE_X64: productCode(version, "x64"),
    PRODUCT_CODE_ARM64: productCode(version, "arm64"),
  };
  checkFiles(version, sums, Object.values(ASSETS));
  for (const [key, suffix] of Object.entries(ASSETS)) {
    const sha = sums.get(`orbweave-${version}-${suffix}`);
    vars[key] = sha;
    vars[`${key}_UPPER`] = sha.toUpperCase();
  }
  return vars;
}

function checkFiles(version, sums, suffixes) {
  const missing = suffixes.map((suffix) => `orbweave-${version}-${suffix}`).filter((name) => !sums.has(name));
  if (missing.length > 0) {
    throw new Error(`SHA256SUMS has no entry for ${missing.join(", ")}`);
  }
}

export function fill(template, vars) {
  const out = template.replace(/@([A-Z0-9_]+)@/g, (whole, key) => {
    if (!(key in vars)) {
      throw new Error(`no value for ${whole}`);
    }
    return vars[key];
  });
  return out;
}

export function srcinfo(pkgbuild) {
  const value = (name) => {
    const match = new RegExp(`^${name}=(?:'([^']*)'|"([^"]*)"|(\\S+))$`, "m").exec(pkgbuild);
    return match ? (match[1] ?? match[2] ?? match[3]) : undefined;
  };
  const list = (name) => {
    const match = new RegExp(`^${name}=\\(([\\s\\S]*?)\\)$`, "m").exec(pkgbuild);
    if (!match) {
      return [];
    }
    return [...match[1].matchAll(/'([^']*)'|"([^"]*)"/g)].map((m) => m[1] ?? m[2]);
  };
  const version = value("_version");
  const expand = (s) => s.replaceAll("${_version}", version);
  const lines = ["pkgbase = " + value("pkgname")];
  const field = (key, items) => {
    for (const item of items) {
      lines.push(`\t${key} = ${expand(item)}`);
    }
  };
  field("pkgdesc", [value("pkgdesc")]);
  field("pkgver", [value("pkgver")]);
  field("pkgrel", [value("pkgrel")]);
  field("url", [value("url")]);
  field("arch", list("arch"));
  field("license", list("license"));
  field("depends", list("depends"));
  field("optdepends", list("optdepends"));
  field("provides", list("provides"));
  field("conflicts", list("conflicts"));
  field("options", list("options"));
  for (const arch of list("arch")) {
    field(`source_${arch}`, list(`source_${arch}`));
    field(`sha256sums_${arch}`, list(`sha256sums_${arch}`));
  }
  lines.push("");
  lines.push("pkgname = " + value("pkgname"));
  return lines.join("\n") + "\n";
}

export function changeNotes(version, packaging = PACKAGING) {
  const path = join(packaging, "notes", `${checkVersion(version)}.md`);
  const text = existsSync(path) ? readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim() : "";
  if (text === "") {
    throw new Error(`packaging/notes/${version}.md is missing or empty; write what is new in ${version} before tagging it`);
  }
  return text;
}

export function releaseNotes(version, packaging = PACKAGING) {
  const tag = `v${version}`;
  const written = existsSync(join(packaging, "notes", `${version}.md`));
  return [
    ...(written ? [changeNotes(version, packaging), ""] : []),
    "## Install",
    "",
    "| Platform | Command |",
    "|---|---|",
    "| macOS, Linux | `curl -LsSf https://orbweave.pulkit.page/install.sh \\| sh` |",
    '| Windows | `powershell -c "irm https://orbweave.pulkit.page/install.ps1 \\| iex"` |',
    "| Homebrew | `brew install pulkitxm/tap/orbweave` |",
    "| Scoop | `scoop bucket add pulkitxm https://github.com/pulkitxm/scoop-bucket` then `scoop install orbweave` |",
    "| Cargo | `cargo binstall orbweave` or `cargo install orbweave --locked` |",
    "| Docker | `docker run --rm -it ghcr.io/pulkitxm/orbweave:" + version + " --version` |",
    "",
    "The macOS app is signed ad hoc and not notarized yet. On first launch, open System Settings, Privacy & Security, and click Open Anyway, or run `xattr -dr com.apple.quarantine /Applications/Orbweave.app`. The install script does not need this step.",
    "",
    "Check a download with `shasum -a 256 -c SHA256SUMS --ignore-missing` or `gh attestation verify <file> --repo pulkitxm/orbweave`.",
    "",
    `Full list of files: https://github.com/pulkitxm/orbweave/releases/tag/${tag}`,
    "",
  ].join("\n");
}

export function render({ version, sums, date, out, packaging = PACKAGING }) {
  checkFiles(version, sums, RELEASE_FILES);
  const vars = variables({ version, sums, date });
  const written = [];
  for (const [from, to] of TEMPLATES) {
    const text = fill(readFileSync(join(packaging, from), "utf8"), vars);
    const path = join(out, to);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
    written.push(to);
  }
  const pkgbuild = readFileSync(join(out, "aur/PKGBUILD"), "utf8");
  writeFileSync(join(out, "aur/.SRCINFO"), srcinfo(pkgbuild));
  written.push("aur/.SRCINFO");
  writeFileSync(join(out, "notes.md"), releaseNotes(version, packaging));
  written.push("notes.md");
  return written;
}

function option(argv, name) {
  const index = argv.indexOf(`--${name}`);
  if (index === -1 || index + 1 >= argv.length) {
    return undefined;
  }
  return argv[index + 1];
}

export function main(argv) {
  const [command] = argv;
  if (command === "product-code") {
    const [, version, arch] = argv;
    if (!version || !["x64", "arm64"].includes(arch)) {
      throw new Error("usage: render.mjs product-code <version> <x64|arm64>");
    }
    process.stdout.write(productCode(checkVersion(version), arch) + "\n");
    return;
  }
  if (command === "pypi-version") {
    process.stdout.write(pypiVersion(argv[1] ?? "") + "\n");
    return;
  }
  if (command === "channel") {
    process.stdout.write(channelOf(argv[1] ?? "") + "\n");
    return;
  }
  if (command === "changes") {
    process.stdout.write(changeNotes(argv[1] ?? "") + "\n");
    return;
  }
  if (command === "notes") {
    process.stdout.write(releaseNotes(checkVersion(argv[1] ?? "")));
    return;
  }
  if (command !== "manifests") {
    throw new Error("usage: render.mjs <manifests|product-code|channel|pypi-version|changes|notes> ...");
  }
  const version = option(argv, "version");
  const sumsPath = option(argv, "sums");
  const out = option(argv, "out");
  if (!version || !sumsPath || !out) {
    throw new Error("usage: render.mjs manifests --version <v> --sums <SHA256SUMS> --out <dir> [--date YYYY-MM-DD]");
  }
  const date = option(argv, "date") ?? new Date().toISOString().slice(0, 10);
  const written = render({ version, sums: parseSums(readFileSync(sumsPath, "utf8")), date, out });
  for (const path of written) {
    process.stdout.write(join(out, path) + "\n");
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    process.stderr.write(`render: ${e.message}\n`);
    process.exit(1);
  }
}
