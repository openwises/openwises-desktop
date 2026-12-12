//! FolderSync: one local folder <-> one cloud folder, near real time.
//! Local changes: a recursive watcher + debounce. Cloud changes: the agent's
//! watch notifications. A full rescan also runs every `rescan` as a safety
//! net. While offline, local edits simply accumulate; on reconnect the
//! three-way plan against the saved base catches both sides up.

use crate::error::{Result, SyncError};
use crate::ignore::{Ignores, DEFAULT_IGNORES, DEFAULT_MAX_FILE_BYTES};
use crate::local::{sha256_hex, LocalReplica, ScanResult};
use crate::now_ms;
use crate::reconcile::{plan, same, Conflict, Entry, LargeFile, Op, Side};
use crate::remote::{RemoteReplica, Transport};
use chrono::{Datelike, NaiveDateTime, Timelike};
use notify::Watcher;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// A side that suddenly lost all files while at least this many were synced pauses.
pub const MASS_DELETE_MIN: usize = 20;

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

#[derive(Clone, Debug)]
pub struct SyncOptions {
    pub local_root: PathBuf,
    /// Cloud folder: "~/x", absolute, or relative to the home directory.
    pub remote_root: String,
    /// JSON file for the saved base (outside the synced folder).
    pub state_path: PathBuf,
    pub ignore: Vec<String>,
    pub max_file_bytes: u64,
    pub debounce: Duration,
    pub rescan: Duration,
    pub remote_watch_sec: f64,
    pub backoff: Vec<Duration>,
    /// Per-request timeout for the cloud agent.
    pub timeout: Duration,
    /// 0.3.46: one file may take at most this long plus 1 s per 64 KiB; a file over it is
    /// skipped (and logged) and the rest of the pass goes on.
    pub file_timeout: Duration,
    /// End-to-end encryption of this folder's cloud copy (crypt.rs).
    pub crypt: Option<crate::crypt::FolderCrypt>,
    /// 0.3.65: the wrapped folder key (crypt::WrappedKey JSON) this computer keeps in the cloud
    /// root (crypt::RECOVERY_FILE). None: leave the cloud copy as it is, unless `recovery_off`.
    pub recovery: Option<String>,
    /// 0.3.65: encryption was turned off on this computer: remove this wrapped key from the cloud
    /// (only while the cloud copy is still exactly this one).
    pub recovery_off: Option<String>,
}

