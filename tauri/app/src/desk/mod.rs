//! 0.3.31 「本机操作」: the seat's remote Claude operates the user's own computer.
//!
//! Transport: per conversation, a dedicated built-in SSH session asks the node's sshd for a
//! unix-socket forward (streamlocal) at a random path in the seat user's private runtime dir
//! (dir 0700, socket 0600 by sshd's StreamLocalBindMask). Claude is started with
//! `--mcp-config` naming a small relay (`python3 -I shim.py <socket>`); each connection to the
//! socket arrives here as a forwarded channel and is served by the MCP server in this app.
//! Nothing is stored on the node except the relay, the config and the socket, all removed on stop;
//! screenshots go from memory straight into the channel.
//!
//! Safety: off by default, per conversation with consent; the first tool call asks
//! 「Claude 请求操作你的电脑」; 每步确认 asks for every action (screenshots too) unless the user
//! chose 自动; banking/payment/password apps and secure fields are refused; Esc, 停止, screen
//! lock or a lost connection stop at once. 0.3.38: a 2 px green frame and a tiny corner indicator
//! only while an action executes; the in-app chip while it is on. 0.3.36: Claude starts with the MCP attached (off); on/off, Esc, 停止 and
//! screen lock flip only the switch (socket forward), never the terminal or the conversation.
pub mod apps;
pub mod backend;
pub mod guide;
pub mod mcp;
pub mod overlay;
pub mod policy;

use crate::state::{AppState, CmdError, CmdResult};
use policy::{Action, Decision, Mode, Policy, Refusal};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

struct Conv {
    sub_id: String,
    sock: String,
    cfg: String,
    policy: Policy,
    session: Arc<crate::nssh::Session>,
    /// One action at a time (parallel tool calls wait; an open question blocks the next action).
    gate: Arc<tokio::sync::Mutex<()>>,
    last_esc_sent: Option<Instant>,
}

/// 0.3.36: the node-side folder of a seat's desk files (per connection epoch) and the
/// conversations whose Claude was started with the desk MCP attached (conv -> folder).
fn dirs() -> &'static Mutex<HashMap<String, String>> { static S: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new(); S.get_or_init(Default::default) }
fn attached() -> &'static Mutex<HashMap<String, String>> { static S: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new(); S.get_or_init(Default::default) }

/// The relay and a private dir on the node: $XDG_RUNTIME_DIR when it is ours, else ~/.openwises/run.
const PREP: &str = r#"umask 077; d="${XDG_RUNTIME_DIR:-}"; { [ -n "$d" ] && [ -d "$d" ] && [ -w "$d" ] && [ -O "$d" ]; } || d="$HOME/.openwises/run"; d="$d/ow-desk"; mkdir -p "$d" && chmod 700 "$d" && cat > "$d/shim.py" && printf '%s\n' "$d""#;

fn valid_conv(conv: &str) -> bool { !conv.is_empty() && conv.len() <= 64 && conv.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') }

fn paths(dir: &str, conv: &str) -> (String, String) { (format!("{dir}/{conv}.sock"), format!("{dir}/{conv}.json")) }

fn config_json(dir: &str, sock: &str) -> String {
    json!({"mcpServers": {mcp::SERVER: {"type": "stdio", "command": "python3", "args": ["-I", format!("{dir}/shim.py"), sock]}}}).to_string()
}

/// 0.3.36: a Claude tab is started with the desk MCP attached (off until the user turns it on), so
/// turning 本机操作 on or off never restarts Claude. Returns the config path for `--mcp-config` and
/// a shell prefix that writes it. None (no desk on this system, no conversation id, prep failed):
/// the tab starts without it.
pub async fn launch_attach(state: &AppState, conn: &crate::state::Conn, sub_id: &str, conv: &str) -> Option<(String, String)> {
    if !backend::supported() || !valid_conv(conv) { return None; }
    let key = format!("{sub_id}/{}", state.connection_epoch(sub_id).unwrap_or_default());
    let known = dirs().lock().unwrap().get(&key).cloned();
    let dir = match known {
        Some(d) => d,
        None => {
            let out = crate::workspace::ssh_run(state, conn, PREP, Some(mcp::shim().as_bytes()), Duration::from_secs(20)).await.ok()?;
            let d = out.stdout.trim().to_string();
            if out.code != Some(0) || !safe_path(&d) { crate::workspace::applog(state, &format!("desk attach: prep exit {:?}", out.code)); return None; }
            dirs().lock().unwrap().insert(key, d.clone());
            d
        }
    };
    let (sock, cfg) = paths(&dir, conv);
    let json = config_json(&dir, &sock);
    if json.contains('\'') || !valid_config(&cfg) { return None; }
    attached().lock().unwrap().insert(conv.to_string(), dir.clone());
    Some((cfg.clone(), format!("mkdir -p '{dir}' 2>/dev/null; (umask 077; printf '%s' '{json}' > '{cfg}'); ")))
}

#[derive(Default)]
struct Desk {
    convs: Mutex<HashMap<String, Conv>>,
    asks: Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>,
    app: OnceLock<AppHandle>,
}

fn desk() -> &'static Desk { static D: OnceLock<Desk> = OnceLock::new(); D.get_or_init(Desk::default) }

#[derive(Serialize, Clone)]
struct StateEvent<'a> { conv: &'a str, active: bool, mode: Option<Mode>, last: Option<Value>, reason: Option<&'a str> }

fn emit<S: Serialize + Clone>(name: &str, v: S) { if let Some(a) = desk().app.get() { let _ = a.emit(name, v); } }

fn safe_path(p: &str) -> bool { p.starts_with('/') && p.len() < 200 && !p.contains("..") && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c)) }

