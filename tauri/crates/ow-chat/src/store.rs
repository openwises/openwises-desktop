//! Where the encrypted files live. Every store only ever sees sealed blobs.
//!
//! - `ShellStore`: the user's cloud workspace, `~/.openwises/` (primary copy),
//!   reached with one command per batch over the workspace SSH connection:
//!   listings, and file contents packed as tar on stdin/stdout, so nothing is
//!   staged on the local disk. Remote writes land in a private staging folder
//!   and are renamed into place (atomic per file), folders are 0700, files 0600.
//! - `DirStore`: the local copy, used only while 「同步到本机」 is on.
//! - `MemStore`: tests.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::record::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub mtime: i64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// Could not reach the store (offline, disconnected).
    Unreachable(String),
    /// The store answered with something unexpected.
    Failed(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Unreachable(s) => write!(f, "unreachable: {s}"),
            StoreError::Failed(s) => write!(f, "failed: {s}"),
        }
    }
}
impl std::error::Error for StoreError {}

pub type StoreResult<T> = Result<T, StoreError>;

#[allow(async_fn_in_trait)]
pub trait BlobStore {
    async fn list(&self) -> StoreResult<Vec<Entry>>;
    async fn get(&self, paths: &[String]) -> StoreResult<Vec<(String, Vec<u8>)>>;
    async fn put(&self, files: &[(String, Vec<u8>)]) -> StoreResult<()>;
    async fn remove(&self, paths: &[String]) -> StoreResult<()>;
}

fn safe(p: &str) -> bool {
    Path::parse(p).is_some()
}

// ---------------------------------------------------------------- memory

#[derive(Default)]
pub struct MemStore {
    pub files: Mutex<BTreeMap<String, (Vec<u8>, i64)>>,
    clock: Mutex<i64>,
}

impl MemStore {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn raw(&self, p: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(p).map(|x| x.0.clone())
    }
    pub fn set_raw(&self, p: &str, b: Vec<u8>) {
        let mut c = self.clock.lock().unwrap();
        *c += 1;
        self.files.lock().unwrap().insert(p.into(), (b, *c));
    }
}

