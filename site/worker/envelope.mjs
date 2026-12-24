export const CHANNELS = Object.freeze(["stable", "beta", "nightly"]);
export const TARGETS = Object.freeze(["macos-universal", "windows-x64", "windows-arm64", "linux-x64", "linux-arm64"]);
export const KINDS = Object.freeze(["app_zip", "msi", "exe", "bin"]);
export const OPERATING_SYSTEMS = Object.freeze(["macos", "windows", "linux"]);
export const ARTIFACT_URL_PREFIX = "https://github.com/pulkitxm/orbweave/releases/download/";
export const SIGNED_PREFIX = "orbweave-update-v1\n";
export const MAX_ENVELOPE_BYTES = 65536;
export const MAX_ARTIFACT_BYTES = 536870912;
export const MAX_BUILD = Number.MAX_SAFE_INTEGER;

const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const TIMESTAMP = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$/;
const DOTTED = /^\d+(\.\d+)*$/;
const SHA256_HEX = /^[0-9a-f]{64}$/;
const KEY_HEX = /^04[0-9a-f]{128}$/;

export class ManifestError extends Error {
  constructor(code, message) {
    super(message);
    this.code = code;
  }
}

export function osOf(target) {
  return target.slice(0, target.indexOf("-"));
}

export function decodeBase64(text) {
  if (typeof text !== "string" || !BASE64.test(text)) {
    return null;
  }
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return btoa(binary) === text ? bytes : null;
}

export function encodeBase64(bytes) {
  let binary = "";
  for (const b of bytes) {
    binary += String.fromCharCode(b);
  }
  return btoa(binary);
}

