'use strict';
// 0.3.61 (repeated many times): the old chat page (「← 返回对话」, 「+ 新对话」, 「搜索对话」, its 新对话 pane)
// was removed for good. Conversations are the terminal conversations under 「我的席位」. Never restore it.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');
const UI = path.join(__dirname, '..', 'ui');
test('the old chat page cannot come back: not loaded, no view, no nav entry, no way to open it', () => {
  const html = fs.readFileSync(path.join(UI, 'index.html'), 'utf8');
  for (const bad of ['chat/chat.js', 'chat/markdown.js', 'chat/chat.css', 'id="view-chat"', 'id="chat-root"', 'id="open-simple-chat"', 'data-view="chat"']) assert.ok(!html.includes(bad), bad);
  const app = fs.readFileSync(path.join(UI, 'app.js'), 'utf8');
  assert.ok(/if \(view === 'chat'\) view = 'mine';/.test(app), 'go("chat") opens the terminal conversations');
  // 0.3.64 (Kris): no 「对话」 nav item at all (it only repeated the conversation list under 「我的席位」), in any language.
  for (const bad of ['data-conv-nav', 'data-i18n="nav.chat"']) assert.ok(!html.includes(bad), bad);
  for (const f of ['i18n.js', ...fs.readdirSync(path.join(UI, 'lang')).map(x => 'lang/' + x)]) assert.ok(!/["']nav\.chat["']/.test(fs.readFileSync(path.join(UI, f), 'utf8')), f + ' still has nav.chat');
  for (const f of fs.readdirSync(UI).filter(f => f.endsWith('.js') && f !== 'app.js' && f !== 'i18n.js')) {
    const s = fs.readFileSync(path.join(UI, f), 'utf8');
    assert.ok(!/owChat\.(mount|show)\(/.test(s), f + ' opens the old chat');
  }
});
