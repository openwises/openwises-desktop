// 0.3.48 「清理重复文件」: keep one per group, same-name never automatic, bulk confirm,
// busy → list holders → 「关闭这些对话后清理」 ends only those, restore from the trash.
const test = (name, fn) => require('node:test')(name, { timeout: 5000 }, fn);
const assert = require('node:assert');

function fakeDom() {
  const make = (tag) => {
    const e = { tagName: tag, children: [], className: '', listeners: {}, dataset: {}, attrs: {},
      append(...k) { for (const x of k) if (x != null) this.children.push(x); },
      addEventListener(n, f) { this.listeners[n] = f; }, setAttribute(k, v) { this.attrs[k] = v; } };
    Object.defineProperty(e, 'textContent', { get() { return this._t || ''; }, set(v) { this._t = v; if (v === '') this.children = []; } });
    return e;
  };
  return { createElement: make };
}
const text = n => typeof n === 'object' ? (n.textContent || '') + (n.children || []).map(text).join('') : String(n);
const find = (n, pred) => { if (typeof n !== 'object') return null; if (pred(n)) return n; for (const c of n.children || []) { const r = find(c, pred); if (r) return r; } return null; };
const findAll = (n, pred, out = []) => { if (typeof n !== 'object') return out; if (pred(n)) out.push(n); for (const c of n.children || []) findAll(c, pred, out); return out; };
const tick = () => new Promise(r => setTimeout(r, 0));

const REPORT = { files: 5, bytes: 50, dup_files: 2, free_bytes: 20, dups: [{ id: 'g1', size: 10, free: 20, files: [
  { path: 'old.bin', size: 10, mtime: 1e18 }, { path: 'mid.bin', size: 10, mtime: 2e18 }, { path: 'new.bin', size: 10, mtime: 3e18 }] }],
  same_name: [{ name: 'notes.md', files: [{ path: 'notes.md', size: 2, mtime: 1e18 }, { path: 'b/notes.md', size: 4, mtime: 2e18 }] }] };

function setup(handler, confirms) {
  global.document = fakeDom(); global.window = global;
  delete require.cache[require.resolve('../ui/i18n.js')]; delete require.cache[require.resolve('../ui/cleanup-view.js')];
  window.i18n = require('../ui/i18n.js'); window.i18n.set = () => {};
  window.helpTip = (t) => { const s = document.createElement('span'); s.className = 'help-tip'; s.textContent = '?'; s.tip = t; return s; };
  const calls = [];
  global.ow = { message: e => String(e && e.message || e),
    invoke: async (cmd, a) => {
      if (cmd === 'files_confirm') { calls.push(['confirm', a.message]); return confirms.shift(); }
      assert.equal(cmd, 'workspace_hygiene'); calls.push([a.action, a.args]); return handler(a.action, a.args);
    } };
  require('../ui/cleanup-view.js');
  const root = document.createElement('div');
  window.cleanupView.init(root);
  return { root, calls };
}

test('lists only identical groups; keep-one sends the picked copy; same name only manual', async () => {
  const { root, calls } = setup((a) => a === 'ws-scan' ? { state: 'ok', report: REPORT, used: 50, trash_bytes: 0 } : a === 'ws-trash' ? { trash: [] } : { state: 'ok', totals: { files: 2, bytes: 20 } }, []);
  await window.cleanupView.show('sco_1', { used: 50, trash: 0, quota: 1000, level: 'ok' }); await tick();
  const s = text(root);
  assert.ok(s.includes('old.bin') && s.includes(window.i18n.t('clean.summary', { g: 1, n: 2, s: '20 B' })), s);
  assert.ok(s.includes(window.i18n.t('clean.sameName')));
  // pick mid.bin, then 「每组只保留一份」
  const radios = findAll(root, n => n.type === 'radio');
  assert.equal(radios.length, 3); assert.ok(radios[0].checked, 'oldest kept by default');
  radios[1].listeners.change();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click(); await tick(); await tick();
  const clean = calls.find(c => c[0] === 'ws-clean');
  assert.deepEqual(clean[1], { groups: ['g1'], keep: { g1: 'mid.bin' } });
  // nothing about same-name files was sent automatically
  assert.ok(!calls.some(c => c[0] === 'ws-delete'));
  // a same-name file goes only on its own button
  const del = findAll(root, n => n.textContent === window.i18n.t('clean.moveToTrash'));
  del[1].listeners.click(); await tick(); await tick();
  assert.deepEqual(calls.find(c => c[0] === 'ws-delete')[1], { paths: ['b/notes.md'] });
});

