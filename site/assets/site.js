(() => {
  const doc = document;
  const $ = (s, r = doc) => r.querySelector(s);
  const $$ = (s, r = doc) => Array.from(r.querySelectorAll(s));

  const escapeHtml = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

  const highlightShell = (code) => {
    code.innerHTML = code.textContent
      .split("\n")
      .map((line) => {
        if (/^\s*#/.test(line)) return `<span class="tok-c">${escapeHtml(line)}</span>`;
        const m = line.match(/^(\$ )(.*)$/);
        if (m) return `<span class="tok-p">${m[1]}</span>${escapeHtml(m[2])}`;
        return escapeHtml(line);
      })
      .join("\n");
  };

  const addCopy = (pre) => {
    if ($(".copy", pre)) return;
    const button = doc.createElement("button");
    button.type = "button";
    button.className = "copy";
    button.textContent = "Copy";
    button.setAttribute("aria-label", "Copy code");
    button.addEventListener("click", async () => {
      const code = $("code", pre) || pre;
      const text = code.textContent
        .split("\n")
        .filter((l) => !/^\s*#/.test(l) || !pre.matches("[data-lang=sh]"))
        .map((l) => l.replace(/^\$ /, ""))
        .join("\n")
        .trim();
      try {
        await navigator.clipboard.writeText(text);
        button.textContent = "Copied";
      } catch {
        button.textContent = "Press ⌘C";
      }
      setTimeout(() => (button.textContent = "Copy"), 1600);
    });
    pre.appendChild(button);
  };

  $$("pre").forEach((pre) => {
    const code = $("code", pre);
    if (code && pre.matches("[data-lang=sh]")) highlightShell(code);
    addCopy(pre);
  });

  $$("[data-copy]").forEach((button) => {
    button.addEventListener("click", async () => {
      const target = $(button.getAttribute("data-copy"));
      if (!target) return;
      try {
        await navigator.clipboard.writeText(target.textContent.trim());
        button.textContent = "Copied";
      } catch {
        button.textContent = "Press ⌘C";
      }
      setTimeout(() => (button.textContent = "Copy"), 1600);
    });
  });

  $$("[data-tabs]").forEach((group) => {
    const buttons = $$("[role=tab]", group);
    const panels = $$("[role=tabpanel]", group);
    const select = (i) => {
      buttons.forEach((b, j) => {
        b.setAttribute("aria-selected", String(i === j));
        b.tabIndex = i === j ? 0 : -1;
      });
      panels.forEach((p, j) => (p.hidden = i !== j));
    };
    buttons.forEach((b, i) => {
      b.addEventListener("click", () => select(i));
      b.addEventListener("keydown", (e) => {
        if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
          const n = (i + (e.key === "ArrowRight" ? 1 : buttons.length - 1)) % buttons.length;
          select(n);
          buttons[n].focus();
        }
      });
    });
    select(0);
  });

  const menu = $("[data-menu]");
  const sidebar = $("[data-sidebar]");
  if (menu) {
    if (!sidebar) menu.hidden = true;
    menu.addEventListener("click", () => {
      if (!sidebar) return;
      const open = sidebar.classList.toggle("open");
      menu.setAttribute("aria-expanded", String(open));
      menu.setAttribute("aria-label", open ? "Close navigation" : "Open navigation");
    });
  }

  const tocLinks = $$(".toc a");
  if (tocLinks.length && "IntersectionObserver" in window) {
    const byId = new Map(tocLinks.map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
    const visible = new Set();
    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((e) => (e.isIntersecting ? visible.add(e.target.id) : visible.delete(e.target.id)));
        const first = $$(".prose h2[id], .prose h3[id]").find((h) => visible.has(h.id));
        if (!first) return;
        tocLinks.forEach((a) => a.classList.remove("active"));
        const link = byId.get(first.id);
        if (link) link.classList.add("active");
      },
      { rootMargin: "-72px 0px -60% 0px" },
    );
    $$(".prose h2[id], .prose h3[id]").forEach((h) => observer.observe(h));
  }

  const palette = $("[data-palette]");
  let index = null;
  let selected = 0;
  let results = [];
  let lastFocus = null;

  const loadIndex = async () => {
    if (index) return index;
    const response = await fetch("/search.json");
    index = await response.json();
    return index;
  };

  const score = (entry, terms) => {
    let total = 0;
    const title = entry.t.toLowerCase();
    const desc = entry.d.toLowerCase();
    const text = entry.x.toLowerCase();
    let anchor = null;
    for (const term of terms) {
      let s = 0;
      if (title === term) s += 60;
      if (title.startsWith(term)) s += 30;
      if (title.includes(term)) s += 20;
      for (const [heading, id] of entry.h) {
        if (heading.toLowerCase().includes(term)) {
          s += 8;
          anchor = anchor || [heading, id];
        }
      }
      if (desc.includes(term)) s += 6;
      if (text.includes(term)) s += 2;
      if (s === 0) return { total: 0 };
      total += s;
    }
    return { total, anchor };
  };

  const render = (list, input) => {
    const ul = $("ul", palette);
    if (!input.value.trim()) {
      ul.innerHTML = `<li class="empty">Type to search the docs. Try “mcp”, “spaces” or “backup”.</li>`;
      return;
    }
    if (!list.length) {
      ul.innerHTML = `<li class="empty">No results for “${escapeHtml(input.value)}”.</li>`;
      return;
    }
    ul.innerHTML = list
      .map((r, i) => {
        const href = r.anchor ? `${r.entry.u}#${r.anchor[1]}` : r.entry.u;
        const sub = r.anchor ? `${r.entry.t} › ${r.anchor[0]}` : r.entry.d;
        const title = r.anchor ? r.anchor[0] : r.entry.t;
        return `<li role="none"><a role="option" id="r${i}" href="${href}" aria-selected="${i === selected}"><b>${escapeHtml(title)}</b><span>${escapeHtml(r.entry.s ? r.entry.s + " · " + sub : sub)}</span></a></li>`;
      })
      .join("");
    input.setAttribute("aria-activedescendant", `r${selected}`);
  };

  const search = async (input) => {
    const terms = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    const data = await loadIndex();
    results = terms.length
      ? data
          .map((entry) => ({ entry, ...score(entry, terms) }))
          .filter((r) => r.total > 0)
          .sort((a, b) => b.total - a.total)
          .slice(0, 12)
      : [];
    selected = 0;
    render(results, input);
  };

  const close = () => {
    palette.hidden = true;
    palette.innerHTML = "";
    doc.body.style.overflow = "";
    if (lastFocus) lastFocus.focus();
  };

  const open = () => {
    if (!palette || !palette.hidden) return;
    lastFocus = doc.activeElement;
    palette.innerHTML = `<div class="palette-box" role="dialog" aria-modal="true" aria-label="Search the docs"><input type="search" placeholder="Search docs" aria-label="Search docs" role="combobox" aria-expanded="true" aria-controls="palette-results" autocomplete="off" spellcheck="false"><ul id="palette-results" role="listbox"></ul></div>`;
    palette.hidden = false;
    doc.body.style.overflow = "hidden";
    const input = $("input", palette);
    input.focus();
    render([], input);
    loadIndex();
    input.addEventListener("input", () => search(input));
    input.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        if (!results.length) return;
        selected = (selected + (e.key === "ArrowDown" ? 1 : results.length - 1)) % results.length;
        render(results, input);
        const el = $(`#r${selected}`, palette);
        if (el) el.scrollIntoView({ block: "nearest" });
      } else if (e.key === "Enter") {
        const el = $(`#r${selected}`, palette);
        if (el) location.href = el.getAttribute("href");
      }
    });
  };

  if (palette) {
    palette.addEventListener("click", (e) => {
      if (e.target === palette) close();
    });
  }
  $$("[data-search]").forEach((b) => b.addEventListener("click", open));
  doc.addEventListener("keydown", (e) => {
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(doc.activeElement?.tagName || "") || doc.activeElement?.isContentEditable;
    if ((e.key === "k" && (e.metaKey || e.ctrlKey)) || (e.key === "/" && !typing)) {
      e.preventDefault();
      palette && palette.hidden ? open() : close();
    } else if (e.key === "Escape" && palette && !palette.hidden) {
      close();
    }
  });
})();
