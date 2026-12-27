const elements = (root) =>
  Array.from(root.querySelectorAll("*")).flatMap((node) => {
    const inside = node.shadowRoot ? elements(node.shadowRoot) : [];
    return node.contentWindow ? [node, ...inside] : inside;
  });

const shares = (frame) => {
  try {
    return frame.origin === window.origin;
  } catch {
    return false;
  }
};

const mayAsk = (element) => {
  if (!element || !features.length) return true;
  const allowed = String(element.getAttribute("allow") || "").toLowerCase().split(/[;,\s]+/);
  return features.some((feature) => allowed.includes(feature));
};

const strangers = (view) =>
  Array.from({ length: view.length }, (_, index) => view[index]).some((frame) => {
    if (shares(frame)) return strangers(frame);
    return mayAsk(elements(view.document).find((element) => element.contentWindow === frame));
  });

return strangers(window);
