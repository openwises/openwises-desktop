const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));
function setup(cloud) {
  const w = makeWindow(), calls = [], opened = [];
  let running = new Set();
  w.ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]);
    if (cmd === 'agent_sessions_get') return cloud || null;
    if (cmd === 'agent_session_probe') return '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a';
    return null; }, message: e => e.message };
  w.ctx.terminals = { open: async (...a) => { opened.push(a); running.add(a[4] && a[4].session); }, sessionRunning: id => running.has(id), focusSession: () => false };
  w.ctx.prompt = () => 'Renamed'; w.ctx.confirm = () => true;
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  w.ctx.sessionsView.init(root, { agent: () => 'codex', connected: () => true, nodeName: () => 'Hanoi', projectId: () => 'p1',
    projects: () => [{ id: null, label: 'Whole workspace' }, { id: 'p1', label: 'Downloads' }], models: () => [{ id: 'codex/gpt-6.2-sol', label: 'gpt-6.2-sol' }],
    savedModel: () => 'codex/gpt-6.2-sol', modelLabel: id => id.replace(/^codex\//, ''), selectNode: async () => {} });
  w.ctx.sessionsView.show('sco_a');
  return { ...w, root, calls, opened, running };
}
test('new session starts at once with the last-used agent, folder and model, then records the conversation id', async () => {
  const w = setup();
  assert.ok(w.ctx.sessionsView.newConversation(), '新对话 (sidebar top / Cmd/Ctrl+N) starts a conversation');
  await flush(); await flush();
  assert.ok(!walk(w.root).some(x => x.className === 'session-new'), 'no form');
  assert.equal(w.opened.length, 1);
  const [agent, node, model, project, opts] = w.opened[0];
  assert.equal(agent, 'codex'); assert.equal(node, 'Hanoi'); assert.equal(model, 'codex/gpt-6.2-sol'); assert.equal(project, 'p1'); assert.equal(opts.resume, '');
  const s = w.ctx.sessionsView.list()[0];
  await w.ctx.sessionsView.probe(s, 1);
  assert.equal(w.ctx.sessionsView.list()[0].convId, '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a');
  assert.ok(walk(w.root).some(x => x.className === 'node-count' && x.textContent === '1' && x.title === 'Running 1'), 'running count on the node row');
  assert.ok(JSON.parse(w.saved.get('ow.sessions.v1'))[0].convId, 'kept on this computer');
});
test('reopening an old session resumes its conversation id in its own root; many roots at once', async () => {
  const w = setup();
  const a = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  const b = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'codex', model: '', projectId: 'p1', projectLabel: 'Downloads' });
  assert.equal(w.opened[0][3], null); assert.equal(w.opened[1][3], 'p1');
  a.convId = '6c1f0a3e-1111-4222-8333-944455556666'; w.running.clear();
  await w.ctx.sessionsView.open(a);
  assert.equal(w.opened[2][0], 'claude'); assert.equal(w.opened[2][4].resume, '6c1f0a3e-1111-4222-8333-944455556666');
  w.running.clear();
  await w.ctx.sessionsView.open(b);
  assert.equal(w.opened[3][4].resume, '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a', 'a started session without an id reads it from the node before reopening');
});
test('filter chips, archive and the encrypted cloud copy', async () => {
  const cloud = { v: 1, groups: ['Work'], sessions: [{ id: 'c1', subId: 'sco_a', agent: 'codex', model: '', projectId: null, name: 'From my laptop', group: 'Work', archived: false, created: 1, updated: Date.now() }] };
  const w = setup(cloud);
  await flush(); await flush();
  assert.ok(w.root.textContent.includes('From my laptop'), 'sessions from another computer come back from the cloud workspace');
  await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  assert.ok(!walk(w.root).some(x => x.tagName === 'input'), 'no search box for a short list');
  // 0.3.37: a funnel (筛选) menu replaces the chips
  const funnel = walk(w.root).find(x => String(x.className || '').includes('tree-filter'));
  assert.ok(funnel && funnel.title === 'Filter');
  funnel.listeners.click({ stopPropagation() {} });
  const chips = walk(w.root).filter(x => x.dataset && x.dataset.filter).map(x => x.textContent);
  assert.deepEqual(chips, ['✓ All', 'Claude', 'Codex'], 'filter menu 全部 | Claude | Codex');
  walk(w.root).find(x => x.dataset && x.dataset.filter === 'codex').listeners.click();
  assert.ok(w.root.textContent.includes('From my laptop')); assert.ok(!w.root.textContent.includes('Claude chat 1'));
  walk(w.root).find(x => String(x.className || '').includes('tree-filter')).listeners.click({ stopPropagation() {} });
  walk(w.root).find(x => x.dataset && x.dataset.filter === 'all').listeners.click();
  assert.ok(w.root.textContent.includes('Claude chat 1'));
  const s = w.ctx.sessionsView.list().find(x => x.id === 'c1');
  const row = walk(w.root).find(x => x.dataset && x.dataset.session === 'c1');
  const more = walk(row).find(x => x.className === 'session-more');
  assert.equal(more.textContent, '⋯', 'a hover ⋯ button, not a select');
  assert.ok(!walk(w.root).some(x => x.tagName === 'select' && x.className === 'session-menu'));
  more.listeners.click({ stopPropagation() {} });
  const archive = walk(row).find(x => x.dataset && x.dataset.action === 'archive');
  archive.listeners.click();
  assert.equal(s.archived, true);
  assert.ok(w.root.textContent.includes('Archived · 1'));
  await new Promise(r => setTimeout(r, 0));
});

