'use strict';
// 0.3.68 local agent mode (「本机运行（不传文件）」): the production terminal controller with a fake IPC.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

const PID = '11111111-2222-4333-8444-555555555555';

function harness(reply) {
  const calls = [], terms = [], elements = new Map(), stored = {}, notices = [];
  const element = () => {
    const e = { children: [], listeners: {}, hidden: false, className: '',
      append(...children) { this.children.push(...children); },
      querySelector(sel) { const cls = sel.replace(/^\./, '').split('.')[0]; const walk = n => { for (const c of n.children || []) { if (c && String(c.className || '').split(' ').includes(cls)) return c; const r = c && walk(c); if (r) return r; } return null; }; return walk(this); },
      setAttribute() {}, remove() { this.removed = true; },
      addEventListener(name, fn) { this.listeners[name] = fn; } };
    Object.defineProperty(e, 'textContent', { get() { return this.text || ''; }, set(value) { this.text = value; (this.history = this.history || []).push(value); if (value === '') this.children = []; } });
    return e;
  };
  for (const id of ['terms', 'term-tabs', 'terms-empty', 'term-hint']) elements.set(id, element());
  const shell = element(); elements.get('terms').parentNode = shell;
  shell.insertBefore = n => { elements.set(n.id, n); notices.push(n); };
  class Terminal {
    constructor() { this.cols = 80; this.rows = 24; this.options = {}; this.textarea = element(); terms.push(this); }
    loadAddon() {} open(el) { this.el = el; } write(d) { (this.out = this.out || []).push(String(d)); } dispose() {}
    focus() {} attachCustomKeyEventHandler() {} onData() {} onResize() {}
  }
  let nextId = 0;
  const syncCalls = [];
  const window = { OW_TEST_NO_WATCHDOG: true, i18n: { t: key => key }, Terminal, FitAddon: { FitAddon: class { fit() {} } },
    syncView: { list: () => [{ id: PID, mode: 'local', localPath: '/home/u/proj', status: null }], liveStart: async (s, id) => { syncCalls.push(id); return null; } } };
  const context = vm.createContext({ window,
    localStorage: { getItem: k => stored[k] ?? null, setItem: (k, v) => { stored[k] = String(v); }, removeItem: k => { delete stored[k]; } },
    document: { getElementById: id => elements.get(id), createElement: element },
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    requestAnimationFrame: fn => fn(), ResizeObserver: class { observe() {} }, setTimeout: (fn, ms) => setTimeout(fn, Math.min(ms, 5)), clearTimeout, setInterval: (fn, ms) => setInterval(fn, Math.max(ms, 1000)), clearInterval,
    Uint8Array, TextDecoder, atob: text => Buffer.from(text, 'base64').toString('binary'),
    ow: { message: e => (e && e.message) || String(e), channel: fn => fn, async invoke(command, args) {
      calls.push({ command, args });
      if (reply && reply[command]) return reply[command](args, calls);
      if (command === 'term_open') return 'term-' + (++nextId);
    } }
  });
  Object.defineProperty(context, 'navigator', { get: () => globalThis.navigator });
  vm.runInContext(fs.readFileSync(path.join(__dirname, '../ui/terminals.js'), 'utf8'), context);
  const ui = window.terminals;
  ui.init({});
  ui.show('seat-a');
  return { calls, terms, ui, syncCalls, notices, opens: () => calls.filter(c => c.command === 'term_open') };
}
const flush = async () => { for (let i = 0; i < 8; i++) await new Promise(setImmediate); };

test('a local conversation opens locally: no folder sync, local flag sent, no parallel hedge', async () => {
  const h = harness();
  await h.ui.open('claude', '', '', PID, { local: true, perm: 'acceptEdits' }); await flush();
  const o = h.opens();
  assert.equal(o.length, 1);
  assert.equal(o[0].args.local, true);
  assert.equal(o[0].args.projectId, PID);
  assert.equal(o[0].args.permission, 'acceptEdits');
  assert.deepEqual(h.syncCalls, [], 'no file goes to the node');
  assert.equal(h.ui.activeRun(), 'local');
});

