//! Terminal tabs: `ssh -tt` into the cloud workspace through a local PTY, running
//! `claude`, `codex` or a shell there. Output goes to the window through an IPC
//! channel; keystrokes, pastes and resizes come back by id.
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::ssh_path_text;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ow_core::ssh::{self, SshFiles, TermKind};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::State;

const MAX_TERMS: usize = 12;

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TermEvent {
    /// Base64 bytes from the terminal.
    Data { data: String },
    Exit { code: Option<u32> },
    /// How this tab's connection was set up (perf diagnostics, milliseconds).
    /// Sent once, before the first data, on the built-in client only.
    /// Holder-backed tab: "reconnecting" after a drop, "live" once re-attached.
    State { state: &'static str },
    Timing { dns_ms: u64, tcp_ms: u64, kex_ms: u64, auth_ms: u64, chan_ms: u64, link_ms: u64, transport: &'static str, route: String, reused: bool },
}

struct Term {
    sub_id: String,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// 0.3.68 local agent: the gateway forward of this tab (ends with it).
    _forward: Option<tokio::process::Child>,
}

#[derive(Default)]
pub struct Terms {
    map: Mutex<HashMap<String, Term>>,
    /// Built-in SSH client tabs (no local PTY/ConPTY): id -> (seat, input).
    natives: Mutex<HashMap<String, (String, tokio::sync::mpsc::UnboundedSender<crate::nssh::PtyIn>)>>,
    /// Shared built-in SSH connections, one per seat and connection epoch.
    pub pool: Arc<crate::nssh::Pool>,
    /// Holder tabs whose task has not finished yet (their close must reach the
    /// node before the connection goes, or the agent keeps running there).
    pub holders_live: Arc<std::sync::atomic::AtomicUsize>,
    /// 0.3.43: tab ids backed by a node holder (they re-attach, so they can move to a new route).
    pub holder_ids: Mutex<std::collections::HashSet<String>>,
}

impl Terms {
    pub fn close(&self, id: &str) {
        // Release the shared map before waiting for a killed child. Other
        // terminals must never be blocked behind process cleanup.
        if let Some((_, tx)) = self.natives.lock().unwrap().remove(id) { let _ = tx.send(crate::nssh::PtyIn::Close); return; }
        let term = { self.map.lock().unwrap().remove(id) };
        if let Some(t) = term {
            Self::dispatch_cleanup(t, |job| {
                std::thread::Builder::new().name("term-reap".into()).spawn(job)
            });
        }
    }
    fn dispatch_cleanup(
        t: Term,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<std::thread::JoinHandle<()>>,
    ) {
        // Keep recoverable ownership if the OS cannot create a worker.
        let pending = Arc::new(Mutex::new(Some(t)));
        let worker = pending.clone();
        let spawned = spawn(Box::new(move || {
            let term = { worker.lock().unwrap().take() };
            if let Some(t) = term { Self::reap_closed(t); }
        }));
        if spawned.is_err() {
            let term = { pending.lock().unwrap().take() };
            if let Some(t) = term { Self::reap_closed(t); }
        }
    }
    fn reap_closed(mut t: Term) {
        let _ = t.child.kill();
        drop(t.writer);
        drop(t.master);
        let _ = t.child.wait();
    }
    pub fn close_for(&self, sub_id: &str) {
        let mut ids: Vec<String> = self.map.lock().unwrap().iter().filter(|(_, t)| t.sub_id == sub_id).map(|(k, _)| k.clone()).collect();
        ids.extend(self.natives.lock().unwrap().iter().filter(|(_, (s, _))| s == sub_id).map(|(k, _)| k.clone()));
        for id in ids {
            self.close(&id);
        }
        self.pool.evict(sub_id);
    }
    pub fn close_all(&self) {
        self.close_tabs();
        // Shared connections go once holder tabs have told their node to end
        // (at most HOLDER_CLOSE_WAIT), never before.
        let (pool, live) = (self.pool.clone(), self.holders_live.clone());
        tauri::async_runtime::spawn(async move {
            let t = std::time::Instant::now();
            while live.load(std::sync::atomic::Ordering::SeqCst) > 0 && t.elapsed() < HOLDER_CLOSE_WAIT {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            pool.evict_all();
        });
    }

    /// For app exit: closes every tab and waits (at most HOLDER_CLOSE_WAIT) until
    /// holder tabs confirmed their close, then drops the shared connections.
    pub fn close_all_and_wait(&self) { self.close_all_within(HOLDER_CLOSE_WAIT) }

    /// 0.3.64 (Kris: beach ball on quit): the same with the caller's bound (the quit teardown runs off the main
    /// thread with a short total budget; holders that have not confirmed by then keep running on the node).
    pub fn close_all_within(&self, wait: std::time::Duration) {
        self.close_tabs();
        let t = std::time::Instant::now();
        while self.holders_live.load(std::sync::atomic::Ordering::SeqCst) > 0 && t.elapsed() < wait {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.pool.evict_all();
    }

    fn close_tabs(&self) {
        let mut ids: Vec<String> = self.map.lock().unwrap().keys().cloned().collect();
        ids.extend(self.natives.lock().unwrap().keys().cloned());
        for id in ids {
            self.close(&id);
        }
    }
}

/// Longest wait for holder tabs to confirm their close (frame + node ack).
pub const HOLDER_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_millis(3500);

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.clamp(5, 500), cols: cols.clamp(20, 1000), pixel_width: 0, pixel_height: 0 }
}

#[tauri::command]
pub async fn term_open(state: State<'_, Arc<AppState>>, sub_id: String, kind: TermKind, model: Option<String>, project_id: Option<String>, cols: u16, rows: u16, on_event: Channel<TermEvent>, resume: Option<String>, permission: Option<String>, fresh: Option<bool>, mcp_config: Option<String>, desk_conv: Option<String>, holder: Option<String>, scratch: Option<String>, local: Option<bool>, effort: Option<String>) -> CmdResult<String> {
    // 0.3.68: 「本机运行（不传文件）」: the agent runs here in the local folder; only model calls use the seat.
    if local == Some(true) { return open_local(&state, sub_id, kind, model, project_id, cols, rows, on_event, resume, permission).await; }
    // fresh: the output watchdog (0.3.18) reopens a silent tab once on its own, non-shared connection.
    let fresh = fresh.unwrap_or(false);
    // e2e: a seat connection whose term_open stalls (the hedged open must still show output).
    #[cfg(debug_assertions)]
    if !fresh && std::env::var("OPENWISES_E2E_STALL_OPEN").is_ok_and(|v| v == "1") { tokio::time::sleep(std::time::Duration::from_secs(60)).await; }
    let resume = resume.filter(|r| !r.is_empty());
    #[cfg(debug_assertions)]
    let t0 = std::time::Instant::now();
    let lang = state.lang();
    let connection_epoch = state.connection_epoch(&sub_id);
    let (conn, project_root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    // 0.3.58 local-first: a conversation without a folder runs in its own empty scratch folder on the node.
    let scratch_dir = if project_id.is_none() { scratch.as_deref().and_then(|c| ssh::scratch_root(&conn.endpoint.workspace, c)) } else { None };
    let project_root = scratch_dir.clone().unwrap_or(project_root);
    if model.as_deref().filter(|m| !m.is_empty()).is_some_and(|m| !ssh::model_matches_agent(kind, m)) {
        return Err(CmdError::text("model", &lang, "这个模型不适用于当前 AI Agent。", "That model is not available for this AI agent."));
    }
    if let Some(selected) = model.as_deref().filter(|m| !m.is_empty()) {
        // The seat's model list from this connection (models_list or an earlier
        // launch, at most 5 minutes old) — no second gateway round trip per tab.
        let stdout = match cached_catalog(&sub_id, connection_epoch.as_deref()) {
            Some(out) => out,
            None => {
                let catalog = crate::workspace::ssh_run(&state, &conn, ssh::MODELS_COMMAND, None, std::time::Duration::from_secs(30)).await?;
                if catalog.code != Some(0) || catalog.timed_out { String::new() } else { remember_catalog(&sub_id, connection_epoch.as_deref(), &catalog.stdout); catalog.stdout }
            }
        };
        if connection_epoch.is_none() || state.connection_epoch(&sub_id) != connection_epoch ||
            !ssh::allowed_terminal_selection(kind, selected, &stdout) {
            return Err(CmdError::text("model", &lang,
                "当前席位无法验证这个 Agent 的模型，请刷新连接后重试。",
                "Could not verify this agent's model for the current seat. Reconnect and try again."));
        }
    }
    if state.terms.map.lock().unwrap().len() + state.terms.natives.lock().unwrap().len() >= MAX_TERMS {
        return Err(CmdError::text("too_many", &lang, "标签页太多了，请先关闭一些。", "Too many tabs. Close some first."));
    }
    // 0.3.36: Claude starts with the 本机操作 MCP attached (off), so the switch never restarts it.
    let mut mcp_config = mcp_config.filter(|m| !m.is_empty());
    let mut desk_prefix = String::new();
    if kind == TermKind::Claude && mcp_config.is_none() {
        if let Some(conv) = desk_conv.as_deref() {
            if let Some((cfg, prefix)) = crate::desk::launch_attach(&state, &conn, &sub_id, conv).await { mcp_config = Some(cfg); desk_prefix = prefix; }
        }
    }
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let id = uuid::Uuid::new_v4().to_string();
    let remote = if project_id.is_some() {
        ssh::terminal_project_command_full(&conn.endpoint.workspace, &project_root, kind, model.as_deref(), &id, resume.as_deref(), permission.as_deref(), mcp_config.as_deref())
    } else {
        ssh::terminal_command_full(&project_root, kind, model.as_deref(), &id, resume.as_deref(), permission.as_deref(), mcp_config.as_deref())
    }
        .map_err(|e| if e == "permission" { CmdError::text("permission", &lang, "这个权限模式无效。", "That permission mode is not valid.") } else { CmdError::text("model", &lang, "这个模型名称无效。", "That model name is not valid.") })?;
    let remote = match &scratch_dir { Some(d) => format!("{}{remote}", ssh::scratch_prefix(d)), None => remote };
    // 0.3.61: a 「同步到云端」 folder opens before its first sync is done: make its node folder if missing.
    let remote = if project_id.as_deref().and_then(|id| crate::sync::project_mode(&state, id)).as_deref() == Some("sync") { format!("(umask 077; mkdir -p -- {}) 2>/dev/null; {remote}", ssh::shell_quote(&project_root)) } else { remote };
    // 0.3.26: the agents' colours as in a normal terminal. sshd drops COLORTERM (AcceptEnv) and the
    // terminal holder starts the command without the PTY request's TERM, so both are set here
    // (Claude Code fell back to a basic palette: a pale mascot instead of its orange).
    let remote = format!("export TERM=xterm-256color COLORTERM=truecolor; {desk_prefix}{}{remote}", resume.as_deref().map(ssh::single_holder_prefix).unwrap_or_default());
    // Debug builds: the exact remote command (no secrets: key paths stay in the ssh options).
    let effort_val = effort.as_deref().filter(|e| matches!(*e, "low" | "medium" | "high" | "max"));
    let remote = if let Some(ev) = effort_val {
        match kind {
            TermKind::Claude => format!("export CLAUDE_CODE_EFFORT_LEVEL={ev}; {remote}"),
            TermKind::Codex => format!("export CODEX_REASONING_EFFORT={ev}; {remote}"),
            TermKind::Shell => remote,
        }
    } else {
        remote
    };
    #[cfg(debug_assertions)]
    eprintln!("term {kind:?} model={:?} permission={:?} effort={:?} project={} prepared_ms={} remote: {remote}", model, permission, effort_val, project_id.is_some(), t0.elapsed().as_millis());
    if crate::nssh::using_native() {
        // Built-in client: the remote PTY's bytes go straight to xterm (no ConPTY).
        let target = crate::nssh::Target::from_endpoint(&conn.endpoint, &conn.key_file, &state.known_hosts_file());
        let connect_err = |state: &AppState, e: &crate::nssh::Error| {
            crate::workspace::applog(state, &format!("terminal {kind:?}: {e}"));
            CmdError::text("pty", &lang, "无法连接到节点，请重试。", "Could not connect to the node. Try again.")
        };
        let open_err = |state: &AppState, e: &crate::nssh::Error| {
            crate::workspace::applog(state, &format!("terminal {kind:?}: {e}"));
            CmdError::text("pty", &lang, "无法打开终端。", "Could not open the terminal.")
        };
        let (mut session, mut timing) = if fresh { crate::nssh::connect_timed(&target, std::time::Duration::from_secs(25)).await.map(|(s, t)| (Arc::new(s), t)).map_err(|e| connect_err(&state, &e))? } else { native_session(&state, &sub_id, connection_epoch.as_deref(), &target).await.map_err(|e| connect_err(&state, &e))? };
        let mut t_ch = std::time::Instant::now();
        let channel = match crate::nssh::open_channel(&session, crate::nssh::POOL_CHANNEL_WAIT).await {
            Ok(ch) => ch,
            // A shared connection that went silent: replace it once. Nothing was
            // sent on it for this tab, so nothing can run twice.
            Err(e) if timing.reused => {
                crate::workspace::applog(&state, &format!("terminal {kind:?}: shared connection did not answer ({e}), reconnecting"));
                state.terms.pool.evict(&sub_id);
                (session, timing) = native_session(&state, &sub_id, connection_epoch.as_deref(), &target).await.map_err(|e| connect_err(&state, &e))?;
                t_ch = std::time::Instant::now();
                crate::nssh::open_channel(&session, std::time::Duration::from_secs(25)).await.map_err(|e| open_err(&state, &e))?
            }
            Err(e) => return Err(open_err(&state, &e)),
        };
        if state.connection_epoch(&sub_id) != connection_epoch {
            // Disconnected or reconnected meanwhile: this tab must not start.
            return Err(open_err(&state, &crate::nssh::Error { step: "channel", message: "connection changed".into() }));
        }
        let (c, r) = (cols.clamp(20, 1000), rows.clamp(5, 500));
        // Nodes with the terminal holder: the tab survives drops (re-attach).
        // A fresh reopen (watchdog) never uses the holder: a plain PTY is the fallback path (0.3.19).
        let holder_cmd = if !fresh && crate::nssh::holder_enabled() && holder_cached(&sub_id, connection_epoch.as_deref(), &session).await {
            // 0.3.41 P0 (exit 143): the holder is named after the conversation (and its model /
            // permission), so a tab reopened after an app restart RE-ATTACHES to the live process instead
            // of resuming it (the resume's single-holder prefix used to SIGTERM the running Claude).
            let hid = holder.as_deref().filter(|h| !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).unwrap_or(&id);
            crate::nssh::holder_command(hid, c, r, &remote)
        } else { None };
        let channel = match &holder_cmd {
            Some(cmd) => crate::nssh::holder_exec(channel, cmd).await.map_err(|e| open_err(&state, &e))?,
            None => crate::nssh::pty_start(channel, &remote, c, r).await.map_err(|e| open_err(&state, &e))?,
        };
        let chan_ms = t_ch.elapsed().as_millis() as u64;
        crate::workspace::applog(&state, &format!("terminal {kind:?}: opened (shared={} channel+start {chan_ms} ms, holder={})", timing.reused, holder_cmd.is_some()));
        let via_channel = conn.endpoint.proxy_port != 0;
        // A reused connection keeps the route it was opened on (0.3.20: was always "direct").
        let (link_ms, ws_ms, edge_route) = match (via_channel, timing.reused) {
            (true, false) => state.tunnels.last_timing(&sub_id).unwrap_or((0, 0, "direct".into())),
            (true, true) => (0, 0, state.tunnels.last_timing(&sub_id).map(|t| t.2).unwrap_or_else(|| "direct".into())),
            _ => (0, 0, "direct".into()),
        };
        let _ = on_event.send(TermEvent::Timing {
            dns_ms: 0,
            // Through the node channel the transport set-up is the WebSocket to the
            // edge; the SSH handshake time excludes it and the centre link.
            tcp_ms: if via_channel { ws_ms } else { timing.tcp_ms },
            kex_ms: timing.kex_ms.saturating_sub(link_ms + ws_ms),
            auth_ms: timing.auth_ms,
            chan_ms,
            link_ms,
            transport: "russh",
            // Node channel: the Cloudflare edge route of this connection
            // ("direct" or "ip:<range>"); a reused connection keeps its own.
            route: if via_channel { edge_route } else { "public-ssh".into() },
            reused: timing.reused,
        });
        let (ev, ev_exit, st, tid) = (on_event.clone(), on_event, state.inner().clone(), id.clone());
        if let Some(cmd) = holder_cmd {
            let ev_state = ev.clone();
            let (st2, sub2, ep2, tg2) = (state.inner().clone(), sub_id.clone(), connection_epoch.clone(), target.clone());
            let reconnect: crate::nssh::Reconnect = std::sync::Arc::new(move || {
                let (st2, sub2, ep2, tg2) = (st2.clone(), sub2.clone(), ep2.clone(), tg2.clone());
                Box::pin(async move {
                    // Only while this seat is still connected in the same epoch.
                    if st2.connection_epoch(&sub2) != ep2 { return Err(crate::nssh::Error { step: "auth", message: "disconnected".into() }); }
                    native_session(&st2, &sub2, ep2.as_deref(), &tg2).await.map(|(s, _)| s)
                })
            });
            st.terms.holders_live.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            st.terms.holder_ids.lock().unwrap().insert(id.clone());
            route_watch(st.clone());
            let tx = crate::nssh::holder_run((session, channel), cmd, (c, r), reconnect,
                move |d| ev.send(TermEvent::Data { data: STANDARD.encode(d) }).is_ok(),
                move |s| { let _ = ev_state.send(TermEvent::State { state: s }); },
                move |code| {
                    st.terms.natives.lock().unwrap().remove(&tid);
                    st.terms.holder_ids.lock().unwrap().remove(&tid);
                    st.terms.holders_live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    let _ = ev_exit.send(TermEvent::Exit { code });
                });
            state.terms.natives.lock().unwrap().insert(id.clone(), (sub_id, tx));
            return Ok(id);
        }
        let tx = crate::nssh::pty_run(session, channel,
            move |d| ev.send(TermEvent::Data { data: STANDARD.encode(d) }).is_ok(),
            move |code| { st.terms.natives.lock().unwrap().remove(&tid); let _ = ev_exit.send(TermEvent::Exit { code }); });
        state.terms.natives.lock().unwrap().insert(id.clone(), (sub_id, tx));
        return Ok(id);
    }
    if !fresh { ensure_master(&state, &conn); }
    let ssh_bin = ssh::find_tool("ssh").ok_or_else(|| CmdError::text("ssh_missing", &lang, "这台电脑没有安装 OpenSSH 客户端。", "OpenSSH is not installed on this computer."))?;
    let mut args = ssh::ssh_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, &remote, true).map_err(|_| CmdError::text("failed", &lang, "无法打开终端。", "Could not open the terminal."))?;
    // A fresh reopen never rides the shared connection.
    if fresh { for a in args.iter_mut() { if a.starts_with("ControlPath=") { *a = "ControlPath=none".into(); } } }
    let pty = native_pty_system();
    let pair = pty.openpty(size(cols, rows)).map_err(|_| CmdError::text("pty", &lang, "无法打开终端。", "Could not open the terminal."))?;
    let mut cmd = CommandBuilder::new(ssh_bin);
    cmd.args(&args);
    cmd.env_clear();
    for (k, v) in ssh::child_env() {
        cmd.env(k, v);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let child = pair.slave.spawn_command(cmd).map_err(|_| CmdError::text("pty", &lang, "无法启动 ssh。", "Could not start ssh."))?;
    drop(pair.slave);
    run_pty(state.inner(), &lang, id, sub_id, pair.master, child, on_event, None)
}

/// 0.3.68: a local agent tab: the CLI in a local PTY, in the user's folder, with the seat's gateway forward.
#[allow(clippy::too_many_arguments)]
async fn open_local(state: &Arc<AppState>, sub_id: String, kind: TermKind, model: Option<String>, project_id: Option<String>, cols: u16, rows: u16, on_event: Channel<TermEvent>, resume: Option<String>, permission: Option<String>) -> CmdResult<String> {
    let lang = state.lang();
    if state.terms.map.lock().unwrap().len() + state.terms.natives.lock().unwrap().len() >= MAX_TERMS {
        return Err(CmdError::text("too_many", &lang, "标签页太多了，请先关闭一些。", "Too many tabs. Close some first."));
    }
    let p = crate::local_agent::prepare(state, &sub_id, kind, project_id.as_deref(), model.as_deref(), resume.as_deref(), permission.as_deref()).await?;
    let pty = native_pty_system();
    let pair = pty.openpty(size(cols, rows)).map_err(|_| CmdError::text("pty", &lang, "无法打开终端。", "Could not open the terminal."))?;
    let mut cmd = CommandBuilder::new(&p.bin);
    cmd.args(&p.args);
    cmd.cwd(&p.cwd);
    cmd.env_clear();
    for (k, v) in &p.env { cmd.env(k, v); }
    let child = pair.slave.spawn_command(cmd).map_err(|_| CmdError::text("pty", &lang, "无法启动 Claude。", "Could not start Claude."))?;
    drop(pair.slave);
    let id = uuid::Uuid::new_v4().to_string();
    run_pty(state, &lang, id, sub_id, pair.master, child, on_event, Some(p.forward))
}

#[allow(clippy::too_many_arguments)]
fn run_pty(st: &Arc<AppState>, lang: &str, id: String, sub_id: String, master: Box<dyn MasterPty + Send>, child: Box<dyn Child + Send + Sync>, on_event: Channel<TermEvent>, forward: Option<tokio::process::Child>) -> CmdResult<String> {
    let mut reader = master.try_clone_reader().map_err(|_| CmdError::text("pty", lang, "无法打开终端。", "Could not open the terminal."))?;
    let writer = master.take_writer().map_err(|_| CmdError::text("pty", lang, "无法打开终端。", "Could not open the terminal."))?;
    st.terms.map.lock().unwrap().insert(id.clone(), Term { sub_id, writer, master, child, _forward: forward });
    let st = st.clone();
    let tid = id.clone();
    std::thread::Builder::new()
        .name("term-read".into())
        .spawn(move || {
            let mut buf = [0u8; 16384];
            let mut receiver_closed = false;
            let mut read_failed = false;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // Unix PTY masters report EIO (5) when the last slave
                    // closes. Treat this as EOF, not as a fatal read failure.
                    Err(ref e) if cfg!(unix) && e.raw_os_error() == Some(5) => break,
                    Err(_) => { read_failed = true; break; },
                    Ok(n) => {
                        if on_event.send(TermEvent::Data { data: STANDARD.encode(&buf[..n]) }).is_err() {
                            receiver_closed = true;
                            break;
                        }
                    }
                }
            }
            let term = { st.terms.map.lock().unwrap().remove(&tid) };
            let code = term.and_then(|mut t| {
                // EOF can arrive before the OS reports the child exit. Keep
                // ownership and reap on this dedicated reader thread, not via
                // a single try_wait and not while holding the shared map lock.
                // Keep PTY handles during the grace period: closing the last
                // master prematurely can send HUP and replace the exit code.
                if !receiver_closed && !read_failed {
                    // Closing stdio is not proof that the process will exit.
                    // Allow a short natural exit, then bound cleanup even if
                    // the child ignores hangup and remains alive.
                    for _ in 0..50 {
                        match t.child.try_wait() {
                            Ok(Some(status)) => return Some(status.exit_code()),
                            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                            Err(_) => break,
                        }
                    }
                }
                let _ = t.child.kill();
                drop(reader);
                drop(t.writer);
                drop(t.master);
                t.child.wait().ok().map(|s| s.exit_code())
            });
            let _ = on_event.send(TermEvent::Exit { code });
        })
        .map_err(|_| CmdError::new("thread", "thread"))?;
    Ok(id)
}

/// Keystrokes or pasted text (UTF-8).
#[tauri::command]
pub fn term_write(state: State<'_, Arc<AppState>>, id: String, data: String) -> CmdResult<()> {
    // Folder sync yields while the user types (speed batch 4): keys and IME
    // commits (a short phrase, e.g. 「全部执行完」), not pastes.
    if is_typing(&data) { ow_sync::throttle::note_typing(); }
    if let Some((_, tx)) = state.terms.natives.lock().unwrap().get(&id) { let _ = tx.send(crate::nssh::PtyIn::Data(data.into_bytes())); return Ok(()); }
    let mut map = state.terms.map.lock().unwrap();
    if let Some(t) = map.get_mut(&id) {
        let _ = t.writer.write_all(data.as_bytes());
        let _ = t.writer.flush();
    }
    Ok(())
}

#[tauri::command]
pub fn term_resize(state: State<'_, Arc<AppState>>, id: String, cols: u16, rows: u16) -> CmdResult<()> {
    if let Some((_, tx)) = state.terms.natives.lock().unwrap().get(&id) { let _ = tx.send(crate::nssh::PtyIn::Resize(cols.clamp(20, 1000), rows.clamp(5, 500))); return Ok(()); }
    if let Some(t) = state.terms.map.lock().unwrap().get(&id) {
        let _ = t.master.resize(size(cols, rows));
    }
    Ok(())
}

#[tauri::command]
pub fn term_close(state: State<'_, Arc<AppState>>, id: String) {
    state.terms.close(&id);
}

#[derive(Serialize)]
pub struct ModelItem {
    pub id: String,
    /// "chat_only" for models with weak tool calling; None when unknown.
    pub note: Option<&'static str>,
}

#[derive(Serialize)]
pub struct ModelList {
    /// False when the workspace has no gateway settings yet.
    pub gateway: bool,
    pub models: Vec<ModelItem>,
    /// The node's codex launcher accepts --model (else the picker is Claude-only).
    pub codex_model: bool,
    /// The node's codex launcher also accepts third-party gateway models (--model-any).
    pub codex_any_model: bool,
}

/// Models this seat may use, from the node gateway, asked from inside the workspace.
#[tauri::command]
pub async fn models_list(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<ModelList> {
    let lang = state.lang();
    let conn = state.conn(&sub_id)?;
    let epoch = state.connection_epoch(&sub_id);
    let out = crate::workspace::ssh_run(&state, &conn, ssh::MODELS_COMMAND, None, std::time::Duration::from_secs(30)).await?;
    if out.code == Some(0) && !out.timed_out { remember_catalog(&sub_id, epoch.as_deref(), &out.stdout); }
    match ssh::parse_models(&out.stdout) {
        None if out.stdout.contains("openwises:no_gateway") => {
            crate::workspace::applog(&state, &format!("models {sub_id}: no_gateway"));
            Ok(ModelList { gateway: false, models: vec![], codex_model: false, codex_any_model: false })
        }
        None => {
            crate::workspace::applog(&state, &format!("models {sub_id}: unreadable (exit={:?}, timed_out={})", out.code, out.timed_out));
            Err(CmdError::text("models", &lang, "暂时读不到这个节点的模型列表。", "Could not read this node's model list right now."))
        }
        Some(ids) => {
            let cm = ssh::codex_takes_model(&out.stdout);
            let ca = ssh::codex_takes_any_model(&out.stdout);
            crate::workspace::applog(&state, &format!("models {sub_id}: {} raw (codex_model={cm}, codex_any={ca})", ids.len()));
            Ok(ModelList { gateway: true, codex_model: cm, codex_any_model: ca, models: ids.into_iter().map(|id| ModelItem { note: ssh::model_note(&id), id }).collect() })
        }
    }
}

#[cfg(all(test, unix))]
mod cleanup_failure_tests {
    use super::*;

    #[test]
    fn failed_worker_creation_recovers_and_reaps_child() {
        let pair = native_pty_system().openpty(size(80, 24)).unwrap();
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "exec sleep 20"]);
        let child = pair.slave.spawn_command(cmd).unwrap();
        let pid = child.process_id().unwrap();
        drop(pair.slave);
        let t = Term {
            sub_id: "isolated-cleanup-test".into(),
            writer: pair.master.take_writer().unwrap(),
            master: pair.master,
            child,
            _forward: None,
        };
        let started = std::time::Instant::now();
        Terms::dispatch_cleanup(t, |job| {
            // Model Builder::spawn failing without ever running its closure.
            drop(job);
            Err(std::io::Error::other("injected thread allocation failure"))
        });
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        let status = std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status().unwrap();
        assert!(!status.success(), "owned test child was not reaped");
    }
}

