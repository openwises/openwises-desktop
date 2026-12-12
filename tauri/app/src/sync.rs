//! Folder sync between a local folder and the connected cloud workspace, over the
//! same hardened SSH arguments, key and pinned server key as the workspace.
use crate::state::{AppState, CmdError, CmdResult, Conn};
use crate::workspace::ssh_path_text;
use ow_core::ssh::{self, SshFiles};
use ow_sync::{ssh_transport, FolderSyncService, FolderView, ResolveOutcome, Target, Transport, AGENT_COMMAND};
use std::sync::Arc;
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};

pub(crate) fn sync_error(e: ow_sync::SyncError, lang: &str) -> CmdError {
    let (zh, en) = match e.code.as_str() {
        "EXISTS" => ("这个文件夹已经在同步了。", "This folder is already being synced."),
        "NOT_FOLDER" => ("请选择一个文件夹。", "Choose a folder."),
        "NOT_SYNCING" => ("这个文件夹没有在同步。", "This folder is not syncing."),
        "REMOTE_EXISTS" => ("这个云端项目目录已经关联了另一个本机文件夹。", "This cloud project folder is already mapped to another local folder."),
        "STALE" => ("文件在你处理冲突时又变了，请重新查看。", "The file changed while you were resolving it. Look again."),
        "OFFLINE" => ("还没连上节点，请稍后再试。", "Not connected to the node yet. Try again shortly."),
        "BAD_MODE" => ("这个文件夹正在切换同步方式，稍后再试。", "This folder is changing how it syncs; try again in a moment."),
        "LOCAL_MISSING" => ("找不到这台电脑上的文件夹，可能已被移动或删除。", "The folder on this computer was not found; it may have been moved or deleted."),
        "NO_KEY" => ("这台电脑没有这个文件夹的加密密钥，请输入恢复码。", "This computer lacks this folder's encryption key; enter the recovery code."),
        "LOCKED" => ("这个文件夹已加密，输入恢复码后开始同步。", "This folder is encrypted; enter the recovery code to start syncing."),
        "TIMEOUT" | "FILE_TIMEOUT" => ("节点响应太慢，稍后会自动重试。", "The node answered too slowly; it retries by itself."),
        "IO" => ("读写文件时出错，稍后会自动重试。", "A file could not be read or written; it retries by itself."),
        _ => ("同步没有完成，稍后会自动重试。", "Sync did not finish; it retries by itself."),
    };
    // 0.3.63: never the engine's raw English to the user; it goes to the log only.
    let base = if lang == "zh" { zh } else { en };
    CmdError::new(&e.code, base.to_string())
}

/// Starts the service (saved folders resume syncing) and forwards status to the window.
pub fn start(app: &tauri::AppHandle, state: &Arc<AppState>) {
    let st = state.clone();
    let transport_for: Arc<dyn Fn(&Target) -> Transport + Send + Sync> = Arc::new(move |t: &Target| {
        let st = st.clone();
        let t = t.clone();
        // Arguments are built at every (re)connect: the route (direct, or the
        // node channel's local port) follows the connected workspace.
        Arc::new(move || {
            let kh = ssh_path_text(&st.known_hosts_file());
            // A saved project is never authority to reuse a new subscription's
            // tunnel or to reconnect an old identity while signed out.
            let id = t.workspace_id.as_deref().ok_or_else(|| std::io::Error::other("project reconnect requires a connected workspace"))?;
            let conn = st.conn(id).map_err(|_| std::io::Error::other("workspace disconnected"))?;
            let current = project_target(&conn, id, &st.lang()).map_err(|_| std::io::Error::other("project connection unavailable"))?;
            if !same_target(&t, &current) {
                return Err(std::io::Error::other("PROJECT: project connection changed; select the project again"));
            }
            let key = ssh_path_text(&conn.key_file);
            let ep = conn.endpoint;
            let args = ssh::ssh_args(&ep, &SshFiles { key: &key, known_hosts: &kh }, AGENT_COMMAND, false).unwrap_or_default();
            if args.is_empty() {
                return Err(std::io::Error::other("invalid target"));
            }
            let (bin, mut full) = crate::nssh::ssh_cmd().unwrap_or_else(|| ("ssh".into(), Vec::new()));
            full.extend(args);
            (ssh_transport(bin, full))()
        }) as Transport
    });
    let keys = state.folder_keys.clone();
    // 0.3.46: per-file sync errors go to desktop.log (code and extension only).
    ow_sync::set_logger(crate::workspace::applog_any);
    let svc = FolderSyncService::new(state.data_dir.join("folder-sync"), &state.lang(), transport_for)
        .with_keys(Arc::new(move |id: &str| keys.get(id)));
    let mut rx = svc.subscribe();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(view) => {
                    let _ = handle.emit("sync-status", view);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    let _ = svc.load_sync();
    *state.sync.lock().unwrap() = Some(svc.clone());
    tauri::async_runtime::spawn(async move {
        let _ = svc.start().await;
    });
}

pub(crate) fn service(state: &AppState) -> CmdResult<FolderSyncService> {
    state.sync.lock().unwrap().clone().ok_or_else(|| CmdError::new("starting", "…"))
}

pub(crate) fn project_error(lang: &str) -> CmdError {
    CmdError::text("project_changed", lang,
        "项目关联已失效，请再点一次「＋ 打开本机文件夹…」选这个文件夹；本机和云端文件不会删除。",
        "The project connection changed. Click \"+ Open a local folder…\" and choose the folder again; local and cloud files are kept.")
}

fn normal_remote_root(value: &str) -> Option<&str> {
    if !value.starts_with('/') || value == "/" || value.len() > 4096 || value.contains(['\\', '\0', '\r', '\n']) ||
        value[1..].split('/').any(|p| p.is_empty() || p == "." || p == "..") {
        return None;
    }
    Some(value)
}

fn public_fingerprint(conn: &Conn, lang: &str) -> CmdResult<String> {
    let path = PathBuf::from(format!("{}.pub", conn.key_file.to_string_lossy()));
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(&path).map_err(|_| project_error(lang))?;
    let meta = file.metadata().map_err(|_| project_error(lang))?;
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err(project_error(lang)); }
    }
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 16384 {
        return Err(project_error(lang));
    }
    // Only the public half is inspected; OpenSSH remains the sole reader of
    // the private key. Bound this read even if a local file changes meanwhile.
    let mut bytes = Vec::new();
    file.take(16385).read_to_end(&mut bytes)
        .map_err(|_| project_error(lang))?;
    if bytes.len() > 16384 { return Err(project_error(lang)); }
    let text = std::str::from_utf8(&bytes).map_err(|_| project_error(lang))?;
    ssh::parse_key_line(text).map(|key| key.fingerprint).ok_or_else(|| project_error(lang))
}

