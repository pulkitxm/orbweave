const KEY = "__orbweaveTranslation";
const SKIP =
  "script,style,noscript,template,code,pre,kbd,samp,var,textarea,input,select,svg,math,canvas,iframe,object,video,audio,[contenteditable]:not([contenteditable=false]),[translate=no],.notranslate";
const BATCH = 12;
const flat = (text) => text.replace(/\s+/g, " ");
const blank = (item) => item.text.trim() === "";
const root = document.documentElement;

function restore(page) {
  for (const [node, { original, translated }] of page.nodes) if (node.data === translated) node.data = original;
  if (page.lang === null) root.removeAttribute("lang");
  else root.setAttribute("lang", page.lang);
  delete globalThis[KEY];
}

function gather(page) {
  const units = [];
  let unit = null;
  const add = (item) => {
    if (!unit) units.push((unit = []));
    unit.push(item);
  };
  const visit = (parent, marked) => {
    for (const child of parent.childNodes) {
      if (child instanceof Text) {
        add({ node: child, text: child.data, marked });
      } else if (child instanceof HTMLBRElement) {
        unit = null;
      } else if (child instanceof Element) {
        const { display, visibility } = getComputedStyle(child);
        if (display === "none") continue;
        const inline = display === "inline" || display === "contents" || display.startsWith("ruby");
        if (!inline) unit = null;
        if (visibility === "hidden" || child.matches(SKIP)) {
          if (inline) add({ node: null, text: child.textContent.slice(0, 40), marked: true });
        } else {
          visit(child, inline);
        }
        if (!inline) unit = null;
      }
    }
  };
  if (document.body) visit(document.body, false);
  const fresh = (items) => items.some((item) => item.node && /\p{L}/u.test(item.text)) && !items.some((item) => page.nodes.has(item.node));
  return units.filter(fresh);
}

function distance(items) {
  const parent = items.find((item) => item.node && !blank(item)).node.parentElement;
  if (!parent) return Infinity;
  const box = parent.getBoundingClientRect();
  if (box.bottom < 0) return innerHeight - box.bottom;
  return Math.max(0, box.top - innerHeight);
}

const length = (items) => items.reduce((sum, item) => sum + item.text.length, 0);

function source(items) {
  const filled = items.filter((item) => !blank(item));
  if (filled.length === 1) return flat(filled[0].text).trim();
  let mark = 0;
  const piece = (item) => {
    if (!item.marked || blank(item)) return flat(item.text);
    mark += 1;
    item.mark = mark;
    return `<b${mark}>${flat(item.text)}</b${mark}>`;
  };
  return items.map(piece).join("").trim();
}

function enlist(page, units) {
  const first = page.units.length;
  page.units.push(...units);
  return units.map((_, at) => first + at);
}

function batch(page, units) {
  return { units, texts: units.map((index) => source(page.units[index])) };
}

function next(page) {
  const sized = (index) => ({ index, away: distance(page.units[index]), size: length(page.units[index]) });
  const order = [...page.waiting].map(sized).sort((one, other) => one.away - other.away || other.size - one.size);
  const units = order.slice(0, BATCH).map(({ index }) => index);
  for (const index of units) page.waiting.delete(index);
  return batch(page, units);
}

function placed(items, text) {
  const filled = items.filter((item) => !blank(item));
  if (filled.length === 1) return [[filled[0], text.trim()]];
  const parts = text.split(/<b(\d+)>([^<>]*(?=<\/b\1(?!\d)|>)|[^<>),.;:]*)(?:<\/b\1(?!\d)>?|>)?/);
  const marks = filled.filter((item) => item.mark);
  if (parts.length !== marks.length * 3 + 1) return null;
  const changes = new Map(marks.map((item, at) => [item, parts[at * 3 + 2]]));
  for (let at = 0; at <= marks.length; at += 1) {
    const gap = parts[at * 3];
    if (/<\/?b\d/.test(gap) || (at < marks.length && Number(parts[at * 3 + 1]) !== at + 1)) return null;
    const from = at === 0 ? 0 : items.indexOf(marks[at - 1]) + 1;
    const until = at === marks.length ? items.length : items.indexOf(marks[at]);
    const plain = items.slice(from, until).filter((item) => !blank(item));
    if (plain.length > 0) {
      plain.forEach((item, index) => changes.set(item, index === 0 ? gap : ""));
    } else if (gap.trim() !== "") {
      const before = at > 0 && marks[at - 1].node ? marks[at - 1] : null;
      const after = at < marks.length && marks[at].node ? marks[at] : null;
      if (before) changes.set(before, changes.get(before) + gap.trimEnd());
      else if (after) changes.set(after, gap.trimStart() + changes.get(after));
      else return null;
    }
  }
  return [...changes].filter(([item]) => item.node);
}

function write(page, items, text) {
  const changes = placed(items, text);
  if (!changes) return false;
  const filled = items.filter((item) => !blank(item));
  for (const [item, translated] of changes) {
    if (item.node.data !== item.text) continue;
    const lead = item === filled[0] ? item.text.match(/^\s*/)[0] : "";
    const tail = item === filled[filled.length - 1] ? item.text.match(/\s*$/)[0] : "";
    const next = lead + (lead ? translated.trimStart() : translated) + tail;
    item.node.data = next;
    page.nodes.set(item.node, { original: item.text, translated: next });
  }
  return true;
}

const page = globalThis[KEY];
if (ASK.mode === "off") {
  if (page) restore(page);
  return { translated: false };
}
if (ASK.mode === "write") {
  if (!page) return { gone: true };
  root.setAttribute("lang", ASK.lang);
  return { written: write(page, page.units[ASK.index], ASK.text) };
}
if (ASK.mode === "split") {
  if (!page) return { gone: true };
  const pieces = page.units[ASK.index].filter((item) => item.node && /\p{L}/u.test(item.text));
  const units = enlist(page, pieces.map((item) => [{ node: item.node, text: item.text, marked: false }]));
  return { ...batch(page, units), visible: page.seen.has(ASK.index) ? units.length : 0 };
}
if (ASK.mode === "next") return page ? next(page) : { gone: true };
if (page && ASK.reset) restore(page);
const current =
  globalThis[KEY] ||
  (globalThis[KEY] = { units: [], waiting: new Set(), seen: new Set(), nodes: new Map(), lang: root.getAttribute("lang") });
const found = enlist(current, gather(current));
current.seen = new Set(found.filter((index) => distance(current.units[index]) === 0));
for (const index of found) current.waiting.add(index);
const first = next(current);
return {
  ...first,
  total: found.length,
  visible: current.seen.size,
  page: current.lang || "",
  sample: first.texts.join("\n").replace(/<\/?b\d+>/g, "").slice(0, 4000),
};
