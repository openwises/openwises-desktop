//! OpenWises folder sync: one local folder <-> one cloud folder, near real time,
//! over the user's own SSH login. "Two-way-safe": a change on one side goes to
//! the other, a deletion never destroys unsynced work, and different edits on
//! both sides become a conflict that touches neither side until the user picks
//! keep local / keep cloud / keep both.
//!
//! The cloud side is a small stdlib-only Python agent (`agent/agent.py`) that
//! the client streams through a one-line bootstrap, so nothing has to be
//! installed on the workspace.

/// 0.3.38: process-wide counters for the periodic diagnostics sample (walks of a local tree,
/// sync rounds started by a kick). Read and reset by `take_stats`.
pub static WALKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static KICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn take_stats() -> (u64, u64) {
    use std::sync::atomic::Ordering::SeqCst;
    (WALKS.swap(0, SeqCst), KICKS.swap(0, SeqCst))
}
/// 0.3.46: the app's log (desktop.log). Per-file sync errors go there with the error
/// code and the file's extension only, never its name.
static LOGGER: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();
pub fn set_logger(f: fn(&str)) { let _ = LOGGER.set(f); }
pub(crate) fn log(line: &str) { if let Some(f) = LOGGER.get() { f(line); } }
pub(crate) fn log_file_error(code: &str, path: &str) {
    if code == "STALE" || code == "NOT_EMPTY" { return; }
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or_default();
    log(&format!("sync: one file skipped code={code} ext={}", if ext.is_empty() { "-" } else { &ext }));
}
pub mod crypt;
pub mod engine;
pub mod error;
pub mod ignore;
pub mod local;
pub mod ostrash;
pub mod reconcile;
pub mod remote;
pub mod service;
pub mod states;
pub mod strings;
pub mod throttle;

pub use engine::{conflict_copy_name, Choice, Progress, ConflictView, ErrorInfo, FolderSync, ResolveOutcome, Status, SyncOptions};
pub use error::SyncError;
pub use ignore::{gitignore_patterns, project_ignores, Ignores, DEFAULT_IGNORES, DEFAULT_MAX_FILE_BYTES};
pub use local::{estimate, Estimate};
pub use reconcile::{plan, same, Entry, LargeFile, Plan};
pub use remote::{loopback_transport, ssh_args, ssh_transport, SshTarget, Transport, AGENT_COMMAND, AGENT_VERSION, BOOTSTRAP};
pub use crypt::{EncryptPolicy, FolderCrypt};
pub use states::{file_states, FileState};
pub use service::{rebase_root, same_shared_workspace, shared_key, FolderSyncService, FolderView, Target, MODES};

/// Milliseconds since the Unix epoch (like `Date.now()`).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
