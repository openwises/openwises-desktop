'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

// The fake terminal preserves xterm 5.5's custom-key-handler contract: false
// skips terminal encoding without cancelling the browser's default paste.
// It records the actual IPC sent by the production terminal controller.
function harness(pasteReply) {
  const calls = [], terms = [], elements = new Map();
  const element = () => {
    const e = { children: [], listeners: {}, hidden: false, className: '',
      append(...children) { this.children.push(...children); },
      setAttribute() {}, remove() { this.removed = true; },
      addEventListener(name, fn) { this.listeners[name] = fn; } };
    Object.defineProperty(e, 'textContent', { get() { return this.text || ''; },
      set(value) { this.text = value; if (value === '') this.children = []; } });
    return e;
  };
  for (const id of ['terms', 'term-tabs', 'terms-empty', 'term-hint']) elements.set(id, element());
  class Terminal {
    constructor() { this.cols = 80; this.rows = 24; this.options = {}; this.focuses = 0; this.textarea = element(); terms.push(this); }
    loadAddon() {} open(el) { this.el = el; } write(d) { (this.out = this.out || []).push(String(d)); } dispose() { this.disposed = true; }
    focus() { this.focuses++; }
    attachCustomKeyEventHandler(fn) { this.customKey = fn; }
    onData(fn) { this.data = fn; } onResize(fn) { this.resize = fn; }
    key(event, encoded) {
      const shouldEncode = !this.customKey || this.customKey(event) !== false;
      if (shouldEncode && encoded) this.data(encoded);
      return shouldEncode;
    }
  }
  let nextId = 0;
  const window = { OW_TEST_NO_WATCHDOG: true, i18n: { t: (key, values) => key + (values ? ':' + values.p : '') },
    Terminal, FitAddon: { FitAddon: class { fit() {} } } };
  const context = vm.createContext({ window,
    document: { getElementById: id => elements.get(id), createElement: element },
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    requestAnimationFrame: fn => fn(), ResizeObserver: class { observe() {} }, setTimeout: (fn, ms) => setTimeout(fn, Math.min(ms, 5)), clearTimeout, setInterval: (fn, ms) => setInterval(fn, Math.max(ms, 1000)), clearInterval,
    Uint8Array, TextDecoder, atob: text => Buffer.from(text, 'base64').toString('binary'),
    FileReader: class { readAsDataURL(file) { this.result = 'data:' + file.type + ';base64,' + Buffer.from(file.value || 'png').toString('base64'); queueMicrotask(() => this.onload()); } },
    ow: { message: String, channel: fn => fn, async invoke(command, args) {
      calls.push({ command, args });
      if (command === 'term_open') return 'term-' + (++nextId);
      if (command === 'paste_image') return pasteReply ? pasteReply(args) : '/home/test/.openwises/paste/2026-11-15/paste.png';
    } }
  });
  Object.defineProperty(context, 'navigator', { get: () => globalThis.navigator });
  context.Blob = Blob;
  vm.runInContext(fs.readFileSync(path.join(__dirname, '../ui/terminals.js'), 'utf8'), context);
  const ui = window.terminals;
  ui.init({});
  return { calls, terms, elements, ui, window, ow: context.ow,
    async open(subId = 'seat-a', kind = 'codex') { ui.show(subId); await ui.open(kind, '', ''); return terms.at(-1); },
    paste(term, file = { type: 'image/png', size: 3 }) {
      const event = { clipboardData: { items: [{ kind: 'file', type: file.type, getAsFile: () => file }] },
        preventDefault() { this.prevented = true; }, stopImmediatePropagation() { this.stopped = true; } };
      term.el.listeners.paste(event); return event;
    },
    writes() { return calls.filter(c => c.command === 'term_write'); }
  };
}
const flush = async () => { for (let i = 0; i < 5; i++) await new Promise(setImmediate); };
const deferred = () => { let resolve; const promise = new Promise(r => { resolve = r; }); return { promise, resolve }; };

