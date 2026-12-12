const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs"), path = require("node:path"), vm = require("node:vm");
const root = path.join(__dirname, "..");
// 0.3.39: no relay / route names in any UI string of any language (diagnostics only).
test("no relay or route names in UI strings (all languages)", () => {
  const window = { navigator: { languages: ["en"] }, owLang: {} };
  const ctx = vm.createContext({ window, navigator: window.navigator, localStorage: { getItem: () => null, setItem() {} }, document: { documentElement: { setAttribute() {}, lang: "" }, querySelectorAll: () => [] } });
  for (const f of fs.readdirSync(path.join(root, "ui/lang"))) vm.runInContext(fs.readFileSync(path.join(root, "ui/lang", f), "utf8"), ctx);
  vm.runInContext(fs.readFileSync(path.join(root, "ui/i18n.js"), "utf8"), ctx);
  const re = /relay|中继|中转|r-sg|r-de|r-us|relais|relé|รีเลย์|ຣີເລ|trạm chuyển/i, bad = [];
  const cats = Object.assign({}, window.owLang, window.i18n.STRINGS);
  for (const [lang, m] of Object.entries(cats)) for (const [k, v] of Object.entries(m)) if (typeof v === "string" && re.test(v)) bad.push(lang + " " + k);
  assert.deepEqual(bad, []);
  // and no UI code renders a route label
  const js = fs.readFileSync(path.join(root, "ui/app.js"), "utf8");
  assert.ok(!/t\('route\.(cf|relay|relayAt|proxy|direct)'/.test(js) && !/pre\.route\./.test(js));
});