test('bulk: totals shown and an explicit confirm, then sent with confirm', async () => {
  let first = true;
  const { root, calls } = setup((a, args) => {
    if (a === 'ws-scan') return { state: 'ok', report: REPORT }; if (a === 'ws-trash') return { trash: [] };
    if (first) { first = false; assert.ok(!args.confirm); return { state: 'needs_confirm', totals: { files: 150, bytes: 2e9 } }; }
    assert.equal(args.confirm, true); return { state: 'ok', totals: { files: 150, bytes: 2e9 } };
  }, [true]);
  await window.cleanupView.show('sco_1'); await tick();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click();
  for (let i = 0; i < 6; i++) await tick();
  const c = calls.find(x => x[0] === 'confirm'); assert.ok(c && c[1].includes('150'), JSON.stringify(calls));
  assert.equal(calls.filter(x => x[0] === 'ws-clean').length, 2);
});

test('bulk declined: nothing is moved', async () => {
  const { root, calls } = setup((a) => a === 'ws-scan' ? { state: 'ok', report: REPORT } : a === 'ws-trash' ? { trash: [] } : { state: 'needs_confirm', totals: { files: 150, bytes: 1 } }, [false]);
  await window.cleanupView.show('sco_1'); await tick();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click();
  for (let i = 0; i < 6; i++) await tick();
  assert.equal(calls.filter(x => x[0] === 'ws-clean').length, 1);
});

test('busy: lists the conversations, ends only those after confirm, then cleans', async () => {
  let busy = true;
  const holders = [{ pid: 41, start: 7, seat: 'ab12cd', kind: 'session' }, { pid: 42, start: 8, seat: 'ab12cd', kind: 'file' }];
  const { root, calls } = setup((a) => {
    if (a === 'ws-scan') return { state: 'ok', report: REPORT }; if (a === 'ws-trash') return { trash: [] };
    if (a === 'ws-end') { busy = false; return { ended: 2 }; }
    return busy ? { state: 'busy', holders } : { state: 'ok', totals: { files: 2, bytes: 20 } };
  }, [true]);
  const realST = global.setTimeout; global.setTimeout = (f) => realST(f, 0);
  await window.cleanupView.show('sco_1'); await tick();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click();
  for (let i = 0; i < 12; i++) await tick();
  global.setTimeout = realST;
  const msg = calls.find(x => x[0] === 'confirm')[1];
  assert.ok(msg.includes(window.i18n.t('clean.holderConv', { seat: 'ab12cd' })) && msg.includes(window.i18n.t('clean.holderSync', { seat: 'ab12cd' })), msg);
  assert.deepEqual(calls.find(x => x[0] === 'ws-end')[1], { end: [{ pid: 41, start: 7 }, { pid: 42, start: 8 }] });
  assert.equal(calls.filter(x => x[0] === 'ws-clean').length, 2);
});

test('busy declined: nothing ended', async () => {
  const { root, calls } = setup((a) => a === 'ws-scan' ? { state: 'ok', report: REPORT } : a === 'ws-trash' ? { trash: [] } : { state: 'busy', holders: [{ pid: 1, start: 1, seat: 'x', kind: 'session' }] }, [false]);
  await window.cleanupView.show('sco_1'); await tick();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click();
  for (let i = 0; i < 6; i++) await tick();
  assert.ok(!calls.some(x => x[0] === 'ws-end'));
});

