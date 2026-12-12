'use strict';
// 「项目」: a local folder picked with the native dialog, synced in real time to
// <workspace>/<folder name>; Claude, Codex, terminals, Files and VS Code start in
// that cloud folder. A project is an existing sync folder ID, never a renderer path.
(function () {
  const { t } = window.i18n;
  let root, subId = null, connected = false, busy = false, note = '', noteLang = '', onChange = () => {}, onOpen = null;
  const selected = new Map();
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  const store = {
    get(k) { try { return localStorage.getItem(k); } catch { return null; } },
    set(k, v) { try { if (v == null) localStorage.removeItem(k); else localStorage.setItem(k, v); } catch {} },
  };
  function recent() { try { return JSON.parse(store.get('ow.recent.' + subId) || '[]'); } catch { return []; } }
  function touch(id) { if (id) store.set('ow.recent.' + subId, JSON.stringify([id, ...recent().filter(x => x !== id)].slice(0, 50))); }
  // Most recently used first; folders never opened keep their saved order after them.
  function folders() {
    const list = (window.syncView.forSub ? window.syncView.forSub(subId) : window.syncView.list().filter(f => f.workspaceId === subId)), order = recent();
    const rank = f => { const i = order.indexOf(f.id); return i < 0 ? order.length : i; };
    return list.map((f, i) => [f, i]).sort((a, b) => rank(a[0]) - rank(b[0]) || a[1] - b[1]).map(x => x[0]);
  }
  function current() { return folders().find(f => f.id === selected.get(subId)) || null; }
  function projectId() { return selected.get(subId) || null; }
  const plain = p => String(p || '').replace(/^\\\\\?\\/, '');
  const base = p => plain(p).split(/[\\/]/).filter(Boolean).pop() || '';
  function label() { const f = current(); return f ? base(f.localPath) : ''; }
  function ready() {
    const f = current();
    if (!f) return !projectId();
    if (f.mode === 'cloud') return true;
    // 0.3.56: local-first (live) folders start their node copy on demand when a
    // conversation opens; after an app restart their status is null/stopped and must never
    // deadlock 「打开 Claude」 or force the user back to 整个工作区.
    if (f.mode === 'live') return !(f.status && f.status.state === 'error');
    if (f.mode !== 'sync') return false;
    // 0.3.19 (sync first, speed): open as soon as the cloud folder exists (the sync
    // connection made it), while the first upload is still running in the background
    // (results first, then recent / small source files). Errors, skipped files and
    // conflicts only show a notice.
    const s = f.status;
    return !!(s && (s.lastSyncedAt || ['syncing', 'synced', 'conflict'].includes(s.state)));
  }
  function select(id) {
    if (id && !folders().some(f => f.id === id)) return;
    selected.set(subId, id || null);
    store.set('ow.project.' + subId, id || null);
    touch(id);
    note = ''; render(); onChange();
  }
  function size(bytes) {
    const u = ['B', 'KB', 'MB', 'GB', 'TB']; let n = Number(bytes) || 0, i = 0;
    while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
    return (i ? n.toFixed(1) : String(n)) + ' ' + u[i];
  }
  const big = w => ({ files: (w.capped ? '>' : '') + w.files, size: size(w.bytes) });
  async function startSync(f) {
    const v = await ow.invoke('sync_set_mode', { id: f.id, mode: 'sync' });
    if (v) window.syncView.put(v);
  }
  async function choose() {
    if (!connected || busy) return;
    const target = subId; busy = true; note = ''; render();
    try {
      // The existing native picker, exclusions, three modes and conflict rules.
      const f = await window.syncView.choose(target);
      if (target === subId && f && (window.syncView.mine ? window.syncView.mine(f, target) : f.workspaceId === target)) {
        select(f.id);
        if (f.sizeWarning) {
          window.syncView.warn(f.id, f.sizeWarning);
          const q = f.broad ? t('project.broadConfirm', Object.assign({ what: t('project.broad.' + f.broad) }, big(f.sizeWarning))) : t('project.bigConfirm', big(f.sizeWarning));
          if (window.confirm(q)) await startSync(f);
        }
      }
    } catch (e) { if (target === subId) { note = ow.message(e); noteLang = window.i18n.lang; } }
    finally { busy = false; render(); onChange(); }
  }
  function render() {
    if (!root) return;
    root.textContent = '';
    const head = el('div', { className: 'project-head' }, el('h3', { textContent: t('project.title') }),
      el('button', { type: 'button', className: 'primary small', disabled: !connected || busy, textContent: t(busy ? 'common.loading' : 'project.choose'), onclick: choose }));
    root.append(head, el('p', { className: 'muted', textContent: t(connected ? 'project.note' : 'project.connectFirst') }));
    const list = el('div', { className: 'project-list' }); list.setAttribute('role', 'list');
    const item = (id, name, sub) => {
      const b = el('button', { type: 'button', className: 'project-item' }, el('strong', { textContent: name }), el('span', { className: 'muted', textContent: sub }));
      b.dataset.project = id; b.setAttribute('role', 'listitem');
      b.setAttribute('aria-current', String((projectId() || '') === id));
      b.disabled = busy;
      b.addEventListener('click', () => select(id));
      return b;
    };
    list.append(item('', t('project.workspace'), ''));
    for (const f of folders()) {
      const b = item(f.id, base(f.localPath), plain(f.localPath) + ' · ' + window.syncView.statusLine(f));
      if (f.status && f.status.error && f.status.error.message) b.title = f.status.error.code + ': ' + f.status.error.message;
      list.append(b);
    }
    if (projectId() && !current()) list.append(item(projectId(), t('project.missing'), ''));
    root.append(list);
    const f = current();
    if (f) {
      root.append(el('p', { className: 'muted project-path', textContent: t('sync.cloud', { p: f.remotePath }) }));
      const warn = window.syncView.warning(f.id);
      if (f.mode === 'local') {
        root.append(el('p', { className: 'status warn', textContent: warn ? t('project.big', big(warn)) : t('project.localOnly') }));
        root.append(el('button', { type: 'button', className: 'small', textContent: t('project.startSync'), disabled: !connected,
          onclick: async () => { try { await startSync(f); } catch (e) { note = ow.message(e); noteLang = window.i18n.lang; } render(); onChange(); } }));
      } else if (!ready()) root.append(el('p', { className: 'status warn', textContent: t('project.wait') }));
      else { const n = window.syncView.pending(f); if (n) root.append(el('p', { className: 'muted', textContent: t('project.notSyncedYet', { n }) })); }
      root.append(el('p', { className: 'muted project-ignore', textContent: t('project.ignoreNote') }));
    }
    if (projectId() && !f) root.append(el('p', { className: 'status warn', textContent: t('project.missing') }));
    if (note) root.append(el('p', { className: 'status error', textContent: noteLang === window.i18n.lang ? note : t('common.actionFailed') }));
  }
  function show(id, isConnected) {
    if (subId !== id) {
      subId = id; note = '';
      if (!selected.has(id)) selected.set(id, store.get('ow.project.' + id));
    }
    connected = !!isConnected; render();
  }
  function init(container, options = {}) {
    root = container; onChange = options.onChange || onChange; onOpen = options.onOpen || null;
    window.syncView.subscribe(() => { render(); onChange(); });
  }
  window.projectView = { init, show, render, projectId, ready, label, select };
})();
