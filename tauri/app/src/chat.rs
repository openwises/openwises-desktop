//! Chat: the window's 「对话」 view on top of `ow-chat`.
//!
//! - 0.3.58 local-first: history, memory and caches live on this
//!   computer (app data dir), sealed with the account's data key (OS keychain).
//!   The user's cloud workspace (`~/.openwises/`) gets an encrypted copy only while
//!   「同步对话到云端」 is on (off by default). On the first run of 0.3.58 the cloud
//!   history of each seat is copied here once; the cloud copy is never touched.
//! - Model calls go to the node gateway through the workspace (SSH forward),
//!   with the seat key the workspace already has (read into memory only).
//! - A new device gets the data key from a signed-in device (centre relays a
//!   sealed envelope; see `ow_chat::handoff`).
use crate::services::{access_token, AppState, CmdError, CmdResult, Conn};
use crate::workspace::ssh_path_text;
use ow_chat::crypto::DataKey;
use ow_chat::gateway::{self, Gateway, GatewayEnv, ModelInfo, Route};
use ow_chat::handoff::{self, Centre, HandoffError, Requester};
use ow_chat::llm::{self, Part, Prompt, StreamEvent, Turn};
use ow_chat::record::{AttRef, Message, Proposal};
use ow_chat::store::{DirStore, Shell, ShellOutput, ShellStore, StoreError, StoreResult};
use ow_chat::sync::{self, KeyState, Seen, SyncError};
use ow_chat::vault::{ConvSummary, ExportLabels, Vault};
use ow_core::ssh::{self, SshFiles};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::State;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

const KEYRING_SERVICE: &str = "com.openwises.desktop";
const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_TEXT_FILE: usize = 512 * 1024;
const MAX_ATTACHMENTS: usize = 10;

// ------------------------------------------------------------------ messages

fn tr(lang: &str, zh: &str, en: &str) -> String {
    if lang == "zh" { zh } else { en }.to_string()
}

fn err(code: &str, lang: &str) -> CmdError {
    let (zh, en) = match code {
        "not_connected" => ("请先在「我的席位」连接这个节点。", "Connect this node in My seats first."),
        "need_key" => ("这台电脑还没有你的对话密钥，请在已登录的设备上批准。", "This computer does not have your chat key yet. Approve it on a signed-in device."),
        "key_mismatch" => ("这台电脑的对话密钥与云端历史不一致。", "This computer's chat key does not match your history in the cloud."),
        "subscription_ended" => ("订阅已结束或不可用，可以查看历史，但不能发送新消息。", "The subscription has ended or is not usable. You can read your history but not send new messages."),
        "no_conversation" => ("找不到这个对话。", "Conversation not found."),
        "busy" => ("这个对话正在回复，请先停止或稍等。", "This conversation is still replying. Stop it or wait a moment."),
        "attachment" => ("附件不支持或太大（图片 5 MB、文本 512 KB 以内，最多 10 个）。", "Attachment not supported or too large (images up to 5 MB, text files up to 512 KB, at most 10)."),
        "gateway_env" => ("工作区里没有找到节点网关的设置。请联系节点。", "The workspace has no node gateway settings. Contact the node."),
        "gateway_forward" => ("无法通过工作区连接节点网关。", "Could not reach the node gateway through your workspace."),
        "gateway_refused" => ("节点网关拒绝了请求（订阅已结束、密钥已更换或该模型不可用）。", "The node gateway refused the request (subscription ended, key changed or the model is not allowed)."),
        "gateway_limited" => ("已达到套餐的用量上限，请稍后再试。", "You have reached your plan's usage limit. Try again later."),
        "gateway_model" => ("这个模型当前不可用，请换一个。", "This model is not available now. Pick another one."),
        "gateway_network" => ("与节点网关的连接中断了，请重试。", "The connection to the node gateway was interrupted. Try again."),
        "gateway_error" => ("节点网关返回了错误，请稍后重试。", "The node gateway returned an error. Try again shortly."),
        "store" => ("无法读写对话记录，请检查连接后重试。", "Could not read or write your chats. Check the connection and try again."),
        "keychain" => ("无法使用系统钥匙串保存对话密钥。", "Could not use the system keychain for the chat key."),
        "handoff" => ("密钥转交失败，请重试。", "The key transfer failed. Try again."),
        "handoff_expired" => ("请求已过期（10 分钟），请重新发起。", "The request expired (10 minutes). Start again."),
        "handoff_denied" => ("另一台设备拒绝了这个请求。", "The other device denied this request."),
        "handoff_scope" => ("需要重新登录一次以允许转交对话密钥。", "Sign in again once to allow transferring the chat key."),
        "export" => ("导出失败。", "Export failed."),
        _ => ("操作失败，请重试。", "Something went wrong. Try again."),
    };
    CmdError::text(code, lang, zh, en)
}

// ------------------------------------------------------------------ device settings (plain, no content)

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Device {
    id: String,
    /// 「同步到本机」: keep a sealed local copy. Default on (visible toggle).
    sync_local: bool,
    /// Last signed-in account (to find the key when the centre is unreachable).
    account: String,
    /// 0.3.58: 「同步对话到云端」 (off by default; the local copy is always kept while off).
    cloud_sync: bool,
    /// 0.3.58: seats whose cloud history was copied to this computer once.
    migrated: Vec<String>,
}

impl Default for Device {
    fn default() -> Self {
        Device { id: ow_chat::record::new_id(), sync_local: true, account: String::new(), cloud_sync: false, migrated: Vec::new() }
    }
}

pub(crate) fn write_private_pub(path: &PathBuf, body: &[u8]) -> std::io::Result<()> { write_private(path, body) }

fn write_private(path: &PathBuf, body: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        use std::io::Write;
        o.open(&tmp)?.write_all(body)?;
    }
    std::fs::rename(&tmp, path)
}

// ------------------------------------------------------------------ data key (keychain)

fn key_entry(account: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("chat-key:{account}")).ok()
}

fn key_fallback(state: &AppState, account: &str) -> PathBuf {
    state.data_dir.join(format!("chat-key-{}", account.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>()))
}

/// The OS keychain; a file readable only by this user when no keychain service
/// runs (headless Linux), the same rule as the sign-in.
fn load_key(state: &AppState, account: &str) -> Option<DataKey> {
    if let Some(e) = key_entry(account) {
        if let Ok(s) = e.get_password() {
            let s = Zeroizing::new(s);
            if let Some(k) = DataKey::from_secret_text(&s) {
                return Some(k);
            }
        }
    }
    let s = Zeroizing::new(std::fs::read_to_string(key_fallback(state, account)).ok()?);
    DataKey::from_secret_text(&s)
}

fn save_key(state: &AppState, account: &str, key: &DataKey) -> bool {
    let text = Zeroizing::new(key.to_secret_text());
    if key_entry(account).map(|e| e.set_password(&text).is_ok()).unwrap_or(false) {
        let _ = std::fs::remove_file(key_fallback(state, account));
        return true;
    }
    write_private(&key_fallback(state, account), text.as_bytes()).is_ok()
}

fn delete_key(state: &AppState, account: &str) {
    if let Some(e) = key_entry(account) {
        let _ = e.delete_credential();
    }
    let _ = std::fs::remove_file(key_fallback(state, account));
}

// ------------------------------------------------------------------ the workspace shell (binary stdin/stdout)

struct SshShell {
    known_hosts: PathBuf,
    conn: Conn,
}