test('node avatar emoji is not shown in rows; the country code badge is', async () => {
  const w = setup();
  await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: '🐸 河内 · 越南', agent: 'codex', model: '', projectId: null });
  assert.ok(!w.root.textContent.includes('🐸'));
  assert.ok(w.root.textContent.includes('河内 · 越南'));
});

test('one tab per conversation: a running tab is focused, a finished one replaced, a double click opens once', async () => {
  const w = setup();
  const s = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  assert.equal(w.opened.length, 1);
  let focused = 0, dropped = [];
  w.ctx.terminals.focusSession = id => { if (w.running.has(id)) { focused++; return true; } return false; };
  w.ctx.terminals.dropEnded = id => dropped.push(id);
  await w.ctx.sessionsView.open(s);
  assert.equal(w.opened.length, 1, 'a running conversation is focused, not opened again');
  assert.equal(focused, 1);
  w.running.clear(); // the agent ended; its tab is still in the strip
  await Promise.all([w.ctx.sessionsView.open(s), w.ctx.sessionsView.open(s)]);
  assert.equal(w.opened.length, 2, 'two quick clicks open one tab');
  assert.deepEqual(dropped, [s.id], 'the ended tab is closed before the conversation reopens');
});
test('tab close and session list stay in sync (0.3.19)', async () => {
  const w = setup();
  const closed = [];
  w.ctx.terminals.closeSession = id => { closed.push(id); w.running.delete(id); return true; };
  const s = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  w.ctx.sessionsView.render();
  assert.ok(walk(w.root).some(x => x.className === 'node-count' && x.textContent === '1'));
  // The tab was closed in the tab bar: the list no longer shows it as running.
  w.running.delete(s.id);
  w.ctx.sessionsView.onTab({ type: 'close', session: s.id });
  assert.ok(!walk(w.root).some(x => x.className === 'node-count'), 'closed tab is no longer active in the list');
  // Removing a running conversation from the list closes its tab.
  w.running.add(s.id);
  const item = walk(w.root).find(x => x.className === 'session-more');
  assert.ok(item, 'session menu button');
  item.listeners.click({ stopPropagation() {} });
  const rm = walk(w.root).find(x => x.tagName === 'button' && x.dataset && x.dataset.action === 'remove');
  assert.ok(rm, 'Remove in the menu');
  await rm.listeners.click({ stopPropagation() {} });
  assert.deepEqual(closed, [s.id]);
  assert.equal(w.ctx.sessionsView.list().length, 0);
});

