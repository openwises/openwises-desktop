// every notice that sends the user somewhere carries a button/link that goes there.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const i18n = require('../ui/i18n.js');
const { makeWindow, walk } = require('./helpers/window.cjs');

// Places a notice can point at, and labels that are the place itself (nav items, buttons, titles).
const PLACE = /「(我的节点|全球节点列表|一键诊断|设置|用户中心|网络|最近删除)」|设置 →|设置里|用户中心/;
const NAMES = /^(nav\.|mine\.title$|mine\.browse$|browse\.title$|settings\.diag$|settings\.title$|go\.|chat\.toNodes$|conv\.rm\.doneCloud$|conv\.rm\.trashNote$|perm\.settingsNote$|perm\.switch)/;

test('every string that mentions a place is listed with an action in i18n ACTIONS', () => {
  const missing = Object.entries(i18n.STRINGS.zh).filter(([k, v]) => PLACE.test(v) && !NAMES.test(k) && !(k in i18n.ACTIONS)).map(([k, v]) => k + ' = ' + v.slice(0, 60));
  assert.deepEqual(missing, [], 'add an action (i18n ACTIONS) and render its button');
  for (const [k, v] of Object.entries(i18n.ACTIONS)) assert.ok(k in i18n.STRINGS.zh || k.startsWith('chat.'), k), assert.match(v, /^(connect|diagnose|browse|settings|self|help:[a-z-]+(#[a-z-]+)?)$/, k);
});

test('the guide boxes carry their in-app action next to the help link', () => {
  const html = fs.readFileSync(path.join(__dirname, '../ui/index.html'), 'utf8');
  assert.ok(/data-i18n="guide\.short"><\/span> <button[^>]*data-go="diagnose"/.test(html));
  assert.ok(/data-i18n="guide\.shortStart"><\/span> <button[^>]*data-go="browse"/.test(html));
});