impl Shell for SshShell {
    async fn run(&self, command: &str, stdin: Option<Vec<u8>>) -> StoreResult<ShellOutput> {
        let (bin, pre) = crate::nssh::ssh_cmd().ok_or_else(|| StoreError::Unreachable("ssh".into()))?;
        let kh = ssh_path_text(&self.known_hosts);
        let key = ssh_path_text(&self.conn.key_file);
        let args = ssh::ssh_args(&self.conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, command, false).map_err(|_| StoreError::Failed("args".into()))?;
        let mut cmd = tokio::process::Command::new(bin);
        cmd.args(&pre).args(&args).env_clear().envs(ssh::child_env()).env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|_| StoreError::Unreachable("spawn".into()))?;
        let mut sin = child.stdin.take();
        let mut sout = child.stdout.take().expect("piped");
        let mut serr = child.stderr.take().expect("piped");
        let data = stdin.unwrap_or_default();
        let work = async {
            let w = async {
                if let Some(s) = sin.as_mut() {
                    let _ = s.write_all(&data).await;
                }
                drop(sin.take());
            };
            let r1 = async {
                let mut b = Vec::new();
                let _ = (&mut sout).take(512 * 1024 * 1024).read_to_end(&mut b).await;
                b
            };
            let r2 = async {
                let mut b = Vec::new();
                let _ = (&mut serr).take(65536).read_to_end(&mut b).await;
                b
            };
            let (_, o, e) = tokio::join!(w, r1, r2);
            (child.wait().await, o, e)
        };
        match tokio::time::timeout(Duration::from_secs(300), work).await {
            Ok((status, o, e)) => {
                let code = status.ok().and_then(|s| s.code());
                let stderr = String::from_utf8_lossy(&e).into_owned();
                if code == Some(255) {
                    return Err(StoreError::Unreachable(ssh::classify(&stderr).into()));
                }
                Ok(ShellOutput { code, stdout: o, stderr })
            }
            Err(_) => Err(StoreError::Unreachable("timeout".into())),
        }
    }
}

// ------------------------------------------------------------------ gateway through the workspace

struct GatewayConn {
    gw: Gateway,
    _forward: tokio::process::Child,
}

/// `ssh -N -L` (IP gateway) or `ssh -N -D` (named gateway) over the hardened options.
pub(crate) async fn open_forward(state: &AppState, conn: &Conn, target: Option<(String, u16)>) -> CmdResult<(tokio::process::Child, u16)> {
    let lang = state.lang();
    let local_port = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|_| err("gateway_forward", &lang))?;
    let (bin, pre) = crate::nssh::ssh_cmd().ok_or_else(|| err("gateway_forward", &lang))?;
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let files = SshFiles { key: &key, known_hosts: &kh };
    let args = match &target {
        Some((h, p)) => ssh::forward_args(&conn.endpoint, &files, local_port, h, *p),
        // A SOCKS forward: the same options, `-D 127.0.0.1:<port>` instead of `-L`.
        None => ssh::forward_args(&conn.endpoint, &files, local_port, "127.0.0.1", 9).map(|mut a| {
            if let Some(i) = a.iter().position(|x| x == "-L") {
                a[i] = "-D".into();
                a[i + 1] = format!("127.0.0.1:{local_port}");
            }
            a
        }),
    }
    .map_err(|_| err("gateway_forward", &lang))?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(&pre).args(&args).env_clear().envs(ssh::child_env()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|_| err("gateway_forward", &lang))?;
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", local_port)).await.is_ok() {
            return Ok((child, local_port));
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.kill().await;
    Err(err("gateway_forward", &lang))
}

/// The seat's gateway settings and key, read from the seat (the key stays in memory).
pub(crate) async fn gateway_env(state: &AppState, conn: &Conn) -> CmdResult<(GatewayEnv, Zeroizing<String>)> {
    let lang = state.lang();
    let shell = SshShell { known_hosts: state.known_hosts_file(), conn: conn.clone() };
    let out = shell.run(gateway::ENV_COMMAND, None).await.map_err(|_| err("gateway_forward", &lang))?;
    let text = Zeroizing::new(String::from_utf8_lossy(&out.stdout).into_owned());
    gateway::parse_env(&text).ok_or_else(|| err("gateway_env", &lang))
}

async fn connect_gateway(state: &AppState, conn: &Conn) -> CmdResult<GatewayConn> {
    let (env, key): (GatewayEnv, Zeroizing<String>) = gateway_env(state, conn).await?;
    let lang = state.lang();
    let (target_a, target_o) = (gateway::forward_target(&env.anthropic_base), gateway::forward_target(&env.openai_base));
    let (Some(ta), Some(to)) = (target_a, target_o) else { return Err(err("gateway_env", &lang)) };
    let ip_both = gateway::needs_port_forward(&env.anthropic_base) && gateway::needs_port_forward(&env.openai_base) && ta == to;
    let (child, port) = open_forward(state, conn, if ip_both { Some(ta) } else { None }).await?;
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
    let route = if ip_both { Route::Port(addr) } else { Route::Socks(addr) };
    let gw = Gateway::new(env, key, route).map_err(|_| err("gateway_forward", &lang))?;
    Ok(GatewayConn { gw, _forward: child })
}

// ------------------------------------------------------------------ sessions

struct Inner {
    key: DataKey,
    vault: Vault,
    seen: Seen,
    local: Option<DirStore>,
    conn: Option<Conn>,
    gateway: Option<Arc<GatewayConn>>,
    skipped: usize,
    /// 0.3.58: write to the cloud workspace too (「同步对话到云端」).
    cloud: bool,
}

struct Session {
    inner: Mutex<Inner>,
    cancels: StdMutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
}

pub struct KeyRequest {
    sub_id: String,
    id: String,
    expires_at: i64,
    requester: Requester,
}

#[derive(Default)]
pub struct ChatState {
    sessions: StdMutex<HashMap<String, Arc<Session>>>,
    device: StdMutex<Option<Device>>,
    request: StdMutex<Option<Arc<KeyRequest>>>,
}

impl ChatState {
    fn device(&self, state: &AppState) -> Device {
        let mut g = self.device.lock().unwrap();
        if let Some(d) = g.as_ref() {
            return d.clone();
        }
        let file = state.data_dir.join("chat-device.json");
        let d: Device = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let _ = write_private(&file, serde_json::to_string(&d).unwrap().as_bytes());
        *g = Some(d.clone());
        d
    }
    fn set_device(&self, state: &AppState, f: impl FnOnce(&mut Device)) -> Device {
        let mut d = self.device(state);
        f(&mut d);
        let _ = write_private(&state.data_dir.join("chat-device.json"), serde_json::to_string(&d).unwrap().as_bytes());
        *self.device.lock().unwrap() = Some(d.clone());
        d
    }
    fn session(&self, sub_id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().unwrap().get(sub_id).cloned()
    }
}

fn local_dir(state: &AppState, sub_id: &str) -> PathBuf {
    state.data_dir.join("chat").join(sub_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>())
}

async fn account_id(state: &AppState, chat: &ChatState) -> CmdResult<String> {
    let lang = state.lang();
    let me = crate::services::with_api(state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        async move { api.me(&t, &lang).await }
    })
    .await;
    match me {
        Ok(m) if !m.id.is_empty() => {
            chat.set_device(state, |d| d.account = m.id.clone());
            Ok(m.id)
        }
        Ok(_) => Err(err("failed", &lang)),
        Err(e) => {
            let d = chat.device(state);
            if !d.account.is_empty() && e.code == "network" {
                Ok(d.account)
            } else {
                Err(e)
            }
        }
    }
}