fn project_target(conn: &Conn, sub_id: &str, lang: &str) -> CmdResult<Target> {
    let root = normal_remote_root(&conn.endpoint.workspace).ok_or_else(|| project_error(lang))?;
    Ok(Target {
        host: conn.endpoint.host.clone(), port: Some(conn.endpoint.port), user: Some(conn.endpoint.user.clone()),
        identity_file: Some(conn.key_file.to_string_lossy().into_owned()), workspace_id: Some(sub_id.into()),
        key_fingerprint: Some(public_fingerprint(conn, lang)?), workspace_root: Some(root.into()),
        remote_base: Some(root.into()),
        shared_key: conn.shared.clone(),
    })
}

fn same_target(saved: &Target, current: &Target) -> bool {
    // Node 1.0.28: every seat of the account on this node opens the same account
    // workspace (Claude seat, Codex seat, terminal): no second copy.
    if ow_sync::same_shared_workspace(saved, current) { return true; }
    saved.host == current.host && saved.port == current.port && saved.user == current.user &&
        saved.identity_file == current.identity_file && saved.workspace_id == current.workspace_id &&
        saved.key_fingerprint.is_some() && saved.key_fingerprint == current.key_fingerprint &&
        saved.workspace_root.is_some() && saved.workspace_root == current.workspace_root
}

fn selected_root(folder: &ow_sync::service::Folder, status: Option<&ow_sync::Status>, current: &Target, lang: &str) -> CmdResult<String> {
    if !same_target(&folder.target, current) { return Err(project_error(lang)); }
    match folder.mode.as_str() {
        "local" => return Err(CmdError::text("project_local", lang,
            "这个项目仅保存在本机。请选择云端或实时同步模式后再使用云端工具。",
            "This project is local only. Choose cloud or real-time sync mode before using cloud tools.")),
        "sync" | "live" => {
            // A live folder is usable only while its node copy is in use (a conversation started it).
            if folder.mode == "live" && status.is_none() { return Err(CmdError::text("project_live", lang,
                "这个文件夹在本机，对话开始时才会复制到节点。", "This folder stays on this computer; it is copied to the node when a conversation starts.")); }
            // Usable once the first sync has created the cloud folder; later
            // errors, skipped files and conflicts only show a notice.
            // 0.3.48 P0: a local-first copy is usable as soon as it runs; files keep arriving
            // while the agent works (0.3.46). Reopening a conversation after connect (the idle copy was purged,
            // a new one is uploading 5,706 files) never waits for the whole upload.
            // 0.3.61: sync never blocks work: a 「同步到云端」 folder is usable while its first sync runs
            // (the terminal makes the folder on the node if it is not there yet; files keep arriving).
            let ready = folder.mode == "live" || folder.mode == "sync" || status.is_some_and(|s| s.last_synced_at.is_some());
            if !ready { return Err(CmdError::text("project_sync", lang,
                "项目还在第一次同步，云端文件夹建好后就能打开。", "The project is still on its first sync; it opens as soon as the cloud folder exists.")); }
        }
        "cloud" => {},
        _ => return Err(project_error(lang)),
    }
    let local = Path::new(&folder.local_path);
    let meta = std::fs::symlink_metadata(local).map_err(|_| project_error(lang))?;
    if !meta.is_dir() || meta.file_type().is_symlink() || std::fs::canonicalize(local).map_err(|_| project_error(lang))? != local {
        return Err(project_error(lang));
    }
    let name = local.file_name().and_then(|n| n.to_str()).ok_or_else(|| project_error(lang))?;
    if name.is_empty() || name.contains(['/', '\\', '\0', '\r', '\n']) || name == "." || name == ".." {
        return Err(project_error(lang));
    }
    let root = current.workspace_root.as_deref().ok_or_else(|| project_error(lang))?;
    // 0.3.47: from another seat of the account the same files are under that seat's ~/workspace.
    let saved = folder.target.workspace_root.as_deref().unwrap_or(root);
    let place = |r: &str| if folder.mode == "live" { ow_sync::service::live_remote(r, &folder.id, name) } else { format!("{r}/{name}") };
    if normal_remote_root(&folder.remote_path).is_none() || folder.remote_path != place(saved) {
        return Err(project_error(lang));
    }
    Ok(place(root))
}