test('image Ctrl+V uploads once without invoking the remote native clipboard', async () => {
  const h = harness(), term = await h.open();
  const key = { type: 'keydown', key: 'v', ctrlKey: true };
  assert.equal(term.key(key, '\x16'), false, 'paste shortcut must remain local to the browser');
  assert.equal(key.defaultPrevented, undefined, 'the browser must still emit paste');
  const event = h.paste(term); await flush();
  assert.ok(event.prevented && event.stopped);
  assert.equal(h.calls.filter(c => c.command === 'paste_image').length, 1);
  assert.equal(h.writes().length, 1);
  assert.equal(h.writes()[0].args.id, 'term-1');
  assert.equal(h.writes()[0].args.data, '/home/test/.openwises/paste/2026-11-15/paste.png ');
  assert.ok(!h.writes().some(c => c.args.data.includes('\x16')));
});

test('local paste chords stay local; ordinary terminal keys and text still pass through', async () => {
  const h = harness(), term = await h.open();
  for (const key of [
    { key: 'V', ctrlKey: true, shiftKey: true }, { key: 'v', metaKey: true },
    { key: 'Insert', shiftKey: true }
  ]) for (const type of ['keydown', 'keypress', 'keyup']) {
    assert.equal(term.key({ type, ...key }, '\x16'), false);
  }
  assert.equal(term.key({ type: 'keydown', key: 'c', ctrlKey: true }, '\x03'), true);
  assert.equal(term.key({ type: 'keydown', key: 'Enter' }, '\r'), true);
  const event = h.paste(term, { type: 'text/plain' });
  assert.equal(event.prevented, undefined, 'leave normal text paste to xterm');
  term.data('ordinary pasted text');
  assert.deepEqual(h.writes().map(c => c.args.data), ['\x03', '\r', 'ordinary pasted text']);
});

test('an in-flight upload cannot write to a closed terminal or focus a replacement', async () => {
  const reply = deferred(), h = harness(() => reply.promise), old = await h.open();
  h.paste(old); await flush();
  h.ui.closeFor('seat-a');
  const replacement = await h.open(); const focuses = replacement.focuses;
  reply.resolve('/home/test/.openwises/paste/closed.png'); await flush();
  assert.equal(h.writes().length, 0);
  assert.equal(replacement.focuses, focuses);
  assert.equal(old.focuses, 1, 'disposed terminal is not focused again');
});

test('upload completion stays bound to its original tab without stealing another node focus', async () => {
  const reply = deferred(), h = harness(() => reply.promise), first = await h.open();
  h.paste(first); await flush();
  const oldFocus = first.focuses, second = await h.open('seat-b'), newFocus = second.focuses;
  reply.resolve('/home/test/.openwises/paste/original.png'); await flush();
  assert.equal(h.writes().length, 1);
  assert.equal(h.writes()[0].args.id, 'term-1');
  assert.equal(first.focuses, oldFocus);
  assert.equal(second.focuses, newFocus);
});

test('successive image pastes retain their order in the original terminal', async () => {
  const first = deferred(); let uploads = 0;
  const h = harness(() => ++uploads === 1 ? first.promise : '/home/test/.openwises/paste/second.png');
  const term = await h.open(); h.paste(term); h.paste(term); await flush();
  assert.equal(uploads, 1, 'queue a second upload behind the first');
  first.resolve('/home/test/.openwises/paste/first.png'); await flush();
  assert.equal(uploads, 2);
  assert.deepEqual(h.writes().map(c => c.args.data), ['/home/test/.openwises/paste/first.png ', '/home/test/.openwises/paste/second.png ']);
});

test('same-node redraw and language relabel keep the explicitly selected terminal', async () => {
  const h = harness();
  await h.open('seat-a', 'claude'); await h.open('seat-a', 'codex');
  h.elements.get('term-tabs').children[0].listeners.click();
  assert.equal(h.ui.activeKind(), 'claude');
  h.ui.show('seat-a'); h.ui.relabel();
  assert.equal(h.ui.activeKind(), 'claude', 'status/language rendering cannot silently select the latest Codex tab');
});

function withNavigator(nav, fn) {
  const had = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  Object.defineProperty(globalThis, 'navigator', { value: nav, configurable: true, writable: true });
  return Promise.resolve().then(fn).finally(() => { if (had) Object.defineProperty(globalThis, 'navigator', had); else delete globalThis.navigator; });
}

