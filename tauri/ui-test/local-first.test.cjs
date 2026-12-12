'use strict';
// 0.3.58 local-first: Desktop works on folders on this computer; the cloud workspace is an
// opt-in switch (off by default, on by itself once for users who already have cloud data).
const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));
const folder = (id, extra = {}) => ({ id, workspaceId: 'sco_a', mode: 'live', localPath: '/Users/alice/Projects/' + id, remotePath: '/home/owtest/workspace/.ow-live/' + id, status: null, ...extra });
const byClass = (root, c) => walk(root).filter(x => typeof x.className === 'string' && x.className.split(' ').includes(c));
const btn = (root, text) => walk(root).find(x => x.tagName === 'button' && x.textContent === text);

test('cloud switch: off by default; on by itself once for cloud data; never off by itself; the user choice wins', () => {
  const w = makeWindow(); w.load('cloud-mode.js');
  const C = w.ctx.owCloud;
  assert.equal(C.on(), false, 'local-first is the default');
  assert.equal(C.auto({ sessions: [{ id: 's1', projectId: 'p', convId: 'x' }, { id: 's2', projectId: null, scratch: true, convId: 'y' }], folders: [folder('a')] }), false, 'local folders and scratch chats are not cloud data');
  assert.equal(w.saved.get('ow.cloudWs'), '0');
  assert.equal(C.auto({ sessions: [{ id: 's3', projectId: null, convId: 'z' }], folders: [] }), true, 'a chat that ran in the whole workspace turns it on');
  assert.equal(C.autoOn(), true);
  assert.equal(C.auto({ sessions: [], folders: [] }), true, 'never turned off by itself');
  const w2 = makeWindow(); w2.load('cloud-mode.js');
  assert.equal(w2.ctx.owCloud.auto({ sessions: [], folders: [folder('b', { mode: 'sync' })] }), true, 'a folder synced to the cloud turns it on');
  const w3 = makeWindow(); w3.load('cloud-mode.js');
  w3.ctx.owCloud.set(false, true);
  assert.equal(w3.ctx.owCloud.auto({ sessions: [{ id: 's', projectId: null, started: 5 }], folders: [] }), false, 'the user turned it off: stays off');
});

async function bar(options = {}) {
  const w = makeWindow(), calls = [];
  w.load('cloud-mode.js');
  if (options.cloud) w.ctx.owCloud.set(true, true);
  const list = options.folders || [folder('site')];
  w.ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]);
    if (cmd === 'sync_list') return list;
    if (cmd === 'trash_list') return [{ id: 't1', name: 'old', time: 1 }];
    if (cmd === 'workspace_hygiene') return null;
    if (cmd === 'sync_choose') return folder('new');
    if (cmd === 'sync_live_start') return null;
    return null; }, listen: () => {}, message: e => e.message };
  w.load('sync-view.js'); w.load('project-view.js'); w.load('help-tip.js'); w.load('encryption.js'); w.load('conv-bar.js');
  const barEl = w.doc.getElementById('conv-bar'), pop = w.doc.getElementById('conv-pop'), dialog = w.doc.getElementById('proj-dialog'), toast = w.doc.getElementById('toast');
  toast.hidden = true; dialog.hidden = true; pop.hidden = true;
  w.ctx.syncView.init(w.doc.createElement('div')); w.ctx.syncView.show('sco_a', true);
  w.ctx.projectView.init(w.doc.createElement('div'), {}); w.ctx.projectView.show('sco_a', true);
  w.ctx.sessionsView = { meta: () => null, find: id => (options.sessions || {})[id] || null };
  w.ctx.convBar.init({ bar: barEl, pop, dialog, toast, subId: () => 'sco_a', connected: () => true, workspace: () => '/home/owtest/workspace', activeTab: () => options.tab || null, pick: async () => {} });
  await flush();
  w.ctx.convBar.render();
  return { ...w, bar: barEl, pop, calls };
}

