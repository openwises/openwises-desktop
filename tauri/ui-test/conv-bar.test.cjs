const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');
const j = x => JSON.parse(JSON.stringify(x));
const flush = () => new Promise(r => setImmediate(r));
const NOW = Date.now();
const folder = (id, extra = {}) => ({ id, workspaceId: 'sco_a', mode: 'sync', localPath: '/Users/alice/Documents/clients/acme/website-redesign-2026/' + id, remotePath: '/home/owtest/workspace/' + id,
  status: { state: 'synced', lastSyncedAt: NOW, conflicts: [], error: null, large: [] }, ...extra });

const RC = 'OWR-AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG-HHHH-JJJJ';
async function setup(options = {}) {
  const w = makeWindow(), calls = [];
  if (options.confirm) w.ctx.confirm = options.confirm;
  const list = options.folders || [folder('site'), folder('api')];
  w.ctx.ow = {
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'sync_list') return list;
      if (cmd === 'trash_list') return options.trash || [];
      if (cmd === 'project_remove_info') return { name: 'site', cloudPath: '/home/owtest/workspace/site', cloud: 'ok', files: 12, bytes: 3 * 1024 * 1024, capped: false, online: true, ...(options.info || {}) };
      if (cmd === 'project_remove') return args.deleteCloud ? { id: 'site-20261121-010203', name: 'site', time: 1763686923 } : null;
      if (cmd === 'trash_restore') return 'site';
      if (cmd === 'sync_set_mode') return { ...(list.find(f => f.id === args.id) || list[0]), mode: args.mode };
      if (cmd === 'sync_choose' && options.choose) return options.choose();
      if (cmd === 'sync_choose') return { ...folder('new', { mode: 'local', status: null }), estimate: { files: 7, bytes: 2048, large: 0, capped: false } };
      if (cmd === 'crypt_prepare') return { code: RC, group: 3 };
      if (cmd === 'crypt_cancel') return null;
      if (cmd === 'crypt_enable') { if (args.confirm !== undefined && String(args.confirm).toUpperCase() !== 'CCCC') { const e = new Error('The group you typed does not match the code. Please look again.'); e.code = 'BAD_CONFIRM'; throw e; } return { ...list[0], encrypt: args.mode === 'keep' ? (list[0].encrypt || { mode: 'globs', globs: [] }) : { mode: args.mode, globs: args.globs || [] }, hasKey: true, recoveryState: 'saved' }; }
      if (cmd === 'crypt_import') { if (!/^owr/i.test(args.code)) { const e = new Error('That recovery code is not right. Check it and try again.'); e.code = 'BAD_CODE'; throw e; } return { ...list[0], encrypt: { mode: 'all', globs: [] }, hasKey: true, recoveryState: 'saved' }; }
      if (cmd === 'project_reveal' || cmd === 'sync_now') return list[0];
      throw new Error(cmd);
    }, listen: () => {}, message: e => e.message
  };
  w.load('sync-view.js'); w.load('project-view.js'); w.load('help-tip.js'); w.load('encryption.js'); w.load('conv-bar.js');
  const bar = w.doc.getElementById('conv-bar'), pop = w.doc.getElementById('conv-pop'), dialog = w.doc.getElementById('proj-dialog'), toast = w.doc.getElementById('toast');
  toast.hidden = true; dialog.hidden = true; pop.hidden = true;
  w.ctx.syncView.init(w.doc.createElement('div')); w.ctx.syncView.show('sco_a', true);
  w.ctx.projectView.init(w.doc.createElement('div'), {}); w.ctx.projectView.show('sco_a', true);
  w.ctx.sessionsView = { meta: id => id === 's1' ? { no: 1, color: 2, title: '#1 Claude · site', sub: 'Tokyo · node default' } : null };
  let tab = options.tab === undefined ? null : options.tab;
  const picks = [];
  w.ctx.convBar.init({ bar, pop, dialog, toast, subId: () => 'sco_a', connected: () => options.connected !== false, workspace: () => '/home/owtest/workspace',
    activeTab: () => tab, pick: async id => { picks.push(id); if (!tab) w.ctx.projectView.select(id); } });
  await flush();
  w.ctx.convBar.render();
  return { ...w, bar, pop, dialog, toast, calls, picks, setTab: v => { tab = v; } };
}
const byClass = (root, c) => walk(root).filter(x => typeof x.className === 'string' && x.className.split(' ').includes(c));
const btn = (root, text) => walk(root).find(x => x.tagName === 'button' && x.textContent === text);

