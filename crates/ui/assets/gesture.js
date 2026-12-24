(function (root) {
  'use strict';

  function createSwipe(options) {
    const threshold = (options && options.threshold) || 90;
    const idle = (options && options.idle) || 220;
    let total = 0;
    let vertical = 0;
    let lastAt = -Infinity;
    let locked = false;

    function feed(dx, dy, now) {
      if (now - lastAt > idle) {
        total = 0;
        vertical = 0;
        locked = false;
      }
      lastAt = now;
      if (locked) return 0;
      total += dx;
      vertical += Math.abs(dy);
      if (vertical > Math.abs(total) * 1.2 && vertical > 12) {
        locked = true;
        return 0;
      }
      if (Math.abs(total) >= threshold) {
        locked = true;
        const direction = total > 0 ? 1 : -1;
        total = 0;
        return direction;
      }
      return 0;
    }

    function progress() {
      return locked ? 0 : Math.max(-1, Math.min(1, total / threshold));
    }

    return { feed, progress };
  }

  function neighbor(ids, current, direction) {
    const index = ids.indexOf(current);
    if (index === -1 || !direction) return null;
    const next = index + direction;
    return next >= 0 && next < ids.length ? ids[next] : null;
  }

  root.OrbGesture = { createSwipe, neighbor };
})(globalThis);
