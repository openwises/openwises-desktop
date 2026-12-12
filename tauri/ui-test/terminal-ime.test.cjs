'use strict';
// 0.3.61 (macOS Pinyin): the production terminal controller (ui/terminals.js + ui/ime-input.js)
// on a stand-in for xterm 5.5.0 whose input path is a line-by-line port of the real one
// (src/browser/Terminal.ts _keyDown/_keyPress/_keyUp/_inputEvent/_syncTextArea and
// src/browser/input/CompositionHelper.ts), so the old xterm behaviours (commit read back from the
// textarea one task later, keyCode-229 textarea diff, late plain commit key) are all live here.
// Asserts the exact bytes written to the PTY and where the composition is drawn.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

const CELL_W = 8, CELL_H = 17;
const tick = () => new Promise(r => setTimeout(r, 0));
const flush = async () => { for (let i = 0; i < 6; i++) await tick(); };

function harness() {
  const calls = [], terms = [], elements = new Map();
  const element = (cls = '') => {
    const e = { children: [], listeners: {}, hidden: false, className: cls, value: '',
      classList: { set: new Set(), add(c) { this.set.add(c); }, remove(c) { this.set.delete(c); }, contains(c) { return this.set.has(c); } },
      append(...children) { this.children.push(...children); }, setAttribute() {}, remove() { this.removed = true; },
      addEventListener(name, fn) { (this.listeners[name] = this.listeners[name] || []).push(fn); },
      querySelector(sel) { const want = sel.replace(/^\./, ''); const walk = n => { for (const c of n.children || []) { if (typeof c !== 'object') continue; if (String(c.className).split(' ').includes(want)) return c; const f = walk(c); if (f) return f; } return null; }; return walk(this); },
      dispatch(type, ev) { ev.type = type; for (const fn of this.listeners[type] || []) fn(ev); return ev; } };
    Object.defineProperty(e, 'textContent', { get() { return this.text || ''; }, set(v) { this.text = v; if (v === '') this.children = []; } });
    // style writes notify MutationObservers in a microtask, like the browser
    e.style = new Proxy({}, { set(t, k, v) { t[k] = v; for (const mo of observers) if (mo.nodes.has(e)) queueMicrotask(() => mo.live && mo.fn([{ target: e }])); return true; } });
    return e;
  };
  const observers = new Set();
  class MutationObserver { constructor(fn) { this.fn = fn; this.nodes = new Set(); this.live = true; observers.add(this); } observe(n) { this.nodes.add(n); } disconnect() { this.live = false; observers.delete(this); } }
  for (const id of ['terms', 'term-tabs', 'terms-empty', 'term-hint']) elements.set(id, element());

  // ---- xterm 5.5.0 input path (ported)
  const width = s => { let w = 0; for (const ch of s) { const c = ch.codePointAt(0); w += (c >= 0x1100 && (c <= 0x115f || (c >= 0x2e80 && c <= 0xa4cf) || (c >= 0xac00 && c <= 0xd7a3) || (c >= 0xf900 && c <= 0xfaff) || (c >= 0xff00 && c <= 0xff60))) ? 2 : 1; } return w; };
  class CompositionHelper {
    constructor(core, ta, view) { this.core = core; this._textarea = ta; this._compositionView = view; this._isComposing = false; this._isSendingComposition = false; this._compositionPosition = { start: 0, end: 0 }; this._dataAlreadySent = ''; }
    get isComposing() { return this._isComposing; }
    compositionstart() { this._isComposing = true; this._compositionPosition.start = this._textarea.value.length; this._compositionView.textContent = ''; this._dataAlreadySent = ''; this._compositionView.classList.add('active'); }
    compositionupdate(ev) { this._compositionView.textContent = ev.data; this.updateCompositionElements(); setTimeout(() => { this._compositionPosition.end = this._textarea.value.length; }, 0); }
    compositionend() { this._finalizeComposition(true); }
    keydown(ev) {
      if (this._isComposing || this._isSendingComposition) {
        if (ev.keyCode === 229) return false;
        if (ev.keyCode === 16 || ev.keyCode === 17 || ev.keyCode === 18) return false;
        this._finalizeComposition(false);
      }
      if (ev.keyCode === 229) { this._handleAnyTextareaChanges(); return false; }
      return true;
    }
    _finalizeComposition(wait) {
      this._compositionView.classList.remove('active'); this._isComposing = false;
      if (!wait) { this._isSendingComposition = false; this.core.triggerDataEvent(this._textarea.value.substring(this._compositionPosition.start, this._compositionPosition.end)); return; }
      const pos = { start: this._compositionPosition.start, end: this._compositionPosition.end };
      this._isSendingComposition = true;
      setTimeout(() => {
        if (!this._isSendingComposition) return;
        this._isSendingComposition = false;
        pos.start += this._dataAlreadySent.length;
        const input = this._isComposing ? this._textarea.value.substring(pos.start, pos.end) : this._textarea.value.substring(pos.start);
        if (input.length > 0) this.core.triggerDataEvent(input);
      }, 0);
    }
    _handleAnyTextareaChanges() {
      const old = this._textarea.value;
      setTimeout(() => {
        if (this._isComposing) return;
        const now = this._textarea.value, diff = now.replace(old, '');
        this._dataAlreadySent = diff;
        if (now.length > old.length) this.core.triggerDataEvent(diff);
        else if (now.length < old.length) this.core.triggerDataEvent('\x7f');
        else if (now !== old) this.core.triggerDataEvent(now);
      }, 0);
    }
    updateCompositionElements(dontRecurse) {
      if (!this._isComposing) return;
      const b = this.core.term.buffer.active, left = Math.min(b.cursorX, this.core.term.cols - 1) * CELL_W + 'px', top = b.cursorY * CELL_H + 'px';
      this._compositionView.style.left = left; this._compositionView.style.top = top;
      this._textarea.style.left = left; this._textarea.style.top = top;
      if (!dontRecurse) setTimeout(() => this.updateCompositionElements(true), 0);
    }
  }
  class Core {
    constructor(term) {
      this.term = term; this._keyDownSeen = false; this._keyPressHandled = false; this._keyDownHandled = false; this._unprocessedDeadKey = false;
      this.unicodeService = { getStringCellWidth: width };
      this._renderService = { dimensions: { css: { cell: { width: CELL_W, height: CELL_H } } } };
    }
    triggerDataEvent(d) { for (const fn of this.term.dataFns) fn(d); }
    cancel(ev) { ev.defaultPrevented = true; }
    _keyDown(ev) {
      this._keyDownHandled = false; this._keyDownSeen = true;
      if (this.term.customKey && this.term.customKey(ev) === false) return false;
      if (!this._compositionHelper.keydown(ev)) return false;
      let key = null;
      if (ev.key === 'Enter') key = '\r'; else if (ev.key === 'Backspace') key = '\x7f';
      else if (ev.key && ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.keyCode >= 48) key = ev.key; // Space (32): keypress
      if (!key) return true;
      if (key.length === 1 && key >= 'A' && key <= 'Z') return true; // xterm's caps hack: keypress sends it
      this.triggerDataEvent(key); this.cancel(ev); this._keyDownHandled = true;
    }
    _keyPress(ev) {
      this._keyPressHandled = false;
      if (this._keyDownHandled) return false;
      if (this.term.customKey && this.term.customKey(ev) === false) return false;
      if (!ev.charCode) return false;
      this.triggerDataEvent(String.fromCharCode(ev.charCode)); this._keyPressHandled = true; return true;
    }
    _keyUp(ev) { this._keyDownSeen = false; if (this.term.customKey) this.term.customKey(ev); this._keyPressHandled = false; }
    _inputEvent(ev) {
      if (ev.data && ev.inputType === 'insertText' && (!ev.composed || !this._keyDownSeen)) {
        if (this._keyPressHandled) return false;
        this.triggerDataEvent(ev.data); this.cancel(ev); return true;
      }
      return false;
    }
    _syncTextArea() { // on every cursor move, except while composing
      if (this._compositionHelper.isComposing) return;
      const b = this.term.buffer.active;
      this.term.textarea.style.left = Math.min(b.cursorX, this.term.cols - 1) * CELL_W + 'px'; this.term.textarea.style.top = b.cursorY * CELL_H + 'px';
    }
  }
  class Terminal {
    constructor(opts) { this.cols = 80; this.rows = 24; this.options = { ...opts }; this.textarea = element('xterm-helper-textarea'); this.dataFns = []; this.out = []; this.buffer = { active: { cursorX: 0, cursorY: 0, baseY: 0, viewportY: 0 } }; this._core = new Core(this); terms.push(this); }
    loadAddon() {} dispose() {} focus() {} scrollToBottom() {}
    open(el) {
      this.el = el;
      const screen = element('xterm-screen'), view = element('composition-view'); screen.append(view, this.textarea); el.append(screen);
      const core = this._core; core._compositionHelper = new CompositionHelper(core, this.textarea, view);
      const ta = this.textarea; // same listeners, same order as xterm's _bindKeys
      ta.addEventListener('keyup', ev => core._keyUp(ev));
      ta.addEventListener('keydown', ev => core._keyDown(ev));
      ta.addEventListener('keypress', ev => core._keyPress(ev));
      ta.addEventListener('compositionstart', () => core._compositionHelper.compositionstart());
      ta.addEventListener('compositionupdate', e => core._compositionHelper.compositionupdate(e));
      ta.addEventListener('compositionend', () => core._compositionHelper.compositionend());
      ta.addEventListener('input', ev => core._inputEvent(ev));
    }
    attachCustomKeyEventHandler(fn) { this.customKey = fn; }
    onData(fn) { this.dataFns.push(fn); } onResize() {}
    input(d) { this._core.triggerDataEvent(d); }
    write(d, cb) { this.out.push(d); if (cb) setTimeout(cb, 0); }
    // The agent's echo: the cursor moves (xterm re-places the helper textarea), the write callback runs.
    moveCursor(x, y = this.buffer.active.cursorY) { this.buffer.active.cursorX = x; this.buffer.active.cursorY = y; this._core._syncTextArea(); }
  }
  let nextId = 0;
  const window = { OW_TEST_NO_WATCHDOG: true, i18n: { t: k => k }, Terminal, FitAddon: { FitAddon: class { fit() {} } } };
  const context = vm.createContext({ window,
    document: { getElementById: id => elements.get(id), createElement: () => element(), head: element() },
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    requestAnimationFrame: fn => fn(), ResizeObserver: class { observe() {} }, MutationObserver, setTimeout, clearTimeout, setInterval: (fn, ms) => setInterval(fn, Math.max(ms, 1000)), clearInterval,
    Uint8Array, TextDecoder, atob: t => Buffer.from(t, 'base64').toString('binary'),
    ow: { message: String, channel: fn => fn, async invoke(command, args) { calls.push({ command, args }); if (command === 'term_open') return 'term-' + (++nextId); } }
  });
  Object.defineProperty(context, 'navigator', { get: () => globalThis.navigator });
  for (const f of ['ime-input.js', 'terminals.js']) vm.runInContext(fs.readFileSync(path.join(__dirname, '../ui', f), 'utf8'), context, { filename: f });
  const ui = window.terminals; ui.init({});
  const h = { calls, terms, ui,
    async open() { ui.show('seat-a'); await ui.open('claude', '', ''); await flush(); const t = terms.at(-1); t.moveCursor(2, 5); return t; },
    pty() { return calls.filter(c => c.command === 'term_write').map(c => c.args.data); },
    tab() { return ui.activeTab(); }
  };
  return h;
}

