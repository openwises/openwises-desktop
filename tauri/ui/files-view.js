'use strict';
// 「文件」: 0.3.58 the conversation's folder on this computer (read only); advanced / 「云端工作区」: the node's
// files (~/workspace or the folder's node copy), 上传 (picker or drag in), 下载 (a file, or a folder as .zip).
(function () {
  const { t } = window.i18n;
  let root = null, subId = null, projectId = null, projectLabel = '', generation = 0, listRequest = 0, ready = false, path = '', rows = [], states = new Map(), statesOn = false, busy = false, selected = new Set(), editing = null;
  const el = (tag, props, kids) => { const e = Object.assign(document.createElement(tag), props || {}); for (const k of kids || []) e.append(k); return e; };
  const size = n => n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : n < 1073741824 ? (n / 1048576).toFixed(1) + ' MB' : (n / 1073741824).toFixed(1) + ' GB';
  const join = (a, b) => a ? a + '/' + b : b;

  let note = { msg: '', kind: '' };
  const scope = () => ({ subId, ...(projectId ? { projectId } : {}) });
  const snapshot = () => ({ version: generation, target: scope(), dir: path });
  const current = c => c.version === generation;
  const noteText = () => note.key ? t(note.key, note.vars) : (note.lang === window.i18n.lang || !note.msg ? note.msg : t('common.actionFailed'));
  // The status line survives re-renders (render() rebuilds the view).
  function status(msg, kind, key, vars) {
    note = { msg: msg || '', kind: kind || '', key, vars, lang: window.i18n.lang };
    const s = root && root.querySelector('.files-status');
    if (s) { s.textContent = noteText(); s.className = 'files-status ' + note.kind; }
    // 0.3.51: a done message (已移到最近删除 …) is a short notice, not a permanent line.
    clearTimeout(status.timer);
    if (note.kind === 'ok' && note.msg) { const mine = note; status.timer = setTimeout(() => { if (note === mine) status('', ''); }, 4000); }
  }
  const statusKey = (key, vars = {}, kind = '') => status(t(key, vars), kind, key, vars);

  // 0.3.58 local-first: by default the panel lists the conversation's folder on THIS computer
  // (the original, read only here); the node's temporary copy is an advanced view. With 「云端工作区」 on
  // the panel stays as before (the node's files, 清理重复文件, quota).
  let nodeView = false, local = { path: '', rows: [], capped: false, root: '' };
  const cloudOn = () => !window.owCloud || window.owCloud.on();
  const localMode = () => !cloudOn() && !nodeView;
  async function loadLocal(p) {
    const c = snapshot(), request = ++listRequest;
    if (!projectId) { local = { path: '', rows: [], capped: false, root: '', project: null }; return render(); }
    try {
      const l = await ow.invoke('local_list', { projectId, path: p || '' });
      if (!current(c) || request !== listRequest) return;
      local = { path: l.path, rows: l.entries || [], capped: !!l.capped, root: l.root || '', project: projectId };
    } catch (e) { if (!current(c) || request !== listRequest) return; status(ow.message(e), 'error'); }
    render();
  }
  function renderLocal() {
    if (!projectId) {
      // The folder panel right above has 「＋ 选本机文件夹」 as its first row: one line here, no second button.
      root.append(el('p', { className: 'muted files-nofolder', textContent: t('files.noFolder') }));
      return;
    }
    const bar = el('div', { className: 'row files-local-bar' }, [
      el('span', { className: 'ow-badge files-local-badge', textContent: t('files.localBadge') }),
      el('button', { type: 'button', textContent: t('files.reveal'), onclick: () => ow.invoke('project_reveal', { id: projectId }).catch(e => status(ow.message(e), 'error')) }),
      el('button', { type: 'button', className: 'linklike files-nodeview', textContent: t('files.nodeView'), onclick: () => { nodeView = true; generation++; path = ''; rows = []; load(''); } }),
    ]);
    if (window.helpTip) bar.append(window.helpTip(t('files.localTip')));
    const crumbs = el('p', { className: 'files-crumbs' });
    crumbs.append(el('a', { href: '#', textContent: projectLabel || t('files.workspace'), onclick: e => { e.preventDefault(); loadLocal(''); } }));
    let acc = '';
    for (const part of local.path ? local.path.split('/') : []) {
      acc = join(acc, part); const to = acc;
      crumbs.append(' / ', el('a', { href: '#', textContent: part, onclick: e => { e.preventDefault(); loadLocal(to); } }));
    }
    const list = el('ul', { className: 'files-list files-local' });
    if (local.path) list.append(el('li', {}, [el('a', { href: '#', textContent: '↑ ' + t('files.up'), onclick: e => { e.preventDefault(); loadLocal(local.path.split('/').slice(0, -1).join('/')); } })]));
    for (const r of local.rows) {
      const name = r.dir ? el('a', { href: '#', textContent: r.name + '/', onclick: e => { e.preventDefault(); loadLocal(join(local.path, r.name)); } }) : el('span', { textContent: r.name });
      const li = el('li', {}, [name, el('span', { className: 'muted', textContent: r.dir ? '' : size(r.size) })]);
      if (li.dataset) li.dataset.name = r.name;
      list.append(li);
    }
    if (!local.rows.length) list.append(el('li', { className: 'muted', textContent: t('files.empty') }));
    root.append(bar, crumbs, list);
    if (local.capped) root.append(el('p', { className: 'muted', textContent: t('files.capped', { n: local.rows.length }) }));
    root.append(el('p', { className: 'files-status ' + note.kind, textContent: noteText() }));
  }
  async function load(p) {
    if (ready && subId && localMode()) return loadLocal(p);
    if (!ready || !subId) return render();
    const c = snapshot(), request = ++listRequest;
    try {
      const [l, st] = await Promise.all([ow.invoke('files_list', { ...c.target, path: p }), fileStates(c.target, p)]);
      if (!current(c) || request !== listRequest) return;
      if (l.path !== path) selected = new Set();
      if (waiting) { waiting = false; if (note.key === 'sync.s.syncing') status('', ''); }
      path = l.path; rows = l.entries; editing = null; states = new Map(st.map(x => [x.name, x])); statesOn = !!(c.target.projectId && syncing());
      // Here but not in the cloud yet (待上传): listed too, without cloud actions.
      for (const x of st) if (x.local && !rows.some(r => r.name === x.name)) rows.push({ name: x.name, dir: x.dir, size: 0, localOnly: true });
      for (const n of [...selected]) if (!rows.some(r => r.name === n)) selected.delete(n);
    }
    catch (e) {
      if (!current(c) || request !== listRequest) return;
      // 0.3.44 P0: a local-only folder switches to live sync; until the first sync is done the list
      // says 正在同步… (never a red refusal or 这个文件夹是空的) and tries again.
      const code = e && e.code;
      if ((code === 'project_local' || code === 'project_sync' || code === 'project_live') && c.target.projectId && window.syncView && window.syncView.ensureLive) {
        let live = code === 'project_sync';
        if (!live) { try { live = await window.syncView.ensureLive(c.target.projectId, { from: 'files' }); } catch { live = false; } }
        if (live && current(c)) {
          waiting = true; rows = []; // the folder panel shows the one progress line
          clearTimeout(retryT); retryT = setTimeout(() => { if (current(c) && request === listRequest) load(p); }, 1500);
          return render();
        }
      }
      status(ow.message(e), 'error');
    }
    render();
  }
  let waiting = false, retryT = null, cleaning = false;

  // Per-file sync badges for a synced project folder (empty for the whole workspace).
  function syncing() { const f = projectId && window.syncView ? window.syncView.list().find(x => x.id === projectId) : null; return !!(f && f.mode === 'sync'); }
  async function fileStates(target, p) {
    if (!target.projectId || !syncing()) return [];
    try { return await ow.invoke('sync_file_states', { id: target.projectId, dir: p || '' }) || []; } catch { return []; }
  }
  const REASONS = ['too-big', 'busy', 'denied', 'unreadable', 'online-only', 'ignored', 'no-key', 'bad-key'];
  function badge(name) {
    const x = states.get(name) || (statesOn ? { state: 'download' } : null);
    if (!x) return null;
    const text = x.state === 'skipped' ? t('badge.skippedWhy', { r: t('badge.r.' + (REASONS.includes(x.reason) ? x.reason : 'unreadable')) }) : t('badge.' + x.state);
    const b = el('span', { className: 'badge b-' + x.state, textContent: text });
    b.dataset.state = x.state;
    return b;
  }

  async function upload() {
    if (busy || !ready) return;
    const c = snapshot();
    const picked = await ow.invoke('files_pick_upload').catch(() => []);
    if (!picked.length || !current(c)) return;
    busy = true; statusKey('files.uploading');
    try { const names = await ow.invoke('files_upload', { ...c.target, dir: c.dir, local: picked }); if (current(c)) statusKey('files.uploaded', { n: names.length }, 'ok'); }
    catch (e) { if (current(c)) status(ow.message(e), 'error'); }
    finally { busy = false; if (current(c)) load(c.dir); }
  }

  async function dropped(files) {
    if (busy || !ready) return;
    const c = snapshot();
    busy = true; let n = 0;
    for (const f of files) {
      if (!current(c)) { busy = false; return; }
      if (f.size > 100 * 1024 * 1024) { statusKey('files.dropTooBig', { name: f.name }, 'error'); continue; }
      statusKey('files.uploadingOne', { name: f.name });
      try {
        const b = new Uint8Array(await f.arrayBuffer()); let s = '';
        for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode.apply(null, b.subarray(i, i + 0x8000));
        if (!current(c)) { busy = false; return; }
        await ow.invoke('files_upload_bytes', { ...c.target, dir: c.dir, name: f.name, data: btoa(s) }); n++;
      } catch (e) { if (current(c)) status(ow.message(e), 'error'); busy = false; if (current(c)) load(c.dir); return; }
    }
    if (n && current(c)) statusKey('files.uploaded', { n }, 'ok');
    busy = false; if (current(c)) load(c.dir);
  }

  async function download(p) { return downloadMany([p]); }

  // One destination for any number of files or folders (a folder comes as one .zip).
  async function downloadMany(paths) {
    if (busy || !paths.length) return;
    const c = snapshot();
    const dest = await ow.invoke('files_pick_dest').catch(() => null);
    if (!dest || !current(c)) return;
    busy = true; let n = 0;
    for (const p of paths) {
      if (!current(c)) { busy = false; return; }
      statusKey('files.downloading');
      try { await ow.invoke('files_download', { ...c.target, path: p, dest }); n++; }
      catch (e) { if (current(c)) status(ow.message(e), 'error'); busy = false; return; }
    }
    if (current(c)) statusKey('files.savedN', { n, p: dest }, 'ok');
    busy = false;
  }

  async function confirmDelete(names) {
    const dirs = names.filter(n => (rows.find(r => r.name === n) || {}).dir).length;
    let msg = names.length === 1 ? t(dirs ? 'files.confirmDeleteDir' : 'files.confirmDelete', { name: names[0] }) : t(dirs ? 'files.confirmDeleteManyDirs' : 'files.confirmDeleteMany', { n: names.length });
    // 0.3.41: a synced local folder: the delete reaches this computer too (into the system trash).
    if (syncing()) msg += '\n' + t('files.delSync');
    return ow.invoke('files_confirm', { title: t('files.delete'), message: msg, ok: t('files.delete'), cancel: t('common.cancel') }).catch(() => false);
  }

  async function remove(names) {
    const c = snapshot();
    if (busy || !names.length || !(await confirmDelete(names)) || !current(c)) return;
    busy = true; statusKey('files.deleting');
    // 0.3.41: into 最近删除 (30 days, 撤销 there), never deleted outright.
    try { await ow.invoke('files_trash', { ...c.target, paths: names.map(x => join(c.dir, x)) }); if (current(c)) { statusKey('files.trashed', {}, 'ok'); selected = new Set(); if (window.convBar && window.convBar.reloadTrash) window.convBar.reloadTrash(); } }
    catch (e) { if (current(c)) status(ow.message(e), 'error'); }
    busy = false; if (current(c)) load(c.dir);
  }

  async function rename(oldName, name) {
    name = (name || '').trim();
    if (!name || name === oldName) { editing = null; return render(); }
    busy = true;
    const c = snapshot();
    try { await ow.invoke('files_rename', { ...c.target, path: join(c.dir, oldName), name }); if (current(c)) statusKey('files.renamed', {}, 'ok'); }
    catch (e) { if (current(c)) status(ow.message(e), 'error'); }
    busy = false; if (current(c)) load(c.dir);
  }

  async function mkdir(name) {
    name = (name || '').trim();
    if (!name) { editing = null; return render(); }
    busy = true;
    const c = snapshot();
    try { await ow.invoke('files_mkdir', { ...c.target, dir: c.dir, name }); if (current(c)) statusKey('files.created', {}, 'ok'); }
    catch (e) { if (current(c)) status(ow.message(e), 'error'); }
    busy = false; if (current(c)) load(c.dir);
  }

  // 0.3.41: move / copy into a folder. A folder onto a folder of the same name merges; clashes are
  // answered once for the whole batch (覆盖 / 保留两者 / 跳过). No extra warning for synced folders: it syncs.
  function askClash(n) {
    return new Promise(resolve => {
      const box = el('div', { className: 'files-clash' });
      if (box.setAttribute) box.setAttribute('role', 'dialog');
      const done = v => { if (box.remove) box.remove(); resolve(v); };
      box.append(el('p', { textContent: t('files.clashTitle', { n }) }), el('div', { className: 'row' }, [
        el('button', { type: 'button', className: 'primary', textContent: t('files.keepBoth'), onclick: () => done('both') }),
        el('button', { type: 'button', textContent: t('files.overwrite'), onclick: () => done('overwrite') }),
        el('button', { type: 'button', textContent: t('files.skip'), onclick: () => done('skip') }),
        el('button', { type: 'button', textContent: t('common.cancel'), onclick: () => done(null) })]));
      if (box.dataset) box.dataset.clash = String(n);
      if (root.prepend) root.prepend(box); else root.append(box);
    });
  }
  async function transfer(names, to, copy) {
    const c = snapshot();
    to = String(to || '').trim().replace(/^\/+|\/+$/g, '');
    if (busy || !names.length) return;
    const paths = names.map(x => join(c.dir, x));
    busy = true;
    try {
      const n = await ow.invoke('files_plan', { ...c.target, paths, to });
      let mode = 'ask';
      if (n) { busy = false; mode = await askClash(n); if (!mode || !current(c)) return; busy = true; }
      const done = await ow.invoke('files_transfer', { ...c.target, paths, to, mode, copy: !!copy });
      if (current(c)) { statusKey(copy ? 'files.copied' : 'files.moved', { n: done }, 'ok'); selected = new Set(); }
    } catch (e) { if (current(c)) status(ow.message(e), 'error'); }
    busy = false; editing = null; if (current(c)) load(c.dir);
  }
  function targetBox(names, copy) {
    const i = el('input', { type: 'text', value: path, className: 'files-name', placeholder: '/' });
    i.setAttribute('aria-label', t('files.targetLabel')); i.setAttribute('list', 'files-dirs');
    const dl = el('datalist', { id: 'files-dirs' }, [...(path ? [el('option', { value: path.split('/').slice(0, -1).join('/') })] : []), ...rows.filter(r => r.dir && !r.localOnly && !names.includes(r.name)).map(r => el('option', { value: join(path, r.name) }))]);
    const go = () => transfer(names, i.value, copy);
    i.addEventListener('keydown', e => { if (e.key === 'Enter') go(); if (e.key === 'Escape') { editing = null; render(); } });
    setTimeout(() => { i.focus && i.focus(); i.select && i.select(); }, 0);
    const b = el('span', { className: 'files-edit files-target' }, [el('span', { className: 'muted', textContent: t(copy ? 'files.copyTo' : 'files.moveTo') }), i, dl,
      el('button', { type: 'button', className: 'small primary', textContent: t('files.ok'), onclick: go }),
      el('button', { type: 'button', className: 'small', textContent: t('common.cancel'), onclick: () => { editing = null; render(); } })]);
    if (b.dataset) b.dataset.target = copy ? 'copy' : 'move';
    return b;
  }
  const DRAG = 'application/x-openwises-files';

  // Inline name box (rename / new folder): Enter saves, Esc cancels.
  function nameBox(value, save) {
    const i = el('input', { type: 'text', value, className: 'files-name' });
    i.addEventListener('keydown', e => { if (e.key === 'Enter') save(i.value); if (e.key === 'Escape') { editing = null; render(); } });
    setTimeout(() => { i.focus && i.focus(); i.select && i.select(); }, 0);
    return el('span', { className: 'files-edit' }, [i, el('button', { type: 'button', className: 'small primary', textContent: t('files.save'), onclick: () => save(i.value) }),
      el('button', { type: 'button', className: 'small', textContent: t('common.cancel'), onclick: () => { editing = null; render(); } })]);
  }

  function render() {
    if (!root) return;
    root.textContent = '';
    if (!ready) { root.append(el('p', { className: 'muted', textContent: t('files.connectFirst') })); return; }
    if (localMode()) return renderLocal();
    if (nodeView && !cloudOn()) root.append(el('div', { className: 'row' }, [el('button', { type: 'button', className: 'linklike files-localview', textContent: '← ' + t('files.localView'), onclick: () => { nodeView = false; generation++; loadLocal(''); } })]));
    // 0.3.48 「清理重复文件」 (whole workspace only: the account's cloud space on this node)
    if (cleaning && window.cleanupView) {
      const back = el('button', { type: 'button', textContent: '← ' + t('files.workspace'), onclick: () => { cleaning = false; load(path); } });
      const panel = el('div', { className: 'clean-panel' });
      root.append(el('div', { className: 'row' }, [back]), panel);
      window.cleanupView.init(panel); window.cleanupView.show(subId);
      return;
    }
    const sel = [...selected];
    const bar = el('div', { className: 'row' }, [
      el('button', { type: 'button', className: 'primary', textContent: t('files.upload'), onclick: upload }),
      el('button', { type: 'button', textContent: t('files.newFolder'), onclick: () => { editing = { kind: 'mkdir' }; render(); } }),
      el('button', { type: 'button', textContent: t('files.downloadFolder'), onclick: () => download(path) }),
    ]);
    if (!projectId && window.cleanupView && cloudOn()) bar.append(el('button', { type: 'button', className: 'files-clean', textContent: t('clean.open'), onclick: () => { cleaning = true; render(); } }));
    const selBar = el('div', { className: 'row files-selbar' }, [
      el('span', { className: 'muted', textContent: t('files.selected', { n: sel.length }) }),
      el('button', { type: 'button', textContent: t('files.downloadSelected'), disabled: !sel.length, onclick: () => downloadMany(sel.map(n => join(path, n))) }),
      el('button', { type: 'button', textContent: t('files.moveSel'), disabled: !sel.length, onclick: () => { editing = { kind: 'target', names: sel, copy: false }; render(); } }),
      el('button', { type: 'button', textContent: t('files.copySel'), disabled: !sel.length, onclick: () => { editing = { kind: 'target', names: sel, copy: true }; render(); } }),
      el('button', { type: 'button', className: 'danger', textContent: t('files.deleteSelected'), disabled: !sel.length, onclick: () => remove(sel) }),
    ]);
    if (window.helpTip) bar.append(window.helpTip([t('files.tipMove'), t('files.tipMerge'), t('files.tipTrash')], { label: t('files.tipLabel'), glyph: '?' }));
    const crumbs = el('p', { className: 'files-crumbs' });
    crumbs.append(el('a', { href: '#', textContent: projectLabel || t('files.workspace'), onclick: e => { e.preventDefault(); load(''); } }));
    let acc = '';
    for (const part of path ? path.split('/') : []) {
      acc = join(acc, part); const to = acc;
      crumbs.append(' / ', el('a', { href: '#', textContent: part, onclick: e => { e.preventDefault(); load(to); } }));
    }
    const list = el('ul', { className: 'files-list' });
    if (editing && editing.kind === 'mkdir') list.append(el('li', {}, [nameBox(t('files.newFolderName'), mkdir)]));
    if (editing && editing.kind === 'target') list.append(el('li', {}, [targetBox(editing.names, editing.copy)]));
    if (path) list.append(el('li', {}, [el('a', { href: '#', textContent: '↑ ' + t('files.up'), onclick: e => { e.preventDefault(); load(path.split('/').slice(0, -1).join('/')); } })]));
    for (const r of rows) {
      const box = el('input', { type: 'checkbox', checked: selected.has(r.name), title: t('files.select') });
      box.addEventListener('change', () => { if (box.checked) selected.add(r.name); else selected.delete(r.name); render(); });
      if (editing && editing.kind === 'rename' && editing.name === r.name) { list.append(el('li', {}, [box, nameBox(r.name, v => rename(r.name, v))])); continue; }
      const name = r.dir && !r.localOnly ? el('a', { href: '#', textContent: r.name + '/', onclick: e => { e.preventDefault(); load(join(path, r.name)); } }) : el('span', { textContent: r.name + (r.dir ? '/' : '') });
      const b = badge(r.name);
      if (r.localOnly) { list.append(el('li', { className: 'local-only' }, [name, ...(b ? [b] : [])])); continue; }
      const li = el('li', {}, [box, name, ...(b ? [b] : []), el('span', { className: 'muted', textContent: r.dir ? '' : ' ' + size(r.size) }),
        el('span', { className: 'files-actions' }, [
          el('button', { type: 'button', className: 'small', textContent: r.dir ? t('files.downloadZip') : t('files.download'), onclick: () => download(join(path, r.name)) }),
          el('button', { type: 'button', className: 'small', textContent: t('files.rename'), onclick: () => { editing = { kind: 'rename', name: r.name }; render(); } }),
          el('button', { type: 'button', className: 'small', textContent: t('files.moveTo'), onclick: () => { editing = { kind: 'target', names: [r.name], copy: false }; render(); } }),
          el('button', { type: 'button', className: 'small', textContent: t('files.copyTo'), onclick: () => { editing = { kind: 'target', names: [r.name], copy: true }; render(); } }),
          el('button', { type: 'button', className: 'small danger', textContent: t('files.delete'), onclick: () => remove([r.name]) }),
        ])]);
      if (li.dataset) li.dataset.name = r.name;
      // Drag a row (or the selection it belongs to) onto a folder row: move there.
      li.draggable = true;
      li.addEventListener('dragstart', e => { const names = selected.has(r.name) ? [...selected] : [r.name]; if (e.dataTransfer) { e.dataTransfer.setData(DRAG, JSON.stringify(names)); e.dataTransfer.effectAllowed = 'move'; } });
      if (r.dir) {
        li.addEventListener('dragover', e => { if (e.dataTransfer && [...(e.dataTransfer.types || [])].includes(DRAG)) { e.preventDefault(); li.classList.add('drop-on'); } });
        li.addEventListener('dragleave', () => li.classList.remove('drop-on'));
        li.addEventListener('drop', e => { const raw = e.dataTransfer && e.dataTransfer.getData(DRAG); if (!raw) return; e.preventDefault(); e.stopPropagation(); li.classList.remove('drop-on'); const names = JSON.parse(raw).filter(n => n !== r.name); if (names.length) transfer(names, join(path, r.name), false); });
      }
      list.append(li);
    }
    if (!rows.length && !waiting) list.append(el('li', { className: 'muted', textContent: t('files.empty') }));
    root.append(bar, el('p', { className: 'muted', textContent: t('files.hint') }), crumbs, selBar, list, el('p', { className: 'files-status ' + note.kind, textContent: noteText() }));
  }

  function init(node) {
    root = node;
    root.addEventListener('dragover', e => { e.preventDefault(); });
    root.addEventListener('drop', e => { e.preventDefault(); if (e.dataTransfer && [...(e.dataTransfer.types || [])].includes(DRAG)) return; dropped([...(e.dataTransfer && e.dataTransfer.files || [])]); });
    ow.listen('files:progress', p => {
      if (!ready || p.sub_id !== subId || (p.project_id || null) !== projectId) return;
      const pct = p.total ? Math.floor(p.done * 100 / p.total) + '%' : size(p.done);
      statusKey(p.direction === 'up' ? 'files.progressUp' : 'files.progressDown', { name: p.name, pct });
    });
  }
  let token = '';
  // token: the project's readiness; when its first sync finishes, the list reloads.
  function show(id, isReady, project = null, label = '', tok = '') { const changed = id !== subId || isReady !== ready || project !== projectId || tok !== token; subId = id; ready = isReady; projectId = project; projectLabel = label; token = tok; if (changed) { generation++; path = ''; rows = []; states = new Map(); statesOn = false; selected = new Set(); editing = null; note = { msg: '', kind: '' }; if (project !== local.project) nodeView = false; local = { path: '', rows: [], capped: false, root: '', project }; load(''); } }
  window.filesView = { init, show, render, transfer, remove, path: () => path };
})();
