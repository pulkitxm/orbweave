(function (config) {
  "use strict";
  const LINK = String(config.link);
  const ANSWER = LINK + ":answer";

  function parse(event) {
    try {
      return JSON.parse(String(event.detail));
    } catch (error) {
      return null;
    }
  }

  function send(name, message) {
    document.dispatchEvent(new CustomEvent(name, { detail: JSON.stringify(message) }));
  }

  function bridge() {
    const hook = String(config.hook);
    if (window[hook]) return false;
    const handler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers[String(config.handler)];
    const page = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join("");
    const answer = (reply) => {
      if (reply && reply.page === page) send(ANSWER, reply);
    };
    Object.defineProperty(window, hook, { value: answer, enumerable: false, configurable: false, writable: false });
    document.addEventListener(
      LINK,
      (event) => {
        const request = parse(event);
        if (!request) return;
        try {
          handler.postMessage(JSON.stringify({ ow: "env", k: "passkey", page, id: request.id, request }));
        } catch (error) {
          answer({ page, id: request.id, pass: true });
        }
      },
      true,
    );
    return true;
  }

  function bytes(source) {
    if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    if (Object.prototype.toString.call(source) === "[object ArrayBuffer]") return new Uint8Array(source);
    throw new TypeError("a passkey option is not a buffer");
  }

  function encode(source) {
    let text = "";
    for (const byte of bytes(source)) text += String.fromCharCode(byte);
    return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
  }

  function decode(text) {
    return Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (char) => char.charCodeAt(0)).buffer;
  }

  function known(list) {
    return Array.from(list || [])
      .filter((item) => item.type === "public-key")
      .map((item) => encode(item.id));
  }

  function creation(wanted) {
    const choice = wanted.authenticatorSelection || {};
    return {
      ceremony: "register",
      rp: wanted.rp.id === undefined ? null : String(wanted.rp.id),
      challenge: encode(wanted.challenge),
      user: { id: encode(wanted.user.id), name: String(wanted.user.name) },
      algorithms: Array.from(wanted.pubKeyCredParams)
        .filter((item) => item.type === "public-key")
        .map((item) => Number(item.alg)),
      open: wanted.pubKeyCredParams.length === 0,
      credentials: known(wanted.excludeCredentials),
      verification: String(choice.userVerification || "preferred"),
      attachment: choice.authenticatorAttachment ? String(choice.authenticatorAttachment) : null,
    };
  }

  function assertion(wanted) {
    return {
      ceremony: "use",
      rp: wanted.rpId === undefined ? null : String(wanted.rpId),
      challenge: encode(wanted.challenge),
      credentials: known(wanted.allowCredentials),
      verification: String(wanted.userVerification || "preferred"),
    };
  }

  function shape(type, members) {
    const made = Object.create(type.prototype);
    for (const name of Object.keys(members)) Object.defineProperty(made, name, { value: members[name], enumerable: true, configurable: true });
    return made;
  }

  function credential(value, wanted) {
    const extensions = value.attestationObject && wanted.extensions && wanted.extensions.credProps ? { credProps: { rk: true } } : {};
    const members = { clientDataJSON: decode(value.clientDataJSON) };
    const plain = { clientDataJSON: value.clientDataJSON, authenticatorData: value.authenticatorData };
    if (value.attestationObject) {
      members.attestationObject = decode(value.attestationObject);
      members.getAuthenticatorData = () => decode(value.authenticatorData);
      members.getPublicKey = () => decode(value.publicKey);
      members.getPublicKeyAlgorithm = () => -7;
      members.getTransports = () => ["internal"];
      Object.assign(plain, { attestationObject: value.attestationObject, publicKey: value.publicKey, publicKeyAlgorithm: -7, transports: ["internal"] });
    } else {
      members.authenticatorData = decode(value.authenticatorData);
      members.signature = decode(value.signature);
      members.userHandle = decode(value.userHandle);
      Object.assign(plain, { signature: value.signature, userHandle: value.userHandle });
    }
    const response = shape(value.attestationObject ? window.AuthenticatorAttestationResponse : window.AuthenticatorAssertionResponse, members);
    return shape(window.PublicKeyCredential, {
      id: value.id,
      rawId: decode(value.id),
      type: "public-key",
      authenticatorAttachment: "platform",
      response,
      getClientExtensionResults: () => extensions,
      toJSON: () => ({ id: value.id, rawId: value.id, type: "public-key", authenticatorAttachment: "platform", response: plain, clientExtensionResults: extensions }),
    });
  }

  function define(target, name, value) {
    Object.defineProperty(target, name, { value, enumerable: false, configurable: true, writable: true });
  }

  function install() {
    if (!window.isSecureContext) return;
    const native = navigator.credentials;
    const container = native || {};
    const waiting = new Map();
    let last = 0;

    document.addEventListener(
      ANSWER,
      (event) => {
        const reply = parse(event);
        const done = reply && waiting.get(reply.id);
        if (!done) return;
        waiting.delete(reply.id);
        done(reply);
      },
      true,
    );

    function ask(request) {
      return new Promise((resolve) => {
        last += 1;
        waiting.set(last, resolve);
        send(LINK, Object.assign({ id: last }, request));
      });
    }

    function wrap(name, describe) {
      const original = native && native[name];
      const fallback = (options) => {
        if (original) return original.call(native, options);
        throw new DOMException("passkeys are not supported here", "NotSupportedError");
      };
      define(container, name, async function (options) {
        const wanted = options && options.publicKey;
        if (!wanted) return fallback(options);
        const signal = options.signal;
        if (signal && signal.aborted) throw signal.reason;
        let request;
        try {
          request = describe(wanted);
        } catch (error) {
          if (original) return fallback(options);
          throw error;
        }
        const reply = await ask(request);
        if (signal && signal.aborted) throw signal.reason;
        if (reply.value) return credential(reply.value, wanted);
        if (reply.error === "TypeError") throw new TypeError(reply.message);
        if (reply.error) throw new DOMException(reply.message, reply.error);
        return fallback(options);
      });
    }

    wrap("create", creation);
    wrap("get", assertion);
    if (!native) {
      define(container, "preventSilentAccess", async () => undefined);
      Object.defineProperty(navigator, "credentials", { value: container, enumerable: true, configurable: true });
    }
    if (!window.PublicKeyCredential) {
      define(window, "PublicKeyCredential", class PublicKeyCredential {
        static async isUserVerifyingPlatformAuthenticatorAvailable() {
          return false;
        }
        static async isConditionalMediationAvailable() {
          return false;
        }
      });
      define(window, "AuthenticatorAttestationResponse", class AuthenticatorAttestationResponse {});
      define(window, "AuthenticatorAssertionResponse", class AuthenticatorAssertionResponse {});
    }
  }

  return config.side === "agent" ? bridge() : install();
})
