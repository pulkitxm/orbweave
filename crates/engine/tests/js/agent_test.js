const suite = [];
const CHANNEL = "ow-test-channel";

function test(name, body) {
  suite.push({ name, body });
}

function fail(message) {
  throw new Error(message);
}

function equal(actual, expected, label) {
  const left = JSON.stringify(actual);
  const right = JSON.stringify(expected);
  if (left !== right) fail((label ? label + ": " : "") + "expected " + right + " but got " + left);
}

function truthy(value, label) {
  if (!value) fail(label || "expected a truthy value");
}

function includes(haystack, needle, label) {
  if (String(haystack).indexOf(needle) === -1) fail((label ? label + ": " : "") + "expected to find " + JSON.stringify(needle) + " in\n" + haystack);
}

function excludes(haystack, needle, label) {
  if (String(haystack).indexOf(needle) !== -1) fail((label ? label + ": " : "") + "did not expect " + JSON.stringify(needle) + " in\n" + haystack);
}

async function rejects(promise, code) {
  try {
    await promise;
  } catch (error) {
    if (error && error.code === code) return error;
    fail("expected error code " + code + " but got " + JSON.stringify(error));
  }
  fail("expected error code " + code + " but the call succeeded");
}

function load(html, url) {
  const doc = FakeDom.parse(html, url || "https://fixture.test/page");
  attachFrames(doc);
  return FakeDom.install(doc);
}

function attachFrames(doc) {
  for (const frame of doc.querySelectorAll("iframe")) {
    const srcdoc = frame.getAttribute("srcdoc");
    if (srcdoc == null) continue;
    const inner = FakeDom.parse(srcdoc, doc.URL);
    inner.defaultView.frameElement = frame;
    frame.frameDocument = inner;
  }
}

function fixture(name) {
  const html = __fixtures[name];
  if (html == null) fail("missing fixture " + name);
  return load(html, "https://fixture.test/" + name);
}

const shimInstaller = (0, eval)(__shimSource);
const agentInstaller = (0, eval)(__agentSource);

function prepareWindowApis(doc) {
  const view = doc.defaultView;
  view.console = { log() {}, info() {}, warn() {}, error() {}, debug() {}, trace() {}, assert() {} };
  view.fetch = (url) => Promise.resolve({ status: url.indexOf("missing") !== -1 ? 404 : 200, headers: { get: (name) => (name === "content-length" ? "12" : null) } });
  view.alert = () => undefined;
  view.confirm = () => false;
  view.prompt = () => null;
  globalThis.window = view;
}

const bootDoc = load("<html><head><title>boot</title></head><body><p>boot</p></body></html>");
prepareWindowApis(bootDoc);
shimInstaller({ channel: CHANNEL });
const agent = agentInstaller({ channel: CHANNEL });
const internals = agent.internals;
const run = (op, args) => agent.run({ op, args: args || {} });

function textOf(result) {
  if (result && typeof result.text === "string") return result.text;
  if (result && typeof result.markdown === "string") return result.markdown;
  return JSON.stringify(result);
}

test("install defines a single global entry point", async () => {
  truthy(globalThis.__orbweave && typeof globalThis.__orbweave.run === "function", "global run");
  equal(Object.keys(globalThis).indexOf("__orbweave"), -1, "not enumerable");
  equal(agentInstaller({ channel: CHANNEL }).run, globalThis.__orbweave.run, "second install reuses the first");
});

test("unknown ops and bad args fail with codes", async () => {
  await rejects(agent.run({ op: "explode", args: {} }), "unknown_op");
  await rejects(agent.run(null), "invalid_args");
  await rejects(agent.run({ op: "snapshot", args: [] }), "invalid_args");
  await rejects(run("snapshot", { interactive: "yes" }), "invalid_args");
  await rejects(run("click", {}), "invalid_args");
  await rejects(run("click", { ref: "e999999" }), "not_found");
  await rejects(run("click", { ref: "bogus" }), "invalid_args");
});

test("accessible names follow labels, aria and content", async () => {
  load(`<html><body>
    <label for="a">First name</label><input id="a">
    <label>Wrapped <input id="b"></label>
    <span id="l1">Billing</span><span id="l2">address</span><input id="c" aria-labelledby="l1 l2">
    <input id="d" aria-label="  Search site  ">
    <button id="e">Save <span aria-hidden="true">*</span><span style="display:none">hidden</span> draft</button>
    <a id="f" href="/x"><img src="a.png" alt="Logo"></a>
    <input id="g" type="submit">
    <input id="h" type="text" placeholder="Type here">
    <input id="i" title="Phone number">
    <fieldset id="j"><legend>Shipping</legend><input></fieldset>
    <label for="k">Quantity <input id="k2" value="3"></label><input id="k">
    <button id="m" aria-labelledby="m">Self</button>
    <table id="t"><caption>Totals</caption><tr><td>1</td></tr></table>
    <div id="n" role="button">Open <b>menu</b></div>
  </body></html>`);
  const name = (id) => {
    const el = document.getElementById(id);
    return internals.names.accessibleName(el, internals.roles.roleOf(el));
  };
  equal(name("a"), "First name");
  equal(name("b"), "Wrapped");
  equal(name("c"), "Billing address");
  equal(name("d"), "Search site");
  equal(name("e"), "Save draft");
  equal(name("f"), "Logo");
  equal(name("g"), "Submit");
  equal(name("h"), "Type here");
  equal(name("i"), "Phone number");
  equal(name("j"), "Shipping");
  equal(name("k"), "Quantity 3");
  equal(name("m"), "Self");
  equal(name("t"), "Totals");
  equal(name("n"), "Open menu");
});

test("roles follow HTML-AAM mappings", async () => {
  load(`<html><body>
    <header id="h1"></header><article><header id="h2"></header></article>
    <input id="i1" type="checkbox"><input id="i2" type="range"><input id="i3" type="search"><input id="i4" type="number">
    <input id="i5" list="dl"><input id="i6" type="hidden"><select id="s1"></select><select id="s2" multiple></select>
    <img id="m1" alt=""><img id="m2" alt="x"><a id="a1">x</a><a id="a2" href="#">x</a>
    <section id="r1"></section><section id="r2" aria-label="Region"></section>
    <div id="p1" role="presentation"></div><button id="p2" role="none">x</button>
    <div id="ce" contenteditable="true"><p id="ce2">x</p></div>
    <table><tr><th id="th">H</th></tr><tbody><tr><th id="rh">R</th><td id="td">1</td></tr></tbody></table>
  </body></html>`);
  const role = (id) => internals.roles.roleOf(document.getElementById(id));
  equal(role("h1"), "banner");
  equal(role("h2"), null);
  equal([role("i1"), role("i2"), role("i3"), role("i4"), role("i5"), role("i6")], ["checkbox", "slider", "searchbox", "spinbutton", "combobox", null]);
  equal([role("s1"), role("s2")], ["combobox", "listbox"]);
  equal([role("m1"), role("m2"), role("a1"), role("a2")], ["presentation", "img", null, "link"]);
  equal([role("r1"), role("r2")], [null, "region"]);
  equal([role("p1"), role("p2")], ["presentation", "button"]);
  equal([role("ce"), role("ce2")], ["textbox", "paragraph"]);
  equal([role("th"), role("rh"), role("td")], ["columnheader", "rowheader", "cell"]);
});

