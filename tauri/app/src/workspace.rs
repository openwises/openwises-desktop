//! One-click connect to a subscription's cloud workspace with the system OpenSSH.
use crate::auth::with_api;
use crate::state::{AppState, CmdError, CmdResult, Conn};
use ow_core::api::Workspace;
use ow_core::ssh::{self, AppKnownHosts, Endpoint, KeyLookup, PinDecision, SshFiles};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Serialize, Default)]
pub struct ConnectResult {
    /// ready | needs_ssh_key | key_missing | key_permissions | host_key_confirm |
    /// host_key_mismatch | host_key_changed | not_ready | pending | unavailable |
    /// ssh_missing | auth_failed | disconnected | workspace_missing | workspace_readonly | failed
    pub state: String,
    pub message: String,
    pub label: String,
    pub workspace: String,
    pub missing: Vec<String>,
    pub register_url: String,
    pub fingerprints: Vec<Fingerprint>,
    pub key_name: String,
    /// Technical reason for support (shown folded as 「技术详情」).
    pub detail: String,
    /// key_pending: the node installs the key later; connect again after this many seconds.
    pub retry_after_s: u64,
}

#[derive(Serialize, Clone)]
pub struct Fingerprint {
    pub key_type: String,
    pub fingerprint: String,
}

fn msg(state: &str, lang: &str) -> String {
    let (zh, en) = match state {
        "ready" => ("已连接节点，可以开始对话了。", "Connected to the node. You can start a conversation."),
        "needs_ssh_key" => ("点「连接」会自动登记，无需操作。", "Choose Connect: the key is registered automatically, nothing to do."),
        "key_missing" => ("这台电脑上没有和网站登记的公钥匹配的私钥。可以生成一把新密钥并重新登记。", "No key on this computer matches the public key registered on the site. You can create a new key and register it."),
        "key_permissions" => ("你的私钥文件其他用户也能读取，SSH 会拒绝使用。请把它改为只有自己可读（例如 chmod 600）。", "Your private key file can be read by other users, so SSH refuses it. Make it readable only by you (for example chmod 600)."),
        "host_key_confirm" => ("第一次连接：请核对服务器指纹，与节点公布的一致再点「信任」。", "First connection: check the server fingerprint and choose Trust only if it matches what the node shows."),
        "host_key_mismatch" => ("服务器指纹与 OpenWises 登记的不一致，已拒绝连接。请联系节点。", "The server fingerprint does not match the one OpenWises has on file. The connection was refused. Contact the node."),
        "host_key_changed" => ("服务器身份已变化，已暂停连接。请先让节点确认新的服务器密钥，再移除旧密钥。", "The server identity changed, so connecting is paused. Ask the node to confirm the new server key before removing the old one."),
        "not_ready" => ("节点还没准备好你的席位。", "The node has not set up your seat yet."),
        "pending" => ("节点还没报告你的席位，请稍后再试。", "The node has not reported your seat yet. Try again shortly."),
        "unavailable" => ("这项订阅当前不可用（未付款、已结束或已撤销）。", "This subscription is not usable right now (unpaid, ended or revoked)."),
        "ssh_missing" => ("这台电脑没有安装 OpenSSH 客户端。请先安装再重试。", "OpenSSH is not installed on this computer. Install the OpenSSH client and try again."),
        "auth_failed" => ("服务器拒绝了你的密钥。请确认网站上登记的是这台电脑的公钥（登记后约 2 分钟生效）。", "The server refused your key. Make sure the key registered on the site is this computer's (it takes about 2 minutes to apply)."),
        "disconnected" => ("连不上服务器，请检查网络后重试。", "Can't reach the server. Check your network and try again."),
        "workspace_missing" => ("节点正在准备你的席位，稍后自动重试。", "The node is setting up your seat; retrying shortly."),
        "workspace_readonly" => ("节点的问题：你的席位目录不可写。请联系节点管理员。", "Node problem: your seat folder on the node is not writable. Contact the node operator."),
        "key_pending" => ("正在准备，稍等…", "Getting ready, one moment…"),
        "key_failed" => ("节点没有接受这台电脑的密钥，请稍后点「重试」。", "The node did not accept this computer's key. Choose Try again shortly."),
        _ => ("连接检查失败，请稍后再试。", "The connection check failed. Try again later."),
    };
    if lang == "zh" { zh } else { en }.to_string()
}

/// Windows WSAENOBUFS (10055) / "no buffer space": the local socket stack is briefly
/// exhausted; a retry seconds later works.
fn local_socket_busy(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("os error 10055") || s.contains("no buffer space") || s.contains("wsaenobufs") || s.contains("系统缓冲区空间不足")
}

fn result(st: &str, lang: &str) -> ConnectResult {
    ConnectResult { state: st.into(), message: msg(st, lang), ..Default::default() }
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// Path text for OpenSSH options (forward slashes work on Windows too).
pub fn ssh_path_text(p: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(p.to_string_lossy().replace('\\', "/"))
    } else {
        p.to_path_buf()
    }
}

pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Runs a system tool (no shell) with the minimal environment, optional stdin,
/// a time limit and bounded output.
pub async fn run_tool(program: &Path, args: &[String], stdin: Option<&[u8]>, timeout: Duration, max: usize) -> std::io::Result<Output> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).env_clear().envs(ssh::child_env()).env("LC_ALL", "C").stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn()?;
    let input = stdin.map(|b| b.to_vec());
    let mut sin = child.stdin.take();
    let mut sout = child.stdout.take().expect("piped");
    let mut serr = child.stderr.take().expect("piped");
    let work = async {
        let w = async {
            if let (Some(s), Some(data)) = (sin.as_mut(), input) {
                let _ = s.write_all(&data).await;
            }
            drop(sin.take());
        };
        let r1 = async {
            let mut b = Vec::new();
            let _ = (&mut sout).take(max as u64).read_to_end(&mut b).await;
            b
        };
        let r2 = async {
            let mut b = Vec::new();
            let _ = (&mut serr).take(65536).read_to_end(&mut b).await;
            b
        };
        let (_, o, e) = tokio::join!(w, r1, r2);
        let status = child.wait().await;
        (status, o, e)
    };
    match tokio::time::timeout(timeout, work).await {
        Ok((status, o, e)) => Ok(Output { code: status.ok().and_then(|s| s.code()), stdout: String::from_utf8_lossy(&o).into(), stderr: String::from_utf8_lossy(&e).into(), timed_out: false }),
        Err(_) => Ok(Output { code: None, stdout: String::new(), stderr: String::new(), timed_out: true }),
    }
}

/// Runs one remote command over the workspace connection.
pub async fn ssh_run(state: &AppState, conn: &Conn, remote: &str, stdin: Option<&[u8]>, timeout: Duration) -> CmdResult<Output> {
    // Windows built-in client: the seat's shared connection (speed batch 1).
    if let Some(o) = crate::term::pooled_run(state, conn, remote, stdin, timeout).await { return o; }
    let lang = state.lang();
    let (ssh_bin, mut full) = crate::nssh::ssh_cmd().ok_or_else(|| CmdError::new("ssh_missing", msg("ssh_missing", &lang)))?;
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let args = ssh::ssh_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, remote, false).map_err(|_| CmdError::new("failed", msg("failed", &lang)))?;
    full.extend(args);
    run_tool(&ssh_bin, &full, stdin, timeout, 1 << 20).await.map_err(|_| CmdError::new("failed", msg("failed", &lang)))
}

async fn workspace_doc(state: &AppState, sub_id: &str) -> CmdResult<Workspace> {
    let lang = state.lang();
    let id = sub_id.to_string();
    with_api(state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        let id = id.clone();
        async move { api.workspace(&id, &t, &lang).await }
    })
    .await
}

/// Connect: workspace document -> local key -> pinned server key -> check.
/// `trust` lists fingerprints the user confirmed (only used when the centre
/// reported no server keys).
#[tauri::command]
pub async fn ws_connect(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, trust: Option<Vec<String>>) -> CmdResult<ConnectResult> {
    let _ = STEP_APP.set(app);
    if !crate::INTEGRITY_OK.load(std::sync::atomic::Ordering::SeqCst) {
        let lang = state.lang();
        return Err(CmdError::text("integrity", &lang, "程序文件被修改，请重新安装。", "The app files were modified. Please reinstall."));
    }
    let t0 = std::time::Instant::now();
    let res = connect(state.inner(), &sub_id, trust.unwrap_or_default()).await;
    // Every failed attempt goes to the centre as a reason code (no secrets).
    let failed = match &res {
        Ok(r) if r.state == "ready" || r.state == "host_key_confirm" || r.state == "key_pending" || r.state == "disconnected" && r.detail.is_empty() => None,
        Ok(r) => Some((crate::explain::state_code(&r.state, &r.detail), r.state.clone())),
        Err(e) => Some((cmd_code(e), e.code.clone())),
    };
    if let Some((code, step)) = failed {
        let report = serde_json::json!({ "kind": "connect", "app_version": env!("CARGO_PKG_VERSION"), "os": os_label(), "result": "failed", "code": code,
            "summary": format!("connect: {step} after {} ms", t0.elapsed().as_millis()),
            "checks": [{ "name": "connect", "ok": false, "code": code, "detail": format!("{step}; {} ms{}", t0.elapsed().as_millis(), match &res { Ok(r) if !r.detail.is_empty() => format!("; {}", strip_urls(&r.detail).chars().take(160).collect::<String>()), Err(e) => format!("; {}", strip_urls(&e.message).chars().take(160).collect::<String>()), _ => String::new() }) }] });
        // Verbose (30 min after an error, this one included): the raw reason too (scrubbed;
        // never tokens or URLs with tickets).
        note_trouble();
        let mut report = report;
        if verbose(&state) { if let Ok(r) = &res { report["checks"][0]["raw"] = serde_json::Value::from(strip_urls(&r.detail).chars().take(300).collect::<String>()); } }
        send_diagnostics(state.inner().clone(), report);
        send_client_log(state.inner(), "failed", &format!("connect failed: {code}"));
    }
    res
}

pub fn os_label() -> String { format!("{} {}", std::env::consts::OS, std::env::consts::ARCH) }

/// Reason code of an app error (sign-in, centre and seat errors).
pub fn cmd_code(e: &CmdError) -> &'static str {
    match e.code.as_str() {
        "signed_out" | "account_disabled" | "not_signed_in" | "signin_required" => "signin_expired",
        "invalid_token" | "insufficient_scope" => "token_invalid",
        "network" => "network_blocked",
        "subscription_expired" | "expired" => "seat_expired",
        "subscription_inactive" | "not_ready" | "pending" => "seat_inactive",
        c => { let k = crate::explain::code(&format!("{c} {}", e.message)); if k == "unknown" && c.contains("expired") { "seat_expired" } else { k } }
    }
}

