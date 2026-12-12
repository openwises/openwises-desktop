//! 成为分享者 → 在这台电脑上部署节点 (sharers on Windows and macOS).
//!
//! Every node runs as the signed OpenWises container (the normal Linux node
//! inside); on Windows and macOS under Docker Desktop. All host work (detect, repair, skip) is done by the
//! centre's host installer (node-windows.ps1 / node-mac.sh, the same file
//! the user center's one-line command runs); this module only
//!   1. asks the centre for the script's sha256 (and, to install, a
//!      single-use install code) with the signed-in Desktop token,
//!   2. downloads the script and checks its sha256,
//!   3. runs it: check-only as the user (no prompt), install / uninstall
//!      elevated (UAC on Windows, the administrator password on a Mac),
//!      output to a log file this module follows,
//!   4. turns its machine lines into events for the UI:
//!        OWCHECK <id> <ok|repaired|skipped|warn|failed> <detail>
//!        OWLINK <url>        the confirmation link (opened in the browser)
//!        OWRESTART           Windows must restart; continue afterwards
//!        OWDONE <state>      node.sh finished (connected|pending|failed)
//!
//! Removing a node starts at the centre (「我的节点」 → 删除节点, owner path);
//! the UI asks for that first and only then calls `node_host_uninstall`.
use crate::auth::with_api;
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::applog;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, State};

/// Centre endpoints (owner of the centre side: the centre team).
const PLAN_PATH: &str = "/api/desktop/v1/nodes/install-code";
const SCRIPTS_PATH: &str = "/api/desktop/v1/nodes/host-scripts";
/// UI event with one `HostEvent`.
pub const EVENT: &str = "node-host";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostEvent {
    /// One preflight item (same shape as preflight::Check).
    Check { id: String, status: String, detail: String },
    /// The confirmation link; already opened in the browser when `opened`.
    Link { url: String, opened: bool },
    /// Windows needs a restart; the flow continues after it.
    Restart,
    /// The node installer finished.
    Done { state: String },
    /// Any other output line (shown under 「详情」).
    Line { text: String },
    /// The script ended (exit code; 3 = restart needed, 4 = answer needed,
    /// 6 = Docker did not finish starting: continue later with the same code).
    Exit { code: i32 },
    /// `OWRESUME <what>`: the run can be continued (e.g. after Docker is ready).
    Resume { what: String },
    /// `OWSAY <zh>\t<en>`: one human line in both languages (the UI shows one).
    Say { zh: String, en: String },
    /// `OWEXIT <rc>`: the script finished with this code (the process may end later).
    Finished { code: i32 },
    /// `OWNODE <no> <id>`: the node this computer runs (number shown as 本机节点 #no).
    Node { no: u64, id: String },
    /// `OWOWNER port=N`: the node's owner API on this computer's loopback (node 1.0.15).
    Owner { port: u16 },
    /// After a run: which attempt it was and, when it failed, one plain reason.
    Summary { mode: String, attempt: u32, reason: String },
}

/// Parses one output line of the host installer.
pub fn parse_line(line: &str) -> HostEvent {
    let l = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = l.strip_prefix("OWCHECK ") {
        let mut it = rest.splitn(3, ' ');
        let id = it.next().unwrap_or("");
        let status = it.next().unwrap_or("");
        let detail = it.next().unwrap_or("").trim();
        let valid_id = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if valid_id && matches!(status, "ok" | "repaired" | "skipped" | "warn" | "failed") {
            return HostEvent::Check { id: id.into(), status: status.into(), detail: detail.chars().take(400).collect() };
        }
    } else if let Some(url) = l.strip_prefix("OWLINK ") {
        let url = url.trim();
        if url.starts_with("https://") && !url.contains(char::is_whitespace) {
            return HostEvent::Link { url: url.into(), opened: false };
        }
    } else if let Some(rest) = l.strip_prefix("OWSAY ") {
        let (zh, en) = rest.split_once('\t').unwrap_or((rest, rest));
        return HostEvent::Say { zh: zh.trim().chars().take(400).collect(), en: en.trim().chars().take(400).collect() };
    } else if let Some(rest) = l.strip_prefix("OWOWNER ") {
        if let Some(p) = rest.split_whitespace().find_map(|kv| kv.strip_prefix("port=")).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p >= 1024) { return HostEvent::Owner { port: p }; }
    } else if let Some(rest) = l.strip_prefix("OWNODE ") {
        let mut it = rest.split_whitespace();
        if let (Some(no), Some(id)) = (it.next().and_then(|x| x.parse::<u64>().ok()), it.next()) {
            if id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) { return HostEvent::Node { no, id: id.into() }; }
        }
    } else if let Some(rc) = l.strip_prefix("OWEXIT ") {
        if let Ok(code) = rc.trim().parse::<i32>() { return HostEvent::Finished { code }; }
    } else if let Some(w) = l.strip_prefix("OWRESUME ") {
        let w = w.trim();
        if !w.is_empty() && w.len() <= 32 && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return HostEvent::Resume { what: w.into() };
        }
    } else if l == "OWRESTART" {
        return HostEvent::Restart;
    } else if let Some(s) = l.strip_prefix("OWDONE ") {
        let s = s.trim();
        if matches!(s, "connected" | "pending" | "failed") {
            return HostEvent::Done { state: s.into() };
        }
    }
    HostEvent::Line { text: l.chars().take(2000).collect() }
}

#[derive(Clone, Debug, Deserialize)]
struct Script {
    url: String,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
struct HostScripts {
    windows: Option<Script>,
    mac: Option<Script>,
}

/// 「有新版本 · 更新」: the newest node version the centre offers (host-scripts,
/// `latest_node_version` when present; None on older centres).
#[tauri::command]
pub async fn node_host_latest(state: State<'_, Arc<AppState>>) -> CmdResult<Option<String>> {
    let r = with_api(&state, |t| {
        let http = state.http.clone();
        let url = state.centre.join(SCRIPTS_PATH).expect("url");
        async move {
            let r = http.get(url).bearer_auth(&t).timeout(Duration::from_secs(15)).send().await.map_err(|_| ow_core::api::ApiError::network())?;
            let status = r.status().as_u16();
            let body = r.text().await.map_err(|_| ow_core::api::ApiError::network())?;
            if status != 200 { return Err(ow_core::api::parse_error(status, &body)); }
            Ok(serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v.get("latest_node_version").and_then(|x| x.as_str()).map(String::from)))
        }
    }).await;
    Ok(r.unwrap_or(None))
}

#[derive(Clone, Debug, Deserialize)]
struct Plan {
    #[serde(default)]
    code: String,
    #[serde(default)]
    installer_sha256: String,
    #[serde(default)]
    host_scripts: Option<HostScripts>,
    /// Centre -16: this machine already ran a node of this account with no live binding.
    /// Desktop asks 「接回原节点？」 and posts the choice (no code while the choice is open).
    #[serde(default)]
    reattach_offer: Option<ReattachOffer>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Default, PartialEq)]
pub struct ReattachOffer {
    #[serde(default)]
    pub node_no: i64,
    #[serde(default)]
    pub name: String,
}

/// One node per machine: sha256 hex of "openwises-node-machine:" + machine-id + ":" + uuid, the
/// formula of the Linux node.sh and the host scripts. Only this hash leaves the computer.
pub fn machine_hash(mid: &str, uuid: &str) -> Option<String> {
    if mid.is_empty() && uuid.is_empty() { return None; }
    Some(hex_sha256(format!("openwises-node-machine:{mid}:{uuid}").as_bytes()))
}

