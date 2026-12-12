const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk, Element } = require('./helpers/window.cjs');

// 0.3.38: 本机操作 turns on only when the permissions it needs are granted (macOS Screen
// Recording + Accessibility). Missing: a checklist with 去设置 per item; all ✓ -> on by itself.
function setup(perms) {
  const w = makeWindow(), { ctx } = w, calls = [];
  ctx.ow = { invoke: async (c, a) => { calls.push([c, a]); if (c === 'desk_perms') return perms(); if (c === 'desk_enable') return { mcp_config: '/run/ow-desk/conv1.json', attached: true }; return null; }, listen() {}, message: e => String(e) };
  const tab = { kind: 'claude', session: 'conv1', subId: 'sco_1' };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => 'claude', activeTab: () => tab, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  ctx.document.body = new Element('body');
  w.load('app.js');
  Object.assign(ctx.owApp.state, { subs: [{ id: 'sco_1', node: { instance_id: 'i1' } }], sharer: null });
  ctx.localStorage.setItem('ow.desk.consent', '1');
  const names = () => calls.map(c => c[0]);
  return { w, ctx, calls, names };
}
const tick = () => new Promise(r => setImmediate(r));
const sheetOf = ctx => walk(ctx.document.body).find(x => x.id === 'desk-perm');

test('desk permission gate: ✗ + 去设置 and the toggle stays grey; all ✓ -> it turns on by itself', async () => {
  let p = { screen: true, accessibility: false, elevated_note: false, needs_restart: false };
  const { w, ctx, calls, names } = setup(() => p);
  ctx.owDesk.render();
  ctx.owDesk.click(); await tick(); await tick();
  const sheet = sheetOf(ctx);
  assert.ok(sheet, 'the checklist opens');
  const rows = walk(sheet).filter(x => x.tagName === 'li');
  assert.equal(rows.map(r => r.className).join(','), 'ok,no');
  assert.ok(rows[0].textContent.includes('✓') && rows[1].textContent.includes('✗') && rows[1].textContent.includes(ctx.i18n.t('desk.perm.ax')));
  const go = walk(sheet).find(x => x.className === 'desk-perm-go');
  assert.equal(go.dataset.kind, 'accessibility');
  go.listeners.click(); await tick();
  assert.equal(JSON.stringify(calls.find(c => c[0] === 'desk_open_perm')), JSON.stringify(['desk_open_perm', { kind: 'accessibility' }]));
  assert.ok(!names().includes('desk_enable'), 'not on while a permission is missing');
  assert.ok(!ctx.owApp.state.desk.on.conv1, 'grey dot');
  // the user comes back with it allowed (window focus re-checks at once)
  p = { ...p, accessibility: true };
  w.callbacks.focus(); await tick(); await tick(); await tick();
  assert.ok(names().includes('desk_enable'));
  assert.equal(ctx.owApp.state.desk.on.conv1, 'look', 'green dot');
});

test('desk permission gate: Screen Recording allowed but not seen yet -> 重新打开', async () => {
  const { ctx, names } = setup(() => ({ screen: false, accessibility: true, elevated_note: false, needs_restart: true }));
  ctx.owDesk.click(); await tick(); await tick();
  const re = walk(sheetOf(ctx)).find(x => x.id === 'desk-reopen');
  assert.ok(re, 'one-click reopen');
  re.listeners.click(); await tick();
  assert.ok(names().includes('desk_restart'));
  assert.ok(!names().includes('desk_enable'));
});

test('desk permission gate: Windows has nothing to grant (no checklist)', async () => {
  const { ctx, names } = setup(() => ({ screen: null, accessibility: null, elevated_note: true, needs_restart: false }));
  ctx.owDesk.click(); await tick(); await tick(); await tick();
  assert.equal(sheetOf(ctx), undefined);
  assert.ok(names().includes('desk_enable'));
});
