'use strict';
// 0.3.58 local-first: Desktop works on folders on this computer; the node keeps only a
// temporary copy while a conversation uses it. One switch 「云端工作区」 (Settings), off by default,
// brings back everything that keeps files on the node: 整个工作区, 仅云端 / 实时同步到云端,
// 最近删除, 清理重复文件 and the storage quota. It turns on by itself, once, for a user who already
// has cloud data (a conversation that ran in the whole workspace, or a folder synced to the cloud),
// so nothing disappears for them; it never turns itself off, and never overrides the user's choice.
(function (root) {
  const K = 'ow.cloudWs', U = 'ow.cloudWs.user', A = 'ow.cloudWs.auto';
  const get = k => { try { return root.localStorage.getItem(k); } catch { return null; } };
  const put = (k, v) => { try { root.localStorage.setItem(k, v); } catch {} };
  const subs = [];
  const on = () => get(K) === '1';
  function apply() {
    const b = root.document && root.document.body;
    if (b && b.classList) b.classList.toggle('cloud-on', on());
  }
  function set(v, user) {
    const was = on();
    put(K, v ? '1' : '0');
    if (user) put(U, '1');
    apply();
    if (was !== on()) for (const f of subs) { try { f(on()); } catch {} }
  }
  // Cloud data from before 0.3.58: a conversation or terminal that ran in the whole workspace
  // (no folder, not a 0.3.58 scratch one), or a folder in 仅云端 / 实时同步到云端.
  function hasCloudData(d) {
    const sessions = (d && d.sessions) || [], folders = (d && d.folders) || [];
    return sessions.some(s => s && !s.projectId && !s.scratch && !!(s.convId || s.started)) ||
      folders.some(f => f && (f.mode === 'sync' || f.mode === 'cloud'));
  }
  function auto(d) {
    if (get(U) === '1' || on()) return on();
    if (hasCloudData(d)) { put(A, '1'); set(true, false); }
    else if (get(K) === null) put(K, '0');
    return on();
  }
  const autoOn = () => get(A) === '1' && get(U) !== '1';
  function onChange(f) { subs.push(f); }
  root.owCloud = { on, set, auto, autoOn, hasCloudData, onChange, apply };
  if (root.document && root.document.addEventListener) root.document.addEventListener('DOMContentLoaded', apply);
})(typeof window !== 'undefined' ? window : globalThis);