test('folder panel, cloud off: first row 「＋ 选本机文件夹」, no whole workspace, no 最近删除, no sync box', async () => {
  const w = await bar({ folders: [folder('site'), folder('big', { mode: 'local' })] });
  assert.equal(byClass(w.bar, 'conv-pick')[0].textContent, 'No folder▾', 'a new chat without a folder is not the cloud workspace');
  w.ctx.convBar.togglePop(true); await flush(); await flush();
  const list = byClass(w.pop, 'cp-list')[0];
  const first = list.children.find(x => typeof x === 'object' && x.tagName === 'button');
  assert.equal(first.textContent, '+ Choose a local folder…');
  assert.ok(list.children.indexOf(first) <= 1, 'the add button is the first row (after the title)');
  assert.ok(!w.pop.textContent.includes('Whole workspace'), 'no whole workspace row');
  assert.ok(w.pop.textContent.includes('An empty temporary folder on the node'));
  assert.ok(!w.calls.some(c => c[0] === 'trash_list' || c[0] === 'workspace_hygiene'), '最近删除 is not loaded');
  assert.ok(!walk(w.pop).some(x => x.dataset && x.dataset.syncToggle), 'no 同步到云端 box');
});

test('folder panel, cloud on: the whole workspace row and 最近删除 are back', async () => {
  const w = await bar({ cloud: true });
  assert.equal(byClass(w.bar, 'conv-pick')[0].textContent, 'Whole workspace▾');
  w.ctx.convBar.togglePop(true); await flush(); await flush();
  assert.ok(w.pop.textContent.includes('Whole workspace'));
  assert.ok(w.calls.some(c => c[0] === 'trash_list'));
  assert.ok(w.pop.textContent.includes('Recently deleted'), w.pop.textContent.slice(0, 400));
});

test('a 0.3.58 chat without a folder is named 「未选文件夹」 even with the cloud on; an old whole-workspace chat keeps its name', async () => {
  const w = await bar({ cloud: true, tab: { key: 'k', session: 's1', projectId: null, addedDirs: [] }, sessions: { s1: { id: 's1', scratch: true } } });
  assert.equal(byClass(w.bar, 'conv-pick')[0].textContent, 'No folder▾');
  const v = await bar({ tab: { key: 'k', session: 's2', projectId: null, addedDirs: [] }, sessions: { s2: { id: 's2' } } });
  assert.equal(byClass(v.bar, 'conv-pick')[0].textContent, 'Whole workspace▾');
});

function sessions(options = {}) {
  const w = makeWindow(), calls = [], opened = [];
  w.doc.body = w.doc.createElement('body'); w.doc.addEventListener = () => {}; w.doc.removeEventListener = () => {};
  w.load('cloud-mode.js');
  if (options.cloud) w.ctx.owCloud.set(true, true);
  if (options.last) w.saved.set('ow.lastLocal.sco_a', options.last);
  w.ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]); return cmd === 'agent_session_probe' ? null : null; }, message: e => e.message };
  w.ctx.terminals = { open: async (...a) => { opened.push(a); }, sessionRunning: () => false, focusSession: () => false };
  w.ctx.syncView = { ensureLive: async () => true };
  w.ctx.convBar = { pickLocal: async () => ({ id: 'p9', localPath: '/Users/alice/Projects/fresh' }) };
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  w.ctx.sessionsView.init(root, { agent: () => 'claude', connected: () => true, nodeName: () => 'Hanoi', projectId: () => null, newFolder: () => null,
    projects: () => [{ id: null, label: 'Whole workspace' }, { id: 'p1', label: 'website' }, { id: 'p9', label: 'fresh' }], models: () => [], savedModel: () => '', modelLabel: id => id, selectNode: async () => {}, perm: () => 'default', permDefault: () => 'default' });
  w.ctx.sessionsView.show('sco_a');
  return { ...w, root, calls, opened, sheet: () => byClass(w.doc.body, 'nc-sheet')[0] };
}
const opt = (w, k) => walk(w.sheet()).find(x => x.dataset && x.dataset.nc === k);

