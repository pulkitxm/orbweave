(function (rules) {
  "use strict";
  if (!rules.length) return;
  const site = (host) => host.split(".").slice(-2).join(".");
  const known = rules.map((rule) => ({ ...rule, filters: rule.filters.map((filter) => new RegExp(filter, rule.exact ? "" : "i")) }));

  function covered(node) {
    const address = node.src || node.href;
    if (!address || !URL.canParse(address)) return false;
    const third = site(new URL(address).hostname) !== site(location.hostname);
    return known.some(
      (rule) =>
        rule.tags.includes(node.tagName) &&
        (rule.third === undefined || rule.third === third) &&
        rule.filters.some((filter) => filter.test(address)),
    );
  }

  addEventListener(
    "error",
    (event) => {
      const node = event.target;
      if (!(node instanceof Element) || !covered(node)) return;
      event.stopImmediatePropagation();
      node.dispatchEvent(new Event("load"));
    },
    true,
  );
})