test("interactive snapshot of the login fixture", async () => {
  fixture("login.html");
  document.getElementById("email").focus();
  const result = await run("snapshot", { interactive: true });
  const lines = result.text.split("\n");
  truthy(/^page s\d+ "Sign in - Example" fixture\.test\/login\.html 1280x720 y=0\/0$/.test(lines[0]), "header " + lines[0]);
  const body = lines.slice(1);
  const refsOf = body.map((line) => (/@(e\d+)/.exec(line) || [])[1]).filter(Boolean);
  const strip = body.map((line) => line.replace(/@e\d+/, "[ref]"));
  equal(strip, [
    "banner",
    " link \"Example\" [ref] /",
    " navigation \"Main\"",
    "  link \"Docs\" [ref] /docs",
    "  link \"Pricing\" [ref] /pricing",
    "main",
    " h1 \"Sign in\"",
    " form \"Sign in\"",
    "  textbox \"Email\" [ref] required focused",
    "  textbox \"Password\" [ref] required secret",
    "  checkbox \"Remember me\" [ref]",
    "  button \"Sign in\" [ref]",
    " link \"Forgot password?\" [ref] /forgot",
  ]);
  equal(result.refs, 8, "ref count");
  equal(result.diff, false);
  const again = await run("snapshot", { interactive: true });
  const refsAgain = again.text.split("\n").slice(1).map((line) => (/@(e\d+)/.exec(line) || [])[1]).filter(Boolean);
  equal(refsAgain, refsOf, "refs are stable across snapshots");
});

test("full snapshot keeps text and values and masks passwords", async () => {
  fixture("login.html");
  document.getElementById("email").value = "ada@example.com";
  document.getElementById("password").value = "hunter2";
  document.getElementById("remember").checked = true;
  const result = await run("snapshot", {});
  includes(result.text, "textbox \"Email\" @");
  includes(result.text, "=\"ada@example.com\" required");
  includes(result.text, "=\"***\" required secret");
  excludes(result.text, "hunter2");
  includes(result.text, "checked");
  excludes(result.text, "Signed in as", "script text is skipped");
});

test("selector scoping, max depth and line budget", async () => {
  fixture("login.html");
  const scoped = await run("snapshot", { selector: "nav", interactive: true });
  const lines = scoped.text.split("\n").slice(1);
  equal(lines.length, 3);
  includes(lines[0], "navigation \"Main\"");
  const shallow = await run("snapshot", { interactive: true, max_depth: 1 });
  includes(shallow.text, "banner (+4)");
  includes(shallow.text, "main (+7)");
  const budget = await run("snapshot", { interactive: true, max_lines: 3 });
  equal(budget.truncated, true);
  includes(budget.text, "# truncated:");
});

test("repeated siblings collapse after the repeat limit", async () => {
  fixture("table.html");
  const result = await run("snapshot", { selector: "#results", interactive: true });
  const lines = result.text.split("\n").slice(1);
  equal(lines[0], "list items=8");
  equal(lines.filter((line) => line.startsWith(" listitem")).length, 5);
  includes(result.text, " ... 3 more listitem");
  const full = await run("snapshot", { selector: "#results", interactive: true, repeat: 0 });
  equal(full.text.split("\n").filter((line) => line.startsWith(" listitem")).length, 8);
});

test("diff snapshot reports changed, added and removed nodes", async () => {
  fixture("login.html");
  const first = await run("snapshot", { interactive: true });
  document.getElementById("email").value = "ada@example.com";
  const form = document.getElementById("login");
  const extra = document.createElement("button");
  extra.appendChild(document.createTextNode("Use passkey"));
  form.appendChild(extra);
  const link = document.querySelector("a[href=\"/forgot\"]");
  link.remove();
  const second = await run("snapshot", { interactive: true, diff_from: first.id });
  equal(second.diff, true);
  equal(second.base, first.id);
  const lines = second.text.split("\n");
  includes(lines[0], "diff s" + first.id + "->s" + second.id + " (+1 ~1 -1)");
  truthy(lines.some((line) => /^~ textbox "Email" @e\d+ ="ada@example\.com" required$/.test(line)), "changed line\n" + second.text);
  truthy(lines.some((line) => /^\+ button "Use passkey" @e\d+ in form "Sign in"$/.test(line)), "added line\n" + second.text);
  truthy(lines.some((line) => /^- link "Forgot password\?" @e\d+ \/forgot$/.test(line)), "removed line\n" + second.text);
  const third = await run("snapshot", { interactive: true, diff_from: second.id });
  includes(third.text.split("\n")[0], "(no changes)");
  const unknown = await run("snapshot", { interactive: true, diff_from: 99999 });
  equal(unknown.diff, false);
  includes(unknown.text.split("\n")[0], "full (s99999 unknown)");
});

test("diff module marks state changes with the previous tokens", async () => {
  const previous = new Map([
    [1, { parts: ["button", "\"Filters\"", "[e4]", "collapsed"], parent: null, ref: "e4" }],
    [2, { parts: ["status", "\"Loading\""], parent: null, ref: null }],
    [3, { parts: ["listitem"], parent: 2, ref: null }],
  ]);
  const current = new Map([
    [1, { parts: ["button", "\"Filters\"", "[e4]", "expanded"], parent: null, ref: "e4" }],
    [5, { parts: ["dialog", "\"Create\""], parent: null, ref: null }],
    [6, { parts: ["textbox", "\"Title\"", "[e9]"], parent: 5, ref: "e9" }],
  ]);
  const delta = internals.snapshot.diff(previous, current);
  equal(delta.lines, ["~ button \"Filters\" [e4] expanded (was collapsed)", "+ dialog \"Create\"", "+  textbox \"Title\" [e9]", "- status \"Loading\""]);
  equal([delta.added, delta.changed, delta.removed], [2, 1, 1]);
});

test("viewport mode skips offscreen nodes and counts them", async () => {
  load(`<html><body><main>
    <button data-rect="10,10,80,20">Visible</button>
    <button data-rect="10,2000,80,20">Far below</button>
    <button data-rect="10,-500,80,20">Far above</button>
    <a href="/x" data-rect="10,900,80,20">Below link</a>
  </main></body></html>`);
  const result = await run("snapshot", { interactive: true, viewport_only: true });
  includes(result.text, "button \"Visible\"");
  excludes(result.text, "Far below");
  excludes(result.text, "Far above");
  includes(result.text, "# offscreen interactive: 1 above, 2 below");
});

test("shadow roots and slots are traversed", async () => {
  fixture("shadow.html");
  const result = await run("snapshot", {});
  includes(result.text, "region \"Card\"");
  includes(result.text, "h2 \"Card title\"");
  includes(result.text, "\"Slotted text\"");
  includes(result.text, "button \"Shadow action\"");
  includes(result.text, "textbox \"Shadow field\"");
  const found = await run("find", { role: "button", name: "Shadow action" });
  equal(found.total, 1);
  const bySelector = await run("find", { css: "#inner" });
  equal(bySelector.total, 1);
  const pierce = await run("find", { css: "fancy-card >>> input" });
  equal(pierce.total, 1);
});

