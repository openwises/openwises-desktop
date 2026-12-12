// The 「文件」 view lists the workspace once the subscription is connected
// (0.2.3 bug: the first load threw before rendering and kept 「先点连接」).
const test = require('node:test');
const assert = require('node:assert');

function fakeDom() {
  const make = (tag) => {
    const e = { tagName: tag, children: [], className: '', textContent: '', listeners: {},
      append(...k) { for (const x of k) this.children.push(x); },
      addEventListener(n, f) { this.listeners[n] = f; },
      querySelector(sel) { const want = sel.replace('.', ''); const walk = n => { if (typeof n !== 'object') return null; if ((n.className || '').split(' ').includes(want)) return n; for (const c of n.children || []) { const r = walk(c); if (r) return r; } return null; }; for (const c of this.children) { const r = walk(c); if (r) return r; } return null; } };
    Object.defineProperty(e, 'textContent', { get() { return this._t || ''; }, set(v) { this._t = v; if (v === '') this.children = []; } });
    return e;
  };
  return { createElement: make };
}

test('connected subscription lists files instead of 「先点连接」', async () => {
  global.document = fakeDom();
  global.window = global;
  global.window.i18n = require('../ui/i18n.js');
  global.window.i18n.set = () => {};
  global.ow = {
    invoke: async (cmd) => { if (cmd === 'files_list') return { path: '', entries: [{ name: 'a.txt', dir: false, size: 3, mtime: 1 }] }; throw new Error(cmd); },
    listen: () => {}, message: e => String(e),
  };
  require('../ui/files-view.js');
  const root = document.createElement('div');
  window.filesView.init(root);
  window.filesView.show('sco_1', false);
  const text = n => typeof n === 'object' ? (n.textContent || '') + (n.children || []).map(text).join('') : String(n);
  assert.ok(text(root).includes(window.i18n.t('files.connectFirst')));
  window.filesView.show('sco_1', true);
  await new Promise(r => setTimeout(r, 10));
  assert.ok(text(root).includes('a.txt'), text(root));
  assert.ok(!text(root).includes(window.i18n.t('files.connectFirst')));
});

test('batch delete (to the trash) and download, rename, new folder, move / copy with one clash answer', async () => {
  const calls = [];
  global.ow = {
    invoke: async (cmd, a) => {
      calls.push([cmd, a]);
      if (cmd === 'files_list') return { path: '', entries: [{ name: 'd', dir: true, size: 0, mtime: 1 }, { name: 'a.txt', dir: false, size: 3, mtime: 1 }] };
      if (cmd === 'files_confirm') return true;
      if (cmd === 'files_pick_dest') return '/tmp/out';
      if (cmd === 'files_trash') return a.paths.map(p => ({ id: p + '-20261205-010203', name: p, time: 1 }));
      if (cmd === 'files_plan') return a.to === 'd' ? 1 : 0;
      if (cmd === 'files_transfer') return a.paths.length;
      return null;
    },
    listen: () => {}, message: e => String(e),
  };
  const root = document.createElement('div');
  window.filesView.init(root);
  window.filesView.show('sco_2', true);
  await new Promise(r => setTimeout(r, 10));
  const all = (n, out = []) => { if (typeof n === 'object') { out.push(n); for (const c of n.children || []) all(c, out); } return out; };
  const boxes = () => all(root).filter(n => n.type === 'checkbox');
  for (const b of boxes()) { b.checked = true; b.listeners.change(); }
  const btn = label => all(root).find(n => n.tagName === 'button' && n.textContent === window.i18n.t(label));
  await btn('files.deleteSelected').onclick(); await new Promise(r => setTimeout(r, 10));
  const del = calls.find(c => c[0] === 'files_trash');
  assert.ok(!calls.some(c => c[0] === 'files_delete'), 'never deleted outright');
  assert.deepStrictEqual(del[1].paths.sort(), ['a.txt', 'd']);
  const conf = calls.find(c => c[0] === 'files_confirm');
  assert.match(conf[1].message, /文件夹|Folders/);
  for (const b of boxes()) { b.checked = true; b.listeners.change(); }
  await btn('files.downloadSelected').onclick(); await new Promise(r => setTimeout(r, 10));
  assert.strictEqual(calls.filter(c => c[0] === 'files_download').length, 2);
  assert.strictEqual(calls.filter(c => c[0] === 'files_pick_dest').length, 1, 'one destination for the batch');
  btn('files.newFolder').onclick();
  const input = all(root).find(n => n.tagName === 'input' && n.type === 'text');
  input.value = 'new'; input.listeners.keydown({ key: 'Enter' }); await new Promise(r => setTimeout(r, 10));
  assert.deepStrictEqual(calls.find(c => c[0] === 'files_mkdir')[1], { subId: 'sco_2', dir: '', name: 'new' });
  btn('files.rename').onclick();
  const rn = all(root).find(n => n.tagName === 'input' && n.type === 'text');
  rn.value = 'b.txt'; rn.listeners.keydown({ key: 'Enter' }); await new Promise(r => setTimeout(r, 10));
  assert.ok(calls.find(c => c[0] === 'files_rename'));
  // Move: plan finds one clash -> one question for the batch -> the chosen mode is sent.
  const p = window.filesView.transfer(['a.txt'], 'd', false); await new Promise(r => setTimeout(r, 10));
  const keep = all(root).find(n => n.tagName === 'button' && n.textContent === window.i18n.t('files.keepBoth'));
  keep.onclick(); await p;
  assert.deepStrictEqual(calls.find(c => c[0] === 'files_transfer')[1], { subId: 'sco_2', paths: ['a.txt'], to: 'd', mode: 'both', copy: false });
  // Copy with no clash: no question.
  await window.filesView.transfer(['a.txt'], '', true);
  assert.deepStrictEqual(calls.filter(c => c[0] === 'files_transfer')[1][1], { subId: 'sco_2', paths: ['a.txt'], to: '', mode: 'ask', copy: true });
});