/// A conversation's MCP config path for `--mcp-config` (checked again by the command builders).
pub fn valid_config(p: &str) -> bool { safe_path(p) && p.ends_with(".json") && p.contains("/ow-desk/") }

#[derive(Serialize)]
pub struct Info { supported: bool, platform: &'static str }

#[tauri::command]
pub fn desk_info() -> Info {
    Info { supported: backend::supported(), platform: if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" } }
}

#[derive(Serialize)]
pub struct Enabled { mcp_config: String, /** Claude was started with it attached: no restart needed. */ attached: bool }

/// Turns 本机操作 on for one conversation (only one at a time): prepares the node side and the
/// forward, shows the frame. Returns the config path for the agent's restart.
#[tauri::command]
pub async fn desk_enable(app: AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, conv: String, mode: Mode) -> CmdResult<Enabled> {
    let lang = state.lang();
    let _ = desk().app.set(app.clone());
    if !backend::supported() { return Err(CmdError::text("unsupported", &lang, "这个系统暂不支持本机操作。", "Computer control is not available on this system yet.")); }
    if !valid_conv(&conv) { return Err(CmdError::text("conv", &lang, "对话无效。", "Invalid conversation.")); }
    let others: Vec<String> = desk().convs.lock().unwrap().keys().filter(|k| **k != conv).cloned().collect();
    for o in others { disable(&o, "switched").await; }
    let was_attached = attached().lock().unwrap().contains_key(&conv);
    if let Some(c) = desk().convs.lock().unwrap().get_mut(&conv) { c.policy.mode = mode; return Ok(Enabled { mcp_config: c.cfg.clone(), attached: was_attached }); }
    let fail = |e: String| { crate::workspace::applog(&state, &format!("desk enable: {e}")); CmdError::text("desk", &lang, "无法开启本机操作，请重试。", "Could not turn on computer control. Try again.") };
    let (conn, _) = crate::sync::project_connection(&state, &sub_id, None)?;
    let target = crate::nssh::Target::from_endpoint(&conn.endpoint, &conn.key_file, &state.known_hosts_file());
    let session = Arc::new(crate::nssh::connect(&target, Duration::from_secs(25)).await.map_err(|e| fail(e.to_string()))?);
    // The relay (refreshed) and the conversation's own socket / config names (0.3.36: stable per
    // conversation, so a later on/off never needs a restart).
    let out = crate::nssh::exec(&session, PREP, Some(mcp::shim().as_bytes()), 4096).await.map_err(|e| fail(e.to_string()))?;
    let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.code != Some(0) || !safe_path(&dir) { return Err(fail(format!("prep exit {:?}", out.code))); }
    let (sock, cfg) = paths(&dir, &conv);
    let config = config_json(&dir, &sock);
    let w = crate::nssh::exec(&session, &format!("umask 077; rm -f '{sock}'; cat > '{cfg}'"), Some(config.as_bytes()), 1024).await.map_err(|e| fail(e.to_string()))?;
    if w.code != Some(0) { return Err(fail(format!("config exit {:?}", w.code))); }
    attached().lock().unwrap().insert(conv.clone(), dir.clone());
    sinks().lock().unwrap().insert(sock.clone(), conv.clone());
    if let Err(e) = session.streamlocal_forward(sock.clone()).await {
        sinks().lock().unwrap().remove(&sock);
        let _ = crate::nssh::exec(&session, &format!("rm -f '{cfg}'"), None, 256).await;
        return Err(fail(format!("forward refused: {e}")));
    }
    desk().convs.lock().unwrap().insert(conv.clone(), Conv { sub_id, sock, cfg: cfg.clone(), policy: Policy::new(mode), session, gate: Arc::new(tokio::sync::Mutex::new(())), last_esc_sent: None });
    overlay::set_lang(&lang);
    watch(conv.clone());
    emit("desk-state", StateEvent { conv: &conv, active: true, mode: Some(mode), last: None, reason: None });
    crate::workspace::applog(&state, &format!("desk: on ({})", if was_attached { "attached at start" } else { "needs a restart of this tab" }));
    Ok(Enabled { mcp_config: cfg, attached: was_attached })
}

#[tauri::command]
pub async fn desk_disable(conv: String) -> CmdResult<()> { disable(&conv, "off").await; Ok(()) }

/// 0.3.38: the OS permissions 本机操作 needs. `screen` / `accessibility`: None = not needed on
/// this system (Windows, Linux); `needs_restart`: macOS Screen Recording was allowed in Settings but
/// this process only sees it after OpenWises is reopened; `elevated_note`: Windows windows that run
/// as administrator cannot be controlled (no admin rights are needed for anything else).
#[derive(Serialize)]
pub struct PermState { screen: Option<bool>, accessibility: Option<bool>, elevated_note: bool, needs_restart: bool }

static SCREEN_SETTINGS_OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
pub async fn desk_perms() -> PermState {
    tokio::task::spawn_blocking(|| {
        let Some(b) = backend::get() else { return PermState { screen: None, accessibility: None, elevated_note: false, needs_restart: false } };
        let p = b.perms();
        let opened = SCREEN_SETTINGS_OPENED.load(std::sync::atomic::Ordering::SeqCst);
        let needs_restart = p.screen == Some(false) && (b.screen_live() == Some(true) || (opened && b.screen_live().is_none()));
        PermState { screen: p.screen, accessibility: p.accessibility, elevated_note: cfg!(windows), needs_restart }
    }).await.unwrap_or(PermState { screen: None, accessibility: None, elevated_note: false, needs_restart: false })
}

/// 去设置: the exact System Settings pane (macOS). Nothing to open elsewhere.
#[tauri::command]
pub fn desk_open_perm(kind: String) -> CmdResult<()> {
    if kind != "screen" && kind != "accessibility" { return Ok(()); }
    if kind == "screen" { SCREEN_SETTINGS_OPENED.store(true, std::sync::atomic::Ordering::SeqCst); }
    if backend::fake_on() { backend::fake_log(&format!("open_perm {kind}")); return Ok(()); }
    #[cfg(target_os = "macos")]
    {
        backend::mac_request(&kind);
        let pane = if kind == "screen" { "Privacy_ScreenCapture" } else { "Privacy_Accessibility" };
        let _ = std::process::Command::new("/usr/bin/open").arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}"))
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
    Ok(())
}

/// 重新打开: macOS applies a new Screen Recording permission only to a fresh process.
#[tauri::command]
pub fn desk_restart(app: AppHandle) { app.request_restart(); }

/// e2e only (debug build, fake backend): flips one of the fake backend's flag files.
#[tauri::command]
pub fn desk_fake_set(flag: String, on: bool) -> CmdResult<()> {
    backend::fake_flag(&flag, on).map_err(|e| CmdError::text("desk", "en", &e, &e))
}

/// 0.3.38: OpenWises is in front while the user talks to Claude: its main window moves out of
/// the way before an action (minimized; on macOS the app now on top also gets the focus) and comes
/// back when the run ends, on Esc, on 停止 and when 本机操作 is turned off.
static AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
async fn away() {
    AWAY.store(true, std::sync::atomic::Ordering::SeqCst);
    if backend::fake_on() { backend::fake_away(true); return; }
    if let Some(w) = desk().app.get().and_then(|a| tauri::Manager::get_webview_window(a, "main")) {
        // 0.3.39: the exact frame is saved before stepping aside and restored on return.
        *frame_cell().lock().unwrap() = Frame::of(&w);
        let _ = w.minimize();
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let _ = tokio::task::spawn_blocking(|| { if let Some(b) = backend::get() { b.activate_top(); } }).await;
}
fn back() {
    if !AWAY.swap(false, std::sync::atomic::Ordering::SeqCst) { return; }
    if backend::fake_on() { backend::fake_away(false); return; }
    if let Some(w) = desk().app.get().and_then(|a| tauri::Manager::get_webview_window(a, "main")) {
        let _ = w.unminimize(); let _ = w.show();
        if let Some(f) = frame_cell().lock().unwrap().take() { f.restore(&w); }
        let _ = w.set_focus();
    }
    // The page refits its terminals and layout (also done on every resize / focus / visibility).
    emit("desk-back", json!({}));
}

/// The main window's frame before stepping aside: position, size, maximized / fullscreen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame { x: i32, y: i32, w: u32, h: u32, max: bool, full: bool }
fn frame_cell() -> &'static Mutex<Option<Frame>> { static F: OnceLock<Mutex<Option<Frame>>> = OnceLock::new(); F.get_or_init(|| Mutex::new(None)) }
impl Frame {
    fn of(w: &tauri::WebviewWindow) -> Option<Frame> {
        let (p, s) = (w.outer_position().ok()?, w.outer_size().ok()?);
        Some(Frame { x: p.x, y: p.y, w: s.width, h: s.height, max: w.is_maximized().unwrap_or(false), full: w.is_fullscreen().unwrap_or(false) })
    }
    fn restore(&self, w: &tauri::WebviewWindow) {
        if self.full { let _ = w.set_fullscreen(true); return; }
        if self.max { let _ = w.maximize(); return; }
        // Never partly off-screen: clamp into the display that holds most of the window.
        let (mut x, mut y, mut ww, mut hh) = (self.x, self.y, self.w, self.h);
        if let Ok(mons) = w.available_monitors() {
            let area = |m: &tauri::Monitor| { let r = m.work_area(); (r.position.x, r.position.y, r.size.width as i32, r.size.height as i32) };
            let best = mons.iter().map(area).max_by_key(|&(mx, my, mw, mh)| {
                let ox = (x + ww as i32).min(mx + mw) - x.max(mx); let oy = (y + hh as i32).min(my + mh) - y.max(my);
                (ox.max(0) as i64) * (oy.max(0) as i64)
            });
            if let Some((mx, my, mw, mh)) = best { let c = clamp((x, y, ww, hh), (mx, my, mw, mh)); x = c.0; y = c.1; ww = c.2; hh = c.3; }
        }
        let now = Frame::of(w);
        if now.map(|n| (n.x, n.y, n.w, n.h)) != Some((x, y, ww, hh)) {
            let _ = w.set_size(tauri::PhysicalSize::new(ww, hh));
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
}
/// The frame (x, y, w, h) fitted into a display work area.
fn clamp(f: (i32, i32, u32, u32), a: (i32, i32, i32, i32)) -> (i32, i32, u32, u32) {
    let (mx, my, mw, mh) = a;
    let w = (f.2 as i32).min(mw).max(400);
    let h = (f.3 as i32).min(mh).max(300);
    let x = f.0.max(mx).min(mx + mw - w);
    let y = f.1.max(my).min(my + mh - h);
    (x, y, w as u32, h as u32)
}
#[cfg(test)]
mod frame_tests {
    #[test]
    fn clamp_keeps_on_screen() {
        assert_eq!(super::clamp((100, 100, 800, 600), (0, 0, 1440, 900)), (100, 100, 800, 600));
        assert_eq!(super::clamp((1200, 700, 800, 600), (0, 0, 1440, 900)), (640, 300, 800, 600));
        assert_eq!(super::clamp((-500, -50, 2000, 1200), (0, 25, 1440, 875)), (0, 25, 1440, 875));
    }
}

/// 停止 on the pill: everything off at once.
#[tauri::command]
pub async fn desk_stop() -> CmdResult<()> {
    // From the pill window itself: answer first, then close it (closing a WebView2 window inside
    // its own command call hangs on Windows).
    tauri::async_runtime::spawn(async { tokio::time::sleep(Duration::from_millis(50)).await; stop_all("stop").await; });
    Ok(())
}

#[tauri::command]
pub fn desk_mode(conv: String, mode: Mode) -> CmdResult<()> {
    if let Some(c) = desk().convs.lock().unwrap().get_mut(&conv) { c.policy.mode = mode; c.policy.allow_until = None; }
    emit("desk-state", StateEvent { conv: &conv, active: true, mode: Some(mode), last: None, reason: None });
    Ok(())
}

#[tauri::command]
pub fn desk_answer(id: String, answer: String) -> CmdResult<()> {
    if let Some(tx) = desk().asks.lock().unwrap().remove(&id) { let _ = tx.send(answer); }
    Ok(())
}

/// Conversations with 本机操作 on (the UI restores its switches from this).
#[tauri::command]
pub fn desk_list() -> Vec<String> { desk().convs.lock().unwrap().keys().cloned().collect() }

async fn stop_all(reason: &str) {
    if let Some(a) = desk().app.get() { guide::set_taken(a, false, reason); }
    let all: Vec<String> = desk().convs.lock().unwrap().keys().cloned().collect();
    for c in all { disable(&c, reason).await; }
}

async fn disable(conv: &str, reason: &str) {
    let Some(c) = desk().convs.lock().unwrap().remove(conv) else { return };
    sinks().lock().unwrap().remove(&c.sock);
    // Any open question is answered "deny".
    for (_, tx) in desk().asks.lock().unwrap().drain() { let _ = tx.send("deny".into()); }
    if desk().convs.lock().unwrap().is_empty() {
        back();
        if let Some(a) = desk().app.get() {
            // Closed off the calling task (a command from the pill must return first).
            let a = a.clone();
            tauri::async_runtime::spawn(async move { tokio::time::sleep(Duration::from_millis(30)).await; let h = a.clone(); let _ = a.run_on_main_thread(move || overlay::hide(&h)); });
        }
    }
    emit("desk-state", StateEvent { conv, active: false, mode: None, last: None, reason: Some(reason) });
    let _ = c.sub_id;
    let s = c.session.clone();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.cancel_streamlocal_forward(c.sock.clone())).await;
    // Only the socket goes: Claude keeps the MCP attached and gets the OFF line until it is on again.
    let _ = tokio::time::timeout(Duration::from_secs(5), crate::nssh::exec(&s, &format!("rm -f '{}'", c.sock), None, 256)).await;
    let _ = &c.cfg;
    if let Ok(s) = Arc::try_unwrap(s) { crate::nssh::close(s).await; }
}

/// Esc (polled every 50 ms) and screen lock (every second) stop at once.
fn watch(conv: String) {
    tauri::async_runtime::spawn(async move {
        let mut n = 0u32;
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let recent_esc = match desk().convs.lock().unwrap().get(&conv) { None => return, Some(c) => c.last_esc_sent.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) };
            n += 1;
            let check_lock = n % 20 == 0;
            let (esc, locked) = tokio::task::spawn_blocking(move || { let b = backend::get(); b.map(|b| (b.esc_down(), check_lock && b.locked())).unwrap_or((false, false)) }).await.unwrap_or((false, false));
            if esc && !recent_esc { disable(&conv, "esc").await; return; }
            if locked { disable(&conv, "locked").await; return; }
        }
    });
}

fn sinks() -> &'static Mutex<HashMap<String, String>> { static S: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new(); S.get_or_init(Default::default) }

pub fn is_ours(socket_path: &str) -> bool { sinks().lock().unwrap().contains_key(socket_path) }

/// A connection to a conversation's socket arrived (nssh handler): serve MCP on it.
pub fn forwarded(channel: russh::Channel<russh::client::Msg>, socket_path: &str) -> bool {
    let Some(conv) = sinks().lock().unwrap().get(socket_path).cloned() else { return false };
    tauri::async_runtime::spawn(async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (r, mut w) = tokio::io::split(channel.into_stream());
        let mut lines = tokio::io::BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.len() > 1 << 20 { break; }
            let c = conv.clone();
            if let Some(reply) = mcp::handle(&line, |name, args| call(c, name, args)).await {
                let mut b = reply.to_string().into_bytes(); b.push(b'\n');
                if w.write_all(&b).await.is_err() { break; }
                let _ = w.flush().await;
            }
        }
    });
    true
}

