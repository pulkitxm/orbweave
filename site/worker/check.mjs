import { CHANNELS, KINDS, MAX_BUILD, TARGETS, osOf } from "./envelope.mjs";

export const DEFAULT_KIND = Object.freeze({ macos: "app_zip", windows: "msi", linux: "bin" });

const DIGITS = /^\d{1,16}$/;

export function parseCheckQuery(searchParams) {
  const channel = searchParams.get("channel");
  if (channel === null || channel === "") {
    return { error: { param: "channel", message: "channel is required: stable, beta or nightly." } };
  }
  if (!CHANNELS.includes(channel)) {
    return { error: { param: "channel", message: "channel must be stable, beta or nightly." } };
  }
  const target = searchParams.get("target");
  if (target === null || target === "") {
    return { error: { param: "target", message: `target is required: ${TARGETS.join(", ")}.` } };
  }
  if (!TARGETS.includes(target)) {
    return { error: { param: "target", message: `target must be one of ${TARGETS.join(", ")}.` } };
  }
  const buildText = searchParams.get("build");
  if (buildText === null || buildText === "") {
    return { error: { param: "build", message: "build is required: the running build number, or 0 for the latest." } };
  }
  const build = DIGITS.test(buildText) ? Number(buildText) : NaN;
  if (!Number.isSafeInteger(build) || build > MAX_BUILD) {
    return { error: { param: "build", message: "build must be an integer from 0 to 2^53 - 1." } };
  }
  const kindText = searchParams.get("kind");
  const kind = kindText === null || kindText === "" ? DEFAULT_KIND[osOf(target)] : kindText;
  if (!KINDS.includes(kind)) {
    return { error: { param: "kind", message: `kind must be one of ${KINDS.join(", ")}.` } };
  }
  return { query: { channel, target, build, kind, version: searchParams.get("version") } };
}

export function checkStatus(query, payload) {
  const artifact = payload.artifacts.find((a) => a.target === query.target && a.kind === query.kind) ?? null;
  if (payload.build <= query.build) {
    return { status: "up_to_date", artifact: null };
  }
  if (artifact === null) {
    return { status: "unavailable", artifact: null };
  }
  if (payload.rollout_percent === 0) {
    return { status: "paused", artifact: null };
  }
  return { status: "update_available", artifact };
}

export function checkResponse(query, payload, envelope) {
  const { status, artifact } = checkStatus(query, payload);
  return {
    schema: 1,
    status,
    channel: query.channel,
    target: query.target,
    current: { build: query.build, version: query.version },
    latest: {
      version: payload.version,
      build: payload.build,
      published_at: payload.published_at,
      notes_url: payload.notes_url,
      critical: payload.critical,
      rollout_percent: payload.rollout_percent,
      minimum_supported_build: payload.minimum_supported_build,
      min_os: payload.min_os[osOf(query.target)] ?? null,
    },
    required: status === "update_available" && query.build < payload.minimum_supported_build,
    artifact:
      artifact === null
        ? null
        : { kind: artifact.kind, url: artifact.url, size: artifact.size, sha256: artifact.sha256, signer: artifact.signer ?? null },
    envelope,
  };
}
