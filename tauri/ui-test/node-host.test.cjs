const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk, Element } = require('./helpers/window.cjs');
Element.prototype.replaceChildren = function (...k) { this._text = ''; this.children = k; };
const flush = () => new Promise(r => setImmediate(r));

async function setup(lang, deployed) {
  const w = makeWindow();
  w.doc.createTextNode = t => String(t);
  let listener = null, resolveCheck;
  w.ctx.i18n.set(lang);
  w.ctx.ow = { message: e => e.message, listen: (n, f) => { listener = f; },
    invoke: async cmd => {
      if (cmd === 'node_host_status') return { host: 'mac', saved: deployed ? { installed_at: 1795300000, node_no: 7, autostart: 'ok', power_consent: true, last: { mode: 'install', attempt: 3, exit: 0, reason: '', at: 1795300000 } } : {} };
      if (cmd === 'node_host_node') return deployed ? { installed: true, status: deployed, docker: true, connected: true, node_no: 7 } : { installed: false, status: '', docker: true };
      if (cmd === 'node_host_check') return new Promise(r => { resolveCheck = r; });
      return null; } };
  w.load('node-host.js');
  const root = w.doc.createElement('div');
  w.ctx.owNodeHost.mount(root);
  await flush();
  return { w, root, emit: ev => listener(ev), finish: c => resolveCheck(c) };
}
const byClass = (r, c) => walk(r).filter(x => typeof x.className === 'string' && x.className.split(' ').includes(c));

for (const [lang, val, verdict] of [['zh', '版本 27.3', '✓ 这台 Mac 可以运行节点。'], ['en', 'version 27.3', '✓ This Mac can run a node.']]) {
  test('node-host check rows show one language, a label and a verdict (' + lang + ')', async () => {
    const t = await setup(lang);
    const btn = walk(t.root).find(x => x.tagName === 'button' && /检查这台电脑|Check this computer/.test(x.textContent));
    const p = btn.onclick();
    t.emit({ kind: 'line', text: 'OpenWises node host installer 1.0.14 / OpenWises 节点安装程序 1.0.14' });
    t.emit({ kind: 'line', text: 'Docker Desktop licence: free for personal use / Docker Desktop 许可：个人免费' });
    t.emit({ kind: 'check', id: 'os', status: 'ok', detail: '版本 27.3 / version 27.3' });
    t.emit({ kind: 'check', id: 'docker', status: 'warn', detail: 'macOS 27.3 / macOS 27.3' });
    t.finish(0); await p; await flush();
    const rows = byClass(t.root, 'node-host-row');
    assert.equal(rows.length, 2);
    assert.equal(byClass(rows[0], 'value')[0].textContent, val);
    assert.equal(byClass(rows[1], 'value')[0].textContent, 'macOS 27.3');
    assert.equal(byClass(rows[0], 'label')[0].textContent, lang === 'zh' ? '系统' : 'System');
    assert.equal(byClass(t.root, 'node-host-meta')[0].textContent, (lang === 'zh' ? '安装程序 ' : 'Installer ') + '1.0.14');
    assert.ok(byClass(t.root, 'node-host-log')[0].textContent.includes(lang === 'zh' ? '许可' : 'licence'), 'details keep the lines, in one language');
    assert.equal(byClass(t.root, 'node-host-status')[0].textContent, verdict);
  });
}

test('node-host summary: 第 N 次 with a one-language reason; Docker not ready offers 继续部署', async () => {
  const t = await setup('zh');
  t.emit({ kind: 'summary', mode: 'install', attempt: 2, reason: 'Docker 没有启动完成 / Docker did not finish starting' });
  assert.equal(byClass(t.root, 'node-host-last')[0].textContent, '第 2 次部署 · 原因：Docker 没有启动完成');
  const deploy = walk(t.root).find(x => x.tagName === 'button' && x.textContent === '开始部署');
  assert.equal(deploy.disabled, true, 'deploy waits for the power consent');
  const cb = walk(t.root).find(x => x.tagName === 'input' && x.type === 'checkbox');
  cb.checked = true; cb.listeners.change();
  assert.equal(deploy.disabled, false);
  const orig = t.w.ctx.ow.invoke;
  t.w.ctx.ow.invoke = async cmd => cmd === 'node_host_install' ? 6 : orig(cmd);
  await deploy.onclick(); await flush();
  assert.equal(deploy.textContent, 'Docker 已就绪，继续部署');
  assert.ok(byClass(t.root, 'node-host-status')[0].textContent.includes('Accept'));
});

test('OWCHECK details with a TAB: English before it, Chinese after it', async () => {
  const t = await setup('zh');
  t.emit({ kind: 'check', id: 'docker-download', status: 'ok', detail: 'Downloaded 40%\t已下载 40%' });
  t.emit({ kind: 'check', id: 'docker-download', status: 'ok', detail: 'Downloaded 50%\t已下载 50%' });
  const rows = byClass(t.root, 'node-host-row');
  assert.equal(rows.length, 1, 'the same id updates one row');
  assert.equal(byClass(rows[0], 'value')[0].textContent, '已下载 50%');
  assert.equal(byClass(rows[0], 'label')[0].textContent, '下载 Docker Desktop');
});

test('the card follows a language switch: rows, details and the outcome are rebuilt in EN', async () => {
  const t = await setup('zh');
  t.emit({ kind: 'check', id: 'os', status: 'ok', detail: 'macOS 27.3\tmacOS 27.3（Apple M4）' });
  t.emit({ kind: 'line', text: '只有中文的一行' });
  t.emit({ kind: 'line', text: 'Docker started / Docker 已启动' });
  t.w.ctx.i18n.set('en');
  t.w.ctx.owNodeHost.relabel();
  const rows = byClass(t.root, 'node-host-row');
  assert.equal(byClass(rows[0], 'label')[0].textContent, 'System');
  assert.equal(byClass(rows[0], 'value')[0].textContent, 'macOS 27.3');
  assert.equal(byClass(t.root, 'node-host-log')[0].textContent, 'Docker started');
  assert.ok(!walk(t.root).some(x => typeof x === 'string' ? /[\u3400-\u9fff]/.test(x) : (x._text && /[\u3400-\u9fff]/.test(x._text))), 'no Chinese text left in EN');
});

test('a deployed node opens as deployed: 本机节点 #7 · 运行中, no first-time deploy flow', async () => {
  const t = await setup('zh', 'running');
  await flush(); await flush();
  assert.equal(byClass(t.root, 'node-host-dephead')[0].textContent, '本机节点 #7 · 运行中');
  const deploy = walk(t.root).find(x => x.tagName === 'button' && x.textContent === '开始部署');
  assert.equal(deploy.hidden, true);
  const names = walk(t.root).filter(x => x.tagName === 'button' && !x.hidden).map(x => x.textContent);
  assert.ok(names.includes('停止') && names.includes('重新检查') && names.includes('修复/更新') && names.includes('从这台电脑移除节点'), names.join(','));
  const facts = byClass(t.root, 'node-host-facts')[0].textContent;
  assert.ok(facts.includes('已开启') && facts.includes('已同意修改') && facts.includes('部署 · 成功'), facts);
  const t2 = await setup('zh', 'exited'); await flush(); await flush();
  assert.equal(byClass(t2.root, 'node-host-dephead')[0].textContent, '本机节点 #7 · 已停止');
  assert.ok(walk(t2.root).some(x => x.tagName === 'button' && x.textContent === '启动'));
});
