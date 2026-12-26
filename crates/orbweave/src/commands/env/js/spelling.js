(function () {
  "use strict";
  function stop(element) {
    if (element instanceof HTMLElement && element.spellcheck) element.spellcheck = false;
  }

  function start() {
    stop(document.documentElement);
    return document.documentElement !== null;
  }

  if (!start()) {
    const observer = new MutationObserver(() => start() && observer.disconnect());
    observer.observe(document, { childList: true });
  }
  addEventListener("focusin", (event) => stop(event.composedPath()[0]), true);
})
