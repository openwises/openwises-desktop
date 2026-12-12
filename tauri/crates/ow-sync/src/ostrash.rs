//! 0.3.41: a file deleted in the cloud copy of a synced folder is never unlinked on this
//! computer: it goes to the system trash (macOS Trash, Windows Recycle Bin, freedesktop trash),
//! so it can be put back. Tests and e2e may redirect it with OW_SYNC_TRASH_DIR.
use std::io;
use std::path::{Path, PathBuf};

fn unique(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let mut p = dir.join(name);
    let mut i = 1;
    while p.symlink_metadata().is_ok() {
        let mut n = name.to_os_string(); n.push(format!(" ({i})")); p = dir.join(n); i += 1;
    }
    p
}

/// Moves `p` (rename, else copy + remove) into `dir`; returns the new path.
fn move_into(p: &Path, dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let to = unique(dir, p.file_name().ok_or_else(|| io::Error::other("no name"))?);
    if std::fs::rename(p, &to).is_err() {
        std::fs::copy(p, &to)?;
        std::fs::remove_file(p)?;
    }
    Ok(to)
}

pub fn trash_file(p: &Path) -> io::Result<()> {
    if let Some(d) = std::env::var_os("OW_SYNC_TRASH_DIR").filter(|d| !d.is_empty()) {
        return move_into(p, Path::new(&d)).map(|_| ());
    }
    imp(p)
}

#[cfg(target_os = "macos")]
fn imp(p: &Path) -> io::Result<()> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("no home"))?;
    move_into(p, &Path::new(&home).join(".Trash")).map(|_| ())
}

#[cfg(windows)]
fn imp(p: &Path) -> io::Result<()> {
    // The Recycle Bin through the shell (undo-able), no extra dependency.
    use std::os::windows::process::CommandExt;
    let s = p.to_string_lossy().replace('\'', "''");
    let script = format!("Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{s}','OnlyErrorDialogs','SendToRecycleBin')");
    let st = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(0x0800_0000).status()?;
    if st.success() && p.symlink_metadata().is_err() { Ok(()) } else { Err(io::Error::other("recycle bin")) }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn imp(p: &Path) -> io::Result<()> {
    // freedesktop.org trash: $XDG_DATA_HOME/Trash/{files,info}.
    let base = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
        .ok_or_else(|| io::Error::other("no home"))?.join("Trash");
    let abs = std::fs::canonicalize(p.parent().unwrap_or(Path::new("/")))?.join(p.file_name().unwrap_or_default());
    let to = move_into(p, &base.join("files"))?;
    let info = base.join("info");
    std::fs::create_dir_all(&info)?;
    let enc: String = abs.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let mut name = to.file_name().unwrap_or_default().to_os_string(); name.push(".trashinfo");
    std::fs::write(info.join(name), format!("[Trash Info]\nPath={enc}\nDeletionDate={date}\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_trashed_file_is_moved_not_unlinked() {
        let d = std::env::temp_dir().join(format!("owt-{}", std::process::id()));
        let (src, bin) = (d.join("src"), d.join("bin"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "keep").unwrap();
        let to = super::move_into(&src.join("a.txt"), &bin).unwrap();
        assert_eq!(std::fs::read_to_string(to).unwrap(), "keep");
        assert!(!src.join("a.txt").exists());
        std::fs::write(src.join("a.txt"), "two").unwrap();
        let to2 = super::move_into(&src.join("a.txt"), &bin).unwrap();
        assert!(to2.to_string_lossy().ends_with("a.txt (1)"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
