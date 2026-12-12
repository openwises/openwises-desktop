'use strict';
// 0.3.61 (macOS Pinyin): the input-method state machine (ui/ime-input.js) fed with the event
// sequences macOS WebKit sends for Pinyin - Simplified: Space / number / Enter commits, the committing
// key delivered late as a plain key, Shift toggling 中/英 mid-composition and back, punctuation
// committed with a candidate, a repeated insertText commit, and typing faster than the echo.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

function load() {
  const ctx = { window: {} }; vm.createContext(ctx);
  vm.runInContext(fs.readFileSync(path.join(__dirname, '../ui/ime-input.js'), 'utf8'), ctx, { filename: 'ime-input.js' });
  return ctx.window.owIme;
}
const owIme = load();

// A terminal stand-in: the cursor cell, a clock, and what reached the agent.
function rig(x = 2, y = 5) {
  const r = { t: 1000, cur: { x, y, cols: 80, rows: 24 }, sent: [] };
  r.ime = owIme.create({ now: () => r.t, cursor: () => ({ ...r.cur }), send: d => { r.sent.push(d); r.ime.typed(d); } });
  // macOS WebKit order for one Pinyin word: keydown 229 per letter, marked text updates, then the commit.
  r.compose = (letters, commit) => {
    const v = [];
    for (let i = 0; i < letters.length; i++) {
      v.push(r.ime.key({ type: 'keydown', key: letters[i], keyCode: 229, isComposing: i > 0 }));
      if (i === 0) r.ime.compositionStart();
      assert.equal(r.ime.input({ inputType: 'insertCompositionText', data: letters.slice(0, i + 1), isComposing: true }), false);
      r.t += 30;
    }
    assert.ok(v.every(k => k === 'ime'), 'no key is encoded while composing');
    if (commit !== undefined) r.ime.compositionEnd(commit);
  };
  r.echo = text => { r.cur.x += owIme.approxWidth(text); r.ime.output(); };
  return r;
}

test('Space commit: the committed text is sent once and the late plain Space is swallowed', () => {
  const r = rig();
  r.compose('nihao');
  assert.deepEqual(r.sent, [], 'nothing reaches the agent during the composition');
  r.ime.compositionEnd('你好');
  assert.deepEqual(r.sent, ['你好']);
  r.t += 2;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', code: 'Space', keyCode: 32 }), 'commit-key');
  assert.equal(r.ime.key({ type: 'keyup', key: ' ', keyCode: 32 }), 'pass');
  // A real space typed afterwards goes through.
  r.t += 150;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32 }), 'pass');
});

test('number and Enter commits: the late digit / Enter never reach the agent', () => {
  const r = rig();
  r.compose('shijie', '世界'); r.t += 1;
  assert.equal(r.ime.key({ type: 'keydown', key: '1', code: 'Digit1', keyCode: 49 }), 'commit-key');
  r.t += 200; r.compose('hello', 'hello'); r.t += 1;
  assert.equal(r.ime.key({ type: 'keydown', key: 'Enter', keyCode: 13 }), 'commit-key');
  r.t += 200;
  assert.equal(r.ime.key({ type: 'keydown', key: 'Enter', keyCode: 13 }), 'pass', 'a later Enter submits');
  assert.deepEqual(r.sent, ['世界', 'hello']);
});

test('Shift toggles 中→英 mid-composition and back: letters once, no stray space, English typed after it', () => {
  const r = rig();
  r.compose('hel');
  // Shift down while composing (modifier, isComposing), Shift up: the IME commits the raw letters.
  assert.equal(r.ime.key({ type: 'keydown', key: 'Shift', keyCode: 16, shiftKey: true, isComposing: true }), 'ime');
  r.ime.compositionEnd('hel');
  assert.equal(r.ime.key({ type: 'keyup', key: 'Shift', keyCode: 16 }), 'pass');
  // English mode: a Space a moment later is the user's own space (encoded by the terminal), letters too.
  r.t += 120;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32 }), 'pass');
  assert.equal(r.ime.key({ type: 'keydown', key: 'w', keyCode: 87 }), 'pass');
  // Shift alone toggles back to Chinese: nothing is sent, the next word composes normally.
  r.t += 200;
  assert.equal(r.ime.key({ type: 'keydown', key: 'Shift', keyCode: 16, shiftKey: true }), 'pass');
  assert.equal(r.ime.key({ type: 'keyup', key: 'Shift', keyCode: 16 }), 'pass');
  r.compose('zhong', '中'); r.t += 1;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32 }), 'commit-key');
  assert.deepEqual(r.sent, ['hel', '中']);
  // A Shift toggle right after a commit (no composition) is not a commit key and sends nothing.
  r.compose('wen', '文');
  assert.equal(r.ime.key({ type: 'keydown', key: 'Shift', keyCode: 16, shiftKey: true }), 'pass');
  assert.deepEqual(r.sent, ['hel', '中', '文']);
});

test('text the IME inserts outside a composition goes once; a repeated commit does not', () => {
  const r = rig();
  r.compose('bendi', '本地');
  // The candidate and 「？」 in one keystroke: keyCode 229 after compositionend, then insertText.
  assert.equal(r.ime.key({ type: 'keydown', key: '?', keyCode: 229, shiftKey: true }), 'ime');
  assert.equal(r.ime.input({ inputType: 'insertText', data: '？' }), true);
  // Some WebKit builds repeat the commit as an insertText right after compositionend.
  r.compose('ni', '你');
  assert.equal(r.ime.input({ inputType: 'insertText', data: '你' }), false);
  // English mode of the IME (keyCode 229, no composition): letters arrive as insertText.
  r.t += 400;
  assert.equal(r.ime.key({ type: 'keydown', key: 'a', keyCode: 229 }), 'ime');
  assert.equal(r.ime.input({ inputType: 'insertText', data: 'a' }), true);
  assert.equal(r.ime.input({ inputType: 'insertText', data: 'b' }, true), false, 'already sent by the keypress path');
  assert.deepEqual(r.sent, ['本地', '？', '你', 'a']);
});

