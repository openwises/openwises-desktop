//! 0.3.38: nothing on screen while 本机操作 is merely on (the in-app chip at the terminal's
//! top-right says so). Only WHILE an action executes: a thin 2 px green frame around the screen and a
//! tiny indicator at the screen's top-right corner 「● 本机操作中 · 停止 (Esc)」. A 允许 / 拒绝 question
//! uses the same small window, a little wider, at the same corner. Esc still stops at once.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

const EDGES: [&str; 4] = ["top", "bottom", "left", "right"];
const PILL: &str = "desk-pill";
/// The corner indicator (logical px) and the question (wider, two buttons more).
const CORNER_W: f64 = 250.0;
const CORNER_H: f64 = 30.0;
const ASK_W: f64 = 520.0;
const ASK_H: f64 = 40.0;
const FRAME_PX: f64 = 2.0;

static EXEC: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);
fn lang_cell() -> &'static Mutex<String> { static L: std::sync::OnceLock<Mutex<String>> = std::sync::OnceLock::new(); L.get_or_init(|| Mutex::new("en".into())) }

fn label(edge: &str) -> String { format!("desk-edge-{edge}") }

/// The UI language of the indicator window (set when 本机操作 turns on).
pub fn lang() -> String { lang_cell().lock().unwrap().clone() }
pub fn no_activate(w: &tauri::WebviewWindow) { tool_window(w, true); }

pub fn set_lang(lang: &str) { *lang_cell().lock().unwrap() = lang.chars().filter(|c| c.is_ascii_alphabetic()).take(5).collect(); }

/// An action starts (true) or the last one ended a moment ago (false): the frame and the corner
/// indicator. Windows are made once and only shown / hidden afterwards.
pub fn exec(app: &AppHandle, on: bool) {
    if cfg!(target_os = "linux") { return; } // the e2e fake draws its own frame (app.js)
    EXEC.store(on, Ordering::SeqCst);
    // 0.3.39: the outline goes around the target window only (guide::follow); the whole-screen
    // frame only while that window is not known yet.
    frame(app, on && super::guide::rect().is_none());
    place_pill(app, ASKING.load(Ordering::SeqCst));
}

/// 0.3.39: the 2 px outline around the target window (input units), or hidden.
pub fn outline(app: &AppHandle, r: Option<super::guide::Rect>) {
    if cfg!(target_os = "linux") { return; }
    let Ok(Some(mon)) = app.primary_monitor() else { return };
    let k = if cfg!(target_os = "macos") { mon.scale_factor() } else { 1.0 };
    match r {
        Some((x, y, w, h)) => ring(app, "desk-ol", true, PhysicalPosition::new((x as f64 * k) as i32, (y as f64 * k) as i32), PhysicalSize::new((w as f64 * k) as u32, (h as f64 * k) as u32), mon.scale_factor()),
        None => ring(app, "desk-ol", false, *mon.position(), *mon.size(), mon.scale_factor()),
    }
}

fn frame(app: &AppHandle, on: bool) {
    let Ok(Some(mon)) = app.primary_monitor() else { return };
    ring(app, "desk-edge", on, *mon.position(), *mon.size(), mon.scale_factor());
}

fn ring(app: &AppHandle, prefix: &str, on: bool, pos: PhysicalPosition<i32>, size: PhysicalSize<u32>, scale: f64) {
    let label = |e: &str| format!("{prefix}-{e}");
    #[cfg(windows)]
    let frame_label = if prefix == "desk-edge" { "desk-frame".to_string() } else { format!("{prefix}-frame") };
    let t = (FRAME_PX * scale).round().max(1.0) as u32;
    // Windows: undecorated windows keep a minimum height (~39 px), so the frame is one transparent,
    // click-through window over the whole screen, cut to its ring (clicks reach the apps inside).
    #[cfg(windows)]
    {
        let w = match app.get_webview_window(&frame_label) {
            Some(w) => Some(w),
            None if on => WebviewWindowBuilder::new(app, &frame_label, WebviewUrl::App("desk-frame.html".into()))
                .title("OpenWises").decorations(false).transparent(true).always_on_top(true).skip_taskbar(true).resizable(false)
                .focused(false).shadow(false).visible(false).build().ok(),
            None => None,
        };
        if let Some(w) = w {
            if !on { let _ = w.hide(); return; }
            let _ = w.set_position(PhysicalPosition::new(pos.x, pos.y));
            let _ = w.set_size(PhysicalSize::new(size.width, size.height));
            let _ = w.show();
            let _ = w.set_ignore_cursor_events(true);
            tool_window(&w, true);
            ring_region(&w, size.width as i32, size.height as i32, t as i32);
        }
        return;
    }
    #[allow(unreachable_code)]
    for e in EDGES {
        let l = label(e);
        let w = match app.get_webview_window(&l) {
            Some(w) => w,
            None if !on => continue,
            None => match WebviewWindowBuilder::new(app, &l, WebviewUrl::App("desk-edge.html".into()))
                .title("OpenWises").decorations(false).always_on_top(true).skip_taskbar(true).resizable(false)
                .min_inner_size(1.0, 1.0)
                .focused(false).shadow(false).visible(false).visible_on_all_workspaces(true).build() { Ok(w) => w, Err(_) => continue },
        };
        if !on { let _ = w.hide(); continue; }
        let (x, y, ww, hh) = match e {
            "top" => (pos.x, pos.y, size.width, t),
            "bottom" => (pos.x, pos.y + size.height as i32 - t as i32, size.width, t),
            "left" => (pos.x, pos.y, t, size.height),
            _ => (pos.x + size.width as i32 - t as i32, pos.y, t, size.height),
        };
        let _ = w.set_position(PhysicalPosition::new(x, y));
        let _ = w.set_size(PhysicalSize::new(ww, hh));
        let _ = w.show();
        let _ = w.set_ignore_cursor_events(true);
    }
}

