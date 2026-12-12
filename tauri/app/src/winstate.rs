//! 0.3.19: the main window comes back where it was (size, position, maximized), from
//! <data_dir>/window.json. Saved on move/resize (at most every 500 ms) and on close.
//! A saved spot that is off every current monitor is ignored (quiet fallback).
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved { pub w: f64, pub h: f64, pub x: f64, pub y: f64, #[serde(default)] pub max: bool }

static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn file(dir: &Path) -> PathBuf { dir.join("window.json") }

pub fn load(dir: &Path) -> Option<Saved> {
    let s: Saved = serde_json::from_str(&std::fs::read_to_string(file(dir)).ok()?).ok()?;
    (s.w >= 480.0 && s.h >= 360.0 && s.w < 20000.0 && s.h < 20000.0 && s.x.is_finite() && s.y.is_finite()).then_some(s)
}

/// True when a reasonable part of the window (its top 40 px, 120 px wide) lies on one monitor.
pub fn visible(s: &Saved, monitors: &[(f64, f64, f64, f64)]) -> bool {
    monitors.iter().any(|&(mx, my, mw, mh)| s.x + 120.0 > mx && s.x < mx + mw - 120.0 && s.y + 40.0 > my && s.y < my + mh - 40.0)
}

pub fn restore(win: &tauri::WebviewWindow, dir: &Path) {
    let Some(s) = load(dir) else { return };
    let mons: Vec<(f64, f64, f64, f64)> = win.available_monitors().unwrap_or_default().iter().map(|m| {
        let f = m.scale_factor(); let p = m.position(); let z = m.size();
        (p.x as f64 / f, p.y as f64 / f, z.width as f64 / f, z.height as f64 / f)
    }).collect();
    let _ = win.set_size(tauri::LogicalSize::new(s.w, s.h));
    if visible(&s, &mons) { let _ = win.set_position(tauri::LogicalPosition::new(s.x, s.y)); }
    if s.max { let _ = win.maximize(); }
}

pub fn save(win: &tauri::Window, dir: &Path, force: bool) {
    {
        let mut last = LAST.lock().unwrap();
        if !force && last.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500)) { return; }
        *last = Some(std::time::Instant::now());
    }
    if win.is_minimized().unwrap_or(false) { return; }
    let f = win.scale_factor().unwrap_or(1.0);
    let max = win.is_maximized().unwrap_or(false);
    let prev = load(dir);
    // While maximized keep the normal size/spot from before, only the flag changes.
    let s = match (max, prev) {
        (true, Some(p)) => Saved { max: true, ..p },
        _ => {
            let (Ok(z), Ok(p)) = (win.inner_size(), win.outer_position()) else { return };
            Saved { w: z.width as f64 / f, h: z.height as f64 / f, x: p.x as f64 / f, y: p.y as f64 / f, max }
        }
    };
    if let Ok(j) = serde_json::to_string(&s) { let _ = std::fs::write(file(dir), j); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn off_screen_spot_is_ignored() {
        let mons = [(0.0, 0.0, 1920.0, 1080.0)];
        assert!(visible(&Saved { w: 1200.0, h: 800.0, x: 100.0, y: 50.0, max: false }, &mons));
        assert!(!visible(&Saved { w: 1200.0, h: 800.0, x: 3000.0, y: 50.0, max: false }, &mons));
        assert!(!visible(&Saved { w: 1200.0, h: 800.0, x: 100.0, y: 1070.0, max: false }, &mons));
        assert!(visible(&Saved { w: 1200.0, h: 800.0, x: -1500.0, y: 0.0, max: false }, &[(-1920.0, 0.0, 1920.0, 1080.0)]));
    }
    #[test]
    fn bad_files_fall_back() {
        let d = std::env::temp_dir().join(format!("ow-winstate-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("window.json"), "{\"w\":10,\"h\":10,\"x\":0,\"y\":0}").unwrap();
        assert!(load(&d).is_none());
        std::fs::write(d.join("window.json"), "not json").unwrap();
        assert!(load(&d).is_none());
        std::fs::write(d.join("window.json"), "{\"w\":1300,\"h\":860,\"x\":20,\"y\":30,\"max\":true}").unwrap();
        assert_eq!(load(&d), Some(Saved { w: 1300.0, h: 860.0, x: 20.0, y: 30.0, max: true }));
        let _ = std::fs::remove_dir_all(&d);
    }
}
