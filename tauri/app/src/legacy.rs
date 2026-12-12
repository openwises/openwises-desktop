//! Windows: on the first start of 0.2, remove a leftover 0.1.x install (the
//! earlier Electron build) so the user ends up with exactly one OpenWises Desktop.
//!
//! The 0.1.x per-user installer registered itself under
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall with DisplayName
//! "OpenWises Desktop", a 0.1.x DisplayVersion and the uninstaller
//! "Uninstall OpenWises Desktop.exe" in its own folder. Its uninstaller removes the
//! "OpenWises Desktop.lnk" shortcuts, which 0.2 also uses, so shortcuts that
//! existed before are put back pointing at this app. Personal data is not touched.
//! The decision logic is plain functions with unit tests; only `run()` touches Windows.
#![cfg_attr(not(windows), allow(dead_code))]
use std::path::{Path, PathBuf};

pub const LEGACY_UNINSTALLER: &str = "Uninstall OpenWises Desktop.exe";
pub const SHORTCUT: &str = "OpenWises Desktop.lnk";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallEntry {
    pub key: String,
    pub display_name: String,
    pub display_version: String,
    pub install_location: String,
    pub uninstall_string: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub key: String,
    pub uninstaller: PathBuf,
    pub install_dir: PathBuf,
}

/// The executable of an uninstall command line (`"C:\x\Uninstall X.exe" /currentuser`).
pub fn uninstaller_path(cmd: &str) -> Option<PathBuf> {
    let s = cmd.trim();
    let exe = if let Some(rest) = s.strip_prefix('"') {
        &rest[..rest.find('"')?]
    } else {
        let end = s.to_ascii_lowercase().find(".exe").map(|i| i + 4)?;
        &s[..end]
    };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

fn norm(p: &str) -> String {
    p.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_ascii_lowercase()
}

/// Which registered installs are the old 0.1.x build (never this one).
pub fn pick_legacy(entries: &[UninstallEntry], current_dir: &str) -> Vec<Plan> {
    let mut out = Vec::new();
    for e in entries {
        if e.display_name.trim() != "OpenWises Desktop" || !e.display_version.trim().starts_with("0.1.") {
            continue;
        }
        let Some(exe) = uninstaller_path(&e.uninstall_string) else { continue };
        // Windows paths, split the same way on every platform (the tests run on Linux).
        let text = exe.to_string_lossy().to_string();
        let Some(cut) = text.rfind(['\\', '/']) else { continue };
        let (dir, file) = (text[..cut].to_string(), &text[cut + 1..]);
        if !file.eq_ignore_ascii_case(LEGACY_UNINSTALLER) {
            continue;
        }
        if dir.is_empty() || (!e.install_location.trim().is_empty() && norm(&e.install_location) != norm(&dir)) {
            continue; // inconsistent entry: leave it alone
        }
        if norm(&dir) == norm(current_dir) {
            continue;
        }
        out.push(Plan { key: e.key.clone(), uninstaller: exe.clone(), install_dir: PathBuf::from(dir) });
    }
    out
}

/// Arguments for a silent, in-place (waitable) run of the old uninstaller.
pub fn uninstall_args(plan: &Plan) -> Vec<String> {
    vec!["/currentuser".into(), "/S".into(), format!("_?={}", plan.install_dir.to_string_lossy())]
}

/// Shortcut files to check: desktop and Start menu.
pub fn shortcut_paths(desktop: &Path, programs: &Path) -> Vec<PathBuf> {
    vec![desktop.join(SHORTCUT), programs.join(SHORTCUT)]
}

/// The old folder may be removed only if it still looks like the 0.1.x install.
pub fn safe_to_remove_dir(dir: &Path, current_dir: &Path, has_uninstaller: bool) -> bool {
    let name_ok = dir.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("OpenWises Desktop")).unwrap_or(false);
    let parent_ok = dir.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().eq_ignore_ascii_case("Programs")).unwrap_or(false);
    name_ok && parent_ok && has_uninstaller && norm(&dir.to_string_lossy()) != norm(&current_dir.to_string_lossy())
}

