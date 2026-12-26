(function (rules, exceptions) {
  "use strict";
  const covers = (rule) => rule.filters.some((filter) => new RegExp(filter, rule.exact ? "" : "i").test(location.href));
  const undone = exceptions.filter(covers);
  const applies = (rule) => rule.important || !undone.some(({ policy }) => !policy || policy === rule.policy);
  const found = rules.filter(covers).filter(applies);
  const root = document.documentElement;
  if (!found.length || !(root instanceof HTMLHtmlElement)) return;
  const head = document.createElement("head");
  for (const { policy } of found) {
    const meta = document.createElement("meta");
    meta.httpEquiv = "Content-Security-Policy";
    meta.content = policy;
    head.append(meta);
  }
  root.prepend(head);
  head.remove();
})