fn usable(state: &AppState, sub_id: &str) -> bool {
    state.subscriptions.lock().unwrap().1.iter().any(|s| s.id == sub_id && s.usable)
}

async fn ensure_subscriptions(state: &AppState) {
    if state.subscriptions.lock().unwrap().0 == 0 {
        let _ = crate::nodes::fetch_subscriptions(state).await;
    }
}

fn remote(state: &AppState, conn: &Conn) -> ShellStore<SshShell> {
    ShellStore { shell: SshShell { known_hosts: state.known_hosts_file(), conn: conn.clone() } }
}

fn store_err(e: SyncError, lang: &str) -> CmdError {
    match e {
        SyncError::KeyMismatch => err("key_mismatch", lang),
        SyncError::Store(_) => err("store", lang),
    }
}

/// Pulls from the workspace (when connected) and writes pending changes everywhere.
async fn sync_inner(state: &AppState, inner: &mut Inner) -> CmdResult<bool> {
    let lang = state.lang();
    let mut changed = false;
    if let Some(conn) = inner.conn.clone().filter(|_| inner.cloud) {
        let r = remote(state, &conn);
        let rep = sync::pull(&mut inner.vault, &inner.key, &r, &mut inner.seen, inner.local.as_ref()).await.map_err(|e| store_err(e, &lang))?;
        inner.skipped = rep.tampered.len();
        changed = rep.taken > 0;
        sync::push(&mut inner.vault, &inner.key, Some(&r), inner.local.as_ref()).await.map_err(|e| store_err(e, &lang))?;
    } else {
        sync::push::<ShellStore<SshShell>>(&mut inner.vault, &inner.key, None, inner.local.as_ref()).await.map_err(|e| store_err(e, &lang))?;
    }
    Ok(changed)
}

async fn save(state: &AppState, inner: &mut Inner) -> CmdResult<()> {
    let lang = state.lang();
    if let Some(conn) = inner.conn.clone().filter(|_| inner.cloud) {
        let r = remote(state, &conn);
        sync::push(&mut inner.vault, &inner.key, Some(&r), inner.local.as_ref()).await.map_err(|e| store_err(e, &lang))?;
    } else {
        sync::push::<ShellStore<SshShell>>(&mut inner.vault, &inner.key, None, inner.local.as_ref()).await.map_err(|e| store_err(e, &lang))?;
    }
    Ok(())
}

// ------------------------------------------------------------------ open / status

#[derive(Serialize, Default)]
pub struct OpenResult {
    /// ready | readonly | need_connect | need_key | key_mismatch
    pub state: String,
    pub message: String,
    pub can_send: bool,
    pub send_note: String,
    pub sync_local: bool,
    /// 0.3.58: 「同步对话到云端」.
    pub cloud_sync: bool,
    pub retention_days: u32,
    pub memory_enabled: bool,
    pub skipped: usize,
    pub purged: usize,
}

fn open_result(st: &str, lang: &str) -> OpenResult {
    let message = match st {
        "need_connect" => err("not_connected", lang).message,
        "need_key" => err("need_key", lang).message,
        "key_mismatch" => err("key_mismatch", lang).message,
        "readonly" => tr(lang, "节点当前连不上，正在显示本机保存的历史（只读）。", "The node is not reachable; showing the history saved on this computer (read only)."),
        _ => String::new(),
    };
    OpenResult { state: st.into(), message, ..Default::default() }
}

/// Opens (or refreshes) the chat for one subscription.
#[tauri::command]
pub async fn chat_open(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<OpenResult> {
    let lang = state.lang();
    ensure_subscriptions(&state).await;
    let dev = chat.device(&state);
    let account = account_id(&state, &chat).await?;
    let conn = state.conn(&sub_id).ok();
    // 0.3.58: without cloud sync the local copy is the only one, so it is always kept.
    let local = if dev.sync_local || !dev.cloud_sync { Some(DirStore::new(local_dir(&state, &sub_id))) } else { None };
    let key = load_key(&state, &account);
    let mut migrate = false;

    let key = if dev.cloud_sync {
        // Key against the workspace's key check.
        match &conn {
            Some(c) => {
                let r = remote(&state, c);
                match sync::key_state(key.as_ref(), &r).await {
                    Ok(KeyState::Matches) => key.unwrap(),
                    Ok(KeyState::Fresh) => {
                        let k = match key {
                            Some(k) => k,
                            None => {
                                let k = DataKey::generate();
                                if !save_key(&state, &account, &k) {
                                    return Err(err("keychain", &lang));
                                }
                                k
                            }
                        };
                        sync::write_key_check(&k, &r).await.map_err(|_| err("store", &lang))?;
                        k
                    }
                    Ok(KeyState::NeedKey) => return Ok(open_result("need_key", &lang)),
                    Ok(KeyState::Mismatch) => return Ok(open_result("key_mismatch", &lang)),
                    Err(_) => match key {
                        Some(k) if local.is_some() => k,
                        _ => return Err(err("store", &lang)),
                    },
                }
            }
            None => match (key, local.as_ref()) {
                (Some(k), Some(_)) => k,
                _ => return Ok(open_result("need_connect", &lang)),
            },
        }
    } else {
        // Local-first: the cloud is only read, once per seat, to bring the old history here.
        let pending = !dev.migrated.iter().any(|m| m == &sub_id);
        let cloud_state = match (&conn, pending) {
            (Some(c), true) => sync::key_state(key.as_ref(), &remote(&state, c)).await.ok(),
            _ => None,
        };
        match cloud_state {
            Some(KeyState::Matches) => { migrate = true; key.unwrap() }
            // Old chats sealed with a key this computer does not have yet: get it first (as before),
            // so they are not left behind and no second key is made.
            Some(KeyState::NeedKey) => return Ok(open_result("need_key", &lang)),
            other => {
                if matches!(other, Some(KeyState::Fresh)) { chat.set_device(&state, |d| d.migrated.push(sub_id.clone())); }
                match key {
                    Some(k) => k,
                    None => {
                        let k = DataKey::generate();
                        if !save_key(&state, &account, &k) {
                            return Err(err("keychain", &lang));
                        }
                        k
                    }
                }
            }
        }
    };

    let existing = chat.session(&sub_id);
    let session = match existing {
        Some(s) => s,
        None => {
            let mut vault = Vault::new(&dev.id);
            if let Some(l) = local.as_ref() {
                let _ = sync::load(&mut vault, &key, l, &mut Seen::default()).await;
            }
            let s = Arc::new(Session { inner: Mutex::new(Inner { key: key.clone(), vault, seen: Seen::default(), local: None, conn: None, gateway: None, skipped: 0, cloud: false }), cancels: StdMutex::new(HashMap::new()) });
            chat.sessions.lock().unwrap().insert(sub_id.clone(), s.clone());
            s
        }
    };
    let mut inner = session.inner.lock().await;
    inner.key = key;
    inner.local = local;
    if inner.conn.as_ref().map(|c| c.endpoint.clone()) != conn.as_ref().map(|c| c.endpoint.clone()) {
        inner.gateway = None;
    }
    inner.conn = conn.clone();
    inner.cloud = dev.cloud_sync;
    if migrate {
        let Inner { vault, key, local, .. } = &mut *inner;
        if let (Some(c), Some(l)) = (conn.as_ref(), local.as_ref()) {
            let r = remote(&state, c);
            match sync::copy_to_local(vault, key, &r, l).await {
                Ok(rep) => {
                    crate::workspace::applog(&state, &format!("chat {sub_id}: cloud history copied to this computer once ({} records; the cloud copy is untouched)", rep.taken));
                    chat.set_device(&state, |d| d.migrated.push(sub_id.clone()));
                }
                Err(_) => crate::workspace::applog(&state, &format!("chat {sub_id}: copying the cloud history failed; retried on the next open")),
            }
        }
    }
    let mut online = conn.is_some();
    if online && inner.cloud && sync_inner(&state, &mut inner).await.is_err() {
        online = false;
    }
    if !inner.cloud { let _ = save(&state, &mut inner).await; }
    let days = inner.vault.settings.retention_days;
    let purged = inner.vault.purge_older_than(days, ow_chat::record::now_ms());
    if purged > 0 {
        let _ = save(&state, &mut inner).await;
    }
    let mut r = open_result(if online { "ready" } else { "readonly" }, &lang);
    r.can_send = online && usable(&state, &sub_id);
    r.send_note = if !usable(&state, &sub_id) { err("subscription_ended", &lang).message } else if !online { err("not_connected", &lang).message } else { String::new() };
    r.sync_local = inner.local.is_some();
    r.cloud_sync = inner.cloud;
    r.retention_days = inner.vault.settings.retention_days;
    r.memory_enabled = inner.vault.settings.memory_enabled;
    r.skipped = inner.skipped;
    r.purged = purged;
    Ok(r)
}

fn sess(state: &AppState, chat: &ChatState, sub_id: &str) -> CmdResult<Arc<Session>> {
    chat.session(sub_id).ok_or_else(|| err("not_connected", &state.lang()))
}

/// Pull from the workspace; true when something new arrived (refresh the view).
#[tauri::command]
pub async fn chat_sync(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<bool> {
    let st = state.inner().clone();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { sync_inner(&st, inner).await }.await }
}

// ------------------------------------------------------------------ conversations

#[tauri::command]
pub async fn chat_list(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, query: Option<String>) -> CmdResult<Vec<ConvSummary>> {
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { Ok(inner.vault.list(query.as_deref().unwrap_or(""))) }.await }
}