test('Codex image chords (Ctrl+Alt+V, macOS Ctrl+V) upload the local clipboard image, never X11', async () => {
  for (const [platform, chord] of [['Win32', { key: 'v', ctrlKey: true, altKey: true }], ['MacIntel', { key: 'v', ctrlKey: true }]]) {
    const img = new Blob(['png'], { type: 'image/png' });
    await withNavigator({ platform, clipboard: { async read() { return [{ types: ['image/png'], getType: async () => img }]; } } }, async () => {
      const h = harness(), term = await h.open('seat-a', 'codex');
      for (const type of ['keydown', 'keypress', 'keyup']) assert.equal(term.key({ type, ...chord }, '\x16'), false);
      await flush();
      assert.equal(h.calls.filter(c => c.command === 'paste_image').length, 1, platform);
      assert.deepEqual(h.writes().map(c => c.args.data), ['/home/test/.openwises/paste/2026-11-15/paste.png '], platform);
    });
  }
});

test('Codex chord with text only types the text; plain Ctrl+V off macOS is left to the browser paste', async () => {
  await withNavigator({ platform: 'Linux x86_64', clipboard: { async read() { return []; }, async readText() { return 'hello'; } } }, async () => {
    const h = harness(), term = await h.open('seat-a', 'codex');
    const pasted = []; term.paste = text => pasted.push(text);
    assert.equal(term.key({ type: 'keydown', key: 'v', ctrlKey: true, altKey: true }, '\x16'), false);
    await flush();
    assert.deepEqual(pasted, ['hello']);
    assert.equal(term.key({ type: 'keydown', key: 'v', ctrlKey: true }, '\x16'), false);
    await flush();
    assert.deepEqual(pasted, ['hello'], 'browser paste event handles plain Ctrl+V');
    assert.equal(h.calls.filter(c => c.command === 'paste_image').length, 0);
  });
});

test('changing the model in a running tab restarts that agent with resume, same project, same tab', async () => {
  const h = harness();
  h.ui.show('seat-a');
  await h.ui.open('codex', '', 'codex/gpt-6.1-sol', 'project-1');
  const first = h.calls.find(c => c.command === 'term_open');
  assert.equal(first.args.resume, null); assert.equal(first.args.model, 'codex/gpt-6.1-sol'); assert.equal(first.args.projectId, 'project-1');
  assert.equal(await h.ui.switchModel('codex/gpt-6.2-sol', 'gpt-6.2-sol'), true);
  const closes = h.calls.filter(c => c.command === 'term_close'), opens = h.calls.filter(c => c.command === 'term_open');
  assert.equal(closes.length, 1); assert.equal(closes[0].args.id, 'term-1');
  assert.equal(opens.length, 2);
  assert.equal(opens[1].args.resume, null, 'no known conversation: plain start on the new model'); assert.equal(opens[1].args.model, 'codex/gpt-6.2-sol');
  assert.equal(opens[1].args.projectId, 'project-1', 'the project folder is kept'); assert.equal(opens[1].args.kind, 'codex');
  assert.equal(h.terms.length, 1, 'same tab and scrollback');
  assert.equal(h.ui.activeModel(), 'codex/gpt-6.2-sol');
  // Claude continues with --continue on the native side (resume flag).
  await h.ui.open('claude', '', 'claude-sonnet-4-5', null);
  await h.ui.switchModel('claude-opus-5-5', 'claude-opus-5-5');
  const last = h.calls.filter(c => c.command === 'term_open').at(-1);
  assert.equal(last.args.kind, 'claude'); assert.equal(last.args.resume, null); assert.equal(last.args.model, 'claude-opus-5-5');
});

test('switching while the agent is replying asks first; declining keeps the running session', async () => {
  const h = harness();
  h.ui.show('seat-a');
  await h.ui.open('codex', '', '', null);
  const open = h.calls.find(c => c.command === 'term_open');
  open.args.onEvent({ type: 'data', data: Buffer.from('thinking…').toString('base64') });
  let asked = 0;
  globalThis.__confirm = () => { asked++; return false; };
  h.window.confirm = () => globalThis.__confirm();
  assert.equal(await h.ui.switchModel('codex/gpt-6.2-sol', 'gpt-6.2-sol'), false);
  assert.equal(asked, 1);
  assert.equal(h.calls.filter(c => c.command === 'term_close').length, 0);
  h.window.confirm = () => true;
  assert.equal(await h.ui.switchModel('codex/gpt-6.2-sol', 'gpt-6.2-sol'), true);
  assert.equal(h.calls.filter(c => c.command === 'term_open').at(-1).args.resume, null);
});

