const test = require('node:test');
const assert = require('node:assert/strict');
const { makeWindow, walk, deferred, Element } = require('./helpers/window.cjs');
const flush = () => new Promise(r => setImmediate(r));
function subscription(lang) {
  return { id: 'sco_1', node: { name: lang === 'zh' ? '河内 · 越南' : 'Hanoi · Vietnam', host: 'node.example' },
    plan: { name: 'Owner-authored plan', price_label: lang === 'zh' ? '$1.00/月' : '$1.00/month' }, status: 'active',
    status_label: lang === 'zh' ? '有效' : 'Active', state: 'ok', usable: true, period_end: Math.floor(Date.now() / 1000) + 60 * 86400, // never "ending soon" (a fixed date broke Mac CI on 12-07)
    lifecycle: { renew_url: 'https://openwises.com/network/visit/node.example?intent=renew' },
    links: { subscriptions: 'https://openwises.com/account/subscriptions' } };
}
function appWindow(invoke = async () => null) {
  const w = makeWindow(), { ctx } = w;
  let kind = null;
  ctx.ow = { invoke: async (cmd, args) => { const value = await invoke(cmd, args); return cmd === 'set_lang' && value == null ? args.lang : value; }, listen() {}, message: e => String(e.message || e) };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => kind, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => 'native-project-1', label: () => 'my-project' };
  w.load('app.js');
  const s = ctx.owApp.state;
  Object.assign(s, { signedIn: true, subs: [subscription('en')], subsLang: 'en', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
  return { ...w, s, setKind(v) { kind = v; } };
}
test('card Renew opens the existing confirmation URL with current language, without changing a subscription', async () => {
  // route_info (the row's route hint) is a local read; only the actions that leave the app count here.
  const calls = [], w = appWindow(async (cmd, args) => { if (cmd !== 'route_info' && cmd !== 'chat_cloud_get') calls.push([cmd, args]); return null; }); // 0.3.58: the Settings storage card reads 「同步对话到云端」 (a local read)
  w.s.subs[0].usable = false;
  w.ctx.owApp.renderAll();
  const card = walk(w.doc.getElementById('subs')).find(x => String(x.className).startsWith('sub-card')); // ended rows sit in the 已失效 group (0.3.17)
  const renew = walk(card).find(x => x.className === 'small sub-renew');
  assert.equal(renew.textContent, 'Renew ↗');
  assert.equal(walk(card.children[0]).filter(x => x.tagName === 'button').length, 1, 'selection and renewal are sibling buttons');
  await renew.listeners.click();
  assert.deepEqual(calls.map(x => x[0]), ['open_link']);
  const u = new URL(calls[0][1].url);
  assert.equal(u.origin, 'https://openwises.com'); assert.equal(u.searchParams.get('intent'), 'renew'); assert.equal(u.searchParams.get('lang'), 'en');
  assert.equal(w.s.subs[0].plan.name, 'Owner-authored plan');
  w.s.subs[0].usable = true; w.ctx.owApp.renderAll();
  await walk(w.doc.getElementById('subs')).find(x => x.className === 'small sub-renew').listeners.click();
  assert.equal(new URL(calls[1][1].url).pathname, '/account/subscriptions', 'an active seat opens renewal management instead of another purchase');
});
test('model selector follows the active agent and retains all gateway-returned models allowed on it', () => {
  const w = appWindow();
  w.s.models = { sco_1: { gateway: true, codex_model: true, codex_any_model: false, models: [
    { id: 'claude-sonnet-4-5' }, { id: 'claude/sonnet' }, { id: 'gpt-6.1-sol' }, { id: 'openai/o3' }, { id: 'gemini-pro' }, { id: 'deepseek/deepseek-chat' }
  ] } };
  w.setKind('claude'); w.ctx.owApp.renderAll();
  assert.deepEqual(Array.from(w.doc.getElementById('term-model').options, x => x.value), ['', 'claude-sonnet-4-5', 'claude/sonnet', 'gemini-pro', 'deepseek/deepseek-chat']);
  w.s.chosenModels['sco_1:codex'] = 'claude-sonnet-4-5';
  w.setKind('codex'); w.ctx.owApp.renderAll();
  assert.deepEqual(Array.from(w.doc.getElementById('term-model').options, x => x.value), ['', 'gpt-6.1-sol', 'openai/o3']);
  // 0.3.61: the saved choice is kept (only the user replaces it); the picker shows the node default.
  assert.equal(w.s.chosenModels['sco_1:codex'], 'claude-sonnet-4-5'); assert.equal(w.doc.getElementById('term-model').value, '');
  w.s.models.sco_1.codex_any_model = true;
  w.ctx.owApp.renderAll();
  assert.deepEqual(Array.from(w.doc.getElementById('term-model').options, x => x.value), ['', 'gpt-6.1-sol', 'openai/o3', 'gemini-pro', 'deepseek/deepseek-chat']);
});
test('manually assigned seats do not offer renewal even when generic account links are present', () => {
  const w = appWindow();
  w.s.subs[0].manual = true;
  for (const usable of [true, false]) {
    w.s.subs[0].usable = usable;
    w.ctx.owApp.renderAll();
    assert.equal(walk(w.doc.getElementById('subs')).filter(x => x.className === 'small sub-renew').length, 0);
  }
  w.s.subs[0].manual = false;
  w.ctx.owApp.renderAll();
  assert.equal(walk(w.doc.getElementById('subs')).filter(x => x.className === 'small sub-renew').length, 1);
});
test('language switch refreshes server labels; a late old-language reply cannot overwrite newer cards or nodes', async () => {
  let native = 'zh'; const pending = [];
  const w = appWindow(async cmd => {
    if (cmd === 'set_lang') return;
    if (cmd === 'subscriptions_list' || cmd === 'nodes_list') { const d = deferred(); pending.push({ cmd, d }); return d.promise; }
    return null;
  });
  w.ctx.i18n.set(native); w.s.subs = [subscription(native)]; w.s.subsLang = native;
  w.s.nodes = { nodes: [{ name: '河内', host: 'node.example', plans: [] }] }; w.s.nodesLang = native;
  const first = w.ctx.owApp.setLang('en', true); await flush();
  assert.equal(pending.length, 2);
  assert.ok(!w.doc.getElementById('subs').textContent.includes('有效'), 'cached Chinese labels are hidden while English data loads');
  const last = w.ctx.owApp.setLang('zh', true); await flush();
  const rows = pending.slice(2);
  rows.find(x => x.cmd === 'subscriptions_list').d.resolve([subscription('zh')]);
  rows.find(x => x.cmd === 'nodes_list').d.resolve({ nodes: [{ name: '河内', host: 'node.example', plans: [] }] });
  await last;
  pending[0].d.resolve([subscription('en')]); pending[1].d.resolve({ nodes: [{ name: 'Hanoi', host: 'node.example', plans: [] }] });
  await first;
  assert.equal(w.s.subsLang, 'zh'); assert.equal(w.s.subs[0].status_label, '有效'); assert.equal(w.s.nodes.nodes[0].name, '河内');
  assert.ok(w.doc.getElementById('subs').textContent.includes('有效'));
  assert.ok(!w.doc.getElementById('subs').textContent.includes('Active'));
});
test('switching Chinese to English refreshes node/card labels and connection copy without reconnecting', async () => {
  const calls = [], w = appWindow(async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'subscriptions_list') return [subscription('en')];
    if (cmd === 'nodes_list') return { nodes: [{ name: 'Hanoi · Vietnam', host: 'node.example', plans: [] }] };
    return null;
  });
  w.ctx.i18n.set('zh'); w.s.subs = [subscription('zh')]; w.s.subsLang = 'zh';
  w.s.nodes = { nodes: [{ name: '河内 · 越南', host: 'node.example', plans: [] }] }; w.s.nodesLang = 'zh';
  const connection = { state: 'ready', message: '已连接节点，可以开始对话了。', lang: 'zh' }; w.s.conn.sco_1 = connection;
  await w.ctx.owApp.setLang('en', true);
  assert.ok(w.doc.getElementById('subs').textContent.includes('Hanoi · Vietnam'));
  assert.ok(w.doc.getElementById('subs').textContent.includes('$1.00/month'));
  assert.ok(w.doc.getElementById('subs').textContent.includes('Active'));
  assert.ok(!w.doc.getElementById('subs').textContent.includes('有效'));
  assert.equal(w.doc.getElementById('d-status').textContent, 'Connected to the node. You can start a chat.');
  assert.equal(w.s.conn.sco_1, connection);
  assert.ok(!calls.some(x => /^ws_|term_/.test(x[0])));
});
test('background refresh waits for the native language acknowledgement', async () => {
  const native = deferred(), calls = []; let delayEnglish = false;
  const w = appWindow(async (cmd, args) => {
    if (cmd === 'app_info') return { version: '0.2.6' };
    if (cmd === 'auth_status') return { signed_in: false };
    if (cmd === 'set_lang') return delayEnglish && args.lang === 'en' ? native.promise : args.lang;
    if (cmd === 'subscriptions_list') { calls.push(cmd); return [subscription('en')]; }
    return null;
  });
  w.saved.set('ow.lang', 'zh'); await w.callbacks.DOMContentLoaded();
  Object.assign(w.s, { signedIn: true, subs: [subscription('zh')], subsLang: 'zh', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
  delayEnglish = true;
  const change = w.ctx.owApp.setLang('en', true); await flush();
  const refresh = w.doc.getElementById('mine-refresh').listeners.click(); await flush();
  assert.equal(calls.length, 0, 'no English-tagged request may reach the still-Chinese native API');
  native.resolve('en'); await Promise.all([change, refresh]);
  assert.ok(calls.length > 0); assert.equal(w.s.subsLang, 'en'); assert.equal(w.s.subs[0].status_label, 'Active');
});
test('a language refresh completing after sign-out cannot restore old account cards', async () => {
  const response = deferred(), w = appWindow(async cmd => cmd === 'subscriptions_list' ? response.promise : null);
  w.ctx.i18n.set('zh'); w.s.subs = [subscription('zh')]; w.s.subsLang = 'zh';
  const change = w.ctx.owApp.setLang('en', true); await flush();
  const signOut = walk(w.doc.getElementById('side-signout')).find(x => x.tagName === 'button');
  await signOut.listeners.click(); response.resolve([subscription('en')]); await change;
  assert.equal(w.s.signedIn, false); assert.equal(w.s.subs.length, 0); assert.equal(w.s.selected, null);
  assert.equal(w.doc.getElementById('mine-body').hidden, true);
});
test('opening a new node session receives only the selected native project ID', async () => {
  const opened = [], w = appWindow(async cmd => cmd === 'app_info' ? { version: '0.2.6' } : cmd === 'auth_status' ? { signed_in: false } : null);
  const button = new Element('button'); button.dataset.open = 'codex'; w.groups.set('[data-open]', [button]);
  w.ctx.terminals.open = (...args) => { opened.push(args); };
  await w.callbacks.DOMContentLoaded();
  Object.assign(w.s, { signedIn: true, subs: [subscription('en')], subsLang: 'en', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
  w.s.models = { sco_1: { codex_model: true, models: [{ id: 'gpt-6.1-sol' }] } }; w.s.chosenModels['sco_1:codex'] = 'gpt-6.1-sol';
  button.listeners.click();
  assert.equal(opened.length, 1); assert.equal(opened[0][0], 'codex'); assert.equal(opened[0][2], 'gpt-6.1-sol'); assert.equal(opened[0][3], 'native-project-1');
  w.s.models.sco_1.models = []; button.listeners.click(); assert.equal(opened[1][2], '', 'a model removed from the gateway is not reused from UI memory');
  assert.ok(!JSON.stringify(opened).includes('/Users/'));
});
test('a delayed connection result or failure cannot restore a disconnected node', async () => {
  for (const fails of [false, true]) {
    const pending = deferred();
    const w = appWindow(async cmd => cmd === 'app_info' ? { version: '0.2.6' } : cmd === 'auth_status' ? { signed_in: false } : cmd === 'ws_connect' ? pending.promise : null);
    await w.callbacks.DOMContentLoaded();
    Object.assign(w.s, { signedIn: true, subs: [subscription('en')], subsLang: 'en', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
    const connection = w.doc.getElementById('d-connect').listeners.click(); await flush();
    await w.doc.getElementById('d-disconnect').listeners.click();
    if (fails) pending.reject(new Error('obsolete connection'));
    else pending.resolve({ state: 'ready', workspace: '/old/workspace' });
    await connection;
    assert.equal(w.s.conn.sco_1.state, 'idle');
  }
});
test('a delayed disconnect cannot clear a newer connection for the same node', async () => {
  const disconnect = deferred();
  const w = appWindow(async cmd => cmd === 'app_info' ? { version: '0.2.6' } : cmd === 'auth_status' ? { signed_in: false } : cmd === 'ws_disconnect' ? disconnect.promise : cmd === 'ws_connect' ? { state: 'ready', workspace: '/new/workspace' } : null);
  await w.callbacks.DOMContentLoaded();
  Object.assign(w.s, { signedIn: true, subs: [subscription('en')], subsLang: 'en', selected: 'sco_1', conn: { sco_1: { state: 'ready' } } });
  const stopping = w.doc.getElementById('d-disconnect').listeners.click(); await flush();
  await w.doc.getElementById('d-connect').listeners.click();
  disconnect.resolve(); await stopping;
  assert.equal(w.s.conn.sco_1.state, 'ready');
  assert.equal(w.s.conn.sco_1.workspace, '/new/workspace');
});

test('model loading failure and empty agent catalog are not disguised as node default', () => {
  const w = appWindow();
  for (const [catalog, expected] of [
    [{ status: 'loading', models: [] }, 'Loading models'],
    [{ status: 'error', models: [] }, 'Could not load models'],
    [{ gateway: true, codex_model: true, models: [] }, 'No authorized models'],
    [{ gateway: false, models: [] }, 'no OpenWises gateway'],
  ]) {
    w.s.models = { sco_1: catalog }; w.ctx.owApp.renderAll();
    const picker = w.doc.getElementById('term-model');
    assert.ok((picker.textContent + ' ' + (picker.title || '')).includes(expected), picker.textContent); // 0.3.39: the full sentence is the tooltip
    assert.equal(picker.disabled, true);
    assert.ok(!picker.textContent.includes('Node default'));
  }
});
test('late model response from an earlier connection cannot replace a newer catalog', async () => {
  const first = deferred(), second = deferred(); let count = 0;
  const w = appWindow(async cmd => cmd === 'app_info' ? { version: '0.2.9' } :
    cmd === 'auth_status' ? { signed_in: false } :
    cmd === 'ws_connect' ? { state: 'ready' } :
    cmd === 'models_list' ? (++count === 1 ? first.promise : second.promise) : null);
  await w.callbacks.DOMContentLoaded();
  Object.assign(w.s, { signedIn: true, subs: [subscription('en')], selected: 'sco_1', conn: {} });
  await w.doc.getElementById('d-connect').listeners.click();
  await w.doc.getElementById('d-connect').listeners.click();
  second.resolve({ gateway: true, models: [{ id: 'new' }] }); await flush();
  first.resolve({ gateway: true, models: [{ id: 'old' }] }); await flush();
  assert.equal(w.s.models.sco_1.models[0].id, 'new');
});

test('unsupported outer Codex launcher clears stale model and keeps default launch', async () => {
 const opened=[], w=appWindow(async cmd => cmd==='app_info'?{version:'0.2.11'}:cmd==='auth_status'?{signed_in:false}:null);
 const button=new Element('button'); button.dataset.open='codex'; w.groups.set('[data-open]',[button]);
 w.ctx.terminals.open=(...args)=>opened.push(args);
 await w.callbacks.DOMContentLoaded();
 Object.assign(w.s,{signedIn:true,subs:[subscription('en')],subsLang:'en',selected:'sco_1',conn:{sco_1:{state:'ready'}}});
 w.setKind('codex');
 w.s.chosenModels['sco_1:codex']='codex/gpt-6.1-sol';
 w.s.models={sco_1:{gateway:true,codex_model:false,models:[{id:'codex/gpt-6.1-sol'},{id:'claude/sonnet'}]}};
 w.ctx.owApp.renderAll();
 const picker=w.doc.getElementById('term-model');
 assert.equal(picker.disabled,true);
 assert.deepEqual(Array.from(picker.options,x=>x.value),['']);
 assert.equal(w.s.chosenModels['sco_1:codex'],'codex/gpt-6.1-sol'); // 0.3.61: kept; the launch below still uses the default
 assert.ok((picker.textContent + ' ' + (picker.title || '')).includes('support'),picker.textContent);
 button.listeners.click(); assert.equal(opened[0][2],'');
 w.s.models.sco_1.codex_model=true;
 w.ctx.owApp.renderAll();
 assert.equal(picker.disabled,false);
 assert.deepEqual(Array.from(picker.options,x=>x.value),['','codex/gpt-6.1-sol']);
 w.s.chosenModels['sco_1:codex']='codex/gpt-6.1-sol';
 w.ctx.owApp.renderAll();
 button.listeners.click(); assert.equal(opened[1][2],'codex/gpt-6.1-sol');
});

test('Codex renders safely before catalog and without selected subscription', () => {
 const w=appWindow(); w.setKind('codex');
 for(const entry of [undefined,{status:'loading',models:[]},{status:'error',models:[]}]) {
  w.s.models=entry?{sco_1:entry}:{};
  assert.doesNotThrow(()=>w.ctx.owApp.renderAll());
  assert.equal(w.doc.getElementById('term-model').disabled,true);
 }
 w.s.selected=null;
 assert.doesNotThrow(()=>w.ctx.owApp.renderAll());
 assert.equal(w.doc.getElementById('term-model').disabled,true);
});

test('model picker: names without the family prefix, newest first, node default on top; ids are sent unchanged', () => {
  const w = appWindow();
  w.s.models = { sco_1: { gateway: true, codex_model: true, models: [
    { id: 'codex/gpt-6.1-sol' }, { id: 'codex/gpt-6.2-astra' }, { id: 'codex/gpt-6.1-terra' }, { id: 'codex/gpt-6.2-sol' }, { id: 'claude-opus-5-5' }
  ] } };
  w.setKind('codex'); w.ctx.owApp.renderAll();
  const sel = w.doc.getElementById('term-model');
  assert.deepEqual(Array.from(sel.options, x => x.value), ['', 'codex/gpt-6.2-sol', 'codex/gpt-6.2-astra', 'codex/gpt-6.1-terra', 'codex/gpt-6.1-sol']);
  assert.deepEqual(Array.from(sel.options, x => x.textContent).slice(1), ['gpt-6.2-sol', 'gpt-6.2-astra', 'gpt-6.1-terra', 'gpt-6.1-sol']);
  assert.equal(sel.options[0].textContent, 'Node default');
});
test('the toolbar Codex button passes the chosen model for a project terminal', async () => {
  const opened = [];
  const w = appWindow();
  w.ctx.terminals.open = (...a) => { opened.push(a); };
  w.s.models = { sco_1: { gateway: true, codex_model: true, models: [{ id: 'codex/gpt-6.1-terra' }] } };
  w.s.chosenModels['sco_1:codex'] = 'codex/gpt-6.1-terra';
  w.ctx.owApp.renderAll();
  await w.ctx.owApp.openAgent('codex');
  assert.equal(opened[0][0], 'codex'); assert.equal(opened[0][2], 'codex/gpt-6.1-terra'); assert.equal(opened[0][3], 'native-project-1');
});

test('a model chosen for Codex survives redraws while the model list reloads, and reaches the project launch', async () => {
  const opened = [];
  const w = appWindow();
  w.ctx.terminals.open = (...a) => { opened.push(a); };
  const ready = { status: 'ready', gateway: true, codex_model: true, models: [{ id: 'codex/gpt-6.1-sol' }, { id: 'codex/gpt-6.1-terra' }] };
  w.s.models = { sco_1: ready }; w.s.agent = 'codex'; w.ctx.owApp.renderAll();
  const sel = w.doc.getElementById('term-model');
  w.s.chosenModels['sco_1:codex'] = 'codex/gpt-6.1-terra'; w.ctx.owApp.renderAll();
  w.s.models = { sco_1: { status: 'loading', models: [] } }; w.ctx.owApp.renderAll();
  w.s.models = { sco_1: { status: 'error', models: [] } }; w.ctx.owApp.renderAll();
  w.s.models = { sco_1: ready }; w.ctx.owApp.renderAll();
  assert.equal(sel.value, 'codex/gpt-6.1-terra');
  await w.ctx.owApp.openAgent('codex');
  assert.equal(opened[0][0], 'codex'); assert.equal(opened[0][2], 'codex/gpt-6.1-terra'); assert.equal(opened[0][3], 'native-project-1');
});

test('a launch before the model list loads uses the saved choice; node default stays empty', async () => {
  const opened = [];
  const w = appWindow();
  w.ctx.terminals.open = (...a) => { opened.push(a); };
  w.saved.set('ow.model.sco_1:codex', 'codex/gpt-6.1-terra');
  w.s.models = { sco_1: { status: 'loading', models: [] } };
  await w.ctx.owApp.openAgent('codex');
  assert.equal(opened[0][2], 'codex/gpt-6.1-terra');
  w.s.chosenModels = {}; w.saved.set('ow.model.sco_1:codex', '');
  await w.ctx.owApp.openAgent('codex');
  assert.equal(opened[1][2], '');
  w.s.chosenModels = {}; w.saved.delete('ow.model.sco_1:claude');
  await w.ctx.owApp.openAgent('claude');
  assert.equal(opened[2][2], '');
});

test('usage bar: the focused agent only; every family without an agent tab; never empty', () => {
  const w = appWindow();
  w.s.view = 'mine'; w.s.tab = 'ai';
  const bar = { families: [{ family: 'claude', name: 'Claude', h5_pct: 42, week_pct: 13 }, { family: 'codex', name: 'Codex', h5_pct: 7, week_pct: 3 }], expires: Math.floor(Date.now() / 1000) + 60 * 86400 };
  const text = () => w.doc.getElementById('usage').textContent;
  w.setKind('claude'); w.ctx.owApp.renderUsage(bar);
  assert.ok(text().includes('Claude') && text().includes('42%') && !text().includes('Codex'));
  w.setKind('codex'); w.ctx.owApp.renderUsage(bar);
  assert.ok(text().includes('Codex') && text().includes('7%') && !text().includes('42%'));
  w.setKind('shell'); w.ctx.owApp.renderUsage(bar);
  assert.ok(!text().includes('42%') && !text().includes('7%') && text().includes('Ends'), 'a terminal tab: no agent usage');
  w.setKind(null); w.ctx.owApp.renderUsage(bar);
  assert.ok(!text().includes('42%') && !text().includes('7%'), 'no tab: no agent usage');
  // No numbers: a plain reason, never a bar that silently disappears.
  w.setKind('claude'); w.ctx.owApp.renderUsage({ families: [], expires: Math.floor(Date.now() / 1000) + 60 * 86400 });
  assert.ok(text().includes('Usage is unavailable right now'), text());
  w.ctx.owApp.renderUsage({ families: [{ family: 'claude', name: 'Claude', state: 'reauth' }], expires: Math.floor(Date.now() / 1000) + 60 * 86400 });
  assert.ok(text().includes('the node’s Claude account needs to sign in again'), text());
});

test('connect never does nothing: a seat being set up explains why and offers retry; the key hint shows once; no avatar emoji', async () => {
  const calls = [], w = appWindow(async (cmd, args) => { calls.push(cmd); if (cmd === 'subscriptions_list') return [Object.assign(subscription('zh'), { usable: false, status: 'pending', state: 'pending', status_label: '开通中' })]; return null; });
  w.ctx.i18n.set('zh'); w.s.subs = [Object.assign(subscription('zh'), { usable: false, status: 'pending', state: 'pending', node: { name: '🐸 河内 · 越南', host: 'node.example' } })]; w.s.subsLang = 'zh';
  w.s.conn = { sco_1: { state: 'idle' } };
  w.ctx.owApp.renderAll();
  assert.equal(w.doc.getElementById('d-connect').disabled, false, 'the button is never dead');
  assert.ok(!w.doc.getElementById('subs').textContent.includes('🐸'));
  w.s.waitingSeat = true; // the 2-minute wait is covered separately
  await w.ctx.owApp.connect();
  w.ctx.owApp.renderAll();
  assert.ok(w.doc.getElementById('d-status').textContent.includes('席位还在开通中'), w.doc.getElementById('d-status').textContent);
  assert.equal(w.doc.getElementById('d-retry').hidden, false);
  w.s.subs[0].usable = true;
  w.s.conn.sco_1 = { state: 'needs_ssh_key', missing: ['ssh_public_key_missing'] };
  w.ctx.owApp.renderAll();
  assert.equal(w.doc.getElementById('d-missing').hidden, true, 'the key hint is not repeated as a bullet');
});

test('auto-fix paths: key state re-registers silently, a failed registration gives one sentence and retry, a closed channel retries once, a pending seat is waited for', async () => {
  const flushAll = async () => { for (let i = 0; i < 30; i++) await new Promise(r => setImmediate(r)); };
  // 1) key_missing: no key text, key_register runs by itself, then connects again.
  let connects = 0; const calls = [];
  const w = appWindow(async cmd => { calls.push(cmd);
    if (cmd === 'ws_connect') { connects++; return connects === 1 ? { state: 'key_missing', message: '这台电脑上没有和网站登记的公钥匹配的私钥。' } : { state: 'ready', message: 'ok' }; }
    if (cmd === 'key_register') return { public_key: 'ssh-ed25519 AAAA x' };
    return null; });
  w.ctx.setTimeout = (fn, ms) => { if (ms <= 10000) setImmediate(fn); return 1; };
  w.s.conn = { sco_1: { state: 'idle' } };
  await w.ctx.owApp.connect(); await flushAll();
  assert.ok(calls.includes('key_register'), 'registered without a click');
  assert.ok(!w.doc.getElementById('d-status').textContent.includes('私钥'), 'no key text on the card');
  assert.equal(w.s.conn.sco_1.state, 'ready');
  // 2) registration fails: one sentence + 重试.
  const w2 = appWindow(async cmd => { if (cmd === 'ws_connect') return { state: 'key_missing', message: 'x' }; if (cmd === 'key_register') throw Object.assign(new Error('Could not reach the site.'), { code: 'network' }); return null; });
  w2.ctx.setTimeout = (fn, ms) => { if (ms <= 10000) setImmediate(fn); return 1; };
  w2.s.conn = { sco_1: { state: 'idle' } };
  await w2.ctx.owApp.connect(); await flushAll();
  assert.equal(w2.s.conn.sco_1.retry, true); assert.equal(w2.s.conn.sco_1.error, true);
  assert.match(w2.s.conn.sco_1.message, /^Could not prepare the connection\./);
  // 3) a closed channel retries once.
  let n = 0;
  const w3 = appWindow(async cmd => { if (cmd === 'ws_connect') { n++; return n === 1 ? { state: 'disconnected', message: 'x' } : { state: 'ready', message: 'ok' }; } return null; });
  w3.s.conn = { sco_1: { state: 'idle' } };
  await w3.ctx.owApp.connect();
  assert.equal(n, 2); assert.equal(w3.s.conn.sco_1.state, 'ready');
  // 4) a pending seat is waited for, then connects.
  let waits = 0;
  const w4 = appWindow(async cmd => { if (cmd === 'ws_connect') return { state: 'ready', message: 'ok' }; return null; });
  // Each 10 s wait; the seat becomes usable after the second one (the card refresh).
  w4.ctx.setTimeout = (fn, ms) => { if (ms !== 10000) return 1; waits++; if (waits === 2) w4.s.subs[0].usable = true; setImmediate(fn); return 1; };
  w4.s.subs = [Object.assign(subscription('en'), { usable: false, status: 'pending', state: 'pending' })];
  w4.s.conn = { sco_1: { state: 'idle' } };
  await w4.ctx.owApp.connect(); await flushAll();
  assert.ok(waits >= 2); assert.equal(w4.s.conn.sco_1.state, 'ready');
});

test('论坛 asks the centre for a one-time link and reports a failure plainly', async () => {
  const calls = [];
  const w = appWindow(async (cmd, args) => { calls.push([cmd, args]); if (cmd === 'web_handoff') throw Object.assign(new Error('Too many requests. Try again in 30 s.'), { code: 'rate_limited' }); return null; });
  await w.ctx.owApp.openForum();
  assert.equal(JSON.stringify(calls[0]), JSON.stringify(['web_handoff', { target: 'forum' }]));
  assert.match(w.doc.getElementById('nav-status').textContent, /Too many requests/);
  assert.equal(w.doc.getElementById('nav-forum').disabled, false);
});

test('重置连接密钥 registers the new key for every usable seat, not only the open one', async () => {
  const calls = [];
  const w = appWindow(async (cmd, args) => { calls.push([cmd, args && args.subId]); if (cmd === 'key_register' && args.subId === 'sco_3') throw new Error('offline'); return null; });
  w.s.subs = [Object.assign(subscription('en'), { id: 'sco_1' }), Object.assign(subscription('en'), { id: 'sco_2' }), Object.assign(subscription('en'), { id: 'sco_3' }), Object.assign(subscription('en'), { id: 'sco_4', usable: false })];
  const r = await w.ctx.owApp.resetKeyAllSeats();
  assert.equal(calls[0][0], 'key_reset');
  assert.deepEqual(calls.filter(c => c[0] === 'key_register').map(c => c[1]), ['sco_1', 'sco_2', 'sco_3']);
  assert.equal(r.ok, 2); assert.equal(r.bad, 1);
  assert.match(w.doc.getElementById('s-reset-status').textContent, /2 seat\(s\) registered, 1 will be registered/);
});

test('focus mode keeps the usage footer (compact), never display:none', () => {
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../ui/style.css'), 'utf8');
  for (const rule of css.split('}')) {
    if (/display\s*:\s*none/.test(rule)) assert.ok(!/footer\.usage|#usage\b/.test(rule.split('{')[0]), 'hidden by: ' + rule.trim());
  }
});

test('sharer card: three steps with their state; 开始分享 only once node install is live, then 继续下一步', async () => {
  const replies = { sharer_status: null, node_host_node: { installed: false }, owner_upstream: null };
  const w = appWindow(async cmd => (cmd in replies ? replies[cmd] : null));
  w.s.signedIn = true; w.s.me = { email: 'a@b.c', links: {} };
  w.ctx.owApp.renderAll(); await flush();
  const $ = id => w.doc.getElementById(id);
  const steps = () => walk($('s-sharer-steps')).filter(x => x.tagName === 'li' && String(x.className).startsWith('sharer-step'));
  assert.equal(steps().length, 3);
  assert.deepEqual(steps().map(li => li.className), ['sharer-step todo', 'sharer-step todo', 'sharer-step todo']);
  assert.equal($('s-sharer-go').hidden, true, 'no 开始分享 before host scripts + install-code endpoint are live');
  w.s.me.features = { node_host: true }; w.ctx.owApp.renderAll();
  assert.equal($('s-sharer-go').hidden, false); assert.equal($('s-sharer-go').textContent, 'Start sharing');
  // Done on the website: the centre's state wins (-15c2).
  w.s.sharer = { centre: { nodes: [{ instance_id: 'i1', deployed: true, online: true, upstream: { connected: true, providers: [{ family: 'claude', plan: 'max', accounts: 1 }] }, plans: { count: 0, on_sale: 0 } }] }, local: null, up: null };
  w.ctx.owApp.renderAll();
  assert.deepEqual(steps().map(li => li.className), ['sharer-step done', 'sharer-step done', 'sharer-step doing']);
  assert.equal($('s-sharer-go').textContent, 'Continue');
  w.s.sharer.centre.nodes[0].plans.on_sale = 2; w.ctx.owApp.renderAll();
  assert.equal($('s-sharer-go').hidden, true, 'all done: no button');
});
test('a node is shown by name and number, never by its host (0.3.28)', () => {
  const w = appWindow();
  w.ctx.i18n.set('en'); w.s.subsLang = 'en';
  const label = w.ctx.owApp.nodeLabel;
  assert.equal(label({ name: 'Hanoi', host: 'ows127ff8b939398947ea43459e32ea6690.openwises.com', node_no: 3 }), 'Hanoi #3');
  assert.equal(label({ name: '', host: 'ows127ff8b939398947ea43459e32ea6690.openwises.com', node_no: 3 }), 'Unnamed #3');
  assert.equal(label({ name: 'ows127ff8b9393989.openwises.com', host: 'ows127ff8b9393989.openwises.com' }), 'Unnamed node');
  w.s.nodes = { nodes: [{ host: 'owsabc1234567.openwises.com', node_no: 7, city: 'Hanoi', country_name: 'Vietnam' }] };
  assert.equal(label({ name: '', host: 'owsabc1234567.openwises.com' }), '#7 Hanoi');
  for (const x of [label({ host: 'owsabc1234567.openwises.com' }), label({ name: '', host: 'ows99.example' })]) assert.ok(!/ows|openwises\.com/.test(x), x);
});
test('权限模式: no settings page; a new conversation starts with the last mode; first ever 自动接受编辑; a saved auto falls back (0.3.29)', async () => {
  const w = appWindow(async cmd => cmd === 'app_info' ? { version: '0.3.29' } : cmd === 'auth_status' ? { signed_in: false } : null);
  await w.callbacks.DOMContentLoaded();
  assert.equal(w.doc.getElementById('s-perm-list').children.length, 0, 'no settings radio list is rendered');
  const app = w.ctx.owApp;
  assert.equal(app.permDefault(), 'acceptEdits');
  // (the fake DOM keeps one listener per event; shortLong() also listens to change, so set the stored mode as the menu does)
  w.ctx.localStorage.setItem('ow.permLast', 'plan');
  assert.equal(app.permDefault(), 'plan', 'remembered for the next new conversation');
  w.ctx.localStorage.setItem('ow.permLast', 'auto');
  assert.equal(app.permDefault(), 'acceptEdits', 'a saved auto mode starts as 自动编辑');
  assert.equal(w.ctx.localStorage.getItem('ow.permLast'), 'acceptEdits');
});

