//! 「文件」: explicit upload and download between this computer and the node
//! workspace (~/workspace), separate from folder sync (owner 2026-11-14).
//! Uses the same SSH login as the terminals and sync; a small Python helper
//! (agent.py, streamed as an argument) runs as the workspace account and only
//! touches paths beneath ~/workspace. Files of any size stream through SSH;
//! progress goes to the window as `files:progress`.
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::{ssh_path_text, ssh_run};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ow_core::ssh::{self, SshFiles};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, State};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub const AGENT: &str = include_str!("agent.py");

/// Remote command: `python3 -c "<agent>" op b64(path) b64(name)`. Only
/// base64 text reaches the remote shell, so no quoting can break out.
pub fn remote_command(op: &str, rel: &str, name: &str) -> String {
    let code = STANDARD.encode(AGENT);
    let b = |s: &str| {
        let e = STANDARD.encode(s);
        if e.is_empty() { "''".to_string() } else { e }
    };
    format!(
        "python3 -c \"import base64;exec(base64.b64decode('{code}'))\" {op} {} {}",
        b(rel),
        b(name)
    )
}

/// Both roots are resolved by native project authority, never renderer paths.
pub fn project_remote_command(op: &str, rel: &str, name: &str, workspace: &str, project: &str) -> String {
    format!("{} {} {}", remote_command(op, rel, name), STANDARD.encode(workspace), STANDARD.encode(project))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
}

#[derive(Serialize, Clone)]
struct Progress {
    sub_id: String,
    project_id: Option<String>,
    name: String,
    done: u64,
    total: u64,
    direction: &'static str,
}

pub(crate) fn agent_error(stderr: &str, lang: &str) -> CmdError {
    let code = stderr.lines().find_map(|l| l.strip_prefix("openwises:error:")).unwrap_or("failed").trim().to_string();
    let (zh, en) = match code.as_str() {
        "bad_path" => ("这个名称或路径不能使用。", "This name or path cannot be used."),
        "not_found" => ("找不到这个文件或文件夹，可能已被移动或删除。", "File or folder not found. It may have been moved or deleted."),
        "no_workspace" => ("云端还没有 workspace 文件夹。", "The cloud workspace folder does not exist yet."),
        "exists" => ("已经有同名的文件或文件夹了，请换个名字。", "Something with that name already exists. Choose another name."),
        "into_itself" => ("文件夹不能移到它自己里面。", "A folder cannot go inside itself."),
        "conflict" => ("目标里已有同名项目。", "Something with that name is already there."),
        _ => ("操作没有完成，请重试。", "The action did not finish. Try again."),
    };
    CmdError::text(&code, lang, zh, en)
}

/// Lists one folder of ~/workspace ("" = the workspace itself).
#[tauri::command]
pub async fn files_list(state: State<'_, Arc<AppState>>, sub_id: String, path: String, project_id: Option<String>) -> CmdResult<Listing> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    let remote = project_remote_command("list", &path, "", &conn.endpoint.workspace, &root);
    let out = ssh_run(&state, &conn, &remote, None, Duration::from_secs(30)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(agent_error(&out.stderr, &lang));
    }
    serde_json::from_str(&out.stdout).map_err(|_| agent_error("", &lang))
}

fn ssh_command(state: &AppState, conn: &crate::state::Conn, remote: &str) -> CmdResult<tokio::process::Command> {
    let lang = state.lang();
    let (bin, pre) = crate::nssh::ssh_cmd().ok_or_else(|| CmdError::text("ssh_missing", &lang, "这台电脑没有 SSH 客户端。", "This computer has no SSH client."))?;
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let args = ssh::ssh_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, remote, false).map_err(|_| CmdError::new("failed", "failed"))?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(pre).args(args).env_clear().envs(ssh::child_env()).env("LC_ALL", "C").stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    Ok(cmd)
}

