'use strict';
// 0.3.63: 「输入诊断」 records event types, key kinds, timings, lengths and byte counts - never characters.
const test = require('node:test');
const assert = require('node:assert/strict');
global.window = globalThis; global.TextEncoder = require('node:util').TextEncoder;
require('../ui/input-diag.js');
test('input diagnostics keep no typed characters and end by themselves', () => {
  const D = window.owInputDiag; let got = null;
  D.start(60000, lines => { got = lines; });
  D.event({ type: 'keydown', code: 'KeyA', keyCode: 65, isComposing: false, shiftKey: true }, 'claude');
  D.event({ type: 'compositionend', data: '你好世界' }, 'claude');
  D.event({ type: 'input', inputType: 'insertText', data: 'secret 密码', isComposing: false });
  D.sent('你好 hello');
  D.sent('\r');
  const lines = D.stop();
  const all = lines.join('\n');
  assert.deepEqual(got, lines);
  for (const bad of ['你', '好', 'secret', '密码', 'hello', 'KeyA', '=65']) assert.ok(!all.includes(bad), bad);
  assert.ok(/keydown tab=claude k=letter k229=0 ic=0 mod=S/.test(all), all);
  D.start(1000); D.event({ type: 'keydown', code: 'Space', keyCode: 32, timeStamp: 1e12 }); assert.ok(/ ts=\d+ /.test(D.stop().join('\n')));
  assert.ok(/compositionend tab=claude l=4/.test(all) && /it=insertText l=9/.test(all) && /sent n=\d+ chars=8 cat=cjk\+ascii\+space/.test(all) && /cat=enter/.test(all));
  assert.equal(D.active(), false);
});

test('key kinds never name the key', () => {
  const K = window.owInputDiag.keyClass;
  assert.equal(K({ code: 'KeyN', keyCode: 78 }), 'letter');
  assert.equal(K({ code: 'Digit3', keyCode: 51 }), 'digit');
  assert.equal(K({ code: 'Space', keyCode: 32 }), 'space');
  assert.equal(K({ code: 'ShiftLeft', keyCode: 16 }), 'shift');
  assert.equal(K({ code: 'MetaRight', keyCode: 93 }), 'meta');
  assert.equal(K({ code: 'ControlLeft', keyCode: 17 }), 'ctrl');
  assert.equal(K({ code: 'Comma', keyCode: 188 }), 'punct');
  assert.equal(K({ code: '', keyCode: 229 }), 'ime');
  assert.equal(K({ code: '', keyCode: 70 }), 'letter');
});
