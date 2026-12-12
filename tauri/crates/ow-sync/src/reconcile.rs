//! Three-way reconciliation (base = last state both sides agreed on).
//! Two-way-safe rules:
//!   - a change on one side only is propagated to the other side;
//!   - both sides changed to the same content -> nothing to copy;
//!   - one side deleted, other side modified -> the modification wins
//!     (a deletion never destroys unsynced work);
//!   - both sides changed differently -> conflict: nothing is touched on
//!     either side until the user picks keep-local / keep-cloud / keep-both.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// `{t:"d"}` | `{t:"f", h:sha256hex, s:size, x:exec}` | `{t:"other"}` (absent = None).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub t: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<bool>,
}

impl Entry {
    pub fn dir() -> Self {
        Entry { t: "d".into(), h: None, s: None, x: None }
    }
    pub fn file(h: impl Into<String>, s: u64, x: bool) -> Self {
        Entry { t: "f".into(), h: Some(h.into()), s: Some(s), x: Some(x) }
    }
    pub fn other() -> Self {
        Entry { t: "other".into(), h: None, s: None, x: None }
    }
    pub fn is_dir(&self) -> bool {
        self.t == "d"
    }
    pub fn is_file(&self) -> bool {
        self.t == "f"
    }
    pub fn exec(&self) -> bool {
        self.x.unwrap_or(false)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargeFile {
    pub path: String,
    pub size: u64,
    /// Not synced for another reason than size: busy (locked by another
    /// program), denied, unreadable, online-only (cloud placeholder). Retried
    /// on the next scan; the path (and anything under it) is left alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl LargeFile {
    pub fn skipped(path: String, reason: &str) -> Self { LargeFile { path, size: 0, reason: Some(reason.into()) } }
}

/// Reason for a local read error (Windows sharing violation 32/33 = busy).
pub fn skip_reason(e: &std::io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(32) | Some(33) => "busy",
        // Windows cloud-file errors (ERROR_CLOUD_FILE_*: OneDrive and other placeholders that
        // could not be downloaded, e.g. the provider is not running).
        Some(n) if cfg!(windows) && (358..=400).contains(&n) => "online-only",
        _ if e.kind() == std::io::ErrorKind::PermissionDenied => "denied",
        _ => "unreadable",
    }
}

pub fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            if a.t != b.t {
                return false;
            }
            if a.t == "d" {
                return true;
            }
            a.h == b.h && a.exec() == b.exec()
        }
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

/// Write/delete `path` on side `to`. `src` None = delete; `expect` is what the
/// scan saw on the target side (the write is refused if it changed since).
#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub to: Side,
    pub path: String,
    pub src: Option<Entry>,
    pub expect: Option<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub path: String,
    pub local: Entry,
    pub remote: Entry,
    pub base: Option<Entry>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub conflicts: Vec<Conflict>,
    pub base_set: Vec<(String, Entry)>,
    pub base_delete: Vec<String>,
}

fn depth(p: &str) -> usize {
    p.bytes().filter(|b| *b == b'/').count()
}

fn is_under(p: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|d| p == d || (p.starts_with(d.as_str()) && p.as_bytes().get(d.len()) == Some(&b'/')))
}

pub fn plan(
    base: &HashMap<String, Entry>,
    local: &HashMap<String, Entry>,
    remote: &HashMap<String, Entry>,
    skip: &HashSet<String>,
) -> Plan {
    let paths: BTreeSet<&String> = base.keys().chain(local.keys()).chain(remote.keys()).collect();
    let mut ops = Vec::new();
    let mut out = Plan::default();
    let mut conflict_dirs: Vec<String> = Vec::new();
    for p in paths {
        if skip.contains(p) || is_under(p, &conflict_dirs) || skip.iter().any(|d| p.starts_with(d.as_str()) && p.as_bytes().get(d.len()) == Some(&b'/')) {
            continue;
        }
        let b = base.get(p);
        let l = local.get(p);
        let r = remote.get(p);
        let lc = !same(l, b);
        let rc = !same(r, b);
        if !lc && !rc {
            continue;
        }
        if lc && !rc {
            ops.push(Op { to: Side::Remote, path: p.clone(), src: l.cloned(), expect: r.cloned() });
            continue;
        }
        if rc && !lc {
            ops.push(Op { to: Side::Local, path: p.clone(), src: r.cloned(), expect: l.cloned() });
            continue;
        }
        if same(l, r) {
            match l {
                Some(l) => out.base_set.push((p.clone(), l.clone())),
                None => out.base_delete.push(p.clone()),
            }
            continue;
        }
        // Both changed, differently.
        match (l, r) {
            (None, Some(r)) => ops.push(Op { to: Side::Local, path: p.clone(), src: Some(r.clone()), expect: None }),
            (Some(l), None) => ops.push(Op { to: Side::Remote, path: p.clone(), src: Some(l.clone()), expect: None }),
            (Some(l), Some(r)) => {
                if l.is_dir() && r.is_dir() {
                    out.base_set.push((p.clone(), l.clone()));
                    continue;
                }
                out.conflicts.push(Conflict { path: p.clone(), local: l.clone(), remote: r.clone(), base: b.cloned() });
                if l.is_dir() || r.is_dir() {
                    conflict_dirs.push(p.clone());
                }
            }
            (None, None) => {}
        }
    }
    let (mut creates, mut deletes): (Vec<Op>, Vec<Op>) = ops.into_iter().partition(|o| o.src.is_some());
    creates.sort_by(|a, b| depth(&a.path).cmp(&depth(&b.path)).then_with(|| a.path.cmp(&b.path)));
    deletes.sort_by(|a, b| depth(&b.path).cmp(&depth(&a.path)).then_with(|| a.path.cmp(&b.path)));
    creates.extend(deletes);
    out.ops = creates;
    out
}

