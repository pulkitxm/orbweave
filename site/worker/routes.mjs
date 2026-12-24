import { checkResponse, parseCheckQuery } from "./check.mjs";
import { CHANNELS, MAX_ENVELOPE_BYTES, ManifestError, isExpired, openEnvelope } from "./envelope.mjs";
import { errors, json, manifestResponse, withoutBody } from "./http.mjs";
import { KEYS } from "./keys.mjs";

export const API_PREFIX = "/api/";
export const CHECK_PATH = "/api/v1/update/check";
export const MANIFEST_PREFIX = "/api/v1/update/manifest/";
export const MANIFEST_SOURCE = "https://raw.githubusercontent.com/pulkitxm/orbweave/update-manifests/manifest/";
export const SOURCE_CACHE = Object.freeze({ cacheTtl: 300, cacheEverything: true });

export function sourceUrl(channel) {
  return `${MANIFEST_SOURCE}${channel}.json`;
}

function channelFromManifestPath(pathname) {
  const name = pathname.slice(MANIFEST_PREFIX.length);
  return CHANNELS.find((channel) => name === `${channel}.json`) ?? null;
}

function edgeFetch(url, init) {
  return fetch(url, init);
}

async function sha256Hex(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

function decodeUtf8(bytes) {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new ManifestError("malformed_manifest", "envelope is not UTF-8");
  }
}

async function allowed(request, env) {
  const limiter = env?.UPDATE_LIMITER;
  if (!limiter || typeof limiter.limit !== "function") {
    return true;
  }
  try {
    const { success } = await limiter.limit({ key: request.headers.get("CF-Connecting-IP") ?? "unknown" });
    return success !== false;
  } catch {
    return true;
  }
}

export function createHandler({ keys = KEYS, now = () => Date.now(), fetcher = edgeFetch } = {}) {
  const memo = new Map();

  async function download(channel) {
    try {
      const upstream = await fetcher(sourceUrl(channel), { cf: SOURCE_CACHE });
      if (upstream.status === 404) {
        return { response: errors.noRelease(channel) };
      }
      if (upstream.status !== 200) {
        return { response: errors.manifestUnavailable() };
      }
      return { bytes: new Uint8Array(await upstream.arrayBuffer()) };
    } catch {
      return { response: errors.manifestUnavailable() };
    }
  }

  async function loadManifest(channel) {
    const { response, bytes } = await download(channel);
    if (response) {
      return { response };
    }
    if (bytes.length > MAX_ENVELOPE_BYTES) {
      return { response: errors.manifestInvalid("envelope is larger than 64 KiB") };
    }
    const etag = `"${await sha256Hex(bytes)}"`;
    const cached = memo.get(channel);
    if (cached && cached.etag === etag) {
      return { manifest: cached };
    }
    try {
      const opened = await openEnvelope(decodeUtf8(bytes), { keys, channel });
      const manifest = { ...opened, bytes, etag };
      memo.set(channel, manifest);
      return { manifest };
    } catch (e) {
      if (e instanceof ManifestError) {
        return { response: errors.manifestInvalid(e.message) };
      }
      throw e;
    }
  }

  async function check(url) {
    const parsed = parseCheckQuery(url.searchParams);
    if (parsed.error) {
      return errors.invalidParameter(parsed.error.param, parsed.error.message);
    }
    const { response, manifest } = await loadManifest(parsed.query.channel);
    if (response) {
      return response;
    }
    if (isExpired(manifest.payload, now())) {
      return errors.manifestInvalid("expires_at has passed");
    }
    return json(checkResponse(parsed.query, manifest.payload, manifest.envelope));
  }

  async function manifest(request, url) {
    const channel = channelFromManifestPath(url.pathname);
    if (channel === null) {
      return errors.unknownChannel();
    }
    const loaded = await loadManifest(channel);
    if (loaded.response) {
      return loaded.response;
    }
    return manifestResponse(request, loaded.manifest.bytes, loaded.manifest.etag);
  }

  async function api(request, env, url) {
    if (!(await allowed(request, env))) {
      return errors.rateLimited();
    }
    if (request.method !== "GET" && request.method !== "HEAD") {
      return errors.methodNotAllowed();
    }
    if (url.pathname === CHECK_PATH) {
      return check(url);
    }
    if (url.pathname.startsWith(MANIFEST_PREFIX)) {
      return manifest(request, url);
    }
    return errors.notFound();
  }

  return {
    async fetch(request, env) {
      const url = new URL(request.url);
      if (url.pathname !== "/api" && !url.pathname.startsWith(API_PREFIX)) {
        return env.ASSETS.fetch(request);
      }
      let response;
      try {
        response = await api(request, env, url);
      } catch {
        response = errors.internal();
      }
      return request.method === "HEAD" ? withoutBody(response) : response;
    },
  };
}