/// The agent's conversation id for a project root (or the whole workspace),
/// read from the agent's own session files on the node. None when not found.
#[tauri::command]
pub async fn agent_session_probe(state: State<'_, Arc<AppState>>, sub_id: String, kind: TermKind, project_id: Option<String>, since: i64, scratch: Option<String>, local: Option<bool>) -> CmdResult<Option<String>> {
    // 0.3.68: a local agent conversation lives in this computer's agent folder.
    if local == Some(true) { return Ok(if kind == TermKind::Claude { crate::local_agent::probe_for(&state, project_id.as_deref(), since) } else { None }); }
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    let root = if project_id.is_none() { scratch.as_deref().and_then(|c| ssh::scratch_root(&conn.endpoint.workspace, c)).unwrap_or(root) } else { root };
    let Some(cmd) = ssh::session_probe_command(kind, &root, since) else { return Ok(None) };
    let out = crate::workspace::ssh_run(&state, &conn, &cmd, None, std::time::Duration::from_secs(20)).await?;
    Ok(ssh::parse_session_probe(&out.stdout))
}

/// The working folder a conversation runs in on a seat (its folder copy, its scratch folder or the workspace).
fn conversation_root(state: &AppState, sub_id: &str, project_id: Option<&str>, scratch: Option<&str>) -> CmdResult<(crate::state::Conn, String)> {
    let (conn, root) = crate::sync::project_connection(state, sub_id, project_id)?;
    let root = if project_id.is_none() { scratch.and_then(|c| ssh::scratch_root(&conn.endpoint.workspace, c)).unwrap_or(root) } else { root };
    Ok((conn, root))
}
fn transcript_paths(state: &AppState, conv: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let d = state.data_dir.join("transcripts");
    (d.join(format!("{conv}.jsonl")), d.join(format!("{conv}.cwd")))
}