/// 0.3.19 (sync first, speed): the order a pass works in. Folders first (as before), then
/// files: results coming back from the cloud first (what the agent wrote), then uploads of
/// recently changed files, then small source/text files, then the rest by size. Deletions stay
/// last, deepest first. `recent(path)` says whether the local file changed in the last day.
pub fn prioritize(ops: Vec<Op>, recent: impl Fn(&str) -> bool) -> Vec<Op> {
    let (creates, deletes): (Vec<Op>, Vec<Op>) = ops.into_iter().partition(|o| o.src.is_some());
    let (dirs, mut files): (Vec<Op>, Vec<Op>) = creates.into_iter().partition(|o| o.src.as_ref().map(|e| e.is_dir()).unwrap_or(false));
    let size = |o: &Op| o.src.as_ref().and_then(|e| e.s).unwrap_or(u64::MAX);
    let key = |o: &Op| {
        let down = o.to == Side::Local;
        // 0.3.46: small files (up to 1 MiB) before big ones, so a large first upload is usable early.
        (if down { 0 } else { 1 }, if size(o) > 1024 * 1024 { 1 } else { 0 }, if !down && recent(&o.path) { 0 } else { 1 }, if small_text(&o.path, size(o)) { 0 } else { 1 }, size(o))
    };
    files.sort_by_cached_key(|o| key(o));
    let mut out = dirs;
    out.extend(files);
    out.extend(deletes);
    out
}

