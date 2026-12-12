//! 0.3.68: local agent mode (「本机运行（不传文件）」, Kris 12-11).
//! The agent CLI (Claude Code first) runs on this computer in the user's own folder; no file goes to
//! the node. Only its model calls use the seat: an `ssh -N -L` from 127.0.0.1:<random> here to the
//! seat's in-machine gateway (127.0.0.1:3427 there) over the seat's authenticated connection.
//! The seat key is read from the seat at each launch, held in memory and handed to the child only in
//! its own environment (ANTHROPIC_AUTH_TOKEN). Nothing is written to the user's ~/.claude or shell
//! profile: the agent gets its own config folder in the app's data dir (transcripts stay there; resume
//! works across restarts). The gateway enforces usage, limits and the model list exactly as for the seat.
//! Follow-up (node item): short-lived per-session gateway tokens instead of the seat key.
use crate::services::{AppState, CmdError, CmdResult};
use ow_chat::gateway;
use ow_core::ssh::{self, TermKind};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::State;
use zeroize::Zeroizing;

/// Oldest Claude Code accepted (session ids, --permission-mode, CLAUDE_CONFIG_DIR, ANTHROPIC_AUTH_TOKEN).
pub const MIN_VERSION: (u32, u32, u32) = (2, 0, 0);
const RELEASES: &str = "https://downloads.claude.ai/claude-code-releases";

fn lerr(lang: &str, code: &str) -> CmdError {
    let (zh, en) = match code {
        "local_agent_missing" => ("这台电脑上还没有 Claude Code。可以一键安装到 OpenWises 自己的文件夹（不改动系统）。", "Claude Code is not on this computer yet. It can be installed into OpenWises's own folder in one click (no system changes)."),
        "local_folder" => ("本机运行需要一个本机文件夹。", "Running on this computer needs a local folder."),
        "local_install" => ("安装没有完成，请检查网络后重试。", "The install did not finish. Check your network and try again."),
        "local_kind" => ("本机运行目前只支持 Claude。", "Running on this computer supports Claude only for now."),
        "gateway_env" => ("席位里没有找到节点网关的设置。请联系节点。", "The seat has no node gateway settings. Contact the node."),
        _ => ("无法通过席位连接节点网关。", "Could not reach the node gateway through your seat."),
    };
    CmdError::text(code, lang, zh, en)
}

// ------------------------------------------------------------------ finding the CLI

fn exe(name: &str) -> String { if cfg!(windows) { format!("{name}.exe") } else { name.to_string() } }

/// Where the one-click install puts the CLI (the app's own data dir; no system change).
pub fn app_bin(data_dir: &Path) -> PathBuf { data_dir.join("local-agent").join("bin").join(exe("claude")) }

/// The agent's own config folder (transcripts, settings): never the user's ~/.claude.
pub fn agent_home(data_dir: &Path) -> PathBuf { data_dir.join("local-agent").join("claude-home") }

/// "2.1.345 (Claude Code)" -> (2, 1, 345)
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let w = s.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let mut it = w.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

/// Candidates for the user's own `claude`: PATH, then the usual install places (a GUI app on macOS
/// starts with a short PATH).
fn user_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("PATH") { for d in std::env::split_paths(&p) { v.push(d.join(exe("claude"))); } }
    if let Some(h) = dirs::home_dir() {
        v.push(h.join(".local").join("bin").join(exe("claude")));
        v.push(h.join(".claude").join("local").join(exe("claude")));
        v.push(h.join(".npm-global").join("bin").join(exe("claude")));
        v.push(h.join(".bun").join("bin").join(exe("claude")));
    }
    if !cfg!(windows) { for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] { v.push(Path::new(d).join("claude")); } }
    v
}

async fn version_of(bin: &Path) -> Option<(u32, u32, u32)> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    { cmd.creation_flags(0x0800_0000); }
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output()).await.ok()?.ok()?;
    parse_version(&String::from_utf8_lossy(&out.stdout))
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Found { pub path: PathBuf, pub version: String, pub own: bool }

