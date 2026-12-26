(() => {
  "use strict";
  const LINK = 0;
  const FORM = 1;
  const FRESH_MS = 5000;
  let clicked = null;
  let submitted = null;
  let scheduled = null;
  const here = (target) => !target || /^_(self|top|parent)$/i.test(target);
  const base = () => document.querySelector("base[target]")?.target;
  const fresh = (mark) => mark !== null && performance.now() - mark.at < FRESH_MS;
  const bare = (address) => address.split(/[?#]/)[0];

  addEventListener("click", (event) => {
    const link = event.composedPath().find((node) => node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement);
    clicked = link ? { link, at: performance.now() } : null;
  }, true);
  addEventListener("submit", (event) => {
    submitted = { form: event.target, button: event.submitter, at: performance.now() };
  }, true);
  globalThis.navigation?.addEventListener("navigate", (event) => {
    const moves = event.navigationType === "push" || event.navigationType === "replace";
    scheduled = moves && !event.hashChange && event.downloadRequest === null
      ? { url: event.destination.url, entry: event.navigationType, at: performance.now() }
      : null;
  });

  const linked = (url) => fresh(clicked) && clicked.link.href === url && here(clicked.link.target || base());
  const sent = (url) => {
    if (!fresh(submitted)) return false;
    const { form, button } = submitted;
    const action = button?.hasAttribute("formaction") ? button.formAction : form.action;
    return bare(action) === bare(url) && here(button?.formTarget || form.target || base());
  };
  const refreshes = (url) => [...document.querySelectorAll("meta[http-equiv=refresh i]")].some((meta) => {
    const target = /url\s*=\s*(["']?)(.+)\1\s*$/i.exec(meta.content)?.[2];
    return target && URL.parse(target, document.baseURI)?.href === url;
  });

  globalThis.orbweaveRedirected = () => (fresh(scheduled) ? scheduled.entry : "push");
  globalThis.orbweaveMoving = (kind, url) => {
    if (kind === LINK) return linked(url) ? "push" : "";
    if (kind === FORM) return sent(url) ? "push" : "";
    if (fresh(scheduled) && scheduled.url === url) return scheduled.entry;
    return refreshes(url) ? "replace" : "";
  };
})();
