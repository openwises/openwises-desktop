'use strict';
// 成为分享者 → 在这台电脑上部署节点: one card that checks this computer,
// installs the node (the OpenWises container under Docker Desktop) and removes
// it again. The host installer does the work (node_host.rs); this card
// shows its lines: ✓ / 已修复 / 跳过 / 提示 / ✗ with the reason.
// window.owNodeHost.mount(element)
(function () {
  const S = {
    zh: {
      title: '在这台电脑上部署节点',
      intro: '把这台电脑变成 OpenWises 节点，分享你的 AI 席位。使用你自己的节点不花钱。',
      planWin: '节点以 Docker 容器运行，补装缺少的 WSL2、Docker Desktop 和节点（下载约 1.6 GB，最多 4 GB 内存、40 GB 磁盘；可能需重启一次）。',
      planMac: '节点以 Docker 容器运行，补装缺少的 Docker Desktop 和节点（下载约 1.6 GB，最多 4 GB 内存、40 GB 磁盘）。',
      power: '重要：部署后本机不再自动睡眠或关机，耗电增加；笔记本合盖仍会睡眠，节点随之停止。', consent: '我同意修改电脑的睡眠/电源设置', consentNeeded: '请先勾选同意修改睡眠/电源设置。', help: '帮助中心 ↗', autologinBtn: '打开登录设置',
      other: 'Linux：在用户中心「安装节点」复制命令运行。',
      check: '检查这台电脑', deploy: '开始部署', checking: '正在检查…', running: '正在部署，请不要关闭本窗口…',
      admin: '下一步系统会请求管理员确认（Windows「是否允许此应用更改设备」/ Mac 密码框）。',
      st: { ok: '✓', repaired: '已修复', skipped: '跳过', warn: '提示', failed: '部署未完成，原因见上方 ✗ 和详情；可直接重试，不会重复安装。' },
      canRun: '✓ 这台电脑可以运行节点。', canRunMac: '✓ 这台 Mac 可以运行节点。', fix: '✗ 请先处理标 ✗ 的项目，再重新检查。',
      attempt: '第 {n} 次{m}', mInstall: '部署', mCheck: '检查', mUninstall: '移除', reasonPrefix: '原因：',
      dockerResume: 'Docker 已就绪，继续部署', dockerWait: 'Docker Desktop 尚未启动完成。窗口出现时点 Accept（可跳过登录），显示运行中后点「Docker 已就绪，继续部署」，无需新安装码。',
      nodeTitle: '本机节点', denied: '重新登录 Windows 后可查看状态', running2: '运行中', stopped: '已停止', notConnected: '未连接', dockerOff: 'Docker 未运行',
      stop: '停止', start: '启动', recheck: '重新检查', repair: '修复/更新', autostart: '开机自启动', on: '已开启', unknown: '未确认',
      powerState: '睡眠/电源设置', agreed: '已同意修改', notAgreed: '未修改', lastCheck: '上次', never: '还没有记录', okShort: '成功', failShort: '未完成',
      raw: '详情', full: '查看完整日志', connected: '节点已连接，几分钟内出现在「我的节点」。', copy: '复制', copied: '已复制', installer: '安装程序 {v}',
      labels: { os: '系统', macos: '系统', windows: '系统', arch: '处理器', cpu: '处理器', memory: '内存', ram: '内存', disk: '磁盘空间', docker: 'Docker Desktop', wsl: 'WSL2', virtualization: '虚拟化', power: '睡眠设置', sleep: '睡眠设置', proxy: '代理', network: '网络', tunnel: '节点通道', cloudflare: '节点通道', admin: '管理员权限', node: '节点容器', container: '节点容器', 'docker-download': '下载 Docker Desktop', 'image-download': '下载节点镜像', 'wsl-download': '下载 WSL', 'docker-wait': '等待 Docker 启动', download: '下载', load: '载入镜像', setup: '节点设置', login: 'Docker Desktop 只在登录电脑后运行：重启后需登录，节点才恢复；会自动重启的电脑请开启自动登录。', time: '系统时间', clock: '系统时间' },
      link: '确认页已在浏览器打开：3 分钟内在已登录 OpenWises 的浏览器里点「确认绑定」。', linkManual: '在已登录 OpenWises 的浏览器中打开此链接并点「确认绑定」：',
      restart: '需重启电脑，重启后打开 OpenWises 桌面端会自动继续。', resume: '重启后继续部署',
      done: '完成。几分钟内节点会出现在「我的节点」中。', failed: '部署没有完成，原因见上面的 ✗ 和详情；可以直接再试一次，不会重复安装。',
      declined: '已取消（没有获得管理员确认），什么都没有改动。',
      details: '详情', remove: '从这台电脑移除节点',
      removeFirst: '先在用户中心「我的节点」删除此节点（停止销售并结清席位），再回来点「确认移除」。',
      openNodes: '打开用户中心「我的节点」 ↗', confirmRemove: '确认移除', removed: '节点已从这台电脑移除。',
      laptop: '电脑睡眠或断网时使用者用不了；长期分享建议用常开的 Linux 服务器。',
      reattachAsk: '这台电脑之前运行过你的节点 {n} {name}。接回原节点？', reattachYes: '接回原节点', reattachNo: '部署为新节点',
      manage: "打开节点管理", manageHint: "点「打开节点管理」在网站上完成配置：接入订阅、设置套餐与价格。", localAdmin: "本机管理页", connectSubs: "接入订阅", plansShort: "设置套餐与价格", upTitle: "接入你的订阅", upNotReady: "节点更新到 1.0.15 后可以在这里接入你的 Claude / Codex 订阅。", upSeats: "可售 {n} 席", upRelogin: "重新登录", upSignIn: "{a}：登录并授权", upPlans: "设置套餐与价格 ↗", upCodeHint: "粘贴 {a} 页面上显示的授权码", upPaste: "粘贴", upFinish: "完成", upCancel: "取消", upNote: "使用单独授权，不读取本机已有的 Claude/Codex 登录；凭证只存在节点里。", upNeedsLogin: "{a} 订阅需要重新登录", upStatus: {"ok": "正常", "exhausted": "额度已用完", "needs_login": "需要重新登录", "lapsed": "已过期", "disabled": "已停用", "canceled_pending": "将取消"},
      login: 'Docker Desktop 只在你登录电脑后运行：电脑重启后要登录，节点才会恢复。会自动重启的电脑请开启自动登录。',
      licence: 'Docker Desktop：个人和小企业免费，大公司需付费订阅。',
      network: "公网地址", notJoined: "未接入", joinNetwork: "接入网络 ↗", keepAwake: "保持开机 …", keepAwakeGo: "同意并修复", nodeVersion: "节点版本", newVersion: "有新版本 {v}", update: "更新"
    },
    en: {
      title: 'Run a node on this computer',
      intro: 'Turn this computer into an OpenWises node and share your AI seats. Using your own node costs nothing.',
      planWin: 'The node runs as a Docker container. Missing parts are added: WSL2, Docker Desktop and the node (about 1.6 GB download, up to 4 GB memory and 40 GB disk; may need one restart).',
      planMac: 'The node runs as a Docker container. Missing parts are added: Docker Desktop and the node (about 1.6 GB download, up to 4 GB memory and 40 GB disk).',
      power: 'Important: after deploying, this computer no longer sleeps or shuts down on its own and uses more power; a laptop still sleeps when its lid closes, and the node stops then.', consent: 'I agree to change the sleep and power settings of this computer', consentNeeded: 'Tick the consent to change sleep and power settings first.', help: 'Help center ↗', autologinBtn: 'Open sign-in settings',
      other: 'On Linux, run the command from Install a node in your user center.',
      check: 'Check this computer', deploy: 'Deploy', checking: 'Checking…', running: 'Deploying; keep this window open…',
      admin: 'Next, the system asks for administrator approval (Windows: "Allow this app to make changes"; Mac: your password).',
      st: { ok: '✓', repaired: 'Repaired', skipped: 'Skipped', warn: 'Note', failed: 'Deployment did not finish; see the ✗ lines and details. Retry anytime; nothing is installed twice.' },
      canRun: '✓ This computer can run a node.', canRunMac: '✓ This Mac can run a node.', fix: '✗ Fix the items marked ✗, then check again.',
      attempt: 'Attempt {n} ({m})', mInstall: 'deploy', mCheck: 'check', mUninstall: 'remove', reasonPrefix: 'Reason: ',
      dockerResume: 'Docker is ready, continue', dockerWait: 'Docker Desktop is still starting. When its window appears, click Accept (sign-in can be skipped); once it is running, click “Docker is ready, continue”. No new install code needed.',
      nodeTitle: 'Node on this computer', denied: 'Sign in to Windows again to see the status', running2: 'Running', stopped: 'Stopped', notConnected: 'Not connected', dockerOff: 'Docker is not running',
      stop: 'Stop', start: 'Start', recheck: 'Check again', repair: 'Repair / update', autostart: 'Start at login', on: 'On', unknown: 'Not confirmed',
      powerState: 'Sleep / power settings', agreed: 'Changed with your consent', notAgreed: 'Not changed', lastCheck: 'Last run', never: 'Nothing recorded yet', okShort: 'done', failShort: 'not finished',
      raw: 'Details', full: 'Open the full log', connected: 'The node is connected and appears under My nodes within a few minutes.', copy: 'Copy', copied: 'Copied', installer: 'Installer {v}',
      labels: { os: 'System', macos: 'System', windows: 'System', arch: 'Processor', cpu: 'Processor', memory: 'Memory', ram: 'Memory', disk: 'Disk space', docker: 'Docker Desktop', wsl: 'WSL2', virtualization: 'Virtualization', power: 'Sleep settings', sleep: 'Sleep settings', proxy: 'Proxy', network: 'Network', tunnel: 'Node channel', cloudflare: 'Node channel', admin: 'Administrator rights', node: 'Node container', container: 'Node container', 'docker-download': 'Docker Desktop download', 'image-download': 'Node image download', 'wsl-download': 'WSL download', 'docker-wait': 'Waiting for Docker', download: 'Download', load: 'Image load', setup: 'Node setup', login: 'Docker Desktop runs only while you are signed in: after a restart, sign in to bring the node back. Turn on automatic sign-in if the computer restarts on its own.', time: 'System clock', clock: 'System clock' },
      link: 'Confirmation page opened: within 3 minutes, click Confirm connection in the browser where you are signed in.', linkManual: 'Open this link in the browser where you are signed in to OpenWises and click Confirm connection:',
      restart: 'Restart the computer. Open OpenWises Desktop afterwards and it continues here.', resume: 'Continue after the restart',
      done: 'Done. The node appears under My nodes within a few minutes.', failed: 'The deployment did not finish; see the ✗ lines and the details. You can try again; nothing is installed twice.',
      declined: 'Cancelled (administrator approval was not given). Nothing was changed.',
      details: 'Details', remove: 'Remove the node from this computer',
      removeFirst: 'First delete this node under My nodes in your user center (stops selling, settles seats), then come back and click Confirm removal.',
      openNodes: 'Open My nodes in the user center ↗', confirmRemove: 'Confirm removal', removed: 'The node is removed from this computer.',
      laptop: 'Buyers cannot use the node while the computer sleeps or is offline; for long-term sharing use an always-on Linux server.',
      reattachAsk: 'This computer ran your node {n} {name} before. Re-attach it?', reattachYes: 'Re-attach', reattachNo: 'Deploy as a new node',
      manage: "Open node management", manageHint: "Choose Open node management to finish setup on the website: connect subscriptions, set plans and prices.", localAdmin: "Local admin page", connectSubs: "Connect subscriptions", plansShort: "Set plans and prices", upTitle: "Connect your subscription", upNotReady: "Once the node is on 1.0.15 you can connect your Claude / Codex subscription here.", upSeats: "{n} seats to sell", upRelogin: "Sign in again", upSignIn: "{a}: sign in and authorize", upPlans: "Set plans and prices ↗", upCodeHint: "Paste the code shown on the {a} page", upPaste: "Paste", upFinish: "Done", upCancel: "Cancel", upNote: "Uses a separate authorization; this computer’s own Claude/Codex login is never read. Credentials stay in the node.", upNeedsLogin: "Your {a} subscription needs a new sign-in", upStatus: {"ok": "OK", "exhausted": "Allowance used up", "needs_login": "Needs sign-in", "lapsed": "Expired", "disabled": "Disabled", "canceled_pending": "Ending"},
      login: 'Docker Desktop runs only while you are signed in: after a restart, sign in and the node comes back. Turn on automatic sign-in for a computer that restarts on its own.',
      licence: 'Docker Desktop: free for personal use and small businesses; large companies need a paid subscription.',
      network: "Public address", notJoined: "Not joined", joinNetwork: "Join the network ↗", keepAwake: "Keep awake …", keepAwakeGo: "Agree and repair", nodeVersion: "Node version", newVersion: "New version {v}", update: "Update"
    }
  };
  // zh / en here; vi, id, th, lo from ui/lang/<code>.js (nodehost section).
  const L = () => { const l = window.i18n && window.i18n.lang; return S[l] || (window.owLang && window.owLang[l] && window.owLang[l].nodehost) || S.en; };
  const isZh = () => (window.i18n && window.i18n.lang) === 'zh';
  const cjk = t => /[\u3400-\u9fff]/.test(t);
  // The installer prints "中文 / English" pairs: keep the UI language only.
  function oneLang(text) {
    // Scripts from 2026-11-22: "english\tchinese" (no TAB = English only).
    const tab = String(text || '').indexOf('\t');
    if (tab >= 0) { const en = text.slice(0, tab).trim(), zh = text.slice(tab + 1).trim(); return isZh() ? (zh || en) : (en || zh); }
    const parts = String(text || '').split(' / ');
    if (parts.length < 2 || parts.length % 2) return String(text || '');
    const half = parts.length / 2, a = parts.slice(0, half).join(' / '), b = parts.slice(half).join(' / ');
    if (a === b) return a;
    const [zh, en] = cjk(a) && !cjk(b) ? [a, b] : cjk(b) && !cjk(a) ? [b, a] : [a, b];
    return isZh() ? zh : en;
  }
  function labelOf(id, s) { const k = String(id).toLowerCase(); return s.labels[k] || s.labels[k.split(/[._]/)[0]] || s.labels[k.split(/[._-]/)[0]] || id; }
  const MAX_LINES = 30;
  const fmt = (t, v) => t.replace('{v}', v);
  let current = null, listening = false, mounted = null, lastOffer = null;
  // 「接回原节点？」 offer (centre -16), sent just before node_host_install returns 7.
  if (window.ow && ow.listen) ow.listen('node-host-reattach', o => { lastOffer = o || null; });
  // Events and the outcome of the current run, replayed when the card is rebuilt
  // (a language switch re-renders every string in the new language).
  let hist = [], outcome = null, running = null, lastRun = null, consentOk = false;
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

  let localUrl = '';
  let pollTimer = null, nodeState = null, savedState = {}, keepOpen = false, latest = null;
  // 1.0.14 > 1.0.13 (numeric parts).
  const newer = (a, b) => { const x = String(a).split('.').map(Number), y = String(b).split('.').map(Number); for (let i = 0; i < Math.max(x.length, y.length); i++) { const d = (x[i] || 0) - (y[i] || 0); if (d) return d > 0; } return false; };
  function mount(root) {
    const s = L();
    mounted = root;
    if (pollTimer && typeof clearInterval === 'function') { clearInterval(pollTimer); pollTimer = null; }
    root.replaceChildren();
    const card = el('section', 'card node-host');
    const intro = el('p', null, s.intro);
    card.append(el('h2', null, s.title), intro);
    const warn = el('p', 'node-host-power'); warn.append(el('span', null, s.power), document.createTextNode(' '));
    const ph = el('button', 'btn link small', s.help); ph.onclick = () => window.owHelp && window.owHelp('node-host#power'); warn.append(ph);
    const cb = el('input'); cb.type = 'checkbox'; cb.checked = consentOk;
    const consent = el('label', 'node-host-consent'); consent.append(cb, el('span', null, s.consent));
    const plan = el('p', 'muted'), checks = el('ul', 'node-host-checks'), status = el('p', 'node-host-status');
    // Raw bilingual installer output for support: folded, wrapped, copyable.
    const det = el('details', 'node-host-raw'); const sum = el('summary', null, s.raw); det.append(sum);
    const log = el('pre', 'node-host-log'); const cp = el('button', 'btn small', s.copy); const full = el('button', 'btn link small', s.full);
    let shown = [];
    cp.onclick = async e => { e.preventDefault(); try { const text = await ow.invoke('node_host_log_text'); await navigator.clipboard.writeText(text || shown.join('\n')); cp.textContent = s.copied; setTimeout(() => { cp.textContent = s.copy; }, 1500); } catch {} };
    full.onclick = e => { e.preventDefault(); ow.invoke('node_host_open_log').catch(() => {}); };
    const tools = el('div', 'node-host-logtools'); tools.append(full, cp);
    det.append(tools, log);
    const meta = el('p', 'muted small node-host-meta'); meta.hidden = true;
    const last = el('p', 'muted small node-host-last'); last.hidden = true;
    let host = '';
    const actions = el('div', 'actions');
    const bCheck = el('button', 'btn', s.check), bDeploy = el('button', 'btn primary', s.deploy), bRemove = el('button', 'btn link', s.remove);
    actions.append(bCheck, bDeploy, bRemove);
    const notes = el('p', 'muted small', s.licence);
    // Deployed: one compact block (status, node #, autostart, power consent, last run) and
    // its actions; the first-time flow (plan, notice, consent, 开始部署) only when nothing is installed.
    const dep = el('div', 'node-host-deployed'); dep.hidden = true;
    const depHead = el('p', 'node-host-dephead'), depFacts = el('ul', 'node-host-facts');
    const depActions = el('div', 'actions');
    const bPower = el('button', 'btn'), bRecheck = el('button', 'btn', s.recheck), bRepair = el('button', 'btn', s.repair);
    depActions.append(bPower, bRecheck, bRepair);
    // 接入你的订阅 (0.3.18): the sharer's own Claude / Codex accounts on this node, via the node's owner API.
    const subsBox = el('div', 'node-host-upstream');
    const manageBox = el('div', 'node-host-manage');
    dep.append(depHead, manageBox, depFacts, depActions, subsBox);
    card.append(dep, plan, meta, warn, consent, notes, actions, status, last, checks, det);
    const firstTime = [plan, warn, consent, notes, bCheck, bDeploy, meta];
    // One short laptop line under 详情 in the deployed view.
    const laptopNote = el('p', 'muted small', s.laptop); det.append(laptopNote);
    function fmtWhen(sec) { try { return new Date(sec * 1000).toLocaleString(window.i18n && window.i18n.locale ? window.i18n.locale() : (isZh() ? 'zh-CN' : 'en-US'), { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }); } catch { return ''; } }
    function renderDeployed() {
      const n = nodeState || {}, sv = savedState || {};
      const deployed = !!(n.installed || sv.installed_at);
      dep.hidden = !deployed;
      firstTime.forEach(x => { x.hidden = deployed; });
      if (deployed && checks.parentNode !== det) det.append(checks); // the long list lives under 详情
      if (!deployed) return;
      const no = n.node_no || sv.node_no;
      const st = n.denied ? s.denied : !n.docker ? s.dockerOff : n.status === 'running' ? (n.connected === false ? s.notConnected : s.running2) : s.stopped;
      depHead.textContent = s.nodeTitle + (no ? ' #' + no : '') + ' · ' + st;
      // Desktop is the product. Node configuration lives on openwises.com 我的节点,
      // opened signed in; 本机管理页 only when the node runs here.
      manageBox.replaceChildren();
      const mg = el('button', 'btn primary', s.manage); mg.dataset.nodeManage = '1';
      mg.onclick = () => window.owNodeHost.openManage(n.instance_id || '', 'manage');
      const row1 = el('div', 'actions node-host-manage-row'); row1.append(mg);
      const cs = el('button', 'btn small', s.connectSubs); cs.onclick = () => { if (subsBox.scrollIntoView) subsBox.scrollIntoView({ block: 'center' }); };
      const pl = el('button', 'btn small', s.plansShort + ' ↗'); pl.onclick = () => window.owNodeHost.openManage(n.instance_id || '', 'plans');
      row1.append(cs, pl);
      if (localUrl) { const la = el('button', 'btn link small', s.localAdmin + ' ↗'); la.onclick = () => ow.invoke('owner_open_local').catch(() => {}); row1.append(la); }
      manageBox.append(row1, el('p', 'muted small', s.manageHint));
      depHead.className = 'node-host-dephead ' + (n.status === 'running' && n.connected !== false ? 'ok' : 'bad');
      depFacts.replaceChildren();
      const fact = (k, v) => { const li = el('li'); li.append(el('span', 'label', k), el('span', 'value muted', v)); depFacts.append(li); };
      // Network: joined (public address) or a link to join it on the main site.
      if (n.network_ready === false) {
        const v = el('span', 'value muted', s.notJoined + ' · ');
        const j = el('button', 'go-action', s.joinNetwork);
        j.onclick = () => ow.invoke('open_link', { url: 'https://openwises.com/instances/v1/onboarding/network?instance_id=' + encodeURIComponent(n.instance_id || '') }).catch(() => {});
        if (n.instance_id) v.append(j);
        const li = el('li'); li.append(el('span', 'label', s.network), v); depFacts.append(li);
      } else if (n.public_url) fact(s.network, n.public_url.replace(/^https?:\/\//, ''));
      fact(s.autostart, sv.autostart === 'ok' || sv.autostart === 'repaired' || sv.autostart === 'skipped' ? s.on : s.unknown);
      if (sv.power_consent) fact(s.powerState, s.agreed);
      else {
        // Opt in from here: 保持开机 … opens the notice and the consent in place, then repairs with --allow-power.
        const li = el('li'), v = el('span', 'value muted', s.notAgreed + ' · ');
        const k = el('button', 'go-action', s.keepAwake);
        k.onclick = () => { keepOpen = !keepOpen; renderDeployed(); };
        v.append(k); li.append(el('span', 'label', s.powerState), v); depFacts.append(li);
        if (keepOpen) {
          const box = el('li', 'node-host-keep');
          const w2 = el('p', 'node-host-power', s.power);
          const c2 = el('input'); c2.type = 'checkbox';
          const lab = el('label', 'node-host-consent'); lab.append(c2, el('span', null, s.consent));
          const go2 = el('button', 'btn primary small', s.keepAwakeGo); go2.disabled = true;
          c2.addEventListener('change', () => { go2.disabled = !c2.checked || busy; });
          go2.onclick = async () => { keepOpen = false; await install(true); refresh(); };
          box.append(w2, lab, go2); depFacts.append(box);
        }
      }
      if (n.version) {
        const li = el('li'), v = el('span', 'value muted', n.version);
        if (latest && newer(latest, n.version)) {
          v.append(' · ' + s.newVersion.replace('{v}', latest) + ' · ');
          const u = el('button', 'go-action', s.update); u.onclick = () => bRepair.onclick(); v.append(u);
        }
        li.append(el('span', 'label', s.nodeVersion), v); depFacts.append(li);
      }
      const lr = sv.last;
      fact(s.lastCheck, lr ? fmtWhen(lr.at) + ' · ' + ({ install: s.mInstall, check: s.mCheck, uninstall: s.mUninstall }[lr.mode] || lr.mode) + ' · ' + (lr.exit === 0 ? s.okShort : s.failShort + (lr.reason ? '：' + oneLang(lr.reason) : '')) : s.never);
      bPower.textContent = n.status === 'running' ? s.stop : s.start;
      bPower.disabled = busy || !n.docker || !n.installed;
      bRecheck.disabled = busy; bRepair.disabled = busy;
    }
    // ---- 接入你的订阅
    let upstream = null, upErr = '', flow = null, flowFamily = '', pollOn = false, since = 0;
    const TIERS = { pro: 'Pro', max_5x: 'Max', max: 'Max', max_20x: 'Max 20x', ultra: 'Ultra', plus: 'Plus', prolite: 'Pro Lite', team: 'Team' };
    const SEATS = { max_5x: 4, max: 4, max_20x: 4, ultra: 8 };
    const famName = f => (f === 'codex' ? 'Codex' : 'Claude');
    async function loadUpstream() {
      try { upstream = await ow.invoke('owner_upstream'); upErr = ''; if (!pollOn) { pollOn = true; poll(); } }
      catch (e) { upstream = null; upErr = (e && e.code) || 'failed'; }
      renderUpstream();
    }
    async function poll() {
      while (mounted === root && upstream) {
        try { const v = await ow.invoke('owner_events', { since }); if (v && v.now) since = v.now; if (v && (v.changed || (v.events && v.events.length))) { const before = JSON.stringify((upstream.accounts || []).map(a => a.ref + a.status)); await loadUpstream(); const bad = (upstream && upstream.accounts || []).find(a => a.status === 'needs_login' || a.status === 'lapsed'); if (bad && JSON.stringify((upstream.accounts || []).map(a => a.ref + a.status)) !== before && window.owToast) window.owToast(s.upNeedsLogin.replace('{a}', famName(bad.family))); } }
        catch { await new Promise(r => setTimeout(r, 30000)); }
      }
      pollOn = false;
    }
    async function startAuth(family, ref) {
      upErr = '';
      try { const v = await ow.invoke('owner_auth_start', { family, account: ref || null }); flow = v.mode === 'code' ? v.flow : null; flowFamily = family; }
      catch (e) { upErr = ow.message(e); }
      renderUpstream();
    }
    if (!window.__owOwnerAuth) { window.__owOwnerAuth = true; ow.listen('owner-auth', ev => { if (window.owNodeHost && window.owNodeHost._ownerDone) window.owNodeHost._ownerDone(ev); }); }
    window.owNodeHost._ownerDone = ev => { if (ev && ev.ok === false) upErr = ev.message || ''; loadUpstream(); };
    function renderUpstream() {
      subsBox.replaceChildren();
      subsBox.append(el('h3', 'node-host-uptitle', s.upTitle));
      if (upErr === 'no_key' || upErr === 'unreachable') { subsBox.append(el('p', 'muted small', s.upNotReady)); return; }
      const list = el('ul', 'node-host-facts');
      for (const a of (upstream && upstream.accounts) || []) {
        const li = el('li');
        const seats = a.status === 'ok' && SEATS[a.tier] ? ' · ' + s.upSeats.replace('{n}', SEATS[a.tier]) : '';
        const v = el('span', 'value', [famName(a.family) + ' ' + (TIERS[a.tier] || a.tier || ''), s.upStatus[a.status] || a.status].join(' · ') + seats + (a.hint ? ' · ' + a.hint : ''));
        if (a.status === 'needs_login' || a.status === 'lapsed') { const b = el('button', 'go-action', s.upRelogin); b.onclick = () => startAuth(a.family, a.ref); v.append(' · ', b); }
        li.append(el('span', 'label', famName(a.family)), v); list.append(li);
      }
      subsBox.append(list);
      const acts = el('div', 'actions');
      for (const f of ['claude', 'codex']) { const b = el('button', 'btn small', s.upSignIn.replace('{a}', famName(f))); b.onclick = () => startAuth(f); acts.append(b); }
      if ((upstream && upstream.accounts || []).some(a => a.status === 'ok')) { const p = el('button', 'go-action', s.upPlans); p.onclick = () => window.owNodeHost.openManage((nodeState || {}).instance_id || '', 'plans'); acts.append(p); }
      subsBox.append(acts);
      if (flow) {
        // Claude: the provider shows a code; paste it here (the clipboard is read on 粘贴).
        const box = el('div', 'node-host-code'); const inp = el('input'); inp.type = 'text'; inp.placeholder = s.upCodeHint.replace('{a}', famName(flowFamily)); inp.autocomplete = 'off';
        const paste = el('button', 'btn small', s.upPaste); paste.onclick = async () => { try { inp.value = (await ow.invoke('clip_read')) || ''; } catch {} };
        const done = el('button', 'btn primary small', s.upFinish);
        done.onclick = async () => { const f = flow; try { await ow.invoke('owner_auth_finish', { flow: f, code: inp.value }); flow = null; upErr = ''; await loadUpstream(); } catch (e) { upErr = ow.message(e); renderUpstream(); } };
        const cancel = el('button', 'btn link small', s.upCancel); cancel.onclick = () => { ow.invoke('owner_auth_cancel', { flow }).catch(() => {}); flow = null; renderUpstream(); };
        box.append(inp, paste, done, cancel); subsBox.append(box);
      }
      if (upErr && upErr !== 'no_key' && upErr !== 'unreachable') subsBox.append(el('p', 'status error', upErr));
      subsBox.append(el('p', 'muted small', s.upNote));
    }
    async function refresh() {
      try { nodeState = await ow.invoke('node_host_node'); } catch {}
      try { localUrl = (await ow.invoke('owner_local_url')) || ''; } catch { localUrl = ''; }
      try { const st = await ow.invoke('node_host_status'); savedState = (st && st.saved) || {}; } catch {}
      if (latest === null) { try { latest = (await ow.invoke('node_host_latest')) || ''; } catch { latest = ''; } }
      renderDeployed();
      if ((nodeState || {}).status === 'running' && !upstream && !flow) loadUpstream();
    }
    bPower.onclick = async () => {
      const startIt = !(nodeState && nodeState.status === 'running');
      bPower.disabled = true;
      try { await ow.invoke('node_host_power', { start: startIt }); } catch (e) { status.textContent = ow.message(e); }
      await refresh();
    };
    bRecheck.onclick = () => bCheck.onclick();
    bRepair.onclick = async () => { await install(!!savedState.power_consent); refresh(); };
    refresh();
    pollTimer = setInterval(() => { if (mounted === root && !busy) refresh(); }, 30000);
    const cityOk = () => !window.owCity || !!window.owCity.confirmed();
    const syncDeploy = () => { bDeploy.disabled = busy || !consentOk || !cityOk(); bDeploy.title = !cityOk() ? window.i18n.t('city.needed') : consentOk ? '' : s.consentNeeded; };
    cb.addEventListener('change', () => { consentOk = cb.checked; syncDeploy(); });
    root.append(card);

    let busy = !!running, failedSeen = false;
    const rows = new Map();
    function setBusy(b, text) { busy = b; [bCheck, bRemove].forEach(x => { x.disabled = b; }); syncDeploy(); if (text != null) status.textContent = text; }
    function row(ev) {
      let li = rows.get(ev.id);
      if (!li) { li = el('li'); rows.set(ev.id, li); checks.append(li); }
      // A check run changes nothing: a "repaired" row there is shown as a note, never as Repaired.
      const st = lastRun === 'checking' && ev.status === 'repaired' ? 'warn' : ev.status;
      li.className = 'node-host-row st-' + st;
      li.replaceChildren(el('span', 'mark', s.st[st] || st), el('span', 'label', labelOf(ev.id, s)), el('span', 'value muted', oneLang(ev.detail)));
      if (ev.id === 'autologin' && ev.status !== 'ok') { const b = el('button', 'btn small', s.autologinBtn); b.onclick = () => ow.invoke('node_host_open_login_settings').catch(() => {}); li.append(b); }
      if (ev.status === 'failed') failedSeen = true;
    }
    const handle = ev => {
      if (ev.kind === 'check') row(ev);
      else if (ev.kind === 'line') {
        if (!ev.text.trim() || /^OW[A-Z]+\b/.test(ev.text.trim())) return; // other machine lines stay in the run log file
        const one = oneLang(ev.text);
        if (!isZh() && cjk(one)) return; // a line with no English half is not shown in EN
        shown.push(one); if (shown.length > MAX_LINES) shown = shown.slice(-MAX_LINES);
        log.textContent = shown.join('\n');
        // Header lines go to the card intro (version) or nowhere (the licence is already in the card).
        const v = !meta.textContent && ev.text.match(/\bv?(\d+\.\d+(?:\.\d+)?)\b/);
        if (v && /install|安装/i.test(ev.text)) { meta.textContent = fmt(s.installer, v[1]); meta.hidden = !dep.hidden; }
      }
      else if (ev.kind === 'link') {
        const p = el('p', 'node-host-link', ev.opened ? s.link : s.linkManual);
        if (!ev.opened) { const a = el('code', null, ev.url); p.append(' ', a); }
        status.replaceChildren(p);
      } else if (ev.kind === 'restart') status.textContent = s.restart;
      else if (ev.kind === 'say') {
        const li = el('li', 'node-host-row st-say'); li.append(el('span', 'mark', '·'), el('span', 'value', isZh() ? ev.zh : ev.en)); checks.append(li);
      }
      else if (ev.kind === 'summary') {
        const m = { install: s.mInstall, check: s.mCheck, uninstall: s.mUninstall }[ev.mode] || ev.mode;
        last.textContent = s.attempt.replace('{n}', ev.attempt).replace('{m}', m) + (ev.reason ? ' · ' + s.reasonPrefix + oneLang(ev.reason) : '');
        last.hidden = false;
      }
    };
    current = ev => { hist.push(ev); handle(ev); };
    for (const ev of hist) handle(ev);
    if (!listening) { listening = true; ow.listen('node-host', ev => current && current(ev)); }

    // The outcome as keys, so a rebuilt card shows it in the new language.
    function show(o) {
      if (!o) return;
      const t2 = k => (k && s[k]) || '';
      status.className = 'node-host-status' + (o.cls ? ' ' + o.cls : '');
      // Deployed view: no first-run sentences (节点已连接… / laptop); the block above says it.
      if (!dep.hidden && (o.key === 'connected' || o.key === 'done')) { status.textContent = ''; return; }
      status.textContent = o.text != null ? o.text : t2(o.key);
      if (o.deploy) bDeploy.textContent = t2(o.deploy);
      if (o.note && dep.hidden) { last.hidden = false; last.textContent = t2(o.note); }
    }
    async function go(cmd, runningKey, args) {
      hist = []; outcome = null; rows.clear(); checks.replaceChildren(); log.textContent = ''; shown = []; failedSeen = false; status.className = 'node-host-status';
      running = runningKey; lastRun = runningKey; setBusy(true, s[runningKey]);
      try {
        return await ow.invoke(cmd, args || {});
      } catch (e) {
        outcome = { text: ow.message(e) }; return -1;
      } finally { running = null; setBusy(false); }
    }

    bCheck.onclick = async () => {
      const code = await go('node_host_check', 'checking');
      if (code >= 0) outcome = code === 0 && !failedSeen ? { key: host === 'mac' ? 'canRunMac' : 'canRun', cls: 'ok' } : { key: 'fix', cls: 'bad' };
      show(outcome);
    };
    bDeploy.onclick = async () => {
      if (!consentOk) { status.textContent = s.consentNeeded; return; }
      if (window.owCity && !window.owCity.confirmed()) { status.textContent = window.i18n.t('city.needed'); return; }
      await install(true);
    };
    // 开始部署 (with consent) and 修复/更新 (keeps the earlier power choice) share the install path.
    async function install(allowPower, reattach) {
      // Centre -16 (features.node_reattach): send this computer's machine hash; a node of this
      // account ran here before → 「接回原节点？」 (exit 7), then the same call with the answer.
      const feat = window.owFeatures ? window.owFeatures() : {};
      const code = await go('node_host_install', 'running', { allowPower, machine: !!feat.node_reattach, reattach: reattach == null ? null : reattach });
      if (code === 7) { askReattach(allowPower); return; }
      if (code === 0) outcome = { key: 'connected', cls: 'ok', note: 'laptop' };
      else if (code === 3) outcome = { key: 'restart', deploy: 'resume' };
      else if (code === 5) outcome = { key: 'declined' };
      else if (code === 6) outcome = { key: 'dockerWait', deploy: 'dockerResume' };
      else if (code > 0) outcome = { key: 'failed', cls: 'bad' };
      show(outcome);
    }
    function askReattach(allowPower) {
      const o = lastOffer || {};
      const p = el('p', null, s.reattachAsk.replace('{n}', o.node_no ? '#' + o.node_no : '').replace('{name}', o.name || '').replace(/\s+([?？])/, '$1'));
      const yes = el('button', 'btn primary', s.reattachYes), no = el('button', 'btn', s.reattachNo);
      yes.onclick = () => install(allowPower, true); no.onclick = () => install(allowPower, false);
      status.className = 'node-host-status'; status.replaceChildren(p, yes, document.createTextNode(' '), no);
    }
    bRemove.onclick = () => {
      const p = el('p', null, s.removeFirst), open = el('button', 'btn', s.openNodes), ok = el('button', 'btn danger', s.confirmRemove);
      open.onclick = () => ow.invoke('open_link', { url: 'https://openwises.com/account#nodes' }).catch(() => {});
      ok.onclick = async () => {
        const code = await go('node_host_uninstall', 'running');
        outcome = code === 0 ? { key: 'removed' } : code === 5 ? { key: 'declined' } : code > 0 ? { key: 'failed', cls: 'bad' } : outcome;
        show(outcome);
      };
      status.replaceChildren(p, open, document.createTextNode(' '), ok);
    };

    ow.invoke('node_host_status').then(st => {
      host = st.host || '';
      if (st.host === 'windows') plan.textContent = s.planWin;
      else if (st.host === 'mac') plan.textContent = s.planMac;
      else { plan.textContent = ''; const lk = el('button', 'go-action', s.other + ' ↗'); lk.onclick = () => ow.invoke('open_link', { url: 'https://openwises.com/account#downloads' }).catch(() => {}); plan.append(lk); [bCheck, bDeploy, bRemove].forEach(x => { x.hidden = true; }); }
      if (!outcome && st.resume) outcome = { key: 'restart', deploy: 'resume' };
      else if (!outcome && st.resume_docker) outcome = { key: 'dockerWait', deploy: 'dockerResume' };
      if (running) status.textContent = s[running]; else show(outcome);
    }).catch(() => {});
    setBusy(!!running);
  }
  // e2e (debug builds): feed sample installer events into the mounted card.
  // relabel(): rebuild the mounted card in the current language (events and outcome replayed).
  // 打开节点管理 / 设置套餐与价格: the main site, signed in through web-handoff (target site,
  // centre -14b); before that the same page opens plainly and the user signs in there.
  const MANAGE = { manage: id => (id ? '/account/nodes/detail?instance_id=' + encodeURIComponent(id) : '/account#nodes'), plans: id => (id ? '/account/nodes/plans?instance_id=' + encodeURIComponent(id) : '/account#nodes') };
  function openManage(id, what) {
    const path = (MANAGE[what] || MANAGE.manage)(id);
    return ow.invoke('web_handoff', { target: 'site', returnTo: path }).catch(() => ow.invoke('open_link', { url: 'https://openwises.com' + path }).catch(() => {}));
  }
  window.owNodeHost = { mount, openManage, relabel: () => { if (mounted) mount(mounted); }, _feed: ev => current && current(ev) };
})();
