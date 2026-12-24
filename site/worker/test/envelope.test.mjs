import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ManifestError,
  decodeBase64,
  decodePayload,
  encodeBase64,
  formatTimestamp,
  isExpired,
  openEnvelope,
  parseEnvelope,
  parseTimestamp,
  payloadProblems,
} from "../envelope.mjs";
import { canonicalBytes } from "../tools/canonical.mjs";
import { KEYS, KEY_A, KEY_B, artifact, envelopeFor, samplePayload, testKey } from "./helpers.mjs";

const bytes = (s) => new TextEncoder().encode(s);

async function rejects(text, code, options = { keys: KEYS, channel: "stable" }) {
  await assert.rejects(openEnvelope(text, options), (e) => e instanceof ManifestError && e.code === code);
}

test("base64 must be standard and padded", () => {
  assert.deepEqual(decodeBase64("TWFu"), bytes("Man"));
  assert.deepEqual(decodeBase64("TWE="), bytes("Ma"));
  assert.deepEqual(decodeBase64("TQ=="), bytes("M"));
  assert.deepEqual(decodeBase64(""), new Uint8Array());
  for (const bad of ["TWE", "TQ", "TW-u", "TW_u", "TW u", "TWFu\n", "T===", "=TWF", "TWF=", "TR==", 7, null]) {
    assert.equal(decodeBase64(bad), null, String(bad));
  }
  assert.equal(encodeBase64(bytes("Ma")), "TWE=");
});

test("timestamps are exactly YYYY-MM-DDTHH:MM:SSZ", () => {
  assert.equal(parseTimestamp("2026-12-24T10:00:00Z"), Date.UTC(2026, 11, 24, 10));
  for (const bad of ["2026-12-24T10:00:00.000Z", "2026-12-24T10:00:00+00:00", "2026-12-24 10:00:00Z", "2026-02-30T00:00:00Z", "2026-12-24T24:00:00Z", "2026-12-24", ""]) {
    assert.equal(parseTimestamp(bad), null, bad);
  }
  assert.equal(formatTimestamp(Date.UTC(2027, 0, 7, 10)), "2027-01-07T10:00:00Z");
});

test("the sample payload is valid", () => {
  assert.deepEqual(payloadProblems(samplePayload()), []);
  assert.deepEqual(payloadProblems(samplePayload({ min_os: {}, minimum_supported_build: 0, rollout_percent: 0 })), []);
  assert.deepEqual(payloadProblems(samplePayload({ version: "0.5.0-nightly.20261224", channel: "nightly" })), []);
});

test("every field rule rejects bad values", () => {
  const cases = [
    { product: "other" },
    { channel: "canary" },
    { version: "v0.4.2" },
    { version: "0.4" },
    { version: `0.4.2-${"x".repeat(64)}` },
    { build: 0 },
    { build: 2 ** 53 },
    { build: "42" },
    { build: 4.5 },
    { published_at: "2026-12-20" },
    { issued_at: "2026-12-24T10:00:00.5Z" },
    { expires_at: "2026-12-24T10:00:00Z" },
    { expires_at: "2026-12-23T10:00:00Z" },
    { notes_url: "http://orbweave.pulkit.page/" },
    { notes_url: "https://" },
    { critical: "false" },
    { rollout_percent: 101 },
    { rollout_percent: -1 },
    { minimum_supported_build: -1 },
    { min_os: null },
    { min_os: { macos: 26 } },
    { min_os: { windows: "10.0.x" } },
    { artifacts: [] },
    { artifacts: "none" },
    { artifacts: [null] },
    { artifacts: [artifact("macos-intel", "app_zip")] },
    { artifacts: [artifact("macos-universal", "dmg")] },
    { artifacts: [artifact("linux-x64", "bin", { url: "https://example.com/orbweave" })] },
    { artifacts: [artifact("linux-x64", "bin", { url: "http://github.com/pulkitxm/orbweave/releases/download/v1/x" })] },
    ...[
      "../../../attacker/orbweave/releases/download/v1/orbweave",
      "v1/../../../../attacker/orbweave/releases/download/v1/orbweave",
      "%2e%2e/%2E%2E/%2e%2e/attacker/x",
      "v0.4.2/orbweave-0.4.2-linux-x64?x=1",
      "v0.4.2/orbweave-0.4.2-linux-x64?",
      "v0.4.2/orbweave-0.4.2-linux-x64#x",
      "v0.4.2/sub/orbweave-0.4.2-linux-x64",
      "v0.4.2//orbweave-0.4.2-linux-x64",
      "v0.4.2/",
      "/orbweave-0.4.2-linux-x64",
      "v0.4.2/orbweave 0.4.2",
    ].map((path) => ({ artifacts: [artifact("linux-x64", "bin", { url: `https://github.com/pulkitxm/orbweave/releases/download/${path}` })] })),
    { artifacts: [artifact("linux-x64", "bin", { url: "https://github.com/pulkitxm/orbweave/releases/download.evil.example/v1/x" })] },
    { artifacts: [artifact("linux-x64", "bin", { url: "https://github.com:443/pulkitxm/orbweave/releases/download/v1/x" })] },
    { artifacts: [artifact("linux-x64", "bin", { size: 0 })] },
    { artifacts: [artifact("linux-x64", "bin", { size: 536870913 })] },
    { artifacts: [artifact("linux-x64", "bin", { sha256: "A".repeat(64) })] },
    { artifacts: [artifact("linux-x64", "bin", { sha256: "a".repeat(63) })] },
    { artifacts: [artifact("linux-x64", "bin", { signer: "" })] },
    { artifacts: [artifact("linux-x64", "bin"), artifact("linux-x64", "bin")] },
  ];
  for (const overrides of cases) {
    assert.notDeepEqual(payloadProblems(samplePayload(overrides)), [], JSON.stringify(overrides));
  }
  assert.notDeepEqual(payloadProblems([]), []);
  assert.notDeepEqual(payloadProblems(null), []);
});

