const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const root = path.join(__dirname, '..');
test('release app, Rust runtime and package metadata versions agree', () => {
 const read = f => fs.readFileSync(path.join(root,f),'utf8');
 const version = JSON.parse(read('app/tauri.conf.json')).version;
 assert.equal(JSON.parse(read('package.json')).version,version);
 const lock=JSON.parse(read('package-lock.json'));
 assert.equal(lock.version,version); assert.equal(lock.packages[''].version,version);
 assert.equal(read('Cargo.toml').match(/^version = "([^"]+)"/m)[1],version);
 for(const name of ['openwises-desktop','ow-core','ow-chat','ow-sync','ow-release']) {
  const block=read('Cargo.lock').split('[[package]]').find(x=>x.includes('name = "'+name+'"'));
  assert.ok(block,name);assert.equal(block.match(/version = "([^"]+)"/)[1],version,name);
 }
});
