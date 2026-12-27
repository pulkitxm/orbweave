import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { platform, tmpdir } from "node:os";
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
const ownNeeds = (name) => needs(name).filter((need) => need !== "meta" && need !== "release");
const channels = [...jobs.keys()].filter((name) => name !== "channels" && needs(name).includes("release"));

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
  const own = { "docker-manifest": ["docker"], homebrew: ["homebrew-check"], "ppa-upload": ["ppa"], "snap-publish": ["snap"] };
  assert.ok(channels.length > 8, channels.join(", "));
  for (const name of channels) {
    assert.deepEqual(ownNeeds(name), own[name] ?? [], name);
  }
});

test("a job that was skipped earlier in the run does not skip a channel", () => {
  for (const name of [...channels, "channels"]) {
    const condition = /^    if: \$\{\{ (.*) \}\}$/m.exec(jobs.get(name))?.[1] ?? "";
    assert.ok(condition.startsWith("!cancelled() && needs.release.result == 'success'"), name);
    for (const need of name === "channels" ? [] : ownNeeds(name)) {
      assert.ok(condition.includes(`&& needs.${need}.result == 'success'`), `${name} runs without ${need}`);
    }
  }
});

test("the last job looks at every channel", () => {
  assert.deepEqual(needs("channels").slice(2).sort(), [...channels].sort());
  assert.match(jobs.get("channels"), /cargo xtask channels/);
});

test("a tag without change notes stops before anything is built", () => {
  assert.match(jobs.get("meta"), /render\.mjs changes "\$version"\n            publish=true/);
});

test("a channel without its secret says so", () => {
  for (const name of channels) {
    const secret = /^      ([A-Z_]+): \$\{\{ secrets\.\1 \}\}$/m.exec(jobs.get(name))?.[1];
    if (secret && secret !== "TAP_GITHUB_TOKEN") {
      assert.match(jobs.get(name), new RegExp(`::warning::${secret} is not set`), name);
    }
  }
});

function step(job, name) {
  const text = jobs.get(job).split(/^      - /m).find((part) => part.startsWith(`name: ${name}\n`));
  return text.slice(text.indexOf("run: |\n") + "run: |\n".length).replaceAll(/^ {10}/gm, "");
}

test("files of another run never get a manifest", { skip: platform() !== "linux" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "orbweave-build-"));
  const contents = join(dir, "Orbweave.app", "Contents");
  mkdirSync(contents, { recursive: true });
  mkdirSync(join(dir, "dist"));
  const plist = readFileSync(join(ROOT, "packaging", "macos", "Info.plist"), "utf8");
  writeFileSync(join(contents, "Info.plist"), plist.replace("@VERSION@", "0.1.4").replace("@BUILD@", "104"));
  execFileSync("zip", ["-qr", "dist/orbweave-0.1.4-macos-universal.app.zip", "Orbweave.app"], { cwd: dir });
  const check = (build) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", step("release", "check that the files were built by this run")], {
      cwd: dir,
      env: { PATH: process.env.PATH, VERSION: "0.1.4", TAG: "v0.1.4", BUILD: build },
      encoding: "utf8",
    });
  assert.equal(check("104").status, 0, check("104").stderr);
  const other = check("105");
  assert.equal(other.status, 1);
  assert.match(other.stdout, /::error::the files of v0\.1\.4 are build 104 and this run is build 105/);
});

test("no program is released that cannot open a page", () => {
  const programs = {
    linux: "$PWD/target/release/orbweave",
    macos: "$PWD/dist/Orbweave.app/Contents/MacOS/orbweave",
    windows: "$PWD/target/${{ matrix.triple }}/release/orbweave.exe",
    "windows-arm64-smoke": "$PWD/dist/orbweave-$VERSION-windows-arm64.exe",
  };
  for (const [name, program] of Object.entries(programs)) {
    assert.ok(needs("release").includes(name), name);
    const text = step(name, "open a page with the built program");
    assert.ok(text.includes(`opens-a-page.sh" "${program}"\n`) || text.includes(`opens-a-page.sh "${program}"\n`), name);
    assert.equal(text.includes("tr -d '\\r' < packaging/test/opens-a-page.sh"), name.startsWith("windows"), name);
    assert.ok(!jobs.get(name).includes("continue-on-error"), name);
  }
});

function intelHalf(arch) {
  const dir = mkdtempSync(join(tmpdir(), "orbweave-intel-"));
  writeFileSync(join(dir, "arch"), `#!/bin/sh\n${arch}\n`, { mode: 0o755 });
  return spawnSync("bash", ["-eo", "pipefail", "-c", step("macos", "run the Intel half of the program")], {
    cwd: dir,
    env: { PATH: `${dir}:${process.env.PATH}` },
    encoding: "utf8",
  });
}

test("the Intel half of the Mac program has to start where the runner can run it", { skip: platform() === "win32" }, () => {
  const works = intelHalf('[ "$1" = -x86_64 ] || exit 9; [ "$2" = /usr/bin/true ] || echo "ran $2 $3"');
  assert.equal(works.status, 0, works.stderr);
  assert.equal(works.stdout, "ran dist/Orbweave.app/Contents/MacOS/orbweave --version\n");
  assert.equal(intelHalf('[ "$2" = /usr/bin/true ]').status, 1);
  const without = intelHalf("exit 1");
  assert.equal(without.status, 0, without.stderr);
  assert.match(without.stdout, /^::warning::this runner cannot run Intel programs/);
});

test("only the Homebrew channel waits for Homebrew", () => {
  for (const [name, text] of jobs) {
    assert.equal(text.includes("brew-cask.test.mjs"), name === "homebrew-check", name);
  }
});
