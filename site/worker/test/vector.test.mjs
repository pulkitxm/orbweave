import assert from "node:assert/strict";
import { test } from "node:test";
import { hexToBytes, signedMessage, verifyP256 } from "../envelope.mjs";

const PUBLIC =
  "043ab0eed7f1895dffd6d66a6d71cbbe89c2d97a4d2d0142ac52836aac308f006f3fb73fcaa012386419da1262d420b8071323a01ba15a133fd84e7e8609ad6bdf";
const MESSAGE = "6f726277656176652d7570646174652d76310a7b22736368656d61223a317d";
const SIG =
  "94fac24a0bb79b97fd7271a59e3750bb4575322560457a34a8f5e85a5336948d152e48b81ec47d07846bf3696637334fa683bfe9cb8ecfab29a88e0564c3b46c";

function flipped(bytes, bit) {
  const copy = new Uint8Array(bytes);
  copy[bit >> 3] ^= 1 << (bit & 7);
  return copy;
}

test("the known-answer vector verifies through WebCrypto", async () => {
  const message = hexToBytes(MESSAGE);
  assert.equal(new TextDecoder().decode(message), 'orbweave-update-v1\n{"schema":1}');
  assert.deepEqual(signedMessage(new TextEncoder().encode('{"schema":1}')), message);
  assert.equal(await verifyP256(PUBLIC, message, hexToBytes(SIG)), true);
});

test("every single-bit flip of the message fails", async () => {
  const message = hexToBytes(MESSAGE);
  const sig = hexToBytes(SIG);
  for (let bit = 0; bit < message.length * 8; bit++) {
    assert.equal(await verifyP256(PUBLIC, flipped(message, bit), sig), false, `message bit ${bit}`);
  }
});

test("every single-bit flip of the signature fails", async () => {
  const message = hexToBytes(MESSAGE);
  const sig = hexToBytes(SIG);
  for (let bit = 0; bit < sig.length * 8; bit++) {
    assert.equal(await verifyP256(PUBLIC, message, flipped(sig, bit)), false, `signature bit ${bit}`);
  }
});

test("malformed keys and signatures never verify", async () => {
  const message = hexToBytes(MESSAGE);
  const sig = hexToBytes(SIG);
  assert.equal(await verifyP256(`03${PUBLIC.slice(2)}`, message, sig), false);
  assert.equal(await verifyP256(PUBLIC.slice(0, 128), message, sig), false);
  assert.equal(await verifyP256(`04${"00".repeat(64)}`, message, sig), false);
  assert.equal(await verifyP256(PUBLIC, message, sig.subarray(0, 63)), false);
});
