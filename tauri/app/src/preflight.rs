//! Preflight: checks the local environment before connecting (after an update,
//! at start, before each connect) and repairs what it can. Results are cached
//! per app version; a check that passed is skipped next time.
use crate::state::{AppState, CmdResult};
use crate::workspace::applog;
use ow_core::ssh;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Check {
    pub id: String,
    /// ok | repaired | skipped | warn | failed
    pub status: String,
    pub detail: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    version: String,
    checks: Vec<Check>,
}

fn c(id: &str, status: &str, detail: impl Into<String>) -> Check {
    Check { id: id.into(), status: status.into(), detail: detail.into() }
}

fn cache_path(state: &AppState) -> std::path::PathBuf { state.data_dir.join("preflight.json") }

fn load(state: &AppState) -> Cache {
    std::fs::read_to_string(cache_path(state)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn ssh_version() -> Result<String, String> {
    let bin = ssh::find_tool("ssh").ok_or_else(|| "ssh not found".to_string())?;
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("-V").env_clear().envs(ssh::child_env());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let out = cmd.output().map_err(|e| format!("cannot run {}: {e}", bin.display()))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    let v = text.lines().find(|l| l.contains("OpenSSH")).unwrap_or("").trim().to_string();
    if v.is_empty() { return Err(format!("{} -V gave no version (exit {:?})", bin.display(), out.status.code())); }
    Ok(format!("{v} ({})", bin.display()))
}

#[cfg(unix)]
fn free_bytes(p: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}
#[cfg(not(unix))]
fn free_bytes(_p: &std::path::Path) -> Option<u64> { None }

/// Runs every check. `force` ignores the cache (一键诊断).
pub async fn run(state: &AppState, force: bool) -> Vec<Check> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    let cached = load(state);
    let fresh_install = cached.version != version;
    let passed = |id: &str| !force && !fresh_install && cached.checks.iter().any(|k| k.id == id && (k.status == "ok" || k.status == "repaired"));
    let mut out: Vec<Check> = Vec::new();

    // App data / log folder writable.
    if passed("dirs") { out.push(c("dirs", "skipped", "")); } else {
        let probe = state.data_dir.join(".write-test");
        let ok = std::fs::create_dir_all(&state.data_dir).is_ok() && std::fs::write(&probe, b"ok").is_ok();
        let _ = std::fs::remove_file(&probe);
        out.push(if ok { c("dirs", "ok", state.data_dir.display().to_string()) } else { c("dirs", "failed", format!("cannot write {}", state.data_dir.display())) });
    }
    // Free disk space.
    match free_bytes(&state.data_dir) {
        Some(b) if b < 200 * 1024 * 1024 => out.push(c("disk", "warn", format!("{} MB free", b / 1024 / 1024))),
        Some(b) => out.push(c("disk", "ok", format!("{} GB free", b / 1024 / 1024 / 1024))),
        None => out.push(c("disk", "skipped", "")),
    }
    // OS.
    out.push(c("os", "ok", format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)));
    // Windows session variables Win32-OpenSSH needs.
    #[cfg(windows)]
    {
        let missing: Vec<&str> = ["USERNAME", "USERPROFILE", "SystemRoot", "ProgramData", "APPDATA", "LOCALAPPDATA"].into_iter().filter(|k| std::env::var(k).is_err()).collect();
        out.push(if missing.is_empty() { c("env", "ok", "") } else { c("env", "warn", format!("missing: {}", missing.join(", "))) });
    }
    // System OpenSSH client (used for the session; a missing one is reported with a fix).
    if passed("ssh") { out.push(c("ssh", "skipped", "")); } else {
        // The built-in client needs no system ssh; it is reported, never required.
        out.push(if crate::nssh::using_native() { c("ssh", "ok", match ssh_version() { Ok(v) => format!("built-in client (system: {v})"), Err(_) => "built-in client".into() }) }
            else { match ssh_version() { Ok(v) => c("ssh", "ok", v), Err(e) => c("ssh", "failed", e) } });
    }
    // Connection key: present and readable; made (and ACL fixed) when missing.
    let key = ssh::new_key_path(&crate::workspace::home());
    let pubf = std::path::PathBuf::from(format!("{}.pub", key.to_string_lossy()));
    let readable = key.exists() && std::fs::read_to_string(&pubf).ok().and_then(|t| ssh::parse_key_line(t.lines().next().unwrap_or(""))).is_some();
    if readable && passed("key") { out.push(c("key", "skipped", "")); } else if readable {
        out.push(c("key", "ok", key.display().to_string()));
    } else {
        match crate::workspace::ensure_key_pub(state).await {
            Ok(k) => out.push(c("key", "repaired", format!("new key {}", k.file))),
            Err(e) => out.push(c("key", "failed", e.message)),
        }
    }
    // Clock: compare with the centre (TLS and signatures need a close clock).
    let centre = state.centre.clone();
    let clock = async move {
        let client = crate::tunnel::http_builder().timeout(Duration::from_secs(8)).build().ok()?;
        let r = client.head(centre.as_str()).send().await.ok()?;
        let date = r.headers().get("date")?.to_str().ok()?.to_string();
        let t = httpdate_secs(&date)?;
        Some(t - ow_core::now_secs())
    }.await;
    match clock {
        Some(d) if d.abs() > 120 => out.push(c("clock", "warn", format!("this computer's clock is {} s {}", d.abs(), if d > 0 { "behind" } else { "ahead" }))),
        Some(d) => out.push(c("clock", "ok", format!("{d:+} s"))),
        None => out.push(c("clock", "skipped", "centre not reachable")),
    }
    // Proxy software / system proxy (the working route is remembered by the channel).
    // 0.3.35: the port is tested; a proxy app that is not running is never routed through.
    let local = crate::tunnel::local_proxies().await;
    let sys = crate::tunnel::system_proxy();
    let sys_live = match &sys { Some(p) => crate::tunnel::proxy_alive(p).await, None => false };
    let dead = crate::tunnel::dead_proxies();
    let zh = state.lang() == "zh";
    let down = |a: &str| if zh { format!("本机代理软件没有运行（{a}），已改用直连") } else { format!("local proxy software is not running ({a}); direct is used") };
    out.push(c("proxy", "ok", match (sys, sys_live, local.is_empty()) {
        (Some(p), true, _) => format!("system proxy {p}"),
        (Some(p), false, _) => down(&crate::tunnel::proxy_addr(&p)),
        (None, _, false) => format!("local proxy software: {}", local.join(", ")),
        (None, _, true) if !dead.is_empty() => down(&dead.join(", ")),
        (None, _, true) => "none".into(),
    }));
    // After an update: the version marker moves forward; settings stay in place.
    out.push(c("update", if fresh_install && !cached.version.is_empty() { "repaired" } else { "ok" },
        if fresh_install && !cached.version.is_empty() { format!("updated from {} to {version}", cached.version) } else { version.clone() }));

    let cache = Cache { version, checks: out.clone() };
    let _ = std::fs::write(cache_path(state), serde_json::to_string_pretty(&cache).unwrap_or_default());
    let summary: Vec<String> = out.iter().map(|k| format!("{}={}", k.id, k.status)).collect();
    applog(state, &format!("preflight: {}", summary.join(" ")));
    out
}

