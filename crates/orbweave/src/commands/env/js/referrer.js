(function (config) {
  "use strict";
  const lax = new Set(config.lax);
  const loose = (policy) => lax.has(policy.trim().toLowerCase());

  const metas = document.getElementsByTagName("meta");

  function tighten() {
    for (const node of metas) {
      if (node instanceof HTMLMetaElement && node.name.toLowerCase() === "referrer" && loose(node.content)) node.content = config.policy;
    }
  }

  const observer = new MutationObserver(tighten);
  observer.observe(document, { childList: true, subtree: true });
  addEventListener("load", () => observer.disconnect(), { once: true });

  function click(event) {
    tighten();
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement);
    if (link && loose(link.referrerPolicy)) link.referrerPolicy = config.policy;
  }

  addEventListener("click", click, true);
  addEventListener("auxclick", click, true);
})
