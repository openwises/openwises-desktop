//! 0.3.39 agent cursor, window bar and take-control (本机操作).
//!
//! Only while an action runs: a coloured pointer glides (320 ms) to each target, shows a click
//! ripple / typing / scroll glyph and a label bubble 「<App> · 点击」 or 「打开 <url>（浏览器 · profile）」.
//! A bar at the top of the target window 「Claude 正在操作 · <action> · 停止 Esc」 + 「点击即可接管」 and
//! a 2 px outline around that window only follow it while it moves or resizes. All of these are
//! click-through except the bar's own buttons, and none takes the focus.
//!
//! Take-control: the pointer moved by the user inside that window (not where Claude left it), or
//! 「点击即可接管」, pauses Claude: the bar shows 「你已接管 · 继续 / 结束」 and the next tool call gets
//! a clear "paused" answer until 继续.
use super::backend;
use super::policy::Action;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const CURSOR: &str = "desk-cursor";
pub const BAR: &str = "desk-bar";
const CURSOR_W: f64 = 320.0;
const CURSOR_H: f64 = 72.0;
const BAR_W: f64 = 560.0;
const BAR_H: f64 = 32.0;
const GLIDE_MS: u64 = 320;
/// The user's pointer this far (input units) from where Claude left it = the user took over.
const TAKE_PX: i32 = 14;

pub type Rect = (i32, i32, i32, i32);

static TAKEN: AtomicBool = AtomicBool::new(false);
static ACTING: AtomicBool = AtomicBool::new(false);
static FOLLOW: AtomicU64 = AtomicU64::new(0);
fn last() -> &'static Mutex<Option<(i32, i32)>> { static L: std::sync::OnceLock<Mutex<Option<(i32, i32)>>> = std::sync::OnceLock::new(); L.get_or_init(|| Mutex::new(None)) }
/// Where the REAL pointer was when Claude last finished an action (take-control baseline). The
/// overlay's own position (`last`) is only drawn, the system pointer is not moved for app actions.
fn base() -> &'static Mutex<Option<(i32, i32)>> { static B: std::sync::OnceLock<Mutex<Option<(i32, i32)>>> = std::sync::OnceLock::new(); B.get_or_init(|| Mutex::new(None)) }
fn rebase() { *base().lock().unwrap() = backend::get().and_then(|b| b.cursor()); }
fn rect_cell() -> &'static Mutex<Option<Rect>> { static R: std::sync::OnceLock<Mutex<Option<Rect>>> = std::sync::OnceLock::new(); R.get_or_init(|| Mutex::new(None)) }

pub fn taken() -> bool { TAKEN.load(Ordering::SeqCst) }
pub fn set_taken(app: &AppHandle, on: bool, why: &str) {
    if TAKEN.swap(on, Ordering::SeqCst) == on { return; }
    let _ = app.emit("desk-take", json!({"taken": on, "why": why}));
    if !on { *last().lock().unwrap() = None; rebase(); }
}
pub fn rect() -> Option<Rect> { *rect_cell().lock().unwrap() }
pub fn draws() -> bool { cfg!(any(target_os = "macos", windows)) && !backend::fake_on() }

/// Window coordinates: macOS input units are points (logical), Windows input is physical pixels.
fn at(x: f64, y: f64) -> tauri::Position {
    if cfg!(target_os = "macos") { tauri::Position::Logical(tauri::LogicalPosition::new(x, y)) } else { tauri::Position::Physical(tauri::PhysicalPosition::new(x as i32, y as i32)) }
}
fn sized(app: &AppHandle, w: f64, h: f64) -> tauri::Size {
    if cfg!(target_os = "macos") { return tauri::Size::Logical(tauri::LogicalSize::new(w, h)); }
    let s = app.primary_monitor().ok().flatten().map(|m| m.scale_factor()).unwrap_or(1.0);
    tauri::Size::Physical(tauri::PhysicalSize::new((w * s) as u32, (h * s) as u32))
}
fn scale(app: &AppHandle) -> f64 { if cfg!(target_os = "macos") { 1.0 } else { app.primary_monitor().ok().flatten().map(|m| m.scale_factor()).unwrap_or(1.0) } }

