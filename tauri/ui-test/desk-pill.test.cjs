const test = require("node:test");
const assert = require("node:assert/strict");
const { makeWindow } = require("./helpers/window.cjs");

// 0.3.31 pill: 停止 / 拒绝 act on press (safe, instant); 允许 / 接下来 60 秒都允许 only on a full click.
test("desk pill: safe actions on press, granting only on a full click", async () => {
  const w = makeWindow(), { ctx } = w, calls = [], handlers = {};
  ctx.location = { search: "?lang=zh" };
  ctx.URLSearchParams = URLSearchParams;
  ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]); return null; }, listen: (name, cb) => { handlers[name] = cb; }, message: e => String(e) };
  w.load("desk-describe.js");
  w.load("desk-pill.js");
  const $ = id => ctx.document.getElementById(id);
  for (const id of ["stop", "deny"]) { assert.ok($(id).listeners.pointerdown, id + " acts on press"); assert.equal($(id).listeners.click, undefined, id + " has no click handler"); }
  for (const id of ["allow", "allow60"]) { assert.ok($(id).listeners.click, id + " needs a click"); assert.equal($(id).listeners.pointerdown, undefined, id + " never acts on press"); }
  handlers["desk-ask"]({ id: "a1", first: false, action: { kind: "click", x: 1, y: 2 } });
  $("allow").listeners.click();
  assert.equal(JSON.stringify(calls.at(-1)), JSON.stringify(["desk_answer", { id: "a1", answer: "allow" }]));
  handlers["desk-ask"]({ id: "a2", first: false, action: { kind: "screenshot" } });
  $("deny").listeners.pointerdown();
  assert.equal(JSON.stringify(calls.at(-1)), JSON.stringify(["desk_answer", { id: "a2", answer: "deny" }]));
  $("stop").listeners.pointerdown();
  assert.equal(calls.at(-1)[0], "desk_stop");
});
