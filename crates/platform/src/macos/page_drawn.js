const empty = () => location.href === "about:blank" && !(document.body && document.body.childNodes.length > 0);
if (empty()) {
  await new Promise((written) => {
    new MutationObserver((_, observer) => {
      if (!empty()) {
        observer.disconnect();
        written();
      }
    }).observe(document, { childList: true, subtree: true });
  });
}
const filled = () => document.readyState !== "loading" || (document.body && document.body.childNodes.length > 0);
await new Promise((drawn) => {
  let frames = 0;
  const frame = () => {
    frames += filled() ? 1 : 0;
    if (frames > 2) {
      drawn();
    } else {
      requestAnimationFrame(frame);
    }
  };
  requestAnimationFrame(frame);
});
return "drawn";