fn refusal_text(r: Refusal) -> &'static str {
    match r {
        Refusal::Stopped => mcp::OFF,
        Refusal::Declined => "The user declined this action.",
        Refusal::Blocked => "Refused: a banking, payment or password app or site (or OpenWises itself) is in front or was asked for. Ask the user to switch apps.",
        Refusal::SecureField => "Refused: the focused field is a password field. Never type passwords; ask the user to do it.",
        Refusal::Locked => "The screen is locked; computer control stopped.",
    }
}

pub const NO_AX: &str = "accessibility_not_granted: macOS has not given OpenWises the Accessibility permission, so mouse and keyboard input would not arrive. Ask the user to allow OpenWises in System Settings > Privacy & Security > Accessibility (the Computer control chip in OpenWises has a button for it), then try again.";
pub const NO_SCREEN: &str = "screen_recording_not_granted: macOS has not given OpenWises the Screen Recording permission, so screenshots would show only the desktop. Ask the user to allow OpenWises in System Settings > Privacy & Security > Screen Recording (the chip in OpenWises has a button for it; OpenWises may need to be reopened), then try again.";
pub const ELEVATED: &str = "target_elevated: the window in front runs with higher privileges (as administrator), and Windows does not let OpenWises send input to it (目标窗口权限更高，无法操作). Ask the user to do this step, or to restart that app without administrator rights.";

