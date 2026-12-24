import { readFileSync } from "node:fs";
import { ManifestError, decodePayload, isExpired, isPublicKeyHex, parseEnvelope, parseTimestamp, verifiedKeyIds } from "../envelope.mjs";
import { KEYS } from "../keys.mjs";
import { isCanonical } from "./canonical.mjs";
import { isMain, parseArgs, run } from "./cli.mjs";

export async function manifestProblems(text, { keys = KEYS, channel, nowMs = Date.now() } = {}) {
  if (Object.keys(keys).length === 0) {
    return ["no public keys are embedded in site/worker/keys.mjs"];
  }
  let parsed;
  try {
    parsed = parseEnvelope(text);
  } catch (e) {
    return [e.message];
  }
  const problems = [];
  if (parsed.signatures.length === 0) {
    problems.push("envelope has no signatures");
  }
  const verified = await verifiedKeyIds(parsed, keys);
  for (const { keyId } of parsed.signatures) {
    if (!Object.hasOwn(keys, keyId)) {
      problems.push(`signature key id ${keyId} is not embedded`);
    } else if (!verified.includes(keyId)) {
      problems.push(`signature by ${keyId} does not verify`);
    }
  }
  if (!isCanonical(parsed.payload)) {
    problems.push("payload is not in canonical form");
  }
  let payload;
  try {
    payload = decodePayload(parsed.payload);
  } catch (e) {
    if (e instanceof ManifestError) {
      return [...problems, e.message];
    }
    throw e;
  }
  if (channel !== undefined && payload.channel !== channel) {
    problems.push(`payload channel is ${payload.channel}, not ${channel}`);
  }
  if (isExpired(payload, nowMs)) {
    problems.push(`manifest expired at ${payload.expires_at}`);
  }
  return problems;
}

export function parsePublicKeys(specs) {
  const keys = {};
  for (const spec of specs) {
    const [id, hex] = spec.split("=");
    if (!isPublicKeyHex(hex)) {
      throw new Error(`--public-key ${spec} is not <id>=<65-byte uncompressed hex>`);
    }
    keys[id] = hex;
  }
  return keys;
}

export async function main(argv) {
  const options = parseArgs(argv, { repeated: ["public-key"] });
  if (options._.length === 0) {
    throw new Error("usage: verify-manifest.mjs <channel.json>... [--channel <c>] [--public-key <id>=<hex>]");
  }
  const keys = options["public-key"].length > 0 ? parsePublicKeys(options["public-key"]) : KEYS;
  const nowMs = options.now === undefined ? Date.now() : parseTimestamp(options.now);
  let failed = 0;
  for (const file of options._) {
    const problems = await manifestProblems(readFileSync(file, "utf8"), { keys, channel: options.channel, nowMs });
    for (const problem of problems) {
      process.stderr.write(`${file}: ${problem}\n`);
    }
    if (problems.length === 0) {
      process.stdout.write(`${file}: ok\n`);
    } else {
      failed++;
    }
  }
  return failed === 0 ? 0 : 1;
}

if (isMain(import.meta)) {
  run(main);
}
