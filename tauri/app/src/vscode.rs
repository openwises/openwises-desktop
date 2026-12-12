//! 「在 VS Code 中打开」 (owner 2026-11-14): one click from the node portal or
//! this app opens the seat's workspace in the user's own VS Code (Remote-SSH).
//! The app writes one managed `Host openwises-<node>` block into ~/.ssh/config
//! (between our own marker lines; nothing else in the file changes). The block
//! uses the key the app registered, pins the server key under the real host
//! name, and connects through `openwises-desktop --ssh-proxy <seat>`, which
//! carries SSH over the node's HTTPS origin. No port, no key handling, no
//! request to the node operator.
use crate::auth::{load_tokens, with_api};
use crate::state::{AppState, CmdError, CmdResult, Conn};
use futures_util::{SinkExt, StreamExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

/// `openwises-<first label of the node host>`, e.g. openwises-ows127ff8b9.
pub fn host_alias(node_host: &str) -> String {
    let label: String = node_host.split('.').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("openwises-{}", label.to_ascii_lowercase())
}

fn workspace_alias(node_host: &str, sub_id: &str) -> Option<String> {
    if sub_id.is_empty() || sub_id.len() > 80 || !sub_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    // Two seats on the same node must not overwrite each other's SSH user/key.
    Some(format!("{}-{sub_id}", host_alias(node_host)))
}

fn project_url(alias: &str, workspace: &str) -> Option<String> {
    if !workspace.starts_with('/') || workspace.contains(['\0', '\r', '\n', '\\']) ||
        workspace[1..].split('/').any(|p| p.is_empty() || p == "." || p == "..") {
        return None;
    }
    let mut url = url::Url::parse("vscode://vscode-remote/").ok()?;
    {
        let mut segments = url.path_segments_mut().ok()?;
        segments.clear().push(&format!("ssh-remote+{alias}"));
        for segment in workspace[1..].split('/') { segments.push(segment); }
    }
    Some(url.into())
}

fn quote_ok(s: &str) -> bool {
    !s.is_empty() && !s.contains('"') && !s.contains('\n') && !s.contains('\r') && !s.contains('\0')
}

/// The managed block for one workspace.
pub fn config_block(alias: &str, conn: &Conn, seat: &str, exe: &Path, data_dir: &Path, known_hosts: &Path) -> Option<String> {
    let ep = &conn.endpoint;
    let (exe, data, kh, key) = (exe.to_string_lossy(), data_dir.to_string_lossy(), known_hosts.to_string_lossy(), conn.key_file.to_string_lossy());
    if ![&*exe, &*data, &*kh, &*key].iter().all(|s| quote_ok(s)) || !seat.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    Some(format!(
        "# >>> {alias} (managed by OpenWises Desktop; do not edit) >>>\n\
Host {alias}\n\
    HostName {host}\n\
    Port {port}\n\
    User {user}\n\
    IdentityFile \"{key}\"\n\
    IdentitiesOnly yes\n\
    HostKeyAlias {alias_key}\n\
    UserKnownHostsFile \"{kh}\"\n\
    StrictHostKeyChecking yes\n\
    ServerAliveInterval 15\n\
    ProxyCommand \"{exe}\" --ssh-proxy {seat} --data-dir \"{data}\"\n\
# <<< {alias} <<<\n",
        host = ep.host,
        port = ep.port,
        user = ep.user,
        alias_key = ep.known_host_name(),
    ))
}

/// Puts `block` into `text` (replacing an earlier block for the same alias),
/// at the top so no broader Host/Match entry overrides it. Every other byte
/// (line endings, blank lines, a missing final newline) is kept. Returns None
/// when our markers for this alias are malformed: an unterminated block, a
/// stray end marker or two blocks. The caller then leaves the file alone.
pub fn merge_config(text: &str, alias: &str, block: &str) -> Option<String> {
    let start = format!("# >>> {alias} ");
    let end = format!("# <<< {alias} <<<");
    let mut out = String::with_capacity(text.len());
    let (mut inside, mut seen, mut drop_gap) = (false, false, false);
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if drop_gap {
            drop_gap = false;
            if bare.is_empty() {
                continue; // the one separator line we put after our block
            }
        }
        if bare.starts_with(&start) {
            if inside || seen {
                return None;
            }
            inside = true;
            seen = true;
            continue;
        }
        if bare.trim_end() == end {
            if !inside {
                return None;
            }
            inside = false;
            drop_gap = true;
            continue;
        }
        if !inside {
            out.push_str(line);
        }
    }
    if inside {
        return None;
    }
    Some(format!("{block}{}{out}", if out.is_empty() { "" } else { "\n" }))
}