fn host_machine() -> Option<String> {
    let run = |cmd: &str, args: &[&str]| -> String {
        let mut c = std::process::Command::new(cmd);
        c.args(args);
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
        c.output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    if cfg!(target_os = "macos") {
        let out = run("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"]);
        let u = out.lines().find(|l| l.contains("\"IOPlatformUUID\"")).and_then(|l| l.split('"').nth(3)).unwrap_or("").trim().to_ascii_lowercase();
        machine_hash(&u, &u)
    } else if cfg!(windows) {
        let reg = run("reg", &["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid", "/reg:64"]);
        let mid = reg.lines().find(|l| l.contains("MachineGuid")).and_then(|l| l.split_whitespace().last()).unwrap_or("").trim().to_ascii_lowercase();
        let ps = std::env::var("SystemRoot").map(|r| format!(r"{r}\System32\WindowsPowerShell\v1.0\powershell.exe")).unwrap_or_else(|_| "powershell.exe".into());
        let uuid = run(&ps, &["-NoProfile", "-Command", "(Get-CimInstance -ClassName Win32_ComputerSystemProduct).UUID"]).trim().to_ascii_lowercase();
        machine_hash(&mid, &uuid)
    } else { None }
}

/// 0.3.27 sharer steps in Desktop (centre -15c2): plan suggestions, the plan editor, publishing and
/// the node's upstream sign-in, through the signed-in Desktop token. Only these paths; the centre
/// checks that the account owns the node. Never tokens or credentials in the replies.
fn sharer_path_ok(path: &str) -> bool {
    if path == "sharer/cities" { return true; } // -18 the centre's fixed city list
    // 0.3.45 (centre 88): 分配席位 / 新建份额 in Desktop.
    let id_ok = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    if path == "sharer/seats/pending" { return true; }
    if let Some(r) = path.strip_prefix("sharer/seats/").and_then(|r| r.strip_suffix("/pending-cancel")) { return id_ok(r); }
    if let Some(r) = path.strip_prefix("sharer/seats/").and_then(|r| r.strip_suffix("/hide")) { return id_ok(r); }
    if let Some(r) = path.strip_prefix("sharer/nodes/").and_then(|r| r.strip_suffix("/seats")) { return id_ok(r); }
    if let Some(r) = path.strip_prefix("sharer/nodes/").and_then(|r| r.strip_suffix("/seats/clean-ended")) { return id_ok(r); }
    if let Some(rest) = path.strip_prefix("sharer/nodes/").and_then(|r| r.strip_suffix("/delete")) {
        if let Some((iid, pref)) = rest.split_once("/plans/") {
            return id_ok(iid) && id_ok(pref);
        }
    }
    let Some(rest) = path.strip_prefix("nodes/") else { return false };
    let (inst, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if inst.is_empty() || inst.len() > 64 || !inst.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') { return false; }
    let (tail, query) = tail.split_once('?').unwrap_or((tail, ""));
    let fam_ok = |v: &str| !v.is_empty() && v.len() <= 32 && v.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_');
    let upstream_ok = tail.strip_prefix("upstream/").and_then(|r| r.strip_suffix("/start").or_else(|| r.strip_suffix("/status"))).is_some_and(fam_ok);
    let tail_ok = upstream_ok || matches!(tail, "plans" | "plans/suggest" | "plans/publish" | "location");
    let query_ok = query.is_empty() || query.split('&').all(|kv| match kv.split_once('=') {
        Some(("family", v)) => fam_ok(v),
        Some(("session", v)) => !v.is_empty() && v.len() <= 200 && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.~".contains(&c)),
        _ => false,
    });
    tail_ok && query_ok
}

#[tauri::command]
pub async fn sharer_api(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, method: String, path: String, body: Option<serde_json::Value>) -> CmdResult<serde_json::Value> {
    let lang = state.lang();
    if !sharer_path_ok(&path) || !(method == "GET" || method == "POST") {
        return Err(CmdError::text("bad_request", &lang, "无效请求。", "Invalid request."));
    }
    let wire = ow_core::api::wire_lang(&lang).to_string();
    let starting = path.ends_with("/start");
    let r = with_api(&state, |t| {
        let http = state.http.clone();
        let mut url = state.centre.join(&format!("/api/desktop/v1/{path}")).expect("url");
        url.query_pairs_mut().append_pair("lang", &wire);
        let (method, body) = (method.clone(), body.clone());
        async move {
            let rb = if method == "POST" { http.post(url).json(&body.unwrap_or(serde_json::json!({}))) } else { http.get(url) };
            let r = rb.bearer_auth(&t).header("Accept", "application/json").timeout(Duration::from_secs(30)).send().await.map_err(|_| ow_core::api::ApiError::network())?;
            let status = r.status().as_u16();
            let text = r.text().await.map_err(|_| ow_core::api::ApiError::network())?;
            let v: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            if status == 200 { return Ok(v); }
            // -15c2 validation errors: {"error":"code","field","message"} (message already localized).
            if let (Some(code), Some(msg)) = (v.get("error").and_then(|x| x.as_str()), v.get("message").and_then(|x| x.as_str())) {
                let field = v.get("field").and_then(|x| x.as_str()).unwrap_or("");
                return Err(ow_core::api::ApiError::new(status, &if field.is_empty() { code.to_string() } else { format!("{code}:{field}") }, msg, msg));
            }
            Err(ow_core::api::parse_error(status, &text))
        }
    }).await;
    // Upstream sign-in: the node's own sign-in page opens in the browser here (an OpenWises
    // node site only); the page address never goes back to the window.
    let mut v = r?;
    if starting {
        if let Some(u) = v.get("open_url").and_then(|x| x.as_str()).map(String::from) {
            if openwises_site(&u) {
                use tauri_plugin_opener::OpenerExt;
                let _ = app.opener().open_url(u, None::<&str>);
            }
            if let Some(o) = v.as_object_mut() { o.remove("open_url"); o.insert("opened".into(), true.into()); }
        }
    }
    Ok(v)
}

/// https on openwises.com or one of its node sites (*.openwises.com).
fn openwises_site(u: &str) -> bool {
    url::Url::parse(u).ok().is_some_and(|x| x.scheme() == "https" && x.port().is_none() && x.host_str().is_some_and(|h| h == "openwises.com" || (h.ends_with(".openwises.com") && h.len() > ".openwises.com".len())))
}

/// 0.3.26 sharer stepper: the account's sharing state from the centre (GET /api/desktop/v1/sharer,
/// centre -15c2). None while the centre does not offer it (the stepper then uses local state).
#[tauri::command]
pub async fn sharer_status(state: State<'_, Arc<AppState>>) -> CmdResult<Option<serde_json::Value>> {
    let r = with_api(&state, |t| {
        let http = state.http.clone();
        let url = state.centre.join("/api/desktop/v1/sharer").expect("url");
        async move {
            let r = http.get(url).bearer_auth(&t).header("Accept", "application/json").timeout(Duration::from_secs(15)).send().await.map_err(|_| ow_core::api::ApiError::network())?;
            let status = r.status().as_u16();
            let body = r.text().await.map_err(|_| ow_core::api::ApiError::network())?;
            if status == 404 || status == 405 { return Ok(None); }
            if status != 200 { return Err(ow_core::api::parse_error(status, &body)); }
            Ok(serde_json::from_str::<serde_json::Value>(&body).ok().filter(|v| v.is_object()))
        }
    }).await;
    match r { Ok(v) => Ok(v), Err(e) if e.code == "signed_out" => Err(e), Err(_) => Ok(None) }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Host {
    Windows,
    Mac,
}

fn this_host(lang: &str) -> CmdResult<Host> {
    if cfg!(windows) {
        Ok(Host::Windows)
    } else if cfg!(target_os = "macos") {
        Ok(Host::Mac)
    } else {
        Err(CmdError::text("host_unsupported", lang,
            "Linux 电脑请在用户中心「安装节点」复制 Linux 命令运行。",
            "On Linux, copy the Linux command from 「安装节点 / Install a node」 in your user center."))
    }
}

fn dir(state: &AppState) -> PathBuf { state.data_dir.join("node-host") }
fn resume_flag(state: &AppState) -> PathBuf { dir(state).join("resume-after-restart") }
/// Present while a run is going; left behind when the app closed mid-run.
fn running_marker(state: &AppState) -> PathBuf { dir(state).join("running.json") }
/// The newest run log.
fn latest_log(state: &AppState) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir(state)).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("deploy-") && n.ends_with(".log"))).collect();
    v.sort();
    v.pop()
}
/// The install code of a run that stopped at OWRESUME (reused while still valid).
fn resume_install(state: &AppState) -> PathBuf { dir(state).join("resume-install.json") }
/// How long a saved install code is reused for 「继续部署」 (codes live 1 hour
/// from creation and are used up only when the node exchanges them).
const RESUME_SECS: i64 = 55 * 60;