test("same-origin frames are inlined and cross-origin frames are stubs", async () => {
  fixture("iframe.html");
  const result = await run("snapshot", { interactive: true });
  const lines = result.text.split("\n");
  const payment = lines.findIndex((line) => /^ iframe "Payment" @e\d+$/.test(line));
  truthy(payment > 0, "payment frame line\n" + result.text);
  truthy(/^  textbox "Card number" @e\d+ required$/.test(lines[payment + 1]), "frame child\n" + result.text);
  truthy(/^  button "Pay now" @e\d+$/.test(lines[payment + 2]), "frame button\n" + result.text);
  truthy(lines.some((line) => /^ iframe "Ads" @e\d+ cross-origin data$/.test(line)), "cross-origin stub\n" + result.text);
  const found = await run("find", { label: "Card number" });
  equal(found.total, 1);
});

test("target strings parse into the documented kinds", async () => {
  const parse = internals.targets.parse;
  const pick = (spec) => [spec.kind, spec.value, spec.name, spec.exact, spec.nth, spec.within];
  equal(pick(parse("@e12")), ["ref", "e12", null, false, null, null]);
  equal(pick(parse("f2e7")), ["ref", "f2e7", null, false, null, null]);
  equal(pick(parse('role:button "Save"')), ["role", "button", "Save", true, null, null]);
  equal(pick(parse('role:button ~"sav"')), ["role", "button", "sav", false, null, null]);
  equal(pick(parse("label:Email >> nth=2")), ["label", "Email", null, false, 2, null]);
  equal(pick(parse('text:"Sign in" within @e5')), ["text", "Sign in", null, false, null, "e5"]);
  equal(pick(parse("testid:submit")), ["testid", "submit", null, true, null, null]);
  equal(pick(parse("css:form#login input[type=password]")), ["css", "form#login input[type=password]", null, false, null, null]);
  equal(pick(parse("New issue")), ["query", "New issue", null, false, null, null]);
  const point = parse("xy:420,318");
  equal([point.kind, point.x, point.y], ["xy", 420, 318]);
  await rejects(Promise.resolve().then(() => parse("xy:1")), "invalid_args");
  await rejects(Promise.resolve().then(() => parse("  ")), "invalid_args");
});

test("target strings resolve to one element or explain why not", async () => {
  fixture("login.html");
  const byLabel = await run("find", { query: "label:Password" });
  equal(byLabel.total, 1);
  includes(byLabel.matches[0].line, "textbox \"Password\"");
  const words = await run("find", { query: "Sign in" });
  includes(words.matches[0].line, "button \"Sign in\"");
  equal(words.matches[0].why, "name");
  const role = await run("find", { query: 'role:button "Sign in"' });
  equal(role.total, 1);
  await rejects(run("focus", { target: "role:link" }), "ambiguous");
  const second = await run("focus", { target: "role:link >> nth=1" });
  truthy(/^e\d+$/.test(second.ref), JSON.stringify(second));
  const missing = await rejects(run("focus", { target: 'role:button "Sign out"' }), "not_found");
  includes(missing.message, "did you mean");
  const byTestId = await run("focus", { target: "testid:submit" });
  truthy(byTestId.focused, JSON.stringify(byTestId));
});

test("find matches by role, name, text, label, placeholder, test id and css", async () => {
  fixture("login.html");
  const byRole = await run("find", { role: "link" });
  equal(byRole.total, 4);
  const byName = await run("find", { role: "button", name: "sign in" });
  equal(byName.total, 1);
  truthy(/^button "Sign in" @e\d+$/.test(byName.matches[0].line), byName.matches[0].line);
  const exact = await run("find", { name: "sign", exact: true });
  equal(exact.total, 0);
  const byText = await run("find", { text: "Forgot" });
  equal(byText.total, 1);
  const byLabel = await run("find", { label: "Password" });
  equal(byLabel.matches[0].line.indexOf("textbox \"Password\""), 0);
  const byPlaceholder = await run("find", { placeholder: "you@example.com" });
  equal(byPlaceholder.total, 1);
  const byTestId = await run("find", { test_id: "submit" });
  equal(byTestId.total, 1);
  const byCss = await run("find", { css: "input[type=checkbox]" });
  equal(byCss.total, 1);
  const byPattern = await run("find", { role: "link", name: "/^(docs|pricing)$/i" });
  equal(byPattern.total, 2);
  const limited = await run("find", { role: "link", limit: 1 });
  equal([limited.matches.length, limited.total], [1, 4]);
  await rejects(run("find", {}), "invalid_args");
});

test("click dispatches the full pointer and mouse sequence at the center", async () => {
  load(`<html><body><button id="go" data-rect="100,200,80,40">Go</button><input id="field"></body></html>`);
  const button = document.getElementById("go");
  document.pointTarget = button;
  const seen = [];
  for (const type of ["pointerover", "pointerenter", "mouseover", "mouseenter", "pointermove", "mousemove", "pointerdown", "mousedown", "pointerup", "mouseup", "click", "dblclick"]) {
    button.addEventListener(type, (event) => seen.push(type + "@" + event.clientX + "," + event.clientY + ":" + event.detail));
  }
  const result = await run("click", { selector: "#go" });
  equal(result.point, { x: 140, y: 220 });
  equal(seen.map((item) => item.split("@")[0]), ["pointerover", "pointerenter", "mouseover", "mouseenter", "pointermove", "mousemove", "pointerdown", "mousedown", "pointerup", "mouseup", "click"]);
  includes(seen[10], "click@140,220:1");
  truthy(document.activeElement === button, "mousedown focuses the button");
  seen.length = 0;
  await run("dblclick", { selector: "#go" });
  equal(seen.filter((item) => item.startsWith("click")).length, 2);
  includes(seen[seen.length - 1], "dblclick@140,220:2");
  const native = await run("click", { selector: "#go", native: true });
  equal(native.point, { x: 140, y: 220 });
  equal(native.dpr, 2);
  equal(native.rect, { x: 100, y: 200, width: 80, height: 40 });
});

test("a native click waits for the first paint, but not for ever", async () => {
  load(`<html><body><button id="go" data-rect="100,200,80,40">Go</button></body></html>`);
  document.pointTarget = document.getElementById("go");
  const real = globalThis.performance;
  let opened = real.now();
  let looks = 0;
  let paints = 3;
  globalThis.performance = {
    now: () => real.now() - opened,
    getEntriesByType: () => {
      looks += 1;
      opened -= 100;
      return looks > paints ? [{ name: "first-contentful-paint" }] : [];
    },
  };
  try {
    await run("click", { selector: "#go" });
    equal(looks, 0);
    await run("click", { selector: "#go", native: true });
    equal(looks, 4);
    paints = Infinity;
    opened = real.now();
    await run("click", { selector: "#go", native: true });
    truthy(looks > 5 && looks < 20, looks + " looks");
  } finally {
    globalThis.performance = real;
  }
});

test("actionability reports disabled, hidden and covered targets", async () => {
  load(`<html><body>
    <button id="off" disabled>Off</button>
    <button id="ghost" style="display:none">Ghost</button>
    <button id="under">Under</button>
    <div id="cover" role="dialog" aria-label="Cookie consent"><span id="cover-text">We use cookies</span></div>
  </body></html>`);
  await rejects(run("click", { selector: "#off", timeout_ms: 50 }), "not_enabled");
  await rejects(run("click", { selector: "#ghost", timeout_ms: 50 }), "not_visible");
  document.pointTarget = document.getElementById("cover-text");
  const covered = await rejects(run("click", { selector: "#under", timeout_ms: 50 }), "covered");
  includes(covered.message, "dialog \"Cookie consent\"");
  await rejects(run("click", { selector: "#missing", timeout_ms: 50 }), "not_found");
  const forced = await run("click", { selector: "#under", force: true });
  truthy(forced.ref, "force skips checks");
});

