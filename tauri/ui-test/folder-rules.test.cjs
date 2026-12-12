const test = require('node:test');
const assert = require('node:assert/strict');
const { isHomeOrRoot } = require('../ui/folder-rules.js');
test('home folders and volume roots are refused; project folders are not (0.3.40)', () => {
  for (const p of ['/', '~', '/Users/alice', '/Users/alice/', '/home/alice', '/root', 'C:\\', 'C:', 'C:\\Users\\alice', 'c:/Users/alice', '/Volumes/Data', '\\\\?\\C:\\Users\\alice'])
    assert.equal(isHomeOrRoot(p), true, p);
  for (const p of ['/Users/alice/Projects', '/Users/alice/Projects/Openwises Project', '/home/alice/work', 'C:\\Users\\alice\\Documents\\site', '/Volumes/Data/site', '/tmp/ow-e2e/big-local'])
    assert.equal(isHomeOrRoot(p), false, p);
});
