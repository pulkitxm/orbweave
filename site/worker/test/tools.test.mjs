import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { decodeBase64, encodeBase64, openEnvelope, parseTimestamp } from "../envelope.mjs";
import { canonicalBytes, isCanonical } from "../tools/canonical.mjs";
import {
  LIFETIME_MS,
  artifactsFromDir,
  classifyAsset,
  parseMinOs,
  publishPayload,
  resignPayload,
  rolloutPayload,
  trustedPrevious,
  versionFromTag,
} from "../tools/make-manifest.mjs";
import { loadSigningKey, signPayload } from "../tools/sign-manifest.mjs";
import { manifestProblems, parsePublicKeys } from "../tools/verify-manifest.mjs";
import { KEYS, KEY_A, KEY_B, NOW, envelopeFor, samplePayload, testKey } from "./helpers.mjs";

const TOOLS = fileURLToPath(new URL("../tools/", import.meta.url));
const scratch = mkdtempSync(join(tmpdir(), "orbweave-update-tools-"));
after(() => rmSync(scratch, { recursive: true, force: true }));

function releaseDir(version) {
  const dir = mkdtempSync(join(scratch, "assets-"));
  const files = {
    [`orbweave-${version}-macos-universal.app.zip`]: "mac zip",
    [`orbweave-${version}-macos-universal.dmg`]: "mac dmg",
    [`orbweave-${version}-windows-x64.msi`]: "win x64 msi",
    [`orbweave-${version}-windows-x64.exe`]: "win x64 exe",
    [`orbweave-${version}-windows-arm64.msi`]: "win arm64 msi",
    [`orbweave-${version}-linux-x64`]: "linux x64 elf",
    [`orbweave-${version}-linux-x64.tar.gz`]: "linux tarball",
    [`orbweave-${version}-linux-arm64`]: "linux arm64 elf",
    "SHA256SUMS": "sums",
  };
  for (const [name, body] of Object.entries(files)) {
    writeFileSync(join(dir, name), body);
  }
  return dir;
}

function node(script, args, env = {}) {
  return spawnSync(process.execPath, [join(TOOLS, script), ...args], { encoding: "utf8", env: { ...process.env, ...env } });
}