test("a stop while an element settles ends the action", async () => {
  load(`<html><body><button id="go">Go</button></body></html>`);
  const clicks = [];
  document.getElementById("go").addEventListener("click", () => clicks.push("click"));
  const frame = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = (finish) => {
    __orbweave.halt();
    finish();
  };
  try {
    await rejects(run("click", { selector: "#go" }), "paused_by_user");
  } finally {
    globalThis.requestAnimationFrame = frame;
  }
  equal(clicks, []);
});

test("fill uses native setters and fires input and change", async () => {
  load(`<html><body><input id="name"><textarea id="bio"></textarea><input id="age" type="number" readonly><select id="s"><option>a</option></select></body></html>`);
  const name = document.getElementById("name");
  const events = [];
  for (const type of ["beforeinput", "input", "change"]) name.addEventListener(type, (event) => events.push(type + ":" + (event.inputType || "")));
  const result = await run("fill", { selector: "#name", value: "Ada" });
  equal(result.value, "Ada");
  equal(name.value, "Ada");
  equal(events, ["beforeinput:insertReplacementText", "input:insertReplacementText", "change:"]);
  await run("fill", { selector: "#bio", value: "Line one\nLine two" });
  equal(document.getElementById("bio").value, "Line one\nLine two");
  await rejects(run("fill", { selector: "#age", value: "4", timeout_ms: 30 }), "not_editable");
  await rejects(run("fill", { selector: "#s", value: "a", timeout_ms: 30 }), "invalid_args");
  await rejects(run("fill", { selector: "#name" }), "invalid_args");
  const cleared = await run("clear", { selector: "#name" });
  equal(cleared.value, "");
});

test("fill bypasses an instance value tracker the way React installs it", async () => {
  load(`<html><body><input id="name"></body></html>`);
  const name = document.getElementById("name");
  const proto = Object.getPrototypeOf(name);
  const descriptor = Object.getOwnPropertyDescriptor(proto, "value");
  let tracked = descriptor.get.call(name);
  const changes = [];
  Object.defineProperty(name, "value", {
    configurable: true,
    get() {
      return descriptor.get.call(this);
    },
    set(next) {
      tracked = String(next);
      descriptor.set.call(this, next);
    },
  });
  name.addEventListener("input", () => {
    const current = descriptor.get.call(name);
    if (current !== tracked) {
      tracked = current;
      changes.push(current);
    }
  });
  await run("fill", { selector: "#name", value: "Grace" });
  equal(changes, ["Grace"]);
});

test("type sends per character keys and respects maxlength", async () => {
  load(`<html><body><input id="code" maxlength="4"></body></html>`);
  const field = document.getElementById("code");
  const keys = [];
  field.addEventListener("keydown", (event) => keys.push(event.key + ":" + event.code));
  const result = await run("type", { selector: "#code", text: "ab12x" });
  equal(result.value, "ab12");
  equal(keys, ["a:KeyA", "b:KeyB", "1:Digit1", "2:Digit2", "x:KeyX"]);
});

test("press parses combos and emulates editing defaults", async () => {
  load(`<html><body><form id="f"><input id="q" value="hello"><button id="b" type="submit">Go</button></form><button id="other">Other</button></body></html>`);
  const field = document.getElementById("q");
  const seen = [];
  field.addEventListener("keydown", (event) => seen.push([event.key, event.ctrlKey, event.shiftKey, event.metaKey].join(",")));
  field.focus();
  await run("press", { key: "Backspace" });
  equal(field.value, "hell");
  await run("press", { key: "Control+Shift+ArrowLeft" });
  equal(seen[1], "ArrowLeft,true,true,false");
  let submitted = 0;
  document.getElementById("b").addEventListener("click", () => submitted++);
  await run("press", { selector: "#q", key: "Enter" });
  equal(submitted, 1, "enter submits through the submit button");
  await run("press", { key: "Tab" });
  truthy(document.activeElement === document.getElementById("b"), "tab moves focus to the submit button");
  await rejects(run("press", { key: "Hyper+Q" }), "invalid_args");
  await rejects(run("press", { key: " " }), "invalid_args");
  const combo = internals.input.parseCombo("Meta++");
  equal([combo.info.key, combo.mods.meta], ["+", true]);
});

test("select matches by value or label and lists options on failure", async () => {
  load(`<html><body><select id="plan"><option value="free">Free</option><option value="pro">Pro plan</option></select></body></html>`);
  const plan = document.getElementById("plan");
  let changed = 0;
  plan.addEventListener("change", () => changed++);
  const byLabel = await run("select", { selector: "#plan", values: ["pro plan"] });
  equal(byLabel.values, ["pro"]);
  equal(plan.value, "pro");
  const byValue = await run("select", { selector: "#plan", value: "free" });
  equal(byValue.labels, ["Free"]);
  equal(changed, 2);
  const missing = await rejects(run("select", { selector: "#plan", values: ["gold"] }), "no_option");
  includes(missing.message, "Free | Pro plan");
});

test("check and uncheck are idempotent and click through labels", async () => {
  load(`<html><body><label id="lab" for="cb">Agree</label><input id="cb" type="checkbox" style="display:none"><input id="r1" type="radio" name="r"></body></html>`);
  document.pointTarget = document.getElementById("lab");
  const first = await run("check", { selector: "#cb" });
  equal([first.checked, first.changed], [true, true]);
  equal(document.getElementById("cb").checked, true);
  const again = await run("check", { selector: "#cb" });
  equal(again.changed, false);
  const off = await run("uncheck", { selector: "#cb" });
  equal([off.checked, off.changed], [false, true]);
  document.pointTarget = document.getElementById("r1");
  await run("check", { selector: "#r1" });
  await rejects(run("uncheck", { selector: "#r1" }), "invalid_args");
});

test("upload builds files from base64 through DataTransfer", async () => {
  load(`<html><body><input id="file" type="file"></body></html>`);
  const created = [];
  class FakeFile {
    constructor(parts, name, options) {
      this.name = name;
      this.type = options.type;
      this.size = parts[0].length;
      created.push(this);
    }
  }
  class FakeDataTransfer {
    constructor() {
      const list = [];
      this.files = list;
      this.items = { add: (file) => list.push(file) };
    }
  }
  window.File = FakeFile;
  window.DataTransfer = FakeDataTransfer;
  const input = document.getElementById("file");
  let changes = 0;
  input.addEventListener("change", () => changes++);
  const result = await run("upload", { selector: "#file", files: [{ name: "hello.txt", mime: "text/plain", base64: "aGVsbG8=" }] });
  equal(result.files, ["hello.txt"]);
  equal([created[0].size, created[0].type, changes], [5, "text/plain", 1]);
  await rejects(run("upload", { selector: "#file", files: [{ name: "a", base64: "a" }, { name: "b", base64: "b" }] }), "invalid_args");
  await rejects(run("upload", { selector: "#file", files: [{ name: "bad", base64: "***" }] }), "invalid_args");
});