test('no conversation: the picker names the whole workspace; folders list without a sync box (0.3.44: always live)', async () => {
  const w = await setup({ folders: [folder('site'), folder('draft', { mode: 'local', status: null })] });
  assert.equal(byClass(w.bar, 'conv-pick')[0].textContent, 'Whole workspace▾');
  assert.equal(byClass(w.bar, 'conv-chip').length, 0);
  w.ctx.convBar.togglePop(true);
  assert.equal(w.pop.hidden, false);
  assert.equal(byClass(w.pop, 'conv-pop-title')[0].textContent, 'Folder for new conversations');
  assert.equal(walk(w.pop).filter(x => x.dataset && x.dataset.syncToggle).length, 0);
  // 0.3.57: folders are per conversation: without a conversation no saved folder is listed
  // (other conversations' folders never show); a folder is added with + Open a local folder.
  assert.deepEqual(walk(w.pop).filter(x => x.className === 'conv-opt-main').map(x => x.dataset.folder), ['']);
});

test('a conversation in a folder: its name, the sync chip, and picking another folder goes through the conversation hook', async () => {
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  assert.equal(byClass(w.bar, 'conv-pick')[0].textContent, '…/acme/website-redesign-2026/site▾'); // path tail + name (0.3.15)
  assert.equal(byClass(w.bar, 'conv-chip')[0].textContent, 'Synced');
  w.ctx.convBar.togglePop(true);
  assert.equal(byClass(w.pop, 'conv-pop-title')[0].textContent, 'Folder for #1 Claude · site');
  // 0.3.57: only this conversation's folder is listed (api belongs to no conversation here).
  assert.deepEqual(walk(w.pop).filter(x => x.className === 'conv-opt-main').map(x => x.dataset.folder), ['', 'site']);
  await walk(w.pop).find(x => x.dataset && x.dataset.folder === 'site').listeners.click(); await flush();
  assert.equal(w.pop.hidden, false, 'the panel stays open: the chosen folder\'s files show below the list');
});

test('opening a local folder (0.3.44): added with live sync, no box to tick; a big one asks first', async () => {
  const w = await setup();
  w.ctx.convBar.togglePop(true);
  await btn(w.pop, '+ Choose a local folder…').listeners.click(); await flush();
  assert.deepEqual(j(w.calls.find(c => c[0] === 'sync_choose')[1]), { subId: 'sco_a', mode: 'live' });
  assert.equal(w.pop.hidden, false);
  assert.deepEqual(j(w.calls.filter(c => c[0] === 'sync_set_mode').map(c => c[1])), [{ id: 'new', mode: 'live' }]);
  assert.equal(walk(w.pop).filter(x => x.dataset && x.dataset.syncToggle).length, 0);
  // Above the size warning: one question first; declined = stays local (no upload).
  w.ctx.syncView.put({ ...j(w.ctx.syncView.list().find(f => f.id === 'new')), mode: 'local' }); w.ctx.syncView.warn('new', { files: 9000, bytes: 3 * 1024 * 1024 * 1024, capped: false });
  let asked = 0; w.ctx.confirm = () => { asked++; return false; };
  assert.equal(await w.ctx.syncView.ensureLive('new', { ask: true }), false); assert.equal(asked, 1);
  assert.equal(await w.ctx.syncView.ensureLive('new', {}), false); assert.equal(asked, 1, 'never asks without a user action');
  assert.equal(w.calls.filter(c => c[0] === 'sync_set_mode').length, 1);
});

