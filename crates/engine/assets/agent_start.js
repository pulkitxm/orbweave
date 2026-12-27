(() => {
  "use strict";
  const host = globalThis;
  if (host.__orbweaveStart !== undefined) return;
  const refuseCookies = () => {
    throw new Error("scripts in the agent world cannot use cookies; use cookies_get");
  };
  if (typeof Document === "function") Object.defineProperty(Document.prototype, "cookie", { get: refuseCookies, set: refuseCookies, enumerable: true, configurable: false });
  if ("cookieStore" in host) Object.defineProperty(host, "cookieStore", { get: refuseCookies, enumerable: true, configurable: false });
  host.__orbweaveStart = location.href;
})();
