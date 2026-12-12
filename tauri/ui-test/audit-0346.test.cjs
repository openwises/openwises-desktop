'use strict';
// 0.3.46 audit: Desktop-only cleanup, one option per 本机操作 mode, no relay wording, short
// files hint, reset-key explanation behind ?, one name per place (我的席位).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const UI = path.join(__dirname, '..', 'ui');
const read = f => fs.readFileSync(path.join(UI, f), 'utf8');
const I = require(path.join(UI, 'i18n.js'));
const LANGS = ['de', 'es', 'fr', 'id', 'vi', 'th', 'lo'];
const cat = c => (c === 'zh' || c === 'en' ? I.STRINGS[c] : require(path.join(UI, 'lang', c + '.js')).main);

test('hidden IDE / manual key / host-key trust UI is gone', () => {
  const html = read('index.html'), js = read('app.js');
  for (const id of ['open-vscode', 'd-key', 'd-create-key', 'd-open-register', 'd-trust', 'd-fps', 'd-forget']) {
    assert.ok(!html.includes('id="' + id + '"'), 'index.html ' + id);
    assert.ok(!js.includes("$('" + id + "')"), 'app.js ' + id);
  }
  assert.ok(!js.includes('vscode_open') && !js.includes('key_create'));
});

test('确认方式 lists each mode once (no separate 默认 entry duplicating 看可以，动要问)', () => {
  const js = read('app.js');
  const m = js.match(/\$\('s-desk-mode'\)[^\n]*/);
  assert.ok(m);
  assert.ok(m[0].includes("['look', 'ask', 'auto']") && !m[0].includes("['', "), m[0].slice(0, 200));
});

test('the consent sheet never mentions relays; the strings are gone in every language', () => {
  assert.ok(!read('app.js').includes('desk.relay'));
  for (const c of ['zh', 'en', ...LANGS]) { assert.equal(cat(c)['desk.relay'], undefined, c); assert.equal(cat(c)['desk.relayOwn'], undefined, c); }
});

test('files hint is one short line: drag ≤100 MB, larger with Upload', () => {
  assert.equal(cat('zh')['files.hint'], '拖放 ≤100 MB；更大用「上传」');
  for (const c of ['en', ...LANGS]) { const h = cat(c)['files.hint']; assert.ok(h.includes('100') && h.length <= 60, c + ': ' + h); }
});

test('Settings → 高级: one line, the when/what behind a ?', () => {
  const html = read('index.html');
  assert.ok(html.includes('id="s-reset-tip"'));
  assert.ok(read('app.js').includes("$('s-reset-tip').append(window.helpTip("));
});

test('one name per place: 我的席位, no 我的订阅 / 订阅与账单 / 我的节点', () => {
  const zh = Object.values(cat('zh')).filter(v => typeof v === 'string').join('\n');
  for (const w of ['我的订阅', '订阅与账单', '我的节点']) assert.ok(!zh.includes(w), w);
  const en = Object.values(cat('en')).filter(v => typeof v === 'string').join('\n');
  for (const w of ['My subscriptions', 'Subscriptions and billing', 'My nodes']) assert.ok(!en.includes(w), w);
  assert.equal(cat('zh')['nav.mine'], '我的席位');
  for (const c of LANGS) assert.equal(cat(c)['nav.mine'], cat(c)['tree.title'], c);
});
