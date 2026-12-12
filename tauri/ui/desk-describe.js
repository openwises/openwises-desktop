'use strict';
// 本机操作: one short line per action (pill, window bar, main window) and the agent cursor's label.
(function () {
  const t = (k, v) => window.i18n.t(k, v);
  function describe(a) {
    if (!a || !a.kind) return '';
    if (a.kind === 'click') return t('desk.a.click', { x: a.x, y: a.y });
    if (a.kind === 'move') return t('desk.a.move', { x: a.x, y: a.y });
    if (a.kind === 'type') return t('desk.a.type', { n: a.chars });
    if (a.kind === 'key') return t('desk.a.key', { k: a.keys });
    if (a.kind === 'focus_app') return t('desk.a.focus_app', { app: a.app });
    if (a.kind === 'open_app') return t('desk.a.open_app', { app: a.app });
    if (a.kind === 'open_url') return t('desk.a.open_url', { url: shortUrl(a.url) });
    if (a.kind === 'window') return t('desk.a.window.' + (a.action === 'move-to-current-desktop' ? 'move' : a.action), { app: a.app || t('desk.a.frontWin') });
    return t('desk.a.' + a.kind);
  }
  function shortUrl(u) { const s = String(u || '').replace(/^https?:\/\//, ''); return s.length > 48 ? s.slice(0, 47) + '…' : s; }
  // 0.3.39 agent cursor: 「<App> · 点击」, 「<App> · 输入」 or 「打开 <url>（浏览器 · profile）」.
  function cursorLabel(e) {
    if (!e || !e.glyph) return '';
    if (e.glyph === 'open') {
      const b = e.browser || t('desk.cur.browser');
      return e.profile ? t('desk.cur.open', { url: shortUrl(e.url), b, p: e.profile }) : t('desk.cur.openNoProfile', { url: shortUrl(e.url), b });
    }
    if (e.glyph === 'app') return describe(e.action);
    const verb = t('desk.cur.' + e.glyph);
    return e.app ? e.app + ' · ' + verb : verb;
  }
  window.owDeskDescribe = describe;
  window.owDeskCursorLabel = cursorLabel;
})();