describe("make-manifest", () => {
  test("asset names map to target and kind", () => {
    assert.deepEqual(classifyAsset("orbweave-0.4.2-macos-universal.app.zip", "0.4.2"), { target: "macos-universal", kind: "app_zip" });
    assert.deepEqual(classifyAsset("orbweave-0.4.2-windows-arm64.exe", "0.4.2"), { target: "windows-arm64", kind: "exe" });
    assert.deepEqual(classifyAsset("orbweave-0.4.2-linux-arm64", "0.4.2"), { target: "linux-arm64", kind: "bin" });
    assert.deepEqual(classifyAsset("orbweave-1.0.0-beta.2-windows-x64.msi", "1.0.0-beta.2"), { target: "windows-x64", kind: "msi" });
    for (const name of [
      "orbweave-0.4.2-macos-universal.dmg",
      "orbweave-0.4.2-linux-x64.tar.gz",
      "orbweave-0.4.2-linux-x64.msi",
      "orbweave-0.4.2-macos-universal",
      "orbweave-0.4.1-linux-x64",
      "orbweave-0.4.2-freebsd-x64",
      "SHA256SUMS",
    ]) {
      assert.equal(classifyAsset(name, "0.4.2"), null, name);
    }
  });

  test("artifacts carry local size and sha256 and the signer per OS", () => {
    const dir = releaseDir("0.4.2");
    const artifacts = artifactsFromDir(dir, { tag: "v0.4.2", version: "0.4.2", signers: { macos: "ABCDE12345", windows: "Orbweave" } });
    assert.deepEqual(
      artifacts.map((a) => `${a.target}/${a.kind}`),
      ["linux-arm64/bin", "linux-x64/bin", "macos-universal/app_zip", "windows-arm64/msi", "windows-x64/exe", "windows-x64/msi"],
    );
    const mac = artifacts.find((a) => a.kind === "app_zip");
    assert.equal(mac.url, "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-0.4.2-macos-universal.app.zip");
    assert.equal(mac.size, 7);
    assert.equal(mac.sha256, createHash("sha256").update("mac zip").digest("hex"));
    assert.equal(mac.signer, "ABCDE12345");
    assert.equal(artifacts.find((a) => a.kind === "msi").signer, "Orbweave");
    assert.equal(artifacts.find((a) => a.kind === "bin").signer, undefined);
    assert.equal(artifactsFromDir(dir, { tag: "v0.4.2", version: "0.4.2" })[0].signer, undefined);
  });

  test("tags must match the channel", () => {
    assert.equal(versionFromTag("v0.4.2", "stable"), "0.4.2");
    assert.equal(versionFromTag("v0.5.0-beta.3", "beta"), "0.5.0-beta.3");
    assert.equal(versionFromTag("v0.5.0-nightly.20261224", "nightly"), "0.5.0-nightly.20261224");
    assert.throws(() => versionFromTag("0.4.2", "stable"));
    assert.throws(() => versionFromTag("v0.5.0-beta.3", "stable"));
    assert.throws(() => versionFromTag("v0.4.2", "nightly"));
    assert.throws(() => versionFromTag("v0.5.0-nightly.1", "beta"));
  });

  test("min_os parses os=version pairs", () => {
    assert.deepEqual(parseMinOs("macos=26.0,windows=10.0.22000"), { macos: "26.0", windows: "10.0.22000" });
    assert.deepEqual(parseMinOs(""), {});
    assert.throws(() => parseMinOs("beos=5"));
    assert.throws(() => parseMinOs("macos"));
  });

  test("publish builds a valid payload that expires in 14 days", () => {
    const artifacts = artifactsFromDir(releaseDir("0.4.2"), { tag: "v0.4.2", version: "0.4.2" });
    const payload = publishPayload({ channel: "stable", tag: "v0.4.2", build: 42, artifacts, nowMs: NOW });
    assert.equal(payload.schema, 1);
    assert.equal(payload.product, "orbweave");
    assert.equal(payload.version, "0.4.2");
    assert.equal(payload.issued_at, "2026-12-24T12:00:00Z");
    assert.equal(payload.published_at, "2026-12-24T12:00:00Z");
    assert.equal(parseTimestamp(payload.expires_at) - parseTimestamp(payload.issued_at), LIFETIME_MS);
    assert.equal(payload.rollout_percent, 100);
    assert.equal(payload.critical, false);
    assert.equal(payload.minimum_supported_build, 0);
    assert.deepEqual(payload.min_os, { macos: "26.0", windows: "10.0.22000" });
    assert.equal(payload.notes_url, "https://github.com/pulkitxm/orbweave/releases/tag/v0.4.2");
  });

  test("publish refuses a build that does not grow, and keeps the previous floor", () => {
    const artifacts = artifactsFromDir(releaseDir("0.4.3"), { tag: "v0.4.3", version: "0.4.3" });
    const previous = samplePayload();
    assert.throws(() => publishPayload({ channel: "stable", tag: "v0.4.3", build: 42, artifacts, nowMs: NOW, previous }), /not above/);
    const next = publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, previous });
    assert.equal(next.minimum_supported_build, 30);
    const raised = publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, previous, minimumSupportedBuild: 43 });
    assert.equal(raised.minimum_supported_build, 43);
    assert.throws(() => publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts: [], nowMs: NOW }), /no release assets/);
    assert.throws(() => publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, rolloutPercent: 101 }), /rollout_percent/);
  });

  test("resign and rollout keep the release and move the dates", () => {
    const previous = samplePayload();
    const resigned = resignPayload(previous, NOW);
    assert.deepEqual({ ...resigned, issued_at: previous.issued_at, expires_at: previous.expires_at }, previous);
    assert.equal(resigned.issued_at, "2026-12-24T12:00:00Z");
    assert.equal(resigned.expires_at, "2027-01-07T12:00:00Z");
    const halted = rolloutPayload(previous, 0, NOW);
    assert.equal(halted.rollout_percent, 0);
    assert.equal(halted.build, 42);
    assert.throws(() => rolloutPayload(previous, 120, NOW));
  });

  test("the previous payload is read back only from a verified envelope for the channel", async () => {
    const options = { keys: KEYS, channel: "stable" };
    assert.deepEqual(await trustedPrevious(envelopeFor(samplePayload()), options), samplePayload());
    assert.deepEqual(await trustedPrevious(envelopeFor(samplePayload({ expires_at: "2026-12-25T00:00:00Z" })), options), samplePayload({ expires_at: "2026-12-25T00:00:00Z" }));
    await assert.rejects(trustedPrevious('{"payload":"%"}', options), /not trusted/);
    await assert.rejects(trustedPrevious(envelopeFor(samplePayload(), [testKey("2026a")]), options), /not trusted/);
    await assert.rejects(trustedPrevious(JSON.stringify({ payload: encodeBase64(canonicalBytes(samplePayload({ build: 999 }))), signatures: [] }), options), /not trusted/);
    await assert.rejects(trustedPrevious(envelopeFor(samplePayload({ channel: "beta" })), options), /not trusted/);
    await assert.rejects(trustedPrevious(envelopeFor(samplePayload()), { keys: {}, channel: "stable" }), /not trusted/);
  });

  test("publish refuses a previous manifest for another channel and a floor above the build", () => {
    const artifacts = artifactsFromDir(releaseDir("0.4.3"), { tag: "v0.4.3", version: "0.4.3" });
    const previous = samplePayload({ channel: "beta" });
    assert.throws(() => publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, previous }), /for beta, not stable/);
    assert.throws(() => publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, minimumSupportedBuild: 44 }), /above build 43/);
    assert.equal(publishPayload({ channel: "stable", tag: "v0.4.3", build: 43, artifacts, nowMs: NOW, minimumSupportedBuild: 43 }).minimum_supported_build, 43);
  });
});