/// 0.3.61: keeps this computer's copy of a Claude conversation's transcript up to date (only when it
/// changed), so the conversation can continue on another seat later (local-first; owner-only file).
#[tauri::command]
pub async fn agent_transcript_pull(state: State<'_, Arc<AppState>>, sub_id: String, project_id: Option<String>, scratch: Option<String>, conv: String) -> CmdResult<bool> {
    let (conn, root) = conversation_root(&state, &sub_id, project_id.as_deref(), scratch.as_deref())?;
    let (file, meta) = transcript_paths(&state, &conv);
    let same = std::fs::read_to_string(&meta).ok().as_deref() == Some(root.as_str());
    let known = if same { std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0) } else { 0 };
    let Some(cmd) = ssh::transcript_read_command(&root, &conv, known) else { return Ok(false) };
    let out = crate::workspace::ssh_run(&state, &conn, &cmd, None, std::time::Duration::from_secs(120)).await?;
    if out.code != Some(0) { return Ok(false); }
    let Some((head, body)) = out.stdout.split_once('\n') else { return Ok(false) };
    let Some(n) = head.trim().strip_prefix("openwises:size:").and_then(|x| x.trim().parse::<u64>().ok()) else { return Ok(false) };
    if n == known && same { return Ok(true); }
    if body.len() as u64 != n { return Ok(false); }
    if let Some(d) = file.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = file.with_extension("jsonl.tmp");
    crate::chat::write_private_pub(&tmp, body.as_bytes()).map_err(|_| CmdError::new("write", "write"))?;
    std::fs::rename(&tmp, &file).map_err(|_| CmdError::new("write", "write"))?;
    let _ = crate::chat::write_private_pub(&meta, root.as_bytes());
    Ok(true)
}

