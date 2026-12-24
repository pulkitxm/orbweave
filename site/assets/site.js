(() => {
  const doc = document;
  const root = doc.documentElement;
  const $ = (s, r = doc) => r.querySelector(s);
  const $$ = (s, r = doc) => Array.from(r.querySelectorAll(s));
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const store = {
    get: (key) => {
      try {
        return localStorage.getItem(key);
      } catch {
        return null;
      }
    },
    set: (key, value) => {
      try {
        if (value === null) localStorage.removeItem(key);
        else localStorage.setItem(key, value);
      } catch {}
    },
  };

  const escapeHtml = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

  const svg = (paths) => `<svg class="i" viewBox="0 0 16 16" aria-hidden="true" focusable="false">${paths}</svg>`;
  const ICON_COPY = svg('<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 3.5V3A1.5 1.5 0 0 0 9 1.5H4A1.5 1.5 0 0 0 2.5 3v5A1.5 1.5 0 0 0 4 9.5h.5"/>');
  const ICON_CHECK = svg('<path d="m3.5 8.5 3 3 6-7"/>');
  const ICON_SEARCH = svg('<path d="M7 12A5 5 0 1 0 7 2a5 5 0 0 0 0 10ZM10.6 10.6 14 14"/>');
  const ICON_CLEAR = svg('<path d="m4.5 4.5 7 7m0-7-7 7"/>');

  const status = doc.createElement("div");
  status.className = "vh";
  status.setAttribute("role", "status");
  doc.body.appendChild(status);
  let statusTimer = 0;
  const announce = (text) => {
    status.textContent = text;
    clearTimeout(statusTimer);
    statusTimer = setTimeout(() => (status.textContent = ""), 2000);
  };

  const copyHint = isMac ? "Press ⌘C" : "Press Ctrl+C";
  const copy = async (button, text) => {
    try {
      await navigator.clipboard.writeText(text);
      button.dataset.state = "done";
      announce("Copied");
    } catch {
      button.dataset.state = "failed";
      announce(`${copyHint} to copy`);
    }
    clearTimeout(button.resetTimer);
    button.resetTimer = setTimeout(() => delete button.dataset.state, 2000);
  };

  $$("pre").forEach((pre) => {
    const code = $("code", pre) || pre;
    const shell = pre.matches("[data-lang=sh]");
    code.tabIndex = 0;
    code.setAttribute("aria-label", pre.dataset.title || (shell ? "Commands" : "Code"));
    const button = doc.createElement("button");
    button.type = "button";
    button.className = "copy";
    button.dataset.hint = copyHint;
    button.setAttribute("aria-label", shell ? "Copy commands" : "Copy code");
    button.title = button.getAttribute("aria-label");
    button.innerHTML = ICON_COPY.replace('class="i"', 'class="i idle"') + ICON_CHECK.replace('class="i"', 'class="i done"');
    button.addEventListener("click", () => {
      const text = code.textContent
        .split("\n")
        .filter((l) => !shell || !/^\s*#/.test(l))
        .map((l) => l.replace(/^\$ /, ""))
        .join("\n")
        .trim();
      copy(button, text);
    });
    pre.appendChild(button);
  });

  $$("[data-tabs]").forEach((group) => {
    const list = $("[role=tablist]", group);
    const tabs = $$("[role=tab]", group);
    const panels = $$("[role=tabpanel]", group);
    const key = `orbweave-tab-${list?.getAttribute("aria-label") || "code"}`;
    const select = (i, focus) => {
      tabs.forEach((tab, j) => {
        tab.setAttribute("aria-selected", String(i === j));
        tab.tabIndex = i === j ? 0 : -1;
      });
      panels.forEach((panel, j) => (panel.hidden = i !== j));
      if (focus) tabs[i].focus();
    };
    tabs.forEach((tab, i) => {
      tab.addEventListener("click", () => {
        select(i, false);
        store.set(key, tab.textContent.trim());
      });
      tab.addEventListener("keydown", (e) => {
        const last = tabs.length - 1;
        const next = { ArrowRight: i === last ? 0 : i + 1, ArrowLeft: i === 0 ? last : i - 1, Home: 0, End: last }[e.key];
        if (next === undefined) return;
        e.preventDefault();
        select(next, true);
        store.set(key, tabs[next].textContent.trim());
      });
    });
    const saved = tabs.findIndex((t) => t.textContent.trim() === store.get(key));
    select(saved < 0 ? 0 : saved, false);
  });

  const THEME_KEY = "orbweave-theme";
  const themes = ["system", "light", "dark"];
  const themeNames = { system: "System", light: "Light", dark: "Dark" };
  const currentTheme = () => root.dataset.theme || "system";
  $$("[data-theme-toggle]").forEach((button) => {
    const label = () => button.setAttribute("aria-label", `Change appearance, now ${themeNames[currentTheme()]}`);
    label();
    button.addEventListener("click", () => {
      const next = themes[(themes.indexOf(currentTheme()) + 1) % themes.length];
      root.setAttribute("data-theme-switching", "");
      if (next === "system") delete root.dataset.theme;
      else root.dataset.theme = next;
      store.set(THEME_KEY, next === "system" ? null : next);
      label();
      announce(`Appearance: ${themeNames[next]}`);
      requestAnimationFrame(() => requestAnimationFrame(() => root.removeAttribute("data-theme-switching")));
    });
  });

  const top = $("[data-top]");
  if (top) {
    let ticking = false;
    const update = () => {
      top.toggleAttribute("data-scrolled", scrollY > 0);
      ticking = false;
    };
    addEventListener(
      "scroll",
      () => {
        if (ticking) return;
        ticking = true;
        requestAnimationFrame(update);
      },
      { passive: true },
    );
    update();
  }

  const menu = $("[data-menu]");
  const drawer = $("[data-sidebar]");
  const scrim = $("[data-scrim]");
  const drawerOpen = () => root.hasAttribute("data-drawer");
  const setDrawer = (open, restore) => {
    if (!menu || !drawer) return;
    root.toggleAttribute("data-drawer", open);
    menu.setAttribute("aria-expanded", String(open));
    menu.setAttribute("aria-label", open ? "Close menu" : "Open menu");
    menu.title = open ? "Close menu" : "Open menu";
    if (open) ($("[aria-current=page]", drawer) || $("a", drawer))?.focus({ preventScroll: true });
    else if (restore) menu.focus();
  };
  if (menu) {
    if (!drawer) menu.hidden = true;
    menu.addEventListener("click", () => setDrawer(!drawerOpen(), true));
  }
  if (scrim) scrim.addEventListener("click", () => setDrawer(false, true));
  if (drawer)
    drawer.addEventListener("focusout", (e) => {
      const to = e.relatedTarget;
      if (drawerOpen() && to && !drawer.contains(to) && to !== menu) setDrawer(false, false);
    });
  matchMedia("(width >= 1024px)").addEventListener("change", (e) => e.matches && setDrawer(false, false));

  const tocLinks = $$(".toc a");
  const headings = $$(".prose h2[id], .prose h3[id]");
  if (tocLinks.length && "IntersectionObserver" in window) {
    const byId = new Map(tocLinks.map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
    const visible = new Set();
    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((e) => (e.isIntersecting ? visible.add(e.target.id) : visible.delete(e.target.id)));
        const first = headings.find((h) => visible.has(h.id));
        if (!first) return;
        tocLinks.forEach((a) => a.removeAttribute("aria-current"));
        byId.get(first.id)?.setAttribute("aria-current", "location");
      },
      { rootMargin: "-72px 0px -60% 0px" },
    );
    headings.forEach((h) => observer.observe(h));
  }

  const palette = $("[data-palette]");
  const RECENT_KEY = "orbweave-recent";
  const SUGGESTED = [
    { t: "Quickstart", u: "/docs/quickstart/", s: "Getting started" },
    { t: "Install", u: "/docs/install/", s: "Getting started" },
    { t: "Spaces", u: "/docs/spaces/", s: "Browsing" },
    { t: "Command bar", u: "/docs/command-bar/", s: "Browsing" },
    { t: "Agents", u: "/docs/agents/", s: "Agents" },
    { t: "MCP server", u: "/docs/agents/mcp/", s: "Agents" },
  ];
  let index = null;
  let loading = null;
  let options = [];
  let selected = 0;
  let lastFocus = null;
  let query = "";

  const loadIndex = () =>
    loading ||
    (loading = fetch("/search.json")
      .then((r) => r.json())
      .then((data) => (index = data))
      .catch(() => {
        loading = null;
        return [];
      }));

  const recent = () => {
    try {
      const list = JSON.parse(store.get(RECENT_KEY) || "[]");
      return Array.isArray(list) ? list.filter((r) => r && r.t && r.u) : [];
    } catch {
      return [];
    }
  };
  const remember = (item) => store.set(RECENT_KEY, JSON.stringify([item, ...recent().filter((r) => r.u !== item.u)].slice(0, 5)));

  const score = (entry, terms) => {
    let total = 0;
    let anchor = null;
    const title = entry.t.toLowerCase();
    const desc = entry.d.toLowerCase();
    const text = entry.x.toLowerCase();
    for (const term of terms) {
      let s = 0;
      if (title === term) s += 60;
      if (title.startsWith(term)) s += 30;
      if (title.includes(term)) s += 20;
      for (const [heading, id] of entry.h) {
        if (heading.toLowerCase().includes(term)) {
          s += 8;
          if (!title.includes(term)) anchor = anchor || [heading, id];
        }
      }
      if (desc.includes(term)) s += 6;
      if (text.includes(term)) s += 2;
      if (s === 0) return { total: 0 };
      total += s;
    }
    return { total, anchor };
  };

  const search = (terms) => {
    if (!index) return null;
    const groups = new Map();
    index
      .map((entry) => ({ entry, ...score(entry, terms) }))
      .filter((r) => r.total > 0)
      .sort((a, b) => b.total - a.total)
      .slice(0, 12)
      .forEach(({ entry, anchor }) => {
        const label = entry.s || "Pages";
        const item = anchor ? { t: anchor[0], u: `${entry.u}#${anchor[1]}`, s: entry.t } : { t: entry.t, u: entry.u, s: "" };
        if (!groups.has(label)) groups.set(label, []);
        groups.get(label).push(item);
      });
    return Array.from(groups, ([label, items]) => ({ label, items }));
  };

  const box = () => $(".palette-box", palette);
  const results = () => $("#palette-results", palette);
  const input = () => $("input", palette);

  const select = (i) => {
    selected = i;
    options.forEach((o, j) => o.setAttribute("aria-selected", String(i === j)));
    const active = options[i];
    if (active) {
      input().setAttribute("aria-activedescendant", active.id);
      active.scrollIntoView({ block: "nearest" });
    } else {
      input().removeAttribute("aria-activedescendant");
    }
  };

  const paint = (groups) => {
    const list = results();
    const none = $(".none", palette);
    if (!groups) return;
    const empty = !groups.length;
    list.hidden = empty;
    none.hidden = !empty;
    input().setAttribute("aria-expanded", String(!empty));
    if (empty) {
      list.innerHTML = "";
      $("p", none).textContent = `No results for “${query}”`;
      options = [];
      select(-1);
      announce("No results");
      return;
    }
    let n = 0;
    list.innerHTML = groups
      .map(
        (g, gi) =>
          `<div role="group" aria-labelledby="pg${gi}"><p class="label" id="pg${gi}">${escapeHtml(g.label)}</p>${g.items
            .map(
              (item) =>
                `<a role="option" id="po${n++}" href="${escapeHtml(item.u)}" tabindex="-1" aria-selected="false" data-title="${escapeHtml(item.t)}" data-section="${escapeHtml(item.s || g.label)}"><span class="t">${escapeHtml(item.t)}</span>${item.s ? `<span class="s">${escapeHtml(item.s)}</span>` : ""}</a>`,
            )
            .join("")}</div>`,
      )
      .join("");
    options = $$("[role=option]", list);
    select(0);
    if (query.trim()) announce(`${options.length} ${options.length === 1 ? "result" : "results"}`);
  };

  const refresh = () => {
    const field = input();
    query = field.value;
    $(".clear", palette).hidden = !query;
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) {
      const items = recent();
      paint(items.length ? [{ label: "Recent", items }] : [{ label: "Suggested", items: SUGGESTED }]);
      return;
    }
    const groups = search(terms);
    if (groups) paint(groups);
    else loadIndex().then(() => field.isConnected && field.value === query && paint(search(terms) || []));
  };

  const close = () => {
    if (!palette || palette.hidden) return;
    palette.hidden = true;
    palette.innerHTML = "";
    root.style.overflow = "";
    options = [];
    if (lastFocus && lastFocus.isConnected) lastFocus.focus();
  };

  const go = (option) => {
    remember({ t: option.dataset.title, u: option.getAttribute("href"), s: option.dataset.section });
    close();
  };

  const open = () => {
    if (!palette || !palette.hidden) return;
    if (drawerOpen()) setDrawer(false, false);
    lastFocus = doc.activeElement;
    palette.innerHTML = `<div class="palette-box" role="dialog" aria-modal="true" aria-label="Search the docs"><div class="field">${ICON_SEARCH}<input type="text" placeholder="Search docs" aria-label="Search docs" role="combobox" aria-expanded="true" aria-controls="palette-results" aria-autocomplete="list" autocomplete="off" spellcheck="false" enterkeyhint="go"><button class="icon clear" type="button" aria-label="Clear search" title="Clear search" hidden>${ICON_CLEAR}</button><kbd>Esc</kbd></div><div class="results" id="palette-results" role="listbox" aria-label="Results"></div><div class="none" hidden><p></p><button class="btn" type="button" data-clear>Clear search</button></div></div>`;
    palette.hidden = false;
    root.style.overflow = "hidden";
    const field = input();
    field.focus();
    refresh();
    loadIndex();
    field.addEventListener("input", refresh);
    field.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        if (!options.length) return;
        select((selected + (e.key === "ArrowDown" ? 1 : options.length - 1)) % options.length);
      } else if (e.key === "Home" && options.length && e.ctrlKey) {
        select(0);
      } else if (e.key === "End" && options.length && e.ctrlKey) {
        select(options.length - 1);
      } else if (e.key === "Enter") {
        const option = options[selected];
        if (!option) return;
        e.preventDefault();
        const href = option.getAttribute("href");
        go(option);
        location.href = href;
      }
    });
    $(".clear", palette).addEventListener("click", () => {
      field.value = "";
      refresh();
      field.focus();
    });
    $("[data-clear]", palette).addEventListener("click", () => {
      field.value = "";
      refresh();
      field.focus();
    });
    results().addEventListener("click", (e) => {
      const option = e.target.closest("[role=option]");
      if (option) go(option);
    });
    results().addEventListener("pointermove", (e) => {
      const i = options.indexOf(e.target.closest("[role=option]"));
      if (i >= 0 && i !== selected) select(i);
    });
    box().addEventListener("keydown", (e) => {
      if (e.key !== "Tab") return;
      const stops = $$("input, button", box()).filter((el) => el.getClientRects().length);
      const i = stops.indexOf(doc.activeElement);
      e.preventDefault();
      stops[(i + (e.shiftKey ? stops.length - 1 : 1)) % stops.length].focus();
    });
  };

  if (palette) {
    palette.addEventListener("click", (e) => {
      if (e.target === palette) close();
    });
    const idle = window.requestIdleCallback || ((fn) => setTimeout(fn, 1500));
    idle(() => loadIndex());
  }
  $$("[data-search]").forEach((b) => b.addEventListener("click", open));

  doc.addEventListener("keydown", (e) => {
    const active = doc.activeElement;
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(active?.tagName || "") || active?.isContentEditable;
    const paletteOpen = palette && !palette.hidden;
    const plain = !e.metaKey && !e.ctrlKey && !e.altKey;
    if (e.key.toLowerCase() === "k" && (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      paletteOpen ? close() : open();
    } else if (e.key === "/" && plain && !typing && !paletteOpen) {
      e.preventDefault();
      open();
    } else if (e.key === "Escape") {
      if (paletteOpen) {
        e.preventDefault();
        const field = input();
        if (field && field.value) {
          field.value = "";
          refresh();
        } else {
          close();
        }
      } else if (drawerOpen()) {
        setDrawer(false, true);
      }
    }
  });
})();