describe("sign-manifest", () => {
  test("only EC P-256 keys are accepted", async () => {
    const { generateKeyPairSync } = await import("node:crypto");
    const rsa = generateKeyPairSync("rsa", { modulusLength: 2048 }).privateKey.export({ format: "pem", type: "pkcs8" });
    const p384 = generateKeyPairSync("ec", { namedCurve: "secp384r1" }).privateKey.export({ format: "pem", type: "pkcs8" });
    assert.throws(() => loadSigningKey(rsa), /P-256/);
    assert.throws(() => loadSigningKey(p384), /P-256/);
    assert.equal(loadSigningKey(KEY_A.pem).asymmetricKeyType, "ec");
  });

  test("signing produces a canonical envelope that opens with WebCrypto", async () => {
    const bytes = canonicalBytes(samplePayload());
    const text = signPayload(bytes, [KEY_A, KEY_B]);
    assert.equal(isCanonical(new TextEncoder().encode(text)), true);
    const envelope = JSON.parse(text);
    assert.deepEqual(Object.keys(envelope), ["payload", "signatures"]);
    assert.deepEqual(decodeBase64(envelope.payload), bytes);
    assert.deepEqual(envelope.signatures.map((s) => s.key_id), ["2026a", "2027a"]);
    assert.equal(decodeBase64(envelope.signatures[0].sig).length, 64);
    for (const keys of [KEYS, { "2026a": KEY_A.publicHex }, { "2027a": KEY_B.publicHex }]) {
      assert.equal((await openEnvelope(text, { keys, channel: "stable" })).payload.build, 42);
    }
  });

  test("key ids and key lists are checked", () => {
    assert.throws(() => signPayload(canonicalBytes({}), []), /at least one/);
    assert.throws(() => signPayload(canonicalBytes({}), [{ ...KEY_A, keyId: "prod" }]), /year/);
  });
});