/// A free local name in `dir`: "a.txt", then "a (1).txt" …
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut cand = dir.join(name);
    let mut i = 1;
    while cand.symlink_metadata().is_ok() {
        cand = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    cand
}

fn publish_download(mut temporary: tempfile::NamedTempFile, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    loop {
        let candidate = free_name(dir, name);
        match temporary.persist_noclobber(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => { temporary = error.file; },
            Err(error) => return Err(error.error),
        }
    }
}

/// Only a plain file name may come from the node (never a path).
pub fn safe_name(n: &str) -> Option<&str> {
    let ok = !n.is_empty() && n.len() <= 255 && n != "." && n != ".." && !n.contains(['/', '\\', '\0', ':']);
    ok.then_some(n)
}

/// Uploads local files into folder `dir` of the workspace. Same names are kept:
/// the new file gets " (1)" added. Returns the saved names.
#[tauri::command]
pub async fn files_upload(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, dir: String, local: Vec<String>, project_id: Option<String>) -> CmdResult<Vec<String>> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    let mut saved = Vec::new();
    for l in local {
        let src = PathBuf::from(&l);
        let meta = std::fs::metadata(&src).map_err(|_| CmdError::text("not_found", &lang, "找不到要上传的文件。", "The file to upload was not found."))?;
        if !meta.is_file() {
            return Err(CmdError::text("not_file", &lang, "只能上传文件；整个文件夹请用「同步」。", "Only files can be uploaded; use Sync for whole folders."));
        }
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let remote = project_remote_command("put", &dir, &name, &conn.endpoint.workspace, &root);
        let mut cmd = ssh_command(&state, &conn, &remote)?;
        cmd.stdin(Stdio::piped());
        let mut child = cmd.spawn().map_err(|_| CmdError::new("failed", "failed"))?;
        let mut sin = child.stdin.take().expect("piped");
        let mut f = tokio::fs::File::open(&src).await.map_err(|_| CmdError::new("failed", "failed"))?;
        let total = meta.len();
        let (mut done, mut buf, mut last) = (0u64, vec![0u8; 1 << 20], std::time::Instant::now());
        loop {
            let n = f.read(&mut buf).await.map_err(|_| CmdError::new("failed", "failed"))?;
            if n == 0 {
                break;
            }
            if sin.write_all(&buf[..n]).await.is_err() {
                break;
            }
            done += n as u64;
            if last.elapsed() > Duration::from_millis(200) {
                last = std::time::Instant::now();
                let _ = app.emit("files:progress", Progress { sub_id: sub_id.clone(), project_id: project_id.clone(), name: name.clone(), done, total, direction: "up" });
            }
        }
        drop(sin);
        let out = child.wait_with_output().await.map_err(|_| CmdError::new("failed", "failed"))?;
        if !out.status.success() || done != total {
            return Err(agent_error(&String::from_utf8_lossy(&out.stderr), &lang));
        }
        let _ = app.emit("files:progress", Progress { sub_id: sub_id.clone(), project_id: project_id.clone(), name: name.clone(), done, total, direction: "up" });
        #[derive(Deserialize)]
        struct Put {
            name: String,
        }
        let p: Put = serde_json::from_slice(&out.stdout).map_err(|_| agent_error("", &lang))?;
        saved.push(p.name);
    }
    Ok(saved)
}