test('＋新对话 asks for a local folder first; the last local folder is one click', async () => {
  const w = sessions({ last: 'p1' });
  assert.ok(w.ctx.sessionsView.newConversation());
  assert.ok(w.sheet(), 'the folder sheet opens; nothing starts yet');
  assert.equal(w.opened.length, 0);
  assert.deepEqual(walk(w.sheet()).filter(x => x.dataset && x.dataset.nc).map(x => x.dataset.nc), ['last', 'pick', 'none'], 'no cloud workspace option while the cloud is off');
  assert.equal(opt(w, 'last').textContent, 'Last folder: website');
  assert.ok(String(opt(w, 'last').className).includes('primary'));
  await opt(w, 'last').listeners.click(); await flush();
  assert.equal(w.opened.length, 1);
  assert.equal(w.opened[0][3], 'p1', 'the conversation starts in the local folder');
  assert.equal(w.ctx.sessionsView.list()[0].scratch, undefined);
  assert.equal(w.ctx.sessionsView.folderSheet(), false, 'the sheet closed');
});

test('another local folder, or no folder = an empty scratch folder (never ~/workspace)', async () => {
  const w = sessions();
  w.ctx.sessionsView.newConversation();
  assert.equal(opt(w, 'last'), undefined, 'no last folder yet');
  await opt(w, 'pick').listeners.click(); await flush(); await flush();
  assert.equal(w.opened[0][3], 'p9');
  assert.equal(w.saved.get('ow.lastLocal.sco_a'), 'p9', 'remembered as the last local folder');
  w.ctx.sessionsView.newConversation();
  await opt(w, 'none').listeners.click(); await flush();
  const s = w.ctx.sessionsView.list().find(x => !x.projectId);
  assert.equal(s.scratch, true);
  assert.equal(w.opened[1][3], null);
  s.started = 100;
  await w.ctx.sessionsView.probe(s, 1);
  const probe = w.calls.find(c => c[0] === 'agent_session_probe');
  assert.equal(probe[1].scratch, s.id, 'the conversation id is looked up in its scratch folder');
});

test('with 「云端工作区」 on the sheet also offers the whole workspace', async () => {
  const w = sessions({ cloud: true });
  w.ctx.sessionsView.newConversation();
  assert.ok(opt(w, 'ws'));
  await opt(w, 'ws').listeners.click(); await flush();
  assert.equal(w.ctx.sessionsView.list()[0].scratch, false, 'runs in the whole workspace as before');
});

test('sync list: 本机优先 only; 仅云端 / 实时同步到云端 are advanced and need the cloud switch', async () => {
  for (const cloud of [false, true]) {
    const w = await bar({ cloud });
    const host = w.doc.createElement('div');
    w.ctx.syncView.init(host); w.ctx.syncView.show('sco_a', true); await flush();
    const sel = walk(host).filter(x => x.tagName === 'select');
    assert.equal(sel.length, cloud ? 1 : 0, 'cloud ' + cloud);
    assert.equal(host.textContent.includes('Cloud: '), cloud);
    if (cloud) assert.ok(host.textContent.includes('Advanced'));
  }
});

test('files panel: the local folder by default (read only, no node calls); the node copy is advanced', async () => {
  const w = makeWindow(), calls = [];
  w.load('cloud-mode.js');
  w.ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]);
    if (cmd === 'local_list') return { path: args.path || '', root: '/Users/alice/Projects/site', entries: [{ name: 'src', dir: true, size: 0, mtime: 1 }, { name: 'README.md', dir: false, size: 12, mtime: 1 }], capped: false };
    if (cmd === 'files_list') return { path: '', entries: [{ name: 'node-copy.txt', dir: false, size: 1, mtime: 1 }] };
    if (cmd === 'sync_file_states') return [];
    return null; }, listen: () => {}, message: e => e.message };
  w.ctx.cleanupView = { init() {}, show() {} };
  w.load('help-tip.js'); w.load('files-view.js');
  const root = w.doc.createElement('div');
  w.ctx.filesView.init(root);
  w.ctx.filesView.show('sco_a', true, 'p1', 'site', 'true'); await flush(); await flush();
  assert.ok(root.textContent.includes('README.md') && root.textContent.includes('src/'), root.textContent);
  assert.ok(root.textContent.includes('This computer (original)'));
  assert.ok(!calls.some(c => c[0] === 'files_list'), 'nothing is read from the node');
  assert.ok(!root.textContent.includes('Clean up duplicates'));
  await btn(root, 'Temporary copy on the node (advanced)').onclick(); await flush(); await flush();
  assert.ok(calls.some(c => c[0] === 'files_list'), 'the advanced view lists the node copy');
  assert.ok(root.textContent.includes('node-copy.txt'));
  // A chat without a folder: one line and 「＋ 选本机文件夹」.
  w.ctx.filesView.show('sco_a', true, null, '', ''); await flush();
  assert.ok(root.textContent.includes('This chat has no folder on your computer.'));
  assert.ok(!root.textContent.includes('Clean up duplicates'), 'no cleanup without the cloud');
});

