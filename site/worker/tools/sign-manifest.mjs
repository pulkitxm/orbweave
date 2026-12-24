import { createPrivateKey, sign } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { encodeBase64, signedMessage } from "../envelope.mjs";
import { canonicalize } from "./canonical.mjs";
import { isMain, parseArgs, readSecret, run } from "./cli.mjs";

const KEY_ID = /^\d{4}[a-z]$/;

export function loadSigningKey(pem) {
  const key = createPrivateKey(pem);
  if (key.asymmetricKeyType !== "ec" || key.asymmetricKeyDetails?.namedCurve !== "prime256v1") {
    throw new Error("signing key is not an EC P-256 private key");
  }
  return key;
}

export function signPayload(payloadBytes, signers) {
  if (signers.length === 0) {
    throw new Error("at least one signing key is required");
  }
  const message = signedMessage(payloadBytes);
  const signatures = signers.map(({ keyId, key }) => {
    if (!KEY_ID.test(keyId)) {
      throw new Error(`key id ${keyId} is not <year><letter>`);
    }
    return { key_id: keyId, sig: sign("sha256", message, { key, dsaEncoding: "ieee-p1363" }).toString("base64") };
  });
  return canonicalize({ payload: encodeBase64(payloadBytes), signatures });
}

export function parseKeySpec(spec) {
  const at = spec.indexOf("=");
  if (at < 1) {
    throw new Error(`--key ${spec} is not <id>=<pem file or env:VAR>`);
  }
  return { keyId: spec.slice(0, at), key: loadSigningKey(readSecret(spec.slice(at + 1))) };
}

export function main(argv) {
  const options = parseArgs(argv, { repeated: ["key"] });
  if (!options.payload || !options.out) {
    throw new Error("usage: sign-manifest.mjs --payload <payload.json> --out <channel.json> --key <id>=<pem file or env:VAR> ...");
  }
  const signers = options.key.map(parseKeySpec);
  writeFileSync(options.out, signPayload(new Uint8Array(readFileSync(options.payload)), signers));
  return 0;
}

if (isMain(import.meta)) {
  run(main);
}