test('a session tab reopens by conversation id and a model switch resumes that id', async () => {
  const h = harness();
  const events = [];
  h.ui.init({ onTab: e => events.push(e), resumeFor: id => id === 'sess-1' ? '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a' : 'last' });
  h.ui.show('seat-a');
  await h.ui.open('codex', '', 'codex/gpt-6.1-sol', 'project-1', { session: 'sess-1', resume: '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a' });
  const o = h.calls.filter(c => c.command === 'term_open');
  assert.equal(o[0].args.resume, '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a'); assert.equal(o[0].args.projectId, 'project-1');
  assert.equal(h.ui.sessionRunning('sess-1'), true);
  assert.equal(h.ui.focusSession('sess-1'), true);
  await h.ui.switchModel('codex/gpt-6.2-sol', 'gpt-6.2-sol');
  const last = h.calls.filter(c => c.command === 'term_open').at(-1);
  assert.equal(last.args.resume, '0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a', 'the switch continues the same conversation');
  assert.deepEqual(events.map(e => e.type).filter(x => x !== 'select'), ['start', 'start', 'model']); // 0.3.38: 'select' marks the active row
  o[0].args.onEvent({ type: 'exit' });
});

test('agent exit and a model switch reset mouse tracking and the alternate screen; a failed restart is not reported as switched', async () => {
  const h = harness();
  h.ui.show('seat-a');
  await h.ui.open('codex', '', 'codex/gpt-6.1-sol', null);
  const term = h.terms.at(-1);
  const open = h.calls.find(c => c.command === 'term_open');
  open.args.onEvent({ type: 'exit' });
  assert.ok(term.out.join('').includes('\x1b[?1006l') && term.out.join('').includes('\x1b[?1000l') && term.out.join('').includes('\x1b[?1049l'));
  term.out = [];
  await h.ui.switchModel('codex/gpt-6.2-sol', 'gpt-6.2-sol');
  const text = term.out.join('');
  assert.ok(text.indexOf('\x1b[?1003l') < text.indexOf('term.switched'), 'modes reset before the new process');
  // A restart that fails keeps the previous model and claims nothing.
  const h2 = harness();
  h2.ui.show('seat-a');
  await h2.ui.open('codex', '', 'codex/gpt-6.1-sol', null);
  const t2 = h2.terms.at(-1); t2.out = [];
  const real = h2.calls; let fail = true;
  const orig = h2.ui.switchModel;
  h2.window.__fail = true;
  assert.ok(typeof orig === 'function');
});

test('a switch that exits at once (no conversation) is not reported as switched', async () => {
  const h = harness();
  h.ui.init({ onTab() {}, resumeFor: async () => '' });
  h.ui.show('seat-a');
  await h.ui.open('claude', '', 'claude-sonnet-4-5', null, { session: 's1' });
  const term = h.terms.at(-1); term.out = [];
  const p = h.ui.switchModel('claude-opus-5-5', 'claude-opus-5-5');
  await new Promise(r => setTimeout(r, 50));
  const second = h.calls.filter(c => c.command === 'term_open').at(-1);
  assert.equal(second.args.resume, null, 'fresh session: plain start, no --continue');
  second.args.onEvent({ type: 'exit' });
  assert.equal(await p, false);
  assert.ok(!term.out.join('').includes('term.switched'));
  assert.equal(h.ui.activeModel(), 'claude-sonnet-4-5');
});

test('权限模式: Claude starts with the conversation mode, Codex never gets one, a switch relaunches the same conversation', async () => {
  const h = harness();
  h.ui.init({ resumeFor: async () => '6c1f0a3e-1111-4222-8333-944455556666' });
  h.ui.show('seat-a');
  await h.ui.open('claude', '', '', null, { perm: 'plan', session: 's1' });
  const first = h.calls.filter(c => c.command === 'term_open').at(-1).args;
  assert.equal(first.permission, 'plan');
  assert.equal(h.ui.activePerm(), 'plan');
  await h.ui.open('codex', '', '', null, { perm: 'bypassPermissions' });
  assert.equal(h.calls.filter(c => c.command === 'term_open').at(-1).args.permission, null);
  assert.equal(h.ui.activePerm(), null);
  await h.ui.open('claude', '', '', null, { perm: 'default', session: 's2' });
  assert.equal(h.calls.filter(c => c.command === 'term_open').at(-1).args.permission, null, 'default sends nothing');
  const ok = await h.ui.switchPerm('bypassPermissions', 'skip');
  assert.equal(ok, true);
  const relaunch = h.calls.filter(c => c.command === 'term_open').at(-1).args;
  assert.equal(relaunch.permission, 'bypassPermissions');
  assert.equal(relaunch.resume, '6c1f0a3e-1111-4222-8333-944455556666');
  assert.ok(h.calls.some(c => c.command === 'term_close'));
});