fn window(app: &AppHandle, label: &str, page: &str, lang: &str, click_through: bool) -> Option<tauri::WebviewWindow> {
    if let Some(w) = app.get_webview_window(label) { return Some(w); }
    let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("{page}?lang={lang}").into()))
        .title("OpenWises").decorations(false).transparent(true).always_on_top(true).skip_taskbar(true).resizable(false)
        .min_inner_size(1.0, 1.0).focused(false).shadow(false).visible(false).visible_on_all_workspaces(true).build().ok()?;
    if click_through { let _ = w.set_ignore_cursor_events(true); }
    Some(w)
}

/// What the cursor shows for an action: the target point (input units) and the glyph.
fn target(a: &Action) -> (Option<(i32, i32)>, &'static str) {
    match a {
        Action::Click { x, y, .. } => (Some((*x, *y)), "click"),
        Action::Move { x, y } => (Some((*x, *y)), "move"),
        Action::Scroll { x, y, .. } => (Some((*x, *y)), "scroll"),
        Action::Type { .. } | Action::Key { .. } => (None, "type"),
        Action::OpenUrl { .. } => (None, "open"),
        Action::OpenApp { .. } | Action::FocusApp { .. } | Action::Window { .. } => (None, "app"),
        _ => (None, ""),
    }
}

/// Before an input action: glide to the target (already converted to input units) and show the
/// bubble. Returns after the glide so the click lands where the pointer arrived.
pub async fn before(app: &AppHandle, action: &Action, at_input: Option<(i32, i32)>, front_app: &str, lang: &str) {
    let (_, glyph) = target(action);
    if glyph.is_empty() { return; }
    let payload = json!({"glyph": glyph, "app": front_app, "action": action,
        "url": if let Action::OpenUrl { url, .. } = action { url.clone() } else { String::new() },
        "browser": if let Action::OpenUrl { browser, .. } = action { browser.clone() } else { String::new() },
        "profile": if let Action::OpenUrl { profile, .. } = action { profile.clone() } else { String::new() }});
    let _ = app.emit("desk-cursor", payload);
    if !draws() {
        if let Some(p) = at_input { *last().lock().unwrap() = Some(p); }
        return;
    }
    let from = *last().lock().unwrap();
    let to = at_input.or(from).or_else(|| rect().map(|(x, y, w, h)| (x + w / 2, y + h / 3))).unwrap_or((400, 300));
    let lang = lang.to_string();
    let h = app.clone();
    let Ok(Some(w)) = tokio::task::spawn_blocking(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let h2 = h.clone();
        let _ = h.run_on_main_thread(move || { let _ = tx.send(window(&h2, CURSOR, "desk-cursor.html", &lang, true)); });
        rx.recv_timeout(Duration::from_secs(3)).ok().flatten()
    }).await else { return };
    let _ = w.set_size(sized(app, CURSOR_W, CURSOR_H));
    let _ = w.show();
    let s = scale(app);
    let from = from.unwrap_or(to);
    let steps = 16u64;
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let e = 1.0 - (1.0 - t).powi(3); // ease-out
        let x = from.0 as f64 + (to.0 - from.0) as f64 * e;
        let y = from.1 as f64 + (to.1 - from.1) as f64 * e;
        // The tip of the pointer is at (2,2) of the window.
        let _ = w.set_position(at(x - 2.0 * s, y - 2.0 * s));
        tokio::time::sleep(Duration::from_millis(GLIDE_MS / steps)).await;
    }
    *last().lock().unwrap() = Some(to);
}

