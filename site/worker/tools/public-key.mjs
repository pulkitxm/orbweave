import { createPublicKey } from "node:crypto";
import { readFileSync } from "node:fs";
import { isMain, run } from "./cli.mjs";

export function publicKeyHex(pem) {
  const jwk = createPublicKey(pem).export({ format: "jwk" });
  if (jwk.kty !== "EC" || jwk.crv !== "P-256") {
    throw new Error("key is not an EC P-256 key");
  }
  return `04${Buffer.from(jwk.x, "base64url").toString("hex")}${Buffer.from(jwk.y, "base64url").toString("hex")}`;
}

export function main(argv) {
  if (argv.length !== 1) {
    throw new Error("usage: public-key.mjs <pem file>");
  }
  process.stdout.write(`${publicKeyHex(readFileSync(argv[0], "utf8"))}\n`);
  return 0;
}

if (isMain(import.meta)) {
  run(main);
}
