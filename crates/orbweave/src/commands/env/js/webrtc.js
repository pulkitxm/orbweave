(function (config) {
  "use strict";
  const describe = Object.getOwnPropertyDescriptor;
  const define = Object.defineProperty;
  const relayed = (given) => ({ ...given, ...config });
  const native = window.RTCPeerConnection;
  if (typeof native !== "function") return;

  const wrapped = new Proxy(native, {
    construct: (target, [given, ...rest], caller) => Reflect.construct(target, [relayed(given), ...rest], caller),
  });
  const proto = native.prototype;
  define(proto, "constructor", { ...describe(proto, "constructor"), value: wrapped });
  const configure = describe(proto, "setConfiguration");
  if (configure) {
    const value = new Proxy(configure.value, { apply: (target, self, [given]) => Reflect.apply(target, self, [relayed(given)]) });
    define(proto, "setConfiguration", { ...configure, value });
  }
  for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection"]) {
    const descriptor = describe(window, name);
    if (descriptor) define(window, name, { ...descriptor, value: wrapped });
  }
})