/// 「发送诊断信息」: on unless the user switched it off (2026-11-21).
pub fn diagnostics_enabled(state: &AppState) -> bool {
    std::fs::read_to_string(state.data_dir.join("diagnostics.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("enabled").and_then(serde_json::Value::as_bool)).unwrap_or(true)
}

/// Verbose diagnostics (0.3.19, replaces the hidden 测试模式): on for 30 minutes after any
/// error (failed connect, seat error, failed diagnosis), then off again by itself; reports
/// still go out only while 「发送诊断信息」 is on.
static VERBOSE_UNTIL: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub fn note_trouble() { VERBOSE_UNTIL.store(ow_core::now_secs() + 1800, std::sync::atomic::Ordering::SeqCst); }
pub fn verbose(_state: &AppState) -> bool { ow_core::now_secs() < VERBOSE_UNTIL.load(std::sync::atomic::Ordering::SeqCst) }

#[tauri::command]
pub fn diag_pref_get(state: State<'_, Arc<AppState>>) -> bool { diagnostics_enabled(&state) }

/// Off: one {"kind":"opt_out"} (the centre deletes what it stored), then nothing.
/// On again: the next report clears the opt-out at the centre.
#[tauri::command]
pub fn diag_pref_set(state: State<'_, Arc<AppState>>, enabled: bool) -> CmdResult<bool> {
    let was = diagnostics_enabled(&state);
    let path = state.data_dir.join("diagnostics.json");
    let _ = std::fs::create_dir_all(&state.data_dir);
    std::fs::write(&path, serde_json::json!({ "enabled": enabled }).to_string()).map_err(|_| CmdError::new("failed", "failed"))?;
    if !enabled { let _ = crate::clients::install_id(&state, false); }
    if was && !enabled { post_diagnostics(state.inner().clone(), serde_json::json!({ "kind": "opt_out" })); }
    applog(&state, &format!("diagnostics sharing {}", if enabled { "on" } else { "off" }));
    Ok(enabled)
}

/// Posts a diagnostics report in the background (only while the user allows it);
/// failures only go to desktop.log.
pub fn send_diagnostics(state: Arc<AppState>, report: serde_json::Value) {
    if !diagnostics_enabled(&state) { return; }
    post_diagnostics(state, report);
}

/// The log lines a client_log report may carry: no secrets (whole line dropped),
/// no URLs, at most 200 lines / 16 KB, newest last. Home path and user name are
/// removed later by scrub_report.
pub fn client_log_lines(text: &str) -> Vec<String> {
    const SECRET: [&str; 16] = ["token", "password", "passwd", "secret", "bearer", "authorization", "private key", "-----begin", "sk-", "owk_", "owdr_", "api_key", "apikey", "ticket", "cookie", "recovery"];
    let mut out: Vec<String> = text.lines().map(|l| l.trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty())
        .filter(|l| { let low = l.to_ascii_lowercase(); !SECRET.iter().any(|k| low.contains(k)) && !l.contains("OW1-") })
        .map(|l| strip_urls(l).chars().take(400).collect::<String>())
        .collect();
    if out.len() > 200 { out.drain(..out.len() - 200); }
    while out.iter().map(|l| l.len() + 1).sum::<usize>() > 16 * 1024 { out.remove(0); }
    out
}

static CLIENT_LOG_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Uploads the recent desktop.log lines after a failure (at most every 10 minutes,
/// only while diagnostics are allowed).
pub fn send_client_log(state: &Arc<AppState>, result: &str, summary: &str) {
    if !diagnostics_enabled(state) { return; }
    let now = ow_core::now_secs();
    let last = CLIENT_LOG_AT.load(std::sync::atomic::Ordering::SeqCst);
    if now - last < 600 { return; }
    CLIENT_LOG_AT.store(now, std::sync::atomic::Ordering::SeqCst);
    let mut text = std::fs::read_to_string(state.data_dir.join("desktop.log.1")).unwrap_or_default();
    text.push_str(&std::fs::read_to_string(state.data_dir.join("desktop.log")).unwrap_or_default());
    let Some(report) = client_log_report(result, summary, &text) else { return };
    send_diagnostics(state.clone(), report);
}

/// The centre stores a report body of at most 16 KB (it refuses a larger one).
pub const CLIENT_LOG_BODY_MAX: usize = 14 * 1024;

/// One client_log report from the recent log text; None when there is nothing to send.
pub fn client_log_report(result: &str, summary: &str, text: &str) -> Option<serde_json::Value> {
    let mut lines = client_log_lines(text);
    let build = |lines: &[String]| serde_json::json!({ "kind": "client_log", "app_version": env!("CARGO_PKG_VERSION"), "os": os_label(),
        "result": result, "summary": summary.chars().take(300).collect::<String>(), "lines": lines });
    // 0.3.51: the whole body (quotes, escapes, wrapper) within the budget; the oldest lines go first.
    while !lines.is_empty() && scrub_report(build(&lines)).to_string().len() > CLIENT_LOG_BODY_MAX {
        let over = scrub_report(build(&lines)).to_string().len() - CLIENT_LOG_BODY_MAX;
        let mut cut = 0usize; let mut n = 0usize;
        while n < lines.len() - 1 && cut < over { cut += lines[n].len() + 3; n += 1; }
        lines.drain(..n.max(1));
    }
    if lines.is_empty() { return None; }
    Some(build(&lines))
}

/// 0.3.63: the 「输入诊断」 recording (event types, key codes, timings, lengths, byte counts; never
/// the characters) as one client_log report. Only [A-Za-z0-9 _.:+=-] survive in a line, so no typed text can pass.
pub fn input_diag_lines(lines: &[String]) -> Vec<String> {
    // Allowlist, so nothing typed can pass even if the page sends it: known fields with short values, the
    // event / note words the recorder writes, nothing else (no key codes, no free text).
    const FIELDS: &[&str] = &["t", "ts", "tab", "k", "k229", "ic", "mod", "rep", "dp", "l", "it", "items", "n", "chars", "cat", "via", "ua"];
    const WORDS: &[&str] = &["start", "stop", "note", "sent", "keydown", "keyup", "keypress", "compositionstart", "compositionupdate",
        "compositionend", "beforeinput", "input", "paste", "focus", "blur", "healed-composing", "verdict-ime", "verdict-commit-key", "verdict-pass"];
    let ok = |w: &str| -> bool {
        if !w.chars().all(|c| c.is_ascii_alphanumeric() || "_.:+=-".contains(c)) { return false; }
        match w.split_once('=') {
            Some((f, v)) => FIELDS.contains(&f) && v.len() <= 24 && !v.contains('='),
            None => WORDS.contains(&w),
        }
    };
    lines.iter().take(4000).map(|l| l.split_whitespace().filter(|w| ok(w)).collect::<Vec<_>>().join(" ").chars().take(160).collect::<String>())
        .filter(|l| !l.is_empty()).collect()
}

#[tauri::command]
pub fn input_diag_report(state: State<'_, Arc<AppState>>, lines: Vec<String>) -> bool {
    if !diagnostics_enabled(&state) { return false; }
    let lines = input_diag_lines(&lines);
    if lines.is_empty() { return false; }
    // Several reports when the recording is long (each within the centre's body limit).
    let mut sent = false;
    for (i, chunk) in lines.chunks(220).enumerate().take(8) {
        let text = chunk.join("\n");
        if let Some(report) = client_log_report("info", &format!("input diagnostics part {}", i + 1), &text) { send_diagnostics(state.inner().clone(), report); sent = true; }
    }
    applog(&state, &format!("input diagnostics: {} lines sent", lines.len()));
    sent
}

#[cfg(test)]
mod input_diag_tests {
    #[test]
    fn typed_characters_never_pass() {
        let l = super::input_diag_lines(&["t=12 sent n=6 chars=2 cat=cjk 你好".into(), "t=13 keydown code=KeyA kc=65 k=letter secret\"text hello".into(),
            "t=14 ts=-3 note verdict-commit-key".into(), "t=15 input it=insertText l=2 ic=0 n=x=y".into()]);
        assert_eq!(l, vec!["t=12 sent n=6 chars=2 cat=cjk".to_string(), "t=13 keydown k=letter".to_string(),
            "t=14 ts=-3 note verdict-commit-key".to_string(), "t=15 input it=insertText l=2 ic=0".to_string()]);
    }
}

/// 0.3.19: a tab without output after 8 s sends one client_log (phases + the recent app log
/// lines, scrubbed; result "warning"), within the diagnostics opt-out and its 10 minute limit.
#[tauri::command]
pub fn tab_slow_report(state: State<'_, Arc<AppState>>, kind: String, wait_ms: u64, open_ms: u64, fresh: bool) {
    note_trouble();
    let kind: String = kind.chars().filter(|c| c.is_ascii_alphanumeric()).take(10).collect();
    let line = format!("tab no output after 8 s: kind={kind} wait_ready={wait_ms} ms term_open={open_ms} ms fresh={fresh} transport={}", if crate::nssh::using_native() { "russh" } else { "openssh" });
    applog(&state, &line);
    send_client_log(state.inner(), "warning", &line);
}

/// 0.3.57: the summary of a chat problem worth a report (gateway / store codes only, no text).
pub fn chat_problem_summary(code: &str) -> Option<String> {
    let ok = code.len() <= 24 && (code == "store" || code.starts_with("gateway_")) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    ok.then(|| format!("chat: {code}"))
}

/// 0.3.57: the chat panel could not reach the node gateway (or the cloud store): one
/// client_log (recent app log lines, scrubbed) within the diagnostics opt-out and its 10 minute limit.
#[tauri::command]
pub fn chat_problem(state: State<'_, Arc<AppState>>, code: String) {
    let Some(line) = chat_problem_summary(&code) else { return };
    note_trouble();
    applog(&state, &line);
    send_client_log(state.inner(), "warning", &line);
}

/// perf phase 0: terminal session records from the window (schema v1). Each goes to
/// the centre as kind "perf" (≤ 4 KB, only while diagnostics are allowed).
#[tauri::command]
pub fn perf_report(state: State<'_, Arc<AppState>>, records: Vec<serde_json::Value>) {
    let os = match std::env::consts::OS { "windows" => "win", "macos" => "mac", o => o };
    let transport = if crate::nssh::using_native() { "russh" } else { "openssh" };
    for mut r in records.into_iter().take(10) {
        if !r.is_object() { continue; }
        r["kind"] = "perf".into(); r["v"] = 1.into();
        r["app_ver"] = env!("CARGO_PKG_VERSION").into(); r["os"] = os.into();
        if r.get("transport").map_or(true, |t| t.is_null()) { r["transport"] = transport.into(); }
        if r.to_string().len() > 4096 { continue; }
        send_diagnostics(state.inner().clone(), r);
    }
}

/// 0.3.38: a low-rate sample (the window calls it every 10 min): CPU of this process and of its
/// renderer (WebView2) processes since the last sample, the window's long tasks, local sync walks
/// and sync rounds. Kind "perf" with "sample": 1; numbers only; diagnostics opt-out applies.
#[tauri::command]
pub fn perf_sample(state: State<'_, Arc<AppState>>, long_tasks: u32, hidden_s: u32) {
    let (app_pct, renderer_pct) = crate::cpu::sample();
    let (walks, kicks) = ow_sync::take_stats();
    let os = match std::env::consts::OS { "windows" => "win", "macos" => "mac", o => o };
    let r = serde_json::json!({ "kind": "perf", "v": 1, "sample": 1, "app_ver": env!("CARGO_PKG_VERSION"), "os": os,
        "cpu_app_pct": app_pct, "cpu_renderer_pct": renderer_pct, "long_tasks": long_tasks, "hidden_s": hidden_s, "sync_walks": walks, "sync_rounds": kicks });
    applog(&state, &format!("perf sample: app {app_pct:.1}% renderer {renderer_pct:.1}% long tasks {long_tasks} hidden {hidden_s}s sync walks {walks} rounds {kicks}"));
    send_diagnostics(state.inner().clone(), r);
}

/// An agent tab printed an API error (rate limit, 5-hour allowance, overload, 5xx, 401):
/// kind "seat_error", class + seat + node + count only, never the text itself. The window
/// limits it to once per 5 minutes per class; diagnostics opt-out applies (send_diagnostics).
#[tauri::command]
pub fn seat_error_report(state: State<'_, Arc<AppState>>, class: String, sub_id: String, node: Option<String>, agent: String, count: u32) {
    const CLASSES: &[&str] = &["allowance", "rate_limit", "overloaded", "server_error", "auth_error", "api_error"];
    if !CLASSES.contains(&class.as_str()) || !ow_core::api::valid_subscription_id(&sub_id) { return; }
    note_trouble();
    let os = match std::env::consts::OS { "windows" => "win", "macos" => "mac", o => o };
    let r = serde_json::json!({ "kind": "seat_error", "v": 1, "class": class, "seat_ref": sub_id, "node_id": node,
        "agent": if agent == "codex" { "codex" } else { "claude" }, "count": count.min(1000), "at": ow_core::now_secs(),
        "app_ver": env!("CARGO_PKG_VERSION"), "os": os });
    send_diagnostics(state.inner().clone(), r);
}

/// Drops anything URL-like (channel URLs can carry one-time tickets).
pub fn strip_urls(s: &str) -> String {
    s.split_whitespace().map(|w| if w.contains("://") || w.contains("ticket") || w.contains("token") { "<url>" } else { w }).collect::<Vec<_>>().join(" ")
}

/// Removes this computer's home folder and user name from a report.
pub fn scrub_report(report: serde_json::Value) -> serde_json::Value {
    let mut text = report.to_string();
    if let Some(h) = dirs::home_dir().map(|h| h.to_string_lossy().to_string()).filter(|h| h.len() > 3) {
        for v in [h.clone(), h.replace('\\', "\\\\"), h.replace('\\', "/")] { text = text.replace(&v, "~"); }
    }
    for k in ["USERNAME", "USER", "LOGNAME"] {
        if let Ok(u) = std::env::var(k) { if u.len() >= 3 && !["root", "user", "admin"].contains(&u.as_str()) { text = text.replace(&u, "<user>"); } }
    }
    serde_json::from_str(&text).unwrap_or(serde_json::json!({ "kind": "diagnose", "result": "warning", "summary": "report scrubbed" }))
}

fn post_diagnostics(state: Arc<AppState>, report: serde_json::Value) {
    let mut report = scrub_report(report);
    if verbose(&state) && report.is_object() { report["verbose"] = serde_json::Value::Bool(true); }
    tauri::async_runtime::spawn(async move {
        let api = state.api.clone();
        let r = with_api(&state, |t| { let api = api.clone(); let report = report.clone(); async move { api.diagnostics(&report, &t).await } }).await;
        match r {
            // Centre unreachable: kept on this computer (bounded, 24 h) and sent once it answers again (0.3.20).
            Err(e) if e.code == "network" => { diag_queue_push(&state, &report); applog(&state, "diagnostics report queued (centre unreachable)"); }
            Err(e) => {
                applog(&state, &format!("diagnostics report not sent: {}", e.code));
                // 0.3.51: a refused client_log does not use up the 10-minute limit; the next failure reports.
                if report.get("kind").and_then(|k| k.as_str()) == Some("client_log") { CLIENT_LOG_AT.store(0, std::sync::atomic::Ordering::SeqCst); }
            }
            Ok(_) => diag_queue_flush(state.clone()),
        }
    });
}

const DIAG_QUEUE_MAX: usize = 200;
const DIAG_QUEUE_AGE: i64 = 24 * 3600;
static DIAG_FLUSHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DIAG_QUEUE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn diag_queue_file(state: &AppState) -> std::path::PathBuf { state.data_dir.join("diag-queue.jsonl") }

/// Reads the queue, dropping entries older than 24 h and keeping the newest DIAG_QUEUE_MAX.
fn diag_queue_read(state: &AppState) -> Vec<(i64, serde_json::Value)> {
    let now = ow_core::now_secs();
    let mut v: Vec<(i64, serde_json::Value)> = std::fs::read_to_string(diag_queue_file(state)).unwrap_or_default().lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|e| Some((e.get("at")?.as_i64()?, e.get("r")?.clone())))
        .filter(|(at, _)| now - at < DIAG_QUEUE_AGE).collect();
    if v.len() > DIAG_QUEUE_MAX { v.drain(..v.len() - DIAG_QUEUE_MAX); }
    v
}

fn diag_queue_write(state: &AppState, v: &[(i64, serde_json::Value)]) {
    let text: String = v.iter().map(|(at, r)| serde_json::json!({ "at": at, "r": r }).to_string() + "\n").collect();
    let f = diag_queue_file(state);
    let tmp = f.with_extension("jsonl.tmp");
    let _ = std::fs::remove_file(&tmp);
    if write_private(&tmp, text.as_bytes()).is_ok() { let _ = std::fs::rename(&tmp, &f); }
}

pub fn diag_queue_push(state: &AppState, report: &serde_json::Value) {
    let _g = DIAG_QUEUE_LOCK.lock().unwrap();
    let mut v = diag_queue_read(state);
    // The time it happened goes along (the centre keeps it when within 24 h).
    let mut r = report.clone();
    if r.is_object() && r.get("at").is_none() { r["at"] = serde_json::Value::from(ow_core::now_secs()); }
    v.push((ow_core::now_secs(), r));
    if v.len() > DIAG_QUEUE_MAX { v.drain(..v.len() - DIAG_QUEUE_MAX); }
    diag_queue_write(state, &v);
}

/// Sends what was queued while the centre was unreachable (one at a time; stops at the first failure).
pub fn diag_queue_flush(state: Arc<AppState>) {
    if DIAG_FLUSHING.swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
    tauri::async_runtime::spawn(async move {
        loop {
            let next = { let _g = DIAG_QUEUE_LOCK.lock().unwrap(); diag_queue_read(&state).into_iter().next() };
            let Some((at, report)) = next else { break };
            let api = state.api.clone();
            let r = with_api(&state, |t| { let api = api.clone(); let report = report.clone(); async move { api.diagnostics(&report, &t).await } }).await;
            if r.as_ref().is_err_and(|e| e.code == "network") { break; }
            let _g = DIAG_QUEUE_LOCK.lock().unwrap();
            let mut v = diag_queue_read(&state);
            if let Some(i) = v.iter().position(|(a, x)| *a == at && *x == report) { v.remove(i); }
            diag_queue_write(&state, &v);
        }
        DIAG_FLUSHING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// The window tells the app the centre answers again (banner gone): send the queue.
#[tauri::command]
pub fn diag_flush(state: State<'_, Arc<AppState>>) { if diagnostics_enabled(&state) { diag_queue_flush(state.inner().clone()); } }

pub async fn connect(state: &Arc<AppState>, sub_id: &str, trust: Vec<String>) -> CmdResult<ConnectResult> {
    let lang = state.lang();
    // Fast: only checks that have not passed before run again.
    let t_all = std::time::Instant::now();
    step(sub_id, "key");
    let epoch = state.begin_connection(sub_id);
    // 0.3.25: the local checks, the workspace document and a spare channel link in parallel.
    crate::tunnel::prefetch_spare(state.clone(), sub_id.to_string());
    let (_, _, w) = tokio::join!(crate::preflight::run(state, false), crate::sync::pause_workspace(state, sub_id), workspace_doc(state, sub_id));
    let w = w?;
    if state.connection_epoch(sub_id).as_deref() != Some(epoch.as_str()) { return Ok(result("disconnected", &lang)); }
    let label_of = |w: &Workspace| format!("{}@{}", w.ssh.username, w.ssh.host);
    applog(state, &format!("connect {sub_id}: workspace {} (key_state {}) in {} ms", w.status, if w.ssh_key.fingerprint.is_empty() { "none" } else { "reported" }, t_all.elapsed().as_millis()));
    // 0.3.25 cold connect: this computer's key is not the one the node reported (yet). Register it
    // now (or use the registration made in the background) and go straight to SSH: the node writes
    // the key before the centre answers 200, long before its next workspace report.
    let mut pinned: Option<String> = None;
    let mut registered_at: Option<std::time::Instant> = None;
    let reported_here = w.status == "ready" && matches!(ssh::find_local_key(&home(), &w.ssh_key.fingerprint), KeyLookup::Found(_) | KeyLookup::Permissions(_));
    if (w.status == "needs_ssh_key" || w.status == "ready") && !reported_here {
        let local = local_key_fp(state).await;
        let known = local.as_ref().and_then(|fp| key_ready_since(state, sub_id, fp).map(|t| (fp.clone(), t)));
        if let Some((fp, t)) = known {
            applog(state, &format!("connect {sub_id}: key registered earlier ({} s ago); trying SSH now", t.elapsed().as_secs()));
            pinned = Some(fp);
            registered_at = Some(t);
        } else {
            let t0 = std::time::Instant::now();
            match register_now(state, sub_id).await {
                Ok((_, reg)) if reg.ready => { pinned = Some(reg.fingerprint.clone()); registered_at = Some(std::time::Instant::now()); }
                Ok((_, reg)) => {
                    let mut r = result("key_pending", &lang);
                    r.retry_after_s = reg.pending.unwrap_or(15);
                    return Ok(r);
                }
                Err(e) if e.code == "signed_out" || e.code == "integrity" || e.code == "keygen" => return Err(e),
                Err(e) if e.code == "conflict" => return Ok(result("unavailable", &lang)),
                Err(e) if e.code == "node_refused" => {
                    let mut r = result("key_failed", &lang);
                    r.detail = format!("key register: {} {}", e.code, strip_urls(&e.message).chars().take(120).collect::<String>());
                    r.retry_after_s = 15;
                    return Ok(r);
                }
                // Anything else (timeout, network): the key may well be installed: try SSH.
                Err(e) => {
                    applog(state, &format!("connect {sub_id}: key register unclear after {} ms ({}); trying SSH", t0.elapsed().as_millis(), e.code));
                    pinned = local.clone();
                    registered_at = Some(std::time::Instant::now());
                }
            }
            applog(state, &format!("connect {sub_id}: step key {} ms", t0.elapsed().as_millis()));
        }
        if state.connection_epoch(sub_id).as_deref() != Some(epoch.as_str()) { return Ok(result("disconnected", &lang)); }
    }
    if w.status != "ready" && pinned.is_none() {
        let mut r = result(if ["needs_ssh_key", "not_ready", "pending", "unavailable"].contains(&w.status.as_str()) { &w.status } else { "not_ready" }, &lang);
        if !w.status_label.is_empty() && w.status != "needs_ssh_key" {
            r.message = format!("{} {}", w.status_label, r.message);
        }
        r.missing = w.missing.clone();
        r.register_url = w.ssh_key.register_url.clone();
        return Ok(r);
    }
    let Ok(mut ep) = Endpoint::from_workspace(&w) else { return Ok(result(if pinned.is_some() { "workspace_missing" } else { "not_ready" }, &lang)) };
    step(sub_id, "node");
    let t_node = std::time::Instant::now();
    // No public SSH address (a node behind NAT): go through the node's HTTPS
    // origin instead. Never ask the user to open ports.
    // The node reports its own web host when it has no public SSH address:
    // go straight through the node channel. Otherwise try direct SSH first.
    let via_origin = !w.node.host.is_empty() && w.node.host.eq_ignore_ascii_case(&ep.host);
    let direct = !via_origin && crate::tunnel::ssh_answers(&ep.host, ep.port, Duration::from_secs(4)).await;
    applog(state, &format!("connect {sub_id}: route {} ({})", if direct { "direct ssh" } else { "node channel" },
        if via_origin { "node has no public SSH address" } else if direct { "SSH banner received" } else { "no SSH banner within 4 s (port closed, or a VPN/proxy intercepts it)" }));
    if !direct {
        ep.proxy_port = crate::tunnel::ensure(state.clone(), sub_id).await?;
    }
    let base = |st: &str| {
        let mut r = result(st, &lang);
        r.label = label_of(&w);
        r.workspace = ep.workspace.clone();
        r.register_url = w.ssh_key.register_url.clone();
        r
    };
    let want_fp = pinned.clone().unwrap_or_else(|| w.ssh_key.fingerprint.clone());
    #[allow(unused_mut)]
    let mut lookup = ssh::find_local_key(&home(), &want_fp);
    // A key made from an elevated shell (owner Administrators) or with a broad
    // ACL: give it to this user only, then look again (Windows).
    #[cfg(windows)]
    if let KeyLookup::Permissions(p) = &lookup {
        applog(state, &format!("connect {sub_id}: key permissions on {}; fixing ACL", p.display()));
        fix_windows_key_acl(state, p).await;
        lookup = ssh::find_local_key(&home(), &want_fp);
    }
    let key = match lookup {
        KeyLookup::Found(k) => k,
        KeyLookup::Missing => return Ok(base("key_missing")),
        KeyLookup::Permissions(_) => return Ok(base("key_permissions")),
    };
    let Some(_) = crate::nssh::ssh_cmd() else { return Ok(base("ssh_missing")) };

    // Server key: must be in the app's known_hosts, entered only by pin match or user confirmation.
    let kh = AppKnownHosts::new(state.known_hosts_file());
    let name = ep.known_host_name();
    let mut stored = kh.keys_for(&name).unwrap_or_default();
    // The node's key changed and the centre now pins a different one: forget the
    // old entry and scan again; the scan is trusted only if it matches the pins.
    if !stored.is_empty() && !w.host_keys.is_empty() && matches!(ssh::pin_decision(&stored, &w.host_keys), PinDecision::Mismatch) {
        applog(state, &format!("connect {sub_id}: stored host key no longer matches the centre pins; rescanning"));
        let _ = kh.forget(&name);
        stored.clear();
    }
    // 0.3.25: through the node channel with the built-in shared client, the first login itself
    // checks the server key against the centre pins (no separate host-key read).
    let pin_in_login = stored.is_empty() && ep.proxy_port != 0 && crate::nssh::using_native() && crate::nssh::reuse_enabled()
        && w.host_keys.iter().any(|p| p.sha256.starts_with("SHA256:")) && !PIN_LOGIN_FAILED.lock().unwrap().iter().any(|s| s == sub_id);
    if pin_in_login {
        crate::nssh::set_first_pins(&state.known_hosts_file(), &name, w.host_keys.clone());
        applog(state, &format!("connect {sub_id}: server key checked against the centre pins during the login"));
    } else if stored.is_empty() {
        let keyscan = ssh::find_tool("ssh-keyscan").unwrap_or_else(|| PathBuf::from("ssh-keyscan"));
        let (scan_host, scan_port) = if ep.proxy_port != 0 { ("127.0.0.1".to_string(), ep.proxy_port) } else { (ep.host.clone(), ep.port) };
        // Native host-key read (ssh-keyscan.exe exits 255 silently on some
        // Win32-OpenSSH builds); ssh-keyscan only as a fallback off Windows.
        let t0 = std::time::Instant::now();
        let addr = format!("{}:{scan_port}", if scan_host == "127.0.0.1" { "127.0.0.1".to_string() } else { tokio::net::lookup_host((scan_host.as_str(), scan_port)).await.ok().and_then(|mut a| a.find(|x| x.is_ipv4())).map(|a| a.ip().to_string()).unwrap_or(scan_host.clone()) });
        let native = tokio::task::spawn_blocking(move || ssh::native_host_key(&addr, Duration::from_secs(25))).await.unwrap_or_else(|_| Err("task failed".into()));
        let mut out = Output { code: Some(0), stdout: String::new(), stderr: String::new(), timed_out: false };
        let mut scanned = match native {
            Ok(k) => { applog(state, &format!("connect {sub_id}: host key read natively ({} {}) in {} ms", k.key_type, k.fingerprint, t0.elapsed().as_millis())); vec![k] }
            Err(e) => {
                applog(state, &format!("connect {sub_id}: native host key read failed after {} ms: {e}", t0.elapsed().as_millis()));
                out.stderr = e.clone();
                if cfg!(windows) { Vec::new() } else {
                    let args: Vec<String> = vec!["-T".into(), "25".into(), "-p".into(), scan_port.to_string(), "-t".into(), "ed25519,ecdsa,rsa".into(), scan_host.clone()];
                    out = run_tool(&keyscan, &args, None, Duration::from_secs(40), 65536).await.map_err(|_| CmdError::new("failed", msg("failed", &lang)))?;
                    ssh::parse_keyscan(&out.stdout)
                }
            }
        };
        if state.connection_epoch(sub_id).as_deref() != Some(epoch.as_str()) { return Ok(base("disconnected")); }
        // 0.3.19: the node channel is checked on its own only when the key read failed (names the
        // failing step); a working first connect no longer pays for a separate websocket probe.
        if scanned.is_empty() && ep.proxy_port != 0 {
            match crate::tunnel::probe(state, sub_id).await {
                Ok(t) => {
                    applog(state, &format!("connect {sub_id}: node channel ok ({t})"));
                    // The probe may have learned a working path (local proxy, DoH address): read again once.
                    let addr = format!("127.0.0.1:{scan_port}");
                    if let Ok(Ok(k)) = tokio::task::spawn_blocking(move || ssh::native_host_key(&addr, Duration::from_secs(25))).await {
                        applog(state, &format!("connect {sub_id}: host key read natively on retry ({} {})", k.key_type, k.fingerprint));
                        scanned = vec![k];
                    }
                }
                Err(e) => {
                    applog(state, &format!("connect {sub_id}: node channel failed: {e}"));
                    let mut r = base("disconnected");
                    r.message = if e.contains("INTERCEPTED") {
                        let local = crate::tunnel::local_proxies().await;
                        let who = local.first().map(|p| p.split("://").last().unwrap_or(p).to_string()).unwrap_or_default();
                        let (zh, en) = (format!("连接被本机的代理/安全软件拦截{}。请在代理软件里让 openwises.com 直连（v2rayN：路由设置 → 直连规则加入 openwises.com；或关闭 TUN 模式），然后点「重试」。", if who.is_empty() { String::new() } else { format!("（{who}）") }),
                            format!("The connection is intercepted by proxy or security software on this computer{}. Set openwises.com to direct in the proxy app (v2rayN: routing settings → add openwises.com to direct; or turn off TUN mode), then choose Try again.", if who.is_empty() { String::new() } else { format!(" ({who})") }));
                        if lang == "zh" { zh } else { en }
                    } else { crate::explain::reason(&e, lang == "zh") };
                    r.detail = e;
                    return Ok(r);
                }
            }
        }
        if scanned.is_empty() {
            let mut r = base("disconnected");
            let route = if ep.proxy_port != 0 { "node channel (wss 443)" } else { "direct ssh" };
            let channel_err = if ep.proxy_port != 0 { state.tunnels.take_error(sub_id) } else { None };
            applog(state, &format!("connect {sub_id}: host key scan got no key via {route} host={} port={} exit={:?} stderr={} channel={}", ep.host, ep.port, out.code, out.stderr.trim(), channel_err.clone().unwrap_or_default()));
            // Always say which step failed (the card shows it under the message).
            let why = channel_err.unwrap_or_else(|| { let e = out.stderr.trim().lines().last().unwrap_or("").chars().take(160).collect::<String>(); if e.is_empty() { format!("{route}: no answer") } else { format!("{route}: {e}") } });
            r.message = crate::explain::reason(&why, lang == "zh");
            r.detail = why;
            return Ok(r);
        }
        match ssh::pin_decision(&scanned, &w.host_keys) {
            PinDecision::Trusted(keys) => kh.add(&name, &keys).map_err(|_| CmdError::new("failed", msg("failed", &lang)))?,
            PinDecision::Mismatch => return Ok(base("host_key_mismatch")),
            PinDecision::AskUser(keys) => {
                let confirmed: Vec<_> = keys.iter().filter(|k| trust.contains(&k.fingerprint)).cloned().collect();
                if confirmed.is_empty() {
                    let mut r = base("host_key_confirm");
                    r.fingerprints = keys.iter().map(|k| Fingerprint { key_type: k.key_type.clone(), fingerprint: k.fingerprint.clone() }).collect();
                    return Ok(r);
                }
                kh.add(&name, &confirmed).map_err(|_| CmdError::new("failed", msg("failed", &lang)))?;
            }
        }
    } else if !w.host_keys.is_empty() && matches!(ssh::pin_decision(&stored, &w.host_keys), PinDecision::Mismatch) {
        // What we trusted no longer matches what the centre reports: stop.
        return Ok(base("host_key_changed"));
    }

    let mut conn = Conn { endpoint: ep.clone(), key_file: key.file.clone(), shared: None };
    applog(state, &format!("connect {sub_id}: route + host key {} ms", t_node.elapsed().as_millis()));
    let t_check = std::time::Instant::now();
    let mut tries = 0u32;
    let (out, st) = loop {
    tries += 1;
    let mut out = ssh_run(state, &conn, &ssh::check_command(&ep.workspace), None, Duration::from_secs(25)).await?;
    // Quick retries (below) use the client that just answered; the fallbacks only on the first try,
    // and never after the server refused the key (more refused logins only earn a penalty from
    // sshd's per-source limits; the key may simply not be active yet).
    if tries == 1 && ssh::classify(&out.stderr) != "auth_failed" {
    // Built-in client could not connect (exit 255): try it once more, then the system ssh
    // (when one exists), kept for this run when it works.
    if crate::nssh::using_native() && out.code == Some(255) {
        applog(state, &format!("connect {sub_id}: built-in ssh failed ({}); retrying once", out.stderr.trim()));
        out = ssh_run(state, &conn, &ssh::check_command(&ep.workspace), None, Duration::from_secs(25)).await?;
    }
    if crate::nssh::using_native() && out.code == Some(255) && ssh::find_tool("ssh").is_some() {
        applog(state, &format!("connect {sub_id}: built-in ssh failed ({}); trying the system ssh", out.stderr.trim()));
        crate::nssh::prefer_system(true);
        let retry = ssh_run(state, &conn, &ssh::check_command(&ep.workspace), None, Duration::from_secs(25)).await?;
        if retry.code == Some(0) { applog(state, &format!("connect {sub_id}: ssh mode = system ssh (kept for this run)")); out = retry; } else { crate::nssh::prefer_system(false); }
    } else if crate::nssh::using_native() {
        applog(state, &format!("connect {sub_id}: ssh mode = built-in (exit {:?})", out.code));
    }
    // Through the node channel, ssh.exe's own socket to the local port can fail on
    // some Windows builds: retry once with the app as the ssh ProxyCommand.
    if !crate::nssh::using_native() && ep.proxy_port != 0 && out.code != Some(0) && ssh::STDIO_BRIDGE.lock().unwrap().is_none()
        && matches!(ssh::classify(&out.stderr), "disconnected" | "failed") {
        applog(state, &format!("connect {sub_id}: ssh via local port failed (exit={:?} stderr={}); retrying with the stdio bridge", out.code, out.stderr.trim()));
        if let Some(cmd) = std::env::current_exe().ok().and_then(|e| ssh::stdio_bridge_command(&e)) {
            *ssh::STDIO_BRIDGE.lock().unwrap() = Some(cmd);
            ssh::VERBOSE_ONCE.store(true, std::sync::atomic::Ordering::SeqCst);
            let retry = ssh_run(state, &conn, &ssh::check_command(&ep.workspace), None, Duration::from_secs(25)).await;
            ssh::VERBOSE_ONCE.store(false, std::sync::atomic::Ordering::SeqCst);
            let retry = retry?;
            let tail: Vec<&str> = retry.stderr.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect();
            applog(state, &format!("connect {sub_id}: ssh -v (stdio bridge) exit={:?}, last stderr lines:\n{}", retry.code, tail.join("\n")));
            if retry.code == Some(0) {
                applog(state, &format!("connect {sub_id}: ssh mode = stdio bridge (works; kept for this run)"));
                out = retry;
            } else {
                applog(state, &format!("connect {sub_id}: stdio bridge also failed (exit={:?} stderr={})", retry.code, retry.stderr.trim()));
                *ssh::STDIO_BRIDGE.lock().unwrap() = None;
            }
        }
    }
    }
    let st = if out.timed_out {
        "disconnected"
    } else if out.code == Some(0) {
        ssh::parse_check(&out.stdout).unwrap_or("failed")
    } else if out.stderr.contains("does not match the pinned key") {
        "host_key_mismatch"
    } else {
        ssh::classify(&out.stderr)
    };
    // Just registered: the node may need a moment (auth_failed), and a node before 1.0.18 makes
    // ~/workspace only after answering (workspace_missing). Every 2 s, 20 s / 15 s at most.
    let since = registered_at.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
    // A refused or dropped login right after the registration (sshd may hold off a source for a
    // few seconds after refused logins) is retried in the same window.
    let again = (matches!(st, "auth_failed" | "disconnected" | "failed") && since < Duration::from_secs(20)) || (st == "workspace_missing" && t_check.elapsed() < Duration::from_secs(15))
        // 0.3.35: this computer briefly out of socket buffers (Windows 10055, e.g. right after
        // proxy software quit): the same click keeps trying for 12 s instead of failing.
        || (out.code != Some(0) && local_socket_busy(&out.stderr) && t_check.elapsed() < Duration::from_secs(12));
    if !again || state.connection_epoch(sub_id).as_deref() != Some(epoch.as_str()) { break (out, st); }
    applog(state, &format!("connect {sub_id}: {st} on try {tries}; again in 2 s"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    };
    applog(state, &format!("connect {sub_id}: step node {} ms (check {} ms, {tries} tries) -> {st}", t_node.elapsed().as_millis(), t_check.elapsed().as_millis()));
    if st == "auth_failed" && pinned.is_some() { forget_key_ready(state, sub_id); }
    // The pin-in-login path did not reach the node: the next try reads the host key first.
    if pin_in_login && st != "ready" && st != "auth_failed" { PIN_LOGIN_FAILED.lock().unwrap().push(sub_id.to_string()); }
    let mut r = base(st);
    if st != "ready" { applog(state, &format!("connect {sub_id}: {st} via {} host={} port={} exit={:?} stderr={}", if ep.proxy_port != 0 { "node channel" } else { "direct ssh" }, ep.host, ep.port, out.code, out.stderr.trim())); }
    // A check that ran (ssh exit 0) reports the workspace state itself: its own message, never
    // a local-SSH explanation (0.3.24: workspace_missing blamed "the SSH program on this computer").
    if st != "ready" && !st.starts_with("host_key") && st != "auth_failed" && out.code != Some(0) {
        // Never a bare 「连接检查失败」: the step and ssh's own words.
        let channel = if ep.proxy_port != 0 { state.tunnels.take_error(sub_id) } else { None };
        let last = out.stderr.trim().lines().last().unwrap_or("").chars().take(160).collect::<String>();
        let why = channel.unwrap_or_else(|| format!("ssh exit {}: {}", out.code.map(|c| c.to_string()).unwrap_or_else(|| "none".into()), if last.is_empty() { "no message".to_string() } else { last }));
        r.message = crate::explain::reason(&why, lang == "zh");
        r.detail = why;
    }
    r.key_name = key.name.clone();
    if st == "ready" {
        // 0.3.35: info, not a failure: the proxy set on this computer is not running.
        if let Some(a) = crate::tunnel::system_proxy_down() {
            r.message = format!("{} {}", r.message, if lang == "zh" { format!("本机代理软件（{a}）没有运行，已改用直连。") } else { format!("The local proxy software ({a}) is not running; a direct connection is used.") });
        }
        step(sub_id, "session");
        if let Some(fp) = &pinned { mark_key_ready(state, sub_id, fp, registered_at); }
        crate::term::ensure_master(state, &conn);
        // 0.3.47: an account workspace (node 1.0.29) is keyed by node + signed-in account.
        if ssh::check_shared(&out.stdout) && !w.node.instance_id.is_empty() {
            let lang2 = lang.clone();
            let me = crate::services::with_api(state, |t| { let api = state.api.clone(); let l = lang2.clone(); async move { api.me(&t, &l).await } }).await;
            if let Ok(m) = me { if !m.id.is_empty() { conn.shared = Some(format!("{}:{}", w.node.instance_id, m.id)); } }
            applog(state, &format!("connect {sub_id}: account workspace {}", if conn.shared.is_some() { "shared" } else { "unkeyed" }));
        }
        if !state.finish_connection(sub_id, &epoch, conn) { return Ok(base("disconnected")); }
        crate::term::prewarm(state.clone(), sub_id.to_string());
        crate::sync::rebind_workspace(state, sub_id).await;
        crate::sync::resume_workspace(state, sub_id).await;
        { let st = state.clone(); let sub = sub_id.to_string(); tauri::async_runtime::spawn(async move { crate::projects::purge_idle_live(&st, &sub).await; }); }
        if state.connection_epoch(sub_id).as_deref() != Some(epoch.as_str()) { return Ok(base("disconnected")); }
        applog(state, &format!("connect {sub_id}: ready in {} ms", t_all.elapsed().as_millis()));
    }
    Ok(r)
}

/// Removes this app's stored server key for the node (after the node confirmed a
/// new key). The user's own known_hosts is never touched.
#[tauri::command]
pub async fn ws_forget_host(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<()> {
    let lang = state.lang();
    let w = workspace_doc(&state, &sub_id).await?;
    let ep = Endpoint::from_workspace(&w).map_err(|_| CmdError::new("not_ready", msg("not_ready", &lang)))?;
    state.cancel_connection(&sub_id);
    state.terms.close_for(&sub_id);
    crate::sync::pause_workspace(&state, &sub_id).await;
    AppKnownHosts::new(state.known_hosts_file()).forget(&ep.known_host_name()).map_err(|_| CmdError::new("failed", msg("failed", &lang)))
}

#[tauri::command]
pub async fn ws_disconnect(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<()> {
    state.cancel_connection(&sub_id);
    state.terms.close_for(&sub_id);
    crate::sync::pause_workspace(&state, &sub_id).await;
    Ok(())
}

#[derive(Serialize, Default)]
pub struct KeyInfo {
    pub public_key: String,
    pub file: String,
    pub created: bool,
    /// The node installs the key later: wait this long between connect tries (0.3.24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// The node has the key now: SSH may start at once (centre -15q).
    pub ssh_ready: bool,
}

/// Creates `~/.ssh/id_openwises` (ed25519) when it does not exist and returns the
/// public half for the user to paste on the site. The private half stays here.
#[tauri::command]
pub async fn key_create(state: State<'_, Arc<AppState>>) -> CmdResult<KeyInfo> {
    ensure_key(&state).await
}

/// Creates the key when needed and registers it for the seat's workspace
/// through the centre (owner 2026-11-14: no copy and paste for buyers). The
/// node installs it before the centre answers (node 1.0.18 / centre -15q).
#[tauri::command]
pub async fn key_register(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<KeyInfo> {
    let (k, reg) = register_now(&state, &sub_id).await?;
    Ok(KeyInfo { retry_after_s: reg.pending, ssh_ready: reg.ready, ..k })
}

/// 0.3.26: renames a seat (centre -15v; the UI offers it only when the seat has a display_name).
#[tauri::command]
pub async fn seat_rename(state: State<'_, Arc<AppState>>, sub_id: String, name: String) -> CmdResult<()> {
    let lang = state.lang();
    let name = name.trim().to_string();
    if name.chars().count() > 40 || name.chars().any(|c| c.is_control()) {
        return Err(CmdError::text("bad_name", &lang, "名称最多 40 个字。", "Use at most 40 characters."));
    }
    with_api(&state, |t| {
        let api = state.api.clone();
        let (lang, id, name) = (lang.clone(), sub_id.clone(), name.clone());
        async move { api.rename_seat(&id, &name, &t, &lang).await }
    }).await
}

/// 0.3.48 「清理重复文件」: one hygiene action on the seat's account workspace (centre relays to
/// the node). File names stay in the reply for the UI only; the app log gets the action and state.
#[tauri::command]
pub async fn workspace_hygiene(state: State<'_, Arc<AppState>>, sub_id: String, action: String, args: serde_json::Value) -> CmdResult<serde_json::Value> {
    let lang = state.lang();
    if !ow_core::api::HYGIENE_ACTIONS.contains(&action.as_str()) {
        return Err(CmdError::text("bad_action", &lang, "无效请求。", "Invalid request."));
    }
    let r = with_api(&state, |t| {
        let api = state.api.clone();
        let (lang, id, action, args) = (lang.clone(), sub_id.clone(), action.clone(), args.clone());
        async move { api.workspace_hygiene(&id, &action, args, &t, &lang).await }
    }).await;
    let st = match &r { Ok(v) => v.get("state").and_then(|x| x.as_str()).unwrap_or("ok").to_string(), Err(_) => "error".into() };
    applog(&state, &format!("hygiene {sub_id}: {action} -> {st}"));
    r
}

/// 0.3.25: registers this computer's key for seats in the background (sign-in, list load,
/// new purchase), once per seat and key, so the first 连接 goes straight to SSH.
#[tauri::command]
pub async fn key_prepare(state: State<'_, Arc<AppState>>, sub_ids: Vec<String>) -> CmdResult<()> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let Some(fp) = local_key_fp(&st).await else { return };
        let done = load_registered(&st);
        for id in sub_ids.into_iter().filter(|i| ow_core::api::valid_subscription_id(i)).take(32) {
            if done.get(&id).and_then(|v| v.get("fp")).and_then(|v| v.as_str()) == Some(fp.as_str()) || key_ready_since(&st, &id, &fp).is_some() { continue; }
            // At most one background try per seat every 10 minutes (pending / failed ones).
            {
                let mut tried = TRIED.lock().unwrap();
                let now = ow_core::now_secs();
                if tried.iter().any(|(s, f, at)| s == &id && f == &fp && now - *at < 600) { continue; }
                tried.retain(|(s, _, _)| s != &id);
                tried.push((id.clone(), fp.clone(), now));
            }
            let t0 = std::time::Instant::now();
            match register_now(&st, &id).await {
                Ok((_, r)) => applog(&st, &format!("key_prepare {id}: {} in {} ms", if r.ready { "ready" } else { "pending" }, t0.elapsed().as_millis())),
                Err(e) => applog(&st, &format!("key_prepare {id}: {} after {} ms", e.code, t0.elapsed().as_millis())),
            }
        }
    });
    Ok(())
}

// ---- key registrations (0.3.25 cold connect) -------------------------------------------------
/// (seat, key fingerprint, unix time) of registrations the node confirmed in this run.
static KEY_READY: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());
/// Seats whose pin-in-login first connect failed this run (they use the host-key read again).
static PIN_LOGIN_FAILED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// Background registration attempts (seat, fingerprint, unix time).
static TRIED: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());
static REG_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
static STEP_APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// The connect step for the card's step line: key | node | session.
fn step(sub_id: &str, name: &str) {
    use tauri::Emitter;
    if let Some(a) = STEP_APP.get() { let _ = a.emit("connect-step", serde_json::json!({ "sub_id": sub_id, "step": name })); }
}

fn registered_file(state: &AppState) -> PathBuf { state.data_dir.join("key-registered.json") }
/// {seat: {"fp": "SHA256:…", "at": unix}} — only fingerprints, never keys.
fn load_registered(state: &AppState) -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(registered_file(state)).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned()).unwrap_or_default()
}
fn save_registered(state: &AppState, f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
    let mut m = load_registered(state);
    f(&mut m);
    if m.len() > 64 { let drop: Vec<String> = m.keys().take(m.len() - 64).cloned().collect(); for k in drop { m.remove(&k); } }
    let p = registered_file(state);
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::Value::Object(m).to_string()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

/// Fingerprint of this computer's app key (~/.ssh/id_openwises), None when it does not exist yet.
async fn local_key_fp(state: &AppState) -> Option<String> {
    let k = ensure_key(state).await.ok()?;
    ssh::parse_key_line(&k.public_key).map(|x| x.fingerprint)
}

/// When the node confirmed this seat + key (this run, else the saved record).
fn key_ready_since(state: &AppState, sub_id: &str, fp: &str) -> Option<std::time::Instant> {
    let now = ow_core::now_secs();
    let at = KEY_READY.lock().unwrap().iter().rev().find(|(s, f, _)| s == sub_id && f == fp).map(|x| x.2)
        .or_else(|| load_registered(state).get(sub_id).filter(|v| v.get("fp").and_then(|x| x.as_str()) == Some(fp)).and_then(|v| v.get("at")).and_then(|x| x.as_i64()))?;
    let age = Duration::from_secs(now.saturating_sub(at).max(0) as u64);
    Some(std::time::Instant::now().checked_sub(age).unwrap_or_else(std::time::Instant::now))
}

fn mark_key_ready(state: &AppState, sub_id: &str, fp: &str, at: Option<std::time::Instant>) {
    let unix = ow_core::now_secs() - at.map(|t| t.elapsed().as_secs() as i64).unwrap_or(0);
    {
        let mut k = KEY_READY.lock().unwrap();
        k.retain(|(s, _, _)| s != sub_id);
        k.push((sub_id.to_string(), fp.to_string(), unix));
    }
    let already = load_registered(state).get(sub_id).and_then(|v| v.get("fp")).and_then(|x| x.as_str()) == Some(fp);
    if !already { save_registered(state, |m| { m.insert(sub_id.to_string(), serde_json::json!({ "fp": fp, "at": unix })); }); }
}

/// SSH refused the key after the quick retries: the next connect registers it again.
fn forget_key_ready(state: &AppState, sub_id: &str) {
    KEY_READY.lock().unwrap().retain(|(s, _, _)| s != sub_id);
    TRIED.lock().unwrap().retain(|(s, _, _)| s != sub_id);
    if load_registered(state).contains_key(sub_id) { save_registered(state, |m| { m.remove(sub_id); }); }
}

/// Registers this computer's key for the seat (one registration at a time). A ready reply is
/// kept only when its fingerprint is this computer's key (pinned: never another key).
async fn register_now(state: &AppState, sub_id: &str) -> CmdResult<(KeyInfo, ow_core::api::KeyRegistration)> {
    let _g = REG_LOCK.get_or_init(|| tokio::sync::Mutex::new(())).lock().await;
    let k = ensure_key(state).await?;
    let lang = state.lang();
    let local = ssh::parse_key_line(&k.public_key).map(|x| x.fingerprint).unwrap_or_default();
    // A background registration of this seat and key finished while we waited for the lock.
    if KEY_READY.lock().unwrap().iter().any(|(s, f, at)| s == sub_id && f == &local && ow_core::now_secs() - at < 60) {
        return Ok((k, ow_core::api::KeyRegistration { ready: true, fingerprint: local, pending: None }));
    }
    let line = k.public_key.clone();
    let t0 = std::time::Instant::now();
    let r = with_api(state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        let id = sub_id.to_string();
        let line = line.clone();
        async move { api.register_ssh_key(&id, &line, &t, &lang).await }
    })
    .await;
    let mut reg = match r {
        Ok(reg) => reg,
        Err(e) => { applog(state, &format!("key_register {sub_id}: {} {} after {} ms", e.code, e.message, t0.elapsed().as_millis())); return Err(e); }
    };
    if !reg.fingerprint.is_empty() && reg.fingerprint != local {
        applog(state, &format!("key_register {sub_id}: centre fingerprint is not this computer's key; not used"));
        return Err(CmdError::text("node_refused", &lang, "节点没有接受这台电脑的密钥。", "The node did not accept this computer's key."));
    }
    reg.fingerprint = local.clone();
    match reg.pending {
        Some(s) => applog(state, &format!("key_register {sub_id}: pending, retry after {s} s ({} ms)", t0.elapsed().as_millis())),
        None => { applog(state, &format!("key_register {sub_id}: ssh ready in {} ms", t0.elapsed().as_millis())); mark_key_ready(state, sub_id, &local, None); }
    }
    Ok((k, reg))
}

async fn ensure_key(state: &AppState) -> CmdResult<KeyInfo> {
    let lang = state.lang();
    let file = ssh::new_key_path(&home());
    let pubf = PathBuf::from(format!("{}.pub", file.to_string_lossy()));
    let mut created = false;
    if !file.exists() {
        // A public half left without its private file makes ssh-keygen ask
        // "Overwrite (y/n)?" with no one to answer: remove it first.
        if pubf.exists() { let _ = std::fs::remove_file(&pubf); }
        // Made natively and written owner-only (ssh-keygen as a child loses the
        // empty passphrase argument on Windows and fails there).
        let (pem, line) = ssh::new_ed25519_openssh("openwises-desktop");
        if let Err(e) = write_private(&file, pem.as_bytes()).and_then(|_| std::fs::write(&pubf, format!("{line}\n"))) {
            applog(state, &format!("keygen: write {}: {e}", file.display()));
            let (zh, en) = (format!("生成密钥失败：无法写入 {}（{e}）", file.display()), format!("Could not create the key: cannot write {} ({e})", file.display()));
            return Err(CmdError::new("keygen", if lang == "zh" { zh } else { en }));
        }
        created = true;
    }
    #[cfg(windows)]
    fix_windows_key_acl(state, &file).await;
    let text = std::fs::read_to_string(&pubf).map_err(|_| CmdError::text("keygen", &lang, "找不到公钥文件。", "The public key file is missing."))?;
    let line = text.lines().next().unwrap_or("").trim().to_string();
    if ssh::parse_key_line(&line).is_none() {
        return Err(CmdError::text("keygen", &lang, "公钥文件格式不对。", "The public key file is not valid."));
    }
    Ok(KeyInfo { public_key: line, file: pubf.to_string_lossy().into_owned(), created, ..Default::default() })
}

/// Real OpenSSH end to end against a throwaway sshd on 127.0.0.1 (skipped when
/// sshd is missing or the test does not run as root, as in the build container).
#[cfg(test)]
mod e2e {
    use super::*;
    use ow_core::api::HostKey;
    use std::process::Command;

    fn keygen(path: &Path) {
        assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(path).status().unwrap().success());
    }

    #[tokio::test]
    async fn pinned_connect_run_paste_usage_terminal_forward() {
        let sshd = Path::new("/usr/sbin/sshd");
        let is_root = std::env::var("USER").map(|u| u == "root").unwrap_or(false) || Command::new("id").arg("-u").output().map(|o| o.stdout.starts_with(b"0")).unwrap_or(false);
        if !sshd.exists() || !is_root || ssh::find_tool("ssh").is_none() {
            eprintln!("sshd e2e skipped (needs /usr/sbin/sshd, ssh and root)");
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        keygen(&dir.join("host"));
        keygen(&dir.join("client"));
        keygen(&dir.join("other"));
        std::fs::copy(dir.join("client.pub"), dir.join("authorized_keys")).unwrap();
        let ws = dir.join("workspace");
        std::fs::create_dir(&ws).unwrap();
        let port: u16 = 21000 + (std::process::id() % 9000) as u16;
        std::fs::create_dir_all("/run/sshd").ok();
        std::fs::write(
            dir.join("sshd_config"),
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitRootLogin prohibit-password\nAllowTcpForwarding local\nPidFile {}\nLogLevel ERROR\n",
                dir.join("host").display(),
                dir.join("authorized_keys").display(),
                dir.join("pid").display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new(sshd).args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;

        let state = AppState::new(dir.join("appdata"), "en".into());
        let ep = Endpoint { host: "127.0.0.1".into(), port, user: "root".into(), workspace: ws.to_string_lossy().into_owned(), proxy_port: 0 };
        let host_fp = ssh::parse_key_line(&std::fs::read_to_string(dir.join("host.pub")).unwrap()).unwrap().fingerprint;
        let other_fp = ssh::parse_key_line(&std::fs::read_to_string(dir.join("other.pub")).unwrap()).unwrap().fingerprint;

        // keyscan + pins: a wrong pin is refused, the right pin is trusted.
        let keyscan = ssh::find_tool("ssh-keyscan").unwrap();
        let out = run_tool(&keyscan, &["-T".into(), "5".into(), "-p".into(), port.to_string(), "-t".into(), "ed25519".into(), "127.0.0.1".into()], None, Duration::from_secs(15), 65536).await.unwrap();
        let scanned = ssh::parse_keyscan(&out.stdout);
        // The native read gets the same host key as ssh-keyscan (Windows path).
        let addr = format!("127.0.0.1:{port}");
        let native = tokio::task::spawn_blocking(move || ssh::native_host_key(&addr, Duration::from_secs(10))).await.unwrap().expect("native host key");
        assert_eq!(native.fingerprint, host_fp, "native host key matches the server key");
        assert!(scanned.iter().any(|k| k.blob == native.blob));
        assert_eq!(ssh::pin_decision(&scanned, &[HostKey { key_type: "ssh-ed25519".into(), sha256: other_fp }]), PinDecision::Mismatch);
        let PinDecision::Trusted(keys) = ssh::pin_decision(&scanned, &[HostKey { key_type: "ssh-ed25519".into(), sha256: host_fp }]) else { panic!("pin") };

        // Before trusting: strict checking refuses the unknown server.
        let conn = Conn { endpoint: ep.clone(), key_file: dir.join("client"), shared: None };
        let r = ssh_run(&state, &conn, "true", None, Duration::from_secs(20)).await.unwrap();
        assert_eq!(ssh::classify(&r.stderr), "host_key_unknown", "{}", r.stderr);

        AppKnownHosts::new(state.known_hosts_file()).add(&ep.known_host_name(), &keys).unwrap();
        let r = ssh_run(&state, &conn, &ssh::check_command(&ep.workspace), None, Duration::from_secs(20)).await.unwrap();
        assert_eq!(ssh::parse_check(&r.stdout), Some("ready"), "{}", r.stderr);

        // Paste upload: stored owner-only under ~/.openwises/paste/<date>/.
        let png = b"\x89PNG\r\n\x1a\nfake image".to_vec();
        let r = ssh_run(&state, &conn, &ssh::paste_command("2026-11-11", "paste-e2e.png").unwrap(), Some(&png), Duration::from_secs(20)).await.unwrap();
        let path = ssh::parse_paste_path(&r.stdout).expect("path");
        assert_eq!(std::fs::read(&path).unwrap(), png);
        std::fs::remove_file(&path).ok();

        // Usage file read.
        let home = dirs::home_dir().unwrap();
        std::fs::create_dir_all(home.join(".openwises")).unwrap();
        std::fs::write(home.join(".openwises/usage.json"), r#"{"updated":1,"families":{"claude":{"h5_pct":5}}}"#).unwrap();
        let r = ssh_run(&state, &conn, ssh::USAGE_COMMAND, None, Duration::from_secs(20)).await.unwrap();
        assert!(r.stdout.contains("\"h5_pct\":5"));

        // Terminal: PTY + ssh -tt running a shell in the workspace.
        let kh = state.known_hosts_file();
        let args = ssh::ssh_args(&ep, &SshFiles { key: &conn.key_file, known_hosts: &kh }, &format!("cd -- {} && pwd && tty", ssh::shell_quote(&ep.workspace)), true).unwrap();
        let pty = portable_pty::native_pty_system();
        let pair = pty.openpty(portable_pty::PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = portable_pty::CommandBuilder::new(ssh::find_tool("ssh").unwrap());
        cmd.args(&args);
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let text = tokio::task::spawn_blocking(move || {
            let mut all = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = std::io::Read::read(&mut reader, &mut buf) {
                if n == 0 {
                    break;
                }
                all.extend_from_slice(&buf[..n]);
                if String::from_utf8_lossy(&all).contains("/dev/pts") {
                    break;
                }
            }
            String::from_utf8_lossy(&all).into_owned()
        })
        .await
        .unwrap();
        let _ = child.wait();
        assert!(text.contains(&*ep.workspace) && text.contains("/dev/pts"), "{text}");

        // Port forward to a loopback service as seen from the workspace.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let svc_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let _ = s.write_all(b"gateway-ok").await;
            }
        });
        state.conns.lock().unwrap().insert("sco_e2e".into(), conn.clone());
        let fwd = crate::services::port_forward(&state, "sco_e2e", "127.0.0.1", svc_port).await.unwrap();
        let got = {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", fwd.local_port)).await.unwrap();
            let mut b = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut b)).await;
            b
        };
        assert_eq!(got, b"gateway-ok");
        drop(fwd);

        // Rotated server key: refused (never re-trusted automatically).
        let _ = daemon.kill();
        let _ = daemon.wait();
        keygen(&dir.join("host2"));
        let cfg = std::fs::read_to_string(dir.join("sshd_config")).unwrap().replace(&format!("HostKey {}", dir.join("host").display()), &format!("HostKey {}", dir.join("host2").display()));
        std::fs::write(dir.join("sshd_config"), cfg).unwrap();
        let mut daemon = Command::new(sshd).args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let r = ssh_run(&state, &conn, "true", None, Duration::from_secs(20)).await.unwrap();
        assert_eq!(ssh::classify(&r.stderr), "host_key_changed", "{}", r.stderr);
        let _ = daemon.kill();
    }
}

/// Small local log for support (key creation, registration and connect errors).
/// `<app data>/desktop.log`, owner-only, trimmed at 512 KB. Never secrets.
static LOG_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// 0.3.41: for code without the app state (edge probes); a no-op before the first `applog`.
pub fn applog_any(line: &str) { if let Some(d) = LOG_DIR.get() { write_log(d, line); } }
pub fn applog(state: &AppState, line: &str) {
    let _ = LOG_DIR.get_or_init(|| state.data_dir.clone());
    write_log(&state.data_dir, line);
}
fn write_log(dir: &std::path::Path, line: &str) {
    use std::io::Write;
    let path = dir.join("desktop.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) { let _ = std::fs::rename(&path, dir.join("desktop.log.1")); }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    let fresh = !path.exists();
    if let Ok(mut f) = o.open(&path) {
        // UTF-8 with BOM so Windows tools show Chinese text correctly.
        if fresh { let _ = f.write_all("\u{feff}".as_bytes()); }
        let clean: String = line.chars().filter(|c| !c.is_control()).take(600).collect();
        let _ = writeln!(f, "{} {clean}", ow_core::now_secs());
    }
}

/// Writes the private key readable by this user only (Unix 0600; on Windows the
/// ACL is reset by fix_windows_key_acl).
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // A first install often has no ~/.ssh yet (found by the live gate): create it, owner-only.
    if let Some(d) = path.parent() {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
            #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)); }
        }
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Windows OpenSSH refuses a private key that other users can read, and a key
/// made from an elevated shell is owned by Administrators. Make the current user
/// the owner with sole access (plus SYSTEM), like `ssh-keygen` does.
#[cfg(windows)]
async fn fix_windows_key_acl(state: &AppState, file: &Path) {
    // The user's SID, not USERDOMAIN\\USERNAME: USERDOMAIN is WORKGROUP outside a
    // desktop session (and differs for Microsoft / Entra accounts), and a failed
    // grant leaves a key ssh.exe silently ignores.
    let Some(who) = current_user_sid().await.or_else(|| std::env::var("USERNAME").ok()) else { return };
    let icacls = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32").join("icacls.exe");
    let f = file.to_string_lossy().into_owned();
    for args in [vec![f.clone(), "/setowner".into(), who.clone()], vec![f.clone(), "/inheritance:r".into(), "/grant:r".into(), format!("{who}:F"), "/grant:r".into(), "*S-1-5-18:F".into()]] {
        match run_tool(&icacls, &args, None, Duration::from_secs(15), 4096).await {
            Ok(o) if o.code == Some(0) => {}
            Ok(o) => applog(state, &format!("icacls {:?}: exit {:?} {}", args.get(1), o.code, o.stderr.trim())),
            Err(e) => applog(state, &format!("icacls: {e}")),
        }
    }
}

/// `*S-1-5-21-…` for icacls (the current user's SID), from `whoami /user`.
#[cfg(windows)]
pub async fn current_user_sid() -> Option<String> {
    let whoami = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32").join("whoami.exe");
    let out = run_tool(&whoami, &["/user".into(), "/fo".into(), "csv".into(), "/nh".into()], None, Duration::from_secs(10), 4096).await.ok()?;
    parse_whoami_sid(&out.stdout)
}

/// `"host\user","S-1-5-21-1-2-3-1001"` -> `*S-1-5-21-1-2-3-1001`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_whoami_sid(text: &str) -> Option<String> {
    let sid = text.trim().rsplit(',').next()?.trim().trim_matches('"');
    (sid.starts_with("S-1-") && sid.len() < 200 && sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-')).then(|| format!("*{sid}"))
}

/// 设置 → 高级 → 重置连接密钥: moves the app key aside (kept as .bak) and makes a
/// new one; the next connect registers it for each seat.
#[tauri::command]
pub async fn key_reset(state: State<'_, Arc<AppState>>) -> CmdResult<KeyInfo> {
    let file = ssh::new_key_path(&home());
    let pubf = PathBuf::from(format!("{}.pub", file.to_string_lossy()));
    let stamp = ow_core::now_secs();
    for f in [&file, &pubf] {
        if f.exists() { let _ = std::fs::rename(f, PathBuf::from(format!("{}.bak-{stamp}", f.to_string_lossy()))); }
    }
    applog(&state, "key_reset: old key moved aside, new key created");
    ensure_key(&state).await
}

/// 设置 → 帮助 → 一键诊断: runs every connect step for one seat and returns a
/// report without secrets (no tokens, private keys or channel URLs).
#[tauri::command]
pub async fn diag_run(state: State<'_, Arc<AppState>>, sub_id: Option<String>) -> CmdResult<String> {
    let mut r: Vec<String> = Vec::new();
    let line = |r: &mut Vec<String>, ok: bool, step: &str, detail: String| r.push(format!("[{}] {step}: {detail}", if ok { "OK" } else { "FAIL" }));
    r.push(format!("OpenWises Desktop {} on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
    for k in crate::preflight::run(&state, true).await {
        let mark = match k.status.as_str() { "ok" => "OK", "repaired" => "repaired", "skipped" => "skipped", "warn" => "warn", _ => "FAIL" };
        r.push(format!("[{mark}] preflight {}: {}", k.id, k.detail));
    }
    r.push(format!("[INFO] ssh client: {}", if crate::nssh::using_native() { "built-in (russh)" } else { "system OpenSSH" }));
    for tool in ["ssh", "ssh-keyscan"] {
        let p = ssh::find_tool(tool);
        line(&mut r, p.is_some(), tool, p.map(|p| p.display().to_string()).unwrap_or_else(|| "not found (install the OpenSSH client)".into()));
    }
    let key = ssh::new_key_path(&home());
    let pubf = PathBuf::from(format!("{}.pub", key.to_string_lossy()));
    let fp = std::fs::read_to_string(&pubf).ok().and_then(|t| ssh::parse_key_line(t.lines().next().unwrap_or("")).map(|k| k.fingerprint));
    line(&mut r, key.exists() && fp.is_some(), "app key", match (&fp, key.exists()) { (Some(f), true) => format!("{} ({f})", key.display()), (_, false) => "missing (made on connect)".into(), (None, true) => "public half unreadable".into() });
    let local = crate::tunnel::local_proxies().await;
    if !local.is_empty() { r.push(format!("[INFO] local proxy software: {}", local.join(", "))); }
    // 0.3.35: a proxy that is set but not running is an info line (direct is used), never a failure.
    if let Some(p) = crate::tunnel::system_proxy() {
        if crate::tunnel::proxy_alive(&p).await { r.push(format!("[INFO] system proxy in use: {p}")); }
    }
    for a in crate::tunnel::dead_proxies() { r.push(format!("[INFO] proxy not running: {a}")); }
    let centre_host = state.centre.host_str().unwrap_or("openwises.com").to_string();
    let ok = crate::tunnel::reachable(&centre_host, state.centre.port_or_known_default().unwrap_or(443), Duration::from_secs(6)).await;
    line(&mut r, ok, "reach centre", format!("{centre_host}:443"));
    // No live seat on this account: one friendly line, the seat checks are skipped (not failed).
    let live = match &sub_id {
        None => false,
        Some(id) => crate::nodes::fetch_subscriptions(&state).await.map(|l| l.iter().any(|s| &s.id == id && s.usable)).unwrap_or(true),
    };
    let mut no_seat = false;
    if !live {
        no_seat = true;
        for step in ["seat workspace (centre)", "key registered for seat", "node channel (default)", "connect"] { r.push(format!("[SKIP] {step}: no live seat")); }
    }
    if let Some(id) = sub_id.filter(|_| live) {
        match workspace_doc(&state, &id).await {
            Err(e) => line(&mut r, false, "seat workspace (centre)", format!("{} {}", e.code, e.message)),
            Ok(w) => {
                let registered = w.ssh_key.fingerprint.clone();
                line(&mut r, w.status == "ready", "seat workspace (centre)", format!("status={} node={} ssh={}@{}:{}", w.status, w.node.host, w.ssh.username, w.ssh.host, w.ssh.port));
                line(&mut r, !registered.is_empty() && fp.as_deref() == Some(registered.as_str()), "key registered for seat", if registered.is_empty() { "none yet".into() } else if fp.as_deref() == Some(registered.as_str()) { "matches this computer".into() } else { "differs from this computer (re-registered on connect)".into() });
                if !w.node.host.is_empty() {
                    let ok = crate::tunnel::reachable(&w.node.host, 443, Duration::from_secs(6)).await;
                    line(&mut r, ok, "reach node web host", format!("{}:443", w.node.host));
                }
                let tcp = crate::tunnel::reachable(&w.ssh.host, w.ssh.port, Duration::from_secs(4)).await;
                let direct = crate::tunnel::ssh_answers(&w.ssh.host, w.ssh.port, Duration::from_secs(4)).await;
                line(&mut r, true, "direct ssh port", format!("{}:{} {}", w.ssh.host, w.ssh.port, match (tcp, direct) { (_, true) => "SSH answers (direct)", (true, false) => "TCP accepted but no SSH banner: a VPN/proxy is intercepting (the node channel is used)", _ => "closed (the node channel is used)" }));
                // The node channel, end to end: the default way, then each local proxy.
                match crate::tunnel::probe_via(&state, &id, None).await {
                    Ok(t) => line(&mut r, true, "node channel (default)", t),
                    Err(e) => line(&mut r, false, "node channel (default)", e),
                }
                for p in &local {
                    match crate::tunnel::probe_via(&state, &id, Some(p.clone())).await {
                        Ok(t) => line(&mut r, true, "node channel via local proxy", t),
                        // The proxy app stopped between the scan and the probe: info, not a failure.
                        Err(e) if crate::tunnel::proxy_down(&e) => r.push(format!("[INFO] proxy not running: {}", crate::tunnel::proxy_addr(p))),
                        Err(e) => line(&mut r, false, "node channel via local proxy", format!("{p}: {e}")),
                    }
                }
                if r.iter().any(|l| l.contains("INTERCEPTED")) {
                    let who = local.first().map(|p| p.split("://").last().unwrap_or(p).to_string()).unwrap_or_else(|| "?".into());
                    r.push(format!("[FAIL] intercepted by local proxy software ({who}): set openwises.com to direct or turn off TUN mode"));
                }
                let res = connect(&state, &id, Vec::new()).await;
                match res {
                    Ok(c) => line(&mut r, c.state == "ready", "connect", format!("{} {}", c.state, c.message)),
                    Err(e) => line(&mut r, false, "connect", format!("{} {}", e.code, e.message)),
                }
            }
        }
    }
    let text = r.join("\n");
    applog(&state, &format!("diagnosis:\n{text}"));
    let mut rep = diagnosis_report(&r);
    if no_seat { rep["summary"] = serde_json::Value::from("no_seat: this account has no live seat"); if rep["result"] != "failed" { rep["result"] = "ok".into(); } }
    if rep["result"] == "failed" { note_trouble(); }
    if verbose(&state) { rep["lines"] = serde_json::Value::from(r.iter().filter(|l| !l.contains("app key")).map(|l| strip_urls(l).chars().take(300).collect::<String>()).take(60).collect::<Vec<_>>()); }
    let failed = rep["result"] == "failed";
    send_diagnostics(state.inner().clone(), rep);
    if failed { send_client_log(state.inner(), "failed", "diagnosis found problems"); }
    let zh = state.lang() == "zh";
    let mut summary = crate::explain::localize_report(&r, zh);
    if no_seat {
        summary = format!("{}\n{summary}", if zh { "这个账号还没有席位：去「网络」选一个节点购买，或用拥有席位的账号登录。" } else { "This account has no seat yet: pick a node under Network and buy a seat, or sign in with an account that has one." });
    }
    let head = if zh { "技术信息（发给客服）：" } else { "Technical information (for support):" };
    Ok(format!("{summary}\n\n{head}\n{text}"))
}

/// The 一键诊断 lines as a centre report: step names, ok and a reason code per
/// failed check; details only for steps whose text holds no paths or URLs.
pub fn diagnosis_report(lines: &[String]) -> serde_json::Value {
    let mut checks = Vec::new();
    let (mut failed, mut warn) = (false, false);
    for l in lines {
        let Some(rest) = l.strip_prefix('[') else { continue };
        let Some((mark, body)) = rest.split_once("] ") else { continue };
        if mark == "INFO" {
            if body.starts_with("local proxy software") || body.starts_with("system proxy") { checks.push(serde_json::json!({ "name": "proxy", "ok": true, "code": "proxy_detected" })); }
            continue;
        }
        let (name, detail) = body.split_once(": ").unwrap_or((body, ""));
        let ok = mark != "FAIL";
        if mark == "FAIL" { failed = true; }
        if mark == "warn" { warn = true; }
        let mut c = serde_json::json!({ "name": name.chars().take(80).collect::<String>(), "ok": ok });
        if mark == "SKIP" { c["status"] = "skipped".into(); }
        if !ok || mark == "warn" {
            c["code"] = serde_json::Value::from(crate::explain::code(&format!("{name} {detail}")));
            // A short, scrubbed reason with every failed or warn check (never empty, no paths of the key).
            let d = if name == "app key" { "connection key missing or unreadable".to_string() } else { strip_urls(detail).chars().take(160).collect::<String>() };
            c["detail"] = serde_json::Value::from(if d.trim().is_empty() { format!("{name} failed") } else { d });
        }
        checks.push(c);
        if checks.len() >= 40 { break; }
    }
    let first = checks.iter().find(|c| c["ok"] == false).and_then(|c| c["code"].as_str()).unwrap_or("unknown").to_string();
    let mut v = serde_json::json!({ "kind": "diagnose", "app_version": env!("CARGO_PKG_VERSION"), "os": os_label(),
        "result": if failed { "failed" } else if warn { "warning" } else { "ok" }, "checks": checks,
        "summary": format!("{} checks, {} failed", lines.len(), lines.iter().filter(|l| l.starts_with("[FAIL]")).count()) });
    if failed { v["code"] = serde_json::Value::from(first); }
    v
}

/// The app key for the preflight (made when missing, ACL fixed on Windows).
pub async fn ensure_key_pub(state: &AppState) -> CmdResult<KeyInfo> { ensure_key(state).await }

#[cfg(test)]
mod diag_queue_tests {
    #[test]
    fn queue_is_bounded_and_drops_old_entries() {
        let dir = std::env::temp_dir().join(format!("ow-diagq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::state::AppState::new(dir.clone(), "en".into());
        for i in 0..(super::DIAG_QUEUE_MAX + 20) { super::diag_queue_push(&state, &serde_json::json!({ "kind": "perf", "i": i })); }
        let v = super::diag_queue_read(&state);
        assert_eq!(v.len(), super::DIAG_QUEUE_MAX);
        assert_eq!(v.last().unwrap().1["i"], serde_json::json!(super::DIAG_QUEUE_MAX + 19));
        let old = serde_json::json!({ "at": ow_core::now_secs() - 2 * 86400, "r": { "kind": "perf" } }).to_string() + "\n";
        std::fs::write(super::diag_queue_file(&state), old).unwrap();
        assert!(super::diag_queue_read(&state).is_empty(), "older than 24 h is dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod client_log_tests {
    // 0.3.51 (the 0.3.47 reopen failure never reached the centre): the centre refuses a
    // body over 16 KB; a full log made the client_log body larger and every report was dropped.
    #[test]
    fn client_log_report_body_fits_the_centre_limit() {
        let big: String = (0..500).map(|i| format!("{i} \"quoted\" \\ 中文路径 line {}\n", "y".repeat(380))).collect();
        let r = super::client_log_report("warning", "tab no output after 8 s", &big).expect("report");
        let n = super::scrub_report(r.clone()).to_string().len();
        assert!(n <= super::CLIENT_LOG_BODY_MAX, "body {n} bytes");
        let lines = r["lines"].as_array().unwrap();
        assert!(!lines.is_empty() && lines.last().unwrap().as_str().unwrap().starts_with("499 "));
        assert!(super::client_log_report("warning", "x", "").is_none());
    }
    #[test]
    fn client_log_drops_secrets_and_urls() {
        let text = "\u{feff}1 connect sco_1: route node channel\n2 Authorization: Bearer abc\n3 got owk_test_key here\n4 channel https://n.example/ws?ticket=x failed\n5 password=hunter2\n6 ok line\n";
        let l = super::client_log_lines(text);
        assert_eq!(l, vec!["1 connect sco_1: route node channel".to_string(), "6 ok line".into()]);
        assert_eq!(super::client_log_lines("7 fetch https://openwises.com/api/x 503"), vec!["7 fetch <url> 503".to_string()]);
        let big: String = (0..500).map(|i| format!("{i} line {}\n", "x".repeat(100))).collect();
        let l = super::client_log_lines(&big);
        assert!(l.len() <= 200 && l.iter().map(|x| x.len() + 1).sum::<usize>() <= 16 * 1024 && l.last().unwrap().starts_with("499 "));
    }
}

#[cfg(test)]
mod diag_tests {
    #[test]
    fn diagnosis_report_has_codes_and_no_details() {
        let lines: Vec<String> = ["OpenWises Desktop 0.3.11 on linux x86_64", "[OK] ssh: /usr/bin/ssh", "[FAIL] app key: /home/u/.ssh/id_openwises missing",
            "[INFO] local proxy software: socks5://127.0.0.1:10808", "[FAIL] node channel (default): websocket_upgrade_refused_http_503 https://n.example/ws?ticket=abc"].iter().map(|s| s.to_string()).collect();
        let v = super::diagnosis_report(&lines);
        let text = v.to_string();
        assert_eq!(v["result"], "failed");
        assert!(!text.contains("ticket") && !text.contains("id_openwises") && !text.contains("/home/"), "{text}");
        assert!(text.contains("node_offline") && text.contains("proxy_detected"), "{text}");
        for c in v["checks"].as_array().unwrap() { if let Some(k) = c["code"].as_str() { assert!(crate::explain::CODES.contains(&k)); } }
    }
}

#[cfg(test)]
mod sid_tests {
    #[test]
    fn whoami_sid_is_parsed_for_icacls() {
        assert_eq!(super::parse_whoami_sid("\"ow-wintest\\ow\",\"S-1-5-21-111-222-333-1001\"\r\n").as_deref(), Some("*S-1-5-21-111-222-333-1001"));
        assert_eq!(super::parse_whoami_sid("garbage"), None);
        assert_eq!(super::parse_whoami_sid("\"a\",\"S-1-5-21-1 & calc\""), None);
    }
}

#[cfg(test)]
mod chat_problem_tests {
    // 0.3.57: chat failures (「工作区里没有找到节点网关的设置」) reached nobody: no client_log
    // since 12-09 although pings arrive. Gateway and store errors of the chat now send one.
    #[test]
    fn chat_problem_summary_only_known_codes() {
        assert_eq!(super::chat_problem_summary("gateway_env").as_deref(), Some("chat: gateway_env"));
        assert_eq!(super::chat_problem_summary("gateway_forward").as_deref(), Some("chat: gateway_forward"));
        assert_eq!(super::chat_problem_summary("store").as_deref(), Some("chat: store"));
        for bad in ["", "need_key", "gateway_env; rm -rf /", "GATEWAY_ENV", "x".repeat(40).as_str()] {
            assert!(super::chat_problem_summary(bad).is_none(), "{bad}");
        }
    }
}