fn saved_resume(state: &AppState) -> Option<(String, String, i64)> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(resume_install(state)).ok()?).ok()?;
    let at = v.get("at")?.as_i64()?;
    if ow_core::now_secs() - at > RESUME_SECS { return None; }
    let (c, sh) = (v.get("code")?.as_str()?.to_string(), v.get("sha")?.as_str()?.to_string());
    (valid_code(&c) && valid_sha(&sh)).then_some((c, sh, at))
}

/// Per-run log files (deploy-<ts>-<mode>.log); the newest 5 are kept.
fn run_log(state: &AppState, mode: Mode) -> PathBuf {
    let d = dir(state);
    let _ = std::fs::create_dir_all(&d);
    let mut old: Vec<PathBuf> = std::fs::read_dir(&d).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("deploy-") && n.ends_with(".log"))).collect()).unwrap_or_default();
    old.sort();
    while old.len() >= 5 { let _ = std::fs::remove_file(old.remove(0)); }
    d.join(format!("deploy-{}-{}.log", ow_core::now_secs(), format!("{mode:?}").to_lowercase()))
}

/// Attempt number of this mode on this computer (1, 2, …).
fn next_attempt(state: &AppState, mode: Mode) -> u32 {
    let p = dir(state).join("attempts.json");
    let mut v: serde_json::Value = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::json!({}));
    let k = format!("{mode:?}").to_lowercase();
    let n = v.get(&k).and_then(|x| x.as_u64()).unwrap_or(0) as u32 + 1;
    v[k] = serde_json::Value::from(n);
    let _ = std::fs::write(&p, v.to_string());
    n
}

/// Machine noise that never reaches the card (it stays in the run log file).
fn noise(l: &str) -> bool {
    l.contains("COMMAND=") || l.contains("pam_unix(") || l.contains("session opened") || l.contains("session closed")
}

/// Removes install codes and links from a log line (home path and user name are
/// removed for every report by workspace::scrub_report).
fn scrub_line(l: &str) -> String {
    let mut out = String::new();
    for w in l.split(' ') {
        let w2 = if let Some(i) = w.find("owi_") { format!("{}owi_<redacted>", &w[..i]) } else { w.to_string() };
        if !out.is_empty() { out.push(' '); }
        out.push_str(&w2);
    }
    crate::workspace::strip_urls(&out).chars().take(400).collect()
}

/// POST install-code (install) or GET host-scripts (check / uninstall).
async fn fetch_plan(state: &AppState, with_code: bool, machine: Option<&(String, Option<bool>)>) -> CmdResult<Plan> {
    let lang = state.lang();
    // Centre -16 (features.node_reattach): the machine hash, and the 「接回原节点？」 answer.
    let body = match machine {
        Some((h, Some(re))) => serde_json::json!({ "host_machine": h, "reattach": re }),
        Some((h, None)) => serde_json::json!({ "host_machine": h }),
        None => serde_json::json!({}),
    };
    with_api(state, |t| {
        let http = state.http.clone();
        let url = state.centre.join(if with_code { PLAN_PATH } else { SCRIPTS_PATH }).expect("url");
        let lang = lang.clone();
        let body = body.clone();
        async move {
            let rb = if with_code { http.post(url).json(&body) } else { http.get(url) };
            let r = rb.bearer_auth(&t).header("Accept-Language", ow_core::api::wire_lang(&lang)).timeout(Duration::from_secs(20)).send().await
                .map_err(|_| ow_core::api::ApiError::network())?;
            let status = r.status().as_u16();
            let body = r.text().await.map_err(|_| ow_core::api::ApiError::network())?;
            if status != 200 { return Err(ow_core::api::parse_error(status, &body)); }
            serde_json::from_str::<Plan>(&body).map_err(|_| ow_core::api::parse_error(502, ""))
        }
    }).await
}

fn hex_sha256(b: &[u8]) -> String { hex::encode(Sha256::digest(b)) }

/// Downloads the host script from the centre and checks its sha256.
async fn fetch_script(state: &AppState, host: Host, plan: &Plan) -> CmdResult<PathBuf> {
    let lang = state.lang();
    let hs = plan.host_scripts.clone().unwrap_or(HostScripts { windows: None, mac: None });
    let s = match host { Host::Windows => hs.windows, Host::Mac => hs.mac }
        .ok_or_else(|| CmdError::text("unavailable", &lang, "中心暂未提供这台电脑的安装程序，请稍后再试。", "The centre has no installer for this computer right now. Try again later."))?;
    let bad = || CmdError::text("script_check", &lang, "安装程序校验失败（sha256），未做任何改动。", "The installer failed its check (sha256). Nothing was changed.");
    if !ow_core::api::is_centre_link(&state.centre, &s.url) || s.sha256.len() != 64 { return Err(bad()); }
    let body = state.http.get(&s.url).timeout(Duration::from_secs(60)).send().await
        .and_then(|r| r.error_for_status()).map_err(|_| CmdError::text("network", &lang, "无法下载安装程序，请检查网络。", "Could not download the installer. Check the network."))?
        .bytes().await.map_err(|_| CmdError::text("network", &lang, "无法下载安装程序，请检查网络。", "Could not download the installer. Check the network."))?;
    if hex_sha256(&body) != s.sha256.to_ascii_lowercase() { return Err(bad()); }
    let d = dir(state);
    std::fs::create_dir_all(&d).map_err(|e| CmdError::new("io", e.to_string()))?;
    let p = d.join(match host { Host::Windows => "ow-node-windows.ps1", Host::Mac => "ow-node-mac.sh" });
    std::fs::write(&p, &body).map_err(|e| CmdError::new("io", e.to_string()))?;
    Ok(p)
}

/// Single-quoted for PowerShell / POSIX sh (inputs are our own paths and
/// values already checked against fixed patterns).
/// PowerShell -EncodedCommand: base64 of UTF-16LE.
fn encoded(cmd: &str) -> String {
    use base64::Engine;
    let b: Vec<u8> = cmd.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD.encode(b)
}
fn ps_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }
fn sh_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

fn valid_code(c: &str) -> bool { c.len() == 36 && c.starts_with("owi_") && c[4..].chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) }
fn valid_sha(s: &str) -> bool { s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Check,
    Install,
    Uninstall,
}

/// The script's own arguments for `mode`.
fn script_args(host: Host, mode: Mode, code: &str, sha: &str, allow_power: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    // The user ticked 「我同意修改电脑的睡眠/电源设置」 (otherwise the script leaves power settings alone).
    if mode == Mode::Install && allow_power { a.push(match host { Host::Windows => "-AllowPower", Host::Mac => "--allow-power" }.into()); }
    match (host, mode) {
        (Host::Windows, Mode::Check) => a.push("-CheckOnly".into()),
        (Host::Windows, Mode::Uninstall) => { a.push("-Uninstall".into()); a.push("-Yes".into()); }
        (Host::Windows, Mode::Install) => {
            if valid_code(code) { a.push("-Code".into()); a.push(code.into()); }
            a.push("-InstallerSha256".into()); a.push(sha.into());
        }
        (Host::Mac, Mode::Check) => a.push("--check-only".into()),
        (Host::Mac, Mode::Uninstall) => { a.push("--uninstall".into()); a.push("--yes".into()); }
        (Host::Mac, Mode::Install) => {
            a.push("--yes".into());
            if valid_code(code) { a.push(code.into()); }
            a.push(sha.into());
        }
    }
    a
}

