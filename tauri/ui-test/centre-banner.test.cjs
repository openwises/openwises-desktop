const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk } = require('./helpers/window.cjs');

// 0.3.35: the offline banner is actionable (reason, 重新连接, N 秒后自动重试, 诊断 ↗), appears once
// per condition even when two offline signals arrive, is never repeated by a card, and goes by itself.
function setup() {
  const w = makeWindow(), { ctx } = w;
  let online = false, lists = 0;
  ctx.OW_FAKE = {
    invoke: async cmd => {
      if (cmd === 'centre_reason') return 'proxy';
      if (cmd === 'subscriptions_list') { lists++; if (!online) throw { code: 'network', message: 'x' }; return []; }
      return null;
    },
    listen() {}, channel() { return {}; },
  };
  ctx.clearInterval = () => {};
  w.load('bridge.js');
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => null, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => null, label: () => '' };
  w.load('app.js');
  return { w, ctx, goOnline: () => { online = true; }, lists: () => lists };
}
const tick = () => new Promise(r => setImmediate(r));
const find = (node, cls) => walk(node).filter(x => (x.className || '').split(' ').includes(cls));

test('two offline signals render ONE banner with reason, reconnect, countdown and diagnose; the card stays empty', async () => {
  for (const lang of ['zh', 'en']) {
    const { w, ctx, goOnline } = setup();
    ctx.i18n.set(lang);
    const t = ctx.i18n.t, banner = w.doc.getElementById('centre-banner'), card = w.doc.getElementById('mine-status');
    // signal 1: a command fails with a network error; its caller writes the same sentence to the card
    await ctx.ow.invoke('subscriptions_list').catch(e => { card.textContent = ctx.ow.message(e); });
    // signal 2: another component reports the same condition
    ctx.owCentreDown();
    await tick(); await tick();
    assert.equal(banner.hidden, false);
    assert.equal(find(banner, 'centre-text').length, 1, 'exactly one banner text');
    assert.ok(banner.textContent.includes(t('centre.down')) && banner.textContent.includes(t('centre.why.proxy')), banner.textContent);
    assert.equal(find(banner, 'centre-retry').length, 1, 'one 重新连接 button');
    assert.ok(banner.textContent.includes(t('centre.retryIn', { n: 5 })), 'countdown shown');
    assert.equal(find(banner, 'centre-diag').length, 1, 'diagnose link');
    assert.equal(card.textContent, '', 'the card never repeats the banner');
    // reconnect: spinner while trying, then the banner disappears by itself
    goOnline();
    const btn = find(banner, 'centre-retry')[0];
    btn.listeners.click();
    assert.ok(find(banner, 'spin').length === 1 && banner.textContent.includes(t('centre.retrying')), 'spinner while trying');
    await tick(); await tick();
    assert.equal(banner.hidden, true, 'banner gone after reconnecting');
    assert.equal(ctx.owApp.state.centre, null);
  }
});

test('a failed manual retry keeps the single banner and schedules the next automatic try', async () => {
  const { w, ctx, lists } = setup();
  ctx.i18n.set('zh');
  const banner = w.doc.getElementById('centre-banner');
  ctx.owCentreDown(); ctx.owCentreDown();
  await tick();
  const before = lists();
  find(banner, 'centre-retry')[0].listeners.click();
  await tick(); await tick();
  assert.equal(lists(), before + 1, 'one try per click');
  assert.equal(banner.hidden, false);
  assert.equal(find(banner, 'centre-text').length, 1);
  assert.ok(banner.textContent.includes('秒后自动重试') && banner.textContent.includes('代理没有运行'), banner.textContent);
});
