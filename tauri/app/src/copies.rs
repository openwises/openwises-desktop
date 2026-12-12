//! 0.3.43 (macOS forgot the Screen Recording grant because an old copy was still around):
//! find other, older OpenWises Desktop.app copies (/Applications, ~/Applications, running) and
//! check that this bundle is named "OpenWises Desktop.app". macOS only; debug builds can fake
//! the scan roots (OPENWISES_FAKE_COPIES="dir;dir", OPENWISES_FAKE_BUNDLE=<path of "our" .app>).
use serde::Serialize;
use std::path::{Path, PathBuf};

const BUNDLE_ID: &str = "com.openwises.desktop";
pub const BUNDLE_NAME: &str = "OpenWises Desktop.app";

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct OldCopy { pub path: String, pub version: String, pub running: bool }

#[derive(Serialize, Default)]
pub struct Copies { pub mac: bool, pub bundle_name: String, pub name_ok: bool, pub older: Vec<OldCopy> }

fn fake(k: &str) -> Option<String> {
    if cfg!(debug_assertions) { std::env::var(k).ok().filter(|v| !v.is_empty()) } else { None }
}

/// The value after <key>K</key> in an XML Info.plist.
fn plist_value(xml: &str, key: &str) -> Option<String> {
    let i = xml.find(&format!("<key>{key}</key>"))?;
    let rest = &xml[i..];
    let a = rest.find("<string>")? + 8;
    let b = rest[a..].find("</string>")?;
    Some(rest[a..a + b].trim().to_string())
}

/// (bundle id, version) of an .app directory.
fn app_meta(app: &Path) -> Option<(String, String)> {
    let xml = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    Some((plist_value(&xml, "CFBundleIdentifier")?, plist_value(&xml, "CFBundleShortVersionString").unwrap_or_default()))
}

pub fn ver_tuple(v: &str) -> Vec<u64> { v.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() }

pub fn older(a: &str, b: &str) -> bool { ver_tuple(a) < ver_tuple(b) }

/// The .app directory that holds this executable.
fn own_bundle() -> Option<PathBuf> {
    if let Some(p) = fake("OPENWISES_FAKE_BUNDLE") { return Some(PathBuf::from(p)); }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().map(|e| e == "app").unwrap_or(false)).map(Path::to_path_buf)
}

fn roots() -> Vec<PathBuf> {
    if let Some(f) = fake("OPENWISES_FAKE_COPIES") { return f.split(';').map(PathBuf::from).collect(); }
    let mut v = vec![PathBuf::from("/Applications")];
    if let Some(h) = dirs::home_dir() { v.push(h.join("Applications")); }
    v
}

/// .app paths of running OpenWises Desktop processes (any location, e.g. a DMG or Downloads).
fn running_apps() -> Vec<PathBuf> {
    if fake("OPENWISES_FAKE_COPIES").is_some() {
        return fake("OPENWISES_FAKE_RUNNING").map(|r| r.split(';').map(PathBuf::from).collect()).unwrap_or_default();
    }
    if !cfg!(target_os = "macos") { return vec![]; }
    let Ok(out) = std::process::Command::new("/bin/ps").args(["-axo", "comm="]).output() else { return vec![] };
    String::from_utf8_lossy(&out.stdout).lines()
        .filter_map(|l| l.find(".app/Contents/MacOS/").map(|i| PathBuf::from(&l[..i + 4])))
        .collect()
}

fn same(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    c(a) == c(b)
}

pub fn scan() -> Copies {
    let mac = cfg!(target_os = "macos") || fake("OPENWISES_FAKE_COPIES").is_some();
    if !mac { return Copies { name_ok: true, ..Default::default() }; }
    let own = own_bundle();
    let bundle_name = own.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // A dev build (no bundle) has nothing to rename.
    let name_ok = own.is_none() || bundle_name == BUNDLE_NAME;
    let mine = env!("CARGO_PKG_VERSION");
    let running = running_apps();
    let mut cand: Vec<PathBuf> = vec![];
    for r in roots() {
        let Ok(rd) = std::fs::read_dir(&r) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "app").unwrap_or(false) { cand.push(p); }
        }
    }
    cand.extend(running.iter().cloned());
    let mut out: Vec<OldCopy> = vec![];
    for p in cand {
        if own.as_ref().map(|o| same(o, &p)).unwrap_or(false) { continue; }
        let Some((id, ver)) = app_meta(&p) else { continue };
        if id != BUNDLE_ID || !older(&ver, mine) { continue; }
        let path = p.to_string_lossy().into_owned();
        let run = running.iter().any(|r| same(r, &p));
        if let Some(x) = out.iter_mut().find(|x| same(Path::new(&x.path), &p)) { x.running |= run; continue; }
        out.push(OldCopy { path, version: ver, running: run });
    }
    Copies { mac: true, bundle_name, name_ok, older: out }
}

#[tauri::command]
pub fn mac_copies() -> Copies { scan() }

/// Reveal one of the found old copies in Finder (only a path the scan returned).
#[tauri::command]
pub fn reveal_copy(path: String) -> Result<String, String> {
    let s = scan();
    let ok = s.older.iter().any(|c| c.path == path) || (!s.name_ok && own_bundle().map(|o| o.to_string_lossy() == path).unwrap_or(false));
    if !ok { return Err("unknown".into()); }
    if fake("OPENWISES_FAKE_COPIES").is_some() { eprintln!("ui: reveal_copy {path}"); return Ok("revealed".into()); }
    std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).spawn().map_err(|_| "open".to_string())?;
    Ok("revealed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plist_and_versions() {
        let x = "<dict><key>CFBundleIdentifier</key>\n<string>com.openwises.desktop</string><key>CFBundleShortVersionString</key><string>0.3.40</string></dict>";
        assert_eq!(plist_value(x, "CFBundleIdentifier").as_deref(), Some(BUNDLE_ID));
        assert_eq!(plist_value(x, "CFBundleShortVersionString").as_deref(), Some("0.3.40"));
        assert!(older("0.3.40", "0.3.43"));
        assert!(older("0.3.9", "0.3.10"));
        assert!(!older("0.3.43", "0.3.43"));
        assert!(!older("0.4.0", "0.3.43"));
    }
}