/// 0.3.61: the conversation moved to another seat: its transcript (this computer's copy) is written there under
/// the new working folder, paths rewritten, so `claude --resume <id>` continues it. False = not possible
/// (no copy here); the caller then starts the conversation fresh.
#[tauri::command]
pub async fn agent_transcript_push(state: State<'_, Arc<AppState>>, sub_id: String, project_id: Option<String>, scratch: Option<String>, conv: String) -> CmdResult<bool> {
    let (conn, root) = conversation_root(&state, &sub_id, project_id.as_deref(), scratch.as_deref())?;
    let (file, meta) = transcript_paths(&state, &conv);
    let (Ok(body), Ok(old)) = (std::fs::read_to_string(&file), std::fs::read_to_string(&meta)) else { return Ok(false) };
    let body = if old.is_empty() || old == root { body } else { body.replace(&old, &root) };
    let Some(cmd) = ssh::transcript_write_command(&root, &conv) else { return Ok(false) };
    let out = crate::workspace::ssh_run(&state, &conn, &cmd, Some(body.as_bytes()), std::time::Duration::from_secs(120)).await?;
    let ok = out.code == Some(0) && (out.stdout.contains("openwises:written") || out.stdout.contains("openwises:exists"));
    crate::workspace::applog(&state, &format!("transcript: conversation carried to seat {sub_id}: {}", if ok { "ok" } else { "failed" }));
    Ok(ok)
}