test('model labels are never raw ids (0.3.20)', async () => {
  const w = setup();
  w.ctx.owPrettyModel = id => ({ 'claude/claude-opus-5-5': 'Opus 5.5', 'claude-sonnet-5': 'Sonnet 5' })[id] || id;
  await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: 'claude/claude-opus-5-5', projectId: null });
  w.ctx.sessionsView.render();
  const texts = walk(w.root).map(x => (x.textContent || '') + ' ' + ((x.title) || '')).filter(Boolean);
  assert.ok(texts.some(x => x.includes('Opus 5.5')), 'pretty label shown (row tooltip)');
  assert.ok(!texts.some(x => /(^|[\s·])claude-/.test(x)), 'no raw claude- id in the list');
});

test('sessions can be deleted from the row (0.3.20): never-started at once, running asks first; tabs follow', async () => {
  const w = setup();
  const closed = [];
  w.ctx.terminals.closeSession = id => { closed.push(id); w.running.delete(id); return true; };
  let asked = 0; w.ctx.confirm = () => { asked++; return true; };
  // A stale, never-started conversation (like a leftover #1): one click.
  const s1 = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  s1.started = 0; s1.convId = null; w.running.delete(s1.id);
  w.ctx.sessionsView.render();
  walk(w.root).find(x => x.dataset && x.dataset.sessionDelete === s1.id).listeners.click({ stopPropagation() {} });
  assert.equal(asked, 0, 'no question for a conversation that never started');
  assert.ok(!w.ctx.sessionsView.list().some(x => x.id === s1.id));
  // A running one: asks, closes its tab, leaves the list.
  const s2 = await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: null });
  w.ctx.sessionsView.render();
  walk(w.root).find(x => x.dataset && x.dataset.sessionDelete === s2.id).listeners.click({ stopPropagation() {} });
  assert.equal(asked, 1);
  assert.deepEqual(closed.slice(-1), [s2.id]);
  assert.equal(w.ctx.sessionsView.list().length, 0);
});

