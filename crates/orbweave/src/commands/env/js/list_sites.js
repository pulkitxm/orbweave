(function (index, lines) {
  "use strict";
  const data = JSON.parse(index);
  const outer = location.ancestorOrigins || [];

  function hostOf(address) {
    try {
      return new URL(address).hostname;
    } catch (_) {
      return "";
    }
  }

  function namesOf(host) {
    const labels = host.split(".");
    const names = labels.map((_, index) => labels.slice(index).join("."));
    const paired = labels.length > 2 && labels.at(-1).length === 2 && ["com", "co", "org", "net"].includes(labels.at(-2));
    const site = labels.slice(0, paired ? -2 : -1);
    return new Set(names.concat(site.map((_, index) => `${site.slice(index).join(".")}.*`)));
  }

  const inherited = Array.from(outer).find((origin) => origin !== "null") || "";
  const own = namesOf(location.hostname || hostOf(inherited));
  const top = namesOf(hostOf(outer.length ? outer[outer.length - 1] : location.href));

  function off(page) {
    if (page.sites) return page.sites.some((site) => own.has(site.slice(1)) || top.has(site.slice(1)));
    return page.filters.some((filter) => new RegExp(filter, "i").test(location.href));
  }

  if (data.off.some(off)) return [];
  const found = new Set(data.everywhere);
  for (const name of own) {
    if (Object.hasOwn(data.sites, name)) data.sites[name].forEach((index) => found.add(index));
  }
  if (!found.size) return [];
  const rules = lines.split("\n");
  return Array.from(found, (line) => JSON.parse(rules[line])).filter((rule) => !rule.out || !rule.out.some((name) => own.has(name)));
})