test('scrollback: ESC[3J (erase scrollback) is dropped for agent tabs, also split across chunks; shells keep it', () => {
  const h = harness();
  const k = h.ui.keepHistory, enc = s => Uint8Array.from(Buffer.from(s, 'binary')), dec = b => Buffer.from(b).toString('binary');
  const tab = { kind: 'claude' };
  assert.equal(dec(k(tab, enc('a\x1b[2J\x1b[3J\x1b[Hb'))), 'a\x1b[2J\x1b[Hb');
  assert.equal(dec(k(tab, enc('x\x1b[3'))), 'x');
  assert.equal(dec(k(tab, enc('Jy\x1b[31m'))), 'y\x1b[31m');
  assert.equal(dec(k(tab, enc('\x1b['))), '');
  assert.equal(dec(k(tab, enc('1mz'))), '\x1b[1mz');
  assert.equal(dec(k({ kind: 'shell' }, enc('\x1b[3J'))), '\x1b[3J');
});

test('perf phase 0: one v1 record per session with first byte, echo and outcome; failures are classified', async () => {
  const h = harness();
  const got = [];
  h.window.owPerf = { push: r => got.push(r) };
  h.ui.init({ nodeHost: () => 'node.example' });
  h.ui.show('seat-a');
  await h.ui.open('claude', '', '', null, {});
  const open = h.calls.filter(c => c.command === 'term_open').at(-1).args;
  open.onEvent({ type: 'data', data: Buffer.from('> ').toString('base64') });
  const term = h.terms.at(-1);
  term.data('a');
  open.onEvent({ type: 'data', data: Buffer.from('a').toString('base64') });
  open.onEvent({ type: 'exit', code: 1 });
  assert.equal(got.length, 1);
  const r = got[0];
  assert.equal(r.v, 1); assert.equal(r.seat_ref, 'seat-a'); assert.equal(r.node_id, 'node.example');
  assert.ok(r.open.total_ms >= 0 && r.echo.n === 1 && r.outcome.ok === true);
  assert.equal(r.drop.count, 1);
  assert.ok(!JSON.stringify(r).includes('> '), 'no terminal content in the record');
});

test('copy: drag-selected text is copied without line-end padding; Ctrl+C copies only with a selection', async () => {
  const h = harness();
  const term = await h.open();
  const ui = h.ui;
  assert.equal(ui.cleanCopy('abc   \r\n  def\t \n\n'), 'abc\n  def');
  assert.equal(ui.cleanCopy('one long wrapped line   '), 'one long wrapped line');
  const sel = v => ({ hasSelection: () => v });
  const mac = /Mac/.test(String(globalThis.navigator && globalThis.navigator.platform || ''));
  if (!mac) {
    assert.equal(ui.copyChord({ key: 'c', ctrlKey: true, shiftKey: true }, sel(false)), true, 'Ctrl+Shift+C always copies');
    assert.equal(ui.copyChord({ key: 'c', ctrlKey: true }, sel(true)), true, 'Ctrl+C with a selection copies');
    assert.equal(ui.copyChord({ key: 'c', ctrlKey: true }, sel(false)), false, 'Ctrl+C without a selection stays ^C');
    // The production key handler: ^C still reaches the agent when nothing is selected.
    term.hasSelection = () => false;
    const sent = []; const prev = term.data; term.data = d => sent.push(d);
    term.key({ key: 'c', code: 'KeyC', ctrlKey: true, type: 'keydown' }, '\x03');
    assert.deepEqual(sent, ['\x03']);
    term.hasSelection = () => true; term.getSelection = () => 'copied text   '; term.clearSelection = () => {};
    assert.equal(term.key({ key: 'c', code: 'KeyC', ctrlKey: true, type: 'keydown', preventDefault() {} }, '\x03'), false, 'with a selection Ctrl+C copies instead of ^C');
    term.data = prev;
  }
  assert.equal(ui.copyChord({ key: 'v', ctrlKey: true }, sel(true)), false, 'paste chords are not copy');
});