test('0.3.61 switching: the last click wins; an earlier slow open never takes the screen', async () => {
  const w = makeWindow(), opened = [], focused = [];
  w.doc.body = w.doc.createElement('body'); w.doc.addEventListener = () => {}; w.doc.removeEventListener = () => {};
  let release = null, visible = null;
  const running = new Set(['s3']);
  w.ctx.ow = { invoke: async () => null, message: e => e.message };
  w.ctx.terminals = {
    open: async (...a) => { const o = a[4] || {}; opened.push({ session: o.session, focus: () => (!o.focusOk || o.focusOk()) }); await new Promise(r => { release = r; }); },
    sessionRunning: id => running.has(id), focusSession: id => { if (!running.has(id)) return false; focused.push(id); visible = id; return true; },
    visibleTab: () => (visible ? { session: visible } : null),
  };
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  w.ctx.sessionsView.init(root, { agent: () => 'claude', connected: () => true, nodeName: () => 'Hanoi', projectId: () => null, newFolder: () => null,
    projects: () => [], models: () => [], savedModel: () => '', modelLabel: x => x, selectNode: async () => {}, perm: () => 'default', permDefault: () => 'default' });
  w.ctx.sessionsView.show('sco_a');
  const mk = id => { const x = w.ctx.sessionsView.merge({ v: 1, sessions: [{ id, subId: 'sco_a', agent: 'claude', model: '', projectId: 'p1', name: id, created: 1, updated: 1 }] }); return w.ctx.sessionsView.find(id); };
  const s1 = mk('s1'), s2 = mk('s2'), s3 = mk('s3');
  w.ctx.sessionsView.choose(s2); await flush();          // slow: a terminal has to start
  assert.equal(opened.length, 1);
  w.ctx.sessionsView.choose(s3); await flush();          // already running: shown at once
  assert.equal(focused[focused.length - 1], 's3');
  const row = id => walk(root).find(x => x.dataset && x.dataset.session === id);
  assert.ok(String(row('s3').className).includes('active') && !String(row('s2').className).includes('active'), 'the last click is highlighted at once');
  assert.equal(opened[0].focus(), false, 'the earlier open (s2) may not take the screen');
  release(); await flush(); await flush();
  w.ctx.sessionsView.choose(s1); await flush();
  assert.equal(opened[1].session, 's1');
  assert.equal(opened[1].focus(), true, 'the latest click starts in front');
});

