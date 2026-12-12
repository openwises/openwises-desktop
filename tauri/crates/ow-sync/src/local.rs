//! The local side of a sync pair: scan, read, guarded write/delete, watch.
//! Every mutating call takes `expect` (what the scan saw at that path) and
//! refuses with code STALE if the path changed since, so a write never
//! overwrites an edit made after the scan. Methods are blocking; the engine
//! calls them through `spawn_blocking`.

use crate::error::{Result, SyncError};
use crate::ignore::Ignores;
use crate::reconcile::{same, skip_reason, Entry, LargeFile};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[cfg(unix)]
#[path = "local_cap.rs"]
mod cap;

pub fn check_rel(rel: &str) -> Result<&str> {
    #[cfg(windows)]
    if rel.contains(':') {
        // Refuse drive-relative paths and NTFS alternate streams as well as
        // rooted paths. These are not plain workspace-relative file names.
        return Err(SyncError::new("BAD_PATH", "invalid relative path"));
    }
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.split('/').any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(SyncError::new("BAD_PATH", "invalid relative path"));
    }
    Ok(rel)
}

#[cfg(unix)]
impl LocalReplica {
    fn cap(&self) -> std::io::Result<cap::Dir> {
        self.capability.as_ref().as_ref().cloned()
            .map_err(|error| std::io::Error::new(error.kind(), "sync root is unavailable"))
    }

    fn secure_hash(&self, rel: &str, file: &mut fs::File) -> std::io::Result<(String, fs::Metadata)> {
        use std::os::unix::fs::MetadataExt;
        let md = file.metadata()?;
        let stamp = (md.len(), md.modified().ok(), md.dev(), md.ino(), md.ctime(), md.ctime_nsec());
        if let Some((saved, hash)) = self.secure_cache.lock().unwrap().get(rel) {
            if *saved == stamp { return Ok((hash.clone(), md)); }
        }
        let mut hash = Sha256::new();
        let mut buf = [0u8; 128 * 1024];
        loop { let n = file.read(&mut buf)?; if n == 0 { break; } hash.update(&buf[..n]); }
        let hash = hex::encode(hash.finalize());
        self.secure_cache.lock().unwrap().insert(rel.to_string(), (stamp, hash.clone()));
        Ok((hash, md))
    }

    fn entry_in(&self, parent: &cap::Dir, name: &str, rel: &str) -> Result<Option<Entry>> {
        let md = match parent.lstat(name) { Ok(md) => md, Err(e) if absent(&e) => return Ok(None), Err(e) => return Err(e.into()) };
        if cap::directory(md.st_mode) { return Ok(Some(Entry::dir())); }
        if !cap::regular(md.st_mode) { return Ok(Some(Entry::other())); }
        let mut file = parent.file(name, false)?;
        let (hash, md) = self.secure_hash(rel, &mut file)?;
        Ok(Some(Entry::file(hash, md.len(), is_exec(&md))))
    }

    fn guard_in(&self, parent: &cap::Dir, name: &str, rel: &str, expect: Option<&Entry>) -> Result<Option<Entry>> {
        let current = self.entry_in(parent, name, rel)?;
        if !same(current.as_ref(), expect) { return Err(SyncError::new("STALE", rel)); }
        Ok(current)
    }

    pub fn entry_at(&self, rel: &str) -> Result<Option<Entry>> {
        check_rel(rel)?;
        let (parent, name) = match self.cap()?.parent(rel, false) {
            Ok(pair) => pair, Err(e) if absent(&e) => return Ok(None), Err(e) => return Err(e.into()),
        };
        self.entry_in(&parent, &name, rel)
    }

    pub fn exists(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(root) = self.cap() else { return false };
        let (Ok(pinned), Ok(current)) = (root.metadata(), fs::symlink_metadata(&self.root)) else { return false };
        current.is_dir() && !current.file_type().is_symlink() && pinned.nlink() > 0 &&
            pinned.dev() == current.dev() && pinned.ino() == current.ino()
    }

    pub fn scan(&self) -> Result<ScanResult> {
        crate::WALKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut result = ScanResult { entries: HashMap::new(), large: Vec::new() };
        let mut seen = HashSet::new();
        self.walk_secure(&self.cap()?, "", &mut result, &mut seen)?;
        self.secure_cache.lock().unwrap().retain(|key, _| seen.contains(key));
        Ok(result)
    }

