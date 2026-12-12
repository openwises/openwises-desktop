'use strict';
// Terminal text input through an input method (Pinyin, Zhuyin, Japanese, Vietnamese Telex, ...).
//
// 0.3.61 (macOS Pinyin, reported several times): switching between Chinese and English put a
// stray space into the line, and while composing, the committed character jumped back one cell over
// the character typed just before it. Both came from xterm 5.5 guessing the text from its helper
// textarea and from the cursor of the agent:
//  - xterm reads the commit from the textarea one task after compositionend (or, when WebKit has
//    already started the next composition, from a stale range that runs into the new marked text),
//    diffs the textarea on every keyCode-229 key, and encodes the key that committed the
//    composition when WebKit delivers it after compositionend as a plain Space / Enter / digit;
//  - the composition was pinned to the cursor at compositionstart, but when typing fast the agent
//    has not echoed the previous commit yet, so the cursor (and the pin, and the commit overlay)
//    still sat on the previous character.
// Here one owner decides what reaches the agent: nothing while composing, the commit exactly once
// (compositionend.data), text the IME inserts outside a composition once (input/insertText), and
// never the key that committed. The composition is anchored after the text typed but not yet echoed,
// counted in terminal cells (CJK = 2).
(function (root) {
  const COMMIT_KEY_MS = 40; // fallback only (no usable event time): the committing key arrives right after compositionend
  // 0.3.64: the key that committed was PRESSED before compositionend (its own event time is not later); a new key is
  // pressed after it. Deciding by the events' own times has no window to tune: a late delivery under load is still
  // swallowed, a fast real key right after a commit is never swallowed.
  const PRESS_SLACK_MS = 5;
  const DUP_MS = 300; // some WebKit builds repeat the commit as an insertText input
  const PENDING_MS = 3000; // typed text the agent has not echoed within this time is forgotten

  // Cell width without xterm's unicode service (tests, fallback): East Asian wide and fullwidth = 2.
  function approxWidth(s) {
    let w = 0;
    for (const ch of String(s)) {
      const c = ch.codePointAt(0);
      if (c < 0x20 || (c >= 0x7f && c < 0xa0) || (c >= 0x300 && c < 0x370) || c === 0x200b || (c >= 0xfe00 && c <= 0xfe0f)) continue;
      const wide = (c >= 0x1100 && c <= 0x115f) || (c >= 0x2e80 && c <= 0x303e) || (c >= 0x3041 && c <= 0x33ff) ||
        (c >= 0x3400 && c <= 0x4dbf) || (c >= 0x4e00 && c <= 0x9fff) || (c >= 0xa000 && c <= 0xa4cf) ||
        (c >= 0xac00 && c <= 0xd7a3) || (c >= 0xf900 && c <= 0xfaff) || (c >= 0xfe30 && c <= 0xfe4f) ||
        (c >= 0xff00 && c <= 0xff60) || (c >= 0xffe0 && c <= 0xffe6) || (c >= 0x1f300 && c <= 0x1f64f) ||
        (c >= 0x1f900 && c <= 0x1f9ff) || (c >= 0x20000 && c <= 0x3fffd);
      w += wide ? 2 : 1;
    }
    return w;
  }

  // The key that commits a Pinyin / Zhuyin candidate: Space (first candidate), Enter (raw letters),
  // 1-9 (numbered candidate). Only these are ever swallowed, and only as the first key right after a commit.
  function isCommitKey(ev) {
    if (!ev || ev.ctrlKey || ev.metaKey || ev.altKey) return false;
    const k = ev.key;
    return k === ' ' || k === 'Enter' || (typeof k === 'string' && k.length === 1 && k >= '1' && k <= '9') ||
      ev.keyCode === 32 || ev.keyCode === 13;
  }

  function create(o) {
    const now = o.now || (() => Date.now());
    const width = s => { try { const w = o.width ? o.width(s) : NaN; return Number.isFinite(w) ? w : approxWidth(s); } catch { return approxWidth(s); } };
    const s = { composing: false, commitAt: -1e9, commitTs: 0, lastCommit: '', keysAfterCommit: 1, pending: null, anchor: null, commits: 0, inserted: 0, swallowed: 0 };
    const cursor = () => { try { return o.cursor ? o.cursor() : null; } catch { return null; } };

    // Typed text the agent has not echoed yet: { x, y } is where the cursor was before it, text what
    // was typed since. When the cursor moves forward by the width of a typed prefix, that prefix was
    // echoed; any other cursor move (redraw, new line, another row) ends the tracking.
    function settle(c) {
      const p = s.pending;
      if (!p) return null;
      if (!c || now() - p.at > PENDING_MS) { s.pending = null; return null; }
      if (c.x === p.x && c.y === p.y) return p;
      if (c.y === p.y && c.x > p.x) {
        let adv = c.x - p.x, i = 0; const chars = Array.from(p.text);
        while (adv > 0 && i < chars.length) { adv -= width(chars[i]); i++; }
        if (adv === 0) { p.text = chars.slice(i).join(''); p.x = c.x; if (!p.text) { s.pending = null; return null; } return p; }
      }
      s.pending = null; return null;
    }
    // Cell right after the typed-but-not-echoed text (wraps like the terminal).
    function after(c, p) {
      let x = c.x + (p ? width(p.text) : 0), y = c.y;
      const cols = c.cols > 0 ? c.cols : 80;
      while (x >= cols) { x -= cols; y++; }
      if (c.rows > 0 && y > c.rows - 1) y = c.rows - 1;
      return { x, y };
    }

    // Event times are usable when both are positive and on the same clock (within a minute of each other).
    function pressedBeforeCommit(ev) {
      const ts = ev && ev.timeStamp;
      if (typeof ts === 'number' && ts > 0 && s.commitTs > 0 && Math.abs(ts - s.commitTs) < 60000) { s.byTime = true; return ts <= s.commitTs + PRESS_SLACK_MS; }
      s.byTime = false;
      return now() - s.commitAt < COMMIT_KEY_MS;
    }

    return {
      state: s,
      approxWidth,
      get composing() { return s.composing; },
      // Custom key handler verdict for one key event:
      //   'ime'        the input method owns the key: not encoded, nothing sent (text comes from
      //                compositionend or from an insertText input)
      //   'commit-key' the key that committed the last composition, delivered late: swallowed
      //   'pass'       an ordinary key: the terminal encodes it
      key(ev) {
        if (!ev) return 'pass';
        const type = ev.type || 'keydown';
        if (type === 'keyup') return 'pass';
        // 0.3.62 P0 (pasting two images, then no key reached the agent any more): a composition can
        // end without compositionend (a paste, an image insert or a focus change mid-composition in WebKit).
        // The key event itself says whether a composition is running: trust it, never a stale flag.
        if (s.composing && ev.isComposing === false && ev.keyCode !== 229) { s.composing = false; s.anchor = null; s.healed = (s.healed || 0) + 1; }
        if (type === 'keypress') return s.composing || ev.isComposing ? 'ime' : 'pass';
        if (s.composing || ev.isComposing || ev.keyCode === 229) { s.idleImeKeyAt = !s.composing && !ev.isComposing ? now() : 0; return 'ime'; }
        s.idleImeKeyAt = 0;
        if (ev.key === 'Shift' || ev.key === 'Control' || ev.key === 'Alt' || ev.key === 'Meta' || ev.key === 'CapsLock') return 'pass';
        const first = s.keysAfterCommit === 0; s.keysAfterCommit++;
        if (first && isCommitKey(ev) && pressedBeforeCommit(ev)) { s.swallowed++; return 'commit-key'; }
        return 'pass';
      },
      // compositionstart: returns the cell the composition (and the IME's candidate window) belongs
      // to, or null when the cursor is unknown.
      compositionStart() {
        s.composing = true;
        const c = cursor();
        s.anchor = c ? after(c, settle(c)) : null;
        return s.anchor;
      },
      // compositionend: sends the committed text once (send=false: only the state, the terminal
      // sends it itself). Returns the typed-but-not-echoed text with its start cell (commit overlay).
      // ts: the compositionend event's own time (event.timeStamp), for the commit-key decision.
      compositionEnd(data, send = true, ts = 0) {
        s.composing = false; s.anchor = null;
        const text = String(data || '');
        s.lastCommit = text; s.commitAt = now(); s.commitTs = typeof ts === 'number' && ts > 0 ? ts : 0; s.keysAfterCommit = 0;
        if (!text) return null;
        s.commits++;
        if (send) o.send(text); else this.typed(text);
        const p = s.pending;
        return p ? { text: p.text, x: p.x, y: p.y } : { text, x: null, y: null };
      },
      // The focus left mid-composition, or a paste / image insert ended it: never stay in composing mode.
      blur() { s.composing = false; s.anchor = null; },
      reset() { s.composing = false; s.anchor = null; s.pending = null; s.keysAfterCommit = 1; },
      // An input event (the terminal's own input handler is replaced by this one). Returns true when
      // the text was sent. keyPressHandled: the terminal already sent it from its keypress handler.
      input(ev, keyPressHandled) {
        // Backspace that an active IME handled outside a composition (keyCode 229, nothing composing):
        // the terminal saw no Backspace key, so the delete goes from here, once.
        if (ev && ev.inputType === 'deleteContentBackward' && !s.composing && !ev.isComposing && s.idleImeKeyAt && now() - s.idleImeKeyAt < 100) {
          s.idleImeKeyAt = 0; o.send('\x7f'); return true;
        }
        if (!ev || ev.inputType !== 'insertText' || !ev.data) return false;
        if (s.composing && ev.isComposing === false) { s.composing = false; s.anchor = null; s.healed = (s.healed || 0) + 1; }
        if (s.composing || ev.isComposing || keyPressHandled) return false;
        const text = String(ev.data);
        if (text === s.lastCommit && now() - s.commitAt < DUP_MS) return false;
        s.inserted++;
        o.send(text);
        return true;
      },
      // Everything the user's input sends to the agent (onData), to know what is not echoed yet.
      typed(data) {
        const d = String(data || '');
        if (!d) return;
        if (/[\x00-\x1f\x7f]/.test(d)) { s.pending = null; return; }
        const c = cursor(); if (!c) return;
        let p = settle(c);
        if (!p) p = s.pending = { x: c.x, y: c.y, text: '', at: 0 };
        p.text += d; p.at = now();
      },
      // After agent output was parsed: drop what the agent has echoed.
      output() { settle(cursor()); },
      // The cell where the next character goes (cursor + typed-but-not-echoed text).
      next() { const c = cursor(); return c ? after(c, settle(c)) : null; }
    };
  }

  root.owIme = { create, approxWidth, isCommitKey };
})(typeof window !== 'undefined' ? window : globalThis);