test('one folder panel (0.3.41, 0.3.44 no sync box): list with 移除 per row, + open a folder, one 加密 row; no 文件与设置 button', async () => {
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  assert.equal(walk(w.bar).filter(x => x.id === 'conv-files').length, 0);
  w.ctx.convBar.togglePop(true);
  assert.equal(w.pop.hidden, false);
  assert.deepEqual(j(walk(w.pop).filter(x => x.dataset && x.dataset.rmFolder).map(x => [x.dataset.rmFolder, x.textContent])), [['site', 'Remove']]);
  assert.equal(walk(w.pop).filter(x => x.dataset && x.dataset.syncToggle).length, 0);
  assert.ok(btn(w.pop, '+ Choose a local folder…'));
  assert.equal(walk(w.pop).filter(x => x.dataset && x.dataset.encToggle !== undefined).length, 1);
  assert.equal(walk(w.pop).filter(x => x.dataset && (x.dataset.encPick || x.dataset.encAtCreate)).length, 0);
  assert.ok(w.calls.some(c => c[0] === 'trash_list'));
  w.ctx.convBar.togglePop(false);
  assert.equal(w.pop.hidden, true);
});

test('a home folder or a volume root is refused when opened (one line, nothing added)', async () => {
  const w = await setup();
  w.load('folder-rules.js');
  const orig = w.ctx.ow.invoke;
  w.ctx.ow.invoke = async (cmd, args) => cmd === 'sync_choose' ? { ...folder('home', { mode: 'local', status: null }), localPath: '/Users/alice' } : orig(cmd, args);
  w.ctx.convBar.togglePop(true);
  await btn(w.pop, '+ Choose a local folder…').listeners.click(); await flush();
  assert.ok(w.pop.textContent.includes('Pick a project folder, not your whole user folder'));
  assert.ok(!w.ctx.syncView.list().some(f => f.id === 'home'));
  assert.ok(w.calls.some(c => c[0] === 'project_remove' && c[1].id === 'home' && c[1].deleteCloud === false));
});

test('remove (0.3.40): one plain line, the cloud copy goes to the 30-day trash, local files are kept, undo restores', async () => {
  const w = await setup();
  const done = w.ctx.convBar.confirmRemove('site');
  await flush(); await flush();
  const box = byClass(w.dialog, 'pdlg-box')[0];
  assert.ok(!walk(box).some(x => x.dataset && x.dataset.deleteCloud), 'no checkbox to decide');
  assert.ok(box.textContent.includes('it no longer syncs; files on this computer stay as they are'), box.textContent);
  assert.ok(box.textContent.includes('Recently deleted for 30 days'), box.textContent);
  await btn(box, 'Remove').listeners.click();
  assert.equal(await done, true);
  assert.deepEqual(j(w.calls.find(c => c[0] === 'project_remove')[1]), { subId: 'sco_a', id: 'site', deleteCloud: true });
  assert.equal(w.toast.hidden, false);
  await btn(w.toast, 'Undo').listeners.click(); await flush();
  assert.deepEqual(j(w.calls.find(c => c[0] === 'trash_restore')[1]), { subId: 'sco_a', trashId: 'site-20261121-010203' });
});

for (const [cloud, why] of [['root', 'whole workspace'], ['shared', 'Another folder uses this cloud folder']]) {
  test('remove keeps the cloud copy (and says why) for ' + cloud, async () => {
    const w = await setup({ info: { cloud } });
    const done = w.ctx.convBar.confirmRemove('site');
    await flush(); await flush();
    const box = byClass(w.dialog, 'pdlg-box')[0];
    assert.ok(box.textContent.includes(why), box.textContent);
    assert.ok(box.textContent.includes('The cloud copy is kept.'), box.textContent);
    await btn(box, 'Remove').listeners.click();
    await done;
    assert.equal(w.calls.find(c => c[0] === 'project_remove')[1].deleteCloud, false);
  });
}

