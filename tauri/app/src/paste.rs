//! Paste an image into a Claude / Codex tab: the image is stored on the node in the
//! conversation's own temporary folder (~/.openwises/scratch/<conversation>/.paste/, 0.3.58)
//! or, for a tab without a conversation, ~/.openwises/paste/<date>/; its path is typed
//! into the tab, so the CLI there can read it.
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::ssh_run;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ow_core::ssh;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

#[tauri::command]
pub async fn paste_image(state: State<'_, Arc<AppState>>, sub_id: String, data: String, mime: String, conv: Option<String>) -> CmdResult<String> {
    let lang = state.lang();
    let conn = state.conn(&sub_id)?;
    let ext = ssh::image_extension(&mime).ok_or_else(|| CmdError::text("type", &lang, "只支持 PNG、JPEG、GIF、WebP 图片。", "Only PNG, JPEG, GIF and WebP images can be pasted."))?;
    let bytes = STANDARD.decode(data.as_bytes()).map_err(|_| CmdError::text("data", &lang, "图片数据无效。", "The image data is not valid."))?;
    if bytes.is_empty() || bytes.len() > ssh::MAX_PASTE_BYTES {
        return Err(CmdError::text("size", &lang, "图片不能超过 20 MB。", "Images can be at most 20 MB."));
    }
    let now = chrono::Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let name = format!("paste-{}-{}.{ext}", now.format("%H%M%S"), hex::encode(rand::random::<[u8; 3]>()));
    let remote = match conv.as_deref().filter(|c| !c.is_empty()) { Some(c) => ssh::paste_command_for(c, &name), None => ssh::paste_command(&date, &name) }.map_err(|_| CmdError::new("name", "name"))?;
    let out = ssh_run(&state, &conn, &remote, Some(&bytes), Duration::from_secs(120)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(CmdError::text("upload", &lang, "图片上传到节点失败，请重试。", "Uploading the image to the node failed. Try again."));
    }
    ssh::parse_paste_path(&out.stdout).ok_or_else(|| CmdError::text("upload", &lang, "图片上传到节点失败，请重试。", "Uploading the image to the node failed. Try again."))
}

/// 0.3.58 local-first: a non-image file dropped on a conversation WITHOUT a folder goes into the
/// conversation's own scratch folder on the node (its working directory). Returns the absolute path.
/// (A conversation with a folder uploads into the folder's node copy, which syncs to the local folder.)
#[tauri::command]
pub async fn drop_file(state: State<'_, Arc<AppState>>, sub_id: String, conv: String, name: String, data: String) -> CmdResult<String> {
    let lang = state.lang();
    let conn = state.conn(&sub_id)?;
    let bytes = STANDARD.decode(data.as_bytes()).map_err(|_| CmdError::text("data", &lang, "文件数据无效。", "The file data is not valid."))?;
    if bytes.len() > ssh::MAX_PASTE_BYTES * 5 {
        return Err(CmdError::text("size", &lang, "文件不能超过 100 MB。", "Files can be at most 100 MB."));
    }
    let remote = ssh::drop_command(&conv, &ssh::safe_drop_name(&name)).map_err(|_| CmdError::new("name", "name"))?;
    let out = ssh_run(&state, &conn, &remote, Some(&bytes), Duration::from_secs(300)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(CmdError::text("upload", &lang, "文件上传到节点失败，请重试。", "Uploading the file to the node failed. Try again."));
    }
    ssh::parse_paste_path(&out.stdout).ok_or_else(|| CmdError::text("upload", &lang, "文件上传到节点失败，请重试。", "Uploading the file to the node failed. Try again."))
}