/// Downloads a workspace file, or a folder as one .zip, into local folder
/// `dest`. Returns the saved local path.
#[tauri::command]
pub async fn files_download(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, path: String, dest: String, project_id: Option<String>) -> CmdResult<String> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    let dest = PathBuf::from(dest);
    if !dest.is_dir() {
        return Err(CmdError::text("dest", &lang, "请选择一个保存位置（文件夹）。", "Choose a folder to save into."));
    }
    let remote = project_remote_command("get", &path, "", &conn.endpoint.workspace, &root);
    let mut child = ssh_command(&state, &conn, &remote)?.stdin(Stdio::null()).spawn().map_err(|_| CmdError::new("failed", "failed"))?;
    let mut rd = BufReader::new(child.stdout.take().expect("piped"));
    let mut serr = child.stderr.take().expect("piped");
    let mut head = String::new();
    let _ = rd.read_line(&mut head).await;
    #[derive(Deserialize)]
    struct Head {
        kind: String,
        name: String,
        #[serde(default)]
        size: u64,
    }
    let Ok(h) = serde_json::from_str::<Head>(head.trim()) else {
        let mut e = String::new();
        let _ = serr.read_to_string(&mut e).await;
        let _ = child.wait().await;
        return Err(agent_error(&e, &lang));
    };
    let Some(name) = safe_name(&h.name) else { return Err(agent_error("", &lang)) };
    // Unique private files prevent two downloads truncating the same partial
    // file. The suffix is already excluded by the existing sync ignore policy.
    let part = tempfile::Builder::new().prefix(".openwises-download-").suffix(".owsync-tmp").tempfile_in(&dest)
        .map_err(|_| CmdError::text("dest", &lang, "无法写入保存位置。", "Cannot write to the chosen folder."))?;
    let stream = part.as_file().try_clone().map_err(|_| CmdError::new("dest", "download"))?;
    let mut out = tokio::fs::File::from_std(stream);
    let (mut done, mut buf, mut last) = (0u64, vec![0u8; 1 << 20], std::time::Instant::now());
    let total = if h.kind == "file" { h.size } else { 0 };
    loop {
        let n = rd.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        if out.write_all(&buf[..n]).await.is_err() {
            return Err(CmdError::text("dest", &lang, "无法写入保存位置（磁盘满了？）。", "Cannot write to the chosen folder (disk full?)."));
        }
        done += n as u64;
        if last.elapsed() > Duration::from_millis(200) {
            last = std::time::Instant::now();
            let _ = app.emit("files:progress", Progress { sub_id: sub_id.clone(), project_id: project_id.clone(), name: name.to_string(), done, total, direction: "down" });
        }
    }
    out.flush().await.map_err(|_| CmdError::new("dest", "download"))?;
    out.sync_all().await.map_err(|_| CmdError::new("dest", "download"))?;
    drop(out);
    let status = child.wait().await.map_err(|_| CmdError::new("failed", "failed"))?;
    if !status.success() || (h.kind == "file" && done != h.size) {
        return Err(CmdError::text("incomplete", &lang, "下载没有完成，请重试。", "The download did not finish. Try again."));
    }
    let target = publish_download(part, &dest, name).map_err(|_| CmdError::text("dest", &lang,
        "暂时无法在此位置安全保存，请换一个文件夹。", "Cannot safely save in this location. Choose another folder."))?;
    let _ = app.emit("files:progress", Progress { sub_id, project_id, name: name.to_string(), done, total: done, direction: "down" });
    Ok(target.to_string_lossy().into_owned())
}

async fn json_op(state: &AppState, sub_id: &str, project_id: Option<&str>, op: &str, rel: &str, name: &str) -> CmdResult<serde_json::Value> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(state, sub_id, project_id)?;
    let remote = project_remote_command(op, rel, name, &conn.endpoint.workspace, &root);
    let out = ssh_run(state, &conn, &remote, None, Duration::from_secs(300)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(agent_error(&out.stderr, &lang));
    }
    serde_json::from_str(out.stdout.trim()).map_err(|_| agent_error("", &lang))
}

/// 0.3.41: to 最近删除 (30 days, restorable with trash_restore), any file or folder.
#[tauri::command]
pub async fn files_trash(state: State<'_, Arc<AppState>>, sub_id: String, paths: Vec<String>, project_id: Option<String>) -> CmdResult<Vec<serde_json::Value>> {
    let mut v = Vec::new();
    for p in paths { v.push(json_op(&state, &sub_id, project_id.as_deref(), "del", &p, "").await?); }
    Ok(v)
}