    fn walk_secure(&self, directory: &cap::Dir, prefix: &str, result: &mut ScanResult, seen: &mut HashSet<String>) -> Result<()> {
        for name in directory.names()? {
            if name.contains('\\') { continue; }
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if cloud_name(&name) { result.large.push(LargeFile::skipped(rel, "online-only")); continue; }
            let md = match directory.lstat(&name) { Ok(md) => md, Err(e) if absent(&e) => continue, Err(e) => { result.large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; } };
            if cap::directory(md.st_mode) {
                if self.ignores.ignored(&rel, true) { continue; }
                let child = match directory.child(&name) { Ok(child) => child, Err(e) if absent(&e) || e.raw_os_error() == Some(libc::ELOOP) => continue, Err(e) => { result.large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; } };
                result.entries.insert(rel.clone(), Entry::dir());
                self.walk_secure(&child, &rel, result, seen)?;
            } else if cap::regular(md.st_mode) && !self.ignores.ignored(&rel, false) {
                let mut file = match directory.file(&name, false) { Ok(file) => file, Err(e) if absent(&e) || e.raw_os_error() == Some(libc::ELOOP) => continue, Err(e) => { result.large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; } };
                let actual = file.metadata()?;
                if actual.len() > self.max_file_bytes { result.large.push(LargeFile { path: rel, size: actual.len(), reason: None }); continue; }
                let (hash, actual) = match self.secure_hash(&rel, &mut file) { Ok(x) => x, Err(e) => { result.large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; } };
                result.entries.insert(rel.clone(), Entry::file(hash, actual.len(), is_exec(&actual)));
                seen.insert(rel);
            }
        }
        Ok(())
    }

    pub fn read_file(&self, rel: &str) -> Result<Vec<u8>> {
        check_rel(rel)?;
        refuse_placeholder(&self.root.join(rel))?;
        let (parent, name) = self.cap()?.parent(rel, false)?;
        let file = parent.file(&name, false)?;
        let mut bytes = Vec::new();
        file.take(self.max_file_bytes.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > self.max_file_bytes { return Err(SyncError::new("TOO_LARGE", rel)); }
        Ok(bytes)
    }

    pub fn write_file(&self, rel: &str, data: &[u8], exec: bool, expect: Option<&Entry>) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        check_rel(rel)?;
        if data.len() as u64 > self.max_file_bytes { return Err(SyncError::new("TOO_LARGE", rel)); }
        let (parent, name) = self.cap()?.parent(rel, true)?;
        let current = self.guard_in(&parent, &name, rel, expect)?;
        let temp = format!(".{name}.{}.owsync-tmp", uuid::Uuid::new_v4().simple());
        let result = (|| -> Result<()> {
            let mut file = parent.file(&temp, true)?;
            file.write_all(data)?;
            file.sync_all()?;
            file.set_permissions(fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }))?;
            drop(file);
            self.guard_in(&parent, &name, rel, expect)?;
            let was_dir = current.as_ref().is_some_and(Entry::is_dir);
            if was_dir { parent.unlink(&name, true)?; }
            // A previously absent destination is never replaced after the guard.
            parent.rename(&temp, &parent, &name, current.is_none() || was_dir)?;
            Ok(())
        })();
        if result.is_err() { let _ = parent.unlink(&temp, false); }
        self.secure_cache.lock().unwrap().remove(rel);
        result
    }

    pub fn mkdir(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        check_rel(rel)?;
        let (parent, name) = self.cap()?.parent(rel, true)?;
        let current = self.guard_in(&parent, &name, rel, expect)?;
        if current.as_ref().is_some_and(Entry::is_dir) { return Ok(()); }
        if current.is_some() { parent.unlink(&name, false)?; }
        parent.mkdir(&name)?;
        self.secure_cache.lock().unwrap().remove(rel);
        Ok(())
    }

    pub fn remove(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        check_rel(rel)?;
        let (parent, name) = match self.cap()?.parent(rel, false) { Ok(pair) => pair, Err(e) if absent(&e) && expect.is_none() => return Ok(()), Err(e) => return Err(e.into()) };
        let Some(current) = self.guard_in(&parent, &name, rel, expect)? else { return Ok(()) };
        // 0.3.41: a file goes to the system trash (recoverable), never an unlink.
        if !current.is_dir() {
            crate::ostrash::trash_file(&self.abs(rel)?).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
            self.secure_cache.lock().unwrap().remove(rel);
            return Ok(());
        }
        if let Err(error) = parent.unlink(&name, current.is_dir()) {
            if error.kind() == ErrorKind::DirectoryNotEmpty || error.kind() == ErrorKind::AlreadyExists { return Err(SyncError::new("NOT_EMPTY", rel)); }
            if error.kind() != ErrorKind::NotFound { return Err(error.into()); }
        }
        self.secure_cache.lock().unwrap().remove(rel);
        Ok(())
    }

    pub fn rename(&self, from: &str, to: &str, expect: Option<&Entry>) -> Result<()> {
        check_rel(from)?; check_rel(to)?;
        let root = self.cap()?;
        let (parent, name) = root.parent(from, false)?;
        self.guard_in(&parent, &name, from, expect)?;
        let (destination, dest_name) = root.parent(to, false)?;
        if self.entry_in(&destination, &dest_name, to)?.is_some() { return Err(SyncError::new("EXISTS", to)); }
        parent.rename(&name, &destination, &dest_name, true)?;
        self.secure_cache.lock().unwrap().clear();
        Ok(())
    }
}