/// The permission an action is missing (macOS), with the agent's error line.
fn missing_perm(a: &Action, p: backend::Perms) -> Option<(&'static str, &'static str)> {
    if a.ax() && p.accessibility == Some(false) { return Some(("accessibility", NO_AX)); }
    if matches!(a, Action::Screenshot) && p.screen == Some(false) { return Some(("screen", NO_SCREEN)); }
    None
}

async fn probe() -> (policy::Front, bool, bool) {
    tokio::task::spawn_blocking(|| match backend::get() { Some(b) => (b.front(), b.secure_input(), b.locked()), None => (Default::default(), false, false) }).await.unwrap_or_default()
}

async fn call(conv: String, name: String, args: Value) -> mcp::Out {
    let action = match policy::parse(&name, &args) { Ok(a) => a, Err(e) => return mcp::Out::Error(format!("invalid {e}")) };
    // 0.3.39 take-control: paused until the user chooses 继续 (Claude is told; it must not loop).
    if guide::taken() && !action.passive() { return mcp::Out::Error(guide::PAUSED.into()); }
    let gate = match desk().convs.lock().unwrap().get(&conv) { Some(c) => c.gate.clone(), None => return mcp::Out::Error(refusal_text(Refusal::Stopped).into()) };
    let _one = gate.lock().await;
    // 0.3.38 honest input: a missing macOS permission is an explicit error (never a fake "ok"); the
    // chip in the main window offers 去设置.
    if !action.passive() && desk().convs.lock().unwrap().contains_key(&conv) {
        let p = tokio::task::spawn_blocking(|| backend::get().map(|b| b.perms()).unwrap_or_default()).await.unwrap_or_default();
        if let Some((kind, text)) = missing_perm(&action, p) {
            emit("desk-perm", json!({"conv": conv, "missing": kind}));
            return mcp::Out::Error(text.into());
        }
    }
    // Moved out of the way but the action does not run (refused / declined): it comes back the same
    // way as after a run (1.5 s later unless another action starts).
    let mut went_away = false;
    loop {
        let (mut front, secure, locked) = probe().await;
        // 0.3.38: OpenWises in front (the user was talking to Claude): out of the way first, then
        // the app in front is read again (OpenWises itself stays blocked).
        if policy::needs_away(&action, &front) && desk().convs.lock().unwrap().contains_key(&conv) {
            away().await;
            went_away = true;
            for _ in 0..10 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                front = probe().await.0;
                if !policy::ours(&front) { break; }
            }
        }
        let decision = match desk().convs.lock().unwrap().get(&conv) { Some(c) => c.policy.decide(&action, &front, secure, locked, Instant::now()), None => Decision::Refuse(Refusal::Stopped) };
        match decision {
            Decision::Allow => break,
            Decision::Refuse(r) => {
                if r == Refusal::Locked { disable(&conv, "locked").await; }
                if went_away { exec_end(&conv); }
                return mcp::Out::Error(refusal_text(r).into());
            }
            Decision::Ask { first } => {
                let answer = ask(&conv, first, &action, &front.app).await;
                let ok = match desk().convs.lock().unwrap().get_mut(&conv) { Some(c) => c.policy.answer(first, &answer, Instant::now()), None => false };
                if !ok { if went_away { exec_end(&conv); } return mcp::Out::Error(refusal_text(if answer == "stopped" { Refusal::Stopped } else { Refusal::Declined }).into()); }
                // 0.3.43 看可以，动要问: the first answer is also this action's answer (one question, not two).
                let look = desk().convs.lock().unwrap().get(&conv).is_some_and(|c| c.policy.mode == Mode::Look);
                if first && !look { continue; } // the grant alone: now the action's own rule
                break;
            }
        }
    }
    if action.input() && tokio::task::spawn_blocking(|| backend::get().is_some_and(|b| b.front_elevated())).await.unwrap_or(false) {
        if went_away { exec_end(&conv); }
        return mcp::Out::Error(ELEVATED.into());
    }
    let out = run(&conv, action.clone()).await;
    let mode = desk().convs.lock().unwrap().get(&conv).map(|c| c.policy.mode);
    emit("desk-state", StateEvent { conv: &conv, active: true, mode, last: serde_json::to_value(&action).ok(), reason: None });
    out
}