fn vtext(v: (u32, u32, u32)) -> String { format!("{}.{}.{}", v.0, v.1, v.2) }

/// The CLI to run: the user's own when new enough, else the app's copy.
pub async fn find(data_dir: &Path) -> Option<Found> {
    // e2e (debug builds only): a fake user CLI, or "none" = no user CLI (the app's copy still counts).
    let e2e = if cfg!(debug_assertions) { std::env::var("OPENWISES_E2E_LOCAL_CLAUDE").ok().filter(|p| !p.is_empty()) } else { None };
    if let Some(p) = e2e.as_deref().filter(|p| *p != "none") { return Some(Found { path: p.into(), version: "9.9.9".into(), own: true }); }
    let mut seen = std::collections::HashSet::new();
    for c in if e2e.is_some() { Vec::new() } else { user_candidates() } {
        if !c.is_file() || !seen.insert(c.clone()) { continue; }
        if let Some(v) = version_of(&c).await { if v >= MIN_VERSION { return Some(Found { path: c, version: vtext(v), own: true }); } }
    }
    let a = app_bin(data_dir);
    if a.is_file() { if let Some(v) = version_of(&a).await { return Some(Found { path: a, version: vtext(v), own: false }); } }
    None
}

#[derive(Serialize)]
pub struct Status { pub found: bool, pub version: Option<String>, pub own: bool, pub min: String }

#[tauri::command]
pub async fn local_agent_status(state: State<'_, Arc<AppState>>) -> CmdResult<Status> {
    let f = find(&state.data_dir).await;
    Ok(Status { found: f.is_some(), version: f.as_ref().map(|f| f.version.clone()), own: f.as_ref().is_some_and(|f| f.own), min: vtext(MIN_VERSION) })
}

// ------------------------------------------------------------------ one-click install

/// The release platform name of this computer.
pub fn platform() -> Option<&'static str> {
    let arm = cfg!(target_arch = "aarch64");
    if cfg!(target_os = "macos") { return Some(if arm { "darwin-arm64" } else { "darwin-x64" }); }
    if cfg!(windows) { return Some(if arm { "win32-arm64" } else { "win32-x64" }); }
    if cfg!(target_os = "linux") {
        let musl = Path::new("/lib/libc.musl-x86_64.so.1").exists() || Path::new("/lib/libc.musl-aarch64.so.1").exists();
        return Some(match (arm, musl) { (false, false) => "linux-x64", (true, false) => "linux-arm64", (false, true) => "linux-x64-musl", (true, true) => "linux-arm64-musl" });
    }
    None
}

/// (checksum, size) of `platform` in a release manifest.
pub fn manifest_entry(manifest: &serde_json::Value, platform: &str) -> Option<(String, u64)> {
    let p = manifest.get("platforms")?.get(platform)?;
    let sum = p.get("checksum")?.as_str()?.to_ascii_lowercase();
    if sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    Some((sum, p.get("size").and_then(|s| s.as_u64()).unwrap_or(0)))
}

pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'-' || b.is_ascii_alphanumeric()) && parse_version(v).is_some()
}

#[derive(Serialize, Clone)]
pub struct Progress { pub done: u64, pub total: u64 }