/// Builds the process that runs the script. Check-only runs as the user;
/// install / uninstall ask for administrator rights and write to `log`.
fn command(host: Host, mode: Mode, script: &Path, args: &[String], log: &Path, owner_key: &Path) -> std::process::Command {
    match host {
        Host::Windows => {
            let ps = std::env::var("SystemRoot").map(|r| format!(r"{r}\System32\WindowsPowerShell\v1.0\powershell.exe")).unwrap_or_else(|_| "powershell.exe".into());
            let mut c = std::process::Command::new(&ps);
            // OW_OWNER_KEY_FILE: where the host script keeps the node's owner-API key for this app (0.3.18).
            let inner = format!("$env:OPENWISES_MACHINE='1'; $env:OPENWISES_LOG={}; $env:OW_OWNER_KEY_FILE={}; & {} {}; exit $LASTEXITCODE",
                ps_quote(&log.to_string_lossy()), ps_quote(&owner_key.to_string_lossy()), ps_quote(&script.to_string_lossy()), args.join(" "));
            if mode == Mode::Check {
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded(&inner)]);
            } else {
                // UAC prompt; the elevated PowerShell writes the log, this one
                // waits for its exit code (5 = the prompt was declined).
                let outer = format!("try {{ $p = Start-Process -FilePath {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-EncodedCommand','{}'; exit $p.ExitCode }} catch {{ exit 5 }}",
                    ps_quote(&ps), encoded(&inner));
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded(&outer)]);
            }
            #[cfg(windows)]
            { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
            c
        }
        Host::Mac => {
            // The admin prompt runs as root: OW_OWNER_USER lets the script hand the key file to this user.
            let user = std::env::var("USER").unwrap_or_default();
            let line = format!("OPENWISES_MACHINE=1 OW_OWNER_KEY_FILE={} OW_OWNER_USER={} /bin/bash {} {} >> {} 2>&1",
                sh_quote(&owner_key.to_string_lossy()), sh_quote(&user), sh_quote(&script.to_string_lossy()), args.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" "), sh_quote(&log.to_string_lossy()));
            if mode == Mode::Check {
                let mut c = std::process::Command::new("/bin/sh");
                c.args(["-c", &line]);
                c
            } else {
                // The standard macOS administrator prompt.
                let esc = line.replace('\\', "\\\\").replace('"', "\\\"");
                let mut c = std::process::Command::new("/usr/bin/osascript");
                c.args(["-e", &format!("do shell script \"{esc}\" with administrator privileges")]);
                c
            }
        }
    }
}

/// Runs the script and streams its lines to the UI until it ends.
/// Exit code of an install that waits for the 「接回原节点？」 answer (event node-host-reattach).
pub const REATTACH_ASK: i32 = 7;

async fn run(app: tauri::AppHandle, state: Arc<AppState>, mode: Mode, allow_power: bool, reattach: Option<(bool, Option<bool>)>) -> CmdResult<i32> {
    let lang = state.lang();
    let host = this_host(&lang)?;
    // 「继续部署」 after Docker became ready: the same install code while it is still valid.
    let saved = if mode == Mode::Install { saved_resume(&state) } else { None };
    // Centre -16 only (the UI passes send=true when features.node_reattach is on).
    let machine = match reattach {
        Some((true, choice)) if mode == Mode::Install && saved.is_none() => tokio::task::spawn_blocking(host_machine).await.ok().flatten().map(|h| (h, choice)),
        _ => None,
    };
    let mut plan = fetch_plan(&state, mode == Mode::Install && saved.is_none(), machine.as_ref()).await?;
    if mode == Mode::Install && saved.is_none() && plan.code.is_empty() {
        if let Some(offer) = plan.reattach_offer.clone() {
            applog(&state, &format!("node-host: the centre offers to re-attach node #{}", offer.node_no));
            let _ = app.emit("node-host-reattach", &offer);
            return Ok(REATTACH_ASK);
        }
    }
    // When the code was made (its 1-hour life counts from here).
    let code_at = saved.as_ref().map(|x| x.2).unwrap_or_else(ow_core::now_secs);
    if let Some((c, sh, _)) = saved { plan.code = c; plan.installer_sha256 = sh; applog(&state, "node-host: continuing with the saved install code"); }
    if mode == Mode::Install && (!valid_code(&plan.code) || !valid_sha(&plan.installer_sha256)) {
        return Err(CmdError::text("unavailable", &lang, "暂时无法生成安装码，请稍后重试。", "No install code could be created right now. Try again later."));
    }
    let script = fetch_script(&state, host, &plan).await?;
    let log = run_log(&state, mode);
    let _ = std::fs::write(&log, b"");
    let attempt = next_attempt(&state, mode);
    let mut resume_what: Option<String> = None;
    // Only scripts that know the consent flag get it (an older centre script would
    // take an unknown flag for a positional argument).
    let knows_power = std::fs::read_to_string(&script).map(|t| t.contains("allow-power") || t.contains("AllowPower")).unwrap_or(false);
    let args = script_args(host, mode, &plan.code, &plan.installer_sha256, allow_power && knows_power);
    let cmd = command(host, mode, &script, &args, &log, &crate::owner::key_file(&state));
    applog(&state, &format!("node-host: start {mode:?}"));
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(false)
        .spawn()
        .map_err(|e| CmdError::new("spawn", e.to_string()))?;
    // Follow the log while the script runs.
    let mut pos: usize = 0;
    let mut partial = String::new();
    let mut link_opened = false;
    let mut checks: Vec<HostEvent> = Vec::new();
    let mut follow = |final_pass: bool| -> Vec<HostEvent> {
        let mut out = Vec::new();
        let Ok(bytes) = std::fs::read(&log) else { return out };
        if bytes.len() <= pos { return out; }
        partial.push_str(&String::from_utf8_lossy(&bytes[pos..]));
        pos = bytes.len();
        while let Some(i) = partial.find('\n') {
            let line: String = partial.drain(..=i).collect();
            out.push(parse_line(&line));
        }
        if final_pass && !partial.is_empty() { out.push(parse_line(&std::mem::take(&mut partial))); }
        out
    };
    let _ = std::fs::write(running_marker(&state), serde_json::json!({ "mode": format!("{mode:?}").to_lowercase(), "at": ow_core::now_secs() }).to_string());
    let mut finished: Option<(i32, std::time::Instant)> = None;
    let code = loop {
        let mut done = child.try_wait().map_err(|e| CmdError::new("spawn", e.to_string()))?.map(|s| s.code().unwrap_or(1));
        // OWEXIT is the script's own end; do not wait long for a slow process exit.
        if done.is_none() { if let Some((rc, at)) = finished { if at.elapsed() > Duration::from_secs(30) { done = Some(rc); } } }
        if done.is_some() { tokio::time::sleep(Duration::from_millis(500)).await; } // lines that land just after the exit
        for mut ev in follow(done.is_some()) {
            if let HostEvent::Line { text } = &ev { if noise(text) { continue; } }
            if let HostEvent::Finished { code } = ev { finished = Some((code, std::time::Instant::now())); applog(&state, &format!("node-host: {mode:?} script finished (OWEXIT {code})")); continue; }
            if let HostEvent::Link { url, opened } = &mut ev {
                if !link_opened && ow_core::api::is_centre_link(&state.centre, url) {
                    use tauri_plugin_opener::OpenerExt;
                    *opened = app.opener().open_url(url.clone(), None::<&str>).is_ok();
                    link_opened = *opened;
                }
            }
            if ev == HostEvent::Restart { let _ = std::fs::write(resume_flag(&state), b"1"); }
            if let HostEvent::Check { .. } = &ev { checks.push(ev.clone()); }
            if let HostEvent::Resume { what } = &ev { resume_what = Some(what.clone()); }
            if let HostEvent::Owner { port } = &ev { crate::owner::remember_port(&state, *port); }
            if let HostEvent::Node { no, id } = &ev { let (no, id) = (*no, id.clone()); save_saved(&state, |v| { v["node_no"] = no.into(); v["node_id"] = id.into(); }); }
            if let HostEvent::Check { id, status, .. } = &ev { if id == "autostart" || id == "power" { let (k, st) = (id.clone(), status.clone()); save_saved(&state, |v| { v[k] = st.into(); }); } }
            let _ = app.emit(EVENT, &ev);
        }
        if let Some(c) = done { break finished.map(|f| f.0).unwrap_or(c); }
        tokio::time::sleep(Duration::from_millis(400)).await;
    };
    let _ = std::fs::remove_file(running_marker(&state));
    if mode == Mode::Install && code != 3 { let _ = std::fs::remove_file(resume_flag(&state)); }
    if mode == Mode::Install {
        if code == 6 || resume_what.is_some() && code != 0 {
            let _ = std::fs::write(resume_install(&state), serde_json::json!({ "code": plan.code, "sha": plan.installer_sha256, "at": code_at, "what": resume_what.clone().unwrap_or_else(|| "docker".into()) }).to_string());
        } else { let _ = std::fs::remove_file(resume_install(&state)); }
    }
    // The last log lines (for the reason line and the centre report), scrubbed.
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("OWLINK")).map(scrub_line).collect();
    if lines.len() > 40 { lines.drain(..lines.len() - 40); }
    let reason = if code == 0 { String::new() } else {
        checks.iter().rev().find_map(|c| match c { HostEvent::Check { status, detail, .. } if status == "failed" => Some(scrub_line(detail)), _ => None })
            .or_else(|| lines.iter().rev().find(|l| !l.starts_with("OW")).cloned())
            .unwrap_or_else(|| format!("exit {code}"))
    };
    applog(&state, &format!("node-host: {mode:?} attempt {attempt} exit {code}{}", if reason.is_empty() { String::new() } else { format!(": {reason}") }));
    let sha = plan.host_scripts.as_ref().and_then(|h| match host { Host::Windows => h.windows.as_ref(), Host::Mac => h.mac.as_ref() })
        .map(|s| s.sha256.clone()).unwrap_or_default();
    crate::workspace::send_diagnostics(state.clone(), diagnostics_report(host, mode, attempt, &sha, code, &checks, &lines));
    {
        let (m, r) = (format!("{mode:?}").to_lowercase(), reason.clone());
        save_saved(&state, |v| {
            v["last"] = serde_json::json!({ "mode": m, "attempt": attempt, "exit": code, "reason": r, "at": ow_core::now_secs() });
            if mode == Mode::Install && code == 0 { v["installed_at"] = ow_core::now_secs().into(); if allow_power { v["power_consent"] = true.into(); } }
            if mode == Mode::Uninstall && code == 0 { *v = serde_json::json!({ "last": v["last"].clone() }); }
        });
    }
    let _ = app.emit(EVENT, &HostEvent::Summary { mode: format!("{mode:?}").to_lowercase(), attempt, reason });
    let _ = app.emit(EVENT, &HostEvent::Exit { code });
    Ok(code)
}

