//! 0.3.43 installed-clients telemetry: once a day (and at start) the app tells the centre which
//! version runs on which platform (POST /api/desktop/v1/clients/ping). Signed in or not; never
//! chats, files or secrets. A random install_id is sent only while diagnostics are on (Settings);
//! turning diagnostics off deletes it, so a later id cannot be linked to the old one.
use crate::services::AppState;
use std::sync::Arc;
use std::time::Duration;

const PATH: &str = "/api/desktop/v1/clients/ping";
const EVERY: Duration = Duration::from_secs(24 * 3600);

pub fn install_id(state: &AppState, diag: bool) -> Option<String> {
    let f = state.data_dir.join("install_id");
    if !diag { let _ = std::fs::remove_file(&f); return None; }
    if let Some(v) = std::fs::read_to_string(&f).ok().map(|s| s.trim().to_string()).filter(|s| uuid::Uuid::parse_str(s).is_ok()) { return Some(v); }
    let v = uuid::Uuid::new_v4().to_string();
    std::fs::write(&f, &v).ok()?;
    Some(v)
}

pub fn body(state: &AppState) -> serde_json::Value {
    let diag = crate::workspace::diagnostics_enabled(state);
    // Centre contract (go-centre-86, docs/desktop-api.md): exactly these fields; 204 on success.
    let mut b = serde_json::json!({
        "app_version": env!("CARGO_PKG_VERSION"),
        "channel": "stable",
        "os": std::env::consts::OS,
        "os_version": os_version(),
        "arch": std::env::consts::ARCH,
    });
    if let Some(id) = install_id(state, diag) { b["install_id"] = serde_json::Value::String(id); }
    b
}

/// The OS release ("15.1", "10.0.26100", "24.04"); empty when unknown.
pub fn os_version() -> String {
    let run = |c: &str, a: &[&str]| std::process::Command::new(c).args(a).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let v = if cfg!(target_os = "macos") { run("/usr/bin/sw_vers", &["-productVersion"]) }
        else if cfg!(windows) { let s = run("cmd", &["/C", "ver"]); s.rsplit(' ').next().unwrap_or("").trim_end_matches(']').to_string() }
        else { std::fs::read_to_string("/etc/os-release").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("VERSION_ID=").map(|v| v.trim_matches('"').to_string()))).unwrap_or_default() };
    v.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').take(32).collect()
}

async fn ping(state: &Arc<AppState>) {
    let Ok(url) = state.centre.join(PATH) else { return };
    let b = body(state);
    let tok = crate::auth::with_api(state, |t| async move { Ok(t) }).await.ok();
    let mut rb = state.http.post(url).header("Accept", "application/json").json(&b).timeout(Duration::from_secs(15));
    if let Some(t) = tok { rb = rb.bearer_auth(t); }
    let code = rb.send().await.map(|r| r.status().as_u16()).unwrap_or(0);
    if cfg!(debug_assertions) { eprintln!("clients-ping {code} id={}", b.get("install_id").is_some()); }
}

pub fn start(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let first = if cfg!(debug_assertions) { std::env::var("OPENWISES_E2E_PING_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(20) } else { 20 };
        tokio::time::sleep(Duration::from_secs(first)).await;
        loop { ping(&state).await; tokio::time::sleep(EVERY).await; }
    });
}
