const inside = (root) =>
  Array.from(root.querySelectorAll('*')).flatMap((node) => {
    const own = canStop(node) ? [node] : [];
    return node.shadowRoot && node.tabIndex >= -1 ? own.concat(inside(node.shadowRoot)) : own;
  });

const canStop = (node) => {
  if (node.tabIndex < 0 || node.disabled || node.closest('[inert]') || node.shadowRoot?.delegatesFocus) return false;
  if (!node.checkVisibility({ visibilityProperty: true })) return false;
  if (node.type !== 'radio' || node.checked || !node.name) return true;
  const group = Array.from(node.getRootNode().querySelectorAll('input[type="radio"]')).filter((other) => other.name === node.name && other.form === node.form);
  return !group.some((other) => other.checked);
};

const stepInto = () => {
  const active = document.activeElement;
  if (active && active !== document.body && active !== document.documentElement) return;
  const rank = (node) => node.tabIndex || Infinity;
  const stops = inside(document)
    .map((node, at) => ({ node, at }))
    .sort((a, b) => (rank(a.node) === rank(b.node) ? a.at - b.at : rank(a.node) - rank(b.node)));
  const stop = stops[backwards ? stops.length - 1 : 0];
  if (stop) stop.node.focus({ focusVisible: true });
};

if (document.hasFocus()) stepInto();
else window.addEventListener('focus', stepInto, { once: true });
