import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const prefix = Buffer.from("orbweave-update-v1\n", "ascii");
const releases = "https://github.com/pulkitxm/orbweave/releases/download/";

function canonical(value) {
  if (value === null || typeof value !== "object") {
    if (typeof value === "number" && !Number.isInteger(value)) {
      throw new Error("floats are not canonical");
    }
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return "[" + value.map(canonical).join(",") + "]";
  }
  const keys = Object.keys(value).sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  return "{" + keys.map((k) => JSON.stringify(k) + ":" + canonical(value[k])).join(",") + "}";
}

function keyPair() {
  const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
  const jwk = publicKey.export({ format: "jwk" });
  const point = Buffer.concat([Buffer.from([4]), Buffer.from(jwk.x, "base64url"), Buffer.from(jwk.y, "base64url")]);
  return { privateKey, point };
}

function signature(privateKey, payload) {
  return sign("sha256", Buffer.concat([prefix, payload]), { key: privateKey, dsaEncoding: "ieee-p1363" }).toString("base64");
}

function envelope(payload, signatures) {
  return JSON.stringify({ payload: payload.toString("base64"), signatures }, null, 2) + "\n";
}

const main = keyPair();
const other = keyPair();

function artifactBytes(build, target, kind) {
  return Buffer.from(`orbweave test artifact ${build} ${target} ${kind}\n`, "utf8");
}

const layouts = [
  ["macos-universal", "app_zip"],
  ["windows-x64", "msi"],
  ["windows-x64", "exe"],
  ["windows-arm64", "msi"],
  ["windows-arm64", "exe"],
  ["linux-x64", "bin"],
  ["linux-arm64", "bin"],
];

function payload(overrides = {}) {
  const build = overrides.build ?? 42;
  const version = overrides.version ?? "0.4.2";
  const artifacts = layouts.map(([target, kind]) => {
    const bytes = artifactBytes(build, target, kind);
    return {
      kind,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      size: bytes.length,
      target,
      url: `${releases}v${version}/orbweave-${version}-${target}.${kind}`,
    };
  });
  const base = {
    artifacts,
    build,
    channel: "stable",
    critical: false,
    expires_at: "2027-01-07T10:00:00Z",
    issued_at: "2026-12-24T10:00:00Z",
    min_os: { macos: "26.0", windows: "10.0.22000" },
    minimum_supported_build: 30,
    notes_url: `https://orbweave.pulkit.page/changelog/${version}/`,
    product: "orbweave",
    published_at: "2026-12-20T09:00:00Z",
    rollout_percent: 100,
    schema: 1,
    version,
  };
  return { ...base, ...overrides, artifacts: overrides.artifacts ?? artifacts };
}

function signed(name, value, keys = [["test1", main.privateKey]]) {
  const bytes = Buffer.from(typeof value === "string" ? value : canonical(value), "utf8");
  const sigs = keys.map(([id, key]) => ({ key_id: id, sig: signature(key, bytes) }));
  writeFileSync(join(here, name), envelope(bytes, sigs));
}

signed("valid.json", payload());
signed("halted.json", payload({ rollout_percent: 0 }));
signed("partial.json", payload({ rollout_percent: 25 }));
signed("critical.json", payload({ rollout_percent: 1, critical: true }));
signed("required.json", payload({ rollout_percent: 1, minimum_supported_build: 41 }));
signed("older-build.json", payload({ build: 41, version: "0.4.1", issued_at: "2026-12-24T11:00:00Z" }));
signed("older-issue.json", payload({ build: 43, version: "0.4.3", issued_at: "2026-12-23T10:00:00Z" }));
signed("newer.json", payload({ build: 44, version: "0.4.4", issued_at: "2026-12-24T11:00:00Z" }));
signed("beta.json", payload({ channel: "beta", version: "0.4.2-beta.1" }));
signed("expired.json", payload({ issued_at: "2026-11-01T10:00:00Z", expires_at: "2026-11-15T10:00:00Z" }));
signed("min-os.json", payload({ min_os: { macos: "99.0", windows: "99.0", linux: "99.0" } }));
signed("no-artifacts.json", payload({ artifacts: [] }));
signed("schema-2.json", { ...payload(), schema: 2 });
signed("unknown-key-only.json", payload(), [["9999z", other.privateKey]]);
signed("bad-and-good.json", payload(), [["test1", other.privateKey], ["test1", main.privateKey]]);
signed("noncanonical.json", JSON.stringify(payload(), null, 2));

const valid = Buffer.from(canonical(payload()), "utf8");
const goodSig = signature(main.privateKey, valid);
const tampered = Buffer.from(canonical(payload({ build: 4200 })), "utf8");
writeFileSync(join(here, "tampered.json"), envelope(tampered, [{ key_id: "test1", sig: goodSig }]));
writeFileSync(join(here, "bad-base64.json"), JSON.stringify({ payload: "@@not base64@@", signatures: [{ key_id: "test1", sig: goodSig }] }) + "\n");
writeFileSync(join(here, "short-signature.json"), envelope(valid, [{ key_id: "test1", sig: Buffer.alloc(10).toString("base64") }]));
writeFileSync(join(here, "extra-fields.json"), JSON.stringify({ payload: valid.toString("base64"), signatures: [{ key_id: "test1", sig: goodSig, note: "x" }], future: true }) + "\n");
const big = Buffer.from(canonical({ ...payload(), padding: "x".repeat(70000) }), "utf8");
writeFileSync(join(here, "oversize.json"), envelope(big, [{ key_id: "test1", sig: signature(main.privateKey, big) }]));

writeFileSync(join(here, "keys.txt"), `test1 ${main.point.toString("hex")}\n`);
writeFileSync(join(here, "canonical.txt"), canonical(payload()));
