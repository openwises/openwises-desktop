const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow } = require('./helpers/window.cjs');

// 0.3.33: the top-left node chip uses the sidebar's public label; ⌂ only for the user's own node;
// no separate country badge when the label already starts with the country code.
test('home chip: public label, no duplicate country badge, ⌂ only for own node', () => {
  const w = makeWindow(), { ctx } = w;
  ctx.ow = { invoke: async () => null, listen() {}, message: e => String(e) };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => null, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  w.load('app.js');
  Object.assign(ctx.owApp.state, { subsLang: 'en' });
  const old = { id: 's1', node: { name: 'Hanoi', node_no: 3, country: 'VN' } };
  const live = { id: 's2', node: { name: 'VN Hanoi #3', node_no: 3, country: 'VN' } };
  const a = ctx.owHomeChip(old, false), b = ctx.owHomeChip(live, true);
  assert.equal(a.label, 'VN Hanoi #3', 'older centre: CC prefixed, number added');
  assert.equal(a.cc, '', 'no separate VN badge');
  assert.equal(a.home, false, 'no ⌂ on a node the user does not own');
  assert.equal(b.label, 'VN Hanoi #3', 'centre -18 label used as is');
  assert.equal(b.home, true);
});