#[derive(Serialize)]
pub struct ConvView {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    pub system: String,
    pub model: String,
    pub compacted: bool,
    pub compacted_upto: String,
    pub messages: Vec<Message>,
    pub busy: bool,
}

fn view(inner: &Inner, conv: &str, busy: bool) -> Option<ConvView> {
    let c = inner.vault.conv(conv)?;
    let messages = inner
        .vault
        .messages(conv)
        .into_iter()
        .map(|m| {
            let mut m = m.clone();
            m.text = ow_chat::vault::strip_memory_markers(&m.text);
            m
        })
        .collect();
    Some(ConvView {
        id: c.id.clone(),
        title: c.title.clone(),
        pinned: c.pinned,
        system: c.system.clone(),
        model: c.model.clone(),
        compacted: c.compaction.is_some(),
        compacted_upto: c.compaction.as_ref().map(|x| x.upto.clone()).unwrap_or_default(),
        messages,
        busy,
    })
}

#[tauri::command]
pub async fn chat_get(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String) -> CmdResult<ConvView> {
    let lang = state.lang();
    let busy = chat.session(&sub_id).map(|s| s.cancels.lock().unwrap().contains_key(&conv_id)).unwrap_or(false);
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { view(inner, &conv_id, busy).ok_or_else(|| err("no_conversation", &lang)) }.await }
}

#[tauri::command]
pub async fn chat_new(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, model: String, system: Option<String>) -> CmdResult<String> {
    let st = state.inner().clone();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        let c = inner.vault.create_conv(&model, system.as_deref().unwrap_or(""));
        let _ = save(&st, inner).await;
        Ok(c.id)
    } }.await }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ConvPatch {
    pub title: Option<String>,
    pub pinned: Option<bool>,
    pub system: Option<String>,
    pub model: Option<String>,
}

#[tauri::command]
pub async fn chat_update(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, patch: ConvPatch) -> CmdResult<()> {
    let st = state.inner().clone();
    let lang = state.lang();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        let ok = inner.vault.update_conv(&conv_id, |c| {
            if let Some(t) = &patch.title {
                c.title = t.trim().chars().take(120).collect();
            }
            if let Some(p) = patch.pinned {
                c.pinned = p;
            }
            if let Some(s) = &patch.system {
                c.system = s.chars().take(20_000).collect();
            }
            if let Some(m) = &patch.model {
                c.model = m.chars().take(120).collect();
            }
        });
        if !ok {
            return Err(err("no_conversation", &lang));
        }
        save(&st, inner).await
    } }.await }
}

/// Delete everywhere: this computer, the cloud workspace and other devices.
#[tauri::command]
pub async fn chat_delete(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String) -> CmdResult<()> {
    if let Some(s) = chat.session(&sub_id) {
        if let Some(tx) = s.cancels.lock().unwrap().remove(&conv_id) {
            let _ = tx.send(true);
        }
    }
    let st = state.inner().clone();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        inner.vault.delete_conv(&conv_id);
        save(&st, inner).await
    } }.await }
}

#[derive(Serialize)]
pub struct AttachmentData {
    pub name: String,
    pub mime: String,
    pub data: String,
}

#[tauri::command]
pub async fn chat_attachment(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, att_id: String) -> CmdResult<AttachmentData> {
    let lang = state.lang();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        let a = inner.vault.attachment(&conv_id, &att_id).ok_or_else(|| err("attachment", &lang))?;
        Ok(AttachmentData { name: a.name.clone(), mime: a.mime.clone(), data: a.data.clone() })
    } }.await }
}

/// Export one conversation to a Markdown file the user picks.
#[tauri::command]
pub async fn chat_export(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String) -> CmdResult<String> {
    use tauri_plugin_dialog::DialogExt;
    let lang = state.lang();
    let (md, title) = { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        let md = inner.vault.export_markdown(&conv_id, &ExportLabels::for_lang(&lang)).ok_or_else(|| err("no_conversation", &lang))?;
        Ok((md, inner.vault.conv(&conv_id).map(|c| c.title.clone()).unwrap_or_default()))
    } }.await }?;
    let name: String = title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).take(60).collect::<String>().trim().to_string();
    let name = if name.is_empty() { "conversation".to_string() } else { name };
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_file_name(format!("{name}.md")).add_filter("Markdown", &["md"]).save_file(move |p| {
        let _ = tx.send(p);
    });
    let Some(Some(p)) = rx.await.ok() else { return Ok(String::new()) };
    let path = p.into_path().map_err(|_| err("export", &lang))?;
    std::fs::write(&path, md).map_err(|_| err("export", &lang))?;
    Ok(path.to_string_lossy().into_owned())
}

// ------------------------------------------------------------------ settings

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SettingsPatch {
    pub retention_days: Option<u32>,
    pub memory_enabled: Option<bool>,
    pub sync_local: Option<bool>,
}