// Model catalog per subscription and connection generation (see term_open).
type Catalogs = std::collections::HashMap<String, (std::time::Instant, String, String)>;
static CATALOGS: std::sync::Mutex<Option<Catalogs>> = std::sync::Mutex::new(None);
const CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(300);

fn remember_catalog(sub_id: &str, epoch: Option<&str>, stdout: &str) {
    let Some(epoch) = epoch else { return };
    if ssh::parse_models(stdout).is_none() { return; }
    let mut g = CATALOGS.lock().unwrap();
    g.get_or_insert_with(Default::default).insert(sub_id.to_string(), (std::time::Instant::now(), epoch.to_string(), stdout.to_string()));
}

fn cached_catalog(sub_id: &str, epoch: Option<&str>) -> Option<String> {
    let epoch = epoch?;
    let g = CATALOGS.lock().unwrap();
    let (at, e, out) = g.as_ref()?.get(sub_id)?;
    (e == epoch && at.elapsed() < CATALOG_TTL).then(|| out.clone())
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    #[test]
    fn catalog_is_reused_only_for_the_same_connection() {
        let out = "openwises:codex:OpenWises launcher accepts: --model\nopenwises:models:[\"codex/gpt-6.2-sol\"]";
        remember_catalog("sco_cat", Some("e1"), out);
        assert_eq!(cached_catalog("sco_cat", Some("e1")).as_deref(), Some(out));
        assert!(cached_catalog("sco_cat", Some("e2")).is_none(), "a reconnect asks the node again");
        assert!(cached_catalog("sco_cat", None).is_none());
        remember_catalog("sco_cat2", Some("e1"), "garbage");
        assert!(cached_catalog("sco_cat2", Some("e1")).is_none());
    }
}