/// The centre diagnostics report for a check run (POST /api/desktop/v1/
/// diagnostics, kind node_host): one entry per OWCHECK line, plain English
/// details only (the scripts never print codes, tokens or keys).
fn diagnostics_report(host: Host, mode: Mode, attempt: u32, script_sha256: &str, exit: i32, checks: &[HostEvent], lines: &[String]) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = checks.iter().take(40).filter_map(|c| match c {
        HostEvent::Check { id, status, detail } => Some(serde_json::json!({
            "name": id, "ok": status != "failed", "status": status, "detail": scrub_line(detail.split('\t').next().unwrap_or(detail)) })),
        _ => None,
    }).collect();
    let failed = rows.iter().filter(|r| r["status"] == "failed").count();
    let warned = rows.iter().filter(|r| r["status"] == "warn").count();
    let result = if exit != 0 || failed > 0 { "failed" } else if warned > 0 { "warning" } else { "ok" };
    let m = format!("{mode:?}").to_lowercase();
    let summary = format!("node host {m} (attempt {attempt}): {} items, {failed} failed, {warned} notes, exit {exit}", rows.len());
    serde_json::json!({
        "kind": "node_host", "code": format!("node_host_{m}"), "mode": m, "attempt": attempt, "lines": lines, "app_version": env!("CARGO_PKG_VERSION"),
        "os": format!("{} {}", std::env::consts::OS, std::env::consts::ARCH), "result": result, "summary": summary,
        "node_host": { "host": if host == Host::Windows { "windows" } else { "mac" }, "script_sha256": script_sha256, "exit": exit },
        "checks": rows,
    })
}

/// Checks this computer (nothing is changed, no prompt).
#[tauri::command]
pub async fn node_host_check(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<i32> {
    run(app, state.inner().clone(), Mode::Check, false, None).await
}

/// Installs (or repairs) the node on this computer; asks for administrator rights.
#[tauri::command]
/// `machine`: send this computer's machine hash (centre -16, features.node_reattach);
/// `reattach`: the answer to 「接回原节点？」 after an install returned REATTACH_ASK.
pub async fn node_host_install(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, allow_power: Option<bool>, machine: Option<bool>, reattach: Option<bool>) -> CmdResult<i32> {
    run(app, state.inner().clone(), Mode::Install, allow_power.unwrap_or(false), Some((machine.unwrap_or(false), reattach))).await
}

/// Removes the node from this computer (after the owner removed it under 我的节点).
#[tauri::command]
pub async fn node_host_uninstall(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<i32> {
    run(app, state.inner().clone(), Mode::Uninstall, false, None).await
}

#[derive(Serialize)]
pub struct HostStatus {
    /// windows | mac | other
    pub host: String,
    /// The install waits for a Windows restart; continue it now.
    pub resume: bool,
    /// The install stopped until Docker is ready (「Docker 已就绪，继续部署」).
    pub resume_docker: bool,
    /// What this computer remembers about its node (state.json): node number/id, last
    /// run (mode, attempt, exit, reason, time), power consent, autostart row.
    pub saved: serde_json::Value,
}

/// The node container on this computer, read as the signed-in user (no admin prompt).
#[derive(Serialize, Default)]
pub struct HostNode {
    /// installed = the container exists
    pub installed: bool,
    /// running | exited | created | paused | … ("" when not installed or Docker is not running)
    pub status: String,
    /// Docker itself answered (false: Docker Desktop not running or not installed)
    pub docker: bool,
    /// From the in-container status probe when it exists: connected to the centre
    pub connected: Option<bool>,
    pub node_no: Option<u64>,
    pub node_id: Option<String>,
    /// The user may not use Docker yet (Windows: sign in again after the install).
    pub denied: bool,
    /// From the status probe (0.3.15; absent fields hide their rows): the centre's
    /// instance id (network onboarding link), whether the node joined the network
    /// (public address), and the running node version.
    pub instance_id: Option<String>,
    pub public_url: Option<String>,
    pub network_ready: Option<bool>,
    pub version: Option<String>,
    /// 0.3.38: Docker is installed but cannot start, and why: license | wsl | virt | disk ("" = just not running).
    pub docker_err: String,
}

/// 0.3.38: what Docker's own error says, in one word (each has its fix in the app).
pub fn docker_err_class(stderr: &str) -> &'static str {
    let e = stderr.to_ascii_lowercase();
    if e.contains("license") || e.contains("terms of service") || e.contains("subscription service agreement") { "license" }
    else if e.contains("wsl") { "wsl" }
    else if e.contains("virtualization") || e.contains("hypervisor") || e.contains("vt-x") || e.contains("hyper-v") { "virt" }
    else if e.contains("no space left") || e.contains("disk is full") || e.contains("not enough disk") { "disk" }
    else { "" }
}

/// Reads the in-container `openwises-node-status --json` line (field names vary by image).
fn read_status_json(n: &mut HostNode, v: &serde_json::Value) {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(String::from);
    n.connected = v.get("connected").and_then(|x| x.as_bool());
    n.node_no = v.get("node_no").and_then(|x| x.as_u64());
    n.node_id = s("node_id");
    // node_id is the instance UUID (centre onboarding link takes it as instance_id).
    n.instance_id = s("instance_id").or_else(|| n.node_id.clone());
    n.public_url = s("public_origin").or_else(|| s("public_url")).or_else(|| s("public_address"));
    // Joined = a public origin; images without the field (1.0.13) leave it unknown.
    n.network_ready = v.get("network_ready").and_then(|x| x.as_bool())
        .or_else(|| v.get("public_origin").map(|_| n.public_url.is_some()));
    n.version = s("version").or_else(|| s("node_version"));
}

const CONTAINER: &str = "openwises-node";

fn docker_bin() -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        vec![PathBuf::from(format!(r"{pf}\Docker\Docker\resources\bin\docker.exe"))]
    } else {
        let home = std::env::var("HOME").unwrap_or_default();
        vec![PathBuf::from("/Applications/Docker.app/Contents/Resources/bin/docker"), PathBuf::from(format!("{home}/Applications/Docker.app/Contents/Resources/bin/docker")), PathBuf::from("/usr/local/bin/docker"), PathBuf::from("/opt/homebrew/bin/docker"), PathBuf::from("/usr/bin/docker")]
    };
    candidates.into_iter().find(|p| p.exists()).or_else(|| ow_core::ssh::find_tool("docker"))
}

