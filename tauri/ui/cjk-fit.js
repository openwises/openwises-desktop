'use strict';
// 0.3.39: the CJK terminal font sized to exactly two cells of THIS window's Latin cell width.
// Shared by terminals.js and the macOS WebKit CI check (ui-test/cjk-webkit.html).
(function () {
  const RANGE = 'U+3000-30FF,U+4E00-9FFF,U+FF01-FF5E,U+FFE0-FFE6';
  // cw = the terminal's cell width (css px), fs = its font size; the face's em box is 1.2 x fs
  // wide per CJK glyph (Noto Sans Mono CJK advance), scaled to 2 cells - 1 px.
  function face(cw, fs, src) {
    const pct = Math.max(60, Math.min(120, ((2 * cw - 1) / (1.2 * fs)) * 100));
    const family = 'OW CJK Fit ' + Math.round(cw * 100);
    const css = '@font-face{font-family:"' + family + '";src:url(' + (src || 'fonts/ow-cjk-mono.woff2') + ') format("woff2");font-display:block;size-adjust:' + pct.toFixed(2) + '%;unicode-range:' + RANGE + '}';
    return { family, css, pct };
  }
  // The rendered width of each CJK character in an xterm row (DOM text ranges).
  function measure(rowsEl, chars) {
    const out = [];
    const walk = document.createTreeWalker(rowsEl, NodeFilter.SHOW_TEXT); let tn;
    while ((tn = walk.nextNode())) {
      for (let i = 0; i < tn.data.length; i++) {
        if (!chars.includes(tn.data[i])) continue;
        const rg = document.createRange(); rg.setStart(tn, i); rg.setEnd(tn, i + 1);
        const r = rg.getBoundingClientRect(); if (r.width) out.push({ ch: tn.data[i], w: r.width, x: r.left });
      }
    }
    return out;
  }
  window.owCjkFace = face;
  window.owCjkMeasure = measure;
})();
