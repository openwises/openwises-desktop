const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');

// 0.3.57: a chat that cannot reach the node gateway sends a diagnostics report
// (chat_problem) from the places where the chat shows the error: models, open, send, regenerate.
test('chat gateway and store errors are reported', () => {
  const src = fs.readFileSync(path.join(__dirname, '../ui/chat/chat.js'), 'utf8');
  assert.match(src, /ow\.invoke\('chat_problem', \{ code: c \}\)/);
  for (const call of ["ow.invoke('chat_models'", "ow.invoke('chat_regenerate'", "C.open = { state: 'error'"]) {
    const i = src.indexOf(call); assert.ok(i >= 0, call);
    const line = src.slice(src.lastIndexOf('\n', i) + 1, src.indexOf('\n', i));
    assert.match(line, /reportProblem\(e\)/, 'not reported: ' + call);
  }
});
