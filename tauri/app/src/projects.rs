//! Project actions behind the per-tab project bar: open the local folder, remove a
//! project (optionally moving its cloud folder to ~/.openwises-trash for 30 days),
//! list and undo those removals. The renderer only passes opaque project ids and
//! trash ids; local paths and cloud paths come from the saved, picker-authorized
//! folder list.
use crate::files::{agent_error, project_remote_command};
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::ssh_run;
use ow_sync::FolderView;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

/// Why the cloud folder of a project may (not) be deleted with it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CloudVerdict {
    /// A top-level folder of the workspace used by this project alone.
    Ok,
    /// The project is the workspace itself.
    Root,
    /// Another project uses the same folder, a folder inside it, or a parent of it.
    Shared,
    /// The cloud folder is not a top-level folder of this workspace.
    Outside,
    /// Local-only project: there is no cloud folder to delete.
    LocalOnly,
}

/// Pure rule, tested on its own: may `remote` be moved to the trash?
pub fn cloud_verdict(workspace: &str, me: &FolderView, all: &[FolderView]) -> CloudVerdict {
    let ws = workspace.trim_end_matches('/');
    let path = me.remote_path.trim_end_matches('/');
    if path == ws || path.is_empty() {
        return CloudVerdict::Root;
    }
    let Some(name) = path.strip_prefix(ws).and_then(|r| r.strip_prefix('/')) else { return CloudVerdict::Outside };
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return CloudVerdict::Outside;
    }
    let overlaps = |other: &str| {
        let o = other.trim_end_matches('/');
        o == path || o.starts_with(&format!("{path}/")) || path.starts_with(&format!("{o}/"))
    };
    if all.iter().any(|f| f.id != me.id && overlaps(&f.remote_path)) {
        return CloudVerdict::Shared;
    }
    if me.mode == "local" {
        return CloudVerdict::LocalOnly;
    }
    CloudVerdict::Ok
}

