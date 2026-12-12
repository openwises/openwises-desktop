//! 接入订阅 (0.3.18): sign the sharer's own Claude / Codex subscription into the node that
//! runs on THIS computer, through the node's owner API on the host loopback (node 1.0.15).
//! Tokens stay inside the node; this app only carries the authorize URL, the returned code
//! and the masked account summary. The owner key is created by the host script at
//! OW_OWNER_KEY_FILE and never shown or logged. The local machine's own Claude/Codex login
//! is never imported (shared refresh tokens would sign each other out).
use crate::state::{AppState, CmdError, CmdResult};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, State};

const DEFAULT_PORT: u16 = 18768;

/// Where the host script keeps the owner key for this app.
pub fn key_file(state: &AppState) -> PathBuf {
    state.data_dir.join("owner-api.key")
}

fn read_key(state: &AppState) -> Option<String> {
    let mut paths = vec![key_file(state)];
    if cfg!(target_os = "linux") {
        paths.push(PathBuf::from("/etc/openwises/owner-api.key"));
        if let Some(h) = dirs::home_dir() { paths.push(h.join(".openwises").join("owner-api.key")); }
    }
    paths.into_iter().find_map(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `OWOWNER port=N` from the host script (node_host.rs) is kept here.
pub fn remember_port(state: &AppState, port: u16) { let _ = std::fs::write(state.data_dir.join("owner-port"), port.to_string()); }
fn port(state: &AppState) -> u16 {
    std::fs::read_to_string(state.data_dir.join("owner-port")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(DEFAULT_PORT)
}

fn err(state: &AppState, code: &str) -> CmdError {
    let (zh, en) = match code {
        "no_key" => ("这台电脑上的节点还没有准备好（缺少本机管理密钥），请先「修复/更新」节点。", "The node on this computer is not ready yet (no local owner key). Run Repair / update first."),
        "unreachable" => ("连不上本机节点，请确认节点正在运行。", "Can't reach the node on this computer. Make sure it is running."),
        "expired" => ("授权已过期，请重新开始。", "The sign-in expired. Start again."),
        "invalid_code" => ("授权码不正确，请重新复制后粘贴。", "That code isn't valid. Copy it again and paste it."),
        "mismatch" => ("授权不匹配，请重新开始。", "The sign-in did not match. Start again."),
        "already_linked" => ("这个账号已经接入这个节点。", "This account is already connected to this node."),
        _ => ("操作没有完成，请重试。", "That did not finish. Try again."),
    };
    CmdError::text(code, &state.lang(), zh, en)
}

async fn call(state: &AppState, method: reqwest::Method, path: &str, body: Option<Value>, timeout: u64) -> CmdResult<Value> {
    let key = read_key(state).ok_or_else(|| err(state, "no_key"))?;
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(timeout)).build().map_err(|_| err(state, "unreachable"))?;
    let url = format!("http://127.0.0.1:{}/owner/v1/{path}", port(state));
    let mut rb = client.request(method, url).bearer_auth(key).header("Accept", "application/json");
    if let Some(b) = body { rb = rb.json(&b); }
    let r = rb.send().await.map_err(|_| err(state, "unreachable"))?;
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let code = v.get("error").and_then(|e| e.as_str()).unwrap_or("failed").to_string();
        return Err(err(state, &code));
    }
    Ok(v)
}

/// Accounts on the node (masked e-mail, tier, status, usage) and the node itself.
#[tauri::command]
pub async fn owner_upstream(state: State<'_, Arc<AppState>>) -> CmdResult<Value> {
    call(&state, reqwest::Method::GET, "upstream", None, 10).await
}

/// 登录并授权: opens the provider's page in the system browser. Codex (loopback): this app
/// listens on the host for the redirect and finishes by itself; Claude (code): the window
/// asks for the code (paste) and calls owner_auth_finish.
#[tauri::command]
pub async fn owner_auth_start(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, family: String, account: Option<String>) -> CmdResult<Value> {
    if family.is_empty() || family.len() > 32 || !family.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_') { return Err(err(&state, "failed")); }
    let mut body = serde_json::json!({ "family": family });
    if let Some(r) = account.filter(|r| !r.is_empty()) { body["ref"] = r.into(); }
    let v = call(&state, reqwest::Method::POST, "upstream/auth/start", Some(body), 15).await?;
    let url = v.get("authorize_url").and_then(|u| u.as_str()).unwrap_or("");
    if !url.starts_with("https://") { return Err(err(&state, "failed")); }
    let flow = v.get("flow").and_then(|f| f.as_str()).unwrap_or("").to_string();
    if v.get("mode").and_then(|m| m.as_str()) == Some("loopback") {
        let redirect = v.get("redirect").and_then(|r| r.as_str()).unwrap_or("").to_string();
        let expires = v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(600).min(900);
        let st = state.inner().clone();
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let res = match loopback_code(&redirect, expires).await {
                Some((code, cstate)) => call(&st, reqwest::Method::POST, "upstream/auth/finish", Some(serde_json::json!({ "flow": flow, "code": code, "state": cstate })), 20).await.map(|_| ()),
                None => Err(err(&st, "expired")),
            };
            let _ = app2.emit("owner-auth", match res { Ok(()) => serde_json::json!({ "ok": true }), Err(e) => serde_json::json!({ "ok": false, "message": e.message }) });
        });
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|_| CmdError::text("browser", &state.lang(), "无法打开浏览器。", "Could not open your browser."))?;
    Ok(serde_json::json!({ "flow": v.get("flow"), "mode": v.get("mode") }))
}

