import { generateKeyPairSync } from "node:crypto";
import { canonicalBytes } from "../tools/canonical.mjs";
import { publicKeyHex } from "../tools/public-key.mjs";
import { signPayload } from "../tools/sign-manifest.mjs";

export const ORIGIN = "https://orbweave.pulkit.page";
export const SOURCE = "https://raw.githubusercontent.com/pulkitxm/orbweave/update-manifests/manifest/";
export const NOW = Date.parse("2026-12-24T12:00:00Z");

export function testKey(keyId = "2026a") {
  const { privateKey } = generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  return { keyId, key: privateKey, publicHex: publicKeyHex(privateKey), pem: privateKey.export({ format: "pem", type: "pkcs8" }) };
}

export const KEY_A = testKey("2026a");
export const KEY_B = testKey("2027a");
export const KEYS = Object.freeze({ [KEY_A.keyId]: KEY_A.publicHex, [KEY_B.keyId]: KEY_B.publicHex });

const RELEASE = "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/";

export function artifact(target, kind, extra = {}) {
  const names = { app_zip: ".app.zip", msi: ".msi", exe: ".exe", bin: "" };
  return {
    kind,
    sha256: "a".repeat(64),
    size: 18400123,
    target,
    url: `${RELEASE}orbweave-0.4.2-${target}${names[kind]}`,
    ...extra,
  };
}

export function samplePayload(overrides = {}) {
  return {
    artifacts: [
      artifact("macos-universal", "app_zip", { signer: "ABCDE12345" }),
      artifact("windows-x64", "msi", { signer: "Orbweave" }),
      artifact("windows-x64", "exe", { signer: "Orbweave" }),
      artifact("windows-arm64", "msi", { signer: "Orbweave" }),
      artifact("windows-arm64", "exe", { signer: "Orbweave" }),
      artifact("linux-x64", "bin"),
      artifact("linux-arm64", "bin"),
    ],
    build: 42,
    channel: "stable",
    critical: false,
    expires_at: "2027-01-07T10:00:00Z",
    issued_at: "2026-12-24T10:00:00Z",
    min_os: { macos: "26.0", windows: "10.0.22000" },
    minimum_supported_build: 30,
    notes_url: "https://orbweave.pulkit.page/changelog/0.4.2/",
    product: "orbweave",
    published_at: "2026-12-20T09:00:00Z",
    rollout_percent: 25,
    schema: 1,
    version: "0.4.2",
    ...overrides,
  };
}

export function envelopeFor(payload, signers = [KEY_A]) {
  const bytes = payload instanceof Uint8Array ? payload : canonicalBytes(payload);
  return signPayload(bytes, signers);
}

export function memoryAssets(files = {}) {
  const log = [];
  return {
    log,
    async fetch(request) {
      const url = new URL(request.url);
      log.push(`${request.method} ${url.pathname}`);
      const body = files[url.pathname];
      if (body === undefined) {
        return new Response("<h1>404</h1>", { status: 404, headers: { "Content-Type": "text/html" } });
      }
      return new Response(body, { status: 200, headers: { "Content-Type": "text/html" } });
    },
  };
}

export function memorySource(files = {}) {
  const store = new Map(Object.entries(files));
  const log = [];
  return {
    store,
    log,
    fetch: async (url, init) => {
      log.push({ url, init });
      const entry = url.startsWith(SOURCE) ? store.get(url.slice(SOURCE.length)) : undefined;
      if (entry instanceof Error) {
        throw entry;
      }
      if (entry === undefined) {
        return new Response("404: Not Found", { status: 404, headers: { "Content-Type": "text/plain; charset=utf-8" } });
      }
      if (typeof entry === "object" && !(entry instanceof Uint8Array)) {
        return new Response(entry.body ?? "", { status: entry.status });
      }
      return new Response(entry, { status: 200, headers: { "Content-Type": "text/plain; charset=utf-8" } });
    },
  };
}

export function fakeLimiter(allowed) {
  const keys = [];
  return {
    keys,
    async limit({ key }) {
      keys.push(key);
      return { success: allowed(keys.length) };
    },
  };
}

export async function call(handler, env, path, init = {}) {
  const response = await handler.fetch(new Request(`${ORIGIN}${path}`, init), env, {});
  const text = await response.text();
  let body = null;
  try {
    body = JSON.parse(text);
  } catch {
    body = text;
  }
  return { response, status: response.status, headers: response.headers, body, text };
}