// 0.3.30: node -> conversations; one group per NODE, seat label only with >1 seat on it.
function setupNodes(seats, extra = {}) {
  const w = makeWindow(), opened = [], started = [];
  w.ctx.ow = { invoke: async () => null, message: e => e.message };
  w.ctx.terminals = { open: async (...a) => { opened.push(a); }, sessionRunning: () => false, focusSession: () => false };
  w.ctx.prompt = () => null; w.ctx.confirm = () => true;
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  const info = id => { const x = seats.find(v => v.id === id); if (!x) return null; const n = seats.filter(v => v.node === x.node); return { key: x.node, label: x.label, online: x.online !== false, seats: n.length, usable: true, seatName: x.seat }; };
  w.ctx.sessionsView.init(root, { agent: () => 'claude', connected: () => true, nodeName: () => 'Hanoi', projectId: () => null, projects: () => [], models: () => [], savedModel: () => '',
    modelLabel: id => id, selectNode: async () => {}, nodeOf: info,
    nodes: () => [...new Set(seats.map(x => x.node))].map(k => info(seats.find(x => x.node === k).id)),
    startOn: (key, kind) => started.push([key, kind]), ...extra });
  w.ctx.sessionsView.show(seats[0].id);
  return { ...w, root, opened, started };
}
test('two seats on one node: one group, grey seat labels; two nodes: two groups, no labels', async () => {
  const one = setupNodes([{ id: 'sA', node: 'i:3', label: '河内 #3', seat: 'Max A' }, { id: 'sB', node: 'i:3', label: '河内 #3', seat: 'Max B' }]);
  await one.ctx.sessionsView.startNew({ subId: 'sA', nodeName: 'x', agent: 'claude' });
  await one.ctx.sessionsView.startNew({ subId: 'sB', nodeName: 'x', agent: 'codex' });
  await one.ctx.sessionsView.startNew({ subId: 'sB', nodeName: 'x', agent: 'shell' });
  one.ctx.sessionsView.render();
  const groups = walk(one.root).filter(x => x.className && x.className.split(' ')[0] === 'node-group');
  assert.equal(groups.length, 1, 'one group per node');
  assert.ok(groups[0].textContent.includes('河内 #3'));
  const seatsShown = walk(one.root).filter(x => x.className === 'session-seat').map(x => x.textContent);
  assert.deepEqual(seatsShown.sort(), ['Max A', 'Max B', 'Max B']);
  const names = walk(one.root).filter(x => x.tagName === 'strong').map(x => x.textContent);
  assert.ok(names.includes('Claude chat 1') && names.includes('Codex chat 1') && names.includes('Terminal 1'), names.join('|'));
  const icons = walk(one.root).filter(x => x.className && x.className.startsWith('kind-icon')).map(x => x.textContent);
  assert.deepEqual(icons.sort(), ['>_', 'C', 'X']);
  // 0.3.42: ＋ on the node row starts Claude at once; the small ▾ next to it keeps Codex / 终端.
  const add = walk(one.root).find(x => x.className === 'node-add');
  add.listeners.click({ stopPropagation() {} });
  assert.deepEqual(one.started, [['i:3', 'claude']]);
  walk(one.root).find(x => x.className === 'node-add-more').listeners.click({ stopPropagation() {} });
  const kinds = walk(one.root).filter(x => x.dataset && x.dataset.kind).map(x => x.dataset.kind);
  assert.deepEqual(kinds, ['claude', 'codex', 'shell']);
  walk(one.root).find(x => x.dataset && x.dataset.kind === 'shell').listeners.click({ stopPropagation() {} });
  assert.deepEqual(one.started, [['i:3', 'claude'], ['i:3', 'shell']]);
  const two = setupNodes([{ id: 'sA', node: 'i:3', label: '河内 #3', seat: 'Max A' }, { id: 'sB', node: 'i:7', label: '东京 #7', seat: 'Max B', online: false }]);
  await two.ctx.sessionsView.startNew({ subId: 'sA', nodeName: 'x', agent: 'claude' });
  await two.ctx.sessionsView.startNew({ subId: 'sB', nodeName: 'x', agent: 'claude' });
  two.ctx.sessionsView.render();
  const g2 = walk(two.root).filter(x => x.className && x.className.split(' ')[0] === 'node-group');
  assert.equal(g2.length, 2);
  assert.ok(g2[1].className.includes('offline') && g2[1].textContent.includes('Offline'), 'offline node is grey with 离线');
  assert.equal(walk(two.root).filter(x => x.className === 'session-seat').length, 0, 'no seat label with one seat per node');
});
test('titles are human, never raw keys; renameable', async () => {
  const w = setupNodes([{ id: 'sA', node: 'i:3', label: '河内 #3', seat: 'Max A' }]);
  const s = await w.ctx.sessionsView.startNew({ subId: 'sA', nodeName: 'x', agent: 'shell' });
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'Terminal 1');
  assert.equal(w.opened[0][0], 'shell'); assert.equal(w.opened[0][4].session, s.id);
  s.name = 'sessions.agent.shell · Whole workspace';
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'Terminal 1');
  w.ctx.prompt = () => { throw new Error('0.3.44: window.prompt never returns in the webview'); };
  w.ctx.sessionsView.render();
  // 0.3.44: ⋯ 重命名 opens an inline editor; Enter saves, Esc cancels, IME Enter never saves.
  const ev = (key, o) => Object.assign({ key, stopPropagation() {}, preventDefault() {} }, o || {});
  const edit = () => walk(w.root).find(x => x.className === 'conv-rename-input');
  walk(w.root).find(x => x.className === 'session-more').listeners.click({ stopPropagation() {} });
  walk(w.root).find(x => x.dataset && x.dataset.action === 'rename').listeners.click();
  edit().value = 'Build log'; edit().listeners.keydown(ev('Enter', { isComposing: true }));
  assert.ok(edit(), 'IME Enter keeps the editor'); edit().listeners.keydown(ev('Enter'));
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'Build log'); assert.ok(!edit());
  const strong = walk(w.root).find(x => x.className === 'session-text');
  strong.listeners.dblclick(ev('')); edit().value = 'nope'; edit().listeners.keydown(ev('Escape'));
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'Build log', 'Esc cancels');
  walk(w.root).find(x => x.className === 'session-text').listeners.dblclick(ev('')); edit().value = 'y'.repeat(45); edit().listeners.keydown(ev('Enter'));
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'y'.repeat(40), '40 characters at most');
  walk(w.root).find(x => x.className === 'session-text').listeners.dblclick(ev('')); edit().value = '  '; edit().listeners.keydown(ev('Enter'));
  assert.equal(w.ctx.sessionsView.meta(s.id).title, 'Terminal 1', 'empty restores the default name');
});