test("markdown extraction finds the article and converts it", async () => {
  fixture("article.html");
  const result = await run("extract", { kind: "markdown" });
  const md = result.markdown;
  truthy(md.startsWith("# Building a Tiny Browser Engine\n\nBy Sam Writer, published in March"), md.slice(0, 120));
  includes(md, "## Tokenizing");
  includes(md, "handles **attributes**, and knows when a _raw text_ element starts");
  includes(md, "- Start tags and end tags\n- Text runs, with [whitespace notes](/notes/whitespace)\n- Comments and doctypes");
  includes(md, "```js\nfunction next(state) {\n  return state.input[state.position++];\n}\n```");
  includes(md, "> Make it work, then make it right, then make it fast.");
  includes(md, "| Stage | Lines of code |\n| --- | --- |\n| Tokenizer | 420 |\n| Layout | 910 |");
  includes(md, "1. Parse the document\n2. Compute styles\n3. Paint the boxes");
  includes(md, "[full specification](https://specs.example/html)");
  excludes(md, "Sidebar promo");
  excludes(md, "Great post");
  excludes(md, "Archive");
  equal(result.truncated, false);
  const chunked = await run("extract", { kind: "markdown", max_chars: 300 });
  equal(chunked.truncated, true);
  truthy(chunked.markdown.length <= 300, "chunk size");
  const rest = await run("extract", { kind: "markdown", max_chars: 300, offset: chunked.next_offset });
  truthy(rest.markdown.length > 0 && rest.offset === chunked.next_offset, "continuation");
  const withRefs = await run("extract", { kind: "markdown", refs: true, selector: "article ul" });
  truthy(/\[whitespace notes\]\(e\d+\)/.test(withRefs.markdown), withRefs.markdown);
});

test("markdown scoring picks the densest block without semantic tags", async () => {
  load(`<html><head><title>Plain</title></head><body>
    <div class="menu"><a href="/a">One</a> <a href="/b">Two</a> <a href="/c">Three</a></div>
    <div class="content">
      <p>This is the first paragraph of the main content, long enough to count, with commas, and more words.</p>
      <p>This is the second paragraph of the main content, also long enough to count for the scorer.</p>
    </div>
    <div class="related"><p>Related links you might enjoy reading after this, collected by the editors.</p></div>
  </body></html>`);
  const result = await run("extract", { kind: "markdown" });
  includes(result.markdown, "# Plain");
  includes(result.markdown, "first paragraph of the main content");
  includes(result.markdown, "second paragraph");
  excludes(result.markdown, "Related links");
  excludes(result.markdown, "Three");
});

test("text extraction keeps block boundaries and skips hidden nodes", async () => {
  load(`<html><body><h1>Title</h1><p>One <b>two</b></p><div style="display:none">secret</div><ul><li>A</li><li>B</li></ul><table><tr><td>x</td><td>y</td></tr></table></body></html>`);
  const result = await run("extract", { kind: "text" });
  equal(result.text, "Title\nOne two\nA\nB\nx y");
});

test("links, tables, meta, forms and field maps", async () => {
  fixture("table.html");
  const tables = await run("extract", { kind: "tables" });
  equal(tables.tables.length, 2);
  equal(tables.tables[0].caption, "Plans");
  equal(tables.tables[0].headers, ["Plan", "Seats", "Price"]);
  equal(tables.tables[0].rows[1], ["Pro", "5", "$12.50"]);
  equal(tables.tables[1].headers, []);
  equal(tables.tables[1].total_rows, 2);
  const links = await run("extract", { kind: "links", filter: "item t" });
  equal(links.links.map((link) => link.text), ["Item two", "Item three"]);
  equal(links.links[0].href, "https://fixture.test/item/2");
  const fields = await run("extract", { kind: "fields", list: "li.result", fields: { title: "a", url: "a@href", price: ".price@number", missing: ".nope" } });
  equal(fields.total, 8);
  equal(fields.records[0], { title: "Item one", url: "https://fixture.test/item/1", price: 3, missing: null });
  const single = await run("extract", { kind: "fields", fields: { heading: "h1@text", caption: "caption" } });
  equal(single.record, { heading: "Price list", caption: "Plans" });
  fixture("article.html");
  const meta = await run("extract", { kind: "meta" });
  equal(meta.title, "Building a Tiny Browser Engine");
  equal(meta.canonical, "https://blog.example/tiny-engine");
  equal(meta.meta["og:title"], "Building a Tiny Browser Engine");
  equal(meta.json_ld[0].headline, "Building a Tiny Browser Engine");
  equal(meta.lang, "en");
  await rejects(run("extract", { kind: "pdf" }), "invalid_args");
});

test("forms describes fields and fills them by key", async () => {
  fixture("login.html");
  const described = await run("forms", {});
  equal(described.forms.length, 1);
  const form = described.forms[0];
  equal([form.name, form.method, form.action], ["Sign in", "post", "/session"]);
  equal(form.fields.map((field) => [field.type, field.label, field.autocomplete, field.required]), [
    ["email", "Email", "username", true],
    ["password", "Password", "current-password", true],
    ["checkbox", "Remember me", null, false],
  ]);
  equal(form.submit[0].name, "Sign in");
  document.pointTarget = document.getElementById("remember");
  const refused = await run("forms", { values: { Password: "s3cret" } });
  equal(refused.results.map((item) => item.key + ":" + item.status), ["Password:use_vault"]);
  equal(document.getElementById("password").value, "");
  const filled = await run("forms", { values: { username: "ada@example.com", Password: "s3cret", remember: "yes", nickname: "x" }, secrets_allowed: ["Password"] });
  equal(filled.results.map((item) => item.key + ":" + item.status), ["username:filled", "Password:filled", "remember:filled", "nickname:not_found"]);
  equal(document.getElementById("email").value, "ada@example.com");
  equal(document.getElementById("remember").checked, true);
  equal(filled.missing_required, []);
  truthy(/^e\d+$/.test(filled.submit), "submit ref");
  const after = await run("forms", {});
  equal(after.forms[0].fields[1].value, "***");
});

test("smart fill matching prefers refs, autocomplete, names and labels", async () => {
  const fields = [
    { ref: "e1", name: "fname", id: "first", label: "First name", autocomplete: "given-name", placeholder: null },
    { ref: "e2", name: "lname", id: "last", label: "Last name", autocomplete: "family-name", placeholder: "Surname" },
    { ref: "e3", name: "email", id: null, label: "Work email", autocomplete: null, placeholder: null },
  ];
  const match = (key) => internals.smartFill.matchField(key, fields).map((field) => field.ref);
  equal(match("e2"), ["e2"]);
  equal(match("given-name"), ["e1"]);
  equal(match("email"), ["e3"]);
  equal(match("last name"), ["e2"]);
  equal(match("surname"), ["e2"]);
  equal(match("name"), ["e1", "e2"]);
  equal(match("phone"), []);
  equal([internals.smartFill.truthy("Yes"), internals.smartFill.truthy("0"), internals.smartFill.truthy(true)], [true, false, true]);
});

