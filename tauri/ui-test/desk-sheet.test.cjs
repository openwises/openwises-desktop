const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { makeWindow, walk } = require('./helpers/window.cjs');

// 0.3.31 本机操作 consent sheet: 开启 stays disabled (and grey) until 我同意 is ticked.
test('desk consent: 开启 is disabled and grey until 我同意 is ticked', () => {
  const w = makeWindow(), { ctx } = w;
  ctx.ow = { invoke: async () => null, listen() {}, message: e => String(e) };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => 'claude', init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  ctx.document.body = new (require('./helpers/window.cjs').Element)('body');
  w.load('app.js');
  Object.assign(ctx.owApp.state, { subs: [{ id: 'sco_1', node: { instance_id: 'i1' } }], sharer: null });
  const sheet = ctx.owDesk.sheet({ session: 's1', subId: 'sco_1' });
  const on = walk(sheet).find(x => x.id === 'desk-on');
  const agree = walk(sheet).find(x => x.id === 'desk-agree');
  assert.ok(on && agree);
  assert.equal(on.disabled, true, 'disabled before consent');
  agree.checked = true; agree.listeners.change();
  assert.equal(on.disabled, false, 'enabled after 我同意');
  agree.checked = false; agree.listeners.change();
  assert.equal(on.disabled, true);
  const modes = walk(sheet).filter(x => x.tagName === 'input' && x.type === 'radio');
  assert.equal(modes.find(x => x.checked).value, 'look', '0.3.43 default 看可以，动要问');
  assert.deepEqual(modes.map(x => x.value), ['look', 'ask', 'auto']);
  const css = fs.readFileSync(path.join(__dirname, '../ui/style.css'), 'utf8');
  assert.match(css, /\.primary:disabled[^{]*\{[^}]*background:#e4e6ea/, 'a disabled primary button is grey, not yellow');
});