#[tauri::command]
pub async fn local_agent_install(state: State<'_, Arc<AppState>>, on_progress: Channel<Progress>) -> CmdResult<String> {
    let lang = state.lang();
    let fail = |m: &str| { crate::workspace::applog(&state, &format!("local agent install: {m}")); lerr(&lang, "local_install") };
    let base = if cfg!(debug_assertions) { std::env::var("OPENWISES_E2E_CLAUDE_RELEASES").unwrap_or_else(|_| RELEASES.into()) } else { RELEASES.into() };
    let plat = platform().ok_or_else(|| fail("platform"))?;
    let http = reqwest::Client::builder().timeout(Duration::from_secs(1800)).connect_timeout(Duration::from_secs(20)).build().map_err(|_| fail("client"))?;
    let ver = http.get(format!("{base}/latest")).send().await.and_then(|r| r.error_for_status()).map_err(|_| fail("latest"))?.text().await.map_err(|_| fail("latest"))?;
    let ver = ver.trim().to_string();
    if !valid_version(&ver) { return Err(fail("version")); }
    let manifest: serde_json::Value = http.get(format!("{base}/{ver}/manifest.json")).send().await.and_then(|r| r.error_for_status()).map_err(|_| fail("manifest"))?.json().await.map_err(|_| fail("manifest"))?;
    let (sum, size) = manifest_entry(&manifest, plat).ok_or_else(|| fail("platform not in manifest"))?;
    let dest = app_bin(&state.data_dir);
    let dir = dest.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|_| fail("dir"))?;
    let part = dir.join(format!("{}.part", exe("claude")));
    let mut resp = http.get(format!("{base}/{ver}/{plat}/{}", exe("claude"))).send().await.and_then(|r| r.error_for_status()).map_err(|_| fail("download"))?;
    let total = resp.content_length().unwrap_or(size);
    let mut f = std::fs::File::create(&part).map_err(|_| fail("write"))?;
    let (mut h, mut done, mut last) = (Sha256::new(), 0u64, 0u64);
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => {
                use std::io::Write;
                h.update(&c); f.write_all(&c).map_err(|_| fail("write"))?; done += c.len() as u64;
                if done - last >= 1 << 20 { last = done; let _ = on_progress.send(Progress { done, total }); }
            }
            Ok(None) => break,
            Err(_) => { let _ = std::fs::remove_file(&part); return Err(fail("download")); }
        }
    }
    drop(f);
    if hex::encode(h.finalize()) != sum { let _ = std::fs::remove_file(&part); return Err(fail("checksum mismatch")); }
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).map_err(|_| fail("chmod"))?; }
    std::fs::rename(&part, &dest).map_err(|_| fail("rename"))?;
    let _ = on_progress.send(Progress { done: total, total });
    crate::workspace::applog(&state, &format!("local agent install: claude {ver} ({plat})"));
    Ok(ver)
}

// ------------------------------------------------------------------ launch

/// The child's environment: the user's own (their tools must work), minus every provider setting
/// that could send the agent elsewhere, plus the seat's gateway through the forward.
pub fn child_env(base_url: &str, token: &str, home: &Path) -> Vec<(String, String)> {
    let drop = |k: &str| {
        let u = k.to_ascii_uppercase();
        u.starts_with("ANTHROPIC_") || u.starts_with("CLAUDE_") || u.starts_with("OPENAI_") || u == "AWS_BEARER_TOKEN_BEDROCK"
    };
    let mut v: Vec<(String, String)> = std::env::vars().filter(|(k, _)| !drop(k)).collect();
    // A Mac app starts with a short PATH; the agent's shell tools need the usual places too.
    if cfg!(target_os = "macos") {
        let home = dirs::home_dir().map(|h| h.join(".local/bin").to_string_lossy().into_owned()).unwrap_or_default();
        let cur = v.iter().find(|(k, _)| k == "PATH").map(|(_, p)| p.clone()).unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
        let mut parts: Vec<String> = cur.split(':').map(str::to_string).collect();
        for d in [home.as_str(), "/opt/homebrew/bin", "/usr/local/bin"] { if !d.is_empty() && !parts.iter().any(|p| p == d) { parts.insert(0, d.to_string()); } }
        v.retain(|(k, _)| k != "PATH");
        v.push(("PATH".into(), parts.join(":")));
    }
    v.push(("ANTHROPIC_BASE_URL".into(), base_url.into()));
    v.push(("ANTHROPIC_AUTH_TOKEN".into(), token.into()));
    v.push(("CLAUDE_CONFIG_DIR".into(), home.to_string_lossy().into_owned()));
    v.push(("DISABLE_AUTOUPDATER".into(), "1".into()));
    v.push(("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(), "1".into()));
    v.push(("TERM".into(), "xterm-256color".into()));
    v.push(("COLORTERM".into(), "truecolor".into()));
    v
}

/// The CLI's arguments (no shell: each argument is passed as is).
pub fn argv(model: Option<&str>, resume: Option<&str>, perm: Option<&str>) -> Result<Vec<String>, &'static str> {
    let kind = TermKind::Claude;
    let perm = ssh::permission_arg(kind, perm)?;
    let resume = resume.filter(|r| !r.is_empty());
    if resume.is_some_and(|r| !ssh::valid_resume(r)) { return Err("resume"); }
    let mut a = Vec::new();
    if let Some(r) = resume { a.extend(ssh::resume_args(kind, r)); }
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        if !ssh::model_matches_agent(kind, m) { return Err("model"); }
        a.push("--model".into()); a.push(ssh::launcher_model(kind, m).to_string());
    }
    if let Some(p) = perm { a.push("--permission-mode".into()); a.push(p.to_string()); }
    Ok(a)
}