/// How many items clash with what is already in `to` (a folder onto a folder counts its clashes).
#[tauri::command]
pub async fn files_plan(state: State<'_, Arc<AppState>>, sub_id: String, paths: Vec<String>, to: String, project_id: Option<String>) -> CmdResult<u64> {
    let mut n = 0;
    let arg = serde_json::json!({ "to": to }).to_string();
    for p in paths { n += json_op(&state, &sub_id, project_id.as_deref(), "plan", &p, &arg).await?.get("clashes").and_then(serde_json::Value::as_u64).unwrap_or(0); }
    Ok(n)
}

/// Moves (or copies) into `to`; mode for clashes: overwrite | both | skip | ask (fails on a clash).
#[tauri::command]
pub async fn files_transfer(state: State<'_, Arc<AppState>>, sub_id: String, paths: Vec<String>, to: String, mode: String, copy: bool, project_id: Option<String>) -> CmdResult<u32> {
    let mode = if ["overwrite", "both", "skip", "ask"].contains(&mode.as_str()) { mode } else { "ask".into() };
    let arg = serde_json::json!({ "to": to, "mode": mode }).to_string();
    let mut n = 0;
    for p in paths { json_op(&state, &sub_id, project_id.as_deref(), if copy { "cp2" } else { "mv2" }, &p, &arg).await?; n += 1; }
    Ok(n)
}

async fn simple_op(state: &AppState, sub_id: &str, project_id: Option<&str>, op: &str, rel: &str, name: &str) -> CmdResult<()> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(state, sub_id, project_id)?;
    let remote = project_remote_command(op, rel, name, &conn.endpoint.workspace, &root);
    let out = ssh_run(state, &conn, &remote, None, Duration::from_secs(120)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(agent_error(&out.stderr, &lang));
    }
    Ok(())
}

/// Deletes files or folders (folders with everything in them) in the workspace.
#[tauri::command]
pub async fn files_delete(state: State<'_, Arc<AppState>>, sub_id: String, paths: Vec<String>, project_id: Option<String>) -> CmdResult<u32> {
    let mut n = 0;
    for p in paths {
        simple_op(&state, &sub_id, project_id.as_deref(), "rm", &p, "").await?;
        n += 1;
    }
    Ok(n)
}

/// Renames a file or folder in place (the new name is a plain name, same folder).
#[tauri::command]
pub async fn files_rename(state: State<'_, Arc<AppState>>, sub_id: String, path: String, name: String, project_id: Option<String>) -> CmdResult<()> {
    simple_op(&state, &sub_id, project_id.as_deref(), "mv", &path, &name).await
}

/// Creates a folder inside `dir`.
#[tauri::command]
pub async fn files_mkdir(state: State<'_, Arc<AppState>>, sub_id: String, dir: String, name: String, project_id: Option<String>) -> CmdResult<()> {
    simple_op(&state, &sub_id, project_id.as_deref(), "mkdir", &dir, &name).await
}

/// A yes/no question in a native dialog (deletes).
#[tauri::command]
pub async fn files_confirm(app: tauri::AppHandle, title: String, message: String, ok: String, cancel: String) -> CmdResult<bool> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().message(message).title(title).kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancelCustom(ok, cancel)).show(move |yes| {
        let _ = tx.send(yes);
    });
    Ok(rx.await.unwrap_or(false))
}

/// Max size of a dropped file (it passes through the window's memory);
/// picked files stream and have no limit.
pub const MAX_DROP_BYTES: usize = 100 * 1024 * 1024;

