'use strict';
// 0.3.15: vi / id / th / lo. Every English key (window, chat, node host) must exist in
// each language with the same {placeholders}, TABs and ↗ link marks; no Chinese text.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const UI = path.join(__dirname, '..', 'ui');
const I = require(path.join(UI, 'i18n.js'));
function grab(file, start) {
  const s = fs.readFileSync(path.join(UI, file), 'utf8');
  const a = s.indexOf(start) + start.length, b = s.indexOf('\n  };', a) + 4;
  return Function('return (' + s.slice(a, b).trim().replace(/;$/, '') + ')')();
}
const EN = { main: I.STRINGS.en, chat: grab('chat/chat.js', 'const STR = ').en, nodehost: grab('node-host.js', 'const S = ').en };
function flat(o, p = '', r = {}) { for (const [k, v] of Object.entries(o || {})) { if (v && typeof v === 'object') flat(v, p + k + '.', r); else r[p + k] = v; } return r; }
const marks = s => [(String(s).match(/\{\w+\}/g) || []).sort().join(','), (String(s).match(/\t/g) || []).length, String(s).includes('↗')].join('|');

for (const code of ['vi', 'fr', 'de', 'es', 'id', 'th', 'lo']) {
  test(code + ': complete, same placeholders, no Chinese', () => {
    const L = require(path.join(UI, 'lang', code + '.js'));
    for (const sec of Object.keys(EN)) {
      const en = flat(EN[sec]), x = flat(L[sec]);
      const missing = Object.keys(en).filter(k => !(k in x) || (String(en[k]).trim() && !String(x[k]).trim()));
      assert.deepEqual(missing, [], code + '.' + sec + ' missing keys');
      const bad = Object.keys(en).filter(k => marks(en[k]) !== marks(x[k]));
      assert.deepEqual(bad, [], code + '.' + sec + ' placeholder / TAB / ↗ mismatch');
      const cjk = Object.keys(x).filter(k => /[㐀-鿿]/.test(String(x[k])));
      assert.deepEqual(cjk, [], code + '.' + sec + ' contains Chinese');
    }
    if (code === 'lo') assert.ok(!/[฀-๿]/.test(JSON.stringify(L)), 'Lao text has no Thai letters');
  });
}
test('the language menu: owner order, own names, one dropdown; Thai and Lao hidden', () => {
  assert.deepEqual(I.MENU.map(l => l.label), ['English', '中文', 'Tiếng Việt', 'Français', 'Deutsch', 'Español', 'Bahasa Indonesia', 'ไทย']);
  const html = fs.readFileSync(path.join(UI, 'index.html'), 'utf8');
  assert.ok(html.includes('id="side-lang"') && html.includes('id="s-lang"'), 'switch in the sidebar and in Settings');
  assert.deepEqual(I.MENU.map(l => l.code.toUpperCase()), ['EN', 'ZH', 'VI', 'FR', 'DE', 'ES', 'ID', 'TH']);
  for (const l of ['vi', 'fr', 'de', 'es', 'id', 'th']) assert.ok(html.includes('src="lang/' + l + '.js"'), 'script lang/' + l + '.js');
  assert.ok(!html.includes('src="lang/lo.js"')); assert.ok(fs.existsSync(path.join(UI, 'lang', 'lo.js')), 'Lao file kept');
  assert.equal(I.pick(['vi-VN']), 'vi'); assert.equal(I.pick(['id-ID']), 'id'); assert.equal(I.pick(['in']), 'id'); assert.equal(I.pick(['ms-MY']), 'id');
  assert.equal(I.pick(['fr-FR']), 'fr'); assert.equal(I.pick(['fr-CA']), 'fr'); assert.equal(I.pick(['de-AT']), 'de'); assert.equal(I.pick(['es-MX']), 'es'); assert.equal(I.pick(['es-419']), 'es');
  assert.equal(I.pick(['th-TH']), 'th'); assert.equal(I.pick(['lo-LA']), 'en', 'Lao hidden until confirmed');
  for (const z of ['zh', 'zh-Hans', 'zh-CN', 'zh-SG', 'zh-TW', 'zh-HK', 'zh_Hant_TW']) assert.equal(I.pick([z]), 'zh', z);
});
test('first launch: the OS preferred-languages list in order; English when nothing fits, never Chinese', () => {
  assert.equal(I.pick(['ja-JP', 'lo-LA', 'de-DE', 'zh-CN']), 'de', 'first supported entry wins (Lao hidden), not the first entry');
  assert.equal(I.pick(['pt-BR', 'en-GB', 'zh-CN']), 'en');
  assert.equal(I.pick(['ja-JP', 'ko-KR']), 'en');
  assert.equal(I.pick([]), 'en'); assert.equal(I.pick(undefined), 'en'); assert.equal(I.pick(['']), 'en');
  assert.equal(I.pick('vi'), 'vi', 'a single locale string works too');
});
test('each glossary is marked machine-reviewed', () => {
  for (const code of ['vi', 'fr', 'de', 'es', 'id', 'th', 'lo']) {
    const g = fs.readFileSync(path.join(__dirname, '..', '..', 'docs', 'i18n', 'glossary-' + code + '.md'), 'utf8');
    assert.match(g.split('\n')[0], /machine-reviewed/);
  }
});
test('switching to a new language takes effect at once (no restart)', () => {
  global.owLang = global.owLang || {};
  for (const code of ['vi', 'fr', 'de', 'es', 'id', 'th', 'lo']) global.owLang[code] = require(path.join(UI, 'lang', code + '.js'));
  const doc = global.document;
  global.document = { documentElement: { lang: '' }, querySelectorAll: () => [] };
  try {
    I.set('fr'); assert.equal(I.lang, 'fr'); assert.equal(I.t('nav.settings'), global.owLang.fr.main['nav.settings']); assert.equal(global.document.documentElement.lang, 'fr-FR');
    I.set('de'); assert.equal(I.locale(), 'de-DE');
    I.set('th'); assert.equal(I.lang, 'th'); assert.equal(I.locale(), 'th-TH');
    I.set('lo'); assert.equal(I.lang, 'en', 'a hidden language falls back to English');
    I.set('xx'); assert.equal(I.lang, 'en');
  } finally { global.document = doc; }
});