// macOS WebKit (WKWebView) events for Pinyin - Simplified, as the 0.3.39/0.3.41 Mac traces showed them.
function mac(term) {
  const ta = term.textarea;
  const key = (type, key, keyCode, extra = {}) => ta.dispatch(type, { key, keyCode, which: keyCode, charCode: type === 'keypress' && key.length === 1 ? key.charCodeAt(0) : 0, isComposing: false, preventDefault() { this.defaultPrevented = true; }, ...extra });
  let base = '';
  return {
    key,
    // pinyin letters: keydown 229 per letter, marked text in the textarea, compositionupdate, input
    letters(py, sep = '') {
      base = ta.value; let marked = '';
      for (let i = 0; i < py.length; i++) {
        key('keydown', py[i], 229, { isComposing: i > 0 });
        if (i === 0) ta.dispatch('compositionstart', { data: '' });
        marked = py.slice(0, i + 1).replace(/(.{2})(?=.)/g, sep ? '$1' + sep : '$1'); ta.value = base + marked;
        ta.dispatch('compositionupdate', { data: marked });
        ta.dispatch('input', { inputType: 'insertCompositionText', data: marked, isComposing: true, composed: true });
        key('keyup', py[i], 229);
      }
    },
    // the commit: WebKit fires compositionend first, then the committing key as a plain keydown
    commit(text, by) {
      ta.value = base + text;
      ta.dispatch('compositionend', { data: text });
      // keypress follows only when the keydown was not cancelled (browser rule)
      const late = (k, kc, code) => { const e = key('keydown', k, kc, { code }); if (!e.defaultPrevented && k.length === 1) key('keypress', k, kc); key('keyup', k, kc); };
      if (by === ' ') late(' ', 32, 'Space');
      else if (by === 'Enter') late('Enter', 13, 'Enter');
      else if (by) late(by, by.charCodeAt(0), 'Digit' + by);
    },
    // Shift tapped mid-composition: the IME commits the raw letters and switches to English
    shiftCommit(letters) {
      key('keydown', 'Shift', 16, { shiftKey: true, isComposing: true });
      ta.value = base + letters; ta.dispatch('compositionend', { data: letters });
      key('keyup', 'Shift', 16);
    },
    shiftTap() { key('keydown', 'Shift', 16, { shiftKey: true }); key('keyup', 'Shift', 16); },
    // an ordinary key (English mode): keydown; the browser inserts only if not cancelled
    type(s) { for (const ch of s) { const ev = key('keydown', ch, ch === ' ' ? 32 : ch.toUpperCase().charCodeAt(0)); if (!ev.defaultPrevented) { key('keypress', ch, ch.charCodeAt(0)); } key('keyup', ch, 0); } },
    // text the IME inserts outside a composition (full-width punctuation): keyCode 229 + insertText
    insert(s, keyName) { key('keydown', keyName || s, 229); ta.value += s; ta.dispatch('input', { inputType: 'insertText', data: s, composed: true, isComposing: false }); key('keyup', keyName || s, 229); }
  };
}

