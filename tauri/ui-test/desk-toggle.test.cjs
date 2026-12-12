const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk, Element } = require('./helpers/window.cjs');

// 0.3.36: 本机操作 is a one-click toggle on every Claude tab; the consent sheet shows only the
// very first time on this device; on/off call desk_enable / desk_disable; no menu.
function setup() {
  const w = makeWindow(), { ctx } = w, calls = [];
  ctx.ow = { invoke: async (c, a) => { calls.push(c); if (c === 'desk_enable') return { mcp_config: '/run/ow-desk/conv1.json', attached: ctx.__attached !== false }; return null; }, listen() {}, message: e => String(e) };
  const tab = { kind: 'claude', session: 'conv1', subId: 'sco_1' };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => 'claude', activeTab: () => tab, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  ctx.document.body = new Element('body');
  w.load('app.js');
  Object.assign(ctx.owApp.state, { subs: [{ id: 'sco_1', node: { instance_id: 'i1' } }], sharer: null });
  const desk = calls2 => calls.filter(c => c === 'desk_enable' || c === 'desk_disable');
  return { w, ctx, calls: desk, tab };
}
const tick = () => new Promise(r => setImmediate(r));

test('desk toggle: sheet once, then each click turns it on or off', async () => {
  const { w, ctx, calls } = setup();
  const btn = w.doc.getElementById('desk-btn');
  const sheetOpen = () => walk(ctx.document.body).some(x => x.id === 'desk-sheet');
  ctx.owDesk.render();
  assert.equal(btn.hidden, false, 'shown on a Claude tab');
  assert.ok(!ctx.owApp.state.desk.on.conv1, 'grey dot when off');
  // first click: the consent sheet, nothing enabled yet
  ctx.owDesk.click(); await tick();
  assert.equal(sheetOpen(), true);
  assert.deepEqual(calls(), []);
  const sheet = walk(ctx.document.body).find(x => x.id === 'desk-sheet');
  const agree = walk(sheet).find(x => x.id === 'desk-agree'), on = walk(sheet).find(x => x.id === 'desk-on');
  agree.checked = true; agree.listeners.change(); on.listeners.click(); await tick(); await tick();
  assert.deepEqual(calls(), ['desk_enable']);
  assert.equal(ctx.owApp.state.desk.on.conv1, 'look', 'green dot when on (0.3.43 default 看可以，动要问)');
  assert.equal(ctx.localStorage.getItem('ow.desk.consent'), '1', 'consent remembered on this device');
  // off with one click, no menu
  ctx.owDesk.click(); await tick(); await tick();
  assert.deepEqual(calls(), ['desk_enable', 'desk_disable']);
  assert.ok(!ctx.owApp.state.desk.on.conv1);
  // on again: no sheet the second time
  ctx.document.body.children.length = 0;
  ctx.owDesk.click(); await tick(); await tick();
  assert.equal(sheetOpen(), false, 'the sheet shows only once');
  assert.deepEqual(calls(), ['desk_enable', 'desk_disable', 'desk_enable']);
});

test('desk toggle: hidden on Codex and shell tabs', () => {
  const { w, ctx, tab } = setup();
  for (const kind of ['codex', 'shell']) { tab.kind = kind; ctx.owDesk.render(); assert.equal(w.doc.getElementById('desk-btn').hidden, true, kind); }
});

test('desk toggle (0.3.38 P0): a tab without the attachment is NEVER restarted; on applies to the next new conversation', async () => {
  const { ctx, calls } = setup();
  ctx.__attached = false;
  ctx.localStorage.setItem('ow.desk.consent', '1');
  let toast = '';
  ctx.convBar = { toast: m => { toast = m; } };
  ctx.owDesk.click(); await tick(); await tick(); await tick();
  assert.deepEqual(calls(), ['desk_enable', 'desk_disable']);
  assert.ok(!ctx.owApp.state.desk.on.conv1);
  assert.ok(toast.length > 10, 'one line says it applies to the next new conversation');
  assert.equal(ctx.terminals.switchDesk, undefined, 'no restart path exists');
  assert.equal(ctx.owApp.state.desk.next, 'look');
});

test('desk toggle (0.3.56 P0): shown on a Claude tab via tab.key even if session is absent', async () => {
  const { w, ctx, calls, tab } = setup();
  tab.session = null; tab.key = 'tabkey1';
  ctx.localStorage.setItem('ow.desk.consent', '1');
  ctx.owDesk.render();
  assert.equal(w.doc.getElementById('desk-btn').hidden, false, 'shown on Claude tab even without session');
  ctx.owDesk.click(); await tick(); await tick();
  assert.deepEqual(calls(), ['desk_enable']);
  assert.equal(ctx.owApp.state.desk.on.tabkey1, 'look');
});
