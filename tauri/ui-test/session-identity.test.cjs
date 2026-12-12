const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));

function setup(saved) {
  const w = makeWindow();
  if (saved) w.saved.set('ow.sessions.v1', JSON.stringify(saved));
  w.ctx.ow = { invoke: async cmd => (cmd === 'agent_sessions_get' ? null : null), listen() {}, message: e => e.message };
  w.ctx.terminals = { sessionRunning: () => false, open: async () => {}, focusSession: () => false };
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  w.ctx.sessionsView.init(root, { connected: () => true, agent: () => 'claude', projects: () => [], projectId: () => null, models: () => [], savedModel: () => '', nodeName: () => '河内 · 越南', modelLabel: m => m.replace(/^claude\//, ''), selectNode: async () => {} });
  w.ctx.sessionsView.show('sco_a');
  return { ...w, root };
}

test('every conversation gets a stable number, colour and a human name on row and tab', async () => {
  const w = setup();
  const a = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: '河内 · 越南', agent: 'claude', model: 'claude/claude-opus-5-5', projectId: 'p1', projectLabel: 'Downloads' });
  const b = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: '河内 · 越南', agent: 'codex', model: '', projectId: null, projectLabel: '' });
  assert.equal(a.no, 1); assert.equal(b.no, 2);
  assert.notEqual(a.color, b.color);
  const m = w.ctx.sessionsView.meta(a.id);
  assert.equal(m.title, 'Claude chat 1');
  assert.equal(m.sub, 'Downloads · claude-opus-5-5', 'folder and model are secondary (0.3.29: the node is the tree group)');
  assert.equal(w.ctx.sessionsView.meta(b.id).title, 'Codex chat 1');
  const row = walk(w.root).find(x => x.dataset && x.dataset.session === a.id);
  assert.ok(row.className.includes('c' + a.color));
  assert.ok(row.textContent.includes('Claude chat 1'));
});

test('numbers survive a restart, are never reused, and old sessions are numbered by creation', async () => {
  const w = setup([{ id: 'x2', subId: 'sco_a', agent: 'codex', created: 20 }, { id: 'x1', subId: 'sco_a', agent: 'claude', created: 10 }]);
  const list = w.ctx.sessionsView.list();
  assert.equal(list.find(s => s.id === 'x1').no, 1);
  assert.equal(list.find(s => s.id === 'x2').no, 2);
  const c = await w.ctx.sessionsView.startNew({ subId: 'sco_a', agent: 'claude' });
  assert.equal(c.no, 3);
  // remove #3 and create another: #4, not #3 again
  const saved = JSON.parse(w.saved.get('ow.sessions.v1'));
  w.saved.set('ow.sessions.v1', JSON.stringify(saved.filter(s => s.id !== c.id)));
  const again = setup(JSON.parse(w.saved.get('ow.sessions.v1')));
  again.saved.set('ow.sessionNo.v1', w.saved.get('ow.sessionNo.v1'));
  const d = await again.ctx.sessionsView.startNew({ subId: 'sco_a', agent: 'claude' });
  assert.equal(d.no, 4);
});