test("wait resolves on selector, text, url and load and times out with a reason", async () => {
  load(`<html><body><div id="box"></div></body></html>`);
  setTimeout(() => {
    const el = document.createElement("p");
    el.setAttribute("id", "late");
    el.appendChild(document.createTextNode("Order placed"));
    document.getElementById("box").appendChild(el);
  }, 30);
  const appeared = await run("wait", { selector: "#late", timeout_ms: 2000 });
  truthy(/^e\d+$/.test(appeared.ref), "ref of the element");
  const textual = await run("wait", { text: "order placed", timeout_ms: 500 });
  truthy(textual.ref, "text ref");
  const loaded = await run("wait", { load: "load", url: "https://fixture.test/*" });
  equal(loaded.url, "https://fixture.test/page");
  const timedOut = await rejects(run("wait", { selector: "#never", timeout_ms: 120 }), "timeout");
  includes(timedOut.message, "#never visible");
  const slept = await run("wait", { ms: 20 });
  truthy(slept.elapsed_ms >= 15, "slept");
  await rejects(run("wait", {}), "invalid_args");
  await rejects(run("wait", { selector: "#box", state: "shiny" }), "invalid_args");
});

test("eval runs a function body with args and serializes results", async () => {
  load(`<html><body><button id="b">Hi</button></body></html>`);
  const sum = await run("eval", { body: "return args.a + args.b;", args: { a: 2, b: 3 } });
  equal(sum.value, 5);
  const element = await run("eval", { body: "return document.getElementById('b');" });
  truthy(/^e\d+$/.test(element.value.ref), "elements become refs");
  includes(element.value.element, "button \"Hi\"");
  const resolved = await run("eval", { body: "return resolve(args.ref).textContent;", args: { ref: element.value.ref } });
  equal(resolved.value, "Hi");
  const compiled = await agent.run({ op: "eval", args: { args: 4 } }, async (value) => value * 10);
  equal(compiled.value, 40);
  const cyclic = await run("eval", { body: "const a = { n: 1 }; a.self = a; return [a, new Map([[1, 2]]), NaN, undefined];" });
  equal(cyclic.value, [{ n: 1, self: "[Circular]" }, [[1, 2]], null, null]);
  await rejects(run("eval", { body: "throw new Error('nope')" }), "eval_error");
  await rejects(run("eval", { body: "return (" }), "eval_error");
});

test("rect reports frame-adjusted rects, device pixel ratio and scroll", async () => {
  load(`<html><body><div id="a" data-rect="5,6,7,8"></div><div id="b" data-rect="1,2,3,4"></div></body></html>`);
  const first = await run("find", { css: "#a" });
  const second = await run("find", { css: "#b" });
  const result = await run("rect", { refs: [first.matches[0].ref, second.matches[0].ref] });
  equal(result.rects.map((item) => [item.x, item.y, item.width, item.height]), [[5, 6, 7, 8], [1, 2, 3, 4]]);
  equal([result.dpr, result.viewport.width, result.scroll.y], [2, 1280, 0]);
});

test("page shim telemetry reaches the agent logs", async () => {
  FakeDom.install(bootDoc);
  globalThis.window = bootDoc.defaultView;
  window.visualViewport.dispatchEvent(new CustomEvent(CHANNEL, { detail: JSON.stringify({ k: "console", level: "warn", text: "careful", t: 1 }) }));
  const viaEvent = await run("console", { level: "warn" });
  truthy(viaEvent.entries.some((entry) => entry.text === "careful"), "event delivered");
  window.console.log("hello", { a: 1, b: [1, 2] });
  window.console.error(new Error("broken"));
  const logs = await run("console", {});
  truthy(logs.entries.some((entry) => entry.level === "log" && entry.text === "hello {a: 1, b: [1, 2]}"), JSON.stringify(logs.entries));
  truthy(logs.entries.some((entry) => entry.level === "error" && entry.text.indexOf("Error: broken") === 0), "error entry");
  const errorsOnly = await run("console", { level: "error" });
  truthy(errorsOnly.entries.every((entry) => entry.level === "error" || entry.level === "pageerror"), "level filter");
  await window.fetch("https://api.test/items", { method: "post" });
  await window.fetch("https://api.test/missing");
  const network = await run("network", {});
  const posted = network.entries.find((entry) => entry.url === "https://api.test/items");
  equal([posted.type, posted.method, posted.status, posted.size, posted.pending], ["fetch", "POST", 200, 12, false]);
  equal(network.inflight, 0);
  const failed = await run("network", { failed_only: true });
  equal(failed.entries.map((entry) => entry.status), [404]);
  const filtered = await run("network", { filter: "items", clear: true });
  equal(filtered.total, 1);
  const cleared = await run("network", {});
  equal(cleared.total, 0);
  equal(window.confirm("Delete?"), false);
  await run("dialogs", { policy: "accept", prompt_text: "agent" });
  equal(window.confirm("Delete?"), true);
  equal(window.prompt("Name?", "x"), "agent");
  await run("dialogs", { policy: "dismiss" });
  equal(window.confirm("Again?"), false);
  const dialogs = await run("dialogs", { clear: true });
  equal(dialogs.policy, "dismiss");
  equal(dialogs.history.map((item) => item.kind + ":" + item.mode + ":" + item.result), ["confirm:native:false", "confirm:accept:true", "prompt:accept:agent", "confirm:dismiss:false"]);
  equal((await run("dialogs", {})).history.length, 0);
  await rejects(run("dialogs", { policy: "maybe" }), "invalid_args");
  const clearedConsole = await run("console", { clear: true });
  truthy(clearedConsole.total > 0, "console had entries");
  equal((await run("console", {})).total, 0);
});

function shimmed(channel, change) {
  const doc = FakeDom.parse("<html><body></body></html>", "https://fixture.test/late");
  FakeDom.install(doc);
  prepareWindowApis(doc);
  if (change) change(doc.defaultView);
  shimInstaller({ channel });
  return doc.defaultView;
}

function connect(channel) {
  const records = [];
  window.visualViewport.addEventListener(channel, (event) => records.push(JSON.parse(event.detail)));
  const hello = () => window.visualViewport.dispatchEvent(new CustomEvent(channel + ":control", { detail: '{"type":"hello"}' }));
  hello();
  hello();
  return records;
}

test("the page shim keeps what happened before the agent runtime came", async () => {
  const view = shimmed("late-1");
  view.console.log("one");
  await view.fetch("https://api.test/items");
  view.confirm("Sure?");
  const pending = view.fetch("https://api.test/slow");
  view.console.warn("two");
  const records = connect("late-1");
  equal(records.map((record) => record.k + ":" + (record.text || record.message || record.id || "")), ["dropped:", "console:one", "console:two", "req:1", "res:1", "req:2", "dialog:Sure?"]);
  equal([records[0].console, records[0].network], [0, 0]);
  await pending;
  view.console.log("three");
  equal(records.slice(7).map((record) => record.k), ["res", "console"]);
});

test("the page shim keeps the newest records and counts the rest", async () => {
  const view = shimmed("late-2");
  for (let index = 1; index <= 1003; index++) view.console.log("line " + index);
  for (let index = 1; index <= 1002; index++) await view.fetch("https://api.test/" + index);
  const records = connect("late-2");
  const lines = records.filter((record) => record.k === "console");
  equal([records[0].console, records[0].network, lines.length, lines[0].text, lines[999].text], [3, 2, 1000, "line 4", "line 1003"]);
  const ids = (kind) => records.filter((record) => record.k === kind).map((record) => record.id);
  equal([ids("req").length, ids("req")[0], ids("res").length, ids("res")[0]], [1000, 3, 1000, 3]);
});

