'use strict';
// ⓘ HelpTip: a small button that shows a plain explanation on hover, keyboard focus
// or tap; Esc closes it; the text is linked with aria-describedby.
(function () {
  let seq = 0;
  function helpTip(text, opts = {}) {
    const id = 'ow-tip-' + (++seq);
    const wrap = document.createElement('span'); wrap.className = 'help-tip';
    const b = document.createElement('button'); b.type = 'button'; b.className = 'help-tip-btn q'; b.textContent = '?'; // 0.3.39: one ? icon everywhere
    b.setAttribute('aria-label', opts.label || String(Array.isArray(text) ? (text[0] && text[0].text != null ? text[0].text : text[0]) : text).split(/[。.!！]/)[0]);
    b.setAttribute('aria-describedby', id); b.setAttribute('aria-expanded', 'false');
    const tip = document.createElement('span'); tip.className = 'help-tip-text'; tip.id = id; tip.setAttribute('role', 'tooltip'); tip.hidden = true;
    // Lines: a string, or { text, help: 'page#anchor', current } for a line with its own ↗ (0.3.29).
    if (Array.isArray(text)) { for (const line of text) { const p = document.createElement('span'); p.className = 'help-tip-line' + (line && line.current ? ' current' : ''); p.textContent = line && line.text != null ? line.text : line;
      if (line && line.help) { const a = document.createElement('button'); a.type = 'button'; a.className = 'help-link'; a.textContent = '↗'; a.addEventListener('mousedown', e => { if (e && e.preventDefault) e.preventDefault(); }); a.addEventListener('click', e => { if (e && e.stopPropagation) e.stopPropagation(); if (window.owHelp) window.owHelp(line.help); }); p.append(' ', a); }
      tip.append(p); } }
    else tip.textContent = text;
    let pinned = false;
    const show = v => { tip.hidden = !v; b.setAttribute('aria-expanded', String(!!v)); };
    b.addEventListener('mouseenter', () => show(true));
    b.addEventListener('mouseleave', () => { if (!pinned) show(false); });
    wrap.addEventListener('mouseenter', () => show(true));
    wrap.addEventListener('mouseleave', () => { if (!pinned) show(false); });
    b.addEventListener('blur', () => { pinned = false; show(false); });
    b.addEventListener('focus', () => show(true));
    if (typeof document !== 'undefined' && document.addEventListener) document.addEventListener('click', e => { if (!wrap.contains(e.target)) { pinned = false; show(false); } });
    b.addEventListener('click', e => { if (e && e.preventDefault) e.preventDefault(); if (e && e.stopPropagation) e.stopPropagation(); pinned = !pinned || tip.hidden; show(pinned); });
    b.addEventListener('keydown', e => { if (e.key === 'Escape') { if (e.stopPropagation) e.stopPropagation(); pinned = false; show(false); } });
    wrap.append(b, tip);
    return wrap;
  }
  window.helpTip = helpTip;
  // 0.3.39: explanations live behind ?, never as inline paragraphs. Each <p class="muted"
  // data-i18n> note in `root` moves into a ? beside its card's heading (了解更多 ↗ when it has data-help).
  function tipify(root, t) {
    if (!root || !root.querySelectorAll) return;
    for (const old of root.querySelectorAll('.auto-tip')) old.remove();
    for (const p of root.querySelectorAll('p.muted[data-i18n]')) {
      const card = p.closest && p.closest('.card'), h = card && card.querySelector('h2, h3');
      if (!h) continue;
      const lines = [p.textContent];
      if (p.dataset.help) lines.push({ text: t('enc.q.more'), help: p.dataset.help });
      const tip = helpTip(lines, { label: h.textContent }); tip.classList.add('auto-tip');
      h.append(' ', tip); p.hidden = true; p.classList.add('tipified');
    }
  }
  window.helpTipify = tipify;
})();
