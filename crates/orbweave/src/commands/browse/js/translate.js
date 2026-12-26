const KEY = "__orbweaveTranslation";
const SKIP =
  "script,style,noscript,template,code,pre,kbd,samp,var,textarea,input,select,svg,math,canvas,iframe,object,video,audio,[contenteditable]:not([contenteditable=false]),[translate=no],.notranslate";
const BATCH = 6;
const CHECK = 300;
const SLICE_MS = 3;
const LONG = 160;
const SETTLE_MS = 250;
const PATIENT_REWRITES = 4;
const READY_MS = 1500;
const ABOVE = 1e9;
const UNSEEN = 1e12;
const BREAK = Symbol("break");
const LETTER = /\p{L}/u;
const NEEDLESS = [
  /^(?:https?:\/\/|www\.)\S+$/i,
  /^\S+@\S+\.\S+$/,
  /^@[\w.]+$/,
  /^[a-z\d-]+(?:\.[a-z\d-]+)*\.[a-z]{2,}(?:\/\S*)?$/,
  /^\d{4}-\d\d-\d\d(?:T[\d:.]+(?:Z|[+-][\d:]+)?)?$/,
  /^[\d\s.,:+\-\u2013\u00d7x%/()\u20ac$\u00a3]*\d\s?(?:[KMGTP]i?B|[kMG]?Hz|[kM]?Wh?|[ck\u00b5m]?m[\u00b2\u00b3]?|[km\u00b5]?g|[mc]?l|m?s|V|A|px|pt|\u00b0?[CF]|EUR|USD|GBP|CHF|[AaPp]\.?[Mm]\.?|UTC|GMT)$/,
  /^\p{Lu}[\p{L}.' -]*\s\d{1,4}\s?[a-z]?,\s*(?:[A-Z]{1,2}-)?\d{4,5}\s+\p{Lu}[\p{L}. -]*$/u,
  /^\d{1,5}\s[\p{L}\d.' -]+,\s*[\p{L}.' -]+,\s*[A-Z]{2}\s\d{5}(?:-\d{4})?$/u,
];
const LANGUAGES = new Set(
  "afrikaans|azərbaycanca|bahasa indonesia|bahasa melayu|bosanski|català|čeština|cymraeg|dansk|deutsch|eesti|english|español|esperanto|euskara|filipino|français|gaeilge|galego|hrvatski|íslenska|italiano|kiswahili|latviešu|lietuvių|magyar|malti|nederlands|norsk|norsk bokmål|norsk nynorsk|o‘zbek|polski|português|română|shqip|slovenčina|slovenščina|srpski|suomi|svenska|tiếng việt|türkçe|ελληνικά|беларуская|български|қазақша|македонски|русский|српски|українська|հայերեն|ქართული|עברית|اردو|العربية|فارسی|मराठी|हिन्दी|বাংলা|ਪੰਜਾਬੀ|ગુજરાતી|தமிழ்|తెలుగు|ಕನ್ನಡ|മലയാളം|ไทย|한국어|日本語|中文|简体中文|繁體中文".split("|"),
);
const flat = (text) => text.replace(/\s+/g, " ");
const blank = (item) => item.text.trim() === "";
const lettered = (item) => item.node && LETTER.test(item.text);
const root = document.documentElement;

function pause(page) {
  return new Promise((resolve) => {
    page.resume = resolve;
    page.channel.port2.postMessage(0);
  });
}

async function paced(page, items, work) {
  let started = performance.now();
  for (const item of items) {
    work(item);
    if (performance.now() - started < SLICE_MS) continue;
    await pause(page);
    if (page.over) return;
    started = performance.now();
  }
}

function turn(page, work) {
  const result = page.queue.then(() => (page.over ? null : work())).then((value) => (page.over ? { gone: true } : value));
  page.queue = result.catch(() => {});
  return result;
}

function open() {
  const page = {
    over: false,
    queue: Promise.resolve(),
    channel: new MessageChannel(),
    resume: null,
    lang: root.getAttribute("lang"),
    nodes: new WeakMap(),
    groups: new Map(),
    ids: new Map(),
    waiting: new Set(),
    expected: new Set(),
    last: 0,
    total: 0,
    done: 0,
    idle: false,
    dirty: new Map(),
    rewrites: new WeakMap(),
    alarm: 0,
    due: Infinity,
    dates: null,
    segmenter: null,
    listeners: new AbortController(),
  };
  page.channel.port1.onmessage = () => page.resume();
  page.observer = new MutationObserver((records) => note(page, records));
  const { signal } = page.listeners;
  document.addEventListener("visibilitychange", () => watch(page, true), { signal });
  addEventListener("pagehide", (event) => event.persisted && restore(page), { signal });
  globalThis[KEY] = page;
  watch(page, false);
  return page;
}

function restore(page) {
  page.over = true;
  page.observer.disconnect();
  page.listeners.abort();
  clearTimeout(page.alarm);
  const texts = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const record = page.nodes.get(texts.currentNode);
    if (record && record.shown !== record.original && record.shown === texts.currentNode.data) texts.currentNode.data = record.original;
  }
  if (page.lang === null) root.removeAttribute("lang");
  else root.setAttribute("lang", page.lang);
  delete globalThis[KEY];
}