fn ssh_config_path() -> Option<PathBuf> {
    dirs_home().map(|h| h.join(".ssh").join("config"))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// The command ssh runs: the AppImage path on Linux AppImages, else this program.
fn self_exe() -> Option<PathBuf> {
    if let Some(a) = std::env::var_os("APPIMAGE") {
        return Some(PathBuf::from(a));
    }
    std::env::current_exe().ok()
}

fn write_config(block_alias: &str, block: &str) -> std::io::Result<()> {
    let path = ssh_config_path().ok_or_else(|| std::io::Error::other("no home"))?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
    }
    write_config_at(&path, block_alias, block)
}

fn invalid(msg: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg.to_string())
}

/// A new private file next to `path` that did not exist before (never
/// overwrites); 0600 on Unix from the moment it is created.
fn create_private(path: &Path, suffix: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "config".into());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    for n in 0..100u32 {
        let p = path.with_file_name(format!("{name}.openwises-{suffix}-{}-{nanos}-{n}", std::process::id()));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        match o.open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free private file name"))
}

/// Merges our block into the SSH config at `path`. Fails closed (writes
/// nothing) when the file is not a plain regular file (directory, symlink,
/// device), cannot be read or is not UTF-8, or our markers are malformed.
/// Before replacing an existing file it keeps a private, never-overwritten
/// backup copy; the new content goes through a unique private temp file that
/// is synced and renamed over the config.
fn write_config_at(path: &Path, block_alias: &str, block: &str) -> std::io::Result<()> {
    use std::io::Write;
    let old = match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => std::fs::read_to_string(path)?,
        Ok(_) => return Err(invalid("ssh config is not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let new = merge_config(&old, block_alias, block).ok_or_else(|| invalid("malformed OpenWises markers in ssh config"))?;
    if new == old {
        return Ok(());
    }
    if !old.is_empty() {
        let (_, mut f) = create_private(path, "backup")?;
        f.write_all(old.as_bytes())?;
        f.sync_all()?;
    }
    let (tmp, mut f) = create_private(path, "tmp")?;
    let done = f.write_all(new.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = done.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Extensions VS Code installs on the workspace the first time it connects
/// (Claude Code and Codex; they read the node's gateway settings there).
pub const REMOTE_EXTENSIONS: [&str; 2] = ["anthropic.claude-code", "openai.chatgpt"];
const DEFAULT_EXT_KEY: &str = "remote.SSH.defaultExtensions";

/// Merges REMOTE_EXTENSIONS into `remote.SSH.defaultExtensions` of a VS Code
/// settings.json (JSON with comments). Only that one list is touched; every
/// other setting, comment and line stays as it was. None = nothing to change
/// or the file cannot be read safely.
pub fn merge_vscode_settings(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        let list = REMOTE_EXTENSIONS.iter().map(|e| format!("\"{e}\"")).collect::<Vec<_>>().join(", ");
        return Some(format!("{{\n    \"{DEFAULT_EXT_KEY}\": [{list}]\n}}\n"));
    }
    if !trimmed.starts_with('{') {
        return None;
    }
    let key = format!("\"{DEFAULT_EXT_KEY}\"");
    if let Some(k) = text.find(&key) {
        let after = &text[k + key.len()..];
        let colon = after.find(':')?;
        if !after[..colon].trim().is_empty() {
            return None;
        }
        let rest = &after[colon + 1..];
        let open = rest.find('[')?;
        if !rest[..open].trim().is_empty() {
            return None;
        }
        let close = rest[open..].find(']')? + open;
        let inner = &rest[open + 1..close];
        let mut items: Vec<String> = inner.split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty() && !x.starts_with("//")).collect();
        let mut changed = false;
        for e in REMOTE_EXTENSIONS {
            if !items.iter().any(|x| x.eq_ignore_ascii_case(e)) {
                items.push(e.to_string());
                changed = true;
            }
        }
        if !changed {
            return None;
        }
        let list = items.iter().map(|e| format!("\"{e}\"")).collect::<Vec<_>>().join(", ");
        let start = k + key.len() + colon + 1 + open;
        let end = k + key.len() + colon + 1 + close + 1;
        return Some(format!("{}[{list}]{}", &text[..start], &text[end..]));
    }
    let brace = text.find('{')?;
    let list = REMOTE_EXTENSIONS.iter().map(|e| format!("\"{e}\"")).collect::<Vec<_>>().join(", ");
    let rest = &text[brace + 1..];
    let empty = rest.trim_start().starts_with('}');
    let sep = if empty { "\n" } else { "," };
    Some(format!("{}\n    \"{DEFAULT_EXT_KEY}\": [{list}]{sep}{}", &text[..=brace], rest))
}

fn vscode_settings_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for product in ["Code", "Code - Insiders", "VSCodium"] {
        let base = if cfg!(target_os = "macos") {
            dirs_home().map(|h| h.join("Library/Application Support"))
        } else if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| dirs_home().map(|h| h.join(".config")))
        };
        if let Some(b) = base {
            let dir = b.join(product).join("User");
            // Only VS Code builds that exist on this computer (Code is always tried).
            if product == "Code" || dir.is_dir() {
                out.push(dir.join("settings.json"));
            }
        }
    }
    out
}