/// Uploads one dropped file (base64 from the window) into folder `dir`.
#[tauri::command]
pub async fn files_upload_bytes(state: State<'_, Arc<AppState>>, sub_id: String, dir: String, name: String, data: String, project_id: Option<String>) -> CmdResult<String> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    let bytes = STANDARD.decode(data.as_bytes()).map_err(|_| CmdError::text("data", &lang, "文件数据无效。", "The file data is not valid."))?;
    if bytes.len() > MAX_DROP_BYTES {
        return Err(CmdError::text("size", &lang, "拖入的文件最大 100 MB；更大的文件请点「上传」选择。", "Dropped files can be at most 100 MB; use Upload to pick larger files."));
    }
    let remote = project_remote_command("put", &dir, &name, &conn.endpoint.workspace, &root);
    let out = ssh_run(&state, &conn, &remote, Some(&bytes), Duration::from_secs(600)).await?;
    if out.timed_out || out.code != Some(0) {
        return Err(agent_error(&out.stderr, &lang));
    }
    #[derive(Deserialize)]
    struct Put {
        name: String,
    }
    serde_json::from_str::<Put>(&out.stdout).map(|p| p.name).map_err(|_| agent_error("", &lang))
}

/// File picker for 「上传」 (any number of files).
#[tauri::command]
pub async fn files_pick_upload(app: tauri::AppHandle) -> CmdResult<Vec<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_files(move |p| {
        let _ = tx.send(p);
    });
    let picked = rx.await.ok().flatten().unwrap_or_default();
    Ok(picked.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect())
}