async fn ask(conv: &str, first: bool, action: &Action, app: &str) -> String {
    let id = { use rand::Rng; format!("a{:x}", rand::thread_rng().gen::<u64>()) };
    let (tx, rx) = tokio::sync::oneshot::channel();
    desk().asks.lock().unwrap().insert(id.clone(), tx);
    if let Some(h) = desk().app.get() { overlay::place_pill(h, true); }
    emit("desk-ask", json!({"id": id, "conv": conv, "first": first, "action": action, "app": app}));
    let r = tokio::time::timeout(Duration::from_secs(90), rx).await;
    desk().asks.lock().unwrap().remove(&id);
    emit("desk-ask-done", json!({"id": id}));
    if let Some(h) = desk().app.get() { overlay::place_pill(h, false); }
    match r { Ok(Ok(a)) => a, Ok(Err(_)) => "stopped".into(), Err(_) => "deny".into() }
}

/// 0.3.38: the frame and the corner indicator only while actions execute (a burst keeps them up;
/// they go 1.5 s after the last one). The main window's chip pulses meanwhile (desk-exec).
static EXEC_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn exec_begin(conv: &str) {
    EXEC_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(a) = desk().app.get() { guide::follow(a, true, &overlay::lang()); let h = a.clone(); let _ = a.run_on_main_thread(move || overlay::exec(&h, true)); }
    emit("desk-exec", json!({"conv": conv, "on": true}));
}
fn exec_end(conv: &str) {
    let g = EXEC_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let conv = conv.to_string();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if EXEC_GEN.load(std::sync::atomic::Ordering::SeqCst) != g { return; }
        if let Some(a) = desk().app.get() { guide::follow(a, false, ""); let h = a.clone(); let _ = a.run_on_main_thread(move || overlay::exec(&h, false)); }
        emit("desk-exec", json!({"conv": conv, "on": false}));
        // 0.3.38: the window comes back only when Claude has really finished (no action for 12 s);
        // Claude's own thinking between two steps takes seconds, and coming back each time would
        // flicker and pull the focus away from the app it just opened. Esc / 停止 / off bring it back at once.
        let rest = if backend::fake_on() { 0 } else { 10_500 };
        if rest > 0 { tokio::time::sleep(Duration::from_millis(rest)).await; }
        if EXEC_GEN.load(std::sync::atomic::Ordering::SeqCst) != g { return; }
        back();
    });
}

