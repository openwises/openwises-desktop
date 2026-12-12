'use strict';
// 加密 row of the folder panel: end-to-end encryption before upload, per folder.
// The key stays in this computer's keychain. 0.3.65: turning it on first shows a
// recovery code (made on this computer, never sent); encryption turns on only after the user
// types back one group of it. The key, wrapped with the code, is kept with the cloud copy, so a
// new computer restores it with 「输入恢复码」.
(function () {
  const { t } = window.i18n;
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  const SENSITIVE = ['.env', '.env.*', '*.pem', '*.key', '*.p12', '*.pfx', 'id_rsa*', 'id_ed25519*', '*secret*', '*credential*', '*.kdbx'];
  // folder id -> { code, group, step: 'show' | 'confirm', mode: 'globs' | 'keep' } (memory only; never stored)
  const wiz = new Map();
  let note = { id: null, text: '', kind: '' };
  const rerender = () => { if (window.convBar) window.convBar.render(); if (window.owRenderSecurity) window.owRenderSecurity(); };
  function say(id, text, kind) { note = { id, text, kind: kind || '' }; }
  async function run(id, fn) { say(id, ''); try { await fn(); } catch (e) { say(id, window.ow.message(e), 'error'); } rerender(); }
  // 0.3.39: ? beside 只加密敏感文件 / 加密全部文件 and in 设置 › 安全与加密: which files, and how.
  function whatTip() {
    return window.helpTip ? window.helpTip([t('enc.q.which'), t('enc.q.how'), { text: t('enc.q.more'), help: 'sync#encryption' }], { label: t('enc.tipLabel'), glyph: '?' }) : el('span');
  }
  window.owEncWhatTip = whatTip;
  // Step 1 of turning encryption on, or of a recovery code for an already encrypted folder.
  async function start(f, mode) {
    const p = await window.ow.invoke('crypt_prepare', { id: f.id });
    wiz.set(f.id, { code: p.code, group: p.group, step: 'show', mode });
  }
  function cancel(id) { wiz.delete(id); window.ow.invoke('crypt_cancel', { id }).catch(() => {}); rerender(); }
  // 0.3.41: ONE 加密 row in the folder panel, the details behind its ?. On = 只加密敏感文件
  // (Claude / Codex can still read the code).
  function row(f) {
    const s = el('section', { className: 'enc enc-row' });
    const cb = el('input', { type: 'checkbox', checked: !!(f && f.encrypt), disabled: !f || wiz.has(f && f.id) });
    cb.dataset.encToggle = f ? f.id : '';
    cb.addEventListener('change', () => {
      if (!f) return;
      if (cb.checked) { cb.checked = false; return run(f.id, () => start(f, 'globs')); }
      if (!window.confirm(t('enc.disableConfirm'))) { cb.checked = true; return; }
      run(f.id, async () => { window.syncView.put(await window.ow.invoke('crypt_disable', { id: f.id })); });
    });
    const lines = [...(f ? [] : [t('enc.wsNote')]), t('enc.q.which'), t('enc.q.how'), { text: t('enc.q.more'), help: 'sync#encryption' }];
    const q = window.helpTip ? window.helpTip(lines, { label: t('enc.tipLabel'), glyph: '?' }) : el('span');
    const line = el('div', { className: 'enc-line' }, el('label', { className: 'enc-check' }, cb, el('span', { textContent: t(f ? 'enc.folderTitle' : 'enc.title') })), q);
    if (f) line.append(el('span', { className: 'muted enc-status', textContent: stateText(f) }));
    s.append(line);
    if (!f) return s;
    if (f.encrypt && f.encrypt.mode === 'all' && f.hasKey) {
      const sw = el('button', { type: 'button', className: 'small', textContent: t('enc.toGlobs') });
      sw.dataset.encToGlobs = '1';
      sw.addEventListener('click', () => run(f.id, async () => { window.syncView.put(await window.ow.invoke('crypt_enable', { id: f.id, mode: 'globs', globs: SENSITIVE })); }));
      s.append(el('p', { className: 'status warn enc-blind', textContent: t('enc.allBlind') }), sw);
    }
    actions(s, f, line);
    return s;
  }
  // What a folder needs about its recovery code: restore (no key here), create (none yet) or renew.
  function actions(s, f, line) {
    if (wiz.has(f.id)) { s.append(wizard(f)); }
    else if (f.recoveryState === 'locked' || (f.encrypt && !f.hasKey)) s.append(restore(f));
    else if (f.encrypt && f.hasKey && f.recoveryState === 'missing') {
      const mk = el('button', { type: 'button', className: 'small primary', textContent: t('enc.rc.create') });
      mk.dataset.encRcCreate = f.id;
      mk.addEventListener('click', () => run(f.id, () => start(f, 'keep')));
      s.append(el('div', { className: 'enc-missing' }, el('p', { className: 'status warn', textContent: t('enc.rc.missing') }), mk));
    } else if (f.encrypt && f.hasKey) {
      const nw = el('button', { type: 'button', className: 'small link-btn', textContent: t('enc.rc.renew') });
      nw.dataset.encRcRenew = f.id;
      nw.addEventListener('click', () => run(f.id, () => start(f, 'keep')));
      if (line) line.append(nw); else s.append(nw);
    }
    if (note.id === f.id && note.text) s.append(el('p', { className: 'status ' + note.kind, textContent: note.text }));
  }
  function restore(f) {
    const box = el('div', { className: 'enc-restore' });
    box.append(el('p', { className: 'status warn', textContent: t('enc.rc.locked') }));
    const code = el('input', { type: 'text', className: 'enc-code', placeholder: 'OWR-…', spellcheck: false, autocomplete: 'off' });
    code.setAttribute('aria-label', t('enc.rc.enter'));
    const go = el('button', { type: 'button', className: 'small primary', textContent: t('enc.rc.enter') });
    go.dataset.encRestore = f.id;
    go.addEventListener('click', () => run(f.id, async () => { window.syncView.put(await window.ow.invoke('crypt_import', { id: f.id, code: code.value })); code.value = ''; say(f.id, t('enc.rc.restored'), 'ok'); }));
    box.append(el('div', { className: 'row' }, code, go));
    return box;
  }
  // The recovery code box: show + copy, then type back group n, then on. Steps redraw inside the box
  // (no panel re-render, so nothing else moves or takes the focus).
  function wizard(f) {
    const w = wiz.get(f.id);
    const box = el('div', { className: 'enc-recovery' });
    const draw = err => {
      box.textContent = '';
      const tipq = window.helpTip ? window.helpTip([t('enc.rc.tip')], { label: t('enc.rc.title'), glyph: '?' }) : el('span');
      box.append(el('div', { className: 'enc-rc-head' }, el('strong', { className: 'enc-rc-title', textContent: t('enc.rc.title') }), tipq));
      const cancelBtn = el('button', { type: 'button', className: 'small', textContent: t('enc.rc.cancel') });
      cancelBtn.addEventListener('click', () => cancel(f.id));
      if (w.step === 'show') {
        box.append(el('p', { className: 'enc-small', textContent: t('enc.rc.note') }), el('code', { className: 'enc-code-text', textContent: w.code }));
        const copy = el('button', { type: 'button', className: 'small', textContent: t('enc.copy') });
        copy.addEventListener('click', () => { try { navigator.clipboard.writeText(w.code); } catch {} copy.textContent = t('enc.copied'); });
        const next = el('button', { type: 'button', className: 'small primary', textContent: t('enc.rc.next') });
        next.dataset.encRcNext = f.id;
        next.addEventListener('click', () => { w.step = 'confirm'; draw(); });
        box.append(el('div', { className: 'row' }, copy, next, cancelBtn));
      } else {
        const label = t('enc.rc.confirm', { n: w.group });
        const inp = el('input', { type: 'text', className: 'enc-code enc-rc-group', maxLength: 4, spellcheck: false, autocomplete: 'off' });
        inp.setAttribute('aria-label', label);
        inp.dataset.encRcGroup = String(w.group);
        const ok = el('button', { type: 'button', className: 'small primary', textContent: t(w.mode === 'keep' ? 'enc.rc.save' : 'enc.rc.turnOn') });
        ok.dataset.encRcConfirm = f.id;
        ok.addEventListener('click', async () => {
          const args = w.mode === 'keep' ? { id: f.id, mode: 'keep', confirm: inp.value } : { id: f.id, mode: 'globs', globs: SENSITIVE, confirm: inp.value };
          ok.disabled = true;
          let v;
          try { v = await window.ow.invoke('crypt_enable', args); } catch (e) { draw(window.ow.message(e)); return; }
          wiz.delete(f.id);
          say(f.id, t(w.mode === 'keep' ? 'enc.rc.saved' : 'enc.rc.on'), 'ok');
          window.syncView.put(v);
          rerender();
        });
        const back = el('button', { type: 'button', className: 'small link-btn', textContent: t('enc.rc.title') });
        back.addEventListener('click', () => { w.step = 'show'; draw(); });
        box.append(el('label', { className: 'enc-small', textContent: label }), el('div', { className: 'row' }, inp, ok, cancelBtn, back));
        if (err) box.append(el('p', { className: 'status error', textContent: err }));
      }
    };
    draw();
    return box;
  }
  async function enableDefault(f) { await start(f, 'globs'); rerender(); }
  function stateText(f) { return !f.encrypt ? t('sec.off') : f.encrypt.mode === 'all' ? t('sec.encAll') : t('sec.encGlobs'); }
  // 0.3.65 item 4: an encrypted folder without a recovery code asks once (per folder, per computer).
  const asked = id => { try { return localStorage.getItem('ow.rcAsked.' + id) === '1'; } catch { return false; } };
  const markAsked = id => { try { localStorage.setItem('ow.rcAsked.' + id, '1'); } catch {} };
  let asking = false;
  function askOnce(list) {
    if (asking) return;
    const f = (list || []).find(x => x && x.encrypt && x.hasKey && x.recoveryState === 'missing' && !asked(x.id) && !wiz.has(x.id));
    if (!f) return;
    if (!document.body) return;
    asking = true; markAsked(f.id);
    const name = String(f.localPath || '').split(/[\\/]/).filter(Boolean).pop() || f.localPath || '';
    // Not a modal: a small card that never blocks the app; 以后再说 (or ×) just closes it.
    const card = el('div', { className: 'enc-ask', role: 'status' });
    const close = () => { card.hidden = true; if (typeof card.remove === 'function') card.remove(); asking = false; };
    const mk = el('button', { type: 'button', className: 'small primary', textContent: t('enc.rc.create') });
    mk.dataset.encAskCreate = f.id;
    mk.addEventListener('click', async () => { close(); await run(f.id, () => start(f, 'keep')); if (window.owOpenSecurity) window.owOpenSecurity(); });
    const later = el('button', { type: 'button', className: 'small', textContent: t('enc.rc.later') });
    later.dataset.encAskLater = f.id;
    later.addEventListener('click', close);
    card.append(el('p', { className: 'enc-small', textContent: t('enc.rc.ask', { name }) }), el('div', { className: 'row' }, mk, later));
    document.body.append(card);
  }
  if (window.syncView && window.syncView.subscribe) window.syncView.subscribe(() => askOnce(window.syncView.list ? window.syncView.list() : []));
  window.encryption = { row, actions, enableDefault, stateText, SENSITIVE, askOnce, pending: id => wiz.has(id) };
})();