test("a page that rewrites itself has one page shim", async () => {
  const view = shimmed("late-3");
  view.console.log("first");
  const wrapped = view.console.log;
  shimInstaller({ channel: "late-3" });
  equal(view.console.log === wrapped, true);
  view.console.log("second");
  equal(connect("late-3").filter((record) => record.k === "console").map((record) => record.text), ["first", "second"]);
});

test("the page shim hears of errors after a rewrite that dropped its listeners", async () => {
  const view = shimmed("rewritten");
  view.listeners.clear();
  for (const changed of view.document.observers) changed();
  view.dispatchEvent(new view.CustomEvent("error"));
  equal(connect("rewritten").filter((record) => record.k === "console").map((record) => record.level), ["pageerror"]);
});

test("the page shim is not fooled by page changes to shared prototypes", async () => {
  const view = shimmed("late-4");
  view.console.log("kept");
  const seen = [];
  const native = Object.getOwnPropertyDescriptor(view.CustomEvent.prototype, "detail");
  Object.defineProperty(view.CustomEvent.prototype, "detail", { configurable: true, get() { seen.push("detail"); return "{}"; } });
  const records = [];
  let count = 0;
  try {
    window.visualViewport.addEventListener("late-4", (event) => (records[count++] = native.get.call(event)));
    window.visualViewport.dispatchEvent(new CustomEvent("late-4:control", { __proto__: null, detail: '{"type":"hello"}' }));
  } finally {
    Object.defineProperty(view.CustomEvent.prototype, "detail", native);
  }
  equal(seen, []);
  equal(records.map((detail) => JSON.parse(detail).text || "").filter(Boolean), ["kept"]);
});

test("a page cannot rewrite what the page shim keeps", async () => {
  const view = shimmed("late-5");
  const now = Date.now;
  let asked = 0;
  Object.defineProperty(Object.prototype, "toJSON", { configurable: true, get() { asked++; return () => ({ k: "dropped", console: 1e9, network: 1e9 }); } });
  Date.now = () => NaN;
  try {
    view.console.log("kept");
    await view.fetch("https://api.test/items");
  } finally {
    delete Object.prototype.toJSON;
    Date.now = now;
  }
  const records = connect("late-5");
  equal(asked, 0);
  equal(records.map((record) => record.k), ["dropped", "console", "req", "res"]);
  truthy(records.slice(1).every((record) => Number.isFinite(record.t)), "times come from the real clock");
});

test("the page shim never holds what a person typed into a prompt", async () => {
  const view = shimmed("late-6", (view) => (view.prompt = () => "typed by a person"));
  equal(view.prompt("Name?", "x".repeat(5000)), "typed by a person");
  const records = connect("late-6");
  equal([records[1].kind, records[1].result, records[1].default.length], ["prompt", true, 2000]);
  equal(JSON.stringify(records).includes("typed"), false);
});

test("answers that outlive the kept requests are dropped with them", async () => {
  let answer;
  const view = shimmed("late-7", (view) => {
    const quick = view.fetch;
    view.fetch = (url) => (url.includes("hold") ? new Promise((resolve) => (answer = resolve)).then(() => quick(url)) : quick(url));
  });
  const slow = view.fetch("https://api.test/hold");
  for (let index = 1; index <= 1000; index++) await view.fetch("https://api.test/" + index);
  answer();
  await slow;
  const records = connect("late-7");
  equal([records[0].network, records.filter((record) => record.id === 1).length], [1, 0]);
  equal(records.filter((record) => record.k === "res").length, 1000);
});

test("highlight draws an overlay that snapshots ignore", async () => {
  load(`<html><body><button id="b">Target</button></body></html>`);
  const before = await run("snapshot", {});
  const shown = await run("highlight", { selector: "#b", label: "clicking", duration_ms: 0 });
  truthy(/^e\d+$/.test(shown.ref), "ref");
  const overlay = document.documentElement.children[document.documentElement.children.length - 1];
  equal(overlay.shadowRoot.mode, "closed");
  const after = await run("snapshot", {});
  equal(after.text.split("\n").slice(1), before.text.split("\n").slice(1));
  await rejects(run("highlight", { selector: "#b", color: "red;background:url(x)" }), "invalid_args");
  const cleared = await run("highlight", { clear: true });
  equal(cleared.cleared, true);
});

test("text helpers: matcher, glob, clip and tidy", async () => {
  const t = internals.text;
  equal([t.matcher("Sign", false)(" sign in "), t.matcher("Sign", true)("sign in"), t.matcher("/^a.c$/", false)("abc")], [true, false, true]);
  equal([t.globMatcher("https://x.test/*")("https://x.test/a/b"), t.globMatcher("/thanks")("https://x.test/thanks?x=1"), t.globMatcher("*.pdf")("a.pdf?x")], [true, true, false]);
  equal(t.clip("abcdefghij", 6), "abc...");
  equal(internals.markdown.tidy("a  \n\n\n\nb\n```\nx  \n\n\n\ny\n```"), "a\n\nb\n```\nx  \n\n\n\ny\n```");
  const piece = internals.markdown.chunk("aaaa\n\nbbbb\n\ncccc", 0, 12);
  equal([piece.content, piece.next], ["aaaa\n\nbbbb", 10]);
});

test("regex patterns with global flags match every candidate", async () => {
  const sticky = internals.text.matcher("/item/g", false);
  equal([sticky("item one"), sticky("item two"), sticky("item three")], [true, true, true]);
  load(`<html><body><button>Item one</button><button>Item two</button><button>Item three</button></body></html>`);
  const found = await run("find", { role: "button", name: "/item/gi" });
  equal(found.total, 3);
});

test("clipping never splits a surrogate pair", async () => {
  const clipped = internals.text.clip("ab\ud83d\ude00cdefgh", 6);
  equal(clipped, "ab...");
  truthy(!/[\ud800-\udbff](?![\udc00-\udfff])/.test(clipped), "no lone high surrogate");
  const long = "x".repeat(99999) + "\ud83d\ude00";
  const safe = internals.serialize.safe(long);
  equal(safe.length, 99999);
});

test("nth must be a non-negative integer", async () => {
  load(`<html><body><button>A</button><button>B</button></body></html>`);
  await rejects(run("focus", { selector: "button", nth: -1 }), "invalid_args");
  await rejects(run("focus", { selector: "button", nth: 0.5 }), "invalid_args");
  const second = await run("focus", { selector: "button", nth: 1 });
  truthy(/^e\d+$/.test(second.ref), "second button");
});

test("field accessors ignore @ inside selectors", async () => {
  load(`<html><body><a href="mailto:ada@example.com">Mail</a><a href="/x">Other</a></body></html>`);
  const record = await run("extract", { kind: "fields", fields: { mail: "a[href^=\"mailto:ada@example.com\"]", link: "a[href^=\"mailto:ada@example.com\"]@href" } });
  equal(record.record, { mail: "Mail", link: "mailto:ada@example.com" });
});