test('one trash: a link to 最近删除, and the 80% line with a ? tip', async () => {
  const { root, calls } = setup((a) => a === 'ws-scan' ? { state: 'ok', report: { ...REPORT, dups: [], same_name: [] } } : a === 'ws-trash' ? { trash: [{ id: 'aaaaaaaaaaaaaaaa', path: 'x.txt', size: 3, deleted_at: 1, expires_at: Date.now() / 1000 + 86400 * 10 }] } : { restored: 'x.txt' }, []);
  await window.cleanupView.show('sco_1', { used: 850, trash: 0, quota: 1000, level: 'warn' }); await tick();
  const s = text(root);
  assert.ok(s.includes(window.i18n.t('clean.warn80')) && find(root, n => n.className === 'help-tip'), s);
  // 0.3.51: one trash: the cleanup view links to 最近删除 (restored there), no second list here.
  assert.ok(!find(root, n => n.textContent === window.i18n.t('clean.restore')), 'no second trash list');
  let opened = 0; window.convBar = { reloadTrash() {}, togglePop(v) { if (v) opened++; } };
  find(root, n => n.textContent === window.i18n.t('conv.recentlyDeleted', { n: 1 })).listeners.click();
  assert.equal(opened, 1);
});

test('a node that keeps refusing never makes the view loop', async () => {
  const { root, calls } = setup((a) => a === 'ws-scan' ? { state: 'ok', report: REPORT } : a === 'ws-trash' ? { trash: [] } : a === 'ws-end' ? { ended: 1 } : { state: 'busy', holders: [{ pid: 1, start: 1, seat: 'x', kind: 'session' }] }, [true, true]);
  const realST = global.setTimeout; global.setTimeout = (f) => realST(f, 0);
  await window.cleanupView.show('sco_1'); await tick();
  find(root, n => n.textContent === window.i18n.t('clean.keepOneAll')).listeners.click();
  for (let i = 0; i < 20; i++) await tick();
  global.setTimeout = realST;
  assert.equal(calls.filter(x => x[0] === 'ws-end').length, 1);
  assert.equal(calls.filter(x => x[0] === 'ws-clean').length, 2);
});

test('0.3.62: tool and hidden folders are never offered; 每组只保留一份 never takes a group across project folders', async () => {
  const report = { files: 9, bytes: 90, dup_files: 4, free_bytes: 40, dups: [
    { id: 'wt', size: 10, free: 10, files: [{ path: 'dash/.claude/worktrees/agent-a/deploy/x.py', size: 10, mtime: 1e18 }, { path: 'dash/deploy/x.py', size: 10, mtime: 2e18 }] },
    { id: 'nm', size: 10, free: 10, files: [{ path: 'a/node_modules/m/i.js', size: 10, mtime: 1e18 }, { path: 'b/node_modules/m/i.js', size: 10, mtime: 2e18 }] },
    { id: 'cross', size: 10, free: 10, files: [{ path: 'deploy/img.py', size: 10, mtime: 1e18 }, { path: 'design/img.py', size: 10, mtime: 2e18 }] },
    { id: 'same', size: 10, free: 10, files: [{ path: 'site/a.png', size: 10, mtime: 1e18 }, { path: 'site/old/a.png', size: 10, mtime: 2e18 }] }],
    same_name: [] };
  const { root, calls } = setup((action) => action === 'ws-scan' ? { state: 'ok', report, used: 1 } : action === 'ws-trash' ? { trash: [] } : { state: 'ok', totals: { files: 1, bytes: 10 } }, []);
  await window.cleanupView.show('sco_1', { used: 1, trash: 0, quota: 1000, level: 'ok' }); await tick(); await tick();
  const shown = text(root);
  assert.ok(!shown.includes('.claude/worktrees') && !shown.includes('node_modules'), 'agent worktrees and node_modules are not offered');
  assert.ok(shown.includes('design/img.py') && shown.includes('site/old/a.png'));
  const all = find(root, n => n.tagName === 'button' && n.textContent === window.i18n.t('clean.keepOneAll'));
  await all.listeners.click(); await tick(); await tick();
  const clean = calls.find(c => c[0] === 'ws-clean');
  const w = { root };
  assert.deepStrictEqual(clean[1].groups, ['same'], 'the cross-project group needs its own confirmation');
  assert.ok(text(root).includes(window.i18n.t('clean.crossProject')));
});
