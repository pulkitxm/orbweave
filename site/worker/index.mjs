import { checkResponse, parseCheckQuery } from "./check.mjs";
import { CHANNELS, ManifestError, isExpired, openEnvelope } from "./envelope.mjs";
import { errors, json, withoutBody } from "./http.mjs";
import { KEYS } from "./keys.mjs";

export const API_PREFIX = "/api/";
export const CHECK_PATH = "/api/v1/update/check";
export const MANIFEST_PREFIX = "/api/v1/update/manifest/";

export function manifestPath(channel) {
  return `${MANIFEST_PREFIX}${channel}.json`;
}

function channelFromManifestPath(pathname) {
  const name = pathname.slice(MANIFEST_PREFIX.length);
  return CHANNELS.find((channel) => name === `${channel}.json`) ?? null;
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

export function createHandler({ keys = KEYS, now = () => Date.now() } = {}) {
  const memo = new Map();

  async function loadManifest(request, env, channel) {
    const asset = await env.ASSETS.fetch(new Request(new URL(manifestPath(channel), request.url), { method: "GET" }));
    if (asset.status === 404) {
      return { response: errors.noRelease(channel) };
    }
    if (!asset.ok) {
      return { response: errors.internal() };
    }
    const etag = asset.headers.get("ETag");
    const cached = memo.get(channel);
    if (etag !== null && cached && cached.etag === etag) {
      return { manifest: cached.manifest };
    }
    const text = await asset.text();
    try {
      const manifest = await openEnvelope(text, { keys, channel });
      if (etag !== null) {
        memo.set(channel, { etag, manifest });
      }
      return { manifest };
    } catch (e) {
      if (e instanceof ManifestError) {
        return { response: errors.manifestInvalid(e.message) };
      }
      throw e;
    }
  }

  async function check(request, env, url) {
    const parsed = parseCheckQuery(url.searchParams);
    if (parsed.error) {
      return errors.invalidParameter(parsed.error.param, parsed.error.message);
    }
    const { response, manifest } = await loadManifest(request, env, parsed.query.channel);
    if (response) {
      return response;
    }
    if (isExpired(manifest.payload, now())) {
      return errors.manifestInvalid("expires_at has passed");
    }
    return json(checkResponse(parsed.query, manifest.payload, manifest.envelope));
  }

  async function manifest(request, env, url) {
    const channel = channelFromManifestPath(url.pathname);
    if (channel === null) {
      return errors.unknownChannel();
    }
    const asset = await env.ASSETS.fetch(request);
    if (asset.status === 404) {
      return errors.noRelease(channel);
    }
    return asset;
  }

  async function api(request, env, url) {
    if (!(await allowed(request, env))) {
      return errors.rateLimited();
    }
    if (request.method !== "GET" && request.method !== "HEAD") {
      return errors.methodNotAllowed();
    }
    if (url.pathname === CHECK_PATH) {
      return check(request, env, url);
    }
    if (url.pathname.startsWith(MANIFEST_PREFIX)) {
      return manifest(request, env, url);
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

export default createHandler();