fn top_name(remote: &str) -> String {
    remote.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveInfo {
    pub name: String,
    pub cloud_path: String,
    pub cloud: CloudVerdict,
    /// Filled when the cloud folder exists and could be measured.
    pub files: Option<u64>,
    pub bytes: Option<u64>,
    pub capped: bool,
    /// Connected to the workspace (needed for cloud deletion).
    pub online: bool,
    /// 0.3.45: a local-first folder: the node holds only a temporary copy, deleted at once.
    pub live: bool,
}

#[derive(Deserialize)]
struct Du {
    files: u64,
    bytes: u64,
    capped: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    pub id: String,
    pub name: String,
    pub time: i64,
}

pub(crate) fn folder(state: &AppState, id: &str) -> CmdResult<(FolderView, Vec<FolderView>)> {
    let all = crate::sync::service(state)?.list();
    let me = all.iter().find(|f| f.id == id).cloned().ok_or_else(|| {
        CmdError::text("not_found", &state.lang(), "找不到这个项目，可能已经移除。", "This project was not found. It may have been removed already.")
    })?;
    Ok((me, all))
}

async fn agent(state: &AppState, sub_id: &str, op: &str, rel: &str, name: &str, timeout: u64) -> CmdResult<String> {
    let lang = state.lang();
    let conn = state.conn(sub_id)?;
    let ws = conn.endpoint.workspace.clone();
    let remote = project_remote_command(op, rel, name, &ws, &ws);
    let out = ssh_run(state, &conn, &remote, None, Duration::from_secs(timeout)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(agent_error(&out.stderr, &lang));
    }
    Ok(out.stdout)
}

/// What the remove dialog shows: the cloud folder, whether it may go too, its size.
#[tauri::command]
pub async fn project_remove_info(state: State<'_, Arc<AppState>>, sub_id: String, id: String) -> CmdResult<RemoveInfo> {
    let (me, all) = folder(&state, &id)?;
    let online = state.conn(&sub_id).is_ok();
    let ws = state.conn(&sub_id).map(|c| c.endpoint.workspace).ok();
    let mine: Vec<FolderView> = all.into_iter().filter(|f| f.workspace_id == me.workspace_id).collect();
    let cloud = match &ws {
        Some(ws) => cloud_verdict(ws, &me, &mine),
        None => CloudVerdict::Outside,
    };
    let mut info = RemoveInfo { name: top_name(&me.remote_path), cloud_path: me.remote_path.clone(), cloud, files: None, bytes: None, capped: false, online, live: me.mode == "live" };
    if info.cloud == CloudVerdict::Ok && !info.live {
        if let Ok(text) = agent(&state, &sub_id, "du", &info.name, "", 30).await {
            if let Ok(du) = serde_json::from_str::<Du>(&text) {
                info.files = Some(du.files);
                info.bytes = Some(du.bytes);
                info.capped = du.capped;
            }
        }
    }
    Ok(info)
}

/// Removes a project: sync stops first; local files are never touched. With
/// `delete_cloud`, the cloud folder moves to ~/.openwises-trash (30 days, undo).
#[tauri::command]
pub async fn project_remove(state: State<'_, Arc<AppState>>, sub_id: String, id: String, delete_cloud: bool) -> CmdResult<Option<TrashItem>> {
    let lang = state.lang();
    let (me, all) = folder(&state, &id)?;
    // 0.3.45: a local-first folder: sync stops first, then its node copy is deleted for good
    // (no trash); local files are never touched.
    if me.mode == "live" {
        live_end_purge(&state, &sub_id, &id).await?;
        crate::sync::service(&state)?.remove(&id).await.map_err(|e| crate::sync::sync_error(e, &state.lang()))?;
        return Ok(None);
    }
    // Decide before the folder list changes: the rule needs the other projects.
    let trash_name = if delete_cloud {
        let ws = state.conn(&sub_id)?.endpoint.workspace;
        let mine: Vec<FolderView> = all.into_iter().filter(|f| f.workspace_id == me.workspace_id).collect();
        if cloud_verdict(&ws, &me, &mine) != CloudVerdict::Ok {
            return Err(CmdError::text("cloud_refused", &lang,
                "这个云端文件夹不能随项目删除（它是整个工作区，或者还有别的项目在用）。",
                "This cloud folder cannot be deleted with the project (it is the whole workspace, or another project uses it)."));
        }
        Some(top_name(&me.remote_path))
    } else {
        None
    };
    crate::sync::service(&state)?.remove(&id).await.map_err(|e| crate::sync::sync_error(e, &state.lang()))?;
    let Some(name) = trash_name else { return Ok(None) };
    let text = agent(&state, &sub_id, "trash", &name, "", 120).await.map_err(|e: CmdError| {
        CmdError::new("cloud_failed", if lang == "zh" { format!("项目已移除，但云端文件夹没有删除：{}", e.message) } else { format!("The project was removed, but the cloud folder was not deleted: {}", e.message) })
    })?;
    serde_json::from_str(&text).map(Some).map_err(|_| agent_error("", &lang))
}

/// One live-copy step at a time (start, end, the purge after a connect, the purge at exit): a
/// purge can never delete a copy that a conversation is just starting.
static LIVE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// After every connect (also after the app quit or the connection dropped while a copy existed):
/// the node copies of this workspace's live folders that no conversation uses are deleted. A copy
/// left behind by a quit, a crash or an offline tab close is removed here, on the next connect.
pub(crate) async fn purge_idle_live(state: &AppState, sub_id: &str) {
    let Ok(svc) = crate::sync::service(state) else { return };
    for f in svc.list() {
        if f.mode != "live" || f.workspace_id.as_deref() != Some(sub_id) { continue; }
        let _g = LIVE_LOCK.lock().await;
        if svc.live_active(&f.id) { continue; }
        match agent(state, sub_id, "livepurge", &f.id, "", 120).await {
            Ok(_) => eprintln!("live: idle node copy purged after connect"),
            Err(e) => eprintln!("live: idle node copy purge failed ({}); retried on the next connect", e.code),
        }
    }
}

/// App exit: every node copy in use is deleted (best effort, bounded by the caller); what cannot
/// be reached now is deleted on the next connect (purge_idle_live).
pub(crate) async fn purge_on_exit(state: &AppState) {
    let Ok(svc) = crate::sync::service(state) else { return };
    for f in svc.list() {
        if f.mode != "live" || !svc.live_active(&f.id) { continue; }
        if let Some(sub) = f.workspace_id.clone() { let _ = live_end_purge(state, &sub, &f.id).await; }
    }
}

/// Stops a live folder's sync and deletes its node copy (offline: the next connect deletes it).
pub(crate) async fn live_end_purge(state: &AppState, sub_id: &str, id: &str) -> CmdResult<()> {
    let _g = LIVE_LOCK.lock().await;
    let svc = crate::sync::service(state)?;
    svc.live_end(id).await.map_err(|e| crate::sync::sync_error(e, &state.lang()))?;
    if state.conn(sub_id).is_ok() {
        if let Err(e) = agent(state, sub_id, "livepurge", id, "", 120).await {
            eprintln!("live: node copy not deleted yet ({}); the next start empties it", e.code);
        }
    }
    Ok(())
}

/// 0.3.45 (local-first): a conversation starts using a folder that stays on this
/// computer. A local-only folder becomes live; the node gets a fresh private copy (0700) and
/// edits sync both ways until the conversation ends.
#[tauri::command]
pub async fn sync_live_start(state: State<'_, Arc<AppState>>, sub_id: String, id: String) -> CmdResult<FolderView> {
    let lang = state.lang();
    let svc = crate::sync::service(&state)?;
    let sub_id = crate::sync::folder_seat(&state, &sub_id, &id).await?;
    let (me, _) = folder(&state, &id)?;
    if me.workspace_id.as_deref() != Some(sub_id.as_str()) { return Err(crate::sync::project_error(&lang)); }
    if me.mode == "local" { svc.set_mode(&id, "live").await.map_err(|e| crate::sync::sync_error(e, &state.lang()))?; }
    else if me.mode != "live" { return Ok(me); }
    let _g = LIVE_LOCK.lock().await;
    if svc.live_active(&id) { let (me, _) = folder(&state, &id)?; return Ok(me); }
    let name = std::path::Path::new(me.local_path.trim_start_matches(r"\\?\")).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    agent(&state, &sub_id, "livedir", &id, &name, 120).await?;
    // 0.3.63: the folder changed to 「同步到云端」 meanwhile: nothing to start, no error.
    match svc.live_start(&id).await { Ok(v) => Ok(v), Err(e) if e.code == "BAD_MODE" => folder(&state, &id).map(|(me, _)| me), Err(e) => Err(crate::sync::sync_error(e, &state.lang())) }
}

/// 0.3.57: a folder leaves the conversations that use it while they run. Sync stops; the
/// node copy stays where it is (the running agent keeps its working directory and process) and becomes an
/// unsynced directory, deleted by the usual cleanup when the app quits or reconnects. Local files stay.
#[tauri::command]
pub async fn sync_live_detach(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<()> {
    let (me, _) = folder(&state, &id)?;
    if me.mode != "live" { return Ok(()); }
    let _g = LIVE_LOCK.lock().await;
    crate::sync::service(&state)?.live_end(&id).await.map_err(|e| crate::sync::sync_error(e, &state.lang()))?;
    Ok(())
}

/// The last conversation using a live folder ended: its node copy is deleted (local files stay).
#[tauri::command]
pub async fn sync_live_end(state: State<'_, Arc<AppState>>, sub_id: String, id: String) -> CmdResult<()> {
    let (me, _) = folder(&state, &id)?;
    if me.mode != "live" { return Ok(()); }
    let sub_id = crate::sync::folder_seat(&state, &sub_id, &id).await.unwrap_or(sub_id);
    live_end_purge(&state, &sub_id, &id).await
}

/// 最近删除: cloud folders removed in the last 30 days (older ones are purged).
#[tauri::command]
pub async fn trash_list(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<Vec<TrashItem>> {
    #[derive(Deserialize)]
    struct Items { items: Vec<TrashItem> }
    let text = agent(&state, &sub_id, "trashls", "", "", 30).await?;
    let items = serde_json::from_str::<Items>(&text).map(|i| i.items).map_err(|_| agent_error("", &state.lang()))?;
    // 0.3.51: entries already restored into a local folder whose drop failed: retried now, never listed.
    let pending = drop_pending_list(&state, &sub_id);
    for id in &pending {
        if !items.iter().any(|x| &x.id == id) || agent(&state, &sub_id, "trashdrop", "", id, 60).await.is_ok() { drop_pending(&state, &sub_id, id, false); }
    }
    Ok(items.into_iter().filter(|x| !pending.contains(&x.id)).collect())
}

/// 撤销: puts a removed cloud folder back (never over an existing folder).
#[tauri::command]
pub async fn trash_restore(state: State<'_, Arc<AppState>>, sub_id: String, trash_id: String) -> CmdResult<String> {
    // 0.3.51: an item from a local-first folder goes back into the LOCAL folder (the local
    // copy is authoritative), whether or not the node copy still exists; then it leaves the node trash.
    let listed = trash_list(state.clone(), sub_id.clone()).await?;
    if let Some(it) = listed.iter().find(|x| x.id == trash_id) {
        if let Some((local_root, rest)) = live_origin(&state, &it.name) {
            let target = local_root.join(&rest);
            let (Some(parent), Some(leaf)) = (target.parent(), target.file_name().and_then(|n| n.to_str())) else { return Err(agent_error("", &state.lang())) };
            if !parent.starts_with(&local_root) { return Err(agent_error("", &state.lang())); }
            let done = crate::files::trash_fetch_local(&state, &sub_id, "trashget", "", &trash_id, parent, leaf).await?;
            // The item is home. If the node trash entry cannot go now, it is hidden here and dropped on
            // the next list (never restorable twice).
            if agent(&state, &sub_id, "trashdrop", "", &trash_id, 60).await.is_err() { drop_pending(&state, &sub_id, &trash_id, true); }
            return Ok(done.strip_prefix(&local_root).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
        }
    }
    let text = agent(&state, &sub_id, "restore", "", &trash_id, 120).await?;
    #[derive(Deserialize)]
    struct Restored { name: String }
    serde_json::from_str::<Restored>(&text).map(|r| r.name).map_err(|_| agent_error("", &state.lang()))
}

/// Opens the project's local folder in Explorer / Finder / the file manager.
#[tauri::command]
pub fn project_reveal(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, id: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let (me, _) = folder(&state, &id)?;
    let path = me.local_path.trim_start_matches(r"\\?\").to_string();
    app.opener().open_path(path, None::<&str>).map_err(|_| {
        CmdError::text("open", &state.lang(), "无法打开这个文件夹。", "Could not open this folder.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: &str, remote: &str, mode: &str) -> FolderView {
        FolderView { id: id.into(), workspace_id: Some("w".into()), local_path: format!("/l/{id}"), remote_path: remote.into(), host: "h".into(), mode: mode.into(), status: None, line: String::new(), encrypt: None, has_key: false, shared: None, recovery_state: None }
    }

    #[test]
    fn a_top_level_folder_used_by_one_project_may_go() {
        let me = f("a", "/home/u/workspace/site", "sync");
        let all = vec![me.clone(), f("b", "/home/u/workspace/api", "sync"), f("c", "/home/u/workspace/site-old", "sync")];
        assert_eq!(cloud_verdict("/home/u/workspace", &me, &all), CloudVerdict::Ok);
        assert_eq!(cloud_verdict("/home/u/workspace/", &me, &all), CloudVerdict::Ok);
    }

    #[test]
    fn the_workspace_root_is_never_deleted() {
        let me = f("a", "/home/u/workspace", "sync");
        assert_eq!(cloud_verdict("/home/u/workspace", &me, &[me.clone()]), CloudVerdict::Root);
        let me = f("a", "/home/u/workspace/", "cloud");
        assert_eq!(cloud_verdict("/home/u/workspace", &me, &[me.clone()]), CloudVerdict::Root);
    }

    #[test]
    fn shared_parent_or_child_of_another_project_is_refused() {
        let me = f("a", "/home/u/workspace/site", "sync");
        for other in ["/home/u/workspace/site", "/home/u/workspace/site/docs", "/home/u/workspace/site/"] {
            let all = vec![me.clone(), f("b", other, "sync")];
            assert_eq!(cloud_verdict("/home/u/workspace", &me, &all), CloudVerdict::Shared, "{other}");
        }
    }

    #[test]
    fn nested_or_foreign_paths_are_outside() {
        for p in ["/home/u/workspace/a/b", "/home/u/other/site", "/home/u/workspace-2/site", "/home/u/workspace/.."] {
            let me = f("a", p, "sync");
            assert_eq!(cloud_verdict("/home/u/workspace", &me, &[me.clone()]), CloudVerdict::Outside, "{p}");
        }
    }

    #[test]
    fn a_local_only_project_has_no_cloud_folder_to_delete() {
        let me = f("a", "/home/u/workspace/site", "local");
        assert_eq!(cloud_verdict("/home/u/workspace", &me, &[me.clone()]), CloudVerdict::LocalOnly);
    }
}

/// A trash path ".ow-live/<folder id>/<name>/<rest>" of a local-first folder of this computer:
/// its local folder and the relative path inside it (only plain components).
pub(crate) fn live_origin(state: &AppState, path: &str) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut parts = path.split('/');
    if parts.next()? != ".ow-live" { return None; }
    let (id, name) = (parts.next()?, parts.next()?);
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() || rest.iter().any(|p| p.is_empty() || *p == "." || *p == ".." || p.contains(['\\', '\0'])) { return None; }
    let f = crate::sync::service(state).ok()?.list().into_iter().find(|f| f.id == id && f.mode == "live")?;
    let root = std::path::PathBuf::from(&f.local_path);
    if root.file_name()?.to_str()? != name { return None; }
    Some((root, rest.iter().collect()))
}

/// 0.3.51 (one 最近删除): an item of the node's cleanup trash (清理重复文件) that came from a
/// local-first folder was put back on the node at `path` (ws-restore); when no conversation uses the
/// node copy it is brought into the LOCAL folder ("（1）" when the name is taken) and leaves the node.
#[tauri::command]
pub async fn restore_pull_local(state: State<'_, Arc<AppState>>, sub_id: String, path: String) -> CmdResult<String> {
    let lang = state.lang();
    let Some((local_root, rest)) = live_origin(&state, &path) else { return Err(agent_error("", &lang)) };
    let target = local_root.join(&rest);
    let (Some(parent), Some(leaf)) = (target.parent(), target.file_name().and_then(|n| n.to_str())) else { return Err(agent_error("", &lang)) };
    if !parent.starts_with(&local_root) { return Err(agent_error("", &lang)); }
    let done = crate::files::trash_fetch_local(&state, &sub_id, "get", &path, "", parent, leaf).await?;
    // The file is home; a node copy left behind (no conversation uses it) goes with the next connect purge.
    if let Err(e) = agent(&state, &sub_id, "rm", &path, "", 60).await { crate::workspace::applog(&state, &format!("restore: node copy not removed ({})", e.code)); }
    Ok(done.strip_prefix(&local_root).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

fn drop_pending_file(state: &AppState) -> std::path::PathBuf { state.data_dir.join("trash-drop-pending.json") }

fn drop_pending_all(state: &AppState) -> std::collections::BTreeMap<String, Vec<String>> {
    std::fs::read_to_string(drop_pending_file(state)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub(crate) fn drop_pending_list(state: &AppState, sub_id: &str) -> Vec<String> {
    drop_pending_all(state).remove(sub_id).unwrap_or_default()
}

/// Adds (or removes) a node trash entry whose item is already back in a local folder.
pub(crate) fn drop_pending(state: &AppState, sub_id: &str, id: &str, add: bool) {
    let mut all = drop_pending_all(state);
    let v = all.entry(sub_id.to_string()).or_default();
    v.retain(|x| x != id);
    if add { v.push(id.to_string()); }
    if v.is_empty() { all.remove(sub_id); }
    let _ = std::fs::write(drop_pending_file(state), serde_json::to_string(&all).unwrap_or_default());
}
