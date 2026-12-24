export const CONTENT_TYPE = "application/json; charset=utf-8";

export const COMMON_HEADERS = Object.freeze({
  "Content-Type": CONTENT_TYPE,
  "Access-Control-Allow-Origin": "*",
  "X-Content-Type-Options": "nosniff",
});

export function json(body, status = 200, extra = {}) {
  const headers = new Headers(COMMON_HEADERS);
  headers.set("Cache-Control", status === 200 ? "public, max-age=60" : "no-store");
  for (const [name, value] of Object.entries(extra)) {
    headers.set(name, String(value));
  }
  return new Response(JSON.stringify(body), { status, headers });
}

export function error(status, code, message, param = null, extra = {}) {
  return json({ error: { code, message, param } }, status, extra);
}

export function withoutBody(response) {
  return new Response(null, { status: response.status, statusText: response.statusText, headers: response.headers });
}

export const errors = Object.freeze({
  invalidParameter: (param, message) => error(400, "invalid_parameter", message, param),
  notFound: () => error(404, "not_found", "No API endpoint at this path."),
  unknownChannel: () => error(404, "unknown_channel", "Channels are stable, beta and nightly.", "channel"),
  methodNotAllowed: () => error(405, "method_not_allowed", "Only GET and HEAD are allowed.", null, { Allow: "GET, HEAD" }),
  rateLimited: () => error(429, "rate_limited", "Too many requests, retry later.", null, { "Retry-After": 60 }),
  noRelease: (channel) =>
    error(503, "no_release", `No release has been published on the ${channel} channel yet.`, "channel", { "Retry-After": 3600 }),
  manifestInvalid: (reason) => error(503, "manifest_invalid", `The published manifest is not valid: ${reason}.`, null, { "Retry-After": 300 }),
  internal: () => error(500, "internal", "Internal error."),
});
