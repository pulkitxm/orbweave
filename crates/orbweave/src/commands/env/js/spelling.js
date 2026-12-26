(function () {
  "use strict";
  function stop(event) {
    const field = event.composedPath()[0];
    if (field instanceof HTMLElement && field.spellcheck) field.spellcheck = false;
  }

  addEventListener("focusin", stop, true);
})