/// Waits for the provider's redirect on the host loopback (e.g. http://localhost:1455/auth/callback).
async fn loopback_code(redirect: &str, wait_secs: u64) -> Option<(String, String)> {
    let u = url::Url::parse(redirect).ok()?;
    if !matches!(u.host_str(), Some("localhost") | Some("127.0.0.1")) { return None; }
    let port = u.port()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.ok()?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_secs);
    loop {
        let (mut sock, _) = tokio::time::timeout_at(deadline, listener.accept()).await.ok()?.ok()?;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(10), sock.read(&mut buf)).await.ok()?.ok()?;
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("").to_string();
        let full = url::Url::parse(&format!("http://localhost{target}")).ok()?;
        let q: std::collections::HashMap<String, String> = full.query_pairs().into_owned().collect();
        let page = "<!doctype html><meta charset=utf-8><title>OpenWises</title><p style=\"font:16px system-ui;margin:3em\">已完成，可以回到 OpenWises 桌面端。 / Done. You can go back to OpenWises Desktop.</p>";
        let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes()).await;
        if full.path() != u.path() { continue; }
        if let (Some(c), Some(s)) = (q.get("code"), q.get("state")) { return Some((c.clone(), s.clone())); }
        if q.contains_key("error") { return None; }
    }
}

/// Claude (code mode): the code from the provider's page, as pasted ("code#state" or "code").
#[tauri::command]
pub async fn owner_auth_finish(state: State<'_, Arc<AppState>>, flow: String, code: String) -> CmdResult<Value> {
    let raw = code.trim();
    let (c, s) = raw.split_once('#').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((raw.to_string(), String::new()));
    if c.is_empty() || c.len() > 4096 { return Err(err(&state, "invalid_code")); }
    call(&state, reqwest::Method::POST, "upstream/auth/finish", Some(serde_json::json!({ "flow": flow, "code": c, "state": s })), 20).await
}

#[tauri::command]
pub async fn owner_auth_cancel(state: State<'_, Arc<AppState>>, flow: String) -> CmdResult<()> {
    call(&state, reqwest::Method::POST, "upstream/auth/cancel", Some(serde_json::json!({ "flow": flow })), 10).await.map(|_| ())
}

#[tauri::command]
pub async fn owner_remove(state: State<'_, Arc<AppState>>, account: String) -> CmdResult<()> {
    if account.is_empty() || !account.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') { return Err(err(&state, "failed")); }
    call(&state, reqwest::Method::DELETE, &format!("upstream/{account}"), None, 10).await.map(|_| ())
}

/// Changes since `since` (long poll, ≤ 25 s): tier, status, accounts added or removed.
#[tauri::command]
pub async fn owner_events(state: State<'_, Arc<AppState>>, since: i64) -> CmdResult<Value> {
    call(&state, reqwest::Method::GET, &format!("upstream/events?since={}", since.max(0)), None, 30).await
}

/// 本机管理页 (0.3.19): the node's own admin page on this computer, when the host script
/// reported its port (the node runs here). None otherwise.
/// Opens 本机管理页 (node 1.0.16): a one-time session URL from the owner API
/// (POST /owner/v1/session with the key; the key never goes into the URL), opened in the
/// browser in the app language. Only that loopback URL is opened.
#[tauri::command]
pub async fn owner_open_local(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let v = call(&state, reqwest::Method::POST, "session", Some(serde_json::json!({})), 10).await?;
    let url = v.get("url").and_then(|u| u.as_str()).unwrap_or("").to_string();
    let prefix = format!("http://127.0.0.1:{}/owner/", port(&state));
    if !url.starts_with(&prefix) { return Err(err(&state, "failed")); }
    let lang = state.lang();
    let url = format!("{url}&lang={}", if lang.chars().all(|c| c.is_ascii_lowercase()) { lang.as_str() } else { "en" });
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|_| err(&state, "failed"))
}

#[tauri::command]
pub fn owner_local_url(state: tauri::State<'_, std::sync::Arc<crate::state::AppState>>) -> Option<String> {
    std::fs::read_to_string(state.data_dir.join("owner-port")).ok().and_then(|s| s.trim().parse::<u16>().ok()).filter(|p| *p >= 1024).map(|p| format!("http://127.0.0.1:{p}/"))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn loopback_takes_code_and_state_from_the_redirect_only() {
        let t = tokio::spawn(super::loopback_code("http://localhost:18779/auth/callback", 10));
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let get = |p: &str| { let p = p.to_string(); async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", 18779)).await.unwrap();
            s.write_all(format!("GET {p} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes()).await.unwrap();
            let mut b = Vec::new(); let _ = s.read_to_end(&mut b).await; String::from_utf8_lossy(&b).to_string()
        } };
        assert!(get("/favicon.ico").await.contains("200 OK"));
        get("/auth/callback?code=abc&state=xyz").await;
        assert_eq!(t.await.unwrap(), Some(("abc".to_string(), "xyz".to_string())));
    }

    #[tokio::test]
    async fn loopback_refuses_non_local_redirects() {
        assert_eq!(super::loopback_code("https://example.com/cb", 1).await, None);
    }
}