/// Starts the shared SSH connection for this workspace login if none runs yet
/// (macOS/Linux). Later tabs, model switches and file actions reuse it.
pub fn ensure_master(state: &AppState, conn: &crate::state::Conn) {
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let Some(args) = ssh::master_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }) else { return };
    if crate::nssh::using_native() { return; }
    let Some(bin) = ssh::find_tool("ssh") else { return };
    let mut check: Vec<String> = args.iter().filter(|a| !matches!(a.as_str(), "-M" | "-N" | "-f")).cloned().collect();
    check.splice(0..0, ["-O".to_string(), "check".into()]);
    std::thread::spawn(move || {
        use std::process::{Command, Stdio};
        let alive = Command::new(&bin).args(&check).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        if !alive {
            // No pipes: the backgrounded master would hold them open.
            let st = Command::new(&bin).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            #[cfg(debug_assertions)]
            eprintln!("ssh master started: {:?}", st.map(|s| s.code()));
        }
    });
}

/// The built-in client connection for a tab: the seat's shared one (pool), or
/// a new one of its own when reuse is off or the seat is not connected.
async fn native_session(state: &AppState, sub_id: &str, epoch: Option<&str>, target: &crate::nssh::Target) -> Result<(crate::nssh::Shared, crate::nssh::Timing), crate::nssh::Error> {
    let wait = std::time::Duration::from_secs(25);
    match epoch {
        Some(epoch) if crate::nssh::reuse_enabled() => state.terms.pool.get(sub_id, epoch, target, wait).await,
        _ => crate::nssh::connect_timed(target, wait).await.map(|(s, t)| (Arc::new(s), t)),
    }
}

