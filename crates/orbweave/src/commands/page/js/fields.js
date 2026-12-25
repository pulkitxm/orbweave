(function () {
  "use strict";
  const WORDS = {
    name: "name",
    "given-name": "name",
    "family-name": "name",
    organization: "company",
    email: "email",
    tel: "phone",
    "street-address": "street address",
    "address-line1": "street address",
    "address-line2": "street address",
    "address-line3": "street address",
    "address-level2": "city",
    "address-level1": "state",
    "postal-code": "postal code",
    country: "country",
    "cc-name": "name on card",
    "cc-number": "card number",
    "cc-exp": "expiry date",
    "cc-exp-month": "expiry date",
    "cc-exp-year": "expiry date",
  };
  const TEXT_TYPES = ["text", "email", "tel", "number", "month"];
  const CHOICES = ["country", "address-level1", "address-level2", "cc-exp", "cc-exp-month", "cc-exp-year"];
  const SMALLEST = 6;
  const SHORTEST_CARD = 12;
  const ENOUGH = 3;

  const EXP = "exp(?:ir(?:y|es|ation))?(?: ?date)?";
  const SECURITY = /\b(cvc|cvv|cvn|csc)\d?\b|\bcard (verification|security)\b/;
  const OTHER = /\b(search|query|coupon|promo\w*|gift|voucher|discount|loyalty|member\w*|reward\w*|insurance|captcha|password|user ?name|nick ?name|maiden|birth\w*|mother\w*|father\w*|ip|mac|web|website|url|wallet|extension|(country|area|dial\w*) code)\b/;
  const CARD_HINTS = [
    ["cc-exp-month", new RegExp("\\b(?:card |cc )?" + EXP + " ?(?:month|mm)\\b(?! ?(?:yy|year))")],
    ["cc-exp-year", new RegExp("\\b(?:card |cc )?" + EXP + " ?(?:year|yy|yyyy)\\b")],
    ["cc-exp", new RegExp("\\b(?:card |cc )?" + EXP + "\\b|\\bvalid (?:thru|through|until)\\b")],
    ["cc-number", /\b(credit|debit)? ?(card|cc) ?(number|num|no)\b/],
    ["cc-name", /\bcard ?holder\b|\bname (as (it )?(appears|shown|written) )?on (the |your )?card\b|\b(card|cc) ?(name|owner)\b/],
  ];
  const ADDRESS_HINTS = [
    ["email", /\be ?mail\b/],
    ["tel", /\b(tel|telephone|phone|mobile|cell)( ?(number|no))?\b/],
    ["postal-code", /\b(zip|postal|post) ?code\b|\bzip\b|\bpin ?code\b/],
    ["country", /\bcountry\b/],
    ["organization", /^(company|organi[sz]ation|business)( ?name)?( optional)?$/],
    ["given-name", /\b(first|given) ?name\b|\bfname\b/],
    ["family-name", /\b(last|family) ?name\b|\bsurname\b|\blname\b/],
    ["name", /^name$|\b(full|your|contact|recipient|customer|shipping|billing|delivery) ?name\b/],
    ["address-line3", /\baddress ?(line ?)?3\b/],
    ["address-line2", /\baddress ?(line ?)?2\b/],
    ["address-line1", /\baddress ?(line ?)?1\b|\bstreet\b/],
    ["address-line2", /\b(apt|apartment|suite)\b/],
    ["address-level2", /\b(city|town|suburb|locality)\b/],
    ["address-level1", /\b(state|province|county|prefecture)\b/],
    ["address-line1", /\baddress\b/],
  ];

  function typeOf(el) {
    return el.localName === "input" ? (el.getAttribute("type") || "text").toLowerCase() : el.localName;
  }

  function tokensOf(el) {
    return (el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/).filter(Boolean);
  }

  function captionOf(node) {
    if (["select", "textarea", "script", "style"].includes(node.localName)) return "";
    return node.nodeType === 3 ? node.textContent : Array.from(node.childNodes).map(captionOf).join(" ");
  }

  function captionsOf(el) {
    return Array.from(el.labels || []).map(captionOf);
  }

  function hintsOf(el) {
    return [...captionsOf(el), el.getAttribute("aria-label"), el.getAttribute("name"), el.id, el.getAttribute("placeholder")]
      .map((part) =>
        String(part || "")
          .replace(/([a-z])([A-Z0-9])/g, "$1 $2")
          .replace(/[^A-Za-z0-9]+/g, " ")
          .trim()
          .toLowerCase(),
      )
      .filter(Boolean);
  }

  function security(el) {
    return tokensOf(el).includes("cc-csc") || hintsOf(el).some((part) => SECURITY.test(part));
  }

  function hinted(el) {
    const parts = hintsOf(el);
    if (parts.some((part) => OTHER.test(part) || SECURITY.test(part))) return "";
    for (const rules of [CARD_HINTS, ADDRESS_HINTS]) {
      for (const part of parts) {
        const rule = rules.find(([, pattern]) => pattern.test(part));
        if (rule) return rule[0];
      }
    }
    return "";
  }

  function fits(el, kind) {
    const type = typeOf(el);
    if (type === "select") return !el.multiple && CHOICES.includes(kind);
    if (type === "textarea") return kind === "street-address" || kind === "address-line1";
    if (kind === "cc-number" && el.maxLength > 0 && el.maxLength < SHORTEST_CARD) return false;
    return type === "month" ? kind === "cc-exp" : TEXT_TYPES.includes(type);
  }

  function classify(el) {
    const tokens = tokensOf(el);
    if (tokens[tokens.length - 1] === "webauthn") tokens.pop();
    const token = tokens.pop() || "";
    const declared = token !== "" && token !== "on" && token !== "off";
    const kind = declared ? (token === "country-name" ? "country" : token) : hinted(el);
    if (!Object.prototype.hasOwnProperty.call(WORDS, kind) || tokens.includes("fax") || tokens.includes("pager") || !fits(el, kind)) return null;
    const group = tokens.filter((part) => part === "shipping" || part === "billing" || part.startsWith("section-")).join(" ");
    return { el, kind, declared, group };
  }

  function clearStyle(style) {
    const none = (value) => !value || value === "none";
    return (
      Number(style.opacity) === 1 &&
      style.visibility === "visible" &&
      none(style.filter) &&
      none(style.clipPath) &&
      none(style.maskImage || style.webkitMaskImage) &&
      (!style.mixBlendMode || style.mixBlendMode === "normal")
    );
  }

  function boxOf(rect) {
    return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
  }

  function overlap(box, other, across, down) {
    return {
      left: across ? Math.max(box.left, other.left) : box.left,
      right: across ? Math.min(box.right, other.right) : box.right,
      top: down ? Math.max(box.top, other.top) : box.top,
      bottom: down ? Math.min(box.bottom, other.bottom) : box.bottom,
    };
  }

  function visible(el) {
    if (!el.isConnected || !el.getClientRects().length) return false;
    const page = document.documentElement;
    const large = (box) => box.right - box.left >= SMALLEST && box.bottom - box.top >= SMALLEST;
    const cuts = (value) => value === "hidden" || value === "clip";
    const scrolls = (value) => value === "auto" || value === "scroll";
    let box = boxOf(el.getBoundingClientRect());
    let locked = { across: false, down: false };
    for (let node = el; node; node = node.assignedSlot || node.parentNode || node.host) {
      if (node.nodeType !== 1) continue;
      const style = getComputedStyle(node);
      if (!clearStyle(style) || (style.clip && style.clip !== "auto")) return false;
      if (node === page || node === document.body) {
        locked = { across: locked.across || cuts(style.overflowX), down: locked.down || cuts(style.overflowY) };
      } else if (node !== el) {
        const edge = boxOf(node.getBoundingClientRect());
        box = overlap(box, edge, cuts(style.overflowX), cuts(style.overflowY));
        if (!large(box)) return false;
        if (scrolls(style.overflowX)) box = { ...box, left: edge.left, right: edge.right };
        if (scrolls(style.overflowY)) box = { ...box, top: edge.top, bottom: edge.bottom };
      }
      if (!large(box)) return false;
    }
    box = overlap(box, { left: -scrollX, top: -scrollY, right: page.scrollWidth - scrollX, bottom: page.scrollHeight - scrollY }, true, true);
    return large(overlap(box, { left: 0, top: 0, right: innerWidth, bottom: innerHeight }, locked.across, locked.down));
  }

  function free(el) {
    if (el.disabled || el.readOnly) return false;
    if (el.localName !== "select") return el.value === "" && !(el.validity && el.validity.badInput);
    const start = Array.from(el.options).findIndex((option) => option.defaultSelected);
    return start < 0 ? el.selectedIndex <= 0 : el.selectedIndex === start;
  }

  function sectionOf(items, field) {
    let section = [];
    let last = "";
    for (const item of items) {
      if (item.kind !== last && section.some((other) => other.kind === item.kind)) {
        if (section.some((other) => other.el === field)) break;
        section = [];
      }
      section.push(item);
      last = item.kind;
    }
    return section;
  }

  function formOf(field) {
    const mine = classify(field);
    if (!mine) return null;
    const card = mine.kind.startsWith("cc-");
    const items = Array.from(field.getRootNode().querySelectorAll("input, select, textarea"))
      .filter((el) => el.form === field.form && !el.disabled && !el.readOnly)
      .map(classify)
      .filter((item) => item && item.kind.startsWith("cc-") === card && (card || item.group === mine.group) && visible(item.el));
    let section = sectionOf(items, field);
    if (!section.some((item) => item.el === field)) return null;
    const kinds = new Set(section.map((item) => item.kind));
    if (card) {
      const number = section.find((item) => item.kind === "cc-number");
      if (!number || (!number.declared && kinds.size < 2)) return null;
    } else if (kinds.size < ENOUGH) {
      if (!mine.declared) return null;
      section = section.filter((item) => item.declared);
    }
    const whole = !kinds.has("address-line2") && !kinds.has("address-line3");
    return {
      form: card ? "card" : "address",
      items: section.map(({ el, kind, declared }) => ({ el, kind: whole && !declared && kind === "address-line1" ? "street-address" : kind })),
    };
  }

  function plain(value) {
    return String(value)
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]+/gu, " ")
      .trim();
  }

  function regionNames() {
    const languages = Array.from(new Set(["en", document.documentElement.lang, navigator.language])).filter(Boolean);
    return languages.flatMap((language) => {
      try {
        const names = new Intl.DisplayNames([language], { type: "region", fallback: "none" });
        return [(code) => names.of(code) || ""];
      } catch (error) {
        return [];
      }
    });
  }

  function countryOf(value) {
    const names = regionNames();
    const given = value.trim();
    let code = /^[a-z]{2}$/i.test(given) ? given.toUpperCase() : "";
    const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    for (let at = 0; !code && at < 676; at++) {
      const next = letters[Math.floor(at / 26)] + letters[at % 26];
      if (names.some((name) => plain(name(next)) === plain(given))) code = next;
    }
    const known = code ? names.map((name) => name(code)).filter(Boolean) : [];
    return { code, names: known.length ? known : [given] };
  }

  function textOf(option) {
    return option.label || option.textContent || "";
  }

  function monthOf(text) {
    const number = /^\d{1,2}(?!\d)/.exec(text.trim());
    if (number) return Number(number[0]);
    for (let month = 1; month <= 12; month++) {
      const name = plain(new Date(2000, month - 1, 1).toLocaleString("en", { month: "long" }));
      const word = plain(text).split(" ")[0];
      if (word.length >= 3 && name.startsWith(word)) return month;
    }
    return 0;
  }

  function optionTests(kind, value) {
    const text = (match) => (option) => match(textOf(option));
    const raw = (match) => (option) => match(option.value);
    if (kind === "country") {
      const { code, names } = countryOf(value);
      const named = (item) => names.some((name) => plain(name) === plain(item));
      return [raw((item) => code !== "" && item.toUpperCase() === code), text(named), raw(named)];
    }
    if (kind === "cc-exp-month") {
      const same = (item) => monthOf(item) === Number(value);
      return [text(same), raw(same)];
    }
    if (kind === "cc-exp-year") {
      const same = (item) => [value, value.slice(2)].includes(item.trim());
      return [text(same), raw(same)];
    }
    if (kind === "cc-exp") {
      const [year, month] = value.split("-");
      const same = (item) => [month + year, month + year.slice(2), year + month].includes(item.replace(/\D/g, ""));
      return [text(same), raw(same)];
    }
    const same = (item) => plain(item) === plain(value);
    return [raw(same), text(same), raw((item) => /^[A-Z]{2}[-_]/.test(item) && same(item.slice(3)))];
  }

  function optionFor(el, kind, value) {
    const options = Array.from(el.options);
    for (const test of optionTests(kind, value)) {
      const index = options.findIndex((option) => !option.disabled && (option.value || textOf(option)) && test(option));
      if (index >= 0) return index;
    }
    return -1;
  }

  function textFor(el, kind, value) {
    const limit = el.maxLength > 0 ? el.maxLength : Infinity;
    const hint = [el.getAttribute("placeholder"), el.getAttribute("aria-label"), ...captionsOf(el)].join(" ");
    const short = /(^|[^y])yy([^y]|$)/i.test(hint);
    let choices = [value];
    if (kind === "cc-exp" && typeOf(el) !== "month") {
      const [year, month] = value.split("-");
      const mark = (/mm( ?[-/.] ?)y/i.exec(hint) || ["", "/"])[1];
      const long = month + mark + year;
      const brief = month + mark + year.slice(2);
      choices = [...(/yyyy/i.test(hint) ? [long] : []), brief, month + "/" + year.slice(2), month + year.slice(2)];
    } else if (kind === "cc-exp-year") {
      choices = short ? [value.slice(2)] : [value, value.slice(2)];
    } else if (kind === "country") {
      const { code, names } = countryOf(value);
      choices = [names[0], ...(code ? [code] : [])];
    } else if (kind === "street-address" && el.localName === "input") {
      choices = [value.replace(/\s*\n\s*/g, ", ")];
    } else if (kind === "postal-code" || kind === "tel") {
      choices = [value, value.replace(/[\s-]/g, "")];
    }
    const found = choices.find((choice) => choice.length <= limit);
    return found === undefined ? null : found;
  }

  function entryFor(el, kind, value) {
    if (el.localName === "select") {
      const index = optionFor(el, kind, value);
      return index < 0 ? null : { op: "select", args: { indices: [index] } };
    }
    const text = textFor(el, kind, value);
    return text ? { op: "fill", args: { value: text } } : null;
  }

  function wordsFor(kinds) {
    return Array.from(new Set(Object.keys(WORDS).filter((kind) => kinds.includes(kind)).map((kind) => WORDS[kind])));
  }

  return { classify, formOf, visible, free, clearStyle, security, entryFor, wordsFor };
})