describe("verify-manifest", () => {
  const options = { keys: KEYS, channel: "stable", nowMs: NOW };

  test("a freshly signed manifest has no problems", async () => {
    assert.deepEqual(await manifestProblems(envelopeFor(samplePayload()), options), []);
    assert.deepEqual(await manifestProblems(envelopeFor(samplePayload(), [KEY_A, KEY_B]), options), []);
  });

  test("publishing problems are reported", async () => {
    const expect = async (text, pattern, opts = options) => {
      const problems = await manifestProblems(text, opts);
      assert.ok(problems.some((p) => pattern.test(p)), `${pattern} in ${JSON.stringify(problems)}`);
    };
    await expect(envelopeFor(samplePayload()), /no public keys/, { ...options, keys: {} });
    await expect("nope", /not JSON/);
    await expect(envelopeFor(new TextEncoder().encode(JSON.stringify(samplePayload(), null, 1))), /canonical/);
    await expect(envelopeFor(samplePayload(), [testKey("2026a")]), /2026a does not verify/);
    await expect(envelopeFor(samplePayload(), [KEY_A, testKey("2031a")]), /2031a is not embedded/);
    await expect(JSON.stringify({ payload: encodeBase64(canonicalBytes(samplePayload())), signatures: [] }), /no signatures/);
    await expect(envelopeFor(samplePayload({ channel: "beta" })), /not stable/);
    await expect(envelopeFor(samplePayload()), /expired/, { ...options, nowMs: Date.parse("2027-02-01T00:00:00Z") });
    await expect(envelopeFor(samplePayload({ artifacts: [{ ...samplePayload().artifacts[0], url: "https://example.com/x.zip" }] })), /release download URL/);
    await expect(envelopeFor(samplePayload({ schema: 2 })), /schema/);
  });

  test("public keys on the command line must be 65-byte points", () => {
    assert.deepEqual(parsePublicKeys([`2026a=${KEY_A.publicHex}`]), { "2026a": KEY_A.publicHex });
    assert.throws(() => parsePublicKeys(["2026a=04ab"]));
  });
});