impl SyncOptions {
    pub fn new(local_root: impl Into<PathBuf>, remote_root: impl Into<String>, state_path: impl Into<PathBuf>) -> Self {
        SyncOptions {
            local_root: local_root.into(),
            remote_root: remote_root.into(),
            state_path: state_path.into(),
            ignore: DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            debounce: Duration::from_millis(400),
            rescan: Duration::from_secs(30),
            remote_watch_sec: 1.0,
            backoff: [1, 2, 5, 10, 30].iter().map(|s| Duration::from_secs(*s)).collect(),
            timeout: Duration::from_secs(60),
            file_timeout: Duration::from_secs(120),
            crypt: None,
            recovery: None,
            recovery_off: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub t: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<u64>,
}

fn brief(e: &Entry) -> Brief {
    Brief { t: e.t.clone(), s: e.s }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictView {
    pub path: String,
    pub local: Brief,
    pub remote: Brief,
    /// "both-modified" | "type"
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedItem {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<Vec<FailedItem>>,
}

impl ErrorInfo {
    pub fn new(code: &str, message: &str) -> Self {
        ErrorInfo { code: code.into(), message: message.into(), failed: None }
    }
}

/// 0.3.39: local sync rounds since start, all folders (diagnostics and the no-storm gate).
pub static LOCAL_ROUNDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn local_rounds() -> u64 { LOCAL_ROUNDS.load(Ordering::Relaxed) }

/// Same shape as the JS status (camelCase).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// stopped | connecting | syncing | synced | conflict | offline | error
    pub state: String,
    pub last_synced_at: Option<i64>,
    pub conflicts: Vec<ConflictView>,
    pub large: Vec<LargeFile>,
    pub error: Option<ErrorInfo>,
    pub local_root: String,
    pub remote_root: String,
    /// Files done / to do in the running sync pass (absent when idle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

impl Status {
    pub fn new(state: &str) -> Self {
        Status { state: state.into(), last_synced_at: None, conflicts: vec![], large: vec![], error: None, local_root: String::new(), remote_root: String::new(), progress: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Keep local, replace cloud.
    Local,
    /// Keep cloud, replace local.
    Cloud,
    /// Rename the cloud version to "name (cloud <time>).ext"; both end up on both sides.
    Both,
}

impl std::str::FromStr for Choice {
    type Err = SyncError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "local" => Ok(Choice::Local),
            "cloud" => Ok(Choice::Cloud),
            "both" => Ok(Choice::Both),
            other => Err(SyncError::new("BAD_CHOICE", other)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveOutcome {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// "notes.md" -> "notes (cloud 2026-11-11 1530).md"
pub fn conflict_copy_name(rel: &str, date: NaiveDateTime, taken: impl Fn(&str) -> bool) -> String {
    let (dir, base) = match rel.rfind('/') {
        Some(i) => (&rel[..=i], &rel[i + 1..]),
        None => ("", rel),
    };
    let (stem, ext) = match base.rfind('.') {
        Some(d) if d > 0 => (&base[..d], &base[d..]),
        _ => (base, ""),
    };
    let stamp = format!("{:04}-{:02}-{:02} {:02}{:02}", date.year(), date.month(), date.day(), date.hour(), date.minute());
    let mut i = 1;
    loop {
        let n = if i > 1 { format!(" {i}") } else { String::new() };
        let name = format!("{dir}{stem} (cloud {stamp}{n}){ext}");
        if !taken(&name) {
            return name;
        }
        i += 1;
    }
}

struct Work {
    base: HashMap<String, Entry>,
    conflicts: HashMap<String, Conflict>,
    /// Sealed cloud copies: cipher hash -> (plain hash, plain size).
    enc: HashMap<String, (String, u64)>,
    /// The cloud entries as scanned (cipher hashes), for `expect` on writes.
    raw: HashMap<String, Entry>,
    /// 0.3.46: files that timed out or broke the connection: path -> (hash then, times).
    /// They go last next pass; after two, they are skipped until they change.
    slow: HashMap<String, (Option<String>, u32)>,
}

impl Work {
    /// A cloud entry in plain terms (sealed copies get their plain hash and size).
    fn plain(&self, e: &Entry) -> Entry {
        match e.h.as_ref().and_then(|h| self.enc.get(h)) {
            Some((h, s)) if e.is_file() => Entry { t: e.t.clone(), h: Some(h.clone()), s: Some(*s), x: e.x },
            _ => e.clone(),
        }
    }
    fn sealed(&self, e: &Entry) -> bool { e.is_file() && e.h.as_ref().is_some_and(|h| self.enc.contains_key(h)) }
}

struct Inner {
    o: SyncOptions,
    transport: Transport,
    local: LocalReplica,
    remote: Mutex<Option<Arc<RemoteReplica>>>,
    work: tokio::sync::Mutex<Work>,
    status: watch::Sender<Status>,
    stopped: AtomicBool,
    dirty: AtomicBool,
    attempt: AtomicUsize,
    kick_gen: AtomicU64,
    /// 0.3.38: when the last sync round ended (local events wait for a 2 s gap after it).
    last_round: Mutex<Option<std::time::Instant>>,
    rescan: Mutex<Option<JoinHandle<()>>>,
    reconnect: Mutex<Option<JoinHandle<()>>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// 0.3.65: the wrapped key last seen in the cloud: None = not read yet, Some(None) = none there.
    cloud_recovery: Mutex<Option<Option<String>>>,
}

/// One sync pair. Cheap to clone.
#[derive(Clone)]
pub struct FolderSync(Arc<Inner>);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| SyncError::new("IO", e.to_string()))?
}

impl FolderSync {
    /// Creates the pair without starting it (see `run`).
    pub fn new(mut o: SyncOptions, transport: Transport) -> Self {
        // The project's own .gitignore applies to both sides (read when the pair starts).
        o.ignore = crate::ignore::project_ignores(&o.local_root, &o.ignore);
        let local = LocalReplica::new(&o.local_root, Ignores::compile(&o.ignore), o.max_file_bytes);
        let mut st = Status::new("stopped");
        st.local_root = local.root_string();
        st.remote_root = o.remote_root.clone();
        let (tx, _rx) = watch::channel(st);
        FolderSync(Arc::new(Inner {
            o,
            transport,
            local,
            remote: Mutex::new(None),
            work: tokio::sync::Mutex::new(Work { base: HashMap::new(), conflicts: HashMap::new(), enc: HashMap::new(), raw: HashMap::new(), slow: HashMap::new() }),
            status: tx,
            stopped: AtomicBool::new(true),
            dirty: AtomicBool::new(false),
            attempt: AtomicUsize::new(0),
            kick_gen: AtomicU64::new(0),
            last_round: Mutex::new(None),
            rescan: Mutex::new(None),
            reconnect: Mutex::new(None),
            watcher: Mutex::new(None),
            cloud_recovery: Mutex::new(None),
        }))
    }

    /// Creates and starts the pair (returns after the first connection attempt).
    pub async fn start(o: SyncOptions, transport: Transport) -> Result<FolderSync> {
        let s = FolderSync::new(o, transport);
        s.run().await?;
        Ok(s)
    }

    /// Loads the saved base, starts watching and connects.
    pub async fn run(&self) -> Result<()> {
        let inner = &self.0;
        if !inner.stopped.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        inner.load_base().await?;
        inner.start_watch();
        let weak = Arc::downgrade(inner);
        let every = inner.o.rescan;
        *inner.rescan.lock().unwrap() = Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                match weak.upgrade() {
                    Some(i) => i.kick(Duration::ZERO),
                    None => return,
                }
            }
        }));
        inner.clone().connect().await;
        Ok(())
    }

    pub async fn stop(&self) {
        let inner = &self.0;
        inner.stopped.store(true, Ordering::SeqCst);
        inner.kick_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(h) = inner.rescan.lock().unwrap().take() {
            h.abort();
        }
        if let Some(h) = inner.reconnect.lock().unwrap().take() {
            h.abort();
        }
        inner.watcher.lock().unwrap().take();
        let remote = inner.remote.lock().unwrap().take();
        if let Some(r) = remote {
            r.set_on_close(None);
            r.set_on_change(None);
            r.close();
        }
        let _idle = inner.work.lock().await;
        inner.update(|s| {
            s.state = "stopped".into();
            s.error = None;
        });
    }

    pub fn status(&self) -> Status {
        self.0.status.borrow().clone()
    }

    /// 0.3.65: the wrapped folder key in the cloud (None = not read yet; Some(None) = none there).
    pub fn cloud_recovery(&self) -> Option<Option<String>> { self.0.cloud_recovery.lock().unwrap().clone() }

    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.0.status.subscribe()
    }

    /// Runs cycles until nothing is left; returns when idle.
    pub async fn sync_now(&self) {
        // 0.3.46: 立即同步 also retries files skipped after two stalls.
        self.0.work.lock().await.slow.clear();
        self.0.clone().sync_now().await
    }

    /// Retries now (e.g. after the user fixed SSH settings).
    pub async fn reconnect(&self) {
        let inner = &self.0;
        if inner.stopped.load(Ordering::SeqCst) || inner.remote.lock().unwrap().is_some() {
            return;
        }
        if let Some(h) = inner.reconnect.lock().unwrap().take() {
            h.abort();
        }
        inner.clone().connect().await
    }

    /// Never acts if either side changed since the conflict was shown (STALE).
    pub async fn resolve(&self, rel: &str, choice: Choice) -> Result<ResolveOutcome> {
        let inner = self.0.clone();
        let remote = inner.remote.lock().unwrap().clone().ok_or_else(|| SyncError::new("OFFLINE", "not connected"))?;
        let mut work = inner.work.lock().await;
        let Some(shown) = work.conflicts.get(rel).cloned() else {
            drop(work);
            inner.clone().sync_now().await;
            return Ok(ResolveOutcome { ok: true, already: true, message: None });
        };
        let local = inner.local.clone();
        let rel_s = rel.to_string();
        let l = blocking(move || local.entry_at(&rel_s)).await?;
        let raw = remote.entry_at(rel).await?;
        let r = raw.as_ref().map(|e| work.plain(e));
        if let Some(e) = &raw { work.raw.insert(rel.to_string(), e.clone()); }
        if !same(l.as_ref(), Some(&shown.local)) || !same(r.as_ref(), Some(&shown.remote)) {
            drop(work);
            inner.kick(Duration::ZERO);
            return Err(SyncError::new("STALE", "changed since the conflict was shown"));
        }
        match choice {
            Choice::Both => {
                let scan = remote.scan().await?;
                let now = chrono::Local::now().naive_local();
                let copy = conflict_copy_name(rel, now, |n| scan.entries.contains_key(n) || scan.large.iter().any(|x| x.path == n));
                remote.rename(rel, &copy, raw.as_ref()).await?;
            }
            Choice::Local | Choice::Cloud => {
                let overwritten = if choice == Choice::Local { r.clone() } else { l.clone() };
                if overwritten.as_ref().map(|e| e.is_dir()).unwrap_or(false) {
                    return Err(SyncError::new("USE_KEEP_BOTH", "a folder cannot be replaced; keep both instead"));
                }
                let src = if choice == Choice::Local { l.clone() } else { r.clone() };
                let op = Op { to: if choice == Choice::Local { Side::Remote } else { Side::Local }, path: rel.to_string(), src, expect: overwritten };
                inner.apply(&op, &remote, &mut work).await?;
                inner.save_base(&work).await?;
            }
        }
        drop(work);
        inner.clone().sync_now().await;
        Ok(ResolveOutcome { ok: true, already: false, message: None })
    }
}

impl Inner {
    fn update(&self, f: impl FnOnce(&mut Status)) {
        self.status.send_if_modified(|s| {
            let before = s.clone();
            f(s);
            *s != before
        });
    }

    /// A plain state change; clears the error except for offline/error.
    fn set_state(&self, state: &str) {
        self.update(|s| {
            s.state = state.into();
            if state != "offline" && state != "error" {
                s.error = None;
            }
        });
    }

    fn start_watch(self: &Arc<Self>) {
        let weak: Weak<Inner> = Arc::downgrade(self);
        let handle = tokio::runtime::Handle::current();
        // 0.3.39: events only inside ignored entries (.git/objects during a git fetch,
        // Syncthing temp files, node_modules…) never start a walk: no re-scan storm of a big tree.
        let ig = crate::ignore::Ignores::compile(&self.o.ignore);
        let root = self.local.root.clone();
        let w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if !ev.paths.is_empty() && ev.paths.iter().all(|p| p.to_string_lossy().ends_with(".owsync-tmp")) {
                return;
            }
            if !ev.paths.is_empty() && ev.paths.iter().all(|p| p.strip_prefix(&root).ok().map(|r| ig.covers(&r.to_string_lossy().replace('\\', "/"))).unwrap_or(false)) {
                return;
            }
            // 0.3.38 (Windows CPU): reads and attribute-only changes (antivirus scans, cloud-file
            // pinning, our own hashing) are not content changes: no re-walk for them.
            if !wants_walk(&ev.kind) {
                return;
            }
            if let Some(inner) = weak.upgrade() {
                let _g = handle.enter();
                // 0.3.38 (Windows CPU): our own writes, antivirus and cloud-file attribute changes all
                // arrive as events; local rounds keep a 2 s gap after the last one (no walk storms).
                let since = inner.last_round.lock().unwrap().map(|t| t.elapsed()).unwrap_or(Duration::from_secs(60));
                let d = inner.o.debounce.max(Duration::from_secs(2).saturating_sub(since));
                inner.kick(d);
            }
        });
        if let Ok(mut w) = w {
            if w.watch(&self.local.root, notify::RecursiveMode::Recursive).is_ok() {
                *self.watcher.lock().unwrap() = Some(w);
            }
        }
    }

