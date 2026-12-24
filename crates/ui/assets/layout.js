(function (root) {
  'use strict';

  const EDGE_STRIP = 6;
  const FRAME_RADIUS = 10;
  const MIN_SIDEBAR = 200;
  const MAX_SIDEBAR = 480;
  const MAX_INSET = 32;
  const PEEK_BAR = 40;
  const PEEK_MAX_WIDTH = 1100;

  function clamp(value, low, high) {
    const n = Number(value);
    if (!isFinite(n)) return low;
    return Math.min(high, Math.max(low, n));
  }

  function clampSidebarWidth(width) {
    return Math.round(clamp(width, MIN_SIDEBAR, MAX_SIDEBAR));
  }

  function sidebarMode(appearance, revealed) {
    if (!appearance || !appearance.sidebar_hidden) return 'docked';
    return revealed ? 'floating' : 'hidden';
  }

  function compute(input) {
    const appearance = input.appearance || {};
    const inset = Math.round(clamp(appearance.page_inset == null ? 8 : appearance.page_inset, 0, MAX_INSET));
    const sidebarWidth = clampSidebarWidth(appearance.sidebar_width == null ? 260 : appearance.sidebar_width);
    const mode = sidebarMode(appearance, input.revealed);
    const side = appearance.sidebar_side === 'right' ? 'right' : 'left';
    const lane = Math.max(0, Math.round(input.lane || 0));
    const edge = mode === 'hidden' ? Math.max(inset, EDGE_STRIP) : sidebarWidth;
    const left = side === 'left' ? edge : inset;
    const right = side === 'right' ? edge : inset;
    const width = Math.max(0, Math.round(input.width) - left - right);
    const height = Math.max(0, Math.round(input.height) - inset * 2 - lane);
    return {
      mode,
      side,
      inset,
      lane,
      sidebarWidth,
      radius: inset > 0 ? FRAME_RADIUS : 0,
      content: { x: left, y: inset + lane, width, height },
    };
  }

  function peekFrame(width, height) {
    const w = Math.max(0, Math.round(width));
    const hgt = Math.max(0, Math.round(height));
    const margin = Math.round(clamp(Math.min(w, hgt) * 0.06, 12, 64));
    const frameWidth = Math.max(0, Math.min(PEEK_MAX_WIDTH, w - margin * 2));
    const frameHeight = Math.max(0, hgt - margin * 2 - PEEK_BAR);
    return { x: Math.round((w - frameWidth) / 2), y: margin + PEEK_BAR, width: frameWidth, height: frameHeight };
  }

  function message(layout, overlay, peek) {
    return {
      type: 'layout',
      content: Object.assign({}, layout.content),
      sidebar: layout.mode !== 'hidden',
      floating: layout.mode === 'floating',
      side: layout.side,
      radius: layout.radius,
      overlay: !!overlay || !!peek,
      peek: peek ? Object.assign({}, peek) : null,
    };
  }

  function sameRect(a, b) {
    if (!a || !b) return a === b;
    return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
  }

  function sameMessage(a, b) {
    if (!a || !b) return false;
    return (
      sameRect(a.content, b.content) &&
      sameRect(a.peek || null, b.peek || null) &&
      a.sidebar === b.sidebar &&
      a.floating === b.floating &&
      a.side === b.side &&
      a.radius === b.radius &&
      a.overlay === b.overlay
    );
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

  function visibleRange(tops, scrollTop, viewport, overscan) {
    const count = tops.length - 1;
    if (count <= 0) return { start: 0, end: 0 };
    const extra = overscan == null ? 6 : overscan;
    const first = rowAt(tops, Math.max(0, scrollTop));
    const last = rowAt(tops, Math.max(0, scrollTop + Math.max(0, viewport)));
    return { start: Math.max(0, first - extra), end: Math.min(count, last + 1 + extra) };
  }

  root.OrbLayout = {
    EDGE_STRIP,
    FRAME_RADIUS,
    PEEK_BAR,
    MIN_SIDEBAR,
    MAX_SIDEBAR,
    clamp,
    clampSidebarWidth,
    sidebarMode,
    compute,
    peekFrame,
    message,
    sameMessage,
    offsets,
    rowAt,
    visibleRange,
  };
})(globalThis);