test('0.3.57: removing a folder a running conversation uses detaches it hot: no dialog, no restart, nothing removed', async () => {
  const w = await setup();
  const live = { key: 'k1', projectId: 'site', session: 's1', addedDirs: [] }; const dropped = [];
  w.ctx.terminals = Object.assign(w.ctx.terminals || {}, { inFolder: id => (id === 'site' && live.projectId === 'site') ? [{ key: 'k1', live: true, tab: live }] : [], dropDir: (t, id) => { dropped.push(id); return false; }, selectTab: () => {}, moveTo: () => {} });
  w.ctx.window.terminals = w.ctx.terminals;
  assert.equal(await w.ctx.convBar.confirmRemove('site'), true);
  assert.equal(byClass(w.dialog, 'pdlg-box').length, 0, 'no dialog');
  assert.equal(live.projectId, null, 'the conversation no longer has the folder');
  assert.ok(!w.calls.some(c => c[0] === 'project_remove'), 'the folder mapping and files stay');
  assert.ok(!w.calls.some(c => c[0] === 'sync_live_end'), 'no purge under a running agent');
});

test('files in a synced folder carry badges; files only on this computer are listed as 待上传', async () => {
  const w = makeWindow(), calls = [];
  w.ctx.syncView = { list: () => [folder('site')] };
  w.ctx.ow = { listen() {}, message: e => e.message, invoke: async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'files_list') return { path: '', entries: [{ name: 'a.rs', dir: false, size: 5 }, { name: 'cloud-new.md', dir: false, size: 1 }, { name: 'both.rs', dir: false, size: 1 }] };
    if (cmd === 'sync_file_states') return [{ name: 'a.rs', dir: false, state: 'synced', local: true }, { name: 'both.rs', dir: false, state: 'conflict', local: true },
      { name: 'new.txt', dir: false, state: 'upload', local: true }, { name: 'locked.db', dir: false, state: 'skipped', reason: 'busy', local: true }];
    throw new Error(cmd);
  } };
  w.load('files-view.js');
  const root = w.doc.createElement('div');
  w.ctx.filesView.init(root);
  w.ctx.filesView.show('sco_a', true, 'site', 'site');
  await flush(); await flush();
  assert.deepEqual(j(calls.find(c => c[0] === 'sync_file_states')[1]), { id: 'site', dir: '' });
  const badges = Object.fromEntries(walk(root).filter(x => x.dataset && x.dataset.state).map(b => [b.textContent, b.dataset.state]));
  assert.deepEqual(j(badges), { 'Synced': 'synced', 'To download': 'download', 'Conflict': 'conflict', 'To upload': 'upload', 'Skipped · in use': 'skipped' });
  assert.equal(byClass(root, 'local-only').length, 2);
});

test('HelpTip: hover, focus and tap show it, Esc hides it, the button is described by the text', async () => {
  const w = makeWindow();
  w.load('help-tip.js');
  const tip = w.ctx.helpTip(['The node and the centre can’t read it.', 'A lost key means lost files.']);
  const [b, text] = tip.children;
  assert.equal(b.getAttribute('aria-describedby'), text.id);
  assert.equal(text.getAttribute('role'), 'tooltip');
  assert.equal(text.hidden, true);
  b.listeners.mouseenter(); assert.equal(text.hidden, false);
  b.listeners.mouseleave(); assert.equal(text.hidden, true);
  b.listeners.focus(); assert.equal(text.hidden, false);
  b.listeners.keydown({ key: 'Escape' }); assert.equal(text.hidden, true);
  b.listeners.click({}); assert.equal(text.hidden, false); assert.equal(b.getAttribute('aria-expanded'), 'true');
  b.listeners.mouseleave(); assert.equal(text.hidden, false, 'a tapped tip stays open');
  b.listeners.click({}); assert.equal(text.hidden, true);
});