pub fn hash_file(abs: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(abs)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[cfg(unix)]
fn is_exec(md: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    md.permissions().mode() & 0o100 != 0
}
#[cfg(not(unix))]
fn is_exec(_md: &fs::Metadata) -> bool {
    false
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _exec: bool) -> std::io::Result<()> {
    Ok(())
}

fn absent(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn linked(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    { use std::os::windows::fs::MetadataExt; return md.file_attributes() & 0x400 != 0; }
    #[cfg(not(windows))]
    { md.file_type().is_symlink() }
}

pub struct ScanResult {
    pub entries: HashMap<String, Entry>,
    pub large: Vec<LargeFile>,
}

#[cfg(not(unix))]
type HashCache = HashMap<String, (u64, Option<SystemTime>, String)>;
#[cfg(unix)]
type FileStamp = (u64, Option<SystemTime>, u64, u64, i64, i64);

#[derive(Clone)]
pub struct LocalReplica {
    pub root: PathBuf,
    ignores: Ignores,
    max_file_bytes: u64,
    #[cfg(not(unix))]
    cache: Arc<Mutex<HashCache>>,
    #[cfg(unix)]
    capability: Arc<std::io::Result<cap::Dir>>,
    #[cfg(unix)]
    secure_cache: Arc<Mutex<HashMap<String, (FileStamp, String)>>>,
}

impl LocalReplica {
    pub fn new(root: &Path, ignores: Ignores, max_file_bytes: u64) -> Self {
        let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        let root = if fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir() && !linked(&m)) {
            fs::canonicalize(&root).unwrap_or(root)
        } else { root };
        #[cfg(unix)]
        let capability = Arc::new(cap::Dir::open(&root));
        LocalReplica { root, ignores, max_file_bytes,
            #[cfg(not(unix))]
            cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(unix)]
            capability,
            #[cfg(unix)]
            secure_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn root_string(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    pub fn abs(&self, rel: &str) -> Result<PathBuf> {
        #[cfg(not(unix))]
        if !self.exists() { return Err(SyncError::new("NO_ROOT", "selected local root is unavailable")); }
        let mut p = self.root.clone();
        for part in check_rel(rel)?.split('/') {
            p.push(part);
            // Windows has no Unix directory-FD backend here. Refuse static
            // reparse/link escapes; native replacement-race acceptance remains
            // a separate Windows gate, not a claim made by this fallback.
            #[cfg(not(unix))]
            match fs::symlink_metadata(&p) {
                Ok(md) => {
                    if linked(&md) || !fs::canonicalize(&p)?.starts_with(&self.root) {
                        return Err(SyncError::new("BAD_PATH", "linked path is not supported"));
                    }
                }
                Err(error) if absent(&error) => {},
                Err(error) => return Err(error.into()),
            }
        }
        Ok(p)
    }

    #[cfg(not(unix))]
    fn cached_hash(&self, rel: &str, md: &fs::Metadata) -> std::io::Result<String> {
        let mtime = md.modified().ok();
        if let Some((size, m, h)) = self.cache.lock().unwrap().get(rel) {
            if *size == md.len() && *m == mtime {
                return Ok(h.clone());
            }
        }
        let h = hash_file(&self.abs(rel).map_err(|e| std::io::Error::other(e.message))?)?;
        self.cache.lock().unwrap().insert(rel.to_string(), (md.len(), mtime, h.clone()));
        Ok(h)
    }

    #[cfg(not(unix))]
    pub fn entry_at(&self, rel: &str) -> Result<Option<Entry>> {
        let abs = self.abs(rel)?;
        let md = match fs::symlink_metadata(&abs) {
            Ok(m) => m,
            Err(e) if absent(&e) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if md.is_dir() {
            return Ok(Some(Entry::dir()));
        }
        if !md.is_file() {
            return Ok(Some(Entry::other()));
        }
        let h = self.cached_hash(rel, &md)?;
        Ok(Some(Entry::file(h, md.len(), is_exec(&md))))
    }

    #[cfg(not(unix))]
    pub fn exists(&self) -> bool {
        fs::symlink_metadata(&self.root).is_ok_and(|m| m.is_dir() && !linked(&m)) &&
            fs::canonicalize(&self.root).is_ok_and(|path| path == self.root)
    }

    #[cfg(not(unix))]
    pub fn scan(&self) -> Result<ScanResult> {
        crate::WALKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !self.exists() { return Err(SyncError::new("NO_ROOT", "selected local root is unavailable")); }
        let mut entries = HashMap::new();
        let mut large = Vec::new();
        let mut seen = HashSet::new();
        self.walk("", &mut entries, &mut large, &mut seen)?;
        self.cache.lock().unwrap().retain(|k, _| seen.contains(k));
        Ok(ScanResult { entries, large })
    }

    #[cfg(not(unix))]
    fn walk(&self, dir_rel: &str, entries: &mut HashMap<String, Entry>, large: &mut Vec<LargeFile>, seen: &mut HashSet<String>) -> Result<()> {
        let dir = if dir_rel.is_empty() { self.root.clone() } else { self.abs(dir_rel)? };
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if absent(&e) => return Ok(()),
            // An unreadable sub-folder is skipped (and protected), not fatal.
            Err(e) if !dir_rel.is_empty() => { large.push(LargeFile::skipped(dir_rel.to_string(), skip_reason(&e))); return Ok(()); }
            Err(e) => return Err(e.into()),
        };
        let mut names: Vec<String> = rd.filter_map(|d| d.ok()).filter_map(|d| d.file_name().into_string().ok()).collect();
        names.sort();
        for name in names {
            if name.contains('\\') {
                continue;
            }
            let rel = if dir_rel.is_empty() { name.clone() } else { format!("{dir_rel}/{name}") };
            let md = match fs::symlink_metadata(self.abs(&rel)?) {
                Ok(m) => m,
                Err(e) if absent(&e) => continue,
                Err(e) => { large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; }
            };
            if online_only(&name, &md) {
                large.push(LargeFile::skipped(rel, "online-only"));
                continue;
            }
            if md.is_dir() {
                if self.ignores.ignored(&rel, true) {
                    continue;
                }
                entries.insert(rel.clone(), Entry::dir());
                self.walk(&rel, entries, large, seen)?;
            } else if md.is_file() {
                if self.ignores.ignored(&rel, false) {
                    continue;
                }
                if md.len() > self.max_file_bytes {
                    large.push(LargeFile { path: rel, size: md.len(), reason: None });
                    continue;
                }
                let h = match self.cached_hash(&rel, &md) {
                    Ok(h) => h,
                    Err(e) if absent(&e) => continue,
                    // Locked by another program (os error 32/33) or denied:
                    // skipped this round, retried on the next scan.
                    Err(e) => { large.push(LargeFile::skipped(rel, skip_reason(&e))); continue; }
                };
                entries.insert(rel.clone(), Entry::file(h, md.len(), is_exec(&md)));
                seen.insert(rel);
            } // symlinks and special files are not synced
        }
        Ok(())
    }

    #[cfg(not(unix))]
    fn guard(&self, rel: &str, expect: Option<&Entry>) -> Result<Option<Entry>> {
        let cur = self.entry_at(rel)?;
        if !same(cur.as_ref(), expect) {
            return Err(SyncError::new("STALE", rel));
        }
        Ok(cur)
    }

    #[cfg(not(unix))]
    pub fn read_file(&self, rel: &str) -> Result<Vec<u8>> {
        let abs = self.abs(rel)?;
        refuse_placeholder(&abs)?;
        Ok(fs::read(abs)?)
    }

    /// Writes `data` atomically (temp file + rename).
    #[cfg(not(unix))]
    pub fn write_file(&self, rel: &str, data: &[u8], exec: bool, expect: Option<&Entry>) -> Result<()> {
        let cur = self.guard(rel, expect)?;
        let abs = self.abs(rel)?;
        let parent = abs.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
        fs::create_dir_all(&parent)?;
        let was_dir = cur.as_ref().map(|c| c.is_dir()).unwrap_or(false);
        if was_dir {
            fs::remove_dir(&abs)?;
        }
        let base = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let rand = uuid::Uuid::new_v4().simple().to_string();
        let tmp = parent.join(format!(".{base}.{}.owsync-tmp", &rand[..8]));
        let result = (|| -> Result<()> {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(data)?;
            f.sync_all().ok();
            drop(f);
            set_mode(&tmp, exec)?;
            if !was_dir {
                self.guard(rel, expect)?; // re-check just before replacing
            }
            fs::rename(&tmp, &abs)?;
            Ok(())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        let md = fs::symlink_metadata(&abs)?;
        self.cache.lock().unwrap().insert(rel.to_string(), (md.len(), md.modified().ok(), sha256_hex(data)));
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn mkdir(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        let cur = self.guard(rel, expect)?;
        if cur.map(|c| c.is_file()).unwrap_or(false) {
            fs::remove_file(self.abs(rel)?)?;
        }
        fs::create_dir_all(self.abs(rel)?)?;
        Ok(())
    }

    /// Removes a file, or an EMPTY directory (never recursive).
    #[cfg(not(unix))]
    pub fn remove(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        let cur = match self.guard(rel, expect)? {
            Some(c) => c,
            None => return Ok(()),
        };
        let abs = self.abs(rel)?;
        let r = if cur.is_dir() { fs::remove_dir(&abs) } else { crate::ostrash::trash_file(&abs) };
        if let Err(e) = r {
            if e.kind() == ErrorKind::DirectoryNotEmpty || e.kind() == ErrorKind::AlreadyExists {
                return Err(SyncError::new("NOT_EMPTY", rel));
            }
            if e.kind() != ErrorKind::NotFound {
                return Err(e.into());
            }
        }
        self.cache.lock().unwrap().remove(rel);
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn rename(&self, from: &str, to: &str, expect: Option<&Entry>) -> Result<()> {
        self.guard(from, expect)?;
        if self.entry_at(to)?.is_some() {
            return Err(SyncError::new("EXISTS", to));
        }
        fs::rename(self.abs(from)?, self.abs(to)?)?;
        Ok(())
    }
}

/// Size of what a sync would send, for the "large folder" warning before the
/// first sync. Same ignore rules as the scanner; stops counting at `max_entries`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Estimate {
    pub files: u64,
    pub bytes: u64,
    /// Files over the per-file limit (not synced).
    pub large: u64,
    /// Counting stopped early (more than `max_entries` entries).
    pub capped: bool,
    /// 0.3.46: cloud-only placeholders (OneDrive Files On-Demand and others): not
    /// counted in files/bytes, never read, not synced.
    pub online: u64,
}

pub fn estimate(root: &Path, ignores: &Ignores, max_file_bytes: u64, max_entries: u64) -> Estimate {
    let mut e = Estimate::default();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    let mut seen = 0u64;
    while let Some((dir, rel)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for d in rd.flatten() {
            seen += 1;
            if seen > max_entries { e.capped = true; return e; }
            let Ok(name) = d.file_name().into_string() else { continue };
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(md) = fs::symlink_metadata(d.path()) else { continue };
            if online_only(&name, &md) { e.online += 1; continue; }
            if linked(&md) { continue; }
            if md.is_dir() {
                if !ignores.ignored(&r, true) { stack.push((d.path(), r)); }
            } else if md.is_file() && !ignores.ignored(&r, false) {
                if md.len() > max_file_bytes { e.large += 1; } else { e.files += 1; e.bytes += md.len(); }
            }
        }
    }
    e
}

#[cfg(test)]
mod estimate_tests {
    use super::*;
    #[test]
    fn estimate_respects_ignores_and_cap() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("node_modules/x")).unwrap();
        fs::write(d.path().join("node_modules/x/a.js"), vec![0u8; 1000]).unwrap();
        fs::create_dir(d.path().join("src")).unwrap();
        fs::write(d.path().join("src/a.rs"), b"12345").unwrap();
        fs::write(d.path().join("big.bin"), vec![0u8; 64]).unwrap();
        let ig = Ignores::defaults();
        let e = estimate(d.path(), &ig, 32, 1000);
        assert_eq!((e.files, e.bytes, e.large, e.capped), (1, 5, 1, false));
        assert!(estimate(d.path(), &ig, 32, 2).capped);
    }

    #[test]
    fn estimate_counts_cloud_only_files_apart_and_never_reads_them() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.txt"), b"12345").unwrap();
        fs::write(d.path().join("b.docx.owfake-cloud"), vec![0u8; 20]).unwrap();
        fs::write(d.path().join("c.xlsx.owfake-cloud"), vec![0u8; 20]).unwrap();
        let e = estimate(d.path(), &Ignores::defaults(), 1 << 20, 1000);
        assert_eq!((e.files, e.bytes, e.online), (1, 5, 2));
    }

    #[test]
    fn a_file_freed_up_to_the_cloud_after_the_scan_is_refused_at_read() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("x.pdf.owfake-cloud"), b"stub").unwrap();
        let l = LocalReplica::new(d.path(), Ignores::defaults(), 1 << 20);
        let err = l.read_file("x.pdf.owfake-cloud").unwrap_err();
        assert_eq!(err.code, "ONLINE_ONLY");
        let s = l.scan().unwrap();
        assert!(s.entries.is_empty());
        assert_eq!(s.large.iter().filter(|x| x.reason.as_deref() == Some("online-only")).count(), 1);
    }
}

/// Test fake (unit tests and the `fake-cloud` feature, used by the e2e build only): a
/// file named `*.owfake-cloud` acts as a cloud-only placeholder and `*.owfake-hang`
/// hangs on read (a placeholder whose download never finishes).
#[cfg(any(test, feature = "fake-cloud"))]
pub fn fake(name: &str) -> Option<&'static str> {
    if name.ends_with(".owfake-cloud") { Some("cloud") } else if name.ends_with(".owfake-hang") { Some("hang") } else { None }
}
#[cfg(not(any(test, feature = "fake-cloud")))]
#[inline]
pub fn fake(_name: &str) -> Option<&'static str> { None }

