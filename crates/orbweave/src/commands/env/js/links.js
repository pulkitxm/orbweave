(function (config) {
  "use strict";
  const names = new Set(config.names);
  const tracking = (pair) => {
    const name = pair.split("=")[0].toLowerCase();
    return names.has(name) || config.prefixes.some((prefix) => name.startsWith(prefix));
  };

  function clean(event) {
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement && node.href);
    if (!link || !/^https?:$/.test(link.protocol) || !link.search) return;
    if (link.href.split("#")[0] === location.href.split("#")[0]) return;
    const pairs = link.search.slice(1).split("&");
    const kept = pairs.filter((pair) => !tracking(pair));
    if (kept.length !== pairs.length) link.search = kept.join("&");
  }

  addEventListener("click", clean, true);
  addEventListener("auxclick", clean, true);
})
