(function (config) {
  "use strict";
  const web = /^https?:$/;
  const tracking = (pair) => {
    const name = pair.split("=")[0].toLowerCase();
    return config.names.includes(name) || config.prefixes.some((prefix) => name.startsWith(prefix));
  };

  let listed = null;
  const compiled = () => (config.rules || []).map((rule) => {
    const parts = /^\/(.+)\/([a-z]*)$/.exec(rule.name);
    const pattern = parts && new RegExp(parts[1], parts[2].replace(/[gy]/g, ""));
    const site = (host) => host.split(".").slice(-2).join(".");
    const filters = rule.filters.map((filter) => new RegExp(filter, rule.exact ? "" : "i"));
    return {
      covers: (url) =>
        filters.some((filter) => filter.test(url.href)) &&
        (rule.third === undefined || rule.third === (site(url.hostname) !== site(location.hostname))),
      names: (pair) => !rule.name || (pattern ? pattern.test(pair) : pair.split("=")[0] === rule.name),
    };
  });

  function destination(url) {
    const site = url.host.replace(/^www\./, "");
    for (const [host, path, name] of config.redirectors) {
      if (host !== site || (path && path !== url.pathname)) continue;
      const value = url.searchParams.get(name);
      if (/^https?:\/\/[^/?#]/i.test(value) && URL.canParse(value)) return new URL(value);
    }
    return null;
  }

  function direct(url) {
    for (let hop = 0; hop < 4; hop += 1) {
      const next = destination(url);
      if (!next) break;
      url = next;
    }
    return url;
  }

  function clean(event) {
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement && node.href);
    if (!link || !web.test(link.protocol) || !link.search) return;
    if (link.href.split("#")[0] === location.href.split("#")[0]) return;
    const url = direct(new URL(link.href));
    const pairs = url.search.slice(1).split("&");
    listed = listed || compiled();
    const rules = listed.filter((rule) => rule.covers(url));
    const kept = pairs.filter((pair) => !tracking(pair) && !rules.some((rule) => rule.names(pair)));
    if (kept.length !== pairs.length) url.search = kept.join("&");
    if (url.href !== link.href) link.href = url.href;
  }

  addEventListener("click", clean, true);
  addEventListener("auxclick", clean, true);
})