/// A placeholder known by its name alone (iCloud stub, or the test fake).
pub fn cloud_name(name: &str) -> bool {
    (name.starts_with('.') && name.ends_with(".icloud")) || fake(name) == Some("cloud")
}

/// Refuses to read a cloud-only placeholder (the read would start a download or
/// hang): checked again right before every read, not only at scan time, because
/// the cloud client can free a file up between the scan and the upload.
fn refuse_placeholder(abs: &Path) -> Result<()> {
    let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if cloud_name(&name) { return Err(SyncError::new("ONLINE_ONLY", "cloud-only file")); }
    if fake(&name) == Some("hang") { std::thread::sleep(std::time::Duration::from_secs(6)); }
    #[cfg(windows)]
    if let Ok(md) = fs::symlink_metadata(abs) { if online_only(&name, &md) { return Err(SyncError::new("ONLINE_ONLY", "cloud-only file")); } }
    Ok(())
}

/// Cloud placeholders that would download on read: Windows Files On-Demand
/// (OneDrive and others: RECALL_ON_DATA_ACCESS / RECALL_ON_OPEN / OFFLINE) and
/// macOS iCloud ".name.icloud" stubs. Skipped by default, never read.
#[allow(unused_variables)]
pub fn online_only(name: &str, md: &fs::Metadata) -> bool {
    if cloud_name(name) { return true; }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const OFFLINE: u32 = 0x0000_1000;
        const RECALL_ON_OPEN: u32 = 0x0004_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
        if md.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0 { return true; }
    }
    false
}