test('a cloud conversation keeps the old path (folder copied to the node)', async () => {
  const h = harness();
  await h.ui.open('claude', '', '', PID, { perm: 'acceptEdits' }); await flush();
  assert.deepEqual(h.syncCalls, [PID]);
  assert.equal(h.opens()[0].args.local, undefined);
  assert.equal(h.ui.activeRun(), 'cloud');
});

test('local mode applies to Claude with a folder only', async () => {
  const h = harness();
  await h.ui.open('codex', '', '', PID, { local: true }); await flush();
  assert.equal(h.opens()[0].args.local, undefined);
  const g = harness();
  await g.ui.open('claude', '', '', null, { local: true }); await flush();
  assert.equal(g.opens()[0].args.local, undefined);
});

test('Claude Code missing: one install button, then the conversation starts', async () => {
  let n = 0;
  const h = harness({
    term_open: () => { if (++n === 1) { const e = new Error('missing'); e.code = 'local_agent_missing'; throw e; } return 'term-ok'; },
    local_agent_install: args => { args.onProgress({ done: 50, total: 100 }); return '2.1.345'; },
  });
  await h.ui.open('claude', '', '', PID, { local: true }); await flush();
  const term = h.terms.at(-1);
  const box = term.el.children.find(c => String(c.className).includes('term-notice'));
  assert.ok(box, 'install notice shown');
  const btn = box.children.find(c => c.listeners && c.listeners.click);
  assert.equal(btn.textContent, 'run.install');
  btn.listeners.click(); await flush();
  assert.equal(h.calls.filter(c => c.command === 'local_agent_install').length, 1);
  assert.equal(h.opens().length, 2);
  assert.equal(h.opens()[1].args.local, true);
});

test('switching 本机运行 ⇄ 云端运行 restarts without resume and tells the session', async () => {
  const events = [];
  const h = harness();
  h.ui.init({ onTab: ev => events.push(ev) });
  await h.ui.open('claude', '', '', PID, { local: true, session: 's1' }); await flush();
  await h.ui.switchRun('cloud'); await flush();
  const o = h.opens();
  assert.equal(o.length, 2);
  assert.equal(o[1].args.local, undefined);
  assert.equal(o[1].args.resume, null);
  assert.ok(events.some(e => e.type === 'run' && e.run === 'cloud' && e.session === 's1'));
  assert.equal(h.calls.filter(c => c.command === 'term_close').length, 1);
});

test('the one-time notice is shown once', async () => {
  const h = harness();
  await h.ui.open('claude', '', '', PID, { local: true }); await flush();
  await h.ui.open('claude', '', '', PID, { local: true }); await flush();
  const said = h.notices.flatMap(n => n.history || []).filter(x => x === 'run.notice');
  assert.equal(said.length, 1);
});

test('new conversations with a folder default to 本机运行; strings exist in every language', () => {
  const sv = fs.readFileSync(path.join(__dirname, '../ui/sessions-view.js'), 'utf8');
  assert.match(sv, /s\.run = opts\.run === 'cloud' \? 'cloud' : 'local'/);
  const keys = ['run.label', 'run.local', 'run.cloud', 'run.tipLocal', 'run.tipCloud', 'run.notice', 'run.missing', 'run.install', 'run.installing'];
  const i18n = fs.readFileSync(path.join(__dirname, '../ui/i18n.js'), 'utf8');
  for (const k of keys) assert.equal(i18n.split("'" + k + "'").length - 1, 2, k + ' in zh and en');
  for (const l of ['vi', 'fr', 'de', 'es', 'id', 'th', 'lo']) {
    const s = fs.readFileSync(path.join(__dirname, '../ui/lang/' + l + '.js'), 'utf8');
    for (const k of keys) assert.ok(s.includes('"' + k + '"'), k + ' in ' + l);
  }
  const html = fs.readFileSync(path.join(__dirname, '../ui/index.html'), 'utf8');
  assert.match(html, /id="term-run"/);
  assert.doesNotMatch(html, /data-nav="chat"/);
});
