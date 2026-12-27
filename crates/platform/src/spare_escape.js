(() => {
  "use strict";
  const closes = () => document.fullscreenElement || document.querySelector("dialog:modal, :popover-open");

  addEventListener("keydown", (event) => {
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
    if (!event.isTrusted || event.key !== "Escape" || !plain || event.isComposing || closes()) return;
    setTimeout(() => {
      if (!event.defaultPrevented) globalThis[BINDING](MESSAGE);
    });
  }, true);
})();
