'use strict';
// 0.3.63: 「输入诊断」 - an opt-in, 2-minute recording of the terminal input EVENTS of this computer, to fix
// input-method bugs from real data instead of guessed event orders. Only event types, key kinds (letter / digit / space ...), timings, lengths
// and what was sent to the agent as byte counts with a category are kept - never the characters themselves.
// The lines go to the diagnostics report (input_diag_report) when the recording ends.
(function (root) {
  let on = false, t0 = 0, lines = [], timer = null, onEnd = null;
  const MAX = 4000;
  const ms = () => Math.round((typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now()) - t0);
  const safe = v => String(v == null ? '' : v).replace(/[^A-Za-z0-9_.:+-]/g, '').slice(0, 24);
  function push(parts) { if (!on || lines.length >= MAX) return; lines.push('t=' + ms() + ' ' + parts.join(' ')); }
  function len(s) { return Array.from(String(s || '')).length; }
  function category(d) {
    const s = String(d || '');
    if (!s) return 'empty';
    if (/^[\x20]+$/.test(s)) return 'space';
    if (/^[\x00-\x1f\x7f]/.test(s)) return /^\x1b/.test(s) ? 'esc' : s === '\r' ? 'enter' : s === '\x7f' ? 'backspace' : 'ctrl';
    const cjk = /[⺀-鿿가-힣＀-￯]/.test(s), ascii = /[\x21-\x7e]/.test(s), space = / /.test(s);
    return (cjk ? 'cjk' : '') + (ascii ? (cjk ? '+ascii' : 'ascii') : '') + (space ? '+space' : '') || 'other';
  }
  // The kind of key, never which key: the physical code (KeyN, KeyI, ...) or key code with the timings would spell
  // the typed pinyin, and so the text. 229 = the input method took the key.
  function keyClass(ev) {
    const c = String(ev.code || ''), k = ev.keyCode | 0;
    if (/^Key[A-Z]$/.test(c) || (!c && k >= 65 && k <= 90)) return 'letter';
    if (/^(Digit|Numpad)[0-9]$/.test(c) || (!c && k >= 48 && k <= 57)) return 'digit';
    if (/^(Shift|Control|Alt|Meta|OS)(Left|Right)?$/.test(c)) return c.replace(/(Left|Right)$/, '').toLowerCase().replace('control', 'ctrl').replace('os', 'meta');
    const named = { Space: 'space', Enter: 'enter', NumpadEnter: 'enter', Backspace: 'backspace', Delete: 'delete', Tab: 'tab', Escape: 'esc', CapsLock: 'caps', Lang1: 'lang', Lang2: 'lang', ArrowLeft: 'arrow', ArrowRight: 'arrow', ArrowUp: 'arrow', ArrowDown: 'arrow' };
    if (named[c]) return named[c];
    if (!c) return k === 32 ? 'space' : k === 13 ? 'enter' : k === 8 ? 'backspace' : k === 229 ? 'ime' : 'other';
    return /^(Minus|Equal|Bracket|Backslash|Semicolon|Quote|Backquote|Comma|Period|Slash|IntlBackslash)/.test(c) ? 'punct' : 'other';
  }
  const api = {
    active: () => on,
    start(durationMs, done) {
      lines = []; t0 = (typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now()); on = true; onEnd = done || null;
      push(['start', 'ua=' + safe((typeof navigator !== 'undefined' && navigator.platform) || '')]);
      clearTimeout(timer); timer = setTimeout(() => api.stop(), durationMs || 120000);
    },
    stop() {
      if (!on) return [];
      push(['stop']); on = false; clearTimeout(timer);
      const out = lines.slice(); lines = [];
      if (onEnd) { try { onEnd(out); } catch {} }
      return out;
    },
    // A DOM event on a terminal's input (helper textarea).
    event(ev, tabKind) {
      if (!on || !ev) return;
      const p = [safe(ev.type)];
      if (tabKind) p.push('tab=' + safe(tabKind));
      // 0.3.64: the event's own time (for keys: the press), on the same clock as t= (performance time origin).
      if (typeof ev.timeStamp === 'number' && ev.timeStamp > 0) p.push('ts=' + Math.round(ev.timeStamp - t0));
      if (ev.type === 'keydown' || ev.type === 'keyup' || ev.type === 'keypress') p.push('k=' + keyClass(ev), 'k229=' + ((ev.keyCode | 0) === 229 ? 1 : 0), 'ic=' + (ev.isComposing ? 1 : 0), 'mod=' + (ev.shiftKey ? 'S' : '') + (ev.ctrlKey ? 'C' : '') + (ev.altKey ? 'A' : '') + (ev.metaKey ? 'M' : ''), 'rep=' + (ev.repeat ? 1 : 0), 'dp=' + (ev.defaultPrevented ? 1 : 0));
      else if (/^composition/.test(ev.type)) p.push('l=' + len(ev.data));
      else if (ev.type === 'input' || ev.type === 'beforeinput') p.push('it=' + safe(ev.inputType), 'l=' + len(ev.data), 'ic=' + (ev.isComposing ? 1 : 0));
      else if (ev.type === 'paste') { const items = (ev.clipboardData && ev.clipboardData.items) || []; p.push('items=' + items.length); }
      push(p);
    },
    // What went to the agent: byte count and category only.
    sent(data, why) { if (!on) return; const s = String(data || ''); push(['sent', 'n=' + new TextEncoder().encode(s).length, 'chars=' + len(s), 'cat=' + category(s), ...(why ? ['via=' + safe(why)] : [])]); },
    note(what) { if (on) push(['note', safe(what)]); },
    category,
    keyClass
  };
  root.owInputDiag = api;
})(typeof window !== 'undefined' ? window : globalThis);
