import { createHash } from "node:crypto";
import { closeSync, existsSync, openSync, readFileSync, readSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  ARTIFACT_URL_PREFIX,
  CHANNELS,
  ManifestError,
  OPERATING_SYSTEMS,
  TARGETS,
  formatTimestamp,
  openEnvelope,
  parseTimestamp,
  payloadProblems,
} from "../envelope.mjs";
import { KEYS } from "../keys.mjs";
import { canonicalBytes } from "./canonical.mjs";
import { isMain, parseArgs, run } from "./cli.mjs";
import { parsePublicKeys } from "./verify-manifest.mjs";

export const LIFETIME_MS = 14 * 24 * 60 * 60 * 1000;
export const DEFAULT_MIN_OS = Object.freeze({ macos: "26.0", windows: "10.0.22000" });

const SUFFIX_KINDS = [
  [".app.zip", "app_zip"],
  [".msi", "msi"],
  [".exe", "exe"],
  ["", "bin"],
];

const TARGET_KINDS = Object.freeze({ macos: ["app_zip"], windows: ["msi", "exe"], linux: ["bin"] });

export function sha256File(path) {
  const hash = createHash("sha256");
  const buffer = Buffer.alloc(1 << 20);
  const fd = openSync(path, "r");
  try {
    for (;;) {
      const n = readSync(fd, buffer, 0, buffer.length, null);
      if (n === 0) {
        break;
      }
      hash.update(buffer.subarray(0, n));
    }
  } finally {
    closeSync(fd);
  }
  return hash.digest("hex");
}

export function classifyAsset(name, version) {
  const head = `orbweave-${version}-`;
  if (!name.startsWith(head)) {
    return null;
  }
  const rest = name.slice(head.length);
  for (const target of TARGETS) {
    if (!rest.startsWith(target)) {
      continue;
    }
    const suffix = rest.slice(target.length);
    const match = SUFFIX_KINDS.find(([s]) => s === suffix);
    if (match && TARGET_KINDS[target.split("-")[0]].includes(match[1])) {
      return { target, kind: match[1] };
    }
  }
  return null;
}

export function artifactsFromDir(dir, { tag, version, signers = {} }) {
  const artifacts = [];
  for (const name of readdirSync(dir).sort()) {
    const path = join(dir, name);
    const slot = classifyAsset(name, version);
    if (slot === null || !statSync(path).isFile()) {
      continue;
    }
    const artifact = {
      target: slot.target,
      kind: slot.kind,
      url: `${ARTIFACT_URL_PREFIX}${encodeURIComponent(tag)}/${encodeURIComponent(name)}`,
      size: statSync(path).size,
      sha256: sha256File(path),
    };
    const signer = signers[slot.target.split("-")[0]];
    if (signer && slot.kind !== "bin") {
      artifact.signer = signer;
    }
    artifacts.push(artifact);
  }
  return artifacts;
}

export function versionFromTag(tag, channel) {
  if (!tag.startsWith("v")) {
    throw new Error(`tag ${tag} does not start with v`);
  }
  const version = tag.slice(1);
  const pre = version.includes("-") ? version.slice(version.indexOf("-") + 1).split(".")[0] : null;
  const expected = { stable: null, beta: "beta", nightly: "nightly" }[channel];
  if (pre !== expected) {
    throw new Error(`tag ${tag} is not a ${channel} tag`);
  }
  return version;
}

export function parseMinOs(text) {
  const minOs = {};
  for (const pair of text.split(",").filter(Boolean)) {
    const [os, version] = pair.split("=");
    if (!OPERATING_SYSTEMS.includes(os) || !version) {
      throw new Error(`min-os entry ${pair} is not os=version`);
    }
    minOs[os] = version;
  }
  return minOs;
}

export async function trustedPrevious(text, { keys, channel }) {
  try {
    return (await openEnvelope(text, { keys, channel })).payload;
  } catch (e) {
    if (e instanceof ManifestError) {
      throw new Error(`the published ${channel} manifest is not trusted, refusing to build on it: ${e.message}`);
    }
    throw e;
  }
}

function ensureValid(payload) {
  const problems = payloadProblems(payload);
  if (problems.length > 0) {
    throw new Error(`payload is not valid: ${problems.join("; ")}`);
  }
  return payload;
}

function stamp(payload, nowMs) {
  return { ...payload, issued_at: formatTimestamp(nowMs), expires_at: formatTimestamp(nowMs + LIFETIME_MS) };
}