#[tauri::command]
pub async fn chat_settings(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, patch: SettingsPatch) -> CmdResult<OpenResult> {
    let st = state.inner().clone();
    if let Some(on) = patch.sync_local {
        // 0.3.58: without cloud sync the local copy is the only one and stays on.
        let cloud = chat.device(&state).cloud_sync;
        chat.set_device(&state, |d| d.sync_local = on || !cloud);
    }
    let local_root = local_dir(&state, &sub_id);
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        if let Some(d) = patch.retention_days {
            let d = if [0, 30, 90].contains(&d) { d } else { 0 };
            inner.vault.set_settings(|s| s.retention_days = d);
            inner.vault.purge_older_than(d, ow_chat::record::now_ms());
        }
        if let Some(m) = patch.memory_enabled {
            inner.vault.set_settings(|s| s.memory_enabled = m);
        }
        match patch.sync_local {
            Some(true) if inner.local.is_none() => {
                let l = DirStore::new(local_root.clone());
                // Write the whole working set into the new local copy.
                let all: Vec<_> = {
                    let v = &inner.vault;
                    let mut paths = Vec::new();
                    for c in v.convs.keys() {
                        paths.push(ow_chat::record::Path::Conv(c.clone()));
                    }
                    for (c, ms) in &v.msgs {
                        paths.extend(ms.keys().map(|m| ow_chat::record::Path::Msg(c.clone(), m.clone())));
                    }
                    for (c, xs) in &v.atts {
                        paths.extend(xs.keys().map(|a| ow_chat::record::Path::Att(c.clone(), a.clone())));
                    }
                    paths.extend(v.mems.keys().map(|m| ow_chat::record::Path::Mem(m.clone())));
                    paths.push(ow_chat::record::Path::Settings);
                    paths
                };
                for p in all {
                    inner.vault.mark_dirty(&p);
                }
                inner.local = Some(l);
            }
            Some(false) if inner.cloud => {
                if let Some(l) = inner.local.take() {
                    let _ = l.wipe();
                }
                let _ = DirStore::new(local_root.clone()).wipe();
            }
            _ => {}
        }
        save(&st, inner).await?;
        Ok(OpenResult {
            state: if inner.conn.is_some() { "ready".into() } else { "readonly".into() },
            sync_local: inner.local.is_some(),
            cloud_sync: inner.cloud,
            retention_days: inner.vault.settings.retention_days,
            memory_enabled: inner.vault.settings.memory_enabled,
            ..Default::default()
        })
    } }.await }
}

/// 0.3.58: 「同步对话到云端」 (this computer; off by default).
#[tauri::command]
pub fn chat_cloud_get(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>) -> bool {
    chat.device(&state).cloud_sync
}

/// Turns 「同步对话到云端」 on or off for every seat. On: what was kept only here is
/// uploaded (encrypted) at the next sync. Off: the cloud copy stays as it is, nothing
/// is deleted; new chats stay on this computer.
#[tauri::command]
pub async fn chat_cloud_set(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, on: bool) -> CmdResult<bool> {
    chat.set_device(&state, |d| { d.cloud_sync = on; if !on { d.sync_local = true; } });
    let sessions: Vec<(String, Arc<Session>)> = chat.sessions.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (sub_id, s) in sessions {
        let mut inner = s.inner.lock().await;
        if !on && inner.local.is_none() { inner.local = Some(DirStore::new(local_dir(&state, &sub_id))); inner.vault.mark_all_dirty(); }
        if on && !inner.cloud { inner.vault.mark_all_dirty(); }
        inner.cloud = on;
        if on {
            if let Some(c) = inner.conn.clone() {
                let r = remote(&state, &c);
                match sync::key_state(Some(&inner.key), &r).await {
                    Ok(KeyState::Fresh) => { let _ = sync::write_key_check(&inner.key, &r).await; }
                    Ok(KeyState::Matches) => {}
                    // Another key in the cloud: stay local for this seat; the chat view shows the key state on its next open.
                    _ => { inner.cloud = false; continue; }
                }
            }
            let _ = sync_inner(&state, &mut inner).await;
        } else {
            let _ = save(&state, &mut inner).await;
        }
    }
    Ok(on)
}

// ------------------------------------------------------------------ memory

#[derive(Serialize)]
pub struct MemoryView {
    pub id: String,
    pub text: String,
    pub source: String,
    pub created: i64,
}

fn memories(inner: &Inner) -> Vec<MemoryView> {
    inner.vault.memories().into_iter().map(|m| MemoryView { id: m.id.clone(), text: m.text.clone(), source: m.source.clone(), created: m.created }).collect()
}

#[tauri::command]
pub async fn memory_list(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<Vec<MemoryView>> {
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { Ok(memories(inner)) }.await }
}

/// add (id empty, text) / edit (id, text) / forget (id, text empty)
#[tauri::command]
pub async fn memory_set(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, id: Option<String>, text: String) -> CmdResult<Vec<MemoryView>> {
    let st = state.inner().clone();
    let text: String = text.trim().chars().take(500).collect();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        match id.as_deref().filter(|i| !i.is_empty()) {
            None if !text.is_empty() => {
                inner.vault.add_memory(&text, "user");
            }
            Some(i) if text.is_empty() => {
                inner.vault.forget_memory(i);
            }
            Some(i) => {
                inner.vault.edit_memory(i, &text);
            }
            None => {}
        }
        save(&st, inner).await?;
        Ok(memories(inner))
    } }.await }
}

/// The user saves or dismisses a memory note the assistant suggested.
#[tauri::command]
pub async fn memory_proposal(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, message_id: String, index: usize, accept: bool) -> CmdResult<()> {
    let st = state.inner().clone();
    { let s__ = sess(&state, &chat, &sub_id)?; let mut g__ = s__.inner.lock().await; let inner: &mut Inner = &mut g__; async { {
        let text = inner.vault.messages(&conv_id).iter().find(|m| m.id == message_id).and_then(|m| m.proposals.get(index)).filter(|p| p.state == "pending").map(|p| p.text.clone());
        let Some(text) = text else { return Ok(()) };
        if accept {
            inner.vault.add_memory(&text, "assistant");
        }
        inner.vault.update_message(&conv_id, &message_id, |m| {
            if let Some(p) = m.proposals.get_mut(index) {
                p.state = if accept { "saved" } else { "dismissed" }.into();
            }
        });
        save(&st, inner).await
    } }.await }
}

// ------------------------------------------------------------------ models