/// `workspace::ssh_run` on the seat's shared built-in connection (Windows).
/// None when not applicable (system ssh, reuse off, no node channel or no
/// connection epoch): the caller then runs the ssh child process as before.
/// Results look like the child's: exit 255 and the error on stderr when the
/// connection fails, `timed_out` after `timeout`.
pub async fn pooled_run(state: &AppState, conn: &crate::state::Conn, remote: &str, stdin: Option<&[u8]>, timeout: std::time::Duration) -> Option<CmdResult<crate::workspace::Output>> {
    if !crate::nssh::using_native() || !crate::nssh::reuse_enabled() { return None; }
    let sub = state.tunnels.sub_for_port(conn.endpoint.proxy_port)?;
    let epoch = state.connection_epoch(&sub)?;
    let target = crate::nssh::Target::from_endpoint(&conn.endpoint, &conn.key_file, &state.known_hosts_file());
    let work = async {
        let t_get = std::time::Instant::now();
        let (mut s, t) = state.terms.pool.get(&sub, &epoch, &target, std::time::Duration::from_secs(20)).await?;
        if !t.reused {
            // 0.3.25: where a new shared connection spends its time (cold-connect timings).
            let ch = state.tunnels.timing.lock().unwrap().get(&sub).cloned();
            crate::workspace::applog(state, &format!("pool {sub}: new connection in {} ms (tcp {} kex {} auth {}{})", t_get.elapsed().as_millis(), t.tcp_ms, t.kex_ms, t.auth_ms,
                ch.map(|(l, w, r)| format!("; channel link {l} ms, websocket {w} ms via {r}")).unwrap_or_default()));
        }
        let t_ch = std::time::Instant::now();
        let ch = match crate::nssh::open_channel(&s, crate::nssh::POOL_CHANNEL_WAIT).await {
            Ok(ch) => ch,
            // Not sent yet: safe to retry once on a new connection.
            Err(_) if t.reused => {
                state.terms.pool.evict(&sub);
                s = state.terms.pool.get(&sub, &epoch, &target, std::time::Duration::from_secs(20)).await?.0;
                crate::nssh::open_channel(&s, std::time::Duration::from_secs(20)).await?
            }
            Err(e) => return Err(e),
        };
        let ch_ms = t_ch.elapsed().as_millis();
        let r = crate::nssh::exec_on(ch, remote, stdin, 1 << 20).await;
        if !t.reused { crate::workspace::applog(state, &format!("pool {sub}: channel {ch_ms} ms, command {} ms", t_ch.elapsed().as_millis() - ch_ms)); }
        r
    };
    let out = match tokio::time::timeout(timeout, work).await {
        Err(_) => crate::workspace::Output { code: None, stdout: String::new(), stderr: String::new(), timed_out: true },
        Ok(Err(e)) => crate::workspace::Output { code: Some(255), stdout: String::new(), stderr: format!("{e}\n"), timed_out: false },
        Ok(Ok(o)) => crate::workspace::Output {
            code: Some(o.code.map(|c| c as i32).unwrap_or(255)),
            stdout: String::from_utf8_lossy(&o.stdout).into(),
            stderr: String::from_utf8_lossy(&o.stderr).into(),
            timed_out: false,
        },
    };
    Some(Ok(out))
}