#[cfg(windows)]
pub fn run(data_dir: &Path) {
    use std::os::windows::process::CommandExt;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::RegKey;
    let marker = data_dir.join("legacy-0.1-cleanup");
    if marker.exists() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(current_dir) = exe.parent().map(Path::to_path_buf) else { return };
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(root) = hkcu.open_subkey_with_flags(UNINSTALL, KEY_READ) else { return };
    let entries: Vec<UninstallEntry> = root
        .enum_keys()
        .filter_map(Result::ok)
        .filter_map(|k| {
            let s = root.open_subkey(&k).ok()?;
            let get = |n: &str| s.get_value::<String, _>(n).unwrap_or_default();
            Some(UninstallEntry { key: k, display_name: get("DisplayName"), display_version: get("DisplayVersion"), install_location: get("InstallLocation"), uninstall_string: get("UninstallString") })
        })
        .collect();
    let plans = pick_legacy(&entries, &current_dir.to_string_lossy());
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let desktop = dirs::desktop_dir();
    let shortcuts: Vec<PathBuf> = match (&desktop, &appdata) {
        (Some(d), Some(a)) => shortcut_paths(d, &a.join(r"Microsoft\Windows\Start Menu\Programs")),
        _ => vec![],
    };
    let existed: Vec<PathBuf> = shortcuts.iter().filter(|p| p.exists()).cloned().collect();
    for plan in &plans {
        if plan.uninstaller.is_file() {
            let _ = std::process::Command::new(&plan.uninstaller).args(uninstall_args(plan)).creation_flags(0x0800_0000).status();
        }
        let has_uninstaller = plan.install_dir.join(LEGACY_UNINSTALLER).is_file();
        if safe_to_remove_dir(&plan.install_dir, &current_dir, has_uninstaller) {
            let _ = std::fs::remove_dir_all(&plan.install_dir);
        }
        if let Ok(w) = hkcu.open_subkey_with_flags(UNINSTALL, KEY_READ | KEY_WRITE) {
            let _ = w.delete_subkey_all(&plan.key);
        }
    }
    // Put back shortcuts the old uninstaller removed, pointing at this app.
    for p in existed.iter().filter(|p| !p.exists()) {
        let ps = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.Save()",
            p.to_string_lossy().replace('\'', "''"),
            exe.to_string_lossy().replace('\'', "''"),
            current_dir.to_string_lossy().replace('\'', "''")
        );
        let _ = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &ps]).creation_flags(0x0800_0000).status();
    }
    let _ = std::fs::write(&marker, format!("checked; removed {}\n", plans.len()));
}

#[cfg(not(windows))]
pub fn run(_data_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, name: &str, ver: &str, loc: &str, cmd: &str) -> UninstallEntry {
        UninstallEntry { key: key.into(), display_name: name.into(), display_version: ver.into(), install_location: loc.into(), uninstall_string: cmd.into() }
    }

    const OLD_DIR: &str = r"C:\Users\a\AppData\Local\Programs\OpenWises Desktop";
    const NEW_DIR: &str = r"C:\Users\a\AppData\Local\OpenWises Desktop";

    #[test]
    fn uninstall_command_parsing() {
        assert_eq!(uninstaller_path(r#""C:\P\OpenWises Desktop\Uninstall OpenWises Desktop.exe" /currentuser"#), Some(PathBuf::from(r"C:\P\OpenWises Desktop\Uninstall OpenWises Desktop.exe")));
        assert_eq!(uninstaller_path(r"C:\P\x\uninstall.exe /S"), Some(PathBuf::from(r"C:\P\x\uninstall.exe")));
        assert_eq!(uninstaller_path(r#""unterminated"#), None);
        assert_eq!(uninstaller_path("MsiExec.exe /X{1}"), Some(PathBuf::from("MsiExec.exe")));
        assert_eq!(uninstaller_path(""), None);
    }

    #[test]
    fn picks_only_the_old_electron_install() {
        let old_cmd = format!(r#""{OLD_DIR}\Uninstall OpenWises Desktop.exe" /currentuser"#);
        let entries = vec![
            entry("4f6c-guid", "OpenWises Desktop", "0.1.1", OLD_DIR, &old_cmd),
            // 0.2 itself (NSIS from the new app): different uninstaller, newer version.
            entry("OpenWises Desktop", "OpenWises Desktop", "0.2.0", NEW_DIR, &format!(r#""{NEW_DIR}\uninstall.exe""#)),
            // Some other product.
            entry("x", "Other App", "0.1.0", r"C:\Other", r#""C:\Other\Uninstall OpenWises Desktop.exe""#),
            // Inconsistent location: left alone.
            entry("y", "OpenWises Desktop", "0.1.0", r"C:\Elsewhere", &old_cmd),
        ];
        let plans = pick_legacy(&entries, NEW_DIR);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].key, "4f6c-guid");
        assert_eq!(plans[0].install_dir, PathBuf::from(OLD_DIR));
        assert_eq!(uninstall_args(&plans[0]), vec!["/currentuser".to_string(), "/S".to_string(), format!("_?={OLD_DIR}")]);
        // Never the folder this app runs from.
        assert!(pick_legacy(&entries, &format!("{}\\", OLD_DIR.to_lowercase())).is_empty());
        // Empty InstallLocation is fine (taken from the uninstaller path).
        assert_eq!(pick_legacy(&[entry("k", "OpenWises Desktop", "0.1.0", "", &old_cmd)], NEW_DIR).len(), 1);
    }

    #[test]
    fn folder_removal_guard_and_shortcuts() {
        let old = PathBuf::from(OLD_DIR.replace('\\', "/"));
        let cur = PathBuf::from(NEW_DIR.replace('\\', "/"));
        assert!(safe_to_remove_dir(&old, &cur, true));
        assert!(!safe_to_remove_dir(&old, &cur, false), "only while the old uninstaller is still there");
        assert!(!safe_to_remove_dir(&old, &old, true), "never the running app's folder");
        assert!(!safe_to_remove_dir(Path::new("/c/Users/a/Documents"), &cur, true));
        let s = shortcut_paths(Path::new("/d"), Path::new("/p"));
        assert_eq!(s, vec![PathBuf::from("/d/OpenWises Desktop.lnk"), PathBuf::from("/p/OpenWises Desktop.lnk")]);
    }
}