#[tauri::command]
pub async fn chat_models(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<Vec<ModelInfo>> {
    let lang = state.lang();
    let s = chat.session(&sub_id).ok_or_else(|| err("not_connected", &lang))?;
    let gw = gateway_for(&state, &s).await;
    let inner = s.inner.lock().await;
    let cached: Vec<ModelInfo> = inner.vault.caches.get("models").and_then(|c| {
        serde_json::from_value::<Vec<ModelInfo>>(c.value.clone()).ok().or_else(|| {
            serde_json::from_value::<Vec<(String, String)>>(c.value.clone()).ok().map(|v| {
                v.into_iter().map(|(id, name)| {
                    let provider = id.split_once('/').map(|(p, _)| p.to_ascii_lowercase()).unwrap_or_default();
                    ModelInfo { id, name, provider }
                }).collect()
            })
        })
    }).unwrap_or_default();
    let gw = match gw {
        Ok(g) => g,
        Err(e) if cached.is_empty() => return Err(e),
        Err(_) => return Ok(cached),
    };
    drop(inner);
    let fresh = gw.gw.models().await;
    let mut inner = s.inner.lock().await;
    match fresh {
        Ok(list) if !list.is_empty() => {
            if cached != list {
                inner.vault.set_cache("models", serde_json::to_value(&list).unwrap());
                let _ = save(&state, &mut inner).await;
            }
            Ok(list)
        }
        Ok(_) if !cached.is_empty() => Ok(cached),
        Ok(_) => Ok(Vec::new()),
        Err(e) if cached.is_empty() => Err(err(e.code(), &lang)),
        Err(_) => Ok(cached),
    }
}

async fn gateway_for(state: &AppState, s: &Session) -> CmdResult<Arc<GatewayConn>> {
    let lang = state.lang();
    let conn = {
        let inner = s.inner.lock().await;
        if let Some(g) = &inner.gateway {
            return Ok(g.clone());
        }
        inner.conn.clone().ok_or_else(|| err("not_connected", &lang))?
    };
    let g = Arc::new(connect_gateway(state, &conn).await?);
    s.inner.lock().await.gateway = Some(g.clone());
    Ok(g)
}

// ------------------------------------------------------------------ send / stream

#[derive(Deserialize)]
pub struct NewAttachment {
    pub name: String,
    pub mime: String,
    /// Base64 of the file.
    pub data: String,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    /// The user message as stored (or the edited one).
    User { message: Message },
    /// One line for the user (e.g. older messages were summarized).
    Notice { text: String },
    Delta { text: String },
    Done { message: Message },
    Error { code: String, message: String, partial: Option<Message> },
}

fn check_attachment(a: &NewAttachment) -> Option<(String, String, u64)> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(a.data.as_bytes()).ok()?;
    let name: String = a.name.chars().filter(|c| !c.is_control() && *c != '/' && *c != '\\').take(120).collect();
    let mime = a.mime.to_ascii_lowercase();
    if llm::is_image(&mime) {
        (bytes.len() <= MAX_IMAGE).then(|| (name, mime, bytes.len() as u64))
    } else {
        // Text files: valid UTF-8 within the size limit (any text-like type).
        (bytes.len() <= MAX_TEXT_FILE && std::str::from_utf8(&bytes).is_ok()).then(|| (name, if mime.is_empty() { "text/plain".into() } else { mime }, bytes.len() as u64))
    }
}

/// Turns stored messages (after the compaction point) into the prompt.
fn prompt_for(inner: &Inner, conv: &str) -> (Prompt, Vec<String>) {
    use base64::Engine;
    let c = inner.vault.conv(conv).cloned().unwrap_or_default();
    let mut msgs = inner.vault.messages(conv);
    let mut summary = String::new();
    if let Some(cp) = &c.compaction {
        if let Some(i) = msgs.iter().position(|m| m.id == cp.upto) {
            msgs = msgs.split_off(i + 1);
            summary = cp.summary.clone();
        }
    }
    let ids: Vec<String> = msgs.iter().map(|m| m.id.clone()).collect();
    let turns = msgs
        .iter()
        .filter(|m| m.error.is_empty() || !m.text.is_empty())
        .map(|m| Turn {
            role: m.role.clone(),
            text: ow_chat::vault::strip_memory_markers(&m.text),
            parts: m
                .attachments
                .iter()
                .filter_map(|r| inner.vault.attachment(conv, &r.id))
                .map(|a| Part {
                    name: a.name.clone(),
                    mime: a.mime.clone(),
                    data: if llm::is_image(&a.mime) { a.data.clone() } else { base64::engine::general_purpose::STANDARD.decode(&a.data).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default() },
                })
                .collect(),
        })
        .collect();
    let memory_enabled = inner.vault.settings.memory_enabled;
    let memory = if memory_enabled { inner.vault.memories().iter().map(|m| m.text.clone()).collect() } else { Vec::new() };
    (Prompt { system: c.system.clone(), memory, memory_enabled, summary, turns }, ids)
}

/// Folds older turns into a summary when the prompt nears the context limit.
async fn compact_if_needed(state: &AppState, s: &Session, gw: &GatewayConn, conv: &str, model: &str, on: &Channel<ChatEvent>) -> CmdResult<()> {
    let lang = state.lang();
    let (prompt, ids) = {
        let inner = s.inner.lock().await;
        prompt_for(&inner, conv)
    };
    let limit = llm::context_limit(model);
    let overhead = llm::estimate_text(&llm::system_text(&prompt)) + llm::max_output(model);
    let est: Vec<u64> = prompt.turns.iter().map(llm::estimate_turn).collect();
    let Some(n) = llm::plan_compaction(&est, overhead, limit) else { return Ok(()) };
    if n == 0 || n > ids.len() {
        return Ok(());
    }
    let text = llm::summary_request_text(&prompt.summary, &prompt.turns[..n], (limit as f64 * 0.6) as u64);
    let req = Prompt { system: llm::SUMMARY_SYSTEM.into(), turns: vec![Turn { role: "user".into(), text, parts: vec![] }], ..Default::default() };
    let summary = gw.gw.complete(model, &req).await.map_err(|e| err(e.code(), &lang))?;
    if summary.trim().is_empty() {
        return Ok(());
    }
    let upto = ids[n - 1].clone();
    let mut inner = s.inner.lock().await;
    inner.vault.update_conv(conv, |c| c.compaction = Some(ow_chat::record::Compaction { upto, summary, at: ow_chat::record::now_ms() }));
    let _ = save(state, &mut inner).await;
    let _ = on.send(ChatEvent::Notice { text: tr(&lang, "对话较长，较早的消息已自动总结以适应模型的上下文（原文仍保留在历史中）。", "This conversation is long: older messages were summarized to fit the model's context (the originals stay in your history).") });
    Ok(())
}

async fn reply(state: &AppState, s: Arc<Session>, conv: String, model: String, on: Channel<ChatEvent>) -> CmdResult<()> {
    let lang = state.lang();
    let (tx, rx) = tokio::sync::watch::channel(false);
    {
        let mut c = s.cancels.lock().unwrap();
        if c.contains_key(&conv) {
            return Err(err("busy", &lang));
        }
        c.insert(conv.clone(), tx);
    }
    let result = async {
        let gw = gateway_for(state, &s).await?;
        compact_if_needed(state, &s, &gw, &conv, &model, &on).await?;
        let prompt = {
            let inner = s.inner.lock().await;
            prompt_for(&inner, &conv).0
        };
        let on2 = on.clone();
        let res = gw.gw.stream(&model, &prompt, true, |e| {
            if let StreamEvent::Text(t) = e {
                let _ = on2.send(ChatEvent::Delta { text: t.clone() });
            }
        }, rx).await;
        // A dead forward (sleep, network change): drop it so the next send reconnects.
        if matches!(res, Err(ow_chat::gateway::GwError::Network(_))) {
            s.inner.lock().await.gateway = None;
        }
        Ok::<_, CmdError>(res)
    }
    .await;
    s.cancels.lock().unwrap().remove(&conv);
    let res = match result {
        Ok(r) => r,
        Err(e) => {
            let _ = on.send(ChatEvent::Error { code: e.code.clone(), message: e.message.clone(), partial: None });
            return Ok(());
        }
    };
    let mut inner = s.inner.lock().await;
    match res {
        Ok(out) => {
            let (_, found) = llm::split_memory_proposals(&out.text);
            let enabled = inner.vault.settings.memory_enabled;
            let m = Message {
                role: "assistant".into(),
                text: out.text.clone(),
                model: model.clone(),
                usage: Some(out.usage.clone()),
                stopped: out.stopped_by_user,
                proposals: if enabled && !out.stopped_by_user { found.into_iter().take(1).map(|t| Proposal { text: t, state: "pending".into() }).collect() } else { vec![] },
                ..Default::default()
            };
            if out.text.is_empty() && out.stopped_by_user {
                let _ = on.send(ChatEvent::Done { message: m });
                return Ok(());
            }
            let Some(mut stored) = inner.vault.add_message(&conv, m) else { return Ok(()) };
            inner.vault.update_conv(&conv, |c| c.model = model.clone());
            let _ = save(state, &mut inner).await;
            stored.text = ow_chat::vault::strip_memory_markers(&stored.text);
            let _ = on.send(ChatEvent::Done { message: stored });
        }
        Err(e) => {
            let _ = on.send(ChatEvent::Error { code: e.code().into(), message: err(e.code(), &lang).message, partial: None });
        }
    }
    Ok(())
}