/// 0.3.38: Docker Desktop is installed (also when its command-line tool is not found yet): macOS
/// /Applications, ~/Applications or Spotlight; Windows Program Files or its service.
fn docker_app_present() -> bool {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_default();
        if std::path::Path::new("/Applications/Docker.app").exists() || std::path::Path::new(&format!("{home}/Applications/Docker.app")).exists() { return true; }
        return std::process::Command::new("mdfind").args(["kMDItemCFBundleIdentifier == 'com.docker.docker'"]).output().map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty()).unwrap_or(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        for v in ["ProgramFiles", "ProgramW6432"] {
            if let Ok(pf) = std::env::var(v) { if std::path::Path::new(&format!(r"{pf}\Docker\Docker\Docker Desktop.exe")).exists() { return true; } }
        }
        return std::process::Command::new("sc").args(["query", "com.docker.service"]).creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false);
    }
    #[allow(unreachable_code)]
    false
}

async fn docker(args: &[&str], secs: u64) -> Option<(i32, String)> {
    docker_full(args, secs).await.map(|(c, o, _)| (c, o))
}

async fn docker_full(args: &[&str], secs: u64) -> Option<(i32, String, String)> {
    let bin = docker_bin()?;
    let mut c = tokio::process::Command::new(bin);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    { c.creation_flags(0x0800_0000); }
    let out = tokio::time::timeout(Duration::from_secs(secs), c.output()).await.ok()?.ok()?;
    Some((out.status.code().unwrap_or(1), String::from_utf8_lossy(&out.stdout).trim().to_string(), String::from_utf8_lossy(&out.stderr).to_string()))
}

/// 本机节点: container state, plus connected / node number from the in-container probe when present.
#[tauri::command]
pub async fn node_host_node() -> HostNode {
    let mut n = HostNode::default();
    match docker_full(&["version", "--format", "{{.Server.Version}}"], 8).await {
        Some((0, v, _)) if !v.is_empty() => n.docker = true,
        // Windows: docker-users membership takes effect at the next sign-in.
        Some((_, _, e)) if e.to_ascii_lowercase().contains("access is denied") || e.to_ascii_lowercase().contains("permission denied") => { n.denied = true; return n; }
        Some((_, _, e)) => { n.docker_err = docker_err_class(&e).into(); return n; }
        _ => return n,
    }
    let Some((code, out)) = docker(&["inspect", "-f", "{{.State.Status}}", CONTAINER], 8).await else { return n };
    if code == 0 && !out.is_empty() { n.installed = true; n.status = out.lines().next().unwrap_or("").to_string(); }
    if n.status == "running" {
        if let Some((0, j)) = docker(&["exec", CONTAINER, "sh", "-c", "command -v openwises-node-status >/dev/null && openwises-node-status --json"], 8).await {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(j.lines().last().unwrap_or("")) {
                read_status_json(&mut n, &v);
            }
        }
    }
    n
}

/// 停止 / 启动 the node container (Docker Desktop needs no admin rights for this).
#[tauri::command]
pub async fn node_host_power(state: State<'_, Arc<AppState>>, start: bool) -> CmdResult<bool> {
    let (code, _) = docker(&[if start { "start" } else { "stop" }, CONTAINER], 60).await
        .ok_or_else(|| CmdError::text("docker", &state.lang(), "Docker Desktop 没有运行。", "Docker Desktop is not running."))?;
    applog(&state, &format!("node-host: container {} exit {code}", if start { "start" } else { "stop" }));
    Ok(code == 0)
}

fn state_file(state: &AppState) -> PathBuf { dir(state).join("state.json") }

/// 0.3.34 成为分享者 step ①: the node on THIS computer, from the real environment (cached 30 s).
/// state: no_docker | docker_off | not_deployed | removed | deploying | error | running.
#[derive(Serialize, Clone, Default)]
pub struct LocalNode {
    pub state: String,
    pub node_no: Option<u64>,
    pub instance_id: Option<String>,
    /// error: a short reason (container status / health / not connected)
    pub reason: String,
    /// mac | windows | linux, and the CPU (Docker Desktop download per arch)
    pub os: &'static str,
    pub arch: &'static str,
    /// Linux: a native node service instead of a container
    pub native: bool,
}

fn local_cache() -> &'static std::sync::Mutex<Option<(std::time::Instant, LocalNode)>> {
    static C: std::sync::OnceLock<std::sync::Mutex<Option<(std::time::Instant, LocalNode)>>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Pure: the state from what was found (unit-tested).
pub fn local_state(docker_installed: bool, n: &HostNode, saved_installed: bool, native_active: bool) -> (String, String) {
    if native_active { return ("running".into(), String::new()); }
    if n.denied { return ("docker_off".into(), "denied".into()); }
    if !docker_installed { return (if saved_installed { "removed" } else { "no_docker" }.into(), String::new()); }
    if !n.docker { return if n.docker_err.is_empty() { ("docker_off".into(), String::new()) } else { ("docker_error".into(), n.docker_err.clone()) }; }
    if !n.installed { return (if saved_installed { "removed" } else { "not_deployed" }.into(), String::new()); }
    match n.status.as_str() {
        "running" if n.connected == Some(false) => ("error".into(), "not_connected".into()),
        "running" => ("running".into(), String::new()),
        "created" | "restarting" => ("deploying".into(), String::new()),
        other => ("error".into(), if other.is_empty() { "unknown".into() } else { other.to_string() }),
    }
}

