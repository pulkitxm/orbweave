(function (root) {
  'use strict';

  if (!new URLSearchParams(root.location.search).has('clock')) return;

  const TURNS = 8;
  const FRAME = 16;
  const jobs = new Map();
  let now = 0;
  let last = 0;

  function add(run, delay) {
    last += 1;
    jobs.set(last, { id: last, at: now + Math.max(0, delay || 0), run });
    return last;
  }

  function due(end) {
    let first = null;
    for (const job of jobs.values()) if (job.at <= end && (!first || job.at < first.at)) first = job;
    return first;
  }

  async function advance(ms) {
    const end = now + ms;
    for (;;) {
      for (let turn = 0; turn < TURNS; turn += 1) await null;
      const job = due(end);
      if (!job) break;
      jobs.delete(job.id);
      now = Math.max(now, job.at);
      job.run();
    }
    now = end;
  }

  root.setTimeout = (run, delay, ...args) => add(() => run(...args), delay);
  root.clearTimeout = (id) => jobs.delete(id);
  root.requestAnimationFrame = (run) => add(() => run(now), FRAME);
  root.cancelAnimationFrame = (id) => jobs.delete(id);
  root.MockClock = { advance };
})(globalThis);
