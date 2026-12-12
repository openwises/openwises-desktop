'use strict';
// 0.3.39 window bar: 「Claude 正在操作 · <action> · 停止 Esc」 + 「点击即可接管」; after take-over
// 「你已接管 · 继续 / 结束」. It follows the target window (Rust moves it) and never takes the focus.
(function () {
  const { t } = window.i18n;
  try { window.i18n.set(new URLSearchParams(location.search).get('lang') || 'en'); } catch {}
  const $ = id => document.getElementById(id);
  let last = '';
  const paint = () => { $('what').textContent = t('desk.bar.doing', { a: last || t('desk.a.screenshot') }); };
  $('take').textContent = t('desk.bar.take'); $('stop').textContent = t('desk.bar.stop');
  $('taken-what').textContent = t('desk.bar.taken'); $('resume').textContent = t('desk.bar.resume'); $('end').textContent = t('desk.bar.end');
  paint();
  // Safe actions act on press (as on the pill): 停止, 接管 and 结束 never need a full click.
  $('stop').addEventListener('pointerdown', () => ow.invoke('desk_stop').catch(() => {}));
  $('take').addEventListener('pointerdown', () => ow.invoke('desk_take').catch(() => {}));
  $('end').addEventListener('pointerdown', () => ow.invoke('desk_end').catch(() => {}));
  $('resume').addEventListener('click', () => ow.invoke('desk_resume').catch(() => {}));
  ow.listen('desk-state', e => { if (e && e.last) { last = window.owDeskDescribe(e.last); paint(); } });
  ow.listen('desk-take', e => { const on = !!(e && e.taken); $('run').hidden = on; $('taken').hidden = !on; });
})();
