'use strict';
// 「会话」: every Claude / Codex tab is a session = node + agent + model + project root
// + the agent's own conversation id. Sessions persist on this computer and, when 对话
// is set up for the node, as the encrypted chat cache `agent-sessions` in the cloud
// workspace. Reopening a session resumes its conversation (codex resume <id> /
// claude --resume <id>) in the same root.
(function () {
  const { t } = window.i18n;
  const KEY = 'ow.sessions.v1', GROUPS = 'ow.sessionGroups.v1';
  let root = null, app = null, subId = null, query = '', filter = 'all', openArchived = false, openEndedTree = false;
  let sessions = [], groups = [];
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  const read = (k, d) => { try { return JSON.parse(localStorage.getItem(k) || '') || d; } catch { return d; } };
  const write = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} };
  const now = () => Date.now();
  const uid = () => 's' + now().toString(36) + Math.random().toString(36).slice(2, 8);
  const timers = new Map();

  // Every conversation keeps a number (#1, #2… in creation order, never reused) and one
  // of 8 colours, shown on its sidebar row, its tab and its folder panel.
  const NO = 'ow.sessionNo.v1', COLORS = 8;
  // Node tree (0.3.30): node -> its conversations; which nodes are unfolded / which current
  // node was folded by the user.
  const TREE = 'ow.sessionTree.v2';
  // Human default names (0.3.30): 「Claude 对话 N」 / 「Codex 对话 N」 / 「终端 N」, N per type, never reused.
  const TNO = 'ow.sessionTypeNo.v1';
  const tree0 = read(TREE, {});
  const openSeats = new Set(tree0.open || []), closedSeats = new Set(tree0.closed || []);
  function nextNo() { const n = Math.max(Number(read(NO, 0)) || 0, ...sessions.map(s => s.no || 0)) + 1; write(NO, n); return n; }
  function nextTno(agent) { const all = read(TNO, {}); const n = Math.max(Number(all[agent]) || 0, ...sessions.filter(s => s.agent === agent).map(s => s.tno || 0)) + 1; all[agent] = n; write(TNO, all); return n; }
  function number(list) {
    for (const s of list.slice().sort((a, b) => (a.created || 0) - (b.created || 0))) {
      if (!(s.no > 0)) s.no = nextNo();
      if (!(s.tno > 0)) s.tno = nextTno(s.agent);
      if (!(s.color >= 0 && s.color < COLORS)) s.color = (s.no - 1) % COLORS;
    }
  }
  function load() { sessions = read(KEY, []).filter(s => s && s.id && s.subId && (s.agent === 'claude' || s.agent === 'codex' || s.agent === 'shell')); groups = read(GROUPS, []); number(sessions); }
  function cloudFor(id) {
    const mine = sessions.filter(s => s.subId === id);
    return { v: 1, groups, sessions: mine };
  }
  function persist(changedSub) {
    write(KEY, sessions); write(GROUPS, groups);
    const id = changedSub || subId;
    if (!id) return;
    clearTimeout(timers.get('cloud:' + id));
    timers.set('cloud:' + id, setTimeout(() => { ow.invoke('agent_sessions_put', { subId: id, value: cloudFor(id) }).catch(() => {}); }, 1500));
  }
  // Newer copy of each session wins (cloud from another computer, or this one).
  function merge(value) {
    if (!value || !Array.isArray(value.sessions)) return false;
    let changed = false;
    for (const c of value.sessions) {
      if (!c || !c.id || !c.subId || !(c.agent === 'claude' || c.agent === 'codex' || c.agent === 'shell')) continue;
      const i = sessions.findIndex(s => s.id === c.id);
      if (i < 0) { sessions.push(c); number([c]); changed = true; }
      else if ((c.updated || 0) > (sessions[i].updated || 0)) { sessions[i] = c; changed = true; }
    }
    for (const g of value.groups || []) if (typeof g === 'string' && g && !groups.includes(g)) { groups.push(g); changed = true; }
    if (changed) write(KEY, sessions), write(GROUPS, groups);
    return changed;
  }
  async function pull(id) {
    try { if (merge(await ow.invoke('agent_sessions_get', { subId: id })) && id === subId) render(); } catch {}
  }

  // 0.3.44 P0: inline rename from the sidebar row (double-click, ⋯ / right-click 重命名) and the tab
  // title. 1–40 characters; empty = the default name; Enter saves, Esc cancels, IME Enter never saves.
  // The name lives in the session record (local + the synced agent-sessions list), so row, tab and
  // palette all read it through label().
  const NAME_MAX = 40;
  let editing = null, renderLater = false;
  // 0.3.57: the conversation whose row menu is open; re-renders draw it open again.
  let rowMenu = null;
  function setName(s, v) {
    const n = Array.from(String(v || '').trim()).slice(0, NAME_MAX).join('');
    touch(s, { name: n });
    if (window.terminals && window.terminals.relabel) window.terminals.relabel();
  }
  // Hides `holder` and puts the editor in its place; done() puts it back.
  function editName(id, holder) {
    const s = sessions.find(x => x.id === id);
    if (!s || !holder || editing) return false;
    const inp = el('input', { type: 'text', className: 'conv-rename-input', value: label(s), maxLength: NAME_MAX, placeholder: defaultName(s), title: t('sessions.renameHint') });
    inp.setAttribute('aria-label', t('sessions.rename'));
    let over = false;
    const done = save => {
      if (over) return; over = true; editing = null;
      if (inp.remove) inp.remove(); else if (holder.children) holder.children = holder.children.filter(x => x !== inp); holder.hidden = false;
      if (save) setName(s, inp.value);
      if (renderLater) { renderLater = false; render(); if (window.terminals && window.terminals.relabel) window.terminals.relabel(); }
    };
    inp.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Enter') { e.preventDefault(); done(true); }
      else if (e.key === 'Escape') { e.preventDefault(); done(false); }
    });
    inp.addEventListener('input', () => { const a = Array.from(inp.value); if (a.length > NAME_MAX) inp.value = a.slice(0, NAME_MAX).join(''); });
    for (const ev of ['click', 'dblclick', 'mousedown', 'contextmenu']) inp.addEventListener(ev, e => e.stopPropagation());
    inp.addEventListener('blur', () => done(true));
    editing = { id, done };
    holder.hidden = true; if (holder.after) holder.after(inp); else holder.append(inp);
    if (inp.focus) inp.focus(); if (inp.select) inp.select();
    return true;
  }
  function isLocal(s) { return !!(s && s.agent === 'claude' && s.projectId && s.run === 'local'); }
  function touch(s, patch) { Object.assign(s, patch, { updated: now() }); persist(s.subId); render(); }
  function running(s) { return window.terminals.sessionRunning ? window.terminals.sessionRunning(s.id) : false; }
  function activeCount() { return sessions.filter(s => !s.archived && running(s)).length; }
  const cleanNode = n => String(n || '').replace(/^[\p{Extended_Pictographic}\uFE0F\u200D\s]+/u, '');
  // One label everywhere (sidebar row and tab): 「#1 Claude · Downloads」; node and model are secondary.
  function folderName(s) { return s.projectLabel || t(s.scratch ? 'conv.noFolder' : 'sessions.noFolder'); }
  function defaultName(s) { return t('sessions.def.' + (s.agent === 'codex' ? 'codex' : s.agent === 'shell' ? 'shell' : 'claude'), { n: s.tno || s.no || 1 }); }
  // A name that is an internal key (an earlier build showed 「sessions.agent.shell…」) is never shown.
  function label(s) { const n = String(s.name || '').trim(); return n && !/^sessions\./.test(n) ? n : defaultName(s); }
  // Small type icon: Claude = orange 「C」, Codex = black 「X」, terminal = grey 「>_」.
  function kindIcon(agent) { const k = agent === 'codex' ? 'codex' : agent === 'shell' ? 'shell' : 'claude'; return el('span', { className: 'kind-icon k-' + k, textContent: k === 'codex' ? 'X' : k === 'shell' ? '>_' : 'C', title: k === 'shell' ? t('term.tabShell') : t('sessions.agent.' + k) }); }
  const pm = id => (window.owPrettyModel ? window.owPrettyModel(id) : String(id || '').replace(/^(codex|openai|claude)\//i, ''));
  function secondary(s) { return [folderName(s), s.agent === 'shell' ? '' : s.model ? pm(s.model) : t('term.defaultModel')].filter(Boolean).join(' · '); }
  function meta(id) { const s = sessions.find(x => x.id === id); return s ? { no: s.no, color: s.color, title: label(s), sub: secondary(s), folder: folderName(s), agent: s.agent } : null; }
  // The node of a conversation (0.3.30): app.nodeOf(subId) -> { key, label, online, seats, seatName }.
  function nodeOf(s) {
    const n = app && app.nodeOf ? app.nodeOf(s.subId) : null;
    return n && n.key ? n : { key: 'sub:' + s.subId, label: cleanNode(s.nodeName) || '—', online: null, seats: 1, seatName: '' };
  }
  function currentNodeKey() { const n = app && app.nodeOf && subId ? app.nodeOf(subId) : null; return n && n.key ? n.key : 'sub:' + subId; }
  function folderIcon() {
    if (!document.createElementNS) return el('span');
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('aria-hidden', 'true');
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path'); p.setAttribute('d', 'M1.5 3.5h4.2l1.5 1.6h7.3v8.4H1.5z'); svg.append(p); return svg;
  }
  function ago(ms) {
    const m = Math.floor((now() - (ms || now())) / 60000);
    if (m < 1) return t('sessions.now');
    if (m < 60) return t('sessions.min', { n: m });
    const h = Math.floor(m / 60);
    if (h < 24) return t('sessions.hour', { n: h });
    return t('sessions.day', { n: Math.floor(h / 24) });
  }
  function visible() {
    const q = query.trim().toLowerCase();
    return sessions.filter(s => {
      if ((filter === 'claude' || filter === 'codex') && s.agent !== filter) return false;
      if (!q) return true;
      return [label(s), s.model, s.projectLabel, s.nodeName].some(x => String(x || '').toLowerCase().includes(q));
    }).sort((a, b) => (b.updated || 0) - (a.updated || 0));
  }

  // ---------------------------------------------------------------- lifecycle
  function create(opts) {
    const s = { id: uid(), subId: opts.subId, nodeName: opts.nodeName || '', agent: opts.agent, model: opts.model || '',
      projectId: opts.projectId || null, projectLabel: opts.projectLabel || '', perm: opts.agent === 'claude' ? (opts.perm || (app.permDefault ? app.permDefault() : 'default')) : '', convId: null, name: '', group: '', archived: false,
      created: now(), updated: now(), started: 0 };
    // 0.3.58 local-first: without a folder a conversation runs in its own empty scratch folder on
    // the node, not in ~/workspace; the whole workspace only when chosen with 「云端工作区」 on (scratch: false).
    if (!s.projectId) s.scratch = opts.scratch !== undefined ? !!opts.scratch : !!(window.owCloud && !window.owCloud.on());
    else { try { localStorage.setItem('ow.lastLocal.' + s.subId, s.projectId); } catch {} }
    // 0.3.68: a new Claude conversation with a local folder runs on this computer (本机运行) unless chosen otherwise.
    if (s.agent === 'claude' && s.projectId) s.run = opts.run === 'cloud' ? 'cloud' : 'local';
    s.no = nextNo(); s.color = (s.no - 1) % COLORS; s.tno = nextTno(s.agent);
    sessions.push(s); persist(s.subId); render();
    return s;
  }
  // Starts (or reopens) a session in a terminal tab of its own root.
  // One tab per conversation: a running tab is focused; a finished one is replaced (never a
  // second tab); a second click while the first open is still on its way does nothing.
  const opening = new Set();
  // 0.3.61: clicking conversations quickly showed another one (a slower earlier open finished last
  // and took the screen). The last click wins: its row is highlighted at once, and every earlier open that is
  // still on its way neither takes the screen nor starts a terminal for a conversation the user has left.
  let wanted = null, clickSeq = 0;
  function choose(s) {
    wanted = s.id; const seq = ++clickSeq;
    render();
    // Instant when the conversation is already open: show it before anything else.
    if (window.terminals.focusSession && window.terminals.focusSession(s.id)) { ow.invoke('ui_log', { msg: 'switch: shown at once' }).catch(() => {}); }
    open(s, seq).finally(() => { if (seq === clickSeq) { wanted = null; render(); } });
  }
  const inflight = new Map();
  async function open(s, seq) {
    if (opening.has(s.id)) return inflight.get(s.id);
    opening.add(s.id);
    // Never keeps a conversation unopenable: a stuck open frees the guard after 30 s (0.3.19).
    const free = setTimeout(() => opening.delete(s.id), 30000);
    const p = (async () => { try { await openOnce(s, seq); } finally { clearTimeout(free); opening.delete(s.id); inflight.delete(s.id); } })();
    inflight.set(s.id, p);
    return p;
  }
  // 0.3.58 P0: a conversation whose seat was revoked or ended moves to the user's live seat on the
  // same node, silently (the conversation id stays only if the seat is the same account's same home).
  function rebind(s) {
    const live = app && app.liveSeat ? app.liveSeat(s.subId, s.agent, s.nodeName) : s.subId;
    if (!live || live === s.subId) return;
    ow.invoke('ui_log', { msg: 'session: seat gone, moved to the live seat on the same node' }).catch(() => {});
    // 0.3.61: the conversation id stays; on open its transcript (this computer's copy) is carried to the new seat.
    touch(s, { subId: live, moved: true });
  }
  async function openOnce(s, seq) {
    // An open from a click is stale once a later click happened (other opens never are).
    const stale = () => seq !== undefined && seq !== clickSeq;
    rebind(s);
    if (app.selectNode) await app.selectNode(s.subId);
    if (stale()) return; // the user clicked another conversation meanwhile
    if (window.terminals.focusSession && window.terminals.focusSession(s.id)) { touch(s, {}); return; }
    if (window.terminals.dropEnded) window.terminals.dropEnded(s.id);
    if (s.agent === 'shell') { touch(s, { started: s.started || Math.floor(now() / 1000), archived: false }); if (!stale(s)) await window.terminals.open('shell', s.nodeName, '', s.projectId, { session: s.id, subId: s.subId, focusOk: () => !stale() }); return; }
    // Reopen by conversation id; without one, start fresh (never --continue blindly).
    if (!s.convId && s.started) await probe(s, Math.floor(s.started / 1000) - 60);
    if (s.moved) {
      // 0.3.61: continue the same Claude conversation on the new seat when this computer has its
      // transcript; otherwise start fresh (never a resume that cannot work).
      let carried = false;
      if (isLocal(s)) carried = true; // 本机运行: the transcript is on this computer already
      else if (s.convId && s.agent === 'claude') { try { carried = await ow.invoke('agent_transcript_push', { subId: s.subId, projectId: s.projectId, scratch: !s.projectId && s.scratch ? s.id : null, conv: s.convId }); } catch {} }
      touch(s, carried ? { moved: false } : { moved: false, convId: null, started: 0 });
      if (stale()) return;
    }
    const resume = s.convId || '';
    const started = Math.floor(now() / 1000);
    touch(s, { started: s.started || started, archived: false });
    // 0.3.68 P0: a reopened conversation runs the model the picker shows for its seat, not the one it was created with.
    const picked = app.savedModelFor ? app.savedModelFor(s.subId, s.agent) : '';
    const wantModel = picked || s.model || '';
    const openModel = wantModel && app.modelAllowed && !app.modelAllowed(s.subId, s.agent, wantModel) ? '' : wantModel;
    if (stale()) return;
    await window.terminals.open(s.agent, s.nodeName, openModel, s.projectId, { session: s.id, subId: s.subId, resume, perm: s.agent === 'claude' ? (s.perm || 'default') : '', local: isLocal(s), focusOk: () => !stale() });
    if (!s.convId) probeLater(s, started);
  }
  // 0.3.61: this computer keeps a copy of each open Claude conversation's transcript (only when it changed), so the
  // conversation can continue on another seat of the same node later.
  async function pullTranscripts() {
    for (const s of sessions) {
      if (s.agent !== 'claude' || !s.convId || !running(s) || isLocal(s)) continue;
      try { await ow.invoke('agent_transcript_pull', { subId: s.subId, projectId: s.projectId, scratch: !s.projectId && s.scratch ? s.id : null, conv: s.convId }); } catch {}
    }
  }
  setInterval(pullTranscripts, 120000);
  function probeLater(s, since) {
    for (const delay of [8000, 30000]) setTimeout(() => probe(s, since), delay);
  }
  async function probe(s, since) {
    if (s.convId || s.agent === 'shell') return;
    try {
      const id = await ow.invoke('agent_session_probe', { subId: s.subId, kind: s.agent, projectId: s.projectId, since: since || Math.floor((s.started || s.created) / 1000), scratch: !s.projectId && s.scratch ? s.id : null, local: isLocal(s) });
      if (id && !s.convId) { touch(s, { convId: id }); if (s.agent === 'claude' && !isLocal(s)) setTimeout(() => ow.invoke('agent_transcript_pull', { subId: s.subId, projectId: s.projectId, scratch: !s.projectId && s.scratch ? s.id : null, conv: id }).catch(() => {}), 20000); }
      ow.invoke('ui_log', { msg: 'session probe ' + s.agent + ' -> ' + (id || 'none') }).catch(() => {});
    } catch (e) { ow.invoke('ui_log', { msg: 'session probe failed: ' + (e && (e.code || e.message)) }).catch(() => {}); }
  }
  // Tab events from the terminal controller.
  function onTab(ev) {
    const s = sessions.find(x => x.id === ev.session);
    if (!s) return;
    if (ev.type === 'exit' && s.agent !== 'shell') { probe(s, Math.floor((s.started || s.created) / 1000) - 60).then(() => { if (s.convId && s.agent === 'claude' && !isLocal(s)) ow.invoke('agent_transcript_pull', { subId: s.subId, projectId: s.projectId, scratch: !s.projectId && s.scratch ? s.id : null, conv: s.convId }).catch(() => {}); }); render(); }
    else if (ev.type === 'model') touch(s, { model: ev.model || '' });
    else if (ev.type === 'perm') touch(s, { perm: ev.perm || '' });
    // 0.3.68: moved between 本机运行 and 云端运行: the other place has its own transcripts.
    else if (ev.type === 'run') touch(s, { run: ev.run === 'local' ? 'local' : 'cloud', convId: null, started: Math.floor(now() / 1000) });
    else render();
  }

  // ---------------------------------------------------------------- UI
  // Row (0.3.30): type icon, name, last-used time on the right; a green dot while it runs;
  // the seat name in small grey text only when this user has more than one seat on the node.
  function item(s) {
    const live = running(s), n = nodeOf(s);
    const at = window.terminals && window.terminals.visibleTab ? window.terminals.visibleTab() : null, isActive = wanted ? wanted === s.id : (!!at && at.session === s.id && !at.ended);
    const b = el('div', { className: 'session-item c' + s.color + (live ? ' live' : '') + (isActive ? ' active' : '') });
    if (isActive) b.setAttribute('aria-current', 'true');
    b.dataset.session = s.id; b.setAttribute('role', 'listitem');
    const text = el('span', { className: 'session-text' }, el('strong', { textContent: label(s) }));
    if (n.seats > 1 && n.seatName) text.append(el('span', { className: 'session-seat', textContent: n.seatName }));
    const main = el('button', { type: 'button', className: 'session-open', title: [label(s), secondary(s)].filter(Boolean).join(' · ') },
      kindIcon(s.agent), text,
      el('span', { className: 'session-dot' + (live ? ' on' : ''), title: live ? t('sessions.running') : '' }),
      el('span', { className: 'session-time muted', textContent: ago(s.updated) }));
    main.addEventListener('click', () => choose(s));
    text.addEventListener('dblclick', e => { if (e && e.stopPropagation) e.stopPropagation(); if (e && e.preventDefault) e.preventDefault(); editName(s.id, main); });
    // ⋯ appears on hover; its small menu holds the row actions.
    const more = el('button', { type: 'button', className: 'session-more', textContent: '⋯', title: t('sessions.more') });
    more.setAttribute('aria-label', t('sessions.more')); more.setAttribute('aria-haspopup', 'menu'); more.setAttribute('aria-expanded', 'false');
    const act = v => {
      if (v === 'rename') editName(s.id, main);
      else if (v === 'archive') { if (!s.archived && window.terminals.closeSession) window.terminals.closeSession(s.id); touch(s, { archived: !s.archived }); }
      else if (v === 'remove') {
        // 0.3.20: a conversation that never started goes at once; a running one asks first.
        const stale = !s.convId && !s.started && !running(s);
        if (!stale && !window.confirm(t(running(s) ? 'sessions.removeRunning' : 'sessions.removeConfirm'))) return;
        if (window.terminals.closeSession) window.terminals.closeSession(s.id);
        sessions = sessions.filter(x => x !== s); persist(s.subId); render();
      }
    };
    const closePop = () => { rowMenu = null; const p = b.querySelector('.session-menu-pop'); if (p) { if (p.remove) p.remove(); else b.children.splice(b.children.indexOf(p), 1); } more.setAttribute('aria-expanded', 'false'); };
    const showMenu = e => {
      if (e && e.stopPropagation) e.stopPropagation();
      if (e && e.preventDefault && e.type === 'contextmenu') e.preventDefault();
      if (b.querySelector('.session-menu-pop')) { closePop(); return; }
      rowMenu = s.id;
      const pop = el('div', { className: 'session-menu-pop' }); pop.setAttribute('role', 'menu');
      for (const [v, k] of [['rename', 'sessions.rename'], ['archive', s.archived ? 'sessions.unarchive' : 'sessions.archive'], ['remove', 'sessions.remove']]) {
        const it = el('button', { type: 'button', textContent: t(k) }); it.setAttribute('role', 'menuitem'); it.dataset.action = v;
        it.addEventListener('click', () => { closePop(); act(v); });
        pop.append(it);
      }
      b.append(pop); more.setAttribute('aria-expanded', 'true');
    };
    more.addEventListener('click', showMenu);
    // Right-click on the row: the same menu (删除 / 归档 …).
    b.addEventListener('contextmenu', showMenu);
    // Hover ×: 删除 (asks first while it runs; a never-started one goes at once).
    const del = el('button', { type: 'button', className: 'session-del', textContent: '×', title: t('sessions.delete') });
    del.setAttribute('aria-label', t('sessions.delete'));
    del.dataset.sessionDelete = s.id;
    del.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); act('remove'); });
    b.append(main, del, more);
    if (rowMenu === s.id) showMenu();
    return b;
  }
  // ＋ on a node row / in a node chip menu: Claude / Codex / 终端, started on that node.
  function addMenu(key, anchor, onDone) {
    const pop = el('div', { className: 'session-menu-pop node-add-pop' }); pop.setAttribute('role', 'menu');
    for (const k of ['claude', 'codex', 'shell']) {
      const it = el('button', { type: 'button' }, kindIcon(k), el('span', { textContent: k === 'shell' ? t('term.tabShell') : t('sessions.agent.' + k) }));
      it.setAttribute('role', 'menuitem'); it.dataset.kind = k;
      // 0.3.46: an agent no seat on this node includes is off, with the reason behind ?.
      if (app && app.nodeHas && !app.nodeHas(key, k)) { it.disabled = true; pop.append(el('span', { className: 'seat-menu-off' }, it, window.helpTip ? window.helpTip(t('seat.noAgent', { a: k === 'codex' ? 'Codex' : 'Claude' })) : '')); continue; }
      it.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (pop.remove) pop.remove(); if (onDone) onDone(); startOn(key, k); });
      pop.append(it);
    }
    anchor.append(pop);
    return pop;
  }
  function startOn(key, kind) {
    if (app && app.startOn) return app.startOn(key, kind);
    return newConversation(kind);
  }
  // One row per node: the user's live nodes (app.nodes()) and the nodes of saved conversations.
  function nodeList(live) {
    const out = new Map();
    for (const n of (app && app.nodes ? app.nodes() : [])) if (n && n.key) out.set(n.key, { ...n, items: [] });
    for (const s of live) { const n = nodeOf(s); if (!out.has(n.key)) out.set(n.key, { ...n, items: [] }); out.get(n.key).items.push(s); }
    const cur = currentNodeKey(), keys = [...out.keys()];
    return keys.sort((x, y) => (x === cur ? -1 : y === cur ? 1 : 0) || keys.indexOf(x) - keys.indexOf(y)).map(k => out.get(k));
  }
  // 0.3.38 FINAL: 「我的节点 ▾」 (the header) opens the list of EVERY node with a seat of the user
  // or owned by them (已打开 / 未打开 / 离线 / 已结束); a click opens one into the tree. The tree holds
  // only the opened nodes: ▾/▸, status dot + word (连接中 / 已连接 / 已断开 ↻), running count, ＋, ⋯
  // (关闭 / 订阅详情 / 续费 ↗ / 管理). 关闭 takes it out of the tree; nothing is deleted.
  let openEnded = false;
  function stateWord(n) { return t(n.connected ? 'sw.connected' : n.busy ? 'sw.connecting' : n.ended ? 'sw.ended' : n.online === false ? 'sw.off' : 'sw.disconnected'); }
  function dotOf(n) { return el('span', { className: 'dot' + (n.connected ? ' on' : n.busy ? ' busy' : n.online && !n.ended ? ' online' : '') }); }
  function confirmLine(anchor, text, yesLabel, fn) {
    const old = root.querySelector('.disc-confirm'); if (old && old.remove) old.remove();
    const yes = el('button', { type: 'button', className: 'small danger', textContent: yesLabel });
    const no = el('button', { type: 'button', className: 'small', textContent: t('sessions.cancel') });
    const line = el('div', { className: 'close-all-confirm disc-confirm' }, el('span', { textContent: text }), yes, no);
    yes.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (line.remove) line.remove(); fn(); });
    no.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (line.remove) line.remove(); });
    if (anchor.after) anchor.after(line); else root.append(line);
  }
  const runningOn = key => forNode(key).filter(x => running(x)).length;
  // The 「我的节点 ▾」 list.
  function nodesPop(anchor, btn) {
    const old = root.querySelector('.nodes-pop'); if (old) { if (old.remove) old.remove(); btn.setAttribute('aria-expanded', 'false'); return; }
    const pop = el('div', { className: 'session-menu-pop nodes-pop' }); pop.setAttribute('role', 'listbox');
    const all = allNodes();
    if (!all.length) {
      const b = el('button', { type: 'button', className: 'small primary', textContent: t('sw.goBrowse') }); b.addEventListener('click', () => { if (pop.remove) pop.remove(); if (app && app.browse) app.browse(); });
      pop.append(el('div', { className: 'np-empty' }, el('p', { className: 'muted small', textContent: t('sw.empty') }), b));
    }
    const groups = [['open', n => n.opened && !n.ended], ['closed', n => !n.opened && !n.ended && n.online !== false], ['off', n => !n.opened && !n.ended && n.online === false], ['ended', n => n.ended]];
    for (const [g, f] of groups) {
      const list = all.filter(f); if (!list.length) continue;
      const fold = g === 'ended' && !openEnded;
      const h = el('div', { className: 'np-group' + (g === 'ended' ? ' link' : ''), textContent: t('np.' + g) + (g === 'ended' ? ' (' + list.length + ') ' + (fold ? '▸' : '▾') : '') });
      if (g === 'ended') h.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); openEnded = !openEnded; if (pop.remove) pop.remove(); nodesPop(anchor, btn); });
      pop.append(h);
      if (fold) continue;
      for (const n of list) {
        const row = el('div', { className: 'np-item' });
        const meta = [n.seats.join(' · '), n.end].filter(Boolean).join(' · ');
        const main = el('button', { type: 'button', className: 'np-row' }, dotOf(n), el('span', { className: 'np-text' },
          el('span', { className: 'np-name' }, ...(n.own ? [el('span', { className: 'own', textContent: '⌂', title: t('ws.ownNode') })] : []), el('span', { className: 'np-label', textContent: n.label })),
          ...(meta ? [el('span', { className: 'np-meta', textContent: meta })] : [])));
        main.setAttribute('role', 'option'); main.dataset.node = n.key;
        main.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (pop.remove) pop.remove(); btn.setAttribute('aria-expanded', 'false'); if (app && app.addNode) app.addNode(n.key); });
        row.append(main);
        if (n.hasSeat || n.own) {
          const more = el('button', { type: 'button', className: 'node-more', textContent: '⋯', title: t('sessions.nodeMore') });
          more.setAttribute('aria-haspopup', 'menu'); more.setAttribute('aria-expanded', 'false');
          more.addEventListener('click', ev => {
            if (ev && ev.stopPropagation) ev.stopPropagation();
            const o = row.querySelector('.np-more'); if (o) { if (o.remove) o.remove(); more.setAttribute('aria-expanded', 'false'); return; }
            const m = el('div', { className: 'session-menu-pop np-more' }); m.setAttribute('role', 'menu');
            const it = (k, fn) => { const b = el('button', { type: 'button', textContent: t(k) }); b.setAttribute('role', 'menuitem'); b.addEventListener('click', e2 => { if (e2 && e2.stopPropagation) e2.stopPropagation(); if (pop.remove) pop.remove(); fn(); }); m.append(b); };
            if (n.hasSeat && app.subDetail) it('tree.subDetail', () => app.subDetail(n.key));
            if (n.renew && app.renewNode) it('tree.renew', () => app.renewNode(n.key));
            if (n.own && app.manageNode) it('local.manage', () => app.manageNode(n.key));
            more.setAttribute('aria-expanded', 'true');
            row.append(m);
          });
          row.append(more);
        }
        pop.append(row);
      }
    }
    const buy = el('button', { type: 'button', className: 'link small np-buy', textContent: '＋ ' + t('sw.buy') });
    buy.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (pop.remove) pop.remove(); if (app && app.browse) app.browse(); });
    pop.append(el('div', { className: 'np-foot' }, buy));
    btn.setAttribute('aria-expanded', 'true');
    anchor.append(pop);
  }
  function openNodes() { setTimeout(() => { const b = root && root.querySelector('.tree-title-btn'); if (b && !root.querySelector('.nodes-pop')) b.click(); }, 0); }
  // Nodes from the app; without it (unit tests) from the conversations, all open.
  function allNodes() {
    if (app && app.switchNodes) return app.switchNodes();
    return nodeList(sessions.filter(x => !x.archived)).map(n => ({ key: n.key, label: n.label, own: !!n.own, opened: true, group: n.online === false ? 'off' : 'idle', online: n.online, connected: false, busy: false, ended: false,
      subId: n.usable === false ? null : ((n.items[0] || {}).subId || subId), seats: [], end: '', renew: null, hasSeat: true }));
  }
  function render() {
    if (!root) return;
    if (root.scrollLeft) root.scrollLeft = 0; // never shifted sideways (0.3.57)
    if (editing) { renderLater = true; return; }
    root.textContent = '';
    if (!['all', 'claude', 'codex'].includes(filter)) filter = 'all';
    const nodesAll = allNodes();
    const tree = nodesAll.filter(n => n.opened);
    const title = el('button', { type: 'button', className: 'tree-title-btn' }, el('strong', { textContent: t('tree.title') }), el('span', { className: 'caret', textContent: '▾' }));
    title.setAttribute('aria-haspopup', 'listbox'); title.setAttribute('aria-expanded', 'false'); title.title = t('np.tip');
    const closeAll = el('button', { type: 'button', className: 'link small sessions-close-all', textContent: t('sessions.closeAll') });
    closeAll.hidden = !tree.length;
    closeAll.addEventListener('click', () => {
      if (!app || !app.closeAll) return;
      const run = tree.reduce((a, n) => a + runningOn(n.key), 0);
      if (!run) { app.closeAll(); return; }
      confirmLine(head, t('tree.closeRunning', { n: run }), t('sessions.closeAll'), () => app.closeAll());
    });
    const funnel = el('button', { type: 'button', className: 'icon-btn tree-filter' + (filter !== 'all' ? ' on' : ''), title: t('tree.filter') });
    funnel.setAttribute('aria-label', t('tree.filter')); funnel.setAttribute('aria-haspopup', 'menu');
    if (document.createElementNS) { const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('aria-hidden', 'true'); svg.innerHTML = '<path d="M2 3h12l-4.6 5.4v4.1l-2.8 1.5V8.4z"/>'; funnel.append(svg); } else funnel.textContent = '⏷';
    funnel.addEventListener('click', e => {
      if (e && e.stopPropagation) e.stopPropagation();
      const old = root.querySelector('.tree-filter-pop'); if (old) { if (old.remove) old.remove(); return; }
      const pop = el('div', { className: 'session-menu-pop tree-filter-pop' }); pop.setAttribute('role', 'menu');
      for (const k of ['all', 'claude', 'codex']) {
        const it = el('button', { type: 'button', textContent: (filter === k ? '✓ ' : '') + t('sessions.f.' + k) }); it.setAttribute('role', 'menuitemradio'); it.dataset.filter = k;
        it.addEventListener('click', () => { filter = k; render(); });
        pop.append(it);
      }
      head.append(pop);
    });
    const head = el('div', { className: 'sessions-head tree-head' }, title, el('span', { className: 'tools' }, closeAll, funnel));
    title.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); nodesPop(head, title); });
    root.append(head);
    if (sessions.length > 8 || query) {
      const search = el('input', { type: 'search', value: query, placeholder: t('sessions.search'), className: 'session-search' });
      search.addEventListener('input', () => { query = search.value; renderList(); });
      root.append(search);
    }
    const list = el('div', { className: 'session-list' }); list.setAttribute('role', 'list');
    root.append(list);
    function nodeRow(n, cur) {
      const items = visible().filter(x => nodeOf(x).key === n.key && !x.archived);
      const isCur = n.key === cur, open = isCur ? !closedSeats.has(n.key) : openSeats.has(n.key);
      const row = el('div', { className: 'node-group g-' + n.group + (isCur ? ' current' : '') + (n.online === false ? ' offline' : '') });
      row.dataset.node = n.key;
      const caret = el('span', { className: 'caret', textContent: open ? '▾' : '▸', title: t(open ? 'sessions.fold' : 'sessions.unfold') });
      caret.setAttribute('role', 'button');
      caret.addEventListener('click', e => {
        if (e && e.stopPropagation) e.stopPropagation();
        const set = isCur ? closedSeats : openSeats;
        if (isCur ? open : !open) set.add(n.key); else set.delete(n.key);
        write(TREE, { open: [...openSeats], closed: [...closedSeats] }); renderList();
      });
      const runN = runningOn(n.key);
      const h = el('button', { type: 'button', className: 'node-toggle' },
        caret, dotOf(n), ...(n.own ? [el('span', { className: 'own', textContent: '⌂', title: t('ws.ownNode') })] : []), ...(n.gift ? [el('span', { className: 'seat-type gift-badge', textContent: t('seat.t.gift') })] : []),
        el('span', { className: 'node-name', textContent: n.label || '—' }),
        ...(runN > 0 ? [el('span', { className: 'node-count', textContent: String(runN), title: t('tree.running', { n: runN }) })] : []),
        el('span', { className: 'node-state', textContent: stateWord(n) }));
      h.title = [n.label, stateWord(n), n.seats.join(' · '), n.end].filter(Boolean).join(' · ');
      h.setAttribute('aria-expanded', String(open));
      h.dataset.nodeOpen = n.key;
      // 0.3.42: one click = connect + open the conversation (most recent tab, else the last agent).
      h.addEventListener('click', () => { if (app && app.openNodeConv) app.openNodeConv(n.key); else if (app && app.pickNode) app.pickNode(n.key); });
      row.append(h);
      // 已断开 on a reachable node: ↻ reconnects (as a click on the row does).
      if (n.subId && !n.connected && !n.busy && n.online !== false) {
        const re = el('button', { type: 'button', className: 'icon-btn node-reconnect', textContent: '↻', title: t('sw.reconnect') });
        re.setAttribute('aria-label', t('sw.reconnect'));
        re.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (app && app.pickNode) app.pickNode(n.key); });
        row.append(re);
      }
      const more = el('button', { type: 'button', className: 'node-more', textContent: '⋯', title: t('sessions.nodeMore') + ' · ' + t('tree.closeHelp') });
      more.setAttribute('aria-label', t('sessions.nodeMore')); more.setAttribute('aria-haspopup', 'menu'); more.setAttribute('aria-expanded', 'false');
      more.addEventListener('click', e => {
        if (e && e.stopPropagation) e.stopPropagation();
        const old = row.querySelector('.node-more-pop'); if (old) { if (old.remove) old.remove(); more.setAttribute('aria-expanded', 'false'); return; }
        const pop = el('div', { className: 'session-menu-pop node-more-pop' }); pop.setAttribute('role', 'menu');
        const it = (key, action, fn, tip) => { const b = el('button', { type: 'button', textContent: t(key) }); if (tip) b.title = tip; b.setAttribute('role', 'menuitem'); b.dataset.action = action; b.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (pop.remove) pop.remove(); more.setAttribute('aria-expanded', 'false'); fn(); }); pop.append(b); };
        it('tree.close', 'close-node', () => {
          const r = runningOn(n.key);
          if (!r) { app.closeNode(n.key); return; }
          confirmLine(row, t('tree.closeRunning', { n: r }), t('tree.close'), () => app.closeNode(n.key));
        }, t('tree.closeHelp'));
        if (n.hasSeat && app.subDetail) it('tree.subDetail', 'sub-detail', () => app.subDetail(n.key));
        if (n.renew && app.renewNode) it('tree.renew', 'renew', () => app.renewNode(n.key));
        if (n.own && app.manageNode) it('local.manage', 'manage', () => app.manageNode(n.key));
        pop.append(el('p', { className: 'muted small node-more-help', textContent: t('tree.closeHelp') }));
        more.setAttribute('aria-expanded', 'true');
        row.append(pop);
      });
      row.append(more);
      if (n.subId) {
        const add = el('button', { type: 'button', className: 'node-add', textContent: '＋', title: t('sessions.add') });
        add.setAttribute('aria-label', t('sessions.add'));
        // 0.3.42: ＋ starts the agent last used on this node at once (Claude by default); the small
        // ▾ next to it keeps Codex / 终端.
        add.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); startOn(n.key, app && app.nodeAgent ? app.nodeAgent(n.key) : 'claude'); });
        const more2 = el('button', { type: 'button', className: 'node-add-more', textContent: '▾', title: t('nc.more') });
        more2.setAttribute('aria-label', t('nc.more')); more2.setAttribute('aria-haspopup', 'menu'); more2.setAttribute('aria-expanded', 'false');
        more2.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); const old = row.querySelector('.node-add-pop'); if (old) { if (old.remove) old.remove(); more2.setAttribute('aria-expanded', 'false'); return; } addMenu(n.key, row, () => more2.setAttribute('aria-expanded', 'false')); more2.setAttribute('aria-expanded', 'true'); });
        row.append(add, more2);
      }
      list.append(row);
      if (!open) return;
      const kids = el('div', { className: 'node-children' });
      if (!n.ended) for (const x of items) kids.append(item(x));
      if ((!items.length || n.ended) && n.subId) {
        const plus = el('button', { type: 'button', className: 'node-add', textContent: '＋', title: t('sessions.add') });
        plus.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); startOn(n.key, app && app.nodeAgent ? app.nodeAgent(n.key) : 'claude'); });
        kids.append(el('div', { className: 'node-empty-row' }, el('span', { className: 'muted small node-empty', textContent: t('tree.noConv') }), plus));
      }
      if (kids.children && kids.children.length) list.append(kids);
    }
    function renderList() {
      list.textContent = '';
      const nodes = allNodes().filter(n => n.opened), cur = subId ? currentNodeKey() : '';
      if (!nodes.length) {
        const any = nodesAll.length > 0;
        const e = el('div', { className: 'tree-empty' }, el('p', { className: 'muted', textContent: t(any ? 'np.emptyTree' : 'sw.empty') }));
        if (any) { const b = el('button', { type: 'button', className: 'small', textContent: t('tree.title') + ' ▾' }); b.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); nodesPop(head, title); }); e.append(el('div', { className: 'row' }, b)); }
        else { const b = el('button', { type: 'button', className: 'small primary', textContent: t('sw.goBrowse') }); b.addEventListener('click', () => { if (app && app.browse) app.browse(); }); e.append(el('div', { className: 'row' }, b)); }
        list.append(e);
      }
      // 0.3.42: ended seats never sit at the top: they fold into 「已结束 (n) ▸」 at the bottom.
      for (const n of nodes) if (!n.ended) nodeRow(n, cur);
      const endedNodes = nodes.filter(n => n.ended);
      if (endedNodes.length) {
        const h = el('button', { type: 'button', className: 'session-group link tree-ended', textContent: t('sw.ended') + ' (' + endedNodes.length + ')' + (openEndedTree ? ' ▾' : ' ▸') });
        h.setAttribute('aria-expanded', String(openEndedTree));
        h.addEventListener('click', () => { openEndedTree = !openEndedTree; renderList(); });
        list.append(h);
        if (openEndedTree) for (const n of endedNodes) nodeRow(n, cur);
      }
      // 归档: archived conversations and those of ended seats.
      // A closed node's conversations stay with it (not here); unknown nodes (seat gone) go here too.
      const openKeys = new Set(nodes.map(x => x.key)), endedKeys = new Set(nodes.filter(x => x.ended).map(x => x.key)), known = new Set(nodesAll.map(x => x.key));
      const archived = visible().filter(x => { const k = nodeOf(x).key; if (!known.has(k)) return true; if (!openKeys.has(k)) return false; return x.archived || endedKeys.has(k); });
      if (archived.length) {
        const h = el('button', { type: 'button', className: 'session-group link', textContent: t('sessions.archived', { n: archived.length }) + (openArchived ? ' ▾' : ' ▸') });
        h.addEventListener('click', () => { openArchived = !openArchived; renderList(); });
        list.append(h);
        if (openArchived) for (const x of archived) list.append(item(x));
      }
    }
    renderList();
  }
  function show(id) { const changed = id !== subId; subId = id; render(); if (changed && id) pull(id); }
  function init(container, hooks) {
    root = container; app = hooks; load(); render();
    if (document.addEventListener) document.addEventListener('click', () => { rowMenu = null; for (const p of root.querySelectorAll ? root.querySelectorAll('.session-menu-pop') : []) p.remove(); });
    setInterval(() => { if (!document.hidden) render(); }, 60000); // times stay fresh; nothing while hidden
  }
  // A plain 「打开 Claude/Codex」 also becomes a session in the list.
  async function startNew(opts) { const s = create(opts); await open(s); return s; }
  // The conversation id of a session, read from the node now if not known yet
  // (a model switch must continue this tab's conversation, not a newer one).
  async function conversationFor(id) {
    const s = sessions.find(x => x.id === id);
    if (!s) return null;
    if (!s.convId) await probe(s, Math.floor((s.started || s.created) / 1000) - 60);
    return s.convId || null;
  }
  // The conversation's folder changed (moved before its first message).
  function setFolder(id, projectId, projectLabel) { const s = sessions.find(x => x.id === id); if (s) touch(s, { projectId: projectId || null, projectLabel: projectId ? projectLabel || '' : '' }); }
  function find(id) { return sessions.find(x => x.id === id) || null; }
  // 新对话 (sidebar button and the shortcut): open the new-conversation form.
  // ＋新对话 (0.3.19): starts at once with the last-used agent, model, folder and permission mode
  // (no form); each can still be changed in the conversation bar.
  function newConversation(kind) {
    if (!app || !app.connected()) return false;
    const agent = kind || app.agent() || 'claude', pid = (app.newFolder ? app.newFolder() : app.projectId()) || null;
    // 0.3.46 P0: never start an agent on a seat that doesn't include it; the node's seat that does takes it.
    if (app.seatHas && !app.seatHas(subId, agent) && app.startOn && app.nodeOf) { const n = app.nodeOf(subId); if (n && n.key) { app.startOn(n.key, agent); return true; } }
    const perm = agent === 'claude' && app.perm ? app.perm() : '';
    // 0.3.58 P0: a new chat always uses a live seat (the selected one may have been revoked).
    const seat = (app.liveSeat ? app.liveSeat(subId, agent, app.nodeName()) : subId) || subId;
    const base = { subId: seat, nodeName: app.nodeName(), agent, model: app.savedModel(agent) || '', perm, run: app.nextRun ? app.nextRun() : 'local' };
    const start = (projectId, extra) => { const p = projectId ? app.projects().find(x => (x.id || '') === projectId) : null; const s = create(Object.assign({}, base, { projectId, projectLabel: p && p.id ? p.label : '' }, extra || {})); open(s); return s; };
    // A folder already chosen for the next conversation (panel, no conversation open): straight there.
    if (pid) { start(pid); return true; }
    // 0.3.58 local-first: ＋新对话 asks for a folder on this computer first.
    folderSheet(start);
    return true;
  }
  // The new-conversation folder sheet: the last local folder (one click), another local folder, no
  // folder (an empty temporary folder on the node), and the whole workspace only with 「云端工作区」 on.
  let sheet = null;
  function closeSheet() { if (sheet && sheet.remove) sheet.remove(); sheet = null; if (document.removeEventListener) document.removeEventListener('keydown', sheetKey, true); }
  function sheetKey(e) { if (!sheet) return; if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeSheet(); } }
  function folderSheet(start) {
    closeSheet();
    const sid = subId, list = app.projects().filter(x => x && x.id);
    let last = null; try { last = localStorage.getItem('ow.lastLocal.' + sid); } catch {}
    const lastF = last && list.find(x => x.id === last);
    const card = el('div', { className: 'nc-card' });
    card.setAttribute('role', 'dialog'); card.setAttribute('aria-modal', 'true'); card.setAttribute('aria-label', t('nc.title'));
    const head = el('div', { className: 'nc-head' }, el('strong', { textContent: t('nc.title') }));
    if (window.helpTip) head.append(window.helpTip(t('nc.tip')));
    card.append(head);
    const opt = (key, label, sub, primary, run) => {
      const b = el('button', { type: 'button', className: 'nc-opt' + (primary ? ' primary' : '') }, el('strong', { textContent: label }), ...(sub ? [el('span', { className: 'muted', textContent: sub })] : []));
      b.dataset.nc = key;
      b.addEventListener('click', async () => { closeSheet(); try { await run(); } catch (e) { ow.invoke('ui_log', { msg: 'new chat folder: ' + (e && (e.code || e.message)) }).catch(() => {}); } });
      card.append(b);
      return b;
    };
    if (lastF) opt('last', t('nc.last', { p: lastF.label }), '', true, async () => { if (window.syncView && window.syncView.ensureLive && !(await window.syncView.ensureLive(lastF.id, { ask: true, from: 'new' }))) return; start(lastF.id); });
    opt('pick', t('nc.pick'), '', !lastF, async () => {
      const f = window.convBar && window.convBar.pickLocal ? await window.convBar.pickLocal() : null;
      if (!f || sid !== subId) return;
      if (window.syncView && window.syncView.ensureLive && !(await window.syncView.ensureLive(f.id, { ask: true, from: 'new' }))) return;
      start(f.id);
    });
    opt('none', t('nc.none'), '', false, async () => { start(null, { scratch: true }); });
    if (window.owCloud && window.owCloud.on()) opt('ws', t('nc.ws'), '', false, async () => { start(null, { scratch: false }); });
    const cancel = el('button', { type: 'button', className: 'nc-cancel small', textContent: t('common.cancel') });
    cancel.addEventListener('click', closeSheet);
    card.append(cancel);
    sheet = el('div', { className: 'nc-sheet' }, card);
    sheet.addEventListener('click', e => { if (e.target === sheet) closeSheet(); });
    (document.body || root).append(sheet);
    if (document.addEventListener) document.addEventListener('keydown', sheetKey, true);
    const first = card.querySelector ? card.querySelector('.nc-opt') : null;
    if (first && first.focus) first.focus();
  }
  // Conversations of one node (top-bar chip menu), most recent first.
  function forNode(key) { return sessions.filter(s => !s.archived && nodeOf(s).key === key).sort((a, b) => (b.updated || 0) - (a.updated || 0)); }
  window.sessionsView = { holding: () => !!editing || !!rowMenu, choose, wanted: () => wanted, moveSeat: (id, sub) => { const x = sessions.find(y => y.id === id); if (x && sub && x.subId !== sub) touch(x, { subId: sub, convId: null, started: 0 }); }, folderSheet: () => !!sheet, closeSheet, closeRowMenu: () => { rowMenu = null; }, editName, renaming: () => !!editing, forNode, kindIcon, addMenu, label: id => { const s = sessions.find(x => x.id === id); return s ? label(s) : ''; }, newConversation, openNodes, setFolder, find, meta, conversationFor, init, show, render, onTab, startNew, open, list: () => sessions.slice(), merge, probe };
})();