/// A native project ID selects an existing picker-authorized mapping. The
/// renderer cannot provide a local path, remote cwd or SSH target. Callers that
/// use SSH must use this returned connection together with the returned root.
pub fn project_connection(state: &AppState, sub_id: &str, project_id: Option<&str>) -> CmdResult<(Conn, String)> {
    let conn = state.conn(sub_id)?;
    let Some(id) = project_id else { let root = conn.endpoint.workspace.clone(); return Ok((conn, root)); };
    let lang = state.lang();
    if id.len() != 36 || uuid::Uuid::parse_str(id).is_err() { return Err(project_error(&lang)); }
    let (folder, status) = service(state)?.folder_snapshot(id).map_err(|_| project_error(&lang))?;
    let current = project_target(&conn, sub_id, &lang)?;
    let root = selected_root(&folder, status.as_ref(), &current, &lang)?;
    Ok((conn, root))
}

// Root-only facade retained for callers that only need to display a path.
// Effectful callers use project_connection to avoid mixing two Conn snapshots.
#[allow(dead_code)]
pub fn project_workspace(state: &AppState, sub_id: &str, project_id: Option<&str>) -> CmdResult<String> {
    project_connection(state, sub_id, project_id).map(|(_, root)| root)
}

fn checked_selection_target(state: &AppState, sub_id: &str, original: &Target, epoch: Option<&str>) -> CmdResult<Target> {
    let lang = state.lang();
    let current = project_target(&state.conn(sub_id)?, sub_id, &lang)?;
    if epoch.is_none() || state.connection_epoch(sub_id).as_deref() != epoch || !same_target(original, &current) {
        // The connection was renewed while the folder chooser was open: nothing was added.
        return Err(CmdError::text("picker_reconnected", &lang,
            "连接刚刚重新建立，文件夹没有添加。请再点一次「＋ 打开本机文件夹…」。",
            "The connection was renewed while choosing; nothing was added. Click \"+ Open a local folder…\" again."));
    }
    Ok(current)
}

pub async fn pause_workspace(state: &AppState, sub_id: &str) {
    let svc = state.sync.lock().unwrap().clone();
    if let Some(svc) = svc { svc.pause_for_workspace(sub_id).await; }
}

/// After a successful connect: saved projects follow this app's current key
/// for the same seat and workspace (see FolderSyncService::rebind_identity).
pub async fn rebind_workspace(state: &AppState, sub_id: &str) {
    let svc = state.sync.lock().unwrap().clone();
    let Some(svc) = svc else { return };
    let Ok(conn) = state.conn(sub_id) else { return };
    if let Ok(target) = project_target(&conn, sub_id, &state.lang()) {
        svc.rebind_identity(sub_id, &target).await;
        svc.migrate_to_shared(sub_id, &target).await;
        let connected = |id: &str| seat_live(state, id);
        svc.adopt_shared(&target, &connected).await;
        svc.announce_all();
    }
}

pub async fn resume_workspace(state: &AppState, sub_id: &str) {
    let svc = state.sync.lock().unwrap().clone();
    if let Some(svc) = svc { svc.resume_for_workspace(sub_id).await; }
}

pub async fn stop_all(state: &AppState) {
    let svc = state.sync.lock().unwrap().clone();
    if let Some(svc) = svc { svc.stop().await; }
}

