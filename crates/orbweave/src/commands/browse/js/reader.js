const HOST_ID = "__orbweave_reader";
const existing = document.getElementById(HOST_ID);
const close = () => {
  const host = document.getElementById(HOST_ID);
  if (!host) return;
  host.remove();
  const saved = document.documentElement.dataset.orbweaveReaderOverflow;
  document.documentElement.style.overflow = saved === undefined ? "" : saved;
  delete document.documentElement.dataset.orbweaveReaderOverflow;
};
if (existing && STATE !== "on") {
  close();
  return { reader: false };
}
if (STATE === "off") return { reader: false };
if (existing) return { reader: true, title: existing.dataset.title || "", words: Number(existing.dataset.words || 0) };

const SKIP = "script,style,noscript,template,nav,aside,footer,form,button,input,select,textarea,iframe,svg,canvas,video,audio,dialog,[hidden],[aria-hidden=true],[role=navigation],[role=complementary],[role=banner],[role=contentinfo]";
const textLength = (node) => (node.textContent || "").replace(/\s+/g, " ").trim().length;
const scores = new Map();
for (const paragraph of document.querySelectorAll("p, pre, blockquote, li")) {
  if (paragraph.closest(SKIP)) continue;
  const length = textLength(paragraph);
  if (length < 40) continue;
  let weight = 1;
  for (let node = paragraph.parentElement, depth = 0; node && depth < 3; node = node.parentElement, depth += 1) {
    scores.set(node, (scores.get(node) || 0) + length * weight);
    weight /= 2;
  }
}
let best = null;
let bestScore = 0;
for (const [node, score] of scores) {
  const links = [...node.querySelectorAll("a")].reduce((sum, link) => sum + textLength(link), 0);
  const adjusted = score * (1 - Math.min(0.9, links / Math.max(1, textLength(node))));
  if (adjusted > bestScore) {
    best = node;
    bestScore = adjusted;
  }
}
const semantic = document.querySelector("article, main, [role=main]");
if (semantic && best && semantic.contains(best) && textLength(semantic) < textLength(best) * 1.6) best = semantic;
if (!best || textLength(best) < 280) return { reader: false, reason: "no_article" };

const KEEP = new Set(["P", "H1", "H2", "H3", "H4", "H5", "H6", "UL", "OL", "LI", "BLOCKQUOTE", "PRE", "CODE", "EM", "STRONG", "B", "I", "A", "IMG", "FIGURE", "FIGCAPTION", "TABLE", "THEAD", "TBODY", "TR", "TH", "TD", "BR", "HR", "SUP", "SUB", "DL", "DT", "DD", "MARK", "SMALL"]);
const absolute = (value) => {
  try {
    const url = new URL(value, document.baseURI);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : "";
  } catch (error) {
    return "";
  }
};
const clean = (source, target) => {
  for (const child of source.childNodes) {
    if (child.nodeType === Node.TEXT_NODE) {
      target.appendChild(document.createTextNode(child.data));
      continue;
    }
    if (child.nodeType !== Node.ELEMENT_NODE || child.matches(SKIP)) continue;
    const tag = child.tagName;
    if (!KEEP.has(tag)) {
      clean(child, target);
      continue;
    }
    const copy = document.createElement(tag);
    if (tag === "A") {
      const href = absolute(child.getAttribute("href") || "");
      if (href) copy.setAttribute("href", href);
      copy.setAttribute("target", "_top");
    } else if (tag === "IMG") {
      const src = absolute(child.currentSrc || child.getAttribute("src") || child.getAttribute("data-src") || "");
      if (!src) continue;
      copy.setAttribute("src", src);
      copy.setAttribute("alt", child.getAttribute("alt") || "");
      copy.setAttribute("loading", "lazy");
    } else if (tag === "TD" || tag === "TH") {
      for (const name of ["colspan", "rowspan"]) {
        const value = child.getAttribute(name);
        if (value) copy.setAttribute(name, value);
      }
    }
    clean(child, copy);
    target.appendChild(copy);
  }
};