impl BlobStore for MemStore {
    async fn list(&self) -> StoreResult<Vec<Entry>> {
        Ok(self.files.lock().unwrap().iter().map(|(p, (b, t))| Entry { path: p.clone(), mtime: *t, size: b.len() as u64 }).collect())
    }
    async fn get(&self, paths: &[String]) -> StoreResult<Vec<(String, Vec<u8>)>> {
        let f = self.files.lock().unwrap();
        Ok(paths.iter().filter_map(|p| f.get(p).map(|x| (p.clone(), x.0.clone()))).collect())
    }
    async fn put(&self, files: &[(String, Vec<u8>)]) -> StoreResult<()> {
        for (p, b) in files {
            if !safe(p) {
                return Err(StoreError::Failed("path".into()));
            }
            self.set_raw(p, b.clone());
        }
        Ok(())
    }
    async fn remove(&self, paths: &[String]) -> StoreResult<()> {
        let mut f = self.files.lock().unwrap();
        for p in paths {
            f.remove(p);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- local folder

/// The local encrypted copy (only while 「同步到本机」 is on).
pub struct DirStore {
    pub root: PathBuf,
}

impl DirStore {
    pub fn new(root: PathBuf) -> Self {
        DirStore { root }
    }

    fn mkdirs(&self, p: &std::path::Path) -> std::io::Result<()> {
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(p)
    }

    /// Removes the whole local copy (when the user turns sync to this computer off).
    pub fn wipe(&self) -> std::io::Result<()> {
        match std::fs::remove_dir_all(&self.root) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn io(e: std::io::Error) -> StoreError {
    StoreError::Failed(e.kind().to_string())
}

impl BlobStore for DirStore {
    async fn list(&self) -> StoreResult<Vec<Entry>> {
        let mut out = Vec::new();
        for top in ["chats", "memory", "cache"] {
            let mut stack = vec![self.root.join(top)];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(md) = e.metadata() else { continue };
                    if md.is_dir() {
                        stack.push(e.path());
                    } else if let Ok(rel) = e.path().strip_prefix(&self.root) {
                        let rel = rel.to_string_lossy().replace('\\', "/");
                        if safe(&rel) {
                            let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                            out.push(Entry { path: rel, mtime, size: md.len() });
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    async fn get(&self, paths: &[String]) -> StoreResult<Vec<(String, Vec<u8>)>> {
        let mut out = Vec::new();
        for p in paths.iter().filter(|p| safe(p)) {
            if let Ok(b) = std::fs::read(self.root.join(p)) {
                out.push((p.clone(), b));
            }
        }
        Ok(out)
    }

    async fn put(&self, files: &[(String, Vec<u8>)]) -> StoreResult<()> {
        for (p, b) in files {
            if !safe(p) {
                return Err(StoreError::Failed("path".into()));
            }
            let dest = self.root.join(p);
            let dir = dest.parent().ok_or_else(|| StoreError::Failed("path".into()))?;
            self.mkdirs(dir).map_err(io)?;
            let tmp = dir.join(format!(".{}.tmp", crate::record::new_id()));
            {
                let mut o = std::fs::OpenOptions::new();
                o.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    o.mode(0o600);
                }
                use std::io::Write;
                let mut f = o.open(&tmp).map_err(io)?;
                f.write_all(b).map_err(io)?;
                f.sync_all().map_err(io)?;
            }
            std::fs::rename(&tmp, &dest).map_err(io)?;
        }
        Ok(())
    }

    async fn remove(&self, paths: &[String]) -> StoreResult<()> {
        for p in paths.iter().filter(|p| safe(p)) {
            let f = self.root.join(p);
            let _ = std::fs::remove_file(&f);
            if let Some(d) = f.parent() {
                let _ = std::fs::remove_dir(d); // only when empty
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- cloud workspace (shell)

/// Runs one command in the user's workspace (binary stdin/stdout).
pub struct ShellOutput {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

#[allow(async_fn_in_trait)]
pub trait Shell {
    async fn run(&self, command: &str, stdin: Option<Vec<u8>>) -> StoreResult<ShellOutput>;
}

pub struct ShellStore<S: Shell> {
    pub shell: S,
}

/// Root folder in the workspace (the user's home, never the shared workspace folder).
pub const REMOTE_ROOT: &str = "$HOME/.openwises";
const BATCH: usize = 300;

pub fn list_command() -> String {
    format!(
        "umask 077; R=\"{REMOTE_ROOT}\"; [ -d \"$R\" ] || exit 0; cd \"$R\" || exit 3; \
         for d in chats memory cache; do [ -d \"$d\" ] && find \"$d\" -type f -name '*.owc' -exec stat -c '%Y %s %n' {{}} + ; done; exit 0"
    )
}

pub fn parse_list(out: &str) -> Vec<Entry> {
    let mut v = Vec::new();
    for l in out.lines() {
        let mut it = l.splitn(3, ' ');
        let (Some(t), Some(s), Some(p)) = (it.next(), it.next(), it.next()) else { continue };
        let (Ok(t), Ok(s)) = (t.parse::<i64>(), s.parse::<u64>()) else { continue };
        if safe(p) {
            v.push(Entry { path: p.to_string(), mtime: t, size: s });
        }
    }
    v
}

pub fn get_command(paths: &[String]) -> Option<String> {
    if paths.is_empty() || !paths.iter().all(|p| safe(p)) {
        return None;
    }
    // Paths are validated (hex ids, fixed names): no quoting surprises.
    Some(format!("R=\"{REMOTE_ROOT}\"; cd \"$R\" 2>/dev/null || exit 0; for f in {}; do [ -f \"$f\" ] && printf '%s\\n' \"$f\"; done | tar -cf - -T - 2>/dev/null; exit 0", paths.join(" ")))
}

/// Reads stdin as tar into a private staging folder, then renames each file
/// into place. Only paths the app writes are accepted.
pub fn put_command() -> String {
    format!(
        "set -e; umask 077; R=\"{REMOTE_ROOT}\"; mkdir -p \"$R\"; chmod 700 \"$R\"; S=\"$R/.incoming.$$\"; rm -rf \"$S\"; mkdir \"$S\"; \
         tar -xf - -C \"$S\" --no-same-owner --no-same-permissions; cd \"$S\"; \
         find . -type f | while IFS= read -r f; do p=\"${{f#./}}\"; case \"$p\" in chats/*|memory/*|cache/*) ;; *) continue;; esac; \
         d=\"$R/$(dirname \"$p\")\"; mkdir -p \"$d\"; chmod 600 \"$f\"; mv -f \"$f\" \"$R/$p\"; done; cd \"$R\"; rm -rf \"$S\"; echo openwises:put-ok"
    )
}

pub fn remove_command(paths: &[String]) -> Option<String> {
    if paths.is_empty() || !paths.iter().all(|p| safe(p)) {
        return None;
    }
    Some(format!("R=\"{REMOTE_ROOT}\"; cd \"$R\" 2>/dev/null || exit 0; for f in {}; do rm -f \"$f\"; rmdir \"$(dirname \"$f\")\" 2>/dev/null; done; echo openwises:rm-ok", paths.join(" ")))
}

pub fn tar_pack(files: &[(String, Vec<u8>)]) -> StoreResult<Vec<u8>> {
    let mut b = tar::Builder::new(Vec::new());
    for (p, data) in files {
        if !safe(p) {
            return Err(StoreError::Failed("path".into()));
        }
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        h.set_mtime(0);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, p, data.as_slice()).map_err(io)?;
    }
    b.into_inner().map_err(io)
}

pub fn tar_unpack(bytes: &[u8], limit: usize) -> StoreResult<Vec<(String, Vec<u8>)>> {
    use std::io::Read;
    let mut out = Vec::new();
    if bytes.is_empty() {
        return Ok(out);
    }
    let mut a = tar::Archive::new(bytes);
    for e in a.entries().map_err(io)? {
        let mut e = e.map_err(io)?;
        if e.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let p = e.path().map_err(io)?.to_string_lossy().replace('\\', "/");
        if !safe(&p) || e.size() as usize > limit {
            continue;
        }
        let mut v = Vec::with_capacity(e.size() as usize);
        e.read_to_end(&mut v).map_err(io)?;
        out.push((p, v));
    }
    Ok(out)
}

fn check(o: &ShellOutput, marker: Option<&str>) -> StoreResult<()> {
    let ok = o.code == Some(0) && marker.map(|m| String::from_utf8_lossy(&o.stdout).contains(m)).unwrap_or(true);
    if ok {
        Ok(())
    } else {
        Err(StoreError::Failed(o.stderr.lines().last().unwrap_or("").chars().take(200).collect()))
    }
}

/// Largest single object accepted from the workspace (an attachment plus overhead).
pub const MAX_OBJECT: usize = 40 * 1024 * 1024;

impl<S: Shell> BlobStore for ShellStore<S> {
    async fn list(&self) -> StoreResult<Vec<Entry>> {
        let o = self.shell.run(&list_command(), None).await?;
        check(&o, None)?;
        Ok(parse_list(&String::from_utf8_lossy(&o.stdout)))
    }

    async fn get(&self, paths: &[String]) -> StoreResult<Vec<(String, Vec<u8>)>> {
        let mut out = Vec::new();
        for chunk in paths.chunks(BATCH) {
            let Some(cmd) = get_command(chunk) else { continue };
            let o = self.shell.run(&cmd, None).await?;
            check(&o, None)?;
            out.extend(tar_unpack(&o.stdout, MAX_OBJECT)?);
        }
        Ok(out)
    }

    async fn put(&self, files: &[(String, Vec<u8>)]) -> StoreResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        // Keep each upload moderate (attachments can be large).
        let mut batch: Vec<(String, Vec<u8>)> = Vec::new();
        let mut size = 0usize;
        for f in files {
            if size + f.1.len() > 16 * 1024 * 1024 && !batch.is_empty() {
                let o = self.shell.run(&put_command(), Some(tar_pack(&batch)?)).await?;
                check(&o, Some("openwises:put-ok"))?;
                batch.clear();
                size = 0;
            }
            size += f.1.len();
            batch.push(f.clone());
        }
        let o = self.shell.run(&put_command(), Some(tar_pack(&batch)?)).await?;
        check(&o, Some("openwises:put-ok"))
    }

    async fn remove(&self, paths: &[String]) -> StoreResult<()> {
        for chunk in paths.chunks(BATCH) {
            let Some(cmd) = remove_command(chunk) else { continue };
            let o = self.shell.run(&cmd, None).await?;
            check(&o, Some("openwises:rm-ok"))?;
        }
        Ok(())
    }
}