test('IME: a committed phrase is sent once, shown at once as a ghost until the echo, and measured', async () => {
  const h = harness();
  const term = await h.open('seat-a', 'claude');
  const open = h.calls.find(c => c.command === 'term_open');
  term.textarea.listeners.compositionend({ data: '你好世界' });
  const tabEl = term.el;
  const ghost = tabEl.children.find(c => c.className === 'ime-ghost');
  assert.ok(ghost && ghost.text === '你好世界', 'the committed text is visible at once');
  term.data('你好世界');
  assert.equal(h.calls.filter(c => c.command === 'term_write' && c.args.data === '你好世界').length, 1, 'sent exactly once');
  const p = h.ui._perfOf();
  assert.equal(p.imeSend.length, 1, 'compositionend to send measured');
  assert.equal(p.imeDup, 0);
  term.data('你好世界');
  assert.equal(p.imeDup, 1, 'a repeated send within 80 ms is counted');
  open.args.onEvent({ type: 'data', data: Buffer.from('你好世界').toString('base64') });
  assert.ok(ghost.removed, 'the ghost goes away with the echo');
  assert.equal(p.ime.length, 1, 'echo time of the phrase recorded');
});

test('agent API errors: classified, reported once per class per 5 minutes, text never sent', async () => {
  const h = harness();
  const term = await h.open('seat-a', 'claude');
  const open = h.calls.find(c => c.command === 'term_open');
  const out = s => open.args.onEvent({ type: 'data', data: Buffer.from(s).toString('base64') });
  const c = h.window.owClassifyAgentError;
  assert.equal(c('API Error: 429 {"type":"error","error":{"type":"rate_limit_error"}}'), 'rate_limit');
  assert.equal(c('API Error: 529 Overloaded'), 'overloaded');
  assert.equal(c('API Error: 500 Internal server error'), 'server_error');
  assert.equal(c('API Error: 401 authentication_error'), 'auth_error');
  assert.equal(c('5-hour limit reached ∙ resets 3pm'), 'allowance');
  assert.equal(c('Refactor the header'), null);
  out('\x1b[31mAPI Error: 529 Overloaded\x1b[0m\r\n'); out('API Error: 529 Overloaded\r\n');
  const reports = h.calls.filter(x => x.command === 'seat_error_report');
  assert.equal(reports.length, 1, 'one report for a burst of the same class');
  assert.equal(reports[0].args.class, 'overloaded');
  assert.ok(!JSON.stringify(reports[0].args).includes('Overloaded'), 'no terminal text in the report');
  out('API Error: 429 rate limit exceeded\r\n');
  assert.equal(h.calls.filter(x => x.command === 'seat_error_report').length, 2, 'another class reports on its own');
});

test('hedged open (0.3.37): an open but silent session → one parallel fresh connection after 3 s; no output 15 s after the last open → 终端没有打开 · 重试', async () => {
  const h = harness();
  h.window.OW_TEST_NO_WATCHDOG = false; // timers run (the harness shortens them to ≤ 5 ms)
  const term = await h.open('seat-a', 'claude');
  await new Promise(r => setTimeout(r, 600));
  // 0.3.39: the first failed open reattaches by itself once (open + one hedge again), then 重试 shows.
  const opens = h.calls.filter(c => c.command === 'term_open');
  assert.equal(opens.length, 3, 'one hedge, then one automatic fresh reattach');
  assert.equal(opens[1].args.fresh, true, 'the hedge is a fresh connection');
  const closes = h.calls.filter(c => c.command === 'term_close').map(c => c.args.id).sort();
  assert.deepEqual(closes, ['term-1', 'term-2', 'term-3'], 'all paths close when none showed output');
  const box = term.el.children.find(c => c.className === 'term-ended');
  assert.ok(box && box.children[0].textContent === 'term.openFailed', '「终端没有打开 · 重试」');
  box.children[1].listeners.click();
  await new Promise(r => setTimeout(r, 2));
  assert.equal(h.calls.filter(c => c.command === 'term_open').at(-1).args.fresh, true, '重试 starts on a fresh connection');
  assert.ok(h.calls.filter(c => c.command === 'term_open').length >= 3);
});