/// "Sun, 06 Nov 1994 08:49:37 GMT" -> unix seconds.
fn httpdate_secs(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 5 { return None; }
    let day: i64 = p[1].parse().ok()?;
    let mon = ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"].iter().position(|m| *m == p[2])? as i64 + 1;
    let year: i64 = p[3].parse().ok()?;
    let hms: Vec<i64> = p[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if hms.len() != 3 { return None; }
    // days from civil (Howard Hinnant)
    let (y, m) = if mon <= 2 { (year - 1, mon + 9) } else { (year, mon - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hms[0] * 3600 + hms[1] * 60 + hms[2])
}

/// 0.3.35: the reason shown on the offline banner: "proxy" (the proxy set on this computer is not
/// running), "maintenance" (the centre's edge answers 502/503/504/52x), "network" (no answer),
/// "" when the centre answers normally.
#[tauri::command]
pub async fn centre_reason(state: State<'_, Arc<AppState>>) -> CmdResult<String> {
    if let Some(p) = crate::tunnel::system_proxy() {
        if !crate::tunnel::proxy_alive(&p).await { return Ok("proxy".into()); }
    }
    let r = state.http.get(state.centre.clone()).timeout(Duration::from_secs(8)).send().await;
    Ok(match r {
        Ok(resp) if matches!(resp.status().as_u16(), 502..=504 | 520..=530) => "maintenance",
        Ok(_) => "",
        Err(_) => "network",
    }.into())
}

#[tauri::command]
pub async fn preflight_run(state: State<'_, Arc<AppState>>, force: Option<bool>) -> CmdResult<Vec<Check>> {
    Ok(run(&state, force.unwrap_or(false)).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn http_date_parses() {
        assert_eq!(httpdate_secs("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(httpdate_secs("Sat, 21 Nov 2026 04:00:00 GMT"), Some(1795233600));
    }
    #[tokio::test]
    async fn checks_run_then_passed_ones_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let state = AppState::new(d.path().join("app"), "en".into());
        let first = run(&state, false).await;
        assert!(first.iter().any(|k| k.id == "dirs" && k.status == "ok"));
        let second = run(&state, false).await;
        assert_eq!(second.iter().find(|k| k.id == "dirs").unwrap().status, "skipped", "a check that passed is not repeated");
        let forced = run(&state, true).await;
        assert_eq!(forced.iter().find(|k| k.id == "dirs").unwrap().status, "ok");
    }
}
