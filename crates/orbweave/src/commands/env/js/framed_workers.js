(function () {
  "use strict";
  const outer = Array.from(location.ancestorOrigins || []).filter((origin) => origin !== self.origin);
  if (!outer.length) return;
  const paired = /\.(com|co|org|net|gov|edu|ac)\.[a-z]{2}$/;
  const site = (origin) => {
    const host = (origin.split("/")[2] || "").replace(/:\d+$/, "");
    return /^[\d.]+$/.test(host) ? host : host.split(".").slice(paired.test(host) ? -3 : -2).join(".");
  };
  const own = site(self.origin);
  if (own && outer.every((origin) => site(origin) === own)) return;

  const refusal = () => new DOMException("The operation is insecure.", "SecurityError");
  const replace = (owner, name, handler) => {
    const descriptor = owner && Object.getOwnPropertyDescriptor(owner, name);
    if (descriptor) Object.defineProperty(owner, name, { ...descriptor, value: new Proxy(descriptor.value, handler) });
  };
  replace(window.ServiceWorkerContainer && ServiceWorkerContainer.prototype, "register", { apply: () => Promise.reject(refusal()) });
  replace(window, "SharedWorker", {
    construct() {
      throw refusal();
    },
  });
})