async fn run(conv: &str, action: Action) -> mcp::Out {
    if let Action::Wait { ms } = action { tokio::time::sleep(Duration::from_millis(ms)).await; return mcp::Out::Text("ok".into()); }
    exec_begin(conv);
    // 0.3.39: the agent cursor glides to the target first, so the click lands where it arrived.
    let a2 = action.clone();
    let (pt, app_name) = tokio::task::spawn_blocking(move || {
        let Some(b) = backend::get() else { return (None, String::new()) };
        let pt = match &a2 {
            Action::Click { x, y, .. } | Action::Move { x, y } | Action::Scroll { x, y, .. } => b.screen().ok().map(|(sw, sh)| { let (ow, oh) = policy::shot_size(sw, sh); (policy::to_input(*x, ow, sw), policy::to_input(*y, oh, sh)) }),
            _ => None,
        };
        let f = b.front();
        (pt, if policy::blocked(&f.app, &f.title).is_some() { String::new() } else { f.app })
    }).await.unwrap_or((None, String::new()));
    if let Some(a) = desk().app.get() { guide::before(a, &action, pt, &app_name, &overlay::lang()).await; }
    guide::acting(true, None);
    let out = run_action(conv, action).await;
    guide::acting(false, pt);
    exec_end(conv);
    out
}

