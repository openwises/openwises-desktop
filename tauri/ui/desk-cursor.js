'use strict';
// 0.3.39 agent cursor window: click-through, never focused. Rust moves the window (the glide);
// this page shows the ripple, the typing / scroll glyph and the label bubble.
(function () {
  try { window.i18n.set(new URLSearchParams(location.search).get('lang') || 'en'); } catch {}
  const $ = id => document.getElementById(id);
  let hideT = null;
  ow.listen('desk-cursor', e => {
    const label = window.owDeskCursorLabel(e);
    $('label').textContent = label; $('bubble').hidden = !label;
    $('g-type').style.display = e.glyph === 'type' ? 'block' : 'none';
    $('g-scroll').style.display = e.glyph === 'scroll' ? 'block' : 'none';
    if (e.glyph === 'click') {
      // After the 320 ms glide: the ripple where the click lands.
      setTimeout(() => { const r = $('ripple'); r.classList.remove('go'); void r.offsetWidth; r.classList.add('go'); }, 330);
    }
    clearTimeout(hideT); hideT = setTimeout(() => { $('bubble').hidden = true; }, 2600);
  });
})();
