"use strict";
// Short copy (「字越少越精准越好」). Main-window strings stay short: zh at most 60
// characters, en at most 140, and no other language more than 2.2x its English string.
// Only genuine long help, consent or legal text may go on an ALLOW list, each with a reason.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs"), path = require("node:path"), vm = require("node:vm");
const root = path.join(__dirname, "..");
const ZH_MAX = 60, EN_MAX = 140, RATIO = 2.2;

// Long text that must stay whole.
const ALLOW = {
  "settings.resetWhen": "help text: lists every case for resetting the key, and when not to",
  "settings.resetWhat": "help text: every effect of a key reset (backup, re-registration, offline window)",
  "settings.resetKeyConfirm": "confirmation dialog: full consequences plus the step to take afterwards",
  "project.bigConfirm": "confirmation dialog: size, slow first sync and the exclusions; mostly placeholders and folder names",
  "enc.q.which": "? tooltip: the full default list of encrypted file patterns",
  "enc.q.how": "? tooltip: the cipher, key storage and recovery warning",
  "enc.rc.note": "0.3.65 recovery code warning: the only way back, shown once, never leaves the computer, we cannot recover it",
  "enc.rc.tip": "? tooltip (0.3.65): how the recovery code protects the key and how a new computer uses it",
  "enc.rc.ask": "confirmation dialog (0.3.65): the folder name and the permanent-loss consequence",
};
// Labels whose natural word in another language is longer than 2.2x a 2-6 letter English word.
const RATIO_ALLOW = {
  "browse.buy": "one-word button (fr Acheter, es Comprar)",
  "conv.undo": "one-word button (de Rückgängig)",
  "conv.syncNow": "button name quoted by sync.fix.* strings; must stay identical",
  "conv.synced": "one-word status (de Synchronisiert)",
  "badge.synced": "one-word status (de Synchronisiert)",
  "diag.onShort": "On: two letters in English",
  "diag.offShort": "Off: three letters in English",
  "nodes.all": "All: three letters in English (th)",
  "sessions.f.all": "All: three letters in English (th)",
  "settings.help": "Help: four letters in English (th, lo)",
  "nodehost.on": "On: two letters in English",
};

function loadCatalogs() {
  const window = { navigator: { languages: ["en"] }, owLang: {} };
  const ctx = vm.createContext({ window, navigator: window.navigator, localStorage: { getItem: () => null, setItem() {} }, document: { documentElement: { setAttribute() {}, lang: "" }, querySelectorAll: () => [] } });
  for (const f of fs.readdirSync(path.join(root, "ui/lang"))) vm.runInContext(fs.readFileSync(path.join(root, "ui/lang", f), "utf8"), ctx);
  vm.runInContext(fs.readFileSync(path.join(root, "ui/i18n.js"), "utf8"), ctx);
  return window;
}
function grab(file, start) {
  const s = fs.readFileSync(path.join(root, "ui", file), "utf8");
  const a = s.indexOf(start) + start.length, b = s.indexOf("\n  };", a) + 4;
  return Function("return (" + s.slice(a, b).trim().replace(/;$/, "") + ")")();
}
const len = s => [...String(s)].length;

test("main zh strings are at most 60 characters and en at most 140 (ALLOW excepted)", () => {
  const w = loadCatalogs(), bad = [];
  for (const [k, v] of Object.entries(w.i18n.STRINGS.zh)) if (typeof v === "string" && len(v) > ZH_MAX && !(k in ALLOW)) bad.push("zh " + k + " (" + len(v) + ")");
  for (const [k, v] of Object.entries(w.i18n.STRINGS.en)) if (typeof v === "string" && len(v) > EN_MAX && !(k in ALLOW)) bad.push("en " + k + " (" + len(v) + ")");
  assert.deepEqual(bad, [], "shorten these strings (or add a reasoned ALLOW entry)");
});

test("no language is more than 2.2x the English string (main and node host)", () => {
  const w = loadCatalogs();
  const en = { main: w.i18n.STRINGS.en, nodehost: grab("node-host.js", "const S = ").en };
  const bad = [];
  for (const [code, cat] of Object.entries(w.owLang)) {
    for (const sec of Object.keys(en)) {
      for (const [k, v] of Object.entries((cat && cat[sec]) || {})) {
        const e = en[sec][k];
        if (typeof v !== "string" || typeof e !== "string" || !e.trim() || k in ALLOW || (sec === "main" ? k : sec + "." + k) in RATIO_ALLOW) continue;
        if (len(v) > RATIO * len(e)) bad.push(code + " " + sec + "." + k + " (" + len(v) + " vs en " + len(e) + ")");
      }
    }
  }
  assert.deepEqual(bad, [], "shorten these translations (or add a reasoned RATIO_ALLOW entry)");
});

test("every ALLOW entry is still needed and has a reason", () => {
  const w = loadCatalogs();
  for (const [k, why] of Object.entries(ALLOW)) {
    assert.ok(why && why.length > 10, k + " needs a reason");
    const zh = w.i18n.STRINGS.zh[k], en = w.i18n.STRINGS.en[k];
    assert.ok(typeof zh === "string", k + " is not a key any more");
    assert.ok(len(zh) > ZH_MAX || len(en) > EN_MAX, k + " is short now; remove it from ALLOW");
  }
  const nodehost = grab("node-host.js", "const S = ").en;
  for (const [k, why] of Object.entries(RATIO_ALLOW)) assert.ok(why && (k.startsWith("nodehost.") ? k.slice(9) in nodehost : k in w.i18n.STRINGS.en), k);
});