test('an IME-handled Backspace outside a composition deletes once; one that cancels a composition does not', () => {
  const r = rig();
  r.ime.key({ type: 'keydown', key: 'Backspace', keyCode: 229 });
  assert.equal(r.ime.input({ inputType: 'deleteContentBackward' }), true);
  assert.deepEqual(r.sent, ['\x7f']);
  r.compose('n');
  r.ime.key({ type: 'keydown', key: 'Backspace', keyCode: 229, isComposing: true });
  r.ime.compositionEnd('');
  assert.equal(r.ime.input({ inputType: 'deleteContentBackward' }), false);
  assert.deepEqual(r.sent, ['\x7f'], 'cancelling the pinyin deletes nothing already typed');
});

test('typing faster than the echo: the next composition starts after the unechoed text (CJK = 2 cells)', () => {
  const r = rig(2, 5);
  r.compose('nihao', '你好');
  // The agent has not echoed 你好 yet: the cursor is still at column 2.
  r.compose('a');
  assert.deepEqual({ ...r.ime.state.anchor }, { x: 6, y: 5 }, '2 + 你好 (4 cells)');
  r.ime.compositionEnd('啊');
  // Partial echo: 你 drawn, cursor 2 -> 4; 好啊 still pending.
  r.echo('你');
  assert.deepEqual({ ...r.ime.next() }, { x: 8, y: 5 });
  r.echo('好啊');
  assert.equal(r.ime.state.pending, null, 'all echoed');
  assert.deepEqual({ ...r.ime.next() }, { x: 8, y: 5 });
  // A redraw that moves the cursor elsewhere ends the tracking (the cursor is the truth again).
  r.compose('ma', '吗'); r.cur.y = 9; r.cur.x = 0; r.ime.output();
  assert.equal(r.ime.state.pending, null);
  // A spinner redraw that returns the cursor to the same cell keeps it.
  r.cur = { x: 10, y: 5, cols: 80, rows: 24 }; r.compose('ba', '吧'); r.ime.output();
  assert.deepEqual({ ...r.ime.next() }, { x: 12, y: 5 });
  // Old pending text is forgotten after 3 s without an echo.
  r.t += 3500; assert.deepEqual({ ...r.ime.next() }, { x: 10, y: 5 });
});

test('the anchor wraps at the right edge and control input resets the tracking', () => {
  const r = rig(77, 3);
  r.compose('zhongwen', '中文');
  r.compose('a');
  assert.deepEqual({ ...r.ime.state.anchor }, { x: 1, y: 4 });
  r.ime.compositionEnd('');
  r.ime.typed('\r');
  assert.equal(r.ime.state.pending, null);
});

test('cell widths: CJK, full-width punctuation and Hangul are 2, ASCII 1', () => {
  assert.equal(owIme.approxWidth('你好？！，'), 10);
  assert.equal(owIme.approxWidth('hello world'), 11);
  assert.equal(owIme.approxWidth('한글'), 4);
});

// 0.3.64: the commit-key decision by the events' own times (press time vs the compositionend time).
test('event times: a commit key pressed before compositionend is swallowed even when delivered >40 ms late', () => {
  const r = rig();
  r.compose('nihao'); r.ime.compositionEnd('你好', true, 5000);
  r.t += 120; // delivered late (busy main thread)
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', code: 'Space', keyCode: 32, timeStamp: 4999 }), 'commit-key');
  assert.equal(r.ime.state.byTime, true);
  assert.deepEqual(r.sent, ['你好']);
});

test('event times: a real key pressed right after the commit (<40 ms) reaches the agent', () => {
  const r = rig();
  r.compose('shijie'); r.ime.compositionEnd('世界', true, 5000);
  r.t += 15;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', code: 'Space', keyCode: 32, timeStamp: 5015 }), 'pass');
  r.compose('ok'); r.ime.compositionEnd('ok', true, 6000); r.t += 1;
  assert.equal(r.ime.key({ type: 'keydown', key: 'Enter', keyCode: 13, timeStamp: 6003 }), 'commit-key', 'within the 5 ms slack: same press');
  r.compose('a'); r.ime.compositionEnd('a', true, 7000); r.t += 1;
  assert.equal(r.ime.key({ type: 'keydown', key: '1', code: 'Digit1', keyCode: 49, timeStamp: 7006 }), 'pass', 'pressed after the commit');
});

test('event times unusable (0, missing, other clock): the 40 ms fallback decides', () => {
  const r = rig();
  r.compose('nihao'); r.ime.compositionEnd('你好', true, 0); r.t += 2;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32, timeStamp: 5000 }), 'commit-key');
  assert.equal(r.ime.state.byTime, false);
  r.compose('shi'); r.ime.compositionEnd('是', true, 5000); r.t += 60;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32, timeStamp: 1.7e12 }), 'pass', 'epoch-ms vs performance-ms: fallback, 60 ms is a real key');
  r.compose('ma'); r.ime.compositionEnd('吗', true, 9000); r.t += 2;
  assert.equal(r.ime.key({ type: 'keydown', key: ' ', keyCode: 32 }), 'commit-key', 'no timeStamp on the key: fallback');
});