export function hexToBytes(hex) {
  const bytes = new Uint8Array(hex.length / 2);
  for (let i = 0; i < bytes.length; i++) {
    bytes[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return bytes;
}

export function isPublicKeyHex(hex) {
  return typeof hex === "string" && KEY_HEX.test(hex);
}

export function parseTimestamp(text) {
  if (typeof text !== "string" || !TIMESTAMP.test(text)) {
    return null;
  }
  const ms = Date.parse(text);
  if (!Number.isFinite(ms) || new Date(ms).toISOString() !== `${text.slice(0, 19)}.000Z`) {
    return null;
  }
  return ms;
}

export function formatTimestamp(ms) {
  return `${new Date(ms).toISOString().slice(0, 19)}Z`;
}

export function signedMessage(payloadBytes) {
  const prefix = new TextEncoder().encode(SIGNED_PREFIX);
  const message = new Uint8Array(prefix.length + payloadBytes.length);
  message.set(prefix, 0);
  message.set(payloadBytes, prefix.length);
  return message;
}

export function parseEnvelope(text) {
  if (typeof text !== "string" || new TextEncoder().encode(text).length > MAX_ENVELOPE_BYTES) {
    throw new ManifestError("oversize", "envelope is larger than 64 KiB");
  }
  let envelope;
  try {
    envelope = JSON.parse(text);
  } catch {
    throw new ManifestError("malformed_manifest", "envelope is not JSON");
  }
  if (envelope === null || typeof envelope !== "object" || Array.isArray(envelope)) {
    throw new ManifestError("malformed_manifest", "envelope is not an object");
  }
  const payload = decodeBase64(envelope.payload);
  if (payload === null) {
    throw new ManifestError("malformed_manifest", "payload is not standard base64");
  }
  if (!Array.isArray(envelope.signatures)) {
    throw new ManifestError("malformed_manifest", "signatures is not an array");
  }
  const signatures = [];
  for (const entry of envelope.signatures) {
    if (entry === null || typeof entry !== "object" || typeof entry.key_id !== "string") {
      throw new ManifestError("malformed_manifest", "signature entry has no key_id");
    }
    signatures.push({ keyId: entry.key_id, sig: decodeBase64(entry.sig) });
  }
  return { envelope, payload, signatures };
}

const importedKeys = new Map();

async function importKey(hex) {
  let key = importedKeys.get(hex);
  if (!key) {
    key = crypto.subtle.importKey("raw", hexToBytes(hex), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    importedKeys.set(hex, key);
  }
  return key;
}

export async function verifyP256(publicKeyHex, message, signature) {
  if (!isPublicKeyHex(publicKeyHex) || !(signature instanceof Uint8Array) || signature.length !== 64) {
    return false;
  }
  try {
    const key = await importKey(publicKeyHex);
    return await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, key, signature, message);
  } catch {
    return false;
  }
}

export async function verifiedKeyIds(parsed, keys) {
  const message = signedMessage(parsed.payload);
  const ids = [];
  for (const { keyId, sig } of parsed.signatures) {
    if (Object.hasOwn(keys, keyId) && (await verifyP256(keys[keyId], message, sig))) {
      ids.push(keyId);
    }
  }
  return ids;
}

function isInteger(value, min, max) {
  return Number.isSafeInteger(value) && value >= min && value <= max;
}

function isHttpsUrl(text) {
  if (typeof text !== "string" || !text.startsWith("https://")) {
    return false;
  }
  try {
    return new URL(text).protocol === "https:";
  } catch {
    return false;
  }
}

function isReleaseUrl(text) {
  if (!isHttpsUrl(text) || !text.startsWith(ARTIFACT_URL_PREFIX)) {
    return false;
  }
  const url = new URL(text);
  const segments = text.slice(ARTIFACT_URL_PREFIX.length).split("/");
  return (
    url.href === text &&
    !/[?#]/.test(text) &&
    segments.length === 2 &&
    segments.every((segment) => segment !== "" && !/^(?:\.|%2e){1,2}$/i.test(segment))
  );
}

function artifactProblems(artifact, index) {
  const at = `artifacts[${index}]`;
  if (artifact === null || typeof artifact !== "object" || Array.isArray(artifact)) {
    return [`${at} is not an object`];
  }
  const problems = [];
  if (!TARGETS.includes(artifact.target)) {
    problems.push(`${at}.target is not a known target`);
  }
  if (!KINDS.includes(artifact.kind)) {
    problems.push(`${at}.kind is not a known kind`);
  }
  if (!isReleaseUrl(artifact.url)) {
    problems.push(`${at}.url is not a GitHub release download URL`);
  }
  if (!isInteger(artifact.size, 1, MAX_ARTIFACT_BYTES)) {
    problems.push(`${at}.size is not between 1 and 536870912`);
  }
  if (typeof artifact.sha256 !== "string" || !SHA256_HEX.test(artifact.sha256)) {
    problems.push(`${at}.sha256 is not 64 lowercase hex characters`);
  }
  if (artifact.signer !== undefined && (typeof artifact.signer !== "string" || artifact.signer.length === 0)) {
    problems.push(`${at}.signer is not a non-empty string`);
  }
  return problems;
}

export function payloadProblems(payload) {
  if (payload === null || typeof payload !== "object" || Array.isArray(payload)) {
    return ["payload is not an object"];
  }
  const problems = [];
  if (payload.product !== "orbweave") {
    problems.push("product is not orbweave");
  }
  if (!CHANNELS.includes(payload.channel)) {
    problems.push("channel is not stable, beta or nightly");
  }
  if (typeof payload.version !== "string" || payload.version.length > 64 || !SEMVER.test(payload.version)) {
    problems.push("version is not semver of at most 64 bytes");
  }
  if (!isInteger(payload.build, 1, MAX_BUILD)) {
    problems.push("build is not between 1 and 2^53 - 1");
  }
  const times = {};
  for (const field of ["published_at", "issued_at", "expires_at"]) {
    times[field] = parseTimestamp(payload[field]);
    if (times[field] === null) {
      problems.push(`${field} is not YYYY-MM-DDTHH:MM:SSZ`);
    }
  }
  if (times.issued_at !== null && times.expires_at !== null && times.issued_at >= times.expires_at) {
    problems.push("issued_at is not before expires_at");
  }
  if (!isHttpsUrl(payload.notes_url)) {
    problems.push("notes_url is not an https URL");
  }
  if (typeof payload.critical !== "boolean") {
    problems.push("critical is not a boolean");
  }
  if (!isInteger(payload.rollout_percent, 0, 100)) {
    problems.push("rollout_percent is not between 0 and 100");
  }
  if (!isInteger(payload.minimum_supported_build, 0, MAX_BUILD)) {
    problems.push("minimum_supported_build is not a non-negative integer");
  }
  if (payload.min_os === null || typeof payload.min_os !== "object" || Array.isArray(payload.min_os)) {
    problems.push("min_os is not an object");
  } else {
    for (const os of OPERATING_SYSTEMS) {
      const value = payload.min_os[os];
      if (value !== undefined && (typeof value !== "string" || !DOTTED.test(value))) {
        problems.push(`min_os.${os} is not a dotted numeric version`);
      }
    }
  }
  if (!Array.isArray(payload.artifacts) || payload.artifacts.length === 0) {
    problems.push("artifacts is not a non-empty array");
  } else {
    const seen = new Set();
    payload.artifacts.forEach((artifact, index) => {
      problems.push(...artifactProblems(artifact, index));
      const pair = `${artifact?.target}/${artifact?.kind}`;
      if (seen.has(pair)) {
        problems.push(`artifacts[${index}] repeats ${pair}`);
      }
      seen.add(pair);
    });
  }
  return problems;
}

export function decodePayload(bytes) {
  let payload;
  try {
    payload = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    throw new ManifestError("malformed_manifest", "payload is not UTF-8 JSON");
  }
  if (payload !== null && typeof payload === "object" && payload.schema !== 1) {
    throw new ManifestError("unsupported_schema", "payload schema is not 1");
  }
  const problems = payloadProblems(payload);
  if (problems.length > 0) {
    throw new ManifestError("malformed_manifest", problems[0]);
  }
  return payload;
}

export async function openEnvelope(text, { keys, channel }) {
  const parsed = parseEnvelope(text);
  if ((await verifiedKeyIds(parsed, keys)).length === 0) {
    throw new ManifestError("bad_signature", "no embedded key verifies the payload");
  }
  const payload = decodePayload(parsed.payload);
  if (channel !== undefined && payload.channel !== channel) {
    throw new ManifestError("channel_mismatch", `payload channel is ${payload.channel}, not ${channel}`);
  }
  return { envelope: parsed.envelope, payload, payloadBytes: parsed.payload };
}

export function isExpired(payload, nowMs) {
  return nowMs > parseTimestamp(payload.expires_at);
}