function watch(page, again) {
  page.observer.disconnect();
  clearTimeout(page.alarm);
  page.due = Infinity;
  page.dirty.clear();
  if (document.hidden) return;
  page.observer.observe(root, { childList: true, characterData: true, subtree: true });
  if (again && document.body) later(page, document.body, performance.now(), null);
  plan(page);
}

function later(page, element, due, cause) {
  page.dirty.set(element, { due, cause });
}

function patience({ count }) {
  return SETTLE_MS * 2 ** Math.min(20, Math.max(0, count - PATIENT_REWRITES));
}

function rewritten(page, element, now) {
  const known = page.rewrites.get(element);
  const cause = known && now - known.at <= 32 * patience(known) ? known : { count: 0, tried: false };
  if (cause.tried) cause.count += 1;
  cause.tried = false;
  cause.at = now;
  page.rewrites.set(element, cause);
  return cause;
}

function note(page, records) {
  const now = performance.now();
  for (const { type, target, addedNodes, removedNodes } of records) {
    if (type === "characterData") {
      const record = page.nodes.get(target);
      const parent = target.parentElement;
      if (!parent || (record && record.shown === target.data)) continue;
      const cause = rewritten(page, parent, now);
      later(page, parent, now + patience(cause), cause);
    } else if (addedNodes.length > 0) {
      const cause = removedNodes.length > 0 ? rewritten(page, target, now) : null;
      for (const node of addedNodes) {
        const element = node instanceof Element ? node : target;
        if (cause) later(page, element, now + patience(cause), cause);
        else if (!page.dirty.has(element)) later(page, element, now + SETTLE_MS, null);
      }
    }
  }
  plan(page);
}

function plan(page) {
  let soonest = Infinity;
  for (const { due } of page.dirty.values()) soonest = Math.min(soonest, due);
  if (soonest >= page.due) return;
  clearTimeout(page.alarm);
  page.due = soonest;
  page.alarm = setTimeout(
    () => {
      page.due = Infinity;
      turn(page, () => flush(page));
    },
    Math.max(0, soonest - performance.now()),
  );
}

async function flush(page) {
  const now = performance.now();
  const ready = new Set();
  for (const [element, { due, cause }] of page.dirty) {
    if (due > now + 1) continue;
    ready.add(element);
    page.dirty.delete(element);
    if (cause) cause.tried = true;
  }
  await scan(page, ready);
  if (page.over) return;
  plan(page);
  if (page.waiting.size > 0 && page.idle) {
    page.idle = false;
    window.webkit?.messageHandlers?.agent?.postMessage(JSON.stringify({ ow: "env", k: "translate" }));
  }
}

const inline = (display) => display === "inline" || display === "contents" || display.startsWith("ruby");

function block(element) {
  let current = element;
  while (current.parentElement && inline(getComputedStyle(current).display)) current = current.parentElement;
  return current;
}

