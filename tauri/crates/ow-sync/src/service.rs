//! Folder sync service for the desktop app: the saved folder list
//! (`folders.json`), one engine per folder in sync mode, status events.
//! Local paths must come from the native folder picker, never from the UI.

use crate::engine::{write_private, Choice, FolderSync, ResolveOutcome, Status, SyncOptions};
use crate::error::{Result, SyncError};
use crate::now_ms;
use crate::remote::Transport;
use crate::strings::{pick_lang, status_line, t, table, Table};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

pub const MODES: [&str; 4] = ["sync", "local", "cloud", "live"];

/// 0.3.45 (local-first): a "live" folder stays authoritative on this computer. The node
/// holds only a temporary working copy in a private per-seat folder
/// `<workspace>/.ow-live/<folder id>/<name>` (0700), synced both ways while a conversation uses it
/// and deleted when the conversation ends or the folder is removed. No cloud copy, no trash.
pub const LIVE_DIR: &str = ".ow-live";
pub fn live_remote(root: &str, id: &str, name: &str) -> String {
    format!("{}/{LIVE_DIR}/{id}/{name}", root.trim_end_matches('/'))
}

/// The SSH side of one folder. `remote_base` (the workspace folder) is only
/// used to pick the default cloud location and is not saved.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Native app project grants bind the public SSH identity and workspace
    /// scope at selection time. Older standalone folders may omit these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    #[serde(default, skip_serializing)]
    pub remote_base: Option<String>,
    /// 0.3.47: "<node>:<account>" when the seat's ~/workspace is the account workspace (node 1.0.29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_key: Option<String>,
}

/// Node 1.0.29: one workspace per buyer account per node, bind-mounted on every seat's
/// ~/workspace. Two targets with the same (node, account) key reach the same files whichever
/// seat (Claude, Codex, terminal) opens them: a folder is synced once per node, never per seat.
pub fn same_shared_workspace(a: &Target, b: &Target) -> bool {
    a.host == b.host && a.port == b.port && a.key_fingerprint.is_some() && b.key_fingerprint.is_some() &&
        a.workspace_root.is_some() && b.workspace_root.is_some() &&
        a.shared_key.as_deref().is_some_and(|k| !k.is_empty()) && a.shared_key == b.shared_key
}

/// `path` under `from` (a seat's ~/workspace) as the same place under `to` (another seat's).
pub fn rebase_root(path: &str, from: &str, to: &str) -> Option<String> {
    let rest = path.strip_prefix(from.trim_end_matches('/'))?;
    if !rest.is_empty() && !rest.starts_with('/') { return None; }
    Some(format!("{}{rest}", to.trim_end_matches('/')))
}

fn bad(msg: &str) -> SyncError {
    SyncError::new("BAD_TARGET", msg)
}

impl Target {
    pub fn checked(&self) -> Result<Target> {
        let h = &self.host;
        if h.is_empty() || h.starts_with('-') || !h.chars().all(|c| c.is_ascii_alphanumeric() || "._@:%-".contains(c)) {
            return Err(bad("invalid SSH target"));
        }
        if self.port == Some(0) {
            return Err(bad("invalid port"));
        }
        if let Some(u) = &self.user {
            let mut cs = u.chars();
            let first_ok = cs.next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false);
            if !first_ok || !cs.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
                return Err(bad("invalid user"));
            }
        }
        if let Some(w) = &self.workspace_id {
            if w.is_empty() || w.len() > 80 || !w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                return Err(bad("invalid workspace"));
            }
        }
        if let Some(i) = &self.identity_file {
            if i.contains('\0') {
                return Err(bad("invalid key file"));
            }
        }
        if let Some(fingerprint) = &self.key_fingerprint {
            if !fingerprint.starts_with("SHA256:") || fingerprint.len() != 50 ||
                !fingerprint[7..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/') {
                return Err(bad("invalid public key fingerprint"));
            }
        }
        if let Some(root) = &self.workspace_root {
            if !root.starts_with('/') || root == "/" || root.len() > 4096 || root.contains(['\\', '\0', '\n', '\r']) ||
                root[1..].split('/').any(|p| p.is_empty() || p == "." || p == "..") {
                return Err(bad("invalid workspace root"));
            }
        }
        Ok(Target { remote_base: None, ..self.clone() })
    }
}