test('0.3.61 colours: each conversation keeps its own colour; neighbours differ; the row and its tab match; the selected row stands out', async () => {
  const w = makeWindow();
  w.doc.body = w.doc.createElement('body'); w.doc.addEventListener = () => {}; w.doc.removeEventListener = () => {};
  w.ctx.ow = { invoke: async () => null, message: e => e.message };
  let visible = null;
  w.ctx.terminals = { open: async () => {}, sessionRunning: () => true, focusSession: id => { visible = id; return true; }, visibleTab: () => (visible ? { session: visible } : null) };
  w.load('sessions-view.js');
  const root = w.doc.createElement('div');
  w.ctx.sessionsView.init(root, { agent: () => 'claude', connected: () => true, nodeName: () => 'Hanoi', projectId: () => null, newFolder: () => null,
    projects: () => [], models: () => [], savedModel: () => '', modelLabel: x => x, selectNode: async () => {}, perm: () => 'default', permDefault: () => 'default' });
  w.ctx.sessionsView.show('sco_a');
  const list = [];
  for (let i = 0; i < 9; i++) list.push(await w.ctx.sessionsView.startNew({ subId: 'sco_a', nodeName: 'Hanoi', agent: 'claude', model: '', projectId: 'p1' }));
  const colors = list.map(s => w.ctx.sessionsView.meta(s.id).color);
  for (let i = 1; i < colors.length; i++) assert.notEqual(colors[i], colors[i - 1], 'neighbours differ');
  assert.equal(new Set(colors.slice(0, 8)).size, 8, '8 distinguishable colours');
  w.ctx.sessionsView.choose(list[2]); await flush();
  const rows = walk(root).filter(x => x.dataset && x.dataset.session);
  const row = id => rows.find(x => x.dataset.session === id);
  const tabsCss = require('node:fs').readFileSync(require('node:path').join(__dirname, '../ui/terminals.js'), 'utf8');
  assert.ok(/b\.className \+= ' c' \+ colorOf\(tab\)/.test(tabsCss) && /meta\(tab\.session\)/.test(tabsCss), 'a tab takes its conversation colour class');
  for (const s of list) assert.ok(String(row(s.id).className).includes(' c' + w.ctx.sessionsView.meta(s.id).color), 'row colour class');
  assert.ok(String(row(list[2].id).className).includes('active') && rows.filter(x => String(x.className).includes('active')).length === 1, 'exactly the selected row is marked');
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../ui/design-system.css'), 'utf8');
  assert.ok(/session-item\.active[^{]*\{background:var\(--ds-accent\);color:var\(--ds-accent-ink\)/.test(css), 'the selected row: solid accent with its ink colour');
});

test('0.3.62 folder chip: the path tail and the folder name are one path (no gap, no space between them)', async () => {
  const w = await bar({ cloud: true, tab: { key: 'k', session: 's1', projectId: 'site', addedDirs: [] }, sessions: { s1: { id: 's1' } }, folders: [folder('site')] });
  const pick = byClass(w.bar, 'conv-pick')[0], label = byClass(pick, 'conv-label')[0];
  assert.ok(label, 'one label element holds path and name');
  const parts = label.children.filter(x => typeof x === 'object');
  assert.equal(parts.length, 2);
  assert.equal(parts[0].className, 'conv-path'); assert.equal(parts[1].tagName, 'strong');
  assert.ok(parts[0].textContent.endsWith('/') && !/\s$/.test(parts[0].textContent) && !/^\s/.test(parts[1].textContent), 'no space at the join');
  assert.equal(label.textContent, '…/alice/Projects/site');
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../ui/design-system.css'), 'utf8');
  assert.ok(/\.conv-pick \.conv-label\{[^}]*gap:0/.test(css), 'no flex gap inside the label');
});

test('0.3.63 同步到云端: one click ticks it and redraws during the save keep it ticked; a failed save reverts with one line', async () => {
  for (const fails of [false, true]) {
    let release = null;
    const w = await bar({ folders: [folder('site')], tab: { key: 'k', projectId: 'site', addedDirs: [] } });
    w.ctx.terminals = { inFolder: () => [] };
    { const keep = w.ctx.ow; w.ctx.__TAURI__ = {}; w.load('bridge.js'); w.ctx.ow.message = w.ctx.ow.message.bind(null); const msg = w.ctx.ow.message; w.ctx.ow = keep; keep.message = msg; } // the real message mapping
    const orig = w.ctx.ow.invoke;
    w.ctx.ow.invoke = async (cmd, args) => {
      if (cmd === 'sync_set_mode') { await new Promise((res, rej) => { release = () => (fails ? rej(Object.assign(new Error('x'), { code: 'BAD_MODE', message: 'not a live folder' })) : res()); }); return { ...folder('site'), mode: args.mode }; }
      return orig(cmd, args);
    };
    w.ctx.convBar.togglePop(true); await flush();
    const box = () => walk(w.pop).find(x => x.dataset && x.dataset.cloudSync === 'site');
    const cb = box(); cb.checked = true; const p = cb.listeners.change(); await flush();
    for (let i = 0; i < 5; i++) { w.ctx.convBar.render(); await flush(); assert.equal(box().checked, true, 'redraw ' + i + ' keeps the click'); }
    release(); await p; await flush();
    if (!fails) assert.equal(box().checked, true, 'saved: stays ticked');
    else {
      assert.equal(box().checked, false, 'failed: reverted');
      assert.ok(!w.pop.textContent.includes('not a live folder'), 'never the raw engine text');
    }
  }
});