/// Source and text files up to 256 KiB (the ones an agent reads first).
pub fn small_text(path: &str, size: u64) -> bool {
    const EXT: &[&str] = &["rs", "go", "py", "js", "mjs", "cjs", "ts", "tsx", "jsx", "java", "kt", "c", "h", "cc", "cpp", "hpp", "cs", "rb", "php", "swift", "m", "sh", "ps1", "sql",
        "html", "css", "scss", "vue", "svelte", "md", "txt", "json", "yaml", "yml", "toml", "ini", "cfg", "xml", "csv", "lock", "gradle", "mod", "sum"];
    if size > 256 * 1024 { return false; }
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    EXT.contains(&ext.as_str()) || matches!(name, "Makefile" | "Dockerfile" | "README" | "LICENSE")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_order_downloads_recent_small_text_then_rest() {
        let fs = |s: u64| Some(Entry::file("h", s, false));
        let op = |to: Side, p: &str, src: Option<Entry>| Op { to, path: p.into(), src, expect: None };
        let ops = vec![
            op(Side::Remote, "big.bin", fs(50_000_000)),
            op(Side::Remote, "a/old.rs", fs(1000)),
            op(Side::Remote, "a", Some(Entry::dir())),
            op(Side::Remote, "gone.txt", None),
            op(Side::Remote, "photo.jpg", fs(200_000)),
            op(Side::Local, "out/result.md", fs(900)),
            op(Side::Remote, "notes.txt", fs(10)),
        ];
        let order: Vec<String> = prioritize(ops, |p| p == "photo.jpg").into_iter().map(|o| o.path).collect();
        assert_eq!(order, vec!["a", "out/result.md", "photo.jpg", "notes.txt", "a/old.rs", "big.bin", "gone.txt"]);
        assert!(small_text("src/main.rs", 10) && small_text("Makefile", 10) && !small_text("x.rs", 300 * 1024) && !small_text("x.png", 10));
    }

    #[test]
    fn small_files_go_before_a_big_recent_one() {
        let fs = |s: u64| Some(Entry::file("h", s, false));
        let op = |p: &str, src: Option<Entry>| Op { to: Side::Remote, path: p.into(), src, expect: None };
        let ops = vec![op("clip.mp4", fs(30_000_000)), op("old.docx", fs(40_000)), op("plan.xlsx", fs(900_000))];
        let order: Vec<String> = prioritize(ops, |p| p == "clip.mp4").into_iter().map(|o| o.path).collect();
        assert_eq!(order, vec!["old.docx", "plan.xlsx", "clip.mp4"]);
    }

    fn f(h: &str) -> Entry {
        Entry::file(h, 1, false)
    }
    fn m(items: &[(&str, Entry)]) -> HashMap<String, Entry> {
        items.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }
    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn one_sided_changes_propagate_identical_changes_only_update_base() {
        let p = plan(
            &m(&[("a", f("1")), ("b", f("1")), ("c", f("1")), ("same", f("1"))]),
            &m(&[("a", f("2")), ("b", f("1")), ("new", f("n")), ("same", f("9"))]),
            &m(&[("a", f("1")), ("c", f("1")), ("same", f("9")), ("cnew", Entry::dir())]),
            &none(),
        );
        let by: HashMap<&str, &Op> = p.ops.iter().map(|o| (o.path.as_str(), o)).collect();
        assert_eq!(by["a"].to, Side::Remote);
        assert_eq!(by["a"].src.as_ref().unwrap().h.as_deref(), Some("2"));
        assert_eq!(by["b"].to, Side::Local);
        assert!(by["b"].src.is_none());
        assert_eq!(by["c"].to, Side::Remote);
        assert!(by["c"].src.is_none());
        assert_eq!(by["new"].to, Side::Remote);
        assert_eq!(by["cnew"].to, Side::Local);
        assert_eq!(p.base_set, vec![("same".to_string(), f("9"))]);
        assert!(p.conflicts.is_empty());
    }

    #[test]
    fn modify_beats_delete_conflicts_and_deletes_deepest_last() {
        let p = plan(
            &m(&[("x", f("1")), ("y", f("1")), ("z", f("1")), ("d", Entry::dir()), ("d/f", f("1"))]),
            &m(&[("x", f("2")), ("z", f("L"))]),
            &m(&[("y", f("3")), ("z", f("R"))]),
            &none(),
        );
        let ops: Vec<String> = p
            .ops
            .iter()
            .map(|o| {
                let to = if o.to == Side::Remote { "remote" } else { "local" };
                let s = match &o.src {
                    Some(e) => e.h.clone().unwrap_or_else(|| e.t.clone()),
                    None => "del".into(),
                };
                format!("{to}:{}:{s}", o.path)
            })
            .collect();
        assert!(ops.contains(&"remote:x:2".to_string()));
        assert!(ops.contains(&"local:y:3".to_string()));
        assert_eq!(p.conflicts.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec!["z"]);
        assert!(!ops.iter().any(|o| o.contains(":z:")));
        assert_eq!(p.ops.len(), 2);
        let mut bd = p.base_delete.clone();
        bd.sort();
        assert_eq!(bd, vec!["d", "d/f"]);
        let p2 = plan(
            &m(&[("d", Entry::dir()), ("d/f", f("1"))]),
            &m(&[]),
            &m(&[("d", Entry::dir()), ("d/f", f("1"))]),
            &none(),
        );
        assert_eq!(p2.ops.iter().map(|o| o.path.as_str()).collect::<Vec<_>>(), vec!["d/f", "d"]);
    }

    #[test]
    fn type_conflict_hides_folder_contents() {
        let p = plan(&m(&[]), &m(&[("k", f("1"))]), &m(&[("k", Entry::dir()), ("k/a", f("2"))]), &none());
        assert_eq!(p.conflicts.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec!["k"]);
        assert!(p.ops.is_empty());
    }

    #[test]
    fn entry_json_matches_js_shape() {
        let e: Entry = serde_json::from_str(r#"{"t":"f","s":3,"x":false,"h":"ab"}"#).unwrap();
        assert_eq!(e, Entry::file("ab", 3, false));
        assert_eq!(serde_json::to_string(&Entry::dir()).unwrap(), r#"{"t":"d"}"#);
    }
}

#[cfg(test)]
mod skip_tests {
    use super::*;
    #[test]
    fn a_skipped_folder_protects_everything_under_it() {
        // The local folder could not be read: its children look "missing" locally,
        // but nothing under it may be deleted in the cloud.
        let f = Entry::file(String::from("h"), 1, false);
        let base: HashMap<String, Entry> = [("docs".to_string(), Entry::dir()), ("docs/a.txt".to_string(), f.clone())].into();
        let local: HashMap<String, Entry> = [("docs".to_string(), Entry::dir())].into();
        let remote = base.clone();
        let skip: HashSet<String> = ["docs".to_string()].into();
        let p = plan(&base, &local, &remote, &skip);
        assert!(p.ops.is_empty(), "{:?}", p.ops.len());
        let busy = std::io::Error::from_raw_os_error(32);
        assert_eq!(skip_reason(&busy), "busy");
        assert_eq!(skip_reason(&std::io::Error::from(std::io::ErrorKind::PermissionDenied)), "denied");
    }
}