fn check_remote_path(p: &str) -> Result<String> {
    let s = p.trim();
    if s.is_empty() || s.contains('\0') || s.split('/').any(|x| x == "..") {
        return Err(SyncError::new("BAD_PATH", "invalid cloud location"));
    }
    Ok(s.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub local_path: String,
    pub target: Target,
    pub remote_path: String,
    pub mode: String,
    /// End-to-end encryption policy (the key itself lives in the OS keychain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt: Option<crate::crypt::EncryptPolicy>,
    /// 0.3.65: the wrapped folder key (crypt::WrappedKey JSON) this computer keeps in the cloud.
    /// Kept after encryption is turned off, so only this copy is removed from the cloud then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    pub id: String,
    pub workspace_id: Option<String>,
    pub local_path: String,
    pub remote_path: String,
    pub host: String,
    pub mode: String,
    pub status: Option<Status>,
    pub line: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt: Option<crate::crypt::EncryptPolicy>,
    /// The folder key is on this computer.
    #[serde(default)]
    pub has_key: bool,
    /// Node 1.0.28: "host:port/var/lib/openwises/ws/<key>" when the folder lives in an account
    /// workspace; every seat of that account on that node shows and uses the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
    /// 0.3.65 recovery code: "saved" (a wrapped key is kept in the cloud), "missing" (encrypted
    /// here but no recovery code yet), "locked" (the cloud copy is encrypted and this computer
    /// has no key: enter the recovery code). None: not known yet / not encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_state: Option<String>,
}

/// The account-workspace key of a target (see FolderView::shared).
pub fn shared_key(t: &Target) -> Option<String> {
    if !same_shared_workspace(t, t) { return None; }
    Some(format!("{}:{}/{}", t.host, t.port.unwrap_or(22), t.shared_key.as_deref().unwrap_or("")))
}

pub type TransportFor = Arc<dyn Fn(&Target) -> Transport + Send + Sync>;
pub type EngineTweak = Arc<dyn Fn(&mut SyncOptions) + Send + Sync>;
/// Folder key lookup (the app reads the OS keychain).
pub type KeyFor = Arc<dyn Fn(&str) -> Option<[u8; 32]> + Send + Sync>;

struct Slot {
    engine: FolderSync,
    forward: JoinHandle<()>,
}

struct Svc {
    state_dir: PathBuf,
    lang: &'static str,
    transport_for: TransportFor,
    tweak: Option<EngineTweak>,
    keys: Option<KeyFor>,
    folders: Mutex<Vec<Folder>>,
    engines: Mutex<HashMap<String, Slot>>,
    /// Live folders whose node copy is in use (a conversation started it).
    live: Mutex<HashSet<String>>,
    tx: broadcast::Sender<FolderView>,
    save_lock: tokio::sync::Mutex<()>,
    change_lock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct FolderSyncService(Arc<Svc>);

impl FolderSyncService {
    /// `lang` may be a locale ("zh-CN") or "zh"/"en".
    pub fn new(state_dir: impl Into<PathBuf>, lang: &str, transport_for: TransportFor) -> Self {
        let (tx, _) = broadcast::channel(256);
        FolderSyncService(Arc::new(Svc {
            state_dir: state_dir.into(),
            lang: pick_lang(lang),
            transport_for,
            tweak: None,
            keys: None,
            folders: Mutex::new(Vec::new()),
            engines: Mutex::new(HashMap::new()),
            live: Mutex::new(HashSet::new()),
            tx,
            save_lock: tokio::sync::Mutex::new(()),
            change_lock: tokio::sync::Mutex::new(()),
        }))
    }

    /// Adjusts every engine's options (timings in tests). Call before `load`.
    pub fn with_engine_tweak(self, tweak: EngineTweak) -> Self {
        let svc = Arc::try_unwrap(self.0).unwrap_or_else(|_| panic!("with_engine_tweak must be called before the service is shared"));
        FolderSyncService(Arc::new(Svc { tweak: Some(tweak), ..svc }))
    }

    /// Where folder keys come from. Call before `load`.
    pub fn with_keys(self, keys: KeyFor) -> Self {
        let svc = Arc::try_unwrap(self.0).unwrap_or_else(|_| panic!("with_keys must be called before the service is shared"));
        FolderSyncService(Arc::new(Svc { keys: Some(keys), ..svc }))
    }

    fn key_of(&self, id: &str) -> Option<[u8; 32]> { self.0.keys.as_ref().and_then(|k| k(id)) }

    /// Whether the folder's engine should run: sync folders always, live folders only while in use.
    fn runs(&self, f: &Folder) -> bool {
        f.mode == "sync" || (f.mode == "live" && self.0.live.lock().unwrap().contains(&f.id))
    }

    /// The node path a folder must use in `mode` (scope check and mode switch).
    fn expected_remote(root: &str, f: &Folder, mode: &str) -> Option<String> {
        let name = Path::new(&f.local_path).file_name().and_then(|n| n.to_str())?;
        Some(if mode == "live" { live_remote(root, &f.id, name) } else { format!("{}/{}", root.trim_end_matches('/'), name) })
    }

    /// Starts a live folder's node copy afresh: the saved base is dropped, so this computer's files
    /// are uploaded into the (just emptied) private folder; nothing on this computer is deleted.
    pub async fn live_start(&self, id: &str) -> Result<FolderView> {
        let _change = self.0.change_lock.lock().await;
        let f = self.find(id)?;
        if f.mode != "live" { return Err(SyncError::new("BAD_MODE", "not a live folder")); }
        let running = self.0.engines.lock().unwrap().contains_key(id);
        if !running {
            let _ = tokio::fs::remove_file(self.base_path(id)).await;
            self.0.live.lock().unwrap().insert(id.to_string());
            if let Err(e) = self.start_engine(&f).await { self.0.live.lock().unwrap().remove(id); return Err(e); }
        }
        let v = self.view(&f);
        let _ = self.0.tx.send(v.clone());
        Ok(v)
    }

    /// Stops a live folder's sync BEFORE its node copy is deleted (so the deletion never reaches
    /// this computer) and forgets its base. Returns the node path to delete.
    pub async fn live_end(&self, id: &str) -> Result<String> {
        let _change = self.0.change_lock.lock().await;
        let f = self.find(id)?;
        if f.mode != "live" { return Err(SyncError::new("BAD_MODE", "not a live folder")); }
        self.stop_engine(id).await;
        self.0.live.lock().unwrap().remove(id);
        let _ = tokio::fs::remove_file(self.base_path(id)).await;
        let _ = self.0.tx.send(self.view(&f));
        Ok(f.remote_path)
    }

    pub fn live_active(&self, id: &str) -> bool { self.0.live.lock().unwrap().contains(id) }

    /// Turns encryption on/off or changes its policy; the engine restarts and the
    /// next cycle re-uploads files whose cloud copy no longer matches the policy.
    pub async fn set_encryption(&self, id: &str, policy: Option<crate::crypt::EncryptPolicy>) -> Result<FolderView> {
        self.set_encryption_with(id, policy, None).await
    }

    /// 0.3.65: like `set_encryption`, and also replaces the wrapped key kept in the cloud
    /// (`recovery` Some = the new crypt::WrappedKey JSON; None = keep the saved one).
    pub async fn set_encryption_with(&self, id: &str, policy: Option<crate::crypt::EncryptPolicy>, recovery: Option<String>) -> Result<FolderView> {
        let _change = self.0.change_lock.lock().await;
        if policy.as_ref().is_some_and(|p| !p.valid()) { return Err(SyncError::new("BAD_POLICY", "invalid encryption policy")); }
        if policy.is_some() && self.key_of(id).is_none() { return Err(SyncError::new("NO_KEY", "no folder key on this computer")); }
        {
            let mut folders = self.0.folders.lock().unwrap();
            let x = folders.iter_mut().find(|x| x.id == id).ok_or_else(|| SyncError::new("UNKNOWN", "unknown folder"))?;
            x.encrypt = policy;
            if recovery.is_some() { x.recovery = recovery; }
        }
        self.save().await?;
        self.stop_engine(id).await;
        let f = self.find(id)?;
        if self.runs(&f) { self.start_engine(&f).await?; }
        let v = self.view(&f);
        let _ = self.0.tx.send(v.clone());
        Ok(v)
    }

    pub fn lang(&self) -> &'static str {
        self.0.lang
    }

    pub fn strings(&self) -> Table {
        table(self.0.lang)
    }

    fn config_path(&self) -> PathBuf {
        self.0.state_dir.join("folders.json")
    }

    fn base_path(&self, id: &str) -> PathBuf {
        self.0.state_dir.join(format!("base-{id}.json"))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<FolderView> {
        self.0.tx.subscribe()
    }

    /// Synchronous read of saved folders (used at startup before exposing the service
    /// to sync_list so the UI never observes an empty list during initial boot).
    pub fn load_sync(&self) -> Result<()> {
        match std::fs::read_to_string(self.config_path()) {
            Ok(text) => {
                let v: Value = serde_json::from_str(&text).map_err(|e| SyncError::new("IO", e.to_string()))?;
                let folders: Vec<Folder> = v.get("folders").cloned().map(serde_json::from_value).transpose().map_err(|e| SyncError::new("IO", e.to_string()))?.unwrap_or_default();
                *self.0.folders.lock().unwrap() = folders;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        self.announce_all();
        Ok(())
    }

    /// Broadcasts the current view of every saved folder to subscribers.
    pub fn announce_all(&self) {
        for v in self.list() {
            let _ = self.0.tx.send(v);
        }
    }

    /// Reads the saved folders and announces each one (no network).
    pub async fn load(&self) -> Result<()> {
        let _change = self.0.change_lock.lock().await;
        match tokio::fs::read_to_string(self.config_path()).await {
            Ok(text) => {
                let v: Value = serde_json::from_str(&text).map_err(|e| SyncError::new("IO", e.to_string()))?;
                let folders: Vec<Folder> = v.get("folders").cloned().map(serde_json::from_value).transpose().map_err(|e| SyncError::new("IO", e.to_string()))?.unwrap_or_default();
                *self.0.folders.lock().unwrap() = folders;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        self.announce_all();
        Ok(())
    }

    /// Starts every folder in sync mode that is not running yet.
    pub async fn start_all(&self) {
        let _change = self.0.change_lock.lock().await;
        let folders = self.0.folders.lock().unwrap().clone();
        for f in folders {
            let running = self.0.engines.lock().unwrap().contains_key(&f.id);
            if f.mode == "sync" && !running {
                let _ = self.start_engine(&f).await;
            }
        }
    }

    /// load + start_all.
    pub async fn start(&self) -> Result<()> {
        self.load().await?;
        self.start_all().await;
        Ok(())
    }

    pub async fn stop(&self) {
        let _change = self.0.change_lock.lock().await;
        let slots: Vec<Slot> = self.0.engines.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in slots {
            s.forward.abort();
            s.engine.stop().await;
        }
    }

    async fn save(&self) -> Result<()> {
        let _g = self.0.save_lock.lock().await;
        let folders = self.0.folders.lock().unwrap().clone();
        let body = serde_json::to_vec_pretty(&serde_json::json!({"v": 1, "folders": folders})).map_err(|e| SyncError::new("IO", e.to_string()))?;
        let path = self.config_path();
        let dir = self.0.state_dir.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            write_private(&path, &body)
        })
        .await
        .map_err(|e| SyncError::new("IO", e.to_string()))?
    }

    async fn start_engine(&self, f: &Folder) -> Result<()> {
        if f.target.key_fingerprint.is_some() || f.target.workspace_root.is_some() {
            f.target.checked()?;
            let root = f.target.workspace_root.as_deref().ok_or_else(|| bad("missing project scope"))?;
            if f.target.key_fingerprint.is_none() { return Err(bad("missing public identity")); }
            let local = Path::new(&f.local_path);
            let meta = std::fs::symlink_metadata(local)?;
            if !meta.is_dir() || meta.file_type().is_symlink() || std::fs::canonicalize(local)? != local {
                return Err(bad("local project scope changed"));
            }
            let name = local.file_name().and_then(|name| name.to_str()).ok_or_else(|| bad("invalid local folder"))?;
            if name.contains(['\\', '\0', '\r', '\n']) || Some(&f.remote_path) != Self::expected_remote(root, f, &f.mode).as_ref() {
                return Err(bad("cloud project scope changed"));
            }
        }
        let mut opts = SyncOptions::new(&f.local_path, &f.remote_path, self.base_path(&f.id));
        if let Some(tw) = &self.0.tweak {
            tw(&mut opts);
        }
        // Encryption off but a key exists (it was on before): keep the key so sealed
        // cloud copies can still be read and turned back into plain files.
        let key = self.key_of(&f.id);
        opts.crypt = match (&f.encrypt, key) {
            (Some(p), k) => Some(crate::crypt::FolderCrypt::new(p.clone(), k)),
            (None, Some(k)) => Some(crate::crypt::FolderCrypt::new(crate::crypt::EncryptPolicy { mode: "globs".into(), globs: Vec::new() }, Some(k))),
            (None, None) => None,
        };
        if f.encrypt.is_some() { opts.recovery = f.recovery.clone(); } else if opts.crypt.is_some() { opts.recovery_off = f.recovery.clone(); }
        let engine = FolderSync::new(opts, (self.0.transport_for)(&f.target));
        let mut rx = engine.subscribe();
        let weak = Arc::downgrade(&self.0);
        let id = f.id.clone();
        let forward = tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                let Some(svc) = weak.upgrade() else { return };
                let me = FolderSyncService(svc);
                if let Some(v) = me.view_of(&id) {
                    let _ = me.0.tx.send(v);
                }
            }
        });
        self.0.engines.lock().unwrap().insert(f.id.clone(), Slot { engine: engine.clone(), forward });
        engine.run().await
    }

    async fn stop_engine(&self, id: &str) {
        let slot = self.0.engines.lock().unwrap().remove(id);
        if let Some(s) = slot {
            s.forward.abort();
            s.engine.stop().await;
        }
    }

    fn view(&self, f: &Folder) -> FolderView {
        let (status, cloud) = self.0.engines.lock().unwrap().get(&f.id).map(|s| (Some(s.engine.status()), s.engine.cloud_recovery())).unwrap_or((None, None));
        let has_key = self.key_of(&f.id).is_some();
        let recovery_state = match (&f.encrypt, has_key, &cloud) {
            (_, false, Some(Some(_))) => Some("locked"),
            (Some(_), true, _) if f.recovery.is_some() => Some("saved"),
            (Some(_), true, Some(Some(_))) => Some("saved"),
            (Some(_), true, Some(None)) => Some("missing"),
            _ => None,
        }.map(str::to_string);
        FolderView {
            id: f.id.clone(),
            workspace_id: f.target.workspace_id.clone(),
            local_path: f.local_path.clone(),
            remote_path: f.remote_path.clone(),
            host: f.target.host.clone(),
            mode: f.mode.clone(),
            line: status_line(self.0.lang, status.as_ref(), &f.mode, Some(now_ms())),
            status,
            encrypt: f.encrypt.clone(),
            has_key,
            shared: shared_key(&f.target),
            recovery_state,
        }
    }

    fn view_of(&self, id: &str) -> Option<FolderView> {
        let f = self.0.folders.lock().unwrap().iter().find(|f| f.id == id).cloned()?;
        Some(self.view(&f))
    }

    fn find(&self, id: &str) -> Result<Folder> {
        self.0.folders.lock().unwrap().iter().find(|f| f.id == id).cloned().ok_or_else(|| SyncError::new("UNKNOWN", "unknown folder"))
    }

    /// Native-only read snapshot. This includes the SSH grant and must never be
    /// serialized to the renderer in place of the existing safe FolderView.
    /// 0.3.65: the wrapped key of a folder: the copy saved on this computer, else the one its
    /// running engine read from the cloud.
    pub fn recovery_blob(&self, id: &str) -> Option<String> {
        let saved = self.0.folders.lock().unwrap().iter().find(|f| f.id == id).and_then(|f| f.recovery.clone());
        saved.or_else(|| self.0.engines.lock().unwrap().get(id).and_then(|s| s.engine.cloud_recovery()).flatten())
    }

    pub fn folder_snapshot(&self, id: &str) -> Result<(Folder, Option<Status>)> {
        let folders = self.0.folders.lock().unwrap();
        let folder = folders.iter().find(|f| f.id == id).cloned()
            .ok_or_else(|| SyncError::new("UNKNOWN", "unknown folder"))?;
        let status = self.0.engines.lock().unwrap().get(id).map(|slot| slot.engine.status());
        Ok((folder, status))
    }

    /// Per-file badges for one directory of a folder (see states.rs).
    pub fn file_states(&self, id: &str, dir: &str) -> Result<Vec<crate::states::FileState>> {
        let (f, status) = self.folder_snapshot(id)?;
        let dir = dir.trim_matches('/');
        if !dir.is_empty() { crate::local::check_rel(dir)?; }
        let text = std::fs::read_to_string(self.base_path(id)).unwrap_or_default();
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        let base: std::collections::HashMap<String, crate::reconcile::Entry> = saved.get("base").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
        let last = status.as_ref().and_then(|s| s.last_synced_at).or_else(|| saved.get("lastSyncedAt").and_then(serde_json::Value::as_i64));
        let root = Path::new(&f.local_path);
        let base_ig: Vec<String> = crate::ignore::DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
        let ig = crate::ignore::Ignores::compile(&crate::ignore::project_ignores(root, &base_ig));
        Ok(crate::states::file_states(root, dir, &ig, &base, status.as_ref(), last))
    }

    pub fn list(&self) -> Vec<FolderView> {
        let folders = self.0.folders.lock().unwrap().clone();
        folders.iter().map(|f| self.view(f)).collect()
    }

    /// `remote_path` defaults to `<target.remote_base>/<folder name>`, else `~/<folder name>`.
    pub async fn add(&self, local_path: &Path, target: Target, remote_path: Option<String>, mode: &str) -> Result<FolderView> {
        let _change = self.0.change_lock.lock().await;
        if !MODES.contains(&mode) {
            return Err(SyncError::new("BAD_MODE", "invalid mode"));
        }
        let abs = std::path::absolute(local_path)?;
        if !std::fs::symlink_metadata(&abs).map(|m| m.is_dir() && !m.file_type().is_symlink()).unwrap_or(false) {
            return Err(SyncError::new("NOT_FOLDER", "not a folder"));
        }
        // Store the physical native-picker selection, without scanning it.
        let abs = std::fs::canonicalize(abs)?;
        let abs_s = abs.to_string_lossy().into_owned();
        if self.0.folders.lock().unwrap().iter().any(|f| f.local_path == abs_s) {
            return Err(SyncError::new("EXISTS", "folder already added"));
        }
        let checked = target.checked()?;
        let base = target.remote_base.as_deref().map(|b| b.trim_end_matches('/')).filter(|b| !b.is_empty()).unwrap_or("~").to_string();
        let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let id = uuid::Uuid::new_v4().to_string();
        let remote = if mode == "live" { live_remote(&base, &id, &name) } else { check_remote_path(&remote_path.unwrap_or_else(|| format!("{base}/{name}")))? };
        let f = Folder { id, local_path: abs_s, target: checked, remote_path: remote, mode: mode.to_string(), encrypt: None, recovery: None };
        {
            let mut folders = self.0.folders.lock().unwrap();
            if folders.iter().any(|existing| existing.local_path == f.local_path) {
                return Err(SyncError::new("EXISTS", "folder already added"));
            }
            if folders.iter().any(|existing| existing.remote_path == f.remote_path &&
                existing.target.host == f.target.host && existing.target.port == f.target.port &&
                existing.target.user == f.target.user && existing.target.workspace_id == f.target.workspace_id) {
                return Err(SyncError::new("REMOTE_EXISTS", "cloud folder is already mapped"));
            }
            folders.push(f.clone());
        }
        self.save().await?;
        if mode == "sync" {
            self.start_engine(&f).await?;
        }
        Ok(self.view(&f))
    }

    pub async fn set_mode(&self, id: &str, mode: &str) -> Result<FolderView> {
        let _change = self.0.change_lock.lock().await;
        if !MODES.contains(&mode) {
            return Err(SyncError::new("BAD_MODE", "invalid mode"));
        }
        let f = self.find(id)?;
        if f.mode == mode {
            return Ok(self.view(&f));
        }
        // Into or out of live: the node path changes (private working copy <-> workspace folder),
        // so the saved base no longer describes it.
        let moves = f.mode == "live" || mode == "live";
        let new_remote = if moves {
            let root = f.target.workspace_root.as_deref().map(str::to_string).or_else(|| {
                let r = f.remote_path.trim_end_matches('/');
                let up = |p: &str| p.rsplit_once('/').map(|(a, _)| a.to_string());
                if f.mode == "live" { up(r).and_then(|x| up(&x)).and_then(|x| up(&x)) } else { up(r) }
            }).ok_or_else(|| bad("missing project scope"))?;
            Some(Self::expected_remote(&root, &f, mode).ok_or_else(|| bad("invalid local folder"))?)
        } else { None };
        if moves { self.stop_engine(id).await; self.0.live.lock().unwrap().remove(id); }
        {
            let mut folders = self.0.folders.lock().unwrap();
            if let Some(x) = folders.iter_mut().find(|x| x.id == id) {
                x.mode = mode.to_string();
                if let Some(r) = &new_remote { x.remote_path = r.clone(); }
            }
        }
        self.save().await?;
        self.stop_engine(id).await;
        if moves { let _ = tokio::fs::remove_file(self.base_path(id)).await; }
        let f = self.find(id)?;
        if mode == "sync" {
            self.start_engine(&f).await?;
        }
        let v = self.view(&f);
        let _ = self.0.tx.send(v.clone());
        Ok(v)
    }

    /// Stops syncing; files on both sides stay untouched.
    pub async fn remove(&self, id: &str) -> Result<()> {
        let _change = self.0.change_lock.lock().await;
        self.find(id)?;
        self.stop_engine(id).await;
        self.0.live.lock().unwrap().remove(id);
        self.0.folders.lock().unwrap().retain(|f| f.id != id);
        self.save().await?;
        let _ = tokio::fs::remove_file(self.base_path(id)).await;
        Ok(())
    }

    /// Used only after the native folder picker explicitly selects the same
    /// existing folder again. A legacy grant can gain its public-key/scope
    /// binding, while retaining its opaque ID, mode, sync base and both copies.
    /// This cannot move a folder to another subscription, SSH identity or path.
    /// After the app connected to the same seat and workspace with a new key
    /// of its own (the key was regenerated or re-registered), saved projects of
    /// that workspace follow the new key. Everything else (host, port, user,
    /// workspace, cloud folder) must be unchanged. Returns how many moved.
    pub async fn rebind_identity(&self, workspace_id: &str, current: &Target) -> usize {
        let Ok(current) = current.checked() else { return 0 };
        if current.key_fingerprint.is_none() || current.workspace_root.is_none() || current.workspace_id.as_deref() != Some(workspace_id) { return 0; }
        let moved: Vec<Folder> = {
            let _change = self.0.change_lock.lock().await;
            let mut out = Vec::new();
            {
                let mut folders = self.0.folders.lock().unwrap();
                for f in folders.iter_mut() {
                    let t = &f.target;
                    let same_scope = t.workspace_id.as_deref() == Some(workspace_id) && t.host == current.host && t.port == current.port &&
                        t.user == current.user && t.workspace_root.is_some() && t.workspace_root == current.workspace_root;
                    let key_changed = t.key_fingerprint != current.key_fingerprint || t.identity_file != current.identity_file;
                    if same_scope && key_changed && t.key_fingerprint.is_some() {
                        f.target = current.clone();
                        out.push(f.clone());
                    }
                }
            }
            if !out.is_empty() && self.save().await.is_err() { return 0; }
            out
        };
        for f in &moved {
            self.stop_engine(&f.id).await;
            if self.runs(f) { let _ = self.start_engine(f).await; }
        }
        moved.len()
    }

    /// Node 1.0.29 upgrade: this seat's ~/workspace became the account workspace (the node merged
    /// the old files into it; the path is the same). Saved folders of this seat get the account key,
    /// keeping IDs, modes and sync bases: nothing is uploaded again. A folder saved per seat on two
    /// seats of the account (same local folder) is kept once; the other mapping goes (files stay).
    pub async fn migrate_to_shared(&self, workspace_id: &str, current: &Target) -> usize {
        let Ok(current) = current.checked() else { return 0 };
        if current.workspace_id.as_deref() != Some(workspace_id) || !same_shared_workspace(&current, &current) { return 0; }
        let (moved, dupes): (Vec<Folder>, Vec<String>) = {
            let _change = self.0.change_lock.lock().await;
            let mut out = Vec::new();
            {
                let mut folders = self.0.folders.lock().unwrap();
                for f in folders.iter_mut() {
                    let t = &f.target;
                    if t.workspace_id.as_deref() != Some(workspace_id) || t.host != current.host || t.port != current.port ||
                        t.user != current.user || t.workspace_root != current.workspace_root || t.shared_key.is_some() { continue; }
                    f.target = current.clone();
                    out.push(f.clone());
                }
            }
            if !out.is_empty() && self.save().await.is_err() { return 0; }
            let folders = self.0.folders.lock().unwrap();
            let mut seen: Vec<(String, String)> = Vec::new();
            let mut dupes = Vec::new();
            for f in folders.iter() {
                let Some(k) = shared_key(&f.target) else { continue };
                let local = std::fs::canonicalize(&f.local_path).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| f.local_path.clone());
                if seen.iter().any(|(a, b)| *a == k && *b == local) {
                    if out.iter().any(|m| m.id == f.id) { dupes.push(f.id.clone()); }
                } else { seen.push((k, local)); }
            }
            (out, dupes)
        };
        for id in &dupes { let _ = self.remove(id).await; }
        for f in moved.iter().filter(|f| !dupes.contains(&f.id)) {
            self.stop_engine(&f.id).await;
            if self.runs(f) { let _ = self.start_engine(f).await; }
        }
        moved.len()
    }

    /// A seat of the account on this node connected while folders of the same
    /// account workspace sync through a seat that is not connected (ended,
    /// switched): they continue through this seat. IDs, sync bases and live
    /// state stay; the files are already on the node.
    pub async fn adopt_shared(&self, current: &Target, connected: &(dyn Fn(&str) -> bool + Sync)) -> usize {
        let Ok(current) = current.checked() else { return 0 };
        let Some(me) = current.workspace_id.clone() else { return 0 };
        let moved: Vec<Folder> = {
            let _change = self.0.change_lock.lock().await;
            let mut out = Vec::new();
            {
                let mut folders = self.0.folders.lock().unwrap();
                for f in folders.iter_mut() {
                    let other = f.target.workspace_id.clone().unwrap_or_default();
                    if other == me || connected(&other) || !same_shared_workspace(&f.target, &current) { continue; }
                    let (Some(from), Some(to)) = (f.target.workspace_root.clone(), current.workspace_root.clone()) else { continue };
                    let Some(path) = rebase_root(&f.remote_path, &from, &to) else { continue };
                    f.remote_path = path;
                    f.target = current.clone();
                    out.push(f.clone());
                }
            }
            if !out.is_empty() && self.save().await.is_err() { return 0; }
            out
        };
        for f in &moved {
            self.stop_engine(&f.id).await;
            if self.runs(f) { let _ = self.start_engine(f).await; }
        }
        moved.len()
    }

    pub async fn reauthorize_selected(&self, id: &str, target: Target) -> Result<FolderView> {
        let _change = self.0.change_lock.lock().await;
        let target = target.checked()?;
        if target.key_fingerprint.is_none() || target.workspace_root.is_none() {
            return Err(bad("missing project grant"));
        }
        let current = self.find(id)?;
        let local_meta = std::fs::symlink_metadata(&current.local_path)?;
        if !local_meta.is_dir() || local_meta.file_type().is_symlink() { return Err(bad("invalid local folder")); }
        let selected = std::fs::canonicalize(&current.local_path)?;
        // Picked again from another seat of the same account on the same node:
        // the files are already there (one account workspace), nothing to upload.
        if current.target.workspace_id != target.workspace_id && same_shared_workspace(&current.target, &target) {
            return Ok(self.view(&current));
        }
        let same_namespace = current.target.host == target.host && current.target.port == target.port &&
            current.target.user == target.user && current.target.identity_file == target.identity_file &&
            current.target.workspace_id == target.workspace_id;
        let name = Path::new(&current.local_path).file_name().and_then(|n| n.to_str()).ok_or_else(|| bad("invalid local folder"))?;
        let _ = name;
        let expected_remote = Self::expected_remote(target.workspace_root.as_deref().unwrap(), &current, &current.mode).unwrap_or_default();
        if !same_namespace || current.remote_path != expected_remote {
            return Err(bad("project scope changed"));
        }
        if current.target.key_fingerprint.is_some() || current.target.workspace_root.is_some() {
            if current.target != target { return Err(bad("project grant changed")); }
            return Ok(self.view(&current));
        }
        {
            let mut folders = self.0.folders.lock().unwrap();
            let folder = folders.iter_mut().find(|f| f.id == id).ok_or_else(|| SyncError::new("UNKNOWN", "unknown folder"))?;
            folder.target = target;
            folder.local_path = selected.to_string_lossy().into_owned();
        }
        self.save().await?;
        self.stop_engine(id).await;
        let current = self.find(id)?;
        if self.runs(&current) { self.start_engine(&current).await?; }
        Ok(self.view(&current))
    }

    /// Disconnecting pauses active transports while retaining IDs, modes,
    /// conflict bases and all files. Only an explicitly connected workspace
    /// resumes its previously selected real-time folders.
    pub async fn pause_for_workspace(&self, workspace_id: &str) {
        let _change = self.0.change_lock.lock().await;
        let ids: Vec<_> = self.0.folders.lock().unwrap().iter()
            .filter(|f| f.target.workspace_id.as_deref() == Some(workspace_id))
            .map(|f| f.id.clone()).collect();
        for id in ids { self.stop_engine(&id).await; }
    }

    pub async fn resume_for_workspace(&self, workspace_id: &str) {
        let _change = self.0.change_lock.lock().await;
        let folders: Vec<_> = self.0.folders.lock().unwrap().iter()
            .filter(|f| f.target.workspace_id.as_deref() == Some(workspace_id) && self.runs(f))
            .cloned().collect();
        for folder in folders {
            let engine = self.0.engines.lock().unwrap().get(&folder.id).map(|slot| slot.engine.clone());
            if let Some(engine) = engine {
                if engine.status().state == "offline" { engine.reconnect().await; }
            } else {
                let _ = self.start_engine(&folder).await;
            }
        }
    }

    /// Stops syncing every folder of one workspace (after it is removed). Files stay.
    pub async fn remove_for_workspace(&self, workspace_id: &str) -> Result<()> {
        let ids: Vec<String> = self.0.folders.lock().unwrap().iter().filter(|f| f.target.workspace_id.as_deref() == Some(workspace_id)).map(|f| f.id.clone()).collect();
        for id in ids {
            self.remove(&id).await?;
        }
        Ok(())
    }

    pub async fn sync_now(&self, id: &str) -> Result<FolderView> {
        let f = self.find(id)?;
        let engine = self.0.engines.lock().unwrap().get(id).map(|s| s.engine.clone());
        if let Some(e) = engine {
            if e.status().state == "offline" || e.status().state == "stopped" {
                e.reconnect().await;
            } else {
                e.sync_now().await;
            }
        } else if f.mode == "sync" || f.mode == "live" {
            let _change = self.0.change_lock.lock().await;
            if f.mode == "live" {
                self.0.live.lock().unwrap().insert(id.to_string());
            }
            if !self.0.engines.lock().unwrap().contains_key(id) {
                if let Err(e) = self.start_engine(&f).await {
                    if f.mode == "live" { self.0.live.lock().unwrap().remove(id); }
                    return Err(e);
                }
            }
        }
        Ok(self.view(&f))
    }

    pub async fn resolve(&self, id: &str, rel: &str, choice: &str) -> Result<ResolveOutcome> {
        self.find(id)?;
        let choice: Choice = choice.parse()?;
        let engine = self.0.engines.lock().unwrap().get(id).map(|s| s.engine.clone()).ok_or_else(|| SyncError::new("NOT_SYNCING", "folder is not syncing"))?;
        match engine.resolve(rel, choice).await {
            Err(e) if e.is("USE_KEEP_BOTH") => Ok(ResolveOutcome { ok: false, already: false, message: Some(t(self.0.lang, "useKeepBoth", &[])) }),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_validation() {
        assert!(Target { host: "-oProxyCommand=x".into(), ..Default::default() }.checked().is_err());
        assert!(Target { host: "a b".into(), ..Default::default() }.checked().is_err());
        assert!(Target { host: "h".into(), user: Some("9x".into()), ..Default::default() }.checked().is_err());
        assert!(Target { host: "h".into(), workspace_id: Some("sco_0123abcd".into()), ..Default::default() }.checked().is_ok());
        assert!(Target { host: "h".into(), workspace_id: Some("../x".into()), ..Default::default() }.checked().is_err());
        assert!(check_remote_path("~/a/../b").is_err());
        let j = serde_json::to_string(&Target { host: "h".into(), port: Some(22), remote_base: Some("/w".into()), ..Default::default() }).unwrap();
        assert_eq!(j, r#"{"host":"h","port":22}"#);
    }
}