/// The local URL for the gateway's base: the forward's port, the base URL's own path.
pub fn local_base(base: &str, port: u16) -> Option<String> {
    let u = url::Url::parse(base).ok()?;
    Some(format!("http://127.0.0.1:{port}{}", u.path().trim_end_matches('/')))
}

/// Skips the first-run screens in the agent's own config folder and trusts the chosen folder (the user
/// picked it). Merges into what the CLI wrote itself; never holds a key.
pub fn seed_config(home: &Path, folder: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    let f = home.join(".claude.json");
    let mut j: serde_json::Value = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| serde_json::json!({}));
    if !j.is_object() { j = serde_json::json!({}); }
    let o = j.as_object_mut().unwrap();
    o.insert("hasCompletedOnboarding".into(), true.into());
    o.entry("theme").or_insert_with(|| "dark".into());
    let projects = o.entry("projects").or_insert_with(|| serde_json::json!({}));
    if !projects.is_object() { *projects = serde_json::json!({}); }
    let p = projects.as_object_mut().unwrap().entry(folder.to_string()).or_insert_with(|| serde_json::json!({}));
    if let Some(p) = p.as_object_mut() { p.insert("hasTrustDialogAccepted".into(), true.into()); }
    let tmp = home.join(".claude.json.ow-tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&j)?)?;
    std::fs::rename(tmp, f)
}

