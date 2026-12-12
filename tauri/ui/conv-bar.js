'use strict';
// Per-conversation folder bar under the terminal (「项目或文件夹 ▾」) and its ONE panel (0.3.41):
// the folder list (整个工作区 + local folders, sync on/off and 移除 per row, 「+ 打开本机
// 文件夹…」), then the selected folder's files, one 加密 row with a ?, and 最近删除. Nothing here
// navigates away from the conversation. Also: the remove-folder dialog and toasts.
(function () {
  const { t } = window.i18n;
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  let bar = null, pop = null, parts = null, dialog = null, toastBox = null, hooks = {};
  let popOpen = false, note = '', added = null;
  let trash = { subId: null, items: [], loading: false };
  const plain = p => String(p || '').replace(/^\\\\\?\\/, '');
  const base = p => plain(p).split(/[\\/]/).filter(Boolean).pop() || '';
  // Long paths keep both ends: C:\Users\me\…\clients\site
  function middle(text, max = 46) {
    const s = String(text || '');
    if (s.length <= max) return s;
    const keep = max - 1, head = Math.ceil(keep * 0.45);
    return s.slice(0, head) + '…' + s.slice(s.length - (keep - head));
  }
  // /home/<user>/workspace/x -> ~/workspace/x (the cloud account's home).
  const tilde = p => String(p || '').replace(/^\/(?:home\/[^/]+|root)(?=\/|$)/, '~');
  function size(bytes) {
    const u = ['B', 'KB', 'MB', 'GB', 'TB']; let n = Number(bytes) || 0, i = 0;
    while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
    return (i ? n.toFixed(1) : String(n)) + ' ' + u[i];
  }
  // Inline icons (emoji fonts are missing on some Linux desktops).
  function icon(kind) {
    const ns = 'http://www.w3.org/2000/svg';
    if (!document.createElementNS) return el('span', { className: 'conv-ico' });
    const svg = document.createElementNS(ns, 'svg'); svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('class', 'conv-ico'); svg.setAttribute('aria-hidden', 'true');
    const p = document.createElementNS(ns, 'path');
    p.setAttribute('d', kind === 'folder' ? 'M1.5 3.5h4.2l1.5 1.6h7.3v8.4H1.5z' : kind === 'lock' ? 'M3.5 7.5h9v6h-9zM5.5 7.5V5.2a2.5 2.5 0 0 1 5 0v2.3' : 'M4.5 12.5h7.2a3 3 0 0 0 .3-6 4 4 0 0 0-7.7.9 2.6 2.6 0 0 0 .2 5.1z');
    p.setAttribute('fill', 'none'); p.setAttribute('stroke', 'currentColor'); p.setAttribute('stroke-width', '1.4'); p.setAttribute('stroke-linejoin', 'round');
    svg.append(p);
    return svg;
  }
  const sub = () => (hooks.subId ? hooks.subId() : null);
  // 0.3.58 local-first: the cloud workspace parts show only with 「云端工作区」 on (Settings).
  const cloudOn = () => !window.owCloud || window.owCloud.on();
  // A 0.3.58 conversation without a folder runs in an empty scratch folder on the node (not the workspace).
  function scratchTab(x) { const m = x && x.session && window.sessionsView && window.sessionsView.find ? window.sessionsView.find(x.session) : null; return !!(m && m.scratch); }
  // An open chat says where it really runs (an old one: the whole workspace); a new one follows the switch.
  const noFolderIsWs = s => (s.tab && s.tab.session && window.sessionsView && window.sessionsView.find ? !scratchTab(s.tab) : cloudOn());
  const connected = () => !!(hooks.connected && hooks.connected());
  const folders = () => (window.syncView.forSub ? window.syncView.forSub(sub()) : window.syncView.list().filter(f => f.workspaceId === sub()));
  function folderOf(id) { return id ? folders().find(f => f.id === id) || null : null; }
  const tab = () => (hooks.activeTab ? hooks.activeTab() : null);
  // The folder shown: the active conversation's own folder, else the one a new conversation gets.
  function shown() {
    const x = tab();
    if (x) return { id: x.projectId || null, tab: x, joined: (x.addedDirs || []).filter(j => j !== (x.projectId || null) && folderOf(j)) };
    return { id: window.projectView ? window.projectView.projectId() : null, tab: null, joined: [] };
  }
  function convMeta(x) { return x && x.session && window.sessionsView && window.sessionsView.meta ? window.sessionsView.meta(x.session) : null; }
  function convTitle(x) {
    const m = convMeta(x);
    if (m) return m.title;
    if (x) return x.kind === 'shell' ? t('term.tabShell') : (x.kind === 'claude' ? 'Claude' : 'Codex');
    return t('conv.newConversation');
  }
  // 0.3.46: cloud-only placeholders (OneDrive and others) are counted apart, not as 未同步.
  const skipped = f => ((f && f.status && f.status.large) || []).filter(x => x.reason && x.reason !== 'online-only');
  const cloudOnly = f => ((f && f.status && f.status.large) || []).filter(x => x.reason === 'online-only').length;
  const conflicts = f => (f && f.status && f.status.conflicts) || [];
  // The chip: 已同步 / 同步中 N / N 个文件未同步 / 未同步到云端 / 仅云端.
  function chip(f) {
    if (!f) return null;
    if (f.mode === 'cloud') return { kind: 'cloud', text: t('conv.cloudOnly') };
    if (f.mode === 'local') return { kind: 'off', text: t('conv.notSynced') };
    const s = f.status || { state: 'stopped' };
    const pending = skipped(f).length + conflicts(f).length;
    if (s.state === 'syncing' || s.state === 'connecting') {
      // 0.3.46: 已上传 120/720 (files done in this pass).
      const p = s.progress;
      return { kind: 'busy', text: p && p.total ? t('conv.uploadedN', { d: Math.min(p.done, p.total), t: p.total }) : t('conv.syncing') };
    }
    if (pending) return { kind: 'warn', text: t('conv.pending', { n: pending }) };
    if (s.state === 'synced') return { kind: 'ok', text: t('conv.synced') };
    // 0.3.60: offline = the copy reconnects by itself (sync-view resumes it), not 「同步已暂停」.
    if (s.state === 'offline') return { kind: 'busy', text: t('sync.s.connecting') };
    if (s.state === 'stopped') return { kind: 'off', text: t('conv.paused') };
    return { kind: 'warn', text: window.syncView.statusLine(f) };
  }
  function revealLabel() {
    const n = (typeof navigator !== 'undefined' && navigator) || {};
    const p = String((n.userAgentData && n.userAgentData.platform) || n.platform || '');
    return t(/Win/i.test(p) ? 'conv.revealWin' : /Mac/i.test(p) ? 'conv.revealMac' : 'conv.revealOther');
  }
  function fail(e) { note = window.ow.message(e); }
  function helpLink(ref) {
    const b = el('button', { type: 'button', className: 'help-link', textContent: '↗', title: t('common.helpShort') });
    b.setAttribute('aria-label', t('common.helpShort'));
    b.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (window.owHelp) window.owHelp(ref); });
    return b;
  }
  function action(text, fn, opts = {}) {
    const b = el('button', { type: 'button', className: 'small' + (opts.danger ? ' danger' : ''), textContent: text, disabled: !!opts.disabled });
    b.addEventListener('click', async () => { note = ''; try { await fn(); } catch (e) { fail(e); } render(); });
    return b;
  }

  // 立即同步 (0.3.19): immediate feedback, then why each stuck file is stuck and what to do.
  const nowBusy = new Set(), nowResult = new Map();
  async function syncNowRun(f) {
    if (nowBusy.has(f.id)) return;
    nowBusy.add(f.id); nowResult.delete(f.id); note = ''; render();
    try {
      // 0.3.60: 立即同步 always works, also for a folder whose node copy is not running or went offline
      // (e.g. after a seat change): the copy restarts through the seat on screen first.
      const st = f.status && f.status.state;
      if (f.mode === 'live' && (!f.status || st === 'offline' || st === 'stopped') && window.syncView.liveStart) {
        const r = await window.syncView.liveStart(sub(), f.id); if (r) window.syncView.put(r);
      }
      const v = await window.ow.invoke('sync_now', { id: f.id });
      window.syncView.put(v);
      nowResult.set(f.id, { n: skipped(v).length + conflicts(v).length });
    } catch (e) { fail(e); }
    nowBusy.delete(f.id); render();
  }
  function syncNowButton(f) {
    const busy = nowBusy.has(f.id);
    const b = el('button', { type: 'button', className: 'small', textContent: busy ? t('sync.nowRunning') : t('conv.syncNow'), disabled: busy || !connected() });
    b.dataset.syncNow = f.id;
    b.addEventListener('click', () => syncNowRun(f));
    return b;
  }
  const FIX_REASONS = ['busy', 'denied', 'online-only', 'stalled', 'no-key', 'bad-key', 'unreadable'];
  function skippedGroups(f, list, open) {
    const d = keepOpen(el('details', { className: 'drawer-skipped' }, el('summary', { textContent: t('sync.skipped', { n: list.length }) })), 'skipped:' + f.id);
    if (open) d.open = true;
    const groups = new Map();
    for (const y of list) { const r = FIX_REASONS.includes(y.reason) ? y.reason : 'unreadable'; if (!groups.has(r)) groups.set(r, []); groups.get(r).push(y); }
    for (const r of FIX_REASONS) {
      const g = groups.get(r);
      if (!g) continue;
      const sec = el('div', { className: 'skip-group' });
      sec.dataset.reason = r;
      sec.append(el('strong', { textContent: t('badge.r.' + r) + ' · ' + g.length }), el('p', { className: 'muted', textContent: t('sync.fix.' + r) }));
      const row = el('div', { className: 'row' });
      if (r === 'busy' || r === 'unreadable' || r === 'online-only' || r === 'stalled') row.append(syncNowButton(f));
      if (r === 'denied' || r === 'online-only' || r === 'unreadable' || r === 'busy') row.append(action(revealLabel(), () => window.ow.invoke('project_reveal', { id: f.id })));
      if (r === 'no-key' || r === 'bad-key') row.append(action(t('sync.enterKey'), () => { const i = document.querySelector('.conv-pop .enc-code, .enc-code'); if (i) { i.scrollIntoView({ block: 'center' }); i.focus(); } }));
      sec.append(row);
      const ul = el('ul');
      for (const y of g.slice(0, 20)) ul.append(el('li', { textContent: y.path }));
      if (g.length > 20) ul.append(el('li', { textContent: '…' }));
      sec.append(ul); d.append(sec);
    }
    return d;
  }

  const homeOrRoot = p => !!(window.owFolderRules && window.owFolderRules.isHomeOrRoot(plain(p)));
  // ------------------------------------------------------------ sync on/off (opt-in per folder)
  async function setSync(f, on) {
    if (on && f.mode !== 'sync' && homeOrRoot(f.localPath)) { note = t('folder.homeRefused'); return false; }
    if (on && f.mode !== 'sync') {
      const w = window.syncView.warning(f.id);
      if (w && !window.confirm(t('project.bigConfirm', { files: (w.capped ? '>' : '') + w.files, size: size(w.bytes) }))) return false;
    }
    window.syncView.put(await window.ow.invoke('sync_set_mode', { id: f.id, mode: on ? 'sync' : 'local' }));
    if (added && added.id === f.id) added = null;
    return true;
  }
  // 0.3.61: 「同步到云端」 per folder, always visible in the folder panel. Ticked = mode 'sync' (two-way, in
  // the background, a cloud copy is kept); unticked = local-first ('live': only a temporary copy during a chat).
  // The choice is the folder's saved mode (kept across restarts and seat changes). A folder a running conversation
  // uses changes when that conversation ends (its working copy is never pulled away), remembered meanwhile.
  const wantKey = id => 'ow.syncWant.' + id;
  // 0.3.63: one click ticks it and it stays ticked: the user's choice wins over every redraw and status
  // event until the change is saved (inFlight), and over a saved later change (ow.syncWant).
  const inFlight = new Map();
  function cloudWant(f) {
    if (inFlight.has(f.id)) return inFlight.get(f.id);
    let w = null; try { w = localStorage.getItem(wantKey(f.id)); } catch {}
    return w ? w === 'sync' : f.mode === 'sync';
  }
  async function setCloud(f, on) {
    if (on && homeOrRoot(f.localPath)) { note = t('folder.homeRefused'); return false; }
    if (on && f.mode !== 'sync') {
      const w = window.syncView.warning(f.id);
      if (w && !window.confirm(t('project.bigConfirm', { files: (w.capped ? '>' : '') + w.files, size: size(w.bytes) }))) return false;
    }
    const mode = on ? 'sync' : 'live';
    // Any open conversation on this folder (its own or joined, running or not) keeps its working copy: the change
    // waits for it (switching under it left the copy unsynced and live-only calls failing).
    const busy = window.terminals && window.terminals.inFolder ? window.terminals.inFolder(f.id).length > 0 : false;
    if (busy && f.mode !== mode && (f.mode === 'live' || f.mode === 'sync')) {
      try { localStorage.setItem(wantKey(f.id), mode); } catch {}
      toast(t('conv.syncAfterChat'));
      window.ow.invoke('ui_log', { msg: 'sync: cloud sync ' + (on ? 'on' : 'off') + ' after the conversation ends' }).catch(() => {});
      return true;
    }
    try { localStorage.setItem(wantKey(f.id), mode); } catch {}
    inFlight.set(f.id, on); render();
    try {
      if (f.mode !== mode) window.syncView.put(await window.ow.invoke('sync_set_mode', { id: f.id, mode }));
      try { localStorage.removeItem(wantKey(f.id)); } catch {}
    } catch (e) {
      try { localStorage.removeItem(wantKey(f.id)); } catch {}
      inFlight.delete(f.id); throw e;
    }
    inFlight.delete(f.id);
    window.ow.invoke('ui_log', { msg: 'sync: cloud sync ' + (on ? 'on' : 'off') }).catch(() => {});
    if (added && added.id === f.id) added = null;
    return true;
  }
  function cloudBox(f) {
    const cb = el('input', { type: 'checkbox', checked: cloudWant(f), disabled: !connected() || f.mode === 'cloud' });
    cb.dataset.cloudSync = f.id;
    cb.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); });
    cb.addEventListener('change', async () => { note = ''; const want = cb.checked; try { if (!(await setCloud(f, want))) cb.checked = !want; } catch (e) { cb.checked = !want; fail(e); } render(); });
    const label = el('label', { className: 'sync-check compact cloud-sync' }, cb, el('span', { textContent: t('conv.syncToCloud') }));
    label.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); });
    if (window.helpTip) label.append(window.helpTip(t('conv.syncTip')));
    return label;
  }
  function syncBox(f, compact) {
    const cb = el('input', { type: 'checkbox', checked: f.mode === 'sync', disabled: !connected() || f.mode === 'cloud' });
    cb.dataset.syncToggle = f.id;
    cb.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); });
    cb.addEventListener('change', async () => { note = ''; try { if (!(await setSync(f, cb.checked))) cb.checked = !cb.checked; } catch (e) { cb.checked = !cb.checked; fail(e); } render(); });
    const label = el('label', { className: 'sync-check' + (compact ? ' compact' : '') }, cb, el('span', { textContent: t('conv.syncToCloud') }));
    label.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); });
    return label;
  }

  // ------------------------------------------------------------ the bar
  function render() {
    if (!bar) return;
    bar.textContent = '';
    const id = sub();
    bar.hidden = !id;
    if (!id) { if (pop) pop.hidden = true; return; }
    const s = shown(), joined = s.joined || [];
    // 0.3.47: a folder picked in the conversation joined it (/add-dir): the chip names it, with the
    // conversation's own folder (「工作区 + a」) when that is not the whole workspace or several joined.
    const f = folderOf(s.id) || (!s.id && joined.length ? folderOf(joined[0]) : null);
    const pick = el('button', { type: 'button', className: 'conv-pick' });
    pick.id = 'conv-pick';
    pick.setAttribute('aria-haspopup', 'dialog'); pick.setAttribute('aria-expanded', String(popOpen));
    pick.title = s.tab ? t('conv.pickFor', { c: convTitle(s.tab) }) : t('conv.pickNew');
    const jn = joined.map(j => base(folderOf(j).localPath));
    let name = f ? base(f.localPath) : (s.id ? t('project.missing') : (noFolderIsWs(s) ? t('conv.workspace') : t('conv.noFolder')));
    if (s.id && jn.length) name = [name, ...jn].join(' + ');
    else if (!s.id && jn.length > 1) name = [t('conv.wsShort'), ...jn].join(' + ');
    if (jn.length) pick.dataset.joined = String(jn.length);
    // Always visible: name, the tail of the local path, ☁ when it syncs, 🔒 when encrypted.
    const parent = f ? plain(f.localPath).split(/[\\/]/).filter(Boolean).slice(-3, -1).join('/') : '';
    pick.append(icon(f || !noFolderIsWs(s) ? 'folder' : 'cloud'));
    // 0.3.62: the path tail and the folder name read as one path (no flex gap between them).
    pick.append(el('span', { className: 'conv-label' }, ...(parent ? [el('span', { className: 'conv-path', textContent: '…/' + parent + '/' })] : []), el('strong', { textContent: name })));
    if (f) {
      pick.title = plain(f.localPath);
      if (f.mode === 'sync') { const b = el('span', { className: 'conv-badge' }, icon('cloud')); b.title = t('conv.badgeSync'); pick.append(b); }
      if (f.encrypt) { const b = el('span', { className: 'conv-badge enc' }, icon('lock')); b.title = t('conv.badgeEnc'); pick.append(b); }
    }
    pick.append(el('span', { className: 'conv-caret', textContent: '▾' }));
    pick.addEventListener('click', () => togglePop());
    bar.append(el('span', { className: 'conv-lead muted', textContent: t('conv.folder') }), pick);
    const c = chip(f);
    if (c) {
      const b = el('button', { type: 'button', className: 'conv-chip ' + c.kind, textContent: c.text });
      b.dataset.chip = c.kind;
      b.addEventListener('click', () => togglePop(true));
      bar.append(b);
    }
    const nCloud = f && f.mode !== 'cloud' ? cloudOnly(f) : 0;
    if (nCloud) {
      const c2 = el('span', { className: 'conv-cloudonly muted', textContent: t('conv.cloudOnlyN', { n: nCloud }) });
      c2.dataset.cloudOnly = String(nCloud);
      if (window.helpTip) c2.append(' ', window.helpTip(t('conv.cloudOnlyTip')));
      bar.append(c2);
    }
    renderPop();
  }

  // ------------------------------------------------------------ picker popover
  function togglePop(force) {
    popOpen = force === undefined ? !popOpen : !!force;
    if (!popOpen) added = null;
    if (popOpen && connected() && cloudOn() && trash.subId !== sub()) loadTrash();
    render();
    if (popOpen && pop && pop.querySelector) { const first = pop.querySelector('[aria-current="true"]') || pop.querySelector('button'); if (first && first.focus) first.focus(); }
  }
  async function choose(id, accepted) {
    note = '';
    // 0.3.46: 「仍用这个」 already answered the size question; it is not asked twice.
    try { if (id) await window.syncView.ensureLive(id, { ask: true, accepted: !!accepted, from: accepted ? 'broad' : 'panel' }); if (hooks.pick) await hooks.pick(id || null); else if (window.projectView) window.projectView.select(id || null); }
    catch (e) { fail(e); }
    render();
  }
  async function addFolder() {
    const target = sub();
    if (!connected() || !target) return;
    note = '';
    try {
      // 0.3.44 P0: added with live sync at once (a folder above the size warning comes back local and
      // asks first, in choose() -> ensureLive); no 同步到云端 box to tick.
      const v = await window.ow.invoke('sync_choose', { subId: target, mode: 'live' });
      if (!v || target !== sub()) return render();
      // 0.3.41: a home folder or a volume root is refused right here (it holds the whole user's data).
      if (homeOrRoot(v.localPath)) {
        await window.ow.invoke('project_remove', { subId: target, id: v.id, deleteCloud: false }).catch(() => {});
        window.syncView.drop(v.id);
        note = t('folder.homeRefused'); popOpen = true; render();
        return null;
      }
      window.syncView.put(v);
      if (v.sizeWarning) window.syncView.warn(v.id, v.sizeWarning);
      added = { id: v.id, estimate: v.estimate || v.sizeWarning || null, broad: v.broad || null };
      // 0.3.46: a whole cloud-drive root (OneDrive, Dropbox, iCloud, Google Drive) suggests a project
      // folder inside it, with one click to pick another; it is not synced until the user goes on.
      if (v.broad && v.broad !== 'home') { popOpen = true; render(); return folderOf(v.id); }
      await choose(v.id);
      popOpen = true;
      render();
      return folderOf(v.id);
    } catch (e) { fail(e); }
    render();
    return null;
  }
  // 0.3.58: 「＋新对话」 → 「＋ 选本机文件夹…」: a local folder for a NEW conversation (nothing joins
  // the current one). Same checks as addFolder: a home folder or a volume root is refused.
  async function pickLocal() {
    const target = sub();
    if (!connected() || !target) return null;
    const v = await window.ow.invoke('sync_choose', { subId: target, mode: 'live' });
    if (!v || target !== sub()) return null;
    if (homeOrRoot(v.localPath)) {
      await window.ow.invoke('project_remove', { subId: target, id: v.id, deleteCloud: false }).catch(() => {});
      window.syncView.drop(v.id);
      toast(t('folder.homeRefused'));
      return null;
    }
    window.syncView.put(v);
    if (v.sizeWarning) window.syncView.warn(v.id, v.sizeWarning);
    return folderOf(v.id) || v;
  }
  function sections() {
    if (parts || !pop) return parts;
    // The files view (#files-view, kept by files-view.js) lives inside the panel.
    const fv = document.getElementById && document.getElementById('files-view');
    pop.textContent = '';
    parts = { list: el('div', { className: 'cp-list' }), folder: el('section', { className: 'cp-folder' }), files: el('section', { className: 'cp-files' }), enc: el('div', { className: 'cp-enc' }), trash: el('section', { className: 'cp-trash' }) };
    if (fv) parts.files.append(fv);
    pop.append(parts.list, parts.folder, parts.files, parts.enc, parts.trash);
    return parts;
  }
  function renderPop() {
    if (!pop) return;
    pop.hidden = !popOpen;
    const P = sections();
    if (!P) return;
    pop.setAttribute('role', 'dialog');
    for (const k of ['list', 'folder', 'enc', 'trash']) P[k].textContent = '';
    if (!popOpen) return;
    // 0.3.51: a whole-workspace conversation with a joined folder shows that folder's card.
    const s = shown(), joined = s.joined || [], f = folderOf(s.id) || (!s.id && joined.length ? folderOf(joined[0]) : null);
    const title = el('p', { className: 'conv-pop-title', textContent: s.tab ? t('conv.pickFor', { c: convTitle(s.tab) }) : t('conv.pickNew') });
    // 0.3.46 P0: a folder picked here joins the current conversation (no new one) and is the default for new ones.
    P.list.append(s.tab && window.helpTip ? el('div', { className: 'conv-pop-head row' }, title, window.helpTip(t('conv.pickTip'))) : title);
    const list = el('div', { className: 'conv-list' }); list.setAttribute('role', 'listbox');
    const row = (id, title, subline, f) => {
      const own = (s.id || '') === (id || '') && !(!id && joined.length), joins = !!id && joined.includes(id);
      const r = el('div', { className: 'conv-opt' + (own || joins ? ' on' : '') + (joins ? ' joined' : '') });
      const b = el('button', { type: 'button', className: 'conv-opt-main' }, el('strong', { textContent: title }), ...(joins ? [el('span', { className: 'ow-badge conv-joined', textContent: t('conv.joined') })] : []), el('span', { className: 'muted', textContent: subline }));
      b.setAttribute('role', 'option'); b.setAttribute('aria-current', String(own || joins));
      b.dataset.folder = id || '';
      if (subline) b.title = subline;
      b.addEventListener('click', () => choose(id));
      r.append(b);
      if (f) {
        if (f.mode !== 'cloud') r.append(cloudBox(f));
        // 0.3.40: every local folder can be removed here (sync stops; local files untouched).
        const x = el('button', { type: 'button', className: 'small conv-rm', textContent: t('common.remove') });
        x.title = t('conv.rm.simple'); x.setAttribute('aria-label', t('conv.rm.tip') + ' · ' + base(f.localPath)); x.dataset.rmFolder = f.id;
        x.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (joins) removeJoined(f.id); else confirmRemove(f.id); });
        r.append(x);
      }
      return r;
    };
    const ws = hooks.workspace ? hooks.workspace() : '';
    // 0.3.58: the first row is 「＋ 选本机文件夹」; 整个工作区 only with 「云端工作区」 on.
    const add = el('button', { type: 'button', className: 'conv-add', textContent: t('conv.addFolder'), disabled: !connected() });
    add.addEventListener('click', () => addFolder());
    P.list.append(add);
    if (noFolderIsWs(s) || cloudOn()) list.append(row('', t('conv.workspace'), ws ? '☁ ' + tilde(ws) : '', null));
    else if (!s.id && !joined.length) list.append(row('', t('conv.noFolder'), t('conv.noFolderSub'), null));
    // 0.3.57: only this conversation's folders (its own and the ones it joined); without a
    // conversation, only the folder chosen for the next one. Other conversations' folders are not listed.
    const mineConv = id => id === (s.id || null) || joined.includes(id) || (!!added && added.id === id);
    for (const x of folders().filter(x => mineConv(x.id))) list.append(row(x.id, base(x.localPath), middle(plain(x.localPath), 52), x));
    P.list.append(list);
    if (added && folderOf(added.id) && folderOf(added.id).mode === 'local') {
      const e = added.estimate;
      P.list.append(el('p', { className: 'conv-added', textContent: t('conv.addedNote', { p: base(folderOf(added.id).localPath) }) + (e ? ' ' + t('conv.addedSize', { n: (e.capped ? '>' : '') + e.files, s: size(e.bytes) }) : '') }));
    }
    if (added && added.broad && added.broad !== 'home' && folderOf(added.id) && folderOf(added.id).mode === 'local') {
      const id = added.id;
      const box = el('div', { className: 'conv-broad status warn' });
      box.dataset.broad = added.broad;
      box.append(el('p', { textContent: t('folder.broadSuggest', { what: t('project.broad.' + added.broad) }) }));
      const other = el('button', { type: 'button', className: 'small primary', textContent: t('folder.pickAnother') });
      other.dataset.act = 'pick-other';
      other.addEventListener('click', async () => {
        added = null;
        await window.ow.invoke('project_remove', { subId: sub(), id, deleteCloud: false }).catch(() => {});
        window.syncView.drop(id);
        await addFolder();
      });
      const keep = el('button', { type: 'button', className: 'small', textContent: t('folder.useAnyway') });
      keep.addEventListener('click', async () => { added = null; await choose(id, true); render(); });
      box.append(el('div', { className: 'row' }, other, keep));
      P.list.append(box);
    }
    if (note) P.list.append(el('p', { className: 'status error', textContent: note }));
    // The selected folder: sync state, files that did not sync, conflicts.
    if (f) {
      // 0.3.46: one progress line only (the row below shows it once the node copy runs).
      if (f.mode === 'live' && !f.status) P.folder.append(el('p', { className: 'drawer-line live-line', textContent: t('sync.s.live') }));
      if (f.mode === 'sync' || f.mode === 'live') {
        const line = el('p', { className: 'drawer-line', textContent: window.syncView.statusLine(f) });
        if (f.status && f.status.error && f.status.error.message) line.title = f.status.error.code + ': ' + f.status.error.message;
        const acts = el('div', { className: 'row drawer-actions' }, line, syncNowButton(f), action(revealLabel(), () => window.ow.invoke('project_reveal', { id: f.id })));
        P.folder.append(acts);
      }
      const lst = skipped(f), res = nowResult.get(f.id);
      if (res) P.folder.append(el('p', { className: 'status ' + (res.n ? 'warn' : 'ok'), textContent: res.n ? t('sync.nowStuck', { n: res.n }) : t('sync.nowDone') }));
      if (lst.length) P.folder.append(skippedGroups(f, lst, !!res));
      const cs = conflicts(f);
      if (cs.length) {
        const ul = el('ul', { className: 'conflicts' });
        for (const c of cs.slice(0, 30)) {
          const li = el('li', {}, el('strong', { textContent: c.path }), el('p', { className: 'muted', textContent: c.kind === 'type' ? t('sync.conflictType') : t('sync.conflictBody') }));
          const r = el('div', { className: 'row' });
          for (const [choice, key] of [['local', 'sync.keepLocal'], ['cloud', 'sync.keepCloud'], ['both', 'sync.keepBoth']]) {
            r.append(action(t(key), async () => { const o = await window.ow.invoke('sync_resolve', { id: f.id, path: c.path, choice }); if (o && o.ok === false && o.message) note = o.message; }, { disabled: !connected() }));
          }
          li.append(r); ul.append(li);
        }
        P.folder.append(el('h4', { textContent: t('conv.conflicts', { n: cs.length }) }), ul);
      }
    }
    // 0.3.51: 「加密此文件夹」 sits in the folder card (top), not between the file list and 最近删除.
    if (window.encryption && window.encryption.row && (f || cloudOn())) { const host = f ? P.folder : P.enc; host.prepend(window.encryption.row(f)); }
    if (cloudOn() && trash.subId === sub() && trash.items.length) {
      const d = keepOpen(el('details', { className: 'drawer-trash-list' }), 'trash:' + sub());
      d.append(el('summary', { textContent: t('conv.recentlyDeleted', { n: trash.items.length }) }));
      const ul = el('ul');
      for (const it of trash.items) {
        const li = el('li', {}, el('span', { textContent: trashLabel(it) + ' · ' + window.i18n.fmtTime(it.time) + ' · ' + t('conv.keptUntil', { d: window.i18n.fmtDate(it.time + 30 * 86400) }) }));
        li.append(action(t('conv.undo'), () => restore(it), { disabled: !connected() }));
        ul.append(li);
      }
      d.append(ul); P.trash.append(d); // its own section at the bottom, with a divider (style.css .cp-trash)
    }
  }

  // 0.3.51: sync events re-render this panel several times a second; a <details> keeps
  // its open state across renders (it closed again right after a click before).
  const openState = new Map();
  function keepOpen(d, key) {
    d.open = !!openState.get(key);
    d.addEventListener('toggle', () => openState.set(key, !!d.open));
    return d;
  }
  // An item deleted in a local-first folder: shown and restored by its place in the local folder.
  function liveOf(it) {
    const m = /^\.ow-live\/([0-9a-f-]{36})\/([^/]+)\/(.+)$/.exec(it.name || '');
    const f = m && window.syncView.list().find(x => x.id === m[1] && x.mode === 'live');
    return f ? Object.assign({ rest: m[3] }, f) : null;
  }
  function trashLabel(it) { const lf = liveOf(it); return lf ? base(lf.localPath) + '/' + lf.rest : '~/workspace/' + it.name; }

  async function loadTrash() {
    const id = sub();
    if (!id || trash.loading) return;
    trash.loading = true;
    // 0.3.51: ONE 最近删除: deleted files and folders, and what 清理重复文件 moved to the node's
    // cleanup trash (node 1.0.30), newest first.
    const [a, h] = await Promise.all([
      window.ow.invoke('trash_list', { subId: id }).catch(() => []),
      window.ow.invoke('workspace_hygiene', { subId: id, action: 'ws-trash', args: {} }).catch(() => null)]);
    const hy = ((h && h.trash) || []).map(e => ({ id: e.id, name: e.path, time: e.deleted_at || (e.expires_at ? e.expires_at - 30 * 86400 : 0), hyg: true }));
    trash = { subId: id, items: [...(a || []), ...hy].sort((x, y) => (y.time || 0) - (x.time || 0)), loading: false };
    render();
  }
  async function restore(it) {
    const id = sub();
    try {
      const lf = liveOf(it);
      let back;
      if (it.hyg) {
        const r = await window.ow.invoke('workspace_hygiene', { subId: id, action: 'ws-restore', args: { trash_id: it.id } });
        const at = (r && r.restored) || it.name;
        // A local-first folder: into the local folder now when no conversation uses its node copy
        // (with a running copy, sync brings it down by itself).
        back = lf && !lf.status ? await window.ow.invoke('restore_pull_local', { subId: id, path: at }) : (lf ? at.split('/').slice(3).join('/') : at);
        window.ow.invoke('ui_log', { msg: 'trash: cleanup item restored ' + JSON.stringify({ live: !!lf, running: !!(lf && lf.status), back: String(back || '').slice(0, 80) }) }).catch(() => {});
      } else back = await window.ow.invoke('trash_restore', { subId: id, trashId: it.id });
      trash.items = trash.items.filter(x => x.id !== it.id);
      toast(lf ? t('files.restoredLocal', { p: base(lf.localPath) + '/' + (back || '') }) : t('conv.restored', { p: '~/workspace/' + it.name }));
    } catch (e) {
      note = e && e.code === 'exists' ? t('conv.restoreExists', { p: '~/workspace/' + it.name }) : window.ow.message(e);
    }
    render();
  }

  // ------------------------------------------------------------ toast
  let toastTimer = null;
  function toast(text, act, ms) {
    if (!toastBox) return;
    toastBox.textContent = ''; if (toastBox.dataset) toastBox.dataset.notice = '';
    toastBox.append(el('span', { textContent: text }));
    if (act) { const b = el('button', { type: 'button', className: 'small', textContent: act.label }); b.addEventListener('click', () => { toastBox.hidden = true; act.run(); }); toastBox.append(b); }
    const x = el('button', { type: 'button', className: 'toast-x', textContent: '×' }); x.title = t('common.close'); x.addEventListener('click', () => { toastBox.hidden = true; });
    toastBox.append(x);
    toastBox.hidden = false;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { toastBox.hidden = true; }, ms || 9000);
  }

  // ------------------------------------------------------------ remove a folder
  function cloudReason(info) {
    if (!info.online) return t('conv.rm.offline');
    return t({ root: 'conv.rm.root', shared: 'conv.rm.shared', outside: 'conv.rm.outside', localOnly: 'conv.rm.localOnly' }[info.cloud] || 'conv.rm.outside');
  }
  // 0.3.57: a folder that joined this conversation leaves it hot: the agent keeps running
  // (same session, no reopen); its node copy goes only when no open conversation uses it any more.
  // Every open conversation drops the folder (own folder -> none, joined -> gone), in place; sync stops
  // and the node copy stays as an unsynced directory until the usual cleanup (no running agent loses its cwd).
  async function detachEverywhere(id) {
    const f = folderOf(id);
    for (const u of (window.terminals.inFolder ? window.terminals.inFolder(id) : [])) {
      const tb = u.tab;
      if ((tb.projectId || null) === id) {
        tb.projectId = null;
        if (tb.session && window.sessionsView && window.sessionsView.setFolder) window.sessionsView.setFolder(tb.session, null, '');
      }
      if (window.terminals.dropDir) window.terminals.dropDir(tb, id);
    }
    if (f && f.mode === 'live' && f.status) { try { await window.ow.invoke('sync_live_detach', { id }); window.syncView.put(Object.assign({}, f, { status: null })); } catch {} }
    if (window.projectView && window.projectView.projectId() === id) window.projectView.select(null);
    window.ow.invoke('ui_log', { msg: 'folder detached from running conversations (no restart)' }).catch(() => {});
    render();
  }
  async function removeJoined(id) {
    const tb = shown().tab, f = folderOf(id);
    if (!tb || !window.terminals || !window.terminals.dropDir || !window.terminals.dropDir(tb, id)) return;
    const still = window.terminals.inFolder ? window.terminals.inFolder(id).length : 0;
    if (!still && f && f.mode === 'live' && f.status && window.syncView.liveEnd) { try { await window.syncView.liveEnd(sub() || f.workspaceId, id); } catch {} }
    window.ow.invoke('ui_log', { msg: 'folder left a running conversation (no restart)' }).catch(() => {});
    render();
  }
  async function confirmRemove(id) {
    const f = window.syncView.list().find(x => x.id === id);
    if (!f || !dialog) return false;
    const subId = f.workspaceId || sub();
    // 0.3.40: a conversation working in this folder is never restarted: removal waits until it ends.
    const users = window.terminals && window.terminals.inFolder ? window.terminals.inFolder(id) : [];
    const live = users.find(u => u.live);
    // 0.3.57: a folder in use leaves its conversations hot: nothing restarts or reconnects.
    if (live) { await detachEverywhere(id); return true; }
    dialog.textContent = '';
    dialog.hidden = false;
    dialog.append(el('div', { className: 'pdlg-box' }, el('h3', { textContent: t('conv.rm.title', { p: base(f.localPath) }) }), el('p', { className: 'muted', textContent: t('conv.rm.checking') })));
    let info;
    try { info = await window.ow.invoke('project_remove_info', { subId, id }); }
    catch { info = { name: base(f.remotePath), cloudPath: f.remotePath, cloud: 'outside', online: false }; }
    return new Promise(resolve => {
      dialog.textContent = '';
      const box = el('div', { className: 'pdlg-box' });
      box.setAttribute('role', 'dialog'); box.setAttribute('aria-modal', 'true');
      box.append(el('h3', { textContent: t('conv.rm.title', { p: base(f.localPath) }) }), el('p', { textContent: t('conv.rm.simple') }));
      const allowed = info.cloud === 'ok' && info.online;
      const cb = { checked: allowed }; // 0.3.40: no choice to make: the cloud copy goes to the trash (30 days) when it can
      box.append(el('p', { className: 'muted pdlg-why', textContent: info.live ? t('conv.rm.liveNote') : allowed ? t('conv.rm.trashNote') : cloudReason(info) + ' ' + t('conv.rm.cloudKept') }));
      const err = el('p', { className: 'status error', hidden: true });
      const ok = el('button', { type: 'button', className: 'primary danger', textContent: t('conv.rm.ok') });
      const cancel = el('button', { type: 'button', textContent: t('common.cancel') });
      const done = v => { dialog.hidden = true; dialog.textContent = ''; document.removeEventListener && document.removeEventListener('keydown', esc); resolve(v); };
      const esc = e => { if (e.key === 'Escape' && !ok.disabled) done(false); };
      if (document.addEventListener) document.addEventListener('keydown', esc);
      cancel.addEventListener('click', () => done(false));
      ok.addEventListener('click', async () => {
        ok.disabled = true; cancel.disabled = true;
        try {
          const trashed = await window.ow.invoke('project_remove', { subId, id, deleteCloud: !!(allowed && cb.checked) });
          window.syncView.drop(id);
          if (window.projectView && window.projectView.projectId() === id) window.projectView.select(null);
          // Tabs that used the folder without any conversation move to the whole workspace.
          for (const u of users) if (!u.live && window.terminals.moveTo) window.terminals.moveTo(u.tab, null, '');
          if (trashed) {
            trash = { subId, items: [trashed, ...(trash.subId === subId ? trash.items : [])], loading: false };
            toast(t('conv.rm.doneCloud', { p: '~/workspace/' + trashed.name }), { label: t('conv.undo'), run: () => restore(trashed) });
          } else toast(t('conv.rm.done'));
          done(true);
        } catch (e) {
          // The folder may already be gone (cloud step failed): refresh the list.
          if (e && e.code === 'cloud_failed') { window.syncView.drop(id); if (window.projectView && window.projectView.projectId() === id) window.projectView.select(null); }
          err.textContent = window.ow.message(e); err.hidden = false; ok.disabled = false; cancel.disabled = false;
        }
        render();
      });
      box.append(err, el('div', { className: 'row pdlg-buttons' }, cancel, ok));
      dialog.append(box);
      if (cancel.focus) cancel.focus();
    });
  }

  function init(opts) {
    bar = opts.bar; pop = opts.pop; parts = null; dialog = opts.dialog; toastBox = opts.toast; hooks = opts;
    window.syncView.subscribe(() => render());
    if (typeof document !== 'undefined' && document.addEventListener) {
      document.addEventListener('mousedown', e => {
        const inside = (n, ...els) => { for (let x = n; x; x = x.parentNode) if (els.includes(x)) return true; return false; };
        if (popOpen && pop && bar && !inside(e.target, pop, bar)) togglePop(false);
      }, true); // 0.3.44: capture phase — the terminal (xterm) swallows mousedown
      document.addEventListener('keydown', e => {
        if (e.key !== 'Escape' || (dialog && !dialog.hidden)) return;
        if (popOpen) { togglePop(false); const p = document.getElementById && document.getElementById('conv-pick'); if (p && p.focus) p.focus(); }
      }, true);
    }
  }
  window.convBar = { pickLocal, cloudOn, reloadTrash: () => { trash.subId = null; if (connected() && cloudOn()) loadTrash(); }, init, render, addFolder, togglePop, toggleDrawer: togglePop, choose, setSync, confirmRemove, toast, middle, tilde, chip, isOpen: () => popOpen, drawerOpen: () => popOpen, shown };
})();
