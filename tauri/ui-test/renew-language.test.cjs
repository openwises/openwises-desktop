const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { makeWindow, walk } = require('./helpers/window.cjs');
const CJK = /[　-〿㐀-鿿＀-￯]/;
const day = 86400, now = () => Math.floor(Date.now() / 1000);
function sub(lang, extra = {}) {
  const zh = lang === 'zh';
  return Object.assign({ id: 'sco_1', node: { name: zh ? '🐶 河内 · 越南' : '🐶 Hanoi · Vietnam', host: 'node.example' },
    plan: { name: zh ? '专业版' : 'Pro', name_zh: '专业版', name_en: 'Pro', price_label: zh ? '$1.00/月' : '$1.00/month' }, status: 'active',
    status_label: zh ? '有效' : 'Active', state: 'ok', usable: true, period_end: now() + 60 * day,
    renewal: { auto_renew: true, reason: '', label: '' },
    lifecycle: { state: 'active', renew_url: 'https://openwises.com/network/visit/node.example?intent=renew' },
    links: { subscriptions: 'https://openwises.com/account/subscriptions' } }, extra);
}
function appWindow(invoke = async () => null) {
  const w = makeWindow(), { ctx } = w;
  ctx.ow = { invoke: async (cmd, args) => { const v = await invoke(cmd, args); return cmd === 'set_lang' && v == null ? args.lang : v; }, listen() {}, message: e => String(e.message || e) };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => null, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  w.load('app.js');
  const s = ctx.owApp.state;
  Object.assign(s, { signedIn: true, subs: [sub('en')], subsLang: 'en', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
  return { ...w, s };
}
const renewButton = w => walk(w.doc.getElementById('subs')).find(x => x.className === 'small sub-renew');

test('renewal button: 恢复续费 when cancelled, 重新购买 for an expired order, 续费 when ending soon, 续费管理 otherwise', async () => {
  const calls = [], w = appWindow(async (cmd, args) => { calls.push([cmd, args]); });
  const cases = [
    [{}, 'Manage renewal ↗', '/account/subscriptions'],
    [{ renewal: { auto_renew: false, reason: 'buyer' } }, 'Resume renewal ↗', '/account/subscriptions'],
    // An expired order: 订单已过期 · 重新购买 ↗ (0.3.14).
    [{ usable: false, lifecycle: { state: 'expired', renew_url: 'https://openwises.com/network/visit/node.example?intent=renew' } }, 'Buy again ↗', '/network/visit/node.example'],
    [{ renewal: { auto_renew: false, reason: 'failed' }, period_end: now() + 3 * day }, 'Renew ↗', '/network/visit/node.example'],
    [{ renewal: { auto_renew: false, reason: 'buyer' }, period_end: now() + 3 * day }, 'Resume renewal ↗', '/account/subscriptions'],
  ];
  for (const [extra, label, pathname] of cases) {
    w.s.subs = [sub('en', extra)]; w.ctx.owApp.renderAll();
    const b = renewButton(w); assert.equal(b.textContent, label, JSON.stringify(extra));
    calls.length = 0; await b.listeners.click();
    assert.equal(calls[0][0], 'open_link'); const u = new URL(calls[0][1].url);
    assert.equal(u.pathname, pathname); assert.equal(u.searchParams.get('lang'), 'en');
  }
  w.ctx.i18n.set('zh'); w.s.subs = [sub('zh', { renewal: { auto_renew: false, reason: 'buyer' } })]; w.s.subsLang = 'zh'; w.ctx.owApp.renderAll();
  assert.equal(renewButton(w).textContent, '恢复续费 ↗');
  w.s.subs = [sub('zh', { usable: false })]; w.ctx.owApp.renderAll();
  assert.equal(renewButton(w).textContent, '续费 ↗');
});

test('every string exists in both languages and English strings contain no Chinese', () => {
  const { STRINGS } = makeWindow().ctx.i18n;
  assert.deepEqual(Object.keys(STRINGS.zh).sort(), Object.keys(STRINGS.en).sort());
  const bad = Object.entries(STRINGS.en).filter(([, v]) => CJK.test(v));
  assert.deepEqual(bad, []);
  const html = fs.readFileSync(path.join(__dirname, '../ui/index.html'), 'utf8');
  for (const m of html.matchAll(/data-i18n(?:-aria|-title)?="([^"]+)"/g)) assert.ok(m[1] in STRINGS.en, m[1]);
});

test('walking every view in English shows no Chinese, and in Chinese no English server labels', async () => {
  const lang = { v: 'en' };
  const nodes = l => ({ nodes: [{ name: l === 'zh' ? '河内' : 'Hanoi', host: 'node.example', city: l === 'zh' ? '河内' : 'Hanoi', country_name: l === 'zh' ? '越南' : 'Vietnam',
    online: true, seats: { used: 1, total: 3 }, buyable: true, plans: [{ name: 'Pro', price_label: l === 'zh' ? '$1.00/月' : '$1.00/month', buy_url: 'https://openwises.com/x' }] }] });
  const w = appWindow(async (cmd, args) => {
    if (cmd === 'set_lang') { lang.v = args.lang; return args.lang; }
    if (cmd === 'subscriptions_list') return [sub(lang.v, { renewal: { auto_renew: false, reason: 'buyer' } })];
    if (cmd === 'nodes_list') return nodes(lang.v);
    return null;
  });
  w.ctx.i18n.set('zh'); w.s.subs = [sub('zh')]; w.s.subsLang = 'zh'; w.s.nodes = nodes('zh'); w.s.nodesLang = 'zh';
  w.s.me = { email: 'a@example.com' }; w.s.info = { version: '0.2.13' };
  const text = () => [...w.nodes.values()].map(n => n.textContent + ' ' + (n.title || '')).join('\n');
  for (const target of ['en', 'zh', 'en']) {
    await w.ctx.owApp.setLang(target, true);
    for (const view of ['mine', 'browse', 'settings']) { w.ctx.owApp.go(view); w.ctx.owApp.renderAll(); }
    const all = text();
    if (target === 'en') {
      const lines = all.split('\n').filter(x => CJK.test(x.replace(/中文/g, '')));
      assert.deepEqual(lines, [], 'Chinese text left after switching to English');
      assert.ok(all.includes('Hanoi · Vietnam') && all.includes('Active') && all.includes('Resume renewal') && all.includes('Pro'));
    } else {
      for (const en of ['Hanoi', 'Vietnam', 'Active', '/month', 'Resume renewal', 'Renewal cancelled']) assert.ok(!all.includes(en), en);
      assert.ok(all.includes('河内 · 越南') && all.includes('有效') && all.includes('专业版'));
    }
  }
});

test('an active seat never shows a stale payment notice; an expired order says so', async () => {
  const w = appWindow(async () => null);
  w.ctx.i18n.set('zh');
  w.s.subs = [sub('zh', { usable: true, status_label: '付款页已过期' })]; w.s.subsLang = 'zh'; w.ctx.owApp.renderAll();
  assert.ok(!w.doc.getElementById('subs').textContent.includes('付款页已过期'));
  assert.ok(w.doc.getElementById('subs').textContent.includes('有效'));
  w.s.subs = [sub('zh', { usable: false, status_label: '付款页已过期', lifecycle: { state: 'expired', renew_url: 'https://openwises.com/network/visit/node.example?intent=renew' } })]; w.ctx.owApp.renderAll();
  assert.ok(w.doc.getElementById('subs').textContent.includes('订单已过期') && w.doc.getElementById('subs').textContent.includes('重新购买 ↗'));
});