/// The local folder of a project (the user picked it; the renderer never sends a path).
pub fn local_folder(state: &AppState, project_id: &str) -> CmdResult<PathBuf> {
    let lang = state.lang();
    let v = crate::sync::local_path(state, project_id).ok_or_else(|| lerr(&lang, "local_folder"))?;
    let p = PathBuf::from(v.trim_start_matches(r"\\?\"));
    if !p.is_dir() { return Err(lerr(&lang, "local_folder")); }
    Ok(p)
}

/// What a local launch needs: the CLI, the folder, and a forward + key for the seat's gateway.
pub struct Prepared { pub bin: PathBuf, pub args: Vec<String>, pub cwd: PathBuf, pub env: Vec<(String, String)>, pub forward: tokio::process::Child }

pub async fn prepare(state: &AppState, sub_id: &str, kind: TermKind, project_id: Option<&str>, model: Option<&str>, resume: Option<&str>, perm: Option<&str>) -> CmdResult<Prepared> {
    let lang = state.lang();
    if kind != TermKind::Claude { return Err(lerr(&lang, "local_kind")); }
    let cwd = local_folder(state, project_id.ok_or_else(|| lerr(&lang, "local_folder"))?)?;
    let found = find(&state.data_dir).await.ok_or_else(|| lerr(&lang, "local_agent_missing"))?;
    let args = argv(model, resume, perm).map_err(|e| if e == "permission" { CmdError::text("permission", &lang, "这个权限模式无效。", "That permission mode is not valid.") } else { CmdError::text("model", &lang, "这个模型名称无效。", "That model name is not valid.") })?;
    let conn = state.conn(sub_id)?;
    let (env, key): (gateway::GatewayEnv, Zeroizing<String>) = crate::chat::gateway_env(state, &conn).await?;
    // Only an IP gateway inside the seat (the usual 127.0.0.1:3427) can be forwarded as a plain port.
    let target = gateway::forward_target(&env.anthropic_base).filter(|_| gateway::needs_port_forward(&env.anthropic_base)).ok_or_else(|| lerr(&lang, "gateway_env"))?;
    let (forward, port) = crate::chat::open_forward(state, &conn, Some(target)).await?;
    let base = local_base(&env.anthropic_base, port).ok_or_else(|| lerr(&lang, "gateway_env"))?;
    let home = agent_home(&state.data_dir);
    let _ = seed_config(&home, &cwd.to_string_lossy());
    let env = child_env(&base, key.as_str(), &home);
    crate::workspace::applog(state, &format!("local agent: claude {} ({}) in a local folder", found.version, if found.own { "user's own" } else { "app copy" }));
    Ok(Prepared { bin: found.path, args, cwd, env, forward })
}

// ------------------------------------------------------------------ resume

/// The newest local Claude conversation in `folder` changed at or after `since` (unix seconds).
pub fn probe(home: &Path, folder: &Path, since: i64) -> Option<String> {
    let want = serde_json::to_string(&folder.to_string_lossy()).ok()?; // JSON-escaped, quoted
    let needle = format!("\"cwd\":{want}");
    let mut best: Option<(std::time::SystemTime, String)> = None;
    for d in std::fs::read_dir(home.join("projects")).ok()?.flatten() {
        let Ok(rd) = std::fs::read_dir(d.path()) else { continue };
        for f in rd.flatten() {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") { continue; }
            let Some(id) = p.file_stem().and_then(|s| s.to_str()).filter(|s| ssh::valid_resume(s)).map(str::to_string) else { continue };
            let Ok(m) = f.metadata().and_then(|m| m.modified()) else { continue };
            let secs = m.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            if secs < since || best.as_ref().is_some_and(|(b, _)| *b >= m) { continue; }
            let head = std::fs::read(&p).ok().map(|b| String::from_utf8_lossy(&b[..b.len().min(65536)]).into_owned()).unwrap_or_default();
            if head.contains(&needle) { best = Some((m, id)); }
        }
    }
    best.map(|b| b.1)
}

pub fn probe_for(state: &AppState, project_id: Option<&str>, since: i64) -> Option<String> {
    let folder = local_folder(state, project_id?).ok()?;
    probe(&agent_home(&state.data_dir), &folder, since)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("2.1.345 (Claude Code)"), Some((2, 1, 345)));
        assert_eq!(parse_version("1.0.9"), Some((1, 0, 9)));
        assert_eq!(parse_version("nothing"), None);
        assert!(parse_version("2.0.0 (Claude Code)").unwrap() >= MIN_VERSION);
        assert!(parse_version("1.0.128 (Claude Code)").unwrap() < MIN_VERSION);
        assert!(valid_version("2.1.345") && !valid_version("<html>") && !valid_version(""));
    }

    #[test]
    fn manifest() {
        let m = serde_json::json!({"platforms": {"linux-x64": {"checksum": "AE700E8EAD0CA546017716BB07D708B13647DE63E0CB9218EED14F3EC59139D6", "size": 10}, "bad": {"checksum": "zz"}}});
        assert_eq!(manifest_entry(&m, "linux-x64"), Some(("ae700e8ead0ca546017716bb07d708b13647de63e0cb9218eed14f3ec59139d6".into(), 10)));
        assert_eq!(manifest_entry(&m, "bad"), None);
        assert_eq!(manifest_entry(&m, "darwin-arm64"), None);
        assert!(platform().is_some());
    }

    #[test]
    fn env_is_per_launch_only() {
        std::env::set_var("ANTHROPIC_API_KEY", "user-own");
        std::env::set_var("CLAUDE_CODE_USE_BEDROCK", "1");
        let home = Path::new("/tmp/ow-home");
        let e = child_env("http://127.0.0.1:4000", "seat-secret", home);
        let get = |k: &str| e.iter().filter(|(a, _)| a == k).map(|(_, b)| b.clone()).collect::<Vec<_>>();
        assert!(get("ANTHROPIC_API_KEY").is_empty(), "the user's own key never reaches the seat-backed agent");
        assert!(get("CLAUDE_CODE_USE_BEDROCK").is_empty());
        assert_eq!(get("ANTHROPIC_BASE_URL"), vec!["http://127.0.0.1:4000"]);
        assert_eq!(get("ANTHROPIC_AUTH_TOKEN"), vec!["seat-secret"]);
        assert_eq!(get("CLAUDE_CONFIG_DIR"), vec!["/tmp/ow-home"]);
        // The process's own environment is untouched (nothing global is written).
        assert!(std::env::var("ANTHROPIC_AUTH_TOKEN").is_err());
        std::env::remove_var("ANTHROPIC_API_KEY");
        std::env::remove_var("CLAUDE_CODE_USE_BEDROCK");
    }

    #[test]
    fn arguments() {
        assert_eq!(argv(None, None, Some("acceptEdits")).unwrap(), vec!["--permission-mode", "acceptEdits"]);
        let a = argv(Some("claude-sonnet-4-5"), Some("0b6c3e9e-8f1a-4c55-9d3e-2a7f1b2c3d4e"), None).unwrap();
        assert_eq!(a[0], "--resume");
        assert!(a.contains(&"--model".to_string()));
        assert!(argv(None, Some("x; rm -rf /"), None).is_err());
        assert!(argv(Some("gpt-5-codex"), None, None).is_err());
        assert!(argv(None, None, Some("--dangerous")).is_err());
    }

    #[test]
    fn base_urls() {
        assert_eq!(local_base("http://127.0.0.1:3427", 5000).unwrap(), "http://127.0.0.1:5000");
        assert_eq!(local_base("http://127.0.0.1:3427/anthropic/", 5000).unwrap(), "http://127.0.0.1:5000/anthropic");
    }

    #[test]
    fn seed_and_probe() {
        let t = std::env::temp_dir().join(format!("ow-la-{}", uuid::Uuid::new_v4()));
        let home = t.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".claude.json"), r#"{"numStartups":3,"projects":{"/other":{"x":1}}}"#).unwrap();
        seed_config(&home, "/work/a").unwrap();
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(home.join(".claude.json")).unwrap()).unwrap();
        assert_eq!(j["numStartups"], 3);
        assert_eq!(j["hasCompletedOnboarding"], true);
        assert_eq!(j["projects"]["/work/a"]["hasTrustDialogAccepted"], true);
        assert_eq!(j["projects"]["/other"]["x"], 1);
        assert!(!String::from_utf8(std::fs::read(home.join(".claude.json")).unwrap()).unwrap().contains("secret"));
        let pd = home.join("projects").join("-work-a");
        std::fs::create_dir_all(&pd).unwrap();
        let id = "0b6c3e9e-8f1a-4c55-9d3e-2a7f1b2c3d4e";
        std::fs::write(pd.join(format!("{id}.jsonl")), "{\"type\":\"user\",\"cwd\":\"/work/a\"}\n").unwrap();
        std::fs::write(pd.join("not-an-id.txt"), "x").unwrap();
        assert_eq!(probe(&home, Path::new("/work/a"), 0).as_deref(), Some(id));
        assert_eq!(probe(&home, Path::new("/work/b"), 0), None);
        assert_eq!(probe(&home, Path::new("/work/a"), i64::MAX), None);
        let _ = std::fs::remove_dir_all(&t);
    }
}
