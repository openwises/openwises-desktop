"use strict";
// i18n/languages.json and i18n/glossary.json come from the openwises repo (one set of languages
// and one term per core word for every surface). Desktop must match both.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs"), path = require("node:path"), vm = require("node:vm");
const root = path.join(__dirname, "..");
const langs = JSON.parse(fs.readFileSync(path.join(root, "i18n/languages.json"), "utf8"));
const glossary = JSON.parse(fs.readFileSync(path.join(root, "i18n/glossary.json"), "utf8"));
function loadCatalogs() {
  const window = { navigator: { languages: ["en"] }, owLang: {} };
  const ctx = vm.createContext({ window, navigator: window.navigator, localStorage: { getItem: () => null, setItem() {} }, document: { documentElement: { setAttribute() {}, lang: "" }, querySelectorAll: () => [] } });
  for (const f of fs.readdirSync(path.join(root, "ui/lang"))) vm.runInContext(fs.readFileSync(path.join(root, "ui/lang", f), "utf8"), ctx);
  vm.runInContext(fs.readFileSync(path.join(root, "ui/i18n.js"), "utf8"), ctx);
  return window;
}
test("the visible language set and order match languages.json", () => {
  const w = loadCatalogs();
  const want = langs.languages.filter(l => l.visible).sort((a, b) => a.order - b.order).map(l => l.code);
  const got = w.i18n.MENU.map(l => l.code);
  assert.deepEqual([...got], want);
  for (const l of langs.languages) assert.ok(l.code === "zh" || l.code === "en" || w.owLang[l.code], "catalog for " + l.code);
});
test("strings that use a core word use the glossary term in every language", () => {
  const w = loadCatalogs();
  const cat = c => (c === "zh" || c === "en" ? w.i18n.STRINGS[c] : (w.owLang[c] && w.owLang[c].main) || {});
  const zh = cat("zh"), bad = [];
  for (const [key, text] of Object.entries(zh)) {
    if (typeof text !== "string") continue;
    for (const [term, per] of Object.entries(glossary.terms)) {
      if (!text.includes(per.zh)) continue;
      for (const l of langs.languages) {
        if (l.code === "zh" || !l.visible) continue;
        const other = cat(l.code)[key];
        if (typeof other === "string" && !other.toLowerCase().includes(String(per[l.code]).toLowerCase())) bad.push(l.code + " " + key + " (" + term + ": " + per[l.code] + ")");
      }
    }
  }
  assert.deepEqual(bad.slice(0, 400), [], bad.length + " strings miss the glossary term");
});
