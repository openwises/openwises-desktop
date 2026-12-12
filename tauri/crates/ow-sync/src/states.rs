//! Per-file sync badges for one directory of a synced folder (the Files drawer):
//! synced | upload (changed or new here) | deleted (removed here, not yet in the
//! cloud) | conflict | skipped (+ reason). Cheap: one read_dir plus the saved base,
//! no hashing. A file changed after the last finished sync counts as upload.

use crate::engine::Status;
use crate::ignore::Ignores;
use crate::reconcile::Entry;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileState {
    pub name: String,
    pub dir: bool,
    /// synced | upload | deleted | conflict | skipped
    pub state: String,
    /// For skipped: too-big | busy | denied | unreadable | online-only | ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// On this computer (false: only in the cloud / base).
    pub local: bool,
}

fn under(path: &str, rel: &str) -> bool {
    path == rel || path.starts_with(&format!("{rel}/"))
}

/// `dir` is relative to the folder root ("" = the root), '/'-separated.
pub fn file_states(root: &Path, dir: &str, ignores: &Ignores, base: &HashMap<String, Entry>, status: Option<&Status>, last_synced_ms: Option<i64>) -> Vec<FileState> {
    let dir = dir.trim_matches('/');
    let join = |n: &str| if dir.is_empty() { n.to_string() } else { format!("{dir}/{n}") };
    let conflicts: Vec<&str> = status.map(|s| s.conflicts.iter().map(|c| c.path.as_str()).collect()).unwrap_or_default();
    let large: Vec<(&str, String)> = status
        .map(|s| s.large.iter().map(|x| (x.path.as_str(), x.reason.clone().unwrap_or_else(|| "too-big".into()))).collect())
        .unwrap_or_default();
    let mut out: BTreeMap<String, FileState> = BTreeMap::new();
    let abs = if dir.is_empty() { root.to_path_buf() } else { root.join(dir) };
    if let Ok(rd) = std::fs::read_dir(&abs) {
        for d in rd.flatten() {
            let Ok(name) = d.file_name().into_string() else { continue };
            if name.ends_with(".owsync-tmp") { continue; }
            let Ok(md) = std::fs::symlink_metadata(d.path()) else { continue };
            if md.file_type().is_symlink() { continue; }
            let is_dir = md.is_dir();
            let rel = join(&name);
            let (state, reason) = if conflicts.iter().any(|c| under(c, &rel)) {
                ("conflict", None)
            } else if let Some((_, r)) = large.iter().find(|(p, _)| *p == rel) {
                ("skipped", Some(r.clone()))
            } else if ignores.ignored(&rel, is_dir) {
                ("skipped", Some("ignored".to_string()))
            } else if is_dir {
                // Folders are often not in the base themselves, only their files.
                let pre = format!("{rel}/");
                if base.get(&rel).is_some_and(|e| e.is_dir()) || base.keys().any(|k| k.starts_with(&pre)) { ("synced", None) } else { ("upload", None) }
            } else {
                let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
                match base.get(&rel) {
                    Some(e) if e.is_file() && e.s == Some(md.len()) && !matches!((modified, last_synced_ms), (Some(m), Some(l)) if m > l) => ("synced", None),
                    _ => ("upload", None),
                }
            };
            out.insert(name.clone(), FileState { name, dir: is_dir, state: state.into(), reason, local: true });
        }
    }
    // In the base but gone here: deleted on this computer, the cloud copy goes next.
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    for (k, e) in base {
        let Some(rest) = k.strip_prefix(&prefix) else { continue };
        if rest.is_empty() || rest.contains('/') || out.contains_key(rest) { continue; }
        let conflict = conflicts.iter().any(|c| under(c, k));
        out.insert(rest.to_string(), FileState { name: rest.to_string(), dir: e.is_dir(), state: if conflict { "conflict" } else { "deleted" }.into(), reason: None, local: false });
    }
    out.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::ConflictView;
    use crate::reconcile::LargeFile;
    use std::fs;

    fn st(name: &str, v: &[FileState]) -> (String, Option<String>) {
        let f = v.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name} missing"));
        (f.state.clone(), f.reason.clone())
    }

    #[test]
    fn badges_for_one_directory() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("src")).unwrap();
        fs::create_dir_all(r.join("node_modules")).unwrap();
        fs::create_dir_all(r.join("lib")).unwrap();
        fs::create_dir_all(r.join("fresh")).unwrap();
        fs::write(r.join("src/a.rs"), b"12345").unwrap();
        fs::write(r.join("src/new.rs"), b"x").unwrap();
        fs::write(r.join("src/changed.rs"), b"longer now").unwrap();
        fs::write(r.join("src/both.rs"), b"b").unwrap();
        fs::write(r.join("src/locked.db"), b"l").unwrap();
        let mut base = HashMap::new();
        base.insert("src".to_string(), Entry::dir());
        base.insert("src/a.rs".to_string(), Entry::file("h", 5, false));
        base.insert("src/changed.rs".to_string(), Entry::file("h", 3, false));
        base.insert("src/gone.rs".to_string(), Entry::file("h", 1, false));
        base.insert("src/both.rs".to_string(), Entry::file("h", 1, false));
        base.insert("lib/x.rs".to_string(), Entry::file("h", 1, false));
        let mut s = Status::new("conflict");
        let b = crate::engine::Brief { t: "f".into(), s: Some(1) };
        s.conflicts.push(ConflictView { path: "src/both.rs".into(), local: b.clone(), remote: b, kind: "both-modified".into() });
        s.large.push(LargeFile::skipped("src/locked.db".into(), "busy"));
        let far = Some(i64::MAX);
        let ig = Ignores::defaults();
        let v = file_states(r, "src", &ig, &base, Some(&s), far);
        assert_eq!(st("a.rs", &v), ("synced".into(), None));
        assert_eq!(st("new.rs", &v), ("upload".into(), None));
        assert_eq!(st("changed.rs", &v), ("upload".into(), None));
        assert_eq!(st("both.rs", &v), ("conflict".into(), None));
        assert_eq!(st("locked.db", &v), ("skipped".into(), Some("busy".into())));
        assert_eq!(st("gone.rs", &v), ("deleted".into(), None));
        assert!(!v.iter().find(|f| f.name == "gone.rs").unwrap().local);
        let top = file_states(r, "", &ig, &base, Some(&s), far);
        assert_eq!(st("src", &top), ("conflict".into(), None));
        assert_eq!(st("node_modules", &top), ("skipped".into(), Some("ignored".into())));
        assert_eq!(st("lib", &top), ("synced".into(), None), "a folder whose files are synced");
        assert_eq!(st("fresh", &top), ("upload".into(), None));
        // A file written after the last finished sync is not claimed as synced.
        let v = file_states(r, "src", &ig, &base, Some(&s), Some(0));
        assert_eq!(st("a.rs", &v), ("upload".into(), None));
    }
}