/// Pre-connect after the seat's workspace connection was authorised, so the
/// first tab skips the SSH set-up (built-in client; the system ssh master is
/// started by `connect` itself). Off with `OPENWISES_SSH_REUSE=0`.
pub fn prewarm(state: Arc<AppState>, sub_id: String) {
    if !crate::nssh::using_native() || !crate::nssh::reuse_enabled() { return; }
    tauri::async_runtime::spawn(async move {
        let (Ok(conn), Some(epoch)) = (state.conn(&sub_id), state.connection_epoch(&sub_id)) else { return };
        let target = crate::nssh::Target::from_endpoint(&conn.endpoint, &conn.key_file, &state.known_hosts_file());
        if let Err(e) = state.terms.pool.get(&sub_id, &epoch, &target, std::time::Duration::from_secs(25)).await {
            crate::workspace::applog(&state, &format!("pre-connect {sub_id}: {e}"));
        }
        // 0.3.21: keep one warm session for the seat while it stays connected (same epoch):
        // touched every 4 minutes (never idle-reaped), re-made in the background when it died.
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(240)).await;
            if state.connection_epoch(&sub_id).as_deref() != Some(epoch.as_str()) { break; }
            if let Err(e) = state.terms.pool.get(&sub_id, &epoch, &target, std::time::Duration::from_secs(25)).await {
                crate::workspace::applog(&state, &format!("keep-warm {sub_id}: {e}"));
            }
        }
    });
}

/// A keystroke or an IME commit (short, one line, no bracketed paste).
fn is_typing(data: &str) -> bool {
    data.chars().count() <= 32 && !data.starts_with("\x1b[200~") && !data.trim_end_matches(['\r', '\n']).contains(['\r', '\n'])
}

#[cfg(test)]
mod typing_tests {
    #[test]
    fn keys_and_ime_commits_count_as_typing_pastes_do_not() {
        assert!(super::is_typing("a"));
        assert!(super::is_typing("\r"));
        assert!(super::is_typing("以上未完成任务，全部执行完"));
        assert!(!super::is_typing("\x1b[200~long paste\x1b[201~"));
        assert!(!super::is_typing("line one\nline two"));
        assert!(!super::is_typing(&"字".repeat(40)));
    }
}

// Whether the seat's workspace has the terminal holder, per connection epoch.
type HolderCache = std::collections::HashMap<String, (String, bool)>;
static HOLDERS: std::sync::Mutex<Option<HolderCache>> = std::sync::Mutex::new(None);

async fn holder_cached(sub_id: &str, epoch: Option<&str>, s: &crate::nssh::Session) -> bool {
    let Some(epoch) = epoch else { return false };
    if let Some((e, v)) = HOLDERS.lock().unwrap().get_or_insert_with(Default::default).get(sub_id) {
        if e == epoch { return *v; }
    }
    let v = crate::nssh::holder_available(s).await;
    HOLDERS.lock().unwrap().get_or_insert_with(Default::default).insert(sub_id.to_string(), (epoch.to_string(), v));
    v
}

/// 0.3.37: whether the seat's shared SSH connection is ready, still being set up, or absent
/// (a tab open that waits on a READY connection is a stall worth a parallel connection; one that
/// waits on a connection still in setup on a slow link is not).
#[tauri::command]
pub fn term_pool_state(state: State<'_, Arc<AppState>>, sub_id: String) -> String { state.terms.pool.state(&sub_id).to_string() }

/// 0.3.43 mid-session route switch: when the measured route of a seat's site changes, the shared
/// connection of that seat is dropped so its holder tabs re-attach over the new route (same
/// process, scrollback kept). Only when every open tab on that seat re-attaches; else new channels only.
fn route_watch(st: Arc<AppState>) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
    tauri::async_runtime::spawn(async move {
        let mut seen: HashMap<String, u64> = HashMap::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let subs: Vec<(String, bool)> = {
                let natives = st.terms.natives.lock().unwrap();
                let holders = st.terms.holder_ids.lock().unwrap();
                let mut by: HashMap<String, bool> = HashMap::new();
                for (id, (sub, _)) in natives.iter() { let e = by.entry(sub.clone()).or_insert(true); *e &= holders.contains(id); }
                by.into_iter().collect()
            };
            seen.retain(|k, _| subs.iter().any(|(s, _)| s == k));
            for (sub, all_holders) in subs {
                // A seat without a site yet has generation 0 (gen_of of an unknown host), so a site
                // that appears later with a bumped generation still counts as a route change.
                let Some(host) = crate::tunnel::host_of(&st, &sub) else { seen.entry(sub.clone()).or_insert(0); continue };
                let g = st.tunnels.edges.gen_of(&host);
                let prev = *seen.entry(sub.clone()).or_insert(g);
                if g == prev { continue; }
                seen.insert(sub.clone(), g);
                if !all_holders { crate::workspace::applog(&st, &format!("route switch {sub}: a tab cannot re-attach, new channels only")); continue; }
                crate::workspace::applog(&st, &format!("route switch {sub}: moving open tabs to the new route"));
                if cfg!(debug_assertions) { eprintln!("route-switch moved {sub}"); }
                st.terms.pool.evict(&sub);
            }
        }
    });
}
