(function (config) {
  "use strict";
  const lax = new Set(config.lax);
  const loose = (policy) => lax.has(policy.trim().toLowerCase());

  function tighten(nodes) {
    for (const node of nodes) {
      if (node instanceof HTMLMetaElement && node.name.toLowerCase() === "referrer" && loose(node.content)) node.content = config.policy;
    }
  }

  const observer = new MutationObserver((records) => records.forEach((record) => tighten(record.addedNodes)));
  observer.observe(document, { childList: true, subtree: true });
  addEventListener("load", () => observer.disconnect(), { once: true });

  function click(event) {
    tighten(document.getElementsByTagName("meta"));
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement);
    if (link && loose(link.referrerPolicy)) link.referrerPolicy = config.policy;
  }

  addEventListener("click", click, true);
  addEventListener("auxclick", click, true);
})