test('加密 (0.3.65): on shows a recovery code first; encryption turns on only after the asked group is typed back', async () => {
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  w.ctx.convBar.togglePop(true);
  const sec = () => byClass(w.pop, 'enc')[0];
  const tipText = byClass(sec(), 'help-tip-text')[0].textContent;
  assert.ok(tipText.includes('*.kdbx'), tipText);
  const cb = () => walk(sec()).find(x => x.dataset && x.dataset.encToggle === 'site');
  assert.equal(cb().checked, false);
  cb().checked = true; await cb().listeners.change(); await flush(); await flush();
  assert.ok(w.calls.some(c => c[0] === 'crypt_prepare'));
  assert.ok(!w.calls.some(c => c[0] === 'crypt_enable'), 'nothing is turned on before the code is confirmed');
  assert.equal(cb().checked, false, 'still off while the code is shown');
  assert.equal(byClass(sec(), 'enc-code-text')[0].textContent, RC);
  const box = byClass(sec(), 'enc-recovery')[0];
  assert.equal(byClass(box, 'help-tip-btn').length, 1, 'one ? in the recovery box');
  assert.ok(byClass(box, 'help-tip-text')[0].textContent.includes('neither the node nor OpenWises'));
  await btn(sec(), 'I have saved it, next').listeners.click();
  assert.equal(byClass(sec(), 'enc-code-text').length, 0, 'the code is hidden while typing it back');
  const label = walk(sec()).find(x => x.tagName === 'label' && /group 3/.test(x.textContent));
  assert.ok(label, 'asks for group 3');
  const inp = () => byClass(sec(), 'enc-rc-group')[0];
  inp().value = 'XXXX';
  await btn(sec(), 'Confirm and turn on encryption').listeners.click(); await flush();
  assert.ok(byClass(sec(), 'enc-recovery').length === 1 && sec().textContent.includes('does not match'), 'a wrong group is refused, the box stays');
  inp().value = 'cccc';
  await btn(sec(), 'Confirm and turn on encryption').listeners.click(); await flush();
  const calls = w.calls.filter(c => c[0] === 'crypt_enable').map(c => j(c[1]));
  assert.equal(calls.length, 2);
  assert.equal(calls[1].mode, 'globs'); assert.ok(calls[1].globs.includes('.env')); assert.equal(calls[1].confirm, 'cccc');
  assert.equal(byClass(sec(), 'enc-recovery').length, 0);
  assert.ok(sec().textContent.includes('Encryption is on and the recovery code is saved.'));
  assert.equal(cb().checked, true);
});

test('加密 cancel: the code is dropped and encryption stays off', async () => {
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  w.ctx.convBar.togglePop(true);
  const sec = () => byClass(w.pop, 'enc')[0];
  const cb = walk(sec()).find(x => x.dataset && x.dataset.encToggle === 'site');
  cb.checked = true; await cb.listeners.change(); await flush(); await flush();
  await btn(sec(), 'Cancel').listeners.click(); await flush();
  assert.ok(w.calls.some(c => c[0] === 'crypt_cancel'));
  assert.equal(byClass(sec(), 'enc-recovery').length, 0);
  assert.ok(!w.calls.some(c => c[0] === 'crypt_enable'));
});