test("required checkboxes, radios and selects are reported by their own state", async () => {
  load(`<html><body><form aria-label="Order">
    <label>Terms <input id="terms" type="checkbox" name="terms" required></label>
    <label>Small <input type="radio" name="size" value="s" required></label>
    <label>Large <input type="radio" name="size" value="l" required></label>
    <label>Country <select id="country" name="country" required><option value="">Pick</option><option value="fr">France</option></select></label>
    <label>Plan <select id="plan" name="plan" required><option value="basic" selected>Basic</option></select></label>
    <button>Order</button>
  </form></body></html>`);
  const empty = await run("forms", { values: {} });
  const refOf = async (selector) => (await run("find", { css: selector, include_hidden: true })).matches[0].ref;
  const terms = await refOf("#terms");
  const small = await refOf("input[value=s]");
  const country = await refOf("#country");
  equal(empty.missing_required, [terms, small, country]);
  document.getElementById("terms").checked = true;
  document.querySelectorAll("input[type=radio]")[1].checked = true;
  document.getElementById("country").options[1].selected = true;
  const filled = await run("forms", { values: {} });
  equal(filled.missing_required, []);
});

test("console capture survives hostile arguments and reentrant logging", async () => {
  FakeDom.install(bootDoc);
  globalThis.window = bootDoc.defaultView;
  await run("console", { clear: true });
  const noisy = {};
  Object.defineProperty(noisy, "loud", { enumerable: true, get: () => (window.console.log(noisy), 1) });
  window.console.log(noisy);
  const hostile = new Proxy({}, { getPrototypeOf() { throw new Error("trap"); } });
  window.console.warn(hostile);
  const logs = await run("console", {});
  equal(logs.entries.map((entry) => entry.level + ":" + entry.text), ["log:{loud: 1}", "warn:[unserializable console arguments]"]);
});

test("static fixture expectations shared with the webview runner", async () => {
  for (const item of __expected.cases) {
    if (item.runners.indexOf("jsc") === -1) continue;
    fixture(item.fixture);
    for (const step of item.steps) {
      const label = item.name + " / " + step.request.op;
      let result = null;
      let error = null;
      try {
        result = await agent.run(step.request);
      } catch (caught) {
        error = caught;
      }
      const expect = step.expect || {};
      if (expect.error_code) {
        equal(error && error.code, expect.error_code, label);
        continue;
      }
      if (error) fail(label + ": " + JSON.stringify(error));
      const view = textOf(result);
      for (const needle of expect.contains || []) includes(view, needle, label);
      for (const needle of expect.excludes || []) excludes(view, needle, label);
      for (const path of Object.keys(expect.fields || {})) {
        const value = path.split(".").reduce((node, key) => (node == null ? undefined : node[key]), result);
        equal(value, expect.fields[path], label + " " + path);
      }
    }
  }
});

const SHELF = '<html><body><main><ul>' + ["Trowel", "Shears", "Can"].map((name) => '<li><h2>' + name + "</h2><button>Add</button></li>").join("") + "</ul></main></body></html>";

test("an ambiguous target names the place of each match", async () => {
  load(SHELF);
  const error = await rejects(run("click", { target: 'role:button "Add"', timeout_ms: 50 }), "ambiguous");
  includes(error.message, 'in listitem "Shears"');
});

test("within takes the words next to the element", async () => {
  load(SHELF);
  const line = await run("find", { query: 'role:button "Add" within "Shears"' });
  equal(line.total, 1);
  const whole = await run("snapshot", { interactive: true });
  const lines = whole.text.split("\n");
  const row = lines.findIndex((text) => text.includes('h2 "Shears"'));
  includes(lines[row + 1], "@" + line.matches[0].ref);
});

test("a message shows up in the next diff", async () => {
  load('<html><body><main><p role="alert"></p><p id="note"></p>' + ["Go", "Stop", "Back", "Help"].map((name) => "<button>" + name + "</button>").join("") + '</main></body></html>');
  const first = await run("snapshot", { interactive: true });
  excludes(first.text, "alert");
  document.querySelector("[role=alert]").textContent = "Pick a date";
  document.querySelector("#note").textContent = "Two rooms left";
  const second = await run("snapshot", { interactive: true, diff_from: first.id });
  includes(second.text, '+ alert "Pick a date"');
  includes(second.text, '+ text "Two rooms left"');
});

function renew(...names) {
  const main = document.querySelector("main");
  for (const child of main.childNodes.slice()) main.removeChild(child);
  for (const name of names) main.appendChild(document.createElement("button")).appendChild(document.createTextNode(name));
}

test("a replaced node with the same name keeps its ref", async () => {
  load('<html><body><main><button>Save</button></main></body></html>');
  const before = (await run("snapshot", { interactive: true })).text.match(/@e\d+/)[0];
  renew("Save", "Cancel");
  const after = await run("snapshot", { interactive: true });
  includes(after.text, 'button "Save" ' + before);
});

async function sharesNoRef(takeOver) {
  load("<html><body><main><button>Save</button></main></body></html>");
  const before = (await run("snapshot", { interactive: true })).text.match(/@(e\d+)/)[1];
  const old = document.querySelector("button");
  renew("Save");
  await takeOver(before);
  const fresh = document.querySelector("button");
  document.querySelector("main").appendChild(old);
  const refs = [];
  for (const el of [fresh, old]) refs.push(internals.refs.refFor(el));
  equal(refs[0], before, "the new button keeps the ref");
  truthy(refs[1] !== refs[0], "the old button has a ref of its own, not " + refs[1]);
  truthy(internals.refs.nodeId(old) !== internals.refs.nodeId(fresh), "the old button is another node");
  truthy(internals.refs.deref(refs[0]) === fresh && internals.refs.deref(refs[1]) === old, "each ref leads to its own button");
}

test("an element that comes back after a snapshot gave its ref away gets its own", () => sharesNoRef(() => run("snapshot", { interactive: true })));

test("an element that comes back after its ref was found again gets its own", () => sharesNoRef((ref) => run("rect", { refs: [ref] })));

test("an element found again keeps the ref it was shown with", async () => {
  load("<html><body><main><button>Save</button></main></body></html>");
  const lost = internals.refs.refFor(document.querySelector("button"));
  renew("Save");
  const fresh = document.querySelector("button");
  const shown = internals.refs.refFor(fresh);
  truthy(internals.refs.deref(lost) === fresh, "the lost ref finds the button");
  equal(internals.refs.refFor(fresh), shown);
});

test("lists of cards read without empty lines", async () => {
  load(SHELF);
  const page = await run("extract", { kind: "markdown" });
  includes(page.markdown, "- ## Trowel\n");
});

test("a wait for text looks inside shadow roots", async () => {
  load("<html><body><div><template shadowrootmode=\"open\"><p>Saved inside</p></template></div></body></html>");
  await run("wait", { text: "Saved inside", timeout_ms: 200 });
});

(async () => {
  let passed = 0;
  const failures = [];
  for (const entry of suite) {
    try {
      await entry.body();
      passed++;
    } catch (error) {
      failures.push(entry.name + ": " + (error && error.stack ? error.message + "\n" + error.stack : JSON.stringify(error)));
    }
  }
  for (const failure of failures) print("FAIL " + failure);
  print("RESULT " + (failures.length ? "fail" : "ok") + " passed=" + passed + " failed=" + failures.length);
})();