const article = document.createElement("article");
clean(best, article);
const firstHeading = article.querySelector("h1");
const title = ((firstHeading && firstHeading.textContent) || document.title || location.hostname).replace(/\s+/g, " ").trim();
if (firstHeading && firstHeading === article.firstElementChild) firstHeading.remove();
let words = 0;
const counter = document.createTreeWalker(article, NodeFilter.SHOW_TEXT);
for (let node = counter.nextNode(); node; node = counter.nextNode()) words += node.data.split(/\s+/).filter(Boolean).length;
const meta = (name) => {
  const tag = document.querySelector(`meta[name="${name}"], meta[property="${name}"]`);
  return tag ? (tag.getAttribute("content") || "").trim() : "";
};
const byline = [meta("author") || meta("article:author"), location.hostname.replace(/^www\./, ""), `${Math.max(1, Math.round(words / 230))} min read`].filter(Boolean).join(" · ");

const host = document.createElement("div");
host.id = HOST_ID;
host.dataset.title = title;
host.dataset.words = String(words);
host.style.cssText = "all: initial; position: fixed; inset: 0; z-index: 2147483647; display: block;";
const shadow = host.attachShadow({ mode: "closed" });
const style = document.createElement("style");
style.textContent = `
:host { color-scheme: light dark; }
.page { position: absolute; inset: 0; overflow-y: auto; background: #fbfaf7; color: #1d1d1f; font: 20px/1.6 ui-serif, "New York", Georgia, serif; -webkit-font-smoothing: antialiased; }
@media (prefers-color-scheme: dark) { .page { background: #161618; color: #e6e6e8; } a { color: #9db4ff; } .meta, figcaption { color: #9a9aa2; } pre, code { background: #232327; } }
.bar { position: sticky; top: 0; display: flex; justify-content: flex-end; padding: 12px 16px; }
.exit { font: 500 13px/1 system-ui, -apple-system, sans-serif; padding: 8px 12px; border-radius: 8px; border: 0; background: rgba(127, 127, 127, 0.16); color: inherit; cursor: pointer; }
.exit:hover { background: rgba(127, 127, 127, 0.26); }
.exit:focus-visible { outline: 2px solid #5b54e8; outline-offset: 2px; }
.column { max-width: 680px; margin: 0 auto; padding: 8px 24px 96px; }
h1.title { font: 700 34px/1.2 system-ui, -apple-system, sans-serif; margin: 8px 0 12px; letter-spacing: -0.01em; }
.meta { font: 14px/1.4 system-ui, -apple-system, sans-serif; color: #6b6b74; margin-bottom: 32px; }
article h1, article h2, article h3, article h4 { font-family: system-ui, -apple-system, sans-serif; line-height: 1.25; margin: 1.6em 0 0.5em; }
article p, article ul, article ol, article blockquote, article pre, article table, article figure { margin: 0 0 1em; }
article img { max-width: 100%; height: auto; border-radius: 6px; }
article figure { margin-left: 0; margin-right: 0; }
figcaption { font: 14px/1.4 system-ui, -apple-system, sans-serif; color: #6b6b74; margin-top: 6px; }
article blockquote { border-left: 3px solid rgba(127, 127, 127, 0.4); padding-left: 16px; margin-left: 0; font-style: italic; }
pre, code { font: 15px/1.5 ui-monospace, Menlo, monospace; background: #f0eee9; border-radius: 6px; }
pre { padding: 12px 16px; overflow-x: auto; }
code { padding: 1px 4px; }
pre code { padding: 0; background: none; }
article table { border-collapse: collapse; font-size: 16px; }
article th, article td { border: 1px solid rgba(127, 127, 127, 0.35); padding: 6px 10px; }
a { color: #3f51d8; }
`;
const page = document.createElement("div");
page.className = "page";
page.setAttribute("role", "dialog");
page.setAttribute("aria-label", "Reader view");
const bar = document.createElement("div");
bar.className = "bar";
const exit = document.createElement("button");
exit.className = "exit";
exit.type = "button";
exit.textContent = "Close reader view";
exit.addEventListener("click", close);
bar.appendChild(exit);
const column = document.createElement("div");
column.className = "column";
const heading = document.createElement("h1");
heading.className = "title";
heading.textContent = title;
const info = document.createElement("div");
info.className = "meta";
info.textContent = byline;
column.append(heading, info, article);
page.append(bar, column);
shadow.append(style, page);
page.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    event.preventDefault();
    close();
  }
});
document.documentElement.dataset.orbweaveReaderOverflow = document.documentElement.style.overflow;
document.documentElement.style.overflow = "hidden";
(document.body || document.documentElement).appendChild(host);
page.tabIndex = -1;
page.focus({ preventScroll: true });
return { reader: true, title, words };