#[tauri::command]
pub fn sync_list(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<FolderView>> {
    Ok(service(&state)?.list())
}

/// 0.3.47: the account-workspace key of a connected seat (None: own ~/workspace or not connected).
/// The window shows a folder in every seat whose key equals the folder's `shared`.
#[tauri::command]
pub fn sync_shared_key(state: State<'_, Arc<AppState>>, sub_id: String) -> Option<String> {
    let conn = state.conn(&sub_id).ok()?;
    project_target(&conn, &sub_id, &state.lang()).ok().and_then(|t| ow_sync::shared_key(&t))
}

/// 0.3.60 P0 (hello): a seat counts as live for a folder only while it is connected AND still
/// usable. A seat revoked while the app runs keeps its connection entry; folders then stayed on it (OFFLINE)
/// instead of moving to the account's live seat on the same node.
pub(crate) fn seat_live(state: &AppState, id: &str) -> bool {
    if state.conn(id).is_err() { return false; }
    let subs = state.subscriptions.lock().unwrap();
    // Not loaded yet: trust the connection.
    subs.0 == 0 || subs.1.iter().any(|x| x.id == id && x.usable)
}

/// 0.3.68: the local folder of a project (the path the user picked), None for an unknown id.
pub fn local_path(state: &AppState, id: &str) -> Option<String> {
    if id.len() != 36 || uuid::Uuid::parse_str(id).is_err() { return None; }
    service(state).ok()?.folder_snapshot(id).ok().map(|(f, _)| f.local_path)
}

/// 0.3.61: the folder's mode ("sync" | "live" | "local" | "cloud"), None for an unknown id.
pub fn project_mode(state: &AppState, id: &str) -> Option<String> {
    service(state).ok()?.folder_snapshot(id).ok().map(|(f, _)| f.mode)
}

/// 0.3.47: the seat that runs node commands for a folder used from `sub_id`. The folder's own
/// seat, or (same account workspace on the same node) `sub_id` itself; when the folder's seat
/// is not connected the folder moves to `sub_id` first (same ID, nothing uploaded).
pub(crate) async fn folder_seat(state: &AppState, sub_id: &str, id: &str) -> CmdResult<String> {
    let lang = state.lang();
    let svc = service(state)?;
    let (folder, _) = svc.folder_snapshot(id).map_err(|_| project_error(&lang))?;
    let owner = folder.target.workspace_id.clone().unwrap_or_default();
    if owner == sub_id { return Ok(owner); }
    let current = project_target(&state.conn(sub_id)?, sub_id, &lang)?;
    if !ow_sync::same_shared_workspace(&folder.target, &current) { return Err(project_error(&lang)); }
    if seat_live(state, &owner) { return Ok(owner); }
    let connected = |x: &str| seat_live(state, x);
    svc.adopt_shared(&current, &connected).await;
    Ok(sub_id.to_string())
}

/// Opens the folder picker, then syncs that folder with `<workspace>/<folder name>`.
#[tauri::command]
pub async fn sync_choose(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, mode: Option<String>) -> CmdResult<Option<ChosenFolder>> {
    let lang = state.lang();
    let conn = state.conn(&sub_id)?;
    let original_epoch = state.connection_epoch(&sub_id);
    let original_target = project_target(&conn, &sub_id, &lang)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Debug builds only: the GUI e2e run stands in for the native picker.
    #[cfg(debug_assertions)]
    let e2e = std::env::var_os("OPENWISES_E2E_PICK").filter(|p| !p.is_empty()).map(|p| tauri_plugin_dialog::FilePath::Path(PathBuf::from(p)));
    #[cfg(not(debug_assertions))]
    let e2e: Option<tauri_plugin_dialog::FilePath> = None;
    if let Some(p) = e2e {
        let _ = tx.send(Some(p));
    } else {
        use tauri_plugin_dialog::DialogExt;
        app.dialog().file().pick_folder(move |p| {
            let _ = tx.send(p);
        });
    }
    let Some(picked) = rx.await.ok().flatten() else { return Ok(None) };
    // The native chooser can outlive a disconnect or account/node switch.
    let target = checked_selection_target(&state, &sub_id, &original_target, original_epoch.as_deref())?;
    let path = picked.into_path().map_err(|_| CmdError::text("path", &lang, "无法使用这个文件夹。", "This folder can't be used."))?;
    choose_selected(&state, &path, target, mode).await.map(Some)
}

/// After the native picker: adds the chosen folder (or reuses its saved mapping) for `target`.
pub(crate) async fn choose_selected(state: &AppState, path: &Path, target: Target, mode: Option<String>) -> CmdResult<ChosenFolder> {
    let lang = state.lang();
    let name = path.file_name().and_then(|s| s.to_str()).ok_or_else(|| project_error(&lang))?;
    if name.contains(['/', '\\', '\0', '\r', '\n']) { return Err(project_error(&lang)); }
    let meta = std::fs::symlink_metadata(path).map_err(|_| project_error(&lang))?;
    if !meta.is_dir() || meta.file_type().is_symlink() { return Err(project_error(&lang)); }
    let selected = std::fs::canonicalize(path).map_err(|_| project_error(&lang))?;
    let svc = service(state)?;
    // An explicit native re-selection can upgrade an old saved grant without
    // changing its ID, sync base or chosen mode. Nothing is rebound at startup.
    for view in svc.list() {
        if std::fs::symlink_metadata(&view.local_path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) &&
            std::fs::canonicalize(&view.local_path).is_ok_and(|p| p == selected) {
            match svc.reauthorize_selected(&view.id, target.clone()).await {
                Ok(view) => return Ok(ChosenFolder { view, size_warning: None, broad: None, estimate: None }),
                // 0.3.46 P0: the saved mapping belongs to another subscription/workspace or an old grant
                // (and is not listed in this workspace's panel). The fresh native pick replaces it; both
                // copies of the files stay untouched.
                Err(e) => {
                    crate::workspace::applog_any(&format!("folder re-pick: stale mapping replaced ({})", e.code));
                    svc.remove(&view.id).await.map_err(|e| sync_error(e, &lang))?;
                }
            }
            break;
        }
    }
    // Picker guard: never a whole drive; a home, Desktop/Documents or cloud-drive
    // root asks first (with its size), suggesting a project sub-folder.
    if selected.parent().is_none() || selected.components().count() <= 2 && cfg!(windows) {
        return Err(CmdError::text("drive_root", &lang, "不能把整个磁盘作为项目，请选择具体的项目文件夹。", "A whole drive can't be a project. Choose a specific project folder."));
    }
    let broad = broad_folder(&selected);
    let mut mode = mode.as_deref().unwrap_or("sync").to_string();
    let syncs = mode == "sync" || mode == "live";
    // A big folder is added without syncing first; the window asks before the upload starts.
    let mut size_warning = if syncs { large_folder(&selected) } else { None };
    if broad.is_some() && size_warning.is_none() && syncs {
        let base: Vec<String> = ow_sync::DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
        let ig = ow_sync::Ignores::compile(&ow_sync::project_ignores(&selected, &base));
        size_warning = Some(ow_sync::estimate(&selected, &ig, ow_sync::DEFAULT_MAX_FILE_BYTES, 4 * WARN_FILES));
    }
    if size_warning.is_some() { mode = "local".into(); }
    let estimate = if mode == "local" && size_warning.is_none() {
        let base: Vec<String> = ow_sync::DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
        let ig = ow_sync::Ignores::compile(&ow_sync::project_ignores(&selected, &base));
        Some(ow_sync::estimate(&selected, &ig, ow_sync::DEFAULT_MAX_FILE_BYTES, 4 * WARN_FILES))
    } else { size_warning.clone() };
    let view = svc.add(&selected, target, None, &mode).await.map_err(|e| sync_error(e, &lang))?;
    Ok(ChosenFolder { view, size_warning, broad, estimate })
}

/// Folders above these sizes ask before the first sync.
pub const WARN_FILES: u64 = 5_000; // 0.3.40: warn from 5,000 files
pub const WARN_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChosenFolder {
    #[serde(flatten)]
    view: FolderView,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_warning: Option<ow_sync::Estimate>,
    /// home | desktop | documents | onedrive | dropbox | icloud | gdrive
    #[serde(skip_serializing_if = "Option::is_none")]
    broad: Option<String>,
    /// Size of the folder when it was added without syncing (the opt-in row).
    #[serde(skip_serializing_if = "Option::is_none")]
    estimate: Option<ow_sync::Estimate>,
}

/// A folder too broad to be a project (its root).
pub fn broad_folder(p: &Path) -> Option<String> {
    let home = dirs::home_dir();
    if home.as_deref() == Some(p) { return Some("home".into()); }
    if let Some(h) = &home {
        for (sub, kind) in [("Desktop", "desktop"), ("Documents", "documents"), ("Library/Mobile Documents/com~apple~CloudDocs", "icloud")] {
            if p == h.join(sub) { return Some(kind.into()); }
        }
    }
    let name = p.file_name()?.to_string_lossy().to_string();
    if name == "OneDrive" || name.starts_with("OneDrive - ") { return Some("onedrive".into()); }
    if name == "Dropbox" { return Some("dropbox".into()); }
    if name == "Google Drive" || name == "My Drive" { return Some("gdrive".into()); }
    if name == "iCloud Drive" || name == "iCloudDrive" { return Some("icloud".into()); }
    None
}

fn large_folder(root: &Path) -> Option<ow_sync::Estimate> {
    let base: Vec<String> = ow_sync::DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
    let ig = ow_sync::Ignores::compile(&ow_sync::project_ignores(root, &base));
    let e = ow_sync::estimate(root, &ig, ow_sync::DEFAULT_MAX_FILE_BYTES, 4 * WARN_FILES);
    (e.capped || e.files > WARN_FILES || e.bytes > WARN_BYTES).then_some(e)
}

#[tauri::command]
pub async fn sync_set_mode(state: State<'_, Arc<AppState>>, id: String, mode: String) -> CmdResult<FolderView> {
    let lang = state.lang();
    // 0.3.45: leaving local-first deletes the node's temporary copy first (local files stay).
    if let Some(f) = service(&state)?.list().into_iter().find(|f| f.id == id) {
        if f.mode == "live" && mode != "live" {
            if let Some(sub) = f.workspace_id.clone() { crate::projects::live_end_purge(&state, &sub, &id).await?; }
        }
    }
    service(&state)?.set_mode(&id, &mode).await.map_err(|e| sync_error(e, &lang))
}

#[tauri::command]
pub async fn sync_remove(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<()> {
    let lang = state.lang();
    service(&state)?.remove(&id).await.map_err(|e| sync_error(e, &lang))
}

#[tauri::command]
pub async fn sync_now(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<FolderView> {
    let lang = state.lang();
    let v = service(&state)?.sync_now(&id).await.map_err(|e| sync_error(e, &lang))?;
    if let Some(line) = stuck_summary(&v) {
        crate::workspace::applog(&state, &line);
        report_stuck(state.inner(), &line);
    }
    Ok(v)
}

/// 0.3.18: files still not synced after 立即同步, as counts only (reason classes, error
/// codes, encryption mode) - never file names. None when nothing is stuck.
pub fn stuck_summary(v: &FolderView) -> Option<String> {
    let s = v.status.as_ref()?;
    let mut by: std::collections::BTreeMap<String, usize> = Default::default();
    for x in &s.large { if let Some(r) = &x.reason { *by.entry(r.clone()).or_default() += 1; } }
    if !s.conflicts.is_empty() { by.insert("conflict".into(), s.conflicts.len()); }
    let failed: Vec<String> = s.error.as_ref().map(|e| match &e.failed { Some(f) => f.iter().map(|x| x.code.clone()).collect(), None => vec![e.code.clone()] }).unwrap_or_default();
    if by.is_empty() && failed.is_empty() { return None; }
    let mut codes: std::collections::BTreeMap<String, usize> = Default::default();
    for c in failed { *codes.entry(c).or_default() += 1; }
    let fmt = |m: &std::collections::BTreeMap<String, usize>| m.iter().map(|(k, n)| format!("{k}:{n}")).collect::<Vec<_>>().join(",");
    let enc = v.encrypt.as_ref().map(|e| e.mode.as_str()).unwrap_or("off");
    Some(format!("sync stuck after sync-now: state={} skipped=[{}] failed=[{}] encrypt={} key={} mode={}", s.state, fmt(&by), fmt(&codes), enc, v.has_key, v.mode))
}

static STUCK_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn report_stuck(state: &Arc<AppState>, line: &str) {
    if !crate::workspace::diagnostics_enabled(state) { return; }
    let now = ow_core::now_secs();
    if now - STUCK_AT.load(std::sync::atomic::Ordering::SeqCst) < 600 { return; }
    STUCK_AT.store(now, std::sync::atomic::Ordering::SeqCst);
    crate::workspace::send_diagnostics(state.clone(), serde_json::json!({ "kind": "client_log", "app_version": env!("CARGO_PKG_VERSION"),
        "os": crate::workspace::os_label(), "result": "failed", "code": "sync_stuck", "summary": line.chars().take(300).collect::<String>(), "lines": [line] }));
}

/// Per-file sync badges for one directory of a project (Files drawer).
#[tauri::command]
pub async fn sync_file_states(state: State<'_, Arc<AppState>>, id: String, dir: String) -> CmdResult<Vec<ow_sync::FileState>> {
    let lang = state.lang();
    let svc = service(&state)?;
    tokio::task::spawn_blocking(move || svc.file_states(&id, &dir)).await
        .map_err(|_| project_error(&lang))?.map_err(|e| sync_error(e, &lang))
}

#[tauri::command]
pub async fn sync_resolve(state: State<'_, Arc<AppState>>, id: String, path: String, choice: String) -> CmdResult<ResolveOutcome> {
    let lang = state.lang();
    service(&state)?.resolve(&id, &path, &choice).await.map_err(|e| sync_error(e, &lang))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::ssh::Endpoint;
    use std::time::Duration;

    struct Fixture {
        _tmp: tempfile::TempDir,
        state: Arc<AppState>,
        conn: Conn,
        svc: FolderSyncService,
        local: PathBuf,
        workspace: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let local = root.join("selected").join("项目 #? 1");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir(&workspace).unwrap();
        let key = root.join("id_project");
        std::fs::write(&key, "PRIVATE CONTENT MUST NOT BE READ").unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0)).unwrap();
        }
        std::fs::write(format!("{}.pub", key.display()), "ssh-ed25519 AQIDBA== fixture\n").unwrap();
        let conn = Conn { endpoint: Endpoint {
            host: "node.example.com".into(), port: 22222, user: "u_project".into(),
            workspace: workspace.to_string_lossy().into_owned(), proxy_port: 0,
        }, key_file: key, shared: None };
        let state = AppState::new(root.join("app"), "en".into());
        let epoch = state.begin_connection("sco_a");
        assert!(state.finish_connection("sco_a", &epoch, conn.clone()));
        let transport: ow_sync::service::TransportFor = Arc::new(|_| ow_sync::loopback_transport("python3"));
        let svc = FolderSyncService::new(root.join("sync-state"), "en", transport).with_engine_tweak(Arc::new(|options| {
            options.debounce = Duration::from_secs(60);
            options.rescan = Duration::from_secs(600);
            options.remote_watch_sec = 60.0;
        }));
        *state.sync.lock().unwrap() = Some(svc.clone());
        Fixture { _tmp: tmp, state, conn, svc, local, workspace }
    }

    async fn grant(f: &Fixture, mode: &str) -> FolderView {
        let target = project_target(&f.conn, "sco_a", "en").unwrap();
        f.svc.add(&f.local, target, None, mode).await.unwrap()
    }

    #[test]
    fn broad_roots_are_recognized() {
        let h = dirs::home_dir().unwrap();
        assert_eq!(broad_folder(&h).as_deref(), Some("home"));
        assert_eq!(broad_folder(&h.join("Desktop")).as_deref(), Some("desktop"));
        assert_eq!(broad_folder(Path::new("/x/OneDrive - Contoso")).as_deref(), Some("onedrive"));
        assert_eq!(broad_folder(Path::new("/x/OneDrive/my-project")), None);
    }

    #[test]
    fn large_folder_warning_counts_only_synced_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        assert!(large_folder(d.path()).is_none());
        std::fs::create_dir(d.path().join("node_modules")).unwrap();
        for i in 0..50 { std::fs::write(d.path().join("node_modules").join(i.to_string()), "x").unwrap(); }
        assert!(large_folder(d.path()).is_none(), "node_modules is excluded by default");
    }

    #[tokio::test]
    async fn saved_projects_follow_a_new_key_for_the_same_seat_and_workspace() {
        let f = fixture();
        let view = grant(&f, "cloud").await;
        std::fs::write(format!("{}.pub", f.conn.key_file.display()), "ssh-ed25519 BQYHCA== regenerated\n").unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err(), "a new key invalidates the old grant");
        rebind_workspace(&f.state, "sco_a").await;
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_ok(), "reconnecting with the new key restores the project");
        // A different workspace root is never rebound.
        let mut other = f.conn.clone(); other.endpoint.workspace = f.workspace.parent().unwrap().to_string_lossy().into_owned();
        let epoch = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &epoch, other);
        rebind_workspace(&f.state, "sco_a").await;
        let epoch = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &epoch, f.conn.clone());
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_ok());
        assert_eq!(f.svc.list()[0].id, view.id);
    }

    // Node 1.0.29 / Desktop 0.3.47: one workspace per buyer account per node, bind-mounted
    // on every seat's ~/workspace; Desktop keys it by (node, account).
    #[tokio::test]
    async fn two_seats_of_one_account_share_one_synced_project() {
        let f = fixture();
        // Seat A before the node upgrade: its own ~/workspace, no key.
        let view = grant(&f, "cloud").await;
        let name = f.local.file_name().unwrap().to_string_lossy().into_owned();
        let root_a = f.conn.endpoint.workspace.clone();
        // The node upgrades: same path, now the account workspace.
        let mut a = f.conn.clone(); a.shared = Some("i1:acc_1".into());
        let e = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &e, a.clone());
        rebind_workspace(&f.state, "sco_a").await;
        assert_eq!(project_workspace(&f.state, "sco_a", Some(&view.id)).unwrap(), format!("{root_a}/{name}"), "same id, same path");
        assert_eq!(f.svc.list().len(), 1);
        assert!(f.svc.list()[0].shared.is_some(), "keyed by node + account");
        // Seat B (Codex seat, another user, its own ~/workspace path) of the same account on the node.
        let mut b = a.clone(); b.endpoint.user = "u_mk_bbbbbbbbbbbb".into(); b.endpoint.workspace = "/home/u_mk_bbbbbbbbbbbb/workspace".into();
        let e = f.state.begin_connection("sco_b"); f.state.finish_connection("sco_b", &e, b.clone());
        assert_eq!(project_workspace(&f.state, "sco_b", Some(&view.id)).unwrap(), format!("/home/u_mk_bbbbbbbbbbbb/workspace/{name}"));
        let tb = project_target(&b, "sco_b", "en").unwrap();
        f.svc.reauthorize_selected(&view.id, tb.clone()).await.expect("picking the folder again from seat B adds nothing");
        assert_eq!(f.svc.list().len(), 1, "no second copy");
        // Another account on the node, the same account on another node, or no key: refused.
        for (key, host) in [(Some("i1:acc_2"), None), (Some("i2:acc_1"), None), (None, None), (Some("i1:acc_1"), Some("another.example.com"))] {
            let mut c = b.clone(); c.shared = key.map(String::from); if let Some(h) = host { c.endpoint.host = h.into(); }
            let e = f.state.begin_connection("sco_c"); f.state.finish_connection("sco_c", &e, c);
            assert!(project_workspace(&f.state, "sco_c", Some(&view.id)).is_err(), "{key:?} {host:?}");
        }
        // Seat A ends: B adopts the folder (same id, path under B's ~/workspace, no upload).
        f.state.cancel_connection("sco_a");
        f.state.conns.lock().unwrap().remove("sco_a");
        rebind_workspace(&f.state, "sco_b").await;
        let v = &f.svc.list()[0];
        assert_eq!((v.id.as_str(), v.workspace_id.as_deref()), (view.id.as_str(), Some("sco_b")));
        assert_eq!(v.remote_path, format!("/home/u_mk_bbbbbbbbbbbb/workspace/{name}"));
    }

    #[tokio::test]
    async fn project_opaque_id_is_bound_to_current_subscription_connection_and_public_identity() {
        let f = fixture();
        let view = grant(&f, "cloud").await;
        let expected = f.workspace.join(f.local.file_name().unwrap()).to_string_lossy().into_owned();
        assert_eq!(project_workspace(&f.state, "sco_a", Some(&view.id)).unwrap(), expected);
        assert!(project_workspace(&f.state, "sco_a", Some(&expected)).is_err(), "a path is not a project capability");
        let epoch = f.state.begin_connection("sco_b");
        f.state.finish_connection("sco_b", &epoch, f.conn.clone());
        assert!(project_workspace(&f.state, "sco_b", Some(&view.id)).is_err());
        let mut variants = Vec::new();
        let mut c = f.conn.clone(); c.endpoint.host = "another.example.com".into(); variants.push(c);
        let mut c = f.conn.clone(); c.endpoint.user = "u_another".into(); variants.push(c);
        let mut c = f.conn.clone(); c.endpoint.port += 1; variants.push(c);
        let mut c = f.conn.clone(); c.endpoint.workspace = f.workspace.parent().unwrap().to_string_lossy().into_owned(); variants.push(c);
        for conn in variants {
            let epoch = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &epoch, conn);
            assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err());
        }
        let epoch = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &epoch, f.conn.clone());
        std::fs::write(format!("{}.pub", f.conn.key_file.display()), "ssh-ed25519 BQYHCA== changed\n").unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err(), "changing a key at the same path invalidates the saved project");
        assert_eq!(project_workspace(&f.state, "sco_a", None).unwrap(), f.conn.endpoint.workspace, "legacy root remains available without an opaque project grant");
    }

    #[tokio::test]
    async fn project_mode_scope_removal_and_native_picker_epoch_fail_closed() {
        let f = fixture();
        let view = grant(&f, "local").await;
        assert_eq!(project_workspace(&f.state, "sco_a", Some(&view.id)).unwrap_err().code, "project_local");
        f.svc.set_mode(&view.id, "cloud").await.unwrap();
        let (mut folder, status) = f.svc.folder_snapshot(&view.id).unwrap();
        let current = project_target(&f.conn, "sco_a", "en").unwrap();
        folder.remote_path = f.workspace.join("another-project").to_string_lossy().into_owned();
        assert!(selected_root(&folder, status.as_ref(), &current, "en").is_err());
        let epoch = f.state.connection_epoch("sco_a").unwrap();
        assert!(checked_selection_target(&f.state, "sco_a", &current, Some(&epoch)).is_ok());
        f.state.cancel_connection("sco_a");
        assert!(checked_selection_target(&f.state, "sco_a", &current, Some(&epoch)).is_err());
        let replacement = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &replacement, f.conn.clone());
        assert!(checked_selection_target(&f.state, "sco_a", &current, Some(&epoch)).is_err(), "same identity after reconnect is still a new picker generation");
        assert!(!f.state.finish_connection("sco_a", &epoch, f.conn.clone()), "old connect completion cannot replace the new connection");
        f.state.cancel_connections();
        assert!(!f.state.finish_connection("sco_a", &replacement, f.conn.clone()), "logout invalidates pending connect generations");
        let third = f.state.begin_connection("sco_a"); f.state.finish_connection("sco_a", &third, f.conn.clone());
        f.svc.remove(&view.id).await.unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err());
        assert!(f.local.is_dir(), "revoking a mapping never deletes either project copy");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn project_public_key_and_local_root_symlinks_are_refused() {
        let f = fixture(); let view = grant(&f, "cloud").await;
        let public = PathBuf::from(format!("{}.pub", f.conn.key_file.display()));
        std::fs::remove_file(&public).unwrap();
        std::os::unix::fs::symlink(&f.conn.key_file, &public).unwrap();
        assert!(public_fingerprint(&f.conn, "en").is_err(), "never follow a public-key name to the private key");
        std::fs::remove_file(&public).unwrap();
        std::fs::write(&public, "ssh-ed25519 AQIDBA== restored\n").unwrap();
        let moved = f.local.with_file_name("moved"); std::fs::rename(&f.local, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &f.local).unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err());
    }

    #[tokio::test]
    async fn project_legacy_mapping_requires_native_reselection_and_preserves_id_mode_and_base() {
        let f = fixture();
        let current = project_target(&f.conn, "sco_a", "en").unwrap();
        let mut legacy = current.clone(); legacy.key_fingerprint = None; legacy.workspace_root = None;
        let view = f.svc.add(&f.local, legacy, None, "local").await.unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_err());
        std::fs::write(f.local.join("untouched.txt"), "keep local").unwrap();
        let base = f.state.data_dir.parent().unwrap().join("sync-state").join(format!("base-{}.json", view.id));
        std::fs::write(&base, "existing conflict base").unwrap();
        let upgraded = f.svc.reauthorize_selected(&view.id, current.clone()).await.unwrap();
        assert_eq!(upgraded.id, view.id); assert_eq!(upgraded.mode, "local");
        assert_eq!(std::fs::read_to_string(&base).unwrap(), "existing conflict base");
        assert_eq!(std::fs::read_to_string(f.local.join("untouched.txt")).unwrap(), "keep local");
        assert!(!f.workspace.join(f.local.file_name().unwrap()).exists(), "native reselection must not silently start syncing a local-only folder");
        let mut changed = current.clone(); changed.workspace_root = Some("/another/workspace".into());
        assert!(f.svc.reauthorize_selected(&view.id, changed).await.is_err());
        f.svc.set_mode(&view.id, "cloud").await.unwrap();
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_ok());
        assert!(!f.workspace.join(f.local.file_name().unwrap()).exists(), "cloud mode does not upload or create a project implicitly");
    }

    #[tokio::test]
    async fn repicking_a_folder_saved_for_another_workspace_replaces_the_stale_mapping() {
        // 0.3.46 P0 (Windows OneDrive): the folder was saved earlier for another subscription; picking it
        // again here must work, never end in 项目关联已失效 with nothing on screen to remove.
        let f = fixture();
        std::fs::write(f.local.join("keep.txt"), "keep").unwrap();
        let old = grant(&f, "cloud").await;
        let epoch = f.state.begin_connection("sco_b");
        assert!(f.state.finish_connection("sco_b", &epoch, f.conn.clone()));
        let target = project_target(&f.conn, "sco_b", "en").unwrap();
        let chosen = choose_selected(&f.state, &f.local, target, Some("live".into())).await.expect("re-pick works");
        assert_ne!(chosen.view.id, old.id);
        assert_eq!(chosen.view.workspace_id.as_deref(), Some("sco_b"));
        assert_eq!(f.svc.list().len(), 1, "the stale mapping is gone, one row for this workspace");
        assert_eq!(std::fs::read_to_string(f.local.join("keep.txt")).unwrap(), "keep", "local files untouched");
        // A grant from an old key in the same workspace is also replaced, not refused.
        let again = project_target(&f.conn, "sco_b", "en").unwrap();
        let twice = choose_selected(&f.state, &f.local, again, Some("live".into())).await.expect("same folder again");
        assert_eq!(twice.view.id, chosen.view.id, "a valid saved folder keeps its id");
    }

    #[tokio::test]
    async fn project_real_sync_conflicts_pause_resume_and_saved_modes_are_preserved() {
        let f = fixture();
        std::fs::write(f.local.join("a.txt"), "initial").unwrap();
        let view = grant(&f, "sync").await;
        f.svc.sync_now(&view.id).await.unwrap();
        let cloud = f.workspace.join(f.local.file_name().unwrap());
        assert_eq!(std::fs::read_to_string(cloud.join("a.txt")).unwrap(), "initial");
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_ok());
        pause_workspace(&f.state, "sco_a").await;
        assert!(f.svc.folder_snapshot(&view.id).unwrap().1.is_none());
        std::fs::write(f.local.join("a.txt"), "after pause").unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(std::fs::read_to_string(cloud.join("a.txt")).unwrap(), "initial");
        resume_workspace(&f.state, "sco_a").await;
        f.svc.sync_now(&view.id).await.unwrap();
        assert_eq!(std::fs::read_to_string(cloud.join("a.txt")).unwrap(), "after pause");
        assert_eq!(f.svc.list()[0].id, view.id); assert_eq!(f.svc.list()[0].mode, "sync");
        std::fs::write(f.local.join("a.txt"), "local edit").unwrap();
        std::fs::write(cloud.join("a.txt"), "cloud edit").unwrap();
        f.svc.sync_now(&view.id).await.unwrap();
        // Conflicts no longer block opening the project once the cloud folder exists.
        assert!(project_workspace(&f.state, "sco_a", Some(&view.id)).is_ok());
        assert_eq!(std::fs::read_to_string(f.local.join("a.txt")).unwrap(), "local edit");
        assert_eq!(std::fs::read_to_string(cloud.join("a.txt")).unwrap(), "cloud edit");
        stop_all(&f.state).await;
        assert!(f.svc.folder_snapshot(&view.id).unwrap().1.is_none());
        f.svc.set_mode(&view.id, "local").await.unwrap();
        resume_workspace(&f.state, "sco_a").await;
        assert!(f.svc.folder_snapshot(&view.id).unwrap().1.is_none(), "resume never changes the selected three-mode policy");
    }
}

/// 0.3.39: local sync rounds so far (diagnostics; the e2e no-storm gate).
#[tauri::command]
pub fn sync_rounds() -> u64 { ow_sync::engine::local_rounds() }
