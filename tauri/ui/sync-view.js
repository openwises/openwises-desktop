'use strict';
// Folder sync card: choose a folder, one mode per folder, one status line, conflicts.
(function () {
  const { t } = window.i18n;
  let root = null, subId = null, connected = false, folders = new Map(), open = new Set(), warnings = new Map();
  const observers = new Set();
  const skippedOpen = new Map();
  function changed() { for (const f of observers) f(); }
  function put(f) { folders.set(f.id, f); changed(); }
  // 0.3.47 (node 1.0.28): one workspace per account per node. A folder belongs to its seat, and to every
  // seat of the same account on the same node (same `shared` key): Claude, Codex and terminal seats see it.
  const sharedKeys = new Map(), keyAsked = new Map();
  function refreshKey(id) {
    if (!id) return Promise.resolve(null);
    const p = Promise.resolve().then(() => ow.invoke('sync_shared_key', { subId: id })).catch(() => null).then(k => {
      const before = sharedKeys.get(id) || null; sharedKeys.set(id, k || null);
      if ((k || null) !== before) { changed(); render(); }
      return k || null;
    });
    keyAsked.set(id, Date.now());
    return p;
  }
  function mine(f, id) {
    if (!f || !id) return false;
    if (f.workspaceId === id) return true;
    if (!f.shared) return false;
    if (!keyAsked.has(id) || Date.now() - keyAsked.get(id) > 30000) refreshKey(id);
    return sharedKeys.get(id) === f.shared;
  }
  function forSub(id) { return [...folders.values()].filter(f => mine(f, id)); }
  async function chooseFolder(id) {
    const v = await ow.invoke('sync_choose', { subId: id, mode: 'live' });
    if (v) put(v);
    return v;
  }

  // The one status line (same rules as the 0.1 engine strings).
  function statusLine(f) {
    if (f.mode === 'local') return t('sync.s.local');
    if (f.mode === 'live' && !f.status) return t('sync.s.live');
    if (f.mode === 'cloud') return t('sync.s.cloud');
    const s = f.status || { state: 'stopped' };
    const code = s.error && s.error.code;
    switch (s.state) {
      case 'connecting': return t('sync.s.connecting');
      case 'syncing': return s.progress && s.progress.total ? t('sync.s.progress', { done: s.progress.done, total: s.progress.total }) : t('sync.s.syncing');
      case 'conflict': return t('sync.s.conflict', { n: s.conflicts.length });
      case 'offline':
        if (code === 'AUTH') return t('sync.s.auth');
        if (code === 'HOSTKEY') return t('sync.s.hostkey');
        if (code === 'NO_PYTHON') return t('sync.s.nopython');
        if (code === 'PROJECT') return t('project.missing');
        return t('sync.s.offline');
      case 'error':
        if (code === 'LOCAL_MISSING') return t('sync.s.localMissing');
        if (code === 'LOCKED') return t('sync.s.locked');
        if (code === 'LOCAL_EMPTIED') return t('sync.s.emptied', { side: t('sync.side.local') });
        if (code === 'CLOUD_EMPTIED') return t('sync.s.emptied', { side: t('sync.side.cloud') });
        return t('sync.s.error', { msg: s.error ? s.error.message : '' });
      case 'synced': {
        if (code === 'PARTIAL') return t('sync.s.partial', { msg: s.error.message });
        const mins = Math.floor((Date.now() - (s.lastSyncedAt || Date.now())) / 60000);
        if (mins < 1) return t('sync.s.now');
        if (mins < 60) return t('sync.s.min', { n: mins });
        return t('sync.s.hour', { n: Math.floor(mins / 60) });
      }
      default: return t('sync.s.stopped');
    }
  }

  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  let message = '', messageLang = window.i18n.lang;
  function error(e) { message = ow.message(e); messageLang = window.i18n.lang; }

  function render() {
    if (!root) return;
    root.textContent = '';
    root.append(el('h3', { textContent: t('sync.title') }), el('p', { className: 'muted', textContent: t('sync.note') }));
    const choose = el('button', { type: 'button', className: 'primary', textContent: t('sync.choose'), disabled: !connected });
    choose.addEventListener('click', async () => {
      message = '';
      try { const f = await chooseFolder(subId); if (f && window.projectView) window.projectView.select(f.id); }
      catch (e) { error(e); }
      render();
    });
    root.append(choose);
    if (!connected) root.append(el('p', { className: 'muted', textContent: t('sync.connectFirst') }));
    if (message) root.append(el('p', { className: 'status error', textContent: messageLang === window.i18n.lang ? message : t('common.actionFailed') }));
    const list = forSub(subId);
    if (!list.length) { root.append(el('p', { className: 'muted', textContent: t('sync.none') })); return; }
    for (const f of list) {
      const box = el('div', { className: 'sync-folder' });
      // 0.3.58 local-first: 本机优先 is the only mode shown; 仅云端 / 实时同步到云端 are advanced and need 「云端工作区」.
      const cloud = !window.owCloud || window.owCloud.on();
      box.append(el('div', { className: 'sync-path', textContent: String(f.localPath).replace(/^\\\\\?\\/, '') }));
      if (cloud) box.append(el('div', { className: 'sync-cloud', textContent: t('sync.cloud', { p: f.remotePath }) }));
      const sel = el('select');
      sel.setAttribute('aria-label', t('sync.advanced'));
      for (const m of (f.mode === 'live' ? ['live', 'sync', 'cloud'] : ['sync', 'local', 'cloud'])) sel.append(el('option', { value: m, textContent: t('sync.mode.' + m), selected: f.mode === m }));
      sel.addEventListener('change', async () => { try { put(await ow.invoke('sync_set_mode', { id: f.id, mode: sel.value })); } catch (e) { error(e); } render(); });
      const line = el('button', { type: 'button', className: 'sync-line', textContent: statusLine(f) });
      // The raw reason stays one hover away for support reports.
      if (f.status && f.status.error && f.status.error.message) line.title = f.status.error.code + ': ' + f.status.error.message;
      line.addEventListener('click', async () => {
        if (f.status && f.status.state === 'conflict') { open.has(f.id) ? open.delete(f.id) : open.add(f.id); render(); return; }
        try { put(await ow.invoke('sync_now', { id: f.id })); } catch (e) { error(e); } render();
      });
      if (cloud || f.mode !== 'live') box.append(el('div', { className: 'row' }, el('span', { className: 'muted sync-adv', textContent: t('sync.advanced') }), sel, line));
      else box.append(el('div', { className: 'row' }, el('span', { className: 'ow-badge sync-mode-live', textContent: t('sync.mode.live') }), line));
      const all = (f.status && f.status.large) || [];
      const large = all.filter(x => !x.reason), skipped = all.filter(x => x.reason);
      if (large.length) box.append(el('p', { className: 'sync-warn', textContent: t('sync.large', { n: large.length }) }));
      if (skipped.length) {
        // Files skipped this round (busy, no permission, online-only); retried automatically.
        const d = el('details', { className: 'sync-skipped' }, el('summary', { textContent: t('sync.skipped', { n: skipped.length }) }));
        // 0.3.51: open state kept across the frequent re-renders.
        d.open = !!skippedOpen.get(f.id); d.addEventListener('toggle', () => skippedOpen.set(f.id, !!d.open));
        const ul = el('ul');
        for (const x of skipped.slice(0, 50)) ul.append(el('li', { textContent: x.path + ' — ' + t('sync.reason.' + (['busy', 'denied', 'online-only', 'stalled'].includes(x.reason) ? x.reason : 'unreadable')) }));
        if (skipped.length > 50) ul.append(el('li', { textContent: '…' }));
        d.append(ul); box.append(d);
      }
      const conflicts = (f.status && f.status.conflicts) || [];
      if (conflicts.length && open.has(f.id)) {
        const ul = el('ul', { className: 'conflicts' });
        for (const c of conflicts) {
          const li = el('li', {}, el('strong', { textContent: c.path }), el('p', { textContent: c.kind === 'type' ? t('sync.conflictType') : t('sync.conflictBody') }));
          const row = el('div', { className: 'row' });
          for (const [choice, key] of [['local', 'sync.keepLocal'], ['cloud', 'sync.keepCloud'], ['both', 'sync.keepBoth']]) {
            const b = el('button', { type: 'button', className: 'small', textContent: t(key) });
            b.addEventListener('click', async () => {
              try { const r = await ow.invoke('sync_resolve', { id: f.id, path: c.path, choice }); if (r && r.ok === false && r.message) message = r.message; }
              catch (e) { error(e); }
              render();
            });
            row.append(b);
          }
          li.append(row); ul.append(li);
        }
        box.append(ul);
      }
      const rm = el('button', { type: 'button', className: 'small', textContent: t('sync.remove') });
      rm.addEventListener('click', async () => {
        if (!window.confirm(t('sync.removeConfirm'))) return;
        try { await ow.invoke('sync_remove', { id: f.id }); folders.delete(f.id); changed(); } catch (e) { error(e); }
        render();
      });
      box.append(rm);
      root.append(box);
    }
  }

  async function load() {
    try {
      const list = await ow.invoke('sync_list');
      if (Array.isArray(list)) {
        const seen = new Set();
        for (const f of list) { if (f && f.id) { folders.set(f.id, f); seen.add(f.id); } }
        for (const id of [...folders.keys()]) if (!seen.has(id)) folders.delete(id);
        changed();
      }
    } catch {}
    render();
  }

  function init(container) {
    root = container;
    ow.listen('sync-status', v => { put(v); render(); });
    load();
    setInterval(() => { if (!document.hidden) render(); }, 60000); // keeps "n min ago" fresh (not while hidden)
    // 0.3.60 P0 (hello): a local-first folder that an open conversation uses but whose node copy is not
    // running or went offline (seat revoked/changed, network) is resumed through the seat on screen, quietly, with
    // a growing pause between tries; the copy then completes local -> node.
    setInterval(resumeStalled, 20000);
    setTimeout(resumeStalled, 4000);
  }
  // 0.3.44 P0 (本地文件夹也可以工作): a local-only folder that a conversation, the folder panel or a cloud
  // tool uses switches to live sync silently. Never a home folder or a volume root; a folder above the size
  // warning (5,000 files) asks first, and only when the user acted (ask).
  function fmtSize(bytes) { const u = ['B', 'KB', 'MB', 'GB', 'TB']; let n = Number(bytes) || 0, i = 0; while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; } return (i ? n.toFixed(1) : String(n)) + ' ' + u[i]; }
  async function ensureLive(id, opts) {
    const f = folders.get(id);
    // 0.3.45: a local-first folder chosen in the panel or the file list gets its node copy now (it is
    // deleted when the last tab on it closes, on quit, or at the latest on the next connect).
    // 0.3.47: through the seat on screen when it reaches the same account workspace (the folder's own seat may be gone).
    // 0.3.60 P0 (hello): always through the seat on screen; the node side (folder_seat) keeps the folder's
    // own seat when that one is connected, else moves the folder to this seat (same account workspace). Going through
    // the folder's saved seat when it was revoked left the copy stopped (同步已暂停, Files: not found).
    const via = subId || (f && f.workspaceId);
    if (f && f.mode === 'live') { if (!f.status || f.status.state === 'stopped' || f.status.state === 'offline') await liveStart(via, id); return true; }
    if (!f || f.mode !== 'local') return true;
    // 0.3.45 (local-first): the folder becomes 「本机优先」 (live): it stays on this computer;
    // the node gets a private temporary copy only while a conversation uses it (liveStart / liveEnd).
    if (window.owFolderRules && window.owFolderRules.isHomeOrRoot(f.localPath)) return false;
    const w = warnings.get(id);
    if (w && !(opts && (opts.accepted || opts.ask && window.confirm(t('project.bigConfirm', { files: (w.capped ? '>' : '') + w.files, size: fmtSize(w.bytes) }))))) return false;
    const v = await ow.invoke('sync_set_mode', { id, mode: 'live' });
    if (v) put(v);
    await liveStart(via, id);
    ow.invoke('ui_log', { msg: 'project: local-only folder set to local-first (' + ((opts && opts.from) || 'panel') + ')' }).catch(() => {});
    return true;
  }
  const resumeTry = new Map();
  async function resumeStalled() {
    if (!subId || !connected || !window.terminals || !window.terminals.inFolder) return;
    for (const f of folders.values()) {
      // 0.3.61: a 「同步到云端」 change made while a conversation used the folder applies once none does.
      let want = null; try { want = localStorage.getItem('ow.syncWant.' + f.id); } catch {}
      if (want && !window.terminals.inFolder(f.id).length) {
        try { localStorage.removeItem('ow.syncWant.' + f.id); } catch {}
        if (want !== f.mode && (want === 'sync' || want === 'live')) { try { put(await ow.invoke('sync_set_mode', { id: f.id, mode: want })); ow.invoke('ui_log', { msg: 'sync: cloud sync change applied after the conversation' }).catch(() => {}); } catch {} }
        continue;
      }
      if (f.mode !== 'live' || !window.terminals.inFolder(f.id).length) continue;
      const st = f.status && f.status.state;
      if (f.status && st !== 'offline' && st !== 'stopped') { resumeTry.delete(f.id); continue; }
      const r = resumeTry.get(f.id) || { n: 0, at: 0 };
      if (Date.now() < r.at) continue;
      resumeTry.set(f.id, { n: r.n + 1, at: Date.now() + Math.min(300000, 20000 * Math.pow(2, r.n)) });
      try { await liveStart(subId, f.id); ow.invoke('ui_log', { msg: 'sync: resumed a stalled local-first copy (try ' + (r.n + 1) + ')' }).catch(() => {}); }
      catch (e) { ow.invoke('ui_log', { msg: 'sync: resume failed: ' + ((e && e.code) || 'error') + ' (' + String((e && e.message) || '').slice(0, 80) + ')' }).catch(() => {}); }
    }
  }
  // One queue per folder: a start never overlaps the deletion of the previous copy.
  const liveQ = new Map();
  function queue(id, fn) { const p = (liveQ.get(id) || Promise.resolve()).catch(() => {}).then(fn); liveQ.set(id, p); return p; }
  function liveStart(subId0, id) {
    return queue(id, async () => { const v = await ow.invoke('sync_live_start', { subId: subId0, id }); if (v) put(v); return v; });
  }
  function liveEnd(subId0, id) {
    return queue(id, async () => {
      await ow.invoke('sync_live_end', { subId: subId0, id });
      const f = folders.get(id); if (f) put(Object.assign({}, f, { status: null }));
      ow.invoke('ui_log', { msg: 'project: local-first folder: node copy deleted (conversation ended)' }).catch(() => {});
    });
  }
  window.syncView = { ensureLive, liveStart, liveEnd, reload: load, init, render, show(id, isConnected) { subId = id; connected = !!isConnected; message = ''; if (isConnected) refreshKey(id); render(); }, mine, forSub, refreshKey, statusLine,
    list: () => [...folders.values()], put, drop(id) { folders.delete(id); changed(); render(); }, pending: f => ((f.status && f.status.large) || []).filter(x => x.reason).length + ((f.status && f.status.conflicts) || []).length,
    warn(id, w) { warnings.set(id, w); }, warning(id) { const f = folders.get(id); return f && f.mode === 'local' ? warnings.get(id) || null : null; }, subscribe(fn) { observers.add(fn); return () => observers.delete(fn); }, choose: chooseFolder };
})();
