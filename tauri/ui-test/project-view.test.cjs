const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));
const folder = (id, workspaceId, mode = 'sync') => ({ id, workspaceId, mode, localPath: '/chosen/' + id, remotePath: '/home/user/workspace/' + id,
  status: { state: 'synced', lastSyncedAt: Date.now(), conflicts: [], error: null } });
async function setup(options = {}) {
  const w = makeWindow(), calls = [], events = new Map(), opened = [];
  const f = folder('native-a', 'sco_a');
  w.ctx.ow = {
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'sync_list') return [f, folder('native-b', 'sco_a'), folder('other-user-node', 'sco_b')];
      if (cmd === 'sync_choose') return options.choose ? options.choose(args) : folder('native-new', args.subId);
      if (cmd === 'sync_set_mode') return { ...(options.setMode || f), mode: args.mode };
      if (cmd === 'sync_remove') return null;
      throw new Error(cmd);
    }, listen: (event, fn) => events.set(event, fn), message: e => e.message
  };
  if (options.confirm) w.ctx.confirm = options.confirm;
  w.load('sync-view.js'); w.load('project-view.js');
  const syncRoot = w.doc.createElement('div'), root = w.doc.createElement('div');
  w.ctx.syncView.init(syncRoot); w.ctx.syncView.show('sco_a', true);
  w.ctx.projectView.init(root, { onOpen: kind => opened.push([kind, w.ctx.projectView.projectId()]) });
  w.ctx.projectView.show('sco_a', true); await flush();
  return { ...w, root, syncRoot, calls, events, f, opened };
}
const items = root => walk(root).filter(x => x.className === 'project-item');
const button = (root, text) => walk(root).find(x => x.tagName === 'button' && x.textContent === text);

test('「打开本地文件夹」 → pick → it is the selected project', async () => {
  const w = await setup();
  assert.deepEqual(items(w.root).map(x => x.dataset.project), ['', 'native-a', 'native-b'], 'only this node\'s projects, plus the whole workspace');
  assert.ok(!items(w.root).some(x => x.dataset.project.includes('/')), 'no path is a project ID');
  await button(w.root, 'Open local folder').onclick();
  const picked = w.calls.find(x => x[0] === 'sync_choose');
  assert.equal(JSON.stringify(picked[1]), JSON.stringify({ subId: 'sco_a', mode: 'live' }));
  assert.equal(w.ctx.projectView.projectId(), 'native-new'); assert.equal(w.ctx.projectView.ready(), true);
  assert.equal(w.saved.get('ow.project.sco_a'), 'native-new');
  assert.ok(w.root.textContent.includes('/home/user/workspace/native-new'));
  assert.ok(!walk(w.root).some(x => x.dataset && x.dataset.projectOpen), 'Open Claude / Codex live once, in the toolbar with the agent and model pickers');
});

test('recent projects come first and switching keeps one list', async () => {
  const w = await setup();
  items(w.root).find(x => x.dataset.project === 'native-b').listeners.click();
  assert.deepEqual(items(w.root).map(x => x.dataset.project), ['', 'native-b', 'native-a']);
  items(w.root).find(x => x.dataset.project === 'native-a').listeners.click();
  assert.deepEqual(items(w.root).map(x => x.dataset.project), ['', 'native-a', 'native-b']);
  assert.equal(items(w.root).find(x => x.dataset.project === 'native-a').getAttribute('aria-current'), 'true');
  items(w.root).find(x => x.dataset.project === '').listeners.click();
  assert.equal(w.ctx.projectView.projectId(), null); assert.equal(w.ctx.projectView.ready(), true, 'the whole workspace is always available');
});

test('a large folder is added without syncing and asks before the first upload', async () => {
  let asked = '';
  const big = { ...folder('native-big', 'sco_a', 'local'), sizeWarning: { files: 45000, bytes: 3 * 1024 ** 3, large: 2, capped: false } };
  const w = await setup({ choose: () => big, setMode: big, confirm: text => { asked = text; return false; } });
  await button(w.root, 'Open local folder').onclick();
  assert.match(asked, /45000 files, 3\.0 GB/);
  assert.ok(!w.calls.some(x => x[0] === 'sync_set_mode'), 'declining keeps the folder unsynced');
  assert.equal(w.ctx.projectView.ready(), false);
  assert.ok(w.root.textContent.includes('Large folder'));
  await button(w.root, 'Start syncing').onclick();
  assert.equal(JSON.stringify(w.calls.find(x => x[0] === 'sync_set_mode')[1]), JSON.stringify({ id: 'native-big', mode: 'sync' }));
});

