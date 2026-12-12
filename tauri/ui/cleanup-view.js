'use strict';
// 0.3.48 「清理重复文件」: the account's cloud workspace on one node.
// - lists ONLY byte-identical groups (counts + space freed); 「每组只保留一份」 keeps the oldest
//   copy or the one the user picked, the others go to the 30-day trash (restore below);
// - same name, different content: side by side (size, date, path); the user chooses, never automatic;
// - more than 100 files or 1 GB: the totals and an explicit confirm;
// - a sync or a conversation in the folder: the node refuses and lists them; 「关闭这些对话后清理」
//   ends only those (after a confirm), then cleans;
// - local files on this computer are never touched; nothing is deleted because of space.
(function () {
  const { t } = window.i18n;
  let root = null, subId = null, gen = 0, state = { report: null, trash: [], picks: {}, used: 0, quota: 0, level: 'ok', note: '', kind: '' };
  const el = (tag, props, kids) => { const e = Object.assign(document.createElement(tag), props || {}); for (const k of kids || []) if (k != null) e.append(k); return e; };
  const size = n => n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : n < 1073741824 ? (n / 1048576).toFixed(1) + ' MB' : (n / 1073741824).toFixed(1) + ' GB';
  const date = ns => { const d = new Date(Math.floor(ns / 1e6)); return isNaN(d) ? '' : d.toLocaleString(window.i18n.locale ? window.i18n.locale() : undefined); };
  const call = (action, args) => ow.invoke('workspace_hygiene', { subId, action, args: args || {} });
  const tip = text => (window.helpTip ? window.helpTip(text) : null);

  // 0.3.62: tool and hidden folders are never offered (agent worktrees under .claude, .git, node_modules,
  // the node copies in .ow-live, caches): copies there are on purpose. Applied here too, so nodes before the
  // node-side filter are covered.
  const SKIP = new Set(['.git', '.claude', '.codex', 'node_modules', '.ow-live', '.openwises', '.openwises-trash', '.venv', 'venv', '__pycache__', '.cache', '.idea', '.vscode', '.next', '.terraform', '.gradle', 'target']);
  const skipped = p => String(p || '').split('/').slice(0, -1).some(seg => SKIP.has(seg) || seg.startsWith('.'));
  function filterReport(r) {
    const dups = [];
    for (const g of r.dups || []) {
      const files = (g.files || []).filter(f => !skipped(f.path));
      if (files.length >= 2) dups.push(Object.assign({}, g, { files, free: g.size * (files.length - 1) }));
    }
    const same = (r.same_name || []).map(g => Object.assign({}, g, { files: (g.files || []).filter(f => !skipped(f.path)) })).filter(g => g.files.length >= 2);
    return Object.assign({}, r, { dups, same_name: same, dup_files: dups.reduce((n, g) => n + g.files.length - 1, 0), free_bytes: dups.reduce((n, g) => n + g.free, 0) });
  }
  // A group whose copies sit in different top-level project folders is never taken by 「每组只保留一份」:
  // projects often carry the same file on purpose; the user confirms such a group on its own.
  const top = p => { const a = String(p || '').split('/'); return a.length > 1 ? a[0] : ''; };
  const crossProject = g => new Set((g.files || []).map(f => top(f.path))).size > 1;

  function note(key, vars, kind) { state.note = key ? t(key, vars) : ''; state.kind = kind || ''; render(); }
  function usage(r) {
    if (!r) return;
    if (typeof r.used === 'number') state.used = r.used + (r.trash_bytes || 0);
  }

  async function scan() {
    const g = ++gen; note('clean.scanning');
    try {
      const [r, tr] = await Promise.all([call('ws-scan'), call('ws-trash')]);
      if (g !== gen) return;
      if (r.state === 'private') { state.report = null; return note('clean.private', {}, ''); }
      state.report = filterReport(r.report || { dups: [], same_name: [], dup_files: 0, free_bytes: 0 }); state.trash = tr.trash || []; state.picks = {};
      usage(r); note(state.report.dups.length ? '' : 'clean.none', {}, state.report.dups.length ? '' : 'ok');
    } catch (e) { if (g === gen) { state.note = ow.message(e); state.kind = 'error'; render(); } }
  }

  // Ask before a bulk move; returns true when the user confirmed.
  function confirmBulk(totals) {
    return ow.invoke('files_confirm', { title: t('clean.bulkTitle'), message: t('clean.bulkMsg', { n: totals.files, s: size(totals.bytes) }), ok: t('clean.bulkOk'), cancel: t('common.cancel') }).catch(() => false);
  }

  // Busy: show who holds the folder and offer to end exactly those, then clean again.
  async function busy(r, retry, ended) {
    if (ended) return note('clean.busyLeft', { n: (r.holders || []).length }, 'error'); // once: never loop
    const hs = r.holders || [];
    const lines = hs.map(h => t(h.kind === 'file' ? 'clean.holderSync' : 'clean.holderConv', { seat: h.seat || '—' }));
    const ok = await ow.invoke('files_confirm', { title: t('clean.busyTitle'), message: t('clean.busyMsg', { n: hs.length }) + '\n\n' + lines.join('\n') + '\n\n' + t('clean.endWarn'),
      ok: t('clean.endAndClean'), cancel: t('common.cancel') }).catch(() => false);
    if (!ok) return note('clean.busyLeft', { n: hs.length }, 'error');
    const end = hs.map(h => ({ pid: h.pid, start: h.start }));
    await call('ws-end', { end });
    await new Promise(res => setTimeout(res, 1500));
    return retry();
  }

  async function run(action, args, confirmed, ended) {
    const g = gen;
    note('clean.working');
    try {
      const r = await call(action, { ...args, ...(confirmed ? { confirm: true } : {}) });
      if (g !== gen) return;
      if (r.state === 'busy') return busy(r, () => run(action, args, confirmed, true), ended);
      if (r.state === 'needs_confirm') {
        if (confirmed) return note('', {}, ''); // asked once already: never loop
        if (!(await confirmBulk(r.totals || { files: 0, bytes: 0 }))) return note('', {}, '');
        return run(action, args, true, ended);
      }
      const tot = r.totals || { files: 0, bytes: 0 };
      await scan();
      note(r.skipped ? 'clean.doneSkipped' : 'clean.done', { n: tot.files, s: size(tot.bytes), k: r.skipped || 0 }, 'ok');
    } catch (e) { state.note = ow.message(e); state.kind = 'error'; render(); }
  }

  // Only the groups shown (filtered) and inside one project folder, named explicitly (never "all groups").
  const bulkGroups = () => ((state.report && state.report.dups) || []).filter(g => !crossProject(g)).map(g => g.id);
  const keepAll = () => { const groups = bulkGroups(); if (!groups.length) return; const keep = {}; for (const id of groups) if (state.picks[id]) keep[id] = state.picks[id]; return run('ws-clean', { groups, keep }); };
  const keepGroup = id => run('ws-clean', { groups: [id], keep: state.picks[id] ? { [id]: state.picks[id] } : {} });
  const deletePaths = paths => run('ws-delete', { paths });
  async function restore(id) {
    try { const r = await call('ws-restore', { trash_id: id }); await scan(); note('clean.restored', { p: r.restored || '' }, 'ok'); }
    catch (e) { state.note = ow.message(e); state.kind = 'error'; render(); }
  }

  function usageLine() {
    const q = state.quota, used = state.used;
    const line = el('div', { className: 'clean-usage' + (state.level === 'warn' || state.level === 'over' ? ' warn' : '') });
    line.append(q ? t('clean.usage', { u: size(used), q: size(q) }) : t('clean.usageNoQuota', { u: size(used) }));
    if (state.level === 'warn') line.append(' · ', t('clean.warn80'));
    if (state.level === 'over') line.append(' · ', t('clean.over'));
    const h = tip(t('clean.usageTip')); if (h) line.append(h);
    return line;
  }

  function fileRow(f, extra) {
    return el('div', { className: 'clean-file' }, [el('span', { className: 'clean-path', textContent: f.path, translate: false }),
      el('span', { className: 'muted', textContent: size(f.size) + ' · ' + date(f.mtime) }), extra || null]);
  }

  function render() {
    if (!root) return;
    root.textContent = '';
    const head = el('div', { className: 'clean-head' }, [el('h2', { textContent: t('clean.title') }), tip(t('clean.tip'))]);
    root.append(head, usageLine());
    const r = state.report;
    const bar = el('div', { className: 'clean-bar' });
    const scanB = el('button', { className: 'btn', textContent: t('clean.scan') }); scanB.addEventListener('click', scan);
    bar.append(scanB);
    if (r && r.dups.length) {
      const all = el('button', { className: 'btn primary', textContent: t('clean.keepOneAll'), disabled: !bulkGroups().length }); all.addEventListener('click', keepAll);
      bar.append(all, el('span', { className: 'muted', textContent: t('clean.summary', { g: r.dups.length, n: r.dup_files, s: size(r.free_bytes) }) }));
    }
    root.append(bar, el('div', { className: 'files-status ' + state.kind, textContent: state.note }));
    if (r) {
      for (const g of r.dups) {
        const keep = state.picks[g.id] || g.files[0].path;
        const box = el('div', { className: 'clean-group' + (crossProject(g) ? ' cross' : '') }, [el('div', { className: 'clean-group-head', textContent: t('clean.group', { n: g.files.length, s: size(g.free) }) + (crossProject(g) ? ' · ' + t('clean.crossProject') : '') })]);
        for (const f of g.files) {
          const radio = el('input', { type: 'radio', name: 'keep-' + g.id, checked: f.path === keep, title: t('clean.keepThis') });
          radio.addEventListener('change', () => { state.picks[g.id] = f.path; render(); });
          box.append(fileRow(f, el('label', { className: 'clean-keep' }, [radio, f.path === keep ? t('clean.kept') : t('clean.toTrash')])));
        }
        const one = el('button', { className: 'btn', textContent: t('clean.keepOne') }); one.addEventListener('click', () => keepGroup(g.id));
        box.append(one); root.append(box);
      }
      if (r.same_name.length) {
        root.append(el('h3', { textContent: t('clean.sameName') }), tip(t('clean.sameNameTip')));
        for (const g of r.same_name) {
          const box = el('div', { className: 'clean-group same' }, [el('div', { className: 'clean-group-head', textContent: g.name, translate: false })]);
          for (const f of g.files) {
            const del = el('button', { className: 'btn small', textContent: t('clean.moveToTrash') });
            del.addEventListener('click', () => deletePaths([f.path]));
            box.append(fileRow(f, del));
          }
          root.append(box);
        }
      }
    }
    if (state.trash.length) {
      // 0.3.51: ONE trash: what this cleanup removed is in 最近删除 (restore there; a local-first
      // folder gets it back in the local folder).
      const go = el('button', { className: 'btn small link', textContent: t('conv.recentlyDeleted', { n: state.trash.length }) });
      go.addEventListener('click', () => { if (window.convBar) { window.convBar.reloadTrash(); window.convBar.togglePop(true); } });
      root.append(el('p', { className: 'muted', textContent: t('files.tipTrash') }), go);
    }
  }

  window.cleanupView = {
    init(el0) { root = el0; },
    // storage: the seat's {used, trash, quota, level} from the centre (may be absent)
    show(id, storage) {
      gen++; subId = id; state = { report: null, trash: [], picks: {}, used: 0, quota: 0, level: 'ok', note: '', kind: '' };
      if (storage) { state.used = (storage.used || 0) + (storage.trash || 0); state.quota = storage.quota || 0; state.level = storage.level || 'ok'; }
      render(); return scan();
    },
    _state: () => state,
  };
})();