    fn kick(self: &Arc<Self>, delay: Duration) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        crate::KICKS.fetch_add(1, Ordering::Relaxed);
        let gen = self.kick_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if me.kick_gen.load(Ordering::SeqCst) == gen && !me.stopped.load(Ordering::SeqCst) {
                me.sync_now().await;
            }
        });
    }

    fn connect(self: Arc<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            self.set_state("connecting");
            let r = match RemoteReplica::connect(&self.transport, &self.o.remote_root, &self.o.ignore, self.o.max_file_bytes, self.o.timeout).await {
                Ok(r) => r,
                Err(e) => return self.offline(e),
            };
            if self.stopped.load(Ordering::SeqCst) {
                r.close();
                return;
            }
            let weak = Arc::downgrade(&self);
            let rw = Arc::downgrade(&r);
            r.set_on_close(Some(Box::new(move |err| {
                let Some(inner) = weak.upgrade() else { return };
                let current = {
                    let mut cur = inner.remote.lock().unwrap();
                    let is = cur.as_ref().map(|c| Weak::ptr_eq(&Arc::downgrade(c), &rw)).unwrap_or(false);
                    if is {
                        *cur = None;
                    }
                    is
                };
                if current {
                    inner.offline(err);
                }
            })));
            let weak = Arc::downgrade(&self);
            let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    let d = inner.o.debounce;
                    inner.kick(d);
                }
            });
            if let Err(e) = r.watch(on_change, self.o.remote_watch_sec).await {
                r.set_on_close(None);
                r.close();
                return self.offline(e);
            }
            *self.remote.lock().unwrap() = Some(r.clone());
            if r.is_closed() {
                // Closed between the watch reply and now: the close callback saw no current remote.
                self.remote.lock().unwrap().take();
                return self.offline(SyncError::new("OFFLINE", "connection closed"));
            }
            self.attempt.store(0, Ordering::SeqCst);
            self.kick(Duration::ZERO);
        })
    }

    fn offline(self: &Arc<Self>, err: SyncError) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        // Authentication and host-key problems need the user; keep retrying slowly anyway.
        self.update(|s| {
            s.state = "offline".into();
            s.error = Some(ErrorInfo::new(&err.code, &err.message));
        });
        let n = self.attempt.fetch_add(1, Ordering::SeqCst);
        let wait = self.o.backoff.get(n.min(self.o.backoff.len().saturating_sub(1))).copied().unwrap_or(Duration::from_secs(5));
        let me = self.clone();
        let h = tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            me.connect().await;
        });
        if let Some(old) = self.reconnect.lock().unwrap().replace(h) {
            old.abort();
        }
    }

    fn sync_now(self: Arc<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            self.dirty.store(true, Ordering::SeqCst);
            let mut work = self.work.lock().await;
            let mut rounds = 0;
            while self.dirty.swap(false, Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst) {
                self.cycle(&mut work).await;
                rounds += 1;
                if rounds >= 5 {
                    break;
                }
            }
            drop(work);
            *self.last_round.lock().unwrap() = Some(std::time::Instant::now());
            LOCAL_ROUNDS.fetch_add(1, Ordering::Relaxed);
            if self.dirty.load(Ordering::SeqCst) {
                let d = self.o.debounce;
                self.kick(d);
            }
        })
    }

    async fn cycle(self: &Arc<Self>, work: &mut Work) {
        let Some(remote) = self.remote.lock().unwrap().clone() else { return };
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        if let Err(e) = self.cycle_inner(work, &remote).await {
            if e.is("OFFLINE") || e.is("TIMEOUT") {
                return; // the close callback handles it
            }
            self.update(|s| {
                s.state = "error".into();
                s.progress = None;
                s.error = Some(ErrorInfo::new(&e.code, &e.message));
            });
        }
    }

    async fn cycle_inner(self: &Arc<Self>, work: &mut Work, remote: &Arc<RemoteReplica>) -> Result<()> {
        if !self.local.exists() {
            return Err(SyncError::new("LOCAL_MISSING", self.local.root_string()));
        }
        self.sync_recovery(remote).await?;
        let local = self.local.clone();
        let (l, r) = tokio::join!(blocking(move || local.scan()), remote.scan());
        let mut l: ScanResult = l?;
        let mut r = r?;
        self.translate(work, remote, &mut l, &mut r).await?;
        self.mass_delete_guard(&work.base, &l.entries, "LOCAL_EMPTIED")?;
        self.mass_delete_guard(&work.base, &r.entries, "CLOUD_EMPTIED")?;
        let skip: HashSet<String> = l.large.iter().chain(r.large.iter()).map(|x| x.path.clone()).collect();
        let mut p = plan(&work.base, &l.entries, &r.entries, &skip);
        // Encryption switched on/off (or its globs changed): re-upload unchanged
        // files so the cloud copy matches the policy (sealing needs the key).
        if self.o.crypt.is_some() || !work.enc.is_empty() {
            let crypt = self.o.crypt.as_ref();
            let busy: HashSet<String> = p.ops.iter().map(|o| o.path.clone()).chain(p.conflicts.iter().map(|c| c.path.clone())).collect();
            let mut keys: Vec<&String> = l.entries.keys().collect();
            keys.sort();
            for k in keys {
                let le = &l.entries[k];
                if !le.is_file() || busy.contains(k) || skip.contains(k) { continue; }
                let (Some(re), Some(raw)) = (r.entries.get(k), work.raw.get(k)) else { continue };
                if !same(Some(le), Some(re)) { continue; }
                let want = crypt.is_some_and(|c| c.applies(k));
                if want && !crypt.is_some_and(|c| c.has_key()) { continue; }
                if want != work.sealed(raw) {
                    p.ops.push(Op { to: Side::Remote, path: k.clone(), src: Some(le.clone()), expect: Some(re.clone()) });
                }
            }
        }
        // Results first, then what the agent most likely needs (0.3.19).
        let root = self.local.root.clone();
        let day_ago = std::time::SystemTime::now() - Duration::from_secs(86_400);
        p.ops = crate::reconcile::prioritize(std::mem::take(&mut p.ops), |rel| std::fs::metadata(root.join(rel)).and_then(|m| m.modified()).map(|t| t > day_ago).unwrap_or(false));
        // 0.3.46: a file that stalled a pass before goes last; after two stalls it waits until it changes.
        let mut stalled: Vec<LargeFile> = Vec::new();
        work.slow.retain(|k, (h, _)| l.entries.get(k).map(|e| e.h.clone()) == Some(h.clone()) || r.entries.get(k).map(|e| e.h.clone()) == Some(h.clone()));
        let (later, mut now_ops): (Vec<Op>, Vec<Op>) = std::mem::take(&mut p.ops).into_iter().partition(|o| work.slow.contains_key(&o.path));
        for o in later {
            if work.slow[&o.path].1 >= 2 { stalled.push(LargeFile::skipped(o.path.clone(), "stalled")); } else { now_ops.push(o); }
        }
        p.ops = now_ops;
        let total = p.ops.len() as u64;
        if total > 0 {
            self.update(|s| { s.state = "syncing".into(); s.progress = Some(Progress { done: 0, total }); });
        }
        let mut failed: Vec<FailedItem> = Vec::new();
        let mut large: Vec<LargeFile> = stalled;
        let mut shown = std::time::Instant::now();
        let mut saved = std::time::Instant::now();
        for (i, op) in p.ops.iter().enumerate() {
            let done = i as u64;
            // 0.3.46: progress per file (at most 4 updates a second), so 「已上传 120/720」 moves.
            if done > 0 && shown.elapsed() >= Duration::from_millis(250) {
                shown = std::time::Instant::now();
                self.update(|s| s.progress = Some(Progress { done, total }));
            }
            let current = self.remote.lock().unwrap().as_ref().map(|c| Arc::ptr_eq(c, remote)).unwrap_or(false);
            if self.stopped.load(Ordering::SeqCst) || !current {
                break;
            }
            let size = op.src.as_ref().and_then(|e| e.s).unwrap_or(0);
            let limit = self.o.file_timeout + Duration::from_secs(size / (64 * 1024));
            let res = match tokio::time::timeout(limit, self.apply(op, remote, work)).await {
                Ok(r) => r,
                Err(_) => Err(SyncError::new("FILE_TIMEOUT", &op.path)),
            };
            match res {
                Ok(()) => {
                    // 0.3.46: progress is kept per file (at most one save a second), never only per pass.
                    if saved.elapsed() >= Duration::from_secs(1) { saved = std::time::Instant::now(); let _ = self.save_base(work).await; }
                }
                Err(e) => {
                    crate::log_file_error(&e.code, &op.path);
                    match e.code.as_str() {
                        "STALE" => self.dirty.store(true, Ordering::SeqCst),
                        "NOT_EMPTY" => {} // the other side gained files: the folder stays
                        "NO_KEY" | "BAD_KEY" => large.push(LargeFile::skipped(op.path.clone(), if e.code == "NO_KEY" { "no-key" } else { "bad-key" })),
                        "ONLINE_ONLY" => large.push(LargeFile::skipped(op.path.clone(), "online-only")),
                        "OFFLINE" | "TIMEOUT" | "FILE_TIMEOUT" => {
                            let h = op.src.as_ref().and_then(|e| e.h.clone());
                            let n = work.slow.get(&op.path).map(|x| x.1).unwrap_or(0) + 1;
                            work.slow.insert(op.path.clone(), (h, n));
                            if e.code != "FILE_TIMEOUT" {
                                // The connection is gone: keep what is done; the reconnect resumes after it.
                                let _ = self.save_base(work).await;
                                return Err(e);
                            }
                            failed.push(FailedItem { path: op.path.clone(), code: e.code.clone(), message: e.message.clone() });
                        }
                        _ => failed.push(FailedItem { path: op.path.clone(), code: e.code.clone(), message: e.message.clone() }),
                    }
                }
            }
        }
        work.conflicts = p.conflicts.iter().map(|c| (c.path.clone(), c.clone())).collect();
        for x in l.large.iter().chain(r.large.iter()) {
            match large.iter_mut().find(|y| y.path == x.path) {
                Some(y) => *y = x.clone(),
                None => large.push(x.clone()),
            }
        }
        let conflicts: Vec<ConflictView> = p
            .conflicts
            .iter()
            .map(|c| ConflictView { path: c.path.clone(), local: brief(&c.local), remote: brief(&c.remote), kind: if c.local.t == c.remote.t { "both-modified".into() } else { "type".into() } })
            .collect();
        let now = now_ms();
        self.update(|s| {
            s.state = if conflicts.is_empty() { "synced".into() } else { "conflict".into() };
            if failed.is_empty() {
                s.last_synced_at = Some(now);
            }
            s.conflicts = conflicts;
            s.large = large;
            s.progress = None;
            s.error = if failed.is_empty() {
                None
            } else {
                Some(ErrorInfo { code: "PARTIAL".into(), message: failed[0].path.clone(), failed: Some(failed) })
            };
        });
        self.save_base(work).await
    }

    /// 0.3.65: keeps the wrapped folder key next to the cloud copy. A cloud folder that has one
    /// while this computer knows nothing of its encryption is LOCKED: nothing is synced (sealed
    /// files would otherwise arrive as ciphertext) until the key is restored with the recovery code.
    async fn sync_recovery(&self, remote: &Arc<RemoteReplica>) -> Result<()> {
        use crate::crypt::RECOVERY_FILE as F;
        let cur = remote.entry_at(F).await?.filter(|e| e.is_file());
        let cur_h = cur.as_ref().and_then(|e| e.h.clone());
        let keyed = self.o.crypt.as_ref().is_some_and(|c| c.has_key());
        if let Some(mine) = self.o.recovery.as_ref().filter(|_| keyed) {
            if cur_h.as_deref() != Some(crate::local::sha256_hex(mine.as_bytes()).as_str()) {
                remote.write_file(F, mine.as_bytes(), false, cur.as_ref()).await?;
            }
            *self.cloud_recovery.lock().unwrap() = Some(Some(mine.clone()));
            return Ok(());
        }
        if let Some(old) = self.o.recovery_off.as_ref().filter(|_| keyed) {
            if cur_h.as_deref() == Some(crate::local::sha256_hex(old.as_bytes()).as_str()) {
                remote.remove(F, cur.as_ref()).await?;
                *self.cloud_recovery.lock().unwrap() = Some(None);
                return Ok(());
            }
        }
        let known = self.cloud_recovery.lock().unwrap().clone();
        let text = match (&cur_h, known) {
            (None, _) => None,
            (Some(h), Some(Some(t))) if *h == crate::local::sha256_hex(t.as_bytes()) => Some(t),
            (Some(_), _) => Some(String::from_utf8_lossy(&remote.read_file(F).await?).into_owned()),
        };
        let locked = text.is_some() && self.o.crypt.is_none();
        *self.cloud_recovery.lock().unwrap() = Some(text);
        if locked { return Err(SyncError::new("LOCKED", "this folder is encrypted; enter the recovery code")); }
        Ok(())
    }

    fn mass_delete_guard(&self, base: &HashMap<String, Entry>, entries: &HashMap<String, Entry>, code: &str) -> Result<()> {
        let files = base.values().filter(|e| e.is_file()).count();
        if files >= MASS_DELETE_MIN && entries.is_empty() {
            return Err(SyncError::new(code, "folder became empty"));
        }
        Ok(())
    }

    /// Cloud entries in plain terms. With encryption on, a changed cloud file that is
    /// not known yet is read once to learn its plain hash (or skipped without a key);
    /// local files under the policy are never uploaded in clear without the key.
    async fn translate(&self, work: &mut Work, remote: &Arc<RemoteReplica>, l: &mut ScanResult, r: &mut crate::remote::RemoteScan) -> Result<()> {
        work.raw = r.entries.clone();
        let crypt = self.o.crypt.clone();
        let mut skipped: Vec<LargeFile> = Vec::new();
        let paths: Vec<String> = r.entries.keys().cloned().collect();
        for k in paths {
            let e = r.entries[&k].clone();
            if !e.is_file() { continue; }
            if work.sealed(&e) { r.entries.insert(k.clone(), work.plain(&e)); continue; }
            let Some(c) = crypt.as_ref() else { continue };
            // Unchanged since the last sync and stored in clear: nothing to learn.
            if work.base.get(&k).is_some_and(|b| b.h == e.h) { continue; }
            let data = remote.read_file(&k).await?;
            if !crate::crypt::is_sealed(&data) { continue; }
            match c.open(&data) {
                Ok(plain) => {
                    work.enc.insert(sha256_hex(&data), (sha256_hex(&plain), plain.len() as u64));
                    r.entries.insert(k.clone(), work.plain(&e));
                }
                Err(err) => {
                    r.entries.remove(&k);
                    skipped.push(LargeFile::skipped(k.clone(), if err.is("NO_KEY") { "no-key" } else { "bad-key" }));
                }
            }
        }
        if let Some(c) = crypt.as_ref().filter(|c| !c.has_key()) {
            let keys: Vec<String> = l.entries.iter().filter(|(k, e)| e.is_file() && c.applies(k)).map(|(k, _)| k.clone()).collect();
            for k in keys { l.entries.remove(&k); r.entries.remove(&k); skipped.push(LargeFile::skipped(k, "no-key")); }
        }
        r.large.extend(skipped);
        Ok(())
    }

    async fn apply(&self, op: &Op, remote: &Arc<RemoteReplica>, work: &mut Work) -> Result<()> {
        let path = op.path.clone();
        // The cloud side checks `expect` against what it holds (sealed bytes).
        let expect = match op.to {
            Side::Remote => op.expect.as_ref().map(|e| work.raw.get(&path).filter(|raw| work.plain(raw) == *e || same(Some(&work.plain(raw)), Some(e))).cloned().unwrap_or_else(|| e.clone())),
            Side::Local => op.expect.clone(),
        };
        let Some(src) = op.src.clone() else {
            match op.to {
                Side::Remote => remote.remove(&path, expect.as_ref()).await?,
                Side::Local => {
                    let local = self.local.clone();
                    let p = path.clone();
                    blocking(move || local.remove(&p, expect.as_ref())).await?
                }
            }
            work.base.remove(&path);
            return Ok(());
        };
        if src.is_dir() {
            match op.to {
                Side::Remote => remote.mkdir(&path, expect.as_ref()).await?,
                Side::Local => {
                    let local = self.local.clone();
                    let p = path.clone();
                    blocking(move || local.mkdir(&p, expect.as_ref())).await?
                }
            }
            work.base.insert(path, Entry::dir());
            return Ok(());
        }
        let data = match op.to {
            Side::Remote => {
                let local = self.local.clone();
                let p = path.clone();
                blocking(move || local.read_file(&p)).await?
            }
            Side::Local => {
                let d = remote.read_file(&path).await?;
                match (&self.o.crypt, crate::crypt::is_sealed(&d)) {
                    (Some(c), true) => {
                        let plain = c.open(&d)?;
                        work.enc.insert(sha256_hex(&d), (sha256_hex(&plain), plain.len() as u64));
                        plain
                    }
                    (None, true) => return Err(SyncError::new("NO_KEY", &path)),
                    _ => d,
                }
            }
        };
        if Some(sha256_hex(&data)) != src.h {
            return Err(SyncError::new("STALE", &path));
        }
        let exec = src.exec();
        match op.to {
            Side::Remote => {
                match self.o.crypt.as_ref().filter(|c| c.applies(&path)) {
                    Some(c) => {
                        let sealed = c.seal(&data)?;
                        let h = sha256_hex(&sealed);
                        remote.write_file(&path, &sealed, exec, expect.as_ref()).await?;
                        work.enc.insert(h.clone(), (src.h.clone().unwrap_or_default(), data.len() as u64));
                        work.raw.insert(path.clone(), Entry::file(h, sealed.len() as u64, exec));
                    }
                    None => {
                        remote.write_file(&path, &data, exec, expect.as_ref()).await?;
                        work.raw.insert(path.clone(), src.clone());
                    }
                }
            }
            Side::Local => {
                let local = self.local.clone();
                let p = path.clone();
                blocking(move || local.write_file(&p, &data, exec, expect.as_ref())).await?
            }
        }
        work.base.insert(path, src);
        Ok(())
    }

    async fn load_base(&self) -> Result<()> {
        let text = match tokio::fs::read_to_string(&self.o.state_path).await {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let Ok(saved) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
        if saved.get("v").and_then(Value::as_i64) == Some(1)
            && saved.get("localRoot").and_then(Value::as_str) == Some(self.local.root_string().as_str())
            && saved.get("remoteRoot").and_then(Value::as_str) == Some(self.o.remote_root.as_str())
        {
            let base: HashMap<String, Entry> = saved.get("base").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
            let enc: HashMap<String, (String, u64)> = saved.get("enc").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
            let mut w = self.work.lock().await;
            w.base = base;
            w.enc = enc;
            let last = saved.get("lastSyncedAt").and_then(Value::as_i64);
            self.update(|s| s.last_synced_at = last);
        }
        Ok(())
    }

    async fn save_base(&self, work: &Work) -> Result<()> {
        let base = &work.base;
        let plain: HashSet<&String> = base.values().filter_map(|e| e.h.as_ref()).collect();
        let enc: HashMap<&String, &(String, u64)> = work.enc.iter().filter(|(_, v)| plain.contains(&v.0)).collect();
        let path = self.o.state_path.clone();
        let body = json!({
            "v": 1,
            "localRoot": self.local.root_string(),
            "remoteRoot": self.o.remote_root,
            "lastSyncedAt": self.status.borrow().last_synced_at,
            "base": base,
            "enc": enc,
        });
        blocking(move || write_private(&path, body.to_string().as_bytes())).await
    }
}