/// Folder picker for where a download is saved.
#[tauri::command]
pub async fn files_pick_dest(app: tauri::AppHandle) -> CmdResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |p| {
        let _ = tx.send(p);
    });
    Ok(rx.await.ok().flatten().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn run(home: &Path, op: &str, rel: &str, name: &str, stdin: &[u8]) -> (bool, Vec<u8>, String) {
        let remote = remote_command(op, rel, name);
        let mut c = Command::new("sh").arg("-c").arg(&remote).env("HOME", std::fs::canonicalize(home).unwrap()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all_sync(stdin);
        let o = c.wait_with_output().unwrap();
        (o.status.success(), o.stdout, String::from_utf8_lossy(&o.stderr).into_owned())
    }
    trait W {
        fn write_all_sync(self, b: &[u8]);
    }
    impl W for std::process::ChildStdin {
        fn write_all_sync(mut self, b: &[u8]) {
            use std::io::Write;
            let _ = self.write_all(b);
        }
    }

    fn home() -> tempfile::TempDir {
        let h = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(h.path().join("workspace/proj")).unwrap();
        std::fs::write(h.path().join("workspace/proj/a.txt"), "hello").unwrap();
        std::fs::write(h.path().join("secret.txt"), "SECRET").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(h.path().join("secret.txt"), h.path().join("workspace/link.txt")).unwrap();
        h
    }

    #[test]
    fn list_put_get_and_zip() {
        let h = home();
        let (ok, out, _) = run(h.path(), "list", "", "", b"");
        let l: Listing = serde_json::from_slice(&out).unwrap();
        assert!(ok);
        assert_eq!(l.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["proj"]); // link hidden
        let (ok, out, _) = run(h.path(), "put", "proj", "a.txt", b"new");
        assert!(ok);
        assert_eq!(String::from_utf8(out).unwrap(), r#"{"name": "a (1).txt"}"#);
        assert_eq!(std::fs::read_to_string(h.path().join("workspace/proj/a.txt")).unwrap(), "hello");
        let (ok, out, _) = run(h.path(), "get", "proj/a.txt", "", b"");
        assert!(ok);
        assert!(String::from_utf8_lossy(&out).ends_with("\nhello"));
        let (ok, out, _) = run(h.path(), "get", "proj", "", b"");
        assert!(ok);
        let nl = out.iter().position(|&c| c == b'\n').unwrap();
        assert!(String::from_utf8_lossy(&out[..nl]).contains(r#""name": "proj.zip""#));
        assert_eq!(&out[nl + 1..nl + 3], b"PK");
    }

    #[test]
    fn traversal_and_links_refused() {
        let h = home();
        for (op, rel, name) in [("get", "../secret.txt", ""), ("get", "link.txt", ""), ("get", "/etc/passwd", ""), ("list", "proj/../..", ""), ("put", "", "../x.txt"), ("put", "", "a/b")] {
            let (ok, out, err) = run(h.path(), op, rel, name, b"x");
            assert!(!ok, "{op} {rel} {name}");
            assert!(!String::from_utf8_lossy(&out).contains("SECRET"));
            assert!(err.contains("openwises:error:"), "{err}");
        }
        assert!(!h.path().join("x.txt").exists());
    }

    #[test]
    fn delete_rename_mkdir_stay_in_the_workspace() {
        let h = home();
        let (ok, _, _) = run(h.path(), "mkdir", "proj", "new", b"");
        assert!(ok && h.path().join("workspace/proj/new").is_dir());
        let (ok, _, err) = run(h.path(), "mkdir", "proj", "new", b"");
        assert!(!ok && err.contains("exists"));
        let (ok, _, _) = run(h.path(), "mv", "proj/new", "renamed", b"");
        assert!(ok && h.path().join("workspace/proj/renamed").is_dir());
        for (op, rel, name) in [("mv", "proj/renamed", "../out"), ("mv", "", "x"), ("rm", "", ""), ("rm", "../secret.txt", ""), ("rm", "link.txt", ""), ("mkdir", "..", "x"), ("mkdir", "proj", "a/b")] {
            let (ok, _, err) = run(h.path(), op, rel, name, b"");
            assert!(!ok && err.contains("openwises:error:"), "{op} {rel} {name}");
        }
        std::fs::write(h.path().join("workspace/proj/renamed/f.txt"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(h.path().join("secret.txt"), h.path().join("workspace/proj/renamed/peek")).unwrap();
        let (ok, _, _) = run(h.path(), "rm", "proj/renamed", "", b"");
        assert!(ok && !h.path().join("workspace/proj/renamed").exists());
        assert_eq!(std::fs::read_to_string(h.path().join("secret.txt")).unwrap(), "SECRET", "links inside are removed, never followed");
        let (ok, _, _) = run(h.path(), "rm", "proj/a.txt", "", b"");
        assert!(ok && !h.path().join("workspace/proj/a.txt").exists());
    }

    #[test]
    fn local_names() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.zip"), "").unwrap();
        assert_eq!(free_name(d.path(), "a.zip"), d.path().join("a (1).zip"));
        assert_eq!(safe_name("../x"), None);
        assert_eq!(safe_name("x.zip"), Some("x.zip"));
        assert!(!remote_command("put", "a b'; rm -rf ~", "c").contains("rm -rf"));
    }

    #[test]
    fn completed_download_does_not_replace_a_file_created_during_the_transfer() {
        use std::io::Write;
        let directory = tempfile::tempdir().unwrap();
        let mut part = tempfile::Builder::new().prefix(".openwises-download-").suffix(".owsync-tmp").tempfile_in(directory.path()).unwrap();
        part.write_all(b"downloaded bytes").unwrap();
        let old_partial = part.path().to_path_buf();
        std::fs::write(directory.path().join("a.txt"), b"a new local edit").unwrap();
        let saved = publish_download(part, directory.path(), "a.txt").unwrap();
        assert_eq!(saved, directory.path().join("a (1).txt"));
        assert_eq!(std::fs::read(directory.path().join("a.txt")).unwrap(), b"a new local edit");
        assert_eq!(std::fs::read(saved).unwrap(), b"downloaded bytes");
        assert!(!old_partial.exists());
    }

    #[test]
    fn concurrent_downloads_use_distinct_private_temps_and_atomic_free_names() {
        use std::io::Write;
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a.bin"), b"original").unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut workers = Vec::new();
        for value in [b"first".to_vec(), b"second".to_vec()] {
            let root = directory.path().to_path_buf(); let barrier = barrier.clone();
            workers.push(std::thread::spawn(move || {
                let mut part = tempfile::Builder::new().prefix(".openwises-download-").suffix(".owsync-tmp").tempfile_in(&root).unwrap();
                part.write_all(&value).unwrap();
                #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(part.as_file().metadata().unwrap().permissions().mode() & 0o777, 0o600); }
                barrier.wait();
                let saved = publish_download(part, &root, "a.bin").unwrap();
                assert_eq!(std::fs::read(&saved).unwrap(), value);
                saved
            }));
        }
        let a = workers.remove(0).join().unwrap(); let b = workers.remove(0).join().unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(directory.path().join("a.bin")).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 3, "both temps are cleaned after publication");
    }
}

/// 0.3.51: an item of 最近删除 that came from a local-first folder goes back into the LOCAL
/// folder (`parent`/`name`, " (1)" added when the name is taken), read straight from the node trash;
/// no node copy is needed. Returns the restored local path.
pub async fn trash_fetch_local(state: &AppState, sub_id: &str, op: &str, rel: &str, trash_id: &str, parent: &Path, name: &str) -> CmdResult<PathBuf> {
    let lang = state.lang();
    let conn = state.conn(sub_id)?;
    let ws = conn.endpoint.workspace.clone();
    let remote = project_remote_command(op, rel, trash_id, &ws, &ws);
    let mut child = ssh_command(state, &conn, &remote)?.stdin(Stdio::null()).spawn().map_err(|_| CmdError::new("failed", "failed"))?;
    let mut rd = BufReader::new(child.stdout.take().expect("piped"));
    let mut serr = child.stderr.take().expect("piped");
    let mut head = String::new();
    let _ = rd.read_line(&mut head).await;
    #[derive(Deserialize)]
    struct Head { kind: String, #[serde(default)] size: u64 }
    let Ok(h) = serde_json::from_str::<Head>(head.trim()) else {
        let mut e = String::new();
        let _ = serr.read_to_string(&mut e).await;
        let _ = child.wait().await;
        return Err(agent_error(&e, &lang));
    };
    let werr = || CmdError::text("dest", &lang, "无法写回本机文件夹。", "Cannot write back into the local folder.");
    let mut bytes = Vec::new();
    rd.read_to_end(&mut bytes).await.map_err(|_| CmdError::new("failed", "failed"))?;
    let status = child.wait().await.map_err(|_| CmdError::new("failed", "failed"))?;
    if !status.success() || (h.kind == "file" && bytes.len() as u64 != h.size) {
        return Err(CmdError::text("incomplete", &lang, "没有完整取回，请重试。", "The item did not come back complete. Try again."));
    }
    std::fs::create_dir_all(parent).map_err(|_| werr())?;
    let tmp = tempfile::Builder::new().prefix(".openwises-restore-").suffix(".owsync-tmp").tempdir_in(parent).map_err(|_| werr())?;
    let staged = tmp.path().join("item");
    if h.kind == "file" {
        std::fs::write(&staged, &bytes).map_err(|_| werr())?;
    } else if h.kind == "tar" {
        std::fs::create_dir(&staged).map_err(|_| werr())?;
        let mut ar = tar::Archive::new(std::io::Cursor::new(bytes));
        for entry in ar.entries().map_err(|_| werr())? {
            let mut entry = entry.map_err(|_| werr())?;
            let t = entry.header().entry_type();
            if !(t.is_file() || t.is_dir()) { continue; } // never links or devices
            if !entry.unpack_in(&staged).map_err(|_| werr())? { return Err(werr()); }
        }
    } else {
        return Err(agent_error("", &lang));
    }
    loop {
        let target = free_name(parent, name);
        // A file never replaces one that appeared meanwhile (link fails on an existing name).
        let r = if h.kind == "file" { std::fs::hard_link(&staged, &target) } else { std::fs::rename(&staged, &target) };
        match r {
            Ok(()) => return Ok(target),
            Err(_) if target.symlink_metadata().is_ok() => continue,
            Err(_) => return Err(werr()),
        }
    }
}
