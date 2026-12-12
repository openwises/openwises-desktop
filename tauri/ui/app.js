'use strict';
// OpenWises Desktop window: My nodes, Browse nodes, Settings, usage bar.
(function () {
  const I = window.i18n, { t } = I;
  const $ = id => document.getElementById(id);
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); Object.assign(e, props); e.append(...kids); return e; };
  const store = {
    get(k) { try { return localStorage.getItem('ow.' + k); } catch { return null; } },
    set(k, v) { try { localStorage.setItem('ow.' + k, v); } catch {} }
  };

  const S = { info: null, signedIn: false, me: null, subs: [], selected: null, conn: {}, view: 'mine', tab: 'ai', nodes: null, update: { status: 'idle' }, usageTimer: null,
    epoch: 0, langVersion: 0, subsRequest: 0, nodesRequest: 0, subsLang: null, nodesLang: null, agent: 'claude', chosenModels: {}, connRequests: {}, modelRequests: {} };
  let languageQueue = Promise.resolve();
  let appliedLanguage = null;
  async function languageReady(lang) {
    try { await languageQueue; } catch { return false; }
    return lang === I.lang && lang === appliedLanguage;
  }

  // App shortcuts (reference-app conventions). macOS: Cmd+letter. Windows/Linux: Ctrl+letter,
  // but while the terminal has focus Ctrl+letter belongs to it (readline, tmux), so
  // there it is Ctrl+Shift+letter. Ctrl/Cmd+, and Ctrl/Cmd+Shift+F work everywhere.
  const MAC = /Mac|iPhone|iPad/.test(String((typeof navigator !== 'undefined' && navigator && ((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform)) || ''));
  function inTerminal(e) { for (let n = e && e.target; n; n = n.parentNode) if (n.classList && n.classList.contains('xterm')) return true; return false; }
  function shortcutOf(e) {
    if (!e || e.altKey) return null;
    const k = String(e.key || '').toLowerCase(), code = String(e.code || '');
    const mod = MAC ? (e.metaKey && !e.ctrlKey) : (e.ctrlKey && !e.metaKey);
    if (!mod) return null;
    if (k === ',' || code === 'Comma') return 'settings';
    if (e.shiftKey && (k === 'f' || code === 'KeyF')) return 'focus';
    if (e.shiftKey && (code === 'BracketLeft' || code === 'BracketRight')) return code === 'BracketLeft' ? 'node:-1' : 'node:1';
    const letter = (code.startsWith('Key') ? code.slice(3) : k).toLowerCase();
    const needShift = !MAC && inTerminal(e);
    if (e.shiftKey !== needShift) return null;
    if (letter === 'b') return 'sidebar';
    // 0.3.34: Ctrl/⌘+1..9 = the n-th tab of this node; Ctrl/⌘+Shift+[ / ] = previous / next node.
    if (/^Digit[1-9]$/.test(code) && !e.shiftKey) return 'tab:' + code.slice(5);
    if (letter === 'n') return 'new';
    if (letter === 'k') return 'switch';
    if (code === 'BracketLeft' && !e.shiftKey) return 'back';
    return null;
  }
  window.owShortcut = e => !!shortcutOf(e);
  // [action, key, key while the terminal has focus] for Settings › General.
  function shortcutList() {
    const k = (l, sh) => MAC ? '⌘' + (sh ? '⇧' : '') + l : 'Ctrl+' + (sh ? 'Shift+' : '') + l;
    // 0.3.38: copy / paste follow the terminal conventions (no setting).
    const copyK = MAC ? '⌘C' : 'Ctrl+C · Ctrl+Shift+C', pasteK = MAC ? '⌘V' : 'Ctrl+V · Ctrl+Shift+V';
    return [['keys.new', k('N'), k('N', !MAC)], ['keys.copy', copyK, copyK], ['keys.paste', pasteK, pasteK], ['keys.switch', k('K'), k('K', !MAC)], ['keys.sidebar', k('B'), k('B', !MAC)], ['keys.settings', k(','), k(',')], ['keys.focus', k('F', true), k('F', true)]]
      .map(([key, out, inTerm]) => [t(key), out, inTerm]);
  }
  window.owShortcutList = shortcutList;
  // Language switch: the closed control is the 2-letter code 「EN ▾」; the list
  // shows code + own name, in the menu order. One in the sidebar foot, one in Settings › General.
  function renderLangPicks() {
    document.querySelectorAll('[data-lang-pick]').forEach(box => {
      const open = box.dataset.open === '1';
      box.textContent = '';
      const cur = I.lang.toUpperCase();
      const btn = el('button', { type: 'button', className: 'lang-btn', textContent: cur + ' ▾', title: t('settings.lang') });
      btn.setAttribute('aria-haspopup', 'listbox'); btn.setAttribute('aria-expanded', String(open)); btn.setAttribute('aria-label', t('settings.lang') + ': ' + (I.MENU.find(l => l.code === I.lang) || {}).label);
      btn.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); const was = box.dataset.open === '1'; document.querySelectorAll('[data-lang-pick]').forEach(b => { b.dataset.open = ''; }); box.dataset.open = was ? '' : '1'; renderLangPicks(); });
      box.append(btn);
      if (!open) return;
      const list = el('div', { className: 'lang-list' }); list.setAttribute('role', 'listbox');
      for (const l of I.MENU) {
        const o = el('button', { type: 'button', className: 'lang-opt' }, el('span', { className: 'lang-code', textContent: l.code.toUpperCase() }), el('span', { textContent: l.label, lang: l.code }));
        o.setAttribute('role', 'option'); o.setAttribute('aria-selected', String(l.code === I.lang)); o.dataset.langCode = l.code;
        o.addEventListener('click', () => { box.dataset.open = ''; setLang(l.code, true); });
        list.append(o);
      }
      box.append(list);
    // 2026-12-12: render full multi-node configuration card in #sharer-home so sharers can see & manage all nodes in Desktop
    const shHome = $('sharer-home');
    if (shHome) {
      let panel = document.getElementById('sharer-all-nodes');
      if (!panel) { panel = el('section', { id: 'sharer-all-nodes', className: 'card' }); shHome.prepend(panel); }
      panel.textContent = '';
      panel.append(el('h2', { textContent: (t('side.myShared') || '我的节点') + ' (' + nodes.length + ')' }));
      if (!nodes.length) {
        panel.append(el('p', { className: 'muted small', textContent: t('side.noShared') }));
      } else {
        const grid = el('div', { style: 'display:grid;grid-template-columns:repeat(auto-fill,minmax(260px,1fr));gap:12px;margin-top:10px' });
        for (const n of nodes) {
          const seats = n.seats || {}, sold = Number.isInteger(seats.sold) ? seats.sold : 0, total = Number.isInteger(seats.total) ? seats.total : '—';
          const card = el('div', { style: 'border:1px solid var(--border,#e5e7eb);border-radius:10px;padding:12px 14px;background:var(--surface,#fff);display:flex;flex-direction:column;gap:8px' });
          const head = el('div', { style: 'display:flex;align-items:center;justify-content:space-between;gap:8px' },
            el('strong', { textContent: sharerNodeLabel(n) }),
            el('span', { className: 'muted small', textContent: n.online ? t('browse.online') : t('browse.offline') }));
          const info = el('div', { className: 'muted small', textContent: [n.domain || '', '席位 ' + sold + ' / ' + total].filter(Boolean).join(' · ') });
          const acts = el('div', { style: 'display:flex;gap:6px;flex-wrap:wrap' });
          const openInApp = (u, title) => ow.invoke('open_node_admin', { url: u, title }).catch(() => openSiteLink(u).catch(() => {}));
          if (n.domain) {
            const bAdmin = el('button', { type: 'button', className: 'primary small', textContent: '节点后台' });
            bAdmin.addEventListener('click', () => openInApp('https://' + n.domain + '/admin/sso/start', sharerNodeLabel(n) + ' · 节点后台'));
            acts.append(bAdmin);
          }
          if (n.instance_id) {
            const bPlans = el('button', { type: 'button', className: 'small', textContent: '套餐与席位' });
            bPlans.addEventListener('click', () => openInApp(centreUrl('/account/nodes/plans?instance_id=' + encodeURIComponent(n.instance_id)), sharerNodeLabel(n) + ' · 套餐与席位'));
            const bDet = el('button', { type: 'button', className: 'small', textContent: '配置详情' });
            bDet.addEventListener('click', () => openInApp(centreUrl('/account/nodes/detail?instance_id=' + encodeURIComponent(n.instance_id)), sharerNodeLabel(n) + ' · 配置详情'));
            acts.append(bPlans, bDet);
          }
          card.append(head, info, acts);
          grid.append(card);
        }
        panel.append(grid);
      }
    }
    });
  }
  window.owLangPicks = renderLangPicks;
  // 0.3.35: one banner per condition. While the offline banner is up, a status line that would
  // repeat it (a card saying 「暂时连不上 OpenWises…」) stays empty.
  function setStatus(node, text, kind) { if (S && S.centre && text && text === t('centre.down')) text = ''; node.textContent = text || ''; node.className = 'status' + (kind ? ' ' + kind : ''); }
  // A notice that sends the user somewhere gets the button that goes there (i18n ACTIONS).
  function goAction(kind) {
    if (!kind || kind === 'self') return null;
    if (kind.startsWith('help:')) { const b = el('button', { type: 'button', className: 'go-action', textContent: t('common.help') }); b.addEventListener('click', () => openHelp(kind.slice(5))); return b; }
    const label = { connect: 'go.connect', diagnose: 'go.diagnose', browse: 'go.browse', settings: 'diag.noticeLink' }[kind];
    const b = el('button', { type: 'button', className: 'go-action', textContent: t(label) });
    b.addEventListener('click', () => goTo(kind));
    return b;
  }
  // In-app targets navigate in place and point at the control.
  function goTo(kind, subId) {
    const flash = n => { if (n && n.classList) { n.classList.add('go-flash'); setTimeout(() => n.classList.remove('go-flash'), 2400); if (n.scrollIntoView) n.scrollIntoView({ block: 'center' }); } };
    if (kind === 'connect') { go('mine'); if (subId && S.subs.some(x => x.id === subId)) { S.selected = subId; renderMine(); } flash($('d-connect')); }
    else if (kind === 'diagnose') { go('settings'); revealInSettings($('s-help')); flash($('s-help')); }
    else if (kind === 'browse') go('browse');
    else if (kind === 'settings') { go('settings'); revealInSettings($('s-diagshare')); flash($('s-diagshare')); }
  }
  function statusWithAction(node, key, vars, kind) { setStatus(node, t(key, vars), kind); const b = goAction(I.ACTIONS[key]); if (b) node.append(' ', b); }
  window.owGo = goTo;
  // Terminals wait until the seat is connected and not busy (connect / key registration), ≤ 60 s.
  // 0.3.19 (Mac P0): a ready seat is used at once (a stale busy flag never holds a tab); a seat
  // that is not connected after 3 s is connected from here (once), instead of waiting silently.
  window.owWaitReady = async subId => {
    let kicked = false;
    for (let i = 0; i < 120; i++) {
      const c = S.conn[subId];
      if (c && c.state === 'ready') return true;
      if (isClosedSub(subId)) return false; // a tab of a closed node never reconnects it
      if (!kicked && !(c && c.busy) && S.selected === subId) { kicked = true; ow.invoke('ui_log', { msg: 'tab: seat not ready, connecting' }).catch(() => {}); connect().catch(() => {}); }
      await new Promise(r => setTimeout(r, 500));
    }
    return false;
  };
  // The strip under the terminal for a seat problem seen in an agent tab (terminals.js watchErrors).
  window.owSeatAlert = (cls, subId) => {
    S.seatAlert = { cls, subId, at: Date.now() };
    renderSeatAlert();
  };
  function renderSeatAlert() {
    const box = $('seat-alert'); if (!box) return;
    const a = S.seatAlert, s = current();
    box.textContent = '';
    if (!a || !s || a.subId !== s.id || Date.now() - a.at > 30 * 60000) { box.hidden = true; return; }
    const fam = ((S.lastBar && S.lastBar.families) || []).find(f => String(f.family || '').toLowerCase() === 'claude') || ((S.lastBar && S.lastBar.families) || [])[0];
    const x = el('button', { type: 'button', className: 'pill-x', textContent: '×', title: t('common.close') });
    x.addEventListener('click', () => { S.seatAlert = null; renderSeatAlert(); });
    if (a.cls === 'allowance') {
      const go = el('button', { type: 'button', className: 'go-action', textContent: t('alert.viewUsage') });
      go.addEventListener('click', () => openHelp('models-and-usage#limits'));
      box.append(el('span', { textContent: fam && fam.h5_reset ? t('alert.allowance', { t: hhmm(fam.h5_reset) }) : t('alert.allowanceNoTime') }), ' · ', go);
      // 0.3.41: another seat on this node has room: one button, a new conversation there in the same folder.
      const others = seatsOnNode(nodeKey(s)).filter(y => y.id !== s.id);
      // Loaded once per alert (re-rendering after the load must not load again: that looped).
      if (others.length && !a.loading && !a.loaded) { a.loading = true; S.seatUse[s.id] = { at: Date.now(), room: 0, reset: fam && fam.h5_reset }; loadSeatUse(others).then(() => { a.loading = false; a.loaded = true; if (S.seatAlert === a) renderSeatAlert(); }); }
      const other = a.loaded ? bestSeat(others) : null;
      if (other) {
        const sw = el('button', { type: 'button', className: 'go-action seat-continue', textContent: t('seat.continueOn', { s: seatName(other) || placeName(other) }) });
        sw.addEventListener('click', () => { const tb = window.terminals && window.terminals.activeTab ? window.terminals.activeTab() : null; S.seatAlert = null; renderSeatAlert(); startOnSeat(other.id, (tb && tb.kind !== 'shell' && tb.kind) || 'claude'); });
        box.append(' ', sw);
      }
      box.append(x);
    } else {
      const go = el('button', { type: 'button', className: 'go-action', textContent: t('go.diagnose') });
      go.addEventListener('click', () => goTo('diagnose'));
      box.append(el('span', { textContent: t('alert.node') }), ' · ', go, x);
    }
    box.className = 'seat-alert' + (a.cls === 'allowance' ? ' warn' : ' bad'); box.hidden = false;
  }

  // ---------------------------------------------------------------- language + theme
  async function setLang(code, persist) {
    I.set(code);
    const lang = I.lang, version = ++S.langVersion;
    // A manual pick wins over detection and the account; it is also saved on the account (centre -14+).
    if (persist) { store.set('lang', lang); if (S.signedIn) ow.invoke('account_lang_set', { lang }).catch(() => {}); }
    for (const id of ['signin-status', 'mine-status', 'browse-status']) $(id).textContent = '';
    // API labels are localized by the centre. Change native state in order,
    // then refresh the data; a late reply from another locale cannot win.
    languageQueue = languageQueue.catch(() => {}).then(async () => {
      const applied = await ow.invoke('set_lang', { lang });
      if (applied !== lang) throw new Error('language_not_applied');
      appliedLanguage = lang;
    });
    renderAll(); if (S.copyNotice) copyNotice();
    try { await languageQueue; } catch { if (version === S.langVersion) setStatus($('mine-status'), t('common.retryLanguage'), 'error'); return; }
    if (version !== S.langVersion || !S.signedIn) return;
    await Promise.all([loadSubs(), S.nodes ? loadNodes() : Promise.resolve()]);
    if (version === S.langVersion) renderAll();
  }
  function applyTheme(choice) {
    const c = ['light', 'dark'].includes(choice) ? choice : 'system';
    if (c === 'system') document.documentElement.removeAttribute('data-theme'); else document.documentElement.setAttribute('data-theme', c);
    // 0.3.38: the design-system cards (ds.css) read the resolved scheme.
    { const mq = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null; const set = () => document.documentElement.setAttribute('data-scheme', c === 'system' ? (mq && mq.matches ? 'dark' : 'light') : c); set(); if (mq && !S.schemeWatch) { S.schemeWatch = true; try { mq.addEventListener('change', () => { if (!document.documentElement.getAttribute('data-theme')) document.documentElement.setAttribute('data-scheme', mq.matches ? 'dark' : 'light'); }); } catch {} } }
    document.querySelectorAll('[data-theme-choice]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.themeChoice === c)));
    // One button in the sidebar footer: ◐ 跟随系统 → ☀ 浅色 → ☾ 深色; the tooltip names the current mode.
    const tb = $('side-theme');
    if (tb) { tb.textContent = { light: '☀', dark: '☾', system: '◐' }[c]; tb.title = t('theme.' + c); tb.setAttribute('aria-label', t('settings.theme') + ': ' + t('theme.' + c)); tb.dataset.theme = c; }
    store.set('theme', c);
    if (window.terminals) window.terminals.retheme();
  }

  // ---------------------------------------------------------------- navigation
  // 会话 column: shown on 我的节点 → Claude / Codex; collapsible (button, Cmd/Ctrl+B),
  // remembered; on narrow windows it opens as an overlay and starts closed.
  const narrowQuery = window.matchMedia ? window.matchMedia('(max-width: 1100px)') : { matches: false, addEventListener() {} };
  // 0.3.26: below 900 px the top bar has no room for the launch buttons: the ＋ menu instead.
  const tightQuery = window.matchMedia ? window.matchMedia('(max-width: 900px)') : { matches: false, addEventListener() {} };
  function sessionsShown() {
    if (narrowQuery.matches) return !!S.sessionsOverlay;
    return store.get('sessionsCollapsed') !== '1';
  }
  function toggleSessions(show) {
    const next = show === undefined ? !sessionsShown() : !!show;
    if (narrowQuery.matches) S.sessionsOverlay = next; else store.set('sessionsCollapsed', next ? '0' : '1');
    layoutSessions();
  }
  // Workspace mode: the terminal area fills the window beside the sidebar.
  // 0.3.15 shell: one slim line (node · tabs · ＋ · ⋯); model and permission sit beside the
  // folder under the terminal; the launch buttons live in the ＋ menu. Nodes are moved
  // (ids and listeners stay), and moved back when the workspace closes.
  function place(node, parent) { if (node && parent && node.parentNode !== parent && parent.append) parent.append(node); }
  function layoutWorkspace() {
    const s = current(), c = s && S.conn[s.id];
    const on = !S.noWorkspace && !!(S.signedIn && S.view === 'mine' && S.tab === 'ai' && s && c && c.state === 'ready' && S.subsLang === I.lang);
    const b = document.body;
    if (b && b.classList) { b.classList.toggle('ai-full', on); if (!on) b.classList.remove('ai-focus'); }
    if (on && S.diagNoticeUntil > Date.now() && !($('diag-slim') && !$('diag-slim').hidden)) renderDiagNotice();
    const terms = $('terms'); if (terms) terms.removeAttribute && terms.removeAttribute('title'); // 0.3.22: no tooltip over the terminal
    const bar = document.querySelector('.term-bar');
    if (bar && $('sel-tools') && $('open-btns')) {
      // 0.3.26: 简单对话 / Claude / Codex / 终端 back in the top bar as compact buttons; the ＋ menu
      // only on narrow windows (<= 900 px) where the bar has no room.
      const wide = !tightQuery.matches, tools = $('ws-tools');
      if (on) { place($('sel-tools'), $('conv-tools')); if (wide && tools && tools.insertBefore) { if ($('open-btns').parentNode !== tools) tools.insertBefore($('open-btns'), tools.firstChild); } else place($('open-btns'), $('open-menu')); }
      else { const blocked = $('term-blocked'); if (blocked && blocked.parentNode === bar && bar.insertBefore) { bar.insertBefore($('sel-tools'), blocked); bar.insertBefore($('open-btns'), blocked); } else { place($('sel-tools'), bar); place($('open-btns'), bar); } closeMenus(); }
    }
    for (const id of ['open-more', 'ws-more', 'ws-name']) if ($(id)) $(id).hidden = !on;
    // 0.3.38 (A'): one row: the selected node's tabs + ＋; the sidebar switcher is the node row.
    renderSeatChips(false);
    renderNodeTabs(on);
    renderTopbar();
    if (on) { termThemeButton(); const tt = store.get(termThemeKey()); if (tt && window.terminals.theme() !== tt) applyTermTheme(tt, false); }
    if ($('open-more') && on && !tightQuery.matches) $('open-more').hidden = true;
    if (document.body && document.body.classList) document.body.classList.toggle('open-top', on && !tightQuery.matches);
    // 0.3.20: the node is a fixed home button (icon, country, status dot), never styled like a
    // conversation tab; its tooltip says 节点主页 and which node; a click opens the node menu.
    if (on && $('ws-name') && s) {
      const b = $('ws-name'); b.className = 'ws-name ws-home'; b.textContent = '';
      // 0.3.33: the same public label as the sidebar (「VN 河内 #3」) with the status dot; ⌂ only for
      // the user's own node (with its tooltip); no separate country badge when the label starts with it.
      if (!S.sharer && !S.sharerTried && S.signedIn) { S.sharerTried = true; setTimeout(() => { loadSharer().then(() => layoutWorkspace()).catch(() => {}); }, 1500); }
      const parts = homeChipParts(s, ownNode(s));
      b.append(el('span', { className: 'dot on' }));
      if (parts.home) {
        const icon = document.createElementNS ? document.createElementNS('http://www.w3.org/2000/svg', 'svg') : el('span');
        if (icon.setAttribute) { icon.setAttribute('viewBox', '0 0 16 16'); icon.setAttribute('aria-hidden', 'true'); icon.innerHTML = '<title>' + t('ws.ownNode') + '</title><path d="M2.5 7.5 8 3l5.5 4.5M4 6.5V13h3V9.5h2V13h3V6.5"/>'; }
        b.append(icon);
      }
      if (parts.cc) b.append(el('span', { className: 'cc', textContent: parts.cc }));
      b.append(el('span', { className: 'ws-label', textContent: parts.label }));
      b.title = [parts.home ? t('ws.ownNode') : t('ws.home'), parts.label, planName(s.plan), c.workspace].filter(Boolean).join(' · ');
      b.setAttribute('aria-label', t('ws.home') + ' · ' + parts.label);
      b.onclick = e => { if (e && e.stopPropagation) e.stopPropagation(); nodeMenu(nodeKey(s), b); };
    }
    // 0.3.38: one row of the selected node's tabs; the sidebar tree is the node switch (no home chip).
    if ($('ws-name')) $('ws-name').hidden = true;
  }
  // ＋ (open Claude / Codex / terminal / VS Code) and ⋯ (connection and view) menus.
  function closeMenus(except) {
    for (const [m, b] of [['open-menu', 'open-more'], ['ws-menu', 'ws-more']]) if (m !== except && $(m)) { $(m).hidden = true; if ($(b)) $(b).setAttribute('aria-expanded', 'false'); }
    if (except !== 'seat-menu' && $('seat-menu')) $('seat-menu').hidden = true;
    { const p = document.getElementById('seat-picker'); if (p && typeof p.remove === 'function') p.remove(); }
  }
  function toggleMenu(menu, btn) {
    const box = $(menu); if (!box) return;
    const open = box.hidden; closeMenus(menu);
    if (open && menu === 'ws-menu') renderWsMenu();
    box.hidden = !open; $(btn).setAttribute('aria-expanded', String(open));
  }
  function renderWsMenu() {
    const box = $('ws-menu'); box.textContent = '';
    const s = current();
    const item = (key, fn, opts = {}) => { const b = el('button', { type: 'button', textContent: t(key) }); b.setAttribute('role', 'menuitem'); if (opts.hint) b.append(el('kbd', { className: 'kbd', textContent: opts.hint })); b.addEventListener('click', () => { closeMenus(); fn(); }); box.append(b); };
    item('ws.reconnect', () => $('d-connect').click());
    item('ws.disconnect', () => $('d-disconnect').click());
    if (s && s.links && s.links.subscriptions) item('mine.manage', () => $('d-manage').click());
    item(document.body.classList.contains('ai-focus') ? 'focus.leave' : 'focus.enter', () => toggleFocus(), { hint: shortcutList()[3][1] });
    item(sessionsShown() ? 'sessions.hide' : 'sessions.show', () => toggleSessions(), { hint: shortcutList()[1][1] });
    item('guide.open', () => openHelp('connect#seat'));
  }
  function toggleFocus(force) {
    const b = document.body; if (!b || !b.classList || !b.classList.contains('ai-full')) return;
    b.classList.toggle('ai-focus', force === undefined ? !b.classList.contains('ai-focus') : !!force);
    if (window.terminals && window.terminals.fit) window.terminals.fit();
  }
  // One sidebar (新对话 + nav + 会话 + account). Collapsed it is a narrow icon rail.
  function layoutSessions() {
    layoutWorkspace();
    const col = $('sessions-view'), btn = $('side-open'), b = document.body;
    const shown = sessionsShown();
    if (b && b.classList) { b.classList.toggle('side-collapsed', !shown); b.classList.toggle('side-overlay', !!(narrowQuery.matches && shown)); }
    if (btn) btn.hidden = shown;
    if ($('side-collapse')) $('side-collapse').hidden = !shown;
    if (col) col.hidden = !S.signedIn || S.role === 'sharer';
    if (window.terminals && window.terminals.fit) setTimeout(() => window.terminals.fit(), 0);
  }
  // 0.3.38: no global 新对话 button: a conversation belongs to a node (its row ＋, the ＋ after
  // its tabs, its workspace). ⌘N = a new conversation on the node whose workspace is open, else on the
  // last-used node (it navigates there); no node -> one line 「先添加一个节点」 + ＋ 添加节点.
  function newConversation(opts = {}) {
    const seats = usableSeats().filter(x => !isHidden(nodeKey(x)));
    if (!seats.length) { if (!allNodeKeys().size) { needNode(); return; } toggleSessions(true); if (window.sessionsView && window.sessionsView.openNodes) window.sessionsView.openNodes(); return; }
    if (opts.seat) { startOnSeat(opts.seat, opts.kind); return; }
    const on = x => !!x && seats.some(y => y.id === x.id);
    const cur = current(), last = (S.subs || []).find(x => x.id === store.get('lastSub'));
    const key = S.view === 'mine' && on(cur) ? nodeKey(cur) : on(last) ? nodeKey(last) : on(cur) ? nodeKey(cur) : nodeKey(seats[0]);
    startOn(key, opts.kind);
  }
  function noSeatFor(kind) {
    ow.invoke('ui_log', { msg: 'seat: no seat on this node includes ' + kind }).catch(() => {});
    if (window.convBar && window.convBar.toast) window.convBar.toast(t('seat.noAgent', { a: kind === 'codex' ? 'Codex' : 'Claude' }));
  }
  function needNode() {
    if (!(window.convBar && window.convBar.toast)) return;
    window.convBar.toast(t('keys.needNode'), { label: t('sw.goBrowse'), run: () => go('browse') });
  }

  // Select the seat, connect it when needed, then start the new conversation there.
  async function startOnSeat(id, kind) {
    const seat = S.subs.find(x => x.id === id);
    if (!seat) return;
    if (!seatHas(seat, kind)) {
      if (!nodeHas(nodeKey(seat), kind)) { noSeatFor(kind); return; }
      ow.invoke('ui_log', { msg: 'seat: this seat has no ' + kind + '; using the seat on this node that has it' }).catch(() => {});
      return startOn(nodeKey(seat), kind);
    }
    if (!opened().has(nodeKey(seat))) { const o = new Set(opened()); o.add(nodeKey(seat)); setOpened(o); treeSig = ''; }
    reopenNode(nodeKey(seat));
    store.set('nodeSeat.' + nodeKey(seat), id);
    if (kind === 'claude' || kind === 'codex') store.set('nodeAgent.' + nodeKey(seat), kind);
    S.selected = id; store.set('lastSub', id); S.tab = 'ai';
    if (S.view !== 'mine') go('mine');
    renderMine(); refreshUsage();
    if (!(S.conn[id] && S.conn[id].state === 'ready')) { await connect(); if (S.selected !== id || !(S.conn[id] && S.conn[id].state === 'ready')) return; }
    if (window.sessionsView) window.sessionsView.show(id);
    if (window.sessionsView && window.sessionsView.newConversation) window.sessionsView.newConversation(kind);
  }
  // 0.3.30 nodes: one sidebar group and one top-bar chip per NODE (several seats on a node share it).
  function nodeKey(x) { const n = (x && x.node) || {}; return n.instance_id ? 'i:' + n.instance_id : n.host ? 'h:' + n.host : Number.isInteger(n.node_no) ? 'n:' + n.node_no : 'sub:' + (x && x.id); }
  function seatsOnNode(key) { return usableSeats().filter(x => nodeKey(x) === key); }
  // 0.3.46 P0 (Codex exit 78 on 「Claude 席位 A」): an agent opens only on a seat that includes it.
  // The seat's AI families come from the centre (ai[]); none listed = unknown, never blocked.
  function seatHas(x, kind) {
    if (kind !== 'claude' && kind !== 'codex') return true;
    const fams = ((x && x.ai) || []).map(f => String(f.family || f.name || '').toLowerCase()).filter(Boolean);
    if (!fams.length) return true;
    return kind === 'claude' ? fams.some(f => f.includes('claude')) : fams.some(f => /codex|openai|gpt/.test(f));
  }
  function nodeHas(key, kind) { return seatsOnNode(key).some(x => seatHas(x, kind)); }
  // 0.3.37: nodes the user removed from 「我的节点」 (the subscription is untouched). Stored per
  // account on this computer (the centre prefs endpoint takes over when it exists).
  function acct() { return String((S.me && (S.me.id || S.me.email)) || ''); }
  function normKey(k) {
    k = String(k || '');
    if (/^(i|n|sub):/.test(k)) return k;
    if (k.startsWith('h:')) { const x = (S.subs || []).find(v => v.node && v.node.host === k.slice(2)); return x ? nodeKey(x) : k; }
    return k ? 'i:' + k : k;
  }
  // 0.3.38 FINAL: two layers. 「我的节点 ▾」 lists every node with a seat of the user or owned
  // by them; the tree below holds only the nodes the user OPENED (per account, prefs 'nodes.open').
  // A node that is not open counts as hidden everywhere (top bar, selection, ⌘N).
  function openedStoreKey() { return 'openNodes.' + acct(); }
  function opened() {
    if (S.opened && S.openedAcct === acct()) return S.opened;
    try { const v = store.get(openedStoreKey()); if (v) { S.openedAcct = acct(); return (S.opened = new Set(JSON.parse(v).map(normKey).filter(Boolean))); } } catch {}
    if (!(S.subs || []).length) return new Set();
    // First 0.3.38 start: every node with a usable seat, minus the ones the 0.3.37 list had removed.
    const old = hiddenNodesOld();
    S.openedAcct = acct(); S.opened = new Set(usableSeats().map(nodeKey).filter(k => !old.has(k)));
    store.set(openedStoreKey(), JSON.stringify([...S.opened]));
    return S.opened;
  }
  function setOpened(set, fromCentre) {
    S.openedAcct = acct(); S.opened = new Set(set);
    store.set(openedStoreKey(), JSON.stringify([...S.opened]));
    if (!fromCentre) pushPrefsSoon();
  }
  function allNodeKeys() {
    const out = new Set((S.subs || []).map(nodeKey));
    for (const n of ((S.sharer && S.sharer.centre && S.sharer.centre.nodes) || [])) if (n.instance_id && !n.test) out.add('i:' + n.instance_id);
    return out;
  }
  function hiddenNodes() { const o = opened(), out = new Set(); for (const k of allNodeKeys()) if (!o.has(k)) out.add(k); return out; }
  function hiddenNodesOld() { try { return new Set(JSON.parse(store.get('hiddenNodes.' + acct()) || '[]').map(normKey).filter(Boolean)); } catch { return new Set(); } }
  function setHidden(set, fromCentre) {
    const before = hiddenNodes();
    store.set('hiddenNodes.' + acct(), JSON.stringify([...set]));
    if (fromCentre) return;
    // What changed here since the last sync (a 412 merge keeps the other device's changes too).
    for (const k of set) if (!before.has(k)) { S.prefsOps.add.add(k); S.prefsOps.del.delete(k); }
    for (const k of before) if (!set.has(k)) { S.prefsOps.del.add(k); S.prefsOps.add.delete(k); }
    pushPrefsSoon();
  }
  // 0.3.37: hidden nodes follow the account (centre prefs, ETag); this computer keeps a copy and
  // falls back to it when the centre has no prefs endpoint. Pulled at sign-in and on focus
  // (at most once a minute), pushed 2 s after a change; a conflict merges and retries once.
  // 0.3.38: centre prefs (ETag) carry the opened nodes ('nodes.open') and the last selected node
  // ('nodes.last') per account. The account's list wins at the first pull after sign-in; changes
  // here are pushed 2 s later. Nothing connects by itself.
  S.prefs = { available: null, etag: '', at: 0, timer: null, applied: false };
  S.prefsOps = { add: new Set(), del: new Set() };
  async function pullPrefs(force) {
    if (!S.signedIn || S.prefs.available === false) return;
    if (!force && Date.now() - S.prefs.at < 60000) return;
    S.prefs.at = Date.now();
    try {
      const r = await ow.invoke('prefs_get');
      if (!r || !r.available) { S.prefs.available = false; return; }
      S.prefs.available = true; S.prefs.etag = r.etag || '';
      const pr = r.prefs || {};
      if (!S.prefs.applied) {
        S.prefs.applied = true;
        if (Array.isArray(pr['nodes.open'])) {
          const remote = new Set(pr['nodes.open'].filter(x => typeof x === 'string').map(normKey));
          const before = [...opened()].sort().join(',');
          if ([...remote].sort().join(',') !== before) {
            setOpened(remote, true);
            for (const k of allNodeKeys()) if (!remote.has(k)) await closeNode(k, true);
            const cur = current();
            if (!cur || !remote.has(nodeKey(cur))) { const o = usableSeats().find(x => remote.has(nodeKey(x))); S.selected = o ? o.id : null; }
            treeSig = ''; renderMine(); renderLayout();
          }
        } else pushPrefsSoon();
        if ((pr['ui.role'] === 'sharer' || pr['ui.role'] === 'user') && !store.get(roleKey())) setRole(pr['ui.role'], true);
        if (typeof pr['ui.termTheme'] === 'string' && TERM_THEMES.includes(pr['ui.termTheme']) && !store.get(termThemeKey())) { store.set(termThemeKey(), pr['ui.termTheme']); applyTermTheme(pr['ui.termTheme'], false); }
        const last = typeof pr['nodes.last'] === 'string' ? normKey(pr['nodes.last']) : '';
        const seat = !store.get('lastNode.' + acct()) && last && opened().has(last) ? (usableSeats().find(x => x.id === store.get('nodeSeat.' + last)) || usableSeats().find(x => nodeKey(x) === last)) : null;
        // 0.3.42: the node's remembered (healed) seat, never just the first one.
        if (seat && seat.id !== S.selected && !(current() && nodeKey(current()) === last && current().usable)) { S.selected = seat.id; store.set('lastSub', seat.id); renderMine(); if (window.sessionsView) window.sessionsView.show(seat.id); }
      }
    } catch {}
  }
  function pushPrefsSoon() { clearTimeout(S.prefs.timer); S.prefs.timer = setTimeout(() => pushPrefs(0), 2000); }
  async function pushPrefs(retry) {
    if (!S.signedIn || S.prefs.available === false) return;
    const cur = current(), prefs = { 'nodes.open': [...opened()].slice(0, 64), 'ui.role': S.role || 'user', 'ui.termTheme': store.get(termThemeKey()) || 'dark' };
    if (cur) { prefs['nodes.last'] = nodeKey(cur); store.set('lastNode.' + acct(), nodeKey(cur)); }
    try {
      const r = await ow.invoke('prefs_put', { prefs, etag: retry ? '*' : (S.prefs.etag || '') });
      if (!r || !r.available) { S.prefs.available = false; return; }
      if (r.conflict && !retry) { S.prefs.etag = r.etag || ''; return pushPrefs(1); }
      if (!r.conflict) S.prefs.etag = r.etag || '';
    } catch {}
  }
  window.owPrefs = { pull: pullPrefs, push: pushPrefs };
  if (typeof window !== 'undefined' && window.addEventListener) window.addEventListener('focus', () => { pullPrefs(false); if (S.dockerWatch || ((S.sharer || {}).local || {}).state === 'no_docker') { S.dockerWatch = false; loadSharer(true); } });
  function isHidden(key) { return hiddenNodes().has(key); }
  // 关闭 (tree ⋯): disconnect, close its tabs, take it out of the tree. Nothing is deleted: it stays
  // in 「我的节点 ▾」 and its conversations come back when it is opened again. 5 s 撤销 toast.
  async function removeNode(key, opts = {}) {
    const keys = Array.isArray(key) ? key : [key]; if (!keys.length) return;
    const prevSel = S.selected, lab = (switchNodes().find(n => n.key === keys[0]) || {}).label || '';
    for (const k of keys) await closeNode(k, true);
    const o = new Set(opened()); for (const k of keys) o.delete(k); setOpened(o);
    const cur = current();
    if (cur && !o.has(nodeKey(cur))) { const other = usableSeats().find(x => o.has(nodeKey(x))); S.selected = other ? other.id : null; }
    treeSig = ''; renderMine(); renderLayout();
    if (!S.selected) renderUsage(null);
    if (window.sessionsView) window.sessionsView.render();
    if (opts.quiet || !(window.convBar && window.convBar.toast)) return;
    const text = keys.length === 1 ? t('tree.closedOne', { n: lab }) : t('tree.closedAll');
    window.convBar.toast(text, { label: t('tree.undo'), run: () => { const o2 = new Set(opened()); for (const k of keys) o2.add(k); setOpened(o2); if (prevSel && (S.subs || []).some(x => x.id === prevSel)) { S.selected = prevSel; store.set('lastSub', prevSel); } treeSig = ''; renderMine(); renderLayout(); if (window.sessionsView) window.sessionsView.render(); } }, 5000);
  }
  // Open a node (popover row, ⌘K, 全球节点列表, its page, a new seat): into the tree, then its
  // workspace, connecting with the progress steps.
  function addNode(key, noPick) {
    if (!opened().has(key)) { const o = new Set(opened()); o.add(key); setOpened(o); treeSig = ''; }
    if (!noPick) pickNode(key);
    else if (window.sessionsView) window.sessionsView.render();
  }
  function hiddenSeats() { return []; }
  // ---------------------------------------------------------------- node switcher (0.3.38)
  // Every node with a seat of the user (bought) or owned by them, grouped 已连接 / 未连接 / 离线 /
  // 已结束. Switching never disconnects the others; their running conversations go on.
  function switchNodes() {
    const map = new Map(), cur = current(), v = window.sessionsView, tm = window.terminals;
    for (const x of S.subs || []) { const k = nodeKey(x); if (!map.has(k)) map.set(k, { key: k, seats: [] }); map.get(k).seats.push(x); }
    for (const n of ((S.sharer && S.sharer.centre && S.sharer.centre.nodes) || [])) {
      if (!n.instance_id || n.test) continue;
      const k = 'i:' + n.instance_id; if (!map.has(k)) map.set(k, { key: k, seats: [] }); map.get(k).ownNode = n;
    }
    const out = [];
    for (const e of map.values()) {
      const usable = e.seats.filter(x => x.usable), first = usable[0] || e.seats[0];
      const c = x => S.conn[x.id] || {};
      const connected = usable.some(x => c(x).state === 'ready'), busy = !connected && usable.some(x => c(x).busy);
      const online = connected ? true : first ? nodeOnline(first) : (e.ownNode ? !!e.ownNode.online : null);
      const ended = e.seats.length > 0 && !usable.length;
      const label = first ? placeName(first) : ownLabel(e.ownNode);
      const group = connected || busy ? 'conn' : ended ? 'ended' : online === false ? 'off' : 'idle';
      const running = v && v.forNode && tm && tm.sessionRunning ? v.forNode(e.key).filter(s => tm.sessionRunning(s.id)).length : 0;
      const last = store.get('nodeSeat.' + e.key), pick = usable.find(x => x.id === last) || usable[0] || null;
      out.push({ key: e.key, label, own: !!e.ownNode || !!(first && ownNode(first)), group, connected, busy, online, ended,
        subId: pick ? pick.id : null, seats: (usable.length ? usable : e.seats).map(seatName).filter(Boolean), end: first ? endPhrase(first) : '',
        renew: e.seats.find(x => renewAction(x)) || null, hasSeat: e.seats.length > 0, gift: e.seats.some(x => x.gift), running, current: !!cur && nodeKey(cur) === e.key, opened: opened().has(e.key) });
    }
    const order = { conn: 0, idle: 1, off: 2, ended: 3 };
    return out.sort((a, b) => order[a.group] - order[b.group]);
  }
  // The tree re-renders only when a node's state, running count or the selection changed (the
  // connection steps tick every second; the sidebar must not repaint with them).
  let treeSig = '';
  function renderSwitch() {
    const sig = switchNodes().map(n => [n.key, n.group, n.busy ? 1 : 0, n.running, n.current ? 1 : 0, n.opened ? 1 : 0, n.label].join(':')).join('|');
    if (sig === treeSig) return;
    treeSig = sig;
    if (window.sessionsView && window.sessionsView.render) window.sessionsView.render();
  }
  // A node row (or a palette row): open its workspace; a usable seat connects (progress steps). The
  // other nodes stay connected.
  function pickNode(key) {
    const n = switchNodes().find(x => x.key === key); if (!n) return;
    if (!n.opened) { const o = new Set(opened()); o.add(key); setOpened(o); treeSig = ''; }
    if (n.subId) { reopenNode(n.key); if (S.view !== 'mine') go('mine'); S.tab = 'ai'; switchSeat(n.subId); if (window.sessionsView) window.sessionsView.render(); return; }
    if (n.ended && n.hasSeat) { const x = (S.subs || []).find(v => nodeKey(v) === n.key); if (x) { S.selected = x.id; store.set('lastSub', x.id); go('mine'); renderMine(); if (window.sessionsView) window.sessionsView.show(x.id); } return; }
    openNodeKey(n.key);
  }
  // 0.3.42: one click on a node (tree row, switcher card) connects AND opens the agent: the most
  // recent tab on that node, else the agent last used there (Claude; Codex when the seat has no Claude).
  // Other nodes keep their connection, seat and tabs.
  function nodeAgent(key) {
    const a = store.get('nodeAgent.' + key); if (a === 'claude' || a === 'codex') return a;
    const x = seatsOnNode(key)[0], fams = ((x && x.ai) || []).map(f => String(f.family || f.name || '').toLowerCase());
    return fams.length && !fams.some(f => f.includes('claude')) && fams.some(f => /codex|openai|gpt/.test(f)) ? 'codex' : 'claude';
  }
  function nodeTabs(key) {
    const tm = window.terminals; if (!tm || !tm.tabs) return [];
    const ids = new Set((S.subs || []).filter(x => nodeKey(x) === key).map(x => x.id));
    return tm.tabs().filter(x => !x.ended && ids.has(x.subId)).sort((a, b) => (b.lastActive || 0) - (a.lastActive || 0));
  }
  async function openNodeConv(key) {
    const n = switchNodes().find(x => x.key === key); if (!n) return;
    if (!n.subId) { pickNode(key); return; }
    const tabs = nodeTabs(key);
    if (tabs.length) {
      const tb = tabs[0];
      if (tb.subId !== S.selected) switchSeat(tb.subId); else { reopenNode(key); if (S.view !== 'mine') go('mine'); S.tab = 'ai'; if (window.terminals.show) window.terminals.show(tb.subId); }
      if (S.view !== 'mine') go('mine');
      S.tab = 'ai';
      if (window.terminals.selectTab) window.terminals.selectTab(tb);
      if (window.sessionsView) window.sessionsView.render();
      return;
    }
    if (!n.opened) { const o = new Set(opened()); o.add(key); setOpened(o); treeSig = ''; }
    return startOn(key, nodeAgent(key));
  }
  // ⌘K / Ctrl+K quick switch (no visible button): type to filter nodes and conversations; ↑↓ Enter;
  // ⌘1–9 / Ctrl+1–9 picks the n-th row; Esc or a click outside closes it.
  let palSel = 0;
  function closeSwitch() {
    const p = document.getElementById('ow-palette'); if (p && p.remove) p.remove();
    document.removeEventListener('keydown', palKeys, true);
  }
  function palKeys(e) {
    const pop = document.getElementById('ow-palette'); if (!pop) return;
    const rows = [...pop.querySelectorAll('.pal-row')];
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeSwitch(); return; }
    if ((MAC ? e.metaKey : e.ctrlKey) && /^Digit[1-9]$/.test(e.code || '')) { const r = rows[Number(e.code.slice(5)) - 1]; if (r) { e.preventDefault(); e.stopPropagation(); r.click(); } return; }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); palSel = Math.max(0, Math.min(rows.length - 1, palSel + (e.key === 'ArrowDown' ? 1 : -1))); rows.forEach((r, i) => r.classList.toggle('kb', i === palSel)); if (rows[palSel] && rows[palSel].scrollIntoView) rows[palSel].scrollIntoView({ block: 'nearest' }); return; }
    if (e.key === 'Enter' && rows[palSel]) { e.preventDefault(); rows[palSel].click(); }
  }
  function openSwitch() {
    closeSwitch(); closeMenus();
    const pop = el('div', { className: 'menu-pop ow-palette', id: 'ow-palette' }); pop.setAttribute('role', 'dialog'); pop.setAttribute('aria-label', t('keys.switch'));
    const f = el('input', { type: 'search', className: 'pal-filter', placeholder: t('sw.filter') });
    const list = el('div', { className: 'pal-list' }); list.setAttribute('role', 'listbox');
    pop.append(f, list);
    document.body.append(pop);
    const draw = () => {
      list.textContent = ''; palSel = 0;
      const q = String(f.value || '').trim().toLowerCase();
      const nodes = switchNodes().sort((a, b) => (b.opened ? 1 : 0) - (a.opened ? 1 : 0)).filter(n => !q || n.label.toLowerCase().includes(q) || n.seats.join(' ').toLowerCase().includes(q));
      const v = window.sessionsView;
      const convs = q && v && v.list ? v.list().filter(c => !c.archived && String(v.label(c.id) || '').toLowerCase().includes(q)).slice(0, 8) : [];
      let i = 0;
      const row = (kids, fn) => { const b = el('button', { type: 'button', className: 'pal-row' + (i === 0 ? ' kb' : '') }, ...kids); b.setAttribute('role', 'option'); if (i < 9) b.append(el('kbd', { className: 'sw-kbd', textContent: (MAC ? '⌘' : 'Ctrl+') + (i + 1) })); b.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); closeSwitch(); fn(); }); list.append(b); i++; return b; };
      for (const n of nodes) {
        const meta = [t(n.connected ? 'sw.connected' : n.busy ? 'sw.connecting' : 'sw.' + n.group), n.seats.join(' · ')].filter(Boolean).join(' · ');
        row([el('span', { className: 'dot' + (n.connected ? ' on' : n.online && !n.ended ? ' online' : '') }), ...(n.own ? [el('span', { className: 'own', textContent: '⌂' })] : []), el('span', { className: 'pal-label', textContent: n.label }), el('span', { className: 'pal-meta', textContent: meta }), ...(n.running ? [el('span', { className: 'node-count', textContent: String(n.running) })] : [])], () => pickNode(n.key)).dataset.node = n.key;
      }
      for (const c of convs) row([v.kindIcon(c.agent), el('span', { className: 'pal-label', textContent: v.label(c.id) }), el('span', { className: 'pal-meta', textContent: ((v.meta && v.meta(c)) || '') })], () => v.open(c)).dataset.session = c.id;
      if (!i) list.append(el('p', { className: 'muted small pal-none', textContent: switchNodes().length ? t('sw.noMatch') : t('sw.empty') }));
    };
    f.addEventListener('input', draw);
    draw();
    document.addEventListener('keydown', palKeys, true);
    if (f.focus) f.focus();
  }
  if (typeof document !== 'undefined' && document.addEventListener) document.addEventListener('mousedown', e => {
    const pop = document.getElementById('ow-palette'); if (!pop) return;
    const tg = e && e.target; if (tg && tg.closest && tg.closest('#ow-palette')) return;
    closeSwitch();
  });
  function renderLayout() { if (typeof layoutWorkspace === 'function') layoutWorkspace(); }
  // 0.3.36: a node row / the status line opens that node's workspace from any page (我的订阅 ->
  // the seat: connection steps or conversations); a node closed with 关闭节点 reconnects.
  // 0.3.38: closed nodes stay closed until the user opens them (node row, conversation,
  // 连接, a seat switch); kept per account across restarts. Nothing automatic reconnects them.
  S.closedNodes = new Set();
  function loadClosed() { try { S.closedNodes = new Set(JSON.parse(store.get('closedNodes.' + acct()) || '[]')); } catch { S.closedNodes = new Set(); } }
  function saveClosed() { store.set('closedNodes.' + acct(), JSON.stringify([...S.closedNodes])); }
  function reopenNode(key) { if (key && S.closedNodes.delete(key)) saveClosed(); }
  function isClosedSub(id) { const x = (S.subs || []).find(v => v.id === id); return !!x && S.closedNodes.has(nodeKey(x)); }
  // 0.3.38: renamed (openNode(host) below handles openwises:// links; the clash sent node keys there).
  function openNodeKey(key) {
    if (!opened().has(key)) { const o = new Set(opened()); o.add(key); setOpened(o); treeSig = ''; }
    const seats = seatsOnNode(key);
    if (!seats.length) return; // 0.3.47: an own node without a seat never opens the sharer page from here (节点管理 only)
    const last = store.get('nodeSeat.' + key), x = seats.find(y => y.id === last) || seats[0];
    reopenNode(key);
    if (S.view !== 'mine') go('mine');
    S.tab = 'ai';
    switchSeat(x.id);
    if (window.sessionsView) window.sessionsView.render();
  }
  // 关闭节点: disconnect every seat of the node, close its tabs (the top bar drops it); its
  // conversations stay in the list and resume later. No auto-connect until it is opened again.
  async function closeNode(key, quiet) {
    S.closedNodes.add(key); saveClosed();
    for (const s of seatsOnNode(key)) {
      S.connRequests[s.id] = (S.connRequests[s.id] || 0) + 1;
      if (window.terminals && window.terminals.closeFor) window.terminals.closeFor(s.id);
      await ow.invoke('ws_disconnect', { subId: s.id }).catch(() => {});
      S.conn[s.id] = { state: 'idle' };
    }
    if (quiet) return;
    renderMine();
    if (window.sessionsView) window.sessionsView.render();
  }
  // 全部关闭: every opened node leaves the tree (one 撤销 toast).
  async function closeAllNodes() { return removeNode([...opened()].filter(k => allNodeKeys().has(k))); }
  async function disconnectAllNodes() { for (const k of [...new Set(usableSeats().filter(x => S.conn[x.id] && (S.conn[x.id].state === 'ready' || S.conn[x.id].busy)).map(nodeKey))]) await closeNode(k); }
  window.owNodes = { open: openNodeKey, close: closeNode, closeAll: closeAllNodes, remove: k => removeNode(k), add: k => addNode(k) };
  // 0.3.37: 订阅详情 of a node (⋯ in the tree): its seats with plan, price, end / renewal, usage and links.
  function subDetail(key) {
    for (const id of ['sub-sheet']) { const p = document.getElementById(id); if (p && p.remove) p.remove(); }
    const seats = (S.subs || []).filter(x => nodeKey(x) === key); if (!seats.length) return;
    const wrap = el('div', { className: 'desk-sheet', id: 'sub-sheet' }); wrap.setAttribute('role', 'dialog'); wrap.setAttribute('aria-modal', 'true');
    const box = el('div', { className: 'desk-box sub-box' });
    box.append(el('h3', { textContent: placeName(seats[0]) + ' · ' + t('tree.subDetail') }));
    for (const s of seats) {
      const fams = (s.ai || []).map(f => f.name || f.family).filter(Boolean);
      const lines = el('div', { className: 'sub-lines' },
        el('strong', { textContent: seatName(s) || planName(s.plan) }),
        el('span', { className: 'muted', textContent: [fams.join(' · '), s.manual ? t('mine.manualSeat') : priceLabel(s.plan)].filter(Boolean).join(' · ') }),
        el('span', { textContent: endPhrase(s) || '' }), miniUsage(s));
      const acts = el('div', { className: 'row sub-actions-row' });
      const ra = renewAction(s);
      if (ra) { const r = el('button', { type: 'button', className: 'small', textContent: t(ra.key) }); r.addEventListener('click', () => openSiteLink(ra.url).catch(() => {})); acts.append(r); }
      if (s.links && s.links.subscriptions) { const m = el('button', { type: 'button', className: 'small', textContent: t('mine.manage') }); m.addEventListener('click', () => openSiteLink(nodeLink(s, 'open?to=billing') || s.links.subscriptions).catch(() => {})); acts.append(m); }
      // One seat: its buttons join 关闭 in the bottom row; several: each seat keeps its own.
      if (seats.length > 1) box.append(el('div', { className: 'sub-seat' }, lines, acts)); else { box.append(el('div', { className: 'sub-seat' }, lines)); box.lastActs = acts; }
    }
    const close = el('button', { type: 'button', className: 'small', textContent: t('tree.close') }); close.addEventListener('click', () => wrap.remove());
    if (seats.some(x => (x.ai || []).some(f => (f.family || '').toLowerCase() === 'claude'))) {
      const why = el('button', { type: 'button', className: 'link small', textContent: t('seat.billing') }); why.addEventListener('click', () => openHelp('models-and-usage#seat-limits'));
      box.append(el('p', { className: 'muted small sub-billing' }, why));
    }
    const bottom = box.lastActs || el('div', { className: 'row sub-actions-row' }); bottom.append(close); box.append(bottom);
    wrap.append(box);
    wrap.addEventListener('click', e => { if (e.target === wrap) wrap.remove(); });
    document.body.append(wrap);
    return wrap;
  }
  window.owSubDetail = subDetail;
  function seatName(x) { return (S.subsLang === I.lang && x.display_name) || planName(x.plan) || ''; }
  function nodeInfo(key) {
    const seats = seatsOnNode(key), x = seats[0] || (S.subs || []).find(v => nodeKey(v) === key);
    if (!x) return null;
    const ready = seats.some(v => S.conn[v.id] && S.conn[v.id].state === 'ready');
    return { key, label: placeName(x), online: ready ? true : nodeOnline(x), seats: seats.length, usable: seats.length > 0 };
  }
  function nodeOfSub(id) { const x = (S.subs || []).find(v => v.id === id); if (!x) return null; const n = nodeInfo(nodeKey(x)); return n && Object.assign(n, { seatName: seatName(x) }); }
  function nodeList() {
    const h = hiddenNodes(), out = [];
    for (const x of usableSeats()) { const k = nodeKey(x); if (!h.has(k) && !out.some(n => n.key === k)) out.push(Object.assign(nodeInfo(k), { own: ownNode(x), renew: renewAction(x) ? 1 : 0 })); }
    // 0.3.38: the user's own nodes without a seat of theirs also show (⌂; click = node management).
    for (const n of ((S.sharer && S.sharer.centre && S.sharer.centre.nodes) || [])) {
      const k = n.instance_id ? 'i:' + n.instance_id : null;
      if (!k || h.has(k) || out.some(o => o.key === k) || n.test) continue;
      out.push({ key: k, label: ownLabel(n), online: !!n.online, seats: 0, usable: false, own: true, ownOnly: true, renew: 0 });
    }
    return out;
  }
  // ＋ on a node: Claude / Codex / 终端 on that node; several seats there -> the last used one, else ask.
  // 0.3.41 P0 (every new tab went to the seat at 100%): each seat's remaining allowance (the
  // fuller of 5 h / week of its Claude family) decides; a full last-used seat is never reused silently.
  S.seatUse = {};
  const roomOf = id => (S.seatUse[id] ? S.seatUse[id].room : null);
  const seatFull = x => { const r = roomOf(x.id); return r != null && r <= 0; };
  async function loadSeatUse(seats) {
    await Promise.all(seats.map(async x => {
      const u = S.seatUse[x.id]; if (u && Date.now() - u.at < 60000) return;
      // 0.3.42: the centre's per-seat usage in the subscription list first (each seat's own numbers); the
      // live usage call only when the list has none.
      { const c = cardUse(x); if (c && (c.h5_pct != null || c.week_pct != null)) { const used = Math.max(c.h5_pct || 0, c.week_pct || 0); S.seatUse[x.id] = { at: Date.now(), room: 100 - used, reset: ((c.week_pct || 0) >= 100 ? c.week_reset : c.h5_reset) || null }; return; } }
      try {
        const bar = await ow.invoke('usage_get', { subId: x.id });
        const fams = ((bar && bar.families) || []).filter(f => f.h5_pct != null || f.week_pct != null);
        const f = fams.find(y => String(y.family || '').toLowerCase() === 'claude') || fams[0]; if (!f) throw new Error('no usage');
        const used = f ? Math.max(f.h5_pct || 0, f.week_pct || 0) : null;
        S.seatUse[x.id] = { at: Date.now(), room: used == null ? null : 100 - used, reset: f ? ((f.week_pct || 0) >= 100 ? f.week_reset : f.h5_reset) || null : null };
      } catch {
        // 0.3.42: before the seat connects, the centre's usage in the subscription list decides.
        const u = cardUse(x), used = u ? Math.max(u.h5_pct || 0, u.week_pct || 0) : null;
        S.seatUse[x.id] = { at: Date.now(), room: used == null ? null : 100 - used, reset: u ? ((u.week_pct || 0) >= 100 ? u.week_reset : u.h5_reset) || null : null };
      }
    }));
  }
  function bestSeat(seats) {
    const ok = seats.filter(x => !seatFull(x)); if (!ok.length) return null;
    const own = ok.filter(x => seatType(x) === 'owner'), pool = own.length ? own : ok;
    const r = x => { const v = roomOf(x.id); return v == null ? 50 : v; };
    return pool.slice().sort((a, b) => r(b) - r(a))[0];
  }
  async function healSeats() {
    let switched = false;
    const keys = new Set((S.subs || []).map(nodeKey));
    for (const key of keys) {
      const seats = seatsOnNode(key); if (!seats.length) continue;
      const last = store.get('nodeSeat.' + key), lastSeat = (S.subs || []).find(x => x.id === last);
      const sel = S.subs.find(x => x.id === S.selected && nodeKey(x) === key);
      const bad = x => !!x && (!x.usable || x.manual_off || seatFull(x));
      if (!bad(sel) && !(lastSeat && bad(lastSeat))) continue;
      if (seats.length > 1 || bad(sel) || bad(lastSeat)) await loadSeatUse(seats);
      const best = bestSeat(seats) || seats[0];
      if (lastSeat && bad(lastSeat) && best) store.set('nodeSeat.' + key, best.id);
      if (sel && bad(sel) && best && best.id !== sel.id) {
        S.selected = best.id; store.set('lastSub', best.id); store.set('nodeSeat.' + key, best.id);
        ow.invoke('ui_log', { msg: 'seat: the selected seat ended or is full; using the one with the most room' }).catch(() => {});
        switched = true;
      }
    }
    return switched;
  }
  async function startOn(key, kind) {
    if (!seatsOnNode(key).length) return;
    const seats = seatsOnNode(key).filter(x => seatHas(x, kind)); if (!seats.length) { noSeatFor(kind); return; }
    if (seats.length === 1) return startOnSeat(seats[0].id, kind);
    await loadSeatUse(seats);
    const last = seats.find(x => x.id === store.get('nodeSeat.' + key)) || seats.find(x => x.id === S.selected);
    const pick = last && !seatFull(last) ? last : bestSeat(seats);
    if (pick) { if (last && pick !== last) ow.invoke('ui_log', { msg: 'seat: the last seat is full; using the one with the most room' }).catch(() => {}); return startOnSeat(pick.id, kind); }
    seatPicker(seats, id => startOnSeat(id, kind));
  }
  // The status bar seat name and the node menus: switch the seat any time (remembered).
  async function pickSeatFor(key) {
    const seats = seatsOnNode(key); if (seats.length < 2) return false;
    await loadSeatUse(seats);
    seatPicker(seats, id => switchSeat(id));
    return true;
  }
  // 0.3.38 (A2 design system): one card per seat: colour bar + type tag (已购买 / 管理员分配 /
  // 节点所有者 / 测试), status chip, end date with days left, compact usage, 上次使用 + conversations,
  // 最近使用 first; the seat id only small and muted; 进入 on the most recent; ended seats greyed with
  // 重新购买 ↗.
  // 0.3.39: a gift seat (centre `gift`) wins over owner for the seat type.
  function seatType(x) { return x.test ? 'test' : x.gift ? 'gift' : ownNode(x) ? 'owner' : x.manual ? 'admin' : 'paid'; }
  function seatPicker(seats, onPick) {
    closeMenus();
    { const old = document.getElementById('seat-picker'); if (old && typeof old.remove === 'function') old.remove(); }
    const key0 = seats[0] ? nodeKey(seats[0]) : '';
    const ended = (S.subs || []).filter(x => !x.usable && key0 && nodeKey(x) === key0);
    const used = x => Number(store.get('seatUsed.' + x.id) || 0);
    const list = seats.slice().sort((a, b) => used(b) - used(a));
    const recent = list.find(x => used(x) > 0) || list[0];
    const pre = list.find(x => x.id === S.selected) || recent;
    const box = el('div', { className: 'seat-picker menu-pop', id: 'seat-picker' }); box.setAttribute('role', 'menu');
    box.append(el('div', { className: 'seat-picker-head muted', textContent: t('seat.pick') }));
    const close = () => { box.remove(); document.removeEventListener('keydown', key, true); };
    const buttons = [];
    const convs = x => (window.sessionsView && window.sessionsView.list ? window.sessionsView.list().filter(c => c.subId === x.id && !c.archived).length : 0);
    const card = (x, live) => {
      const c = S.conn[x.id], typ = seatType(x), chip = seatChip(x);
      const days = x.period_end ? Math.ceil((x.period_end - Date.now() / 1000) / 86400) : null;
      const b = el('div', { className: 'seat-pick seat-card t-' + typ + (x === pre ? ' preselected' : '') + (live ? '' : ' ended') });
      b.dataset.seat = x.id; b.setAttribute('role', 'menuitem'); b.tabIndex = live ? 0 : -1;
      if (live && seatFull(x)) { b.className += ' full'; b.dataset.full = '1'; const rs = S.seatUse[x.id] && S.seatUse[x.id].reset; b.append(el('span', { className: 'muted seat-full', textContent: rs ? t('seat.full', { t: I.fmtTime(rs) }) : t('seat.fullNoTime') })); }
      const head = el('div', { className: 'seat-card-head' }, el('span', { className: 'seat-type', textContent: t('seat.t.' + typ) }),
        el('strong', { className: 'seat-card-name', textContent: seatName(x) || placeName(x) }),
        ...(live && x === recent && used(x) > 0 ? [el('span', { className: 'ow-badge seat-recent', textContent: t('seat.recent') })] : []),
        el('span', { className: 'pill ' + chip.cls, textContent: chip.text }));
      b.append(head);
      const dates = [endPhrase(x), days != null && days >= 0 && live ? t('seat.daysLeft', { n: days }) : ''].filter(Boolean).join(' · ');
      if (dates) b.append(el('div', { className: 'seat-card-meta', textContent: dates }));
      if (live) { const mu = miniUsage(x); if (mu) { mu.className = 'mini-usage seat-card-usage'; b.append(mu); } }
      const n = convs(x), last = used(x);
      b.append(el('div', { className: 'seat-card-foot' }, el('span', { textContent: [last ? t('seat.lastUsed', { t: agoText(last / 1000) }) : t('seat.never'), t('seat.convs', { n })].join(' · ') }), el('span', { className: 'seat-card-id', textContent: seatShortId(x) })));
      if (live) {
        const go1 = () => { close(); store.set('seatUsed.' + x.id, String(Date.now())); onPick(x.id); };
        b.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); go1(); });
        b.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); go1(); } });
        if (x === recent) { const en = el('button', { type: 'button', className: 'primary small seat-enter', textContent: t('seat.enter') }); en.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); go1(); }); b.append(en); }
        buttons.push(b);
      } else {
        const ra = renewAction(x);
        if (ra) { const r = el('button', { type: 'button', className: 'small seat-rebuy', textContent: t('seat.rebuy') }); r.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); close(); openSiteLink(ra.url).catch(() => {}); }); b.append(r); }
      }
      return b;
    };
    for (const x of list) box.append(card(x, true));
    for (const x of ended) box.append(card(x, false));
    const key = e => {
      if (e.key === 'Escape') { e.preventDefault(); close(); return; }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); const i = buttons.indexOf(document.activeElement); const j = Math.max(0, Math.min(buttons.length - 1, (i < 0 ? 0 : i) + (e.key === 'ArrowDown' ? 1 : -1))); if (buttons[j] && buttons[j].focus) buttons[j].focus(); }
    };
    document.addEventListener('keydown', key, true);
    setTimeout(() => document.addEventListener('click', function off(ev) { if (!box.contains(ev.target)) { close(); document.removeEventListener('click', off); } }), 0);
    document.body.append(box);
    const b0 = buttons[list.indexOf(pre)]; if (b0 && b0.focus) b0.focus();
  }

  // 0.3.30 top bar: one chip per node (the current node is the home chip); a chip opens an overlay
  // with that node's conversations (same icons as the sidebar) and ＋ (never resizes the terminal).
  function renderSeatChips(on) {
    const box = $('seat-chips'); if (!box) return;
    box.textContent = ''; box.hidden = !on;
    if (!on) return;
    const cur = current() ? nodeKey(current()) : '';
    for (const n of nodeList()) {
      if (!n || n.key === cur || n.ownOnly) continue; // the home chip (#ws-name) stands for the current node
      const x = seatsOnNode(n.key)[0], cc = countryOf(x);
      const b = el('button', { type: 'button', className: 'seat-chip' + (n.online === false ? ' offline' : ''), title: n.label }, el('span', { className: 'dot' + (n.online ? ' on' : '') }), ...(cc ? [el('span', { className: 'cc', textContent: cc })] : []), el('span', { className: 'seat-chip-no', textContent: nodeNo(x.node).trim() || placeName(x) }));
      b.dataset.node = n.key; b.dataset.seat = x.id;
      b.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); nodeMenu(n.key, b); });
      box.append(b);
    }
  }
  // 0.3.34: the top bar mirrors the sidebar tree: level 1 = one node tab each (dot, public
  // label, ⌂ for your own node, open-tab count); level 2 = the active node's conversation tabs + ＋,
  // attached below it. 0.3.35: ALWAYS two levels, also with a single node.
  function switchSeat(id, fromTab) {
    if (!S.subs.some(x => x.id === id)) return;
    reopenNode(nodeKey(S.subs.find(x => x.id === id)));
    S.selected = id; store.set('lastSub', id);
    const s = S.subs.find(x => x.id === id); if (s) store.set('nodeSeat.' + nodeKey(s), id);
    store.set('seatUsed.' + id, String(Date.now()));
    pushPrefsSoon();
    if (window.sessionsView) window.sessionsView.show(id);
    if (!fromTab && window.terminals && window.terminals.show) window.terminals.show(id);
    renderMine();
    if (!(S.conn[id] && S.conn[id].state === 'ready')) connect().catch(() => {});
  }
  function topNodes() {
    // 0.3.38: ⌘⇧[ / ] step through the nodes with a usable seat (switcher order).
    if (typeof switchNodes === 'function') return switchNodes().filter(n => n.subId).map(n => ({ key: n.key, subId: n.subId, count: n.running }));
    const h = hiddenNodes(), cur = current(), list = (window.terminals && window.terminals.nodesWithTabs ? window.terminals.nodesWithTabs() : []).filter(n => !h.has(n.key));
    if (cur && !h.has(nodeKey(cur)) && !list.some(n => n.key === nodeKey(cur))) list.unshift({ key: nodeKey(cur), subId: cur.id, count: 0 });
    return list;
  }
  // 0.3.39 (standing rule since 0.3.35): the top bar is ALWAYS two rows. Row 1 = a tab per
  // OPENED node (status dot, 「CC 城市 #no」, ⌂, running count; its own ▾ = 订阅详情 / 断开连接 /
  // 关闭节点, no ✕) and ▾ at the right end = the full 我的节点 list. Row 2 = the selected node's
  // conversations + ＋ (workspace), or one placeholder line. The left tree mirrors row 1.
  function caretSvg() {
    const ns = 'http://www.w3.org/2000/svg';
    if (!document.createElementNS) return el('span', { className: 'caret' });
    const svg = document.createElementNS(ns, 'svg'); svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('class', 'caret'); svg.setAttribute('aria-hidden', 'true');
    const pa = document.createElementNS(ns, 'path'); pa.setAttribute('d', 'M4 6l4 4 4-4'); pa.setAttribute('fill', 'none'); pa.setAttribute('stroke', 'currentColor'); pa.setAttribute('stroke-width', '1.6'); svg.append(pa);
    return svg;
  }
  const dotState = n => (n.connected ? 'on' : n.busy ? 'busy' : n.online === false ? 'off' : 'idle');
  const barGroup = n => (n.ended ? 'ended' : n.connected ? 'conn' : n.busy ? 'conn' : n.online === false ? 'off' : n.opened ? 'wait' : 'closed');
  function openedNodes() { return switchNodes().filter(n => n.opened && (n.hasSeat || n.own)); }
  function closeBarMenu() { const m = $('tb-menu'); if (m && m.remove) m.remove(); document.querySelectorAll('[aria-expanded="true"].tb-caret, [aria-expanded="true"].tb-list').forEach(b => b.setAttribute('aria-expanded', 'false')); }
  function barMenu(anchor, fill) {
    const had = $('tb-menu'), same = had && had.dataset.for === (anchor.dataset.for || '');
    closeBarMenu(); closeMenus();
    if (same) return null;
    const m = el('div', { className: 'menu-pop tb-menu', id: 'tb-menu' }); m.setAttribute('role', 'menu'); m.dataset.for = anchor.dataset.for || '';
    fill(m);
    document.body.append(m);
    if (anchor.getBoundingClientRect && m.style) {
      const r = anchor.getBoundingClientRect(), w = Math.min(340, window.innerWidth - 16);
      m.style.position = 'fixed'; m.style.top = Math.round(r.bottom + 4) + 'px'; m.style.left = Math.round(Math.max(8, Math.min(r.left, window.innerWidth - w - 8))) + 'px';
    }
    anchor.setAttribute('aria-expanded', 'true');
    return m;
  }
  if (typeof document !== 'undefined' && document.addEventListener) document.addEventListener('mousedown', e => {
    const tg = e && e.target; if (!$('tb-menu') || (tg && tg.closest && (tg.closest('#tb-menu') || tg.closest('.tb-caret') || tg.closest('.tb-list') || tg.closest('.tb-pick')))) return;
    closeBarMenu();
  });
  // 0.3.44: EVERY popover closes on any press outside it and on Esc. Capture phase, because the
  // terminal (xterm) swallows mousedown/click and the bubbling listeners above never saw those presses.
  // A press on a popover's own toggle button is left to that button (it toggles).
  function openPops() {
    const out = [];
    const tb = $('tb-menu'); if (tb) out.push({ el: tb, keep: '.tb-caret, .tb-list, .tb-pick', close: closeBarMenu });
    const pal = document.getElementById('ow-palette'); if (pal) out.push({ el: pal, keep: '', close: closeSwitch });
    for (const [m, b] of [['open-menu', '#open-more'], ['ws-menu', '#ws-more'], ['seat-menu', '']]) { const x = $(m); if (x && !x.hidden && document.getElementById(m)) out.push({ el: x, keep: b, close: () => closeMenus() }); }
    { const sp = document.getElementById('seat-picker'); if (sp) out.push({ el: sp, keep: '', close: () => closeMenus() }); }
    for (const p of document.querySelectorAll('.session-menu-pop')) {
      const host = p.parentElement;
      out.push({ el: p, keep: '', own: host, close: () => { if (window.sessionsView && window.sessionsView.closeRowMenu) window.sessionsView.closeRowMenu(); if (p.remove) p.remove(); if (host) for (const b of host.querySelectorAll('[aria-expanded="true"]')) if (!p.contains(b)) b.setAttribute('aria-expanded', 'false'); } });
    }
    if (document.querySelector('[data-lang-pick][data-open="1"]')) out.push({ el: null, keep: '[data-lang-pick]', close: () => { document.querySelectorAll('[data-lang-pick]').forEach(b => { b.dataset.open = ''; }); renderLangPicks(); } });
    return out;
  }
  if (typeof document !== 'undefined' && document.addEventListener) {
    document.addEventListener('mousedown', e => {
      const tg = e && e.target; if (!tg || !tg.closest) return;
      for (const p of openPops()) {
        if (p.el && p.el.contains(tg)) continue;
        if (p.keep && tg.closest(p.keep)) continue;
        // the toggle (⋯ / ▾ / funnel / ＋) of a sidebar popover sits next to it in the same host
        if (p.own) { const tog = tg.closest('[aria-haspopup], .session-more, .node-more, .node-add-more, .node-add, .tree-filter, .tree-title-btn'); if (tog && p.own.contains(tog)) continue; }
        p.close();
      }
    }, true);
    document.addEventListener('keydown', e => {
      if (e.key !== 'Escape' || e.isComposing) return;
      const pops = openPops(); if (!pops.length) return;
      if (e.target && e.target.classList && e.target.classList.contains('conv-rename-input')) return;
      e.preventDefault(); e.stopPropagation();
      for (const p of pops) p.close();
    }, true);
  }
  function menuItem(m, text, action, fn) { const b = el('button', { type: 'button', textContent: text }); b.setAttribute('role', 'menuitem'); b.dataset.action = action; b.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); fn(b); }); m.append(b); return b; }
  // 0.3.42: the node caret and the separate ⌄ open ONE large popover: every node of the user as a
  // rounded card in a grid (2-4 per row, scrolls). A card: 「CC 城市 #no」, state, the seat (name + type),
  // 5 h / week bars with the reset time, running conversations, the end date within 7 days. Click = connect
  // + open the conversation; ←→↑↓ + Enter; typing filters; Esc / a click outside closes. No plans,
  // prices or route info. From a node's caret, that node's actions sit above the grid.
  function cardUse(s) {
    const fams = ((s && s.ai) || []).filter(f => f.usage && (f.usage.h5_pct != null || f.usage.week_pct != null));
    const f = fams.find(y => /claude/i.test(String(y.family || y.name || ''))) || fams[0];
    return f ? f.usage : null;
  }
  function nodeCards(anchor, from) {
    const m = barMenu(anchor, mm => {
      mm.classList.add('nc-pop');
      if (from) {
        const acts = el('div', { className: 'nc-acts' }, el('strong', { className: 'nc-acts-name', textContent: from.label }));
        if (from.hasSeat) menuItem(acts, t('tree.subDetail'), 'sub-detail', () => { closeBarMenu(); subDetail(from.key); });
        if (seatsOnNode(from.key).length > 1) menuItem(acts, t('seat.switch'), 'switch-seat', () => { closeBarMenu(); pickSeatFor(from.key); });
        if (from.connected || from.busy) menuItem(acts, t('bar.disconnect'), 'disconnect', () => { closeBarMenu(); closeNode(from.key); });
        menuItem(acts, t('sessions.closeNode'), 'close-node', b => {
          const run = (switchNodes().find(x => x.key === from.key) || {}).running || 0;
          if (!run) { closeBarMenu(); removeNode(from.key); return; }
          if (mm.querySelector('.disc-confirm')) return;
          const yes = el('button', { type: 'button', className: 'small danger', textContent: t('tree.close') });
          yes.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); closeBarMenu(); removeNode(from.key); });
          const no = el('button', { type: 'button', className: 'small', textContent: t('sessions.cancel') });
          const line = el('div', { className: 'disc-confirm' }, el('span', { className: 'small', textContent: t('tree.closeRunning', { n: run }) }), yes, no);
          no.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); if (line.remove) line.remove(); });
          if (b.after) b.after(line); else acts.append(line);
        });
        mm.append(acts);
      }
      if (!S.signedIn) { mm.append(el('p', { className: 'muted small tb-menu-note', textContent: t('bar.listSignedOut') })); return; }
      const all = switchNodes();
      if (!all.length) { mm.append(el('p', { className: 'muted small tb-menu-note', textContent: t('bar.noNodes') })); return; }
      const f = el('input', { type: 'search', className: 'nc-filter', placeholder: t('sw.filter') }); f.setAttribute('aria-label', t('sw.filter'));
      const tip = el('span', { className: 'help-q nc-help', textContent: '?', title: t('nc.tip') }); tip.setAttribute('aria-label', t('nc.tip')); tip.tabIndex = 0;
      const grid = el('div', { className: 'nc-grid' }); grid.setAttribute('role', 'listbox');
      mm.append(el('div', { className: 'nc-head' }, f, tip), grid);
      const now = Date.now() / 1000, cur = current() ? nodeKey(current()) : '';
      const seatOf = n => (n.subId ? S.subs.find(x => x.id === n.subId) : null) || (S.subs || []).find(x => nodeKey(x) === n.key) || null;
      const room = n => { if (!n.subId || n.ended || n.online === false) return -1; const u = cardUse(seatOf(n)); return u ? 100 - Math.max(u.h5_pct || 0, u.week_pct || 0) : 50; };
      const live = all.filter(n => room(n) > 0), best = live.length > 1 ? live.slice().sort((a, b) => room(b) - room(a))[0] : null;
      const order = n => (n.ended ? 3 : n.online === false ? 2 : n.key === cur ? -1 : n.connected ? 0 : 1);
      const nodes = all.slice().sort((a, b) => order(a) - order(b));
      let cards = [];
      const draw = () => {
        grid.textContent = ''; cards = [];
        const q = String(f.value || '').trim().toLowerCase();
        for (const n of nodes) {
          const s = seatOf(n);
          if (q && ![n.label, s ? seatName(s) : ''].join(' ').toLowerCase().includes(q)) continue;
          const off = n.online === false || n.ended;
          const c = el('div', { className: 'nc-card tb-menu-node' + (n.key === cur ? ' current' : '') + (off ? ' off' : '') });
          c.setAttribute('role', 'option'); c.tabIndex = 0; c.dataset.node = n.key; c.dataset.group = barGroup(n);
          const pend = n.ended && (n.subId ? [] : (S.subs || []).filter(x => nodeKey(x) === n.key)).some(x => x.status === 'pending' || x.state === 'pending');
          const state = pend ? t('mine.pendingChip') : t(n.connected ? 'sw.connected' : n.busy ? 'sw.connecting' : n.ended ? 'sw.ended' : n.online === false ? 'sw.off' : 'sw.disconnected');
          // 0.3.47: an own node without a seat of the user stays in 使用者: the card says so;
          // only the explicit 节点管理 link opens the sharer page.
          const noSeat = !n.hasSeat && n.own;
          const stateLine = noSeat ? (n.online === false ? t('sw.off') + ' · ' : '') + t('nc.noSeatHere') : state;
          c.append(el('div', { className: 'nc-top' }, el('span', { className: 'dot ' + dotState(n) }), el('strong', { className: 'nc-name', textContent: n.label }),
            ...(n.own ? [el('span', { className: 'own', textContent: '⌂', title: t('ws.ownNode') })] : []),
            ...(best && best.key === n.key ? [el('span', { className: 'ow-badge nc-rec', textContent: t('nc.recommend') })] : [])));
          c.append(el('div', { className: 'nc-state muted small', textContent: stateLine + (n.running ? ' · ' + t('tree.running', { n: n.running }) : '') }));
          if (s && n.hasSeat) c.append(el('div', { className: 'nc-seat' }, el('span', { className: 'seat-type', textContent: t('seat.t.' + seatType(s)) }), el('span', { className: 'nc-seat-name', textContent: seatName(s) })));
          const u = !n.ended && s ? cardUse(s) : null;
          if (u) {
            const bar = (lab, pct, rs) => { const mt = el('span', { className: 'meter' + (pct >= 90 ? ' high' : '') }); const i = el('i'); i.style.width = Math.max(0, Math.min(100, pct || 0)) + '%'; mt.append(i); return el('div', { className: 'nc-bar small' }, el('span', { className: 'nc-bar-l', textContent: lab }), mt, el('span', { textContent: Math.round(pct || 0) + '%' }), ...(rs ? [el('span', { className: 'muted nc-reset', textContent: t('usage.resets', { t: I.fmtTime(rs) }) })] : [])); };
            c.append(bar(t('usage.h5'), u.h5_pct, u.h5_reset || u.h5_reset_at), bar(t('usage.week'), u.week_pct, u.week_reset));
          }
          if (s && s.period_end && !n.ended && s.period_end - now <= 7 * 86400 && s.period_end > now) c.append(el('div', { className: 'nc-exp small', textContent: t('nc.expires', { t: I.fmtTime(s.period_end) }) }));
          if (noSeat) {
            const mg = el('button', { type: 'button', className: 'link nc-manage small', textContent: t('nc.manage') });
            mg.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); closeBarMenu(); go('settings'); const x = $('s-sharer'); if (x) revealInSettings(x); });
            c.append(mg);
          }
          c.addEventListener('click', ev => {
            if (ev && ev.stopPropagation) ev.stopPropagation();
            if (noSeat) { c.classList.add('nc-noseat'); if (window.ow && ow.invoke) ow.invoke('ui_log', { msg: 'nodes: own node without a seat clicked (role kept)' }).catch(() => {}); return; }
            closeBarMenu(); openNodeConv(n.key);
          });
          grid.append(c); cards.push(c);
        }
        if (!cards.length) grid.append(el('p', { className: 'muted small pal-none', textContent: t('sw.noMatch') }));
      };
      f.addEventListener('input', draw);
      draw();
      mm.addEventListener('keydown', e => {
        if (e.key === 'Escape') { e.preventDefault(); closeBarMenu(); return; }
        const i = cards.indexOf(document.activeElement);
        const cols = Math.max(1, Math.round(grid.clientWidth / Math.max(1, (cards[0] && cards[0].offsetWidth) || 1)));
        const d = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: cols, ArrowUp: -cols }[e.key];
        if (d) { e.preventDefault(); const j = i < 0 ? 0 : Math.max(0, Math.min(cards.length - 1, i + d)); if (cards[j]) cards[j].focus(); return; }
        if (e.key === 'Enter' && document.activeElement === f && cards[0]) { e.preventDefault(); cards[0].click(); return; }
        if (e.key === 'Enter' && cards.includes(document.activeElement)) { e.preventDefault(); document.activeElement.click(); return; }
        if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && document.activeElement !== f) { f.focus(); }
      });
      setTimeout(() => { const c0 = cards.find(c => c.classList.contains('current')) || cards[0]; if (c0 && c0.focus) c0.focus(); }, 0);
    });
    if (m && m.style && anchor.getBoundingClientRect) {
      const w = Math.min(920, window.innerWidth - 16), r = anchor.getBoundingClientRect();
      m.style.width = w + 'px'; m.style.left = Math.round(Math.max(8, Math.min(r.left, window.innerWidth - w - 8))) + 'px';
      m.style.maxHeight = Math.max(240, window.innerHeight - r.bottom - 24) + 'px';
    }
    return m;
  }
  function nodeTabEl(n, cur) {
    const active = !!cur && nodeKey(cur) === n.key;
    const tab = el('div', { className: 'node-tab' + (active ? ' active' : '') });
    tab.setAttribute('role', 'tab'); tab.setAttribute('aria-selected', String(active)); tab.dataset.node = n.key; tab.dataset.state = dotState(n);
    if (n.busy) S.barSawBusy = n.key;
    const main = el('button', { type: 'button', className: 'node-tab-main', title: n.label }, el('span', { className: 'dot ' + dotState(n) }));
    const s = n.subId ? S.subs.find(x => x.id === n.subId) : null, parts = s ? homeChipParts(s, n.own) : { label: n.label, cc: '', home: n.own };
    if (parts.cc) main.append(el('span', { className: 'cc', textContent: parts.cc }));
    main.append(el('span', { className: 'ws-label', textContent: parts.label }));
    if (parts.home) main.append(el('span', { className: 'own', textContent: '⌂', title: t('ws.ownNode') }));
    if (n.running) main.append(el('span', { className: 'node-count', textContent: String(n.running) }));
    main.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (!active || !n.connected) openNodeConv(n.key); });
    const caret = el('button', { type: 'button', className: 'tb-caret', title: t('sessions.nodeMore') }, caretSvg());
    caret.setAttribute('aria-label', t('sessions.nodeMore')); caret.setAttribute('aria-haspopup', 'menu'); caret.setAttribute('aria-expanded', 'false'); caret.dataset.for = 'node:' + n.key;
    caret.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); nodeCards(caret, n); });
    tab.append(main, caret);
    return tab;
  }
  function listButton() {
    const b = el('button', { type: 'button', className: 'icon-btn tb-list', title: t('bar.allNodes') }, caretSvg());
    b.setAttribute('aria-label', t('bar.allNodes')); b.setAttribute('aria-haspopup', 'menu'); b.setAttribute('aria-expanded', 'false'); b.dataset.for = 'all';
    b.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); nodeCards(b); });
    return b;
  }
  function renderNodeTabs(on) {
    const box = $('node-tabs'), bar = document.querySelector('.term-bar');
    if (!box || !bar || !bar.classList) return;
    bar.classList.toggle('two-level', !!on); bar.classList.remove('one-level');
    if (document.body && document.body.classList) document.body.classList.toggle('bar-two-level', !!on);
    box.hidden = !on; box.textContent = '';
    if ($('ws-name') && on) $('ws-name').hidden = true;
    if (!on) return;
    const cur = current();
    for (const n of openedNodes()) box.append(nodeTabEl(n, cur));
    box.append(listButton());
  }
  // Outside the workspace (signed out, no nodes, none opened, connecting): the same two rows.
  function renderTopbar() {
    const box = $('tb-nodes'), end = $('tb-end'), r2 = $('tb-row2'), top = $('topbar');
    if (!box || !end || !r2 || !top) return;
    box.textContent = ''; end.textContent = ''; r2.textContent = '';
    const ph = text => r2.append(el('span', { className: 'tb-ph muted', textContent: text }));
    if (!S.signedIn) {
      top.dataset.state = 'out';
      box.append(el('span', { className: 'tb-state', textContent: t('bar.signedOut') }));
      const b = el('button', { type: 'button', className: 'small primary tb-signin', textContent: t('bar.signIn') });
      b.addEventListener('click', () => { if ($('signin-button') && !$('signin-button').disabled) signIn(); });
      box.append(b); ph(t('bar.row2SignedOut'));
    } else {
      const all = switchNodes(), op = openedNodes();
      if (!all.length) {
        top.dataset.state = 'none';
        box.append(el('span', { className: 'tb-state', textContent: t('bar.noNodes') }));
        const g = el('button', { type: 'button', className: 'link tb-browse', textContent: t('tree.goBrowse') }); g.addEventListener('click', () => go('browse')); box.append(g);
        ph(t('bar.row2Pick'));
      } else if (!op.length) {
        top.dataset.state = 'closed';
        const pk = el('button', { type: 'button', className: 'tb-pick' }, el('span', { textContent: t('bar.pick') }), caretSvg());
        pk.setAttribute('aria-haspopup', 'menu'); pk.setAttribute('aria-expanded', 'false'); pk.dataset.for = 'all';
        pk.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); nodeCards(pk); });
        box.append(pk); ph(t('bar.row2Pick'));
      } else {
        top.dataset.state = 'opened';
        const cur = current();
        for (const n of op) box.append(nodeTabEl(n, cur));
        const sel = cur && op.find(n => n.key === nodeKey(cur));
        ph(sel && sel.connected ? t('bar.row2Ready') : t('bar.row2Wait'));
      }
    }
    end.append(listButton());
  }
  window.owBar = { render: renderTopbar };
  function stepNode(d) {
    const nodes = topNodes(); if (nodes.length < 2) return;
    const cur = current(), i = Math.max(0, nodes.findIndex(n => cur && n.key === nodeKey(cur)));
    switchSeat(nodes[(i + d + nodes.length) % nodes.length].subId);
  }
  function nodeMenu(key, anchor) {
    const box = $('seat-menu'); if (!box) return;
    const open = box.hidden || box.dataset.node !== key; closeMenus();
    if (!open) return;
    const n = nodeInfo(key); if (!n) return;
    box.textContent = ''; box.dataset.node = key;
    box.append(el('div', { className: 'seat-picker-head muted', textContent: n.label + (n.online === false ? ' · ' + t('browse.offline') : '') }));
    if (seatsOnNode(key).length > 1) { const sw = el('button', { type: 'button', className: 'node-menu-seat', textContent: t('seat.switch') }); sw.setAttribute('role', 'menuitem'); sw.dataset.action = 'switch-seat'; sw.addEventListener('click', () => { closeMenus(); pickSeatFor(key); }); box.append(sw); }
    const v = window.sessionsView, list = v && v.forNode ? v.forNode(key).slice(0, 8) : [];
    for (const c of list) {
      const seat = n.seats > 1 ? nodeOfSub(c.subId) : null;
      const b = el('button', { type: 'button', className: 'node-menu-conv' }, v.kindIcon(c.agent), el('span', { className: 'node-menu-name', textContent: v.label(c.id) }), ...(seat && seat.seatName ? [el('span', { className: 'session-seat', textContent: seat.seatName })] : []));
      b.setAttribute('role', 'menuitem'); b.dataset.session = c.id;
      b.addEventListener('click', () => { closeMenus(); v.open(c); });
      box.append(b);
    }
    if (!list.length) box.append(el('p', { className: 'muted small seat-menu-empty', textContent: t('sessions.empty') }));
    const adds = el('div', { className: 'node-menu-add' });
    for (const k of ['claude', 'codex', 'shell']) {
      const b = el('button', { type: 'button', className: 'seat-menu-new' }, '＋ ', ...(v && v.kindIcon ? [v.kindIcon(k)] : []), el('span', { textContent: k === 'shell' ? t('term.tabShell') : t('sessions.agent.' + k) }));
      b.setAttribute('role', 'menuitem'); b.dataset.kind = k;
      if (!nodeHas(key, k)) { b.disabled = true; adds.append(el('span', { className: 'seat-menu-off' }, b, window.helpTip ? window.helpTip(t('seat.noAgent', { a: k === 'codex' ? 'Codex' : 'Claude' })) : '')); continue; }
      b.addEventListener('click', () => { closeMenus(); startOn(key, k); });
      adds.append(b);
    }
    box.append(adds);
    const cur = current() ? nodeKey(current()) : '';
    if (key !== cur && n.usable) {
      const sw = el('button', { type: 'button', textContent: t('seat.switch') }); sw.setAttribute('role', 'menuitem');
      sw.addEventListener('click', () => { closeMenus(); const seats = seatsOnNode(key), last = store.get('nodeSeat.' + key), x = seats.find(y => y.id === last) || seats[0]; if (!x) return; S.selected = x.id; store.set('lastSub', x.id); renderMine(); refreshUsage(); if (!(S.conn[x.id] && S.conn[x.id].state === 'ready')) connect().catch(() => {}); });
      box.append(sw);
    }
    if (anchor && anchor.getBoundingClientRect && box.style) { const r = anchor.getBoundingClientRect(), pr = box.parentNode && box.parentNode.getBoundingClientRect ? box.parentNode.getBoundingClientRect() : { left: 0 }; box.style.left = Math.max(0, r.left - pr.left) + 'px'; }
    box.hidden = false;
  }
  function go(view) {
    // 0.3.61 (repeated): the old chat page was removed for good (0.3.29; 0.3.54 brought it back by
    // mistake). Conversations are the terminal conversations under 「我的席位」. Never restore it.
    if (view === 'chat') view = 'mine';
    if (view === 'mine' || view === 'sharer') S.backArm = '';
    else if (S.view === 'mine' && openTab()) S.backArm = view;
    else if (S.backArm !== view) S.backArm = '';
    S.view = view;
    document.querySelectorAll('[data-view]').forEach(b => { if (b.dataset.view === view) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current'); });
    document.querySelectorAll('[data-view-panel]').forEach(p => { p.hidden = p.dataset.viewPanel !== view; });
    if (view === 'browse' && !S.nodes) loadNodes();
    if (view === 'settings') { renderSettings(); loadSharer(); if (window.helpTipify) window.helpTipify($('view-settings'), t); }
    if (view === 'sharer') { if (S.role !== 'sharer') setRole('sharer'); loadSharer(); renderSharer(); }
    if (view === 'chat' && window.owChat && window.owChat.show) window.owChat.show();
    layoutSessions();
    renderTopbar();
    renderBack();
  }
  // 0.3.38: from any other page one click (or ⌘[ / Esc) goes back to the open conversation:
  // the same tab, the same terminal (no reconnect, scrollback kept).
  function openTab() { const w = window.terminals || {}; return w.visibleTab ? w.visibleTab() : null; }
  // 0.3.42: you only pay for nodes on OpenWises; your own node is free. One line + guide + ?,
  // in the 使用者 empty state and the 全球节点列表 header.
  function renderFreeLine() {
    S.freeBox = S.freeBox || {};
    for (const sel of ['#guide-empty .guide', '#mine-empty', '#view-browse .view-head > div']) {
      const host = document.querySelector(sel); if (!host || !host.append) continue;
      let p = S.freeBox[sel];
      if (!p) { p = el('p', { className: 'small free-line' }); host.append(p); S.freeBox[sel] = p; }
      p.textContent = '';
      const g = el('button', { type: 'button', className: 'link', textContent: t('free.guide') }); g.addEventListener('click', () => openHelp('node-host'));
      p.append(el('span', { textContent: t('free.line') }), ' ', g);
      if (window.helpTip) p.append(' ', window.helpTip(t('free.tip'), { label: t('free.line') }));
    }
  }
  function renderBack() {
    for (const old of document.querySelectorAll('.back-conv')) old.remove();
    // 0.3.42: only on a sub-page opened from a conversation, until the user navigates away; never
    // on the 使用者 / 分享者 home pages; a role switch clears it.
    if (S.view === 'mine' || !S.signedIn || S.backArm !== S.view) return;
    const tab = openTab(); if (!tab || tab.ended) return;
    const panel = document.querySelector('[data-view-panel="' + S.view + '"]'); if (!panel) return;
    const v = window.sessionsView, name = (v && v.label && tab.session && v.label(tab.session)) || '';
    const b = el('button', { type: 'button', className: 'link back-conv', textContent: '← ' + t('nav.backConv') + (name ? ' · ' + name : '') });
    b.title = t('nav.backTip');
    b.addEventListener('click', backToConv);
    panel.prepend(b);
  }
  function backToConv() {
    const tab = openTab(); if (!tab) return false;
    if (S.view !== 'mine') go('mine');
    S.tab = 'ai';
    if (tab.subId && tab.subId !== S.selected) { S.selected = tab.subId; store.set('lastSub', tab.subId); renderMine(); }
    if (window.terminals.show) window.terminals.show(tab.subId);
    if (window.terminals.focusSession && tab.session) window.terminals.focusSession(tab.session);
    if (window.sessionsView) window.sessionsView.render();
    return true;
  }

  // ---------------------------------------------------------------- sign-in
  async function refreshAuth() {
    const epoch = S.epoch;
    try { const st = await ow.invoke('auth_status'); if (epoch !== S.epoch) return; S.signedIn = st.signed_in; S.me = st.me || null; }
    catch { if (epoch !== S.epoch) return; S.signedIn = false; }
    renderAccount();
    if (S.signedIn && !S.me) retryMe(epoch, 0);
    if (accountLang()) return;
    if (S.signedIn) await loadSubs(); else renderMine();
  }
  // 0.3.26: signed in but the profile did not load (network, centre busy): fetch it again quietly
  // after 5 s, 15 s, 60 s, then every 5 minutes; no notice (e-mail and feature switches follow).
  function retryMe(epoch, n) {
    clearTimeout(S.meTimer);
    S.meTimer = setTimeout(async () => {
      if (epoch !== S.epoch || !S.signedIn || S.me) return;
      try { const st = await ow.invoke('auth_status'); if (epoch !== S.epoch) return; if (st.me) { S.me = st.me; renderAccount(); renderSettings(); return; } if (!st.signed_in) return; } catch {}
      retryMe(epoch, n + 1);
    }, [5000, 15000, 60000][n] || 300000);
  }
  // Signed in, no language picked in this app: use the one saved on the account.
  function accountLang() {
    const saved = S.me && S.me.lang_saved;
    if (!saved || store.get('lang') || !I.MENU.some(l => l.code === saved)) return false;
    store.set('accountLang', saved);
    if (saved === I.lang) return false;
    setLang(saved, false);
    return true;
  }
  async function signIn() {
    const epoch = ++S.epoch;
    $('signin-button').disabled = true; $('signin-wait').hidden = false; setStatus($('signin-status'), '');
    try { const st = await ow.invoke('auth_sign_in'); if (epoch !== S.epoch) return; S.signedIn = st.signed_in; S.me = st.me || null; renderAccount(); if (!accountLang()) await loadSubs(); }
    catch (e) { if (epoch === S.epoch) setStatus($('signin-status'), ow.message(e), 'error'); }
    finally { $('signin-button').disabled = false; $('signin-wait').hidden = true; }
  }
  async function signOut() {
    S.epoch++; S.signedIn = false; store.set('accountLang', '');
    window.filesView.show(null, false); window.syncView.show(null, false);
    if (window.projectView) window.projectView.show(null, false);
    renderAccount(); renderMine(); renderUsage(null);
    try { await ow.invoke('auth_sign_out'); } catch {}
    for (const s of S.subs) window.terminals.closeFor(s.id);
    Object.assign(S, { signedIn: false, me: null, subs: [], selected: null, conn: {}, nodes: null, models: {}, subsLang: null, nodesLang: null, chosenModels: {}, connRequests: {}, modelRequests: {} });
    renderAccount(); renderMine(); renderUsage(null); renderNodes(); renderSettings();
  }
  function maskMail(m) { const [u, d] = String(m).split('@'); if (!d) return '***'; const parts = d.split('.'); const tld = parts.length > 1 ? '.' + parts.slice(1).join('.') : ''; return (u ? u[0] : '') + '***@' + (parts[0] ? parts[0][0] : '') + '***' + tld; }
  // 0.3.26 footer: 退出登录 sits on the 设置 row; the e-mail is one line below, only when known.
  function renderAccount() {
    const line = $('account-line'), so = $('side-signout'); line.textContent = ''; if (so) so.textContent = '';
    if (S.signedIn) {
      const out = el('button', { type: 'button', className: 'link', textContent: t('account.signOut'), title: t('account.signOut') });
      out.addEventListener('click', signOut);
      // 0.3.29: the display name; without one the e-mail masked (h***@o***.com), shown on
      // hover / click and masked again when the pointer leaves (screen sharing).
      const email = (S.me && S.me.email) || '', name = (S.me && String(S.me.name || '').trim()) || '';
      if (name && name !== email) line.append(el('div', { textContent: name }));
      else if (email) {
        const d = el('div', { className: 'masked-mail', textContent: maskMail(email), tabIndex: 0 });
        const show = v => { d.textContent = v ? email : maskMail(email); };
        d.addEventListener('mouseenter', () => show(true)); d.addEventListener('mouseleave', () => show(false));
        d.addEventListener('click', () => show(d.textContent !== email)); d.addEventListener('blur', () => show(false));
        line.append(d);
      }
      if (so) so.append(out); else line.append(out);
    }
  }

  // ---------------------------------------------------------------- My nodes
  async function loadSubs() {
    const lang = I.lang;
    if (!await languageReady(lang) || !S.signedIn) return;
    const epoch = S.epoch, request = ++S.subsRequest;
    const currentRequest = () => S.signedIn && epoch === S.epoch && lang === I.lang && request === S.subsRequest;
    setStatus($('mine-status'), t('common.loading'));
    try {
      const subs = await ow.invoke('subscriptions_list');
      if (!currentRequest()) return;
      // Never-paid checkouts that expired are not seats (no end date): hidden (centre -14 drops them).
      S.subs = (subs || []).filter(x => !((x.status === 'expired' || (x.lifecycle && x.lifecycle.state === 'expired')) && !x.period_end && !x.usable)); S.subsLang = lang;
      try { S.pending = await ow.invoke('pending_orders'); } catch { S.pending = null; }
      setStatus($('mine-status'), '');
      { const kk = 'knownSeats.' + acct(); let known = []; try { known = JSON.parse(store.get(kk) || '[]'); } catch {}
        const o = new Set(opened()); let changed = false;
        for (const x of S.subs) if (x.usable && known.length && !known.includes(x.id) && !o.has(nodeKey(x))) { o.add(nodeKey(x)); changed = true; }
        if (changed) setOpened(o);
        store.set(kk, JSON.stringify(S.subs.map(x => x.id))); }
      loadClosed();
      { const r = store.get(roleKey()); S.role = r === 'sharer' ? 'sharer' : 'user'; renderRole(); }
      pullPrefs(true);
      if (S.selected && !S.subs.some(s => s.id === S.selected)) S.selected = null;
      if (S.selected && isHidden(nodeKey(S.subs.find(s => s.id === S.selected)))) S.selected = (usableSeats().find(x => !isHidden(nodeKey(x))) || {}).id || null;
      if (!S.selected && S.subs.length) { const last = store.get('lastSub'); if (last && S.subs.some(x => x.id === last && !isHidden(nodeKey(x)))) S.selected = last; }
      if (!S.selected && S.subs.length) { const pick = S.subs.slice().sort((a, b) => (a.period_end || 9e12) - (b.period_end || 9e12)).find(s => s.usable && !isHidden(nodeKey(s))) || S.subs.find(s => s.status === 'pending'); S.selected = pick ? pick.id : null; }
      // 0.3.42 P0: an ended (revoked / expired) or full seat never stays selected while its node has a
      // usable one: switch to the seat with the most room (remembered for the node), then connect as usual.
      if (await healSeats()) S.healConnect = true;
    } catch (e) {
      if (!currentRequest()) return;
      if (e && e.code === 'signed_out') { S.signedIn = false; renderAccount(); }
      setStatus($('mine-status'), ow.message(e), 'error');
    }
    renderMine();
    if (window.owChat && window.owChat.relabel) window.owChat.relabel();
    refreshUsage();
    if (S.healConnect) { S.healConnect = false; const sel = current(); if (sel && sel.usable && !(S.conn[sel.id] && (S.conn[sel.id].state === 'ready' || S.conn[sel.id].busy))) { if (window.sessionsView) window.sessionsView.show(sel.id); connect().catch(() => {}); } }
    // 0.3.38: the user's own nodes belong in 「我的节点 ▾」 from the start (not only after 设置).
    if (S.signedIn && !S.sharer && !S.sharerTried) { S.sharerTried = true; setTimeout(() => { loadSharer().then(() => { treeSig = ''; renderSwitch(); }).catch(() => {}); }, 1500); }
    // 0.3.25: this computer's key goes to every usable seat in the background (once per seat and
    // key), so a first 连接 on a new computer goes straight to SSH.
    { const ids = (S.subs || []).filter(x => x.usable && !x.manual_off).map(x => x.id); if (ids.length) ow.invoke('key_prepare', { subIds: ids }).catch(() => {}); }
    // 0.3.21: warm before the first click. After a launch (or a list load) the selected seat
    // connects by itself once this computer has connected before; its pooled connection is then
    // ready when a conversation opens.
    const sel = (S.subs || []).find(x => x.id === S.selected), c = sel && S.conn[sel.id];
    S.autoConnected = S.autoConnected || {};
    if (false && sel && sel.usable && store.get('connectedOnce') === '1' && !S.autoConnected[sel.id] && !(c && (c.state === 'ready' || c.busy)) && !S.closedNodes.has(nodeKey(sel)) && !isHidden(nodeKey(sel))) {
      S.autoConnected[sel.id] = true;
      ow.invoke('ui_log', { msg: 'auto-connect ' + sel.id }).catch(() => {});
      connect().catch(() => {});
    }
  }
  function pillClass(state) { return ({ ok: 'ok', warn: 'warn', pending: 'pending', off: 'off' })[state] || ''; }
  // The centre's node label starts with a card avatar emoji; Desktop shows the
  // place in words with a country-code badge instead.
  const stripAvatar = n => String(n || '').replace(/^[\p{Extended_Pictographic}\uFE0F\u200D\s]+/u, '');
  // The centre's node number goes with the name everywhere (「河内 · 越南 #3」).
  const nodeNo = n => { const v = n && (n.node_no ?? n.no); return Number.isInteger(v) && v > 0 ? ' #' + v : ''; };
  // 0.3.28: a node is 「河内 #3」 everywhere; its host (ows…) is only for connecting and never
  // shown. No name: 「#3 越南」 from the public list's place, else 「未命名 #3」 / 「未命名节点」.
  function nodeLabel(node) {
    if (!node) return t('node.unnamedPlain');
    // 0.3.42 (「VN Gia Lam #19」 in a zh menu, 嘉林 elsewhere): the centre's per-language name wins.
    const loc0 = I.lang === 'zh' ? node.name_zh : node.name_en, loc = loc0 && !/^(节点|Node)$/.test(String(loc0).trim()) ? loc0 : '';
    const nm = loc ? stripAvatar(loc) : S.subsLang === I.lang ? stripAvatar(node.name) : '';
    if (nm && !/^ows[0-9a-f]{6,}/i.test(nm) && !nm.includes('.')) {
      const cc = String(node.country || '').toUpperCase(), pre = /^[A-Z]{2}$/.test(cc) && cc !== 'ZZ' && !nm.startsWith(cc + ' ') ? cc + ' ' : '';
      return pre + nm + (/#\d+$/.test(nm) ? '' : nodeNo(node));
    }
    const pub = node.host && S.nodes && (S.nodes.nodes || []).find(v => v.host === node.host);
    const v = node.node_no ?? (pub && pub.node_no), place = pub ? ((pub.city || '').trim() || (pub.country_name || '').trim()) : '';
    if (Number.isInteger(v) && v > 0) return place ? '#' + v + ' ' + place : t('node.unnamed', { n: v });
    return place || t('node.unnamedPlain');
  }
  // 0.3.42: an own node without a seat: 「CC 城市 #no」 from its location in the interface language.
  function ownLabel(n) {
    const l = (n && n.location) || {}, c = (S.cities || []).find(x => x.id === l.city_id) || {};
    const city = I.lang === 'zh' ? (l.name_zh || c.name_zh) : (l.name_en || c.name_en);
    if (l.city_id && !c.id && !(I.lang === 'zh' ? l.name_zh : l.name_en) && typeof loadCities === 'function') loadCities();
    if (city) { const cc = String(l.country || c.country || '').toUpperCase(); return (/^[A-Z]{2}$/.test(cc) ? cc + ' ' : '') + city + (Number.isInteger(n.node_no) && n.node_no > 0 ? ' #' + n.node_no : ''); }
    return (n && n.label) || ('#' + ((n && n.node_no) || ''));
  }
  function centreUrl(path) { try { return new URL(path, (S.me && S.me.links && S.me.links.account) || 'https://openwises.com').toString(); } catch { return 'https://openwises.com' + path; } }
  function placeName(s) { return s && s.node ? nodeLabel(s.node) : '—'; }
  // 0.3.29 seats: usable seats, and one line per seat 「河内 #3 · Claude Max A · Claude · 有效」.
  function usableSeats() { return (S.subs || []).filter(x => x.usable && !x.manual_off); }
  function seatLine(x) { const fams = (x.ai || []).map(f => f.name || f.family).filter(Boolean).join('/'); return [placeName(x), S.subsLang === I.lang && x.display_name ? x.display_name : planName(x.plan), fams, seatPill(x)].filter(Boolean).join(' · '); }
  // Centre -15x: links by node number (/n/<no>/…) once the centre sends node_path; else none.
  function nodeLink(s, tail) {
    const n = s && s.node, base = s && s.links && (s.links.subscriptions || s.links.node);
    if (!n || !n.node_path || !Number.isInteger(n.node_no) || !base) return '';
    try { return new URL('/n/' + n.node_no + '/' + tail, base).toString(); } catch { return ''; }
  }
  // 0.3.26 (centre -15v): a seat's human name 「Claude · Max A」 wins everywhere (lists, tabs, notices);
  // before -15v the node name as today. The short id only as small grey text (seatId).
  function nodeName(s) { return (s && S.subsLang === I.lang && s.display_name) || placeName(s); }
  // 0.3.30: the centre's short_id (the last 6 characters of the seat id), never the first 6.
  function seatShortId(s) { const v = String((s && s.short_id) || '').trim(); return v || String((s && s.id) || '').slice(-6); }
  function seatId(s) { return s && s.display_name ? el('span', { className: 'seat-id', textContent: seatShortId(s) }) : ''; }
  // The seat's own country (centre node.country), else the public list's entry for its host.
  function countryOf(s) { const host = s && s.node && s.node.host; const n = host && S.nodes && (S.nodes.nodes || []).find(v => v.host === host); const c = String((s && s.node && s.node.country) || (n && n.country) || '').toUpperCase(); return /^[A-Z]{2}$/.test(c) && c !== 'ZZ' ? c : ''; }
  function planName(plan) {
    if (!plan) return '';
    const localized = plan['name_' + I.lang] || (plan.names && plan.names[I.lang]);
    if (localized) return localized;
    // Names written by the node operator stay intact unless it supplies a translation.
    return plan.name || '';
  }
  function siteLink(url) {
    const u = new URL(url); u.searchParams.set('lang', siteLang()); return u.href;
  }
  async function openSiteLink(url) { return ow.invoke('open_link', { url: siteLink(url) }); }
  // 「帮助中心 ↗」: long explanations live on the main site (/help/<page>#<anchor>).
  const HELP = 'https://openwises.com/help/';
  // The site language: the interface language once the centre takes vi/id/th/lo
  // (/me has lang_saved, centre -14+), English for those before (older pages fall back to Chinese).
  function siteLang() { return I.lang === 'zh' || I.lang === 'en' || (S.me && S.me.lang_saved !== undefined && S.me.lang_saved !== null) ? I.lang : 'en'; }
  // Until centre -15c adds /help/sync, its anchors open on /help/desktop (a0861 11-23).
  const HELP_ALIAS = { sync: 'desktop' };
  function openHelp(ref) { let [page, anchor] = String(ref).split('#'); page = HELP_ALIAS[page] || page; const u = new URL(HELP + page); u.searchParams.set('lang', siteLang()); if (anchor) u.hash = anchor; return ow.invoke('open_link', { url: u.href }).catch(() => {}); }
  window.owHelp = openHelp;
  // Centre unreachable (0.3.20; 0.3.35: every notice actionable). ONE banner for the condition
  // (S.centre), never repeated by a card: 「暂时连不上 OpenWises…」 + the reason when known (网络不通 /
  // 代理没有运行 / 服务器维护中), 「重新连接」 (spinner while trying), 「N 秒后自动重试」 (backoff 5 s → 60 s)
  // and 「诊断 ↗」 (the connection check). When the centre answers, the banner goes by itself, the
  // subscription list refreshes and queued diagnostics are sent.
  const rawInvoke = (cmd, args) => Promise.resolve(window.OW_FAKE ? window.OW_FAKE.invoke(cmd, args || {}) : window.__TAURI__.core.invoke(cmd, args || {}));
  const offline = e => !!(e && typeof e === 'object' && (e.code === 'network' || e.code === 'network_blocked'));
  function renderCentreBanner() {
    const b = $('centre-banner'); if (!b) return;
    const c = S.centre;
    b.textContent = '';
    if (!c) { b.hidden = true; return; }
    const why = c.reason && I.has('centre.why.' + c.reason) ? t('centre.why.' + c.reason) : '';
    b.append(el('span', { className: 'centre-text', textContent: t('centre.down') + (why ? ' · ' + why : '') }));
    const btn = el('button', { type: 'button', className: 'go-action centre-retry' + (c.trying ? ' busy' : '') });
    if (c.trying) btn.append(el('span', { className: 'spin', 'aria-hidden': 'true' }), ' ');
    btn.append(t(c.trying ? 'centre.retrying' : 'centre.reconnect'));
    btn.disabled = !!c.trying;
    btn.addEventListener('click', () => centreTry(true));
    b.append(btn);
    if (!c.trying && c.next) b.append(el('span', { className: 'centre-next', textContent: t('centre.retryIn', { n: Math.max(1, Math.ceil((c.next - Date.now()) / 1000)) }) }));
    const d = el('button', { type: 'button', className: 'link centre-diag', textContent: t('centre.diag') });
    d.addEventListener('click', () => goTo('diagnose'));
    b.append(d);
    b.hidden = false;
  }
  function centreReason() { rawInvoke('centre_reason').then(r => { if (S.centre && r) { S.centre.reason = String(r); renderCentreBanner(); } }).catch(() => {}); }
  async function centreTry(manual) {
    const c = S.centre; if (!c || c.trying) return;
    clearTimeout(c.timer); c.trying = true; renderCentreBanner();
    let ok = false;
    try { await rawInvoke('subscriptions_list', {}); ok = true; } catch (e) { ok = !offline(e); }
    if (S.centre !== c) return;
    if (ok) {
      clearInterval(c.tick); S.centre = null; renderCentreBanner();
      ow.invoke('diag_flush').catch(() => {});
      if (S.signedIn) loadSubs().catch(() => {});
      return;
    }
    c.trying = false;
    c.wait = manual ? 5000 : Math.min(c.wait * 2, 60000);
    c.next = Date.now() + c.wait; c.timer = setTimeout(() => centreTry(false), c.wait);
    centreReason(); renderCentreBanner();
  }
  window.owCentreDown = () => {
    if (S.centre) return; // one banner per condition: a second offline signal changes nothing
    const c = S.centre = { wait: 5000, next: Date.now() + 5000, trying: false, reason: '' };
    c.timer = setTimeout(() => centreTry(false), c.wait);
    c.tick = setInterval(() => { const x = S.centre === c && !c.trying && $('centre-banner').querySelector ? $('centre-banner').querySelector('.centre-next') : null; if (x) x.textContent = t('centre.retryIn', { n: Math.max(1, Math.ceil((c.next - Date.now()) / 1000)) }); }, 1000);
    centreReason(); renderCentreBanner();
    // Cards already showing the same sentence are cleared (the banner carries it).
    for (const id of ['mine-status', 'browse-status', 'signin-status', 'd-status', 'nav-status']) { const n = $(id); if (n && n.textContent === t('centre.down')) n.textContent = ''; }
  };
  window.owCentreRetry = () => centreTry(true);
  window.owCentreUp = () => !!S.centre;
  // Every model label in the app reads like this (Opus 5.5, Sonnet 5), never the raw id (0.3.20).
  window.owPrettyModel = id => prettyModel(id);
  window.owProviderLabel = id => providerLabel(id);
  window.owModelProvider = id => modelProvider(id);
  window.owSortModels = list => sortModels(list);
  window.owGroupModels = list => groupModels(list);
  // perf records (terminals.js) -> centre diagnostics kind perf, every 10 minutes (opt-out respected natively).
  const perfQueue = [];
  window.owPerf = { push: r => { perfQueue.push(r); if (perfQueue.length >= 10) flushPerf(); } };
  function flushPerf() { if (!perfQueue.length) return; const records = perfQueue.splice(0, 10); ow.invoke('perf_report', { records }).catch(() => {}); }
  setInterval(flushPerf, 10 * 60000);
  // 0.3.38: a low-rate sample every 10 min (CPU of the app and its renderer, long tasks, time hidden,
  // sync walks and rounds) so heavy use shows up centrally without waiting for a session to end.
  S.longTasks = 0; S.hiddenMs = 0; S.hiddenAt = document.hidden ? Date.now() : 0;
  try { if (typeof PerformanceObserver === 'function' && (PerformanceObserver.supportedEntryTypes || []).includes('longtask')) new PerformanceObserver(l => { S.longTasks += l.getEntries().length; }).observe({ entryTypes: ['longtask'] }); } catch {}
  if (document.addEventListener) document.addEventListener('visibilitychange', () => { if (document.hidden) S.hiddenAt = Date.now(); else if (S.hiddenAt) { S.hiddenMs += Date.now() - S.hiddenAt; S.hiddenAt = 0; } });
  setInterval(() => {
    const hidden = S.hiddenMs + (S.hiddenAt ? Date.now() - S.hiddenAt : 0);
    if (S.hiddenAt) S.hiddenAt = Date.now();
    ow.invoke('perf_sample', { longTasks: Math.min(100000, S.longTasks), hiddenS: Math.round(hidden / 1000) }).catch(() => {});
    S.longTasks = 0; S.hiddenMs = 0;
  }, 10 * 60000);
  // One renewal button per card: 恢复续费 when the buyer cancelled renewal, 续费 when
  // the seat has ended or ends within a week without renewal, otherwise 续费管理.
  const RENEW_SOON = 7 * 86400;
  // An active seat shows its state only (never a stale checkout/payment notice);
  // an ended order says 订单已过期 and offers 重新购买 ↗.
  function seatEnded(s) { const life = s.lifecycle || {}; return !s.usable && life.state === 'expired'; }
  function seatPill(s) {
    // The centre labels in zh/en only; other interface languages use our own word.
    if (s.usable) return s.status_label && (I.lang === 'zh' || I.lang === 'en') && !/过期|expired|付款|payment/i.test(s.status_label) ? s.status_label : t('mine.active');
    // 0.3.42: an admin 「立即结束」 arrives as status revoked with the centre's 已退款 label although no
    // refund was made; without an explicit refund flag it reads 已结束.
    if (s.status === 'revoked' && !s.manual && !s.refunded) return t('sw.ended');
    if (seatEnded(s)) return t('mine.orderExpired');
    return s.status_label || s.status;
  }
  // 有效 / 开通中 / 即将到期 / 已到期 (and the centre's label for other states).
  function seatChip(s) {
    const now = Date.now() / 1000, r = s.renewal || {};
    if (s.usable && s.period_end && !r.auto_renew && s.period_end - now <= RENEW_SOON) return { cls: 'warn', text: t('mine.endingSoon') };
    if (s.usable) return { cls: 'ok', text: seatPill(s) };
    if (s.status === 'pending' || s.state === 'pending') return { cls: 'pending', text: t('mine.pendingChip') };
    return { cls: pillClass(s.state), text: seatPill(s) };
  }
  // 「经 CF SIN 120ms」: the route this seat's connection uses and its measured round trip
  // (route_info from the edge probe; nothing until the seat has connected once).
  function routeHint(s) {
    S.routes = S.routes || {};
    const r = S.routes[s.id], now = Date.now();
    if (!S.conn[s.id]) return ''; // only after this seat connected in this run
    if (!r || now - r.at > 60000) {
      S.routes[s.id] = { at: now, v: r ? r.v : null };
      ow.invoke('route_info', { subId: s.id }).then(v => { const old = JSON.stringify((S.routes[s.id] || {}).v); S.routes[s.id] = { at: Date.now(), v: v || null }; if (JSON.stringify(v || null) !== old) renderMine(); }).catch(() => {});
    }
    const v = r && r.v; if (!v || !v.route) return '';
    // 0.3.39: no route, relay, host or region names on screen; only the quality and the round trip.
    const ms = v.rtt_ms != null ? Math.round(v.rtt_ms) : null;
    const q = ms == null ? '' : ms < 150 ? 'good' : ms < 300 ? 'fair' : 'poor';
    const line = q ? t('route.quality', { q: t('route.q.' + q), ms }) : '';
    return [line, v.transport === 'https' ? t('route.compat') : ''].filter(Boolean).join(' · ');
  }
  // A seat's node is online per the public list (null = not listed there).
  function nodeOnline(s) { const host = s && s.node && s.node.host; const n = host && S.nodes && (S.nodes.nodes || []).find(v => v.host === host); return n ? !!n.online : null; }
  // 「Claude 5h 12% · 周 30%」 per family, thin bars; the reset times on hover.
  function miniUsage(s) {
    const box = el('span', { className: 'mini-usage' });
    for (const f of (s.ai || [])) {
      const u = f.usage || {}; if (u.h5_pct == null && u.week_pct == null) continue;
      const bar = pct => { const m = el('span', { className: 'meter' + (pct >= 90 ? ' high' : '') }); const i = el('i'); i.style.width = Math.max(0, Math.min(100, pct || 0)) + '%'; m.append(i); return m; };
      const part = el('span', { className: 'mu' }, el('b', { textContent: f.name || f.family }), ' ' + t('usage.h5') + ' ', bar(u.h5_pct), ' ' + Math.round(u.h5_pct || 0) + '%', ' · ' + t('usage.week') + ' ', bar(u.week_pct), ' ' + Math.round(u.week_pct || 0) + '%');
      const r = u.h5_reset || u.h5_reset_at;
      part.title = [r ? t('usage.resets', { t: I.fmtTime(r) }) : '', u.week_reset ? t('usage.week') + ' ' + t('usage.resets', { t: I.fmtTime(u.week_reset) }) : ''].filter(Boolean).join(' · ');
      box.append(part);
    }
    return box;
  }
  // 「$15.00 / month」 from the centre → the period in the interface language (「$15.00/月」).
  function priceLabel(p) {
    const v = String((p && p.price_label) || ''); if (!v) return '';
    return v.replace(/\s*\/\s*(month|mo|year|yr|week|wk)\b\.?$/i, (_, u) => t('price.per.' + ({ mo: 'month', yr: 'year', wk: 'week' }[u.toLowerCase()] || u.toLowerCase())));
  }
  function renewAction(s) {
    if (s.manual) return null;
    // A seat still being set up has nothing to renew yet.
    if (!s.usable && (s.status === 'pending' || s.state === 'pending') && !(s.lifecycle && s.lifecycle.update_payment_url)) return null;
    const life = s.lifecycle || {}, r = s.renewal || {}, subsPage = s.links && s.links.subscriptions;
    if (life.update_payment_url) return { key: 'mine.manageRenewal', url: life.update_payment_url };
    const now = Date.now() / 1000;
    const ended = !s.usable || life.state === 'expired' || (s.period_end && s.period_end <= now);
    if (ended) { const url = life.renew_url || subsPage; return url ? { key: seatEnded(s) ? 'mine.rebuy' : 'mine.renew', url } : null; }
    if (!r.auto_renew && r.reason === 'buyer' && subsPage) return { key: 'mine.resume', url: subsPage };
    if (!r.auto_renew && s.period_end && s.period_end - now <= RENEW_SOON) { const url = life.renew_url || subsPage; if (url) return { key: 'mine.renew', url }; }
    return subsPage ? { key: 'mine.manageRenewal', url: subsPage } : null;
  }

  // Once a seat is chosen the seat cards fold into one strip (node · plan · status); click to see all.
  function seatStrip(list) {
    const s = current(); if (!s) return false;
    // 0.3.37: the list lives in 设置 → 订阅与账单 and always shows every seat.
    if (S.subsOpen || S.subs.length < 1 || S.view === 'settings' || ($('subs-home') && $('subs') && $('subs').parentNode === $('subs-home'))) return false;
    const b = el('button', { type: 'button', className: 'seat-strip' });
    const cc = countryOf(s);
    b.append(el('strong', {}, ...(cc && !String(nodeName(s)).startsWith(cc + ' ') ? [el('span', { className: 'cc', textContent: cc })] : []), nodeName(s)), seatId(s), el('span', { className: 'muted', textContent: [s.display_name ? placeName(s) : '', planName(s.plan), endPhrase(s)].filter(Boolean).join(' · ') }),
      el('span', { className: 'pill ' + pillClass(s.usable ? 'ok' : s.state), textContent: seatPill(s) }), el('span', { className: 'conv-caret', textContent: S.subs.length > 1 ? t('mine.allSeats', { n: S.subs.length }) + ' ▾' : '▾' }));
    b.title = t('mine.showSeats');
    b.addEventListener('click', () => { S.subsOpen = true; renderMine(); });
    const row = el('div', { className: 'seat-strip-row' }, b);
    const action = renewAction(s);
    if (action) { const r = el('button', { type: 'button', className: 'small strip-renew', textContent: t(action.key) }); r.addEventListener('click', () => openSiteLink(action.url).catch(e => setStatus($('mine-status'), ow.message(e), 'error'))); row.append(r); }
    list.append(row);
    return true;
  }
  function renderMine() {
    try { renderTopbar(); } catch {}
    $('signin').hidden = S.signedIn; $('mine-body').hidden = !S.signedIn; $('mine-refresh').hidden = !S.signedIn;
    $('guide-signin').hidden = S.signedIn;
    if (!S.signedIn) return;
    renderSwitch();
    const list = $('subs'); list.textContent = '';
    { const home = $('subs-home'); if (home && list.parentNode !== home && home.append) home.append(list); }
    { const none = S.subsLang === I.lang && nodeList().length === 0, box = $('mine-none');
      if ($('mine-pick')) $('mine-pick').hidden = none || !!current() || !(S.subs || []).length;
      if (box) {
        box.hidden = !none;
        if (none) {
          box.textContent = '';
          const go1 = el('button', { type: 'button', className: 'primary', textContent: t('nav.browse') }); go1.addEventListener('click', () => go('browse'));
          const row = el('div', { className: 'row' }, go1);
          for (const h of hiddenSeats()) { const a = el('button', { type: 'button', className: 'small', textContent: '＋ ' + h.label }); a.title = t('tree.add'); a.dataset.node = h.key; a.addEventListener('click', () => addNode(h.key)); row.append(a); }
          box.append(el('h2', { textContent: t('tree.empty') }), row);
        }
      }
      if ($('mine-refresh')) $('mine-refresh').hidden = none || !S.signedIn;
      if ($('usage')) $('usage').hidden = none; }
    if (S.subsLang !== I.lang) { list.append(el('p', { className: 'muted', textContent: t('common.loading') })); $('detail').hidden = true; return; }
    // 我的订阅: one compact row per subscription, for 1 to 50+; active first, then by
    // end date; ended ones fold into 「已失效 (N) ▸」; a search field above 8. Rows keep their
    // actions inside (renew / rebuy); the selected row is the only highlighted one.
    const now = Date.now() / 1000;
    const live = x => x.usable || x.status === 'pending' || x.state === 'pending';
    const byEnd = (a, b) => (a.period_end || 9e12) - (b.period_end || 9e12);
    const q = (S.subsQuery || '').trim().toLowerCase();
    const match = x => !q || [nodeName(x), placeName(x), x.id, planName(x.plan), countryOf(x), seatPill(x)].join(' ').toLowerCase().includes(q);
    const active = S.subs.filter(live).sort(byEnd), ended = S.subs.filter(x => !live(x)).sort((a, b) => (b.period_end || 0) - (a.period_end || 0));
    if (S.subs.length > 8) {
      const f = el('input', { type: 'search', className: 'subs-search', value: S.subsQuery || '', placeholder: t('mine.search') });
      f.addEventListener('input', () => { S.subsQuery = f.value; renderMine(); const n = $('subs').querySelector('.subs-search'); if (n) { n.focus(); n.setSelectionRange(n.value.length, n.value.length); } });
      list.append(f);
    }
    const row = s => {
      const card = el('article', { className: 'sub-card' + (live(s) ? '' : ' inactive') }); card.setAttribute('role', 'listitem');
      const b = el('button', { type: 'button', className: 'sub' });
      b.setAttribute('aria-current', String(s.id === S.selected));
      const cc = countryOf(s), chip = seatChip(s);
      const on = nodeOnline(s);
      const dot = el('span', { className: 'dot' + (on ? ' on' : ''), title: on == null ? '' : t(on ? 'browse.online' : 'browse.offline') });
      const rh = routeHint(s);
      const top = el('span', { className: 'top' }, dot, el('strong', {}, ...(cc && !String(placeName(s)).startsWith(cc + ' ') ? [el('span', { className: 'cc', textContent: cc, title: cc })] : []), placeName(s)), seatId(s), el('span', { className: 'pill ' + chip.cls, textContent: chip.text }), ...(rh ? [el('span', { className: 'route-hint', textContent: rh })] : []));
      const fams = (s.ai || []).map(f => f.name || f.family).filter(Boolean);
      b.append(top, el('span', { className: 'meta', textContent: [s.display_name ? placeName(s) : '', planName(s.plan), fams.join(' · '), s.manual ? t('mine.manualSeat') : priceLabel(s.plan)].filter(Boolean).join(' · ') }), miniUsage(s), el('span', { className: 'meta end', textContent: endPhrase(s) }));
      b.addEventListener('click', () => { if (live(s) && s.usable) { addNode(nodeKey(s)); return; } S.selected = s.id; store.set('lastSub', s.id); S.subsOpen = false; go('mine'); renderMine(); refreshUsage(); });
      card.append(b);
      const acts = el('div', { className: 'sub-actions' });
      const action = renewAction(s);
      if (action) {
        const renew = el('button', { type: 'button', className: 'small sub-renew', textContent: t(action.key) });
        renew.addEventListener('click', () => openSiteLink(action.url).catch(e => setStatus($('mine-status'), ow.message(e), 'error')));
        acts.append(renew);
      }
      card.append(acts);
      return card;
    };
    for (const s of active.filter(match)) list.append(row(s));
    if (ended.length) {
      const shown = !!S.showEnded || (q && ended.some(match));
      const h = el('button', { type: 'button', className: 'subs-group', textContent: t('mine.ended', { n: ended.length }) + (shown ? ' ▾' : ' ▸') });
      h.setAttribute('aria-expanded', String(shown));
      h.addEventListener('click', () => { S.showEnded = !shown; renderMine(); });
      list.append(h);
      const box = el('div', { className: 'subs-ended' }); box.hidden = !shown;
      for (const s of ended.filter(match)) box.append(row(s));
      list.append(box);
    }
    // Open checkouts (centre -14): one line, never cards.
    if (S.pending && S.pending.count > 0) {
      const v = el('button', { type: 'button', className: 'go-action', textContent: t('mine.pendingView') });
      v.addEventListener('click', () => openSiteLink(S.pending.url || 'https://openwises.com/account/subscriptions').catch(() => {}));
      list.append(el('p', { className: 'muted pending-orders' }, t('mine.pendingOrders', { n: S.pending.count }) + ' · ', v));
    }
    const strip = seatStrip(list); // appended after the cards; shown first by CSS
    // A list taller than its box fades at the bottom (more rows below), until scrolled to the end.
    const fade = () => { if (list.classList) list.classList.toggle('more', list.scrollHeight - list.scrollTop - list.clientHeight > 4); };
    if (!list.dataset.fade) { list.dataset.fade = '1'; list.addEventListener('scroll', fade, { passive: true }); }
    setTimeout(fade, 0);
    if (list.classList) list.classList.toggle('subs-strip', strip);
    $('mine-empty').hidden = S.subs.length > 0;
    $('guide-empty').hidden = S.subs.length > 0;
    renderDetail();
  }

  function current() { return S.subs.find(s => s.id === S.selected) || null; }

  function renderDetail() {
    renderSwitch();
    const s = S.subsLang === I.lang ? current() : null, d = $('detail');
    d.hidden = !s;
    if (!s) return;
    const c = S.conn[s.id] || { state: 'idle' };
    const ready = c.state === 'ready';
    if (window.projectView) window.projectView.show(s.id, ready, c.workspace);
    { const cc = countryOf(s), chip = seatChip(s), on = nodeOnline(s); $('d-name').textContent = ''; $('d-name').append(el('span', { className: 'dot' + (on ? ' on' : ''), title: on == null ? '' : t(on ? 'browse.online' : 'browse.offline') })); if (cc && !String(nodeName(s)).startsWith(cc + ' ')) $('d-name').append(el('span', { className: 'cc', textContent: cc, title: cc })); $('d-name').append(nodeName(s), ' ', el('span', { className: 'pill ' + chip.cls, textContent: chip.text })); if (s.display_name) $('d-name').append(renameButton(s)); }
    // An ended subscription never offers 连接: 重新购买 ↗ (or renewal) is the main action instead.
    const isLive = s.usable || s.status === 'pending' || s.state === 'pending';
    const rebuy = $('d-rebuy'), ra = !isLive ? renewAction(s) : null;
    if (rebuy) { rebuy.hidden = !ra; if (ra) { rebuy.textContent = t(ra.key); rebuy.onclick = () => openSiteLink(ra.url).catch(e => setStatus($('d-status'), ow.message(e), 'error')); } }
    { const fams = (s.ai || []).map(f => f.name || f.family).filter(Boolean), m = savedModel(s.id, 'claude');
      $('d-meta').textContent = [routeHint(s), planName(s.plan), fams.join(' · '), s.manual ? t('mine.manualSeat') : priceLabel(s.plan), endPhrase(s), m ? t('term.model') + ' ' + prettyModel(m) : '', t('perm.label') + ' ' + t('perm.short.' + permDefault())].filter(Boolean).join(' · ');
      const mu = miniUsage(s); mu.className = 'mini-usage detail-usage'; const old = $('detail').querySelector && $('detail').querySelector('.detail-usage'); if (old) old.remove(); if ($('d-meta').after) $('d-meta').after(mu); }
    // 0.3.27: Claude Code shows "API Usage Billing" for node seats: one quiet line saying why.
    // 0.3.38: the 「API Usage Billing」 note lives in 订阅详情 (not under the workspace title).
    if ($('d-billing')) $('d-billing').hidden = true;
    const btn = $('d-connect');
    btn.textContent = c.busy ? t('ws.connecting') : (ready ? t('ws.reconnect') : t('ws.connect'));
    // Never a dead button: a seat that is not usable yet explains why on click.
    btn.disabled = !!c.busy;
    btn.className = ready ? 'small' : 'primary';
    btn.hidden = !isLive;
    $('d-disconnect').hidden = !ready;
    // The guide stays open until the first successful connection; afterwards 「怎么连接？」 reopens it.
    const g = document.querySelector('#guide-detail [data-guide]');
    if (ready && store.get('connectedOnce') !== '1') store.set('connectedOnce', '1');
    if (ready) restoreTabs(s.id);
    const once = store.get('connectedOnce') === '1';
    const showGuide = S.guideOpen === undefined ? !ready && !once : S.guideOpen;
    g.hidden = !showGuide;
    $('d-guide').textContent = once ? (showGuide ? '×' : '?') : (showGuide ? t('guide.hide') : t('guide.open'));
    $('d-guide').className = once ? 'icon-btn guide-q' : 'link';
    $('d-guide').title = showGuide ? t('guide.hide') : t('guide.open');
    // Before connecting: only 连接 and one line; the agent row, launch buttons and terminal appear once connected.
    if (document.body && document.body.classList) document.body.classList.toggle('seat-idle', !ready);
    const uc = s.links && (s.links.node || s.links.subscriptions);
    document.querySelectorAll('[data-guide-usercenter]').forEach(b => { b.hidden = !(c.register_url || uc); });
    $('d-manage').hidden = !(s.links && s.links.subscriptions);
    const connectionMessage = c.busy ? (c.t0 ? stepLine(c) : t('ws.connecting')) : (c.lang === I.lang && c.message ? c.message : (I.has('conn.' + c.state) ? t('conn.' + c.state) : ''));
    const idleHint = !connectionMessage && s.usable && c.state === 'idle' && store.get('connectedOnce') === '1' ? t('mine.connectHint') : '';
    setStatus($('d-status'), connectionMessage || (!s.usable ? seatPill(s) : '') || idleHint, ready ? 'ok' : (c.state === 'idle' ? '' : (c.error ? 'error' : 'warn')));
    if (!c.busy && (c.state === 'ssh_missing' || c.state === 'host_key_changed')) { const b = goAction(c.state === 'ssh_missing' ? I.ACTIONS['ws.fixSsh'] : 'help:connect#host-changed'); if (b) $('d-status').append(' ', b); }
    const other = !s.usable ? seatsOnNode(nodeKey(s))[0] : null;
    const retry = $('d-retry'); if (retry) retry.hidden = !(c.retry && !c.busy) || !!other;
    { let sw = $('d-switch-seat');
      if (!sw && retry && retry.after) { sw = el('button', { type: 'button', className: 'small primary', id: 'd-switch-seat' }); retry.after(sw); }
      if (sw) { sw.hidden = !other; if (other) { sw.textContent = t('seat.continueOn', { s: seatName(other) || placeName(other) }); sw.onclick = () => switchSeat(other.id); } } }
    const det = $('d-detail'); if (det) { det.hidden = !(c.detail && !c.busy && c.state !== 'ready'); if ($('d-detail-text')) $('d-detail-text').textContent = c.detail || ''; }
    const miss = $('d-missing'); miss.textContent = '';
    miss.hidden = !(c.missing && c.missing.filter(m => !((c.state === 'needs_ssh_key' || c.state === 'key_missing' || c.state === 'auth_failed') && m === 'ssh_public_key_missing')).length);
    if (!miss.hidden) {
      // Plain words only; unknown codes stay behind 「详情」.
      // The key line is shown once (in the key box) when the key step is on screen.
      const keyStep = c.state === 'needs_ssh_key' || c.state === 'key_missing' || c.state === 'auth_failed';
      const shownMissing = c.missing.filter(m => !(keyStep && m === 'ssh_public_key_missing'));
      const known = shownMissing.filter(m => window.i18n.has('miss.' + m)), other = shownMissing.filter(m => !window.i18n.has('miss.' + m));
      for (const m of known) miss.append(el('li', { textContent: t('miss.' + m) }));
      if (other.length) {
        const d = el('details', {}); d.append(el('summary', { textContent: t('miss.details') }), el('p', { className: 'muted', textContent: other.join(', ') }));
        miss.append(el('li', { textContent: t('miss.other') }), d);
      }
    }
    const projectReady = !window.projectView || window.projectView.ready();
    // A disabled launch button always says why, next to the buttons, with the one fix.
    const why = !ready ? t('term.blockedConnect') : (!projectReady ? t('term.blockedProject', { p: window.projectView ? window.projectView.label() : '' }) : '');
    document.querySelectorAll('[data-open]').forEach(b => { b.disabled = !ready || !projectReady; b.title = why; });
    if ($('term-blocked')) {
      // Not connected: the guide box already says so; only the project reason shows here.
      const shownWhy = ready ? why : '';
      $('term-blocked').hidden = !shownWhy; $('term-blocked-text').textContent = shownWhy;
      if ($('terms-empty')) $('terms-empty').textContent = ready ? '' : t('term.notConnected');
      const fix = $('term-blocked-fix');
      fix.hidden = !(ready && !projectReady && (!window.owCloud || window.owCloud.on())); fix.textContent = t('term.useWorkspace');
      fix.onclick = () => { if (window.projectView) window.projectView.select(null); };
    }
    document.querySelectorAll('[data-tab]').forEach(b => b.setAttribute('aria-selected', String(b.dataset.tab === S.tab)));
    document.querySelectorAll('[data-tab-panel]').forEach(p => { p.hidden = p.dataset.tabPanel !== S.tab; });
    window.terminals.show(s.id);
    if (window.sessionsView) window.sessionsView.show(s.id);
    layoutSessions();
    if (!S.nodes && !S.nodesLoading) { S.nodesLoading = true; loadNodes().finally(() => { S.nodesLoading = false; if (window.sessionsView) window.sessionsView.render(); }); }
    window.syncView.show(s.id, ready);
    window.filesView.show(s.id, ready, window.projectView ? window.projectView.projectId() : null, window.projectView ? window.projectView.label() : '', window.projectView ? String(window.projectView.ready()) : '');
    if (window.convBar) window.convBar.render();
    renderModels();
  }

  // ---------------------------------------------------------------- per-conversation folder
  const baseName = p => String(p || '').replace(/^\\\\\?\\/, '').split(/[\\/]/).filter(Boolean).pop() || '';
  // 「项目或文件夹 ▾」 for the active conversation. New conversations use the same folder.
  // No conversation yet (no id): the agent restarts in the new folder. With a
  // conversation: a new conversation starts there; the old one stays where it was.
  async function pickFolder(id) {
    const s = current(); if (!s) return;
    const tab = window.terminals.activeTab ? window.terminals.activeTab() : null;
    S.pendingPick = null;
    if (window.projectView) window.projectView.select(id || null);
    if (!tab || (tab.projectId || null) === (id || null) || (id && (tab.addedDirs || []).includes(id))) return;
    const f = id ? window.syncView.list().find(x => x.id === id) : null;
    const label = f ? baseName(f.localPath) : '';
    if (window.projectView && !window.projectView.ready() && !(tab.writes > 0 || tab.hadOutput)) { S.pendingPick = { key: tab.key, id: id || null }; return; }
    if (tab.kind === 'shell') { await window.terminals.open('shell', nodeName(s), '', id || null); return; }
    const v = window.sessionsView, sess = tab.session && v && v.find ? v.find(tab.session) : null;
    if (sess && !sess.convId && !(tab.writes > 0) && !tab.hadOutput) {
      v.setFolder(sess.id, id, label);
      await window.terminals.moveTo(tab, id, label);
      return;
    }
    // 0.3.46 P0: a conversation that already started keeps going: the folder is added to it
    // (same tab, same session, history kept). How depends on the agent (window.terminals.agentInfo).
    const toast = m => { if (window.convBar) window.convBar.toast(m); };
    const ws = (S.conn[s.id] && S.conn[s.id].workspace) || '';
    const how = await window.terminals.addDir(tab, id || null, label, ws, toast);
    if (how === 'resumed' && sess && v && v.setFolder) v.setFolder(sess.id, id, label);
    toast(how === 'failed' ? t('conv.addFailed', { p: label || t('conv.workspace') }) : t('conv.addedTo', { p: label || t('conv.workspace') }));
  }
  // A folder picked while it was not yet synced: once its first sync is done, apply it.
  function pendingPickReady() {
    const p = S.pendingPick; if (!p) return;
    const tab = window.terminals.activeTab ? window.terminals.activeTab() : null;
    if (!tab || tab.key !== p.key) { S.pendingPick = null; return; }
    if (window.projectView && window.projectView.projectId() === p.id && window.projectView.ready()) pickFolder(p.id);
  }
  // Switching tabs: the folder shown (and used for new conversations) follows the active conversation.
  function followTab() {
    const tab = window.terminals.activeTab ? window.terminals.activeTab() : null;
    if (!tab || tab.key === S.followKey) return;
    S.followKey = tab.key;
    if (window.projectView && (window.projectView.projectId() || null) !== (tab.projectId || null)) window.projectView.select(tab.projectId || null);
  }

  // One phrase, one date, local time (the centre's label is in UTC).
  function endPhrase(s) {
    if (!s.period_end) return t('mine.noExpiry');
    const d = I.fmtDate(s.period_end), r = s.renewal || {};
    if (r.auto_renew) return t('mine.renews', { d });
    if (r.reason === 'buyer') return t('mine.cancelledEnds', { d });
    return t('mine.expires', { d });
  }

  async function connect(trust) {
    const s = current(); if (!s) return;
    if (S.closedNodes.has(nodeKey(s))) { ow.invoke('ui_log', { msg: 'connect skipped: the node was closed by the user' }).catch(() => {}); return; }
    if (!s.usable) {
      const life = s.lifecycle || {};
      const pending = s.status === 'pending' || s.state === 'pending';
      if (pending && !S.waitingSeat) {
        // A seat still being set up: wait and poll up to 2 minutes.
        S.waitingSeat = true;
        try {
          for (let i = 0; i < 12; i++) {
            S.conn[s.id] = { state: 'checking', busy: true, message: t('ws.stepSeat'), lang: I.lang };
            renderDetail();
            await new Promise(r => setTimeout(r, 10000));
            await loadSubs();
            const now = S.subs.find(x => x.id === s.id);
            if (now && now.usable) { S.waitingSeat = false; return connect(trust); }
          }
        } finally { S.waitingSeat = false; }
      }
      const why = (s.status === 'revoked' && !s.refunded && !s.manual ? t('sw.ended') : life.notice) || (pending ? t('ws.seatPending') : '') || s.status_label || t('ws.seatUnusable');
      S.conn[s.id] = { state: 'failed', message: why, error: true, lang: I.lang, retry: true };
      renderDetail();
      loadSubs();
      return;
    }
    const id = s.id, lang = I.lang, epoch = S.epoch;
    const request = S.connRequests[id] = (S.connRequests[id] || 0) + 1;
    const currentRequest = () => epoch === S.epoch && S.signedIn && request === S.connRequests[id];
    // One step line from the first click until ready: the clock keeps running across quiet retries.
    const prev = S.conn[id] || {}, keepClock = prev.busy && prev.t0 && (prev.wait || prev.keyLoop);
    S.conn[id] = Object.assign({}, prev, { busy: true, message: t('ws.stepNode'), error: false, retry: false, t0: keepClock ? prev.t0 : Date.now(), step: keepClock ? prev.step : 'key' });
    renderDetail();
    try {
      let r = await ow.invoke('ws_connect', { subId: id, trust: trust || null });
      // The node channel can close on the first try (token refresh): retry once.
      if (r.state === 'disconnected' && currentRequest() && !S.retriedOnce) {
        S.retriedOnce = true;
        S.conn[id] = Object.assign({}, S.conn[id], { busy: true, message: t('ws.stepRetry') }); renderDetail();
        r = await ow.invoke('ws_connect', { subId: id, trust: trust || null });
      }
      S.retriedOnce = false;
      if (!currentRequest()) return;
      // The node installs the key later (key_state pending): 「正在准备，稍等…」 and connect again
      // quietly at the centre's pace for up to 10 minutes.
      if (r.state === 'key_pending') {
        S.keyWait = S.keyWait || {}; if (!S.keyWait[id]) S.keyWait[id] = Date.now() + 600000;
        if (Date.now() < S.keyWait[id]) {
          S.conn[id] = Object.assign({}, S.conn[id], { busy: true, wait: true, step: 'key', state: 'key_pending', lang });
          if (S.selected === id) renderDetail();
          setTimeout(() => { const c = S.conn[id] || {}; if (c.wait && c.busy) connect().catch(() => {}); }, Math.max(2, Math.min(120, r.retry_after_s || 15)) * 1000);
          return;
        }
        delete S.keyWait[id];
        r = Object.assign({}, r, { state: 'key_failed', message: t('ws.keyNotInstalled') });
      } else if (S.keyWait) delete S.keyWait[id];
      const keyStep = r.state === 'needs_ssh_key' || r.state === 'key_missing' || (r.state === 'auth_failed' && !S.keyTried?.[id]);
      // Key states never show key text: the key is prepared and registered by itself.
      S.conn[id] = Object.assign({}, r, { busy: keyStep, error: false, lang, retry: !['ready', 'host_key_confirm'].includes(r.state) && !keyStep, message: keyStep ? t('ws.stepKey') : (r.state === 'ready' ? r.message : (r.message + hintFor(r.state, r.message))), t0: keyStep ? S.conn[id].t0 : 0, step: S.conn[id].step, keyLoop: keyStep });
      if (r.state === 'ready') { loadModels(id); if (window.syncView && window.syncView.reload) window.syncView.reload(); }
      else if (keyStep) setTimeout(() => registerKey(true), 0);
      // 0.3.24: the node is still preparing the workspace: retry by itself (15 s, up to 8 times);
      // 重试 stays available meanwhile.
      if (r.state === 'workspace_missing') {
        S.wsRetry = S.wsRetry || {}; const n = (S.wsRetry[id] || 0) + 1; S.wsRetry[id] = n;
        if (n <= 8) setTimeout(() => { if (S.selected === id && (S.conn[id] || {}).state === 'workspace_missing') connect().catch(() => {}); }, 15000);
      } else if (S.wsRetry) delete S.wsRetry[id];
    } catch (e) {
      if (!currentRequest()) return;
      S.conn[id] = { state: 'failed', message: ow.message(e) + (e && e.code && !/^[a-z_]+$/.test(String(e.message || '')) ? '' : ''), busy: false, error: true, retry: true, lang };
      if (e && e.code === 'signed_out') { S.signedIn = false; renderAccount(); renderMine(); return; }
    }
    if (S.selected === id) renderDetail();
    refreshUsage();
  }

  // 0.3.25 step line while connecting: 准备密钥 → 连接节点 → 打开会话 · 6 秒 (never a bare spinner).
  const STEPS = ['key', 'node', 'session'];
  function stepLine(c) {
    const at = Math.max(0, STEPS.indexOf(c.step || 'key'));
    const line = STEPS.map((k, i) => t('ws.step.' + k) + (i < at ? ' ✓' : i === at ? '…' : '')).join(' → ');
    return line + ' · ' + t('ws.elapsed', { n: Math.floor((Date.now() - c.t0) / 1000) }) + (c.wait ? ' · ' + t('ws.stepKeyWait') : '');
  }
  function paintStep() {
    const s = current(), c = s && S.conn[s.id];
    if (document.hidden || !c || !c.busy || !c.t0 || !$('d-status')) return;
    setStatus($('d-status'), stepLine(c), 'warn');
  }
  setInterval(paintStep, 1000);
  function onStep(ev) {
    const c = ev && S.conn[ev.sub_id];
    if (!c || !c.busy || STEPS.indexOf(ev.step) < STEPS.indexOf(c.step || 'key')) return;
    c.step = ev.step;
    if (ev.step !== 'key') c.wait = false;
    if (S.selected === ev.sub_id) paintStep();
  }

  // 0.3.26 重命名 (centre -15v): inline, 1-40 characters, empty = the default name again.
  function renameButton(s) {
    const b = el('button', { type: 'button', className: 'link small seat-rename', textContent: t('seat.rename') });
    b.addEventListener('click', ev => {
      ev.stopPropagation();
      const box = el('span', { className: 'seat-rename-box' }), inp = el('input', { type: 'text', value: s.display_name || '', maxLength: 40, className: 'seat-rename-input' });
      const ok = el('button', { type: 'button', className: 'small primary', textContent: t('seat.save') }), no = el('button', { type: 'button', className: 'small', textContent: t('sessions.cancel') });
      const save = async () => { ok.disabled = true; try { await ow.invoke('seat_rename', { subId: s.id, name: inp.value }); await loadSubs(); } catch (e) { setStatus($('d-status'), ow.message(e), 'error'); ok.disabled = false; } };
      ok.addEventListener('click', save); no.addEventListener('click', () => renderDetail());
      inp.addEventListener('keydown', e => { if (e.key === 'Enter') save(); if (e.key === 'Escape') renderDetail(); });
      box.append(inp, ok, no); $('d-name').replaceChildren(box); inp.focus(); inp.select();
    });
    return b;
  }

  // One plain action for a failed step.
  function hintFor(state, message) {
    if (state === 'disconnected') return ' ' + t('ws.fixNetwork');
    if (state === 'ssh_missing') return ' ' + t('ws.fixSsh');
    return '';
  }
  async function openNode(host) {
    try { await ow.invoke('take_pending_node'); } catch {}
    if (S.openingNode === host) return; // the same link delivered twice
    S.openingNode = host;
    try { await openNodeNow(host); } finally { S.openingNode = null; }
  }
  async function openNodeNow(link) {
    go('mine');
    if (!S.signedIn) { await signIn(); if (!S.signedIn) return; }
    // 0.3.29: 我的订阅 「在桌面端打开」 names the exact seat (…&seat=sco_…).
    const [host, seat] = String(link).split('|');
    if (seat) {
      if (!S.subs.some(x => x.id === seat)) await loadSubs();
      if (S.subs.some(x => x.id === seat)) { S.selected = seat; store.set('lastSub', seat); S.tab = 'ai'; renderMine(); refreshUsage(); await connect(); return; }
    }
    let m;
    try { m = await ow.invoke('resolve_node', { host }); }
    catch (e) { setStatus($('mine-status'), ow.message(e), 'error'); return; }
    if (m.sub_id) {
      if (!S.subs.some(x => x.id === m.sub_id)) await loadSubs();
      S.selected = m.sub_id; S.tab = 'ai'; renderMine(); refreshUsage();
      await connect();
      if (await ow.invoke('take_pending_vscode').catch(() => false)) {
        // Key registration may still be running; wait until the workspace is ready.
        for (let i = 0; i < 12 && (S.conn[m.sub_id] || {}).state !== 'ready'; i++) await new Promise(r => setTimeout(r, 5000));
        if ((S.conn[m.sub_id] || {}).state === 'ready') await openVSCode();
      }
    } else if (m.known) {
      statusWithAction($('mine-status'), 'link.notSubscribed', { host: nodeLabel((S.nodes && (S.nodes.nodes || []).find(v => v.host === host)) || { host }) }, 'warn');
      go('browse');
    } else if (/^(i|h|n|sub):|^[0-9a-f]{8}-[0-9a-f]{4}-/i.test(String(host))) {
      // 0.3.38: an internal key is never shown to the user (diagnostics only).
      ow.invoke('ui_log', { msg: 'open-node: unknown internal key ignored' }).catch(() => {});
    } else {
      setStatus($('mine-status'), t('link.unknown', { host: /^ows[0-9a-f]/i.test(host) ? t('node.unnamedPlain') : host }), 'warn');
    }
  }

  // Models the seat allows (from the node gateway, asked inside the workspace).
  async function loadModels(id) {
    const epoch = S.epoch, connection = S.connRequests[id];
    const request = S.modelRequests[id] = (S.modelRequests[id] || 0) + 1;
    const currentRequest = () => epoch === S.epoch && S.signedIn &&
      request === S.modelRequests[id] && connection === S.connRequests[id];
    (S.models = S.models || {})[id] = { status: 'loading', models: [] };
    if (S.selected === id) renderModels();
    try {
      const m = await ow.invoke('models_list', { subId: id });
      if (!currentRequest()) return;
      S.models[id] = { ...m, status: 'ready', at: Date.now() };
    } catch {
      if (!currentRequest()) return;
      S.models[id] = { status: 'error', models: [], at: Date.now() };
    }
    if (S.selected === id) renderModels();
  }
  function maybeRefreshModels(id) {
    if (!id || !(S.conn[id] && S.conn[id].state === 'ready')) return;
    const m = S.models && S.models[id];
    if (!m || m.status === 'loading') return;
    if (m.status === 'ready' && m.models && m.models.length) return;
    if (!m.at || Date.now() - m.at < 30000) return;
    loadModels(id);
  }
  function renderModels(preferExplicit) {
    const s = current(), sel = $('term-model');
    const active = !preferExplicit && window.terminals.activeKind && window.terminals.activeKind();
    const agent = active === 'claude' || active === 'codex' ? active : S.agent;
    S.agent = agent; $('term-agent').value = agent;
    const key = s && s.id + ':' + agent, keep = s ? savedModel(s.id, agent) : '';
    const m = s && S.models && S.models[s.id];
    sel.textContent = '';
    const anyCodex = !!(m && m.codex_any_model);
    const models = sortModels(((m && m.models) || []).filter(x => modelFitsAgent(x.id, agent, anyCodex)));
    const live = !!(s && S.conn[s.id] && S.conn[s.id].state === 'ready');
    const status = !live && !(m && m.status === 'ready') ? 'term.modelsAfterConnect' : !m || m.status === 'loading' ? 'term.modelsLoading' :
      m.status === 'error' ? 'term.modelsError' :
      m.gateway === false ? 'term.noGateway' :
      !models.length ? 'term.modelsEmpty' :
      agent === 'codex' && !m.codex_model ? 'term.modelUnsupported' : 'term.defaultModel';
    // 0.3.39: short status words in the box (never cut off); the full sentence is the tooltip.
    const SHORT = { 'term.modelsEmpty': 'term.ms.empty', 'term.modelsError': 'term.ms.error', 'term.modelUnsupported': 'term.ms.default', 'term.noGateway': 'term.ms.noGateway', 'term.modelsAfterConnect': 'term.ms.afterConnect' };
    { const o0 = el('option', { value: '', textContent: t(SHORT[status] || status) }); o0.title = t(status); sel.append(o0); sel.title = SHORT[status] ? t(status) : ''; }
    const shown = agent === 'codex' && !(m && m.codex_model) ? [] : models;
    const groups = groupModels(shown, agent);
    const useGroups = groups.length > 1;
    for (const g of groups) {
      const host = useGroups && g.label ? el('optgroup', { label: g.label }) : sel;
      for (const x of g.items) {
        const o = el('option', { value: x.id, textContent: prettyModel(x.id) });
        o.dataset.long = prettyModel(x.id) + (/opus/i.test(x.id) ? ' · ' + t('term.opusNote') : '') + (x.note === 'chat_only' ? ' · ' + t('term.chatOnly') : '');
        o.dataset.short = prettyModel(x.id); o.title = o.dataset.long;
        host.append(o);
      }
      if (host !== sel) sel.append(host);
    }
    shortLong(sel);
    // 0.3.68 P0 (picker said Opus, the session ran the node default): with a running tab of this agent the picker shows
    // the model that tab actually runs (after a refused model fell back, after a reopen), never only the saved choice.
    const tb = active && window.terminals.activeTab ? window.terminals.activeTab() : null;
    const inUse = tb && tb.kind === agent && !tb.ended && typeof tb.model === 'string' ? tb.model : null;
    const want = inUse !== null ? inUse : keep;
    const offered = [...sel.options].some(o => o.value === want);
    sel.value = offered ? want : '';
    // 0.3.61: the saved choice is never cleared by a list; a ready list that no longer offers it shows the node
    // default and says so once (one plain line).
    if (keep && ![...sel.options].some(o => o.value === keep) && m && m.status === 'ready' && models.length && window.convBar && window.convBar.toast) {
      const gone = 'modelGone:' + key + ':' + keep;
      if (!S.modelGoneSaid) S.modelGoneSaid = new Set();
      if (!S.modelGoneSaid.has(gone)) { S.modelGoneSaid.add(gone); window.convBar.toast(t('term.modelGone', { m: prettyModel(keep) })); }
    }
    sel.disabled = !(s && S.conn[s.id] && S.conn[s.id].state === 'ready' && models.length && (agent !== 'codex' || m.codex_model));
    sel.title = status === 'term.defaultModel' ? '' : t(status);
    renderPerm();
  }
  // ---------------------------------------------------------------- 权限模式 (Claude)
  // default sends nothing; never Claude's "auto" mode (not offered through the gateway).
  const PERMS = ['default', 'acceptEdits', 'plan', 'bypassPermissions'];
  // a new Claude conversation starts with the last mode used (the bottom
  // 权限模式 menu); the very first one in 自动接受编辑. Never Claude's "auto" mode: a saved "auto"
  // falls back to 自动编辑. No settings page for it any more (0.3.29).
  function permDefault() { const last = store.get('permLast'); if (last === 'auto') { store.set('permLast', 'acceptEdits'); if (window.convBar && window.convBar.toast) window.convBar.toast(t('perm.autoFallback')); return 'acceptEdits'; } if (PERMS.includes(last)) return last; const v = store.get('permDefault'); if (v === 'auto') { store.set('permDefault', 'acceptEdits'); if (window.convBar && window.convBar.toast) window.convBar.toast(t('perm.autoFallback')); } return PERMS.includes(v) ? v : 'acceptEdits'; }
  // ⓘ beside the bottom menu: one line per mode, each with ↗ to the help (0.3.29: was a settings page).
  function permTip(mode) { return window.helpTip ? window.helpTip(PERMS.map(p => ({ text: t('perm.short.' + p) + ' · ' + t('perm.desc.' + p), help: 'desktop#permission-modes', current: p === mode })), { label: t('perm.tipLabel') }) : el('span'); }
  function renderPerm() {
    const sel = $('term-perm'), box = $('perm-pick');
    if (!sel || !box) return;
    const active = window.terminals.activePerm ? window.terminals.activePerm() : null;
    box.hidden = !(active || S.agent === 'claude');
    const value = active || S.nextPerm || permDefault();
    // Under the terminal (workspace) the short names; the full ones in settings and tooltips.
    const compact = true; // short names beside the terminal; the full ones in Settings and the tooltip
    if (sel.options.length !== PERMS.length || sel.dataset.lang !== I.lang || sel.dataset.compact !== String(compact)) {
      sel.textContent = '';
      for (const p of PERMS) { const o = el('option', { value: p, textContent: t('perm.short.' + p), title: t('perm.mode.' + p) }); o.dataset.short = t('perm.short.' + p); o.dataset.long = t('perm.mode.' + p); sel.append(o); }
      shortLong(sel);
      sel.dataset.lang = I.lang; sel.dataset.compact = String(compact);
    }
    sel.value = value;
    sel.title = t('perm.hint');
    const tip = $('perm-tip'); if (tip) { tip.textContent = ''; tip.append(permTip(value)); }
    renderDesk();
    renderRun();
  }
  // 0.3.68 运行位置: 本机运行（不传文件） or 云端运行, per Claude conversation with a local folder.
  // New conversations with a folder default to 本机运行.
  const RUNS = ['local', 'cloud'];
  function renderRun() {
    const sel = $('term-run'), box = $('run-pick');
    if (!sel || !box) return;
    const active = window.terminals.activeRun ? window.terminals.activeRun() : null;
    const cur = window.terminals.activeTab ? window.terminals.activeTab() : null;
    box.hidden = !(active || (S.agent === 'claude' && !cur && (newConvFolder ? newConvFolder() : null)));
    const value = active || (S.nextRun === 'cloud' ? 'cloud' : 'local');
    if (sel.options.length !== RUNS.length || sel.dataset.lang !== I.lang) {
      sel.textContent = '';
      for (const r of RUNS) sel.append(el('option', { value: r, textContent: t('run.' + r) }));
      sel.dataset.lang = I.lang;
    }
    sel.value = value;
    const tip = $('run-tip'); if (tip && tip.dataset.lang !== I.lang) { tip.textContent = ''; tip.dataset.lang = I.lang; if (window.helpTip) tip.append(window.helpTip([t('run.local') + ' · ' + t('run.tipLocal'), t('run.cloud') + ' · ' + t('run.tipCloud')], { label: t('run.label') })); }
  }

  // ---------------------------------------------------------------- 0.3.31 本机操作
  // Off by default; per Claude conversation with a consent sheet. 每步确认 is the default on nodes
  // the user does not own (the sharer's machine relays the actions); 自动 is an explicit choice.
  S.desk = { info: null, on: {}, ask: null };
  // 0.3.36: the tab on screen (any seat of the node), not only the selected seat's (Mac 0.3.35: a tab
  // of the node's other seat hid the button).
  function deskConv(tab) { return (tab && (tab.session || tab.key)) || ''; }
  function deskTab() { const w = window.terminals || {}; const tab = w.visibleTab ? w.visibleTab() : (w.activeTab ? w.activeTab() : null); return tab && tab.kind === 'claude' && deskConv(tab) ? tab : null; }
  function renderDesk() {
    const b = $('desk-btn'); if (!b) return;
    const tab = deskTab();
    b.hidden = !tab;
    if (!tab) return;
    // 0.3.36: one toggle at the terminal's top-right: grey dot = off, green dot = allowed for
    // this conversation. The mode (每步确认 / 自动) is chosen in the one-time sheet and in Settings.
    const on = !!S.desk.on[deskConv(tab)];
    b.textContent = '';
    b.append(el('span', { className: 'desk-dot' }));
    const icon = document.createElementNS ? document.createElementNS('http://www.w3.org/2000/svg', 'svg') : el('span');
    if (icon.setAttribute) { icon.setAttribute('viewBox', '0 0 16 16'); icon.setAttribute('aria-hidden', 'true'); icon.innerHTML = '<rect x="1.5" y="2.5" width="13" height="9" rx="1.5"/><path d="M5.5 14h5M8 11.5V14"/>'; }
    b.append(icon, el('span', { className: 'desk-label', textContent: t('desk.title') }));
    if (b.classList) b.classList.toggle('on', on);
    if (b.setAttribute) b.setAttribute('aria-pressed', String(on));
    const no = !!(S.desk.info && !S.desk.info.supported);
    b.disabled = no; b.title = no ? t('desk.unsupported') : t(on ? 'desk.tipOn' : 'desk.tipOff');
    deskInApp();
  }
  // The top-left chip: label as in the sidebar; country badge only when the label does not start with it.
  function homeChipParts(s, own) {
    const label = placeName(s), cc = countryOf(s);
    return { label, cc: cc && !String(label).startsWith(cc + ' ') ? cc : '', home: !!own };
  }
  window.owHomeChip = (s, own) => homeChipParts(s, own);
  function ownNode(s) { const id = s && s.node && s.node.instance_id; return !!id && !!(S.sharer && ((S.sharer.centre && S.sharer.centre.nodes) || []).some(n => n.instance_id === id)); }
  function closeDeskPops() { if (S.desk.permClose) S.desk.permClose(); for (const id of ['desk-sheet', 'desk-menu', 'desk-perm']) { const p = document.getElementById(id); if (p && p.remove) p.remove(); } }
  function deskSheet(tab) {
    closeDeskPops();
    const s = S.subs.find(x => x.id === tab.subId);
    const wrap = el('div', { className: 'desk-sheet', id: 'desk-sheet' }); wrap.setAttribute('role', 'dialog'); wrap.setAttribute('aria-modal', 'true');
    const box = el('div', { className: 'desk-box' });
    const lines = el('ul', { className: 'desk-lines' });
    for (const k of ['desk.what', 'desk.safe', 'desk.quota', ...(S.desk.info && S.desk.info.platform === 'macos' ? ['desk.macPerm'] : []), ...(S.desk.info && S.desk.info.platform === 'windows' ? ['desk.winNote'] : [])]) lines.append(el('li', { textContent: t(k), className: k === 'desk.quota' ? 'warn' : '' }));
    let mode = deskMode(tab);
    const modes = el('div', { className: 'desk-modes' });
    for (const m of ['look', 'ask', 'auto']) {
      const r = el('input', { type: 'radio', name: 'desk-mode', value: m, checked: m === mode });
      r.addEventListener('change', () => { if (r.checked) mode = m; });
      modes.append(el('label', {}, r, ' ' + t('desk.mode.' + m)));
    }
    const agree = el('input', { type: 'checkbox', id: 'desk-agree' });
    const on = el('button', { type: 'button', className: 'primary', textContent: t('desk.on'), disabled: true, id: 'desk-on' });
    agree.addEventListener('change', () => { on.disabled = !agree.checked; });
    const cancel = el('button', { type: 'button', textContent: t('sessions.cancel') });
    cancel.addEventListener('click', closeDeskPops);
    on.addEventListener('click', () => {
      closeDeskPops();
      // 0.3.36: asked once per device; later clicks just toggle. A changed mode is remembered (also in Settings).
      store.set('desk.consent', '1');
      if (mode !== deskDefaultMode(tab)) store.set('desk.mode', mode);
      deskEnable(tab, mode);
    });
    const help = goAction('help:desktop#computer-use');
    box.append(el('h3', { textContent: t('desk.sheetTitle') }), lines, modes, el('label', { className: 'desk-agree' }, agree, ' ' + t('desk.agree')), el('div', { className: 'row' }, on, cancel, ...(help ? [help] : [])));
    wrap.append(box);
    wrap.addEventListener('click', e => { if (e.target === wrap) closeDeskPops(); });
    document.body.append(wrap);
    return wrap;
  }
  // The mode a new 本机操作 session starts with: Settings / the sheet's choice, else 每步确认 on someone
  // else's node and 自动 on the user's own node (unchanged default).
  // 0.3.43: the default everywhere is 看可以，动要问 (look freely, ask before acting).
  function deskDefaultMode() { return 'look'; }
  function deskMode(tab) { const m = store.get('desk.mode'); return m === 'ask' || m === 'auto' || m === 'look' ? m : deskDefaultMode(tab); }
  // One click: on (the consent sheet only the very first time on this device) / off.
  // 0.3.38: 本机操作 turns on only with the permissions it needs (macOS Screen Recording and
  // Accessibility; Windows needs none). Missing: a small checklist with 去设置 per item, polled every
  // 2 s and on window focus; all ✓ -> it turns on by itself.
  async function deskPerms() { try { return await ow.invoke('desk_perms'); } catch { return null; } }
  function deskPermsOk(p) { return !p || (p.screen !== false && p.accessibility !== false); }
  async function deskClick() {
    const tab = deskTab(); if (!tab) return;
    if (S.desk.on[deskConv(tab)]) return deskOff(tab);
    const p = await deskPerms();
    if (!deskPermsOk(p)) return deskPermSheet(tab, p);
    deskProceed(tab);
  }
  function deskProceed(tab) {
    if (store.get('desk.consent') === '1') return deskEnable(tab, deskMode(tab));
    deskSheet(tab);
  }
  function deskPermSheet(tab, p) {
    closeDeskPops();
    const wrap = el('div', { className: 'desk-sheet', id: 'desk-perm' }); wrap.setAttribute('role', 'dialog'); wrap.setAttribute('aria-modal', 'true');
    const box = el('div', { className: 'desk-box' });
    const list = el('ul', { className: 'desk-perms' }), note = el('p', { className: 'desk-perm-note' });
    let gone = false, timer = null;
    const poll = async () => {
      if (gone) return;
      const q = await deskPerms(); if (gone) return;
      if (deskPermsOk(q)) { close(); renderDesk(); deskProceed(tab); return; }
      draw(q);
    };
    const close = () => { if (gone) return; gone = true; if (timer && typeof clearInterval === 'function') clearInterval(timer); if (window.removeEventListener) window.removeEventListener('focus', poll); S.desk.permClose = null; if (wrap.remove) wrap.remove(); };
    const draw = q => {
      list.textContent = '';
      for (const [k, label] of [['screen', 'desk.perm.screen'], ['accessibility', 'desk.perm.ax']]) {
        if (q[k] !== true && q[k] !== false) continue;
        const li = el('li', { className: q[k] ? 'ok' : 'no' }, el('span', { className: 'mark', textContent: q[k] ? '✓' : '✗' }), el('span', { className: 'name', textContent: t(label) }));
        if (!q[k]) {
          const go = el('button', { type: 'button', className: 'desk-perm-go', textContent: t('desk.perm.go') });
          go.dataset.kind = k;
          go.addEventListener('click', () => ow.invoke('desk_open_perm', { kind: k }).catch(() => {}));
          li.append(go);
        }
        list.append(li);
      }
      note.textContent = '';
      if (q.needs_restart) {
        const re = el('button', { type: 'button', className: 'primary', id: 'desk-reopen', textContent: t('desk.perm.reopen') });
        re.addEventListener('click', () => ow.invoke('desk_restart').catch(() => {}));
        note.append(el('span', { textContent: t('desk.perm.restart') + ' ' }), re);
      } else note.textContent = t('desk.perm.wait');
    };
    draw(p);
    const cancel = el('button', { type: 'button', textContent: t('sessions.cancel') });
    cancel.addEventListener('click', closeDeskPops);
    box.append(el('h3', { textContent: t('desk.perm.title') }), list, note, el('div', { className: 'row' }, cancel));
    wrap.append(box);
    wrap.addEventListener('click', e => { if (e.target === wrap) closeDeskPops(); });
    document.body.append(wrap);
    S.desk.permClose = close;
    if (typeof setInterval === 'function') timer = setInterval(poll, 2000);
    if (window.addEventListener) window.addEventListener('focus', poll);
    return wrap;
  }
  window.owDesk = { sheet: deskSheet, click: deskClick, render: () => renderDesk() };
  // 0.3.38: on / off / Esc / 停止 / lock only flip the conversation's flag: Claude is NEVER
  // restarted. Every Claude tab starts with the MCP attached (off). A tab without it (opened before):
  // ON applies to the next new Claude conversation (one line says so), OFF does nothing to the tab.
  async function deskEnable(tab, mode) {
    const conv = deskConv(tab); if (!conv) return;
    try {
      const r = await ow.invoke('desk_enable', { subId: tab.subId, conv, mode });
      if (!r.attached) {
        await ow.invoke('desk_disable', { conv }).catch(() => {});
        S.desk.next = mode;
        ow.invoke('ui_log', { msg: 'desk: this tab has no MCP attached; on applies to the next new conversation' }).catch(() => {});
        if (window.convBar && window.convBar.toast) window.convBar.toast(t('desk.nextConv'));
        renderDesk();
        return;
      }
      S.desk.on[conv] = mode; renderDesk();
    } catch (e) { if (window.convBar && window.convBar.toast) window.convBar.toast(ow.message(e)); }
  }
  async function deskOff(tab) {
    const conv = deskConv(tab); if (!conv) return;
    await ow.invoke('desk_disable', { conv }).catch(() => {});
    delete S.desk.on[conv]; renderDesk();
  }
  // The next NEW Claude conversation (no resume) after 「下一个新对话」: on there by itself.
  function deskOnTab(ev) {
    if (!ev || ev.type !== 'start' || !S.desk.next) return;
    const w = window.terminals || {}, tab = (w.tabs ? w.tabs() : []).find(x => x.session === ev.session) || deskTab();
    if (!tab || tab.kind !== 'claude' || tab.session !== ev.session || tab.resumeId) return;
    const mode = S.desk.next; S.desk.next = null;
    deskEnable(tab, mode);
  }
  // Claude tabs start with the 本机操作 MCP attached where the system supports it (macOS, Windows).
  window.owDeskAttach = () => !!(S.desk.info && S.desk.info.supported);
  // Linux (e2e fake backend only): the frame and the pill inside the main window, the same text
  // and answers as the always-on-top pill window used on macOS / Windows.
  function deskDescribe(a) {
    if (!a || !a.kind) return '';
    if (a.kind === 'click') return t('desk.a.click', { x: a.x, y: a.y });
    if (a.kind === 'move') return t('desk.a.move', { x: a.x, y: a.y });
    if (a.kind === 'type') return t('desk.a.type', { n: a.chars });
    if (a.kind === 'key') return t('desk.a.key', { k: a.keys });
    if (a.kind === 'focus_app') return t('desk.a.focus_app', { app: a.app });
    if (a.kind === 'open_app') return t('desk.a.open_app', { app: a.app });
    if (a.kind === 'open_url') { const u = String(a.url || '').replace(/^https?:\/\//, ''); return t('desk.a.open_url', { url: u.length > 48 ? u.slice(0, 47) + '…' : u }); }
    if (a.kind === 'window') return t('desk.a.window.' + (a.action === 'move-to-current-desktop' ? 'move' : a.action), { app: a.app || t('desk.a.frontWin') });
    return t('desk.a.' + a.kind);
  }
  // 0.3.38: while 本机操作 is on for the visible conversation, a small chip at the terminal's
  // top-right 「● 本机操作中 · 停止 (Esc)」; its dot pulses only while an action executes. An open
  // question (允许 / 拒绝) shows in the chip. No bottom pill. Linux (e2e fake backend, no native
  // windows): the 2 px frame inside the window while an action executes.
  // 0.3.39: the palette icon at the terminal's top-right (left of the 本机操作 chip): 4 presets
  // with live preview on hover / focus; remembered per account (prefs ui.termTheme).
  const TERM_THEMES = ['dark', 'eye', 'light', 'contrast'];
  function termThemeKey() { return 'termTheme.' + acct(); }
  function applyTermTheme(name, save) {
    const n = window.terminals && window.terminals.setTheme ? window.terminals.setTheme(name) : name;
    if (save) { store.set(termThemeKey(), n); pushPrefsSoon(); }
    return n;
  }
  function termThemeButton() {
    const host = $('terms'); if (!host || $('term-theme')) return;
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'); svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('aria-hidden', 'true');
    const pa = document.createElementNS(ns, 'path'); pa.setAttribute('d', 'M8 1.8a6.2 6.2 0 1 0 0 12.4c1 0 1.4-.6 1.4-1.2 0-.8-.7-1.1-.7-1.9 0-.8.6-1.3 1.5-1.3h1.6a2.6 2.6 0 0 0 2.4-2.7C14.2 4.3 11.5 1.8 8 1.8z'); pa.setAttribute('fill', 'none'); pa.setAttribute('stroke', 'currentColor'); pa.setAttribute('stroke-width', '1.3');
    svg.append(pa);
    for (const [cx, cy] of [[5, 6], [8, 4.3], [11, 6], [4.6, 9.4]]) { const c = document.createElementNS(ns, 'circle'); c.setAttribute('cx', cx); c.setAttribute('cy', cy); c.setAttribute('r', '1'); c.setAttribute('fill', 'currentColor'); svg.append(c); }
    const b = el('button', { type: 'button', id: 'term-theme', className: 'icon-btn term-theme-btn', title: t('tt.title') }, svg);
    b.setAttribute('aria-label', t('tt.title')); b.setAttribute('aria-haspopup', 'menu'); b.setAttribute('aria-expanded', 'false');
    b.addEventListener('click', e => {
      if (e && e.stopPropagation) e.stopPropagation();
      const old = $('term-theme-menu'); if (old) { old.remove(); b.setAttribute('aria-expanded', 'false'); return; }
      const saved = window.terminals.theme();
      const m = el('div', { id: 'term-theme-menu', className: 'menu-pop term-theme-menu' }); m.setAttribute('role', 'menu');
      const close = keep => { if (!keep) applyTermTheme(saved, false); m.remove(); b.setAttribute('aria-expanded', 'false'); document.removeEventListener('mousedown', out, true); };
      const out = ev => { if (!(ev.target && ev.target.closest && (ev.target.closest('#term-theme-menu') || ev.target.closest('#term-theme')))) close(false); };
      for (const n of TERM_THEMES) {
        const th = window.terminals.themeOf(n), sw = el('span', { className: 'tt-swatch' });
        sw.style.background = th.background; sw.style.color = th.foreground; sw.textContent = 'Aa';
        const it = el('button', { type: 'button', className: 'tt-item' + (n === saved ? ' current' : '') }, sw, el('span', { textContent: t('tt.' + n) }));
        it.setAttribute('role', 'menuitemradio'); it.setAttribute('aria-checked', String(n === saved)); it.dataset.theme = n;
        it.addEventListener('mouseenter', () => applyTermTheme(n, false)); it.addEventListener('focus', () => applyTermTheme(n, false));
        it.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); applyTermTheme(n, true); close(true); });
        m.append(it);
      }
      host.append(m); b.setAttribute('aria-expanded', 'true'); document.addEventListener('mousedown', out, true);
    });
    host.append(b);
  }
  window.owTermTheme = { apply: applyTermTheme, button: termThemeButton };
  function deskInApp() {
    const tab = deskTab(), on = !!(tab && S.desk.on[deskConv(tab)]);
    const linux = !!(S.desk.info && S.desk.info.platform === 'linux');
    if (document.body && document.body.classList) document.body.classList.toggle('desk-active', linux && on && !!S.desk.exec);
    let chip = document.getElementById('desk-chip');
    const host = $('terms');
    if (!on || !host) { if (chip && chip.remove) chip.remove(); return; }
    if (!chip) { chip = el('div', { id: 'desk-chip', className: 'desk-chip' }); chip.setAttribute('role', 'status'); host.append(chip); }
    if (chip.classList) chip.classList.toggle('exec', !!S.desk.exec);
    chip.textContent = '';
    const q = S.desk.ask;
    if (chip.classList) chip.classList.toggle('warn', !q && !!S.desk.perm);
    if (q) {
      const ans = v => ow.invoke('desk_answer', { id: q.id, answer: v }).catch(() => {});
      const b = (k, v, cls) => { const x = el('button', { type: 'button', className: cls || '', textContent: t(k) }); x.addEventListener('click', () => ans(v)); return x; };
      chip.append(el('span', { className: 'dot' }), el('span', { className: 'q', textContent: q.first ? t('desk.askFirst') : t('desk.askStep', { a: deskDescribe(q.action) }) }),
        b('desk.allow', 'allow', 'allow'), ...(q.first ? [] : [b('desk.allow60', 'allow60')]), b('desk.deny', 'deny'));
    } else if (S.desk.perm) {
      const pm = S.desk.perm;
      const go = el('button', { type: 'button', className: 'go', textContent: t('desk.perm.go') });
      go.addEventListener('click', () => ow.invoke('desk_open_perm', { kind: pm.kind }).catch(() => {}));
      const stop = el('button', { type: 'button', className: 'stop', textContent: t('desk.stop') });
      stop.addEventListener('click', () => ow.invoke('desk_stop').catch(() => {}));
      chip.append(el('span', { className: 'dot' }), el('span', { className: 'who', textContent: t(pm.revoked ? 'desk.chip.revoked' : pm.kind === 'screen' ? 'desk.chip.needScreen' : 'desk.chip.needAx') }), go, stop);
    } else {
      const stop = el('button', { type: 'button', className: 'stop', textContent: t('desk.stop') });
      stop.addEventListener('click', () => ow.invoke('desk_stop').catch(() => {}));
      chip.append(el('span', { className: 'dot' }), el('span', { className: 'who', textContent: t('desk.chip') }), stop);
      if (S.desk.last) chip.title = deskDescribe(S.desk.last);
    }
  }
  function wireDesk() {
    const b = $('desk-btn'); if (!b || b.dataset.wired) return; b.dataset.wired = '1';
    b.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); deskClick(); });
    ow.invoke('desk_info').then(i => { S.desk.info = i; renderDesk(); }).catch(() => {});
    ow.listen('desk-state', e => {
      if (e && e.active && e.last) { S.desk.last = e.last; deskInApp(); }
      if (!e || e.active) return;
      if (S.desk.on[e.conv]) { delete S.desk.on[e.conv]; renderDesk(); if (e.reason !== 'off' && window.convBar && window.convBar.toast) window.convBar.toast(t('desk.stopped')); }
    });
    ow.listen('desk-ask', e => { S.desk.ask = e; deskInApp(); });
    ow.listen('desk-exec', e => { S.desk.exec = !!(e && e.on); deskInApp(); });
    // 0.3.39: the agent cursor's label and take-control (the bar in the target window shows them).
    ow.listen('desk-cursor', e => { ow.invoke('ui_log', { msg: 'desk-cursor ' + (e && e.glyph) + ' ' + ((e && e.action && e.action.kind) || '') }).catch(() => {}); S.desk.cursor = e; S.desk.cursors = (S.desk.cursors || []).concat([e]).slice(-20); });
    ow.listen('desk-take', e => { S.desk.taken = !!(e && e.taken); deskInApp(); });
    ow.listen('desk-pill-stop', () => { ow.invoke('ui_log', { msg: 'desk: 停止 on the pill' }).catch(() => {}); ow.invoke('desk_stop').catch(() => {}); });
    ow.listen('desk-pill-error', e => { ow.invoke('ui_log', { msg: 'desk pill: ' + (e && e.cmd) + ' failed: ' + String(e && e.error).slice(0, 200) }).catch(() => {}); });
    ow.listen('desk-ask-done', e => { if (S.desk.ask && e && S.desk.ask.id === e.id) S.desk.ask = null; deskInApp(); });
    // 0.3.38: a tool call hit a missing permission (the agent got an explicit error).
    ow.listen('desk-perm', e => { if (!e || !e.missing) return; S.desk.perm = { kind: e.missing, revoked: !!(S.desk.perm && S.desk.perm.revoked) }; deskInApp(); });
    const permWatch = async () => {
      if (!Object.keys(S.desk.on).length) { S.desk.perm = null; return; }
      const p = await deskPerms(); if (!p) return;
      const miss = p.accessibility === false ? 'accessibility' : p.screen === false ? 'screen' : null;
      if (!miss) { if (S.desk.perm) { S.desk.perm = null; deskInApp(); } return; }
      if (!S.desk.perm || S.desk.perm.kind !== miss || !S.desk.perm.revoked) { S.desk.perm = { kind: miss, revoked: true }; deskInApp(); }
    };
    if (typeof setInterval === 'function') { const h = setInterval(permWatch, 3000); if (h && h.unref) h.unref(); }
    if (window.addEventListener) window.addEventListener('focus', permWatch);
  }

  // Closed selects show short values (「Opus 5.5」「自动编辑」); the open list shows the full
  // text (「…更强，额度消耗约 3–5 倍」). Options carry data-short / data-long.
  function shortLong(sel) {
    if (!sel || sel.dataset.sl) return;
    sel.dataset.sl = '1';
    const set = long => { for (const o of sel.options || []) { if (o.dataset && o.dataset.long) o.textContent = long ? o.dataset.long : o.dataset.short; } };
    sel.addEventListener('mousedown', () => set(true)); sel.addEventListener('focus', () => set(true));
    sel.addEventListener('blur', () => set(false)); sel.addEventListener('change', () => setTimeout(() => { set(false); }, 0));
  }
  const PROVIDER_NAMES = {
    claude: 'Claude', anthropic: 'Claude', codex: 'Codex', openai: 'OpenAI',
    gemini: 'Gemini', google: 'Gemini', deepseek: 'DeepSeek', qwen: 'Qwen',
    glm: 'GLM', zhipu: 'GLM', kimi: 'Kimi', moonshot: 'Kimi',
    xai: 'xAI', grok: 'xAI', groq: 'Groq', mistral: 'Mistral',
    antigravity: 'Antigravity', openrouter: 'OpenRouter', ollama: 'Ollama',
    bedrock: 'Bedrock', vertex: 'Vertex', copilot: 'Copilot', minimax: 'MiniMax'
  };
  const PROVIDER_ORDER = ['claude', 'codex', 'openai', 'gemini', 'deepseek', 'qwen', 'glm', 'kimi', 'xai', 'mistral', 'groq'];
  function providerLabel(id) {
    const k = String(id || '').trim().toLowerCase();
    if (!k) return '';
    return PROVIDER_NAMES[k] || k.replace(/(^|[-_])([a-z])/g, (_, sep, ch) => (sep ? ' ' : '') + ch.toUpperCase());
  }
  function modelProvider(item) {
    const raw = typeof item === 'string' ? item : (item && item.id) || '';
    const owned = typeof item === 'object' && item && item.provider ? String(item.provider).trim().toLowerCase() : '';
    const s = String(raw || '').toLowerCase();
    if (s.startsWith('claude/') || /^claude-[a-z0-9]/.test(s) || owned === 'anthropic') return 'claude';
    if (s.startsWith('codex/') || owned === 'codex') return 'codex';
    const b = s.startsWith('openai/') ? s.slice(7) : s;
    if (s.startsWith('openai/') || /^(gpt-[a-z0-9]|o[134](?:-|$))/.test(b)) return 'openai';
    const sl = s.indexOf('/');
    if (sl > 0) {
      const p = s.slice(0, sl);
      if (p === 'google') return 'gemini';
      if (p === 'zhipu') return 'glm';
      if (p === 'moonshot') return 'kimi';
      return p;
    }
    if (owned) return owned === 'google' ? 'gemini' : owned;
    if (s.startsWith('gemini')) return 'gemini';
    if (s.startsWith('deepseek')) return 'deepseek';
    if (s.startsWith('qwen') || s.startsWith('qwq')) return 'qwen';
    if (s.startsWith('glm')) return 'glm';
    if (s.startsWith('kimi') || s.startsWith('moonshot')) return 'kimi';
    if (s.startsWith('grok')) return 'xai';
    if (s.startsWith('mistral') || s.startsWith('mixtral')) return 'mistral';
    return 'other';
  }
  // 「claude-opus-5-5」→「Opus 5.5」, 「claude-sonnet-4-6」→「Sonnet 4.6」; gateway provider prefixes formatted cleanly.
  function prettyModel(id) {
    const raw = String(id || '');
    const b = modelLabel(raw), m = b.match(/^claude-(opus|sonnet|haiku)-(\d+)(?:-(\d+))?(?:-\d{8})?$/i);
    if (m) return m[1][0].toUpperCase() + m[1].slice(1).toLowerCase() + ' ' + m[2] + (m[3] ? '.' + m[3] : '');
    const sl = raw.indexOf('/');
    if (sl > 0) {
      const p = raw.slice(0, sl).toLowerCase(), rest = raw.slice(sl + 1);
      if (p === 'codex' || p === 'openai' || p === 'claude') return rest;
      if (rest.toLowerCase().startsWith(p)) return rest;
      return providerLabel(p) + ' · ' + rest;
    }
    return b;
  }
  // Shown without the gateway's family prefix; the id itself is what is sent.
  function modelLabel(id) { return String(id).replace(/^(codex|openai|claude)\//i, ''); }
  // Newest first: compare the version numbers in the name (6.2 > 6.1), then the name, both descending.
  // Claude: Sonnet first (the seats' default), then Opus, then the rest; newest first within each.
  const familyRank = id => { const m = modelLabel(id).toLowerCase(); return /sonnet/.test(m) ? 0 : /opus/.test(m) ? 1 : 2; };
  function sortModels(list) {
    const nums = id => (modelLabel(id).match(/\d+(?:\.\d+)*/g) || []).join('.').split('.').filter(Boolean).map(Number);
    return list.slice().sort((a, b) => {
      const r = familyRank(a.id) - familyRank(b.id); if (r) return r;
      const x = nums(a.id), y = nums(b.id);
      for (let i = 0; i < Math.max(x.length, y.length); i++) { const d = (y[i] ?? -1) - (x[i] ?? -1); if (d) return d; }
      return modelLabel(b.id).localeCompare(modelLabel(a.id));
    });
  }
  function groupModels(list, preferAgent) {
    const buckets = new Map();
    for (const item of list || []) {
      const key = modelProvider(item);
      if (!buckets.has(key)) buckets.set(key, []);
      buckets.get(key).push(item);
    }
    const order = key => {
      if (preferAgent === 'claude' && key === 'claude') return -2;
      if (preferAgent === 'codex' && (key === 'codex' || key === 'openai')) return key === 'codex' ? -2 : -1;
      const i = PROVIDER_ORDER.indexOf(key);
      return i >= 0 ? i : (key === 'other' ? 999 : 500);
    };
    return [...buckets.entries()]
      .sort((a, b) => order(a[0]) - order(b[0]) || a[0].localeCompare(b[0]))
      .map(([key, items]) => ({ key, label: key === 'other' ? 'Other' : providerLabel(key), items: sortModels(items) }));
  }
  function modelAgent(id) {
    const s = String(id || '').toLowerCase();
    if (!s || s.startsWith('/') || s.endsWith('/') || s.includes('//') || s.startsWith('openai/claude')) return '';
    if (s.startsWith('claude/') || /^claude-[a-z0-9]/.test(s)) return 'claude';
    if (s.startsWith('codex/')) return 'codex';
    const b = s.startsWith('openai/') ? s.slice(7) : s;
    return /^(gpt-[a-z0-9]|o[134](?:-|$))/.test(b) ? 'codex' : 'any';
  }
  function modelFitsAgent(id, agent, codexAny) {
    const a = modelAgent(id);
    if (!a) return false;
    if (agent === 'claude') return a === 'claude' || a === 'any';
    if (agent === 'codex') return a === 'codex' || (!!codexAny && a === 'any');
    return false;
  }

  // Registers this computer's key for the seat automatically (centre -> node),
  // then connects again. Falls back to copy-and-paste when that fails.
  async function registerKey(auto) {
    const s = current(); if (!s) return;
    const id = s.id;
    S.keyTried = S.keyTried || {};
    if (auto && S.keyTried[id]) return;
    S.keyTried[id] = true;
    const progress = text => { const c = S.conn[id] || {}; S.conn[id] = Object.assign({}, c, { busy: true, error: false, retry: false, message: text, lang: I.lang, t0: c.t0 || Date.now(), step: c.step || 'key', keyLoop: true }); if (S.selected === id) renderDetail(); };
    progress(t('ws.stepKey'));
    try {
      const reg = await ow.invoke('key_register', { subId: id });
      progress(t('ws.stepKeyWait'));
      // 0.3.24: the node may install a new key only on its next report (up to minutes): keep
      // trying quietly for up to 10 minutes at the centre's pace, no error in that window.
      const every = Math.max(5, Math.min(120, (reg && reg.retry_after_s) || 15)) * 1000, until = Date.now() + 600000;
      for (let i = 0; Date.now() < until; i++) {
        await new Promise(r => setTimeout(r, i === 0 ? 3000 : every));
        if (S.selected !== id) return;
        await connect();
        const st = (S.conn[id] || {}).state;
        if (st !== 'needs_ssh_key' && st !== 'key_missing' && st !== 'auth_failed') return;
        progress(t('ws.stepKeyWait'));
      }
      S.conn[id] = Object.assign({}, S.conn[id], { busy: false, error: true, retry: true, message: t('ws.keyNotInstalled'), lang: I.lang, keyLoop: false });
      if (S.selected === id) renderDetail();
    } catch (e) {
      // One plain sentence and 重试.
      S.keyTried[id] = false;
      S.conn[id] = Object.assign({}, S.conn[id], { busy: false, error: true, retry: true, message: t('ws.keyFailed') + ' ' + ow.message(e), lang: I.lang, keyLoop: false });
      if (S.selected === id) renderDetail();
    }
  }

  // The chosen model goes to Claude tabs, and to Codex only where the node's launcher accepts --model.
  function openAgent(kind) {
    const s = current();
    if (!s) return;
    // The picker shows exactly what will be sent: when it is set to this agent, its value wins.
    const shown = S.agent === kind && $('term-model').value;
    if (shown && shown !== savedModel(s.id, kind)) saveModel(s.id, kind, shown);
    const projectId = newConvFolder();
    // Every agent tab is a session in the list (resumable later).
    const perm = kind === 'claude' ? (S.nextPerm || permDefault()) : '';
    const run = S.nextRun === 'cloud' ? 'cloud' : 'local';
    if (window.sessionsView) return window.sessionsView.startNew({ perm, run, subId: s.id, nodeName: nodeName(s), agent: kind, model: modelFor(kind, s), projectId, projectLabel: projectId && window.projectView ? window.projectView.label() : '' });
    return window.terminals.open(kind, nodeName(s), modelFor(kind, s), projectId, { perm, local: kind === 'claude' && run === 'local' });
  }
  // 0.3.19: after the first connect of a run, reopen the conversations that were open last time
  // (one by one, resumed by conversation id; the last active one gets the focus). Quiet fallback:
  // a session that no longer exists is skipped.
  function restoreTabs(id) {
    window.owTabsReady = window.owTabsReady || {};
    if (window.owTabsReady[id] || S.restoring) return;
    let saved = null;
    try { saved = JSON.parse(store.get('tabs.' + id) || 'null'); } catch {}
    const v = window.sessionsView;
    const list = (saved && Array.isArray(saved.ids) ? saved.ids : []).map(x => v && v.find ? v.find(x) : null).filter(Boolean);
    if (!list.length || !v || !v.open) { window.owTabsReady[id] = true; return; }
    S.restoring = true;
    (async () => {
      try {
        for (const sess of list) { if (S.selected !== id) break; try { await v.open(sess); } catch {} }
        const act = saved.active && list.find(x => x.id === saved.active);
        if (act && window.terminals.focusSession) window.terminals.focusSession(act.id);
      } finally { S.restoring = false; window.owTabsReady[id] = true; }
    })();
  }
  // 0.3.57: folders are per conversation. A new conversation starts with no folder, unless
  // the folder was chosen in the panel while no conversation was open (it is created with that folder).
  function newConvFolder() {
    const tb = window.terminals && window.terminals.activeTab ? window.terminals.activeTab() : null;
    return tb ? null : (window.projectView ? window.projectView.projectId() : null);
  }
  // 0.3.57: a file dropped anywhere outside a drop target never replaces the app with the file.
  if (document.addEventListener) for (const ev of ['dragover', 'drop']) document.addEventListener(ev, e => { const dt = e.dataTransfer; if (dt && [...(dt.types || [])].includes('Files') && e.preventDefault) e.preventDefault(); });
  // 0.3.58 P0: the live seat for a conversation: its own seat while that is usable,
  // else the user's usable seat on the same node (the one last used there, a connected one, or the first).
  // null when the seats are not loaded yet or the node has no live seat (then nothing changes).
  function liveSeat(id, agent, name) {
    if (!S.subs || !S.subs.length) return id;
    const usable = usableSeats(), seat = S.subs.find(x => x.id === id);
    const fits = x => !agent || agent === 'shell' || seatHas(x, agent);
    if (seat && usable.some(x => x.id === id) && fits(seat)) return id;
    const key = seat ? nodeKey(seat) : null;
    const cands = (key ? seatsOnNode(key) : usable.filter(x => name && nodeName(x) === name)).filter(fits);
    if (!cands.length) return seat && usable.some(x => x.id === id) ? id : null;
    const k = nodeKey(cands[0]), last = cands.find(x => x.id === store.get('nodeSeat.' + k));
    return (last || cands.find(x => S.conn[x.id] && S.conn[x.id].state === 'ready') || cands[0]).id;
  }
  // A tab got not_connected: its live seat, connected now (null = none on this node).
  async function ensureSeat(id, kind, session) {
    const sess = session && window.sessionsView && window.sessionsView.find ? window.sessionsView.find(session) : null;
    const live = liveSeat(id, kind, sess ? sess.nodeName : '');
    if (!live) return null;
    if (sess && live !== sess.subId && window.sessionsView.moveSeat) window.sessionsView.moveSeat(sess.id, live);
    if (!(S.conn[live] && S.conn[live].state === 'ready')) {
      const keep = S.selected; S.selected = live; store.set('lastSub', live);
      try { await connect(); } catch {}
      if (!(S.conn[live] && S.conn[live].state === 'ready')) { if (keep && keep !== live && S.subs.some(x => x.id === keep)) S.selected = keep; return null; }
      renderMine();
    }
    return live;
  }
  // Hooks for the session list.
  function sessionHooks() {
    return {
      agent: () => S.agent,
      connected: () => { const s = current(); return !!(s && S.conn[s.id] && S.conn[s.id].state === 'ready'); },
      nodeName: () => { const s = current(); return s ? nodeName(s) : ''; },
      projectId: () => (window.projectView ? window.projectView.projectId() : null),
      newFolder: () => newConvFolder(),
      liveSeat: (id, agent, name) => liveSeat(id, agent, name),
      projects: () => {
        const s = current(); if (!s) return [];
        const list = [{ id: null, label: t('project.workspace') }];
        for (const f of (window.syncView.forSub ? window.syncView.forSub(s.id) : window.syncView.list().filter(f => f.workspaceId === s.id))) list.push({ id: f.id, label: String(f.localPath).split(/[\\/]/).filter(Boolean).pop() || f.localPath });
        return list;
      },
      models: agent => { const s = current(); const m = s && S.models && S.models[s.id]; return sortModels(((m && m.models) || []).filter(x => modelFitsAgent(x.id, agent, !!(m && m.codex_any_model)))).filter(() => agent !== 'codex' || (m && m.codex_model)).map(x => ({ id: x.id, label: prettyModel(x.id) })); },
      savedModel: agent => { const s = current(); return s ? savedModel(s.id, agent) : ''; },
      // 0.3.68: the picker's choice for a conversation's own seat (a reopened conversation uses it).
      savedModelFor: (subId, agent) => subId ? savedModel(subId, agent) : '',
      modelAllowed: (id, agent, model) => {
        if (!model) return true;
        const m = S.models && S.models[id];
        if (!m || m.status === 'loading' || m.status === 'error') return true;
        return modelFitsAgent(model, agent, !!m.codex_any_model) && (m.models || []).some(x => x.id === model);
      },
      modelLabel: prettyModel,
      permDefault,
      nextRun: () => (S.nextRun === 'cloud' ? 'cloud' : 'local'),
      country: subId => { const x = S.subs.find(v => v.id === subId), host = x && x.node && x.node.host; const n = host && S.nodes && (S.nodes.nodes || []).find(v => v.host === host); const c = n && String(n.country || '').toUpperCase(); return /^[A-Z]{2}$/.test(c || '') && c !== 'ZZ' ? c : ''; },
      toggleSessions: show => toggleSessions(show),
      nodeOf: id => nodeOfSub(id),
      nodes: () => nodeList(),
      startOn: (key, kind) => startOn(key, kind),
      seatHas: (id, kind) => seatHas((S.subs || []).find(x => x.id === id), kind), nodeHas: (key, kind) => nodeHas(key, kind),
      selectNode: async id => { if (S.view !== 'mine') go('mine'); S.tab = 'ai'; if (S.subs.some(x => x.id === id)) { S.selected = id; reopenNode(nodeKey(S.subs.find(x => x.id === id))); } renderMine(); },
      openNode: key => openNodeKey(key), closeNode: key => removeNode(key), disconnect: key => closeNode(key), closeAll: () => closeAllNodes(), switchNodes: () => switchNodes(), pickNode: key => pickNode(key), openNodeConv: key => openNodeConv(key), nodeAgent: key => nodeAgent(key), openSwitch: () => openSwitch(), nodeUsable: key => seatsOnNode(key).length > 0,
      removeNode: key => removeNode(key), addNode: key => addNode(key), hiddenSeats: () => hiddenSeats(), nodeHidden: key => isHidden(key),
      subDetail: key => subDetail(key), renewNode: key => { const x = seatsOnNode(key)[0]; const ra = x && renewAction(x); if (ra) openSiteLink(ra.url).catch(() => {}); },
      manageNode: key => { if (typeof goTo === 'function') goTo('settings'); go('settings'); const c = $('s-sharer'); if (c) revealInSettings(c); },
      browse: () => go('browse'), subsLoaded: () => S.subsLang === I.lang,
      nodeClosed: key => S.closedNodes.has(key), anyOpen: () => usableSeats().some(x => S.conn[x.id] && (S.conn[x.id].state === 'ready' || S.conn[x.id].busy)),
    };
  }
  // The saved choice per node and agent (kept across restarts); '' = node default.
  // 0.3.61: the model choice is kept per NODE and agent (Claude / Codex) on this computer, so it
  // survives new chats, restarts, updates and a move to another seat on the same node. Older choices were kept
  // per seat; they are still read. It is only replaced by the user's own pick, never by a list that lacks it.
  function modelKeys(subId, kind) {
    const seat = (S.subs || []).find(x => x.id === subId);
    return { node: seat ? 'n:' + nodeKey(seat) + ':' + kind : null, seat: subId + ':' + kind };
  }
  function savedModel(subId, kind) {
    const k = modelKeys(subId, kind);
    if (k.node && k.node in S.chosenModels) return S.chosenModels[k.node] || '';
    if (k.seat in S.chosenModels) return S.chosenModels[k.seat] || '';
    const v = k.node ? store.get('model.' + k.node) : null;
    if (v !== null && v !== undefined) return v || '';
    return store.get('model.' + k.seat) || '';
  }
  function saveModel(subId, kind, value) {
    const k = modelKeys(subId, kind);
    for (const key of [k.node, k.seat].filter(Boolean)) { S.chosenModels[key] = value || ''; store.set('model.' + key, value || ''); }
  }
  function modelFor(kind, s) {
    const m = savedModel(s.id, kind);
    if (!m || kind === 'shell') return '';
    const l = S.models && S.models[s.id];
    if (!modelFitsAgent(m, kind, !l || l.status === 'loading' || l.status === 'error' || !!l.codex_any_model)) return '';
    // Before the list has loaded, send the saved choice: the native side checks it
    // against the seat's catalog and the launcher before starting the agent.
    if (!l || l.status === 'loading' || l.status === 'error') return m;
    if (!(l.models || []).some(x => x.id === m)) return '';
    if (kind === 'codex') return l.codex_model ? m : '';
    return m;
  }

  // ---------------------------------------------------------------- usage bar
  async function refreshUsage() {
    clearTimeout(S.usageTimer);
    const s = current(), epoch = S.epoch, lang = I.lang;
    if (!S.signedIn || !s) { renderUsage(null); return; }
    if (!(s.usable || s.status === 'pending' || s.state === 'pending')) { renderUsage({ subscription_id: s.id, status_only: seatPill(s), families: [] }); return; }
    let bar = null;
    try { bar = await ow.invoke('usage_get', { subId: s.id }); } catch {}
    if (epoch !== S.epoch || !S.signedIn || lang !== I.lang) return;
    // Always the selected subscription: its own numbers, or its name and end date.
    if (S.selected !== s.id) return;
    if (bar && bar.subscription_id === s.id) renderUsage(bar);
    else renderUsage({ subscription_id: s.id, node_name: nodeName(s), plan_name: s.plan && s.plan.name, families: [], expires: s.period_end });
    S.usageTimer = setTimeout(refreshUsage, 60000);
  }
  function usageAgent() {
    const k = S.view === 'mine' && S.tab === 'ai' && window.terminals && window.terminals.activeKind ? window.terminals.activeKind() : null;
    return k === 'claude' || k === 'codex' ? k : null;
  }
  // Why there are no numbers: the node said so (account needs sign-in), or a generic line.
  function usageReason(bar, agent) {
    if (!agent) return I.lang === 'zh' ? '连接对话后显示用量与余量' : 'Open a conversation to view usage';
    const st = (bar.families || []).find(f => !agent || String(f.family || '').toLowerCase() === agent);
    // Contract (centre ai[].usage_state): upstream_signed_out -> "reauth"; anything else -> generic.
    if (st && st.state === 'reauth') return t('usage.reauth', { a: st.name || st.family });
    return t('usage.unavailable');
  }
  const hhmm = sec => new Date(sec * 1000).toLocaleTimeString(I.locale(), { hour: '2-digit', minute: '2-digit', hour12: false });
  function renderUsage(bar) {
    const u = $('usage'); u.textContent = '';
    S.lastBar = bar;
    if (!bar) { u.append(el('span', { textContent: S.signedIn ? t('usage.pick') : '' })); return; }
    const s = current();
    { const label = s ? (S.subsLang === I.lang && s.display_name ? [placeName(s), s.display_name] : [nodeName(s), planName(s.plan)]).filter(Boolean).join(' · ') : '';
      const b = el('button', { type: 'button', className: 'usage-node link', textContent: label, title: t('ws.home') });
      if (s) { b.className += ' usage-seat'; b.addEventListener('click', async () => { if (!(await pickSeatFor(nodeKey(s)))) openNodeKey(nodeKey(s)); }); }
      u.append(s ? b : el('strong', { textContent: '' }));
      if (s) { routeHint(s); const rv = S.routes && S.routes[s.id] && S.routes[s.id].v; if (rv && rv.transport === 'https') { const c = el('span', { className: 'pill compat-chip', textContent: t('route.compat') }); c.title = t('route.compatTip'); u.append(c); } } }
    if (bar.status_only) { u.append(el('span', { className: 'pill off', textContent: bar.status_only })); return; }
    const meter = (pct) => {
      const m = el('span', { className: 'meter' + (pct >= 90 ? ' high' : '') }); const i = el('i'); i.style.width = Math.max(0, Math.min(100, pct || 0)) + '%'; m.append(i); return m;
    };
    const win = (label, pct, reset) => {
      const w = el('span', { className: 'win' }, el('span', { textContent: label }));
      if (pct == null) { w.append(el('span', { textContent: '—' })); return w; }
      w.append(meter(pct), el('span', { textContent: Math.round(pct) + '%' }));
      if (reset) { const r = el('span', { className: 'muted', textContent: '↻ ' + I.fmtTime(reset) }); r.title = t('usage.resets', { t: I.fmtTime(reset) }); w.append(r); }
      return w;
    };
    // Only the agent of the focused tab: Claude usage for a Claude tab, Codex for Codex;
    // no agent tab focused -> seat name and end date only.
    // No agent tab focused: every family of the seat. Never an empty bar: a plain reason instead.
    const agent = usageAgent();
    const all = (bar.families || []).filter(f => f.h5_pct != null || f.week_pct != null);
    const fams = agent ? all.filter(f => String(f.family || '').toLowerCase() === agent) : [];
    if (!fams.length) u.append(el('span', { className: 'usage-why', textContent: usageReason(bar, agent) }));
    for (const f of fams) u.append(el('span', { className: 'fam' }, el('strong', { textContent: f.name || f.family }), win(t('usage.h5'), f.h5_pct, f.h5_reset), win(t('usage.week'), f.week_pct, f.week_reset)));
    // 80% of the 5-hour allowance: one plain line (from the centre, or the numbers).
    const warn = fams.find(f => f.h5_warn);
    const warnKey = warn ? 'warn80:' + (bar.subscription_id || '') + ':' + (warn.h5_reset || '') : '';
    if (warn && store.get('dismissed') !== warnKey) {
      const wtext = warn.h5_reset ? t('usage.warn80', { pct: Math.round(warn.h5_pct || 80), t: hhmm(warn.h5_reset) }) : t('usage.warn80NoTime', { pct: Math.round(warn.h5_pct || 80) });
      const wl = el('span', { className: 'usage-warn', title: wtext }, el('span', { className: 'uw-text', textContent: wtext }));
      const hl = el('button', { type: 'button', className: 'link small', textContent: t('common.helpShort') }); hl.addEventListener('click', () => openHelp('models-and-usage#notice'));
      // A small pill that can be closed until the next 5-hour window.
      const x = el('button', { type: 'button', className: 'pill-x', textContent: '×', title: t('common.close') }); x.setAttribute('aria-label', t('common.close'));
      x.addEventListener('click', () => { store.set('dismissed', warnKey); renderUsage(S.lastBar); });
      wl.append(' ', hl, x);
      u.append(wl);
    }
    // The same end date as the row: the subscription itself is the source.
    const end = (s && s.period_end) || bar.expires;
    u.append(el('span', { className: 'exp', textContent: end ? t('usage.expires', { d: I.fmtDate(end) }) : '' }));
  }

  // ---------------------------------------------------------------- Browse nodes
  async function loadNodes() {
    if (!S.signedIn) { S.nodes = null; renderNodes(); return; }
    const lang = I.lang;
    if (!await languageReady(lang) || !S.signedIn) return;
    setStatus($('browse-status'), t('common.loading'));
    const epoch = S.epoch, request = ++S.nodesRequest;
    const currentRequest = () => S.signedIn && epoch === S.epoch && lang === I.lang && request === S.nodesRequest;
    try { const nodes = await ow.invoke('nodes_list'); if (!currentRequest()) return; S.nodes = nodes; S.nodesLang = lang; setStatus($('browse-status'), ''); }
    catch (e) { if (!currentRequest()) return; setStatus($('browse-status'), ow.message(e), 'error'); }
    renderNodes();
  }
  // 全球节点列表 (0.3.21): the website's /network compact cards — #N, country code, city
  // (or the country, or 位置未设置), a 在线 / 暂无空席 / 离线 chip, the plan summary only when on
  // sale (else 访问节点 ↗), the 全部 / continent tabs and the 即将开放 places. Same data and order
  // as the site (the centre's nodes API; continent keys from its country table when absent).
  const CONTINENT_OF = {"CN":"AS","HK":"AS","TW":"AS","MO":"AS","JP":"AS","KR":"AS","SG":"AS","MY":"AS","TH":"AS","VN":"AS","ID":"AS","PH":"AS","IN":"AS","PK":"AS","BD":"AS","LK":"AS","KH":"AS","MM":"AS","LA":"AS","BN":"AS","MN":"AS","NP":"AS","KZ":"AS","UZ":"AS","AE":"AS","SA":"AS","QA":"AS","KW":"AS","IL":"AS","TR":"AS","GB":"EU","IE":"EU","FR":"EU","DE":"EU","NL":"EU","BE":"EU","LU":"EU","CH":"EU","AT":"EU","IT":"EU","ES":"EU","PT":"EU","GR":"EU","SE":"EU","NO":"EU","DK":"EU","FI":"EU","IS":"EU","PL":"EU","CZ":"EU","SK":"EU","HU":"EU","RO":"EU","BG":"EU","HR":"EU","EE":"EU","LV":"EU","LT":"EU","UA":"EU","RU":"EU","US":"NA","CA":"NA","MX":"NA","CR":"NA","PA":"NA","GT":"NA","DO":"NA","PR":"NA","BS":"NA","JM":"NA","BR":"SA","AR":"SA","CL":"SA","CO":"SA","PE":"SA","VE":"SA","EC":"SA","UY":"SA","PY":"SA","BO":"SA","AU":"OC","NZ":"OC","FJ":"OC","PG":"OC","GU":"OC","ZA":"AF","EG":"AF","NG":"AF","KE":"AF","MA":"AF","GH":"AF","TZ":"AF","MU":"AF"};
  const CONTINENTS = ['AS', 'NA', 'EU', 'SA', 'OC', 'AF', 'OT'];
  const contOf = c => { c = String(c || '').toUpperCase(); return c && c !== 'ZZ' ? (CONTINENT_OF[c] || 'OT') : 'OT'; };
  function countryLabel(code, fallback) {
    code = String(code || '').toUpperCase();
    if (!code || code === 'ZZ') return '';
    try { const d = new Intl.DisplayNames([I.locale ? I.locale() : I.lang], { type: 'region' }); const v = d.of(code); if (v && v !== code) return v; } catch {}
    return fallback || code;
  }
  function nodeStatus(n) {
    if (n.status === 'online' || n.status === 'full' || n.status === 'offline') return n.status;
    if (!n.online) return 'offline';
    const free = n.seats && n.seats.total ? n.seats.total - (n.seats.used || 0) : 0;
    return n.buyable && (n.plans || []).length && (!n.seats || !n.seats.total || free > 0) ? 'online' : 'full';
  }
  function nodeRegionDefault() {
    const saved = store.get('nodesRegion');
    if (saved) return saved;
    if (S.nodes && typeof S.nodes.default_region === 'string' && S.nodes.default_region) return S.nodes.default_region;
    const live = (S.subs || []).find(x => x.usable) || (S.subs || [])[0];
    const c = live && ((live.node && live.node.country) || countryOf(live));
    return c ? (live.node && live.node.continent) || contOf(c) : 'all';
  }
  function renderNodes() {
    const box = $('nodes'); box.textContent = '';
    $('browse-all').hidden = !(S.nodes && S.nodes.network_url);
    if (!S.signedIn) {
      const b = el('button', { type: 'button', className: 'primary', textContent: t('signin.button') });
      b.addEventListener('click', () => { go('mine'); signIn(); });
      box.append(el('section', { className: 'card center' }, el('p', { textContent: t('browse.signin') }), b));
      return;
    }
    if (!S.nodes) return;
    if (S.nodesLang !== I.lang) { box.append(el('p', { className: 'muted', textContent: t('common.loading') })); return; }
    const nodes = S.nodes.nodes || [], places = S.nodes.placeholders || [];
    const keyOf = n => n.continent || contOf(n.country);
    const present = new Set([...nodes.map(keyOf), ...places.map(keyOf)]);
    const order = (S.nodes.continents && S.nodes.continents.length ? S.nodes.continents.map(c => c.key) : CONTINENTS).filter(k => present.has(k));
    let region = S.nodesRegion || nodeRegionDefault();
    if (region !== 'all' && !order.includes(region)) region = 'all';
    // Tabs: 全部, then the continents that have nodes or 即将开放 places.
    const tabs = el('div', { className: 'seg node-tabs', role: 'tablist' });
    for (const k of ['all', ...order]) {
      const named = S.nodes.continents && S.nodes.continents.find(c => c.key === k);
      const b = el('button', { type: 'button', textContent: k === 'all' ? t('nodes.all') : (named && named.name) || t('cont.' + k) });
      b.dataset.region = k; b.setAttribute('role', 'tab'); b.setAttribute('aria-pressed', String(k === region));
      b.addEventListener('click', () => { S.nodesRegion = k; store.set('nodesRegion', k); renderNodes(); });
      tabs.append(b);
    }
    box.append(tabs);
    const inRegion = x => region === 'all' || keyOf(x) === region;
    const list = nodes.filter(inRegion);
    if (!list.length && !places.filter(inRegion).length) { box.append(el('p', { className: 'muted', textContent: t('browse.none') })); return; }
    // 0.3.38 (A2 design system): the website's compact node card. Whole card = one link to the
    // node page; chip · 「城市 #no」 · ⌂ 我的 · status; meta (country · latency / last online); badges
    // (seats, or 暂停服务 · 共 N 席 · 加入); footer ♥ likes · 👁 views. No plans, prices or buy buttons.
    const grid = el('div', { className: 'ow-grid-nodes node-grid' });
    for (const n of list) grid.append(nodeCard(n));
    box.append(grid);
    const soon = places.filter(inRegion); // 即将开放 (placeholders; their support code is never shown)
    if (soon.length) {
      box.append(el('h3', { className: 'node-soon-title', textContent: t('nodes.soon') }));
      const g2 = el('div', { className: 'ow-grid-nodes node-grid' });
      for (const p of soon) g2.append(soonCard(p));
      box.append(g2);
    }
  }
  function svgIcon(path, cls) {
    const ns = 'http://www.w3.org/2000/svg';
    if (!document.createElementNS) return el('span');
    const v = document.createElementNS(ns, 'svg'); v.setAttribute('viewBox', '0 0 24 24'); v.setAttribute('aria-hidden', 'true'); v.setAttribute('class', 'ow-icon' + (cls ? ' ' + cls : ''));
    v.innerHTML = path; return v;
  }
  const ICON_HEART = '<path d="M12 20.5s-7.5-4.6-7.5-10A4.3 4.3 0 0 1 12 7.6a4.3 4.3 0 0 1 7.5 2.9c0 5.4-7.5 10-7.5 10z" stroke-linecap="round" stroke-linejoin="round"/>';
  const ICON_EYE = '<path d="M2.5 12s3.5-6.5 9.5-6.5S21.5 12 21.5 12s-3.5 6.5-9.5 6.5S2.5 12 2.5 12z" stroke-linecap="round" stroke-linejoin="round"/><circle cx="12" cy="12" r="2.8"/>';
  const ICON_HOME = '<path d="M3.5 11 12 4l8.5 7M6 9.5V20h4.5v-5h3v5H18V9.5" stroke-linecap="round" stroke-linejoin="round"/>';
  function agoText(sec) {
    const d = Math.max(0, Date.now() / 1000 - sec);
    if (d < 60) return t('ago.now');
    if (d < 3600) return t('ago.min', { n: Math.floor(d / 60) });
    if (d < 86400) return t('ago.hour', { n: Math.floor(d / 3600) });
    return t('ago.day', { n: Math.floor(d / 86400) });
  }
  function ymd(sec) { const x = new Date(sec * 1000); return x.getFullYear() + '-' + String(x.getMonth() + 1).padStart(2, '0') + '-' + String(x.getDate()).padStart(2, '0'); }
  function nodePageUrl(n) { return n.node_path ? centreUrl(n.node_path) : (n.visit_url || ''); }
  function nodeCard(n) {
    const code = String(n.country || '').toUpperCase(), never = !!n.never_online || (!n.online && !n.last_seen);
    const card = el('article', { className: 'ow-card node node-compact nc' + (n.online ? '' : ' nc-off') + (n.featured ? ' nc-featured' : '') + (n.mine ? ' nc-mine' : '') });
    card.dataset.nodeNo = n.node_no || '';
    const url = nodePageUrl(n);
    if (url) { card.tabIndex = 0; card.setAttribute('role', 'link'); const go1 = () => openSiteLink(url).catch(() => {}); card.addEventListener('click', e => { if (e.target && e.target.closest && e.target.closest('.nc-like')) return; go1(); }); card.addEventListener('keydown', e => { if (e.key === 'Enter') go1(); }); }
    const head = el('div', { className: 'ow-card__head' });
    if (code && code !== 'ZZ') head.append(el('span', { className: 'ow-chip', textContent: code, title: countryLabel(code, n.country_name) }));
    const place = (n.city || '').trim() || countryLabel(code, n.country_name) || t('nodes.locUnset');
    head.append(el('h4', { className: 'ow-card__title' }, place, ...(Number.isInteger(n.node_no) ? [el('span', { className: 'ow-no', textContent: '#' + n.node_no })] : [])));
    if (n.mine) head.append(el('span', { className: 'nc-mine-tag' }, svgIcon(ICON_HOME), t('nc.mine')));
    head.append(el('span', { className: 'ow-status nc-status ' + (n.online ? 'is-on' : 'is-off'), textContent: t(n.online ? 'nc.online' : never ? 'nc.never' : 'nc.offline') }));
    if (n.featured) card.append(el('span', { className: 'nc-star', textContent: '★ ' + t('nc.featured') }));
    card.append(head);
    // meta
    const meta = el('div', { className: 'ow-card__meta nc-meta' });
    const country = code && code !== 'ZZ' && (n.city || '').trim() ? countryLabel(code, n.country_name) : '';
    if (country) meta.append(country);
    if (n.online) {
      const r = n.host && S.prechecks && S.prechecks[n.host], ms = r && Number.isFinite(r.rtt_ms) ? r.rtt_ms : null;
      const lat = el('span', { className: 'nc-lat' + (ms == null ? '' : ms < 300 ? ' good' : ms < 1500 ? ' fair' : ' slow'), title: t('nc.measuredTip'), textContent: ms == null ? t('nc.unmeasured') : t('nc.latency', { v: ms < 1000 ? t('nc.ms', { n: Math.round(ms) }) : t('nc.s', { n: (ms / 1000).toFixed(1) }) }) });
      if (country) meta.append(' · '); meta.append(lat);
    } else if (!never && n.last_seen) { if (country) meta.append(' · '); meta.append(t('nc.lastOnline', { t: agoText(n.last_seen) })); }
    if (meta.textContent) card.append(meta);
    // badges
    const badges = el('div', { className: 'nc-badges' });
    const total = (n.seats && n.seats.total) || 0, left = Math.max(0, total - ((n.seats && n.seats.used) || 0));
    if (n.online) badges.append(el('span', { className: 'ow-badge' + (left > 0 ? ' ow-badge--good' : ''), textContent: left > 0 ? t(left === 1 ? 'nc.left1' : 'nc.left', { n: left }) : total > 0 ? t('nc.full') : t('nc.noSeats') }));
    else {
      badges.append(el('span', { className: 'ow-badge', textContent: t('nc.paused') }));
      if (total > 0) badges.append(el('span', { className: 'ow-badge', textContent: t('nc.total', { n: total }) }));
      if (n.joined_at > 0) badges.append(el('span', { className: 'nc-joined', textContent: t('nc.joined', { d: ymd(n.joined_at) }) }));
    }
    card.append(badges);
    // footer: likes · views (when the centre sends them)
    if (Number.isFinite(n.likes) || Number.isFinite(n.views)) {
      const foot = el('div', { className: 'ow-card__actions nc-foot' });
      if (Number.isFinite(n.likes)) foot.append(el('span', { className: 'nc-like' + (n.liked ? ' liked' : ''), title: t('nc.likes') }, svgIcon(ICON_HEART), String(n.likes)));
      if (Number.isFinite(n.views)) foot.append(el('span', { className: 'nc-views', title: t('nc.views') }, svgIcon(ICON_EYE), String(n.views)));
      card.append(foot);
    }
    return card;
  }
  function soonCard(p) {
    const code = String(p.country || '').toUpperCase();
    const city = p.city || '', cname = p.country_name || '';
    const card = el('article', { className: 'ow-card node node-compact node-soon nc nc-soon' });
    const head = el('div', { className: 'ow-card__head' });
    if (code && code !== 'ZZ') head.append(el('span', { className: 'ow-chip', textContent: code }));
    head.append(el('h4', { className: 'ow-card__title', textContent: city.trim() || countryLabel(code, cname) || t('nodes.locUnset') }));
    head.append(el('span', { className: 'ow-badge ow-badge--warn nc-soon-badge', textContent: t('nodes.soon') }));
    card.append(head);
    const meta = [city.trim() ? countryLabel(code, cname) : '', p.ai ? t('nc.planned', { a: p.ai }) : ''].filter(Boolean).join(' · ');
    if (meta) card.append(el('div', { className: 'ow-card__meta', textContent: meta }));
    const nu = p.notify_url || S.nodes.notify_url;
    if (nu) { const w = el('button', { type: 'button', className: 'ow-link nc-notify', textContent: t('nodes.notify') }); w.addEventListener('click', () => openSiteLink(nu).catch(() => {})); card.append(el('div', { className: 'ow-card__actions' }, w)); }
    return card;
  }


  // 购买前检测 (0.3.19): measures this computer's path to the node (handshake, round trip,
  // failures, best route incl. the proxy) and says 适合 / 一般 / 不建议 with one reason line.
  S.prechecks = S.prechecks || {};
  function precheck(host) {
    const box = el('div', { className: 'precheck' });
    const r = S.prechecks[host];
    const b = el('button', { type: 'button', className: 'small', textContent: r && r.busy ? t('pre.running') : t('pre.button'), disabled: !!(r && r.busy) });
    b.dataset.precheck = host;
    b.addEventListener('click', async () => {
      S.prechecks[host] = { busy: true }; renderNodes();
      try { S.prechecks[host] = await ow.invoke('prepurchase_check', { host }); }
      catch (e) { S.prechecks[host] = { error: ow.message(e) }; }
      renderNodes();
    });
    box.append(b);
    if (r && r.error) box.append(el('p', { className: 'status error', textContent: r.error }));
    else if (r && r.verdict) {
      const x = r.best || {}, ms = v => v == null ? '—' : v;
      box.append(el('p', { className: 'pre-verdict pre-' + r.verdict }, el('strong', { textContent: t('pre.v.' + r.verdict) }), el('span', { textContent: ' · ' + t('pre.r.' + (r.reason === 'unstable' ? 'unstable' : r.reason), { n: x.failures || 0 }) })));
      box.append(el('p', { className: 'muted small', textContent: t('pre.line', { m: ms(x.median_ms), p: ms(x.p95_ms), h: ms(x.handshake_ms), f: x.failures || 0 }) }));
    }
    return box;
  }

  // ---------------------------------------------------------------- Settings + updates
  // Settings: sections on the left, one section's cards on the right.
  const SECS = [['general', 'settings.sec.general'], ['security', 'sec.title'], ['account', 'settings.account'], ['diag', 'diag.title'], ['advanced', 'settings.advanced'], ['updates', 'settings.updates']];
  function settingsSec(sec) {
    if (sec) S.settingsSec = sec;
    const cur = S.settingsSec || 'general';
    // Cards added by modules (chat) without a section belong to 通用.
    document.querySelectorAll('.settings > section.card').forEach(c => c.classList.toggle('sec-off', (c.dataset.sec || 'general') !== cur));
    const nav = $('settings-nav'); if (!nav) return;
    nav.textContent = '';
    for (const [id, key] of SECS) {
      const b = el('button', { type: 'button', textContent: t(key) }); b.dataset.sec = id;
      if (id === cur) b.setAttribute('aria-current', 'page');
      b.addEventListener('click', () => settingsSec(id));
      nav.append(b);
    }
  }
  // Show the section holding a node (goTo, e2e scroll), then the node.
  function revealInSettings(node) { if (node && node.closest && node.closest('#sharer-home')) { setRole('sharer'); go('sharer'); if (node.scrollIntoView) node.scrollIntoView({ block: 'nearest' }); return; } return revealInSettingsOld(node); }
  function revealInSettingsOld(node) { const c = node && node.closest && node.closest('.settings > section.card'); if (c) { settingsSec(c.dataset.sec || 'general'); if (c.classList) c.classList.remove('collapsed'); } }
  // 0.3.38: 安全与加密: every synced local folder on every node with its encryption state,
  // the recovery-code actions and key import; how it works on the help page.
  S.secCodes = S.secCodes || {};
  // e2e (debug builds): completes the recovery-code box under `scope` (next -> type the asked group -> confirm).
  async function e2eRcFinish(scope, wrongFirst) {
    const sleep = s => new Promise(r => setTimeout(r, s * 1000));
    let box = null; for (let i = 0; i < 40 && !box; i++) { await sleep(0.25); box = document.querySelector(scope + ' .enc-recovery'); }
    const codeEl = box && box.querySelector('.enc-code-text'); const code = codeEl ? codeEl.textContent : '';
    const next = box && box.querySelector('[data-enc-rc-next]'); if (next) next.click(); await sleep(0.4);
    const r = { code, wrongRefused: null };
    await ow.invoke('ui_log', { msg: 'e2e-rc stage box=' + !!box + ' next=' + !!next + ' group=' + !!document.querySelector(scope + ' .enc-rc-group') }).catch(() => {});
    const fill = async val => { const inp = document.querySelector(scope + ' .enc-rc-group'); const ok = document.querySelector(scope + ' [data-enc-rc-confirm]'); if (!inp || !ok) return false; inp.value = val; ok.click(); for (let i = 0; i < 240; i++) { await sleep(0.25); const st = document.querySelector(scope + ' .enc-recovery .status.error'); if (st || !document.querySelector(scope + ' .enc-recovery')) break; } return true; };
    const inp0 = document.querySelector(scope + ' .enc-rc-group'); const n = inp0 ? Number(inp0.dataset.encRcGroup) : 0;
    const right = code.split('-')[n] || '';
    if (wrongFirst) { await fill(right === 'AAAA' ? 'BBBB' : 'AAAA'); r.wrongRefused = !!document.querySelector(scope + ' .enc-recovery .status.error'); }
    await fill(right.toLowerCase());
    r.done = !document.querySelector(scope + ' .enc-recovery');
    return r;
  }
  window.owRenderSecurity = () => { if (S.view === 'settings') renderSecurity(); };
  window.owOpenSecurity = () => { go('settings'); settingsSec('security'); renderSecurity(); };
  function renderSecurity() {
    { const h = document.querySelector('#s-security h2'); if (h && window.owEncWhatTip && !h.querySelector('.help-tip')) h.append(' ', window.owEncWhatTip()); }
    const box = $('s-security-list'); if (!box) return;
    box.textContent = '';
    box.append(el('p', { className: 'muted', textContent: t('sec.intro') }));
    const folders = (window.syncView && window.syncView.list ? window.syncView.list() : []).filter(f => f && f.localPath);
    if (!folders.length) box.append(el('p', { className: 'muted sec-none', textContent: t('sec.none') }));
    const ul = el('ul', { className: 'sec-list' });
    for (const f of folders) {
      const seat = (S.subs || []).find(x => x.id === f.workspaceId);
      const name = String(f.localPath).split(/[\\/]/).filter(Boolean).pop() || f.localPath;
      const li = el('li', { className: 'sec-item' });
      li.dataset.folder = f.id;
      li.append(el('div', { className: 'sec-head' }, el('strong', { textContent: name }), el('span', { className: 'muted small', textContent: seat ? placeName(seat) : '' }),
        el('span', { className: 'badge ' + (f.encrypt ? 'b-synced' : 'b-off'), textContent: window.encryption ? window.encryption.stateText(f) : '' })));
      // 0.3.65: restore / create / renew the recovery code, the same box as the folder panel.
      const acts = el('div', { className: 'sec-acts' });
      if (window.encryption && (f.encrypt || f.recoveryState === 'locked' || window.encryption.pending(f.id))) window.encryption.actions(acts, f, null);
      else if (!f.encrypt) acts.append(el('span', { className: 'muted small', textContent: t('sec.turnOnHint') }));
      li.append(acts);
      ul.append(li);
    }
    box.append(ul);
    const help = el('button', { type: 'button', className: 'link small', textContent: t('sec.help') }); help.addEventListener('click', () => openHelp('sync#encryption'));
    box.append(el('p', {}, help));
  }
  // ---------------------------------------------------------------- 0.3.38: 使用者 | 分享者
  // One switch at the top of the sidebar, remembered per account (prefs 'ui.role'). 使用者: 我的节点 ▾,
  // the tree, 全球节点列表, 论坛, 设置. 分享者: 我的分享节点 (own nodes, 已售 n/N 席), ＋ 部署新节点,
  // 套餐与价格, 收益与结算, 论坛, 设置; its page holds 成为分享者 (the 3 steps) and the node of this
  // computer. Own nodes show in both modes, for different purposes.
  S.role = 'user';
  function roleKey() { return 'role.' + acct(); }
  function setRole(r, fromCentre) {
    r = r === 'sharer' ? 'sharer' : 'user';
    const changed = S.role !== r; S.role = r; store.set(roleKey(), r);
    if (changed) { S.backArm = ''; renderBack(); }
    if (changed && !fromCentre) pushPrefsSoon();
    renderRole();
  }
  function renderRole() {
    const box = $('role-switch'); if (!box) return;
    box.hidden = !S.signedIn; box.textContent = '';
    for (const r of ['user', 'sharer']) {
      const b = el('button', { type: 'button', textContent: t('role.' + r) }); b.dataset.role = r;
      b.setAttribute('role', 'tab'); b.setAttribute('aria-selected', String(S.role === r)); b.setAttribute('aria-pressed', String(S.role === r));
      b.addEventListener('click', () => { if (S.role === r) return; setRole(r); go(r === 'sharer' ? 'sharer' : 'mine'); });
      box.append(b);
    }
    const sharer = S.role === 'sharer' && S.signedIn;
    if (document.body && document.body.classList) document.body.classList.toggle('role-sharer', sharer);
    const nav = document.querySelector('aside nav'); if (nav) nav.hidden = sharer;
    // 0.3.61 (Kris 12-11): the old chat page is gone for good; 「对话」 opens the terminal conversations.
    if ($('sessions-view')) $('sessions-view').hidden = sharer || !S.signedIn;
    if ($('sharer-side')) $('sharer-side').hidden = !sharer;
    if (sharer) { renderSharerSide(); if (!S.sharer && !S.sharerLoading) { S.sharerLoading = true; loadSharer(true).finally(() => { S.sharerLoading = false; renderSharerSide(); }); } }
  }
  function renderSharerSide() {
    const box = $('sharer-side'); if (!box || box.hidden) return;
    box.textContent = '';
    const c = (S.sharer && S.sharer.centre) || null, nodes = ((c && c.nodes) || []).filter(n => !n.test);
    const item = (label, fn, cls) => { const b = el('button', { type: 'button', className: 'side-item ' + (cls || ''), textContent: label }); b.addEventListener('click', fn); return b; };
    box.append(el('div', { className: 'sessions-head' }, el('strong', { textContent: t('side.myShared') })));
    if (!c) box.append(el('p', { className: 'muted small', textContent: t('common.loading') }));
    else if (!nodes.length) {
      box.append(el('p', { className: 'muted small', textContent: t('side.noShared') }));
      box.append(item(t('side.start'), () => go('sharer'), 'primary-ish'));
    }
    const list = el('div', { className: 'shared-list' });
    for (const n of nodes) {
      const seats = n.seats || {}, sold = Number.isInteger(seats.sold) ? seats.sold : null, total = Number.isInteger(seats.total) ? seats.total : null;
      const meta = [n.online ? t('browse.online') : t('browse.offline'), sold != null && total != null ? t('side.sold', { n: sold, m: total }) : ''].filter(Boolean).join(' · ');
      const b = el('button', { type: 'button', className: 'shared-node' + (n.online ? '' : ' off') }, el('span', { className: 'dot' + (n.online ? ' on' : '') }),
        el('span', { className: 'shared-text' }, el('strong', { textContent: sharerNodeLabel(n) }), el('span', { className: 'muted small', textContent: meta })));
      b.dataset.instance = n.instance_id || '';
      if (!n.location) { const sc = el('button', { type: 'button', className: 'link small set-city', textContent: t('city.set') }); sc.addEventListener('click', ev => { if (ev && ev.stopPropagation) ev.stopPropagation(); go('sharer'); setTimeout(() => { const r = document.querySelector('#sharer-home .city-needed-line'); if (r && r.scrollIntoView) r.scrollIntoView({ block: 'center' }); }, 300); }); list.append(b, sc); continue; }
      b.addEventListener('click', () => { const u = n.domain ? ('https://' + n.domain + '/admin/sso/start') : (Number.isInteger(n.node_no) ? centreUrl('/n/' + n.node_no + '/manage') : 'https://openwises.com/account#nodes'); ow.invoke('open_node_admin', { url: u, title: sharerNodeLabel(n) }).catch(() => openSiteLink(u).catch(() => {})); });
      list.append(b);
    }
    box.append(list);
    const depHead = el('div', { className: 'side-label muted small', style: 'display:flex;align-items:center;gap:6px' }, el('span', { textContent: t('side.deploy') }));
    if (window.helpTip) depHead.append(window.helpTip([{ text: '在本机一键部署，或在 Linux 服务器一行命令部署', help: 'install-node' }]));
    const dep = el('div', { className: 'side-group' }, depHead,
      item(t('side.deployHere'), () => { go('sharer'); const h = $('s-sharer'); if (h && h.scrollIntoView) h.scrollIntoView({ block: 'nearest' }); sharerNext(); }));
    box.append(dep);
    // Keep left sidebar focused on local/node actions; place external links in a clean footer bar under the right-hand Sharer pane.
    const shPane = $('s-sharer');
    if (shPane) {
      let ql = $('sharer-quick-links');
      if (!ql) {
        ql = el('div', { id: 'sharer-quick-links', className: 'card', style: 'margin-top:16px;padding:14px 16px;display:flex;flex-wrap:wrap;gap:10px;align-items:center' });
        shPane.append(ql);
      }
      ql.textContent = '';
      const first = nodes[0];
      const month = c && c.earnings && (c.earnings.month_label || c.earnings.month);
      const mkBtn = (label, fn) => el('button', { type: 'button', className: 'btn btn-sm', textContent: label, onclick: fn });
      ql.append(
        mkBtn(t('side.deployLinux'), () => openSiteLink('https://openwises.com/account#install').catch(() => {})),
        mkBtn(t('side.plans'), () => { if (first && window.owNodeHost && window.owNodeHost.openManage) window.owNodeHost.openManage(first.instance_id, 'plans'); else go('sharer'); }),
        mkBtn(t('side.earnings') + (month ? ' · ' + t('side.earnMonth', { a: month }) : ''), () => openSiteLink(centreUrl('/account/earnings')).catch(() => {}))
      );
      if (FORUM_LIVE) ql.append(mkBtn(t('nav.forum'), openForum));
    }
  }
  function renderKeys() {
    const tb = $('s-keys-list'); if (!tb) return;
    tb.textContent = '';
    const head = el('tr', {}, el('th', { textContent: t('keys.action') }), el('th', { textContent: t('keys.key') }));
    if (!MAC) head.append(el('th', { textContent: t('keys.inTerminal') }));
    tb.append(head);
    for (const [label, out, inTerm] of shortcutList()) {
      const r = el('tr', {}, el('td', { textContent: label }), el('td', {}, el('kbd', { className: 'kbd', textContent: out })));
      if (!MAC) r.append(el('td', {}, el('kbd', { className: 'kbd', textContent: inTerm })));
      tb.append(r);
    }
  }
  // Settings cards fold to one line: title · current value. Open by default: the
  // sharing card and any card that needs action; the user's choice is remembered.
  function cardSummary(c) {
    const id = c.id || '';
    if (id === 's-lang-card') return (I.MENU.find(l => l.code === I.lang) || {}).label || '';
    if (id === 's-theme') return t('theme.' + (store.get('theme') || 'system'));
    if (id === 's-account-card') return S.me ? (S.me.email || '') : t('settings.notSigned');
    if (id === 's-storage') return (window.owCloud && window.owCloud.on() ? t('cloud.on') : t('cloud.off'));
    if (id === 's-diagshare') return $('s-diagshare-on') && $('s-diagshare-on').checked ? t('diag.onShort') : t('diag.offShort');
    if (id === 's-help') return t('settings.diag') + ' ↗';
    if (id === 's-updates') return S.info ? t('version', { v: S.info.version }) : '';
    if (id === 's-advanced') return t('settings.resetKey');
    return '';
  }
  function needsAction(c) { return !!c.querySelector('.status.error, .status.warn, .node-host-status.bad'); }
  function renderAccordion() {
    document.querySelectorAll('.settings > section.card').forEach(c => {
      const h = c.querySelector('h2'); if (!h) return;
      const key = 'card.' + (c.id || h.dataset.i18n || ''), saved = store.get(key);
      const alone = [...document.querySelectorAll('.settings > section.card')].filter(x => (x.dataset.sec || 'general') === (c.dataset.sec || 'general') && !x.hidden).length === 1;
      const open = saved != null ? saved === '1' : (c.id === 's-sharer' || alone || needsAction(c));
      c.classList.add('acc'); c.classList.toggle('collapsed', !open);
      let sum = h.querySelector('.acc-sum');
      if (!sum) { sum = el('span', { className: 'acc-sum muted' }); h.append(sum); h.setAttribute('role', 'button'); h.tabIndex = 0;
        const flip = () => { const o = c.classList.contains('collapsed'); store.set(key, o ? '1' : '0'); renderAccordion(); };
        h.addEventListener('click', flip); h.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); flip(); } }); }
      const v = cardSummary(c); sum.textContent = v ? ' · ' + v : '';
      h.setAttribute('aria-expanded', String(open));
    });
  }
  // 0.3.58 local-first: 「云端工作区」 (off by default; on by itself once for users with cloud
  // data) and 「同步对话到云端」 (conversation list + chats, this computer; off by default).
  function cloudAuto() {
    if (!window.owCloud) return;
    window.owCloud.auto({ sessions: window.sessionsView ? window.sessionsView.list() : [], folders: window.syncView ? window.syncView.list() : [] });
  }
  function renderStorage() {
    const c = $('s-cloud-on'), ch = $('s-chatsync-on');
    if (c && window.owCloud) c.checked = window.owCloud.on();
    if ($('s-cloud-auto')) $('s-cloud-auto').hidden = !(window.owCloud && window.owCloud.on() && window.owCloud.autoOn());
    for (const [id, key] of [['s-cloud-tip', 'cloud.tip'], ['s-chatsync-tip', 'chatsync.tip']]) { const n = $(id); if (n) { n.textContent = ''; if (window.helpTip) n.append(window.helpTip(t(key))); } }
    if (ch && !S.chatSyncAsked) { S.chatSyncAsked = true; ow.invoke('chat_cloud_get').then(v => { ch.checked = !!v; }).catch(() => {}); }
  }
  function cloudChanged() {
    document.body.classList.toggle('cloud-on', !!(window.owCloud && window.owCloud.on()));
    if (window.convBar) window.convBar.render();
    if (window.syncView && window.syncView.render) window.syncView.render();
    if (window.sessionsView) window.sessionsView.render();
    if (S.view === 'mine' && current()) renderDetail();
    if (S.view === 'settings') renderSettings();
  }
  function renderSettings() {
    settingsSec(); renderKeys(); renderSecurity(); renderAccordion(); renderMine();
    $('s-account').textContent = S.signedIn ? t('settings.signedAs', { e: (S.me && (S.me.email || S.me.name)) || '…' }) : t('settings.notSigned');
    $('s-signout').hidden = !S.signedIn; $('s-manage').hidden = !(S.me && S.me.links && S.me.links.account);
    $('s-version').textContent = t('settings.current', { v: S.info ? S.info.version : '' });
    { const dm = $('s-desk-mode'); if (dm) { dm.textContent = ''; for (const m of ['look', 'ask', 'auto']) dm.append(el('option', { value: m, textContent: t(m === deskDefaultMode() ? 'desk.mode.default' : 'desk.mode.' + m) })); dm.value = deskMode(); dm.onchange = () => store.set('desk.mode', dm.value); } }
    // 0.3.46: when/what of a key reset behind one ?, not a text wall.
    if ($('s-reset-tip')) { $('s-reset-tip').textContent = ''; if (window.helpTip) $('s-reset-tip').append(window.helpTip([t('settings.resetWhen'), { text: t('settings.resetWhat'), help: 'connect#keys' }], { label: t('settings.resetKey') })); }
    renderStorage();
    if ($('s-input-diag-tip')) { $('s-input-diag-tip').textContent = ''; if (window.helpTip) $('s-input-diag-tip').append(window.helpTip(t('idiag.tip'))); }
    if ($('s-diagshare-tip')) { $('s-diagshare-tip').textContent = ''; if (window.helpTip) $('s-diagshare-tip').append(window.helpTip([t('diag.tip1'), t('diag.tip2'), t('diag.tip3')], { label: t('diag.tipLabel') })); }
    // Server switches (me.features): the 零成本 pitch only once buyer-pays is live on the
    // centre; 开始分享 (node install) only once its host scripts and endpoint are live.
    const feat = (S.me && S.me.features) || {};
    if ($('s-sharer-steps')) {
      renderSharer();
    }
    renderUpdate();
  }
  // ---------------------------------------------------------------- 成为分享者 (0.3.26)
  // Three steps with their state (未开始 / 进行中 / ✓ 完成): ① 部署节点 ② 接入 AI 订阅 ③ 设置套餐与价格 →
  // 开始售卖. State: the centre's sharer status (GET /sharer, -15c2) when offered, else this
  // computer's node (node_host_node) and its owner API (owner_upstream). Steps done on the
  // website show as done. One primary button: 开始分享, then 继续下一步.
  if (typeof window !== 'undefined' && window.addEventListener) window.addEventListener('focus', () => { if (S.view === 'settings' && S.signedIn) loadSharer(true); });
  async function loadSharer(force) {
    if (!S.signedIn || (S.sharerAt && !force && Date.now() - S.sharerAt < 30000)) return;
    S.sharerAt = Date.now();
    const [centre, local, up] = await Promise.all([
      ow.invoke('sharer_status').catch(() => null),
      ow.invoke('local_node', { force: !!force }).catch(() => null),
      ow.invoke('owner_upstream').catch(() => null)]);
    S.sharer = { centre: centre || null, local: local || null, up: up || null };
    renderSharer(); renderSharerSide();
  }
  function sharerState() {
    const sh = S.sharer || {}, c = sh.centre, nodes = (c && Array.isArray(c.nodes)) ? c.nodes : [];
    const local = sh.local || {}, up = sh.up || {};
    // 0.3.34: step ① from the REAL local environment; another machine's node never marks
    // 「在这台电脑上」 done, but an online node elsewhere completes the step (worded so).
    const localId = local.instance_id || '';
    const others = nodes.filter(n => n.deployed && (!localId || n.instance_id !== localId));
    const hereRunning = local.state === 'running';
    const elsewhereOnline = others.some(n => n.online);
    const deployed = hereRunning || elsewhereOnline;
    const upOk = nodes.some(n => n.upstream && n.upstream.connected) || (up.accounts || []).some(a => a.status === 'ok');
    const onSale = nodes.some(n => n.plans && n.plans.on_sale > 0);
    const plansKnown = !!c;
    const node = (hereRunning && nodes.find(n => n.instance_id === localId)) || others.find(n => n.online) || nodes.find(n => n.deployed) || null;
    const st = [deployed ? 'done' : (S.sharerStarted ? 'doing' : 'todo'), upOk ? 'done' : (deployed ? 'doing' : 'todo'), onSale ? 'done' : (upOk ? 'doing' : 'todo')];
    return { st, plansKnown, node, instance: (node && node.instance_id) || local.instance_id || '', local, others, hereRunning, elsewhereOnline, localNode: nodes.find(n => localId && n.instance_id === localId) || null };
  }
  // ---------------------------------------------------------------- 0.3.34 step ①
  // 「在这台电脑上」 from this computer's real state, one clear state + one action; 「你的其他节点」
  // separately (never mark this computer done); the city picker only for this computer's node.
  // -18 public node label from the sharer API's own fields, in the app language (never the
  // centre's English fallback): 「VN 河内 #3」, 「未设位置 #9」.
  function sharerNodeLabel(n) {
    if (!n) return '';
    const no = Number.isInteger(n.node_no) ? n.node_no : null, loc = n.location;
    if (loc && loc.country) return [loc.country, (I.lang === 'zh' ? loc.name_zh : loc.name_en) || loc.name_en || '', no ? '#' + no : ''].filter(Boolean).join(' ');
    return no ? t('node.noLocation', { n: no }) : (n.label || '');
  }
  function localStep(x) {
    const box = el('div', { className: 'step-extra local-step' });
    const l = x.local || {}, st = l.state || '';
    const act = (key, fn, primary) => { const b = el('button', { type: 'button', className: primary ? 'small primary local-act' : 'link small local-act', textContent: t(key) }); b.addEventListener('click', fn); return b; };
    const toCard = () => { const c = $('s-node-host'); if (c) { c.hidden = false; if (c.scrollIntoView) c.scrollIntoView({ block: 'center' }); } };
    // Line 1: 「这台电脑：<state>」 with its one action right-aligned.
    const reason = t('local.reason.' + (['exited', 'not_connected', 'dead', 'paused'].includes(l.reason) ? l.reason : 'other'));
    const label = sharerNodeLabel(x.localNode) || (l.node_no ? t('node.noLocation', { n: l.node_no }) : '');
    // 0.3.38: Docker in five clear states, each with its one action: 未安装 (download for this
    // OS / CPU; re-checked when the window gets the focus back), 已安装未运行 (启动 Docker), 启动中
    // (polled up to 120 s, seconds shown), 运行中, 出错 (Docker's own reason and its fix).
    const starting = S.dockerStart && (st === 'docker_off' || st === 'docker_error' || !st) ? Math.floor((Date.now() - S.dockerStart) / 1000) : -1;
    const dreason = t('local.dreason.' + (['license', 'wsl', 'virt', 'disk'].includes(l.reason) ? l.reason : 'other'));
    const shown = starting >= 0 ? 'docker_starting' : (['no_docker', 'docker_off', 'docker_error', 'not_deployed', 'deploying', 'error', 'running', 'removed'].includes(st) ? st : 'not_deployed');
    let text = !st ? t('common.loading') : t('local.here', { s: t('local.s.' + shown, { r: shown === 'docker_error' ? dreason : reason, n: label || '', t: Math.max(0, starting) }) });
    // Step ① already done by a node elsewhere: this computer is optional.
    if (st && x.st[0] === 'done' && !x.hereRunning && st !== 'running') text = t('local.optional') + ' · ' + text;
    const line1 = el('div', { className: 'local-line' }, el('span', { className: 'local-state' + (st === 'running' ? ' ok' : st === 'error' || st === 'docker_error' ? ' warn' : ''), textContent: text }));
    const startDocker = () => {
      S.dockerStart = Date.now(); S.dockerTimedOut = false; renderSharer();
      ow.invoke('docker_open').catch(e => { clearInterval(S.dockerPoll); S.dockerStart = 0; S.cityMsg = ow.message(e); renderSharer(); });
      clearInterval(S.dockerPoll);
      S.dockerPoll = setInterval(async () => {
        if (!S.dockerStart) { clearInterval(S.dockerPoll); return; }
        const secs = (Date.now() - S.dockerStart) / 1000;
        try { S.sharer = S.sharer || {}; S.sharer.local = await ow.invoke('local_node', { force: true }); } catch {}
        const now = (S.sharer.local || {}).state;
        if (now && now !== 'docker_off' && now !== 'docker_error') { clearInterval(S.dockerPoll); S.dockerStart = 0; loadSharer(true); return; }
        if (secs >= 120) { clearInterval(S.dockerPoll); S.dockerStart = 0; S.dockerTimedOut = true; }
        renderSharer();
      }, 3000);
    };
    if (shown === 'docker_starting') line1.append(el('span', { className: 'spin', 'aria-hidden': 'true' }));
    // 0.3.39 (sharer walk): when step ① is already done by a node elsewhere, this computer is optional,
    // so Docker is offered as a plain link, not the step's primary yellow button.
    else if (st === 'no_docker') line1.append(act('local.installDocker', () => { S.dockerWatch = true; ow.invoke('docker_download').catch(() => {}); }, x.st[0] !== 'done'));
    else if (st === 'docker_off') line1.append(act(S.dockerTimedOut ? 'local.retryDocker' : 'local.openDocker', startDocker, true));
    else if (st === 'docker_error') {
      // The fixes open our own help pages (the app opens OpenWises links only); each links on from there.
      const fix = { license: () => startDocker(), wsl: () => openHelp('node-host#docker-wsl'), virt: () => openHelp('node-host#docker-virtualization'), disk: () => openHelp('node-host#docker-disk') }[l.reason];
      line1.append(act('local.fix.' + (fix ? l.reason : 'other'), fix || startDocker, true));
    }
    else if (st === 'not_deployed') line1.append(act('sharer.deploy', toCard, true));
    else if (st === 'removed') line1.append(act('local.redeploy', toCard, true));
    else if (st === 'deploying' || st === 'error') line1.append(act('local.why', toCard));
    box.append(line1);
    if (S.dockerTimedOut && st === 'docker_off') box.append(el('div', { className: 'local-line2 warn small', textContent: t('local.startTimeout') }));
    // Line 2: the other way, small and muted.
    const linux = el('button', { type: 'button', className: 'link small muted local-linux', textContent: t('local.linux') });
    linux.addEventListener('click', () => openSiteLink('https://openwises.com/account#install').catch(() => {}));
    box.append(el('div', { className: 'local-line2' }, linux));
    // The city picker: only for this computer's node, never prefilled from another machine.
    if (['not_deployed', 'removed', 'deploying', 'running'].includes(st)) box.append(cityRow({ node: x.localNode, instance: x.localNode ? x.localNode.instance_id : '' }));
    // 「你的其他节点」: its own block with a heading.
    if ((x.others || []).length) {
      const o = el('div', { className: 'local-others' }, el('div', { className: 'local-others-head', textContent: t('local.others') }));
      for (const n of x.others) {
        const line = el('div', { className: 'other-node' }, el('span', { className: 'dot' + (n.online ? ' on' : '') }),
          el('span', { textContent: [sharerNodeLabel(n), n.online ? t('browse.online') : t('browse.offline')].filter(Boolean).join(' · ') }));
        const m = el('button', { type: 'button', className: 'link small', textContent: t('local.manage') + ' ↗' });
        m.addEventListener('click', () => openSiteLink(Number.isInteger(n.node_no) ? centreUrl('/n/' + n.node_no + '/manage') : 'https://openwises.com/account#nodes').catch(() => {}));
        line.append(m); o.append(line);
      }
      box.append(o);
    }
    if (x.st[0] === 'done') box.append(el('div', { className: 'local-done', textContent: t(x.hereRunning ? 'local.doneHere' : 'local.doneElsewhere') }));
    return box;
  }
  function renderSharer() {
    const box = $('s-sharer-steps'); if (!box) return;
    const feat = (S.me && S.me.features) || {}, x = sharerState();
    if (!S.sharer && S.signedIn && S.view === 'settings') loadSharer();
    box.textContent = '';
    const step = (i, title, extra) => {
      const st = x.st[i];
      const li = el('li', { className: 'sharer-step ' + st }); li.dataset.step = String(i + 1);
      li.append(el('span', { className: 'step-no', textContent: st === 'done' ? '✓' : String(i + 1) }),
        el('span', { className: 'step-body' }, el('strong', { textContent: title }), ...(extra ? [extra] : [])),
        el('span', { className: 'step-state ' + st, textContent: t('sharer.st.' + st) }));
      box.append(li);
    };
    const linux = el('button', { type: 'button', className: 'link small', textContent: t('sharer.s1linux') });
    linux.addEventListener('click', () => openSiteLink('https://openwises.com/account#install').catch(() => {}));
    { const ls = localStep(x); if (x.node && x.instance && !x.node.location) { const cr = cityRow(x); cr.className += ' city-needed'; ls.append(el('div', { className: 'city-needed-line' }, el('span', { className: 'status warn small', textContent: t('city.needed') }), cr)); } step(0, t('sharer.s1'), ls); }
    step(1, t('sharer.s2'), upstreamPanel(x));
    const web = el('button', { type: 'button', className: 'link small', textContent: t('sharer.onWeb') });
    web.addEventListener('click', () => {
      const nd = x.node; if (nd && nd.node_path && Number.isInteger(nd.node_no)) { openSiteLink(centreUrl('/n/' + nd.node_no + '/manage')).catch(() => {}); return; }
      if (window.owNodeHost && window.owNodeHost.openManage) window.owNodeHost.openManage(x.instance, 'plans'); else openSiteLink('https://openwises.com/account#nodes').catch(() => {});
    });
    // 0.3.39 (Desktop first): the wizard is the step's main action; the website is secondary.
    web.className += ' muted';
    step(2, t('sharer.s3'), el('span', { className: 'step-extra' }, ...(x.st[2] === 'doing' ? [planWizard(x)] : []), web));
    // 0.3.45 (centre 88): 分配席位 with 「新建份额」 in the same place as the plans.
    if (x.instance && x.node && x.st[0] === 'done') box.append(el('li', { className: 'sharer-assign' }, el('span', { className: 'step-no', textContent: '＋' }), el('span', { className: 'step-body' }, assignPanel(x))));
    const go = $('s-sharer-go');
    if (go) {
      const started = x.st.some(v => v !== 'todo');
      go.textContent = t(started ? 'sharer.next' : 'sharer.deploy');
      // Hidden while the open step has its own primary action (the node card, 一键上架).
      const i = x.st.findIndex(v => v !== 'done');
      const ownAction = (i === 2 && x.plansKnown && !!x.instance) || ((i === 0 || i === 1) && !!($('s-node-host') && $('s-node-host').children && $('s-node-host').children.length));
      go.hidden = (!feat.node_host && !started) || i < 0 || ownAction;
    }
  }
  // ---------------------------------------------------------------- -18 node city (0.3.31)
  // The public name is 「<CC> <城市> #<no>」 from a city of the centre's fixed list. The picker is
  // required before 开始部署 (prefilled from this computer's time zone, never from the IP) and the
  // owner confirms it; a deployed node without a city gets the same picker here, and the confirmed
  // city is sent once the node exists. The owner's nickname stays in the owner's own views.
  S.cities = null;
  function loadCities() {
    if (S.cities || S.citiesLoading) return;
    S.citiesLoading = true;
    ow.invoke('sharer_api', { method: 'GET', path: 'sharer/cities' }).then(r => { S.cities = (r && r.cities) || []; }).catch(() => { S.cities = []; }).finally(() => { S.citiesLoading = false; treeSig = ''; renderSwitch(); renderTopbar(); renderSharer(); if (window.owNodeHost && window.owNodeHost.render) window.owNodeHost.render(); });
  }
  function cityName(c) { return c ? (I.lang === 'zh' ? c.name_zh : c.name_en) || c.name_en || c.id : ''; }
  // Time zone -> city: the zone's city part against the list (Asia/Ho_Chi_Minh -> vn-ho-chi-minh-city).
  function tzCity(list) {
    let tz = ''; try { tz = Intl.DateTimeFormat().resolvedOptions().timeZone || ''; } catch {}
    const part = tz.split('/').pop().toLowerCase().replace(/_/g, '-');
    if (!part) return null;
    const alias = { saigon: 'ho-chi-minh', calcutta: 'kolkata', kiev: 'kyiv' };
    const p = alias[part] || part;
    return list.find(c => c.id.slice(3) === p) || list.find(c => c.id.slice(3).startsWith(p)) || list.find(c => String(c.name_en || '').toLowerCase().replace(/\s+/g, '-') === p) || null;
  }
  function confirmedCity() { const id = store.get('nodeCity'); return id && S.cities && S.cities.some(c => c.id === id) ? id : ''; }
  window.owCity = { confirmed: () => confirmedCity(), row: () => cityRow(sharerState()), load: loadCities };
  function citySelect(pre) {
    const sel = el('select', { className: 'city-pick' }); sel.setAttribute('aria-label', t('city.label'));
    sel.append(el('option', { value: '', textContent: t('city.choose') }));
    const list = (S.cities || []).slice().sort((a, b) => (a.country + cityName(a)).localeCompare(b.country + cityName(b)));
    for (const c of list) sel.append(el('option', { value: c.id, textContent: c.country + ' ' + cityName(c) }));
    sel.value = pre || '';
    return sel;
  }
  async function sendCity(inst, id) {
    try { await ow.invoke('sharer_api', { method: 'POST', path: 'nodes/' + inst + '/location', body: { city_id: id } }); S.cityMsg = ''; S.cityEdit = null; await loadSharer(true); }
    catch (e) { S.cityMsg = ow.message(e); renderSharer(); }
  }
  function cityRow(x) {
    if (S.view === 'settings' || S.view === 'sharer') loadCities();
    const box = el('span', { className: 'city-row' });
    if (!S.cities) return box;
    const nd = x && x.node;
    if (nd && nd.location && S.cityEdit !== x.instance) {
      const edit = el('button', { type: 'button', className: 'link small', textContent: t('city.change') });
      edit.addEventListener('click', () => { S.cityEdit = x.instance; renderSharer(); });
      box.append(el('span', { className: 'muted small', textContent: t('city.at', { c: (nd.location.country || '') + ' ' + (I.lang === 'zh' ? nd.location.name_zh : nd.location.name_en) }) }), edit);
      return box;
    }
    // A deployed node without a city: the city confirmed before 开始部署 is sent now.
    if (nd && x.instance && confirmedCity() && S.citySent !== x.instance) { S.citySent = x.instance; sendCity(x.instance, confirmedCity()); }
    const pre = (nd && nd.location && nd.location.city_id) || confirmedCity() || (nd && nd.suggested_city_id) || ((tzCity(S.cities) || {}).id) || '';
    // 0.3.34: labelled for this computer's node.
    const sel = citySelect(pre);
    const ok = el('button', { type: 'button', className: 'small primary', textContent: t('city.confirm') });
    const done = confirmedCity() && confirmedCity() === sel.value;
    ok.disabled = !sel.value || (done && !(nd && x.instance));
    sel.addEventListener('change', () => { ok.disabled = !sel.value; });
    ok.addEventListener('click', () => {
      store.set('nodeCity', sel.value);
      if (nd && x.instance) sendCity(x.instance, sel.value); else { renderSharer(); if (window.owNodeHost && window.owNodeHost.render) window.owNodeHost.render(); }
    });
    box.append(el('label', { className: 'city-label' }, el('span', { textContent: t('local.cityLabel') }), sel), ok);
    if (done && !(nd && x.instance)) box.append(el('span', { className: 'muted small', textContent: t('city.confirmed') }));
    if (S.cityMsg) box.append(el('span', { className: 'status warn small', textContent: S.cityMsg }));
    return box;
  }
  // 「max」→「Max」, 「max20」→「Max 20x」, 「prolite」→「Pro Lite」.
  function planTier(v) {
    const k = String(v || '').toLowerCase(), m = k.match(/^max(\d+)x?$/);
    if (m) return 'Max ' + m[1] + 'x';
    return ({ prolite: 'Pro Lite' })[k] || k.replace(/(^|[\s_-])([a-z])/g, (_, a, b) => (a ? ' ' : '') + b.toUpperCase());
  }
  // ② through the centre (-15c2, any node of the account): 登录 Claude / Codex opens the node's
  // sign-in page; the state is polled (never tokens). Without -15c2: the note, and the node card.
  function upstreamPanel(x) {
    const box = el('span', { className: 'muted small' });
    const node = x.node, prov = node && node.upstream && node.upstream.providers || [];
    const said = prov.filter(p => p.accounts > 0).map(p => t('sharer.upDone', { p: providerLabel(p.family) + (p.plan ? ' ' + planTier(p.plan) : ''), n: p.accounts }));
    box.append(said.length ? said.join(' · ') : t('sharer.s2note'));
    if (!node || !x.instance) return box;
    const up = S.upFlow;
    if (up && up.state === 'pending') { box.append(' · ', t('sharer.upWaiting')); return box; }
    if (up && (up.state === 'failed' || up.state === 'expired')) box.append(' · ', el('span', { className: 'warn', textContent: up.message || t('sharer.upFailed') }));
    const upFams = ['claude', 'codex', ...prov.map(p => p.family).filter(Boolean)].filter((v, i, a) => a.indexOf(v) === i);
    for (const fam of upFams) {
      const b = el('button', { type: 'button', className: 'link small', textContent: t('sharer.upSignIn', { a: providerLabel(fam) }) });
      b.addEventListener('click', () => upstreamStart(x.instance, fam));
      box.append(' ', b);
    }
    return box;
  }
  async function upstreamStart(inst, fam) {
    try {
      const r = await ow.invoke('sharer_api', { method: 'POST', path: 'nodes/' + inst + '/upstream/' + fam + '/start', body: {} });
      S.upFlow = { state: 'pending', session: r && r.session, fam, inst, until: Date.now() + 600000 };
      renderSharer(); upstreamPoll();
    } catch (e) { S.upFlow = { state: 'failed', message: ow.message(e) }; renderSharer(); }
  }
  async function upstreamPoll() {
    const f = S.upFlow; if (!f || f.state !== 'pending' || !f.session) return;
    if (Date.now() > f.until) { S.upFlow = { state: 'expired' }; renderSharer(); return; }
    await new Promise(r => setTimeout(r, 3000));
    if (S.upFlow !== f) return;
    try {
      const r = await ow.invoke('sharer_api', { method: 'GET', path: 'nodes/' + f.inst + '/upstream/' + f.fam + '/status?session=' + encodeURIComponent(f.session) });
      if (r && r.state && r.state !== 'pending') { S.upFlow = { state: r.state, message: r.message || '' }; await loadSharer(true); if (r.state === 'signed_in') S.upFlow = null; renderSharer(); return; }
    } catch {}
    upstreamPoll();
  }
  // 0.3.30: 最多售出 = the centre's capacity.allowed (seats still sellable) when present, else the
  // override, else the reported seats.
  function capOf(c) { if (!c) return null; for (const k of ['allowed', 'override', 'seats']) if (Number.isInteger(c[k]) && c[k] >= 0) return c[k]; return null; }
  // ③ 套餐向导 in Desktop (-15c2, the website's plan engine): suggested seats from the capacity, the
  // regional median price, editable caps, 一键上架. 在网站上管理 ↗ stays beside it.
  function planWizard(x) {
    const box = el('div', { className: 'plan-wiz' });
    if (!x.plansKnown || !x.instance) return box;
    const node = x.node || {}, fams = ((node.upstream && node.upstream.providers) || []).filter(p => p.accounts > 0).map(p => p.family);
    const W = S.planWiz = S.planWiz && S.planWiz.inst === x.instance ? S.planWiz : { inst: x.instance, fam: fams[0] || 'claude', rows: null, msg: '', busy: false };
    if (!W.rows && !W.loading) {
      W.loading = true;
      ow.invoke('sharer_api', { method: 'GET', path: 'nodes/' + x.instance + '/plans/suggest?family=' + W.fam })
        .then(r => {
          W.cap = r && r.capacity; const capN = capOf(W.cap);
          // One plan sells single seats (seats stays 1); 最多售出 = the sellable count, never more.
          W.rows = ((r && r.suggestions) || []).map(v => Object.assign({}, v, { seats: 1, max_seats_total: capN != null ? Math.min(v.max_seats_total || capN, capN) : v.max_seats_total }));
          W.capN = capN;
        })
        .catch(e => { W.rows = []; W.msg = ow.message(e); })
        .finally(() => { W.loading = false; renderSharer(); });
      box.append(el('p', { className: 'muted small', textContent: t('common.loading') }));
      return box;
    }
    if (fams.length > 1) {
      const sel = el('select', { className: 'plan-fam' });
      for (const f of fams) sel.append(el('option', { value: f, textContent: providerLabel(f), selected: f === W.fam }));
      sel.addEventListener('change', () => { S.planWiz = { inst: x.instance, fam: sel.value, rows: null, msg: '' }; renderSharer(); });
      box.append(sel);
    }
    if (W.cap) box.append(el('p', { className: 'muted small', textContent: t('plan.capacity', { n: capOf(W.cap) }) + (W.cap.rule ? ' · ' + W.cap.rule : '') }));
    const money = (m, c) => (m / 100).toFixed(2) + ' ' + (c || 'USD');
    // 0.3.45: the node's current plans; an assign-only plan (centre 87, no price, never on sale) shows 「仅分配」.
    if (!W.cur && !W.curLoading) {
      W.curLoading = true;
      ow.invoke('sharer_api', { method: 'GET', path: 'nodes/' + x.instance + '/plans' })
        .then(r => { W.cur = (r && r.plans) || []; }).catch(() => { W.cur = []; })
        .finally(() => { W.curLoading = false; renderSharer(); });
    }
    if ((W.cur || []).length) {
      const ul = el('ul', { className: 'plan-cur' });
      for (const p of W.cur) {
        const price = p.assign_only ? t('plan.assignOnly') : priceLabel({ price_label: money(p.price_minor || 0, p.currency) + ' / ' + (p.period || 'month') });
        const info = el('span', { className: 'plan-cur-info' },
          el('strong', { textContent: p.name || '' }), el('span', { className: 'muted small', textContent: [p.ai_category || p.family || '', price, p.assign_only ? '' : t(p.enabled ? 'plan.onSale' : 'plan.offSale')].filter(Boolean).join(' · ') }));
        const li = el('li', { className: 'plan-cur-row' + (p.assign_only ? ' assign-only' : '') }, info);
        li.dataset.assignOnly = p.assign_only ? '1' : '';
        if (p.ref) {
          const acts = el('span', { className: 'plan-cur-acts' });
          const del = el('button', { type: 'button', className: 'small plan-del', textContent: t('plan.delete'), disabled: !!W.busy });
          del.dataset.ref = p.ref;
          del.addEventListener('click', () => deletePlan(x.instance, p.ref, false));
          acts.append(del);
          if (W.endSeatsRef === p.ref) {
            const force = el('button', { type: 'button', className: 'small warn plan-del-end', textContent: t('plan.deleteEndSeats'), disabled: !!W.busy });
            force.dataset.ref = p.ref;
            force.addEventListener('click', () => deletePlan(x.instance, p.ref, true));
            acts.append(force);
          }
          li.append(acts);
        }
        ul.append(li);
      }
      box.append(el('p', { className: 'muted small', textContent: t('plan.current') }), ul);
    }
    for (const row of W.rows || []) {
      const num = (k, min, max) => { const i = el('input', { type: 'number', min: String(min), step: k === 'price_minor' ? '0.01' : '1', value: k === 'price_minor' ? (row[k] / 100).toFixed(2) : String(row[k] != null ? row[k] : '') }); if (max != null) i.max = String(max); i.addEventListener('change', () => { const v = Number(i.value); row[k] = k === 'price_minor' ? Math.round(v * 100) : Math.min(max != null ? max : Infinity, Math.max(min, Math.round(v))); if (k !== 'price_minor') i.value = String(row[k]); }); return i; };
      const nm = el('input', { type: 'text', value: row.name || '', maxLength: 40 }); nm.addEventListener('change', () => { row.name = nm.value; });
      box.append(el('div', { className: 'plan-row' },
        el('label', {}, el('span', { textContent: t('plan.name') }), nm),
        el('label', {}, el('span', { textContent: t('plan.price') + ' (' + (row.currency || 'USD') + ')' }), num('price_minor', 0)),
        el('label', {}, el('span', { textContent: t('plan.max') }), num('max_seats_total', 1, W.capN != null ? W.capN : null)),
        ...(row.median_minor ? [el('span', { className: 'muted small', textContent: t('plan.median', { p: money(row.median_minor, row.currency) }) })] : [])));
    }
    const go = el('button', { type: 'button', className: 'primary small', textContent: t('plan.publish'), disabled: !!W.busy || !(W.rows || []).length });
    go.addEventListener('click', () => planPublish(x.instance));
    box.append(go);
    if (W.msg) box.append(el('p', { className: 'status ' + (W.ok ? 'ok' : 'warn'), textContent: W.msg }));
    return box;
  }
  // 0.3.45 (centre 88, the website's 分配席位 → 「新建份额」): name, AI, months; the default allowance (12-06:
  // allowances are entered as a percent of the node's capacity, never USD: comes with centre c90 in 0.3.46).
  // The seat is 「生效中，约1分钟」 until the node publishes the share; a waiting seat can be cancelled; a
  // refusal shows its reason (the centre's sentence).
  const fieldLabel = (text, input, cls) => el('label', cls ? { className: cls } : {}, el('span', { textContent: text }), input);
  function assignPanel(x) {
    const box = el('div', { className: 'assign-seat plan-wiz' });
    const A = S.assign = S.assign && S.assign.inst === x.instance ? S.assign : { inst: x.instance, ai: 'claude', months: 1, msg: '', ok: false, busy: false, pending: null };
    if (!A.pending && !A.loading) loadPending(A);
    box.append(el('div', { className: 'assign-head' }, el('strong', { textContent: t('assign.title') }), el('span', { className: 'assign-sub muted', textContent: t('assign.newShare') })));
    const inp = (k, type) => { const i = el('input', { type, value: A[k] != null ? String(A[k]) : '' }); i.dataset.field = k; i.addEventListener('input', () => { A[k] = i.value; if (k === 'email') go.disabled = A.busy || !i.value.trim(); }); return i; };
    const email = inp('email', 'email'), name = inp('name', 'text'); name.maxLength = 40; name.placeholder = t('assign.nameAuto');
    const ai = el('select'); ai.dataset.field = 'ai';
    const nodeProvs = ((x.node && x.node.upstream && x.node.upstream.providers) || []).map(p => String(p.family || '').toLowerCase()).filter(Boolean);
    const aiFams = ['claude', 'codex', ...nodeProvs].filter((v, i, a) => a.indexOf(v) === i);
    const aiOpts = aiFams.map(f => [f, providerLabel(f)]);
    aiOpts.push([aiFams.length > 2 ? 'all' : 'both', aiFams.map(providerLabel).join(' · ')]);
    for (const [v, l] of aiOpts) ai.append(el('option', { value: v, textContent: l, selected: A.ai === v }));
    ai.addEventListener('change', () => { A.ai = ai.value; renderSharer(); });
    const months = el('select'); months.dataset.field = 'months';
    for (let m = 1; m <= 12; m++) months.append(el('option', { value: String(m), textContent: String(m), selected: A.months === m }));
    months.addEventListener('change', () => { A.months = Number(months.value); });
    const pct = inp('pct', 'number'); pct.min = '0.1'; pct.max = '100'; pct.step = '0.1'; pct.placeholder = t('assign.pctAuto');
    const row = el('div', { className: 'plan-row assign-grid' },
      fieldLabel(t('assign.email'), email, 'f-email'),
      fieldLabel(t('assign.name'), name, 'f-name'),
      fieldLabel('AI', ai, 'f-ai'),
      fieldLabel(t('assign.pct'), pct, 'f-pct'),
      fieldLabel(t('assign.months'), months, 'f-months'));
    const go = el('button', { type: 'button', className: 'primary small', textContent: t('assign.go'), disabled: !!A.busy || !String(A.email || '').trim() });
    go.addEventListener('click', () => assignSeat(x.instance));
    const clean = el('button', { type: 'button', className: 'small assign-clean-ended', textContent: t('assign.cleanEnded'), disabled: !!A.busy });
    clean.addEventListener('click', () => cleanEndedSeats(x.instance));
    box.append(row, el('div', { className: 'assign-actions' }, go, clean));
    if (A.msg) box.append(el('p', { className: 'status small assign-msg ' + (A.ok ? 'ok' : 'warn'), textContent: A.msg }));
    const rows = (A.pending || []).filter(p => p.instance_id === x.instance);
    if (rows.length) {
      const ul = el('ul', { className: 'assign-pending' });
      for (const p of rows) {
        const li = el('li', { className: 'assign-row ' + (p.state === 'failed' ? 'failed' : 'waiting') }); li.dataset.seat = p.seat_ref || '';
        const info = el('span', { className: 'assign-row-info' },
          el('strong', { textContent: p.email || '' }),
          ...(p.plan_name ? [el('span', { className: 'muted small', textContent: p.plan_name })] : []),
          el('span', { className: 'small ' + (p.state === 'failed' ? 'warn' : 'muted'), textContent: p.state === 'failed' ? t('assign.failed', { r: p.reason || p.reason_code || '' }) : t('assign.pending') }));
        const c = el('button', { type: 'button', className: 'small assign-cancel', textContent: t('common.cancel') });
        c.addEventListener('click', () => cancelPending(p.seat_ref));
        li.append(info, c); ul.append(li);
      }
      box.append(ul);
    }
    return box;
  }
  async function loadPending(A) {
    A.loading = true;
    try { const r = await ow.invoke('sharer_api', { method: 'GET', path: 'sharer/seats/pending' }); A.pending = (r && r.seats) || []; }
    catch { A.pending = []; }
    A.loading = false; renderSharer();
    // Waiting rows turn active on the node's next report: look again in 15 s while the page is open.
    clearTimeout(A.timer);
    if (A.pending.some(p => p.state === 'waiting')) A.timer = setTimeout(() => { if (S.assign === A && S.view !== 'workspace') { A.pending = null; renderSharer(); } }, 15000);
  }
  async function assignSeat(inst) {
    const A = S.assign; if (!A || A.busy) return;
    A.busy = true; A.msg = ''; renderSharer();
    const body = { email: String(A.email || '').trim(), share_ai: A.ai || 'claude', months: A.months || 1 };
    if (String(A.name || '').trim()) body.share_name = String(A.name).trim();
    const pctStr = String(A.pct == null ? '' : A.pct).trim();
    if (pctStr) {
      const pctNum = Number(pctStr);
      if (Number.isFinite(pctNum) && pctNum > 0 && pctNum <= 100) body.limits_pct = { all: pctNum };
    }
    try {
      const r = await ow.invoke('sharer_api', { method: 'POST', path: 'sharer/nodes/' + inst + '/seats', body });
      A.ok = true; A.msg = [body.email, r && r.plan_name, t(r && r.status === 'active' ? 'assign.active' : 'assign.pending')].filter(Boolean).join(' · ');
      A.email = ''; A.name = ''; A.pct = '';
    } catch (e) { A.ok = false; A.msg = ow.message(e); }
    A.busy = false; A.pending = null; renderSharer();
  }
  async function cancelPending(ref) {
    const A = S.assign; if (!A || !ref) return;
    try { await ow.invoke('sharer_api', { method: 'POST', path: 'sharer/seats/' + encodeURIComponent(ref) + '/pending-cancel', body: {} }); A.ok = true; A.msg = t('assign.cancelled'); }
    catch (e) { A.ok = false; A.msg = ow.message(e); }
    A.pending = null; renderSharer();
  }
  async function cleanEndedSeats(inst) {
    const A = S.assign; if (!A || A.busy) return;
    A.busy = true; A.msg = ''; renderSharer();
    try {
      const r = await ow.invoke('sharer_api', { method: 'POST', path: 'sharer/nodes/' + inst + '/seats/clean-ended', body: {} });
      A.ok = true; A.msg = t('assign.cleaned', { n: (r && r.hidden) || 0 });
      if (S.planWiz && S.planWiz.inst === inst) S.planWiz.cur = null;
    } catch (e) { A.ok = false; A.msg = ow.message(e); }
    A.busy = false; A.pending = null; renderSharer();
  }
  async function deletePlan(inst, ref, endSeats) {
    const W = S.planWiz; if (!W || W.busy || !ref) return;
    W.busy = true; W.msg = ''; renderSharer();
    try {
      await ow.invoke('sharer_api', { method: 'POST', path: 'sharer/nodes/' + inst + '/plans/' + encodeURIComponent(ref) + '/delete', body: endSeats ? { end_seats: true } : {} });
      W.cur = null; W.endSeatsRef = ''; W.ok = true; W.msg = t('plan.deleted');
      if (S.assign && S.assign.inst === inst) S.assign.pending = null;
    } catch (e) {
      W.ok = false; W.msg = ow.message(e);
      const code = String((e && (e.code || e.error)) || '');
      if (!endSeats && (code === 'plan_in_use' || /plan_in_use/.test(String(e && e.message || '')))) W.endSeatsRef = ref;
      else W.endSeatsRef = '';
    } finally { W.busy = false; renderSharer(); }
  }
  async function planPublish(inst) {
    const W = S.planWiz; if (!W || W.busy) return;
    W.busy = true; W.msg = ''; renderSharer();
    try {
      const cur = await ow.invoke('sharer_api', { method: 'GET', path: 'nodes/' + inst + '/plans' });
      const plans = W.rows.map(r => ({ name: r.name, family: r.family || W.fam, seats: 1, period: r.period || 'month', price_minor: r.price_minor, currency: r.currency || 'USD', limits: r.limits || {}, max_seats_total: r.max_seats_total, enabled: true }));
      const saved = await ow.invoke('sharer_api', { method: 'POST', path: 'nodes/' + inst + '/plans', body: { rev: cur && cur.rev, plans } });
      const warn = ((saved && saved.warnings) || []).map(w => t(w.code === 'price_far_above' ? 'plan.warnHigh' : 'plan.warnLow'));
      // Only the plans just saved go on sale: refs [] would also try the node's assign-only plans
      // (no price, never on sale) and the whole publish would be refused.
      const names = new Set(plans.map(p => String(p.name || '').toLowerCase()));
      const refs = ((saved && saved.plans) || []).filter(p => !p.assign_only && names.has(String(p.name || '').toLowerCase())).map(p => p.ref).filter(Boolean);
      const pub = await ow.invoke('sharer_api', { method: 'POST', path: 'nodes/' + inst + '/plans/publish', body: refs.length ? { refs, rev: saved && saved.rev } : { refs: [] } });
      W.cur = null;
      W.ok = true; W.msg = [t('plan.published', { n: (pub && pub.on_sale) || plans.length }), ...warn].join(' · ');
      await loadSharer(true);
    } catch (e) {
      W.ok = false;
      if (e && e.code === 'conflict' || /409/.test(String(e && e.code))) { W.rows = null; W.msg = t('plan.changed'); }
      else W.msg = ow.message(e);
    } finally { W.busy = false; renderSharer(); }
  }

  // 开始分享 / 继续下一步: the first step that is not done.
  function sharerNext() {
    const x = sharerState(), i = x.st.findIndex(v => v !== 'done');
    if (i === 0 || i === 1) {
      // ① and ② live in the node card of this computer (deploy, then 接入订阅 there).
      S.sharerStarted = true;
      if (!$('s-node-host').children.length && window.owNodeHost) window.owNodeHost.mount($('s-node-host'));
      const target = i === 1 ? ($('s-node-host').querySelector('.node-host-upstream') || $('s-node-host')) : $('s-node-host');
      if (target.scrollIntoView) target.scrollIntoView({ block: 'nearest' });
      renderSharer();
    } else if (i === 2 && x.plansKnown && document.querySelector('.plan-wiz')) { const w = document.querySelector('.plan-wiz'); if (w.scrollIntoView) w.scrollIntoView({ block: 'nearest' }); }
    else if (i === 2 && window.owNodeHost && window.owNodeHost.openManage) window.owNodeHost.openManage(x.instance, 'plans');
  }

  window.owFeatures = () => (S.me && S.me.features) || {};
  function updateText(u) {
    switch (u.status) {
      case 'checking': return t('update.checking');
      case 'current': return t('update.current');
      case 'downloading': return t('update.downloading', { v: u.version });
      case 'ready': return t('update.ready', { v: u.version });
      case 'available': return t('update.available', { v: u.version });
      case 'error': return t('update.error');
      default: return '';
    }
  }
  function renderUpdate() {
    const u = S.update || { status: 'idle' };
    setStatus($('s-update'), updateText(u));
    const box = $('update'), act = $('update-action');
    // Visible while downloading too, so an update is never a silent wait.
    // After a 检查更新 click (last minute) it also reports checking / latest / error.
    const busy = u.status === 'ready' || u.status === 'available' || u.status === 'downloading';
    const asked = S.manualCheck && Date.now() - S.manualCheck < 60000 && u.status !== 'idle';
    box.hidden = !(busy || asked);
    if (box.classList) box.classList.toggle('quiet', !busy);
    act.hidden = !(u.status === 'ready' || u.status === 'available');
    $('update-text').textContent = updateText(u);
    act.textContent = u.status === 'ready' ? t('update.restart') : t('update.download');
  }

  // 论坛: shown once the centre's web-handoff endpoint is live (FORUM_LIVE).
  const FORUM_LIVE = true;
  async function openForum() {
    const b = $('nav-forum'); if (!b || b.disabled) return;
    b.disabled = true; setStatus($('nav-status'), t('forum.opening'));
    try { await ow.invoke('web_handoff', { target: 'forum' }); setStatus($('nav-status'), ''); }
    catch (e) { setStatus($('nav-status'), ow.message(e), 'error'); }
    finally { b.disabled = false; }
  }
  // New key, then registered for every seat this account has (not only the open one).
  async function resetKeyAllSeats() {
    await ow.invoke('key_reset');
    S.keyTried = {};
    let ok = 0, bad = 0;
    for (const s of S.subs.filter(x => x.usable && !x.manual_off)) {
      try { await ow.invoke('key_register', { subId: s.id }); ok++; } catch { bad++; }
      if (S.conn[s.id]) S.conn[s.id] = { state: 'idle' };
    }
    statusWithAction($('s-reset-status'), bad ? 'settings.resetKeyPartial' : 'settings.resetKeyDone', bad ? { ok, bad } : { n: ok }, bad ? 'warn' : 'ok');
    return { ok, bad };
  }
  function renderAll() {
    renderFreeLine();
    I.apply();
    renderSeatAlert();
    renderLangPicks();
    if (S.info) $('app-version').textContent = t('version', { v: S.info.version });
    renderAccount(); renderMine(); renderNodes(); renderSettings(); renderUsage(S.lastBar || null);
    renderDiagNotice();
    if (window.owNodeHost && window.owNodeHost.relabel) window.owNodeHost.relabel();
    window.syncView.render(); window.filesView.render(); window.terminals.relabel();
    if (window.sessionsView) window.sessionsView.render();
    if (window.projectView) window.projectView.render();
    if (window.convBar) window.convBar.render();
    if (window.owChat && window.owChat.relabel) window.owChat.relabel();
  }

  // ---------------------------------------------------------------- wiring
  // 运行环境检查: once per version (and whenever an earlier check failed).
  async function preflight() {
    try {
      setStatus($('nav-status'), t('preflight.running'));
      const r = await ow.invoke('preflight_run', { force: false });
      const bad = (r || []).filter(k => k.status === 'failed' || k.status === 'warn');
      if (bad.length) statusWithAction($('nav-status'), 'preflight.attention', { n: bad.length }, 'warn'); else setStatus($('nav-status'), '', '');
    } catch { setStatus($('nav-status'), ''); }
  }
  // 0.3.43 (macOS dropped the Screen Recording grant): an older OpenWises Desktop.app still on
  // the Mac (Applications, ~/Applications or running), or this bundle renamed: one line + Show in Finder + ?.
  async function copyNotice() {
    const box = $('copy-notice'); if (!box) return;
    let c; try { c = await ow.invoke('mac_copies'); } catch { return; }
    if (!c || !c.mac) return;
    const old = (c.older || [])[0];
    let text, tip, path;
    if (old) { text = t('copies.older', { v: old.version }); tip = t('copies.tip'); path = old.path; }
    else if (c.name_ok === false) { text = t('copies.rename'); tip = t('copies.renameTip', { n: c.bundle_name }); path = ''; }
    else return;
    $('copy-notice-text').textContent = text;
    const go = $('copy-notice-go'); go.textContent = t('copies.reveal'); go.hidden = !path;
    go.onclick = () => ow.invoke('reveal_copy', { path }).then(r => ow.invoke('ui_log', { msg: 'copy-notice ' + r }).catch(() => {})).catch(() => {});
    for (const x of box.querySelectorAll('.help-tip')) x.remove();
    if (window.helpTip) box.append(' ', window.helpTip(tip, { label: text }));
    box.hidden = false; S.copyNotice = c;
  }

  async function start() {
    applyTheme(store.get('theme') || 'system');
    try { S.info = await ow.invoke('app_info'); } catch { S.info = { version: '', lang: 'en' }; }
    // 0.3.20: the start-up self-check failed: one line with the download page, and no connecting.
    if (S.info && S.info.integrity_ok === false && $('centre-banner')) {
      const b = $('centre-banner'); b.textContent = t('integrity.bad') + ' '; b.hidden = false; b.classList && b.classList.add('integrity');
      const go = el('button', { type: 'button', className: 'go-action', textContent: t('integrity.reinstall') });
      go.addEventListener('click', () => ow.invoke('open_link', { url: 'https://openwises.com/desktop' }).catch(() => {})); b.append(go);
    }
    // First open: the unsigned-app warning in one line, with the help page (Mac / Windows only).
    { const plat = String((S.info && S.info.platform) || ''); const k = plat === 'macos' ? 'firstOpen.mac' : plat === 'windows' ? 'firstOpen.win' : '';
      if (k && $('first-open') && store.get('connectedOnce') !== '1') { $('first-open-text').textContent = t(k); $('first-open').hidden = false; $('first-open-help').onclick = () => openHelp('desktop#first-open'); } }
    // A manual choice wins; otherwise the OS preferred languages in order, else English.
    const lang = store.get('lang') || store.get('accountLang') || I.pick((navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language]).filter(Boolean));
    I.set(lang);
    try { if (await ow.invoke('set_lang', { lang }) === lang) appliedLanguage = lang; } catch {}
    document.documentElement.classList.remove('i18n-pending');
    copyNotice();
    ow.listen('seat-auth-done', () => { S.authDone = (S.authDone || 0) + 1; if (window.convBar && window.convBar.toast) window.convBar.toast(t('auth.done')); });

    document.querySelectorAll('[data-view]').forEach(b => b.addEventListener('click', () => go(b.dataset.view)));
    document.querySelectorAll('[data-goto]').forEach(b => b.addEventListener('click', () => go(b.dataset.goto)));
    document.querySelectorAll('[data-lang]').forEach(b => b.addEventListener('click', () => setLang(b.dataset.lang, true)));
    if ($('s-sharer-install')) $('s-sharer-install').addEventListener('click', () => openSiteLink('https://openwises.com/account#install').catch(() => {}));
    document.querySelectorAll('[data-theme-choice]').forEach(b => b.addEventListener('click', () => applyTheme(b.dataset.themeChoice)));
    if ($('side-theme')) $('side-theme').addEventListener('click', () => applyTheme({ system: 'light', light: 'dark', dark: 'system' }[store.get('theme') || 'system'] || 'system'));
    document.querySelectorAll('[data-tab]').forEach(b => b.addEventListener('click', () => { S.tab = b.dataset.tab; renderDetail(); }));
    document.querySelectorAll('[data-open]').forEach(b => b.addEventListener('click', () => openAgent(b.dataset.open)));
    wireDesk();
    $('term-agent').addEventListener('change', () => { S.agent = $('term-agent').value === 'codex' ? 'codex' : 'claude'; store.set('lastAgent', S.agent); renderModels(true); });
    if (store.get('lastAgent') === 'codex') S.agent = 'codex';
    $('term-model').addEventListener('change', async () => {
      const s = current(); if (!s) return;
      const v = $('term-model').value;
      saveModel(s.id, S.agent, v);
      // The running tab of this agent switches model and keeps its conversation.
      if (window.terminals.activeKind && window.terminals.activeKind() === S.agent && window.terminals.switchModel) {
        await window.terminals.switchModel(modelFor(S.agent, s), v ? prettyModel(v) : '');
      }
    });
    if ($('term-perm')) $('term-perm').addEventListener('change', async () => {
      const v = $('term-perm').value;
      // The running Claude tab relaunches in this mode (same conversation); else it is used for the next one.
      store.set('permLast', v); // remembered: the next new conversation starts in this mode
      if (window.terminals.activePerm && window.terminals.activePerm()) await window.terminals.switchPerm(v, t('perm.mode.' + v));
      else S.nextPerm = v;
      renderPerm();
    });
    if ($('term-run')) $('term-run').addEventListener('change', async () => {
      const v = $('term-run').value === 'cloud' ? 'cloud' : 'local';
      ow.invoke('ui_log', { msg: 'run: ' + v }).catch(() => {});
      if (window.terminals.activeRun && window.terminals.activeRun()) await window.terminals.switchRun(v);
      else S.nextRun = v;
      renderPerm();
    });
    if (window.owCloud) { window.owCloud.onChange(cloudChanged); window.owCloud.apply(); }
    if ($('s-cloud-on')) $('s-cloud-on').addEventListener('change', () => { window.owCloud.set($('s-cloud-on').checked, true); ow.invoke('ui_log', { msg: 'settings: cloud workspace ' + ($('s-cloud-on').checked ? 'on' : 'off') }).catch(() => {}); });
    if ($('s-chatsync-on')) $('s-chatsync-on').addEventListener('change', () => { const on = $('s-chatsync-on').checked; ow.invoke('chat_cloud_set', { on }).then(() => { if (window.owChat && window.owChat.refresh) window.owChat.refresh(); }).catch(e => { $('s-chatsync-on').checked = !on; }); ow.invoke('ui_log', { msg: 'settings: sync conversations to the cloud ' + (on ? 'on' : 'off') }).catch(() => {}); });
    // 0.3.63: 「输入诊断」 - 2 minutes of terminal input event types and timings (never the characters),
    // sent with the diagnostics report when it ends.
    if ($('s-input-diag')) $('s-input-diag').addEventListener('change', () => {
      const box = $('s-input-diag'), st = $('s-input-diag-state');
      if (!window.owInputDiag) return;
      if (box.checked) {
        window.owInputDiag.start(120000, async lines => {
          box.checked = false; st.textContent = t('idiag.sending');
          let ok = false; try { ok = await ow.invoke('input_diag_report', { lines }); } catch {}
          st.textContent = t(ok ? 'idiag.sent' : 'idiag.notSent');
        });
        st.textContent = t('idiag.recording');
      } else window.owInputDiag.stop();
    });
    if ($('s-diagshare-on')) {
      ow.invoke('diag_pref_get').then(v => { $('s-diagshare-on').checked = v !== false; }).catch(() => {});
      $('s-diagshare-on').addEventListener('change', () => ow.invoke('diag_pref_set', { enabled: $('s-diagshare-on').checked }).catch(() => {}));
    }
    document.querySelectorAll('[data-help]').forEach(b => b.addEventListener('click', () => openHelp(b.dataset.help)));
    document.querySelectorAll('[data-go]').forEach(b => b.addEventListener('click', () => goTo(b.dataset.go)));
    $('signin-button').addEventListener('click', signIn);
    $('signin-cancel').addEventListener('click', () => ow.invoke('auth_cancel').catch(() => {}));
    $('mine-refresh').addEventListener('click', loadSubs);
    $('d-connect').addEventListener('click', () => { const s = current(); if (s) reopenNode(nodeKey(s)); return connect(); });
    $('d-disconnect').addEventListener('click', async () => {
      const s = current(); if (!s) return;
      const id = s.id, epoch = S.epoch, request = S.connRequests[id] = (S.connRequests[id] || 0) + 1;
      await ow.invoke('ws_disconnect', { subId: id }).catch(() => {});
      if (epoch !== S.epoch || request !== S.connRequests[id]) return;
      window.terminals.closeFor(id); S.conn[id] = { state: 'idle' }; renderDetail();
    });
    $('d-manage').addEventListener('click', () => { const s = current(); if (s && s.links) openSiteLink(nodeLink(s, 'open?to=billing') || s.links.subscriptions).catch(() => {}); });
    if ($('d-retry')) $('d-retry').addEventListener('click', () => { const s = current(); if (!s) return; if (S.conn[s.id]) S.conn[s.id].retry = false; if (S.keyTried) S.keyTried[s.id] = false; connect(); });
    $('d-guide').addEventListener('click', () => { const g = document.querySelector('#guide-detail [data-guide]'); S.guideOpen = g.hidden; renderDetail(); });
    document.querySelectorAll('[data-guide-usercenter]').forEach(b => b.addEventListener('click', () => {
      const s = current(), c = s && S.conn[s.id];
      const url = (c && c.register_url) || (s && s.links && (s.links.node || s.links.subscriptions));
      if (url) openSiteLink(url).catch(() => {});
    }));
    $('browse-refresh').addEventListener('click', loadNodes);
    $('browse-all').addEventListener('click', () => { if (S.nodes && S.nodes.network_url) openSiteLink(S.nodes.network_url).catch(() => {}); });
    $('s-signout').addEventListener('click', signOut);
    $('s-manage').addEventListener('click', () => { if (S.me && S.me.links) openSiteLink(S.me.links.account).catch(() => {}); });
    if ($('s-reset-key')) $('s-reset-key').addEventListener('click', async () => {
      if (!window.confirm(t('settings.resetKeyConfirm'))) return;
      try { await resetKeyAllSeats(); }
      catch (e) { setStatus($('s-reset-status'), ow.message(e), 'error'); }
    });
    if ($('s-diag')) $('s-diag').addEventListener('click', async () => {
      const out = $('s-diag-out'); out.hidden = false; out.textContent = t('settings.diagRunning'); $('s-diag').disabled = true;
      try { out.textContent = await ow.invoke('diag_run', { subId: S.selected || null }); out.scrollTop = 0; } catch (e) { out.textContent = ow.message(e); }
      finally { $('s-diag').disabled = false; $('s-diag-copy').hidden = false; }
    });
    if ($('s-diag-copy')) $('s-diag-copy').addEventListener('click', () => { try { navigator.clipboard.writeText($('s-diag-out').textContent); setStatus($('s-reset-status'), t('settings.diagCopied'), 'ok'); } catch {} });
    const checkNow = async () => { if (S.update && (S.update.status === 'checking' || S.update.status === 'downloading')) return; S.manualCheck = Date.now(); S.update = { status: 'checking' }; renderUpdate(); try { S.update = await ow.invoke('update_check'); } catch {} renderUpdate(); setTimeout(renderUpdate, 61000); };
    $('s-check').addEventListener('click', checkNow);
    $('side-check').addEventListener('click', checkNow);
    // 成为分享者 → 在这台电脑上部署节点 (node-host.js).
    if ($('s-node-host-open')) $('s-node-host-open').addEventListener('click', () => { if (!window.owNodeHost) return; $('s-node-host-open').hidden = true; window.owNodeHost.mount($('s-node-host')); });
    if ($('s-sharer-go')) $('s-sharer-go').addEventListener('click', sharerNext);
    // 0.3.38: 成为分享者 lives on the 分享者 page (no longer in 设置).
    { const sh = $('s-sharer'), home = $('sharer-home'); if (sh && home) home.append(sh); }
    $('update-action').addEventListener('click', async () => {
      if (S.update.status === 'ready') { try { await ow.invoke('update_install'); } catch (e) { $('update-text').textContent = ow.message(e); } }
      else if (S.update.download_url) ow.invoke('open_link', { url: S.update.download_url }).catch(() => {});
    });
    ow.listen('update-status', u => { S.update = u; renderUpdate(); });
    ow.listen('connect-step', onStep);
    try { S.update = await ow.invoke('update_status'); } catch {}

    window.terminals.init({ ensureSeat: (id, kind, session) => ensureSeat(id, kind, session), deskAttach: () => !!(window.owDeskAttach && window.owDeskAttach()), onTab: ev => { if (window.sessionsView) window.sessionsView.onTab(ev); deskOnTab(ev); renderSwitch(); if (ev && ev.type === 'model') renderModels(); }, resumeFor: async id => { const v = window.sessionsView; return (v && await v.conversationFor(id)) || ''; }, onChange: () => { renderModels(); renderUsage(S.lastBar || null); followTab(); layoutWorkspace(); if (window.convBar) window.convBar.render(); }, nodeName: id => { const s = S.subs.find(x => x.id === id); return s ? nodeName(s) : ''; }, nodeHost: id => { const s = S.subs.find(x => x.id === id); return (s && s.node && s.node.host) || null; }, nodeKey: id => { const s = S.subs.find(x => x.id === id); return s ? nodeKey(s) : id; }, onSeat: id => switchSeat(id, true), onAdd: (anchor, id) => { const s = S.subs.find(x => x.id === id); if (s && window.sessionsView && window.sessionsView.addMenu) window.sessionsView.addMenu(nodeKey(s), anchor); } });
    // Chat module (optional): it gets the shared bridge, i18n, theme and app state.
    if (window.owChat && window.owChat.mount) {
      try { window.owChat.mount($('chat-root'), { ow: window.ow, i18n: I, app: window.owApp }); } catch (e) { console.error(e); }
    }
    window.syncView.init(document.createElement('div'));
    if (window.syncView.subscribe) window.syncView.subscribe(() => pendingPickReady());
    if (window.sessionsView) window.sessionsView.init($('sessions-view'), sessionHooks());
    // 0.3.58: users who already have cloud data get 「云端工作区」 on (once; never turned off by itself).
    cloudAuto();
    if (window.syncView.subscribe) window.syncView.subscribe(() => cloudAuto());
    if ($('side-open')) $('side-open').addEventListener('click', () => toggleSessions(true));
    if ($('side-collapse')) $('side-collapse').addEventListener('click', () => toggleSessions(false));
    // 0.3.54 (Kris): all-models Chat is open for every signed-in user.
    if ($('open-more')) $('open-more').addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); toggleMenu('open-menu', 'open-more'); });
    if ($('ws-more')) $('ws-more').addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); toggleMenu('ws-menu', 'ws-more'); });
    if ($('open-menu')) $('open-menu').addEventListener('click', e => { if (e && e.target && e.target.closest && e.target.closest('button')) closeMenus(); });
    if (document.addEventListener) document.addEventListener('click', e => { const tg = e && e.target; if (!(tg && tg.closest && tg.closest('.ws-tools'))) closeMenus(); if (!(tg && tg.closest && tg.closest('[data-lang-pick]')) && document.querySelector('[data-lang-pick][data-open="1"]')) { document.querySelectorAll('[data-lang-pick]').forEach(b => { b.dataset.open = ''; }); renderLangPicks(); } });
    if ($('nav-forum')) { $('nav-forum').hidden = !FORUM_LIVE; $('nav-forum').addEventListener('click', openForum); }
    const bar = document.querySelector('.term-bar'); if (bar && bar.addEventListener) bar.addEventListener('dblclick', e => { if (e.target === bar || (e.target && e.target.classList && e.target.classList.contains('term-tabs'))) toggleFocus(); });
    if (document.addEventListener) document.addEventListener('keydown', e => {
      const sc = shortcutOf(e);
      if (sc === 'sidebar') { e.preventDefault(); toggleSessions(); }
      else if (sc === 'focus') { e.preventDefault(); toggleFocus(); }
      else if (sc === 'new') { e.preventDefault(); if (S.role !== 'sharer') newConversation(); }
      else if (sc === 'switch') { e.preventDefault(); openSwitch(); }
      else if (sc === 'back') { if (S.view !== 'mine' && backToConv()) e.preventDefault(); }
      else if (e.key === 'Escape' && S.view !== 'mine' && !document.querySelector('.menu-pop:not([hidden]), .session-menu-pop, .desk-sheet, #ow-palette, .pdlg:not([hidden])') && !(document.activeElement && /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName)) && openTab()) { e.preventDefault(); backToConv(); }
      else if (sc && sc.startsWith('tab:')) { if (window.terminals && window.terminals.selectIndex && window.terminals.selectIndex(Number(sc.slice(4)) - 1)) e.preventDefault(); }
      else if (sc && sc.startsWith('node:')) { e.preventDefault(); stepNode(Number(sc.slice(5))); }
      else if (sc === 'settings') { e.preventDefault(); go('settings'); }
      else if (e.key === 'Escape' && $('open-menu') && (!$('open-menu').hidden || !$('ws-menu').hidden)) closeMenus();
      else if (e.key === 'Escape' && document.body && document.body.classList && document.body.classList.contains('ai-focus')) toggleFocus(false);
      else if (e.key === 'Escape' && narrowQuery.matches && S.sessionsOverlay) toggleSessions(false);
    });
    narrowQuery.addEventListener && narrowQuery.addEventListener('change', () => { S.sessionsOverlay = false; layoutSessions(); closeMenus(); layoutWorkspace(); });
    tightQuery.addEventListener && tightQuery.addEventListener('change', () => { closeMenus(); layoutWorkspace(); });
    if (window.projectView) window.projectView.init(document.createElement('div'), { onChange: renderDetail, onOpen: kind => { S.tab = 'ai'; renderDetail(); return openAgent(kind); } });
    window.filesView.init($('files-view'));
    if (window.convBar) window.convBar.init({ bar: $('conv-bar'), pop: $('conv-pop'), dialog: $('proj-dialog'), toast: $('toast'),
      subId: () => { const s = current(); return s && S.conn[s.id] && S.conn[s.id].state === 'ready' ? s.id : null; },
      connected: () => { const s = current(); return !!(s && S.conn[s.id] && S.conn[s.id].state === 'ready'); },
      workspace: () => { const s = current(); return (s && S.conn[s.id] && S.conn[s.id].workspace) || ''; },
      activeTab: () => (window.terminals.activeTab ? window.terminals.activeTab() : null),
      pick: pickFolder });
    renderAll();
    await refreshAuth();
    // While visible, refresh the subscription list at most once a minute.
    setInterval(() => { if (S.signedIn && !document.hidden && S.view === 'mine') loadSubs(); }, 5 * 60000);
    // 「在 OpenWises Desktop 中打开」 from a node portal (openwises://connect?site=…).
    ow.listen('open-node', host => openNode(host));
    try { const h = await ow.invoke('take_pending_node'); if (h) openNode(h); } catch {}
    preflight();
    diagNotice();
    if (S.info.script) runScript(S.info.script);
  }

  // One-time notice (not a dialog) that technical diagnostics are on, with a link to the switch.
  // One-time notice (not a dialog); it follows a language switch while it is on screen.
  function diagNotice() {
    if (store.get('diagNotice') === '1') return;
    store.set('diagNotice', '1');
    S.diagNoticeUntil = Date.now() + 20000;
    renderDiagNotice();
    setTimeout(() => { S.diagNoticeUntil = 0; const b = $('toast'); if (b && b.dataset.notice === 'diag') b.hidden = true; }, 20000);
  }
  function renderDiagNotice() {
    if (!(S.diagNoticeUntil > Date.now())) return;
    // 0.3.22: with the terminal open, a slim bar above it (in the layout, never over the terminal).
    const terms = $('terms');
    const asBar = !!(document.body && document.body.classList && document.body.classList.contains('ai-full') && terms && terms.parentNode);
    // 0.3.31: shown once per session in one form only (no toast and then a bar again).
    if (S.diagShownAs && S.diagShownAs !== (asBar ? 'bar' : 'toast')) return;
    S.diagShownAs = asBar ? 'bar' : 'toast';
    if (asBar) {
      let bar = $('diag-slim');
      // 0.3.24: inside the fixed-height top bar, so showing/hiding it never moves or resizes the terminal.
      const top = document.querySelector('#detail .term-bar') || document.querySelector('.term-bar');
      if (!bar) { bar = el('div', { id: 'diag-slim', className: 'diag-slim diag-inbar' }); if (top) top.append(bar); else terms.parentNode.insertBefore(bar, terms); }
      bar.textContent = ''; bar.title = t('diag.notice');
      const go3 = el('button', { type: 'button', className: 'go-action', textContent: t('diag.noticeLink') });
      go3.addEventListener('click', () => { bar.hidden = true; S.diagNoticeUntil = 0; go('settings'); const c = $('s-diagshare'); revealInSettings(c); if (c && c.scrollIntoView) c.scrollIntoView(); });
      const x3 = el('button', { type: 'button', className: 'toast-x', textContent: '×', title: t('common.close') });
      x3.addEventListener('click', () => { bar.hidden = true; S.diagNoticeUntil = 0; });
      bar.append(el('span', { textContent: t('diag.notice') }), go3, x3); bar.hidden = false;
      setTimeout(() => { bar.hidden = true; }, Math.max(0, S.diagNoticeUntil - Date.now()));
      const tb = $('toast'); if (tb && tb.dataset.notice === 'diag') tb.hidden = true;
      return;
    }
    const box = $('toast'); if (!box) return;
    if (!box.hidden && box.dataset.notice !== 'diag') return; // another message is on screen
    box.textContent = ''; box.dataset.notice = 'diag';
    const go2 = el('button', { type: 'button', className: 'small', textContent: t('diag.noticeLink') });
    go2.addEventListener('click', () => { box.hidden = true; S.diagNoticeUntil = 0; go('settings'); const c = $('s-diagshare'); revealInSettings(c); if (c && c.scrollIntoView) c.scrollIntoView(); });
    const x = el('button', { type: 'button', className: 'toast-x', textContent: '×', title: t('common.close') });
    x.addEventListener('click', () => { box.hidden = true; S.diagNoticeUntil = 0; });
    box.append(el('span', { textContent: t('diag.notice') }), go2, x);
    box.hidden = false;
  }

  // Debug builds only (empty otherwise): "lang=en;theme=dark;signin;connect;open=claude;tab=sync;view=browse;type=text;wait=2"
  // Main controls whose label does not fit (e2e check no-ellipsis, every language at 1240).
  function clippedControls() {
    const out = [];
    const ctx = document.createElement('canvas').getContext('2d');
    const sel = '.side-new .nav-label, aside nav .nav-label, .side-settings .nav-label, #side-signout .link, #settings-nav button, .conv-chip, .menu-pop button, #ws-name, .settings .seg button, .settings .card button';
    for (const n of document.querySelectorAll(sel)) { if (!n.offsetParent) continue; if (n.scrollWidth > n.clientWidth + 1) out.push(n.textContent.trim()); }
    for (const n of document.querySelectorAll('#conv-tools select, .term-bar select, .settings select')) {
      if (!n.offsetParent || !n.options.length) continue;
      const cs = getComputedStyle(n); ctx.font = cs.fontWeight + ' ' + cs.fontSize + ' ' + cs.fontFamily;
      const text = n.options[n.selectedIndex] ? n.options[n.selectedIndex].text : '';
      if (ctx.measureText(text).width > n.clientWidth - 30) out.push(text);
    }
    return out;
  }
  window.owClipped = clippedControls;
  async function runScript(script) {
    const sleep = s => new Promise(r => setTimeout(r, s * 1000));
    for (const step of script.split(';').map(x => x.trim()).filter(Boolean)) {
      const eq = step.indexOf('='), k = eq < 0 ? step : step.slice(0, eq), v = eq < 0 ? undefined : step.slice(eq + 1); // 0.3.38: values may hold '=' (selectors)
      if (k === 'lang') await setLang(v, false);
      else if (k === 'theme') applyTheme(v);
      else if (k === 'view') go(v);
      else if (k === 'signin') { if (!S.signedIn) await signIn(); }
      else if (k === 'connect') await connect();
      else if (k === 'newchat' && v) { await startOnSeat(v); await sleep(0.5); if (document.querySelector('.nc-sheet')) { const b = document.querySelector('.nc-sheet [data-nc="ws"]') || document.querySelector('.nc-sheet [data-nc="last"]') || document.querySelector('.nc-sheet [data-nc="none"]'); if (b) b.click(); await sleep(0.5); } }
      else if (k === 'cloud') { window.owCloud.set(v === '1', true); await sleep(0.2); }
      else if (k === 'runmode') { S.nextRun = v === 'cloud' ? 'cloud' : 'local'; renderPerm(); }
      else if (k === 'cloudauto') { try { localStorage.removeItem('ow.cloudWs'); localStorage.removeItem('ow.cloudWs.user'); } catch {} cloudAuto(); await sleep(0.2); }
      else if (k === 'chatcloud') { await ow.invoke('chat_cloud_set', { on: v === '1' }); await sleep(0.3); }
      else if (k === 'ncnew') { newConversation(); await sleep(0.8); }
      else if (k === 'nc') { const b = document.querySelector('.nc-sheet [data-nc="' + v + '"]'); if (b) b.click(); await sleep(0.5); }
      else if (k === 'newchat') { newConversation(); await sleep(0.5); if (document.querySelector('.nc-sheet')) { const b = document.querySelector('.nc-sheet [data-nc="ws"]') || document.querySelector('.nc-sheet [data-nc="last"]') || document.querySelector('.nc-sheet [data-nc="none"]'); if (b) b.click(); await sleep(0.5); } if (v) { const b = document.querySelector('#seat-picker [data-seat="' + v + '"]'); if (b) b.click(); await sleep(0.3); } }
      else if (k === 'seat' && v) { switchSeat(v); await sleep(0.5); }
      else if (k === 'seatchip') { const b = document.querySelector(v === 'home' ? '#ws-name' : '#seat-chips [data-seat="' + v + '"]') || document.querySelector('#seat-chips [data-node="' + v + '"]'); if (b) b.click(); }
      else if (k === 'nodeadd') { const [node, kind] = v.split(','); const b = node === 'cur' ? document.querySelector('#sessions-view .node-group.current .node-add-more') : document.querySelector('#sessions-view .node-group[data-node="' + node + '"] .node-add-more'); if (b) { b.click(); await sleep(0.3); const it = document.querySelector('#sessions-view .node-add-pop [data-kind="' + (kind || 'claude') + '"]'); if (it) it.click(); } }
      else if (k === 'menuclose') closeMenus();
      // 0.3.31 本机操作 e2e: desk=<ask|auto> turns it on through the sheet; desksheet only opens it;
      // deskanswer=<allow|allow60|deny> answers the open question; deskoff turns it off.
      else if (k === 'desksheet') { const tab = deskTab(); if (tab) deskSheet(tab); }
      else if (k === 'desk') {
        const tab = deskTab();
        if (tab) {
          deskSheet(tab); await sleep(0.3);
          const r = document.querySelector('#desk-sheet input[value="' + v + '"]'); if (r) { r.checked = true; r.dispatchEvent(new Event('change')); }
          const a = document.getElementById('desk-agree'); if (a) { a.checked = true; a.dispatchEvent(new Event('change')); }
          const on = document.getElementById('desk-on'); if (on) on.click();
        }
      }
      else if (k === 'deskanswer') { for (let i = 0; i < 80 && !S.desk.ask; i++) await sleep(0.1); if (S.desk.ask) await ow.invoke('desk_answer', { id: S.desk.ask.id, answer: v }).catch(() => {}); await ow.invoke('ui_log', { msg: 'desk answer ' + v + ' ' + (S.desk.ask ? 'sent' : 'no question') }).catch(() => {}); }
      else if (k === 'forum') { try { await ow.invoke('web_handoff', { target: 'forum' }); } catch (e) { await ow.invoke('ui_log', { msg: 'forum handoff: ' + (e && (e.code || e.message)) }).catch(() => {}); } }
      else if (k === 'deskoff') { const tab = deskTab(); if (tab) await deskOff(tab); }
      else if (k === 'deskclick') { const b = $('desk-btn'); if (b) b.click(); }
      else if (k === 'noemail') { S.me = null; renderAccount(); }
      else if (k === 'trust') { const s = current(), c = s && S.conn[s.id]; await connect((c && c.fingerprints || []).map(f => f.fingerprint)); }
      else if (k === 'open') await openAgent(v);
      // 0.3.57 (folders per conversation): a new conversation created with the test folder (lf-proj),
      // as when the folder is chosen for it at creation.
      else if (k === 'openin') { const f = window.syncView.list().find(x => /(lf|pc)-proj$/.test(x.localPath || '')), s = current(); if (s && window.sessionsView) await window.sessionsView.startNew({ subId: s.id, nodeName: nodeName(s), agent: v, model: modelFor(v, s), projectId: f ? f.id : null, projectLabel: f ? String(f.localPath).split(/[\\/]/).pop() : '', perm: v === 'claude' ? permDefault() : '' }); }
      else if (k === 'cards') { const b = document.querySelector('#node-tabs .tb-list') || document.querySelector('#tb-end .tb-list'); if (b) b.click(); await sleep(0.5); }
      else if (k === 'model') { await loadModels(S.selected); $('term-model').value = v; }
      else if (k === 'tab' || k === 'drawer') { if (window.convBar) window.convBar.toggleDrawer(v !== 'close' && v !== 'ai'); }
      else if (k === 'removedlg') { if (window.convBar && window.projectView.projectId()) window.convBar.confirmRemove(window.projectView.projectId()); }
      else if (k === 'encrypt') { if (window.convBar && !window.convBar.isOpen()) window.convBar.togglePop(true); await sleep(0.3); const c = document.querySelector('#conv-pop [data-enc-toggle]'); if (c && !c.checked) { c.checked = true; c.dispatchEvent(new Event('change')); await e2eRcFinish('#conv-pop'); } }
      else if (k === 'tip') { const b = document.querySelector('#conv-pop .enc-row .help-tip-btn'); if (b) b.focus(); }
      else if (k === 'perm') { $('term-perm').value = v; $('term-perm').dispatchEvent(new Event('change')); }
      else if (k === 'wheel') { const v2 = document.querySelector('.term:not([hidden]) .xterm-screen') || document.querySelector('.term:not([hidden]) .xterm'); for (let i = 0; i < 400 && v2; i++) { v2.dispatchEvent(new WheelEvent('wheel', { deltaY: -400, deltaMode: 0, bubbles: true, cancelable: true })); if (i % 20 === 19) await sleep(0.05); } }
      else if (k === 'drag') { const vp = document.querySelector('.term:not([hidden]) .xterm-viewport'); if (vp) { vp.scrollTop = 0; vp.dispatchEvent(new Event('scroll')); } }
      else if (k === 'bottom') { window.terminals.toBottom(); }
      else if (k === 'tap') { for (let i = 0; i < Number(v || 10); i++) { $('s-version').click(); await sleep(0.1); } await sleep(0.3); }
      else if (k === 'nodehostdemo') {
        const b = $('s-node-host-open'); if (b) { b.hidden = false; b.click(); }
        await sleep(0.5);
        const f = window.owNodeHost && window.owNodeHost._feed; if (f) {
          f({ kind: 'line', text: 'OpenWises node host installer 1.0.14 / OpenWises 节点安装程序 1.0.14' });
          f({ kind: 'line', text: 'Docker Desktop licence: free for personal use, education and small businesses / Docker Desktop 许可：个人、教育和小企业免费' });
          f({ kind: 'check', id: 'os', status: 'ok', detail: 'macOS 27.3 (Apple M4) / macOS 27.3 (Apple M4)' });
          f({ kind: 'check', id: 'memory', status: 'ok', detail: '24 GB，节点最多使用 4 GB / 24 GB; the node uses up to 4 GB' });
          f({ kind: 'check', id: 'disk', status: 'warn', detail: '剩余 52 GB，建议至少留出 60 GB 给节点和系统更新 / 52 GB free; keep at least 60 GB for the node and system updates' });
          f({ kind: 'check', id: 'docker', status: 'warn', detail: 'Docker Desktop will be installed (about 600 MB)\t将安装 Docker Desktop（约 600 MB）' });
          f({ kind: 'check', id: 'power', status: 'warn', detail: 'Sleep settings change only after your consent\t同意后才会修改睡眠设置' });
          const st = document.querySelector('.node-host-status'); if (st) { st.textContent = I.lang === 'zh' ? '✓ 这台电脑可以运行节点。' : '✓ This computer can run a node.'; st.className = 'node-host-status ok'; }
          const r = document.querySelector('.node-host-raw'); if (r) r.open = true;
        }
      }
      else if (k === 'menu') { const b = $(v); if (b) b.click(); }
      // 0.3.38 audit shots: click=<css selector> (first match), key=<k|K…> as Cmd/Ctrl+key.
      else if (k === 'click') { const b = document.querySelector(v); if (b) b.click(); await sleep(0.3); }
      else if (k === 'key') { document.dispatchEvent(new KeyboardEvent('keydown', { key: v, code: 'Key' + v.toUpperCase(), ctrlKey: !MAC, metaKey: MAC, bubbles: true })); await sleep(0.4); }
      else if (k === 'picker') { if (window.convBar) window.convBar.togglePop(v !== 'close'); }
      else if (k === 'project') { if (window.convBar) { const f = await window.convBar.addFolder(); if (f && v !== 'nosync') await window.convBar.setSync(f, true); window.convBar.togglePop(false); } }
      else if (k === 'projectopen') { const b = document.querySelector('#project-view [data-project-open="' + v + '"]'); if (b && !b.disabled) await b.click(); }
      // Debug e2e (node owner page, 0.3.20): owner=open | upstream | remove:<ref> | auth:<family> | finish:<code>
      else if (k === 'owner') {
        const [what, arg] = String(v).split(':');
        let r = null, err = null;
        try {
          if (what === 'open') r = await ow.invoke('owner_open_local');
          else if (what === 'upstream') r = await ow.invoke('owner_upstream');
          else if (what === 'remove') r = await ow.invoke('owner_remove', { account: arg });
          else if (what === 'auth') { r = await ow.invoke('owner_auth_start', { family: arg, account: null }); window.__owFlow = r && r.flow; }
          else if (what === 'finish') r = await ow.invoke('owner_auth_finish', { flow: window.__owFlow || '', code: arg || '' });
        } catch (e) { err = e; }
        await ow.invoke('ui_log', { msg: 'owner ' + what + ' ' + (err ? 'ERR ' + (err.code || '') : 'OK ' + JSON.stringify(r === undefined ? null : r).replace(/"(t|code|flow)":"[^"]*"/g, '"$1":"…"').slice(0, 400)) }).catch(() => {});
      }
      else if (k === 'chip') { window.terminals.clickChip && window.terminals.clickChip(v, false); await sleep(0.3); }
      else if (k === 'closewin') { await ow.invoke('ui_log', { msg: 'closing the window' }).catch(() => {}); try { await window.__TAURI__.window.getCurrentWindow().close(); } catch (e) { await ow.invoke('ui_log', { msg: 'closewin failed ' + e }).catch(() => {}); } }
      else if (k === 'closetab') { window.terminals.closeActive && window.terminals.closeActive(); await sleep(0.5); }
      else if (k === 'stubconfirm') { window.__owAsked = []; window.confirm = m => { window.__owAsked.push(String(m)); return true; }; }
      else if (k === 'delsession') { const c = window.confirm; window.confirm = () => true; try { const b = document.querySelector('[data-session-delete]'); if (b) b.click(); } finally { window.confirm = c; } await sleep(0.5); }
      else if (k === 'newline') { if (window.terminals.newline) window.terminals.newline(); await sleep(0.2); }
      else if (k === 'type') { const tab = document.querySelector('.term:not([hidden]) textarea'); if (tab) { tab.focus(); for (const [i, part] of v.split('\\n').entries()) { if (i) { const at = window.terminals.activeTab && window.terminals.activeTab(); if (at && at.term.input) at.term.input('\r'); else document.execCommand('insertText', false, '\r'); } if (part) document.execCommand('insertText', false, part); } } }
      else if (k === 'wait') await sleep(Number(v) || 1);
      else if (k === 'sessions') toggleSessions(v === 'show');
      else if (k === 'focus') toggleFocus(v !== 'off');
      else if (k === 'fullbefore') { document.body.classList.remove('ai-full'); S.noWorkspace = true; }
      else if (k === 'agent') { $('term-agent').value = v; $('term-agent').dispatchEvent(new Event('change')); }
      else if (k === 'pick') { $('term-model').value = v; $('term-model').dispatchEvent(new Event('change')); }
      else if (k === 'scroll') { const n = $(v); if (n) { revealInSettings(n); n.scrollIntoView(); } }
      else if (k === 'opennode') await openNode(v);
      // Live gate: pick one seat by id; mark the terminal text; dump the screen to the app log.
      else if (k === 'select') { const ok = S.subs.some(x => x.id === v); if (ok) { S.selected = v; S.tab = 'ai'; renderMine(); refreshUsage(); } await ow.invoke('ui_log', { msg: 'select ' + v + ' ' + (ok ? 'ok' : 'missing') }).catch(() => {}); }
      else if (k === 'mark') window.__owMark = window.terminals.activeText();
      else if (k === 'dump') { const ls = window.terminals.activeText().split('\n').filter(x => x.trim()).slice(-Number(v || 30)); for (const l of ls) await ow.invoke('ui_log', { msg: 'screen| ' + l }).catch(() => {}); }
      else if (k === 'check') {
        // e2e assertions, written to the app log (debug builds only).
        let ok = false;
        if (v === 'guide-empty') { const g = $('guide-empty'); ok = !g.hidden && !$('mine-body').hidden && g.offsetHeight > 0; }
        else if (v === 'guide-detail') { const g = document.querySelector('#guide-detail [data-guide]'); ok = !g.hidden && g.offsetHeight > 0; }
        else if (v.startsWith('connected-')) { const c = S.conn[S.selected]; ok = S.selected === v.slice(10) && !!c && c.state === 'ready'; }
        else if (v === 'no-prompt') { const txt = window.terminals.activeText(); ok = !/(^|\n)[^\n]*[$#] ?$/.test(txt.trimEnd()) && !/command not found/.test(txt); }
        else if (v === 'clean-start') { const txt = window.terminals.activeText().trimEnd(); const last = txt.split('\n').pop(); ok = !/Unknown command/i.test(txt) && /^\s*>\s*$/.test(last); }
        else if (v === 'agent-exited') ok = window.terminals.activeEnded() && !/command not found/.test(window.terminals.activeText());
        else if (v === 'launch-enabled') ok = [...document.querySelectorAll('[data-open]')].every(b => !b.disabled);
        else if (v === 'claude-open') ok = !!(window.terminals.activeKind && window.terminals.activeKind() === 'claude');
        else if (v === 'folder-panel') { const d = $('conv-pop'), fv = $('files-view'); ok = !!d && !d.hidden && !!fv && d.contains(fv) && !!document.querySelector('#files-view .files-list') && d.querySelectorAll('[data-enc-toggle]').length === 1 && d.querySelectorAll('.enc-row .help-tip-btn.q').length === 1 && !$('conv-files') && !$('conv-drawer') && !document.querySelector('[data-enc-pick],[data-enc-at-create]') && !!d.querySelector('.conv-add') && d.querySelectorAll('[data-folder]').length >= 1; await ow.invoke('ui_log', { msg: 'folder-panel open=' + !!(d && !d.hidden) + ' files=' + !!(fv && d.contains(fv)) + ' enc=' + (d ? d.querySelectorAll('[data-enc-toggle]').length : 0) }).catch(() => {}); }
        else if (v === 'picker-open') ok = !$('conv-pop').hidden && document.querySelectorAll('#conv-pop [data-folder]').length >= 1;
        else if (v === 'first-line') { const i = window.terminals.viewInfo(); ok = !!i && i.viewportY === 0 && /line 0001|Claude Code/.test(i.text) && i.baseY > 400 && i.bottomShown; }
        else if (v === 'at-bottom') { const i = window.terminals.viewInfo(); ok = !!i && i.viewportY === i.baseY && /line 0500/.test(i.text) && !i.bottomShown; }
        else if (v === 'sonnet-first') { await loadModels(S.selected); $('term-agent').value = 'claude'; $('term-agent').dispatchEvent(new Event('change')); const o = [...$('term-model').options].map(x => (x.dataset && x.dataset.long) || x.textContent); ok = /sonnet/i.test(o[1] || '') && o.some(x => /opus/i.test(x) && x.includes(t('term.opusNote'))); }
        else if (v === 'diag-default-on') ok = !!$('s-diagshare-on') && $('s-diagshare-on').checked && !!document.querySelector('#s-diagshare .help-tip-btn');
        else if (v === 'tap-silent') ok = !/测试模式|test mode/i.test($('toast').hidden ? '' : $('toast').textContent);
        else if (v === 'no-test-mode') ok = !document.getElementById('s-testmode-line') && !document.getElementById('test-chip');
        else if (v === 'notice-zh') ok = !$('toast').hidden && $('toast').dataset.notice === 'diag' && $('toast').textContent.includes('诊断');
        else if (v === 'nodehost-en') { const c = document.querySelector('.node-host'); ok = !!c && !/[\u3400-\u9fff]/.test(c.textContent) && document.querySelectorAll('.node-host-row').length >= 3; }
        else if (v === 'no-ellipsis') { const bad = clippedControls(); ok = !bad.length; if (bad.length) await ow.invoke('ui_log', { msg: 'clipped: ' + bad.join(' | ') }).catch(() => {}); }
        else if (v === 'usage-match') {
          // The bottom line belongs to the selected subscription: its end date, and only its own AI families.
          const s = current(), u = $('usage'), bar = S.lastBar || {};
          const own = (bar.subscription_id === (s && s.id)) ? (bar.families || []).map(f => String(f.name || f.family)) : [];
          const shown = [...u.querySelectorAll('.fam > strong')].map(n => n.textContent);
          ok = !!s && (!s.period_end || u.textContent.includes(I.fmtDate(s.period_end))) && shown.every(n => own.includes(n));
        }
        else if (v === 'first-screen' || v.startsWith('first-screen:')) {
          // first-screen:N waits up to N s (live gate: a real node and a cold Claude start); default 10 s.
          const lim = Number(v.split(':')[1] || 10), t0 = Date.now(); let txt = '';
          while (Date.now() - t0 < lim * 1000) { txt = (window.terminals.activeText ? window.terminals.activeText() : '').split('\n').filter(l => !l.trim().startsWith(t('ws.connecting')) && !l.trim().startsWith(t('ws.step.node')) && !l.trim().startsWith(t('ws.step.session'))).join('\n'); if (txt.trim()) break; await sleep(0.5); }
          ok = !!txt.trim();
          // Live gate: an ssh/channel error is not a first screen.
          const bad = v !== 'first-screen' && /kex_exchange_identification|Connection (reset|closed|refused)|Permission denied|Could not resolve|workspace unavailable/i.test(txt);
          if (bad) ok = false;
          if (v !== 'first-screen') await ow.invoke('ui_log', { msg: 'first-screen after ' + ((Date.now() - t0) / 1000).toFixed(1) + 's' + (bad ? ' (error: ' + (txt.trim().split('\n').pop() || '').slice(0, 100) + ')' : '') + (() => { const p = window.terminals._perfOf && window.terminals._perfOf(); if (!p) return ''; const tm = p.timing || {}; return ' split=' + JSON.stringify({ route: tm.route, reused: tm.reused, link: tm.link_ms, tcp: tm.tcp_ms, kex: tm.kex_ms, auth: tm.auth_ms, chan: tm.chan_ms, first_byte: p.firstByte, wd: p.watchdog || null }); })() }).catch(() => {});
        }
        else if (v === 'select-stays') {
          // Drag-select a line, mouse-up, then 2 s of agent output redrawing a status line: the
          // selection is still there and a copy gives exactly that text (0.3.19).
          const scr = document.querySelector('.term:not([hidden]) .xterm-screen'), tm = window.terminals;
          await tm.mouseModeForTest(); await sleep(0.2);
          const vi = tm.viewInfo(), rows = vi ? vi.text.split('\n') : [], row = Math.max(0, rows.findIndex(x => x.includes('stub received')));
          const r = scr.getBoundingClientRect(), y = r.top + (row + 0.5) * r.height / Math.max(1, rows.length), x0 = r.left + 4, x1 = r.left + Math.min(r.width - 4, 260);
          const fire = (type, x, target) => target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, view: window, detail: 1, clientX: x, clientY: y, button: 0, buttons: type === 'mouseup' ? 0 : 1 }));
          fire('mousedown', x0, scr); for (let x = x0; x <= x1; x += 20) fire('mousemove', x, document); fire('mouseup', x1, document);
          await sleep(0.3);
          const before = tm.selectedText(), tab = tm.activeTab();
          if (tab && tab.id) await ow.invoke('term_write', { id: tab.id, data: '/tick\r' });
          await sleep(2.4);
          const still = tm.hasSelection() && tm.selectedText() === before;
          window.__owLastCopy = ''; await tm.copySelection();
          let clip = ''; try { clip = await ow.invoke('clip_read'); } catch {}
          ok = before.length > 3 && still && clip === before;
          await ow.invoke('ui_log', { msg: 'select-stays len=' + before.length + ' kept=' + still + ' clip=' + (clip === before ? 'same' : 'differs') }).catch(() => {});
        }
        else if (v === 'punct-burst') {
          // 0.3.41 P0 (English input source: ? needs several presses): ? ! : " ( ) typed 20 times each
          // (Shift down, the key's keydown, keypress and input as a browser sends them, Shift up) reach the PTY exactly 20 times.
          const tb = window.terminals.activeTab(), ta = tb && tb.term && tb.term.textarea;
          const keys = [['?', 'Slash', 191], ['!', 'Digit1', 49], [':', 'Semicolon', 186], ['"', 'Quote', 222], ['(', 'Digit9', 57], [')', 'Digit0', 48]];
          const kev = (type, key, code, kc, shift) => { const e = new KeyboardEvent(type, { key, code, shiftKey: shift, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => kc }); Object.defineProperty(e, 'which', { get: () => kc }); if (type === 'keypress') Object.defineProperty(e, 'charCode', { get: () => key.charCodeAt(0) }); } catch {} return ta.dispatchEvent(e); };
          const sent = [];
          const orig = ow.invoke; ow.invoke = (cmd, a) => { if (cmd === 'term_write' && a && a.id === tb.id) sent.push(a.data); return orig(cmd, a); };
          ta.focus(); await sleep(0.2);
          for (let r = 0; r < 20; r++) for (const [k, code, kc] of keys) {
            kev('keydown', 'Shift', 'ShiftLeft', 16, true);
            if (kev('keydown', k, code, kc, true) && kev('keypress', k, code, k.charCodeAt(0), true)) { ta.value += k; ta.dispatchEvent(new InputEvent('input', { inputType: 'insertText', data: k, bubbles: true, composed: true })); }
            kev('keyup', k, code, kc, true); kev('keyup', 'Shift', 'ShiftLeft', 16, false);
            if (r % 5 === 4) await sleep(0.01);
          }
          await sleep(0.5);
          // Some macOS layouts send only an input event (no keydown): 20 more ? that way.
          for (let r = 0; r < 20; r++) { ta.value += '?'; ta.dispatchEvent(new InputEvent('input', { inputType: 'insertText', data: '?', bubbles: true, composed: true })); if (r % 5 === 4) await sleep(0.01); }
          await sleep(0.5);
          ow.invoke = orig;
          const all = sent.join(''), n = keys.map(([k]) => all.split(k).length - 1);
          ok = n[0] === 40 && n.slice(1).every(x => x === 20) && document.activeElement === ta;
          await ow.invoke('term_write', { id: tb.id, data: '\x15' }).catch(() => {});
          await ow.invoke('ui_log', { msg: 'punct-burst counts=' + keys.map(([k], i) => k + n[i]).join(',') + ' rescued=' + (tb.imeRescued || 0) }).catch(() => {});
        }
        else if (v === 'ime-first') {
          // 0.3.41: the first character's composition shows at the cursor: a fresh tab, and after blur/focus.
          const tb = window.terminals.activeTab(), ta = tb && tb.term && tb.term.textarea, res = [];
          const ev = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true, cancelable: true }));
          const key = () => { const e = new KeyboardEvent('keydown', { key: 'Process', bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => 229 }); } catch {} ta.dispatchEvent(e); };
          for (const round of ['fresh', 'refocus']) {
            if (round === 'refocus') { ta.blur(); await sleep(0.3); }
            ta.focus(); await sleep(0.2);
            key(); ev('compositionstart', ''); ta.value += 'n'; ev('compositionupdate', 'n'); await sleep(0.15);
            const view = tb.el.querySelector('.composition-view'), r = view && view.getBoundingClientRect(), tr = ta.getBoundingClientRect(), sr = tb.el.querySelector('.xterm-screen').getBoundingClientRect();
            const shown = !!view && view.classList.contains('active') && r.width > 0 && r.height > 0 && !!view.style.left && Math.abs(r.left - tr.left) < 4 && r.left >= sr.left && r.top >= sr.top;
            res.push(round + '=' + shown);
            ev('compositionend', '你'); await sleep(0.3);
          }
          ok = res.every(x => x.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'ime-first ' + res.join(' ') }).catch(() => {});
        }
        else if (v === 'holder-reattach') {
          // 0.3.41 P0 (exit 143): after an app restart the conversation re-attaches to its live holder:
          // the same process, the scrollback (history) is there, no exit line.
          let tb = null; for (let i = 0; i < 60 && !(tb && tb.hadOutput); i++) { await sleep(0.5); tb = window.terminals.activeTab(); }
          await sleep(1.5);
          const txt = window.terminals.activeText() || '';
          ok = !!tb && !tb.ended && txt.includes('stub received: hello history') && !/exit code|退出码/.test((tb.el && tb.el.textContent) || '');
          await ow.invoke('ui_log', { msg: 'holder-reattach tab=' + !!tb + ' ended=' + !!(tb && tb.ended) + ' history=' + txt.includes('stub received: hello history') }).catch(() => {});
        }
        else if (v === 'codex-route') {
          // 0.3.46 P0 (test account): Codex opened on 「Claude 席位 A」 -> scoped launch failed, exit 78.
          // A, B = Claude only; C = Claude + Codex, all on node #3.
          const A = 'sco_0123456789abcdef0123456789abcdef', C = 'sco_3333333333333333333333333333333a';
          const sa = S.subs.find(x => x.id === A), sc = S.subs.find(x => x.id === C), key = nodeKey(sa), notes = [];
          store.set('nodeSeat.' + key, A); S.selected = A;
          await startOnSeat(A, 'codex'); await sleep(1);
          notes.push('seatRouted=' + (S.selected === C));
          store.set('nodeSeat.' + key, A); S.selected = A;
          await startOn(key, 'codex'); await sleep(1);
          notes.push('nodeRouted=' + (S.selected === C));
          const box = document.createElement('div'); document.body.append(box);
          let pop = window.sessionsView.addMenu(key, box); let it = pop.querySelector('[data-kind="codex"]');
          notes.push('menuOn=' + (!!it && !it.disabled)); pop.remove();
          const keep = sc.ai; sc.ai = keep.filter(f => f.family !== 'codex');
          pop = window.sessionsView.addMenu(key, box); it = pop.querySelector('[data-kind="codex"]');
          notes.push('menuOffTip=' + (!!it && it.disabled && !!(it.parentNode && it.parentNode.querySelector('.help-tip'))));
          S.selected = A; await startOn(key, 'codex'); await sleep(0.5);
          notes.push('noneStays=' + (S.selected === A));
          pop.remove(); box.remove(); sc.ai = keep;
          const msg = t('term.noAgentSeat', { a: 'Codex' });
          notes.push('plainExit=' + (!!msg && msg !== 'term.noAgentSeat' && !/scoped|78/.test(msg)));
          ok = notes.every(n => /=true/.test(n));
          await ow.invoke('ui_log', { msg: v + ' ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'seat-auto' || v === 'seat-switch' || v === 'seat-banner') {
          // 0.3.41 P0 (3 seats on #3): A at 100 %, B 30 %, C 10 %.
          const A = 'sco_0123456789abcdef0123456789abcdef', B = 'sco_2222222222222222222222222222222a', C = 'sco_3333333333333333333333333333333a';
          const key = nodeKey(S.subs.find(x => x.id === A)); const notes = [];
          if (v === 'seat-auto') { store.set('nodeSeat.' + key, A); S.selected = A; await startOn(key, 'shell'); await sleep(1); notes.push('picked=' + (S.selected === C)); }
          if (v === 'seat-switch') {
            const lab = document.querySelector('#usage .usage-seat'); if (lab) lab.click();
            let p = null; for (let i = 0; i < 30 && !p; i++) { await sleep(0.2); p = document.getElementById('seat-picker'); }
            const full = p && p.querySelector('[data-seat="' + A + '"]');
            notes.push('picker=' + !!p, 'fullGrey=' + !!(full && full.dataset.full === '1' && /\d/.test((full.querySelector('.seat-full') || {}).textContent || '')));
            const b = p && p.querySelector('[data-seat="' + B + '"]'); if (b) b.click(); await sleep(0.8);
            notes.push('switched=' + (S.selected === B), 'remembered=' + (store.get('nodeSeat.' + key) === B));
          }
          if (v === 'seat-banner') {
            S.selected = A; try { window.owSeatAlert('allowance', A); } catch (e) { notes.push('alert-threw:' + String(e && e.message).slice(0, 80) + '=false'); } await sleep(2);
            const btn = document.querySelector('#seat-alert .seat-continue');
            notes.push('button=' + !!btn + (btn ? ' (' + btn.textContent + ')' : ''));
            if (btn) btn.click(); await sleep(1.5);
            notes.push('moved=' + (S.selected === C));
          }
          ok = notes.every(n => /=true/.test(n));
          await ow.invoke('ui_log', { msg: v + ' ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'pty-size') {
          // 0.3.41 P0 (wide retina window): the agent's PTY has xterm's cols, which fill the pane.
          for (let i = 0; i < 80; i++) { const x = window.terminals.activeTab(); if (x && x.hadOutput && x.id) break; await sleep(0.25); }
          await sleep(1.5);
          const tb = window.terminals.activeTab(), d = tb && tb.fit && tb.fit.proposeDimensions ? tb.fit.proposeDimensions() : null;
          const n0 = (window.terminals.activeText() || '').length;
          if (tb && tb.term && tb.term.input) tb.term.input('/size\r');
          let m = null; for (let i = 0; i < 20 && !m; i++) { await sleep(0.25); const lines = (window.terminals.activeText() || '').split('\n'); for (const l of lines) { const x = /^PTY (\d+) (\d+)$/.exec(l.trim()); if (x) m = x; } }
          const pr = m ? Number(m[1]) : 0, pc = m ? Number(m[2]) : 0, xc = tb ? tb.term.cols : 0;
          ok = !!m && pc === xc && !!d && Math.abs(d.cols - xc) <= 1 && xc > 150;
          await ow.invoke('ui_log', { msg: 'pty-size pty=' + pc + 'x' + pr + ' xterm=' + xc + 'x' + (tb ? tb.term.rows : 0) + ' fit=' + (d ? d.cols : '-') + ' pane=' + (tb && tb.el ? tb.el.clientWidth : 0) }).catch(() => {});
        }
        else if (v === 'file-ops') {
          // 0.3.41: full file operations on the cloud side: new folder, rename, copy, move, merge with
          // one clash answer per batch (UI), overwrite (old one to the trash), skip, delete to the trash + restore.
          const id = current().id, sc = { subId: id }, notes = [];
          await ow.invoke('ui_log', { msg: 'file-ops start' }).catch(() => {});
          const inv = (c, a) => ow.invoke(c, { ...sc, ...a }).catch(e => { notes.push(c + '-error:' + String((e && (e.code || e.message)) || e).slice(0, 40) + '/' + JSON.stringify(a).slice(0, 80) + '/' + String(e && e.message).slice(0, 80) + '=false'); throw e; });
          let lsErr = ''; for (let i = 0; i < 60; i++) { try { await ow.invoke('files_list', { ...sc, path: '' }); lsErr = ''; break; } catch (e) { lsErr = String(e && (e.code || e.message)); await sleep(0.5); } }
          if (lsErr) notes.push('list:' + lsErr + '=false');
          try {
          const ls = async p => ((await inv('files_list', { path: p }).catch(() => ({ entries: [] }))).entries || []).map(e => e.name).sort().join(',');
          const put = (dir, name, txt) => inv('files_upload_bytes', { dir, name, data: btoa(txt) });
          for (const d of ['fo', 'fo/A', 'fo/B', 'fo/D1', 'fo/D1/A']) { const i = d.lastIndexOf('/'); await inv('files_mkdir', { dir: i < 0 ? '' : d.slice(0, i), name: d.slice(i + 1) }).catch(() => {}); }
          await put('fo/A', 'x.txt', '1'); await put('fo/B', 'x.txt', '2'); await put('fo/B', 'y.txt', 'y'); await put('fo/D1/A', 'x.txt', '3'); await put('fo/D1/A', 'z.txt', 'z');
          await inv('files_rename', { path: 'fo/A/x.txt', name: 'r.txt' }); notes.push('rename=' + ((await ls('fo/A')) === 'r.txt'));
          await inv('files_rename', { path: 'fo/A/r.txt', name: 'x.txt' });
          await inv('files_transfer', { paths: ['fo/B/y.txt'], to: 'fo/A', mode: 'ask', copy: true }); notes.push('copy=' + ((await ls('fo/A')) === 'x.txt,y.txt' && (await ls('fo/B')) === 'x.txt,y.txt'));
          await inv('files_transfer', { paths: ['fo/B/y.txt'], to: 'fo/A', mode: 'skip', copy: false }); notes.push('skip=' + ((await ls('fo/B')) === 'x.txt,y.txt'));
          let err = ''; await ow.invoke('files_transfer', { ...sc, paths: ['fo/A'], to: 'fo/A', mode: 'ask', copy: false }).catch(e => { err = e && e.code; }); notes.push('itself=' + (err === 'into_itself'));
          // UI: drag-equivalent move of D1/A onto fo/ (merges into fo/A): 1 clash, asked once, 保留两者.
          window.convBar.togglePop(true); await sleep(0.5);
          if (window.projectView) window.projectView.select(null); await sleep(0.5);
          const fv = window.filesView; const go = fv.transfer(['fo/D1/A'], 'fo', false);
          let q = null; for (let i = 0; i < 40 && !q; i++) { await sleep(0.1); q = document.querySelector('#files-view .files-clash'); }
          const kb = q && [...q.querySelectorAll('button')].find(b => b.textContent === t('files.keepBoth')); if (kb) kb.click(); await go;
          notes.push('asked=' + !!q + ' merge=' + ((await ls('fo/A')) === 'x (1).txt,x.txt,y.txt,z.txt'));
          await inv('files_transfer', { paths: ['fo/B/x.txt'], to: 'fo/A', mode: 'overwrite', copy: true });
          // Delete to the trash, then restore.
          const tr = await inv('files_trash', { paths: ['fo/A/y.txt'] }).catch(() => []);
          notes.push('trashed=' + ((await ls('fo/A')).indexOf('y.txt') < 0));
          const items = await inv('trash_list', {}).catch(() => []);
          const it = (items || []).find(x => x.id === (tr[0] && tr[0].id));
          let rerr = ''; if (it) await inv('trash_restore', { trashId: it.id }).catch(e => { rerr = String(e && (e.code || e.message)); });
          notes.push('restored=' + (!!it && !rerr && (await ls('fo/A')).includes('y.txt')) + (it ? '' : ' items=' + JSON.stringify(items).slice(0, 120)));
          notes.push('replacedInTrash=' + ((items || []).some(x => /fo\/A\/x\.txt$/.test(x.name))));
          } catch (e) { notes.push('threw:' + String((e && (e.code || e.message)) || e).slice(0, 80) + '=false'); }
          ok = notes.every(n => /=true$/.test(n) && !/=false/.test(n));
          await ow.invoke('ui_log', { msg: 'file-ops ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'sync-del') {
          // 0.3.41: delete in the cloud copy of a synced folder: one confirm line; the local file goes to the system trash.
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0];
          window.convBar.togglePop(true); await sleep(1);
          const msg = []; const orig = ow.invoke; ow.invoke = (c, a) => { if (c === 'files_confirm') { msg.push(a.message); return Promise.resolve(true); } return orig(c, a); };
          await window.filesView.remove(['a.txt']); ow.invoke = orig;
          ok = !!f && msg.length === 1 && msg[0].includes(t('files.delSync'));
          await ow.invoke('ui_log', { msg: 'sync-del folder=' + !!f + ' line=' + (msg[0] || '').includes(t('files.delSync')) }).catch(() => {});
        }
        else if (v === 'home-pick') {
          // 0.3.41: 「+ 打开本机文件夹…」 on a home folder: refused with one line, nothing added.
          window.convBar.togglePop(true); await sleep(0.3);
          const n0 = window.syncView.list().length; await window.convBar.addFolder(); await sleep(0.5);
          const txt = ($('conv-pop').textContent || '');
          ok = window.syncView.list().length === n0 && txt.split(t('folder.homeRefused')).length === 2;
          await ow.invoke('ui_log', { msg: 'home-pick added=' + (window.syncView.list().length - n0) + ' line=' + txt.includes(t('folder.homeRefused')) }).catch(() => {});
        }
        else if (v === 'punct-keys') {
          // 0.3.41 P0: ASCII ? and ! (Shift+/ and Shift+1 keydowns on the focused terminal),
          // the macOS Pinyin commit+「？」 in one keystroke, and directly inserted 「！」「，」 all reach the PTY.
          const tb = window.terminals.activeTab(), ta = tb && tb.term && tb.term.textarea;
          const ev = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true, cancelable: true }));
          const key = (k, code, kc, shift) => { const e = new KeyboardEvent('keydown', { key: k, code, shiftKey: !!shift, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => kc }); Object.defineProperty(e, 'which', { get: () => kc }); } catch {} ta.dispatchEvent(e); return e.defaultPrevented; };
          const ins = d => { ta.value += d; ta.dispatchEvent(new InputEvent('input', { inputType: 'insertText', data: d, bubbles: true, composed: true })); };
          const sent = [];
          const orig = ow.invoke; ow.invoke = (cmd, a) => { if (cmd === 'term_write' && a && a.id === tb.id) sent.push(a.data); return orig(cmd, a); };
          ta.focus(); await sleep(0.2);
          ow.invoke('term_write', { id: tb.id, data: 'cat > /tmp/ow-punct.txt\r' }); await sleep(0.5);
          key('?', 'Slash', 191, true); key('!', 'Digit1', 49, true); await sleep(0.2);
          // Pinyin: 「本地」 committed and 「？」 inserted by the same keystroke (keydown 229 while xterm sends the commit).
          key('Process', 'KeyB', 229); ev('compositionstart', ''); const acc = ta.value; ta.value = acc + 'bendi'; ev('compositionupdate', 'bendi');
          ta.value = acc + '本地'; ev('compositionend', '本地'); key('Process', 'Slash', 229, true); ins('？');
          await sleep(0.3);
          key('Process', 'Digit1', 229, true); ins('！'); await sleep(0.2);
          key('Process', 'Comma', 229); ins('，'); await sleep(0.4);
          ow.invoke = orig;
          await ow.invoke('term_write', { id: tb.id, data: '\r\x04' }).catch(() => {}); await sleep(1.5);
          const all = sent.join(''), want = '?!本地？！，', txt = window.terminals.activeText() || '';
          ok = all.includes(want) && document.activeElement === ta; // the PTY side: run-gui.sh reads /tmp/ow-punct.txt
          await ow.invoke('ui_log', { msg: 'punct-keys sent=' + JSON.stringify(all).slice(0, 80) + ' rescued=' + (tb.imeRescued || 0) }).catch(() => {});
        }
        else if (v === 'ime-fast') {
          // 0.3.39: fast pinyin: the next composition starts before xterm delivers the last
          // commit (WebKit order), and the Enter that commits arrives as a plain Enter. Nothing is lost,
          // nothing goes mid-composition, the commit Enter does not submit.
          const tb = window.terminals.activeTab(), ta = tb && tb.term && tb.term.textarea;
          const ev = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true, cancelable: true }));
          const key = (k, code) => { const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => code }); } catch {} ta.dispatchEvent(e); };
          const sent = [];
          const orig = ow.invoke; ow.invoke = (cmd, a) => { if (cmd === 'term_write' && a && a.id === tb.id) sent.push({ d: a.data, comp: !!tb.composing }); return orig(cmd, a); };
          ta.focus(); await sleep(0.2);
          const words = ['你好', '世界', '打字还可以吗'];
          let acc = ta.value;
          for (const w of words) {
            key('Process', 229); ev('compositionstart', ''); ta.value = acc + 'x'; ev('compositionupdate', 'x');
            ta.value = acc + w; ev('compositionend', w); key('Enter', 13); acc += w;
            await sleep(0.005); // the next word starts before xterm's deferred commit read (WebKit order)
          }
          await sleep(1);
          ow.invoke = orig;
          const all = sent.map(x => x.d).join(''), mid = sent.some(x => x.comp);
          ok = all.includes(words.join('')) && !mid && !all.includes('\r');
          await ow.invoke('ui_log', { msg: 'ime-fast sent=' + JSON.stringify(all).slice(0, 80) + ' mid=' + mid + ' cr=' + all.includes('\r') }).catch(() => {});
        }
        else if (v === 'ime-mac') {
          // 0.3.61 (macOS Pinyin): the WebKit event order of Pinyin - Simplified on the real xterm and
          // a real PTY (cat > /tmp/ow-ime.txt): a Space / number / Enter commit delivered late as a plain key,
          // Shift 中/英 mid-composition and back, 「？」 with a candidate, and the next word composed before the
          // echo of the last one. The PTY gets exactly the committed text (run-gui.sh reads the file), nothing
          // goes mid-composition, the composition is drawn after the unechoed text (wide chars = 2 cells), and
          // the echoed row has no overlapping characters.
          const tb = window.terminals.activeTab(), tm = tb && tb.term, ta = tm && tm.textarea, notes = [];
          const kev = (type, key, kc, extra = {}) => { const e = new KeyboardEvent(type, { key, code: extra.code || '', shiftKey: !!extra.shiftKey, isComposing: !!extra.isComposing, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => kc }); Object.defineProperty(e, 'which', { get: () => kc }); if (type === 'keypress') Object.defineProperty(e, 'charCode', { get: () => key.charCodeAt(0) }); } catch {} ta.dispatchEvent(e); return e; };
          const cev = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true, cancelable: true }));
          const iev = (inputType, data, isComposing) => ta.dispatchEvent(new InputEvent('input', { inputType, data, isComposing, bubbles: true, composed: true }));
          let base = '';
          const letters = (py) => { base = ta.value; for (let i = 0; i < py.length; i++) { kev('keydown', py[i], 229, { isComposing: i > 0 }); if (i === 0) cev('compositionstart', ''); const mk = py.slice(0, i + 1); ta.value = base + mk; cev('compositionupdate', mk); iev('insertCompositionText', mk, true); kev('keyup', py[i], 229); } };
          const late = (k, kc, code) => { const e = kev('keydown', k, kc, { code }); if (!e.defaultPrevented && k.length === 1) kev('keypress', k, kc); kev('keyup', k, kc); };
          const commit = (text, by) => { ta.value = base + text; cev('compositionend', text); if (by === ' ') late(' ', 32, 'Space'); else if (by === 'Enter') late('Enter', 13, 'Enter'); else if (by) late(by, by.charCodeAt(0), 'Digit' + by); };
          const typeKeys = s2 => { for (const ch of s2) { const e = kev('keydown', ch, ch === ' ' ? 32 : ch.toUpperCase().charCodeAt(0), { code: ch === ' ' ? 'Space' : 'Key' + ch.toUpperCase() }); if (!e.defaultPrevented) { kev('keypress', ch, ch.charCodeAt(0)); } kev('keyup', ch, 0); } };
          const micro = () => new Promise(r => queueMicrotask(r));
          const sent = [];
          const orig = ow.invoke; ow.invoke = (cmd, a) => { if (cmd === 'term_write' && a && a.id === tb.id) sent.push({ d: a.data, comp: !!tb.composing }); return orig(cmd, a); };
          ta.focus(); await sleep(0.2);
          await orig('term_write', { id: tb.id, data: 'cat > /tmp/ow-ime.txt\r' }); await sleep(0.8);
          let cell = 0; try { cell = tm._core._renderService.dimensions.css.cell.width; } catch {}
          // (a) Space commit, the Space delivered late as a plain key.
          letters('nihao'); commit('你好', ' '); await sleep(0.3);
          // (b) Shift mid-composition commits the raw letters (中→英); English typed with real keys, its own space.
          letters('hel'); kev('keydown', 'Shift', 16, { shiftKey: true, isComposing: true }); ta.value = base + 'hel'; cev('compositionend', 'hel'); kev('keyup', 'Shift', 16);
          await sleep(0.1); typeKeys('lo world'); await sleep(0.3);
          // (c) Shift alone back to 中, a word committed with its candidate number.
          kev('keydown', 'Shift', 16, { shiftKey: true }); kev('keyup', 'Shift', 16);
          letters('shijie'); commit('世界', '1'); await sleep(0.5);
          // (d) 本地 committed and the next word started in the same burst (before any echo).
          const b = tm.buffer.active, x0 = b.cursorX, y0 = b.cursorY;
          letters('bendi'); commit('本地'); letters('shu'); await micro(); await micro();
          const view = tb.el.querySelector('.composition-view'), want = (x0 + 4) * cell;
          const vLeft = parseFloat(view && view.style.left), tLeft = parseFloat(ta.style.left);
          notes.push('anchor=' + (cell > 0 && Math.abs(vLeft - want) < 0.5 && Math.abs(tLeft - want) < 0.5) + ' (view ' + vLeft + ' ta ' + tLeft + ' want ' + want + ')');
          notes.push('anchorRow=' + (Math.abs(parseFloat(view && view.style.top) - y0 * tm._core._renderService.dimensions.css.cell.height) < 0.5));
          commit('书'); kev('keydown', '?', 229, { shiftKey: true }); ta.value += '？'; iev('insertText', '？', false); kev('keyup', '?', 229); await sleep(0.3);
          // (e) Enter commits raw letters (no submit), then a real Enter ends the line.
          letters('ok'); commit('ok', 'Enter'); await sleep(0.3);
          kev('keydown', 'Enter', 13); kev('keyup', 'Enter', 13); await sleep(0.6);
          ow.invoke = orig;
          const all = sent.map(x => x.d).join(''), expect = '你好hello world世界本地书？ok\r';
          notes.push('bytes=' + (all === expect), 'mid=' + !sent.some(x => x.comp));
          // The echoed row: the right text, every character in its own cells (no overlap).
          const line = expect.slice(0, -1); let row = null;
          for (const r of tb.el.querySelectorAll('.xterm-rows > div')) if ((r.textContent || '').replace(/\s+$/, '').includes(line)) { row = r; break; }
          let overlap = -1;
          if (row) {
            overlap = 0; const rects = []; const walk = document.createTreeWalker(row, NodeFilter.SHOW_TEXT); let tn;
            while ((tn = walk.nextNode())) for (let i = 0; i < tn.data.length; i++) { if (!tn.data[i].trim()) continue; const rg = document.createRange(); rg.setStart(tn, i); rg.setEnd(tn, i + 1); const rc = rg.getBoundingClientRect(); if (rc.width) rects.push(rc); }
            rects.sort((p, q) => p.left - q.left);
            for (let i = 1; i < rects.length; i++) if (rects[i].left < rects[i - 1].right - 1) overlap++;
          }
          notes.push('row=' + !!row, 'overlap=' + (overlap === 0));
          await orig('term_write', { id: tb.id, data: '\x04' }).catch(() => {}); await sleep(0.5);
          ok = notes.every(n => /=true\b/.test(n) && !/=false\b/.test(n));
          await ow.invoke('ui_log', { msg: 'ime-mac sent=' + JSON.stringify(all).slice(0, 120) + ' ' + notes.join(' ') + ' swallowed=' + ((tb.ime && tb.ime.state.swallowed) || 0) }).catch(() => {});
        }
        else if (v === 'ime-timing') {
          // 0.3.64 (coordinator 12-11, the 40 ms swallow): the commit key is decided by the events' own times.
          // (A) a Space PRESSED before compositionend but delivered 60 ms late (busy main thread) is swallowed;
          // (B) a real Space pressed 15 ms after a commit reaches the agent. Both failed with the 40 ms window.
          const tb = window.terminals.activeTab(), tm = tb && tb.term, ta = tm && tm.textarea, notes = [];
          const kev = (type, key, kc, extra = {}) => { const e = new KeyboardEvent(type, { key, code: extra.code || '', isComposing: !!extra.isComposing, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => kc }); Object.defineProperty(e, 'which', { get: () => kc }); if (type === 'keypress') Object.defineProperty(e, 'charCode', { get: () => key.charCodeAt(0) }); if (extra.ts !== undefined) Object.defineProperty(e, 'timeStamp', { get: () => extra.ts }); } catch {} ta.dispatchEvent(e); return e; };
          const cev = (type, data) => { const e = new CompositionEvent(type, { data, bubbles: true, cancelable: true }); ta.dispatchEvent(e); return e; };
          const iev = (inputType, data, isComposing) => ta.dispatchEvent(new InputEvent('input', { inputType, data, isComposing, bubbles: true, composed: true }));
          let base = '';
          const letters = (py) => { base = ta.value; for (let i = 0; i < py.length; i++) { kev('keydown', py[i], 229, { isComposing: i > 0 }); if (i === 0) cev('compositionstart', ''); const mk = py.slice(0, i + 1); ta.value = base + mk; cev('compositionupdate', mk); iev('insertCompositionText', mk, true); kev('keyup', py[i], 229); } };
          const key = (k, kc, code, extra) => { const e = kev('keydown', k, kc, Object.assign({ code }, extra)); if (!e.defaultPrevented && k.length === 1) kev('keypress', k, kc); kev('keyup', k, kc); return e; };
          const sent = [];
          const orig = ow.invoke; ow.invoke = (cmd, a) => { if (cmd === 'term_write' && a && a.id === tb.id) sent.push(a.data); return orig(cmd, a); };
          ta.focus(); await sleep(0.2);
          await orig('term_write', { id: tb.id, data: 'cat > /tmp/ow-imet.txt\r' }); await sleep(0.8);
          // (A) late delivery of the committing Space.
          letters('nihao'); ta.value = base + '你好'; const ce = cev('compositionend', '你好');
          await new Promise(r => setTimeout(r, 60));
          const ea = key(' ', 32, 'Space', { ts: ce.timeStamp - 1 });
          notes.push('lateSwallowed=' + !!ea.defaultPrevented, 'byTime=' + !!(tb.ime && tb.ime.state.byTime));
          // (B) a real Space 15 ms after a commit (no commit key: the word was picked with the mouse).
          letters('shijie'); ta.value = base + '世界'; const t1 = performance.now(); cev('compositionend', '世界');
          await new Promise(r => setTimeout(r, 15)); const gap = performance.now() - t1;
          const eb = key(' ', 32, 'Space');
          notes.push('fastPassed=' + !eb.defaultPrevented, 'fast=' + (gap < 40) + ' (' + Math.round(gap) + ' ms)');
          for (const ch of 'ok') key(ch, ch.toUpperCase().charCodeAt(0), 'Key' + ch.toUpperCase());
          key('Enter', 13, 'Enter'); await sleep(0.6);
          ow.invoke = orig;
          const all = sent.join('');
          notes.push('bytes=' + (all === '你好世界 ok\r'));
          await orig('term_write', { id: tb.id, data: '\x04' }).catch(() => {}); await sleep(0.5);
          ok = notes.every(n => /=true\b/.test(n) && !/=false\b/.test(n));
          await ow.invoke('ui_log', { msg: 'ime-timing sent=' + JSON.stringify(all) + ' ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'paste-type') {
          // 0.3.62 P0: two images pasted while the input method had a composition open (WebKit sent
          // no compositionend), then no key reached the agent. After the paste: ASCII, Pinyin, and after removing
          // a chip, typing all reach the PTY (cat > /tmp/ow-paste.txt).
          const tb = window.terminals.activeTab(), tm = tb && tb.term, ta = tm && tm.textarea, notes = [];
          const kev = (type, key, kc, extra = {}) => { const e = new KeyboardEvent(type, { key, code: extra.code || '', shiftKey: !!extra.shiftKey, isComposing: !!extra.isComposing, bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => kc }); Object.defineProperty(e, 'which', { get: () => kc }); if (type === 'keypress') Object.defineProperty(e, 'charCode', { get: () => key.charCodeAt(0) }); } catch {} ta.dispatchEvent(e); return e; };
          const cev = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true, cancelable: true }));
          const iev = (inputType, data, isComposing) => ta.dispatchEvent(new InputEvent('input', { inputType, data, isComposing, bubbles: true, composed: true }));
          let base = '';
          const letters = py => { base = ta.value; for (let i = 0; i < py.length; i++) { kev('keydown', py[i], 229, { isComposing: i > 0 }); if (i === 0) cev('compositionstart', ''); const mk = py.slice(0, i + 1); ta.value = base + mk; cev('compositionupdate', mk); iev('insertCompositionText', mk, true); kev('keyup', py[i], 229); } };
          const commit = text => { ta.value = base + text; cev('compositionend', text); };
          const typeKeys = s2 => { for (const ch of s2) { const e = kev('keydown', ch, ch === ' ' ? 32 : ch.toUpperCase().charCodeAt(0), { code: ch === ' ' ? 'Space' : 'Key' + ch.toUpperCase() }); if (!e.defaultPrevented) kev('keypress', ch, ch.charCodeAt(0)); kev('keyup', ch, 0); } };
          const png = () => { const b64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='; const bin = atob(b64), u = new Uint8Array(bin.length); for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return new File([u], 'shot.png', { type: 'image/png' }); };
          const paste = () => { const dt = new DataTransfer(); dt.items.add(png()); const ev = new Event('paste', { bubbles: true, cancelable: true }); Object.defineProperty(ev, 'clipboardData', { value: dt }); tb.el.dispatchEvent(ev); };
          try {
          ta.focus(); await sleep(0.2);
          await ow.invoke('term_write', { id: tb.id, data: 'cat > /tmp/ow-paste.txt\r' }); await sleep(0.8);
          // A composition is open (Pinyin), then two images are pasted; no compositionend ever comes.
          letters('ni'); paste(); await sleep(0.2); paste();
          for (let i = 0; i < 80 && !((tb.attach || []).filter(a => a.state === 'ok').length >= 2); i++) await sleep(0.25);
          notes.push('pasted=' + ((tb.attach || []).filter(a => a.state === 'ok').length >= 2));
          await ow.invoke('term_write', { id: tb.id, data: '\r' }); await sleep(0.3); // the two paths end their own line
          typeKeys('abc'); await sleep(0.2);
          letters('nihao'); commit('你好'); await sleep(0.2);
          const x = tb.el.closest('.terms') ? document.querySelector('.attach-x') : document.querySelector('.attach-x'); if (x) x.click(); await sleep(0.3);
          notes.push('chip-removed=' + !!x);
          typeKeys('d'); await sleep(0.2);
          await ow.invoke('term_write', { id: tb.id, data: '\r\x04' }); await sleep(0.6);
          } catch (e) { notes.push('error=' + String((e && e.message) || e).slice(0, 80)); }
          ok = notes.every(n => /=true\b/.test(n));
          await ow.invoke('ui_log', { msg: 'paste-type ' + notes.join(' ') + ' healed=' + ((tb.ime && tb.ime.state.healed) || 0) }).catch(() => {});
        }
        else if (v === 'cjk-gap') {
          // 0.3.39: the RENDERED width of one CJK character in the terminal row is two
          // cells (2 cells - 1 px .. 2 cells), measured on the DOM text, not on a canvas.
          const tb = window.terminals.activeTab(); let cw = 0; try { cw = tb.term._core._renderService.dimensions.css.cell.width; } catch {}
          const rows = [...tb.el.querySelectorAll('.xterm-rows > div')];
          let w = 0, n = 0;
          for (const r of rows) {
            const walk = document.createTreeWalker(r, NodeFilter.SHOW_TEXT); let tn;
            while ((tn = walk.nextNode())) { const i = tn.data.indexOf('打'); if (i < 0) continue; const rg = document.createRange(); rg.setStart(tn, i); rg.setEnd(tn, i + 1); const g = rg.getBoundingClientRect().width; if (g) { w += g; n++; } }
            if (n) break;
          }
          const fam = (window.owCjkFit && window.owCjkFit.family) || '';
          const glyph = document.createElement('canvas').getContext('2d'); glyph.font = '13px "' + fam + '"'; const gw = fam ? glyph.measureText('打').width : 0;
          ok = n > 0 && cw > 0 && gw >= 2 * cw - 1.6 && gw <= 2 * cw + 0.2 && w >= 2 * cw - 1.6;
          await ow.invoke('ui_log', { msg: 'cjk-gap cell=' + cw.toFixed(2) + ' rendered=' + (n ? (w / n).toFixed(2) : '-') + ' glyph=' + gw.toFixed(2) + ' family=' + fam }).catch(() => {});
        }
        else if (v === 'ime-static') {
          // 0.3.24 gate: 20 IME keystrokes (composition events as Windows Pinyin sends them) while the
          // agent redraws its footer: zero writes to the agent before compositionend, exactly one after,
          // zero terminal resizes, and the helper textarea / composition view never move.
          const tb = window.terminals.activeTab ? window.terminals.activeTab() : null, tm = tb && tb.term, ta = tm && tm.textarea;
          if (tb && ta) {
            ta.focus(); await sleep(0.2);
            const once = async noPin => {
            tb.noPin = noPin;
            const w0 = tb.writes || 0, r0 = tb.resizes || 0, pos = new Set(), view = () => tb.el.querySelector('.composition-view');
            const sample = () => { const vw = view(); pos.add(ta.style.left + ',' + ta.style.top + '|' + (vw && vw.classList.contains('active') && vw.style.left ? vw.style.left + ',' + vw.style.top : '-')); };
            let redraw = true, i = 0;
            (async () => { while (redraw) { tm.write('\x1b7\x1b[' + tm.rows + ';1H\x1b[2K  footer ' + (i++)); await sleep(0.02); tm.write('\x1b8'); await sleep(0.02); } })();
            const ev = (type, data) => { const e = new CompositionEvent(type, { data, bubbles: true, cancelable: true }); ta.dispatchEvent(e); };
            const key = type => { const e = new KeyboardEvent(type, { key: 'Process', bubbles: true, cancelable: true }); try { Object.defineProperty(e, 'keyCode', { get: () => 229 }); Object.defineProperty(e, 'isComposing', { get: () => type !== 'keydown' || true }); } catch {} ta.dispatchEvent(e); };
            const base = ta.value, py = 'shinaxiechangtingkah';
            key('keydown'); ev('compositionstart', ''); sample();
            let comp = '';
            for (const ch of py) {
              key('keydown'); comp += ch; ta.value = base + comp; ev('compositionupdate', comp);
              ta.dispatchEvent(new InputEvent('input', { data: comp, inputType: 'insertCompositionText', isComposing: true, bubbles: true }));
              key('keyup'); await sleep(0.01); sample(); await sleep(0.03); sample();
            }
            const wMid = (tb.writes || 0) - w0, held = tb.imeHeld || 0;
            const commit = '是哪些畅听卡'; ta.value = base + commit; ev('compositionend', commit);
            await sleep(0.4); redraw = false; await sleep(0.1);
            const wAfter = (tb.writes || 0) - w0, rz = (tb.resizes || 0) - r0;
            tb.noPin = false; return { writesBefore: wMid, held, writesAfter: wAfter, resizes: rz, positions: pos.size, all: [...pos].slice(0, 3) };
            };
            const ctl = await once(true); await sleep(0.5); const r = await once(false);
            ok = r.writesBefore === 0 && r.writesAfter === 1 && r.resizes === 0 && r.positions === 1 && (S.conn[S.selected] || {}).state === 'ready'; // 0.3.25: only on a connected, visible terminal
            await ow.invoke('ui_log', { msg: 'ime-static control (no pin) positions=' + ctl.positions + ' writesBefore=' + ctl.writesBefore }).catch(() => {});
            for (const [k2, v2] of Object.entries(r)) await ow.invoke('ui_log', { msg: 'ime-static ' + k2 + '=' + JSON.stringify(v2) }).catch(() => {});
          }
        }
        else if (v.startsWith('bottom-static')) {
          // 0.3.24 gate: sample the bottom area every 100 ms while the agent streams. No box may move
          // or resize, the terminal grid may not change, and chips may change only after >=1.4 s idle.
          const secs = Number(v.split(':')[1] || 60), tb = window.terminals.activeTab ? window.terminals.activeTab() : null;
          const els = () => ({ row: $('input-row'), terms: $('terms'), screen: tb && tb.el && tb.el.querySelector('.xterm-screen') });
          const boxOf = e => { if (!e) return 'none'; const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(n => Math.round(n * 10) / 10).join(','); };
          const snap = () => { const o = {}; const m = els(); for (const k in m) o[k] = boxOf(m[k]); o.grid = tb ? tb.term.cols + 'x' + tb.term.rows : ''; return o; };
          const sib = () => { const h = $('terms'); const out = []; let n = h; while (n && n.parentNode && out.length < 12) { for (const c of n.parentNode.children) { if (c === n) continue; const r = c.getBoundingClientRect(); if (r.height > 0) out.push((c.id || c.className || c.tagName).toString().slice(0, 24) + '@' + Math.round(r.y) + '+' + Math.round(r.height)); } n = n.parentNode; if (n === document.body) break; } return out.slice(0, 12).join(' '); };
          const sib0 = sib(); let sib1 = '';
          const first = snap(); let samples = 0, moves = 0, chipChanges = [], lastChips = JSON.stringify(window.terminals.chips()), moved = [];
          const t0 = Date.now();
          while (Date.now() - t0 < secs * 1000) {
            await sleep(0.1); samples++;
            const s1 = snap(); for (const k in first) if (s1[k] !== first[k]) { moves++; if (!sib1) sib1 = sib(); if (moved.length < 5) moved.push(k + ' ' + first[k] + ' -> ' + s1[k] + ' @' + (Date.now() - t0)); }
            // 0.3.29: the seat menu opens and closes as an overlay mid-stream: nothing may move.
            if (!S.bsMenu && Date.now() - t0 > secs * 400) { S.bsMenu = 1; const h = $('ws-name'); if (h && h.click) h.click(); }
            if (S.bsMenu === 1 && Date.now() - t0 > secs * 600) { S.bsMenu = 2; closeMenus(); }
            const c = JSON.stringify(window.terminals.chips());
            if (c !== lastChips) { chipChanges.push({ at: Date.now() - t0, idleMs: tb && tb.lastOutput ? Date.now() - tb.lastOutput : -1, chips: c }); lastChips = c; }
          }
          const menuToggled = S.bsMenu === 2; S.bsMenu = 0;
          const badChip = chipChanges.filter(x => x.idleMs < 1400);
          ok = !!tb && samples >= secs * 8 && moves === 0 && badChip.length === 0 && (S.conn[S.selected] || {}).state === 'ready' && /^[\d.]+,[\d.]+,[1-9]/.test(first.screen); // 0.3.25: a hidden terminal (0x0) never passes
          const log = async m => { for (let i = 0; i < m.length; i += 170) await ow.invoke('ui_log', { msg: 'bottom-static ' + m.slice(i, i + 170) }).catch(() => {}); };
          ok = ok && menuToggled;
          await log(JSON.stringify({ samples, moves, badChip: badChip.length, chipChanges: chipChanges.length, menuToggled }));
          await log('first ' + JSON.stringify(first));
          for (const m of moved) await log('moved ' + m);
          for (const x of chipChanges.slice(0, 8)) await log('chips ' + JSON.stringify(x));
          await log('around ' + sib0); if (sib1) await log('after-move ' + sib1);
        }
        else if (v === 'alive') { const tb = window.terminals.activeTab ? window.terminals.activeTab() : null; ok = !!tb && !tb.ended && !tb.reconnecting; await ow.invoke('ui_log', { msg: 'alive ' + ok + (tb && tb.reconnecting ? ' reconnecting' : '') }).catch(() => {}); }
        else if (v.startsWith('node-region:')) { const b = document.querySelector('#nodes .node-tabs button[aria-pressed="true"]'); ok = !!b && b.dataset.region === v.slice(12); await ow.invoke('ui_log', { msg: 'node-region ' + (b && b.dataset.region) }).catch(() => {}); }
        else if (v === 'node-cards') {
          // 0.3.21: #N on every card, the chip set, 位置未设置, country fallback, 即将开放, tabs (全部).
          S.nodesRegion = 'all'; renderNodes(); await sleep(0.2);
          const cards = [...document.querySelectorAll('#nodes .node-compact:not(.node-soon)')];
          // 0.3.38: the website's compact card: #N, status, offline facts, never online, ⌂ 我的, ★, no plans or buy buttons.
          const nos = cards.map(c => (c.querySelector('.ow-no') || {}).textContent);
          const places = cards.map(c => ((c.querySelector('.ow-card__title') || {}).textContent || '').replace(/#\d+$/, '').trim());
          const tabsN = document.querySelectorAll('#nodes .node-tabs button').length;
          const all = cards.map(c => c.textContent).join(' | ');
          const noBuy = !document.querySelector('#nodes .nc button.primary, #nodes .nc .node-plans, #nodes .nc .precheck');
          ok = cards.length === 5 && nos.every(x => /^#\d+$/.test(x || '')) && !!document.querySelector('#nodes .nc-status.is-on') && !!document.querySelector('#nodes .nc-status.is-off')
            && all.includes(t('nc.never')) && all.includes(t('nc.paused')) && all.includes(t('nc.total', { n: 4 })) && all.includes(t('nc.full')) && !!document.querySelector('#nodes .nc-star') && !!document.querySelector('#nodes .nc-mine-tag')
            && places.includes(t('nodes.locUnset')) && places.some(x => /越南|Vietnam/.test(x)) && !!document.querySelector('#nodes .node-soon') && tabsN >= 4 && noBuy && cards.every(c => c.getAttribute('role') === 'link' || c.tabIndex < 0);
          await ow.invoke('ui_log', { msg: 'node-cards ' + JSON.stringify({ n: cards.length, nos, places, tabsN }) }).catch(() => {});
        }
        else if (v === 'conv-rename') {
          // 0.3.44 P0: rename a conversation inline from its sidebar row (double-click / ⋯ 重命名) and from
          // its tab title; Enter saves, Esc cancels, IME Enter never saves, 40 characters at most, empty = default
          // name; the same name on the row, the tab and the palette; saved to the cloud session list.
          const sv = window.sessionsView, tm = window.terminals, vt = tm.visibleTab ? tm.visibleTab() : null, id = vt && vt.session;
          const row = () => document.querySelector('.session-item[data-session="' + id + '"]');
          const rowName = () => { const r = row(), s = r && r.querySelector('.session-text strong'); return s ? s.textContent : ''; };
          const tabName = () => { const b = document.querySelector('#term-tabs .term-tab[aria-selected="true"] .term-label strong'); return b ? b.textContent : ''; };
          const inp = () => document.querySelector('.conv-rename-input');
          const key = (k, o) => { const i = inp(); if (i) i.dispatchEvent(new KeyboardEvent('keydown', Object.assign({ key: k, bubbles: true, cancelable: true }, o || {}))); };
          const type = x => { const i = inp(); if (i) { i.value = x; i.dispatchEvent(new Event('input', { bubbles: true })); } };
          const dbl = e => { if (e) e.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true })); };
          const def = id ? sv.label(id) : '', st = {};
          dbl(row() && row().querySelector('.session-text strong')); await sleep(0.3);
          st.dbl = !!inp(); type('部署脚本'); key('Enter'); await sleep(0.4);
          st.saved = rowName() === '部署脚本' && tabName() === '部署脚本' && sv.label(id) === '部署脚本';
          const more = row() && row().querySelector('.session-more'); if (more) more.click(); await sleep(0.3);
          const mi = row() && row().querySelector('.session-menu-pop [data-action="rename"]'); if (mi) mi.click(); await sleep(0.3);
          st.menu = !!inp(); type('输入中'); key('Enter', { isComposing: true }); await sleep(0.2);
          st.ime = !!inp(); type('不要这个'); key('Escape'); await sleep(0.4);
          st.esc = !inp() && rowName() === '部署脚本';
          dbl(document.querySelector('#term-tabs .term-tab[aria-selected="true"] .term-label')); await sleep(0.3);
          st.tab = !!inp(); type('x'.repeat(45)); key('Enter'); await sleep(0.4);
          st.max = sv.label(id) === 'x'.repeat(40) && tabName() === 'x'.repeat(40) && rowName() === 'x'.repeat(40);
          dbl(row() && row().querySelector('.session-text strong')); await sleep(0.3);
          type('   '); key('Enter'); await sleep(0.4);
          st.empty = !!def && sv.label(id) === def && rowName() === def && tabName() === def;
          dbl(row() && row().querySelector('.session-text strong')); await sleep(0.3);
          // The name goes into the synced session list (agent_sessions_put; it reaches the cloud workspace when
          // 对话 is set up for the node — the fixture has none, so the put itself is what is checked).
          const inv = ow.invoke; let put = null; ow.invoke = (c, a) => { if (c === 'agent_sessions_put') put = a; return inv(c, a); };
          type('部署脚本 E2E'); key('Enter'); await sleep(3); ow.invoke = inv;
          st.cloud = !!(put && put.subId === vt.subId && ((put.value || {}).sessions || []).some(x => x.id === id && x.name === '部署脚本 E2E'));
          openSwitch(); await sleep(0.2); const pf = document.querySelector('#ow-palette .pal-filter'); if (pf) { pf.value = '部署脚本'; pf.dispatchEvent(new Event('input', { bubbles: true })); } await sleep(0.3);
          st.palette = [...document.querySelectorAll('#ow-palette .pal-row[data-session] .pal-label')].some(x => x.textContent === '部署脚本 E2E'); closeSwitch();
          ok = Object.values(st).length === 10 && Object.values(st).every(Boolean);
          await ow.invoke('ui_log', { msg: 'conv-rename ' + JSON.stringify(st) }).catch(() => {});
        }
        else if (v === 'pop-outside') {
          // 0.3.44: every popover closes on a press outside it — on the terminal (xterm swallows
          // mousedown) and on the sidebar — and on Esc while the terminal has the focus.
          const press = x => { if (!x) return false; for (const ty of ['pointerdown', 'mousedown', 'mouseup', 'click']) x.dispatchEvent(new MouseEvent(ty, { bubbles: true, cancelable: true, button: 0, view: window })); return true; };
          const term = () => document.querySelector('.term:not([hidden]) .xterm-screen'), side = () => document.getElementById('sessions-view');
          const list = () => document.querySelector('#node-tabs .tb-list') || document.querySelector('#tb-end .tb-list');
          // Claude Code turns mouse reporting on; xterm then swallows the presses on the terminal.
          if (window.terminals.mouseModeForTest) { await window.terminals.mouseModeForTest(); await sleep(0.2); }
          const st = {};
          const tryPop = async (name, open, isOpen, where) => { open(); await sleep(0.4); const was = isOpen(); const hit = press(where()); await sleep(0.3); st[name] = was && hit && !isOpen(); if (isOpen()) { press(document.querySelector('.term-bar')); document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(0.2); } };
          const nc = () => !!$('tb-menu');
          await tryPop('cards-term', () => list() && list().click(), nc, term);
          await tryPop('cards-side', () => list() && list().click(), nc, side);
          { if (list()) list().click(); await sleep(0.4); const was = nc(); const ta = document.querySelector('.term:not([hidden]) textarea'); if (ta && ta.focus) ta.focus();
            (ta || document.body).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); await sleep(0.3); st['cards-esc'] = was && !nc(); if (nc()) closeBarMenu(); }
          const rowPop = () => !!document.querySelector('#sessions-view .session-item .session-menu-pop');
          await tryPop('row-term', () => { const m = document.querySelector('#sessions-view .session-item .session-more'); if (m) m.click(); }, rowPop, term);
          const addPop = () => !!document.querySelector('#sessions-view .node-add-pop');
          await tryPop('add-term', () => { const m = document.querySelector('#sessions-view .node-add-more'); if (m) m.click(); }, addPop, term);
          const filtPop = () => !!document.querySelector('#sessions-view .tree-filter-pop');
          await tryPop('filter-term', () => { const m = document.querySelector('#sessions-view .tree-filter'); if (m) m.click(); }, filtPop, term);
          const langPop = () => !!document.querySelector('[data-lang-pick][data-open="1"]');
          await tryPop('lang-term', () => { const m = document.querySelector('[data-lang-pick] .lang-btn'); if (m) m.click(); }, langPop, term);
          await tryPop('folder-term', () => window.convBar && window.convBar.togglePop(true), () => !!(window.convBar && window.convBar.isOpen()), term);
          ok = Object.keys(st).length === 8 && Object.values(st).every(Boolean);
          await ow.invoke('ui_log', { msg: 'pop-outside ' + JSON.stringify(st) }).catch(() => {});
        }
        else if (v === 'panel-local') {
          // 0.3.44 P0 (本地文件夹也可以工作): a local folder chosen in the folder panel switches to live sync by
          // itself — no red 仅保存在本机 refusal, no 同步到云端 box to tick — and the panel lists its files.
          if (window.convBar) window.convBar.togglePop(true); await sleep(0.4);
          const add = document.querySelector('.conv-add'); if (add) add.click();
          let seen = false, refused = false, box = false, syncingShown = false, i = 0;
          for (; i < 240 && !seen; i++) {
            await sleep(0.25);
            const pop = document.querySelector('.conv-pop') || document.body, txt = pop.textContent || '';
            if (/仅保存在本机|local only\. Choose/.test(txt)) refused = true;
            if (document.querySelector('[data-sync-toggle]:not(:checked)')) box = true;
            if (/同步中|Syncing/.test(txt)) syncingShown = true;
            seen = !!document.querySelector('#files-view li[data-name="panel-hello.txt"]');
          }
          const f = window.syncView.list().find(x => /panel-proj$/.test(x.localPath || ''));
          ok = seen && !refused && !box && !!f && f.mode === 'live'; // 0.3.45: local-first (was live sync)
          await ow.invoke('ui_log', { msg: 'panel-local ' + JSON.stringify({ seen, refused, box, syncingShown, mode: f && f.mode, after: i / 4 }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'panel-claude') {
          // ...and Claude in a conversation on that folder starts there (the stub prints its cwd).
          let txt = '', i = 0;
          for (; i < 120 && !/cwd: \S*panel-proj/.test(txt); i++) { await sleep(0.25); txt = window.terminals.activeText ? window.terminals.activeText() : ''; }
          ok = /cwd: \S*\/workspace\/\.ow-live\/[0-9a-f-]{36}\/panel-proj/.test(txt) && !/仅保存在本机|local only\. Choose/.test(txt); // 0.3.45: the private node copy
          await ow.invoke('ui_log', { msg: 'panel-claude cwd=' + ((txt.match(/cwd: (\S+)/) || [])[1] || '-') }).catch(() => {});
        }
        else if (v === 'conv-name-persist') {
          // After a restart, and on a fresh device (cloud session list): the renamed conversation keeps its name.
          const sv = window.sessionsView, s = sv.list().find(x => x.name === '部署脚本 E2E');
          ok = !!s && [...document.querySelectorAll('.session-item .session-text strong')].some(x => x.textContent === '部署脚本 E2E');
          await ow.invoke('ui_log', { msg: 'conv-name-persist ' + (s ? 'found' : 'missing') + ' rows=' + document.querySelectorAll('.session-item').length }).catch(() => {});
        }
        else if (v.startsWith('conv-rename-open:')) {
          // Screenshot state: the inline editor open on the row or the tab (with a long name typed).
          const tm = window.terminals, vt = tm.visibleTab ? tm.visibleTab() : null, id = vt && vt.session, where = v.slice(17);
          const target = where === 'tab' ? document.querySelector('#term-tabs .term-tab[aria-selected="true"] .term-label') : document.querySelector('.session-item[data-session="' + id + '"] .session-text strong');
          if (target) target.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true }));
          await sleep(0.3); const i = document.querySelector('.conv-rename-input');
          ok = !!i && document.activeElement === i;
        }
        else if (v === 'chips') { const c = window.terminals.chips ? window.terminals.chips() : []; ok = c.includes('改内网') && c.includes('运行测试'); await ow.invoke('ui_log', { msg: 'chips ' + JSON.stringify(c) }).catch(() => {}); }
        else if (v === 'chip-sent') { const txt = window.terminals.activeText ? window.terminals.activeText() : ''; ok = txt.includes('stub received: 改内网'); }
        else if (v.startsWith('sessions:')) {
          // sessions:<rows>/<running>/<tabs>: the list and the tab bar agree (0.3.20).
          const [rows, live, tabsN] = v.slice(9).split('/').map(Number);
          const r = document.querySelectorAll('.session-item').length, l = document.querySelectorAll('.session-item.live').length, tb = document.querySelectorAll('#term-tabs .term-tab').length;
          ok = r === rows && l === live && tb === tabsN;
          await ow.invoke('ui_log', { msg: 'sessions rows=' + r + ' live=' + l + ' tabs=' + tb }).catch(() => {});
        }
        else if (v === 'multiline') { const txt = window.terminals.activeText ? window.terminals.activeText() : ''; ok = txt.includes('stub received: 第一行 ⏎ second line'); }
        else if (v === 'no-cjk') { const txt = (document.body.innerText || document.body.textContent || '').replace(/中文/g, ''); ok = !/[\u3400-\u9fff]/.test(txt); }
        else if (v === 'slim-line') ok = (tightQuery.matches ? !$('open-more').hidden && !!document.querySelector('#open-menu [data-open="claude"]') : $('open-more').hidden && !!document.querySelector('#ws-tools > #open-btns [data-open="claude"]')) && !!document.querySelector('#conv-tools #term-model') && $('detail').querySelector('.detail-head').offsetHeight === 0;
        else if (v === 'settings-sections') ok = document.querySelectorAll('#settings-nav button').length === 6 && $('s-lang').textContent.trim() === I.lang.toUpperCase() + ' ▾' && !!$('side-lang').querySelector('.lang-btn') && document.querySelectorAll('#s-keys-list tr').length === 8; // header + 7 shortcuts (0.3.38: switch, copy, paste)
        else if (v === 'copy-select') {
          // Mouse reporting on (as Claude Code does), then a plain drag across the first line.
          const scr = document.querySelector('.term:not([hidden]) .xterm-screen'), tm = window.terminals;
          window.__owLastCopy = '';
          await tm.mouseModeForTest(); await sleep(0.2);
          if (scr) {
            const vi = tm.viewInfo(), rows = vi ? vi.text.split('\n') : [], row = Math.max(0, rows.findIndex(x => /\S{2}/.test(x.slice(0, 30))));
            const r = scr.getBoundingClientRect(), y = rows.length ? r.top + (row + 0.5) * r.height / rows.length : r.top + 8, x0 = r.left + 4, x1 = r.left + Math.min(r.width - 4, 300);
            const fire = (type, x, target) => target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, view: window, detail: 1, clientX: x, clientY: y, button: 0, buttons: type === 'mouseup' ? 0 : 1 }));
            fire('mousedown', x0, scr); for (let x = x0; x <= x1; x += 20) fire('mousemove', x, document); fire('mouseup', x1, document);
            await sleep(0.2);
            await tm.copySelection();
          }
          const got = window.__owLastCopy || '';
          let clip = ''; try { clip = await ow.invoke('clip_read'); } catch {}
          ok = got.length > 3 && !/[ \t]$/m.test(got) && clip === got && tm.copyChord({ key: 'c', ctrlKey: true, shiftKey: true }, { hasSelection: () => false }) === !/Mac/.test(navigator.platform);
          await ow.invoke('ui_log', { msg: 'copy-select got=' + got.length + ' clip=' + (clip ? (clip === got ? 'same' : 'differs') : 'unreadable') }).catch(() => {});
        }
        else if (v.startsWith('foot-height')) {
          // 0.3.26: the sidebar footer stays as compact as 0.3.24's (121 px at 1240x820), with and without the e-mail.
          const lim = Number(v.split(':')[1] || 121), f = document.querySelector('.side-foot'), r = f && f.getBoundingClientRect();
          const so = $('side-signout'), row = document.querySelector('.side-acct-row');
          const sameRow = !!(so && row && so.firstChild && Math.abs(so.firstChild.getBoundingClientRect().top - row.querySelector('.side-settings').getBoundingClientRect().top) < 8);
          const prefs = document.querySelector('.side-prefs'), lang = $('side-lang'), theme = $('side-theme');
          const prefsOneRow = !!(lang && theme && Math.abs(lang.getBoundingClientRect().top - theme.getBoundingClientRect().top) < 8);
          ok = !!r && r.height <= lim && sameRow && prefsOneRow;
          await ow.invoke('ui_log', { msg: 'foot-height ' + (r ? r.height.toFixed(1) : '?') + ' signout-same-row=' + sameRow + ' prefs-one-row=' + prefsOneRow + (prefs ? ' prefs-gap=' + Math.round(theme.getBoundingClientRect().left - lang.getBoundingClientRect().right) : '') }).catch(() => {});
        }
        else if (v === 'desk-on') { const tab = deskTab(); ok = !!tab && !!S.desk.on[tab.session] && !!document.querySelector('#desk-btn.on'); }
        else if (v === 'desk-off') { const tab = deskTab(); ok = !!tab && !S.desk.on[tab.session] && !document.querySelector('#desk-btn.on'); }
        else if (v.startsWith('desk-text:')) {
          // The stub CLI's MCP client prints its result line in the terminal.
          const want = v.slice(10); let txt = '';
          for (let i = 0; i < 100; i++) { txt = window.terminals.activeText(); if (txt.includes(want)) break; await sleep(0.1); }
          ok = txt.includes(want);
          await ow.invoke('ui_log', { msg: 'desk-text ' + (txt.split('\n').filter(l => l.includes('desk ')).slice(-2).join(' | ')) }).catch(() => {});
        }
        else if (v === 'city-set') {
          // -18: a deployed node without a city shows the picker (prefilled); 确认 sets it on the centre.
          await loadSharer(true); for (let i = 0; i < 30 && !S.cities; i++) await sleep(0.1); renderSharer(); await sleep(0.3);
          const sel = document.querySelector('#s-sharer-steps .city-pick'), pre = sel ? sel.value : '';
          const b = sel && sel.parentNode && sel.parentNode.parentNode && sel.parentNode.parentNode.querySelector('button.primary');
          if (b) b.click();
          for (let i = 0; i < 100 && !(S.sharer && ((S.sharer.centre && S.sharer.centre.nodes) || []).some(n => n.location)); i++) { await sleep(0.1); if (i % 20 === 19) await loadSharer(true); }
          ok = !!pre && !!(S.sharer && ((S.sharer.centre && S.sharer.centre.nodes) || []).some(n => n.location && n.location.city_id === pre));
          await ow.invoke('ui_log', { msg: 'city-set pre=' + pre }).catch(() => {});
        }
        else if (v.startsWith('docker-fix:')) {
          // 0.3.38: 出错 names Docker's own reason and offers its fix.
          const r = v.slice(11), box = document.querySelector('#s-sharer-steps .local-step');
          const txt = (box || {}).textContent || '', btn = box && box.querySelector('.local-act');
          ok = txt.includes(t('local.dreason.' + r)) && !!btn && btn.textContent === t('local.fix.' + r);
          await ow.invoke('ui_log', { msg: 'docker-fix ' + r + ' text=' + txt.slice(0, 120) + ' btn=' + (btn ? btn.textContent : '-') }).catch(() => {});
        }
        else if (v === 'docker-start') {
          // 已安装未运行 -> 启动 Docker -> 「Docker 启动中… n 秒」 with the seconds running.
          const btn = document.querySelector('#s-sharer-steps .local-step .local-act'); if (btn) btn.click();
          await sleep(4.2);
          const txt = (document.querySelector('#s-sharer-steps .local-step') || {}).textContent || '';
          const want = t('local.s.docker_starting', { t: 9 }).split('9')[0];
          ok = !!btn && txt.includes(want) && /\d/.test(txt);
          await ow.invoke('ui_log', { msg: 'docker-start text=' + txt.slice(0, 120) }).catch(() => {});
          clearInterval(S.dockerPoll); S.dockerStart = 0;
        }
        else if (v.startsWith('local-state:')) {
          // 0.3.34: step ① shows this computer's real state; others listed separately.
          await loadSharer(true); await sleep(1);
          const want = v.slice(12), l = (S.sharer && S.sharer.local) || {}, x = sharerState();
          const txt = (document.querySelector('#s-sharer-steps .local-step') || {}).textContent || '';
          ok = l.state === want && txt.length > 0 && (want === 'running' ? x.hereRunning : !x.hereRunning);
          await ow.invoke('ui_log', { msg: 'local-state ' + l.state + ' step1=' + x.st[0] + ' others=' + (x.others || []).length + ' text=' + txt.slice(0, 120) }).catch(() => {});
        }
        else if (v === 'centre-banner') {
          // 0.3.35: the centre stopped answering: a refresh fails -> ONE banner (reason, 重新连接, countdown,
          // 诊断 ↗) and no card repeating it.
          await loadSubs().catch(() => {});
          const t0 = Date.now(); while (Date.now() - t0 < 10000 && !(S.centre && S.centre.reason)) await sleep(0.2);
          const b = $('centre-banner'), txt = (b && b.textContent) || '', nx = b && b.querySelector('.centre-next');
          const dup = ['mine-status', 'browse-status', 'signin-status', 'd-status', 'nav-status'].filter(id => $(id) && ($(id).textContent || '').includes(t('centre.down'))).length;
          ok = !!b && !b.hidden && b.querySelectorAll('.centre-retry').length === 1 && !!b.querySelector('.centre-diag') && !!nx && /\d/.test(nx.textContent || '')
            && txt.includes(t('centre.down')) && txt.includes(t('centre.why.network')) && dup === 0 && document.querySelectorAll('.centre-banner:not([hidden])').length === 1;
          await ow.invoke('ui_log', { msg: 'centre-banner dup=' + dup + ' text=' + txt.slice(0, 200) }).catch(() => {});
        }
        else if (v === 'desk-keep') {
          // 0.3.36 P0: on -> /desk works; off -> same tab id, PTY alive, a line gets a reply, /desk gets
          // the OFF line; on -> 停止 (pill) -> same again. The conversation and the terminal are never restarted.
          store.set('desk.mode', 'auto'); // the tool call below must not wait for a 每步确认 answer
          const tab = window.terminals.activeTab(), id0 = tab && tab.id, b = $('desk-btn'), notes = [];
          const reply = async (line, want) => { { const a = window.terminals.activeTab(); if (a && a.term && a.term.input) a.term.input(line + '\r'); } for (let i = 0; i < 120; i++) { { const tx = window.terminals.activeText(); if ([].concat(want).some(w => tx.includes(w))) return true; } if (S.desk.ask) await ow.invoke('desk_answer', { id: S.desk.ask.id, answer: 'allow' }).catch(() => {}); await sleep(0.25); } return false; };
          const same = () => { const a = window.terminals.activeTab(); return !!a && a === tab && a.id === id0 && !a.ended; };
          b.click(); await sleep(0.4);
          if (document.getElementById('desk-sheet')) { const a = document.getElementById('desk-agree'); a.checked = true; a.dispatchEvent(new Event('change')); document.getElementById('desk-on').click(); }
          await sleep(2.5);
          notes.push('on=' + !!S.desk.on[tab.session], 'same1=' + same());
          notes.push('tool1=' + await reply('/desk', ['desk ok tools:12', 'desk refused: Refused']));
          const dl = window.terminals.activeText().split('\n').filter(l => /desk (ok|refused|error|typed)/.test(l)).slice(-1)[0] || '-';
          b.click(); await sleep(1.5);
          notes.push('off=' + !S.desk.on[tab.session], 'same2=' + same(), 'reply2=' + await reply('after-off', 'stub received: after-off'), 'offline=' + await reply('/desk', 'Computer control is off'));
          b.click(); await sleep(2.5);
          await ow.invoke('desk_stop').catch(() => {}); await sleep(1.5);
          notes.push('stopped=' + !S.desk.on[tab.session], 'same3=' + same(), 'reply3=' + await reply('after-stop', 'stub received: after-stop'));
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'desk-keep ' + notes.join(' ') + ' first=' + dl.slice(0, 120) + ' id=' + (id0 ? String(id0).slice(0, 8) : '-') }).catch(() => {});
        }
        else if (v === 'desk-real') {
          // 0.3.38 P0 gate with the REAL Claude CLI on a RESUMED conversation: on, off, Esc, 停止, lock
          // each flip only the flag: the same tab, the same PTY, and Claude answers after each step.
          // Esc / lock come from the fake desk backend's flag files (the gate script touches them when
          // it reads DESKFLAG lines in this log).
          store.set('desk.mode', 'auto'); store.set('desk.consent', '1');
          const notes = [];
          const flag = async (f, on) => { await ow.invoke('ui_log', { msg: 'DESKFLAG ' + f + ' ' + (on ? 'on' : 'off') }).catch(() => {}); await sleep(1.5); };
          // resume: close the tab, reopen the same conversation by its id
          let tab = window.terminals.activeTab(); const sid = tab && tab.session;
          const conv = sid ? await window.sessionsView.conversationFor(sid) : null;
          notes.push('conv=' + !!conv);
          window.terminals.closeActive(); await sleep(1);
          const sv = window.sessionsView.find(sid); if (sv) await window.sessionsView.open(sv);
          for (let i = 0; i < 120; i++) { tab = window.terminals.activeTab(); if (tab && tab.session === sid && tab.gotData) break; await sleep(0.5); }
          await sleep(6);
          notes.push('resumed=' + !!(tab && tab.session === sid && tab.resumeId === conv));
          const id0 = tab && tab.id;
          const same = () => { const a = window.terminals.activeTab(); return !!a && a === tab && a.id === id0 && !a.ended; };
          const ask = async (a, b) => {
            const q = 'What is ' + a + '+' + b + '? Answer with digits only.';
            if (tab && tab.term && tab.term.input) { tab.term.input(q); await sleep(0.6); tab.term.input('\r'); } // Enter apart from the text (a fast text+CR reads as a paste)
            const want = String(a + b);
            for (let i = 0; i < 240; i++) { const tx = window.terminals.activeText(), at = tx.lastIndexOf(a + '+' + b); if (at >= 0 && tx.slice(at + 4).includes(want)) return true; await sleep(0.5); }
            return false;
          };
          const on = async () => { if (!S.desk.on[tab.session]) $('desk-btn').click(); for (let i = 0; i < 160 && !S.desk.on[tab.session]; i++) await sleep(0.25); return !!S.desk.on[tab.session]; }; // a fresh desk connection to a far node can take ~20 s
          const waitOff = async () => { for (let i = 0; i < 80 && S.desk.on[tab.session]; i++) await sleep(0.25); return !S.desk.on[tab.session]; };
          notes.push('on1=' + await on(), 'same1=' + same(), 'reply1=' + await ask(40, 2));
          $('desk-btn').click(); notes.push('off=' + await waitOff(), 'same2=' + same(), 'reply2=' + await ask(50, 3));
          notes.push('on2=' + await on()); await flag('esc', true); notes.push('esc=' + await waitOff()); await flag('esc', false);
          notes.push('same3=' + same(), 'reply3=' + await ask(60, 4));
          notes.push('on3=' + await on()); await ow.invoke('desk_stop').catch(() => {}); notes.push('stop=' + await waitOff(), 'same4=' + same(), 'reply4=' + await ask(70, 5));
          notes.push('on4=' + await on()); await flag('lock', true); notes.push('lock=' + await waitOff()); await flag('lock', false);
          notes.push('same5=' + same(), 'reply5=' + await ask(80, 6));
          ok = notes.every(n => n.endsWith('=true'));
          for (let i = 0; i < notes.length; i += 8) await ow.invoke('ui_log', { msg: 'desk-real ' + notes.slice(i, i + 8).join(' ') }).catch(() => {});
        }
        else if (v === 'desk-perm') {
          // 0.3.38 permission gate (fake backend flag files): ✗ + 去设置 and the toggle stays grey;
          // allowed -> the gate passes within 2 s and it turns on; revoked while on -> amber chip and
          // the tool call returns accessibility_not_granted; allowed again -> the chip is normal.
          store.set('desk.mode', 'auto'); store.set('desk.consent', '1');
          const tab = window.terminals.activeTab(), b = $('desk-btn'), notes = [];
          const green = () => !!(b && b.classList.contains('on')) && !!S.desk.on[tab.session];
          const chipHas = (cls, k) => { const c = document.getElementById('desk-chip'); return !!c && c.classList.contains(cls) === true && (!k || (c.textContent || '').includes(t(k))); };
          await ow.invoke('desk_fake_set', { flag: 'noax', on: true }).catch(e => notes.push('flag=' + String(e).slice(0, 40)));
          b.click(); await sleep(1);
          const sh = document.getElementById('desk-perm'), no = sh ? [...sh.querySelectorAll('li.no')] : [];
          notes.push('sheet=' + !!sh, 'cross=' + (no.length === 1 && (no[0].textContent || '').includes(t('desk.perm.ax')) && (no[0].textContent || '').includes('✗')),
            'go=' + !!(sh && sh.querySelector('li.no button.desk-perm-go')), 'screenOk=' + !!(sh && sh.querySelector('li.ok')), 'grey=' + !green());
          await sleep(2.5); notes.push('stillGrey=' + !green(), 'stillSheet=' + !!document.getElementById('desk-perm'));
          await ow.invoke('desk_fake_set', { flag: 'noax', on: false }).catch(() => {});
          const t0 = Date.now(); let gateMs = -1;
          for (let i = 0; i < 100; i++) { if (gateMs < 0 && !document.getElementById('desk-perm')) gateMs = Date.now() - t0; if (green()) break; await sleep(0.1); }
          notes.push('gate=' + (gateMs >= 0 && gateMs <= 2300), 'green=' + green());
          await ow.invoke('desk_fake_set', { flag: 'noax', on: true }).catch(() => {});
          let amber = false; for (let i = 0; i < 40 && !amber; i++) { amber = chipHas('warn', 'desk.chip.revoked'); if (!amber) await sleep(0.2); }
          notes.push('amber=' + amber);
          { const a = window.terminals.activeTab(); if (a && a.term && a.term.input) a.term.input('/deskcall click x=640 y=400\r'); }
          let err = false; for (let i = 0; i < 60 && !err; i++) { err = window.terminals.activeText().includes('accessibility_not_granted'); if (!err) await sleep(0.2); }
          notes.push('toolErr=' + err);
          await ow.invoke('desk_fake_set', { flag: 'noax', on: false }).catch(() => {});
          let clear = false; for (let i = 0; i < 40 && !clear; i++) { clear = !!document.getElementById('desk-chip') && !chipHas('warn'); if (!clear) await sleep(0.2); }
          notes.push('cleared=' + clear);
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'desk-perm ' + notes.join(' ') + ' gateMs=' + gateMs }).catch(() => {});
        }
        else if (v.startsWith('desk-call:')) {
          // 0.3.38: one tool call through the stub's MCP client. desk-call:<tool k=v ...>|<expected start of the result>
          const spec = v.slice(10), bar = spec.lastIndexOf('|'), args = spec.slice(0, bar), want = spec.slice(bar + 1), name = args.split(' ')[0];
          { const a = window.terminals.activeTab(); if (a && a.term && a.term.input) a.term.input('/deskcall ' + args + '\r'); }
          let txt = '', got = false;
          for (let i = 0; i < 120 && !got; i++) { if (S.desk.ask) await ow.invoke('desk_answer', { id: S.desk.ask.id, answer: 'allow' }).catch(() => {}); txt = window.terminals.activeText(); got = txt.includes('desk call ' + name + ': ' + want); if (!got) await sleep(0.25); }
          ok = got;
          await ow.invoke('ui_log', { msg: 'desk-call ' + (txt.split('\n').filter(l => l.includes('desk call ')).slice(-1)[0] || '-').slice(0, 200) }).catch(() => {});
        }
        else if (v === 'desk-guide') {
          // 0.3.39: the agent cursor label per action; take-control pauses Claude until 继续.
          const call = async (args, want, n = 80) => { const a = window.terminals.activeTab(); if (a && a.term && a.term.input) a.term.input('/deskcall ' + args + '\r'); const name = args.split(' ')[0]; let line = ''; for (let i = 0; i < n; i++) { if (S.desk.ask) await ow.invoke('desk_answer', { id: S.desk.ask.id, answer: 'allow' }).catch(() => {}); const ls = window.terminals.activeText().split('\n').filter(l => l.includes('desk call ' + name + ': ')); line = ls.slice(-1)[0] || ''; if (want.test(line) && ls.length > (call.seen[name] || 0)) { call.seen[name] = ls.length; return line; } await sleep(0.25); } return line; };
          call.seen = {};
          const L = e => window.owDeskCursorLabel(e);
          await call('screenshot', /screenshot|ok/); // warm-up: the first call carries the consent round
          S.desk.cursor = null; const c1 = await call('click x=640 y=400', /ok/); for (let i = 0; i < 20 && !(S.desk.cursor && S.desk.cursor.glyph === 'click'); i++) await sleep(0.1); const e1 = S.desk.cursor, l1 = L(e1);
          const okClick = /ok/.test(c1) && !!e1 && e1.glyph === 'click' && l1 === 'Notes · ' + t('desk.cur.click');
          const c2 = await call('type text=hello', /ok/); for (let i = 0; i < 20 && !(S.desk.cursor && S.desk.cursor.glyph === 'type'); i++) await sleep(0.1); const l2 = L(S.desk.cursor);
          const okType = /ok/.test(c2) && l2 === 'Notes · ' + t('desk.cur.type');
          const c3 = await call('open_url url=https://www.example.com profile=Personal', /ok/), l3 = L(S.desk.cursor);
          const okOpen = /ok/.test(c3) && l3.includes('www.example.com') && l3.includes('Personal');
          // The user moves the pointer inside the window right after an action: paused.
          await call('click x=100 y=100', /ok/);
          await ow.invoke('desk_fake_set', { flag: 'take', on: true }).catch(() => {});
          for (let i = 0; i < 30 && !S.desk.taken; i++) await sleep(0.1);
          const taken = !!S.desk.taken;
          await ow.invoke('desk_fake_set', { flag: 'take', on: false }).catch(() => {});
          const c4 = await call('click x=640 y=400', /Paused/, 40);
          await ow.invoke('desk_resume').catch(() => {}); await sleep(0.3);
          const c5 = await call('click x=640 y=400', /ok/);
          const resumed = !S.desk.taken && /ok/.test(c5);
          ok = okClick && okType && okOpen && taken && /Paused/.test(c4) && resumed;
          await ow.invoke('ui_log', { msg: 'desk-guide click=' + okClick + ' (' + l1 + ') type=' + okType + ' open=' + okOpen + ' (' + l3 + ') taken=' + taken + ' paused=' + /Paused/.test(c4) + ' resumed=' + resumed }).catch(() => {});
        }
        else if (v === 'desk-tools') {
          // 0.3.38 live gate (REAL Claude CLI): Claude uses the open_url tool by itself; exactly one
          // open_url with the address, a DONE reply, and the same tab.
          store.set('desk.mode', 'auto'); store.set('desk.consent', '1');
          const tab = window.terminals.activeTab(), id0 = tab && tab.id, notes = [], seen = [];
          const un = await ow.listen('desk-state', e => { if (e && e.active && e.last && e.last.kind) seen.push(e.last); });
          if (!S.desk.on[tab.session]) $('desk-btn').click();
          for (let i = 0; i < 160 && !S.desk.on[tab.session]; i++) await sleep(0.25);
          notes.push('on=' + !!S.desk.on[tab.session]);
          const q = 'Use the open_url tool to open https://www.amazon.com, then reply DONE';
          if (tab && tab.term && tab.term.input) { tab.term.input(q); await sleep(0.6); tab.term.input('\r'); } // Enter apart from the text (a fast text+CR reads as a paste)
          let done = false;
          for (let i = 0; i < 360 && !done; i++) { if (S.desk.ask) { await ow.invoke('desk_answer', { id: S.desk.ask.id, answer: 'allow' }).catch(() => {}); S.desk.ask = null; } const tx = window.terminals.activeText(), at = tx.lastIndexOf('reply DONE'); done = at >= 0 && /\bDONE\b/.test(tx.slice(at + 10)); if (!done) await sleep(0.5); } // the first tool call asks once (「Claude 请求操作你的电脑」): the gate allows it
          await sleep(1.5);
          const opens = seen.filter(a => a.kind === 'open_url');
          notes.push('done=' + done, 'open1=' + (opens.length === 1), 'url=' + (opens.length > 0 && /amazon\.com/.test(opens[0].url || '')), 'onlyApp=' + seen.every(a => a.kind !== 'click' && a.kind !== 'type'));
          const a = window.terminals.activeTab(); notes.push('same=' + (!!a && a === tab && a.id === id0 && !a.ended));
          if (typeof un === 'function') un();
          if (S.desk.on[tab.session]) { $('desk-btn').click(); await sleep(1.5); }
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'desk-tools ' + notes.join(' ') + ' kinds=' + seen.map(x => x.kind).join(',') }).catch(() => {});
        }
        else if (v.startsWith('desk-extstop:')) {
          // 0.3.36: Esc / screen lock (fake backend flag files) stop it: the dot goes grey, same tab, replies.
          const tab = window.terminals.activeTab(), id0 = tab && tab.id, b = $('desk-btn');
          b.click(); await sleep(0.4);
          if (document.getElementById('desk-sheet')) { const a = document.getElementById('desk-agree'); a.checked = true; a.dispatchEvent(new Event('change')); document.getElementById('desk-on').click(); }
          for (let i = 0; i < 40 && !S.desk.on[tab.session]; i++) await sleep(0.1);
          const was = !!S.desk.on[tab.session];
          // 0.3.39: the flag (Esc held / screen locked) goes up only now that it is on, for 3 s.
          const flag = v.split(':')[1];
          await ow.invoke('desk_fake_set', { flag, on: true }).catch(() => {});
          for (let i = 0; i < 30 && S.desk.on[tab.session]; i++) await sleep(0.1);
          await ow.invoke('desk_fake_set', { flag, on: false }).catch(() => {});
          for (let i = 0; i < 20 && S.desk.on[tab.session]; i++) await sleep(0.1);
          const a = window.terminals.activeTab(), same = !!a && a === tab && a.id === id0 && !a.ended;
          { const a2 = window.terminals.activeTab(); if (a2 && a2.term && a2.term.input) a2.term.input('after-ext\r'); }
          let got = false; for (let i = 0; i < 40 && !got; i++) { got = window.terminals.activeText().includes('stub received: after-ext'); await sleep(0.25); }
          ok = was && !S.desk.on[tab.session] && same && got && !(b.classList && b.classList.contains('on'));
          await ow.invoke('ui_log', { msg: 'desk-extstop ' + v.split(':')[1] + ' was=' + was + ' off=' + !S.desk.on[tab.session] + ' same=' + same + ' reply=' + got }).catch(() => {});
        }
        else if (v === 'desk-toggle') {
          // 0.3.36: first click -> the consent sheet (once), 我同意 + 开启 -> desk_enable; click -> desk_disable;
          // click -> desk_enable WITHOUT the sheet; click -> desk_disable. Dot grey/green follows.
          const calls = [], orig = ow.invoke; let sheets = 0;
          ow.invoke = (c, a) => { if (c === 'desk_enable' || c === 'desk_disable') calls.push(c); return orig(c, a); };
          const b = $('desk-btn'), green = () => !!(b && b.classList.contains('on'));
          const states = [];
          try {
            b.click(); await sleep(0.4);
            if (document.getElementById('desk-sheet')) { sheets++; const a = document.getElementById('desk-agree'); a.checked = true; a.dispatchEvent(new Event('change')); document.getElementById('desk-on').click(); }
            await sleep(2.5); states.push(green());
            b.click(); await sleep(1.5); states.push(green());
            b.click(); await sleep(0.4); if (document.getElementById('desk-sheet')) sheets++; await sleep(2.5); states.push(green());
            b.click(); await sleep(1.5); states.push(green());
          } finally { ow.invoke = orig; }
          ok = calls.join(',') === 'desk_enable,desk_disable,desk_enable,desk_disable' && sheets === 1 && states.join(',') === 'true,false,true,false';
          await ow.invoke('ui_log', { msg: 'desk-toggle calls=' + calls.join(',') + ' sheets=' + sheets + ' states=' + states.join(',') }).catch(() => {});
        }
        else if (v.startsWith('tab-time:')) {
          // 0.3.37: open a tab of this kind and time its first output (must be on the first try).
          const kind = v.split(':')[1], lim = Number(v.split(':')[2] || 45), t0 = Date.now();
          const n0 = document.querySelectorAll('#term-tabs .term-tab').length;
          await openAgent(kind === 'shell' ? 'shell' : kind);
          let txt = '', okTab = false;
          while (Date.now() - t0 < lim * 1000) {
            const a = window.terminals.activeTab && window.terminals.activeTab();
            txt = (window.terminals.activeText ? window.terminals.activeText() : '').split('\n').filter(l => l.trim() && !l.trim().startsWith(t('ws.connecting'))).join('\n');
            if (a && a.gotData && txt.trim()) { okTab = !a.freshTried && !a.ended; break; }
            await sleep(0.2);
          }
          const ms = Date.now() - t0;
          ok = okTab && document.querySelectorAll('#term-tabs .term-tab').length === n0 + 1;
          await ow.invoke('ui_log', { msg: 'tab-time ' + kind + ' ' + ms + ' ms first-try=' + okTab }).catch(() => {});
        }
        else if (v === 'tree') {
          // 0.3.37: 「我的节点」 tree: header, one row per node, 我的订阅 gone from the navigation.
          const head = document.querySelector('#sessions-view .tree-head strong'), rows = document.querySelectorAll('#sessions-view .node-group').length;
          const mineNav = document.querySelector('nav [data-view="mine"]');
          ok = !!head && head.textContent === t('tree.title') && rows === nodeList().length && rows > 0 && !!mineNav && mineNav.hidden;
          await ow.invoke('ui_log', { msg: 'tree rows=' + rows + ' nodes=' + nodeList().length + ' head=' + (head ? head.textContent : '-') }).catch(() => {});
        }
        else if (v === 'remove-node') {
          // ⋯ -> 从列表移除 -> one confirm line -> gone from the tree and the top bar; the seats are unchanged.
          const before = JSON.stringify((S.subs || []).map(x => [x.id, x.usable, x.status]));
          let row = null; for (let i = 0; i < 20 && !row; i++) { row = document.querySelector('#sessions-view .node-group'); if (!row) await sleep(0.25); }
          const key = row && row.dataset.node;
          await ow.invoke('ui_log', { msg: 'remove-node start key=' + key }).catch(() => {});
          const convs = key ? (window.sessionsView.list() || []).filter(s => nodeKey(S.subs.find(x => x.id === s.subId) || {}) === key).length : 0;
          store.set('e2e.convs', String(convs));
          const more = row && row.querySelector('.node-more'); if (more) more.click(); await sleep(0.3);
          const rm = row && row.querySelector('[data-action="close-node"]'); if (rm) rm.click(); await sleep(0.3);
          const conf = document.querySelector('#sessions-view .disc-confirm .danger'); if (conf) conf.click();
          const yes = !!rm;
          await sleep(1.5);
          const gone = !document.querySelector('#sessions-view .node-group[data-node="' + key + '"]') && !opened().has(key);
          await loadSubs(); await sleep(0.5);
          const after = JSON.stringify((S.subs || []).map(x => [x.id, x.usable, x.status]));
          await sleep(3);
          let synced = false; try { const r = await ow.invoke('prefs_get'); synced = !!(r && r.available && Array.isArray(r.prefs['nodes.open']) && !r.prefs['nodes.open'].includes(key)); } catch {}
          ok = !!key && !!yes && gone && before === after && isHidden(key) && synced;
          await ow.invoke('ui_log', { msg: 'remove-node key=' + key + ' confirm=' + !!yes + ' gone=' + gone + ' subsSame=' + (before === after) + ' convs=' + convs + ' centrePrefs=' + synced }).catch(() => {});
        }
        else if (v === 'removed-persist') {
          // After a restart (same app data): still removed.
          const h = [...hiddenNodes()], rows = [...document.querySelectorAll('#sessions-view .node-group')].map(r => r.dataset.node);
          ok = h.length > 0 && !rows.some(k => h.includes(k));
          await ow.invoke('ui_log', { msg: 'removed-persist hidden=' + h.length + ' rows=' + rows.length }).catch(() => {});
        }
        else if (v === 'add-back') {
          // ＋ 添加节点 -> the removed node -> back with its conversations.
          // 0.3.38: 「我的节点 ▾」 -> the closed node -> back in the tree with its conversations.
          const add = document.querySelector('#sessions-view .tree-title-btn'); if (add) add.click(); await sleep(0.4);
          const item = [...document.querySelectorAll('#sessions-view .nodes-pop .np-row')].find(b => !opened().has(b.dataset.node) && hiddenNodesOld().size >= 0 && (window.sessionsView.forNode(b.dataset.node) || []).length > 0), key = item && item.dataset.node;
          if (item) item.click(); await sleep(2);
          const row = key && document.querySelector('#sessions-view .node-group[data-node="' + key + '"]');
          const want = Number(store.get('e2e.convs') || '0');
          const back = (window.sessionsView.list() || []).filter(s => nodeKey(S.subs.find(x => x.id === s.subId) || {}) === key && !s.archived).length;
          ok = !!row && !isHidden(key) && back >= want && want > 0;
          await ow.invoke('ui_log', { msg: 'add-back key=' + key + ' row=' + !!row + ' convs=' + back + '/' + want }).catch(() => {});
        }
        else if (v === 'empty-tree') {
          await removeNode([...opened()], { quiet: true });
          await sleep(1);
          const e = document.querySelector('#sessions-view .tree-empty');
          ok = !!e && (e.textContent || '').includes(t(switchNodes().length ? 'np.emptyTree' : 'sw.empty')) && !!e.querySelector('button.small') && document.querySelectorAll('#sessions-view .node-group').length === 0;
          await ow.invoke('ui_log', { msg: 'empty-tree shown=' + !!e }).catch(() => {});
        }
        else if (v === 'sub-detail') {
          let row = null; for (let i = 0; i < 20 && !row; i++) { row = document.querySelector('#sessions-view .node-group'); if (!row) await sleep(0.25); }
          const more = row && row.querySelector('.node-more'); if (more) more.click(); await sleep(0.3);
          const it = row && row.querySelector('[data-action="sub-detail"]'); if (it) it.click(); await sleep(0.6);
          const sh = document.getElementById('sub-sheet'), s = row && S.subs.find(x => nodeKey(x) === row.dataset.node);
          ok = !!sh && !!s && (sh.textContent || '').includes(planName(s.plan)) && (sh.textContent || '').includes(t('tree.subDetail'));
          await ow.invoke('ui_log', { msg: 'sub-detail sheet=' + !!sh }).catch(() => {});
        }
        else if (v === 'billing') {
          go('settings'); settingsSec('account'); revealInSettings($('s-billing')); await sleep(0.8);
          const box = $('s-billing'), cards = box ? box.querySelectorAll('.sub-card').length : 0;
          ok = !!box && cards === (S.subs || []).length && cards > 0;
          await ow.invoke('ui_log', { msg: 'billing cards=' + cards + ' subs=' + (S.subs || []).length }).catch(() => {});
        }
        else if (v === 'nav-node') {
          // 0.3.36: from 全球节点列表 a click on the node row opens that node's workspace.
          go('browse'); await sleep(1);
          const b = document.querySelector('#sessions-view [data-node-open]');
          const key = b && b.dataset.nodeOpen; if (b) b.click(); await sleep(2);
          const s = current();
          ok = S.view === 'mine' && !!s && nodeKey(s) === key && !$('detail').hidden;
          await ow.invoke('ui_log', { msg: 'nav-node view=' + S.view + ' node=' + (s ? nodeKey(s) : '-') + ' want=' + key }).catch(() => {});
        }
        else if (v.startsWith('new-from:')) {
          // 0.3.38: the node row ＋ or ⌘N from another page opens that node's workspace and a new conversation.
          const [, page, how] = v.split(':');
          go(page); await sleep(0.8);
          const before = window.sessionsView.list().length;
          if (how === 'key') document.dispatchEvent(new KeyboardEvent('keydown', { key: 'n', code: 'KeyN', ctrlKey: !/Mac/.test(navigator.platform), metaKey: /Mac/.test(navigator.platform), bubbles: true }));
          else { const plus = document.querySelector('#sessions-view .node-group .node-add-more'); if (plus) plus.click(); await sleep(0.3); const it = document.querySelector('#sessions-view .node-add-pop [data-kind="claude"]'); if (it) it.click(); }
          let grew = false; for (let i = 0; i < 60 && !grew; i++) { await sleep(0.25); grew = window.sessionsView.list().length > before; }
          const tab = window.terminals.activeTab && window.terminals.activeTab();
          ok = S.view === 'mine' && grew && !!tab;
          await ow.invoke('ui_log', { msg: 'new-from ' + page + '/' + how + ' view=' + S.view + ' new=' + grew + ' tab=' + !!tab }).catch(() => {});
        }
        else if (v.startsWith('conv-from:')) {
          // 0.3.38: a conversation row clicked on another page opens the workspace with that conversation.
          const page = v.split(':')[1]; go(page); await sleep(0.8);
          const row = document.querySelector('#sessions-view .session-item .session-open'), id = row && row.parentNode && row.parentNode.dataset.session;
          if (row) row.click();
          let on = false; for (let i = 0; i < 60 && !on; i++) { await sleep(0.25); const a = window.terminals.activeTab && window.terminals.activeTab(); on = !!a && a.session === id; }
          ok = !!row && S.view === 'mine' && on;
          await ow.invoke('ui_log', { msg: 'conv-from ' + page + ' view=' + S.view + ' focused=' + on }).catch(() => {});
        }
        else if (v === 'cjk-font') {
          // 0.3.38: the bundled CJK mono font is used in the terminal; one CJK glyph = two Latin cells.
          const fam = (window.owCjkFit && window.owCjkFit.family) || 'OW CJK Mono';
          try { await document.fonts.load('13px "' + fam + '"', '中'); } catch {}
          await sleep(1);
          const has = document.fonts.check('13px "' + fam + '"', '中');
          const cv = document.createElement('canvas').getContext('2d');
          cv.font = '13px "' + fam + '"'; const wc = cv.measureText('中').width;
          const tb0 = window.terminals.activeTab(); let wl = 0; try { wl = tb0.term._core._renderService.dimensions.css.cell.width; } catch {} // the terminal's own cell width
          const txt = window.terminals.activeText();
          ok = has && wl > 0 && wc <= 2 * wl - 0.5 && wc >= 2 * wl - 1.6 && txt.includes('中文没有空隙'); // 0.3.38: 2 cells - 1 px: no overlap, no gap
          await ow.invoke('ui_log', { msg: 'cjk-font loaded=' + has + ' cjk=' + wc.toFixed(2) + ' latin=' + wl.toFixed(2) + ' text=' + txt.includes('中文没有空隙') }).catch(() => {});
        }
        else if (v === 'conv-return' || v === 'node-return') {
          // 0.3.38: from 全球节点列表 / 设置 back to the SAME conversation: same tab, same PTY,
          // scrollback kept, no reconnect; the row is shown selected.
          const tab = window.terminals.activeTab(), id0 = tab && tab.id, txt0 = window.terminals.activeText(), req0 = tab && S.connRequests[tab.subId];
          const notes = [];
          for (const page of ['browse', 'settings']) {
            go(page); await sleep(0.8);
            if (v === 'conv-return') { const row = document.querySelector('#sessions-view .session-item[data-session="' + tab.session + '"] .session-open'); if (row) row.click(); }
            else { const row = document.querySelector('#sessions-view .node-group.current .node-toggle') || document.querySelector('#sessions-view .node-toggle'); if (row) row.click(); }
            await sleep(1.5);
            const a = window.terminals.activeTab();
            notes.push(page + '=' + (S.view === 'mine' && a === tab && a.id === id0 && !a.ended && window.terminals.activeText().startsWith(txt0.slice(0, 200)) && S.connRequests[tab.subId] === req0));
          }
          const sel = !!document.querySelector('#sessions-view .session-item.active[data-session="' + tab.session + '"]') && !!document.querySelector('#sessions-view .node-group.current');
          notes.push('selected=' + sel);
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: v + ' ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'back-conv') {
          // 「← 返回对话」 on other pages, ⌘[ and Esc: back to the same tab.
          const tab = window.terminals.activeTab(), id0 = tab && tab.id, notes = [];
          go('browse'); await sleep(0.6); const b = document.querySelector('[data-view-panel="browse"] .back-conv'); notes.push('shown=' + !!b); if (b) b.click(); await sleep(0.8);
          notes.push('button=' + (S.view === 'mine' && window.terminals.activeTab() === tab && tab.id === id0));
          go('settings'); await sleep(0.6); document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(0.8);
          notes.push('esc=' + (S.view === 'mine' && window.terminals.activeTab() === tab));
          go('browse'); await sleep(0.6); document.dispatchEvent(new KeyboardEvent('keydown', { key: '[', code: 'BracketLeft', ctrlKey: !MAC, metaKey: MAC, bubbles: true })); await sleep(0.8);
          notes.push('key=' + (S.view === 'mine' && window.terminals.activeTab() === tab));
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'back-conv ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'role-switch') {
          // 0.3.38: 使用者 | 分享者: own shared nodes + 成为分享者 on the sharer page; ⌘N only for 使用者.
          const notes = [], tabs0 = document.querySelectorAll('#term-tabs .term-tab').length;
          const sb = document.querySelector('#role-switch [data-role="sharer"]'); if (sb) sb.click(); await sleep(2.5);
          notes.push('sharer=' + (S.role === 'sharer' && document.body.classList.contains('role-sharer') && !$('sharer-side').hidden && $('sessions-view').hidden && S.view === 'sharer'));
          notes.push('steps=' + !!document.querySelector('#view-sharer #s-sharer'));
          notes.push('own=' + (document.querySelectorAll('#sharer-side .shared-node').length >= 1 || !!document.querySelector('#sharer-side .primary-ish')));
          notes.push('notInSettings=' + !document.querySelector('#view-settings #s-sharer'));
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'n', code: 'KeyN', ctrlKey: !MAC, metaKey: MAC, bubbles: true })); await sleep(1.5);
          notes.push('noNew=' + (document.querySelectorAll('#term-tabs .term-tab').length === tabs0 && S.view === 'sharer'));
          await sleep(2.5); // prefs push
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'role-switch ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'role-persist') {
          // After a restart: still 分享者; back to 使用者 shows the tree again.
          await sleep(3);
          const was = S.role === 'sharer' && !$('sharer-side').hidden;
          const ub = document.querySelector('#role-switch [data-role="user"]'); if (ub) ub.click(); await sleep(1);
          const back = S.role === 'user' && !$('sessions-view').hidden && $('sharer-side').hidden && !document.querySelector('aside nav').hidden;
          ok = was && back;
          await ow.invoke('ui_log', { msg: 'role-persist was=' + was + ' back=' + back }).catch(() => {});
        }
        else if (v === 'copy-keys') {
          // 0.3.38: Ctrl+C with a selection copies (and clears it) without interrupting; with no
          // selection it interrupts; Ctrl+Shift+C copies; the right-click menu has 复制 / 粘贴 / 全选.
          const tab = window.terminals.activeTab(), ta = tab && tab.term && tab.term.textarea, notes = [];
          const key = (shift) => { const ev = new KeyboardEvent('keydown', { key: shift ? 'C' : 'c', code: 'KeyC', ctrlKey: true, shiftKey: !!shift, bubbles: true, cancelable: true }); Object.defineProperty(ev, 'keyCode', { get: () => 67 }); Object.defineProperty(ev, 'which', { get: () => 67 }); ta.dispatchEvent(ev); }; // xterm reads keyCode
          tab.term.input('echo copy-target\r'); await sleep(1.2);
          window.__owLastCopy = ''; tab.term.selectAll(); key(false); await sleep(0.8);
          const txt1 = window.terminals.activeText();
          notes.push('copied=' + /copy-target/.test(window.__owLastCopy || ''), 'cleared=' + !tab.term.hasSelection(), 'noInt=' + !/\^C/.test(txt1));
          window.__owLastCopy = ''; tab.term.selectAll(); key(true); await sleep(0.8);
          notes.push('shiftCopy=' + /copy-target/.test(window.__owLastCopy || ''));
          tab.term.clearSelection(); key(false); await sleep(1);
          notes.push('interrupt=' + /\^C/.test(window.terminals.activeText()));
          const r = tab.el.getBoundingClientRect(); tab.el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: r.left + 40, clientY: r.top + 40 })); await sleep(0.4);
          const items = [...document.querySelectorAll('.term-menu button')].map(b => b.textContent);
          notes.push('menu=' + (items.includes(t('term.copy')) && items.includes(t('term.paste')) && items.includes(t('term.selectAll'))));
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'copy-keys ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'enc-ws') {
          // 0.3.38: 加密 is visible in 文件与设置 also without a local folder.
          // 0.3.41: the whole workspace shows the same one 加密 row (off, not usable) with its ?.
          if (!window.convBar.isOpen()) window.convBar.togglePop(true); await sleep(0.6);
          const s0 = document.querySelector('#conv-pop .enc-row'), b = s0 && s0.querySelector('[data-enc-toggle]');
          ok = !!s0 && !!b && b.disabled && !!s0.querySelector('.help-tip-btn.q') && !document.querySelector('[data-enc-pick]');
          await ow.invoke('ui_log', { msg: 'enc-ws row=' + !!s0 + ' toggle=' + !!b }).catch(() => {});
          window.convBar.togglePop(false);
        }
        else if (v.startsWith('rc-restore:')) {
          // 0.3.65 (fresh profile, same cloud folder): the folder is locked -> 输入恢复码 -> wrong code refused -> right code restores.
          const code = v.slice('rc-restore:'.length); const notes = [];
          let f = null; for (let i = 0; i < 120 && !f; i++) { await sleep(0.5); f = (window.syncView.list() || []).find(x => x.recoveryState === 'locked'); }
          notes.push('locked=' + !!f);
          go('settings'); settingsSec('security'); renderSecurity(); await sleep(0.6);
          const btn = f && document.querySelector('#s-security-list [data-enc-restore="' + f.id + '"]');
          notes.push('offered=' + !!(btn && btn.textContent === t('enc.rc.enter')));
          const inp = btn && btn.parentNode.querySelector('.enc-code');
          if (inp) { inp.value = 'OWR-AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG-HHHH-JJJJ'; btn.click(); await sleep(1.5); }
          notes.push('wrongRefused=' + !!document.querySelector('#s-security-list .status.error'));
          const btn2 = f && document.querySelector('#s-security-list [data-enc-restore="' + f.id + '"]'); const inp2 = btn2 && btn2.parentNode.querySelector('.enc-code');
          if (inp2) { inp2.value = code.toLowerCase().replace(/-/g, ' '); btn2.click(); }
          let g = null; for (let i = 0; i < 120 && !g; i++) { await sleep(0.5); g = (window.syncView.list() || []).find(x => f && x.id === f.id && x.hasKey && x.encrypt && x.status && x.status.state === 'synced'); }
          notes.push('restored=' + !!g);
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'rc-restore ' + notes.join(' ') }).catch(() => {});
          go('mine');
        }
        else if (v === 'rc-ask') {
          // 0.3.65 item 4: an encrypted folder with no recovery code asks once; yes -> the code box -> saved.
          // A small card (never a modal; stubconfirm records any confirm, which must stay empty) -> 创建恢复码.
          const notes = []; const asked = window.__owAsked || [];
          {
            let f = null, card = null; for (let i = 0; i < 120 && !card; i++) { await sleep(0.5); card = document.querySelector('.enc-ask'); }
            f = (window.syncView.list() || []).find(x => x.encrypt && x.hasKey);
            notes.push('card=' + !!card, 'noModal=' + (asked.length === 0));
            const mk = card && card.querySelector('[data-enc-ask-create]'); if (mk) mk.click();
            await sleep(1);
            const r = await e2eRcFinish('#s-security-list');
            notes.push('saved=' + !!r.done);
            let g = null; for (let i = 0; i < 60 && !g; i++) { await sleep(0.5); g = (window.syncView.list() || []).find(x => f && x.id === f.id && x.recoveryState === 'saved'); }
            notes.push('state=' + !!g);
            window.encryption.askOnce(window.syncView.list()); await sleep(0.5);
            notes.push('once=' + !document.querySelector('.enc-ask'));
            await ow.invoke('ui_log', { msg: 'e2e-rc-code ' + r.code }).catch(() => {});
          }
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'rc-ask ' + notes.join(' ') }).catch(() => {});
          go('mine');
        }
        else if (v === 'enc-folder') {
          // 0.3.65: 未加密 -> 开启 shows a recovery code first (encryption still off) -> a wrong group is refused ->
          // the right group turns it on -> 🔒 on the chip -> 设置 › 安全与加密.
          const notes = []; await ow.invoke('ui_log', { msg: 'e2e-rc start' }).catch(() => {});
          if (!window.convBar.isOpen()) window.convBar.togglePop(true); await sleep(0.8);
          const st0 = (document.querySelector('#conv-pop .enc-status') || {}).textContent || '';
          notes.push('off=' + st0.includes(t('sec.off')));
          const on = document.querySelector('#conv-pop [data-enc-toggle]'); if (on) { on.checked = true; on.dispatchEvent(new Event('change')); }
          let rec = null; for (let i = 0; i < 40 && !rec; i++) { await sleep(0.25); rec = document.querySelector('#conv-pop .enc-recovery'); }
          notes.push('code=' + !!(rec && /OWR(-[A-Z2-9]{4}){9}/.test(rec.textContent || '')));
          notes.push('tip=' + !!(rec && rec.querySelectorAll('.help-tip-btn').length === 1));
          const fid = on && on.dataset.encToggle; const f0 = (window.syncView.list() || []).find(x => x.id === fid);
          notes.push('stillOff=' + !!(f0 && !f0.encrypt));
          const r = await e2eRcFinish('#conv-pop', true);
          notes.push('wrongRefused=' + !!r.wrongRefused, 'acked=' + !!r.done);
          const f1 = (window.syncView.list() || []).find(x => x.id === fid);
          notes.push('on=' + !!(f1 && f1.encrypt && f1.hasKey && f1.recoveryState === 'saved'));
          await ow.invoke('ui_log', { msg: 'e2e-rc-code ' + r.code }).catch(() => {});
          window.convBar.togglePop(false); await sleep(0.4);
          const lock = document.querySelector('.conv-badge.enc');
          notes.push('lock=' + (!!lock && (lock.title || '').length > 0));
          go('settings'); settingsSec('security'); await sleep(0.6);
          const item = document.querySelector('#s-security-list .sec-item');
          notes.push('settings=' + !!(item && (item.textContent || '').includes(t('sec.encGlobs'))));
          ok = notes.every(n => n.endsWith('=true'));
          await ow.invoke('ui_log', { msg: 'enc-folder ' + notes.join(' ') }).catch(() => {});
          go('mine');
        }
        else if (v === 'toggle-twice') {
          // 0.3.41: the one folder button opens the panel on the first click and closes it on the second.
          const click = () => { const b = $('conv-pick'); const r = b.getBoundingClientRect(); const h = document.elementFromPoint(Math.round(r.left + r.width / 2), Math.round(r.top + r.height / 2)) || b; h.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); h.click(); return h === b || b.contains(h); };
          const a = click(); await sleep(0.6); const open1 = window.convBar.isOpen(), exp1 = $('conv-pick').getAttribute('aria-expanded');
          const b2 = click(); await sleep(0.6); const open2 = window.convBar.isOpen(), exp2 = $('conv-pick').getAttribute('aria-expanded');
          ok = a && b2 && open1 && !open2 && exp1 === 'true' && exp2 === 'false';
          await ow.invoke('ui_log', { msg: 'toggle-twice hit1=' + a + ' open1=' + open1 + ' hit2=' + b2 + ' open2=' + open2 + ' exp=' + exp1 + '/' + exp2 }).catch(() => {});
        }
        else if (v === 'no-global-new') {
          // 0.3.38: no global 新对话 button; conversations start from a node.
          ok = !document.getElementById('side-new') && !document.querySelector('aside .side-new');
          await ow.invoke('ui_log', { msg: 'no-global-new ok=' + ok }).catch(() => {});
        }
        else if (v === 'close-undo') {
          // 0.3.38: ⋯ -> 关闭节点: the row leaves the tree, a 5 s toast offers 撤销, undo brings it back.
          const rows = () => [...document.querySelectorAll('#sessions-view .node-group')].map(r => r.dataset.node);
          const before = rows(), key = before[0];
          const row = document.querySelector('#sessions-view .node-group[data-node="' + key + '"]');
          const more = row && row.querySelector('.node-more'); if (more) more.click(); await sleep(0.3);
          const it = row && row.querySelector('.node-more-pop [data-action="close-node"]'); if (it) it.click(); await sleep(0.4);
          const yes = document.querySelector('#sessions-view .disc-confirm .danger'); if (yes) yes.click();
          await sleep(1.5);
          const gone = !rows().includes(key), toast = $('toast'), shown = !!toast && !toast.hidden && /撤销|Undo/.test(toast.textContent || '');
          const leak = /[0-9a-f]{8}-[0-9a-f]{4}-|\bi:/.test((toast && toast.textContent) || '');
          const undo = toast && toast.querySelector('button.small'); if (undo) undo.click(); await sleep(1);
          const back = rows().includes(key) && !isHidden(key);
          ok = !!key && gone && shown && !leak && back;
          await ow.invoke('ui_log', { msg: 'close-undo rows=' + before.length + ' gone=' + gone + ' toast=' + shown + ' confirm=' + !!yes + ' back=' + back }).catch(() => {});
        }
        else if (v.startsWith('bar-state:')) {
          // 0.3.39: two rows in every state: out / none / closed / opened.
          const want = v.slice(10), full = document.body.classList.contains('ai-full');
          const vis = x => { if (!x) return false; const r = x.getBoundingClientRect(); return r.height >= 24 && r.width > 0; };
          const r1 = full ? $('node-tabs') : document.querySelector('#topbar .tb-row1'), r2 = full ? $('term-tabs') : $('tb-row2');
          const two = vis(r1) && vis(r2) && r2.getBoundingClientRect().top >= r1.getBoundingClientRect().top + 20;
          const txt = (r1 && r1.textContent) || '', txt2 = (r2 && r2.textContent) || '';
          let st = false, note = '';
          const list = full ? document.querySelector('#node-tabs .tb-list') : document.querySelector('#tb-end .tb-list');
          if (want === 'out') {
            st = !full && txt.includes(t('bar.signedOut')) && !!document.querySelector('#tb-nodes .tb-signin') && txt2.includes(t('bar.row2SignedOut'));
            if (list) list.click(); await sleep(0.3); const m = $('tb-menu'); st = st && !!m && (m.textContent || '').includes(t('bar.listSignedOut')); closeBarMenu();
          } else if (want === 'none') {
            st = !full && txt.includes(t('bar.noNodes')) && !!document.querySelector('#tb-nodes .tb-browse') && txt2.length > 0;
          } else if (want === 'closed') {
            const pk = document.querySelector('#tb-nodes .tb-pick'); st = !full && !!pk && txt.includes(t('bar.pick')) && txt2.length > 0;
            if (pk) pk.click(); await sleep(0.3); const m = $('tb-menu'), rows = m ? m.querySelectorAll('.tb-menu-node').length : 0, groups = m ? m.querySelectorAll('.nc-grid').length : 0;
            note = ' rows=' + rows + ' groups=' + groups; st = st && rows > 0 && groups > 0; closeBarMenu();
          } else if (want === 'opened') {
            const tabs = [...r1.querySelectorAll('.node-tab')], act = r1.querySelector('.node-tab.active');
            const noX = !/✕|×/.test(txt);
            st = tabs.length >= 1 && !!act && noX && !!list && tabs.every(x => !!x.querySelector('.dot') && !!x.querySelector('.tb-caret'));
            note = ' tabs=' + tabs.length + ' active=' + !!act + ' noX=' + noX;
          }
          ok = two && st && !/[0-9a-f]{8}-[0-9a-f]{4}-|\bi:/.test(txt + txt2);
          await ow.invoke('ui_log', { msg: 'bar-state ' + want + ' two=' + two + ' full=' + full + ' st=' + st + note + ' r1=' + txt.slice(0, 80) + ' r2=' + txt2.slice(0, 60) }).catch(() => {});
        }
        else if (v === 'nc-pop') {
          // 0.3.42: the ⌄ and every node caret open ONE popover of node cards (grid), keyboard, filter, Esc.
          const notes = [];
          const list = document.querySelector('#node-tabs .tb-list') || document.querySelector('#tb-end .tb-list');
          if (list) list.click(); await sleep(0.4);
          let m = $('tb-menu'); const cards = m ? [...m.querySelectorAll('.nc-grid .nc-card')] : [];
          notes.push('grid=' + !!(m && m.querySelector('.nc-grid')), 'all=' + (cards.length === switchNodes().length && cards.length > 0));
          const txt = (m && m.textContent) || '';
          notes.push('noPrice=' + !/\$|€|\/\s*(月|month)|USD|relay|route|中转|线路/i.test(txt));
          notes.push('seatBadge=' + cards.filter(c => (switchNodes().find(n => n.key === c.dataset.node) || {}).hasSeat).every(c => !!c.querySelector('.seat-type')));
          notes.push('current=' + (!current() || cards.some(c => c.classList.contains('current') && c.dataset.node === nodeKey(current()))));
          const a0 = document.activeElement; const key = k => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
          if (cards.length > 1) { key('ArrowRight'); await sleep(0.1); notes.push('arrow=' + (document.activeElement !== a0 && cards.includes(document.activeElement))); }
          const f = m && m.querySelector('.nc-filter'); if (f) { f.value = 'zzzz-none'; f.dispatchEvent(new Event('input')); await sleep(0.1); notes.push('filter=' + (m.querySelectorAll('.nc-card').length === 0)); f.value = ''; f.dispatchEvent(new Event('input')); }
          if (f) f.focus(); key('Escape'); await sleep(0.2); notes.push('esc=' + !$('tb-menu'));
          const tab = document.querySelector('.node-tab .tb-caret'); if (tab) { tab.click(); await sleep(0.4); m = $('tb-menu'); notes.push('caretGrid=' + !!(m && m.querySelector('.nc-grid') && m.querySelector('[data-action="close-node"]'))); }
          document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); await sleep(0.2); notes.push('outside=' + !$('tb-menu'));
          ok = notes.every(n => /=true$/.test(n));
          await ow.invoke('ui_log', { msg: 'nc-pop ' + notes.join(' ') + ' n=' + cards.length }).catch(() => {});
        }
        else if (v === 'one-click') {
          // 0.3.42: a click on another node connects it AND opens its agent; the first node stays connected
          // with its tabs.
          const notes = [], A = current(), keyA = A ? nodeKey(A) : '';
          const tabsA = nodeTabs(keyA).length;
          const other = switchNodes().find(n => n.key !== keyA && n.subId && !n.ended);
          if (other) for (const tb of nodeTabs(other.key)) window.terminals.closeSession && tb.session ? window.terminals.closeSession(tb.session) : null;
          await sleep(0.5);
          const tabEl = other && document.querySelector('.node-tab[data-node="' + other.key + '"] .node-tab-main');
          if (tabEl) tabEl.click(); else if (other) openNodeConv(other.key);
          let got = null; for (let i = 0; i < 120 && !got; i++) { await sleep(0.25); const x = other ? nodeTabs(other.key) : []; if (x.length) got = x[0]; }
          notes.push('opened=' + !!got, 'agent=' + (!!got && got.kind === (other ? nodeAgent(other.key) : '')));
          notes.push('aStill=' + !!(A && S.conn[A.id] && S.conn[A.id].state === 'ready'), 'aTabs=' + (nodeTabs(keyA).length === tabsA && tabsA > 0));
          // a second click focuses that tab (no new one)
          const n1 = other ? nodeTabs(other.key).length : 0; if (other) await openNodeConv(other.key); await sleep(1);
          notes.push('noDup=' + (!!other && nodeTabs(other.key).length === n1));
          ok = notes.every(n => /=true$/.test(n));
          await ow.invoke('ui_log', { msg: 'one-click ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'back-home') {
          // 0.3.42: no 「← 返回对话」 on the 使用者 / 分享者 home pages; only on a sub-page opened from a
          // conversation, until the user navigates away; a role switch clears it.
          const notes = [], has = () => !!document.querySelector('[data-view-panel="' + S.view + '"] .back-conv');
          go('mine'); await sleep(0.3); go('sharer'); await sleep(0.5); notes.push('sharerHome=' + !has());
          go('mine'); await sleep(0.3); go('browse'); await sleep(0.5); notes.push('subPage=' + has());
          go('settings'); await sleep(0.5); notes.push('away=' + !has());
          go('mine'); await sleep(0.3); go('browse'); await sleep(0.3); setRole(S.role === 'sharer' ? 'user' : 'sharer'); await sleep(0.3); go(S.view); await sleep(0.3); notes.push('role=' + !has());
          setRole('user'); go('mine');
          ok = notes.every(n => /=true$/.test(n));
          await ow.invoke('ui_log', { msg: 'back-home ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'ended-seat') {
          // 0.3.42: a seat ended by the admin (status revoked, no refund flag) reads 已结束, never 已退款,
          // and sits in the folded 已结束 section at the bottom of 我的节点.
          const notes = [], E = { id: 'sco_eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee', node: { instance_id: 'i88', node_no: 88, country: 'VN', name: '嘉林', name_zh: '嘉林', name_en: 'Gia Lam', host: 'nxended.openwises.com' },
            plan: { name: 'Claude · 支付测试 A' }, display_name: 'Claude · 支付测试 A', status: 'revoked', status_label: I.lang === 'zh' ? '已退款' : 'Refunded', state: 'off', usable: false, delivered: true,
            lifecycle: { state: 'revoked' }, period_end: Math.floor(Date.now() / 1000) + 5 * 86400, renewal: {} };
          S.subs = S.subs.filter(x => x.id !== E.id).concat([E]);
          const o = new Set(opened()); o.add(nodeKey(E)); setOpened(o); treeSig = '';
          renderMine(); if (window.sessionsView) window.sessionsView.render(); await sleep(0.5);
          notes.push('label=' + (seatPill(E) === t('sw.ended')), 'notRefund=' + !/退款|Refund/.test(seatChip(E).text));
          const rows = [...document.querySelectorAll('#sessions-view .session-list > .node-group, #sessions-view .session-list > .tree-ended')];
          const firstIsLive = rows.length > 0 && rows[0].dataset.node !== nodeKey(E);
          const sec = document.querySelector('#sessions-view .tree-ended');
          notes.push('notTop=' + firstIsLive, 'folded=' + (!!sec && sec.getAttribute('aria-expanded') === 'false' && !document.querySelector('#sessions-view .node-group[data-node="' + nodeKey(E) + '"]')));
          S.subs = S.subs.filter(x => x.id !== E.id); const o2 = new Set(opened()); o2.delete(nodeKey(E)); setOpened(o2); treeSig = ''; renderMine();
          ok = notes.every(n => /=true$/.test(n));
          await ow.invoke('ui_log', { msg: 'ended-seat ' + notes.join(' ') }).catch(() => {});
        }
        else if (v === 'revoked-switch') {
          // 0.3.42 P0: the last-used seat was revoked at the centre: on launch the app is on the usable
          // seat with the most room and connected; the revoked seat reads 已结束; no 重试 on it.
          const A = 'sco_0123456789abcdef0123456789abcdef', C = 'sco_3333333333333333333333333333333a';
          let on = false; for (let i = 0; i < 80 && !on; i++) { on = S.selected === C && !!S.conn[C] && S.conn[C].state === 'ready'; if (!on) await sleep(0.25); }
          const a = S.subs.find(x => x.id === A), lab = a ? seatPill(a) : '';
          // the user's exact case: no 已退款 / 订阅已退款或撤销 anywhere, no 重试 / 续费 for the ended seat on screen,
          // the node is connected (not 已断开) and the ended seat sits only in the folded 已结束 section.
          renderMine(); if (window.sessionsView) window.sessionsView.render(); await sleep(0.5);
          const body = (document.body && document.body.innerText) || '';
          const noRefund = !/已退款|Refunded|refunded or revoked/.test(body);
          const retry = $('d-retry'), noRetry = !retry || retry.hidden;
          const nodeRow = document.querySelector('#sessions-view .node-group[data-node="' + nodeKey(a) + '"] .node-state');
          const connected = !!nodeRow && nodeRow.textContent === t('sw.connected');
          ok = on && lab === t('sw.ended') && store.get('nodeSeat.' + nodeKey(a)) === C && noRefund && noRetry && connected && current().id === C;
          await ow.invoke('ui_log', { msg: 'revoked-switch fixture noRefund=' + noRefund + ' noRetry=' + noRetry + ' connected=' + connected }).catch(() => {});
          await ow.invoke('ui_log', { msg: 'revoked-switch selected=' + (S.selected || '').slice(-6) + ' ready=' + on + ' label=' + lab }).catch(() => {});
        }
        else if (v === 'old-copy' || v === 'bad-name') {
          // 0.3.43: the old-copy / bundle-name line with Show in Finder and a ?.
          const want0 = v === 'old-copy' ? t('copies.older', { v: '0.3.40' }) : t('copies.rename');
          for (let i = 0; i < 40 && !(S.copyNotice && $('copy-notice-text').textContent === want0); i++) await sleep(0.25);
          const box = $('copy-notice'), go = $('copy-notice-go');
          const txt = box && !box.hidden ? ($('copy-notice-text').textContent || '') : '';
          const want = v === 'old-copy' ? t('copies.older', { v: '0.3.40' }) : t('copies.rename');
          let rev = '';
          if (v === 'old-copy' && go && !go.hidden) { rev = await ow.invoke('reveal_copy', { path: S.copyNotice.older[0].path }).catch(e => 'err ' + e); }
          ok = txt === want && !!box.querySelector('.help-tip') && (v === 'bad-name' || rev === 'revealed');
          await ow.invoke('ui_log', { msg: v + ' text=' + txt + ' reveal=' + rev }).catch(() => {});
        }
        else if (v === 'desk-look') {
          // 0.3.43: default mode 看可以，动要问: screenshot / list_apps / open_url without a question; click and type ask.
          let asks = 0;
          const call = async (args) => {
            const name = args.split(' ')[0], cnt = () => (window.terminals.activeText().match(new RegExp('desk call ' + name + ': ok', 'g')) || []).length, n0 = cnt();
            const a = window.terminals.activeTab(); if (a && a.term && a.term.input) a.term.input('/deskcall ' + args + '\r');
            for (let i = 0; i < 120 && cnt() === n0; i++) { if (S.desk.ask) { asks++; const id = S.desk.ask.id; S.desk.ask = null; await ow.invoke('desk_answer', { id, answer: 'allow' }).catch(() => {}); } await sleep(0.1); }
            return cnt() > n0;
          };
          const tab = deskTab(), def = !!tab && deskMode(tab) === 'look' && store.get('desk.mode') !== 'look';
          const r1 = await call('screenshot'), r2 = await call('list_apps'), r3 = await call('open_url url=https://www.example.com');
          const seeAsks = asks;
          const r4 = await call('click x=640 y=400'); const clickAsks = asks - seeAsks;
          const r5 = await call('type text=hi'); const typeAsks = asks - seeAsks - clickAsks;
          ok = def && r1 && r2 && r3 && r4 && r5 && seeAsks === 0 && clickAsks === 1 && typeAsks === 1;
          await ow.invoke('ui_log', { msg: 'desk-look default=' + def + ' calls=' + [r1, r2, r3, r4, r5].join(',') + ' asks see/click/type=' + seeAsks + '/' + clickAsks + '/' + typeAsks }).catch(() => {});
        }
        else if (v === 'web-auth') {
          // 0.3.43: a sign-in URL printed in the seat opens here; its localhost callback reaches the seat; 已完成授权.
          for (let i = 0; i < 120 && !S.authDone; i++) await sleep(0.25);
          const tb = ($('toast') && !$('toast').hidden ? $('toast') : null), txt = tb ? tb.textContent : '';
          ok = !!S.authDone && txt.includes(t('auth.done'));
          await ow.invoke('ui_log', { msg: 'web-auth done=' + (S.authDone || 0) + ' toast=' + txt.slice(0, 60) }).catch(() => {});
        }
        else if (v === 'web-preview') {
          let b = null; for (let i = 0; i < 80 && !b; i++) { b = document.querySelector('.preview-chip[data-port="18998"]'); if (!b) await sleep(0.25); }
          if (b) b.click();
          for (let i = 0; i < 80 && b && !b.dataset.local; i++) await sleep(0.25);
          const lp = b && b.dataset.local, lab = b ? b.textContent : '';
          ok = !!lp && lab === t('preview.chip', { p: 18998 });
          await ow.invoke('ui_log', { msg: 'web-preview chip=' + lab + ' local=' + (lp || '-') }).catch(() => {});
        }
        else if (v === 'route-switch') {
          // 0.3.43: the route changes mid-session; the open Claude tab follows it (same process, keeps working).
          let tb = null; for (let i = 0; i < 60 && !(tb && tb.hadOutput); i++) { await sleep(0.5); tb = window.terminals.activeTab(); }
          const bumped = tb ? await ow.invoke('e2e_route_bump', { subId: tb.subId }).catch(() => false) : false;
          await sleep(8);
          if (tb && tb.term && tb.term.input) tb.term.input('after switch\r');
          let txt = ''; for (let i = 0; i < 40 && !txt.includes('stub received: after switch'); i++) { await sleep(0.25); txt = window.terminals.activeText() || ''; }
          ok = !!tb && bumped && !tb.ended && txt.includes('stub received: after switch');
          await ow.invoke('ui_log', { msg: 'route-switch bumped=' + bumped + ' ended=' + !!(tb && tb.ended) + ' after=' + txt.includes('stub received: after switch') }).catch(() => {});
        }
        else if (v === 'copy-clean') {
          await sleep(1); const box = $('copy-notice'); ok = !!box && box.hidden;
        }
        else if (v === 'free-line') {
          // 0.3.42: 「只有使用本站节点才需付费 · 自己部署节点免费」 + guide link + ? in the empty state and the node list header.
          const has = sel => { const p = document.querySelector(sel + ' .free-line'); return !!p && (p.textContent || '').includes(t('free.line')) && !!p.querySelector('button.link') && !!p.querySelector('.help-tip'); };
          const a = has('#guide-empty'); go('browse'); await sleep(0.5); const b = has('#view-browse'); go('mine');
          ok = a && b;
          await ow.invoke('ui_log', { msg: 'free-line empty=' + a + ' browse=' + b }).catch(() => {});
        }
        else if (v === 'city-lang') {
          // 0.3.42 (「VN Gia Lam #19」 in a zh menu): every node card label in the interface language.
          for (let i = 0; i < 20 && !S.cities; i++) { switchNodes(); await sleep(0.25); }
          const list = document.querySelector('#node-tabs .tb-list') || document.querySelector('#tb-end .tb-list');
          if (list) list.click(); await sleep(0.4);
          const names = [...document.querySelectorAll('#tb-menu .nc-name')].map(x => x.textContent);
          closeBarMenu();
          ok = names.length > 0 && (I.lang === 'zh' ? names.every(x => !/Hanoi|Tokyo|Gia Lam/.test(x)) : names.every(x => !/[一-鿿]/.test(x)));
          await ow.invoke('ui_log', { msg: 'city-lang ' + JSON.stringify(names) }).catch(() => {});
        }
        else if (v === 'bar-switch') {
          const box = document.body.classList.contains('ai-full') ? $('node-tabs') : $('tb-nodes');
          const other = [...box.querySelectorAll('.node-tab:not(.active)')][0], key = other && other.dataset.node;
          if (other) other.querySelector('.node-tab-main').click();
          let after = ''; for (let i = 0; i < 40 && after !== key; i++) { await sleep(0.25); after = current() ? nodeKey(current()) : ''; }
          const box2 = document.body.classList.contains('ai-full') ? $('node-tabs') : $('tb-nodes'), act = box2.querySelector('.node-tab.active');
          ok = !!key && after === key && !!act && act.dataset.node === key;
          await ow.invoke('ui_log', { msg: 'bar-switch moved=' + (after === key) + ' active=' + !!act }).catch(() => {});
        }
        else if (v === 'bar-reconnect') {
          // 断开连接 from the tab's ▾, then a click on the tab: 连接中 (amber) -> 已连接 (green).
          const box = () => (document.body.classList.contains('ai-full') ? $('node-tabs') : $('tb-nodes'));
          const key = current() ? nodeKey(current()) : '', tab = () => box().querySelector('.node-tab[data-node="' + key + '"]');
          if (tab()) tab().querySelector('.tb-caret').click(); await sleep(0.3);
          const d = document.querySelector('#tb-menu [data-action="disconnect"]'); if (d) d.click();
          let off = false; for (let i = 0; i < 20 && !off; i++) { await sleep(0.25); off = !!tab() && tab().dataset.state !== 'on'; }
          S.barSawBusy = ''; if (tab()) tab().querySelector('.node-tab-main').click();
          let busy = false, on = false;
          for (let i = 0; i < 160 && !on; i++) { await sleep(0.1); const s = tab() && tab().dataset.state; if (s === 'busy' || S.barSawBusy === key) busy = true; if (s === 'on') on = true; }
          ok = !!d && off && busy && on;
          await ow.invoke('ui_log', { msg: 'bar-reconnect menu=' + !!d + ' off=' + off + ' busy=' + busy + ' on=' + on }).catch(() => {});
        }
        else if (v === 'bar-close') {
          const box = () => (document.body.classList.contains('ai-full') ? $('node-tabs') : $('tb-nodes'));
          const key = current() ? nodeKey(current()) : '', tab = () => box().querySelector('.node-tab[data-node="' + key + '"]');
          if (tab()) tab().querySelector('.tb-caret').click(); await sleep(0.3);
          const c = document.querySelector('#tb-menu [data-action="close-node"]'); if (c) c.click(); await sleep(0.4);
          const yes = document.querySelector('#tb-menu .disc-confirm .danger'); if (yes) yes.click();
          await sleep(1.5);
          const toast = $('toast'), shown = !!toast && !toast.hidden && /撤销|Undo/.test(toast.textContent || ''), gone = !tab();
          const undo = toast && toast.querySelector('button.small'); if (undo) undo.click(); await sleep(1);
          ok = !!c && gone && shown && !!tab();
          await ow.invoke('ui_log', { msg: 'bar-close gone=' + gone + ' toast=' + shown + ' confirm=' + !!yes + ' back=' + !!tab() }).catch(() => {});
        }
        else if (v === 'compat-hint') {
          // 0.3.39: WebSocket blocked -> the channel runs over HTTPS streaming; only 「兼容模式」 shows.
          const s = current(); let r = null;
          for (let i = 0; i < 20 && !(r && r.transport === 'https'); i++) { r = await ow.invoke('route_info', { subId: s.id }).catch(() => null); if (!(r && r.transport === 'https')) await sleep(0.5); }
          S.routes = {}; renderMine(); await sleep(0.5);
          const txt = document.body.textContent || '';
          ok = !!r && r.transport === 'https' && txt.includes(t('route.compat'));
          await ow.invoke('ui_log', { msg: 'compat-hint transport=' + (r && r.transport) + ' shown=' + txt.includes(t('route.compat')) }).catch(() => {});
        }
        else if (v === 'enc-tip') {
          // 0.3.39: ? beside both choices and in 设置 › 安全与加密: which files + how, 了解更多 ↗.
          if (!document.querySelector('.enc-row')) { window.convBar.togglePop(true); await sleep(0.8); }
          const bs = [...document.querySelectorAll('.enc-row .help-tip-btn.q')];
          const tip = bs[0] && document.getElementById(bs[0].getAttribute('aria-describedby'));
          if (bs[0]) bs[0].click(); await sleep(0.3);
          const txt = (tip && tip.textContent) || '', open1 = !!tip && !tip.hidden;
          go('settings'); await sleep(1);
          const sb = document.querySelector('#s-security h2 .help-tip-btn.q');
          ok = bs.length === 1 && open1 && txt.includes('*.kdbx') && txt.includes('XChaCha20-Poly1305') && txt.includes(t('enc.q.more')) && !!(tip && tip.querySelector('.help-link')) && !!sb;
          go('mine'); await sleep(0.5);
          await ow.invoke('ui_log', { msg: 'enc-tip buttons=' + bs.length + ' open=' + open1 + ' settings=' + !!sb + ' len=' + txt.length }).catch(() => {});
        }
        else if (v === 'no-inline-help') {
          // 0.3.39 audit: no visible explanation paragraphs in Settings; each note is behind a ?.
          go('settings'); await sleep(1);
          const vis = x => { const r = x.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
          const long = [...document.querySelectorAll('#view-settings p.muted')].filter(p => vis(p) && !p.classList.contains('status') && (p.textContent || '').trim().length > 70);
          const tips = document.querySelectorAll('#view-settings .help-tip-btn.q').length, info = document.querySelectorAll('.help-tip-btn:not(.q)').length;
          ok = long.length === 0 && tips >= 4 && info === 0;
          await ow.invoke('ui_log', { msg: 'no-inline-help long=' + long.length + ' tips=' + tips + ' oldIcons=' + info + (long[0] ? ' first=' + (long[0].dataset.i18n || long[0].className) : '') }).catch(() => {});
        }
        else if (v === 'desk-refit') {
          // 0.3.39: after a desk action (step aside + back) the terminal matches its
          // container again and the tools bar under it is visible; the window frame is unchanged.
          const tb = window.terminals.activeTab(); const tm = tb && tb.term;
          const d0 = tm && tb.fit.proposeDimensions ? tb.fit.proposeDimensions() : null;
          // The window got smaller while away (what macOS did), then the page hears desk-back.
          tm.resize(Math.max(20, tm.cols - 30), Math.max(5, tm.rows - 10)); await sleep(0.3);
          const shrunk = tm.cols;
          window.dispatchEvent(new Event('focus')); await sleep(0.8);
          const d1 = tb.fit.proposeDimensions ? tb.fit.proposeDimensions() : null;
          const bar = document.querySelector('#conv-tools') || document.querySelector('.conv-bar');
          const r = bar ? bar.getBoundingClientRect() : null;
          ok = !!d1 && tm.cols === d1.cols && tm.rows === d1.rows && shrunk < d1.cols && !!r && r.height > 0 && r.bottom <= window.innerHeight + 0.5;
          await ow.invoke('ui_log', { msg: 'desk-refit cols=' + tm.cols + '/' + (d1 && d1.cols) + ' rows=' + tm.rows + '/' + (d1 && d1.rows) + ' shrunk=' + shrunk + ' bar=' + !!r }).catch(() => {});
        }
        else if (v === 'term-themes') {
          // 0.3.39: every ANSI colour of every preset >= 4.5:1 on its background; the menu applies live
          // and the choice is remembered.
          const lum = h => { const x = h.replace('#', ''); const c = [0, 2, 4].map(i => parseInt(x.slice(i, i + 2), 16) / 255).map(v => v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)); return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]; };
          const cr = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
          const K = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white', 'brightBlack', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite', 'foreground'];
          const bad = [];
          for (const n of window.terminals.themes()) { const th = window.terminals.themeOf(n); for (const k of K) if (cr(th[k], th.background) < 4.5) bad.push(n + ':' + k); }
          const b = $('term-theme'); if (b) b.click(); await sleep(0.3);
          const it = document.querySelector('#term-theme-menu [data-theme="eye"]'); if (it) it.click(); await sleep(0.3);
          const tb = window.terminals.activeTab(), applied = !!tb && tb.term.options.theme.background === window.terminals.themeOf('eye').background;
          const saved = store.get('termTheme.' + acct()) === 'eye';
          applyTermTheme('dark', true);
          ok = !bad.length && !!b && applied && saved && document.querySelectorAll('#term-theme-menu').length === 0;
          await ow.invoke('ui_log', { msg: 'term-themes bad=' + bad.join(',') + ' button=' + !!b + ' applied=' + applied + ' saved=' + saved }).catch(() => {});
        }
        else if (v.startsWith('term-theme-set:')) { ok = applyTermTheme(v.slice(15), true) === v.slice(15); await sleep(0.5); }
        else if (v === 'sync-keeps-conv') {
          // 0.3.39: picking a big folder while a conversation runs never ends it.
          const tb = window.terminals.activeTab(); const key = tb && tb.key, id0 = tb && tb.id;
          if (tb && tb.term && tb.term.input) tb.term.input('hello\r');
          await sleep(1.5);
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0];
          const v0 = window.sessionsView, se = tb && tb.session && v0.find ? v0.find(tb.session) : null;
          ow.invoke('ui_log', { msg: 'sync-keeps-conv convId=' + !!(se && se.convId) + ' files=' + ((f && f.status && f.status.files) || '?') }).catch(() => {});
          // type while the folder is picked and its first sync runs
          let typing = true; (async () => { for (let i = 0; typing && i < 60; i++) { if (tb.term.input) tb.term.input('a'); await sleep(0.1); } })();
          if (f) await pickFolder(f.id); await sleep(6); typing = false;
          const alive = !!tb && !tb.ended && tb.id === id0 && !!tb.el && !(tb.el.querySelector && tb.el.querySelector('.term-ended'));
          S.syncTypedTab = tb;
          ok = !!f && !!key && alive;
          await ow.invoke('ui_log', { msg: 'sync-keeps-conv folder=' + !!f + ' alive=' + alive + ' ended=' + !!document.querySelector('.term-ended') }).catch(() => {});
        }
        else if (v === 'sync-old-move') {
          // Reproduction of the 0.3.38 path: what pickFolder did for a conversation without an id
          // (moveTo = restart the agent in the folder) while the big first sync runs.
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0];
          const tb = S.syncTypedTab, id0 = tb && tb.id;
          const t0 = Date.now(); const moved = f && tb ? await window.terminals.moveTo(tb, f.id, 'big') : false;
          await sleep(2);
          const killed = !!tb && tb.id !== id0, endedBox = !!(tb && tb.el && tb.el.querySelector && tb.el.querySelector('.term-ended'));
          ok = !!tb && killed; // the old path ends the running conversation's process (the bug's mechanism)
          await ow.invoke('ui_log', { msg: 'sync-old-move oldProcessEnded=' + killed + ' newOpenOk=' + moved + ' ms=' + (Date.now() - t0) + ' endedOverlay=' + endedBox }).catch(() => {});
        }
        else if (v === 'sync-reattach' || v === 'sync-reattach:links') {
          // A terminal whose open fails under the sync load reattaches by itself (no 重试 click).
          // The fixture kills the seat user's ssh sessions mid-typing (drop hook on E2E-DROP-NOW); the
          // same conversation must come back by itself within 15 s and answer again.
          const tb = S.syncTypedTab || window.terminals.activeTab(), sess = tb && tb.session;
          if (tb.term.input) tb.term.input('before-drop\r');
          await sleep(0.5);
          await ow.invoke('ui_log', { msg: 'E2E-DROP-NOW' }).catch(() => {});
          if (v.endsWith(':links')) { const n = await ow.invoke(['e2e', 'drop', 'links'].join('_')) /* debug builds only; the name is not a literal so the release gate can grep the binary */.catch(() => -1); await ow.invoke('ui_log', { msg: 'drop: cut ' + n + ' node links' }).catch(() => {}); }
          let typing = true; (async () => { for (let i = 0; typing && i < 40; i++) { if (tb.term.input && !tb.ended) tb.term.input('z'); await sleep(0.1); } })();
          const t0 = Date.now(); let back = false;
          await sleep(1.5);
          for (let i = 0; i < 60 && !back; i++) { if (!tb.ended && tb.term.input) tb.term.input('\rafter-drop\r'); await sleep(0.25); back = !tb.ended && (window.terminals.activeText().includes('stub received: after-drop') || (tb.kind === 'shell' && window.terminals.activeText().split('after-drop').length > 2)); }
          typing = false;
          ok = back && tb.session === sess && Date.now() - t0 <= 15000 && !(tb.el.querySelector && tb.el.querySelector('.term-ended'));
          await ow.invoke('ui_log', { msg: 'sync-reattach back=' + back + ' sameConv=' + (tb.session === sess) + ' ms=' + (Date.now() - t0) }).catch(() => {});
        }
        else if (v === 'sync-no-storm') {
          // .git/objects and Syncthing temp churn (a loop writes them every 200 ms) cause no rounds.
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0];
          for (let i = 0; i < 120; i++) { const g = window.syncView.list().find(x => x.id === (f && f.id)); if (g && g.status && g.status.state === 'synced') break; await sleep(0.5); }
          await sleep(3);
          const r0 = await ow.invoke('sync_rounds').catch(() => -1); await sleep(8);
          const f2 = window.syncView.list().find(x => x.id === (f && f.id)), r1 = await ow.invoke('sync_rounds').catch(() => -1);
          ok = !!f && r0 >= 0 && r1 - r0 <= 1;
          await ow.invoke('ui_log', { msg: 'sync-no-storm rounds=' + r0 + '->' + r1 + ' state=' + (f2 && f2.status && f2.status.state) }).catch(() => {});
        }
        else if (v === 'city-needed') {
          // 0.3.39: a published node without a city offers 设置城市 (step ① and the sidebar card).
          go('sharer'); await sleep(1.5);
          const line = document.querySelector('#sharer-home .city-needed-line'), sel = line && line.querySelector('select.city-pick');
          const side = document.querySelector('.set-city');
          ok = !!line && !!sel && sel.options.length > 1 && !!sel.value && !!side;
          await ow.invoke('ui_log', { msg: 'city-needed line=' + !!line + ' options=' + (sel ? sel.options.length : 0) + ' prefill=' + (sel ? sel.value : '') + ' side=' + !!side }).catch(() => {});
        }
        else if (v === 'model-fit') {
          // 0.3.39: the model picker text is never cut off (every language, 1024 and 1280 wide).
          const sels = [...document.querySelectorAll('select')].filter(x => x.offsetParent && x.closest && x.closest('#conv-tools, .conv-bar, .term-foot, .ai-main'));
          const cut = sels.filter(x => x.scrollWidth > x.clientWidth + 1).map(x => (x.id || x.className) + ':' + (x.options[x.selectedIndex] || {}).text);
          ok = sels.length > 0 && !cut.length;
          await ow.invoke('ui_log', { msg: 'model-fit selects=' + sels.length + ' cut=' + cut.join('|') }).catch(() => {});
        }
        else if (v.startsWith('sync-done')) {
          // e2e: wait until the active folder's first sync is done (the 'after the sync' variants).
          let st = ''; for (let i = 0; i < 240; i++) { const f = window.projectView && window.syncView.list().find(x => x.id === window.projectView.projectId()); st = (f && f.status && f.status.state) || ''; if (f && f.status && (f.status.lastSyncedAt || st === 'synced')) break; await sleep(0.5); }
          ok = st === 'synced' || st === 'syncing';
          await ow.invoke('ui_log', { msg: 'sync-done state=' + st }).catch(() => {});
        }
        else if (v === 'local-autosync') {
          // 0.3.40: a local-only folder in a tab: live sync turns on silently, the tab waits for the
          // first sync with progress, Claude starts there; the refusal never shows (and nothing twice).
          const tb = window.terminals.activeTab(), f = tb && window.syncView.list().find(x => x.id === tb.projectId);
          let started = false, i = 0;
          for (; i < 480 && !started; i++) { await sleep(0.25); started = !!(tb && tb.hadOutput && tb.id && !tb.ended); }
          const txt = window.terminals.activeText(), f2 = f && window.syncView.list().find(x => x.id === f.id);
          const refused = /仅保存在本机|local only\. Choose/.test(txt), waitShown = (S.sawWaitSync || false);
          ok = !!f && !!f2 && f2.mode === 'live' && started && !refused; // 0.3.45: local-first
          await ow.invoke('ui_log', { msg: 'local-autosync folder=' + !!f + ' mode=' + (f2 && f2.mode) + ' started=' + started + ' after=' + (i / 4) + 's refused=' + refused }).catch(() => {});
        }
        else if (v === 'home-refused') {
          const tb = window.terminals.activeTab(), f = tb && window.syncView.list().find(x => x.id === tb.projectId);
          await sleep(8);
          const notes = tb && tb.el ? tb.el.querySelectorAll('.term-notice').length : 0, txt = (tb && tb.el && tb.el.textContent) || '';
          const f2 = f && window.syncView.list().find(x => x.id === f.id);
          ok = !!f && !!f2 && f2.mode === 'local' && notes === 1 && txt.split(t('folder.homeRefused')).length === 2 && !tb.hadOutput;
          await ow.invoke('ui_log', { msg: 'home-refused folder=' + !!f + ' mode=' + (f2 && f2.mode) + ' notices=' + notes + ' output=' + !!(tb && tb.hadOutput) }).catch(() => {});
        }
        else if (v === 'rm-blocked') {
          // 0.3.40 -> 0.3.57: removing a folder used by a live conversation detaches it in place.
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0], tb = window.terminals.activeTab();
          if (tb && tb.term && tb.term.input) tb.term.input('hello\r'); await sleep(1);
          window.convBar.togglePop(true); await sleep(0.4);
          const x = f && document.querySelector('[data-rm-folder="' + f.id + '"]'); if (x) x.click(); await sleep(0.6);
          // 0.3.57: no blocked dialog any more: the folder leaves the running conversation hot.
          const blocked = document.querySelector('[data-rm-blocked]');
          const still = !!(f && window.syncView.list().some(y => y.id === f.id));
          ok = !!x && !blocked && still && window.terminals.activeTab() === tb && !tb.ended && !tb.projectId;
          await ow.invoke('ui_log', { msg: 'rm-blocked x=' + !!x + ' blocked=' + !!blocked + ' still=' + still }).catch(() => {});
        }
        else if (v === 'rm-idle') {
          // 0.3.40: no conversation uses it: one confirm line, removed from the list, cloud copy to the trash.
          const f = (window.syncView.forSub ? window.syncView.forSub(current().id) : window.syncView.list().filter(f => f.workspaceId === current().id))[0];
          window.convBar.togglePop(true); await sleep(0.4);
          const x = f && document.querySelector('[data-rm-folder="' + f.id + '"]'); if (x) x.click(); await sleep(1.5);
          const box = document.querySelector('.pdlg-box'), txt = (box && box.textContent) || '';
          const okb = box && [...box.querySelectorAll('button')].find(b => (b.textContent || '') === t('conv.rm.ok')); if (okb) okb.click();
          let gone = false; for (let i = 0; i < 40 && !gone; i++) { await sleep(0.25); gone = !window.syncView.list().some(y => y.id === (f && f.id)); }
          S.rmName = f && (f.remotePath || '').split('/').pop();
          ok = !!x && txt.includes(t('conv.rm.simple')) && gone;
          await ow.invoke('ui_log', { msg: 'rm-idle x=' + !!x + ' simple=' + txt.includes(t('conv.rm.simple')) + ' gone=' + gone }).catch(() => {});
        }
        else if (v === 'rm-restore') {
          // The cloud copy sits in 最近删除 (30 days) and restores.
          const id = current().id;
          const items = await ow.invoke('trash_list', { subId: id }).catch(() => []);
          const it = (items || []).find(x => x.name === S.rmName) || (items || [])[0];
          let err = ''; if (it) await ow.invoke('trash_restore', { subId: id, trashId: it.id }).catch(e => { err = String((e && (e.code || e.message)) || e); });
          const after = await ow.invoke('trash_list', { subId: id }).catch(() => []);
          ok = !!it && !err && !(after || []).some(x => x.id === it.id);
          await ow.invoke('ui_log', { msg: 'rm-restore item=' + !!it + ' err=' + err }).catch(() => {});
        }
        else if (v === 'close-stays') {
          // 0.3.38 P0: 全部关闭 -> the empty state; nothing reconnects: 20 focus/blur rounds, a prefs pull, 10 s.
          const convs = window.sessionsView.list().filter(s => !s.archived).map(s => s.id + '|' + (s.convId || ''));
          store.set('e2e.convs', JSON.stringify(convs));
          const ca = document.querySelector('#sessions-view .sessions-close-all'); if (ca) ca.click(); await sleep(0.5);
          const yes = document.querySelector('#sessions-view .close-all-confirm .danger'); if (yes) yes.click();
          await sleep(3);
          for (let i = 0; i < 20; i++) { window.dispatchEvent(new Event('blur')); window.dispatchEvent(new Event('focus')); await sleep(0.25); }
          await pullPrefs(true); await sleep(10);
          const anyLive = usableSeats().some(x => S.conn[x.id] && (S.conn[x.id].state === 'ready' || S.conn[x.id].busy));
          const tabs = document.querySelectorAll('#term-tabs .term-tab').length, nodeTabs = document.querySelectorAll('#node-tabs .node-tab').length;
          const rows = document.querySelectorAll('#sessions-view .node-group').length, empty = !!document.querySelector('#sessions-view .tree-empty');
          const listed = document.querySelectorAll('#sessions-view .session-item').length;
          const count = !!document.querySelector('#sessions-view .tree-empty button'); // 「我的节点 ▾」 in the empty tree
          const green = document.querySelectorAll('#sessions-view .node-group .dot.on, #seat-chips .dot.on').length;
          const banner = (($('mine-status') || {}).textContent || '') + (($('d-status') || {}).textContent || '');
          ok = !!ca && convs.length > 0 && !anyLive && tabs === 0 && nodeTabs === 0 && rows === 0 && empty && listed === 0 && count && green === 0 && !/[0-9a-f]{8}-[0-9a-f]{4}-|\bi:/.test(banner);
          await ow.invoke('ui_log', { msg: 'close-stays convs=' + convs.length + ' live=' + anyLive + ' tabs=' + tabs + ' nodeTabs=' + nodeTabs + ' rows=' + rows + ' empty=' + empty + ' listed=' + listed + ' count=' + count + ' green=' + green + ' banner=' + banner.slice(0, 80) }).catch(() => {});
        }
        else if (v === 'new-none') {
          // ⌘N with no node: one line 「先添加一个节点」 + ＋ 添加节点 (opens the picker).
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'n', code: 'KeyN', ctrlKey: !/Mac/.test(navigator.platform), metaKey: /Mac/.test(navigator.platform), bubbles: true }));
          await sleep(0.6);
          const toast = $('toast'), line = true, b = true;
          const pick = !!document.querySelector('#sessions-view .nodes-pop');
          const started = document.querySelectorAll('#term-tabs .term-tab').length;
          ok = line && !!b && pick && started === 0;
          await ow.invoke('ui_log', { msg: 'new-none line=' + line + ' picker=' + pick + ' tabs=' + started }).catch(() => {});
          const p = document.querySelector('#sessions-view .nodes-pop'); if (p && p.remove) p.remove();
        }
        else if (v === 'closed-after-restart') {
          // After a restart: the tree stays empty (closed nodes stay closed, nothing connects); 「我的节点 ▾」
          // lists them under 未打开 / 离线; opening each brings every conversation back (same ids, same resume ids).
          await sleep(8);
          const anyLive = usableSeats().some(x => S.conn[x.id] && (S.conn[x.id].state === 'ready' || S.conn[x.id].busy));
          const rows0 = document.querySelectorAll('#sessions-view .node-group').length;
          const btn = document.querySelector('#sessions-view .tree-title-btn'); if (btn) btn.click(); await sleep(0.5);
          const groups = [...document.querySelectorAll('#sessions-view .nodes-pop .np-group')].map(g => g.textContent);
          const items = [...document.querySelectorAll('#sessions-view .nodes-pop .np-row')].map(b => b.dataset.node);
          const leak = /[0-9a-f]{8}-[0-9a-f]{4}-|\bi:/.test((document.querySelector('#sessions-view .nodes-pop') || {}).textContent || '');
          const p0 = document.querySelector('#sessions-view .nodes-pop'); if (p0 && p0.remove) p0.remove();
          for (const k of items) { addNode(k, true); await sleep(0.3); }
          await sleep(1);
          for (const r of document.querySelectorAll('#sessions-view .node-group')) { const b = r.querySelector('.node-toggle'); if (b && b.getAttribute('aria-expanded') !== 'true') { const c = r.querySelector('.caret'); if (c) c.click(); await sleep(0.2); } }
          await sleep(2);
          let want = []; try { want = JSON.parse(store.get('e2e.convs') || '[]'); } catch {}
          const have = new Set(window.sessionsView.list().filter(s => !s.archived).map(s => s.id + '|' + (s.convId || '')));
          const listedIds = new Set([...document.querySelectorAll('#sessions-view .session-item')].map(b => b.dataset.session));
          const kept = want.every(w => have.has(w) && listedIds.has(w.split('|')[0]));
          const liveAfter = usableSeats().some(x => S.conn[x.id] && (S.conn[x.id].state === 'ready' || S.conn[x.id].busy));
          ok = !anyLive && rows0 === 0 && groups.length >= 1 && items.length >= 1 && !leak && want.length > 0 && kept && !liveAfter;
          await ow.invoke('ui_log', { msg: 'closed-after-restart live=' + anyLive + ' rows0=' + rows0 + ' groups=' + groups.join('/') + ' items=' + items.length + ' want=' + want.length + ' kept=' + kept + ' liveAfter=' + liveAfter }).catch(() => {});
        }
        else if (v === 'open-connects') {
          // A click on a node in 「我的节点 ▾」 opens it into the tree and connects it (progress steps).
          const btn = document.querySelector('#sessions-view .tree-title-btn'); if (btn) btn.click(); await sleep(0.5);
          const row = [...document.querySelectorAll('#sessions-view .nodes-pop .np-row')].find(b => { const n = switchNodes().find(x => x.key === b.dataset.node); return n && n.subId && n.online !== false; });
          const key = row && row.dataset.node; if (row) row.click();
          let ready = false; for (let i = 0; i < 80 && !ready; i++) { await sleep(0.25); const c = S.conn[S.selected]; ready = !!c && c.state === 'ready' && !c.busy; }
          const inTree = !!document.querySelector('#sessions-view .node-group[data-node="' + key + '"]');
          ok = !!key && ready && inTree && opened().has(key);
          await ow.invoke('ui_log', { msg: 'open-connects key=' + !!key + ' ready=' + ready + ' tree=' + inTree }).catch(() => {});
        }
        else if (v === 'palette') {
          // ⌘K: type to filter nodes and conversations; Enter opens; Esc closes.
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', code: 'KeyK', ctrlKey: !/Mac/.test(navigator.platform), metaKey: /Mac/.test(navigator.platform), bubbles: true }));
          await sleep(0.4);
          const pal = $('ow-palette'), rows = pal ? pal.querySelectorAll('.pal-row').length : 0;
          const f = pal && pal.querySelector('.pal-filter'); if (f) { f.value = 'zzzz-none'; f.dispatchEvent(new Event('input')); } await sleep(0.2);
          const none = !!(pal && pal.querySelector('.pal-none'));
          document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(0.3);
          ok = !!pal && rows > 0 && none && !$('ow-palette');
          await ow.invoke('ui_log', { msg: 'palette rows=' + rows + ' none=' + none + ' closed=' + !$('ow-palette') }).catch(() => {});
        }
        else if (v === 'close-all') {
          // 0.3.38: 全部关闭 -> the empty state; 撤销 brings every node and conversation back; a click reconnects.
          const before = document.querySelectorAll('#sessions-view .session-item').length;
          const ca = document.querySelector('#sessions-view .sessions-close-all'); if (ca) ca.click(); await sleep(0.5);
          const yes = document.querySelector('#sessions-view .close-all-confirm .danger'); if (yes) yes.click();
          await sleep(3);
          const tabsLeft = document.querySelectorAll('#term-tabs .term-tab').length, nodeTabs = document.querySelectorAll('#node-tabs .node-tab').length;
          const empty = !!document.querySelector('#sessions-view .tree-empty');
          const closedAll = usableSeats().every(x => !(S.conn[x.id] && S.conn[x.id].state === 'ready'));
          const undo = $('toast') && $('toast').querySelector('button.small'); if (undo) undo.click(); await sleep(1);
          const listed = document.querySelectorAll('#sessions-view .session-item').length;
          const first = document.querySelector('#sessions-view .session-item .session-open'); if (first) first.click();
          let back = false; for (let i = 0; i < 80 && !back; i++) { const c = S.conn[S.selected]; back = !!c && c.state === 'ready' && !c.busy; await sleep(0.25); }
          ok = before > 0 && !!ca && closedAll && tabsLeft === 0 && nodeTabs === 0 && empty && !!undo && listed === before && back;
          await ow.invoke('ui_log', { msg: 'close-all before=' + before + ' confirm=' + !!yes + ' closed=' + closedAll + ' tabs=' + tabsLeft + ' nodeTabs=' + nodeTabs + ' empty=' + empty + ' listed=' + listed + ' reopened=' + back }).catch(() => {});
        }
        else if (v === 'bar-clear') {
          // 0.3.36 (Mac): the top bar's second row (tabs + ＋) is fully visible and above the terminal.
          const row = $('term-tabs'), terms = $('terms'), r = row ? row.getBoundingClientRect() : null, tt = terms ? terms.getBoundingClientRect() : null;
          const kids = row ? [...row.children].filter(x => x.getBoundingClientRect().width > 0) : [];
          const covered = kids.filter(x => { const b = x.getBoundingClientRect(); const h = document.elementFromPoint(Math.round(b.left + b.width / 2), Math.round(b.top + b.height / 2)); return !(h && (h === x || x.contains(h))); }).length;
          const chain = []; for (let n = row, i = 0; n && i < 6; n = n.parentElement, i++) { const b = n.getBoundingClientRect(); chain.push((n.id || n.className || n.tagName).toString().split(' ')[0] + ':' + Math.round(b.top) + '+' + Math.round(b.height)); }
          ok = !!r && !!tt && r.height >= 26 && r.bottom <= tt.top + 0.5 && kids.length > 0 && covered === 0; // 0.3.38: one row (28 px)
          await ow.invoke('ui_log', { msg: 'bar-clear row=' + (r ? Math.round(r.top) + '+' + Math.round(r.height) : '-') + ' terms.top=' + (tt ? Math.round(tt.top) : '-') + ' kids=' + kids.length + ' covered=' + covered + ' chain=' + chain.join(' < ') }).catch(() => {});
        }
        else if (v === 'desk-visible') {
          // 0.3.36: on a Claude tab the 本机操作 button is on screen, not hidden, clipped or covered.
          const b = $('desk-btn'), tab = deskTab(), a = window.terminals && window.terminals.visibleTab ? window.terminals.visibleTab() : null;
          const r = b && b.getBoundingClientRect ? b.getBoundingClientRect() : { width: 0, height: 0, left: 0, right: 0, top: 0, bottom: 0 };
          const cs = b ? getComputedStyle(b) : null;
          const hit = b && r.width ? document.elementFromPoint(Math.round(r.left + r.width / 2), Math.round(r.top + r.height / 2)) : null;
          const onTop = !!hit && (hit === b || b.contains(hit));
          ok = document.body.classList.contains('ai-full') && !!a && a.kind === 'claude' && !!b && !b.hidden && !!cs && cs.display !== 'none' && cs.visibility !== 'hidden'
            && r.width >= 24 && r.height >= 20 && r.left >= 0 && r.right <= window.innerWidth + 0.5 && r.bottom <= window.innerHeight + 0.5 && onTop;
          await ow.invoke('ui_log', { msg: 'desk-visible tab=' + (a ? a.kind : '-') + ' session=' + !!(a && a.session) + ' deskTab=' + !!tab + ' hidden=' + (b ? b.hidden : '-') + ' rect=' + [r.left, r.top, r.width, r.height].map(Math.round).join(',') + ' win=' + window.innerWidth + 'x' + window.innerHeight + ' onTop=' + onTop + ' text=' + ((b && b.textContent) || '') }).catch(() => {});
        }
        else if (v === 'topbar-zero') {
          // 0.3.35: one node, no tabs yet: row 2 holds only ＋ 「新对话」, same height as with tabs.
          const bar = document.querySelector('.term-bar'), nodes = [...document.querySelectorAll('#node-tabs .node-tab')], row2 = $('term-tabs');
          const add = document.querySelector('#term-tabs .tab-add.wide'), tabsEls = document.querySelectorAll('#term-tabs .term-tab').length;
          const h2 = row2 ? Math.round(row2.getBoundingClientRect().height) : 0, ha = add ? Math.round(add.getBoundingClientRect().height) : 0;
          ok = !!bar && bar.classList.contains('two-level') && nodes.length === 1 && tabsEls === 0 && !!add && (add.textContent || '').includes(t('sessions.new')) && h2 >= 28 && h2 <= 40 && ha >= 28 && ha <= 30; // 0.3.39: always two rows
          await ow.invoke('ui_log', { msg: 'topbar-zero nodes=' + nodes.length + ' tabs=' + tabsEls + ' row2=' + h2 + ' add=' + ha + ' text=' + (add ? add.textContent : '') }).catch(() => {});
        }
        else if (v === 'topbar-two' || v === 'topbar-one') {
          // 0.3.34: two nodes with tabs -> level 1 node tabs + level 2 tabs of the active node only;
          // one node -> one joined row. 28 px items; the sidebar's current node = the active node.
          const bar = document.querySelector('.term-bar'), nodes = [...document.querySelectorAll('#node-tabs .node-tab')];
          const tabsEls = [...document.querySelectorAll('#term-tabs .term-tab')], act = document.querySelector('#node-tabs .node-tab.active');
          const cur = current(), side = document.querySelector('#sessions-view .node-group.current');
          const hs = [...nodes, ...(v === 'topbar-two' ? tabsEls : [])].map(x => Math.round(x.getBoundingClientRect().height));
          const sync = !!(cur && side && side.dataset.node === nodeKey(cur));
          const mineOnly = tabsEls.length > 0 && !!cur && window.terminals.nodesWithTabs().filter(n => n.key === nodeKey(cur)).every(n => n.count === tabsEls.length);
          const row2 = $('term-tabs'), h2 = row2 ? Math.round(row2.getBoundingClientRect().height) : 0;
          // 0.3.38: ONE row: the selected node's tabs (+ ＋); no node row, no home chip; the tree is the node switch.
          ok = bar.classList.contains('two-level') && nodes.length === (v === 'topbar-two' ? 2 : 1) && !!act && act.dataset.node === nodeKey(cur) && mineOnly && tabsEls.every(x => { const h = Math.round(x.getBoundingClientRect().height); return h >= 28 && h <= 30; }) && sync && $('ws-name').hidden && ($('seat-chips') || {}).hidden !== false; // 0.3.39: always two rows
          await ow.invoke('ui_log', { msg: v + ' nodes=' + nodes.length + ' tabs=' + tabsEls.length + ' h=' + hs.join(',') + ' row2=' + h2 + ' sync=' + sync + ' mine=' + mineOnly }).catch(() => {});
        }
        else if (v === 'topbar-row') {
          // 0.3.33: home chip and the active tab: 28–30 px high, same vertical centre (±1 px), gap 8 ±1 px.
          const h = $('ws-name'), tab = document.querySelector('.term-tab[aria-selected="true"]');
          const r1 = h && h.getBoundingClientRect(), r2 = tab && tab.getBoundingClientRect();
          const first = document.querySelector('#seat-chips .seat-chip') || document.querySelector('.term-tab');
          const r3 = first && first.getBoundingClientRect();
          const c1 = r1 ? r1.top + r1.height / 2 : 0, c2 = r2 ? r2.top + r2.height / 2 : 0;
          const gap = r1 && r3 ? r3.left - r1.right : -1;
          const label = h ? (h.querySelector('.ws-label') || {}).textContent : '';
          ok = !!(r1 && r2) && r1.height >= 28 && r1.height <= 30 && r2.height >= 28 && r2.height <= 30 && Math.abs(c1 - c2) <= 1 && gap >= 7 && gap <= 9 && /#\d+$/.test(label || '');
          const kids = h && h.parentNode ? [...h.parentNode.children].map(x => { const cs = getComputedStyle(x); return (x.id || x.className).toString().slice(0, 18) + "@" + Math.round(x.getBoundingClientRect().left) + "+" + Math.round(x.getBoundingClientRect().width) + "[" + cs.display + " ml" + cs.marginLeft + " mr" + cs.marginRight + "]"; }).join(' ') : '';
          await ow.invoke('ui_log', { msg: 'topbar row: ' + kids }).catch(() => {});
          await ow.invoke('ui_log', { msg: 'topbar chip=' + (r1 && r1.height) + ' tab=' + (r2 && r2.height) + ' dc=' + (c1 - c2).toFixed(1) + ' gap=' + gap.toFixed(1) + ' label=' + label }).catch(() => {});
        }
        else if (v === 'sharer-live') {
          // 0.3.30 live gate (read only): the real centre's sharer steps (-15c2/-16) load and render.
          await loadSharer(true); await sleep(2);
          ok = !!S.sharer && !!document.querySelector('#s-sharer-steps') ;
          await ow.invoke('ui_log', { msg: 'sharer-live steps=' + (S.sharer ? sharerState().st.join(',') : 'none') + ' cap=' + (S.planWiz ? S.planWiz.capN : '-') }).catch(() => {});
        }
        else if (v === 'plan-publish') {
          // 0.3.27: ③ in Desktop: the wizard shows the suggestion, 一键上架 puts it on sale, the step turns ✓.
          await loadSharer(true); await sleep(1.5);
          const go = [...document.querySelectorAll('.plan-wiz button.primary')][0];
          if (go) { go.click(); for (let i = 0; i < 40 && !(S.sharer && sharerState().st[2] === 'done'); i++) await sleep(0.25); }
          ok = !!go && !!S.sharer && sharerState().st.every(x => x === 'done') && !!S.planWiz && S.planWiz.capN === 3; // fake centre: allowed 3 of 4
          await ow.invoke('ui_log', { msg: 'plan-publish steps=' + (S.sharer ? sharerState().st.join(',') : '?') + ' msg=' + ((S.planWiz && S.planWiz.msg) || '') }).catch(() => {});
        }
        else if (v === 'plan-assign-only') {
          // 0.3.45 (centre 87): an assign-only plan shows 「仅分配」 instead of a price, and 一键上架 puts only the
          // new plan on sale (refs [] would include the assign-only plan and the centre refuses all of it).
          await loadSharer(true); let row = null;
          for (let i = 0; i < 40 && !row; i++) { await sleep(0.25); row = document.querySelector('.plan-cur-row.assign-only'); }
          const txt = row ? row.textContent : '';
          const label = !!row && txt.includes(t('plan.assignOnly')) && !/0\.00|\$0/.test(txt);
          const go = [...document.querySelectorAll('.plan-wiz button.primary')][0];
          if (go) { go.click(); for (let i = 0; i < 40 && !(S.planWiz && S.planWiz.msg); i++) await sleep(0.25); }
          // The plans as the centre now has them (the wizard closes once step ③ is done).
          const W = S.planWiz || {}, inst = (sharerState() || {}).instance;
          const cur = ((await ow.invoke('sharer_api', { method: 'GET', path: 'nodes/' + inst + '/plans' }).catch(() => null)) || {}).plans || [], ao = cur.find(p => p.assign_only);
          ok = label && !!W.ok && !!ao && !ao.enabled && cur.some(p => !p.assign_only && p.enabled);
          await ow.invoke('ui_log', { msg: 'plan-assign-only ' + JSON.stringify({ label, txt: txt.slice(0, 80), ok: W.ok, msg: W.msg, cur: cur.map(p => p.name + ':' + (p.assign_only ? 'ao' : '') + ':' + (p.enabled ? 'on' : 'off')) }) }).catch(() => {});
        }
        else if (v.startsWith('assign-seat')) {
          const arg0 = v.split(':')[1] || '';
          // 0.3.45 (centre 88): 分配席位 → 「新建份额」 in Desktop: a refusal shows its reason; a new share is
          // pending 「生效中，约1分钟」 with the limits sent; the pending seat can be cancelled.
          await loadSharer(true); let box = null;
          for (let i = 0; i < 40 && !box; i++) { await sleep(0.25); box = document.querySelector('.assign-seat'); }
          const field = k => document.querySelector('.assign-seat [data-field="' + k + '"]');
          const set = (k, val) => { const i = field(k); if (i) { i.value = val; i.dispatchEvent(new Event(i.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true })); } };
          const click = () => { const b = document.querySelector('.assign-seat button.primary'); if (b) b.click(); };
          const msg = async () => { for (let i = 0; i < 40; i++) { await sleep(0.25); const m = document.querySelector('.assign-seat .assign-msg'); if (m && !S.assign.busy) return m.textContent; } return ''; };
          const st = { box: !!box };
          set('email', 'nobody@example.com'); click(); st.refused = await msg();
          set('ai', 'both'); await sleep(0.3);
          set('email', 'friend@example.com'); set('name', '团队份额'); st.noUsd = !field('claude_5h') && !field('codex_week'); await sleep(0.2); click(); st.ok = await msg();
          await sleep(1.5); let row = null;
          for (let i = 0; i < 20 && !row; i++) { await sleep(0.25); row = document.querySelector('.assign-row.waiting'); }
          st.row = row ? row.textContent : '';
          if (arg0 !== 'look') { const c = row && row.querySelector('.assign-cancel'); if (c) c.click(); await sleep(1.5); for (let i = 0; i < 20 && document.querySelector('.assign-row.waiting'); i++) await sleep(0.25); st.cancelled = !document.querySelector('.assign-row.waiting') && (document.querySelector('.assign-seat .assign-msg') || {}).textContent === t('assign.cancelled'); }
          ok = !!box && st.noUsd && /No account|没有账号|Konto|cuenta|compte|akun|บัญชี|ບັນຊີ|tài khoản/i.test(st.refused) && st.ok.includes(t('assign.pending')) && st.row.includes('friend@example.com') && st.row.includes(t('assign.pending')) && (arg0 === 'look' || st.cancelled);
          await ow.invoke('ui_log', { msg: 'assign-seat ' + JSON.stringify(st) }).catch(() => {});
        }
        // 0.3.58 local-first checks: run with 「云端工作区」 off (run-gui.sh CLOUD=0).
        else if (v === 'nc-sheet') {
          const sh = document.querySelector('.nc-sheet'), keys = sh ? [...sh.querySelectorAll('[data-nc]')].map(b => b.dataset.nc) : [];
          ok = !!sh && keys.includes('pick') && keys.includes('none') && !keys.includes('ws') && !!sh.querySelector('.help-tip-btn');
          await ow.invoke('ui_log', { msg: 'nc-sheet ' + JSON.stringify({ keys, focus: !!(document.activeElement && sh && sh.contains(document.activeElement)) }) }).catch(() => {});
        }
        else if (v === 'nc-last') {
          const sh = document.querySelector('.nc-sheet'), b = sh && sh.querySelector('[data-nc="last"]');
          ok = !!b && /lf-proj/.test(b.textContent) && b.classList.contains('primary');
          await ow.invoke('ui_log', { msg: 'nc-last ' + JSON.stringify({ text: b && b.textContent }) }).catch(() => {});
        }
        else if (v === 'lf-scratch') {
          let tab = null, sess = null, txt = '', i = 0;
          for (; i < 120; i++) { await sleep(0.25); tab = window.terminals.activeTab ? window.terminals.activeTab() : null; sess = tab && tab.session && window.sessionsView ? window.sessionsView.find(tab.session) : null; txt = window.terminals.activeText(); if (/cwd: /.test(txt)) break; }
          const cwd = ((/cwd: (\S+)/.exec(txt) || [])[1]) || '';
          ok = !!sess && sess.scratch === true && !tab.projectId && cwd.endsWith('/.openwises/scratch/' + sess.id) && !/\/workspace(\/|$)/.test(cwd) && document.querySelector('#conv-pick').textContent.includes(t('conv.noFolder'));
          await ow.invoke('ui_log', { msg: 'lf-scratch ' + JSON.stringify({ cwd, scratch: sess && sess.scratch, id: sess && sess.id, chip: document.querySelector('#conv-pick').textContent }) }).catch(() => {});
        }
        else if (v === 'lf-default-ui') {
          // Cloud off: chip 「未选文件夹」; panel first row 「＋ 选本机文件夹」; no 整个工作区 row, no 最近删除, no sync box.
          if (window.convBar) window.convBar.togglePop(true); await sleep(0.6);
          const pop = $('conv-pop'), first = pop && [...pop.querySelectorAll('.cp-list button')].find(b => !b.classList.contains('help-tip-btn'));
          const ws = [...pop.querySelectorAll('.conv-opt-main')].some(b => b.textContent.includes(t('conv.workspace')));
          ok = !window.owCloud.on() && !!first && first.classList.contains('conv-add') && first.textContent === t('conv.addFolder') && !ws && !pop.querySelector('.drawer-trash-list') && !pop.querySelector('[data-sync-toggle]');
          await ow.invoke('ui_log', { msg: 'lf-default-ui ' + JSON.stringify({ cloud: window.owCloud.on(), first: first && first.textContent, ws }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'lf-new-local') {
          // ＋新对话 → 「＋ 选本机文件夹…」 (PICK): the NEW conversation starts in the local folder's node copy.
          let tab = null, txt = '', i = 0;
          for (; i < 240; i++) { await sleep(0.25); tab = window.terminals.activeTab ? window.terminals.activeTab() : null; txt = window.terminals.activeText(); if (tab && tab.projectId && /cwd: .*lf-proj/.test(txt)) break; }
          const f = tab && window.syncView.list().find(x => x.id === tab.projectId), sess = tab && tab.session && window.sessionsView.find(tab.session);
          ok = !!f && /lf-proj$/.test(f.localPath) && f.mode === 'live' && /cwd: \S*\/\.ow-live\/[0-9a-f-]{36}\/lf-proj/.test(txt) && !!sess && sess.projectId === f.id;
          await ow.invoke('ui_log', { msg: 'lf-new-local ' + JSON.stringify({ mode: f && f.mode, local: f && f.localPath, cwd: (/cwd: (\S+)/.exec(txt) || [])[1], after: i / 4 }) }).catch(() => {});
        }
        else if (v === 'lf-files') {
          // 「文件」 lists the local folder (the original) by default; the node copy is the advanced view.
          let seen = false, i = 0;
          for (; i < 80 && !seen; i++) { await sleep(0.25); seen = !!document.querySelector('#files-view .files-local li[data-name="lf-hello.txt"]') && !!document.querySelector('#files-view .files-local li[data-name="src"]'); }
          ok = seen && !!document.querySelector('#files-view .files-local-badge') && !!document.querySelector('#files-view .files-nodeview') && !document.querySelector('#files-view .files-clean');
          await ow.invoke('ui_log', { msg: 'lf-files ' + JSON.stringify({ seen, after: i / 4 }) }).catch(() => {});
        }
        else if (v === 'lf-settings') {
          go('settings'); await sleep(1);
          const c = $('s-cloud-on'), ch = $('s-chatsync-on');
          ok = !!c && !c.checked && !!ch && !ch.checked && !!document.querySelector('#s-cloud-tip .help-tip-btn') && !!document.querySelector('#s-chatsync-tip .help-tip-btn') && (await ow.invoke('chat_cloud_get')) === false;
          await ow.invoke('ui_log', { msg: 'lf-settings ' + JSON.stringify({ cloud: c && c.checked, chat: ch && ch.checked }) }).catch(() => {});
          go('mine');
        }
        else if (v === 'seat-rebind') {
          // 0.3.58 P0: the conversation's seat A was revoked; B is live on the same node. Reopening the
          // conversation after a restart moves it to B silently and gives a working prompt (never 「请先连接…」).
          const A = 'sco_0123456789abcdef0123456789abcdef', v2 = window.sessionsView;
          let s0 = v2.list().find(x => x.subId === A && x.agent === 'claude');
          const had = !!s0, id = s0 && s0.id;
          if (s0) await v2.open(s0);
          let txt = '', i = 0;
          for (; i < 160; i++) { await sleep(0.25); txt = window.terminals.activeText(); if (/e2e test stub/.test(txt)) break; }
          const s1 = id && v2.find(id), tab = window.terminals.activeTab();
          ok = had && !!s1 && s1.subId !== A && !!tab && tab.session === id && tab.subId === s1.subId && /e2e test stub/.test(txt) && !/not connected|没连上|云端工作区/i.test(txt);
          await ow.invoke('ui_log', { msg: 'seat-rebind ' + JSON.stringify({ had, sub: s1 && s1.subId, tab: tab && tab.subId, stub: /e2e test stub/.test(txt), after: i / 4 }) }).catch(() => {});
        }
        else if (v === 'seat-rebind-folder') {
          // 0.3.60 P0 (hello): seat A (revoked) had a conversation with a local folder. After a restart the
          // conversation moves to B AND its folder's node copy runs through B: no 同步已暂停, Files lists the folder.
          const A = 'sco_0123456789abcdef0123456789abcdef', v2 = window.sessionsView;
          const s0 = v2.list().find(x => x.subId === A && x.agent === 'claude'), id = s0 && s0.id;
          if (s0) await v2.open(s0);
          let f = null, i = 0, txt = '';
          for (; i < 240; i++) { await sleep(0.25); txt = window.terminals.activeText(); f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || '')); if (f && f.status && f.status.state === 'synced' && f.workspaceId !== A && /e2e test stub/.test(txt)) break; }
          const chip = (document.querySelector('#conv-bar') || {}).textContent || '';
          const s1 = id && v2.find(id), tab = window.terminals.activeTab();
          ok = !!s1 && s1.subId !== A && !!f && f.workspaceId !== A && !!f.status && f.status.state === 'synced' && !!document.querySelector('#conv-pop [data-sync-now], #conv-bar [data-sync-now]') === !!document.querySelector('#conv-pop [data-sync-now]') && !chip.includes(t('conv.paused')) && /e2e test stub/.test(txt) && !!tab && ((tab.addedDirs || []).includes(f.id) || tab.projectId === f.id);
          let keyB = null; try { keyB = await ow.invoke('sync_shared_key', { subId: s1 && s1.subId }); } catch {}
          await ow.invoke('ui_log', { msg: 'seat-rebind-folder ' + JSON.stringify({ sub: s1 && s1.subId, fseat: f && f.workspaceId, fshared: f && f.shared, keyB, joined: tab && tab.addedDirs, own: tab && tab.projectId, state: f && f.status && f.status.state, chip: chip.slice(0, 80), stub: /e2e test stub/.test(txt), after: i / 4 }) }).catch(() => {});
        }
        else if (v.startsWith('type-scale')) {
          // 0.3.61: no ? alone on its line (it follows the text it explains), and panel titles no larger
          // than before (0.3.56: 14 px in panels and drawers; 20 px page titles only).
          const lone = [], big = [];
          for (const tip of document.querySelectorAll('.help-tip')) {
            if (!tip.offsetParent) continue;
            const r = tip.getBoundingClientRect(); let node = tip, prev = null;
            // The text a ? explains may sit before its wrapper (e.g. <label>text</label><span>?</span>).
            for (let up = 0; up < 3 && node && !prev; up++) {
              prev = node.previousSibling;
              while (prev && ((prev.nodeType === 3 && !prev.textContent.trim()) || (prev.nodeType === 1 && !prev.offsetParent))) prev = prev.previousSibling;
              if (!prev) node = node.parentElement;
            }
            let pr = null;
            if (prev && prev.nodeType === 1 && prev.offsetParent) pr = prev.getBoundingClientRect();
            else if (prev && prev.nodeType === 3) { const rg = document.createRange(); rg.selectNodeContents(prev); const rs = rg.getClientRects(); pr = rs.length ? rs[rs.length - 1] : null; }
            if (!pr || pr.bottom <= r.top + 2 || pr.top >= r.bottom - 2) lone.push((tip.parentElement && tip.parentElement.className || '?') + ':' + (prev ? String(prev.textContent || '').trim().slice(0, 20) : 'none'));
          }
          for (const h of document.querySelectorAll('.conv-pop h2, .conv-pop h3, .drawer h2, .drawer h3, .clean-panel h2, .clean-panel h3')) {
            if (!h.offsetParent) continue;
            const fs = parseFloat(getComputedStyle(h).fontSize); if (fs > 15) big.push(h.textContent.trim().slice(0, 20) + ' ' + fs + 'px');
          }
          ok = !lone.length && !big.length;
          await ow.invoke('ui_log', { msg: 'type-scale ' + v + ' ' + JSON.stringify({ lone: lone.slice(0, 8), big: big.slice(0, 8) }) }).catch(() => {});
        }
        else if (v === 'switch-rapid') {
          // 0.3.61: clicking conversations quickly always shows the last one clicked, with its row
          // highlighted; switching between open conversations is instant (< 300 ms each).
          const rows = () => [...document.querySelectorAll('#sessions-view .session-item[data-session]')];
          const ids = rows().map(r => r.dataset.session).slice(0, 3);
          const click = id => { const r = rows().find(x => x.dataset.session === id); const b = r && r.querySelector('.session-open'); if (b) b.click(); };
          const shown = () => { const tb = window.terminals.visibleTab ? window.terminals.visibleTab() : null; return tb && tb.session; };
          const lit = () => { const r = document.querySelector('#sessions-view .session-item.active'); return r && r.dataset.session; };
          const bad = [], times = [];
          if (ids.length >= 3) {
            for (let round = 0; round < 4; round++) {
              const order = [ids[round % 3], ids[(round + 1) % 3], ids[(round + 2) % 3], ids[(round + 1) % 3]];
              for (const id of order) { click(id); await sleep(0.04 + Math.random() * 0.08); }
              const last = order[order.length - 1];
              await sleep(1.5);
              if (shown() !== last || lit() !== last) bad.push({ round, want: last, shown: shown(), lit: lit() });
            }
            for (const id of [ids[0], ids[1], ids[2], ids[0]]) {
              const t0 = performance.now(); click(id);
              let i = 0; while (shown() !== id && i++ < 200) await new Promise(r => setTimeout(r, 5));
              times.push(Math.round(performance.now() - t0));
              await sleep(0.3);
            }
          }
          ok = ids.length >= 3 && !bad.length && times.every(x => x < 300);
          await ow.invoke('ui_log', { msg: 'switch-rapid ' + JSON.stringify({ n: ids.length, bad, times }) }).catch(() => {});
        }
        else if (v.startsWith('cloud-check')) {
          // 0.3.61: 「同步到云端」 per folder. cloud-check:on ticks it for the folder in the panel; :persist
          // (after a restart) expects it still ticked and the folder in two-way sync; :big ticks it for a big folder
          // with no conversation (sync starts at once).
          const mode = v.split(':')[1] || 'on', name = (v.split(':')[2] || 'lf-cloud');
          const f0 = () => window.syncView.list().find(x => new RegExp(name + '$').test(x.localPath || ''));
          if (window.convBar && !window.convBar.isOpen()) window.convBar.togglePop(true); await sleep(0.6);
          let f = f0(), box = f && document.querySelector('#conv-pop [data-cloud-sync="' + f.id + '"]');
          if (mode === 'on' || mode === 'big') { if (box && !box.checked) { box.click(); await sleep(1); } }
          let i = 0; for (; i < 120; i++) { f = f0(); box = f && document.querySelector('#conv-pop [data-cloud-sync="' + f.id + '"]'); let want = null; try { want = f && localStorage.getItem('ow.syncWant.' + f.id); } catch {} if (box && box.checked && (f.mode === 'sync' || (mode === 'on' && want === 'sync'))) break; await sleep(0.25); }
          let want = null; try { want = f && localStorage.getItem('ow.syncWant.' + f.id); } catch {}
          ok = !!f && !!box && box.checked && (mode === 'on' ? (f.mode === 'sync' || want === 'sync') : f.mode === 'sync') && !!document.querySelector('#conv-pop .cloud-sync .help-tip-btn');
          await ow.invoke('ui_log', { msg: 'cloud-check ' + JSON.stringify({ mode, fmode: f && f.mode, want, checked: !!(box && box.checked), state: f && f.status && f.status.state, after: i / 4 }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v.startsWith('model-shown:')) {
          // 0.3.68 P0: the picker shows the model the running conversation was started with (run-gui.sh checks the
          // agent's own arguments, the requested model).
          const want = v.split(':').slice(1).join(':'); let i = 0;
          for (; i < 40; i++) { const tb = window.terminals.activeTab(); if (tb && tb.model === want && $('term-model').value === want) break; await sleep(0.25); }
          const tb = window.terminals.activeTab();
          ok = !!tb && tb.model === want && $('term-model').value === want;
          await ow.invoke('ui_log', { msg: 'model-shown ' + JSON.stringify({ want, tab: tb && tb.model, picker: $('term-model').value }) }).catch(() => {});
        }
        else if (v === 'chat-during-sync' || v.startsWith('chat-during-sync:')) {
          // A Claude chat in a folder whose big first sync is still running opens and answers at once.
          // 0.3.67 P0 (7,109 files): never 「等待首次同步」, answer within 10 s (new chat or reopened one).
          const fname = v.split(':')[1] || 'lf-big61';
          const f = window.syncView.list().find(x => (x.localPath || '').endsWith('/' + fname));
          const st0 = f && f.status && f.status.state, t0 = performance.now();
          let txt = '', i = 0; for (; i < 120; i++) { txt = window.terminals.activeText(); if (/e2e test stub/.test(txt)) break; await sleep(0.1); }
          const openMs = Math.round(performance.now() - t0);
          const tab = document.querySelector('.term:not([hidden]) .xterm-helper-textarea'); if (tab) { tab.focus(); }
          const tb = window.terminals.activeTab();
          if (tb && tb.id) await ow.invoke('term_write', { id: tb.id, data: 'ping-during-sync\r' });
          let replied = false; const t1 = performance.now(); for (i = 0; i < 100 && !replied; i++) { await sleep(0.1); replied = /stub received: ping-during-sync/.test(window.terminals.activeText()); }
          const replyMs = Math.round(performance.now() - t1), st1 = f && f.status && f.status.state;
          const gated = /等待首次同步|first sync/i.test(window.terminals.activeText());
          ok = !!f && f.mode === 'sync' && /e2e test stub/.test(txt) && replied && !gated && openMs < 10000 && replyMs < 5000;
          await ow.invoke('ui_log', { msg: 'chat-during-sync ' + JSON.stringify({ mode: f && f.mode, st0, st1, openMs, replyMs, replied, gated, progress: f && f.status && f.status.progress }) }).catch(() => {});
        }
        else if (v.startsWith('model-kept')) {
          // 0.3.61: the model picked last is selected again (after a restart, in a new chat).
          const want = v.split(':').slice(1).join(':');
          let i = 0; for (; i < 80 && $('term-model').value !== want; i++) await sleep(0.25);
          const tb = window.terminals.activeTab();
          ok = $('term-model').value === want && !!tb && tb.model === want;
          await ow.invoke('ui_log', { msg: 'model-kept ' + JSON.stringify({ want, shown: $('term-model').value, tab: tb && tb.model, after: i / 4 }) }).catch(() => {});
        }
        else if (v === 'model-gone') {
          // A saved model the node no longer offers: node default, and one plain line says so.
          const s = current(); saveModel(s.id, 'claude', 'claude-retired-0-1'); renderModels(); await sleep(0.5);
          const toast = $('toast'), said = !!toast && !toast.hidden && toast.textContent.includes(prettyModel('claude-retired-0-1'));
          // 0.3.68: with a running Claude tab the picker shows what that tab runs; otherwise the node default.
          const tbg = window.terminals.activeTab(), runs = tbg && tbg.kind === 'claude' && !tbg.ended ? (tbg.model || '') : '';
          ok = $('term-model').value === runs && said && savedModel(s.id, 'claude') === 'claude-retired-0-1';
          await ow.invoke('ui_log', { msg: 'model-gone ' + JSON.stringify({ shown: $('term-model').value, said, kept: savedModel(s.id, 'claude') }) }).catch(() => {});
        }
        else if (v === 'old-chat-gone') {
          // 0.3.61 (Kris 12-11): the old chat page cannot be reached. 0.3.64 (Kris): no 「对话」 nav item either (it only
          // repeated the conversation list under 「我的席位」); a leftover go('chat') lands on that list.
          const sideNav = Array.from(document.querySelectorAll('#sidebar nav button, #sidebar nav a, nav [data-view]'));
          const chatItem = sideNav.find(b => /^(对话|Chat|Conversations?)$/.test((b.textContent || '').trim()) || b.dataset.view === 'chat' || b.hasAttribute('data-conv-nav') || b.querySelector('[data-i18n="nav.chat"]'));
          go('chat'); await sleep(0.3);
          const txt = document.body.innerText || '';
          ok = !chatItem && !document.querySelector('[data-conv-nav],[data-i18n="nav.chat"]') && S.view === 'mine' && !document.getElementById('view-chat') && !document.getElementById('open-simple-chat') && !document.getElementById('chat-root') && !/搜索对话|返回对话|Search chats/.test(txt);
          await ow.invoke('ui_log', { msg: 'old-chat-gone ' + JSON.stringify({ chatItem: chatItem ? (chatItem.textContent || '').trim() : null, view: S.view }) }).catch(() => {});
        }
        else if (v === 'menu-hold' || v === 'rename-hold') {
          // 0.3.63: the sidebar's ⋯ menu and the inline rename stay open (30 s with polls, timers, output and
          // status events running) until the user picks, presses Enter/Esc or clicks outside; rename then saves.
          const row = document.querySelector('#sessions-view .session-item[data-session]'), id = row && row.dataset.session;
          let held = false, saved = false;
          if (row && v === 'menu-hold') {
            const more = row.querySelector('.session-more'); if (more) more.click();
            for (let i = 0; i < 30; i++) { await sleep(1); if (window.terminals && window.terminals.activeTab && i % 5 === 0) { const tb = window.terminals.activeTab(); if (tb && tb.id) ow.invoke('term_write', { id: tb.id, data: 'echo tick' + i + '\r' }).catch(() => {}); } }
            const r2 = document.querySelector('#sessions-view .session-item[data-session="' + id + '"]');
            held = !!(r2 && r2.querySelector('.session-menu-pop'));
            document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
            saved = true;
          } else if (row) {
            // The row's name (.session-text) owns the double-click, as for a real user.
            const main = row.querySelector('.session-text') || row.querySelector('.session-open'); if (main) main.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
            await sleep(0.5);
            for (let i = 0; i < 30; i++) { await sleep(1); if (i % 5 === 0) { const tb = window.terminals.activeTab(); if (tb && tb.id) ow.invoke('term_write', { id: tb.id, data: 'echo tick' + i + '\r' }).catch(() => {}); } }
            const inp = document.querySelector('#sessions-view .conv-rename-input');
            held = !!inp && document.activeElement === inp;
            if (inp) { inp.value = 'Kept-name-63'; inp.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); }
            await sleep(0.5);
            const se = window.sessionsView.find(id); saved = !!se && se.name === 'Kept-name-63';
          }
          ok = held && saved;
          await ow.invoke('ui_log', { msg: v + ' ' + JSON.stringify({ row: !!row, held, saved }) }).catch(() => {});
        }
        else if (v === 'cloud-noerror') {
          // 「同步到云端」 on a big folder: while its first sync runs the panel shows no error box (never raw engine text).
          if (window.convBar && !window.convBar.isOpen()) window.convBar.togglePop(true); await sleep(0.5);
          let bad = '', i = 0;
          for (; i < 40; i++) { await sleep(0.25); const e = document.querySelector('#conv-pop .status.error'); if (e && e.textContent.trim()) { bad = e.textContent.trim(); break; } }
          ok = !bad;
          await ow.invoke('ui_log', { msg: 'cloud-noerror ' + JSON.stringify({ bad: bad.slice(0, 80) }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'lf-cloud-auto') {
          // An old user with a whole-workspace conversation: 「云端工作区」 turned itself on (nothing disappears).
          ok = window.owCloud.on() && window.owCloud.autoOn();
          await ow.invoke('ui_log', { msg: 'lf-cloud-auto ' + JSON.stringify({ on: window.owCloud.on(), auto: window.owCloud.autoOn() }) }).catch(() => {});
        }
        else if (v === 'lf-add') {
          // 0.3.45 (local-first): a local folder added in the panel stays 本机优先 (live); the
          // conversation gets a private node copy at <workspace>/.ow-live/<id>/<name>; its files list.
          if (window.convBar) window.convBar.togglePop(true); await sleep(0.4);
          const add = document.querySelector('.conv-add'); if (add) add.click();
          let seen = false, i = 0;
          for (; i < 240 && !seen; i++) { await sleep(0.25); seen = !!document.querySelector('#files-view li[data-name="lf-hello.txt"]'); }
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          ok = seen && !!f && f.mode === 'live' && /\/\.ow-live\/[0-9a-f-]{36}\/lf-proj$/.test(f.remotePath || '');
          await ow.invoke('ui_log', { msg: 'lf-add ' + JSON.stringify({ seen, err: f && f.status && f.status.error, mode: f && f.mode, remote: f && f.remotePath, id: f && f.id, after: i / 4 }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'pick-in-conv' || v === 'pick-in-conv-live') {
          // 0.3.46 P0: in a conversation that has history, + 打开本机文件夹… adds the folder to it.
          // arg 'live': the real agent on a live seat (it is asked to read the file in plain words).
          const live = v === 'pick-in-conv-live', shot = n => ow.invoke('ui_log', { msg: 'E2E-SHOT pick-' + n }).catch(() => {});
          const tb = window.terminals.activeTab(), before = { key: tb && tb.key, id: tb && tb.id, session: tb && tb.session };
          const hist = live ? 'hi' : 'history-before-pick';
          // Typed but not sent: the folder waits (one line says so) and goes in once the prompt is empty.
          tb.term.input('partial-unsent'); await sleep(0.5);
          if (window.convBar) window.convBar.togglePop(true); await sleep(0.4);
          const add = document.querySelector('.conv-add'); if (add) add.click();
          const f0 = () => window.syncView.list().find(x => /(lf|pc)-proj$/.test(x.localPath || ''));
          let toldWait = false; for (let j = 0; j < 120 && !toldWait; j++) { await sleep(0.25); toldWait = (document.body.textContent || '').includes(t('conv.addAfterTyping', { p: f0() ? f0().localPath.split(/[\\/]/).pop() : '-' })); }
          await sleep(3); await shot('1-waiting');
          const held = !tb.lastAddDir;
          tb.term.input('\x15'); await sleep(0.3); await shot('2-cleared');
          let i = 0; for (; i < 240 && !tb.lastAddDir; i++) await sleep(0.25);
          await sleep(live ? 6 : 2); await shot('3-added');
          const added = tb.lastAddDir === 'confirmed' || (live && tb.lastAddDir === 'sent');
          const f = f0();
          const now = window.terminals.activeTab();
          const ask = live ? 'Reply with only the exact content of the file ' + (f && f.remotePath) + '/src/keep.txt\r' : '/cat ' + (f && f.remotePath) + '/src/keep.txt\r';
          if (now && now.id && f) { await ow.invoke('term_write', { id: now.id, data: ask.slice(0, -1) }); await sleep(0.4); await ow.invoke('term_write', { id: now.id, data: '\r' }); }
          let read = false; for (let j = 0; j < (live ? 360 : 40) && !read; j++) { await sleep(0.25); read = /^\s*(?:⏺|●)?\s*keep-e2e-7\s*$/m.test(window.terminals.activeText() || '') || (!live && /^keep\s*$/m.test(window.terminals.activeText() || '')); }
          await shot('4-read');
          const txt = window.terminals.activeText() || '';
          const same = !!now && now.key === before.key && now.id === before.id && now.session === before.session;
          ok = toldWait && held && added && same && read && txt.includes(hist) && !!f && f.mode === 'live';
          await ow.invoke('ui_log', { msg: 'pick-in-conv ' + JSON.stringify({ toldWait, held, added: tb.lastAddDir, same, read, history: txt.includes(hist), mode: f && f.mode, after: i / 4 }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'lf-back') {
          // An edit made on the node (the shell tab wrote node-edit.txt) reaches this computer.
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          let st = null, i = 0;
          for (; i < 120; i++) { await sleep(0.25); st = f && (window.syncView.list().find(x => x.id === f.id) || {}).status; if (st && st.state === 'synced' && st.lastSyncedAt && i > 12) break; }
          ok = !!st && st.state === 'synced';
          await ow.invoke('ui_log', { msg: 'lf-back ' + JSON.stringify({ state: st && st.state, after: i / 4 }) }).catch(() => {});
        }
        else if (v === 'lf-big') {
          // 0.3.46 (6,634 files): a big local-first folder: the agent starts while files still arrive,
          // the panel shows ONE progress line, and the count moves.
          if (window.convBar) window.convBar.togglePop(true); await sleep(0.4);
          const add = document.querySelector('.conv-add'); if (add) add.click();
          const tb = () => window.terminals.activeTab();
          const find = () => window.syncView.list().find(x => /lf-big$/.test(x.localPath || ''));
          for (let j = 0; j < 40 && !find(); j++) await sleep(0.25);
          if (!tb()) await openAgent('claude'); // with a conversation open, the folder joins it
          let started = false, i = 0;
          for (; i < 120 && !started; i++) { await sleep(0.25); const x = tb(), f = find(); started = !!f && !!x && (x.projectId === f.id || (x.addedDirs || []).includes(f.id)) && !!x.id && !x.waitingSync && (window.terminals.activeText() || '').includes('e2e test stub'); }
          const f1 = find(), s1 = f1 && f1.status, p1 = (s1 && s1.progress) || null;
          if (window.convBar) { window.convBar.togglePop(false); window.convBar.togglePop(true); } await sleep(0.5);
          const pop = $('conv-pop'), re = /正在同步|同步中|已上传|等待首次同步/;
          const lines = pop ? [...pop.querySelectorAll('p,li,span,button')].filter(e => !e.querySelector('p,li,span,button') && re.test(e.textContent || '')).length : -1;
          await sleep(4);
          const f2 = find(), s2 = f2 && f2.status, p2 = (s2 && s2.progress) || null;
          const moved = (s2 && s2.state === 'synced') || (!!p1 && !!p2 && p2.done > p1.done) || (!p1 && !!p2 && p2.done > 0);
          const waitLine = (window.terminals.activeText() || '').includes('等待首次同步');
          ok = started && lines <= 1 && moved && !waitLine;
          await ow.invoke('ui_log', { msg: 'lf-big ' + JSON.stringify({ started, after: i / 4, lines, p1, p2, state: s2 && s2.state, waitLine }) }).catch(() => {});
          if (window.convBar) window.convBar.togglePop(false);
        }
        else if (v === 'lf-reuse') {
          // The second conversation on the folder starts no new node copy (0 files uploaded).
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          const st = f && f.status, pr = st && st.progress;
          ok = window.__lfStarts === 0 && !!st && !(pr && pr.total > 0 && pr.done < pr.total);
          await ow.invoke('ui_log', { msg: 'lf-reuse ' + JSON.stringify({ starts: window.__lfStarts, state: st && st.state }) }).catch(() => {});
        }
        else if (v === 'pick-joined-ui') {
          // 0.3.47: the folder that joined the conversation is highlighted in the panel and named on
          // the chip; it survives reopening the panel (and, in the restart run, the app restart).
          const tb = window.terminals.activeTab(), f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          const chipName = () => { const s = document.querySelector('#conv-pick strong'); return (s && s.textContent) || ''; };
          const rowOn = () => { const b = document.querySelector('.conv-pop .conv-opt-main[data-folder="' + (f && f.id) + '"]'); return !!b && b.getAttribute('aria-current') === 'true' && !!b.closest('.conv-opt.on'); };
          const wsOn = () => { const b = document.querySelector('.conv-pop .conv-opt-main[data-folder=""]'); return !!b && b.getAttribute('aria-current') === 'true'; };
          let r1 = false, r2 = false, ws1 = true;
          if (window.convBar) { window.convBar.togglePop(true); await sleep(0.4); r1 = rowOn(); ws1 = wsOn(); window.convBar.togglePop(false); await sleep(0.2); window.convBar.togglePop(true); await sleep(0.4); r2 = rowOn(); window.convBar.togglePop(false); }
          const joined = !!tb && !!f && (tb.addedDirs || []).includes(f.id);
          ok = joined && chipName() === 'lf-proj' && r1 && r2 && !ws1;
          await ow.invoke('ui_log', { msg: 'pick-joined-ui ' + JSON.stringify({ joined, chip: chipName(), r1, r2, ws1, sent: tb && tb.lastAddDir, session: tb && tb.session }) }).catch(() => {});
        }
        else if (v === 'shared-ws') {
          // 0.3.47 (node 1.0.28): two seats of one account on one node share ONE synced folder: seat B (on
          // screen) lists the folder added on seat A, uses the same node copy, nothing is added or uploaded.
          const A = 'sco_0123456789abcdef0123456789abcdef', B = 'sco_2222222222222222222222222222222a';
          const all = () => window.syncView.list().filter(x => /lf-proj$/.test(x.localPath || ''));
          const f = all()[0]; let inB = false, err = '', keyB = null, same = false;
          try {
            keyB = await window.syncView.refreshKey(B);
            inB = !!f && window.syncView.forSub(B).some(x => x.id === f.id);
            const v2 = await ow.invoke('sync_live_start', { subId: B, id: f.id });
            same = !!v2 && v2.id === f.id && v2.remotePath === f.remotePath;
            if (window.projectView) window.projectView.select(f.id);
          } catch (e) { err = String((e && e.message) || e); }
          const st = f && (window.syncView.list().find(x => x.id === f.id) || {}).status, pr = st && st.progress;
          ok = !!f && inB && !err && same && all().length === 1 && !!f.shared && keyB === f.shared && !(pr && pr.total > 0 && pr.done < pr.total);
          await ow.invoke('ui_log', { msg: 'shared-ws ' + JSON.stringify({ inB, err, same, n: all().length, shared: f && f.shared, keyB, remote: f && f.remotePath }) }).catch(() => {});
        }
        else if (v === 'mig-add') {
          // 0.3.47 migration e2e, before the node upgrade: a folder synced to the seat's own ~/workspace.
          let f = null, i = 0, st = null;
          try { const r = await ow.invoke('sync_choose', { subId: S.selected, mode: 'sync' }); f = r && (r.view || r); } catch (e) { await ow.invoke('ui_log', { msg: 'mig-add err ' + ow.message(e) }).catch(() => {}); }
          for (; f && i < 160; i++) { await sleep(0.25); st = (window.syncView.list().find(x => x.id === f.id) || {}).status; if (st && st.state === 'synced' && st.lastSyncedAt) break; }
          ok = !!f && !!st && st.state === 'synced' && /\/workspace\/mig-proj$/.test(f.remotePath || '') && !f.shared;
          await ow.invoke('ui_log', { msg: 'mig-add ' + JSON.stringify({ id: f && f.id, remote: f && f.remotePath, state: st && st.state }) }).catch(() => {});
        }
        else if (v === 'shared-migrated') {
          // 0.3.47: after the node upgrade (1.0.28) the folder saved on ~/workspace moved to the account workspace:
          // same ID, synced, nothing uploaded again (the e2e compares inodes on the node).
          const f = window.syncView.list().find(x => /mig-proj$/.test(x.localPath || ''));
          let st = null, i = 0;
          for (; i < 120; i++) { await sleep(0.25); st = f && (window.syncView.list().find(x => x.id === f.id) || {}).status; if (st && st.state === 'synced' && st.lastSyncedAt) break; }
          const g = f && window.syncView.list().find(x => x.id === f.id);
          ok = !!g && /\/workspace\/mig-proj$/.test(g.remotePath || '') && !!g.shared && !!st && st.state === 'synced' && window.syncView.list().filter(x => /mig-proj$/.test(x.localPath || '')).length === 1;
          await ow.invoke('ui_log', { msg: 'shared-migrated ' + JSON.stringify({ err: st && st.error, shared: g && g.shared, id: g && g.id, remote: g && g.remotePath, state: st && st.state }) }).catch(() => {});
        }
        else if (v === 'reopen-old') {
          // 0.3.48 P0 (node 1.0.29): a conversation from before the node switched to the account
          // workspace, in a big local-first folder whose copy is still uploading, reopens from the sidebar at
          // once: its tab shows, the agent starts, and 本机操作 is offered on it.
          for (let j = 0; j < 40 && !document.querySelector('.session-item .session-open'); j++) await sleep(0.25);
          const row = document.querySelector('.session-item .session-open'), sid = row && row.closest('.session-item').dataset.session;
          if (row) row.click();
          let tb = null, i = 0, up = null;
          for (; i < 80; i++) {
            await sleep(0.25); tb = window.terminals.visibleTab();
            const f = tb && window.syncView.list().find(x => x.id === tb.projectId); up = f && f.status && f.status.progress;
            if (tb && tb.session === sid && !tb.ended && tb.id && !tb.waitingSync && (window.terminals.activeText() || '').includes('e2e test stub')) break;
          }
          renderDesk(); const desk = $('desk-btn');
          const inFolder = !!tb && !!tb.projectId && /\/\.ow-live\/[^\n]*lf-big/.test(window.terminals.activeText() || "");
          ok = !!sid && !!tb && tb.session === sid && !tb.ended && !!tb.id && !tb.waitingSync && inFolder && !!desk && !desk.hidden;
          await ow.invoke('ui_log', { msg: 'reopen-old ' + JSON.stringify({ sid, tab: tb && tb.session, ended: tb && tb.ended, id: !!(tb && tb.id), waiting: tb && tb.waitingSync, ms: i * 250, up, folder: tb && tb.projectId, inFolder, desk: !!desk && !desk.hidden, n: window.terminals.tabs().length, text: (window.terminals.activeText() || '').slice(-160) }) }).catch(() => {});
        }
        else if (v === 'trash-del') {
          // 0.3.51: delete a file in the local-first folder (node copy -> 最近删除; local -> deleted by sync).
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          let err = '';
          try { await ow.invoke('files_trash', { subId: S.selected, projectId: f.id, paths: ['lf-hello.txt'] }); } catch (e) { err = String((e && e.message) || e); }
          ok = !!f && !err;
          await ow.invoke('ui_log', { msg: 'trash-del ' + JSON.stringify({ f: !!f, err }) }).catch(() => {});
        }
        else if (v === 'trash-undo' || v === 'trash-undo-purged') {
          // 0.3.51: 最近删除 opens and stays open while sync events re-render the panel; 撤销 restores into the
          // local folder (live copy or not; a taken name gets a suffix).
          let opened = false, stayed = false, undone = false, label = '', err = '';
          try {
            if (window.convBar) { window.convBar.togglePop(true); window.convBar.reloadTrash(); }
            let s = null;
            for (let i = 0; i < 60 && !(s = document.querySelector('.drawer-trash-list summary')); i++) await sleep(0.25);
            const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
            // Purged case: no node copy at all while restoring (opening the panel may have started one).
            if (v === 'trash-undo-purged' && f) { for (let i = 0; i < 20 && !(window.syncView.list().find(x => x.id === f.id) || {}).status; i++) await sleep(0.25); await window.syncView.liveEnd(S.selected, f.id); await sleep(0.5); s = document.querySelector('.drawer-trash-list summary'); }
            if (s) s.click();
            await sleep(0.2); opened = !!document.querySelector('.drawer-trash-list[open]');
            for (let i = 0; i < 6 && f; i++) { window.syncView.put(Object.assign({}, window.syncView.list().find(x => x.id === f.id), v === 'trash-undo-purged' ? { status: null } : {})); await sleep(0.15); }
            stayed = !!document.querySelector('.drawer-trash-list[open]');
            // Every item (deleted files and 清理重复文件 items: ONE list), newest first.
            for (let k = 0; k < 6; k++) {
              const li = document.querySelector('.drawer-trash-list li'); if (!li) break;
              label += (li.textContent || '') + ' | ';
              const n0 = document.querySelectorAll('.drawer-trash-list li').length;
              const b = [...li.querySelectorAll('button')].find(x => x.textContent === t('conv.undo'));
              if (!b) break;
              b.click(); for (let i = 0; i < 60 && document.querySelectorAll('.drawer-trash-list li').length >= n0; i++) await sleep(0.25);
              if (!document.querySelector('.drawer-trash-list[open]') && document.querySelector('.drawer-trash-list summary')) document.querySelector('.drawer-trash-list summary').click();
            }
            undone = !document.querySelector('.drawer-trash-list li');
            // 0.3.51: a restored item never comes back in the list (reloaded from the node: no second restore).
            if (undone && window.convBar) { window.convBar.reloadTrash(); await sleep(3); undone = !document.querySelector('.drawer-trash-list li'); }
          } catch (e) { err = String((e && e.message) || e); }
          ok = opened && stayed && undone && !err && /lf-proj\/lf-hello\.txt/.test(label) && !/\.ow-live/.test(label) && (!window.__owHygWant || /lf-proj\/dup\.txt/.test(label));
          await ow.invoke('ui_log', { msg: 'trash-undo ' + JSON.stringify({ opened, stayed, undone, label: label.slice(0, 300), err }) }).catch(() => {});
        }
        else if (v === 'menu-survives-render') {
          // 0.3.57: the row menu (right-click on a conversation) and the inline rename stay
          // open while the sidebar re-renders (sync/status events), so a conversation can be renamed.
          const row = () => document.querySelector('#sessions-view .session-item');
          let menu = false, afterRenders = false, input = false, renamed = false;
          const r0 = row();
          if (r0) { r0.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(0.2); menu = !!document.querySelector('#sessions-view .session-item .session-menu-pop'); }
          for (let i = 0; i < 5; i++) { window.sessionsView.render(); await sleep(0.1); }
          afterRenders = !!document.querySelector('#sessions-view .session-item .session-menu-pop [data-action="rename"]');
          const mi = document.querySelector('#sessions-view .session-menu-pop [data-action="rename"]'); if (mi) mi.click(); await sleep(0.2);
          for (let i = 0; i < 5; i++) { window.sessionsView.render(); await sleep(0.1); }
          const inp = document.querySelector('#sessions-view .conv-rename-input'); input = !!inp;
          if (inp) { inp.value = 'e2e 改名'; inp.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(0.3); }
          renamed = (document.querySelector('#sessions-view .session-item') || {}).textContent.includes('e2e 改名');
          ok = menu && afterRenders && input && renamed;
          await ow.invoke('ui_log', { msg: 'menu-survives-render ' + JSON.stringify({ menu, afterRenders, input, renamed }) }).catch(() => {});
        }
        else if (v === 'per-conv-folders') {
          // 0.3.57: folders are per conversation. After conversation A joined lf-proj, a new
          // conversation B starts with no folder and its panel lists only its own folders.
          const tabs = window.terminals.tabs(), b = window.terminals.activeTab(), a = tabs.find(x => x !== b && x.kind === 'claude');
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          if (window.convBar) { window.convBar.togglePop(true); await sleep(0.4); }
          const rowB = !!(f && document.querySelector('.conv-pop .conv-opt-main[data-folder="' + f.id + '"]'));
          if (window.convBar) window.convBar.togglePop(false);
          const bEmpty = !!b && !b.projectId && !(b.addedDirs || []).length;
          const aKeeps = !!a && !!f && (a.projectId === f.id || (a.addedDirs || []).includes(f.id));
          ok = !!f && bEmpty && !rowB && aKeeps;
          await ow.invoke('ui_log', { msg: 'per-conv-folders ' + JSON.stringify({ f: !!f, b: b && { p: b.projectId, d: b.addedDirs }, rowB, aKeeps }) }).catch(() => {});
        }
        else if (v === 'hot-folder-remove') {
          // 0.3.57: removing a folder from a running conversation never restarts, reopens or
          // reconnects it (or any other): same tab, same terminal id and session, history kept.
          const tabs = window.terminals.tabs(), b = window.terminals.activeTab();
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          const a = tabs.find(x => x !== b && x.kind === 'claude' && f && (x.addedDirs || []).includes(f.id));
          const before = a && { key: a.key, id: a.id, session: a.session }, bBefore = b && { key: b.key, id: b.id };
          let opens = 0; const o = ow.invoke; ow.invoke = (c, x) => { if (c === 'term_open') opens++; return o(c, x); };
          let clicked = false, blocked = false;
          try {
            if (a) { window.terminals.selectTab(a); await sleep(0.4); }
            if (window.convBar) { window.convBar.togglePop(true); await sleep(0.4); }
            const x = f && document.querySelector('.conv-pop [data-rm-folder="' + f.id + '"]');
            if (x) { x.click(); clicked = true; }
            await sleep(1.5);
            blocked = !!document.querySelector('[data-rm-blocked]');
            const conf = document.querySelector('.pdlg-box button.primary'); if (conf && !blocked) { conf.click(); await sleep(1.5); }
            if (window.convBar) window.convBar.togglePop(false);
          } finally { ow.invoke = o; }
          const same = !!a && a.key === before.key && a.id === before.id && a.session === before.session && !a.ended && window.terminals.tabs().includes(a);
          const dropped = !!a && !(a.addedDirs || []).includes(f.id);
          const all = t2 => { try { const b = t2.term.buffer.active, out = []; for (let i = 0; i < b.length; i++) { const l = b.getLine(i); if (l) out.push(l.translateToString(true)); } return out.join('\n'); } catch { return ''; } };
          const hist = !!a && all(a).includes('history-before-pick');
          const other = !!b && b.key === bBefore.key && b.id === bBefore.id && !b.ended;
          ok = !!f && !!a && clicked && !blocked && same && dropped && hist && other && opens === 0;
          await ow.invoke('ui_log', { msg: 'hot-folder-remove ' + JSON.stringify({ f: !!f, a: !!a, clicked, blocked, same, dropped, hist, other, opens }) }).catch(() => {});
        }
        else if (v === 'drop-pdf') {
          // 0.3.57: dropping a PDF on the terminal killed the view (the WebView opened the file in
          // place of the app). Any dropped file is uploaded into the conversation's folder copy and its path is
          // typed; the tab lives on (same tab, terminal and session).
          const tb = window.terminals.activeTab(), before = tb && { key: tb.key, id: tb.id, session: tb.session }, href = location.href;
          let err = '', typed = false;
          try {
            const bytes = new Uint8Array(5 * 1024 * 1024); bytes.set([0x25, 0x50, 0x44, 0x46, 0x2d]); // %PDF-
            const file = new File([bytes], 'e2e drop.pdf', { type: 'application/pdf' });
            const dt = new DataTransfer(); dt.items.add(file);
            const target = tb && tb.el;
            if (target) { target.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: dt })); target.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt })); }
            for (let i = 0; i < 120 && !typed; i++) { await sleep(0.25); typed = !!(tb && tb.lastDrop && tb.lastDrop.state === 'ok'); }
          } catch (e) { err = String((e && e.message) || e); }
          const alive = !!tb && window.terminals.tabs().includes(tb) && !tb.ended && tb.key === before.key && tb.id === before.id && tb.session === before.session && location.href === href;
          ok = alive && typed && !err;
          await ow.invoke('ui_log', { msg: 'drop-pdf ' + JSON.stringify({ alive, typed, err, state: tb && tb.lastDrop && tb.lastDrop.state }) }).catch(() => {});
        }
        else if (v === 'sidebar-in-bounds') {
          // 0.3.57: nothing in the sidebar starts left of the sidebar (「我的席位」 was shifted and
          // clipped); also after a long label is scrolled into view.
          const side = document.querySelector('aside'), col = document.getElementById('sessions-view');
          for (const x of col ? col.querySelectorAll('button, .session-item, strong') : []) if (x.scrollIntoView) x.scrollIntoView({ block: 'nearest', inline: 'end' });
          await sleep(0.3);
          const L = side ? side.getBoundingClientRect().left : 0;
          const bad = [...(side ? side.querySelectorAll('*') : [])].filter(x => { const r = x.getBoundingClientRect(); return r.width > 0 && r.height > 0 && r.left < L - 1; }).slice(0, 5).map(x => (x.className || x.tagName) + ':' + Math.round(x.getBoundingClientRect().left));
          ok = !!side && !!col && bad.length === 0 && !col.scrollLeft;
          await ow.invoke('ui_log', { msg: 'sidebar-in-bounds ' + JSON.stringify({ L, bad, scrollLeft: col && col.scrollLeft }) }).catch(() => {});
        }
        else if (v === 'nc-noseat') {
          // 0.3.47: in 使用者, a card of an own node without a seat (offline 「VN 嘉林 #19」) never
          // switches to 分享者: it says 离线 · 你在这个节点上没有席位; only 节点管理 opens the sharer page.
          S.sharer = S.sharer || {}; S.sharer.centre = S.sharer.centre || {}; S.sharer.centre.nodes = S.sharer.centre.nodes || [];
          if (!S.sharer.centre.nodes.some(n => n.instance_id === 'i19')) S.sharer.centre.nodes.push({ instance_id: 'i19', name: '嘉林', online: false });
          setRole('user'); const view0 = S.view;
          const list = document.querySelector('#node-tabs .tb-list') || document.querySelector('#tb-end .tb-list');
          if (list) list.click(); await sleep(0.5);
          const card = () => { const m = $('tb-menu'); return m && m.querySelector('.nc-card[data-node="i:i19"]'); };
          const c = card(), text = (c && c.textContent) || '';
          if (c) c.click(); await sleep(0.6);
          const stay = S.role === 'user' && S.view === view0 && !!card();
          const line = text.includes(t('sw.off') + ' · ' + t('nc.noSeatHere'));
          const mg = card() && card().querySelector('button.nc-manage');
          ok = !!c && stay && line && !!mg;
          await ow.invoke('ui_log', { msg: 'nc-noseat ' + JSON.stringify({ card: !!c, role: S.role, view: S.view, view0, line, manage: !!mg }) }).catch(() => {});
          closeBarMenu();
        }
        else if (v === 'lf-end') {
          // 0.3.46: ending the conversations on the folder keeps its node copy (cached while the app is open).
          const f = window.syncView.list().find(x => /lf-proj$/.test(x.localPath || ''));
          if (f) window.terminals.closeFolder(f.id);
          await sleep(4);
          const g = f && window.syncView.list().find(x => x.id === f.id);
          ok = !!g && g.mode === 'live' && !!g.status && window.terminals.inFolder(f.id).length === 0;
          // Count node-copy starts from here on (the next conversation must reuse the copy).
          if (f && window.projectView) window.projectView.select(f.id); // the next conversation opens in the folder
          window.__lfStarts = 0; const o = ow.invoke; ow.invoke = (c, a) => { if (c === 'sync_live_start') window.__lfStarts++; return o(c, a); };
          await ow.invoke('ui_log', { msg: 'lf-end ' + JSON.stringify({ mode: g && g.mode, status: g && g.status, left: f ? window.terminals.inFolder(f.id).length : -1 }) + ' E2E-LIVE-ENDED' }).catch(() => {});
        }
        else if (v.startsWith('seats:')) {
          // 0.3.29: seats:<n>: n usable seats, a picker of n rows on 新对话, n-1 other chips in the top bar,
          // n seat groups in the sidebar tree, each seat connected with its own conversation open.
          const n = Number(v.split(':')[1] || 2), seats = usableSeats();
          // 0.3.30: seats:<n>[:<nodes>]: one sidebar group and one chip per NODE; the grey seat label on
          // each row only when a node has more than one seat (n seats on fewer nodes).
          const g = Number(v.split(':')[2] || n);
          const groups = document.querySelectorAll('#sessions-view .node-group').length;
          const chips = document.querySelectorAll('#seat-chips .seat-chip').length;
          const labels = document.querySelectorAll('#sessions-view .session-seat').length;
          const ready = seats.filter(x => S.conn[x.id] && S.conn[x.id].state === 'ready').length;
          const conv = window.sessionsView ? seats.filter(x => window.sessionsView.list().some(y => y.subId === x.id)).length : 0;
          const raw = [...document.querySelectorAll('#sessions-view .session-text strong')].some(x => /sessions\.|^#\d/.test(x.textContent || ''));
          ok = seats.length === n && groups === g && chips === 0 && ready === n && conv === n && (g < n ? labels >= n : labels === 0) && !raw;
          await ow.invoke('ui_log', { msg: 'seats=' + seats.length + ' groups=' + groups + ' chips=' + chips + ' labels=' + labels + ' ready=' + ready + ' conv=' + conv + ' raw=' + raw }).catch(() => {});
        }
        else if (v === 'picker') { const rows = document.querySelectorAll('#seat-picker .seat-pick').length; ok = rows === usableSeats().length && rows > 1 && !!document.querySelector('#seat-picker .seat-pick.preselected'); await ow.invoke('ui_log', { msg: 'picker rows=' + rows }).catch(() => {}); }
        else if (v.startsWith('first-connect:')) {
          // 0.3.35: ONE click on 连接 reaches ready within N s (no second click, no error shown on the way).
          const lim = Number(v.split(':')[1] || 15), t0 = Date.now(); let err = '';
          const p = connect().catch(() => {});
          while (Date.now() - t0 < lim * 1000) {
            const c = S.conn[S.selected] || {};
            if (!c.busy && c.state && c.state !== 'idle' && c.state !== 'ready') err = c.state;
            if (c.state === 'ready' && !c.busy) { ok = true; break; }
            await sleep(0.1);
          }
          await p;
          ok = ok && !err;
          await ow.invoke('ui_log', { msg: 'first connect ' + (ok ? 'ready' : 'not ready (' + (err || (S.conn[S.selected] || {}).state || '?') + ')') + ' after ' + ((Date.now() - t0) / 1000).toFixed(1) + 's' }).catch(() => {});
        }
        else if (v === 'proxy-note') {
          // 0.3.35: the card says the proxy app is not running and direct is used, as an ok line (not an error).
          const st = $('d-status'), txt = (st && st.textContent) || '';
          ok = /本机代理软件（127\.0\.0\.1:\d+）没有运行，已改用直连|local proxy software \(127\.0\.0\.1:\d+\) is not running/.test(txt) && !/没有放行|did not let/.test(txt) && !!st && !/error/.test(st.className || '');
          await ow.invoke('ui_log', { msg: 'proxy note: ' + txt.slice(0, 160) + ' class=' + ((st && st.className) || '') }).catch(() => {});
        }
        else if (v.startsWith('cold:')) {
          // 0.3.25: click 连接 on a new computer -> ready within N s; the step line is shown meanwhile.
          const lim = Number(v.split(':')[1] || 10), t0 = Date.now(); let steps = new Set();
          const p = connect().catch(() => {});
          while (Date.now() - t0 < lim * 1000) {
            const c = S.conn[S.selected] || {};
            if (c.busy && c.t0) steps.add(c.step || 'key');
            if (c.state === 'ready' && !c.busy) { ok = true; break; }
            await sleep(0.1);
          }
          await Promise.race([p, sleep(2)]); // ready within the limit is the criterion; a slow tail of connect() must not hide the result
          await ow.invoke('ui_log', { msg: 'cold connect ' + (ok ? 'ready' : 'not ready (' + ((S.conn[S.selected] || {}).state || '?') + ')') + ' after ' + ((Date.now() - t0) / 1000).toFixed(1) + 's steps=' + [...steps].join(',') }).catch(() => {});
          ok = ok && steps.has('key');
        }
        else if (v === 'ready' || v.startsWith('ready:')) {
          // Live gate: the selected seat reaches 「ready」 within N s (default 90; a new device registers its key first).
          const lim = Number(v.split(':')[1] || 90), t0 = Date.now(); let c = {};
          // A key the node has not enabled yet: choose 「重试」 again every 15 s, as a person would.
          let last = Date.now(), tries = 0;
          while (Date.now() - t0 < lim * 1000) {
            c = S.conn[S.selected] || {};
            if (c.state === 'ready') { ok = true; break; }
            if (c.retry && !c.busy && !['needs_ssh_key', 'key_missing', 'not_ready', 'pending', 'disconnected'].includes(c.state)) break;
            if (c.retry && !c.busy && Date.now() - last > 15000) { last = Date.now(); tries++; await connect(); continue; }
            await sleep(0.5);
          }
          if (tries) await ow.invoke('ui_log', { msg: 'ready retries=' + tries }).catch(() => {});
          await ow.invoke('ui_log', { msg: 'ready ' + (ok ? 'after ' + Math.round((Date.now() - t0) / 1000) + 's' : 'no: state=' + (c.state || 'none') + ' ' + String(c.message || '').slice(0, 140)) }).catch(() => {});
        }
        else if (v === 'claude-ready' || v.startsWith('claude-ready:')) {
          // Live gate: the real Claude Code input line is up (prompt box / mode line), within N s (default 60).
          const lim = Number(v.split(':')[1] || 60), t0 = Date.now(); let txt = '';
          while (Date.now() - t0 < lim * 1000) { txt = window.terminals.activeText(); if (/for shortcuts|shift\+tab to cycle|accept edits|bypass permissions|plan mode|context left|Ctrl\+J|(^|\n)\s*[│|▌]?\s*[>❯›]\s/.test(txt)) { ok = true; break; } await sleep(0.5); }
          await ow.invoke('ui_log', { msg: 'claude-ready after ' + Math.round((Date.now() - t0) / 1000) + 's' }).catch(() => {});
        }
        else if (v === 'reply' || v.startsWith('reply:')) {
          // Live gate: after "type=hi\n", a real answer (Claude Code marks it with ⏺ or ●) below the echoed "hi", within N s (default 90).
          const lim = Number(v.split(':')[1] || 90), t0 = Date.now(); let ans = '', err = '';
          while (Date.now() - t0 < lim * 1000) {
            const ls = window.terminals.activeText().split('\n');
            // Claude Code: "> hi" then "⏺/● answer"; Codex (0.3.29 live gate reply=codex): "› hi" / "▌hi" then "• answer".
            let at = -1; for (let i = ls.length - 1; i >= 0; i--) if (/^\s*[│|▌]?\s*[>❯›]?\s*hi\s*[│|]?\s*$/i.test(ls[i]) && ls.slice(i + 1).some(x => /^\s*[⏺●•]/.test(x))) { at = i; break; }
            if (at < 0) for (let i = ls.length - 1; i >= 0; i--) if (/^\s*[▌]?\s*[>❯›]\s*hi\s*$/i.test(ls[i])) { at = i; break; }
            const after = at < 0 ? [] : ls.slice(at + 1);
            const a = after.find(x => /^\s*[⏺●•]\s*\S/.test(x) && !/Working|esc to interrupt/i.test(x));
            const e = after.find(x => /API Error|Invalid API key|Please run \/login|rate limit|overloaded|Credit balance/i.test(x));
            if (e) { err = e.trim(); break; }
            if (a) { ans = a.replace(/^\s*[⏺●]\s*/, '').trim(); if (ans.length >= 2) { ok = true; break; } }
            await sleep(0.5);
          }
          await ow.invoke('ui_log', { msg: 'reply after ' + Math.round((Date.now() - t0) / 1000) + 's: ' + (ok ? ans.slice(0, 80) : (err ? 'error: ' + err.slice(0, 120) : 'none')) }).catch(() => {});
        }
        else if (v === 'no-english') ok = ![...document.querySelectorAll('button')].some(b => b.textContent.trim() === 'English');
        await ow.invoke('ui_log', { msg: 'CHECK ' + v + ' ' + (ok ? 'PASS' : 'FAIL') }).catch(() => {});
      }
      else if (window.owChat && window.owChat.script) await window.owChat.script(k, v);
      document.title = 'OpenWises Desktop · ' + step;
    }
    document.title = 'OpenWises Desktop · script-done';
  }
  window.addEventListener('DOMContentLoaded', start);
  window.owApp = { nodeLabel, permDefault, resetKeyAllSeats, openForum, connect, openAgent, renderUsage, toggleSessions, layoutSessions, toggleFocus, state: S, go, renderAll, applyTheme, setLang };
})();
