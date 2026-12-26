(function (config) {
  "use strict";
  try {
    const parents = location.ancestorOrigins;
    const top = parents && parents.length ? parents[parents.length - 1] : location.origin;
    return !config.off.includes(new URL(top).hostname.replace(/^(www\.)+/, ""));
  } catch (_) {
    return true;
  }
})