#[tauri::command]
pub async fn local_node(state: State<'_, Arc<AppState>>, force: Option<bool>) -> CmdResult<LocalNode> {
    if !force.unwrap_or(false) {
        if let Some((t, v)) = local_cache().lock().unwrap().as_ref() { if t.elapsed() < Duration::from_secs(30) { return Ok(v.clone()); } }
    }
    let os = if cfg!(target_os = "macos") { "mac" } else if cfg!(windows) { "windows" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let saved = load_saved(&state);
    let saved_installed = saved.get("installed_at").is_some();
    // e2e: a fake local environment (debug builds only).
    #[cfg(debug_assertions)]
    if let Ok(f) = std::env::var("OPENWISES_E2E_LOCAL_NODE") {
        if !f.is_empty() {
            let (st, reason) = match f.as_str() { "error" => ("error", "exited"), s if s.starts_with("docker_error:") => ("docker_error", &s[13..]), s => (s, "") };
            let id = std::env::var("OPENWISES_E2E_LOCAL_NODE_ID").ok().filter(|x| !x.is_empty()).unwrap_or_else(|| "i12".into());
            let v = LocalNode { state: st.into(), node_no: (st == "running").then_some(if id == "i9" { 9 } else { 12 }), instance_id: (st == "running").then_some(id), reason: reason.into(), os, arch, native: false };
            return Ok(v);
        }
    }
    let native_active = cfg!(target_os = "linux") && tokio::process::Command::new("systemctl").args(["is-active", "--quiet", "openwises-node"]).status().await.map(|s| s.success()).unwrap_or(false);
    let n = if native_active { HostNode::default() } else { node_host_node().await };
    let (st, reason) = local_state(docker_bin().is_some() || docker_app_present(), &n, saved_installed, native_active);
    let no = n.node_no.or_else(|| saved.get("node_no").and_then(|x| x.as_u64()));
    let v = LocalNode { state: st, node_no: no, instance_id: n.instance_id.clone().or_else(|| saved.get("node_id").and_then(|x| x.as_str()).map(String::from)), reason, os, arch, native: native_active };
    *local_cache().lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    Ok(v)
}

/// 「打开 Docker」: starts Docker Desktop.
#[tauri::command]
pub async fn docker_open(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let lang = state.lang();
    let fail = || CmdError::text("docker", &lang, "无法打开 Docker，请手动启动 Docker Desktop。", "Could not open Docker. Start Docker Desktop yourself.");
    // e2e: a fake local environment opens nothing (debug builds only).
    #[cfg(debug_assertions)]
    if std::env::var("OPENWISES_E2E_LOCAL_NODE").is_ok_and(|v| !v.is_empty()) { return Ok(()); }
    #[cfg(target_os = "macos")]
    { tokio::process::Command::new("open").args(["-a", "Docker"]).status().await.map_err(|_| fail())?; }
    #[cfg(windows)]
    {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        tokio::process::Command::new(format!(r"{pf}\Docker\Docker\Docker Desktop.exe")).spawn().map_err(|_| fail())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    { return Err(fail()); }
    *local_cache().lock().unwrap() = None;
    Ok(())
}

/// 「安装 Docker Desktop ↗」: the official download for this system (Apple silicon or Intel).
#[tauri::command]
pub fn docker_download(app: tauri::AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let url = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { "https://desktop.docker.com/mac/main/arm64/Docker.dmg" } else { "https://desktop.docker.com/mac/main/amd64/Docker.dmg" }
    } else if cfg!(windows) { "https://desktop.docker.com/win/main/amd64/Docker%20Desktop%20Installer.exe" } else { "https://docs.docker.com/engine/install/" };
    app.opener().open_url(url, None::<&str>).map_err(|e| CmdError::new("open", e.to_string()))
}
fn load_saved(state: &AppState) -> serde_json::Value {
    std::fs::read_to_string(state_file(state)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::json!({}))
}
fn save_saved(state: &AppState, f: impl FnOnce(&mut serde_json::Value)) {
    let mut v = load_saved(state);
    f(&mut v);
    let _ = std::fs::create_dir_all(dir(state));
    let _ = std::fs::write(state_file(state), v.to_string());
}

/// Opens the system page for automatic sign-in (auto-login row).
#[tauri::command]
pub fn node_host_open_login_settings(app: tauri::AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let url = if cfg!(windows) { "ms-settings:signinoptions" } else { "x-apple.systempreferences:com.apple.Users-Groups-Settings.extension" };
    app.opener().open_url(url, None::<&str>).map_err(|e| CmdError::new("open", e.to_string()))
}

/// Opens the newest run log in the system viewer (「查看完整日志」).
#[tauri::command]
pub fn node_host_open_log(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let p = latest_log(&state).ok_or_else(|| CmdError::new("no_log", "no log"))?;
    app.opener().open_path(p.to_string_lossy().to_string(), None::<&str>).map_err(|e| CmdError::new("open", e.to_string()))
}

/// The newest run log for 复制: noise dropped, codes, links, home path and user name removed.
#[tauri::command]
pub fn node_host_log_text(state: State<'_, Arc<AppState>>) -> String {
    let text = latest_log(&state).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let lines: Vec<String> = text.lines().filter(|l| !noise(l) && !l.starts_with("OWLINK")).map(scrub_line).collect();
    crate::workspace::scrub_report(serde_json::Value::from(lines.join("\n"))).as_str().unwrap_or("").to_string()
}

#[tauri::command]
pub fn node_host_status(state: State<'_, Arc<AppState>>) -> HostStatus {
    // A run that never finished (the app was closed or restarted mid-run): say so once.
    if let Ok(t) = std::fs::read_to_string(running_marker(&state)) {
        let mode = serde_json::from_str::<serde_json::Value>(&t).ok().and_then(|v| v.get("mode").and_then(|m| m.as_str()).map(String::from)).unwrap_or_else(|| "install".into());
        applog(&state, &format!("node-host: {mode} exit unknown (app restarted)"));
        let _ = std::fs::remove_file(running_marker(&state));
    }
    let host = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "other" };
    HostStatus { host: host.into(), resume: resume_flag(&state).exists(), resume_docker: saved_resume(&state).is_some(), saved: load_saved(&state) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_state_follows_the_real_environment() {
        let mut n = super::HostNode::default();
        assert_eq!(super::local_state(false, &n, false, false).0, "no_docker");
        assert_eq!(super::local_state(true, &n, false, false).0, "docker_off");
        let e = super::HostNode { docker_err: super::docker_err_class("WSL 2 installation is incomplete.").into(), ..Default::default() };
        assert_eq!(super::local_state(true, &e, false, false), ("docker_error".into(), "wsl".into()));
        assert_eq!(super::docker_err_class("Virtualization support not detected"), "virt");
        assert_eq!(super::docker_err_class("You must accept the Docker Subscription Service Agreement"), "license");
        assert_eq!(super::docker_err_class("error during connect: open //./pipe/docker_engine"), "");
        n.docker = true;
        assert_eq!(super::local_state(true, &n, false, false).0, "not_deployed");
        assert_eq!(super::local_state(true, &n, true, false).0, "removed", "container gone after an install here");
        n.installed = true; n.status = "running".into();
        assert_eq!(super::local_state(true, &n, true, false).0, "running");
        n.connected = Some(false);
        assert_eq!(super::local_state(true, &n, true, false), ("error".to_string(), "not_connected".to_string()));
        n.connected = None; n.status = "exited".into();
        assert_eq!(super::local_state(true, &n, true, false), ("error".to_string(), "exited".to_string()));
        n.status = "created".into();
        assert_eq!(super::local_state(true, &n, true, false).0, "deploying");
        assert_eq!(super::local_state(false, &super::HostNode::default(), false, true).0, "running", "Linux native service");
    }
    use super::*;

    #[test]
    fn status_json_fields_are_read_defensively() {
        let mut n = HostNode::default();
        // node 1.0.13: no public_origin / version -> rows hidden.
        read_status_json(&mut n, &serde_json::json!({"connected": true, "node_no": 7, "node_id": "6f1c0d9e-uuid"}));
        assert_eq!((n.node_no, n.instance_id.as_deref(), n.version, n.network_ready), (Some(7), Some("6f1c0d9e-uuid"), None, None));
        // node 1.0.14, joined.
        let mut m = HostNode::default();
        read_status_json(&mut m, &serde_json::json!({"node_id": "u1", "public_origin": "https://ows7.openwises.com", "version": "1.0.14"}));
        assert_eq!((m.instance_id.as_deref(), m.network_ready, m.public_url.as_deref(), m.version.as_deref()), (Some("u1"), Some(true), Some("https://ows7.openwises.com"), Some("1.0.14")));
        // node 1.0.14, not joined yet.
        let mut k = HostNode::default();
        read_status_json(&mut k, &serde_json::json!({"node_id": "u2", "public_origin": null, "version": "1.0.14"}));
        assert_eq!((k.network_ready, k.public_url), (Some(false), None));
    }

    #[test]
    fn parses_machine_lines() {
        assert_eq!(parse_line("OWCHECK wsl repaired WSL updated to 3.0.5\r\n"),
            HostEvent::Check { id: "wsl".into(), status: "repaired".into(), detail: "WSL updated to 3.0.5".into() });
        assert_eq!(parse_line("OWCHECK node.disk ok 120 GB free"),
            HostEvent::Check { id: "node.disk".into(), status: "ok".into(), detail: "120 GB free".into() });
        assert!(matches!(parse_line("OWCHECK wsl fixed x"), HostEvent::Line { .. }));
        assert!(matches!(parse_line("OWCHECK w$l ok x"), HostEvent::Line { .. }));
        assert_eq!(parse_line("OWLINK https://openwises.com/device?c=AB"), HostEvent::Link { url: "https://openwises.com/device?c=AB".into(), opened: false });
        assert!(matches!(parse_line("OWLINK http://x"), HostEvent::Line { .. }));
        assert!(matches!(parse_line("OWLINK https://a b"), HostEvent::Line { .. }));
        assert_eq!(parse_line("OWRESTART"), HostEvent::Restart);
        assert_eq!(parse_line("OWDONE connected"), HostEvent::Done { state: "connected".into() });
        assert!(matches!(parse_line("[✓] 内存 16 GB / 16 GB memory"), HostEvent::Line { .. }));
    }

    #[test]
    fn args_per_host() {
        let code = format!("owi_{}", "a".repeat(32));
        let sha = "b".repeat(64);
        assert_eq!(script_args(Host::Windows, Mode::Install, &code, &sha, false), vec!["-Code".to_string(), code.clone(), "-InstallerSha256".into(), sha.clone()]);
        assert_eq!(script_args(Host::Windows, Mode::Install, "", &sha, false), vec!["-InstallerSha256".to_string(), sha.clone()]);
        assert_eq!(script_args(Host::Mac, Mode::Install, &code, &sha, false), vec!["--yes".to_string(), code.clone(), sha.clone()]);
        assert_eq!(script_args(Host::Mac, Mode::Uninstall, "", "", false), vec!["--uninstall".to_string(), "--yes".into()]);
        assert_eq!(script_args(Host::Windows, Mode::Check, "", "", false), vec!["-CheckOnly".to_string()]);
        assert_eq!(script_args(Host::Mac, Mode::Install, &code, &sha, true), vec!["--allow-power".to_string(), "--yes".into(), code.clone(), sha.clone()]);
        assert_eq!(script_args(Host::Windows, Mode::Install, "", &sha, true)[0], "-AllowPower");
        assert!(!valid_code("owi_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA") && !valid_code("owi_1") && valid_code(&code));
    }

    #[test]
    fn diagnostics_shape() {
        let checks = vec![
            parse_line("OWCHECK os ok Windows build 22631"),
            parse_line("OWCHECK proxy warn proxy software found (system proxy 127.0.0.1:10808)"),
            parse_line("OWCHECK tunnel failed Cannot reach Cloudflare"),
            parse_line("plain line"),
        ];
        let r = diagnostics_report(Host::Windows, Mode::Check, 1, &"a".repeat(64), 1, &checks, &[]);
        assert_eq!(r["kind"], "node_host");
        assert_eq!(r["code"], "node_host_check");
        assert_eq!(r["result"], "failed");
        assert_eq!(r["node_host"]["host"], "windows");
        assert_eq!(r["checks"].as_array().unwrap().len(), 3);
        assert_eq!(r["checks"][2]["ok"], false);
        assert_eq!(r["checks"][1]["status"], "warn");
        let ok = diagnostics_report(Host::Mac, Mode::Check, 1, "", 0, &checks[..1], &[]);
        assert_eq!(ok["result"], "ok");
        let inst = diagnostics_report(Host::Mac, Mode::Install, 2, "", 6, &[], &[scrub_line("claim owi_0123456789abcdef0123456789abcdef via https://openwises.com/device?c=XY")]);
        assert_eq!(inst["code"], "node_host_install");
        assert_eq!(inst["attempt"], 2);
        assert_eq!(inst["lines"][0], "claim owi_<redacted> via <url>");
        assert_eq!(parse_line("OWRESUME docker"), HostEvent::Resume { what: "docker".into() });
        assert_eq!(parse_line("OWEXIT 6"), HostEvent::Finished { code: 6 });
        assert_eq!(parse_line("OWNODE 7 nd_abc123"), HostEvent::Node { no: 7, id: "nd_abc123".into() });
        assert_eq!(parse_line("OWOWNER port=18768"), HostEvent::Owner { port: 18768 });
        assert!(matches!(parse_line("OWOWNER port=80"), HostEvent::Line { .. }));
        assert!(matches!(parse_line("OWNODE x y"), HostEvent::Line { .. }));
        assert_eq!(parse_line("OWSAY 正在下载\tDownloading"), HostEvent::Say { zh: "正在下载".into(), en: "Downloading".into() });
        assert!(noise("sudo: alice : TTY=unknown ; PWD=/ ; USER=root ; COMMAND=/bin/launchctl") && noise("pam_unix(sudo:session): session opened for user root") && !noise("OWCHECK docker ok"));
    }

    #[test]
    fn sharer_paths_are_allowlisted() {
        for ok in ["nodes/i-1/plans", "nodes/abc_9/plans/suggest?family=codex", "nodes/x/plans/publish", "nodes/x/upstream/claude/start", "nodes/x/upstream/gemini/start", "nodes/x/plans/suggest?family=deepseek", "nodes/x/upstream/codex/status?session=a.b-c_d~e", "sharer/seats/pending", "sharer/seats/ms_1/pending-cancel", "sharer/seats/ms_1/hide", "sharer/nodes/i-1/seats", "sharer/nodes/i-1/seats/clean-ended", "sharer/nodes/i-1/plans/np_abc123/delete"] { assert!(sharer_path_ok(ok), "{ok}"); }
        assert!(openwises_site("https://ows1.openwises.com/sso?x=1") && openwises_site("https://openwises.com/a"));
        assert!(!openwises_site("http://ows1.openwises.com/") && !openwises_site("https://evil-openwises.com/") && !openwises_site("https://openwises.com.evil.io/") && !openwises_site("https://x.openwises.com:8443/"));
        for bad in ["nodes/../me", "nodes//plans", "nodes/x/plans/../../me", "nodes/x/upstream/BAD/start", "nodes/x/upstream//start", "nodes/x/plans?family=BAD", "nodes/x/plans?lang=zh&x=1", "me", "nodes/x/upstream/claude/status?session=a/b", "nodes/x y/plans", "sharer/seats/../hide", "sharer/nodes/i-1/plans//delete", "sharer/nodes/i-1/plans/p1/../../me/delete", "sharer/nodes/../seats/clean-ended"] { assert!(!sharer_path_ok(bad), "{bad}"); }
    }

    #[test]
    fn machine_hash_is_the_node_formula() {
        // Same value as the Linux node.sh and the PowerShell host script (checked on the Windows VM).
        assert_eq!(machine_hash("abc-def", "4c4c4544-0042").as_deref(), Some("254b5d3c11f43ae39d7558ec6d4c5781a1568a000c9c72def788a7108a53a39d"));
        assert_eq!(machine_hash("", ""), None);
        let p: Plan = serde_json::from_str(r#"{"reattach_offer":{"node_no":7,"name":"Mac mini"}}"#).unwrap();
        assert!(p.code.is_empty() && p.reattach_offer == Some(ReattachOffer { node_no: 7, name: "Mac mini".into() }));
    }

    #[test]
    fn quoting() {
        assert_eq!(ps_quote("C:\\Users\\o'b\\x.ps1"), "'C:\\Users\\o''b\\x.ps1'");
        assert_eq!(sh_quote("/Users/o'b/x.sh"), "'/Users/o'\\''b/x.sh'");
        assert_eq!(encoded("ab"), "YQBiAA==");
    }
}

/// Open a node admin or sharer management page in an in-app WebviewWindow
/// (strictly limited to https://openwises.com and https://*.openwises.com).
#[tauri::command]
pub async fn open_node_admin(app: tauri::AppHandle, url: String, title: Option<String>) -> CmdResult<()> {
    let parsed = url::Url::parse(&url).map_err(|_| CmdError::new("bad_url", "Invalid URL"))?;
    let host = parsed.host_str().unwrap_or("");
    if parsed.scheme() != "https" || !(host == "openwises.com" || host.ends_with(".openwises.com")) {
        return Err(CmdError::new("bad_url", "Only openwises.com URLs are allowed"));
    }
    let label = "node-admin";
    if let Some(w) = tauri::Manager::get_webview_window(&app, label) {
        let _ = w.navigate(parsed);
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let win_title = title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "OpenWises Node Admin".into());
    tauri::WebviewWindowBuilder::new(&app, label, tauri::WebviewUrl::External(parsed))
        .title(&win_title)
        .inner_size(1200.0, 820.0)
        .min_inner_size(860.0, 600.0)
        .center()
        .build()
        .map_err(|e| CmdError::new("window", e.to_string()))?;
    Ok(())
}