describe("command line round trip", () => {
  test("make, sign and verify through the scripts", () => {
    const assets = releaseDir("0.5.0-beta.1");
    const keyFile = join(scratch, "2026a.pem");
    writeFileSync(keyFile, KEY_A.pem);
    const payloadFile = join(scratch, "payload.json");
    const envelopeFile = join(scratch, "beta.json");
    const make = node("make-manifest.mjs", [
      "publish",
      "--channel",
      "beta",
      "--tag",
      "v0.5.0-beta.1",
      "--build",
      "50",
      "--assets",
      assets,
      "--critical",
      "true",
      "--rollout",
      "40",
      "--signer-macos",
      "ABCDE12345",
      "--signer-windows",
      "",
      "--now",
      "2026-12-24T12:00:00Z",
      "--out",
      payloadFile,
    ]);
    assert.equal(make.status, 0, make.stderr);
    const payload = JSON.parse(readFileSync(payloadFile, "utf8"));
    assert.equal(payload.critical, true);
    assert.equal(payload.rollout_percent, 40);
    assert.equal(payload.artifacts.find((a) => a.kind === "msi").signer, undefined);
    assert.equal(isCanonical(readFileSync(payloadFile)), true);

    const sign = node("sign-manifest.mjs", ["--payload", payloadFile, "--out", envelopeFile, "--key", "2026a=env:TEST_UPDATE_KEY", "--key", `2027a=${keyFile}`], {
      TEST_UPDATE_KEY: KEY_A.pem,
    });
    assert.equal(sign.status, 0, sign.stderr);
    const keyArgs = ["--public-key", `2026a=${KEY_A.publicHex}`, "--public-key", `2027a=${KEY_A.publicHex}`, "--now", "2026-12-25T00:00:00Z"];
    const verify = node("verify-manifest.mjs", [envelopeFile, "--channel", "beta", ...keyArgs]);
    assert.equal(verify.status, 0, verify.stderr);
    assert.match(verify.stdout, /beta\.json: ok/);
    const wrongChannel = node("verify-manifest.mjs", [envelopeFile, "--channel", "stable", ...keyArgs]);
    assert.equal(wrongChannel.status, 1);
    assert.match(wrongChannel.stderr, /not stable/);

    const trust = ["--public-key", `2026a=${KEY_A.publicHex}`];
    const halted = join(scratch, "halted.json");
    const rollout = node("make-manifest.mjs", ["rollout", "--channel", "beta", "--envelope", envelopeFile, "--percent", "0", "--now", "2026-12-26T00:00:00Z", "--out", halted, ...trust]);
    assert.equal(rollout.status, 0, rollout.stderr);
    const haltedPayload = JSON.parse(readFileSync(halted, "utf8"));
    assert.equal(haltedPayload.rollout_percent, 0);
    assert.equal(haltedPayload.issued_at, "2026-12-26T00:00:00Z");

    const again = node("make-manifest.mjs", ["publish", "--channel", "beta", "--tag", "v0.5.0-beta.1", "--build", "50", "--assets", assets, "--previous", envelopeFile, "--out", payloadFile, ...trust]);
    assert.equal(again.status, 1);
    assert.match(again.stderr, /not above the published build 50/);

    const forged = join(scratch, "forged.json");
    const forgedPayload = { ...JSON.parse(readFileSync(halted, "utf8")), artifacts: [{ ...payload.artifacts[0], sha256: "b".repeat(64) }] };
    writeFileSync(forged, JSON.stringify({ payload: encodeBase64(canonicalBytes(forgedPayload)), signatures: [] }));
    for (const args of [
      ["resign", "--channel", "beta", "--envelope", forged],
      ["rollout", "--channel", "beta", "--envelope", forged, "--percent", "100"],
      ["resign", "--channel", "beta", "--envelope", envelopeFile],
      ["resign", "--channel", "stable", "--envelope", envelopeFile, ...trust],
      ["publish", "--channel", "beta", "--tag", "v0.5.0-beta.1", "--build", "51", "--assets", assets, "--previous", forged, ...trust],
    ]) {
      const refused = node("make-manifest.mjs", [...args, "--out", join(scratch, "refused.json")]);
      assert.equal(refused.status, 1, args.join(" "));
      assert.match(refused.stderr, /not trusted/, args.join(" "));
    }
    const resigned = node("make-manifest.mjs", ["resign", "--channel", "beta", "--envelope", envelopeFile, "--now", "2027-03-01T00:00:00Z", "--out", join(scratch, "resigned.json"), ...trust]);
    assert.equal(resigned.status, 0, resigned.stderr);
  });

  test("scripts fail with a message on bad input", () => {
    const missingKey = node("sign-manifest.mjs", ["--payload", "x", "--out", "y", "--key", "2026a=env:NO_SUCH_UPDATE_KEY"], { NO_SUCH_UPDATE_KEY: "" });
    assert.equal(missingKey.status, 1);
    assert.match(missingKey.stderr, /NO_SUCH_UPDATE_KEY is empty/);
    const usage = node("make-manifest.mjs", ["publish", "--channel", "stable", "--out", join(scratch, "x.json")]);
    assert.equal(usage.status, 1);
    assert.match(usage.stderr, /publish needs/);
    const noChannel = node("make-manifest.mjs", ["resign", "--envelope", join(scratch, "missing.json"), "--out", join(scratch, "x.json")]);
    assert.equal(noChannel.status, 1);
    assert.match(noChannel.stderr, /--channel must be/);
    const resign = node("make-manifest.mjs", ["resign", "--channel", "stable", "--envelope", join(scratch, "missing.json"), "--out", join(scratch, "x.json")]);
    assert.equal(resign.status, 1);
    assert.match(resign.stderr, /existing manifest/);
  });

  test("public-key prints the 65-byte point of a PEM key", () => {
    const keyFile = join(scratch, "pk.pem");
    writeFileSync(keyFile, KEY_B.pem);
    const out = execFileSync(process.execPath, [join(TOOLS, "public-key.mjs"), keyFile], { encoding: "utf8" });
    assert.equal(out.trim(), KEY_B.publicHex);
    assert.match(out, /^04[0-9a-f]{128}\n$/);
  });
});