test('macOS Pinyin: commits reach the PTY exactly once; no stray space, digit or Enter; Shift 中/英 toggle', async () => {
  const h = harness(), term = await h.open(), m = mac(term);
  m.letters('nihao', ' '); assert.deepEqual(h.pty(), [], 'nothing while composing');
  m.commit('你好', ' '); await flush();
  // Shift mid-composition: the raw letters, then English typed with real keys (its own space).
  m.letters('hel'); m.shiftCommit('hel'); await flush();
  await new Promise(r => setTimeout(r, 60));
  m.type('lo world'); await flush();
  // Shift back to Chinese, a word committed with its candidate number, then 「？」 with the next word.
  m.shiftTap(); await flush();
  m.letters('shijie', ' '); m.commit('世界', '1'); await flush();
  m.letters('bendi'); m.commit('本地'); m.insert('？', '?'); await flush();
  // Enter that commits raw letters (English in Chinese mode) does not submit.
  m.letters('ok'); m.commit('ok', 'Enter'); await flush();
  const all = h.pty().join('');
  assert.equal(all, '你好hello world世界本地？ok');
  assert.ok(!h.tab().composing);
});

test('fast typing: the next composition starts in the same burst as the commit - no part of it leaks', async () => {
  const h = harness(), term = await h.open(), m = mac(term);
  m.letters('nihao', ' '); m.commit('你好');
  m.letters('shi', ' '); // before xterm's deferred read of the textarea (WebKit order)
  await flush();
  assert.equal(h.pty().join(''), '你好', 'only the commit, nothing of the new marked text');
  m.commit('是', ' '); await flush();
  assert.equal(h.pty().join(''), '你好是');
});

