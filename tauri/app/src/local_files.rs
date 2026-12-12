//! 0.3.58 local-first: the 「文件」 panel lists the conversation's folder on THIS computer
//! (the original); the node copy is an advanced view. Read only, one folder level at a
//! time, never outside the chosen folder (no `..`, no absolute parts, symlinks not followed).
use crate::state::{AppState, CmdError, CmdResult};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

#[derive(Serialize, Debug, PartialEq)]
pub struct LocalEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Serialize, Debug)]
pub struct LocalListing {
    /// The listed folder, relative to the chosen folder ('' = the folder itself).
    pub path: String,
    /// The chosen folder on this computer.
    pub root: String,
    pub entries: Vec<LocalEntry>,
    /// More than MAX entries: only the first MAX are listed.
    pub capped: bool,
}

const MAX: usize = 2000;

/// The relative path, checked: plain names only.
fn clean_rel(rel: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in rel.split(['/', '\\']).filter(|p| !p.is_empty()) {
        if part == "." || part == ".." || part.contains(':') || part.contains('\0') { return None; }
        out.push(part);
    }
    Some(out)
}

pub fn list_dir(root: &Path, rel: &str) -> Result<LocalListing, &'static str> {
    let r = clean_rel(rel).ok_or("path")?;
    let dir = root.join(&r);
    // Never through a symlinked folder out of the chosen one.
    let mut cur = root.to_path_buf();
    for c in r.components() {
        cur.push(c);
        if std::fs::symlink_metadata(&cur).map(|m| m.file_type().is_symlink()).unwrap_or(true) { return Err("path"); }
    }
    let rd = std::fs::read_dir(&dir).map_err(|_| "read")?;
    let mut entries = Vec::new();
    let mut capped = false;
    for e in rd.flatten() {
        if entries.len() >= MAX { capped = true; break; }
        let Ok(m) = e.metadata() else { continue };
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        entries.push(LocalEntry { name, dir: ft.is_dir(), size: if ft.is_dir() { 0 } else { m.len() }, mtime });
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let path = r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    Ok(LocalListing { path, root: root.to_string_lossy().into_owned(), entries, capped })
}

#[tauri::command]
pub fn local_list(state: State<'_, Arc<AppState>>, project_id: String, path: Option<String>) -> CmdResult<LocalListing> {
    let lang = state.lang();
    let (me, _) = crate::projects::folder(&state, &project_id)?;
    let root = PathBuf::from(me.local_path.trim_start_matches(r"\\?\"));
    list_dir(&root, path.as_deref().unwrap_or("")).map_err(|e| match e {
        "path" => CmdError::text("path", &lang, "这个位置不在所选文件夹里。", "That location is not inside the chosen folder."),
        _ => CmdError::text("read", &lang, "读不了这个本机文件夹，请检查它是否还在。", "Could not read this folder on your computer. Check that it still exists."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_one_level_folders_first_and_never_leaves_the_folder() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("src")).unwrap();
        std::fs::write(d.path().join("b.txt"), b"hello").unwrap();
        std::fs::write(d.path().join("A.md"), b"x").unwrap();
        std::fs::write(d.path().join("src/main.rs"), b"fn main(){}").unwrap();
        let l = list_dir(d.path(), "").unwrap();
        assert_eq!(l.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["src", "A.md", "b.txt"]);
        assert_eq!(l.entries[2].size, 5);
        assert!(l.entries[0].dir && !l.capped);
        let s = list_dir(d.path(), "src/").unwrap();
        assert_eq!(s.path, "src");
        assert_eq!(s.entries[0].name, "main.rs");
        for bad in ["..", "src/../..", "./x", "C:/x", "a\0b"] { assert!(list_dir(d.path(), bad).is_err(), "{bad}"); }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/", d.path().join("out")).unwrap();
            assert_eq!(list_dir(d.path(), "out").unwrap_err(), "path");
        }
        assert_eq!(list_dir(d.path(), "missing").unwrap_err(), "path");
    }
}