fn ready_to_send(state: &AppState, chat: &ChatState, sub_id: &str) -> CmdResult<Arc<Session>> {
    let lang = state.lang();
    if !usable(state, sub_id) {
        return Err(err("subscription_ended", &lang));
    }
    let s = chat.session(sub_id).ok_or_else(|| err("not_connected", &lang))?;
    if state.conn(sub_id).is_err() {
        return Err(err("not_connected", &lang));
    }
    Ok(s)
}

#[tauri::command]
pub async fn chat_send(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, text: String, attachments: Vec<NewAttachment>, model: String, on_event: Channel<ChatEvent>) -> CmdResult<()> {
    let lang = state.lang();
    let s = ready_to_send(&state, &chat, &sub_id)?;
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(err("attachment", &lang));
    }
    let checked: Vec<(String, String, u64)> = attachments.iter().map(check_attachment).collect::<Option<_>>().ok_or_else(|| err("attachment", &lang))?;
    if s.cancels.lock().unwrap().contains_key(&conv_id) {
        return Err(err("busy", &lang));
    }
    {
        let mut inner = s.inner.lock().await;
        if inner.vault.conv(&conv_id).is_none() {
            return Err(err("no_conversation", &lang));
        }
        let mut refs: Vec<AttRef> = Vec::new();
        for (a, (name, mime, size)) in attachments.into_iter().zip(checked) {
            if let Some(r) = inner.vault.add_attachment(&conv_id, &name, &mime, a.data, size) {
                refs.push(r);
            }
        }
        let m = inner.vault.add_message(&conv_id, Message { role: "user".into(), text: text.chars().take(200_000).collect(), attachments: refs, ..Default::default() }).ok_or_else(|| err("no_conversation", &lang))?;
        save(&state, &mut inner).await?;
        let _ = on_event.send(ChatEvent::User { message: m });
    }
    reply(&state, s, conv_id, model, on_event).await
}

#[tauri::command]
pub fn chat_stop(chat: State<'_, ChatState>, sub_id: String, conv_id: String) {
    if let Some(s) = chat.session(&sub_id) {
        if let Some(tx) = s.cancels.lock().unwrap().get(&conv_id) {
            let _ = tx.send(true);
        }
    }
}

/// Replaces the last reply with a new one.
#[tauri::command]
pub async fn chat_regenerate(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, model: String, on_event: Channel<ChatEvent>) -> CmdResult<()> {
    let s = ready_to_send(&state, &chat, &sub_id)?;
    {
        let mut inner = s.inner.lock().await;
        let last = inner.vault.messages(&conv_id).last().map(|m| (m.id.clone(), m.role.clone()));
        if let Some((id, role)) = last {
            if role == "assistant" {
                inner.vault.delete_message(&conv_id, &id);
                save(&state, &mut inner).await?;
            }
        }
    }
    reply(&state, s, conv_id, model, on_event).await
}

/// Edits the last user message (dropping the reply after it) and answers again.
#[tauri::command]
pub async fn chat_edit_last(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, conv_id: String, text: String, model: String, on_event: Channel<ChatEvent>) -> CmdResult<()> {
    let lang = state.lang();
    let s = ready_to_send(&state, &chat, &sub_id)?;
    {
        let mut inner = s.inner.lock().await;
        let msgs: Vec<(String, String)> = inner.vault.messages(&conv_id).iter().map(|m| (m.id.clone(), m.role.clone())).collect();
        let Some(pos) = msgs.iter().rposition(|(_, r)| r == "user") else { return Err(err("no_conversation", &lang)) };
        for (id, _) in &msgs[pos + 1..] {
            inner.vault.delete_message(&conv_id, id);
        }
        let m = inner.vault.update_message(&conv_id, &msgs[pos].0, |m| m.text = text.chars().take(200_000).collect()).ok_or_else(|| err("no_conversation", &lang))?;
        // An edit may make the compaction point stale.
        let stale = inner.vault.conv(&conv_id).and_then(|c| c.compaction.as_ref()).map(|cp| cp.upto == m.id || !inner.vault.messages(&conv_id).iter().any(|x| x.id == cp.upto)).unwrap_or(false);
        if stale {
            inner.vault.update_conv(&conv_id, |c| c.compaction = None);
        }
        save(&state, &mut inner).await?;
        let _ = on_event.send(ChatEvent::User { message: m });
    }
    reply(&state, s, conv_id, model, on_event).await
}

// ------------------------------------------------------------------ key handoff

async fn centre_call<T, F, Fut>(state: &AppState, f: F) -> CmdResult<T>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Result<T, HandoffError>>,
{
    let lang = state.lang();
    let map = |e: HandoffError| match e.code.as_str() {
        "insufficient_scope" => err("handoff_scope", &lang),
        "not_found" => err("handoff_expired", &lang),
        "network" => CmdError::new("network", ow_core::api::ApiError::network().message(&lang)),
        _ => err("handoff", &lang),
    };
    let t = access_token(state, false).await?;
    match f(t).await {
        Ok(v) => Ok(v),
        Err(e) if e.status == 401 => {
            let t = access_token(state, true).await?;
            f(t).await.map_err(map)
        }
        Err(e) => Err(map(e)),
    }
}

fn centre(state: &AppState) -> Centre {
    Centre { http: state.http.clone(), base: state.centre.clone() }
}

#[derive(Serialize)]
pub struct KeyRequestView {
    pub id: String,
    pub code: String,
    pub expires_at: i64,
    /// pending | done | denied | expired
    pub status: String,
}

fn device_label() -> String {
    let host = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_default();
    let os = match std::env::consts::OS {
        "macos" => "Mac",
        "windows" => "Windows",
        "linux" => "Linux",
        o => o,
    };
    if host.is_empty() { format!("OpenWises Desktop · {os}") } else { format!("{host} · {os}") }
}