/// Adds the workspace extensions to the user's VS Code settings (merge only).
fn ensure_remote_extensions() {
    for path in vscode_settings_paths() {
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let Some(new) = merge_vscode_settings(&old) else { continue };
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if !old.is_empty() {
            let _ = std::fs::write(path.with_extension("json.openwises-backup"), &old);
        }
        let tmp = path.with_extension("json.openwises-tmp");
        if std::fs::write(&tmp, new).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// Writes the managed block for a connected workspace and opens VS Code there.
#[tauri::command]
pub async fn vscode_open(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, sub_id: String, project_id: Option<String>) -> CmdResult<String> {
    let lang = state.lang();
    let (conn, root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
    if project_id.is_some() {
        let probe = crate::files::project_remote_command("probe", "", "", &conn.endpoint.workspace, &root);
        let result = crate::workspace::ssh_run(&state, &conn, &probe, None, std::time::Duration::from_secs(30)).await?;
        if result.timed_out || result.code != Some(0) {
            return Err(CmdError::text("project_unavailable", &lang,
                "云端项目目录不可用，请先检查同步状态。", "The cloud project folder is unavailable. Check its sync status first."));
        }
        // Probe completion cannot reauthorize a folder removed or a connection
        // replaced while SSH was in flight.
        let (current, current_root) = crate::sync::project_connection(&state, &sub_id, project_id.as_deref())?;
        if current.endpoint != conn.endpoint || current.key_file != conn.key_file || current_root != root {
            return Err(CmdError::text("project_changed", &lang,
                "项目连接已变化，请重新打开。", "The project connection changed. Open it again."));
        }
    }
    let alias = workspace_alias(&conn.endpoint.host, &sub_id).ok_or_else(|| CmdError::new("path", "workspace"))?;
    let exe = self_exe().ok_or_else(|| CmdError::new("failed", "exe"))?;
    let block = config_block(&alias, &conn, &sub_id, &exe, &state.data_dir, &state.known_hosts_file())
        .ok_or_else(|| CmdError::text("path", &lang, "这台电脑上的路径里有不支持的字符。", "A path on this computer has characters SSH cannot use."))?;
    write_config(&alias, &block).map_err(|_| CmdError::text("ssh_config", &lang, "无法写入 ~/.ssh/config。", "Could not write ~/.ssh/config."))?;
    ensure_remote_extensions();
    let url = project_url(&alias, &root).ok_or_else(|| CmdError::new("path", "workspace"))?;
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(&url, None::<&str>).map_err(|_| {
        CmdError::text("vscode", &lang, "没有找到 VS Code。请先安装 VS Code 和它的 Remote - SSH 扩展。", "VS Code was not found. Install VS Code and its Remote - SSH extension first.")
    })?;
    Ok(alias)
}

/// `openwises-desktop --ssh-proxy <seat> --data-dir <dir>`: run by ssh as its
/// ProxyCommand. Gets a one-time channel link with the signed-in account and
/// joins stdin/stdout to it. Returns the process exit code.
pub fn ssh_proxy_main(args: &[String]) -> i32 {
    let mut seat = None;
    let mut data = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data-dir" => data = it.next().cloned(),
            s if seat.is_none() && !s.starts_with('-') => seat = Some(s.to_string()),
            _ => {}
        }
    }
    let (Some(seat), Some(data)) = (seat, data) else {
        eprintln!("usage: openwises-desktop --ssh-proxy <subscription> --data-dir <dir>");
        return 2;
    };
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(_) => return 1,
    };
    rt.block_on(async move {
        let state = AppState::new(PathBuf::from(data), "en".into());
        match load_tokens(&state) {
            Some(t) => *state.tokens.lock().await = Some(t),
            None => {
                eprintln!("OpenWises: sign in to OpenWises Desktop first. / 请先在 OpenWises 桌面端登录。");
                return 1;
            }
        }
        let id = seat.clone();
        let url = match with_api(&state, |t| {
            let api = state.api.clone();
            let id = id.clone();
            async move { api.channel(&id, &t, "en").await }
        })
        .await
        {
            Ok(u) => u,
            Err(e) => {
                eprintln!("OpenWises: the workspace channel is not available ({}). / 工作区通道暂不可用。", e.code);
                return 1;
            }
        };
        match pipe_stdio(&url).await {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("OpenWises: connection closed: {e}");
                1
            }
        }
    })
}