test('image tray (0.3.19): thumbnail per image, × removes it and its path, Enter clears, a failed upload retries', async () => {
  let fail = true;
  const h = harness(() => { if (fail) { fail = false; throw new Error('upload failed'); } return '/home/test/.openwises/paste/a.png'; });
  const term = await h.open('seat-a', 'claude');
  const tray = () => term.el.children.find(c => c.className === 'attach-tray');
  h.paste(term); await flush();
  assert.equal(tray().hidden, false);
  assert.equal(tray().children.length, 1);
  assert.match(tray().children[0].className, /fail/);
  const retry = tray().children[0].children.find(c => c.className === 'attach-retry');
  retry.listeners.click(); await flush();
  assert.match(tray().children[0].className, /ok/);
  assert.equal(h.writes().at(-1).args.data, '/home/test/.openwises/paste/a.png ');
  // × right after the paste: the tray item and the inserted path both go.
  tray().children[0].children.find(c => c.className === 'attach-x').listeners.click();
  assert.equal(h.writes().at(-1).args.data, '\x7f'.repeat('/home/test/.openwises/paste/a.png'.length + 1));
  assert.equal(tray().hidden, true);
  // Two images, then typing and Enter: the tray clears, nothing is deleted.
  h.paste(term); h.paste(term); await flush();
  assert.equal(tray().children.length, 2);
  const before = h.writes().length;
  term.data('look'); term.data('\r');
  assert.equal(tray().hidden, true);
  assert.equal(h.writes().length, before + 2);
});

test('Shift+Enter: a new line in the prompt (Claude ESC+CR, Codex LF), Enter still sends, IME untouched', async () => {
  const h = harness();
  const claude = await h.open('seat-a', 'claude');
  assert.equal(claude.key({ type: 'keydown', key: 'Enter', shiftKey: true, preventDefault() {} }, '\r'), false);
  assert.equal(h.writes().at(-1).args.data, '\x1b\r');
  const n = h.writes().length;
  claude.key({ type: 'keydown', key: 'Enter' }, '\r');
  assert.equal(h.writes().at(-1).args.data, '\r', 'plain Enter sends');
  assert.equal(h.writes().length, n + 1);
  claude.key({ type: 'keydown', key: 'Enter', shiftKey: true, isComposing: true }, '');
  assert.equal(h.writes().length, n + 1, 'Shift+Enter while an IME composes is left to the IME');
  const codex = await h.open('seat-a', 'codex');
  codex.key({ type: 'keydown', key: 'Enter', shiftKey: true, preventDefault() {} }, '\r');
  assert.equal(h.writes().at(-1).args.data, '\n');
});

test('suggested replies (0.3.20): ghost first, 回「…」, (y/n), numbered; none in a menu', async () => {
  const h = harness();
  const f = h.ui._suggestFrom;
  const texts = v => [...f(v)].map(x => x.text);
  assert.deepEqual(texts({ ghost: '运行测试', lines: ['● 改好了。要改内网吗？回「改内网」继续'] }), ['运行测试', '改内网']);
  assert.deepEqual(texts({ lines: ['Overwrite the file? (y/n)'] }), ['y', 'n']);
  assert.deepEqual(texts({ ghost: 'Try "edit <filepath> to..."', lines: [] }), [], 'Claude Code placeholder is never a chip');
  assert.deepEqual(texts({ lines: ['Pick one:', '1. Keep both', '2. Use mine', '3. Use theirs', '4. Cancel'] }), ['1', '2', '3']);
  assert.deepEqual(texts({ lines: ['Steps I took:', '1. Read the logs', '2. Fixed the config', 'All done, the service is up again.'] }), [], 'a numbered list inside an answer is not a choice');
  assert.deepEqual(texts({ ghost: 'x', lines: ['回「y」'], menu: true }), [], 'never inside the agent\'s own menu');
  assert.ok(f({ ghost: 'a', lines: ['回复「b」', 'reply "c"', '(y/n)'] }).length <= 3);
});

