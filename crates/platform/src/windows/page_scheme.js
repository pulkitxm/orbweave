if (location.href === "about:blank") return "blank";
const root = document.documentElement;
const paints = (element) => {
  const { backgroundColor, backgroundImage } = getComputedStyle(element);
  return backgroundColor !== "rgba(0, 0, 0, 0)" || backgroundImage !== "none";
};
const filled = () => document.readyState !== "loading" || (document.body && document.body.childNodes.length > 0);
await new Promise((decided) => {
  let frames = 0;
  const covered = () => [root, document.body].some((element) => element && paints(element));
  const settled = () => (covered() ? frames >= 30 : frames >= 2 || document.readyState === "complete");
  const look = () => (settled() ? decided() : requestAnimationFrame(drawn));
  const drawn = () => {
    frames += filled() ? 1 : 0;
    look();
  };
  addEventListener("load", () => settled() && decided(), { once: true });
  look();
});
const own = root ? getComputedStyle(root).colorScheme : "normal";
const meta = document.querySelector('meta[name="color-scheme" i]');
const schemes = (own === "normal" && meta ? meta.content : own).toLowerCase().split(/\s+/);
return schemes.includes("dark") && (!schemes.includes("light") || matchMedia("(prefers-color-scheme: dark)").matches);