/// Windows: a tool window that never takes the focus (not in Alt-Tab or the taskbar; clicks on the
/// pill's buttons still work without activating it).
#[cfg(windows)]
fn tool_window(w: &tauri::WebviewWindow, no_activate: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};
    if let Ok(h) = w.hwnd() {
        unsafe {
            let hwnd = h.0 as _;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let na = if no_activate { WS_EX_NOACTIVATE as isize } else { 0 };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW as isize | na) & !(WS_EX_APPWINDOW as isize));
        }
    }
}
#[cfg(windows)]
fn ring_region(w: &tauri::WebviewWindow, width: i32, height: i32, t: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF};
    if let Ok(h) = w.hwnd() {
        unsafe {
            let outer = CreateRectRgn(0, 0, width, height);
            let inner = CreateRectRgn(t, t, width - t, height - t);
            CombineRgn(outer, outer, inner, RGN_DIFF);
            DeleteObject(inner as _);
            // The system owns the region after SetWindowRgn.
            SetWindowRgn(h.0 as _, outer, 1);
        }
    }
}

#[cfg(not(windows))]
fn tool_window(_w: &tauri::WebviewWindow, _no_activate: bool) {}

/// The corner window: shown while an action executes or a question is open, else hidden.
pub fn place_pill(app: &AppHandle, asking: bool) {
    if cfg!(target_os = "linux") { return; }
    ASKING.store(asking, Ordering::SeqCst);
    // 0.3.39: while the window bar shows (it has 停止), the corner indicator is only for questions.
    let want = asking || (EXEC.load(Ordering::SeqCst) && super::guide::rect().is_none());
    let pill = match app.get_webview_window(PILL) {
        Some(w) => w,
        None if !want => return,
        None => {
            let lang = lang_cell().lock().unwrap().clone();
            match WebviewWindowBuilder::new(app, PILL, WebviewUrl::App(format!("desk-pill.html?lang={lang}").into()))
                .title("OpenWises").decorations(false).always_on_top(true).skip_taskbar(true).resizable(false)
                .min_inner_size(1.0, 1.0)
                .focused(false).shadow(false).visible(false).visible_on_all_workspaces(true).build() { Ok(w) => w, Err(_) => return }
        }
    };
    if !want { let _ = pill.hide(); return; }
    let Ok(Some(mon)) = app.primary_monitor() else { return };
    let (pos, size, scale) = (*mon.position(), *mon.size(), mon.scale_factor());
    let (w, h) = if asking { (ASK_W, ASK_H) } else { (CORNER_W, CORNER_H) };
    let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
    // Top-right corner: below the macOS menu bar; on Windows just inside the screen edge.
    let top = if cfg!(target_os = "macos") { 34.0 } else { 10.0 };
    let x = pos.x + size.width as i32 - pw as i32 - (10.0 * scale) as i32;
    let y = pos.y + (top * scale) as i32;
    let _ = pill.set_size(PhysicalSize::new(pw, ph));
    let _ = pill.set_position(PhysicalPosition::new(x, y));
    let _ = pill.show();
    // After show: the window style is final then. It never takes the focus (允许 must leave the
    // user's app in front), and stays out of Alt-Tab and the taskbar.
    tool_window(&pill, true);
}

pub fn hide(app: &AppHandle) {
    EXEC.store(false, Ordering::SeqCst); ASKING.store(false, Ordering::SeqCst);
    for l in ["desk-ol-frame", "desk-ol-top", "desk-ol-bottom", "desk-ol-left", "desk-ol-right", super::guide::CURSOR, super::guide::BAR] { if let Some(w) = app.get_webview_window(l) { let _ = w.close(); } }
    if let Some(w) = app.get_webview_window("desk-frame") { let _ = w.close(); }
    for e in EDGES { if let Some(w) = app.get_webview_window(&label(e)) { let _ = w.close(); } }
    if let Some(w) = app.get_webview_window(PILL) { let _ = w.close(); }
}
