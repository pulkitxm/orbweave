(function (root) {
  'use strict';

  const MIN_SIDEBAR = 200;
  const MAX_SIDEBAR = 400;
  const DEFAULT_SIDEBAR = 240;
  const NARROW = 720;
  const PEEK_BAR = 40;
  const PEEK_MAX_WIDTH = 960;
  const PIP_WIDTH = 360;
  const PIP_HEIGHT = 240;
  const PIP_BAR = 32;
  const PIP_MARGIN = 16;
  const PANE_GAP = 8;
  const FRAME = 8;

  function clamp(value, low, high) {
    const n = Number(value);
    if (!isFinite(n)) return low;
    return Math.min(high, Math.max(low, n));
  }

  function clampSidebarWidth(width) {
    return Math.round(clamp(width, MIN_SIDEBAR, MAX_SIDEBAR));
  }

  function sidebarMode(appearance, width, revealed) {
    const hidden = !!(appearance && appearance.sidebar_hidden) || width < NARROW;
    if (!hidden) return 'docked';
    return revealed ? 'overlay' : 'hidden';
  }

  function compute(input) {
    const appearance = input.appearance || {};
    const width = Math.max(0, Math.round(input.width || 0));
    const height = Math.max(0, Math.round(input.height || 0));
    const sidebarWidth = clampSidebarWidth(input.sidebarWidth != null ? input.sidebarWidth : appearance.sidebar_width == null ? DEFAULT_SIDEBAR : appearance.sidebar_width);
    const mode = sidebarMode(appearance, width, !!input.revealed);
    const side = appearance.sidebar_side === 'right' ? 'right' : 'left';
    const lane = Math.max(0, Math.round(input.lane || 0));
    const foot = Math.max(0, Math.round(input.foot || 0));
    const reserved = mode === 'docked' ? Math.min(sidebarWidth, width) : 0;
    const frame = input.framed ? FRAME : 0;
    const outer = mode === 'docked' ? frame : frame * 2;
    const x = side === 'left' && mode === 'docked' ? reserved : frame;
    return {
      mode,
      side,
      lane,
      foot,
      frame,
      sidebarWidth,
      content: { x, y: frame + lane, width: Math.max(0, width - reserved - outer), height: Math.max(0, height - lane - foot - frame * 2) },
    };
  }

  function peekFrame(width, height, mode, scale) {
    const bar = Math.round((mode === 'pip' ? PIP_BAR : PEEK_BAR) * (scale || 1));
    const w = Math.max(0, Math.round(width));
    const hgt = Math.max(0, Math.round(height));
    if (mode === 'pip') {
      const cardWidth = Math.min(PIP_WIDTH, Math.max(0, w - PIP_MARGIN * 2));
      const cardHeight = Math.min(PIP_HEIGHT, Math.max(0, hgt - PIP_MARGIN * 2));
      const card = { x: w - cardWidth - PIP_MARGIN, y: hgt - cardHeight - PIP_MARGIN, width: cardWidth, height: cardHeight };
      return { card, web: { x: card.x, y: card.y + bar, width: card.width, height: Math.max(0, card.height - bar) } };
    }
    const cardWidth = Math.max(0, Math.min(PEEK_MAX_WIDTH, w - 64));
    const cardHeight = Math.max(0, hgt - 96);
    const card = { x: Math.round((w - cardWidth) / 2), y: 48, width: cardWidth, height: cardHeight };
    return { card, web: { x: card.x, y: card.y + bar, width: card.width, height: Math.max(0, card.height - bar) } };
  }

  function panes(content, layout, count) {
    if (count <= 1) return [Object.assign({}, content)];
    const out = [];
    if (layout === 'rows') {
      const h = Math.max(1, (content.height - PANE_GAP * (count - 1)) / count);
      for (let i = 0; i < count; i += 1) out.push({ x: content.x, y: content.y + i * (h + PANE_GAP), width: content.width, height: h });
      return out;
    }
    if (layout === 'grid') {
      const columns = count > 2 ? 2 : count;
      const rows = Math.ceil(count / columns);
      const w = Math.max(1, (content.width - PANE_GAP * (columns - 1)) / columns);
      const h = Math.max(1, (content.height - PANE_GAP * (rows - 1)) / rows);
      for (let i = 0; i < count; i += 1) {
        const row = Math.floor(i / columns);
        const column = i % columns;
        const alone = i === count - 1 && count % columns === 1;
        out.push({ x: content.x + column * (w + PANE_GAP), y: content.y + row * (h + PANE_GAP), width: alone ? content.width : w, height: h });
      }
      return out;
    }
    const w = Math.max(1, (content.width - PANE_GAP * (count - 1)) / count);
    for (let i = 0; i < count; i += 1) out.push({ x: content.x + i * (w + PANE_GAP), y: content.y, width: w, height: content.height });
    return out;
  }

  function buttons(layout, width) {
    if (layout.mode === 'hidden') return null;
    return layout.side === 'left' ? 0 : width - layout.sidebarWidth;
  }

  function message(layout, overlay, peek, slide, radius, windowButtons) {
    return {
      type: 'layout',
      content: Object.assign({}, layout.content),
      sidebar: layout.mode !== 'hidden',
      overlay: !!overlay || layout.mode === 'overlay',
      peek: peek ? Object.assign({}, peek) : null,
      slide: slide > 0 ? Math.round(slide) : 0,
      radius: radius || 0,
      buttons: windowButtons === undefined ? 0 : windowButtons,
    };
  }

  function placePrompts(prompts, info, quick, active) {
    const inSidebar = quick ? null : active;
    const seen = [info.peek, active].concat(info.shown || []);
    const first = prompts.find((prompt) => prompt.tab && prompt.tab !== inSidebar && seen.includes(prompt.tab));
    const over = first ? first.tab : null;
    return {
      over,
      sidebar: prompts.filter((prompt) => inSidebar && prompt.tab === inSidebar),
      floating: prompts.filter((prompt) => over && prompt.tab === over),
    };
  }

  function slides(before, after) {
    if (!before || !after || before.mode === after.mode) return false;
    const docking = (mode) => mode === 'docked' || mode === 'hidden';
    return docking(before.mode) && docking(after.mode);
  }

  function sameRect(a, b) {
    if (!a || !b) return a === b;
    return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
  }

  function sameMessage(a, b) {
    if (!a || !b) return false;
    return sameRect(a.content, b.content) && sameRect(a.peek || null, b.peek || null) && a.sidebar === b.sidebar && a.overlay === b.overlay && a.radius === b.radius && a.buttons === b.buttons;
  }

  function offsets(heights) {
    const out = new Array(heights.length + 1);
    out[0] = 0;
    for (let i = 0; i < heights.length; i += 1) out[i + 1] = out[i] + heights[i];
    return out;
  }

  function rowAt(tops, y) {
    let low = 0;
    let high = tops.length - 2;
    if (high < 0) return -1;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      if (tops[middle] <= y) low = middle;
      else high = middle - 1;
    }
    return low;
  }

  function gridStep(at, count, columns, key) {
    const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns }[key];
    if (key === 'Home') return 0;
    if (key === 'End') return count - 1;
    if (step == null) return -1;
    return at + step >= 0 && at + step < count ? at + step : -1;
  }

  function menuStep(labels, at, key) {
    if (key === 'Home') return 0;
    if (key === 'End') return labels.length - 1;
    if (key === 'ArrowDown') return (at + 1) % labels.length;
    if (key === 'ArrowUp') return (Math.max(at, 0) - 1 + labels.length) % labels.length;
    if (key.length !== 1 || key === ' ') return -1;
    const order = labels.map((label, index) => (at + 1 + index) % labels.length);
    const found = order.find((index) => labels[index].toLowerCase().startsWith(key.toLowerCase()));
    return found == null ? -1 : found;
  }

  root.OrbLayout = {
    MIN_SIDEBAR,
    MAX_SIDEBAR,
    DEFAULT_SIDEBAR,
    NARROW,
    PEEK_BAR,
    PIP_BAR,
    PANE_GAP,
    FRAME,
    buttons,
    clamp,
    clampSidebarWidth,
    sidebarMode,
    compute,
    peekFrame,
    panes,
    message,
    sameMessage,
    slides,
    placePrompts,
    offsets,
    rowAt,
    gridStep,
    menuStep,
  };
})(globalThis);