/// Atomic write of a private (0600) file.
pub(crate) fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let rand = uuid::Uuid::new_v4().simple().to_string();
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.to_string_lossy(), &rand[..8]));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let r = (|| -> std::io::Result<()> {
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(r?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn conflict_copy_names() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 11).unwrap().and_hms_opt(15, 30, 0).unwrap();
        assert_eq!(conflict_copy_name("a/notes.md", d, |_| false), "a/notes (cloud 2026-11-11 1530).md");
        assert_eq!(conflict_copy_name("Makefile", d, |_| false), "Makefile (cloud 2026-11-11 1530)");
        assert_eq!(conflict_copy_name("x.txt", d, |n| n == "x (cloud 2026-11-11 1530).txt"), "x (cloud 2026-11-11 1530 2).txt");
        assert_eq!(conflict_copy_name(".env", d, |_| false), ".env (cloud 2026-11-11 1530)");
    }

    #[test]
    fn choice_parse() {
        assert_eq!("both".parse::<Choice>().unwrap(), Choice::Both);
        assert_eq!("x".parse::<Choice>().unwrap_err().code, "BAD_CHOICE");
    }
}

/// 0.3.38: only events that can change content start a sync round.
fn wants_walk(kind: &notify::EventKind) -> bool {
    use notify::event::{EventKind, ModifyKind};
    !matches!(kind, EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)))
}

#[cfg(test)]
mod walk_filter_tests {
    #[test]
    fn reads_and_attributes_do_not_walk() {
        use notify::event::{AccessKind, DataChange, EventKind, MetadataKind, ModifyKind, CreateKind};
        assert!(!super::wants_walk(&EventKind::Access(AccessKind::Any)));
        assert!(!super::wants_walk(&EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any))));
        assert!(super::wants_walk(&EventKind::Modify(ModifyKind::Data(DataChange::Any))));
        assert!(super::wants_walk(&EventKind::Create(CreateKind::File)));
        assert!(super::wants_walk(&EventKind::Any));
    }
}