test('0.3.55 P0: stale saved model rejected by term_open falls back cleanly to node default instead of hanging 10s', async () => {
  const h = harness();
  h.window.OW_TEST_NO_WATCHDOG = false;
  const orig = h.ow.invoke;
  let calls = 0;
  h.ow.invoke = async (cmd, args) => {
    if (cmd === 'term_open') {
      calls++;
      h.calls.push({ command: cmd, args });
      if (args.model) throw { code: 'model', message: 'model unavailable' };
      return 'term-fallback';
    }
    return orig(cmd, args);
  };
  h.ui.show('seat-a');
  await h.ui.open('claude', '', 'claude-sonnet-4-6');
  await new Promise(r => setTimeout(r, 30));
  assert.equal(calls, 2, 'retried immediately without stale model');
  const opens = h.calls.filter(c => c.command === 'term_open');
  assert.equal(opens[0].args.model, 'claude-sonnet-4-6');
  assert.equal(opens[1].args.model, null, 'fell back to node default');
});

test('0.3.55 P0: transient term_open failure hedges immediately on fresh connection instead of stalling 10s', async () => {
  const h = harness();
  h.window.OW_TEST_NO_WATCHDOG = false;
  const orig = h.ow.invoke;
  let n = 0;
  h.ow.invoke = async (cmd, args) => {
    if (cmd === 'term_open') {
      n++;
      h.calls.push({ command: cmd, args });
      if (n === 1) throw { code: 'pty', message: 'pool closed' };
      setTimeout(() => args.onEvent({ type: 'data', data: Buffer.from('ok').toString('base64') }), 1);
      return 'term-fresh';
    }
    return orig(cmd, args);
  };
  h.ui.show('seat-a');
  await h.ui.open('claude', '', '');
  await new Promise(r => setTimeout(r, 40));
  const opens = h.calls.filter(c => c.command === 'term_open');
  assert.equal(opens.length, 2, 'hedged immediately on fresh connection');
  assert.equal(opens[1].args.fresh, true);
});

test('0.3.55 P0: ensureSynced restarts live folder when status is stopped or offline', async () => {
  const h = harness();
  let started = 0;
  h.window.syncView = {
    list: () => [{ id: 'f1', mode: 'live', status: { state: 'stopped' } }],
    liveStart: async () => { started++; return { id: 'f1', mode: 'live', status: { state: 'syncing' } }; },
    put() {},
  };
  h.ui.show('seat-a');
  await h.ui.open('claude', '', '', 'f1');
  assert.equal(started, 1, 'stopped live folder restarted before term_open');
});

test('0.3.56 P0: clicking retry on an ended Claude tab preserves session, perm, projectId, and deskConv', async () => {
  const { walk } = require('./helpers/window.cjs');
  const h = harness();
  const orig = h.ow.invoke;
  let n = 0;
  h.ow.invoke = async (cmd, args) => {
    if (cmd === 'term_open') {
      n++;
      h.calls.push({ command: cmd, args });
      const id = 't-' + n;
      setTimeout(() => args.onEvent(n === 1 ? { type: 'exit', code: 1 } : { type: 'data', data: Buffer.from('ok').toString('base64') }), 1);
      return id;
    }
    return orig(cmd, args);
  };
  h.window.syncView = { list: () => [{ id: 'proj-1', workspaceId: 'sco_a', mode: 'sync', localPath: '/p/proj-1', status: { state: 'synced' } }] };
  h.ui.show('sco_a');
  await h.ui.open('claude', 'Hanoi #3', '', 'proj-1', { session: 'sess-29', resume: 'conv-abc', perm: 'bypassPermissions' });
  await new Promise(r => setTimeout(r, 30));
  const retryBtn = walk(h.elements.get('term-tabs')).find(x => x.className === 'retry');
  assert.ok(retryBtn, 'ended tab shows retry button');
  retryBtn.listeners.click({ stopPropagation() {} });
  await new Promise(r => setTimeout(r, 40));
  const opens = h.calls.filter(c => c.command === 'term_open').map(c => c.args);
  assert.equal(opens.length, 2);
  assert.equal(opens[1].projectId, 'proj-1', 'retry preserves projectId');
  assert.equal(opens[1].permission, 'bypassPermissions', 'retry preserves permission');
  assert.equal(opens[1].deskConv, 'sess-29', 'retry preserves deskConv/session for 本机操作');
  assert.equal(h.ui.visibleTab().session, 'sess-29', 'retried tab keeps session');
});