/// 0.3.39 「点击即可接管」 on the window bar.
#[tauri::command]
pub fn desk_take(app: AppHandle) { guide::set_taken(&app, true, "bar"); }
/// 「继续」: Claude may act again.
#[tauri::command]
pub fn desk_resume(app: AppHandle) { guide::set_taken(&app, false, "resume"); }
/// 「结束」: 本机操作 off for every conversation (like 停止).
#[tauri::command]
pub async fn desk_end(app: AppHandle) -> CmdResult<()> {
    guide::set_taken(&app, false, "end");
    tauri::async_runtime::spawn(async { tokio::time::sleep(Duration::from_millis(50)).await; stop_all("stop").await; });
    Ok(())
}

async fn run_action(conv: &str, action: Action) -> mcp::Out {
    if matches!(&action, Action::Key { keys } if keys.ends_with("esc") || keys.ends_with("escape")) {
        if let Some(c) = desk().convs.lock().unwrap().get_mut(conv) { c.last_esc_sent = Some(Instant::now()); }
    }
    // Each display's usable area (menu bar / Dock / taskbar excluded) in input units, for maximize.
    let areas: Vec<backend::Area> = desk().app.get().and_then(|a| a.available_monitors().ok()).unwrap_or_default().iter().map(|m| {
        let (s, r) = (m.scale_factor().max(0.5), m.work_area());
        if cfg!(target_os = "macos") { ((r.position.x as f64 / s) as i32, (r.position.y as f64 / s) as i32, (r.size.width as f64 / s) as i32, (r.size.height as f64 / s) as i32) }
        else { (r.position.x, r.position.y, r.size.width as i32, r.size.height as i32) }
    }).collect();
    let r = tokio::task::spawn_blocking(move || -> Result<mcp::Out, String> {
        let b = backend::get().ok_or("unsupported")?;
        // Did the input change anything on screen? (a coarse picture before and ~150 ms after)
        let verify = |b: &dyn backend::Backend, before: Option<Vec<u8>>| -> String {
            let Some(before) = before else { return "ok".into() };
            std::thread::sleep(Duration::from_millis(150));
            match b.signature() {
                Some(after) if backend::changed(&before, &after) => "ok (the screen changed)".into(),
                Some(_) => "ok, but no visible change on screen yet; take a screenshot before retrying".into(),
                None => "ok".into(),
            }
        };
        // What is in front after an app / window / page action (titles of blocked apps hidden).
        let in_front = |b: &dyn backend::Backend, text: String| -> String {
            std::thread::sleep(Duration::from_millis(400));
            let f = b.front();
            let t = if policy::blocked(&f.app, &f.title).is_some() || f.title.is_empty() { String::new() } else { format!(" - \"{}\"", f.title) };
            format!("{text}. In front now: {}{t}", if f.app.is_empty() { "-" } else { &f.app })
        };
        let (sw, sh) = b.screen()?;
        let (ow, oh) = policy::shot_size(sw, sh);
        let m = |x: i32, y: i32| (policy::to_input(x, ow, sw), policy::to_input(y, oh, sh));
        match action {
            Action::Screenshot => {
                let cap = b.capture()?;
                let (ow, oh) = policy::shot_size(cap.input_w, cap.input_h);
                let png = backend::encode(&cap, ow, oh)?;
                use base64::Engine;
                Ok(mcp::Out::Image { png_b64: base64::engine::general_purpose::STANDARD.encode(png), note: format!("screenshot {ow}x{oh}") })
            }
            Action::Click { x, y, button, double } => { let (x, y) = m(x, y); let s = b.signature(); b.click(x, y, &button, double)?; Ok(mcp::Out::Text(verify(&*b, s))) }
            Action::Move { x, y } => { let (x, y) = m(x, y); b.move_to(x, y)?; Ok(mcp::Out::Text("ok".into())) }
            Action::Type { text, .. } => { let s = b.signature(); b.type_text(&text)?; Ok(mcp::Out::Text(verify(&*b, s))) }
            Action::Key { keys } => { let s = b.signature(); b.key(&keys)?; Ok(mcp::Out::Text(verify(&*b, s))) }
            Action::Scroll { x, y, dx, dy } => { let (x, y) = m(x, y); b.scroll(x, y, dx, dy)?; Ok(mcp::Out::Text("ok".into())) }
            Action::Wait { .. } => Ok(mcp::Out::Text("ok".into())),
            Action::ListApps => {
                let mut w = b.list_apps()?;
                apps::annotate(&mut w, &|br| if backend::fake_on() { backend::fake_profiles(br) } else { apps::profiles_on_disk(br) });
                let note = if b.perms().screen == Some(false) { "Window titles are hidden until Screen Recording is allowed." } else { "" };
                Ok(mcp::Out::Text(apps::summary(&w, &|br| if backend::fake_on() { backend::fake_profiles(br) } else { apps::profiles_on_disk(br) }, note)))
            }
            Action::FocusApp { app, title } => { let t = b.focus_app(&app, &title)?; Ok(mcp::Out::Text(in_front(&*b, t))) }
            Action::OpenUrl { url, browser, profile } => { let t = b.open_url(&url, &browser, &profile)?; Ok(mcp::Out::Text(in_front(&*b, t))) }
            Action::OpenApp { app } => { let t = b.open_app(&app)?; Ok(mcp::Out::Text(in_front(&*b, t))) }
            Action::Window { action, app, title } => { let t = b.window(&action, &app, &title, &areas)?; Ok(mcp::Out::Text(in_front(&*b, t))) }
        }
    }).await;
    match r { Ok(Ok(o)) => o, Ok(Err(e)) => mcp::Out::Error(format!("failed: {e}")), Err(_) => mcp::Out::Error("failed".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attached_config_is_stable_and_quote_free() {
        let (sock, cfg) = paths("/run/user/1000/ow-desk", "s_0123abc");
        assert_eq!(cfg, "/run/user/1000/ow-desk/s_0123abc.json");
        assert!(valid_config(&cfg));
        let j = config_json("/run/user/1000/ow-desk", &sock);
        assert!(!j.contains('\'') && j.contains("s_0123abc.sock") && j.contains("shim.py"));
        assert!(!valid_conv("a;b") && !valid_conv("") && valid_conv("s-1_x"));
        let shim = mcp::shim();
        assert!(shim.contains("\"screenshot\"") && shim.contains(mcp::OFF) && !shim.contains("__TOOLS__"));
        assert!(shim.contains("\"open_url\"") && !mcp::tools().to_string().contains("\'\'\'") && !mcp::INSTRUCTIONS.contains('"'), "the tool list and the instructions fit the shim's strings");
    }

    #[test]
    fn missing_permissions_are_explicit_errors() {
        let none = backend::Perms { screen: Some(true), accessibility: Some(false) };
        let click = policy::parse("click", &json!({"x": 1, "y": 1})).unwrap();
        assert_eq!(missing_perm(&click, none).map(|m| m.0), Some("accessibility"));
        assert!(NO_AX.starts_with("accessibility_not_granted:"));
        assert_eq!(missing_perm(&Action::Screenshot, none), None, "a screenshot needs Screen Recording only");
        assert_eq!(missing_perm(&Action::Screenshot, backend::Perms { screen: Some(false), accessibility: Some(true) }).map(|m| m.0), Some("screen"));
        assert_eq!(missing_perm(&click, backend::Perms::default()), None, "Windows: nothing to grant");
        let open = policy::parse("open_url", &json!({"url": "https://www.amazon.com"})).unwrap();
        assert_eq!(missing_perm(&open, none), None, "opening a page needs no input permission");
    }

    #[test]
    fn config_paths_are_checked() {
        assert!(valid_config("/run/user/1000/ow-desk/0a1b2c.json"));
        assert!(!valid_config("/run/user/1000/ow-desk/../x.json"));
        assert!(!valid_config("/tmp/x.json"));
        assert!(!valid_config("/run/ow-desk/a b.json"));
        assert!(!valid_config("/run/ow-desk/a;b.json"));
    }
}