function* walk(units, roots) {
  const covered = (element) => {
    for (let above = element.parentElement; above; above = above.parentElement) if (roots.has(above)) return true;
    return false;
  };
  const blocks = new Set();
  for (const element of roots) {
    yield;
    if (!element.isConnected || covered(element)) continue;
    const start = block(element);
    if (blocks.has(start) || start.closest(SKIP) || start.getClientRects().length === 0) continue;
    blocks.add(start);
    let unit = null;
    const add = (item) => {
      if (!unit) units.push((unit = []));
      unit.push(item);
    };
    const todo = [];
    const enter = (parent, marked) => {
      for (let child = parent.lastChild; child; child = child.previousSibling) todo.push([child, marked]);
    };
    enter(start, false);
    unit = null;
    while (todo.length > 0) {
      yield;
      const [node, marked] = todo.pop();
      if (node === BREAK) {
        unit = null;
      } else if (node instanceof Text) {
        if (node.isConnected) add({ node, text: node.data, marked });
      } else if (node instanceof HTMLBRElement) {
        unit = null;
      } else if (node instanceof Element && node.isConnected) {
        const { display, visibility } = getComputedStyle(node);
        if (display === "none") continue;
        const flows = inline(display);
        if (!flows) {
          unit = null;
          todo.push([BREAK, false]);
        }
        if (visibility !== "hidden" && !node.matches(SKIP)) enter(node, flows);
        else if (flows) add({ node: null, text: node.textContent.slice(0, 40), marked: true });
      }
    }
  }
}

async function scan(page, roots) {
  const units = [];
  await paced(page, walk(units, roots), () => {});
  if (page.over) return;
  const found = units.filter((items) => items.some(lettered));
  await paced(page, found.keys(), (at) => consider(page, found[at], found[at - 1], found[at + 1]));
}

function settled(page, { node }) {
  const record = page.nodes.get(node);
  return record && !record.dropped && record.shown === node.data;
}

function consider(page, items, before, after) {
  const needless = spared(page, items, before, after);
  if (!items.some((item) => lettered(item) && !settled(page, item))) return;
  for (const item of items) {
    if (!item.node) continue;
    const known = page.nodes.get(item.node);
    if (known && known.shown === item.node.data) item.text = known.original;
    else item.text = item.node.data;
    item.record = { original: item.text, shown: item.node.data, slices: [], dropped: false };
    page.nodes.set(item.node, item.record);
  }
  const size = length(items);
  for (const unit of needless ? [items] : sentences(page, items)) {
    for (const slice of unit) {
      slice.shown = slice.text;
      if (slice.node) slice.record.slices.push(slice);
    }
    if (!needless && unit.some(lettered) && !plainly(page, unit)) enlist(page, { slices: unit, size });
  }
}

const length = (items) => items.reduce((sum, item) => sum + item.text.length, 0);
const wording = (items) => flat(items.map((item) => item.text).join("")).trim();

function dates(page) {
  if (page.dates) return page.dates;
  page.dates = new Set();
  for (const language of [page.lang || "en", "en"]) {
    for (const dateStyle of ["full", "medium"]) {
      let format;
      try {
        format = new Intl.DateTimeFormat(language, { dateStyle });
      } catch {
        continue;
      }
      for (let month = 0; month < 12; month += 1) {
        for (const word of format.format(new Date(2026, month, 1 + month)).toLowerCase().match(/\p{L}+/gu) || []) page.dates.add(word);
      }
    }
  }
  return page.dates;
}

function plainly(page, items) {
  const text = wording(items);
  if (text.length > 80) return false;
  if ([...text].length === 1) return !/\p{Script=Han}/u.test(text);
  if (NEEDLESS.some((pattern) => pattern.test(text))) return true;
  if (!/\d/.test(text)) return false;
  if (!text.includes(":") && items.some((item) => item.node?.parentElement?.closest("address"))) return true;
  const words = text.toLowerCase().match(/\p{L}+/gu);
  return !/[^\p{Script=Latin}\P{L}]/u.test(text) && words.every((word) => dates(page).has(word));
}