/// The action itself runs between `acting(true)` and `acting(false)`: our own pointer moves never
/// count as the user taking over.
pub fn acting(on: bool, at_input: Option<(i32, i32)>) {
    ACTING.store(on, Ordering::SeqCst);
    if !on { if let Some(p) = at_input { *last().lock().unwrap() = Some(p); } rebase(); }
}

/// exec_begin: the bar + outline appear and follow the window in front; exec_end(false): all go.
pub fn follow(app: &AppHandle, on: bool, lang: &str) {
    let g = FOLLOW.fetch_add(1, Ordering::SeqCst) + 1;
    if !on {
        if let Some(w) = app.get_webview_window(CURSOR) { let _ = w.hide(); }
        if !taken() { if let Some(w) = app.get_webview_window(BAR) { let _ = w.hide(); } super::overlay::outline(app, None); }
        let _ = app.emit("desk-bar", json!({"on": taken()}));
        return;
    }
    let _ = app.emit("desk-bar", json!({"on": true}));
    if base().lock().unwrap().is_none() { rebase(); }
    let app = app.clone();
    let lang = lang.to_string();
    std::thread::spawn(move || {
        let mut shown: Option<Rect> = None;
        while FOLLOW.load(Ordering::SeqCst) == g {
            let Some(b) = backend::get() else { break };
            let r = b.front_rect().filter(|r| r.2 > 40 && r.3 > 40);
            let f = b.front();
            // OpenWises' own windows (main, bar, cursor) are never the target.
            let ours = super::policy::ours(&f);
            if !ours { *rect_cell().lock().unwrap() = r; }
            let r = if ours { shown } else { r };
            if r != shown {
                shown = r;
                let (a2, l2) = (app.clone(), lang.clone());
                let _ = app.run_on_main_thread(move || place(&a2, r, &l2));
            }
            // Take-control: the pointer moved by someone else inside the target window.
            if !ACTING.load(Ordering::SeqCst) && !taken() {
                if let (Some((cx, cy)), Some(l), Some((x, y, w, h))) = (b.cursor(), *base().lock().unwrap(), r) {
                    let inside = cx >= x && cx < x + w && cy >= y && cy < y + h;
                    if inside && ((cx - l.0).abs() > TAKE_PX || (cy - l.1).abs() > TAKE_PX) { set_taken(&app, true, "input"); }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

fn place(app: &AppHandle, r: Option<Rect>, lang: &str) {
    super::overlay::outline(app, r);
    if !draws() { return; }
    let Some((x, y, w, _h)) = r else { if let Some(b) = app.get_webview_window(BAR) { if !taken() { let _ = b.hide(); } } return };
    let Some(bar) = window(app, BAR, "desk-bar.html", lang, false) else { return };
    let s = scale(app);
    let bw = (BAR_W * s).min(w as f64 - 8.0 * s).max(260.0 * s);
    let _ = bar.set_size(sized(app, bw / s, BAR_H));
    // Centred on the window's title bar, just inside its top edge.
    let _ = bar.set_position(at(x as f64 + (w as f64 - bw) / 2.0, y as f64 + 4.0 * s));
    let _ = bar.show();
    super::overlay::no_activate(&bar);
}

/// The text the paused tool call returns (Claude is told).
pub const PAUSED: &str = "Paused: the user has taken control of this window. Do not act until they choose Continue; the next call will tell you when you may go on. Do not retry in a loop.";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn targets() {
        assert_eq!(target(&Action::Click { x: 3, y: 4, button: "left".into(), double: false }), (Some((3, 4)), "click"));
        assert_eq!(target(&Action::Type { chars: 2, text: "ab".into() }).1, "type");
        assert_eq!(target(&Action::Screenshot).1, "");
        assert_eq!(target(&Action::OpenUrl { url: "https://x".into(), browser: String::new(), profile: String::new() }).1, "open");
    }
    #[test]
    fn take_flag() {
        TAKEN.store(true, Ordering::SeqCst); assert!(taken());
        TAKEN.store(false, Ordering::SeqCst); assert!(!taken());
    }
}
