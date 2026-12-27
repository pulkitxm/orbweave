import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { ROOT } from "./fake-release.mjs";

const workflow = readFileSync(join(ROOT, ".github", "workflows", "release.yml"), "utf8").replaceAll("\r\n", "\n");
const jobs = new Map(
  workflow
    .slice(workflow.indexOf("\njobs:\n") + "\njobs:\n".length)
    .split(/^(?=  [a-z0-9-]+:$)/m)
    .map((text) => [/^  ([a-z0-9-]+):$/m.exec(text)[1], text]),
);
const needs = (name) => {
  const list = /^    needs: (?:\[(.*)\]|(\S+))$/m.exec(jobs.get(name));
  return list ? (list[1] ?? list[2]).split(", ") : [];
};

test("a job that runs again replaces the files it uploaded before", () => {
  let uploads = 0;
  for (const [name, text] of jobs) {
    for (const step of text.split(/^      - /m).filter((part) => part.includes("actions/upload-artifact@"))) {
      uploads += 1;
      assert.match(step, /^          overwrite: true$/m, name);
    }
  }
  assert.ok(uploads > 0);
});

test("no channel holds up the release or another channel", () => {
  const builds = ["meta", "test", "macos", "windows", "windows-arm64-smoke", "linux"];
  assert.deepEqual(needs("release"), builds);
  const own = { "docker-manifest": ["docker"], "ppa-upload": ["ppa"], "snap-publish": ["snap"] };
  const channels = [...jobs.keys()].filter((name) => needs(name).includes("release"));
  assert.ok(channels.length > 8, channels.join(", "));
  for (const name of channels) {
    assert.deepEqual(needs(name).filter((need) => need !== "meta" && need !== "release"), own[name] ?? [], name);
  }
});