function languages(items) {
  if (!items || length(items) > 2000) return 0;
  const names = items.flatMap((item) => item.text.split(/[|/\u00b7\u2022,]/)).filter((name) => LETTER.test(name));
  const known = (name) => LANGUAGES.has(flat(name.replace(/\([^)]*\)/g, "")).trim().toLowerCase());
  return names.length > 0 && names.every(known) ? names.length : 0;
}

function spared(page, items, before, after) {
  const names = languages(items);
  if (names > 1 || (names === 1 && (languages(before) || languages(after)))) return true;
  if (names === 1 && items.some((item) => item.node?.parentElement?.closest("[hreflang]"))) return true;
  return plainly(page, items);
}

function sentences(page, items) {
  if (length(items) < LONG) return [items];
  if (!page.segmenter) {
    try {
      page.segmenter = new Intl.Segmenter(page.lang || undefined, { granularity: "sentence" });
    } catch {
      page.segmenter = new Intl.Segmenter(undefined, { granularity: "sentence" });
    }
  }
  const ends = [];
  let open = "";
  for (const { segment, index } of page.segmenter.segment(items.map((item) => item.text).join("").replace(/\s/g, " "))) {
    open += segment;
    if (open.trim().length < 20 || /(?:^|[\s(])[\p{L}\d]{1,3}\.\s*$/u.test(open)) continue;
    ends.push(index + segment.length);
    open = "";
  }
  if (open !== "" && ends.length > 0) ends.pop();
  if (ends.length === 0) return [items];
  const units = [[]];
  let at = 0;
  for (const item of items) {
    const until = at + item.text.length;
    let from = at;
    while (ends.length > 0 && ends[0] <= until) {
      const end = item.node ? ends[0] : until;
      if (end > from) units.at(-1).push({ ...item, text: item.text.slice(from - at, end - at) });
      from = end;
      while (ends.length > 0 && ends[0] <= end) ends.shift();
      units.push([]);
    }
    if (from < until) units.at(-1).push({ ...item, text: item.text.slice(from - at) });
    at = until;
  }
  return units.filter((unit) => unit.length > 0);
}

function enlist(page, unit) {
  const text = source(unit.slices);
  let group = page.groups.get(text);
  if (!group) {
    page.last += 1;
    group = { id: page.last, text, units: [], size: unit.size, away: UNSEEN, checked: false };
    page.groups.set(text, group);
    page.ids.set(group.id, group);
    page.waiting.add(group);
  }
  group.units.push(unit);
  page.total += 1;
}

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

const fits = (page, { node, record }) => page.nodes.get(node) === record && node.data === record.shown;

function living(page, unit) {
  return unit.slices.some((slice) => lettered(slice) && slice.node.isConnected && fits(page, slice));
}

function box(slice) {
  const { node, record } = slice;
  if (record.slices.length === 1) return node.parentElement.getBoundingClientRect();
  let start = 0;
  for (const other of record.slices) {
    if (other === slice) break;
    start += other.shown.length;
  }
  const range = document.createRange();
  range.setStart(node, start);
  range.setEnd(node, start + slice.shown.length);
  return range.getBoundingClientRect();
}

function distance(page, unit) {
  const slice = unit.slices.find((item) => item.node && !blank(item) && item.node.parentElement && fits(page, item));
  if (!slice) return UNSEEN;
  const { top, bottom, width, height } = box(slice);
  if (width === 0 && height === 0) return UNSEEN;
  if (bottom < 0) return ABOVE - bottom;
  return Math.max(0, top - innerHeight);
}

function* pending(page, groups) {
  for (const group of groups) for (const unit of group.units) yield [group, unit];
}

function forgo(page, group, unit) {
  for (const slice of unit.slices) if (slice.record) slice.record.dropped = true;
  group.lost = true;
  unit.lost = true;
  page.expected.delete(unit);
  page.total -= 1;
}

async function next(page) {
  for (const id of ASK.back) if (page.ids.has(id)) page.waiting.add(page.ids.get(id));
  const groups = [...page.waiting];
  for (const group of groups) group.away = Infinity;
  await paced(page, pending(page, groups), ([group, unit]) => {
    if (living(page, unit)) group.away = Math.min(group.away, distance(page, unit));
    else forgo(page, group, unit);
  });
  if (page.over) return null;
  const order = [];
  for (const group of groups) {
    if (group.lost) group.units = group.units.filter((unit) => !unit.lost);
    group.lost = false;
    if (group.units.length > 0) order.push(group);
    else close(page, group);
  }
  order.sort((one, other) => one.away - other.away || other.size - one.size || one.id - other.id);
  const texts = order.slice(0, BATCH);
  const check = [];
  for (let at = BATCH; at < order.length && check.length < CHECK; at += 1) if (!order[at].checked) check.push(order[at]);
  for (const group of texts) page.waiting.delete(group);
  for (const group of check) group.checked = true;
  page.idle = texts.length === 0;
  const listed = (chosen) => chosen.map(({ id, text }) => [id, text]);
  return { texts: listed(texts), check: listed(check) };
}

function close(page, group) {
  page.waiting.delete(group);
  page.groups.delete(group.text);
  page.ids.delete(group.id);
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

function split(page, unit) {
  const expected = page.expected.delete(unit);
  page.total -= 1;
  for (const slice of unit.slices.filter(lettered)) {
    slice.marked = false;
    slice.mark = undefined;
    const piece = { slices: [slice], size: unit.size };
    enlist(page, piece);
    if (expected) page.expected.add(piece);
  }
}

function show(page, unit, text) {
  const items = unit.slices;
  const changes = placed(items, text);
  if (!changes) return split(page, unit);
  const filled = items.filter((item) => !blank(item));
  for (const [item, translated] of changes) {
    if (!fits(page, item)) continue;
    const lead = item === filled[0] ? item.text.match(/^\s*/)[0] : "";
    const tail = item === filled[filled.length - 1] ? item.text.match(/\s*$/)[0] : "";
    item.shown = lead + (lead ? translated.trimStart() : translated) + tail;
    item.record.shown = item.record.slices.map((slice) => slice.shown).join("");
    item.node.data = item.record.shown;
  }
  page.expected.delete(unit);
  page.done += 1;
}

async function write(page, texts) {
  const jobs = [];
  for (const [id, text] of texts) {
    const group = page.ids.get(id);
    if (!group) continue;
    close(page, group);
    for (const unit of group.units) jobs.push([unit, text]);
  }
  if (jobs.length > 0 && root.getAttribute("lang") !== ASK.lang) root.setAttribute("lang", ASK.lang);
  await paced(page, jobs, ([unit, text]) => show(page, unit, text));
}

function report(page, more) {
  return { ...more, total: page.total, done: page.done, shown: page.expected.size === 0 };
}

async function ready() {
  if (document.readyState !== "loading") return;
  await new Promise((resolve) => {
    document.addEventListener("DOMContentLoaded", resolve, { once: true });
    setTimeout(resolve, READY_MS);
  });
}

async function look(page) {
  await ready();
  if (page.over || !document.body) return report(page);
  if (ASK.retry) for (const group of page.groups.values()) page.waiting.add(group);
  page.dirty.clear();
  await scan(page, new Set([document.body]));
  page.expected.clear();
  await paced(page, pending(page, page.groups.values()), ([, unit]) => {
    if (distance(page, unit) === 0) page.expected.add(unit);
  });
  let sample = "";
  for (const text of page.groups.keys()) {
    sample += `${text}\n`;
    if (sample.length > 4000) break;
  }
  return report(page, { page: page.lang || "", sample: sample.replace(/<\/?b\d+>/g, "").slice(0, 4000) });
}

const page = globalThis[KEY];
if (ASK.mode === "off") {
  if (page) restore(page);
  return { translated: false };
}
if (ASK.mode === "on") {
  if (page && ASK.reset) restore(page);
  const current = globalThis[KEY] || open();
  return turn(current, () => look(current));
}
if (!page) return { gone: true };
if (ASK.mode === "rest") {
  for (const group of page.groups.values()) page.waiting.add(group);
  page.idle = true;
  return report(page);
}
return turn(page, async () => {
  await write(page, ASK.texts);
  if (page.over) return null;
  const more = ASK.mode === "next" ? await next(page) : null;
  return page.over ? null : report(page, more);
});
