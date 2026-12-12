// Workspace readiness codes from nodes are never shown raw: every code a node
// reports has plain zh and EN words (owner 2026-11-14).
const test = require('node:test');
const assert = require('node:assert');
const i18n = require('../ui/i18n.js');

const NODE_CODES = ['account_inactive', 'account_expired', 'ssh_not_allowed', 'ssh_not_configured',
  'ssh_account_not_ready', 'ssh_public_key_missing', 'platform_url_not_configured'];

test('every node readiness code has plain words in both languages', () => {
  for (const c of NODE_CODES) {
    assert.ok(i18n.has('miss.' + c), c);
    for (const l of ['zh', 'en']) {
      const s = i18n.STRINGS[l]['miss.' + c];
      assert.ok(s && !s.includes(c) && !/_/.test(s), l + ' ' + c);
    }
  }
  assert.ok(!i18n.has('miss.something_new'));
  assert.ok(i18n.STRINGS.zh['miss.details'] === '详情');
});