/// New device: ask a signed-in device for the chat key.
#[tauri::command]
pub async fn chat_key_request(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<KeyRequestView> {
    let req = Requester::new();
    let c = centre(&state);
    let label = device_label();
    let (id, expires_at) = centre_call(&state, |t| {
        let c = &c;
        let req = &req;
        let label = label.clone();
        async move { c.create(&t, req, &label).await }
    })
    .await?;
    let view = KeyRequestView { id: id.clone(), code: req.code(), expires_at, status: "pending".into() };
    *chat.request.lock().unwrap() = Some(Arc::new(KeyRequest { sub_id, id, expires_at, requester: req }));
    Ok(view)
}

/// New device: check whether the request was approved; on approval the key is
/// verified against the workspace and stored, and the chat opens.
#[tauri::command]
pub async fn chat_key_poll(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>) -> CmdResult<KeyRequestView> {
    let lang = state.lang();
    let Some(r) = chat.request.lock().unwrap().clone() else { return Err(err("handoff_expired", &lang)) };
    let mut view = KeyRequestView { id: r.id.clone(), code: r.requester.code(), expires_at: r.expires_at, status: "pending".into() };
    let c = centre(&state);
    let st = match centre_call(&state, |t| {
        let c = &c;
        let id = r.id.clone();
        async move { c.status(&t, &id).await }
    })
    .await
    {
        Ok(s) => s,
        Err(e) if e.code == "handoff_expired" => {
            *chat.request.lock().unwrap() = None;
            view.status = "expired".into();
            return Ok(view);
        }
        Err(e) => return Err(e),
    };
    match st.status.as_str() {
        "approved" => {
            let env = st.envelope.ok_or_else(|| err("handoff", &lang))?;
            let key = r.requester.open(&r.id, &env).map_err(|_| err("handoff", &lang))?;
            // Must open this account's history before it is kept.
            if let Ok(conn) = state.conn(&r.sub_id) {
                if sync::key_state(Some(&key), &remote(&state, &conn)).await.ok() == Some(KeyState::Mismatch) {
                    return Err(err("key_mismatch", &lang));
                }
            }
            let account = account_id(&state, &chat).await?;
            if !save_key(&state, &account, &key) {
                return Err(err("keychain", &lang));
            }
            let _ = centre_call(&state, |t| {
                let c = &c;
                let id = r.id.clone();
                async move { c.delete(&t, &id).await }
            })
            .await;
            *chat.request.lock().unwrap() = None;
            chat.sessions.lock().unwrap().remove(&r.sub_id);
            view.status = "done".into();
        }
        "denied" => {
            *chat.request.lock().unwrap() = None;
            view.status = "denied".into();
        }
        _ => {}
    }
    Ok(view)
}

#[derive(Serialize)]
pub struct PendingView {
    pub id: String,
    pub device: String,
    pub code: String,
    pub expires_at: i64,
}

/// Signed-in device: requests from this account's new devices.
#[tauri::command]
pub async fn chat_key_pending(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>) -> CmdResult<Vec<PendingView>> {
    let account = account_id(&state, &chat).await?;
    if load_key(&state, &account).is_none() {
        return Ok(Vec::new());
    }
    let c = centre(&state);
    let own = chat.request.lock().unwrap().as_ref().map(|r| r.id.clone()).unwrap_or_default();
    let list = centre_call(&state, |t| {
        let c = &c;
        async move { c.pending(&t).await }
    })
    .await?;
    Ok(list
        .into_iter()
        .filter(|p| p.id != own)
        .filter_map(|p| Some(PendingView { code: handoff::verification_code_b64(&p.public_key)?, id: p.id, device: p.device.chars().take(60).collect(), expires_at: p.expires_at }))
        .collect())
}

/// Signed-in device: approve (after the user compared the codes) or deny.
#[tauri::command]
pub async fn chat_key_decide(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, request_id: String, approve: bool) -> CmdResult<()> {
    let lang = state.lang();
    let c = centre(&state);
    if !approve {
        return centre_call(&state, |t| {
            let c = &c;
            let id = request_id.clone();
            async move { c.deny(&t, &id).await }
        })
        .await;
    }
    let account = account_id(&state, &chat).await?;
    let key = load_key(&state, &account).ok_or_else(|| err("need_key", &lang))?;
    let list = centre_call(&state, |t| {
        let c = &c;
        async move { c.pending(&t).await }
    })
    .await?;
    let p = list.into_iter().find(|p| p.id == request_id).ok_or_else(|| err("handoff_expired", &lang))?;
    let env = handoff::approve(&key, &p.id, &p.public_key).map_err(|_| err("handoff", &lang))?;
    centre_call(&state, |t| {
        let c = &c;
        let env = env.clone();
        let id = p.id.clone();
        async move { c.approve(&t, &id, &env).await }
    })
    .await
}

/// Lost every device: start over with a new key. Old history cannot be read
/// by anyone any more and is removed from the workspace.
#[tauri::command]
pub async fn chat_key_reset(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String) -> CmdResult<()> {
    use ow_chat::store::BlobStore;
    let lang = state.lang();
    let conn = state.conn(&sub_id).map_err(|_| err("not_connected", &lang))?;
    let account = account_id(&state, &chat).await?;
    let r = remote(&state, &conn);
    let all: Vec<String> = r.list().await.map_err(|_| err("store", &lang))?.into_iter().map(|e| e.path).collect();
    r.remove(&all).await.map_err(|_| err("store", &lang))?;
    let _ = r.remove(&[ow_chat::crypto::KEY_CHECK_PATH.to_string()]).await;
    let key = DataKey::generate();
    delete_key(&state, &account);
    if !save_key(&state, &account, &key) {
        return Err(err("keychain", &lang));
    }
    sync::write_key_check(&key, &r).await.map_err(|_| err("store", &lang))?;
    let _ = DirStore::new(local_dir(&state, &sub_id)).wipe();
    chat.sessions.lock().unwrap().remove(&sub_id);
    Ok(())
}

/// Sign-out / subscription switch: forget in-memory sessions (keys stay in the keychain).
#[tauri::command]
pub fn chat_close(chat: State<'_, ChatState>, sub_id: Option<String>) {
    let mut s = chat.sessions.lock().unwrap();
    match sub_id {
        Some(id) => {
            s.remove(&id);
        }
        None => s.clear(),
    }
}

/// Opens a link from a reply in the browser (the window asked the user first).
/// Only plain http(s) links without credentials.
#[tauri::command]
pub fn chat_open_link(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, url: String) -> CmdResult<()> {
    let lang = state.lang();
    let ok = url::Url::parse(&url).map(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none()).unwrap_or(false);
    if !ok || url.len() > 2048 {
        return Err(CmdError::text("link", &lang, "这个链接无法打开。", "This link cannot be opened."));
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|_| CmdError::text("browser", &lang, "无法打开浏览器。", "Could not open your browser."))
}

// ------------------------------------------------------------------ agent sessions
// The Desktop session list (names, groups, roots, conversation ids) also lives in
// the user's cloud workspace as the encrypted chat cache `agent-sessions` when
// 对话 is set up for the node. Nothing reaches the centre.

#[tauri::command]
pub async fn agent_sessions_get(chat: State<'_, ChatState>, sub_id: String) -> CmdResult<Option<serde_json::Value>> {
    let Some(s) = chat.session(&sub_id) else { return Ok(None) };
    let inner = s.inner.lock().await;
    Ok(inner.vault.caches.get("agent-sessions").map(|c| c.value.clone()))
}

#[tauri::command]
pub async fn agent_sessions_put(state: State<'_, Arc<AppState>>, chat: State<'_, ChatState>, sub_id: String, value: serde_json::Value) -> CmdResult<bool> {
    let Some(s) = chat.session(&sub_id) else { return Ok(false) };
    if serde_json::to_vec(&value).map(|v| v.len()).unwrap_or(usize::MAX) > 512 * 1024 { return Ok(false); }
    let mut inner = s.inner.lock().await;
    inner.vault.set_cache("agent-sessions", value);
    save(&state, &mut inner).await.map(|_| true)
}