test('progress, conflicts and local-only follow the sync engine; removal leaves an explicit unavailable project', async () => {
  const w = await setup();
  items(w.root).find(x => x.dataset.project === 'native-a').listeners.click();
  w.events.get('sync-status')({ ...w.f, status: { ...w.f.status, state: 'syncing', progress: { done: 12, total: 40 } } });
  assert.ok(w.root.textContent.includes('Syncing 12/40'));
  assert.equal(w.ctx.projectView.ready(), true, 'a later sync pass does not block an existing cloud folder');
  // After the first sync, conflicts and skipped files never block opening Claude; a notice says how many.
  w.events.get('sync-status')({ ...w.f, status: { ...w.f.status, state: 'conflict', conflicts: [{ path: 'index.js' }], large: [{ path: 'locked.xlsx', size: 0, reason: 'busy' }] } });
  assert.equal(w.ctx.projectView.ready(), true);
  assert.ok(w.root.textContent.includes('2 file(s) are not synced yet'));
  w.events.get('sync-status')({ ...w.f, status: { state: 'syncing', lastSyncedAt: null, conflicts: [] } });
  assert.equal(w.ctx.projectView.ready(), true, 'the first upload runs in the background: the cloud folder exists once syncing (0.3.19)');
  w.events.get('sync-status')({ ...w.f, status: { state: 'connecting', lastSyncedAt: null, conflicts: [] } });
  assert.equal(w.ctx.projectView.ready(), false, 'blocked only before the cloud folder exists');
  w.events.get('sync-status')({ ...w.f, mode: 'local' });
  assert.ok(w.root.textContent.includes('not syncing to the cloud'));
  w.events.get('sync-status')({ ...w.f, mode: 'cloud' }); assert.equal(w.ctx.projectView.ready(), true);
  w.ctx.i18n.set('zh'); w.ctx.projectView.render(); w.ctx.syncView.render();
  assert.ok(w.root.textContent.includes('打开本地文件夹'));
  await button(w.syncRoot, '移除此项目').listeners.click();
  assert.equal(w.ctx.projectView.projectId(), 'native-a'); assert.equal(w.ctx.projectView.ready(), false);
  assert.ok(w.root.textContent.includes('原项目已不可用'));
});

test('saved folder-sync entries from earlier versions appear as projects without any migration step', async () => {
  const w = await setup();
  assert.ok(items(w.root).some(x => x.dataset.project === 'native-a' && x.textContent.includes('native-a')));
  assert.ok(!w.calls.some(x => x[0] !== 'sync_list' && x[0] !== 'sync_shared_key'), 'listing projects changes nothing');
});

test('0.3.56 P0: local-first (live) folder with null or stopped status stays ready() after restart', async () => {
  const w = await setup();
  const liveNull = { id: 'live-1', workspaceId: 'sco_a', mode: 'live', localPath: '/chosen/live-1', remotePath: '/home/user/workspace/.ow-live/live-1', status: null };
  w.events.get('sync-status')(liveNull);
  w.ctx.projectView.select('live-1');
  assert.equal(w.ctx.projectView.ready(), true, 'live folder with null status starts on demand and must not block Open Claude');
  w.events.get('sync-status')({ ...liveNull, status: { state: 'stopped', conflicts: [], error: null } });
  assert.equal(w.ctx.projectView.ready(), true, 'live folder with stopped status stays ready');
  w.events.get('sync-status')({ ...liveNull, status: { state: 'error', conflicts: [], error: { code: 'LOCAL_MISSING', message: 'gone' } } });
  assert.equal(w.ctx.projectView.ready(), false, 'live folder with error blocks until resolved');
});