test('the composition is drawn after the text typed but not echoed yet (wide chars = 2 cells), never over it', async () => {
  const h = harness(), term = await h.open(), m = mac(term);
  const view = term.el.querySelector('.composition-view'), ta = term.textarea;
  // Prompt "> " then 你好 committed; the agent has not echoed it yet (cursor still at column 2).
  m.letters('nihao'); m.commit('你好', ' ');
  const ghost = term.el.querySelector('.ime-ghost');
  assert.ok(ghost, 'the commit is shown at once');
  assert.equal(ghost.style.left, 2 * CELL_W + 'px', 'from the cell where 你好 starts');
  m.letters('shi'); await flush();
  assert.equal(view.style.left, (2 + 4) * CELL_W + 'px', 'composition after 你好 (4 cells), not on it');
  assert.equal(ta.style.left, view.style.left, 'the IME candidate window follows the same cell');
  assert.equal(view.style.top, 5 * CELL_H + 'px');
  // The echo arrives mid-composition: xterm would move the view to the cursor; it stays put (same cell).
  term.moveCursor(6); term._core._compositionHelper.updateCompositionElements(true);
  term.write('你好', () => {}); h.tab().ime.output(); await flush();
  assert.equal(view.style.left, 6 * CELL_W + 'px');
  m.commit('是', ' '); await flush();
  term.moveCursor(8); h.tab().ime.output();
  m.letters('a'); await flush();
  assert.equal(view.style.left, 8 * CELL_W + 'px', 'after 你好是 once all is echoed');
  m.commit('啊'); await flush();
  assert.equal(h.pty().join(''), '你好是啊');
});

test('xterm 5.5.0 bundle still has the internals the IME takeover patches', () => {
  const lib = path.join(__dirname, '../node_modules/@xterm/xterm/lib/xterm.js');
  if (!fs.existsSync(lib)) return; // vendored copy absent (no npm install): nothing to check
  const src = fs.readFileSync(lib, 'utf8'), pkg = JSON.parse(fs.readFileSync(path.join(__dirname, '../node_modules/@xterm/xterm/package.json'), 'utf8'));
  assert.equal(pkg.version, '5.5.0', 'the takeover was written against xterm 5.5.0: re-check ui/ime-input.js + wireIme before an upgrade');
  for (const name of ['_compositionHelper', '_inputEvent', '_keyPressHandled', '_isSendingComposition', '_compositionView', '_unprocessedDeadKey', 'getStringCellWidth', 'unicodeService'])
    assert.ok(src.includes(name), name);
  assert.ok(/compositionend",\s*\(\)\s*=>\s*this\._compositionHelper\.compositionend\(\)/.test(src) || src.includes('this._compositionHelper.compositionend()'), 'compositionend is looked up on the helper at event time');
  assert.ok(src.includes('this._inputEvent(e)'), 'input is looked up on the core at event time');
});
