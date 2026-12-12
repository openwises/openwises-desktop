//! 0.3.43: ports of a seat brought to this computer.
//! - Auto web auth: a sign-in URL printed in a seat opens in the local browser; when its redirect goes to
//!   localhost:<port>, that same port here is forwarded to the seat for 10 minutes. After the browser's
//!   callback went through, the window comes to the front and says 「已完成授权」 (event `seat-auth-done`).
//! - Web preview: an app the seat serves on localhost:<port> opens in a preview window.
//! Each forward: `ssh -N -L 127.0.0.1:<inner>:127.0.0.1:<port>` plus our own listener on the visible
//! port that relays to <inner> (so we know when a callback request has completed).
use crate::services::{AppState, CmdError, CmdResult};
use crate::workspace::ssh_path_text;
use ow_core::ssh::{self, SshFiles};
use serde::Serialize;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager, State};
use tokio::net::{TcpListener, TcpStream};

struct Fwd { _child: tokio::process::Child, task: tokio::task::JoinHandle<()>, local: u16 }
static FWDS: Mutex<Option<HashMap<(String, u16), Fwd>>> = Mutex::new(None);

const AUTH_TTL: Duration = Duration::from_secs(600);

fn err(lang: &str) -> CmdError { CmdError::text("forward", lang, "无法把这个端口转到本机。", "Could not bring this port to your computer.") }

/// The localhost port a sign-in URL redirects to (redirect_uri / redirect_url / callback), if any.
pub fn callback_port(url: &url::Url) -> Option<u16> {
    for (k, v) in url.query_pairs() {
        let k = k.to_ascii_lowercase();
        if !(k == "redirect_uri" || k == "redirect_url" || k == "callback" || k == "callback_url") { continue; }
        let Ok(r) = url::Url::parse(&v) else { continue };
        let h = r.host_str().unwrap_or("");
        if r.scheme() == "http" && (h == "localhost" || h == "127.0.0.1") { return r.port(); }
    }
    None
}

/// A sign-in address worth opening: https (http only for localhost), no credentials, short.
pub fn auth_url_ok(u: &url::Url) -> bool {
    let h = u.host_str().unwrap_or("");
    (u.scheme() == "https" || (u.scheme() == "http" && (h == "localhost" || h == "127.0.0.1")))
        && u.username().is_empty() && u.password().is_none() && u.as_str().len() <= 4000
}

async fn spawn_forward(state: &AppState, sub_id: &str, port: u16) -> CmdResult<(tokio::process::Child, u16)> {
    let lang = state.lang();
    let conn = state.conn(sub_id)?;
    let inner = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|_| err(&lang))?;
    let (bin, pre) = crate::nssh::ssh_cmd().ok_or_else(|| err(&lang))?;
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let args = ssh::forward_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, inner, "127.0.0.1", port).map_err(|_| err(&lang))?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(&pre).args(&args).env_clear().envs(ssh::child_env()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    { cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.spawn().map_err(|_| err(&lang))?;
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", inner)).await.is_ok() { return Ok((child, inner)); }
        if let Ok(Some(_)) = child.try_wait() { break; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.kill().await;
    Err(err(&lang))
}

/// Relays every connection on `l` to `inner`; `done` runs after the first connection that carried data closes.
fn relay(l: TcpListener, inner: u16, done: Option<Box<dyn Fn() + Send + Sync>>) -> tokio::task::JoinHandle<()> {
    let done = Arc::new(done);
    tokio::spawn(async move {
        loop {
            let Ok((mut a, _)) = l.accept().await else { break };
            let done = done.clone();
            tokio::spawn(async move {
                let Ok(mut b) = TcpStream::connect(("127.0.0.1", inner)).await else { return };
                if let Ok((up, down)) = tokio::io::copy_bidirectional(&mut a, &mut b).await {
                    if up > 0 && down > 0 { if let Some(f) = done.as_ref() { f(); } }
                }
            });
        }
    })
}

fn close(sub_id: &str, port: u16) {
    if let Some(f) = FWDS.lock().unwrap().as_mut().and_then(|m| m.remove(&(sub_id.to_string(), port))) { f.task.abort(); }
}

/// Starts (or reuses) a forward of the seat's localhost:`port`. `same` = listen on the same port here.
async fn forward(app: &tauri::AppHandle, state: &AppState, sub_id: &str, port: u16, same: bool, auth: bool) -> CmdResult<u16> {
    let lang = state.lang();
    if port < 1024 { return Err(err(&lang)); }
    if let Some(f) = FWDS.lock().unwrap().as_ref().and_then(|m| m.get(&(sub_id.to_string(), port))) { if !f.task.is_finished() { return Ok(f.local); } }
    close(sub_id, port);
    // e2e: the seat is this same host, so the "same" port is shifted (debug builds only).
    let shift: u16 = if cfg!(debug_assertions) { std::env::var("OPENWISES_E2E_PORT_SHIFT").ok().and_then(|v| v.parse().ok()).unwrap_or(0) } else { 0 };
    let l = TcpListener::bind(("127.0.0.1", if same { port.saturating_add(shift) } else { 0 })).await.map_err(|_| CmdError::text("port_busy", &lang, "本机这个端口已被占用，请关闭占用它的程序后重试。", "That port is already in use on this computer; close the program using it and try again."))?;
    let local = l.local_addr().map(|a| a.port()).map_err(|_| err(&lang))?;
    let (child, inner) = spawn_forward(state, sub_id, port).await?;
    let done: Option<Box<dyn Fn() + Send + Sync>> = if auth {
        let app = app.clone(); let (s, p) = (sub_id.to_string(), port);
        Some(Box::new(move || {
            if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); let _ = w.set_focus(); }
            let _ = app.emit("seat-auth-done", serde_json::json!({ "subId": s, "port": p }));
        }))
    } else { None };
    let task = relay(l, inner, done);
    FWDS.lock().unwrap().get_or_insert_with(HashMap::new).insert((sub_id.to_string(), port), Fwd { _child: child, task, local });
    if auth {
        let s = sub_id.to_string();
        tokio::spawn(async move { tokio::time::sleep(AUTH_TTL).await; close(&s, port); });
    }
    Ok(local)
}

