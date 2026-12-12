'use strict';
// 本机操作 pill (0.3.31): 「Claude 正在操作你的电脑 · <last action> · 停止 (Esc)」 and the
// 允许 / 拒绝 questions (first call, and every step in 每步确认).
(function () {
  const { t } = window.i18n;
  try { window.i18n.set(new URLSearchParams(location.search).get('lang') || 'en'); } catch {}
  const $ = id => document.getElementById(id);
  const describe = a => window.owDeskDescribe(a);
  $('who').textContent = t('desk.chip'); // 0.3.38: the tiny corner indicator
  $('stop').textContent = t('desk.stop');
  $('allow').textContent = t('desk.allow'); $('deny').textContent = t('desk.deny'); $('allow60').textContent = t('desk.allow60');
  // A failed command still stops: the main window hears the request too (and logs why).
  const ev = window.__TAURI__ && window.__TAURI__.event;
  const viaMain = (name, payload) => { try { if (ev && ev.emit) ev.emit(name, payload); } catch {} };
  $('stop').addEventListener('pointerdown', () => { viaMain('desk-pill-stop', {}); ow.invoke('desk_stop').catch(e => viaMain('desk-pill-error', { cmd: 'desk_stop', error: String((e && (e.message || e)) || e) })); });
  let askId = null;
  const answer = v => { if (!askId) return; const id = askId; askId = null; $('ask').hidden = true; $('line').hidden = false; ow.invoke('desk_answer', { id, answer: v }).catch(e => viaMain('desk-pill-error', { cmd: 'desk_answer', error: String((e && (e.message || e)) || e) })); };
  // 0.3.31: the safe actions (停止, 拒绝) act on press; granting (允许, 60 秒) needs a full click on the
  // button, so a stray press can never grant access.
  $('allow').addEventListener('click', () => answer('allow'));
  $('allow60').addEventListener('click', () => answer('allow60'));
  $('deny').addEventListener('pointerdown', () => answer('deny'));
  ow.listen('desk-state', e => { if (e && e.last) $('last').textContent = '· ' + describe(e.last); });
  ow.listen('desk-ask', e => {
    askId = e.id;
    $('q').textContent = e.first ? t('desk.askFirst') : t('desk.askStep', { a: describe(e.action) });
    $('allow60').hidden = !!e.first;
    $('ask').hidden = false; $('line').hidden = true;
  });
  ow.listen('desk-ask-done', e => { if (e && e.id === askId) { askId = null; $('ask').hidden = true; $('line').hidden = false; } });
})();
