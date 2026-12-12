'use strict';
// 对话 / Chat for OpenWises Desktop.
// History, memory and caches are sealed on this computer and kept in the
// user's own cloud workspace (a sealed local copy only with 「同步到本机」 on);
// replies come from the node gateway through the workspace. See
// docs/desktop-chat.md. Defines window.owChat = { mount, show, relabel, script }.
(function () {
  const pm = id => (window.owPrettyModel ? window.owPrettyModel(id) : String(id || '').replace(/^(codex|openai|claude)\//i, ''));
  const STR = {
    zh: {
      'chat.new': '新对话', 'chat.search': '搜索对话', 'chat.pinned': '已置顶', 'chat.recent': '最近',
      'chat.none': '还没有对话。', 'chat.noHits': '没有找到匹配的对话。',
      'chat.untitled': '新对话', 'chat.model': '模型', 'chat.noModels': '没有可用的模型',
      'chat.placeholder': '输入消息：Enter 发送，Shift+Enter 换行，可粘贴或拖入图片和文本文件。',
      'chat.send': '发送', 'chat.stop': '停止', 'chat.attach': '附件', 'chat.removeAtt': '移除',
      'chat.copy': '复制', 'chat.copied': '已复制', 'chat.regenerate': '重新生成', 'chat.edit': '编辑', 'chat.saveSend': '保存并发送', 'chat.cancel': '取消',
      'chat.stopped': '已停止', 'chat.you': '我', 'chat.assistant': '助手',
      'chat.usage': '输入 {i} · 输出 {o}', 'chat.cached': ' · 缓存命中 {c}',
      'chat.rename': '重命名', 'chat.pin': '置顶', 'chat.unpin': '取消置顶', 'chat.export': '导出为 Markdown', 'chat.delete': '删除',
      'chat.renamePrompt': '新的对话名称：', 'chat.deleteConfirm': "删除此对话？会从这台电脑（以及已同步的云端和其他设备）删除，无法恢复。",
      'chat.exported': '已导出到 {p}',
      'chat.system': '高级：本对话的系统提示', 'chat.systemHint': '只对这个对话生效，例如角色、语气、输出格式。', 'chat.save': '保存', 'chat.saved': '已保存',
      'chat.compacted': '对话较长，较早的消息已总结后发送给模型（原文仍在历史中）。',
      'chat.remember': '记住：「{t}」？', 'chat.rememberSave': '记住', 'chat.rememberDismiss': '不用', 'chat.remembered': '已记住', 'chat.dismissed': '已忽略',
      'chat.openLink': '在浏览器中打开这个链接？\n{u}',
      'chat.signin': '登录后才能使用对话。', 'chat.toNodes': '前往「我的订阅」', 'chat.noSubs': '还没有可用的订阅。',
      'chat.connect': '连接工作区', 'chat.connecting': '正在连接…', 'chat.connectFailed': '没能自动连接，请在「我的订阅」里完成连接。',
      'chat.needKeyTitle': '在这台电脑上打开你的对话', 'chat.needKeyBody': '对话端到端加密，密钥只在你已登录的设备上。在另一台已登录的 OpenWises Desktop 上批准本机。',
      'chat.mismatchTitle': '这台电脑的对话密钥与云端历史不一致',
      'chat.requestKey': '向已登录的设备申请', 'chat.code': '核对码', 'chat.codeHint': '在另一台设备的「对话设置 › 新设备」中核对这个号码，一致再批准。',
      'chat.waiting': '等待批准… {m} 后过期', 'chat.denied': '另一台设备拒绝了请求。', 'chat.expired': '请求已过期，请重新申请。',
      'chat.reset': '没有其他设备了？用新密钥重新开始', 'chat.resetConfirm': '用新密钥重新开始：云端旧的对话和记忆将无法再读取并会被删除。确定吗？',
      'chat.readonly': '只读：', 'chat.skipped': '有 {n} 项内容无法通过完整性校验，已跳过。', 'chat.purged': '按保留设置删除了 {n} 个旧对话。',
      'chat.settings': '记录与记忆', 'chat.settingsBody': "对话、记忆和缓存加密保存在这台电脑；节点和平台都读不到。",
      'chat.syncLocal': '同步到本机', 'chat.syncLocalHint': '在本机保留加密副本，离线或订阅结束后仍可查看；关闭会删除本机副本，只留云端。',
      'chat.retention': '保留时间', 'chat.keepForever': '永久', 'chat.keep30': '30 天', 'chat.keep90': '90 天', 'chat.retentionHint': '超过期限没有新消息的对话会在所有设备上删除（置顶的除外）。',
      'chat.memory': '记忆', 'chat.memoryOn': '让助手使用记忆', 'chat.memoryHint': '助手会记住你确认过的偏好和事实，用于以后的对话；是否保存由你决定。',
      'chat.memoryAdd': '添加', 'chat.memoryPlaceholder': '例如：回答尽量简短，用中文', 'chat.memoryEmpty': '还没有记忆。', 'chat.forget': '忘记', 'chat.memoryBy': '助手建议',
      'chat.devices': '新设备', 'chat.devicesHint': '申请对话密钥的新设备显示在这里，两边核对码一致才批准。', 'chat.noDevices': '没有等待批准的设备。',
      'chat.approve': '批准', 'chat.deny': '拒绝', 'chat.deviceAsks': '新设备「{d}」申请你的对话密钥，核对码 {c}', 'chat.review': '查看',
      'chat.settingsCard': '对话与记忆', 'chat.settingsCardBody': '本机同步、保留时间、记忆和新设备批准。', 'chat.openSettings': '打开对话设置',
      'chat.sendDisabled': '不能发送：', 'chat.attTooBig': '「{n}」不支持或太大（图片 5 MB、文本 512 KB 以内）。', 'chat.emptyTitle': '开始一段对话', 'chat.emptyBody': "选择模型，输入问题。对话加密保存在这台电脑。",
      'chat.sub': '订阅',
      // 0.3.58 local-first
      'chat.settingsBodyCloud': "对话、记忆和缓存存在你自己的云端工作区，在本机加密；节点和平台都读不到。",
    },
    en: {
      'chat.new': 'New chat', 'chat.search': 'Search chats', 'chat.pinned': 'Pinned', 'chat.recent': 'Recent',
      'chat.none': 'No conversations yet.', 'chat.noHits': 'No conversations match.',
      'chat.untitled': 'New chat', 'chat.model': 'Model', 'chat.noModels': 'No models available',
      'chat.placeholder': 'Type a message. Enter sends, Shift+Enter adds a line. Paste or drop images and text files.',
      'chat.send': 'Send', 'chat.stop': 'Stop', 'chat.attach': 'Attach', 'chat.removeAtt': 'Remove',
      'chat.copy': 'Copy', 'chat.copied': 'Copied', 'chat.regenerate': 'Regenerate', 'chat.edit': 'Edit', 'chat.saveSend': 'Save and send', 'chat.cancel': 'Cancel',
      'chat.stopped': 'Stopped', 'chat.you': 'You', 'chat.assistant': 'Assistant',
      'chat.usage': '{i} in · {o} out', 'chat.cached': ' · {c} from cache',
      'chat.rename': 'Rename', 'chat.pin': 'Pin', 'chat.unpin': 'Unpin', 'chat.export': 'Export as Markdown', 'chat.delete': 'Delete',
      'chat.renamePrompt': 'New name for this conversation:', 'chat.deleteConfirm': "Delete this conversation? It is removed from this computer (and, if synced, the cloud and your other devices) and cannot be restored.",
      'chat.exported': 'Exported to {p}',
      'chat.system': 'Advanced: system prompt for this chat', 'chat.systemHint': 'Applies to this conversation only, e.g. a role, tone or output format.', 'chat.save': 'Save', 'chat.saved': 'Saved',
      'chat.compacted': 'This conversation is long: older messages are sent to the model as a summary (the originals stay in your history).',
      'chat.remember': 'Remember “{t}”?', 'chat.rememberSave': 'Remember', 'chat.rememberDismiss': 'No thanks', 'chat.remembered': 'Remembered', 'chat.dismissed': 'Dismissed',
      'chat.openLink': 'Open this link in your browser?\n{u}',
      'chat.signin': 'Sign in to use chat.', 'chat.toNodes': 'Go to My subscriptions', 'chat.noSubs': 'No usable subscription yet.',
      'chat.connect': 'Connect workspace', 'chat.connecting': 'Connecting…', 'chat.connectFailed': 'Could not connect automatically. Finish connecting in My subscriptions.',
      'chat.needKeyTitle': 'Open your chats on this computer', 'chat.needKeyBody': 'Chats are end-to-end encrypted; the key is only on your signed-in devices. Approve this computer on another signed-in OpenWises Desktop.',
      'chat.mismatchTitle': "This computer's chat key does not match your history in the cloud",
      'chat.requestKey': 'Ask a signed-in device', 'chat.code': 'Check code', 'chat.codeHint': 'Compare this number in Chat settings › New devices on the other device and approve only if it matches.',
      'chat.waiting': 'Waiting for approval… expires in {m}', 'chat.denied': 'The other device denied the request.', 'chat.expired': 'The request expired. Ask again.',
      'chat.reset': 'No other device left? Start over with a new key', 'chat.resetConfirm': 'Start over with a new key: your old chats and memory in the cloud can no longer be read and will be deleted. Continue?',
      'chat.readonly': 'Read only: ', 'chat.skipped': '{n} item(s) failed the integrity check and were skipped.', 'chat.purged': 'Removed {n} old conversation(s) under your retention setting.',
      'chat.settings': 'History & memory', 'chat.settingsBody': "Chats, memory and caches are stored encrypted on this computer; neither the node nor the platform can read them.",
      'chat.syncLocal': 'Sync to this computer', 'chat.syncLocalHint': 'Keep an encrypted copy here, readable offline or after a subscription ends. Turning it off deletes this copy; the cloud copy stays.',
      'chat.retention': 'Keep chats', 'chat.keepForever': 'Forever', 'chat.keep30': '30 days', 'chat.keep90': '90 days', 'chat.retentionHint': 'Conversations with no new message for longer are deleted on all devices (pinned ones are kept).',
      'chat.memory': 'Memory', 'chat.memoryOn': 'Let the assistant use memory', 'chat.memoryHint': 'The assistant remembers preferences and facts you confirm, for later chats; you decide what it keeps.',
      'chat.memoryAdd': 'Add', 'chat.memoryPlaceholder': 'e.g. Keep answers short', 'chat.memoryEmpty': 'Nothing remembered yet.', 'chat.forget': 'Forget', 'chat.memoryBy': 'suggested by the assistant',
      'chat.devices': 'New devices', 'chat.devicesHint': 'New devices asking for your chat key appear here. Approve only when both screens show the same code.', 'chat.noDevices': 'No device is waiting for approval.',
      'chat.approve': 'Approve', 'chat.deny': 'Deny', 'chat.deviceAsks': 'New device “{d}” asks for your chat key, code {c}', 'chat.review': 'Review',
      'chat.settingsCard': 'Chat and memory', 'chat.settingsCardBody': 'Sync to this computer, retention, memory and new-device approval.', 'chat.openSettings': 'Open chat settings',
      'chat.sendDisabled': "Can't send: ", 'chat.attTooBig': '“{n}” is not supported or too large (images up to 5 MB, text up to 512 KB).', 'chat.emptyTitle': 'Start a conversation', 'chat.emptyBody': "Pick a model and ask away. Chats are stored encrypted on this computer.",
      'chat.sub': 'Subscription',
      // 0.3.58 local-first
      'chat.settingsBodyCloud': "Chats, memory and caches live in your own cloud workspace, encrypted on this computer; neither the node nor the platform can read them.",
    }
  };

  const IMAGE = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
  const TEXT_EXT = /\.(txt|md|markdown|csv|tsv|json|ya?ml|toml|ini|xml|html?|css|js|mjs|cjs|ts|tsx|jsx|py|rs|go|java|kt|swift|c|h|cc|cpp|hpp|cs|rb|php|sh|bash|zsh|sql|log|conf|env|gitignore|dockerfile)$/i;

  const CLIP = '<svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true" style="vertical-align:-2px;margin-right:4px"><path d="M21 11.5l-8.6 8.6a5.5 5.5 0 01-7.8-7.8l8.6-8.6a3.7 3.7 0 015.2 5.2l-8.6 8.6a1.8 1.8 0 01-2.6-2.6l8-8" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  let ow, I, app, root;
  const C = { sub: null, open: null, list: [], query: '', convId: null, conv: null, models: [], model: '', live: null, atts: [], keyReq: null, pending: [], notice: '', busyOpen: false, timers: {} };

  const t = (k, v) => I.t(k, v);
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); for (const [k, v] of Object.entries(props)) { if (k === 'dataset') Object.assign(e.dataset, v); else if (k in e) e[k] = v; else e.setAttribute(k, v); } e.append(...kids.filter(x => x != null)); return e; };
  const store = { get(k) { try { return localStorage.getItem('ow.chat.' + k); } catch { return null; } }, set(k, v) { try { localStorage.setItem('ow.chat.' + k, v); } catch {} } };
  const fmtNum = n => (n >= 1000 ? (n / 1000).toFixed(n >= 10000 ? 0 : 1) + 'k' : String(n || 0));
  function toast(text) {
    const n = el('div', { className: 'toast', role: 'status', textContent: text });
    document.body.append(n); setTimeout(() => n.remove(), 2600);
  }
  // 0.3.57: gateway / store errors of the chat send a diagnostics report (no text, code only).
  function reportProblem(e) { const c = e && e.code; if (c && (c === 'store' || /^gateway_[a-z_]+$/.test(c))) ow.invoke('chat_problem', { code: c }).catch(() => {}); }
  async function copy(text) {
    try { await navigator.clipboard.writeText(text); }
    catch { const ta = el('textarea', { value: text }); document.body.append(ta); ta.select(); document.execCommand('copy'); ta.remove(); }
    toast(t('chat.copied'));
  }
  function when(sec) { return I.fmtTime(Math.floor(sec / 1000)); }

  // ------------------------------------------------------------ layout
  function layout() {
    root.textContent = '';
    const side = el('aside', { className: 'chat-side' });
    // (the app's outer <aside> styles don't apply: scoped class)
    side.style.cssText = 'width:auto;height:auto;padding:0;gap:0';
    const newBtn = el('button', { type: 'button', className: 'primary', id: 'chat-new' });
    newBtn.addEventListener('click', () => { C.convId = null; C.conv = null; renderList(); renderMain(); focusInput(); });
    const search = el('input', { type: 'search', className: 'chat-search', id: 'chat-search' });
    search.addEventListener('input', () => { C.query = search.value; clearTimeout(C.timers.q); C.timers.q = setTimeout(loadList, 180); });
    const subSel = el('select', { id: 'chat-sub' });
    subSel.addEventListener('change', () => { C.sub = subSel.value; C.convId = null; C.conv = null; show(); });
    const gear = el('button', { type: 'button', className: 'small', id: 'chat-gear' });
    gear.addEventListener('click', openPanel);
    side.append(el('div', { className: 'chat-side-head' }, newBtn, search), el('ul', { className: 'chat-list', id: 'chat-list' }), el('div', { className: 'chat-side-foot' }, subSel, gear));
    const main = el('div', { className: 'chat-main', id: 'chat-main' });
    root.append(el('div', { className: 'chat' }, side, main));
    relabel();
  }

  function relabel() {
    if (!root) return;
    const q = id => document.getElementById(id);
    if (q('chat-new')) q('chat-new').textContent = '+ ' + t('chat.new');
    if (q('chat-search')) q('chat-search').placeholder = t('chat.search');
    if (q('chat-gear')) { q('chat-gear').textContent = '⚙ ' + t('chat.settings'); }
    renderSubs(); renderList(); renderMain(); renderSettingsCard();
    if (document.querySelector('.chat-panel')) renderPanel();
  }

  function subs() { return (app && app.state && app.state.subs) || []; }
  function renderSubs() {
    const sel = document.getElementById('chat-sub'); if (!sel) return;
    sel.textContent = '';
    sel.title = t('chat.sub');
    for (const s of subs()) {
      const name = window.owApp && window.owApp.nodeLabel ? window.owApp.nodeLabel(s.node) : ((s.node && s.node.name) || '');
      sel.append(el('option', { value: s.id, textContent: name + (s.plan && s.plan.name ? ' · ' + s.plan.name : ''), selected: s.id === C.sub }));
    }
    sel.hidden = subs().length < 2;
  }

  // ------------------------------------------------------------ open / gates
  // One open at a time; callers during an open wait for the same one.
  function show() {
    if (!C.showing) C.showing = doShow().finally(() => { C.showing = null; });
    return C.showing;
  }
  async function doShow() {
    if (!root) return;
    const st = app && app.state;
    if (!st || !st.signedIn) { C.open = { state: 'signin' }; renderMain(); return; }
    if (!C.sub || !subs().some(s => s.id === C.sub)) {
      const pick = subs().find(s => s.id === st.selected && s.workspace && s.workspace.available) || subs().find(s => s.usable) || subs()[0];
      C.sub = pick ? pick.id : null;
    }
    renderSubs();
    if (!C.sub) { C.open = { state: 'nosubs' }; renderMain(); return; }
    try {
      C.open = await ow.invoke('chat_open', { subId: C.sub });
    } catch (e) { reportProblem(e); C.open = { state: 'error', message: ow.message(e) }; }
    if (C.open.state === 'ready' || C.open.state === 'readonly') {
      await loadList();
      if (C.convId) await loadConv(C.convId); else renderMain();
      loadModels();
      pollPending();
      startTimers();
    } else renderMain();
  }

  async function connectThenOpen() {
    C.open = { state: 'connecting' }; renderMain();
    try {
      let r = await ow.invoke('ws_connect', { subId: C.sub, trust: null });
      // 0.3.25: the node installs the key later: wait quietly (up to 10 min) at the centre's pace.
      for (const until = Date.now() + 600000; r.state === 'key_pending' && Date.now() < until;) {
        await new Promise(ok => setTimeout(ok, Math.max(2, Math.min(120, r.retry_after_s || 15)) * 1000));
        r = await ow.invoke('ws_connect', { subId: C.sub, trust: null });
      }
      if (r.state !== 'ready') { C.open = { state: 'need_connect', message: t('chat.connectFailed') + (r.message ? ' ' + r.message : '') }; renderMain(); return; }
      if (app.state.conn) app.state.conn[C.sub] = Object.assign({}, r, { busy: false });
    } catch (e) { C.open = { state: 'need_connect', message: ow.message(e) }; renderMain(); return; }
    await show();
  }

  function gate(title, body, ...actions) {
    const box = el('div', { className: 'chat-gate card' }, el('svg'), title ? el('h2', { textContent: title }) : null, body ? el('p', { className: 'muted', textContent: body }) : null, ...actions);
    box.firstChild.outerHTML = '<svg width="40" height="40" viewBox="0 0 52 52" aria-hidden="true"><rect width="52" height="52" rx="11.4" fill="#C63E2D"/><path d="M15.9 17.2 L20.8 31.7 L26 24.2 L31.2 31.7 L36.1 17.2" stroke="#fff" stroke-width="6.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    return box;
  }
  function btn(text, cls, fn) { const b = el('button', { type: 'button', className: cls || '', textContent: text }); b.addEventListener('click', fn); return b; }

  function keyGate(mismatch) {
    const parts = [];
    const r = C.keyReq;
    if (r && r.status === 'pending') {
      const left = Math.max(0, r.expires_at - Math.floor(Date.now() / 1000));
      parts.push(el('p', { className: 'muted', textContent: t('chat.code') }), el('div', { className: 'code', id: 'chat-key-code', textContent: r.code }), el('p', { className: 'muted', textContent: t('chat.codeHint') }),
        el('p', { className: 'status warn', textContent: t('chat.waiting', { m: Math.floor(left / 60) + ':' + String(left % 60).padStart(2, '0') }) }));
    } else {
      if (r && r.status === 'denied') parts.push(el('p', { className: 'status error', textContent: t('chat.denied') }));
      if (r && r.status === 'expired') parts.push(el('p', { className: 'status warn', textContent: t('chat.expired') }));
      parts.push(btn(t('chat.requestKey'), 'primary', requestKey));
    }
    const reset = btn(t('chat.reset'), 'link', resetKey);
    reset.style.marginTop = '14px';
    return gate(mismatch ? t('chat.mismatchTitle') : t('chat.needKeyTitle'), t('chat.needKeyBody'), ...parts, el('div', {}, reset));
  }

  async function requestKey() {
    try { C.keyReq = await ow.invoke('chat_key_request', { subId: C.sub }); } catch (e) { toast(ow.message(e)); return; }
    renderMain(); pollKey();
  }
  async function pollKey() {
    clearTimeout(C.timers.key);
    if (!C.keyReq || C.keyReq.status !== 'pending') return;
    try {
      const r = await ow.invoke('chat_key_poll');
      C.keyReq = r;
      if (r.status === 'done') { C.keyReq = null; await show(); return; }
    } catch (e) { toast(ow.message(e)); }
    renderMain();
    if (C.keyReq && C.keyReq.status === 'pending') C.timers.key = setTimeout(pollKey, 3000);
  }
  async function resetKey() {
    if (!window.confirm(t('chat.resetConfirm'))) return;
    try { await ow.invoke('chat_key_reset', { subId: C.sub }); C.keyReq = null; await show(); } catch (e) { toast(ow.message(e)); }
  }

  // ------------------------------------------------------------ list
  async function loadList() {
    if (!C.open || !['ready', 'readonly'].includes(C.open.state)) return;
    try { C.list = await ow.invoke('chat_list', { subId: C.sub, query: C.query || null }); } catch { C.list = []; }
    renderList();
  }
  function renderList() {
    const ul = document.getElementById('chat-list'); if (!ul) return;
    ul.textContent = '';
    const ok = C.open && ['ready', 'readonly'].includes(C.open.state);
    if (!ok) return;
    if (!C.list.length) { ul.append(el('li', { className: 'chat-group', textContent: C.query ? t('chat.noHits') : t('chat.none') })); return; }
    let group = null;
    for (const c of C.list) {
      const g = c.pinned ? 'pinned' : 'recent';
      if (g !== group) { group = g; ul.append(el('li', { className: 'chat-group', textContent: t(g === 'pinned' ? 'chat.pinned' : 'chat.recent') })); }
      const b = el('button', { type: 'button', className: 'chat-item' });
      b.dataset.conv = c.id;
      b.setAttribute('aria-current', String(c.id === C.convId));
      b.append(el('span', { className: 't' }, c.pinned ? el('span', { className: 'pin', textContent: '●' }) : null, document.createTextNode(c.title || t('chat.untitled'))),
        el('span', { className: 's', textContent: c.snippet || [when(c.active), c.preview].filter(Boolean).join(' · ') }));
      b.addEventListener('click', () => { if (!renaming) loadConv(c.id); });
      b.addEventListener('dblclick', e => { e.preventDefault(); e.stopPropagation(); rename(c.id, c.title); });
      const menu = el('button', { type: 'button', className: 'chat-item-menu', textContent: '⋯', title: t('chat.rename') });
      menu.addEventListener('click', ev => { ev.stopPropagation(); convMenu(c, menu); });
      const li = el('li', { style: 'position:relative' }, b, menu);
      ul.append(li);
    }
  }

  function convMenu(c, anchor) {
    closeMenu();
    const m = el('div', { className: 'chat-menu', role: 'menu' });
    const item = (label, fn, danger) => { const b = btn(label, danger ? 'danger' : '', () => { closeMenu(); fn(); }); b.setAttribute('role', 'menuitem'); m.append(b); };
    item(t('chat.rename'), () => rename(c.id, c.title));
    item(c.pinned ? t('chat.unpin') : t('chat.pin'), () => update(c.id, { pinned: !c.pinned }));
    item(t('chat.export'), () => exportConv(c.id));
    item(t('chat.delete'), () => del(c.id), true);
    document.body.append(m);
    const r = anchor.getBoundingClientRect();
    m.style.left = Math.min(r.left, window.innerWidth - 190) + 'px'; m.style.top = Math.min(r.bottom + 4, window.innerHeight - 200) + 'px';
    setTimeout(() => document.addEventListener('click', closeMenu, { once: true }), 0);
  }
  function closeMenu() { document.querySelectorAll('.chat-menu').forEach(n => n.remove()); }

  async function update(id, patch) {
    try { await ow.invoke('chat_update', { subId: C.sub, convId: id, patch }); } catch (e) { toast(ow.message(e)); }
    await loadList(); if (C.convId === id) await loadConv(id);
  }
  // 0.3.45: rename inline (window.prompt hangs in the webview), like the 0.3.44 conversation rename:
  // the list row (or the header title) turns into a text field; Enter saves, Esc cancels, a click
  // elsewhere saves, an IME Enter never saves, an empty name keeps the old one.
  const TITLE_MAX = 80;
  let renaming = null;
  function rename(id, title) {
    if (renaming) return false;
    const row = document.querySelector('.chat-item[data-conv="' + id + '"]');
    const holder = (row && row.querySelector('.t')) || (C.convId === id ? document.querySelector('.chat-title') : null);
    if (!holder) return false;
    const inp = el('input', { type: 'text', className: 'chat-rename-input', value: title || '', maxLength: TITLE_MAX, placeholder: t('chat.untitled') });
    inp.setAttribute('aria-label', t('chat.rename'));
    let over = false;
    const done = save => {
      if (over) return; over = true; renaming = null;
      inp.remove(); holder.hidden = false;
      const v = Array.from(inp.value.trim()).slice(0, TITLE_MAX).join('');
      if (save && v && v !== (title || '')) { holder.textContent = v; update(id, { title: v }); }
    };
    inp.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Enter') { e.preventDefault(); done(true); }
      else if (e.key === 'Escape') { e.preventDefault(); done(false); }
    });
    for (const ev of ['click', 'dblclick', 'mousedown']) inp.addEventListener(ev, e => e.stopPropagation());
    inp.addEventListener('blur', () => done(true));
    renaming = { id, done };
    holder.hidden = true; holder.after(inp);
    inp.focus(); inp.select();
    return true;
  }
  async function del(id) {
    if (!window.confirm(t('chat.deleteConfirm'))) return;
    try { await ow.invoke('chat_delete', { subId: C.sub, convId: id }); } catch (e) { toast(ow.message(e)); }
    if (C.convId === id) { C.convId = null; C.conv = null; C.live = null; }
    await loadList(); renderMain();
  }
  async function exportConv(id) {
    try { const p = await ow.invoke('chat_export', { subId: C.sub, convId: id }); if (p) toast(t('chat.exported', { p })); } catch (e) { toast(ow.message(e)); }
  }

  // ------------------------------------------------------------ conversation
  async function loadConv(id) {
    try { C.conv = await ow.invoke('chat_get', { subId: C.sub, convId: id }); C.convId = id; }
    catch (e) { toast(ow.message(e)); C.conv = null; C.convId = null; }
    if (C.conv && C.conv.model && C.models.some(m => m.id === C.conv.model)) C.model = C.conv.model;
    renderList(); renderMain(); scrollDown(true);
  }

  async function loadModels() {
    try { C.models = await ow.invoke('chat_models', { subId: C.sub }); } catch (e) { reportProblem(e); C.models = []; C.modelErr = ow.message(e); }
    const saved = store.get('model');
    if (!C.models.some(m => m.id === C.model)) C.model = (C.conv && C.models.some(m => m.id === C.conv.model) && C.conv.model) || (C.models.some(m => m.id === saved) && saved) || (C.models.find(m => /^claude/i.test(m.id)) || C.models[0] || {}).id || '';
    renderHead();
  }

  function renderMain() {
    const main = document.getElementById('chat-main'); if (!main) return;
    main.textContent = '';
    const o = C.open || { state: 'loading' };
    const scroll = el('div', { className: 'chat-scroll' });
    switch (o.state) {
      case 'loading': scroll.append(el('p', { className: 'chat-empty', textContent: t('common.loading') })); main.append(scroll); return;
      case 'signin': scroll.append(gate(null, t('chat.signin'), btn(t('chat.toNodes'), 'primary', () => app.go('mine')))); main.append(scroll); return;
      case 'nosubs': scroll.append(gate(null, t('chat.noSubs'), btn(t('chat.toNodes'), 'primary', () => app.go('mine')))); main.append(scroll); return;
      case 'connecting': scroll.append(gate(null, t('chat.connecting'))); main.append(scroll); return;
      case 'need_connect': scroll.append(gate(null, o.message || '', btn(t('chat.connect'), 'primary', connectThenOpen), el('div', {}, btn(t('chat.toNodes'), 'link', () => app.go('mine'))))); main.append(scroll); return;
      case 'need_key': scroll.append(keyGate(false)); main.append(scroll); return;
      case 'key_mismatch': scroll.append(keyGate(true)); main.append(scroll); return;
      case 'error': scroll.append(gate(null, o.message || '', btn(t('common.retry'), 'primary', show))); main.append(scroll); return;
    }
    main.append(el('div', { className: 'chat-head', id: 'chat-head' }));
    if (C.pending.length) {
      const p = C.pending[0];
      const bar = el('p', { className: 'chat-notice' }, document.createTextNode(t('chat.deviceAsks', { d: p.device || '—', c: p.code }) + ' '), btn(t('chat.review'), 'link', openPanel));
      main.append(bar);
    }
    const notes = [];
    if (o.state === 'readonly') notes.push(t('chat.readonly') + (o.message || ''));
    if (o.skipped) notes.push(t('chat.skipped', { n: o.skipped }));
    if (o.purged) notes.push(t('chat.purged', { n: o.purged }));
    if (C.notice) notes.push(C.notice);
    else if (C.conv && C.conv.compacted) notes.push(t('chat.compacted'));
    for (const n of notes) main.append(el('p', { className: 'chat-notice info', textContent: n }));
    if (C.conv) {
      const det = el('details', { className: 'chat-system', id: 'chat-system' }, el('summary', { textContent: t('chat.system') }));
      const ta = el('textarea', { value: C.conv.system || '', placeholder: t('chat.systemHint'), id: 'chat-system-text' });
      const save = btn(t('chat.save'), 'small', async () => { await update(C.convId, { system: ta.value }); toast(t('chat.saved')); });
      det.append(ta, el('div', { className: 'row' }, save, el('span', { className: 'muted', textContent: t('chat.systemHint') })));
      if (C.systemOpen) det.open = true;
      det.addEventListener('toggle', () => { C.systemOpen = det.open; });
      main.append(det);
    }
    scroll.id = 'chat-scroll';
    const msgs = el('div', { className: 'chat-msgs', id: 'chat-msgs' });
    scroll.append(msgs);
    main.append(scroll, composer());
    renderHead(); renderMsgs();
  }

  function groupChatModels(list) {
    if (window.owGroupModels) return window.owGroupModels(list);
    return [{ label: '', items: list }];
  }
  function modelOptionLabel(m) {
    const raw = m.name && m.name !== m.id ? m.name : pm(m.id);
    return raw || m.id;
  }
  function renderHead() {
    const h = document.getElementById('chat-head'); if (!h) return;
    h.textContent = '';
    h.append(el('h2', { className: 'chat-title', textContent: (C.conv && C.conv.title) || t('chat.untitled') }));
    const sel = el('select', { id: 'chat-model', title: t('chat.model') });
    if (!C.models.length) sel.append(el('option', { value: '', textContent: C.modelErr || t('chat.noModels') }));
    else {
      const groups = groupChatModels(C.models);
      const useGroups = groups.length > 1;
      for (const g of groups) {
        const host = useGroups && g.label ? el('optgroup', { label: g.label }) : sel;
        for (const m of g.items) host.append(el('option', { value: m.id, textContent: modelOptionLabel(m), selected: m.id === C.model }));
        if (host !== sel) sel.append(host);
      }
    }
    sel.disabled = !C.models.length;
    sel.addEventListener('change', () => {
      C.model = sel.value; store.set('model', C.model);
      const hint = document.querySelector('#chat-compose .compose-row .grow');
      if (hint) {
        const picked = C.models.find(m => m.id === C.model);
        hint.textContent = picked ? modelOptionLabel(picked) : (C.model ? pm(C.model) : '');
      }
      if (C.convId) ow.invoke('chat_update', { subId: C.sub, convId: C.convId, patch: { model: C.model } }).catch(() => {});
    });
    h.append(sel);
    if (C.conv) {
      const more = el('button', { type: 'button', className: 'icon', textContent: '⋯', title: t('chat.rename') });
      more.addEventListener('click', () => { const s = C.list.find(x => x.id === C.convId) || { id: C.convId, title: C.conv.title, pinned: C.conv.pinned }; convMenu(s, more); });
      h.append(more);
    }
  }

  function attChip(conv, a) {
    const isImg = IMAGE.includes(a.mime);
    const box = el('span', { className: 'att' + (isImg ? ' img' : '') }, isImg ? null : document.createTextNode(a.name));
    if (!isImg) box.insertAdjacentHTML('afterbegin', CLIP);
    if (isImg) {
      const img = el('img', { alt: a.name, title: a.name });
      box.append(img);
      ow.invoke('chat_attachment', { subId: C.sub, convId: conv, attId: a.id }).then(d => { img.src = 'data:' + d.mime + ';base64,' + d.data; }).catch(() => { box.textContent = a.name; box.insertAdjacentHTML('afterbegin', CLIP); });
    }
    return box;
  }

  function usageLine(m) {
    const u = m.usage; if (!u) return '';
    const input = (u.input || 0) + (u.cache_read || 0) + (u.cache_write || 0);
    return t('chat.usage', { i: fmtNum(input), o: fmtNum(u.output) }) + (u.cache_read ? t('chat.cached', { c: fmtNum(u.cache_read) }) : '');
  }

  function renderMsgs() {
    const box = document.getElementById('chat-msgs'); if (!box) return;
    box.textContent = '';
    if (!C.conv && !C.live) {
      box.append(el('div', { className: 'chat-empty' }, el('h2', { textContent: t('chat.emptyTitle') }), el('p', { textContent: t('chat.emptyBody') })));
      return;
    }
    const msgs = (C.conv && C.conv.messages) || [];
    const lastUser = [...msgs].reverse().find(m => m.role === 'user');
    const last = msgs[msgs.length - 1];
    const streaming = C.live && C.live.convId === C.convId;
    msgs.forEach(m => box.append(msgView(m, m === lastUser && !streaming, m === last && m.role === 'assistant' && !streaming)));
    if (streaming) {
      const lv = el('div', { className: 'msg assistant', id: 'chat-live' });
      const b = el('div', { className: 'bubble md' });
      b.innerHTML = owMarkdown.render(stripMarkers(C.live.text)) + '<span class="cursor"></span>';
      lv.append(b);
      box.append(lv);
    }
    if (!streaming && C.lastError && C.lastError.convId === C.convId) box.append(el('div', { className: 'msg assistant' }, el('div', { className: 'meta' }, el('span', { className: 'err', textContent: C.lastError.text }))));
    wireMarkdown(box);
  }

  function stripMarkers(s) { return String(s || '').replace(/^\s*\[\[remember:.*\]\]\s*$/gm, '').replace(/\[\[remember:[^\]]*$/, ''); }

  function msgView(m, editable, regen) {
    const v = el('div', { className: 'msg ' + (m.role === 'user' ? 'user' : 'assistant'), dataset: { id: m.id } });
    if (m.attachments && m.attachments.length) v.append(el('div', { className: 'atts' }, ...m.attachments.map(a => attChip(C.convId, a))));
    if (C.editing === m.id) {
      const ta = el('textarea', { className: 'chat-search', value: m.text, rows: 4 });
      v.append(ta, el('div', { className: 'row' }, btn(t('chat.saveSend'), 'primary small', () => { C.editing = null; editLast(ta.value); }), btn(t('chat.cancel'), 'small', () => { C.editing = null; renderMsgs(); })));
      return v;
    }
    const b = el('div', { className: 'bubble' + (m.role === 'assistant' ? ' md' : '') });
    if (m.role === 'assistant') b.innerHTML = owMarkdown.render(m.text); else b.textContent = m.text;
    if (m.text || m.role === 'assistant') v.append(b);
    const meta = el('div', { className: 'meta' });
    if (m.role === 'assistant' && m.model) meta.append(el('span', { textContent: pm(m.model) }));
    const ul = m.role === 'assistant' ? usageLine(m) : '';
    if (ul) meta.append(el('span', { textContent: ul }));
    if (m.stopped) meta.append(el('span', { className: 'stopped', textContent: t('chat.stopped') }));
    meta.append(el('span', { textContent: when(m.created) }));
    meta.append(btn(t('chat.copy'), '', () => copy(m.text)));
    const canSend = C.open && C.open.can_send;
    if (editable && canSend) meta.append(btn(t('chat.edit'), '', () => { C.editing = m.id; renderMsgs(); }));
    if (regen && canSend) meta.append(btn(t('chat.regenerate'), '', regenerate));
    v.append(meta);
    (m.proposals || []).forEach((p, i) => {
      if (p.state === 'pending') {
        v.append(el('div', { className: 'proposal' }, el('span', { textContent: t('chat.remember', { t: p.text }) }),
          btn(t('chat.rememberSave'), 'primary small', () => proposal(m.id, i, true)), btn(t('chat.rememberDismiss'), 'small', () => proposal(m.id, i, false))));
      }
    });
    return v;
  }

  function wireMarkdown(box) {
    box.querySelectorAll('[data-copy-code]').forEach(b => {
      b.textContent = t('chat.copy');
      b.onclick = () => copy(b.closest('.md-code').querySelector('code').textContent);
    });
    box.querySelectorAll('a[data-href]').forEach(a => {
      a.onclick = ev => { ev.preventDefault(); const u = a.dataset.href; if (window.confirm(t('chat.openLink', { u }))) ow.invoke('chat_open_link', { url: u }).catch(e => toast(ow.message(e))); };
    });
  }

  async function proposal(msgId, index, accept) {
    try { await ow.invoke('memory_proposal', { subId: C.sub, convId: C.convId, messageId: msgId, index, accept }); toast(accept ? t('chat.remembered') : t('chat.dismissed')); } catch (e) { toast(ow.message(e)); }
    await loadConv(C.convId);
  }

  function scrollDown(force) {
    const s = document.getElementById('chat-scroll'); if (!s) return;
    if (force || s.scrollHeight - s.scrollTop - s.clientHeight < 160) s.scrollTop = s.scrollHeight;
  }

  // ------------------------------------------------------------ composer
  function composer() {
    const wrap = el('div', { className: 'chat-compose' });
    const o = C.open || {};
    if (!o.can_send && o.send_note) wrap.append(el('p', { className: 'compose-note', textContent: t('chat.sendDisabled') + o.send_note }));
    const box = el('div', { className: 'compose-box', id: 'chat-compose' });
    const chips = el('div', { className: 'chips', id: 'chat-chips' });
    const ta = el('textarea', { id: 'chat-input', rows: 1, placeholder: t('chat.placeholder') });
    ta.value = C.draft || '';
    ta.disabled = !o.can_send;
    const grow = () => { ta.style.height = 'auto'; ta.style.height = Math.min(240, ta.scrollHeight) + 'px'; };
    ta.addEventListener('input', () => { C.draft = ta.value; grow(); });
    ta.addEventListener('keydown', ev => { if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) { ev.preventDefault(); send(); } });
    ta.addEventListener('paste', ev => { const files = [...(ev.clipboardData && ev.clipboardData.files || [])]; if (files.length) { ev.preventDefault(); addFiles(files); } });
    const file = el('input', { type: 'file', multiple: true, hidden: true });
    file.addEventListener('change', () => { addFiles([...file.files]); file.value = ''; });
    const attach = btn(t('chat.attach'), 'small', () => file.click());
    attach.insertAdjacentHTML('afterbegin', CLIP);
    attach.disabled = !o.can_send;
    const streaming = C.live && C.live.convId === C.convId;
    const action = streaming ? btn('■ ' + t('chat.stop'), 'small', stop) : btn(t('chat.send'), 'primary', send);
    action.id = 'chat-send';
    if (!streaming) action.disabled = !o.can_send;
    const picked0 = C.models.find(m => m.id === C.model);
    const hint = el('span', { className: 'grow', textContent: picked0 ? modelOptionLabel(picked0) : (C.model ? pm(C.model) : '') });
    box.append(chips, ta, el('div', { className: 'compose-row' }, attach, file, hint, action));
    for (const evn of ['dragenter', 'dragover']) box.addEventListener(evn, ev => { if (o.can_send) { ev.preventDefault(); box.classList.add('drag'); } });
    box.addEventListener('dragleave', () => box.classList.remove('drag'));
    box.addEventListener('drop', ev => { ev.preventDefault(); box.classList.remove('drag'); if (o.can_send) addFiles([...(ev.dataTransfer && ev.dataTransfer.files || [])]); });
    wrap.append(box);
    setTimeout(() => { grow(); renderChips(); }, 0);
    return wrap;
  }
  function focusInput() { const i = document.getElementById('chat-input'); if (i && !i.disabled) i.focus(); }

  function mimeOf(f) {
    if (f.type && (IMAGE.includes(f.type) || f.type.startsWith('text/') || /json|xml|yaml|toml|javascript|x-sh/.test(f.type))) return f.type;
    if (TEXT_EXT.test(f.name || '')) return 'text/plain';
    return f.type || '';
  }
  function addFiles(files) {
    for (const f of files) {
      const mime = mimeOf(f);
      const isImg = IMAGE.includes(mime), isText = !isImg && (mime.startsWith('text/') || /json|xml|yaml|toml|javascript|x-sh/.test(mime));
      if ((!isImg && !isText) || (isImg && f.size > 5 * 1024 * 1024) || (isText && f.size > 512 * 1024) || C.atts.length >= 10) { toast(t('chat.attTooBig', { n: f.name || '' })); continue; }
      const r = new FileReader();
      r.onload = () => { const s = String(r.result); C.atts.push({ name: f.name || (isImg ? 'image.' + mime.split('/')[1] : 'file.txt'), mime, data: s.slice(s.indexOf(',') + 1), preview: isImg ? s : '' }); renderChips(); };
      r.readAsDataURL(f);
    }
  }
  function renderChips() {
    const c = document.getElementById('chat-chips'); if (!c) return;
    c.textContent = '';
    C.atts.forEach((a, i) => {
      const x = el('button', { type: 'button', textContent: '×', title: t('chat.removeAtt') });
      x.addEventListener('click', () => { C.atts.splice(i, 1); renderChips(); });
      c.append(el('span', { className: 'chip' }, a.preview ? el('img', { src: a.preview, alt: '' }) : el('span', { innerHTML: CLIP }), el('span', { textContent: a.name }), x));
    });
  }

  // ------------------------------------------------------------ send / stream
  function handler(convId) {
    return ow.channel(ev => {
      if (!C.live || C.live.convId !== convId) return;
      switch (ev.type) {
        case 'user':
          if (C.conv && C.conv.id === convId) {
            const i = C.conv.messages.findIndex(m => m.id === ev.message.id || m.id === '__pending');
            if (i >= 0) C.conv.messages[i] = ev.message; else C.conv.messages.push(ev.message);
            renderMsgs(); scrollDown(true);
          }
          break;
        case 'notice': C.notice = ev.text; renderMain(); break;
        case 'delta':
          C.live.text += ev.text;
          if (!C.live.raf) C.live.raf = requestAnimationFrame(() => { if (C.live) { C.live.raf = 0; const n = document.querySelector('#chat-live .bubble'); if (n) { n.innerHTML = owMarkdown.render(stripMarkers(C.live.text)) + '<span class="cursor"></span>'; wireMarkdown(n); } else renderMsgs(); scrollDown(); } });
          break;
        case 'done': finish(convId, null); break;
        case 'error': finish(convId, ev.message || ev.code); break;
      }
    });
  }
  async function finish(convId, error) {
    if (C.live && C.live.raf) cancelAnimationFrame(C.live.raf);
    C.live = null;
    C.lastError = error ? { convId, text: error } : null;
    await loadList();
    if (C.convId === convId) await loadConv(convId); else renderMain();
    if (error) toast(error);
    if (C.waiters) { C.waiters.forEach(r => r()); C.waiters = []; }
  }

  async function send() {
    const ta = document.getElementById('chat-input');
    const text = (ta ? ta.value : C.draft || '').trim();
    if ((!text && !C.atts.length) || !C.open || !C.open.can_send || C.live) return;
    if (!C.model) { toast(t('chat.noModels')); return; }
    let convId = C.convId;
    if (!convId) {
      try { convId = await ow.invoke('chat_new', { subId: C.sub, model: C.model, system: null }); } catch (e) { toast(ow.message(e)); return; }
      C.convId = convId; C.conv = { id: convId, title: '', messages: [], system: '', model: C.model, compacted: false };
    }
    const atts = C.atts.map(({ name, mime, data }) => ({ name, mime, data }));
    C.conv.messages.push({ id: '__pending', role: 'user', text, attachments: [], created: Date.now() });
    C.atts = []; C.draft = ''; C.notice = ''; C.lastError = null;
    C.live = { convId, text: '' };
    renderMain(); scrollDown(true);
    try { await ow.invoke('chat_send', { subId: C.sub, convId, text, attachments: atts, model: C.model, onEvent: handler(convId) }); }
    catch (e) { reportProblem(e); finish(convId, ow.message(e)); }
  }
  async function regenerate() {
    if (C.live) return;
    const convId = C.convId;
    const msgs = C.conv.messages; if (msgs.length && msgs[msgs.length - 1].role === 'assistant') msgs.pop();
    C.live = { convId, text: '' }; C.notice = ''; renderMain(); scrollDown(true);
    try { await ow.invoke('chat_regenerate', { subId: C.sub, convId, model: C.model, onEvent: handler(convId) }); } catch (e) { reportProblem(e); finish(convId, ow.message(e)); }
  }
  async function editLast(text) {
    const convId = C.convId;
    const msgs = C.conv.messages; const i = msgs.map(m => m.role).lastIndexOf('user');
    if (i >= 0) { msgs[i] = Object.assign({}, msgs[i], { text }); msgs.splice(i + 1); }
    C.live = { convId, text: '' }; C.notice = ''; renderMain(); scrollDown(true);
    try { await ow.invoke('chat_edit_last', { subId: C.sub, convId, text, model: C.model, onEvent: handler(convId) }); } catch (e) { reportProblem(e); finish(convId, ow.message(e)); }
  }
  function stop() { if (C.live) ow.invoke('chat_stop', { subId: C.sub, convId: C.live.convId }).catch(() => {}); }

  // ------------------------------------------------------------ settings panel
  async function openPanel() {
    closePanel();
    const p = el('div', { className: 'chat-panel' }, el('section', { id: 'chat-panel', role: 'dialog' }));
    p.addEventListener('click', ev => { if (ev.target === p) closePanel(); });
    document.body.append(p);
    C.memories = null;
    renderPanel();
    try { C.memories = await ow.invoke('memory_list', { subId: C.sub }); } catch { C.memories = []; }
    await pollPending(true);
    renderPanel();
  }
  function closePanel() { document.querySelectorAll('.chat-panel').forEach(n => n.remove()); }
  function renderPanel() {
    const s = document.getElementById('chat-panel'); if (!s) return;
    const o = C.open || {};
    const ready = ['ready', 'readonly'].includes(o.state);
    s.textContent = '';
    s.append(el('h2', {}, el('span', { textContent: t('chat.settings') }), btn(t('common.close'), 'small', closePanel)), el('p', { className: 'muted', textContent: t(o.cloud_sync ? 'chat.settingsBodyCloud' : 'chat.settingsBody') }));
    if (!ready) { s.append(el('p', { className: 'status warn', textContent: o.message || t('chat.signin') })); return; }
    const set = async patch => { try { C.open = Object.assign({}, C.open, await ow.invoke('chat_settings', { subId: C.sub, patch })); } catch (e) { toast(ow.message(e)); } renderPanel(); loadList(); };
    // Sync to this computer
    const sync = el('input', { type: 'checkbox', checked: !!o.sync_local, id: 'chat-sync-local' });
    sync.addEventListener('change', () => set({ sync_local: sync.checked }));
    // 0.3.58 local-first: without 「同步对话到云端」 the local copy is the only one, so it has no switch.
    if (o.cloud_sync) s.append(el('section', { className: 'card' }, el('label', { className: 'switch' }, sync, el('strong', { textContent: t('chat.syncLocal') })), el('p', { className: 'muted', textContent: t('chat.syncLocalHint') })));
    // Retention
    const seg = el('div', { className: 'seg', role: 'group' });
    for (const [d, k] of [[0, 'chat.keepForever'], [30, 'chat.keep30'], [90, 'chat.keep90']]) {
      const b = btn(t(k), '', () => set({ retention_days: d })); b.setAttribute('aria-pressed', String((o.retention_days || 0) === d)); seg.append(b);
    }
    s.append(el('section', { className: 'card' }, el('h3', { textContent: t('chat.retention') }), seg, el('p', { className: 'muted', textContent: t('chat.retentionHint') })));
    // Memory
    const memOn = el('input', { type: 'checkbox', checked: o.memory_enabled !== false });
    memOn.addEventListener('change', () => set({ memory_enabled: memOn.checked }));
    const list = el('ul', { className: 'mem-list', id: 'chat-mem-list' });
    if (C.memories && !C.memories.length) list.append(el('li', { className: 'muted', textContent: t('chat.memoryEmpty') }));
    for (const m of C.memories || []) {
      const input = el('input', { value: m.text });
      const save = btn(t('chat.save'), 'small', () => memSet(m.id, input.value));
      const forget = btn(t('chat.forget'), 'small btn-danger', () => memSet(m.id, ''));
      list.append(el('li', {}, el('div', { className: 'txt' }, input, m.source === 'assistant' ? el('div', { className: 'src', textContent: t('chat.memoryBy') }) : null), save, forget));
    }
    const add = el('input', { placeholder: t('chat.memoryPlaceholder'), id: 'chat-mem-new' });
    const addBtn = btn(t('chat.memoryAdd'), 'small', () => { if (add.value.trim()) memSet(null, add.value); });
    add.addEventListener('keydown', ev => { if (ev.key === 'Enter') addBtn.click(); });
    s.append(el('section', { className: 'card' }, el('h3', { textContent: t('chat.memory') }), el('label', { className: 'switch' }, memOn, el('span', { textContent: t('chat.memoryOn') })), el('p', { className: 'muted', textContent: t('chat.memoryHint') }), list, el('div', { className: 'mem-add' }, add, addBtn)));
    // New devices
    const dev = el('ul', { className: 'mem-list' });
    if (!C.pending.length) dev.append(el('li', { className: 'muted', textContent: t('chat.noDevices') }));
    for (const p of C.pending) {
      dev.append(el('li', {}, el('div', { className: 'txt' }, el('strong', { textContent: p.device || '—' }), el('div', { className: 'src', textContent: t('chat.code') + ' ' + p.code })),
        btn(t('chat.approve'), 'primary small', () => decide(p.id, true)), btn(t('chat.deny'), 'small', () => decide(p.id, false))));
    }
    const devCard = el('section', { className: 'card', id: 'chat-devices' }, el('h3', { textContent: t('chat.devices') }), el('p', { className: 'muted', textContent: t('chat.devicesHint') }), dev);
    // Waiting devices first: that is what the user came for.
    if (C.pending.length) s.children[1].after(devCard); else s.append(devCard);
  }
  async function memSet(id, text) {
    try { C.memories = await ow.invoke('memory_set', { subId: C.sub, id, text }); } catch (e) { toast(ow.message(e)); }
    renderPanel();
  }
  async function decide(id, approve) {
    try { await ow.invoke('chat_key_decide', { requestId: id, approve }); } catch (e) { toast(ow.message(e)); }
    await pollPending(true); renderPanel(); renderMain();
  }
  async function pollPending(quiet) {
    if (!C.open || !['ready', 'readonly'].includes(C.open.state)) return;
    try { C.pending = await ow.invoke('chat_key_pending'); } catch { if (!quiet) C.pending = []; }
    const head = document.querySelector('#chat-main .chat-notice:not(.info)');
    if (!quiet && (C.pending.length ? !head : head)) renderMain();
  }

  function startTimers() {
    clearInterval(C.timers.sync);
    C.timers.sync = setInterval(async () => {
      if (document.hidden || !visible() || C.live || !C.open || C.open.state !== 'ready') return;
      try {
        if (await ow.invoke('chat_sync', { subId: C.sub })) { await loadList(); if (C.convId && !C.editing) await loadConv(C.convId); }
      } catch {}
      pollPending();
    }, 30000);
  }
  function visible() { const v = document.getElementById('view-chat'); return v && !v.hidden; }

  // ------------------------------------------------------------ app Settings card
  // A feature's settings live with the feature: no card in the app Settings;
  // 「记录与记忆」 opens from this view's header.
  function renderSettingsCard() {
    const old = document.getElementById('chat-settings-card'); if (old) old.remove();
    return;
    const grid = document.querySelector('#view-settings .settings'); if (!grid) return;
    let card = document.getElementById('chat-settings-card');
    if (!card) { card = el('section', { className: 'card', id: 'chat-settings-card' }); grid.append(card); }
    card.textContent = '';
    card.append(el('h2', { textContent: t('chat.settingsCard') }), el('p', { className: 'muted', textContent: t('chat.settingsCardBody') }),
      btn(t('chat.openSettings'), 'small', async () => { app.go('chat'); await show(); openPanel(); }));
  }

  // ------------------------------------------------------------ debug script steps (screenshots)
  async function script(k, v) {
    if (k !== 'chat') return;
    const [cmd, ...rest] = String(v || '').split(':');
    const arg = rest.join(':');
    const sleep = s => new Promise(r => setTimeout(r, s));
    if (cmd === 'open') { app.go('chat'); await show(); }
    else if (cmd === 'send') {
      C.draft = arg.replace(/\\n/g, '\n'); const i = document.getElementById('chat-input'); if (i) i.value = C.draft;
      const done = new Promise(r => { C.waiters = (C.waiters || []).concat(r); });
      await send();
      await Promise.race([done, sleep(60000)]);
    }
    else if (cmd === 'settings') await openPanel();
    else if (cmd === 'close') closePanel();
    else if (cmd === 'system') { C.systemOpen = true; renderMain(); }
    else if (cmd === 'new') { C.convId = null; C.conv = null; renderList(); renderMain(); }
    else if (cmd === 'search') { C.query = arg; const s = document.getElementById('chat-search'); if (s) s.value = arg; await loadList(); }
    else if (cmd === 'first') { if (C.list[0]) await loadConv(C.list[0].id); }
    else if (cmd === 'long') { C.draft = (arg + ' ').repeat(500); const li = document.getElementById('chat-input'); if (li) li.value = C.draft; const done = new Promise(r => { C.waiters = (C.waiters || []).concat(r); }); await send(); await Promise.race([done, sleep(60000)]); }
    else if (cmd === 'requestkey') await requestKey();
    else if (cmd === 'rename-check') await renameCheck(arg);
    else if (cmd === 'approve') { await pollPending(true); if (C.pending[0]) await decide(C.pending[0].id, true); }
    else if (cmd === 'remember') { const m = C.conv && C.conv.messages.find(x => (x.proposals || []).some(p => p.state === 'pending')); if (m) await proposal(m.id, 0, true); }
  }

  // e2e (0.3.45): the 对话 rename is inline and never calls window.prompt (which hangs in the webview).
  async function renameCheck(arg) {
    const sleep = s => new Promise(r => setTimeout(r, s));
    const st = {}; let prompted = 0; const op = window.prompt; window.prompt = () => { prompted++; return null; };
    try {
      if (!C.list.length && C.models[0]) { try { await ow.invoke('chat_new', { subId: C.sub, model: C.models[0].id, system: null }); } catch {} await loadList(); }
      const first = C.list[0]; st.list = C.list.length;
      if (!first) { await ow.invoke('ui_log', { msg: 'CHECK chat-rename FAIL (no conversation)' }).catch(() => {}); return; }
      const inp = () => document.querySelector('.chat-rename-input');
      const key = k => { const i = inp(); if (i) i.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true })); };
      const type = v => { const i = inp(); if (i) { i.value = v; i.dispatchEvent(new Event('input', { bubbles: true })); } };
      const rowTitle = () => { const r = document.querySelector('.chat-item[data-conv="' + first.id + '"] .t'); return r ? r.textContent : ''; };
      // ⋯ 重命名 from the row menu.
      const menu = document.querySelector('.chat-item[data-conv="' + first.id + '"] + .chat-item-menu'); if (menu) menu.click(); await sleep(200);
      const item = [...document.querySelectorAll('.chat-menu [role=menuitem]')].find(b => b.textContent === t('chat.rename')); if (item) item.click(); await sleep(300);
      st.menuInline = !!inp() && prompted === 0;
      if (arg === 'open') return; // screenshot of the open editor
      type('周报草稿'); key('Enter'); await sleep(1200);
      st.saved = rowTitle().includes('周报草稿') && (C.list.find(x => x.id === first.id) || {}).title === '周报草稿';
      // Double-click, Esc cancels.
      const row = document.querySelector('.chat-item[data-conv="' + first.id + '"]'); if (row) row.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true })); await sleep(300);
      st.dbl = !!inp(); type('不要'); key('Escape'); await sleep(800);
      st.esc = !inp() && rowTitle().includes('周报草稿');
      // The stored title (from the workspace, not only the screen).
      await loadList(); st.stored = (C.list.find(x => x.id === first.id) || {}).title === '周报草稿';
      st.prompted = prompted;
    } finally { window.prompt = op; }
    const ok = st.menuInline && st.saved && st.dbl && st.esc && st.stored && !st.prompted;
    await ow.invoke('ui_log', { msg: 'chat-rename ' + JSON.stringify(st) }).catch(() => {});
    await ow.invoke('ui_log', { msg: 'CHECK chat-rename ' + (ok ? 'PASS' : 'FAIL') }).catch(() => {});
  }

  // ------------------------------------------------------------ mount
  function mount(el0, ctx) {
    ow = ctx.ow; I = ctx.i18n; app = ctx.app; root = el0;
    for (const lang of Object.keys(STR)) Object.assign(I.STRINGS[lang] || (I.STRINGS[lang] = {}), STR[lang]);
    for (const [lang, x] of Object.entries(window.owLang || {})) if (x && x.chat) Object.assign(I.STRINGS[lang] || (I.STRINGS[lang] = Object.assign({}, x.main || {})), x.chat);
    if (!document.querySelector('link[href="chat/chat.css"]')) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: 'chat/chat.css' }));
    layout();
    document.addEventListener('keydown', ev => { if (ev.key === 'Escape') { closeMenu(); closePanel(); } });
  }

  window.owChat = { mount, show, relabel, script };
})();