#[derive(Serialize)]
pub struct AuthOpened { pub opened: bool, pub port: Option<u16> }

/// Opens a sign-in URL printed in a seat in the local browser (forwarding its localhost callback first).
#[tauri::command]
pub async fn seat_auth_open(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, url: String) -> CmdResult<AuthOpened> {
    let lang = state.lang();
    let u = url::Url::parse(&url).map_err(|_| err(&lang))?;
    if !auth_url_ok(&u) { return Err(CmdError::text("link", &lang, "这个链接不能自动打开。", "This link cannot be opened automatically.")); }
    let port = callback_port(&u);
    if let Some(p) = port { forward(&app, &state, &sub_id, p, true, true).await?; }
    if cfg!(debug_assertions) && std::env::var("OPENWISES_E2E_NO_BROWSER").is_ok() {
        eprintln!("ui: seat_auth_open port={}", port.map(|p| p.to_string()).unwrap_or_else(|| "-".into()));
    } else {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url(u.as_str(), None::<&str>).map_err(|_| CmdError::text("browser", &lang, "无法打开浏览器。", "Could not open your browser."))?;
    }
    Ok(AuthOpened { opened: true, port })
}

/// Opens an app the seat serves on localhost:`port` in a preview window.
#[tauri::command]
pub async fn seat_preview(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, port: u16, path: Option<String>) -> CmdResult<u16> {
    let lang = state.lang();
    let local = forward(&app, &state, &sub_id, port, false, false).await?;
    let path = path.filter(|p| p.starts_with('/') && p.len() < 500 && !p.contains("//")).unwrap_or_else(|| "/".into());
    let u: url::Url = format!("http://127.0.0.1:{local}{path}").parse().map_err(|_| err(&lang))?;
    let label = format!("preview-{local}");
    if let Some(w) = app.get_webview_window(&label) { let _ = w.navigate(u); let _ = w.set_focus(); return Ok(local); }
    // No capability names this window: the page gets no app commands.
    tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::External(u))
        .title(format!("OpenWises · localhost:{port}")).inner_size(1100.0, 760.0).build().map_err(|_| err(&lang))?;
    Ok(local)
}

/// Stops the preview forward of `port` (its window was closed).
#[tauri::command]
pub fn seat_preview_close(sub_id: String, port: u16) { close(&sub_id, port); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_and_url_rules() {
        let u: url::Url = "https://auth.openai.com/oauth/authorize?client_id=x&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback".parse().unwrap();
        assert_eq!(callback_port(&u), Some(1455));
        assert!(auth_url_ok(&u));
        let c: url::Url = "https://claude.ai/oauth/authorize?redirect_uri=https%3A%2F%2Fconsole.anthropic.com%2Foauth%2Fcode%2Fcallback".parse().unwrap();
        assert_eq!(callback_port(&c), None);
        assert!(!auth_url_ok(&"http://evil.example/login".parse().unwrap()));
        assert!(!auth_url_ok(&"https://user:pw@x.example/login".parse().unwrap()));
        assert!(!auth_url_ok(&"file:///etc/passwd".parse().unwrap()));
    }
}
