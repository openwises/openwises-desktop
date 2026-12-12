const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk, deferred } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));
function setup(handler) {
  const w = makeWindow(), calls = [], events = new Map();
  w.ctx.ow = { invoke: async (cmd, args) => { calls.push([cmd, args]); return handler(cmd, args); }, listen: (name, fn) => events.set(name, fn), message: e => e.message };
  w.load('files-view.js'); const root = w.doc.createElement('div'); w.ctx.filesView.init(root);
  return { ...w, root, calls, events, button: key => walk(root).find(x => x.tagName === 'button' && x.textContent === w.ctx.i18n.t(key)) };
}
const listing = name => ({ path: '', entries: [{ name, dir: false, size: 1 }] });
test('late files listing cannot replace the contents of another selected project', async () => {
  const a = deferred(), b = deferred(), w = setup((cmd, args) => args.projectId === 'project-a' ? a.promise : b.promise);
  w.ctx.filesView.show('sco_a', true, 'project-a', 'A');
  w.ctx.filesView.show('sco_a', true, 'project-b', 'B');
  b.resolve(listing('from-b.txt')); await flush(); a.resolve(listing('from-a.txt')); await flush();
  assert.ok(w.root.textContent.includes('from-b.txt')); assert.ok(!w.root.textContent.includes('from-a.txt'));
  assert.equal(w.calls[0][1].projectId, 'project-a'); assert.equal(w.calls[1][1].projectId, 'project-b');
});
test('a pending upload picker cannot send its files to a different project', async () => {
  const picker = deferred(), w = setup(cmd => cmd === 'files_list' ? listing('readme.txt') : cmd === 'files_pick_upload' ? picker.promise : []);
  w.ctx.filesView.show('sco_a', true, 'project-a', 'A'); await flush();
  const action = w.button('files.upload').onclick();
  w.ctx.filesView.show('sco_a', true, 'project-b', 'B'); picker.resolve(['/synthetic/chosen.txt']); await action;
  assert.equal(w.calls.filter(x => x[0] === 'files_upload').length, 0);
});
test('a delete confirmation from the old project cannot delete same-named files in the new project', async () => {
  const confirmation = deferred(), w = setup(cmd => cmd === 'files_list' ? listing('same-name.txt') : cmd === 'files_confirm' ? confirmation.promise : 1);
  w.ctx.filesView.show('sco_a', true, 'project-a', 'A'); await flush();
  const action = w.button('files.delete').onclick();
  w.ctx.filesView.show('sco_a', true, 'project-b', 'B'); confirmation.resolve(true); await action;
  assert.equal(w.calls.filter(x => x[0] === 'files_delete').length, 0);
});
test('manual uploads carry the project ID and localized completion labels redraw with the language', async () => {
  const w = setup(cmd => cmd === 'files_list' ? listing('readme.txt') : cmd === 'files_pick_upload' ? ['/synthetic/chosen.txt'] : cmd === 'files_upload' ? ['chosen.txt'] : null);
  w.ctx.filesView.show('sco_a', true, 'project-a', 'A'); await flush(); await w.button('files.upload').onclick(); await flush();
  const upload = w.calls.find(x => x[0] === 'files_upload'); assert.equal(upload[1].subId, 'sco_a'); assert.equal(upload[1].projectId, 'project-a'); assert.equal(upload[1].dir, '');
  assert.ok(w.root.textContent.includes('1 file(s) uploaded.'));
  w.ctx.i18n.set('zh'); w.ctx.filesView.render();
  assert.ok(w.root.textContent.includes('已上传 1 个文件。')); assert.ok(!w.root.textContent.includes('1 file(s) uploaded.'));
});
test('transfer progress stays with its subscription and selected project', async () => {
  const w = setup(cmd => cmd === 'files_list' ? listing('readme.txt') : null);
  w.ctx.filesView.show('sco_a', true, 'project-b', 'B'); await flush();
  const progress = w.events.get('files:progress');
  progress({ sub_id: 'sco_a', project_id: 'project-a', name: 'old-project.txt', total: 10, done: 5, direction: 'up' });
  assert.ok(!w.root.textContent.includes('old-project.txt'));
  progress({ sub_id: 'sco_a', project_id: 'project-b', name: 'current-project.txt', total: 10, done: 5, direction: 'up' });
  assert.ok(w.root.textContent.includes('current-project.txt'));
  w.ctx.filesView.show('sco_a', true); await flush();
  progress({ sub_id: 'sco_a', project_id: 'project-b', name: 'other-root.txt', total: 10, done: 5, direction: 'up' });
  assert.ok(!w.root.textContent.includes('other-root.txt'));
  progress({ sub_id: 'sco_a', name: 'workspace.txt', total: 10, done: 5, direction: 'up' });
  assert.ok(w.root.textContent.includes('workspace.txt'));
});