export function publishPayload({
  channel,
  tag,
  build,
  artifacts,
  nowMs,
  previous = null,
  notesUrl,
  critical = false,
  rolloutPercent = 100,
  minimumSupportedBuild,
  minOs = DEFAULT_MIN_OS,
  publishedAt,
}) {
  if (!CHANNELS.includes(channel)) {
    throw new Error(`channel ${channel} is not stable, beta or nightly`);
  }
  if (previous !== null && build <= previous.build) {
    throw new Error(`build ${build} is not above the published build ${previous.build}`);
  }
  if (previous !== null && previous.channel !== channel) {
    throw new Error(`the previous manifest is for ${previous.channel}, not ${channel}`);
  }
  if (artifacts.length === 0) {
    throw new Error("no release assets match orbweave-<version>-<target><suffix>");
  }
  const floor = minimumSupportedBuild ?? previous?.minimum_supported_build ?? 0;
  if (floor > build) {
    throw new Error(`minimum_supported_build ${floor} is above build ${build}`);
  }
  const version = versionFromTag(tag, channel);
  return ensureValid(
    stamp(
      {
        schema: 1,
        product: "orbweave",
        channel,
        version,
        build,
        published_at: publishedAt ?? formatTimestamp(nowMs),
        notes_url: notesUrl ?? `https://github.com/pulkitxm/orbweave/releases/tag/${encodeURIComponent(tag)}`,
        critical,
        rollout_percent: rolloutPercent,
        minimum_supported_build: floor,
        min_os: minOs,
        artifacts,
      },
      nowMs,
    ),
  );
}

export function resignPayload(previous, nowMs) {
  return ensureValid(stamp(previous, nowMs));
}

export function rolloutPayload(previous, percent, nowMs) {
  return ensureValid(stamp({ ...previous, rollout_percent: percent }, nowMs));
}

function integer(text, name) {
  if (text === undefined || !/^\d+$/.test(text)) {
    throw new Error(`--${name} must be a non-negative integer`);
  }
  return Number(text);
}

function boolean(text, name) {
  if (text === undefined || text === "false") {
    return false;
  }
  if (text === "true") {
    return true;
  }
  throw new Error(`--${name} must be true or false`);
}

export async function main(argv) {
  const options = parseArgs(argv, { repeated: ["public-key"] });
  const [mode] = options._;
  const nowMs = options.now === undefined ? Date.now() : parseTimestamp(options.now);
  if (nowMs === null) {
    throw new Error("--now must be YYYY-MM-DDTHH:MM:SSZ");
  }
  if (!options.out) {
    throw new Error("--out is required");
  }
  const channel = options.channel;
  if (!CHANNELS.includes(channel)) {
    throw new Error("--channel must be stable, beta or nightly");
  }
  const keys = options["public-key"].length > 0 ? parsePublicKeys(options["public-key"]) : KEYS;
  const previousPath = options.envelope ?? options.previous;
  const previous =
    previousPath && existsSync(previousPath) ? await trustedPrevious(readFileSync(previousPath, "utf8"), { keys, channel }) : null;
  let payload;
  if (mode === "publish") {
    if (!options.tag || !options.assets) {
      throw new Error("publish needs --channel, --tag, --build and --assets");
    }
    const tag = options.tag;
    const version = versionFromTag(tag, channel);
    payload = publishPayload({
      channel,
      tag,
      build: integer(options.build, "build"),
      artifacts: artifactsFromDir(options.assets, {
        tag,
        version,
        signers: { macos: options["signer-macos"] || undefined, windows: options["signer-windows"] || undefined },
      }),
      nowMs,
      previous,
      notesUrl: options["notes-url"] || undefined,
      critical: boolean(options.critical, "critical"),
      rolloutPercent: options.rollout === undefined ? 100 : integer(options.rollout, "rollout"),
      minimumSupportedBuild:
        options["minimum-supported-build"] === undefined || options["minimum-supported-build"] === ""
          ? undefined
          : integer(options["minimum-supported-build"], "minimum-supported-build"),
      minOs: options["min-os"] === undefined ? DEFAULT_MIN_OS : parseMinOs(options["min-os"]),
      publishedAt: options["published-at"],
    });
  } else if (mode === "resign" || mode === "rollout") {
    if (previous === null) {
      throw new Error(`${mode} needs --envelope with an existing manifest`);
    }
    payload = mode === "resign" ? resignPayload(previous, nowMs) : rolloutPayload(previous, integer(options.percent, "percent"), nowMs);
  } else {
    throw new Error("usage: make-manifest.mjs <publish|resign|rollout> --out <payload.json> ...");
  }
  writeFileSync(options.out, canonicalBytes(payload));
  return 0;
}

if (isMain(import.meta)) {
  run(main);
}
