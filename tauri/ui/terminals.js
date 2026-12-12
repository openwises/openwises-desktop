'use strict';
// Terminal tabs (Claude / Codex / shell in the cloud workspace) with xterm.js.
// Pasting an image uploads it into the workspace and types its path.
(function () {
  const { t } = window.i18n;
  const tabs = []; // {key, id, subId, kind, label, term, fit, el, ended}
  let current = null, subId = null, hint = null, onChange = () => {}, nodeNameFor = null, nodeHostFor = null;
  // 0.3.34: tabs are grouped by node (several seats on one node share the row); app hooks.
  let nodeKeyFor = id => id, onSeat = null, onAdd = null;
  const sameNode = (a, b) => a === b || (!!a && !!b && nodeKeyFor(a) === nodeKeyFor(b));
  // 0.3.24: the only way the terminal is refitted - debounced 150 ms, and fit() (which makes
  // xterm send a resize) runs only when the cols/rows really change.
  let fitTimer = null;
  function refit() { clearTimeout(fitTimer); fitTimer = setTimeout(() => {
    if (!current || current.el.hidden) return;
    try { const d = current.fit.proposeDimensions ? current.fit.proposeDimensions() : null; if (!d || d.cols !== current.term.cols || d.rows !== current.term.rows) current.fit.fit(); } catch {}
  }, 150); }
  const $ = id => document.getElementById(id);
  // 0.3.41 P0 (retina 2488 px: Claude drawn in the left 40%): the PTY got xterm's size at the
  // open, before the pane had its final width, and every later resize was DROPPED while the open was
  // in flight (no tab.id yet); nothing re-sent it once the channel existed. Now: after the open, after
  // fonts load, on the next frames and whenever the tab's box changes, fit and send the size (at least
  // once after each open, even when it looks unchanged).
  function syncSize(tab, force) {
    if (!tab || !tab.id || tab.ended || !tab.term) return;
    const { cols, rows } = tab.term, k = cols + 'x' + rows;
    if (!force && tab.sentSize === k + '@' + tab.id) return;
    tab.sentSize = k + '@' + tab.id;
    ow.invoke('term_resize', { id: tab.id, cols, rows }).catch(() => {});
  }
  function settle(tab) {
    const go = () => { if (!tab.el || tab.el.hidden || tab.ended) return; try { tab.fit.fit(); } catch {} syncSize(tab, true); };
    const raf = f => (typeof requestAnimationFrame === 'function' ? requestAnimationFrame(() => requestAnimationFrame(f)) : setTimeout(f, 32));
    raf(go); setTimeout(go, 300); setTimeout(go, 1000);
    try { if (document.fonts && document.fonts.ready) document.fonts.ready.then(() => raf(go)); } catch {}
  }
  // 0.3.39: each terminal process is closed once, whichever path (switch, supersede, race, failure) gets there first.
  const closedIds = new Set();
  function closeOnce(id) { if (!id || closedIds.has(id)) return; closedIds.add(id); ow.invoke('term_close', { id }).then(() => closedIds.delete(id), () => closedIds.delete(id)); }
  // Every visible tab, not only the current one; fit() fires onResize -> the PTY resize.
  function refitAll() { setTimeout(() => {
    try { window.dispatchEvent(new Event('resize')); } catch {}
    for (const tb of tabs) { if (!tb.el || tb.el.hidden || tb.ended) continue; try { tb.fit.fit(); } catch {} }
  }, 60); }

  function b64ToBytes(b64) {
    const bin = atob(b64), out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  function blobToBase64(blob) {
    return new Promise((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result).split(',')[1] || '');
      r.onerror = () => reject(r.error);
      r.readAsDataURL(blob);
    });
  }
  // 0.3.39: four terminal colour presets, independent of the app's light / dark mode; all 16
  // ANSI colours tuned so every one is >= 4.5:1 on its background (gate: term-themes).
  const THEMES = {"dark": {"background": "#0e1e33", "foreground": "#edf4ff", "cursor": "#ffdf3c", "selectionBackground": "#40566c", "black": "#8b9bb0", "red": "#ff7b7b", "green": "#5fd38a", "yellow": "#e8c66a", "blue": "#7fb2ff", "magenta": "#d29bff", "cyan": "#5fd0e0", "white": "#d7dee8", "brightBlack": "#9aaac0", "brightRed": "#ff9b9b", "brightGreen": "#7ee6a2", "brightYellow": "#f5da8a", "brightBlue": "#a0c6ff", "brightMagenta": "#e0b6ff", "brightCyan": "#86e2ee", "brightWhite": "#ffffff"}, "eye": {"background": "#f4ecd8", "foreground": "#3d352b", "cursor": "#7a4b1e", "selectionBackground": "#e2d3ae", "black": "#4a4136", "red": "#a3251c", "green": "#3d6b1f", "yellow": "#7a5300", "blue": "#24508f", "magenta": "#7f3a8a", "cyan": "#1f6670", "white": "#5a5145", "brightBlack": "#5f574b", "brightRed": "#962a1f", "brightGreen": "#356318", "brightYellow": "#6e4a00", "brightBlue": "#1f4a85", "brightMagenta": "#72337d", "brightCyan": "#1b5c65", "brightWhite": "#3d352b"}, "light": {"background": "#ffffff", "foreground": "#1a1d23", "cursor": "#1a1d23", "selectionBackground": "#cfe0ff", "black": "#1a1d23", "red": "#c0262d", "green": "#1d7a35", "yellow": "#8a5d00", "blue": "#1f5bc4", "magenta": "#8a35a8", "cyan": "#0f6e7a", "white": "#4f5662", "brightBlack": "#5b6270", "brightRed": "#b0222a", "brightGreen": "#196b2e", "brightYellow": "#7a5200", "brightBlue": "#1a4fae", "brightMagenta": "#7a2e96", "brightCyan": "#0c616c", "brightWhite": "#1a1d23"}, "contrast": {"background": "#000000", "foreground": "#ffffff", "cursor": "#ffff00", "selectionBackground": "#3a3a8a", "black": "#9a9a9a", "red": "#ff6b6b", "green": "#4cff7a", "yellow": "#ffe14d", "blue": "#7aa8ff", "magenta": "#ff80ff", "cyan": "#4de8ff", "white": "#e6e6e6", "brightBlack": "#b3b3b3", "brightRed": "#ff9090", "brightGreen": "#80ff9f", "brightYellow": "#fff080", "brightBlue": "#a8c6ff", "brightMagenta": "#ffa8ff", "brightCyan": "#80f0ff", "brightWhite": "#ffffff"}};
  let themeName = 'dark';
  function themeColors() { return Object.assign({}, THEMES[themeName] || THEMES.dark); }
  function setTheme(name) { if (!THEMES[name]) name = 'dark'; themeName = name; retheme(); return name; }
  function setHint(text, kind) {
    if (!hint) return;
    hint.textContent = text || t('term.hint');
    hint.className = 'hint' + (kind === 'error' ? ' error' : '');
  }

  // Agents (Claude's renderer) send ESC[3J ("erase scrollback") on every redraw and
  // resize; that wiped everything above the screen, so earlier output could not be
  // scrolled back to. It is dropped for agent tabs (also across chunk ends).
  const ED3 = [0x1b, 0x5b, 0x33, 0x4a];
  function keepHistory(tab, bytes) {
    if (tab.kind === 'shell') return bytes;
    let input = bytes;
    if (tab.held && tab.held.length) { input = new Uint8Array(tab.held.length + bytes.length); input.set(tab.held); input.set(bytes, tab.held.length); tab.held = null; }
    const out = []; let i = 0;
    while (i < input.length) {
      if (input[i] === 0x1b) {
        let k = 0; while (k < 4 && i + k < input.length && input[i + k] === ED3[k]) k++;
        if (k === 4) { i += 4; continue; }
        if (i + k === input.length && k > 0) { tab.held = input.slice(i); break; }
      }
      out.push(input[i]); i++;
    }
    return out.length === input.length ? input : Uint8Array.from(out);
  }
  function atBottom(tab) { const b = tab.term && tab.term.buffer && tab.term.buffer.active; return !b || b.viewportY >= b.baseY; }
  // Seat problems caught before users report them: API error lines in agent tabs
  // become one diagnostics report per class per 5 minutes (class + seat + node + count, no
  // text) and one strip under the terminal. Read-only: the TUI is never touched.
  const ERRORS = [
    ['allowance', /(5-hour|5 hour|usage) limit (reached|exceeded)|limit reached\s*[∙·|]?\s*resets|You'?ve (hit|reached) your (usage )?limit|额度已用完/i],
    ['rate_limit', /API Error:?\s*429|rate[ _-]?limit(ed| exceeded)/i],
    ['overloaded', /overloaded(_error)?|API Error:?\s*529/i],
    ['auth_error', /API Error:?\s*401|authentication_error|invalid (api )?key/i],
    ['server_error', /API Error:?\s*5\d\d|internal server error|bad gateway|service unavailable/i],
  ];
  const errSent = new Map(); // class -> { at, count }
  function classify(text) { for (const [c, re] of ERRORS) if (re.test(text)) return c; return null; }
  // 0.3.43: a sign-in link printed in a seat opens in the local browser (its localhost callback port is
  // forwarded to the seat); a web app the seat serves on localhost:<port> gets a 预览 chip.
  function linkKind(u) {
    let x; try { x = new URL(u); } catch { return null; }
    const local = ['localhost', '127.0.0.1', '0.0.0.0'].includes(x.hostname);
    if (!local) {
      if (x.protocol !== 'https:') return null;
      const q = x.searchParams;
      return (/oauth|authori[sz]e|\/login|\/signin|\/device|\/auth\b/i.test(x.pathname) || q.has('redirect_uri') || q.has('redirect_url')) ? { auth: true } : null;
    }
    const p = Number(x.port);
    if (x.protocol !== 'http:' || !p || p < 1024 || /callback/i.test(x.pathname)) return null;
    return { port: p, path: x.pathname + x.search };
  }
  function scanLinks(tab, bytes) {
    tab.linkDec = tab.linkDec || new TextDecoder();
    const text = tab.linkDec.decode(bytes, { stream: true }).replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)/g, '').replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '');
    tab.linkBuf = ((tab.linkBuf || '') + text).slice(-8000);
    const re = /https?:\/\/[^\s"'<>\x00-\x1f]+(?=[\s"'<>\x00-\x1f])/g;
    let m, last = 0;
    while ((m = re.exec(tab.linkBuf))) {
      last = re.lastIndex;
      const u = m[0].replace(/[).,;:\]]+$/, '');
      tab.linkSeen = tab.linkSeen || new Set();
      if (tab.linkSeen.has(u)) continue; tab.linkSeen.add(u);
      const k = linkKind(u); if (!k || !tab.subId) continue;
      if (k.auth) {
        ow.invoke('seat_auth_open', { subId: tab.subId, url: u }).then(() => { if (window.convBar && window.convBar.toast) window.convBar.toast(t('auth.opened')); }).catch(e => { if (window.convBar && window.convBar.toast) window.convBar.toast(ow.message(e)); });
      } else previewChip(tab, k.port, k.path);
    }
    if (last) tab.linkBuf = tab.linkBuf.slice(last);
  }
  function previewChip(tab, port, path) {
    tab.previews = tab.previews || new Map();
    if (tab.previews.has(port)) return;
    if (!tab.prevBox) { tab.prevBox = document.createElement('div'); tab.prevBox.className = 'preview-chips'; if (getComputedStyle(tab.el).position === 'static') tab.el.style.position = 'relative'; tab.el.append(tab.prevBox); }
    const b = document.createElement('button'); b.type = 'button'; b.className = 'reply-chip preview-chip'; b.dataset.port = String(port);
    b.textContent = t('preview.chip', { p: port }); b.title = 'localhost:' + port + (path && path !== '/' ? path : '');
    b.addEventListener('click', () => ow.invoke('seat_preview', { subId: tab.subId, port, path: path || '/' }).then(lp => { b.dataset.local = String(lp); }).catch(e => { if (window.convBar && window.convBar.toast) window.convBar.toast(t('preview.fail') + (e ? ' · ' + ow.message(e) : '')); }));
    tab.previews.set(port, b); tab.prevBox.append(b);
  }

  function watchErrors(tab, bytes) {
    // Cheap pre-check on the raw bytes before decoding anything.
    let hit = false;
    for (let i = 0; i + 2 < bytes.length; i++) { const b = bytes[i]; if ((b === 0x72 && bytes[i + 1] === 0x72) || (b === 0x69 && bytes[i + 1] === 0x6d) || (b === 0x6c && bytes[i + 1] === 0x6f) || b === 0xe9) { hit = true; break; } }
    if (!hit) return;
    tab.errDec = tab.errDec || new TextDecoder();
    const text = tab.errDec.decode(bytes, { stream: true }).replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '');
    const cls = classify(text); if (!cls) return;
    const now = Date.now(), seen = errSent.get(cls) || { at: 0, count: 0 };
    seen.count++;
    if (now - seen.at >= 5 * 60000) {
      seen.at = now;
      ow.invoke('seat_error_report', { class: cls, subId: tab.subId, node: tab.nodeHost || null, agent: tab.kind, count: seen.count }).catch(() => {});
      seen.count = 0;
    }
    errSent.set(cls, seen);
    if (window.owSeatAlert) window.owSeatAlert(cls, tab.subId);
  }
  window.owClassifyAgentError = classify;
  // Output watchdog (0.3.18): a tab whose first screen does not arrive gets a redraw nudge
  // (resize → SIGWINCH) after 8 s, and once more after 5 s is reopened on its own connection.
  function armWatchdog(tab, gen) {
    clearTimeout(tab.watchdog);
    if (window.OW_TEST_NO_WATCHDOG) return; // unit-test harness with accelerated timers
    tab.watchdog = setTimeout(() => {
      if (tab.gotData || tab.ended || tab.gen !== gen || !tab.id) return;
      const { cols, rows } = tab.term;
      ow.invoke('term_resize', { id: tab.id, cols: Math.max(20, cols - 1), rows }).catch(() => {});
      setTimeout(() => { if (tab.id) ow.invoke('term_resize', { id: tab.id, cols, rows }).catch(() => {}); }, 150);
      ow.invoke('ui_log', { msg: 'terminal watchdog: no output after 8 s, redraw nudge' }).catch(() => {});
      // A slow first screen is reported (phases only; the app log lines go with it, scrubbed).
      ow.invoke('tab_slow_report', { kind: tab.kind, waitMs: tab.waitMs || 0, openMs: tab.openMs || 0, fresh: !!tab.freshTried }).catch(() => {});
      tab.watchdog = setTimeout(() => {
        if (tab.gotData || tab.ended || tab.gen !== gen || tab.freshTried) return;
        tab.freshTried = true;
        ow.invoke('ui_log', { msg: 'terminal watchdog: still no output, reopening on a fresh connection' }).catch(() => {});
        const old = tab.id; tab.id = null;
        if (old) closeOnce(old);
        start(tab, tab.resumeId || '', true);
      }, 5000);
    }, 8000);
  }
  // At most once per frame (output arrives in many small chunks).
  function updateBottom(tab) {
    if (!tab.down || tab.bottomQueued) return;
    tab.bottomQueued = true;
    const run = () => { tab.bottomQueued = false; if (tab.down) tab.down.hidden = atBottom(tab); };
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run); else run();
  }
  // IME commit shown at once (xterm hides the composition on compositionend; the agent's echo
  // comes one network round trip later). A light overlay only, removed on the next output.
  function dropGhost(tab) { if (tab.ghost) { tab.ghost.remove(); tab.ghost = null; } clearTimeout(tab.ghostTimer); }
  // 0.3.41 P0: one node holder per conversation + model + permission: a reopen (app restart, reconnect)
  // re-attaches to the running agent; a model / permission switch starts a new one (resumed).
  function holderId(tab) {
    if (!tab.session || tab.kind === 'shell') return null;
    const sig = String(tab.model || '') + '|' + String(tab.perm || '') + '|' + String(tab.effort || '') + '|' + String(store.get('holderGen.' + tab.session) || 0);
    let h = 5381; for (let i = 0; i < sig.length; i++) h = ((h * 33) ^ sig.charCodeAt(i)) >>> 0;
    return ('c-' + String(tab.session).replace(/[^A-Za-z0-9]/g, '-')).slice(0, 54) + '-' + h.toString(36);
  }
  function sendData(tab, data) {
    if (window.owInputDiag && window.owInputDiag.active()) window.owInputDiag.sent(data);
    tab.writes = (tab.writes || 0) + 1;
    if (tab.id && !tab.ended) ow.invoke('term_write', { id: tab.id, data }).catch(() => {});
  }
  // 0.3.63: while a sidebar menu or the inline rename is open, nothing moves the focus to a terminal
  // (output, tab switches, paste or chip events used to, and the rename input closed itself on that blur).
  function focusTerm(tab) {
    if (window.sessionsView && window.sessionsView.holding && window.sessionsView.holding()) return;
    if (tab && tab.term && tab.term.focus) tab.term.focus();
  }
  function flushIme(tab) { const q = tab.imeQueue; if (!q || !q.length) return; tab.imeQueue = []; sendData(tab, q.join('')); }
  // Cell size in CSS px and the cursor cell in the visible rows (null while scrolled away from it).
  function cellSize(tab) { try { const c = tab.term._core._renderService.dimensions.css.cell; return c && c.width > 0 && c.height > 0 ? c : null; } catch { return null; } }
  function cursorCell(tab) {
    const term = tab.term, b = term.buffer && term.buffer.active; if (!b) return null;
    const y = b.cursorY + (b.baseY || 0) - (b.viewportY || 0);
    if (y < 0 || y >= term.rows) return null;
    return { x: Math.min(b.cursorX, term.cols - 1), y, cols: term.cols, rows: term.rows };
  }
  function wireIme(tab) {
    const term = tab.term, ta = term.textarea; if (!ta || !ta.addEventListener) return;
    // 0.3.61 (macOS Pinyin): ime-input.js owns all text that comes from an input method (see the
    // notes there). xterm keeps drawing the composition; it no longer sends anything of it: its
    // compositionend send (read back from the textarea), its keyCode-229 textarea diff and its input
    // handler are replaced. xterm 5.5.0 is pinned (scripts/vendor.cjs); ui-test/terminal-ime checks
    // these names against the bundle.
    const core = term._core || null, helper = core && core._compositionHelper;
    // 0.3.63: 「输入诊断」 (opt-in, 2 min): event types and timings only, never the characters.
    for (const type of ['keydown', 'keyup', 'keypress', 'compositionstart', 'compositionupdate', 'compositionend', 'beforeinput', 'input', 'paste', 'focus', 'blur'])
      ta.addEventListener(type, ev => { if (window.owInputDiag && window.owInputDiag.active()) window.owInputDiag.event(ev, tab.kind); }, true);
    if (window.owIme) {
      tab.ime = window.owIme.create({
        send: text => { if (typeof term.input === 'function') term.input(text, true); else { sendData(tab, text); tab.ime.typed(text); } },
        cursor: () => cursorCell(tab),
        width: s => core.unicodeService.getStringCellWidth(s)
      });
      if (helper && typeof helper.compositionend === 'function' && core && typeof core._inputEvent === 'function') {
        helper.compositionend = function () {
          if (this._compositionView && this._compositionView.classList) this._compositionView.classList.remove('active');
          this._isComposing = false; this._isSendingComposition = false;
        };
        core._inputEvent = ev => {
          if (!tab.ime.input(ev, !!core._keyPressHandled)) return false;
          core._unprocessedDeadKey = false; tab.imeRescued = (tab.imeRescued || 0) + 1;
          if (typeof core.cancel === 'function') core.cancel(ev);
          return true;
        };
        tab.imeOwned = true;
      }
    }
    // 0.3.24 (Windows Pinyin report): while composing, xterm moves its helper textarea and the
    // composition view to wherever the CLI's cursor is at that moment - the agent redraws its
    // footer, so the OS candidate window jumped on every key. Both stay pinned to one cell until the
    // composition ends; no keystroke reaches the agent before the commit.
    // 0.3.61: that cell is the cursor plus the text typed but not echoed yet (in cells, CJK = 2), not
    // wherever the helper textarea happened to be: typing fast, the next composition started on top
    // of the character just committed.
    let lock = null, mo = null;
    const pin = () => {
      if (!lock) return;
      for (const [node, pos] of lock) {
        if (!node || !node.style) continue;
        // 0.3.41 (the first character's composition did not show): before xterm has placed the helper
        // textarea (new tab, first key after focus or a reattach) its position is empty; pinning to that
        // threw the view and the candidate window to the corner. The first real placement becomes the pin.
        if (!pos.left && !pos.top) { if (node.style.left || node.style.top) { pos.left = node.style.left; pos.top = node.style.top; } continue; }
        if (node.style.left !== pos.left || node.style.top !== pos.top) { node.style.left = pos.left; node.style.top = pos.top; }
      }
    };
    ta.addEventListener('compositionstart', () => {
      tab.composing = true; tab.imeHeld = 0;
      const at = tab.ime ? tab.ime.compositionStart() : null, cell = cellSize(tab);
      const view = tab.el.querySelector && tab.el.querySelector('.composition-view');
      if (tab.noPin) return; // e2e control run only
      const pos = at && cell ? { left: at.x * cell.width + 'px', top: at.y * cell.height + 'px' } : { left: ta.style.left, top: ta.style.top };
      tab.imeAnchor = at && cell ? { x: at.x, y: at.y, left: pos.left, top: pos.top } : null;
      lock = [[ta, { ...pos }]];
      if (view) lock.push([view, { ...pos }]);
      if (typeof MutationObserver === 'function') { mo = new MutationObserver(pin); for (const [node] of lock) mo.observe(node, { attributes: true, attributeFilter: ['style'] }); }
      pin();
    });
    const unpin = () => { tab.compEndAt = Date.now(); tab.composing = false; lock = null; if (mo) { mo.disconnect(); mo = null; } flushIme(tab); };
    ta.addEventListener('blur', () => { if (tab.ime) tab.ime.blur(); unpin(); });
    ta.addEventListener('compositionend', e => {
      unpin();
      const p = tab.perf; if (p) p.compEndAt = perfNow();
      const text = String(e.data || ''); tab.lastCommit = text;
      // The commit goes to the agent here, once (xterm's own send is off, see above).
      const shown = tab.ime ? tab.ime.compositionEnd(text, !!tab.imeOwned, e.timeStamp) : (text ? { text, x: null, y: null } : null);
      if (!shown || !shown.text) return;
      dropGhost(tab);
      const g = document.createElement('div'); g.className = 'ime-ghost'; g.textContent = shown.text;
      const view = tab.el.querySelector && tab.el.querySelector('.composition-view'), cell = cellSize(tab);
      // Over the text typed but not echoed yet, from the cell where it starts (never over earlier text).
      if (cell && shown.x != null) {
        g.style.left = shown.x * cell.width + 'px'; g.style.top = shown.y * cell.height + 'px'; g.style.height = g.style.lineHeight = cell.height + 'px';
        g.style.fontSize = (term.options && term.options.fontSize ? term.options.fontSize : 13) + 'px'; g.style.fontFamily = (term.options && term.options.fontFamily) || '';
      } else if (view && view.style) { g.style.left = view.style.left; g.style.top = view.style.top; g.style.height = view.style.height; g.style.lineHeight = view.style.lineHeight; g.style.fontSize = view.style.fontSize; g.style.fontFamily = view.style.fontFamily; }
      const screen = tab.el.querySelector && tab.el.querySelector('.xterm-screen');
      (screen || tab.el).append(g); tab.ghost = g;
      tab.ghostTimer = setTimeout(() => dropGhost(tab), 1500);
    });
  }
  function viewInfo() {
    const tab = current; if (!tab || !tab.term.buffer) return null;
    const b = tab.term.buffer.active, lines = [];
    for (let i = b.viewportY; i < b.viewportY + tab.term.rows; i++) { const l = b.getLine(i); if (l) lines.push(l.translateToString(true)); }
    return { viewportY: b.viewportY, baseY: b.baseY, length: b.length, text: lines.join('\n'), bottomShown: !!(tab.down && !tab.down.hidden) };
  }

  // ---------------------------------------------------------------- perf, phase 0 (measure only)
  // One record per terminal session (schema v1 agreed with the centre and the speed work):
  // open.total_ms = click -> first output byte, echo = single keystroke -> next output
  // (at most 1 sample/s, not while pasting), outcome, drop. SSH split timings and RTT
  // come from the native side (term-open-timing / term-rtt events) when available.
  const perfNow = () => (typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now());
  const pct = (a, p) => { if (!a.length) return null; const b = a.slice().sort((x, y) => x - y); return Math.round(b[Math.min(b.length - 1, Math.floor(p * (b.length - 1) + 0.5))]); };
  const timing = new Map(), rtt = new Map();
  function syncing() { try { return !!(window.syncView && window.syncView.list().some(f => f.status && (f.status.state === 'syncing' || f.status.state === 'connecting'))); } catch { return false; } }
  function perfRecord(tab, reason) {
    if (!tab.perf || tab.perf.sent) return null;
    const p = tab.perf; p.sent = true;
    const tm = p.timing || (tab.id && timing.get(tab.id)) || {}, rt = (tab.id && rtt.get(tab.id)) || null;
    const echo = a => ({ p50_ms: pct(a, 0.5), p95_ms: pct(a, 0.95), n: a.length });
    return { v: 1, ts: Date.now(), transport: tm.transport || null, route: tm.route || null, reused: tm.reused ?? null, node_id: tab.nodeHost || null, seat_ref: tab.subId,
      open: { link_ms: tm.link_ms ?? null, dns_ms: tm.dns_ms ?? null, tcp_ms: tm.tcp_ms ?? null, kex_ms: tm.kex_ms ?? null, auth_ms: tm.auth_ms ?? null, chan_ms: tm.chan_ms ?? null, first_byte_ms: p.firstByte ?? null, total_ms: p.firstByte ?? null },
      rtt: rt ? { p50_ms: rt.p50_ms, p95_ms: rt.p95_ms, n: rt.n } : null,
      echo: echo(p.echo), echo_syncing: echo(p.echoSync), ime: echo(p.ime), ime_send: echo(p.imeSend), ime_dup: p.imeDup || 0,
      outcome: { ok: !p.err, err: p.err || null, attempt: p.attempt || 1 },
      drop: { count: reason === 'drop' ? 1 : 0, alive_s: p.openedAt ? Math.round((Date.now() - p.openedAt) / 1000) : 0, reason: reason === 'drop' ? (p.exitReason || 'eof') : reason === 'user' ? 'user' : null } };
  }
  function perfDone(tab, reason) {
    const r = perfRecord(tab, reason); if (r && window.owPerf) window.owPerf.push(r);
    // A session that ended without ever showing output: one client_log with the phases (0.3.19).
    if (r && r.open && r.open.first_byte_ms == null && tab.kind !== 'shell') ow.invoke('tab_slow_report', { kind: tab.kind, waitMs: tab.waitMs || 0, openMs: tab.openMs || 0, fresh: !!tab.freshTried }).catch(() => {});
  }
  function errClass(e) { const c = String((e && (e.code || e.message)) || '').toLowerCase(); return /dns/.test(c) ? 'dns' : /timeout/.test(c) ? 'timeout' : /host/.test(c) ? 'hostkey' : /auth|denied|key/.test(c) ? 'auth' : /pty|channel/.test(c) ? 'channel' : /connect|tcp|refused/.test(c) ? 'tcp' : 'other'; }

  function isLive(tab) { return tabs.includes(tab) && !tab.ended && Boolean(tab.id); }
  function isVisible(tab) { return current === tab && subId === tab.subId && !tab.el.hidden; }
  // The agent name always leads (never cut); terminals are marked as such.
  function labelFor(tab) {
    const m = tab.session && window.sessionsView && window.sessionsView.meta ? window.sessionsView.meta(tab.session) : null;
    if (m) return m.title;
    const nodeName = nodeNameFor ? nodeNameFor(tab.subId) : tab.nodeName;
    const lead = tab.kind === 'shell' ? '⌨ ' + t('term.tabShell') : (tab.kind === 'claude' ? 'Claude' : 'Codex');
    const model = tab.model ? (window.owPrettyModel ? window.owPrettyModel(tab.model) : String(tab.model).replace(/^(codex|openai|claude)\//i, '')) : '';
    return [lead, model, nodeName].filter(Boolean).join(' · ');
  }
  function leadFor(tab) {
    const m = tab.session && window.sessionsView && window.sessionsView.meta ? window.sessionsView.meta(tab.session) : null;
    if (m) return m.title;
    return tab.kind === 'shell' ? '⌨ ' + t('term.tabShell') : (tab.kind === 'claude' ? 'Claude' : 'Codex');
  }
  function colorOf(tab) { const m = tab.session && window.sessionsView && window.sessionsView.meta ? window.sessionsView.meta(tab.session) : null; return m ? m.color : -1; }
  function subFor(tab) { const m = tab.session && window.sessionsView && window.sessionsView.meta ? window.sessionsView.meta(tab.session) : null; return m ? m.sub : ''; }

  function localPasteKey(event) {
    const key = String(event.key || '').toLowerCase();
    return !event.altKey && ((key === 'v' && (event.ctrlKey || event.metaKey)) ||
      (key === 'insert' && event.shiftKey && !event.ctrlKey && !event.metaKey));
  }

  // CLI image-paste chords (Codex: Ctrl+V on every platform, Ctrl+Alt+V on
  // Windows/WSL; macOS Ctrl+V is not a browser paste). These would ask the
  // remote CLI to read its own headless X11 clipboard ("clipboard unavailable"),
  // so they never reach the terminal: the local clipboard is read here instead
  // and an image goes through the same upload as a normal paste.
  function isMac() {
    const n = (typeof navigator !== 'undefined' && navigator) || {};
    return /Mac|iPhone|iPad/.test(String((n.userAgentData && n.userAgentData.platform) || n.platform || ''));
  }
  function cliPasteKey(event) {
    const key = String(event.key || '').toLowerCase(), code = String(event.code || '');
    if (!(key === 'v' || code === 'KeyV' || key === '√') || !event.ctrlKey || event.metaKey) return false;
    return event.altKey || isMac();
  }
  async function readClipboardInto(tab) {
    const clip = typeof navigator !== 'undefined' && navigator.clipboard;
    try {
      if (clip && clip.read) {
        for (const item of await clip.read()) {
          const type = (item.types || []).find(x => /^image\//.test(x));
          if (type) {
            const blob = await item.getType(type);
            const file = blob.type ? blob : new Blob([blob], { type });
            tab.pasteQueue = tab.pasteQueue.then(() => pasteImage(tab, file));
            return;
          }
        }
      }
      const text = clip && clip.readText ? await clip.readText() : '';
      if (text && isLive(tab)) tab.term.paste(text);
    } catch (e) {
      if (isLive(tab) && isVisible(tab)) setHint(t('term.pasteKey'), 'error');
    }
  }

  // 0.3.19: pasted / dropped images show in a small tray above the terminal input: a thumbnail
  // (click = larger preview, hover = name and size), progress while uploading, a red mark and
  // 重试 when it failed, × to remove (also deletes the inserted path when nothing was typed
  // after it). Claude still gets the path; the tray clears when the message is sent (Enter).
  function fmtSize(n) { return n >= 1048576 ? (n / 1048576).toFixed(1) + ' MB' : Math.max(1, Math.round(n / 1024)) + ' KB'; }
  function trayOf(tab) {
    if (!tab.tray) { tab.tray = document.createElement('div'); tab.tray.className = 'attach-tray'; tab.tray.hidden = true; const r = inputRow(); (r || tab.el).append(tab.tray); }
    return tab.tray;
  }
  function renderTray(tab) {
    const box = trayOf(tab); box.textContent = '';
    const list = tab.attach || [];
    box.hidden = !list.length;
    setTimeout(syncInputRow, 0);
    list.forEach((a, i) => {
      const it = document.createElement('div'); it.className = 'attach ' + a.state; it.title = a.name + ' · ' + fmtSize(a.size);
      const img = document.createElement('img'); img.alt = a.name; if (a.url) img.src = a.url;
      img.addEventListener('click', () => previewImage(a));
      const name = document.createElement('span'); name.className = 'attach-name'; name.textContent = t('term.imageN', { n: i + 1 });
      const x = document.createElement('button'); x.type = 'button'; x.className = 'attach-x'; x.textContent = '×'; x.setAttribute('aria-label', t('common.remove'));
      x.addEventListener('click', () => removeAttach(tab, a));
      it.append(img, name, x);
      if (a.state === 'up') { const bar = document.createElement('span'); bar.className = 'attach-up'; bar.textContent = t('term.uploadingShort'); it.append(bar); }
      if (a.state === 'fail') {
        const r = document.createElement('button'); r.type = 'button'; r.className = 'attach-retry'; r.textContent = t('common.retry');
        r.addEventListener('click', () => { tab.pasteQueue = tab.pasteQueue.then(() => uploadAttach(tab, a)); });
        it.append(r);
      }
      box.append(it);
    });
  }
  function previewImage(a) {
    if (!a.url) return;
    const o = document.createElement('div'); o.className = 'attach-preview'; o.setAttribute('role', 'dialog');
    const img = document.createElement('img'); img.src = a.url; img.alt = a.name;
    const cap = document.createElement('p'); cap.textContent = a.name + ' · ' + fmtSize(a.size);
    o.append(img, cap);
    const close = () => { o.remove(); document.removeEventListener('keydown', esc, true); };
    const esc = e => { if (e.key === 'Escape') close(); };
    o.addEventListener('click', close); document.addEventListener('keydown', esc, true);
    document.body.append(o);
  }
  function removeAttach(tab, a) {
    // The inserted path goes too, but only while it is the last thing on the line.
    if (a.path && tab.lastInsert === a && isLive(tab)) ow.invoke('term_write', { id: tab.id, data: '\x7f'.repeat(a.path.length + 1) }).catch(() => {});
    if (tab.lastInsert === a) tab.lastInsert = null;
    tab.attach = (tab.attach || []).filter(x => x !== a);
    try { if (a.url) URL.revokeObjectURL(a.url); } catch {}
    renderTray(tab);
    // 0.3.62: removing a chip gives the keyboard back to the terminal.
    if (tab.ime && tab.ime.reset) tab.ime.reset();
    if (isVisible(tab) && tab.term && tab.term.focus) focusTerm(tab);
  }
  function clearTray(tab) {
    for (const a of tab.attach || []) { try { if (a.url) URL.revokeObjectURL(a.url); } catch {} }
    tab.attach = []; tab.lastInsert = null; renderTray(tab);
  }
  async function uploadAttach(tab, a) {
    if (!isLive(tab)) return;
    a.state = 'up'; renderTray(tab);
    try {
      const data = await blobToBase64(a.file);
      if (!isLive(tab)) return;
      const path = await ow.invoke('paste_image', { subId: tab.subId, data, mime: a.file.type, conv: tab.session || null });
      if (!isLive(tab)) return;
      await ow.invoke('term_write', { id: tab.id, data: path + ' ' });
      a.path = path; a.state = 'ok'; tab.lastInsert = a;
      if (tab.ime && tab.ime.reset) tab.ime.reset();
      if (isVisible(tab)) { setHint(''); focusTerm(tab); }
    } catch (e) { a.state = 'fail'; if (isLive(tab) && isVisible(tab)) setHint(ow.message(e), 'error'); }
    renderTray(tab);
  }
  // A dropped file goes into the conversation's folder (its node copy) or the workspace, and its relative
  // path is typed (quoted when needed); the agent's working directory is that folder.
  async function dropFile(tab, file) {
    if (!isLive(tab)) return;
    const d = { name: file.name || 'file', state: 'up' }; tab.lastDrop = d;
    try {
      const data = await blobToBase64(file);
      if (!isLive(tab)) return;
      // 0.3.58 local-first: a chat with a folder: into the folder's node copy (it syncs back into the local
      // folder); a chat without a folder: into its own scratch folder on the node (never ~/workspace).
      const sc = scratchOf(tab);
      if (sc) {
        const at = await ow.invoke('drop_file', { subId: tab.subId, conv: sc, name: d.name, data });
        if (isLive(tab)) await ow.invoke('term_write', { id: tab.id, data: './' + String(at).split('/').pop() + ' ' });
        d.state = 'ok'; if (isVisible(tab)) { setHint(''); focusTerm(tab); }
        return;
      }
      const saved = await ow.invoke('files_upload_bytes', { subId: tab.subId, dir: '', name: d.name, data, projectId: tab.projectId || null });
      const name = String(saved || d.name);
      const path = /^[\w.@+-]+$/.test(name) ? './' + name : "'" + name.replace(/'/g, "'\\''") + "'";
      if (isLive(tab)) await ow.invoke('term_write', { id: tab.id, data: path + ' ' });
      d.state = 'ok';
      if (isVisible(tab)) { setHint(''); focusTerm(tab); }
    } catch (e) { d.state = 'fail'; if (isLive(tab) && isVisible(tab)) setHint(ow.message(e), 'error'); }
  }
  async function pasteImage(tab, file) {
    if (!isLive(tab)) return;
    let url = ''; try { url = URL.createObjectURL(file); } catch {}
    const a = { file, url, name: file.name || 'image.' + String(file.type || 'image/png').split('/')[1], size: file.size || 0, state: 'up', path: '' };
    (tab.attach = tab.attach || []).push(a);
    await uploadAttach(tab, a);
  }

  function newline(tab) {
    if (!tab || !tab.id || tab.ended) return;
    const seq = tab.kind === 'claude' ? '\x1b\r' : tab.kind === 'codex' ? '\n' : '\r';
    if (tab.attach && tab.attach.length) tab.lastInsert = null;
    ow.invoke('term_write', { id: tab.id, data: seq }).catch(() => {});
  }
  // One-time line under the tab bar (0.3.22): never over the terminal; gone after 8 s or a click.
  function onceLine(text, sticky) {
    const host = $('terms'); if (!host || !host.parentNode) return;
    let n = document.getElementById('term-once');
    if (!n) { n = document.createElement('p'); n.id = 'term-once'; n.className = 'term-once'; host.parentNode.insertBefore(n, host); }
    n.textContent = text; n.hidden = false;
    const hide = () => { n.hidden = true; };
    n.onclick = hide; clearTimeout(n._t); if (!sticky) n._t = setTimeout(hide, 8000);
  }
  // ---- Suggested replies (0.3.20): up to 3 chips above the input, left, next to the image tray.
  // Sources: the agent's own dim ghost suggestion on the prompt line, and reply options in the
  // last answer (回「…」, (y/n), numbered options). Never while the agent shows its own menu or
  // permission prompt or is busy. Click types the text (no Enter); Shift+click sends it.
  const MENU_RE = /Do you want|Yes, and don['’]t ask again|esc to cancel|❯\s*\d+\.|│\s*❯/i;
  function suggestFrom(view) {
    const out = [], add = (text, title) => { text = String(text || '').trim(); if (text && text.length <= 120 && !out.some(x => x.text === text)) out.push({ text, title: title || text }); };
    if (view.menu) return [];
    // Claude Code's empty-prompt placeholder (Try "edit <filepath> to...") is not a suggestion.
    const placeholder = g => /^try\s+["“]/i.test(g) || /<[a-z_ -]+>/i.test(g);
    if (view.ghost && !placeholder(view.ghost)) add(view.ghost);
    const block = (view.lines || []).slice(-30).join('\n');
    for (const m of block.matchAll(/(?:回复?|reply|answer)\s*[「“"`]([^」”"`\n]{1,60})[」”"`]/gi)) add(m[1]);
    if (/\((?:y\/n|Y\/n|y\/N)\)|\[(?:y\/n|Y\/n|y\/N)\]/.test(block)) { add('y'); add('n'); }
    const tail = (view.lines || []).map(l => l.trimEnd()).filter(l => l.trim()).slice(-4);
    const nums = tail.every(l => /^\s*\d[.)]\s+.{2,80}$/.test(l)) ? [...tail.join('\n').matchAll(/^\s*(\d)[.)]\s+(.{2,80})$/gm)] : [];
    if (nums.length >= 2) for (const m of nums.slice(0, 3)) add(m[1], m[1] + '. ' + m[2].trim());
    return out.slice(0, 3);
  }
  function readView(tab) {
    const term = tab.term, b = term.buffer && term.buffer.active;
    if (!b || !b.getLine) return null;
    const y = b.baseY + b.cursorY, line = b.getLine(y);
    let ghost = '';
    if (line && line.getCell) {
      for (let x = b.cursorX; x < term.cols; x++) {
        const c = line.getCell(x); if (!c) break;
        if (c.getWidth && c.getWidth() === 0) continue; // the second cell of a wide character
        const dim = (c.isDim && c.isDim()) || (c.isFgPalette && c.isFgPalette() && [8, 240, 241, 242, 243, 244, 245, 246, 247, 248].includes(c.getFgColor()));
        const ch = c.getChars();
        if (dim && ch) ghost += ch; else if (ghost && ch && ch !== ' ') break; else if (ghost) ghost += ' ';
      }
    }
    // Only the latest answer: the lines between the previous prompt and this one.
    const lines = [];
    for (let i = y - 1; i >= Math.max(0, y - 40); i--) { const l = b.getLine(i); if (!l) continue; const tx = l.translateToString(true); if (/^\s*(?:│\s*)?[>›❯]\s/.test(tx)) break; lines.unshift(tx); }
    const bottom = [];
    for (let i = Math.max(0, b.baseY + term.rows - 12); i < b.baseY + term.rows; i++) { const l = b.getLine(i); if (l) bottom.push(l.translateToString(true)); }
    const bt = bottom.join('\n');
    return { ghost: ghost.trim(), lines, menu: MENU_RE.test(bt), busy: /esc to interrupt|[✻✽✶✳✢·]\s*\S+…|\(\d+s\s*·/i.test(bt) };
  }
  // The input row under the terminal (0.3.22): the image tray and the chips of the active tab.
  function inputRow() {
    let r = document.getElementById('input-row');
    const host = $('terms');
    if (!r && host && host.parentNode) { r = document.createElement('div'); r.id = 'input-row'; r.className = 'input-row'; host.parentNode.insertBefore(r, host.nextSibling); }
    return r;
  }
  function syncInputRow() {
    const r = inputRow(); if (!r) return;
    for (const tb of tabs) { const mine = tb === current; if (tb.tray) tb.tray.dataset.inactive = mine ? '' : '1'; if (tb.chips) tb.chips.dataset.inactive = mine ? '' : '1'; }
    r.hidden = false; // 0.3.24: the row is always there at a fixed height
  }
  function chipsOf(tab) {
    if (!tab.chips) { tab.chips = document.createElement('div'); tab.chips.className = 'reply-chips'; tab.chips.hidden = true; const r = inputRow(); (r || tab.el).append(tab.chips); }
    return tab.chips;
  }
  function hideChips(tab) { if (tab.chips && !tab.chips.hidden) { tab.chips.hidden = true; tab.chips.textContent = ''; syncInputRow(); } }
  function showChips(tab, list) {
    const box = chipsOf(tab); box.textContent = '';
    box.hidden = !list.length;
    syncInputRow();
    for (const x of list) {
      const b = document.createElement('button'); b.type = 'button'; b.className = 'reply-chip'; b.textContent = x.text; b.title = x.title + ' · ' + t('chips.hint');
      b.dataset.chip = x.text;
      b.addEventListener('click', e => {
        if (!tab.id || tab.ended) return;
        hideChips(tab);
        if (tab.term.paste) tab.term.paste(x.text); else ow.invoke('term_write', { id: tab.id, data: x.text }).catch(() => {});
        if (e && e.shiftKey) setTimeout(() => ow.invoke('term_write', { id: tab.id, data: '\r' }).catch(() => {}), 30);
        focusTerm(tab);
      });
      box.append(b);
    }
  }
  // 0.3.23 (Windows report): the agent redraws its footer/spinner many times a second. Chips are
  // recomputed only after output has been quiet for 800 ms and only change when the suggestions
  // themselves change - never hidden and re-shown on each redraw (that made the bottom flicker,
  // and an appearing/disappearing row resized the terminal, which redrew it again).
  function scheduleChips(tab) {
    if (tab.kind === 'shell' || window.OW_TEST_NO_WATCHDOG) return;
    clearTimeout(tab.chipTimer);
    tab.chipTimer = setTimeout(() => {
      if (tab.ended || tab.composing) return;
      const v = readView(tab); if (!v) return;
      if (/open in another app|already open in another/i.test(v.text || '')) { showLocked(tab); return; }
      if (v.busy) return; // streaming / spinner: keep the current chips as they are
      const list = suggestFrom(v), sig = JSON.stringify(list.map(x => x.text));
      if (sig === tab.chipSig) return; // same suggestions: leave the row as it is
      tab.chipSig = sig;
      if (!list.length) { hideChips(tab); return; }
      showChips(tab, list);
    }, 1500);
  }


  // 0.3.19: the open conversations of each subscription are remembered (session ids, the active
  // one last-focused) once that subscription's earlier tabs were restored (window.owTabsReady).
  // 0.3.47: folders that joined a conversation (/add-dir) are remembered with it, so the folder
  // panel and the chip still show them after reopening the panel or restarting the app.
  function joinedFor(session) {
    if (!session) return [];
    try { const v = JSON.parse(store.get('joined.' + session) || '[]'); return Array.isArray(v) ? v.filter(x => typeof x === 'string').slice(0, 16) : []; } catch { return []; }
  }
  function saveJoined() {
    for (const x of tabs) if (x.session && x.addedDirs && x.addedDirs.length) store.set('joined.' + x.session, JSON.stringify(x.addedDirs.slice(0, 16)));
  }
  function saveTabs() {
    saveJoined();
    const ready = window.owTabsReady || {};
    for (const id of Object.keys(ready)) {
      const live = tabs.filter(x => x.subId === id && !x.ended && x.session);
      const active = current && current.subId === id && current.session ? current.session : null;
      store.set('tabs.' + id, JSON.stringify({ ids: live.map(x => x.session).slice(0, 8), active }));
    }
  }
  function render() {
    // 0.3.44: never rebuild the tab bar under an open rename editor (sessions-view re-renders when it closes).
    if (window.sessionsView && window.sessionsView.renaming && window.sessionsView.renaming() && document.querySelector('#term-tabs .conv-rename-input')) return;
    saveTabs();
    syncInputRow();
    const bar = $('term-tabs'), host = $('terms');
    bar.textContent = '';
    const mine = tabs.filter(x => sameNode(x.subId, subId));
    for (const tab of mine) {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'term-tab' + (tab.ended ? ' ended' : '') + (tab.reconnecting && !tab.ended ? ' reconnecting' : '');
      b.setAttribute('role', 'tab'); b.setAttribute('aria-selected', String(tab === current));
      const label = document.createElement('span'); label.className = 'term-label'; label.title = [labelFor(tab), subFor(tab)].filter(Boolean).join('\n');
      const lead = document.createElement('strong'); lead.textContent = leadFor(tab);
      const rest = document.createElement('span'); rest.className = 'term-rest'; rest.textContent = labelFor(tab).slice(leadFor(tab).length) + (tab.ended ? ' · ' + t('term.ended') : '') + (tab.reconnecting && !tab.ended ? ' · ' + t('term.reconnecting') : '');
      // 0.3.33: the conversation type icon (the sidebar's) leads the tab.
      if (window.sessionsView && window.sessionsView.kindIcon) label.append(window.sessionsView.kindIcon(tab.kind));
      label.append(lead, rest);
      b.className += tab.kind === 'shell' ? ' shell' : ' agent';
      if (colorOf(tab) >= 0) b.className += ' c' + colorOf(tab);
      const x = document.createElement('span'); x.className = 'x'; x.textContent = '×'; x.title = t('term.closeTab'); x.setAttribute('role', 'button');
      x.addEventListener('click', e => { e.stopPropagation(); close(tab); });
      b.append(label);
      if (tab.ended && tab.kind !== 'shell') {
        // A Claude/Codex tab whose agent ended (e.g. failed to start): offer Retry.
        const r = document.createElement('span'); r.className = 'retry'; r.textContent = t('term.retry'); r.setAttribute('role', 'button');
        r.addEventListener('click', e => { e.stopPropagation(); retry(tab); });
        b.append(r);
      }
      b.append(x);
      b.addEventListener('click', () => select(tab));
      if (tab.session && window.sessionsView && window.sessionsView.editName) label.addEventListener('dblclick', e => { e.stopPropagation(); e.preventDefault(); window.sessionsView.editName(tab.session, b); });
      bar.append(b);
    }
    // ＋ at the end of the node's tabs: new conversation on this node (Claude / Codex / 终端).
    if (onAdd && subId) {
      const add = document.createElement('span'); add.className = 'tab-add-wrap';
      const ab = document.createElement('button'); ab.type = 'button'; ab.className = 'tab-add' + (mine.length ? '' : ' wide'); ab.textContent = mine.length ? '＋' : '＋ ' + t('sessions.new'); ab.title = t('sessions.add'); ab.setAttribute('aria-label', t('sessions.add'));
      ab.addEventListener('click', e => { e.stopPropagation(); onAdd(add, subId); });
      add.append(ab); bar.append(add);
    }
    for (const tab of tabs) { const was = tab.el.hidden; tab.el.hidden = tab !== current; if (was && !tab.el.hidden) settle(tab); }
    $('terms-empty').hidden = mine.length > 0;
    if (current) refit();
    onChange();
  }

  function select(tab) {
    // A tab of another seat on the same node: that seat becomes the current one (app hook).
    if (tab.subId !== subId) { subId = tab.subId; if (onSeat) onSeat(tab.subId); }
    tab.lastActive = Date.now(); current = tab; render(); focusTerm(tab);
    notify(tab, 'select'); // 0.3.38: the sidebar marks the active conversation
  }
  // Level 1 of the top bar: nodes with open tabs (the seat of their latest tab, and a count).
  function nodesWithTabs() {
    const out = new Map();
    for (const t2 of tabs) {
      if (t2.ended) continue;
      const k = nodeKeyFor(t2.subId), n = out.get(k) || { key: k, subId: t2.subId, count: 0, at: 0 };
      n.count++; if ((t2.lastActive || 0) >= n.at) { n.at = t2.lastActive || 0; n.subId = t2.subId; }
      out.set(k, n);
    }
    return [...out.values()];
  }
  // Ctrl/⌘+1..9: the n-th tab of the current node.
  function selectIndex(i) { const mine = tabs.filter(x => sameNode(x.subId, subId)); const tab = mine[i]; if (tab) select(tab); return !!tab; }

  function close(tab) {
    perfDone(tab, tab.ended ? null : 'user');
    // A closed conversation's holder ends: a later reopen gets a NEW holder (never the dying one).
    if (tab.session) store.set('holderGen.' + tab.session, String(Number(store.get('holderGen.' + tab.session) || 0) + 1));
    if (tab.id && !tab.ended) closeOnce(tab.id);
    tab.ended = true;
    tab.term.dispose(); tab.el.remove();
    if (tab.tray && tab.tray.remove) tab.tray.remove(); if (tab.chips && tab.chips.remove) tab.chips.remove();
    tabs.splice(tabs.indexOf(tab), 1);
    if (current === tab) current = tabs.filter(x => sameNode(x.subId, subId)).slice(-1)[0] || null;
    render();
    // 0.3.19: the session list follows (no longer 进行中).
    notify(tab, 'close');
    // 0.3.46: the node copy of a local-first folder stays while the app is open, so the next
    // conversation on the folder reuses it (no new upload). It goes on 移除, at quit and on the next connect.
  }
  // 0.3.46 P0: how each agent takes a folder picked inside a running conversation. The
  // conversation continues (same tab, same session, history kept); nothing here names an agent in the UI.
  //   input:  the running agent adds the folder itself (a command typed into its prompt; no restart).
  //   resume: the agent restarts in the folder, resuming the same session.
  const AGENTS = {
    // confirm: pressed only when the agent's own question (confirmRe) is on screen, within 8 s.
    claude: { addDir: { via: 'input', text: p => '/add-dir ' + p, confirm: '\r', confirmRe: /(?:^|\n)\s*(?:[❯>›]\s*)?1\.\s*Yes\b/ } },
    codex: { addDir: { via: 'resume' } },
    shell: { addDir: { via: 'resume' } },
  };
  const agentInfo = kind => AGENTS[kind] || { addDir: { via: 'resume' } };
  const quoteArg = p => /[\s"'\\]/.test(p) ? '"' + String(p).replace(/(["\\])/g, '\\$1') + '"' : p;
  // Waits until the folder exists on the node (its first sync), up to 30 min; tells the user once.
  async function folderOnNode(tab, id, label, say) {
    const sv = window.syncView, find = () => sv.list().find(x => x.id === id);
    // A local-first copy is usable as soon as it runs (files keep arriving, small ones first).
    const ok = f => !!(f && f.status && (f.status.lastSyncedAt || f.mode === 'live')) || (f && f.mode === 'cloud');
    let told = false;
    for (let i = 0; i < 1800 && tabs.includes(tab); i++) {
      const f = find(); if (!f) return null;
      if (ok(f)) return f;
      if (!told) { told = true; say(t('conv.addSyncing', { p: label })); }
      await new Promise(r => setTimeout(r, window.OW_TEST_NO_WATCHDOG ? 50 : 1000));
    }
    return null;
  }
  // Adds a folder (id; null = the whole workspace at `wsPath`) to the running conversation in `tab`.
  // Returns 'added' | 'resumed' | 'failed'.
  async function addDir(tab, id, label, wsPath, say) {
    if (!tabs.includes(tab)) return 'failed';
    say = say || (() => {});
    const how = agentInfo(tab.kind).addDir;
    if (how.via === 'input' && tab.id && !tab.ended) {
      let path = wsPath;
      if (id) { const f = await folderOnNode(tab, id, label, say); if (!f) return 'failed'; path = f.remotePath; }
      if (!path) return 'failed';
      if (id && !(tab.addedDirs || []).includes(id)) tab.addedDirs = (tab.addedDirs || []).concat([id]);
      // Never over a running answer, an open menu or something the user typed and has not sent.
      const sleep = ms => new Promise(r => setTimeout(r, ms));
      const idle = () => { const v = readView(tab); return !!v && !v.busy && !v.menu && !(tab.pendingInput || '').trim() && Date.now() - (tab.lastOutput || 0) > 1200; };
      let toldTyping = false;
      for (let i = 0; !idle(); i++) {
        if (!tabs.includes(tab) || !tab.id || tab.ended || i > 3600) return 'failed';
        if (!toldTyping && (tab.pendingInput || '').trim()) { toldTyping = true; say(t('conv.addAfterTyping', { p: label })); }
        await sleep(500);
      }
      const screen = () => { const b = tab.term.buffer && tab.term.buffer.active; if (!b) return ''; const out = []; const y = b.baseY + b.cursorY; for (let i = Math.max(0, y - 14); i <= y + 2; i++) { const l = b.getLine(i); if (l) out.push(l.translateToString(true)); } return out.join('\n'); };
      const before = screen();
      // The text and the Enter go separately: a TUI agent reads one burst as a paste (Enter = new line).
      await ow.invoke('term_write', { id: tab.id, data: how.text(quoteArg(path)) });
      await sleep(window.OW_TEST_NO_WATCHDOG ? 100 : 400);
      if (tab.id) await ow.invoke('term_write', { id: tab.id, data: '\r' });
      tab.lastAddDir = 'sent';
      if (how.confirm && how.confirmRe) {
        for (let i = 0; i < 32; i++) {
          await sleep(250);
          const s = screen();
          if (s !== before && how.confirmRe.test(s)) { if (tab.id) await ow.invoke('term_write', { id: tab.id, data: how.confirm }); tab.lastAddDir = 'confirmed'; break; }
        }
      }
      ow.invoke('ui_log', { msg: 'folder added to a running conversation (input)' }).catch(() => {});
      return 'added';
    }
    // Restart in the folder, resuming the same session.
    const r = (tab.session ? await resumeFor(tab.session) : '') || '';
    const old = tab.id;
    const prev = tab.projectId;
    tab.projectId = id || null; tab.ended = false;
    const box = tab.el && tab.el.querySelector && tab.el.querySelector('.term-ended'); if (box && box.remove) box.remove();
    tab.term.write(RESET_MODES + '\r\n\x1b[2m[OpenWises] ' + t('term.movedTo', { p: label || t('conv.workspace') }) + '\x1b[0m\r\n');
    const pending = start(tab, r, true);
    if (old) closeOnce(old);
    await pending;
    render();
    ow.invoke('ui_log', { msg: 'folder added to a running conversation (resume ' + (r ? 'same session' : 'none') + ')' }).catch(() => {});
    return 'resumed';
  }
  // The session list removed or archived a conversation: its tab closes too.
  function closeSession(id) { const tab = tabs.find(x => x.session === id); if (!tab) return false; close(tab); return true; }

  function retry(tab) {
    const { kind, nodeName, model, projectId, session, resumeId, perm, addedDirs, subId: tabSub } = tab;
    close(tab);
    return open(kind, nodeName, model, projectId, {
      session: session || null,
      resume: resumeId || '',
      perm: perm || '',
      addedDirs: Array.isArray(addedDirs) ? addedDirs.slice() : null,
      subId: tabSub || subId,
    });
  }

  // ------------------------------------------------------------ copy (0.3.15)
  // Agents (Claude Code) turn on mouse reporting, so a plain drag would go to the agent and
  // never select. Here a drag always selects, copying never sends ^C by accident, and
  // copied text has no padding spaces at line ends (soft-wrapped lines are already joined
  // by xterm's getSelection()).
  const store = { get(k) { try { return localStorage.getItem('ow.' + k); } catch { return null; } }, set(k, v) { try { localStorage.setItem('ow.' + k, v); } catch {} } };
  function cleanCopy(text) { return String(text || '').replace(/\r\n?/g, '\n').split('\n').map(l => l.replace(/[ \t ]+$/, '')).join('\n').replace(/\n+$/, ''); }
  async function copyText(text, tab) {
    const s = cleanCopy(text); if (!s) return false;
    window.__owLastCopy = s;
    // The OS clipboard first (WebView2 can refuse the web API silently); the web API only as a fallback.
    let ok = false;
    try { await ow.invoke('clip_write', { text: s }); ok = true; } catch {}
    if (!ok) { try { if (navigator.clipboard && navigator.clipboard.writeText) { await navigator.clipboard.writeText(s); ok = true; } } catch {} }
    if (!ok) { try { const ta = document.createElement('textarea'); ta.value = s; ta.style.position = 'fixed'; ta.style.opacity = '0'; document.body.append(ta); ta.select(); ok = document.execCommand('copy'); ta.remove(); } catch {} }
    if (tab) copiedToast(tab, ok, () => copyText(text, tab));
    if (tab) focusTerm(tab);
    return ok;
  }
  // 「已复制」 only after the copy really happened; otherwise 「复制失败 · 重试」.
  function copiedToast(tab, ok, retry) {
    let n = tab.el.querySelector && tab.el.querySelector('.term-copied');
    if (!n) { n = document.createElement('div'); n.className = 'term-copied'; tab.el.append(n); }
    n.textContent = ''; n.classList && n.classList.toggle('bad', !ok);
    if (ok) n.textContent = t('term.copied');
    else { const b = document.createElement('button'); b.type = 'button'; b.className = 'go-action'; b.textContent = t('term.retry'); b.addEventListener('click', () => { n.hidden = true; retry(); }); n.append(t('term.copyFailed') + ' · ', b); }
    n.hidden = false;
    clearTimeout(tab.copiedTimer); tab.copiedTimer = setTimeout(() => { n.hidden = true; }, ok ? 1200 : 6000);
  }
  // The selection the user made (0.3.19): its text is kept, so a copy still gives what they saw
  // even if the agent's redraw (spinner, status line) cleared the highlight.
  function selectedText(tab) { return tab.term.hasSelection() ? tab.term.getSelection() : (tab.sel ? tab.sel.text : ''); }
  function copySelection(tab) { const s = selectedText(tab); return s ? copyText(s, tab) : Promise.resolve(false); }
  function screenText(tab) {
    const b = tab.term.buffer.active, out = [];
    for (let y = b.viewportY; y < b.viewportY + tab.term.rows; y++) {
      const line = b.getLine(y); if (!line) continue;
      if (line.isWrapped && out.length) out[out.length - 1] += line.translateToString(true); else out.push(line.translateToString(true));
    }
    return out.join('\n');
  }
  // Copy chords: Cmd+C (macOS); Ctrl+Shift+C everywhere else; Ctrl+C copies only when
  // text is selected (like Windows Terminal), otherwise it stays ^C for the agent.
  function copyChord(event, term) {
    const key = String(event.key || '').toLowerCase(), code = String(event.code || '');
    if (!(key === 'c' || code === 'KeyC') || event.altKey) return false;
    if (isMac()) return event.metaKey && !event.ctrlKey;
    if (!event.ctrlKey || event.metaKey) return false;
    return event.shiftKey || (typeof term.hasSelection === 'function' && term.hasSelection());
  }
  async function pasteInto(tab) {
    let text = '';
    try { text = await ow.invoke('clip_read'); } catch {}
    if (!text) { try { text = navigator.clipboard && navigator.clipboard.readText ? await navigator.clipboard.readText() : ''; } catch {} }
    if (text) tab.term.paste(text);
    focusTerm(tab);
  }
  let menuEl = null;
  function closeMenu() { if (menuEl) { menuEl.remove(); menuEl = null; } }
  function contextMenu(tab, x, y) {
    closeMenu();
    const m = document.createElement('div'); m.className = 'term-menu'; m.setAttribute('role', 'menu');
    const item = (key, fn, disabled) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = t(key); b.disabled = !!disabled; b.setAttribute('role', 'menuitem'); b.addEventListener('click', () => { closeMenu(); fn(); }); m.append(b); };
    item('term.copy', () => copySelection(tab), !selectedText(tab));
    item('term.paste', () => pasteInto(tab));
    item('term.selectAll', () => { tab.term.selectAll(); focusTerm(tab); });
    item('term.copyScreen', () => copyText(screenText(tab), tab));
    document.body.append(m);
    const r = m.getBoundingClientRect();
    m.style.left = Math.min(x, window.innerWidth - r.width - 6) + 'px'; m.style.top = Math.min(y, window.innerHeight - r.height - 6) + 'px';
    menuEl = m;
  }
  if (typeof document !== 'undefined' && document.addEventListener) {
    document.addEventListener('mousedown', e => { if (menuEl && !(e.target && e.target.closest && e.target.closest('.term-menu'))) closeMenu(); }, true);
    document.addEventListener('keydown', e => { if (e.key === 'Escape') closeMenu(); }, true);
  }
  function wireCopy(tab) {
    const { term, el } = tab;
    // A left-button drag selects even while the agent has mouse reporting on: the press
    // is re-sent as the "force selection" press (Shift; Option on macOS). The wheel and
    // keyboard still go to the agent.
    el.addEventListener('mousedown', e => {
      if (e.__owForced) return;
      if (e.button === 0) tab.sel = null; // the user's own click ends the kept selection
      const tracking = term.modes && term.modes.mouseTrackingMode && term.modes.mouseTrackingMode !== 'none';
      if (e.button === 2 && tracking) { e.stopImmediatePropagation(); return; } // right button: our menu, not the agent
      if (e.button !== 0 || !tracking || e.shiftKey || (isMac() && e.altKey)) return;
      if (e.target && e.target.closest && (e.target.closest('.term-bottom') || e.target.closest('.term-ended'))) return;
      e.stopImmediatePropagation(); e.preventDefault();
      term.clearSelection();
      const ev = new MouseEvent('mousedown', { bubbles: true, cancelable: true, composed: true, view: window, detail: e.detail || 1, screenX: e.screenX, screenY: e.screenY, clientX: e.clientX, clientY: e.clientY, button: 0, buttons: e.buttons || 1, ctrlKey: e.ctrlKey, metaKey: e.metaKey, shiftKey: !isMac(), altKey: isMac() });
      ev.__owForced = true;
      e.target.dispatchEvent(ev);
    }, true);
    el.addEventListener('contextmenu', e => { e.preventDefault(); e.stopImmediatePropagation(); contextMenu(tab, e.clientX, e.clientY); }, true);
    // The selection stays after mouse-up like iTerm / Terminal.app: only the user's own click,
    // key press or Esc ends it. When the agent's redraw clears it, the highlight is put back on
    // the same cells (and the text is kept for copying).
    const userEnds = () => { tab.sel = null; };
    el.addEventListener('keydown', e => { if (!['Shift', 'Control', 'Meta', 'Alt'].includes(e.key) && !copyChord(e, term)) userEnds(); }, true);
    // 0.3.38: no 选中即复制; copying follows the terminal conventions (copyChord).
    if (term.onSelectionChange) term.onSelectionChange(() => {
      if (term.hasSelection()) {
        const pos = term.getSelectionPosition ? term.getSelectionPosition() : null;
        tab.sel = { text: term.getSelection(), pos };
      } else if (tab.sel && tab.sel.pos && term.select && !tab.restoring) {
        const { start, end } = tab.sel.pos, len = (end.y - start.y) * term.cols + (end.x - start.x);
        tab.restoring = true;
        setTimeout(() => { try { if (tab.sel && !term.hasSelection() && len > 0) term.select(start.x, start.y, len); } catch {} tab.restoring = false; }, 0);
      }
    });
  }

  // 0.3.58 local-first: a conversation without a folder runs in its own scratch folder on the node.
  function scratchOf(tab) {
    if (tab.projectId || !tab.session || !window.sessionsView || !window.sessionsView.find) return null;
    const s = window.sessionsView.find(tab.session);
    return s && s.scratch ? s.id : null;
  }
  // 0.3.58 P0: a tab whose seat is gone or not connected moves to the live seat
  // on the same node (connected first), silently; null = no live seat there.
  let ensureSeat = null;
  async function open(kind, nodeName, model, projectId, opts = {}) {
    const tabSub = opts.subId || subId;
    if (!tabSub) { ow.invoke('ui_log', { msg: 'terminal not opened: no node selected' }).catch(() => {}); return; }
    const host = $('terms');
    const el = document.createElement('div'); el.className = 'term'; host.append(el);
    // Symbol fallback fonts loaded before the first draw (else a glyph stays a box until redraw).
    if (document.fonts && document.fonts.load) { try { await Promise.race([Promise.all(['"OW Sym2"', '"OW Sym1"'].map(f => document.fonts.load('13px ' + f, '\u23f5'))), new Promise(r => setTimeout(r, 800))]); } catch {} }
    const term = new window.Terminal({ fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--ow-mono'), fontSize: 13, cursorBlink: false, scrollback: 10000, theme: themeColors(), allowProposedApi: true, macOptionClickForcesSelection: true, rightClickSelectsWord: false });
    const fit = new window.FitAddon.FitAddon();
    term.loadAddon(fit); term.open(el);
    // 0.3.38: Unicode 11 widths (emoji and CJK take two cells, as the agent's own TUI counts them).
    try { if (window.Unicode11Addon) { term.loadAddon(new window.Unicode11Addon.Unicode11Addon()); term.unicode.activeVersion = '11'; } } catch {}
    setTimeout(() => fitCjk(term), 0);
    const useModel = kind === 'shell' ? '' : (model || '');
    // 0.3.19: a conversation saved in Claude's auto mode starts in 自动编辑 (auto mode is not offered here).
    if (kind === 'claude' && opts.perm === 'auto') { opts = Object.assign({}, opts, { perm: 'acceptEdits' }); if (window.convBar && window.convBar.toast) window.convBar.toast(t('perm.autoFallback')); }
    const tab = { key: Math.random().toString(36).slice(2), id: null, subId: tabSub, kind, nodeName, model: useModel, perm: kind === 'claude' ? (opts.perm || '') : '', projectId: projectId || null, local: !!(opts.local && kind === 'claude' && projectId), session: opts.session || null, addedDirs: Array.isArray(opts.addedDirs) ? opts.addedDirs.slice() : joinedFor(opts.session), term, fit, el, ended: false, pasteQueue: Promise.resolve(), nodeHost: opts.nodeHost || (nodeHostFor ? nodeHostFor(tabSub) : null), perf: { t0: perfNow(), echo: [], echoSync: [], ime: [], imeSend: [], imeDup: 0, attempt: opts.attempt || 1 } };
    // 0.3.61: an open the user already left (clicked another conversation) starts in the background.
    tabs.push(tab); if (!opts.focusOk || opts.focusOk()) current = tab; render();
    try { fit.fit(); } catch {}
    wireCopy(tab);
    wireIme(tab);
    // xterm must not encode Ctrl+V/Shift+Insert as terminal input: those bytes
    // ask the remote CLI to read its own (headless) X11 clipboard. Returning
    // false leaves the browser default intact, so its paste event below still
    // supplies the local image or xterm's ordinary text paste.
    term.attachCustomKeyEventHandler(event => {
      // 0.3.62 P0 (0.3.60 and 0.3.61): a composition can end without compositionend (an image paste
      // mid-composition in WebKit); the tab stayed "composing" and held every typed key in its queue for ever.
      // A key that says no composition is running ends that state and sends what was held.
      if (tab.composing && event.type === 'keydown' && event.isComposing === false && event.keyCode !== 229) {
        tab.composing = false; tab.compHealed = (tab.compHealed || 0) + 1; flushIme(tab);
        if (window.owInputDiag) window.owInputDiag.note('healed-composing');
        ow.invoke('ui_log', { msg: 'ime: a composition ended without compositionend; typing resumed' }).catch(() => {});
      }
      if (tab.ime) {
        const v = tab.ime.key(event);
        // 0.3.63 input diagnostics: which owner took the key (ime / commit-key swallowed / pass), never the key itself.
        if (event.type === 'keydown' && window.owInputDiag && window.owInputDiag.active()) window.owInputDiag.note('verdict-' + v);
        // The input method owns the key: xterm neither encodes it nor diffs its textarea (0.3.61); the
        // text arrives with compositionend or an insertText input (ime-input.js). Without the
        // takeover (unexpected xterm build) xterm keeps handling it as before.
        if (v === 'ime') return !tab.imeOwned;
        // 0.3.39 / 0.3.61: macOS WebKit can deliver the key that committed a composition (Enter, Space,
        // a candidate number) as a plain key just after compositionend: it must not also reach the
        // agent (a stray space, a submitted half line, a digit).
        if (v === 'commit-key') { if (event.preventDefault) event.preventDefault(); return false; }
      } else {
        if (event.isComposing || event.keyCode === 229) return true;
        if (event.key === 'Enter' && tab.compEndAt && Date.now() - tab.compEndAt < 40) { if (event.preventDefault) event.preventDefault(); return false; }
      }
      // App shortcuts never reach the shell (see app.js shortcutOf).
      if (window.owShortcut && window.owShortcut(event)) return false;
      // Shift+PageUp/PageDown page through the history (never sent to the agent).
      if (event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && (event.key === 'PageUp' || event.key === 'PageDown')) {
        if (event.type === 'keydown') { term.scrollPages(event.key === 'PageUp' ? -1 : 1); updateBottom(tab); }
        return false;
      }
      if (copyChord(event, term)) {
        // 0.3.38: Ctrl+C with a selection (Windows / Linux) copies and clears it, as in Windows
        // Terminal; ⌘C and Ctrl+Shift+C keep it.
        if (event.type === 'keydown') { const clear = !isMac() && event.ctrlKey && !event.shiftKey; copySelection(tab).then(() => { if (clear) { tab.sel = null; term.clearSelection(); } }).catch(() => {}); }
        if (event.preventDefault) event.preventDefault();
        return false;
      }
      // Shift+Enter: a new line in the agent's prompt, Enter still sends (0.3.19). Claude Code
      // takes ESC+CR (its Option+Enter); Codex takes Ctrl+J (LF). Ctrl+J itself passes through.
      if (event.key === 'Enter' && event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey) {
        if (event.type === 'keydown') newline(tab);
        if (event.preventDefault) event.preventDefault();
        return false;
      }
      if (cliPasteKey(event)) {
        if (event.type === 'keydown') readClipboardInto(tab);
        return false;
      }
      return !localPasteKey(event);
    });
    el.addEventListener('paste', e => {
      // 0.3.62 P0: a paste ends any composition (WebKit may not send compositionend): typing goes on.
      if (tab.ime && tab.ime.reset) tab.ime.reset();
      if (tab.composing) { tab.composing = false; flushIme(tab); }
      // xterm's own composition state too: the marked text of an abandoned composition is not sent later.
      try { const h = term._core && term._core._compositionHelper; if (h) { h._isComposing = false; h._isSendingComposition = false; if (h._compositionView && h._compositionView.classList) h._compositionView.classList.remove('active'); } } catch {}
      const items = [...(e.clipboardData && e.clipboardData.items || [])];
      const img = items.find(i => i.kind === 'file' && /^image\//.test(i.type));
      if (!img) return;
      e.preventDefault(); e.stopImmediatePropagation();
      const file = img.getAsFile();
      if (file) tab.pasteQueue = tab.pasteQueue.then(() => pasteImage(tab, file));
    }, true);
    // Dropped image files: same tray and upload as a paste.
    el.addEventListener('dragover', e => { if (e.dataTransfer && [...(e.dataTransfer.items || [])].some(i => i.kind === 'file')) e.preventDefault(); });
    el.addEventListener('drop', e => {
      // 0.3.57: any dropped file (pdf, zip, …) is taken here; before, a non-image drop fell
      // through and the WebView opened the file in place of the app (the terminal vanished).
      const files = [...(e.dataTransfer && e.dataTransfer.files || [])];
      if (!files.length) return;
      e.preventDefault(); e.stopPropagation();
      for (const f of files) tab.pasteQueue = tab.pasteQueue.then(() => (/^image\//.test(f.type) ? pasteImage(tab, f) : dropFile(tab, f)));
    });
    // 「回到底部」 while reading earlier output.
    const down = document.createElement('button'); down.type = 'button'; down.className = 'term-bottom small'; down.textContent = t('term.toBottom'); down.hidden = true;
    down.addEventListener('click', () => { term.scrollToBottom(); updateBottom(tab); focusTerm({ term }); });
    el.append(down); tab.down = down;
    if (term.onScroll) term.onScroll(() => updateBottom(tab));
    // The scrollbar drag and the wheel move the viewport without onScroll: watch them too.
    const later = () => setTimeout(() => updateBottom(tab), 0);
    el.addEventListener('wheel', later, { passive: true });
    const vp = el.querySelector && el.querySelector('.xterm-viewport');
    if (vp && vp.addEventListener) vp.addEventListener('scroll', later, { passive: true });
    term.onData(data => {
      // 0.3.61: what was typed and not echoed yet (where the next composition goes).
      if (tab.ime) tab.ime.typed(data);
      // 0.3.46: what the user typed and has not sent yet (a folder is never added over it).
      if (data[0] !== '\x1b' || data.length > 8) for (const ch of data) {
        if (ch === '\r' || ch === '\n' || ch === '\x03' || ch === '\x15') tab.pendingInput = '';
        else if (ch === '\x7f' || ch === '\b') tab.pendingInput = (tab.pendingInput || '').slice(0, -1);
        else if (ch >= ' ') tab.pendingInput = ((tab.pendingInput || '') + ch).slice(-200);
      }
      tab.lastDataAt = Date.now(); tab.dataLen = (tab.dataLen || 0) + data.length; tab.dataTail = ((tab.dataTail || '') + data).slice(-512);
      const p = tab.perf, now = perfNow();
      // One printable keystroke (not a paste), at most one sample per second, ≤ 200 per session.
      if (p && data.length === 1 && data >= ' ' && data !== '\x7f' && !p.echoAt && now - (p.lastEcho || 0) > 1000 && p.echo.length + p.echoSync.length < 200) { p.echoAt = now; p.lastEcho = now; p.echoSyncing = syncing(); }
      // IME commits (a printable phrase, not a paste): echo time, compositionend→send, duplicates.
      if (p && data.length >= 2 && data.length <= 64 && !/[\x00-\x1f\x7f]/.test(data)) {
        if (!p.imeAt && now - (p.lastIme || 0) > 1000 && p.ime.length < 200) { p.imeAt = now; p.lastIme = now; }
        if (p.compEndAt && now - p.compEndAt < 500) { if (p.imeSend.length < 200) p.imeSend.push(Math.round(now - p.compEndAt)); p.compEndAt = 0; }
        if (p.lastImeText === data && now - (p.lastImeSent || 0) < 80) p.imeDup++;
        p.lastImeText = data; p.lastImeSent = now;
      }
      if (tab.chips && !tab.chips.hidden) { clearTimeout(tab.chipTimer); hideChips(tab); tab.chipSig = ''; }
      // Typing after an inserted image path: × no longer deletes it; Enter sends and clears the tray.
      if (tab.attach && tab.attach.length) { if (/\r/.test(data)) clearTray(tab); else tab.lastInsert = null; }
      if (data.includes('\x1b[Z')) ow.invoke('ui_log', { msg: 'shift-tab sent to the agent' }).catch(() => {}); // debug builds only (ui_log)
      // Nothing goes to the agent mid-composition (xterm sends the commit just after compositionend;
      // a commit still in flight when the next composition starts is let through).
      // 0.3.39 (Mac P0 「总是切掉已经输入文字」): data that arrives mid-composition was DROPPED
      // here before (WebKit starts the next composition before xterm delivers the last commit). It
      // now waits and goes, in order, at the next compositionend: never sent mid-composition, never lost.
      if (tab.composing) { tab.imeHeld = (tab.imeHeld || 0) + 1; (tab.imeQueue = tab.imeQueue || []).push(data); return; }
      sendData(tab, data);
    });
    term.onResize(() => { tab.resizes = (tab.resizes || 0) + 1; syncSize(tab); });
    if (typeof ResizeObserver === 'function') { let rt = null; new ResizeObserver(() => { clearTimeout(rt); rt = setTimeout(() => { if (!el.hidden && !tab.ended) { try { fit.fit(); } catch {} syncSize(tab); } }, 80); }).observe(el); }
    await start(tab, opts.resume || '');
    if (kind !== 'shell' && store.get('nlHint2') !== '1') { store.set('nlHint2', '1'); onceLine(t('term.onceHint')); }
  }

  // Starts (or restarts) the remote process of a tab. resume: continue the last
  // conversation of that agent in the same folder (model switch).
  // Opening a tab (0.3.19: hedged, never slow): 正在连接… with a seconds counter from the
  // first moment; term_open on the seat's connection; if it has not answered or shown output
  // within 3 s, ONE fresh plain-PTY connection starts in parallel and whichever shows output
  // first is kept (the other closes). Nothing after 10 s: 「终端没有打开 · 重试」. One hedge per
  // open, never loops; 重试 starts again on a fresh connection.
  // 0.3.37 (#56, ≈1 s per SSH round trip: connect → kex → auth → session → pty took ≈10 s and the
  // old 10 s give-up closed it right after the pty): never give up or hedge while a connection is
  // still being set up. Setup gets 30 s; once the session is open (term_open answered) the first
  // output gets 15 s more; 45 s at most. A parallel fresh connection only when the open one is
  // silent for 3 s, or the setup itself takes over 15 s.
  const HEDGE_MS = 3000, GIVE_UP_MS = 10000, SETUP_MS = 30000, OPENED_GRACE_MS = 15000, HEDGE_SETUP_MS = 15000, HARD_MS = 45000;
  // 0.3.67 P0 (7,109-file folder): a conversation NEVER waits for a sync. It starts at once in the folder's node
  // copy; files keep arriving in the background and the folder chip shows 已上传 n/N. Only a copy that has no
  // status at all yet (it is being started this second) gets a few seconds, never a gate.
  const COPY_START_MS = 5000;
  function firstSyncPending(tab) {
    if (!tab.projectId || !window.syncView || !window.syncView.list) return null;
    const f = window.syncView.list().find(x => x.id === tab.projectId), st = (f && f.status) || null;
    if (f && (f.mode === 'sync' || f.mode === 'live') && !st) return { state: 'connecting' };
    return null;
  }
  function waitFirstSync(tab, resume, fresh) {
    // The latest request wins (a model switch while waiting resumes with the new model).
    tab.syncStartArgs = [resume, fresh];
    if (tab.waitingSync) return; tab.waitingSync = true; render();
    const t0 = Date.now();
    const tick = () => {
      if (!tabs.includes(tab)) return;
      const st = firstSyncPending(tab);
      if (!st || Date.now() - t0 > COPY_START_MS) { tab.waitingSync = false; tab.term.write('\r\x1b[2K'); const [r, f] = tab.syncStartArgs || [resume, fresh]; start(tab, r, f); return; }
      const pr = st.progress || null;
      void pr; setTimeout(tick, 500);
    };
    tick();
  }
  // 0.3.40 (本地文件夹也可以工作): the node only sees a folder through live sync, so a
  // local-only folder opened in a tab is switched to live sync silently (no prompt, no refusal).
  async function ensureSynced(tab) {
    if (!tab.projectId || !window.syncView || !window.syncView.list) return true;
    const f = window.syncView.list().find(x => x.id === tab.projectId);
    // 0.3.45 (local-first): a local folder stays on this computer; this conversation gets a
    // private temporary copy on the node (synced both ways), deleted when the last tab using it closes.
    if (f && f.mode === 'live') {
      if (f.status && f.status.state !== 'stopped' && f.status.state !== 'offline') return true;
      try { const r = await window.syncView.liveStart(tab.subId, f.id); if (r && window.syncView.put) window.syncView.put(r); tab.justSynced = true; return true; }
      catch { tabNotice(tab, t('folder.syncFailed'), t('term.retry'), () => { start(tab, '', true); }); return false; }
    }
    if (f && f.mode === 'sync' && (!f.status || f.status.state === 'stopped' || f.status.state === 'offline')) {
      ow.invoke('sync_now', { id: f.id }).then(v => { if (v && window.syncView && window.syncView.put) window.syncView.put(v); }).catch(() => {});
    }
    if (!f || f.mode !== 'local') return true;
    // A home folder or a volume root is never switched to sync: one line, a way to pick another folder.
    if (window.owFolderRules && window.owFolderRules.isHomeOrRoot(f.localPath)) {
      tabNotice(tab, t('folder.homeRefused'), t('folder.pickOther'), () => { if (window.convBar) window.convBar.togglePop(true); });
      ow.invoke('ui_log', { msg: 'project: home/root folder not synced for a tab' }).catch(() => {});
      return false;
    }
    try {
      const r = await window.syncView.liveStart(tab.subId, f.id); if (r && window.syncView.put) window.syncView.put(r);
      tab.justSynced = true;
      ow.invoke('ui_log', { msg: 'project: local-only folder opened local-first for a tab' }).catch(() => {});
      return true;
    } catch {
      tabNotice(tab, t('folder.syncFailed'), t('term.retry'), () => { start(tab, '', true); });
      return false;
    }
  }
  // One line over a tab that cannot start, with one action (shown once; replaced, never stacked).
  function tabNotice(tab, text, label, fn) {
    tab.ended = true; tab.id = null;
    const old = tab.el && tab.el.querySelector && tab.el.querySelector('.term-ended'); if (old && old.remove) old.remove();
    if (!tab.el) return;
    const box = document.createElement('div'); box.className = 'term-ended term-notice';
    const p = document.createElement('p'); p.textContent = text;
    const b = document.createElement('button'); b.type = 'button'; b.className = 'primary'; b.textContent = label;
    b.addEventListener('click', () => { if (box.remove) box.remove(); tab.ended = false; render(); fn(); });
    box.append(p, b); tab.el.append(box); render();
  }
  // 0.3.68 「本机运行（不传文件）」: the agent runs on this computer in the local folder; no file
  // goes to the node (no sync, no first-sync wait); only model calls use the seat.
  function localNotice(tab) {
    if (!tab.local || store.get('localNotice1') === '1') return;
    store.set('localNotice1', '1'); onceLine(t('run.notice'), true); // stays until clicked
  }
  // Claude Code missing on this computer: one line, one button (install into the app's own folder).
  function localInstall(tab, resume) {
    tabNotice(tab, t('run.missing'), t('run.install'), async () => {
      tab.term.write('\r\x1b[2K\x1b[2m' + t('run.installing', { p: 0 }) + '\x1b[0m');
      try {
        await ow.invoke('local_agent_install', { onProgress: ow.channel(m => { if (m && m.total) tab.term.write('\r\x1b[2K\x1b[2m' + t('run.installing', { p: Math.floor(m.done * 100 / m.total) }) + '\x1b[0m'); }) });
        tab.term.write('\r\x1b[2K'); ow.invoke('ui_log', { msg: 'local agent: installed' }).catch(() => {});
        start(tab, resume, true);
      } catch (e) { tab.term.write('\r\x1b[2K'); tabNotice(tab, ow.message(e), t('term.retry'), () => localInstall(tab, resume)); }
    });
  }
  async function start(tab, resume, fresh) {
    if (!tab.local) {
      if (!(await ensureSynced(tab))) return;
      if (firstSyncPending(tab)) { waitFirstSync(tab, resume, fresh); return; }
    } else localNotice(tab);
    const gen = (tab.gen || 0) + 1; tab.gen = gen;
    const testMode = !!window.OW_TEST_NO_WATCHDOG;
    const race = { winner: null, ids: {}, done: false, model: tab.model || '', perm: tab.perm || '' };
    tab.race = race;
    tab.gotData = false;
    const onMsg = (src, msg) => {
      if (tab.gen !== gen) return; // output of a replaced process
      if (race.winner && src !== race.winner) return; // the slower path of a hedged open
      if (msg.type === 'data') {
        if (!race.winner) win(src);
        if (!tab.gotData) { tab.gotData = true; clearTimeout(tab.watchdog); }
        const p = tab.perf, now = perfNow();
        if (p && p.firstByte == null) { p.firstByte = Math.round(now - p.t0); p.openedAt = Date.now(); }
        if (p && p.echoAt) { const d = now - p.echoAt; p.echoAt = 0; if (d < 2000) (p.echoSyncing ? p.echoSync : p.echo).push(Math.round(d)); }
        if (p && p.imeAt) { const d = now - p.imeAt; p.imeAt = 0; if (d < 3000) p.ime.push(Math.round(d)); }
        if (tab.ghost) dropGhost(tab);
        const bytes = b64ToBytes(msg.data);
        tab.lastOutput = Date.now(); tab.term.write(keepHistory(tab, bytes), () => { if (tab.ime) tab.ime.output(); }); updateBottom(tab);
        try { scanLinks(tab, bytes); } catch {}
        if (tab.kind !== 'shell') { watchErrors(tab, bytes); scheduleChips(tab); }
      }
      else if (msg.type === 'timing') { if (tab.perf) tab.perf.timing = msg; } // native SSH split timings (speed work)
      // Node terminal holder (node 1.0.15): the tab survives a dropped connection and re-attaches.
      else if (msg.type === 'state') { const r = msg.state === 'reconnecting'; if (!!tab.reconnecting !== r) { tab.reconnecting = r; render(); } }
      else if (msg.type === 'exit') {
        // Before any output, an exit of one path of a hedged open is not the tab's end.
        if (!race.winner && Object.keys(race.ids).length + (race.pending || 0) > 1) { delete race.ids[src]; race.pending = Math.max(0, (race.pending || 0) - 1); return; }
        stopCounter();
        // An exit nobody asked for (agent or connection ended) counts as a drop.
        if (tab.perf && !tab.perf.sent) perfDone(tab, msg.code === 0 ? null : 'drop');
        tab.term.write(RESET_MODES); tab.ended = true;
        // 0.3.39: a conversation whose connection dropped (no exit code / a signal) comes
        // back by itself, resumed, without 重试; a real agent exit still shows 已结束.
        if (tab.kind !== 'shell' && (msg.code == null || msg.code < 0) && (tab.autoReattach || 0) < 1) {
          tab.autoReattach = (tab.autoReattach || 0) + 1;
          ow.invoke('ui_log', { msg: 'tab: connection dropped; reattaching by itself' }).catch(() => {});
          setTimeout(async () => { if (!tabs.includes(tab) || !tab.ended) return; const r = (tab.session ? await resumeFor(tab.session) : '') || ''; tab.ended = false; render(); start(tab, r, true); }, 2000);
          render(); return;
        }
        if (tab.kind !== 'shell') showEnded(tab, msg.code);
        render(); notify(tab, 'exit');
      }
    };
    // 正在连接… N 秒, until the first output.
    const t0 = Date.now();
    let counter = null;
    // The step on the way: 连接节点 until a session is open, then 打开会话 (no output yet).
    // 0.3.38: the progress line is an overlay in the UI font, outside the terminal grid (CJK
    // text in the grid had gaps); it goes with the first output.
    const drawCounter = () => {
      if (tab.gotData || tab.gen !== gen || !tab.el) return;
      let o = tab.el.querySelector && tab.el.querySelector('.term-connecting');
      if (!o) { o = document.createElement('div'); o.className = 'term-connecting'; o.setAttribute('role', 'status'); tab.el.append(o); }
      o.textContent = t('ws.connecting') + ' · ' + t(race.opened && Object.keys(race.opened).length ? 'ws.step.session' : 'ws.step.node') + ' · ' + t('ws.elapsed', { n: Math.floor((Date.now() - t0) / 1000) });
    };
    const stopCounter = () => { if (counter) { clearInterval(counter); counter = null; } const o = tab.el && tab.el.querySelector && tab.el.querySelector('.term-connecting'); if (o && o.remove) o.remove(); };
    drawCounter(); if (!testMode) counter = setInterval(drawCounter, 1000);
    function win(src) {
      tab.lastErrText = '';
      tab.hadOutput = true; tab.autoRetried = 0; tab.autoReattach = 0;
      race.winner = src; if (race.wake) race.wake(race.ids[src] || 'won'); stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
      for (const [k, id] of Object.entries(race.ids)) if (k !== src && id) closeOnce(id);
      if (race.ids[src]) { tab.id = race.ids[src]; settle(tab); }
      if (tab.pendingPick) { const pp = tab.pendingPick; tab.pendingPick = null; setTimeout(() => { if (pp.model !== undefined && pp.model !== race.model) switchModel(pp.model, pp.label, tab); if (pp.perm !== undefined && pp.perm !== race.perm) switchPerm(pp.perm, pp.label, tab); }, 0); }
      ow.invoke('ui_log', { msg: 'tab: first output via ' + (src === 'b' ? 'the parallel fresh connection' : 'the seat connection') + ' after ' + (Date.now() - t0) + ' ms' }).catch(() => {});
      if (!race.started) { race.started = true; tab.resumeId = resume || ''; notify(tab, 'start'); if (isVisible(tab)) focusTerm(tab); render(); }
    }
    const args = isFresh => ({ scratch: scratchOf(tab), subId: tab.subId, kind: tab.kind, model: tab.model || null, projectId: tab.projectId, cols: tab.term.cols, rows: tab.term.rows, onEvent: ow.channel(m => onMsg(isFresh === 'b' ? 'b' : 'a', m)), resume: resume || null, permission: tab.kind === 'claude' && tab.perm && tab.perm !== 'default' ? tab.perm : null, mcpConfig: tab.kind === 'claude' && tab.desk ? tab.desk : null, deskConv: tab.kind === 'claude' && !tab.desk && (tab.session || tab.key) ? (tab.session || tab.key) : null, holder: holderId(tab), effort: (tab.effort || (document.getElementById('term-effort') && document.getElementById('term-effort').value) || null), ...(isFresh ? { fresh: true } : {}), ...(tab.local ? { local: true } : {}) });
    const soft = c => !c || c === 'timeout' || c === 'pty' || c === 'failed' || c === 'network';
    const openPath = src => {
      race.pending = (race.pending || 0) + 1;
      const fr = src === 'b' || fresh;
      return ow.invoke('term_open', args(src === 'b' ? 'b' : (fresh ? true : false)))
        .then(id => {
          race.pending--;
          if (tab.gen !== gen || (race.winner && race.winner !== src) || !tabs.includes(tab)) { if (id) closeOnce(id); return null; }
          race.ids[src] = id;
          race.opened = race.opened || {}; race.opened[src] = Date.now();
          if (!race.winner) { if (!tab.id) tab.id = id; } else if (race.winner === src) tab.id = id;
          if (!tab.openMs) tab.openMs = Date.now() - t0;
          return id;
        }, e => {
          race.pending--;
          race.errs = (race.errs || []).concat([e]);
          ow.invoke('ui_log', { msg: 'term_open(' + src + ') failed: ' + (e && (e.code || e.message || e)) }).catch(() => {});
          if (race.winner || race.done || tab.gen !== gen) return null;
          if (!race.pending && !Object.keys(race.ids).length) {
            if (e && e.code === 'local_agent_missing' && tab.local) {
              race.done = true; stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
              localInstall(tab, resume); return null;
            }
            // 0.3.55 P0: stale saved model no longer in gateway catalog -> fall back to node default once.
            if (e && e.code === 'model' && tab.model && !tab.modelFallbackTried) {
              tab.modelFallbackTried = true; tab.model = '';
              race.done = true; stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
              ow.invoke('ui_log', { msg: 'tab: saved model rejected by node; falling back to node default' }).catch(() => {});
              // 0.3.68: said once, never silent (the picker follows the tab and shows the node default).
              if (window.convBar && window.convBar.toast) window.convBar.toast(t('term.modelRefused'));
              notify(tab, 'model');
              start(tab, resume, fresh);
              return null;
            }
            // 0.3.55 P0: live folder engine stopped/unstarted -> start it and retry once.
            if (e && e.code === 'project_live' && tab.projectId && !tab.liveRestartTried && window.syncView && window.syncView.liveStart) {
              tab.liveRestartTried = true;
              race.done = true; stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
              window.syncView.liveStart(tab.subId, tab.projectId)
                .then(r => { if (r && window.syncView.put) window.syncView.put(r); start(tab, resume, fresh); })
                .catch(() => fail(e));
              return null;
            }
            // 0.3.58 P0: not connected (a revoked seat, or the seat's connection not up yet): rebind to the node's
            // live seat and connect it, then open again once; never print 「请先连接…」 for that.
            if (e && e.code === 'not_connected' && !tab.seatFixTried && ensureSeat) {
              tab.seatFixTried = true;
              race.done = true; stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
              const old = tab.subId;
              ensureSeat(old, tab.kind, tab.session).then(id => {
                if (!tabs.includes(tab)) return;
                if (!id) { race.done = false; fail(e); return; }
                tab.subId = id;
                ow.invoke('ui_log', { msg: 'tab: seat ' + (id === old ? 'reconnected' : 'rebound to the live seat on this node') }).catch(() => {});
                // 0.3.60: the tab's folders (its own and joined ones) run their node copies through the live seat.
                if (id !== old && window.syncView && window.syncView.liveStart) for (const fid of [tab.projectId, ...(tab.addedDirs || [])].filter(Boolean)) window.syncView.liveStart(id, fid).catch(() => {});
                start(tab, id === old ? resume : '', fresh);
              }, () => { race.done = false; fail(e); });
              return null;
            }
            // Transient pool error on path a: hedge immediately on a fresh connection instead of idling 10 s.
            if (!race.hedged && !fresh && !testMode && !tab.local && soft(e && e.code)) {
              race.hedged = true; tab.freshTried = true;
              ow.invoke('ui_log', { msg: 'tab: first open failed (' + ((e && e.code) || 'err') + '), hedging fresh connection' }).catch(() => {});
              openPath('b');
              return null;
            }
            // Non-retryable error (or both paths failed): surface the real error immediately instead of swallowing it as timeout.
            if (!testMode) fail(e);
          }
          return null;
        });
    };
    const fail = e => {
      if (race.done || tab.gen !== gen) return; race.done = true;
      stopCounter(); clearTimeout(race.hedgeTimer); clearTimeout(race.giveUpTimer);
      for (const id of Object.values(race.ids)) if (id) closeOnce(id);
      tab.gen = gen + 1; // late output of either path is ignored
      if (tab.perf) { tab.perf.err = errClass(e || { code: 'timeout' }); perfDone(tab, null); }
      ow.invoke('ui_log', { msg: 'tab: no output after ' + Math.round((Date.now() - t0) / 1000) + ' s' + (e && e.code ? ' (' + e.code + ')' : '') }).catch(() => {});
      ow.invoke('tab_slow_report', { kind: tab.kind, waitMs: tab.waitMs || 0, openMs: Date.now() - t0, fresh: !!race.hedged }).catch(() => {});
      if (!tabs.includes(tab)) return;
      // 0.3.57: the same error is written once (an automatic retry failing alike printed it twice).
      { const msg = e && e.message && e.code !== 'timeout' ? ow.message(e) : ''; tab.term.write('\r\x1b[2K' + (msg && msg !== tab.lastErrText ? msg + '\r\n' : '')); if (msg) tab.lastErrText = msg; }
      tab.ended = true; tab.id = null;
      // 0.3.39: a conversation in a folder whose first sync has not created the cloud folder yet
      // waits for it (quiet retries every 3 s, up to 3 min) instead of failing.
      const syncPending = (e && e.code === 'project_sync') || (race.errs || []).some(x => x && x.code === 'project_sync');
      if (syncPending && (tab.syncWaits || 0) < 600) {
        // 0.3.39: 「等待首次同步 n/N」 with progress instead of a connecting counter; opens once synced.
        tab.syncWaits = (tab.syncWaits || 0) + 1; tab.ended = true; tab.id = null; render();
        const folder = () => (window.syncView && window.syncView.list ? window.syncView.list().find(f => f.id === tab.projectId) : null);
        const tick = () => {
          if (!tabs.includes(tab) || !tab.ended) return;
          const f = folder(), st = (f && f.status) || {}, pr = st.progress || null;
          const line = pr && pr.total ? t('term.waitSync', { n: pr.done, m: pr.total }) : t('term.waitSyncShort');
          tab.term.write('\r\x1b[2K\x1b[2m' + line + '\x1b[0m');
          if (st.state === 'synced' || (tab.syncWaits || 0) % 10 === 0) { tab.ended = false; render(); start(tab, resume, true); return; }
          tab.syncWaits = (tab.syncWaits || 0) + 1; setTimeout(tick, 1000);
        };
        tick(); return;
      }
      // A refusal already seen on either path (e.g. it arrived after the 10 s give-up) is never retried.
      const retryable = soft(e && e.code) && !(race.errs || []).some(x => x && !soft(x.code));
      if (retryable && (tab.autoRetried || 0) < 1) { tab.autoRetried = (tab.autoRetried || 0) + 1; ow.invoke('ui_log', { msg: 'tab: reattaching by itself' }).catch(() => {}); setTimeout(() => { if (tabs.includes(tab) && tab.ended) { tab.ended = false; tab.freshTried = false; render(); start(tab, resume, true); } }, 2000); render(); return; }
      showOpenFailed(tab, resume); render();
    };
    try {
      // The seat must be connected first (0.3.18); the counter runs meanwhile.
      const tw = Date.now();
      if (window.owWaitReady) await window.owWaitReady(tab.subId);
      tab.waitMs = Date.now() - tw;
      if (tab.gen !== gen) return;
      const first = openPath('a');
      if (!testMode) {
        // Elapsed time counted in timer steps (not the wall clock), so the unit-test harness with
        // shortened timers sees the same sequence.
        const STEP = 500;
        let hT = HEDGE_MS, hOpenT = -1;
        const hedgeCheck = () => {
          if (race.winner || race.done || tab.gen !== gen || fresh || race.hedged || tab.local) return;
          const oa = race.opened && race.opened.a;
          if (oa && hOpenT < 0) hOpenT = 0;
          const pend = !oa && (race.pending || 0) > 0;
          // A pending open on the seat's READY shared connection is a stall (3 s); on one still being
          // set up (slow link) it is not: wait for the setup (15 s).
          if (pend && !race.poolAsked) { race.poolAsked = true; Promise.resolve(ow.invoke('term_pool_state', { subId: tab.subId })).then(st => { race.poolState = st; }).catch(() => {}); }
          const stalled = pend && race.poolState === 'ready' && hT >= HEDGE_MS + STEP;
          const silent = oa && hOpenT >= HEDGE_MS, slowSetup = pend && hT >= HEDGE_SETUP_MS;
          if (silent || slowSetup || stalled) {
            race.hedged = true; tab.freshTried = true;
            ow.invoke('ui_log', { msg: 'tab: ' + (silent ? 'session open but silent for 3 s' : stalled ? 'open stalled on a ready connection' : 'setup over 15 s') + ', opening a parallel fresh connection' }).catch(() => {});
            openPath('b'); return;
          }
          if (!oa && !(race.pending || 0)) return; // the open failed; nothing to hedge
          hT += STEP; if (hOpenT >= 0) hOpenT += STEP;
          race.hedgeTimer = setTimeout(hedgeCheck, STEP);
        };
        race.hedgeTimer = setTimeout(hedgeCheck, HEDGE_MS);
        let gT = GIVE_UP_MS, gOpenT = -1, gOpens = 0;
        const giveUpCheck = () => {
          if (race.winner || race.done || tab.gen !== gen) return;
          const busy = (race.pending || 0) > 0, opens = race.opened ? Object.keys(race.opened).length : 0;
          if (opens !== gOpens) { gOpens = opens; gOpenT = 0; }
          if (gT >= HARD_MS || (busy && !opens && gT >= SETUP_MS) || (!busy && opens && gOpenT >= OPENED_GRACE_MS) || (!busy && !opens && gT >= GIVE_UP_MS)) {
            ow.invoke('ui_log', { msg: 'tab: giving up after ' + Math.round(gT / 1000) + ' s (setup ' + (busy ? 'still running' : 'done') + ', opened ' + (opens ? Math.round(gOpenT / 1000) + ' s ago' : 'never') + ')' }).catch(() => {});
            fail((!opens && race.errs && race.errs[0]) || { code: 'timeout' }); return;
          }
          gT += STEP; if (gOpenT >= 0) gOpenT += STEP;
          race.giveUpTimer = setTimeout(giveUpCheck, STEP);
        };
        race.giveUpTimer = setTimeout(giveUpCheck, GIVE_UP_MS);
      }
      const id = await Promise.race([first, new Promise(r => { race.wake = r; })]);
      if (id === null && !race.winner && !race.pending && !Object.keys(race.ids).length) {
        if (testMode || (fresh && !race.done)) { const e = (race.errs || [])[0]; if (e) throw e; }
        return;
      }
      if (!race.started) { race.started = true; tab.resumeId = resume || ''; notify(tab, 'start'); if (isVisible(tab)) focusTerm(tab); }
    } catch (e) {
      stopCounter();
      if (tab.perf) { tab.perf.err = errClass(e); perfDone(tab, null); }
      ow.invoke('ui_log', { msg: 'term_open failed: ' + (e && (e.code || e.message || e)) }).catch(() => {});
      if (!tabs.includes(tab)) return;
      tab.term.write('\r\x1b[2K' + ow.message(e) + '\r\n'); tab.ended = true; render();
    }
  }
  // 「终端没有打开 · 重试」: one button, a fresh connection.
  function showOpenFailed(tab, resume) {
    if (!tab.el) return;
    const old = tab.el.querySelector && tab.el.querySelector('.term-ended'); if (old) old.remove();
    const box = document.createElement('div'); box.className = 'term-ended';
    const p = document.createElement('p'); p.textContent = t('term.openFailed');
    const b = document.createElement('button'); b.type = 'button'; b.className = 'primary'; b.textContent = t('term.retry');
    b.addEventListener('click', () => { box.remove(); tab.ended = false; tab.freshTried = false; render(); start(tab, resume, true); });
    box.append(p, b); tab.el.append(box);
  }

  // Model changed in the picker while this agent runs: restart it on the new
  // model, continuing the same conversation in the same folder.
  const BUSY_MS = 1500, CONFIRM_MS = 2000;
  async function switchModel(model, label, forTab) {
    const tab = forTab || current;
    if (!tab || tab.kind === 'shell' || (tab.model || '') === (model || '')) return false;
    if (tab.waitingSync) { tab.model = model || ''; notify(tab, 'model'); render(); return true; } // 0.3.39: used by the waiting start
    // 0.3.39: a start is in flight but has not attached yet: no second start; the pick is applied to it once it attaches.
    if (!tab.id && tab.race && !tab.race.winner && !tab.race.done) { tab.pendingPick = Object.assign(tab.pendingPick || {}, { model: model || '', label }); return true; }
    if (!tab.ended && tab.lastOutput && Date.now() - tab.lastOutput < BUSY_MS && !window.confirm(t('term.switchBusy'))) return false;
    const old = tab.id;
    const previous = tab.model;
    tab.model = model || ''; tab.ended = false;
    tab.term.write(RESET_MODES + '\r\n\x1b[2m[OpenWises] ' + t('term.switching', { m: label || t('term.defaultModel') }) + '\x1b[0m\r\n');
    render();
    // Start the new process first (its connection, launcher and agent start-up
    // overlap with the old one), then stop the old one; its output is ignored
    // from here on by the generation check in start().
    // Resume this tab's own conversation by its id (read now if not known yet).
    // No conversation yet (a fresh session) -> a plain start on the new model;
    // never --continue / --last blindly.
    const resume = (tab.session ? await resumeFor(tab.session) : '') || '';
    // The process live NOW is the one replaced (a start may have attached during the awaits above).
    const live = tab.id || old;
    const pending = start(tab, resume);
    if (live) closeOnce(live);
    await pending;
    // 0.3.39: the tab waits for its folder's first sync: the new model is kept and used when it
    // starts (reverting here lost the user's pick while 「等待首次同步」 showed).
    if (tab.waitingSync) { notify(tab, 'model'); render(); return true; }
    // Claim the switch only once the new process is running with that model:
    // it must still run a moment after start (a resume that fails exits at once).
    if (tab.id && !tab.ended) await new Promise(r => { const t0 = Date.now(); const tick = () => (tab.ended || Date.now() - t0 >= CONFIRM_MS) ? r() : setTimeout(tick, 100); tick(); });
    if (!tab.id || tab.ended) { tab.model = previous; render(); return false; }
    tab.term.write('\x1b[2m[OpenWises] ' + t('term.switched', { m: label || t('term.defaultModel') }) + '\x1b[0m\r\n');
    notify(tab, 'model');
    return true;
  }

  // 权限模式 changed for a running Claude tab: restart with --permission-mode,
  // continuing this tab's own conversation (resume by id, never --continue blindly).
  async function switchPerm(perm, label, forTab) {
    const tab = forTab || current;
    if (!tab || tab.kind !== 'claude' || (tab.perm || 'default') === (perm || 'default')) return false;
    if (!tab.ended && tab.lastOutput && Date.now() - tab.lastOutput < BUSY_MS && !window.confirm(t('term.switchBusy'))) return false;
    if (tab.waitingSync) { tab.perm = perm || ''; render(); return true; } // 0.3.39: used by the waiting start
    if (!tab.id && tab.race && !tab.race.winner && !tab.race.done) { tab.pendingPick = Object.assign(tab.pendingPick || {}, { perm: perm || '', label }); return true; }
    const old = tab.id, previous = tab.perm;
    tab.perm = perm || ''; tab.ended = false;
    tab.term.write(RESET_MODES + '\r\n\x1b[2m[OpenWises] ' + t('perm.switching', { m: label }) + '\x1b[0m\r\n');
    render();
    const resume = (tab.session ? await resumeFor(tab.session) : '') || '';
    // The process live NOW is the one replaced (a start may have attached during the awaits above).
    const live = tab.id || old;
    const pending = start(tab, resume);
    if (live) closeOnce(live);
    await pending;
    if (tab.id && !tab.ended) await new Promise(r => { const t0 = Date.now(); const tick = () => (tab.ended || Date.now() - t0 >= CONFIRM_MS) ? r() : setTimeout(tick, 100); tick(); });
    if (tab.waitingSync) { render(); return true; } // kept for the start after the first sync (0.3.39)
    if (!tab.id || tab.ended) { tab.perm = previous; render(); return false; }
    tab.term.write('\x1b[2m[OpenWises] ' + t('perm.switched', { m: label }) + '\x1b[0m\r\n');
    if (tab.session) { try { onTab({ type: 'perm', session: tab.session, perm: tab.perm }); } catch {} }
    return true;
  }

  // 0.3.68: 本机运行 ⇄ 云端运行 for this conversation. The two places keep separate transcripts, so the
  // agent starts a new conversation in the other place (the old one stays where it was).
  async function switchRun(run, forTab) {
    const tab = forTab || current;
    const local = run === 'local';
    if (!tab || tab.kind !== 'claude' || !tab.projectId || !!tab.local === local) return false;
    if (!tab.ended && tab.lastOutput && Date.now() - tab.lastOutput < BUSY_MS && !window.confirm(t('term.switchBusy'))) return false;
    const live = tab.id;
    tab.local = local; tab.ended = false;
    if (tab.session) { try { onTab({ type: 'run', session: tab.session, run: local ? 'local' : 'cloud' }); } catch {} }
    tab.term.write(RESET_MODES + '\r\n\x1b[2m[OpenWises] ' + t(local ? 'run.local' : 'run.cloud') + '\x1b[0m\r\n');
    render();
    const pending = start(tab, '');
    if (live) closeOnce(live);
    await pending;
    return true;
  }

  // 0.3.39: the agent says the conversation is open elsewhere (an older process on the node): one
  // action ends that process (this seat user's, this session only: the resume prefix) and resumes.
  function showLocked(tab) {
    if (!tab.el || (tab.el.querySelector && tab.el.querySelector('.term-ended'))) return;
    const box = document.createElement('div'); box.className = 'term-ended term-locked';
    const p = document.createElement('p'); p.textContent = t('term.lockedOther');
    const b = document.createElement('button'); b.type = 'button'; b.className = 'primary'; b.textContent = t('term.lockedFix');
    b.addEventListener('click', async () => { if (box.remove) box.remove(); const r = (tab.session ? await resumeFor(tab.session) : '') || ''; if (tab.id) closeOnce(tab.id); tab.ended = false; tab.freshTried = false; tab.seatFixTried = false; render(); start(tab, r, true); });
    box.append(p, b); tab.el.append(box);
    ow.invoke('ui_log', { msg: 'agent session locked elsewhere: offered end-and-continue' }).catch(() => {});
  }
  // An agent that exited never leaves a prompt: an overlay says so and restarts it.
  function showEnded(tab, code) {
    if (!tab.el || tab.el.querySelector && tab.el.querySelector('.term-ended')) return;
    const box = document.createElement('div'); box.className = 'term-ended';
    const name = tab.kind === 'claude' ? 'Claude' : 'Codex';
    const noSeat = tab.kind === 'codex' && code === 78;
    const p = document.createElement('p'); p.textContent = noSeat ? t('term.noAgentSeat', { a: name }) : t('term.agentExited', { a: name }) + (code != null && code !== 0 ? ' ' + t('term.exitCode', { n: code }) : '');
    const b = document.createElement('button'); b.type = 'button'; b.className = 'primary'; b.textContent = t('term.restartAgent', { a: name });
    b.addEventListener('click', () => retry(tab));
    box.append(p, b); tab.el.append(box);
  }
  // The active conversation moves to another folder before it has a conversation
  // (no id yet): the agent restarts there; nothing else changes.
  async function moveTo(tab, projectId, label) {
    if (!tabs.includes(tab)) return false;
    const old = tab.id;
    tab.projectId = projectId || null; tab.ended = false;
    const box = tab.el && tab.el.querySelector && tab.el.querySelector('.term-ended'); if (box && box.remove) box.remove();
    tab.term.write(RESET_MODES + '\r\n\x1b[2m[OpenWises] ' + t('term.movedTo', { p: label || t('conv.workspace') }) + '\x1b[0m\r\n');
    const pending = start(tab, '');
    if (old) closeOnce(old);
    await pending;
    render();
    return !!(tab.id && !tab.ended);
  }
  let onTab = () => {}, resumeFor = () => 'last', deskAttach = () => false;
  // An agent killed or exiting can leave mouse tracking, the alternate screen or a
  // hidden cursor on; the next process (or the shell) would then echo raw mouse codes.
  const RESET_MODES = '\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?2004l\x1b[?1049l\x1b[?25h';
  function notify(tab, type) { if (tab.session) { try { onTab({ type, session: tab.session, model: tab.model }); } catch {} } }
  function sessionRunning(id) { return tabs.some(x => x.session === id && !x.ended); }
  // Tabs of a conversation that has ended (agent exit, dropped connection): closed before it reopens.
  function dropEnded(id) { for (const tab of tabs.filter(x => x.session === id && x.ended)) close(tab); }
  function focusSession(id) { const tab = tabs.find(x => x.session === id && !x.ended); if (!tab) return false; if (!sameNode(tab.subId, subId)) return false; select(tab); return true; }

  function show(id) {
    subId = id;
    if (!current || !sameNode(current.subId, id) || !tabs.includes(current)) current = tabs.filter(x => x.subId === id).slice(-1)[0] || tabs.filter(x => sameNode(x.subId, id)).slice(-1)[0] || null;
    render();
  }
  // 0.3.38 (Windows CPU): every cursor blink repaints the terminal. It blinks only in the visible tab,
  // while this window has the focus and someone typed in the last 15 s; otherwise a steady cursor.
  let blinkTimer = null;
  function blinkOn(on) { for (const tb of tabs) { const want = !!on && tb === current; try { if (tb.term && tb.term.options.cursorBlink !== want) tb.term.options.cursorBlink = want; } catch {} } }
  function pokeBlink() {
    clearTimeout(blinkTimer);
    const active = !document.hidden && (typeof document.hasFocus !== 'function' || document.hasFocus());
    blinkOn(active);
    if (active) blinkTimer = setTimeout(() => blinkOn(false), 15000);
  }
  if (typeof document !== 'undefined' && document.addEventListener) {
    document.addEventListener('keydown', pokeBlink, true);
    document.addEventListener('visibilitychange', () => { if (document.hidden) { clearTimeout(blinkTimer); blinkOn(false); } });
  }
  if (typeof window !== 'undefined' && window.addEventListener) window.addEventListener('blur', () => { clearTimeout(blinkTimer); blinkOn(false); });
  // 0.3.38: a CJK character takes exactly two terminal cells, never wider (no overlap) and
  // never much narrower (no gap): the bundled CJK font is sized to 2 cells − 1 px of THIS window's
  // Latin font (the cell width differs per system font), via @font-face size-adjust.
  let cjkFit = 0;
  function fitCjk(term) {
    let cw = 0; try { cw = term._core._renderService.dimensions.css.cell.width; } catch {}
    const fs = term.options.fontSize || 13;
    if (!cw || Math.abs(cw - cjkFit) < 0.01) return;
    cjkFit = cw;
    const pct = Math.max(60, Math.min(120, ((2 * cw - 1) / (1.2 * fs)) * 100));
    let st = document.getElementById('ow-cjk-fit');
    if (!st) { st = document.createElement('style'); st.id = 'ow-cjk-fit'; document.head.append(st); }
    // 0.3.39 (「打 字 还」 on macOS): its OWN family name per fit, so WebKit can never keep
    // using the unadjusted static face of the same name; loaded first, then every terminal switches
    // its font stack to it and re-measures (the cjk-gap gate measures the rendered width).
    const face = window.owCjkFace ? window.owCjkFace(cw, fs) : null; if (!face) return;
    const fam = face.family;
    st.textContent = face.css;
    window.owCjkFit = { cell: cw, pct: face.pct, family: fam };
    const apply = () => {
      const base = getComputedStyle(document.documentElement).getPropertyValue('--ow-mono');
      const stack = base.replace('"OW CJK Mono"', '"' + fam + '","OW CJK Mono"');
      for (const tb of tabs) if (tb.term.options.fontFamily !== stack) { tb.term.options.fontFamily = stack; try { tb.fit.fit(); tb.term.refresh(0, tb.term.rows - 1); } catch {} }
    };
    if (document.fonts && document.fonts.load) document.fonts.load(fs + 'px "' + fam + '"', '中').then(apply, apply); else apply();
  }
  function closeFor(id) { for (const tab of tabs.filter(x => x.subId === id)) close(tab); }
  function count(id) { return tabs.filter(x => x.subId === id && !x.ended).length; }
  function retheme() { for (const tab of tabs) tab.term.options.theme = themeColors(); if ($('terms') && $('terms').style) $('terms').style.setProperty('--term-theme-bg', themeColors().background); }

  function init(opts) {
    hint = $('term-hint'); onChange = opts.onChange || onChange;
    if (ow.listen) { ow.listen('term-open-timing', ev => { if (ev && ev.id) timing.set(ev.id, ev); }); ow.listen('term-rtt', ev => { if (ev && ev.id) rtt.set(ev.id, ev); }); }
    if (opts.onTab) onTab = opts.onTab;
    if (opts.resumeFor) resumeFor = opts.resumeFor;
    if (typeof opts.ensureSeat === 'function') ensureSeat = opts.ensureSeat;
    if (typeof opts.deskAttach === 'function') deskAttach = opts.deskAttach;
    if (typeof opts.nodeHost === 'function') nodeHostFor = opts.nodeHost;
    nodeNameFor = typeof opts.nodeName === 'function' ? opts.nodeName : null;
    if (typeof opts.nodeKey === 'function') nodeKeyFor = opts.nodeKey;
    if (typeof opts.onSeat === 'function') onSeat = opts.onSeat;
    if (typeof opts.onAdd === 'function') onAdd = opts.onAdd;
    new ResizeObserver(refit).observe($('terms'));
    if (window.addEventListener) window.addEventListener('resize', refit);
    // 0.3.39 (after 本机操作 the terminal kept its old size in the top-left): refit on
    // focus, visibility, devicePixelRatio and when OpenWises comes back from stepping aside.
    if (window.addEventListener) window.addEventListener('focus', refitAll);
    if (document.addEventListener) document.addEventListener('visibilitychange', () => { if (!document.hidden) refitAll(); });
    const watchDpr = () => { try { const mq = matchMedia('(resolution: ' + window.devicePixelRatio + 'dppx)'); mq.addEventListener('change', () => { refitAll(); watchDpr(); }, { once: true }); } catch {} };
    watchDpr();
    if (ow.listen) ow.listen('desk-back', () => { refitAll(); setTimeout(refitAll, 400); });
  }
  function activeText() {
    if (!current || !current.term || !current.term.buffer) return '';
    const b = current.term.buffer.active, out = [];
    for (let i = 0; i < b.length; i++) { const l = b.getLine(i); if (l) out.push(l.translateToString(true)); }
    return out.join('\n');
  }
  function activeEnded() { return !!(current && current.ended && current.el && current.el.querySelector && current.el.querySelector('.term-ended')); }
  // 0.3.57: a folder leaves a running conversation in place: no restart, no reopen, no
  // reconnect; the conversation simply stops listing it (its remembered list is saved at once).
  function dropDir(tab, id) {
    if (!tab || !id || !(tab.addedDirs || []).includes(id)) return false;
    tab.addedDirs = tab.addedDirs.filter(x => x !== id);
    if (tab.session) store.set('joined.' + tab.session, JSON.stringify(tab.addedDirs.slice(0, 16)));
    render();
    return true;
  }
  window.terminals = { dropDir, addDir, agentInfo, addedDirs: () => (current && current.addedDirs) || [], closeFolder: id => { for (const x of tabs.filter(y => y.projectId === id)) close(x); }, inFolder: id => tabs.filter(x => ((x.projectId || null) === (id || null) || (!!id && (x.addedDirs || []).includes(id))) && !x.ended).map(x => ({ key: x.key, live: !!(x.writes > 0 || x.hadOutput), tab: x })), selectTab: tab => { if (tabs.includes(tab)) select(tab); }, setTheme, themes: () => Object.keys(THEMES), themeOf: n => THEMES[n] || null, theme: () => themeName, _suggestFrom: suggestFrom, chips: () => (current && current.chips && !current.chips.hidden ? [...current.chips.querySelectorAll('.reply-chip')].map(b => b.dataset.chip) : []), clickChip: (text, shift) => { const b = current && current.chips && [...current.chips.querySelectorAll('.reply-chip')].find(x => x.dataset.chip === text); if (b) b.dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: !!shift })); return !!b; }, _armWatchdog: armWatchdog, closeActive: () => { if (current) close(current); }, hasSelection: () => !!(current && current.term.hasSelection()), selectedText: () => (current ? selectedText(current) : ''), newline: () => newline(current), _perfOf: () => (current ? current.perf : null), mouseModeForTest: () => new Promise(r => { if (current) current.term.write('\x1b[?1000h\x1b[?1002h\x1b[?1006h', r); else r(); }), copySelection: () => (current ? copySelection(current) : Promise.resolve(false)), cleanCopy, copyChord, viewInfo, fit: refit, toBottom: () => { if (current && current.down) current.down.click(); }, keepHistory, switchPerm, switchRun, activeRun: () => (current && current.kind === 'claude' && current.projectId ? (current.local ? 'local' : 'cloud') : null), tabs: () => tabs.slice(), nodesWithTabs, selectIndex, activePerm: () => (current && current.kind === 'claude' ? current.perm || 'default' : null), activeTab: () => (current && current.subId === subId ? current : null), visibleTab: () => current || null, moveTo, activeText, activeEnded, init, open, switchModel, sessionRunning, focusSession, closeSession, dropEnded, show, closeFor, count, retheme, activeKind: () => current && current.kind, activeModel: () => current && current.model, relabel: () => { setHint(); render(); } };
})();
