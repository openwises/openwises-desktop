'use strict';
// Thin wrapper around the Tauri bridge. In a plain browser (UI tests and
// screenshots without a backend) window.OW_FAKE can provide the same calls.
(function () {
  const tauri = window.__TAURI__;
  // 0.3.20: a call that could not reach the OpenWises service shows one banner line (with
  // automatic retry) instead of a raw error; open conversations are not affected.
  const isNetwork = e => !!(e && typeof e === 'object' && (e.code === 'network' || e.code === 'network_blocked'));
  function invoke(cmd, args = {}) {
    const p = window.OW_FAKE ? window.OW_FAKE.invoke(cmd, args) : tauri.core.invoke(cmd, args);
    return Promise.resolve(p).catch(e => { if (isNetwork(e) && window.owCentreDown) { try { window.owCentreDown(); } catch {} } throw e; });
  }
  function listen(event, cb) {
    if (window.OW_FAKE) return window.OW_FAKE.listen(event, cb);
    return tauri.event.listen(event, e => cb(e.payload));
  }
  function channel(onMessage) {
    if (window.OW_FAKE) return window.OW_FAKE.channel(onMessage);
    const ch = new tauri.core.Channel();
    ch.onmessage = onMessage;
    return ch;
  }
  // Errors from commands are {code, message}; show the message.
  function message(err) {
    // 0.3.35: while the offline banner is up it carries this sentence; no card repeats it.
    if (isNetwork(err) && window.i18n) return window.owCentreUp && window.owCentreUp() ? '' : window.i18n.t('centre.down');
    // 0.3.63: sync errors (UPPER_CASE codes from the sync engine) are shown in the app language and
    // in plain words, never as the engine's raw English (「not a live folder」).
    if (err && typeof err === 'object' && /^[A-Z][A-Z_]+$/.test(String(err.code || '')) && window.i18n && window.i18n.has) {
      const k = 'err.' + err.code; return window.i18n.t(window.i18n.has(k) ? k : 'err.sync');
    }
    if (err && typeof err === 'object' && err.message) return err.message;
    return String(err || '');
  }
  window.ow = { invoke, listen, channel, message };
})();
