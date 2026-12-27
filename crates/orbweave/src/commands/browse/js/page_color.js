const solid = (element) => {
  const parts = (getComputedStyle(element).backgroundColor.match(/^rgb\((\d+), (\d+), (\d+)\)$/) || []).slice(1);
  return parts.length ? parts.map(Number) : null;
};
const behind = (element) => {
  for (let at = element; at; at = at.parentElement) {
    const color = solid(at);
    if (color) return color;
  }
  return [document.documentElement, document.body].filter(Boolean).map(solid).find(Boolean) || [255, 255, 255];
};
const counts = new Map();
for (const x of [0.1, 0.5, 0.9]) {
  for (const y of [0.1, 0.5, 0.9]) {
    const color = JSON.stringify(behind(document.elementFromPoint(innerWidth * x, innerHeight * y)));
    counts.set(color, (counts.get(color) || 0) + 1);
  }
}
return [...counts].sort((a, b) => b[1] - a[1])[0][0];