test('加密 on a new computer: the locked folder offers 「Enter recovery code」; a wrong code is refused, the right one restores', async () => {
  const w = await setup({ folders: [folder('site', { encrypt: null, hasKey: false, recoveryState: 'locked', status: { state: 'error', conflicts: [], large: [], error: { code: 'LOCKED', message: 'x' } } })], tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  w.ctx.convBar.togglePop(true);
  const sec = () => byClass(w.pop, 'enc')[0];
  assert.ok(sec().textContent.includes('does not have its key yet'));
  const go = btn(sec(), 'Enter recovery code');
  assert.ok(go, 'restore button');
  byClass(sec(), 'enc-code')[0].value = 'OW9-nope';
  await btn(sec(), 'Enter recovery code').listeners.click(); await flush();
  assert.ok(sec().textContent.includes('not right'));
  byClass(sec(), 'enc-code')[0].value = RC.toLowerCase();
  await btn(sec(), 'Enter recovery code').listeners.click(); await flush();
  assert.deepEqual(j(w.calls.filter(c => c[0] === 'crypt_import').pop()[1]), { id: 'site', code: RC.toLowerCase() });
  assert.ok(sec().textContent.includes('Key restored'));
  assert.equal(w.ctx.syncView.statusLine ? typeof w.ctx.syncView.statusLine : 'function', 'function');
});

test('加密 without a recovery code (made before 0.3.65): asks once in a small card (no modal); 以后再说 closes it; create -> the code box', async () => {
  const asked = [];
  const w = await setup({ confirm: m => { asked.push(m); return true; }, folders: [folder('site', { encrypt: { mode: 'globs', globs: ['.env'] }, hasKey: true, recoveryState: 'missing' })], tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  w.doc.body = w.doc.createElement('body');
  w.ctx.encryption.askOnce(w.ctx.syncView.list()); await flush();
  assert.equal(asked.length, 0, 'never a modal confirm');
  const card = () => byClass(w.doc.body, 'enc-ask').filter(x => !x.hidden).pop();
  assert.ok(card() && card().textContent.includes('“site” is encrypted but has no recovery code'));
  await btn(card(), 'Later').listeners.click();
  assert.ok(!card(), 'Later closes it');
  w.ctx.encryption.askOnce(w.ctx.syncView.list()); await flush();
  assert.ok(!card(), 'asked only once');
  w.ctx.localStorage.removeItem('ow.rcAsked.site');
  w.ctx.encryption.askOnce(w.ctx.syncView.list()); await flush();
  await btn(card(), 'Create recovery code').listeners.click(); await flush(); await flush();
  w.ctx.convBar.togglePop(true);
  const sec = () => byClass(w.pop, 'enc')[0];
  assert.equal(byClass(sec(), 'enc-code-text')[0].textContent, RC);
  await btn(sec(), 'I have saved it, next').listeners.click();
  byClass(sec(), 'enc-rc-group')[0].value = 'CCCC';
  await btn(sec(), 'Confirm and save the code').listeners.click(); await flush();
  assert.equal(j(w.calls.filter(c => c[0] === 'crypt_enable').pop()[1]).mode, 'keep');
});

test('加密 with a saved code: 「New recovery code」 instead of showing the old one (it is never stored)', async () => {
  const w = await setup({ folders: [folder('site', { encrypt: { mode: 'globs', globs: ['.env'] }, hasKey: true, recoveryState: 'saved' })], tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' } });
  w.ctx.convBar.togglePop(true);
  const sec = byClass(w.pop, 'enc')[0];
  assert.ok(btn(sec, 'New recovery code'));
  assert.ok(!btn(sec, 'Show recovery code'));
  assert.ok(!w.calls.some(c => c[0] === 'crypt_recovery'));
});

// 0.3.46 (OneDrive P0)
test('syncing shows 已上传 done/total; cloud-only placeholders get their own count with a ? tip, not 未同步', async () => {
  const large = [{ path: 'a.docx', size: 0, reason: 'online-only' }, { path: 'b.xlsx', size: 0, reason: 'online-only' }, { path: 'c.pdf', size: 0, reason: 'online-only' }];
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' },
    folders: [folder('site', { status: { state: 'syncing', progress: { done: 120, total: 720 }, conflicts: [], error: null, large } })] });
  assert.equal(byClass(w.bar, 'conv-chip')[0].textContent, 'Uploaded 120/720');
  const c = byClass(w.bar, 'conv-cloudonly')[0];
  assert.ok(c, 'cloud-only count shown');
  assert.equal(c.dataset.cloudOnly, '3');
  assert.ok(walk(c).some(x => x.textContent && x.textContent.includes('3 file(s) only in OneDrive online, not synced')));
  assert.ok(walk(c).some(x => typeof x.className === 'string' && x.className.includes('help-tip-text') && x.textContent.includes('Always keep on this device')));
  w.ctx.syncView.put({ ...folder('site'), status: { state: 'synced', lastSyncedAt: NOW, conflicts: [], error: null, large } });
  w.ctx.convBar.render();
  assert.equal(byClass(w.bar, 'conv-chip')[0].textContent, 'Synced', 'cloud-only files alone are not 未同步');
});

test('「仍用这个」 on a whole OneDrive root starts it local-first at once, without a second size question', async () => {
  const w = await setup({ choose: () => ({ ...folder('od', { mode: 'local', status: null, localPath: 'D:\\OneDrive' }), broad: 'onedrive', sizeWarning: { files: 9000, bytes: 1, capped: false, online: 400 } }) });
  let asked = 0; w.ctx.confirm = () => { asked++; return false; };
  w.ctx.convBar.togglePop(true);
  await btn(w.pop, '+ Choose a local folder…').listeners.click(); await flush();
  await btn(w.pop, 'Use it anyway').listeners.click(); await flush(); await flush();
  assert.equal(asked, 0, 'not asked twice');
  assert.deepEqual(j(w.calls.filter(c => c[0] === 'sync_set_mode').map(c => c[1])), [{ id: 'od', mode: 'live' }]);
  assert.equal(w.calls.filter(c => c[0] === 'sync_live_start').length, 1, 'the node copy starts');
});

test('a whole OneDrive root suggests a project folder, with one click to pick another (not synced until then)', async () => {
  let n = 0;
  const w = await setup({ choose: () => (++n === 1
    ? { ...folder('od', { mode: 'local', status: null, localPath: 'D:\\OneDrive' }), broad: 'onedrive', sizeWarning: { files: 9000, bytes: 1, capped: false, online: 400 } }
    : { ...folder('proj', { mode: 'local', status: null }), estimate: { files: 7, bytes: 2048, large: 0, capped: false } }) });
  w.ctx.convBar.togglePop(true);
  await btn(w.pop, '+ Choose a local folder…').listeners.click(); await flush();
  assert.equal(w.calls.filter(c => c[0] === 'sync_set_mode').length, 0, 'no upload started');
  const box = byClass(w.pop, 'conv-broad')[0];
  assert.ok(box && box.textContent.includes('the whole OneDrive folder'));
  await btn(w.pop, 'Choose another folder').listeners.click(); await flush(); await flush();
  assert.deepEqual(j(w.calls.filter(c => c[0] === 'project_remove').map(c => c[1])), [{ subId: 'sco_a', id: 'od', deleteCloud: false }]);
  assert.equal(w.calls.filter(c => c[0] === 'sync_choose').length, 2);
  assert.deepEqual(j(w.calls.filter(c => c[0] === 'sync_set_mode').map(c => c[1])), [{ id: 'proj', mode: 'live' }]);
});

test('0.3.51: folder card (with 加密此文件夹) first, then the file list, then 最近删除 at the bottom', async () => {
  const w = await setup({ tab: { key: 'k1', kind: 'claude', projectId: 'site', session: 's1' }, trash: [{ id: 'x-20261207-010203', name: 'old', time: 1765069323 }] });
  w.ctx.convBar.togglePop(true); await flush(); w.ctx.convBar.render();
  const kids = w.pop.children.filter(x => !x.hidden && walk(x).length > 1);
  const idx = cls => w.pop.children.findIndex(x => typeof x.className === 'string' && x.className.split(' ').includes(cls));
  const folderCard = w.pop.children[idx('cp-folder')];
  assert.ok(folderCard && walk(folderCard).some(x => x.textContent === w.ctx.i18n.t('enc.folderTitle')), 'encrypt toggle in the folder card');
  assert.ok(idx('cp-folder') < idx('cp-files') && idx('cp-files') < idx('cp-trash'), 'order');
  assert.ok(walk(w.pop.children[idx('cp-trash')]).some(x => x.className === 'drawer-trash-list'));
  assert.equal(walk(w.pop.children[idx('cp-enc')] || { children: [] }).filter(x => x.dataset && x.dataset.encToggle !== undefined).length, 0, 'no bare 加密 row between the files and 最近删除');
  assert.ok(kids.length >= 3);
});

test('0.3.51: a whole-workspace conversation with a joined folder: 加密此文件夹 sits in that folder card, above the file list', async () => {
  const w = await setup({ tab: { key: 'k2', kind: 'claude', projectId: null, session: 's1', addedDirs: ['site'] } });
  w.ctx.convBar.togglePop(true); await flush(); w.ctx.convBar.render();
  const idx = cls => w.pop.children.findIndex(x => typeof x.className === 'string' && x.className.split(' ').includes(cls));
  assert.ok(walk(w.pop.children[idx('cp-folder')]).some(x => x.textContent === w.ctx.i18n.t('enc.folderTitle')));
  assert.equal(walk(w.pop.children[idx('cp-enc')]).filter(x => x.dataset && x.dataset.encToggle !== undefined).length, 0);
});