async fn pipe_stdio(url: &str) -> std::io::Result<()> {
    let (ws, _) = tokio_tungstenite::connect_async(url).await.map_err(std::io::Error::other)?;
    let (mut tx, mut rx) = ws.split();
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let up = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            let n = stdin.read(&mut buf).await?;
            if n == 0 {
                let _ = tx.send(Message::Close(None)).await;
                return Ok::<_, std::io::Error>(());
            }
            tx.send(Message::Binary(buf[..n].to_vec())).await.map_err(std::io::Error::other)?;
        }
    };
    let down = async {
        while let Some(m) = rx.next().await {
            match m.map_err(std::io::Error::other)? {
                Message::Binary(b) => {
                    stdout.write_all(&b).await?;
                    stdout.flush().await?;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok::<_, std::io::Error>(())
    };
    tokio::select! { r = up => r, r = down => r }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::ssh::Endpoint;

    fn conn() -> Conn {
        Conn {
            endpoint: Endpoint { host: "ows127ff8.openwises.com".into(), port: 22222, user: "u_mk_1".into(), workspace: "/home/u_mk_1/workspace".into(), proxy_port: 0 },
            key_file: PathBuf::from("/home/me/.ssh/id_openwises"),
            shared: None,
        }
    }

    #[test]
    fn block_and_merge() {
        let a = host_alias("ows127ff8.openwises.com");
        assert_eq!(a, "openwises-ows127ff8");
        let b = config_block(&a, &conn(), "sco_00ff", Path::new("/Apps/OpenWises Desktop"), Path::new("/data"), Path::new("/data/ssh_known_hosts")).unwrap();
        assert!(b.contains("HostKeyAlias [ows127ff8.openwises.com]:22222"));
        assert!(b.contains("ProxyCommand \"/Apps/OpenWises Desktop\" --ssh-proxy sco_00ff --data-dir \"/data\""));
        assert!(b.contains("StrictHostKeyChecking yes"));
        let user = "Host *\n    ForwardAgent yes\n\nHost mine\n    HostName x\n";
        let once = merge_config(user, &a, &b).unwrap();
        assert!(once.starts_with("# >>> openwises-ows127ff8 "));
        assert!(once.ends_with(user));
        let twice = merge_config(&once, &a, &b).unwrap();
        assert_eq!(once, twice);
        assert_eq!(twice.matches("Host openwises-ows127ff8").count(), 1);
        assert!(config_block(&a, &conn(), "sco_00ff", Path::new("/bad\"path"), Path::new("/d"), Path::new("/k")).is_none());
        assert!(config_block(&a, &conn(), "x; rm", Path::new("/e"), Path::new("/d"), Path::new("/k")).is_none());
    }

    fn blk(alias: &str, tag: &str) -> String {
        format!("# >>> {alias} (managed by OpenWises Desktop; do not edit) >>>\nHost {alias}\n    HostName {tag}\n# <<< {alias} <<<\n")
    }

    #[test]
    fn merge_rejects_malformed_markers_and_keeps_bytes() {
        let a = "openwises-n1";
        let b = blk(a, "h1");
        // unterminated block: refusing keeps the user's later lines from being discarded
        assert!(merge_config(&format!("# >>> {a} (x) >>>\nHost {a}\nHost mine\n    HostName y\n"), a, &b).is_none());
        // stray end marker and duplicate blocks
        assert!(merge_config(&format!("Host mine\n# <<< {a} <<<\n"), a, &b).is_none());
        assert!(merge_config(&format!("{b}{b}"), a, &b).is_none());
        // another alias's block and its prefix-sharing alias are untouched
        let other = blk("openwises-n10", "h10");
        let user = format!("\r\n\nHost mine\r\n    HostName x\r\n{other}Host last\n    User z");
        let once = merge_config(&user, a, &b).unwrap();
        assert_eq!(once, format!("{b}\n{user}"));
        let twice = merge_config(&once, a, &blk(a, "h2")).unwrap();
        assert_eq!(twice, format!("{}\n{user}", blk(a, "h2")));
        assert_eq!(merge_config("", a, &b).unwrap(), b);
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ow-sshcfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn write_config_backs_up_privately_and_fails_closed() {
        let a = "openwises-n1";
        let d = scratch("write");
        let p = d.join("config");
        // new file: no backup, no temp left
        write_config_at(&p, a, &blk(a, "h1")).unwrap();
        assert_eq!(names(&d), vec!["config"]);
        // unchanged: no write, no backup
        write_config_at(&p, a, &blk(a, "h1")).unwrap();
        assert_eq!(names(&d).len(), 1);
        // changed twice: two distinct backups, the first never overwritten
        write_config_at(&p, a, &blk(a, "h2")).unwrap();
        write_config_at(&p, a, &blk(a, "h3")).unwrap();
        let n = names(&d);
        assert_eq!(n.len(), 3, "{n:?}");
        assert!(n.iter().filter(|x| x.contains(".openwises-backup-")).count() == 2);
        assert!(!n.iter().any(|x| x.contains(".openwises-tmp-")));
        let backups: Vec<String> = n.iter().filter(|x| x.contains("backup")).map(|x| std::fs::read_to_string(d.join(x)).unwrap()).collect();
        assert!(backups.contains(&blk(a, "h1")) && backups.contains(&blk(a, "h2")));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), blk(a, "h3"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for x in names(&d) {
                assert_eq!(std::fs::metadata(d.join(&x)).unwrap().permissions().mode() & 0o777, 0o600, "{x}");
            }
        }
        // malformed markers: refused, file and directory unchanged
        let bad = format!("# >>> {a} (x) >>>\nHost mine\n");
        std::fs::write(&p, &bad).unwrap();
        let before = names(&d);
        assert!(write_config_at(&p, a, &blk(a, "h4")).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), bad);
        assert_eq!(names(&d), before);
        // not UTF-8: refused, bytes kept
        std::fs::write(&p, [0x48u8, 0x6f, 0xff, 0x0a]).unwrap();
        assert!(write_config_at(&p, a, &blk(a, "h4")).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), vec![0x48u8, 0x6f, 0xff, 0x0a]);
        // not a regular file: a directory, and on Unix a symlink
        let dd = scratch("dir");
        std::fs::create_dir(dd.join("config")).unwrap();
        assert!(write_config_at(&dd.join("config"), a, &blk(a, "h1")).is_err());
        #[cfg(unix)]
        {
            let real = dd.join("real");
            std::fs::write(&real, "Host mine\n").unwrap();
            std::os::unix::fs::symlink(&real, dd.join("link")).unwrap();
            assert!(write_config_at(&dd.join("link"), a, &blk(a, "h1")).is_err());
            assert_eq!(std::fs::read_to_string(&real).unwrap(), "Host mine\n");
        }
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&dd);
    }

    #[test]
    fn project_urls_encode_each_segment_and_seat_aliases_do_not_collide() {
        let a = workspace_alias("ows127ff8.openwises.com", "sco_a").unwrap();
        let b = workspace_alias("ows127ff8.openwises.com", "sco_b").unwrap();
        assert_ne!(a, b);
        let raw = "/home/u/workspace/项目 #? %2F";
        let text = project_url(&a, raw).unwrap();
        let parsed = url::Url::parse(&text).unwrap();
        assert_eq!(parsed.host_str(), Some("vscode-remote"));
        assert!(parsed.query().is_none() && parsed.fragment().is_none());
        assert!(text.contains("%20%23%3F%20%252F"), "{text}");
        assert!(project_url(&a, "/home/u/../another").is_none());
        assert!(workspace_alias("node.example.com", "seat\nHost *").is_none());
    }

    #[test]
    fn vscode_settings_merge_only_touches_one_list() {
        let fresh = merge_vscode_settings("").unwrap();
        assert!(fresh.contains("\"remote.SSH.defaultExtensions\": [\"anthropic.claude-code\", \"openai.chatgpt\"]"));
        let with_comments = "{\n    // my font\n    \"editor.fontSize\": 14,\n}\n";
        let m = merge_vscode_settings(with_comments).unwrap();
        assert!(m.contains("// my font") && m.contains("\"editor.fontSize\": 14,") && m.contains("openai.chatgpt"), "{m}");
        assert!(merge_vscode_settings("{}").unwrap().contains("[\"anthropic.claude-code\", \"openai.chatgpt\"]\n}"));
        let existing = "{\n  \"remote.SSH.defaultExtensions\": [\"ms-python.python\"],\n  \"a\": 1\n}";
        let m = merge_vscode_settings(existing).unwrap();
        assert!(m.contains("[\"ms-python.python\", \"anthropic.claude-code\", \"openai.chatgpt\"]") && m.contains("\"a\": 1"), "{m}");
        assert!(merge_vscode_settings(&m).is_none(), "already there: no change");
        assert!(merge_vscode_settings("not json").is_none());
    }
}
