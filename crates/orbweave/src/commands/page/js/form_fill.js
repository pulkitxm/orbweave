(async function (rules, job) {
  "use strict";
  if (location.origin !== job.origin || (job.document !== null && __orbweave.document !== job.document)) throw new Error("the page changed");
  let elements = [];
  const refs = job.fields.map(([ref]) => "@" + ref);
  await __orbweave.run({ op: "eval", args: { args: refs } }, async (found) => {
    elements = found;
  });
  let filled = 0;
  for (const [at, [ref, kind, value]] of job.fields.entries()) {
    const el = elements[at];
    if (job.document !== null && !(rules.visible(el) && rules.free(el))) continue;
    const entry = rules.entryFor(el, kind, value);
    if (!entry) continue;
    if (job.private) el.style.setProperty("-webkit-text-security", "disc", "important");
    try {
      await __orbweave.run({ op: entry.op, args: Object.assign({ ref, timeout_ms: job.timeout }, entry.args) });
      filled += 1;
    } catch (error) {
      if (error.code === "paused_by_user") throw error;
      continue;
    }
  }
  if (!filled) throw new Error("no field could be filled");
  return filled;
})