test("unknown payload fields are ignored", () => {
  assert.deepEqual(payloadProblems(samplePayload({ future_field: { anything: 1 } })), []);
});

test("schema other than 1 is unsupported_schema", () => {
  assert.throws(() => decodePayload(canonicalBytes(samplePayload({ schema: 2 }))), (e) => e.code === "unsupported_schema");
  assert.throws(() => decodePayload(bytes("{")), (e) => e.code === "malformed_manifest");
  assert.throws(() => decodePayload(new Uint8Array([0xff])), (e) => e.code === "malformed_manifest");
});

test("a valid envelope opens", async () => {
  const opened = await openEnvelope(envelopeFor(samplePayload()), { keys: KEYS, channel: "stable" });
  assert.equal(opened.payload.build, 42);
  assert.equal(opened.envelope.signatures[0].key_id, "2026a");
});

test("a tampered payload fails", async () => {
  const envelope = JSON.parse(envelopeFor(samplePayload()));
  envelope.payload = encodeBase64(canonicalBytes(samplePayload({ build: 43 })));
  await rejects(JSON.stringify(envelope), "bad_signature");
});

test("an envelope signed only by an unknown key fails", async () => {
  await rejects(envelopeFor(samplePayload(), [testKey("2026a")]), "bad_signature");
  await rejects(envelopeFor(samplePayload(), [{ ...KEY_A, keyId: "2099z" }]), "bad_signature");
});

test("one bad and one good signature is accepted", async () => {
  const envelope = JSON.parse(envelopeFor(samplePayload(), [KEY_A, KEY_B]));
  envelope.signatures[0].sig = envelope.signatures[1].sig;
  const opened = await openEnvelope(JSON.stringify(envelope), { keys: KEYS, channel: "stable" });
  assert.equal(opened.payload.version, "0.4.2");
});

test("unknown envelope fields and unknown key ids are ignored", async () => {
  const envelope = JSON.parse(envelopeFor(samplePayload()));
  envelope.extra = true;
  envelope.signatures.unshift({ key_id: "1999a", sig: envelope.signatures[0].sig });
  await openEnvelope(JSON.stringify(envelope), { keys: KEYS, channel: "stable" });
});

test("signature entries with unknown key ids are ignored whatever their sig holds", async () => {
  const good = JSON.parse(envelopeFor(samplePayload()));
  for (const sig of ["TWFu", "%%%", 7, null, undefined, { r: 1 }]) {
    const envelope = { ...good, signatures: [{ key_id: "2028a", sig }, ...good.signatures] };
    assert.equal((await openEnvelope(JSON.stringify(envelope), { keys: KEYS, channel: "stable" })).payload.build, 42);
  }
});

test("releases served under the prefix with escaped names stay valid", () => {
  const url = "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2%2Bmeta/orbweave-0.4.2%2Bmeta-linux-x64";
  assert.deepEqual(payloadProblems(samplePayload({ artifacts: [artifact("linux-x64", "bin", { url })] })), []);
});

test("a non-canonical but validly signed payload is accepted", async () => {
  const text = JSON.stringify(samplePayload(), null, 2);
  const opened = await openEnvelope(envelopeFor(bytes(text)), { keys: KEYS, channel: "stable" });
  assert.equal(opened.payload.build, 42);
});

test("malformed envelopes are rejected before verification", async () => {
  const good = JSON.parse(envelopeFor(samplePayload()));
  await rejects("not json", "malformed_manifest");
  await rejects("[]", "malformed_manifest");
  await rejects(JSON.stringify({ ...good, payload: "%%%" }), "malformed_manifest");
  await rejects(JSON.stringify({ ...good, signatures: {} }), "malformed_manifest");
  await rejects(JSON.stringify({ ...good, signatures: [{ sig: good.signatures[0].sig }] }), "malformed_manifest");
  await rejects(JSON.stringify({ ...good, signatures: [{ key_id: "2026a", sig: "TWFu" }] }), "bad_signature");
  await rejects(JSON.stringify({ ...good, signatures: [{ key_id: "2026a", sig: 7 }] }), "bad_signature");
  await rejects(JSON.stringify({ ...good, signatures: [] }), "bad_signature");
  await rejects(`${JSON.stringify(good)}${" ".repeat(65536)}`, "oversize");
  assert.throws(() => parseEnvelope(42), (e) => e.code === "oversize");
});

test("a signed manifest for another channel is channel_mismatch", async () => {
  await rejects(envelopeFor(samplePayload({ channel: "beta" })), "channel_mismatch");
});

test("an invalid but signed payload is rejected", async () => {
  await rejects(envelopeFor(samplePayload({ product: "x" })), "malformed_manifest");
  await rejects(envelopeFor(samplePayload({ schema: 2 })), "unsupported_schema");
});

test("expiry is strict on the server", () => {
  const payload = samplePayload();
  const at = parseTimestamp(payload.expires_at);
  assert.equal(isExpired(payload, at), false);
  assert.equal(isExpired(payload, at + 1000), true);
});
