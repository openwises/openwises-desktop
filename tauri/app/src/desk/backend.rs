//! 本机操作 OS backends: screenshot, input, the app in front, secure input and screen lock.
//! macOS (Core Graphics) and Windows (GDI / SendInput); everything else reports unsupported.
//! A fake backend (debug builds, OPENWISES_DESK_FAKE=1) drives the Linux end-to-end test.
use super::apps::{self, AppWin, Browser};
use super::policy::Front;

/// One captured screen: BGRA rows (top-down) plus the size of the input coordinate space.
pub struct Capture { pub w: u32, pub h: u32, pub bgra: Vec<u8>, pub input_w: u32, pub input_h: u32 }

pub trait Backend: Send + Sync {
    /// The input coordinate space (macOS points, Windows physical pixels).
    fn screen(&self) -> Result<(u32, u32), String>;
    fn capture(&self) -> Result<Capture, String>;
    fn click(&self, x: i32, y: i32, button: &str, double: bool) -> Result<(), String>;
    fn move_to(&self, x: i32, y: i32) -> Result<(), String>;
    fn type_text(&self, text: &str) -> Result<(), String>;
    fn key(&self, keys: &str) -> Result<(), String>;
    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String>;
    fn front(&self) -> Front;
    /// 0.3.39: the window in front (x, y, w, h) in input units, for the bar and the outline.
    fn front_rect(&self) -> Option<(i32, i32, i32, i32)> { None }
    /// 0.3.39: the pointer now (input units), for take-control.
    fn cursor(&self) -> Option<(i32, i32)> { None }
    /// A password field (or the OS secure input mode) has the keyboard focus.
    fn secure_input(&self) -> bool;
    fn locked(&self) -> bool;
    /// Esc is held down right now (polled while active: stops at once).
    fn esc_down(&self) -> bool;
    /// 0.3.38: the OS permissions 本机操作 needs (None = not needed on this system).
    fn perms(&self) -> Perms { Perms::default() }
    /// macOS: Screen Recording as the system sees it right now (granted in Settings while this
    /// process still gets "denied" until it is reopened). None = unknown.
    fn screen_live(&self) -> Option<bool> { None }
    /// Windows: the window in front runs with higher privileges than this app (UIPI drops input).
    fn front_elevated(&self) -> bool { false }
    /// macOS: after our window went out of the way, the app now on top gets the keyboard focus.
    fn activate_top(&self) {}
    fn list_apps(&self) -> Result<Vec<AppWin>, String> { Err("not available on this system".into()) }
    fn focus_app(&self, _app: &str, _title: &str) -> Result<String, String> { Err("not available on this system".into()) }
    fn open_url(&self, _url: &str, _browser: &str, _profile: &str) -> Result<String, String> { Err("not available on this system".into()) }
    fn open_app(&self, _app: &str) -> Result<String, String> { Err("not available on this system".into()) }
    /// `areas`: each display's usable area (menu bar and Dock excluded) in input units.
    fn window(&self, _action: &str, _app: &str, _title: &str, _areas: &[Area]) -> Result<String, String> { Err("not available on this system".into()) }
    /// A coarse picture of the screen, to tell whether an input changed anything (None = no capture).
    fn signature(&self) -> Option<Vec<u8>> { self.capture().ok().map(|c| signature(&c)) }
}

/// macOS Screen Recording and Accessibility (Some(false) = missing; None = not needed here).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Perms { pub screen: Option<bool>, pub accessibility: Option<bool> }

/// A display's usable area (x, y, w, h).
pub type Area = (i32, i32, i32, i32);

/// 64x40 cells of mean brightness (every 3rd pixel per cell): cheap, and blind to a blinking caret
/// or the pulsing indicator only below a cell's size.
pub fn signature(c: &Capture) -> Vec<u8> {
    const GW: usize = 64; const GH: usize = 40;
    let (w, h) = (c.w as usize, c.h as usize);
    if w == 0 || h == 0 { return vec![]; }
    let stride = c.bgra.len() / h;
    let mut out = Vec::with_capacity(GW * GH);
    for gy in 0..GH {
        for gx in 0..GW {
            let (x0, x1) = (gx * w / GW, ((gx + 1) * w / GW).max(gx * w / GW + 1).min(w));
            let (y0, y1) = (gy * h / GH, ((gy + 1) * h / GH).max(gy * h / GH + 1).min(h));
            let (mut sum, mut n) = (0u64, 0u64);
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 { let o = y * stride + x * 4; if o + 2 < c.bgra.len() { sum += (c.bgra[o] as u64 + 2 * c.bgra[o + 1] as u64 + c.bgra[o + 2] as u64) / 4; n += 1; } x += 3; }
                y += 3;
            }
            out.push(if n == 0 { 0 } else { (sum / n) as u8 });
        }
    }
    out
}

/// Some cell's brightness moved by 6 levels or more.
pub fn changed(a: &[u8], b: &[u8]) -> bool { a.len() != b.len() || a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) >= 6) }

/// The accessibility queries (UI Automation / AX) can be slow or hang in a busy app: they run on
/// their own thread and give up after 200 ms with `false`, so the action path never waits longer and
/// the existing secure-input check still decides.
pub const A11Y_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);
pub fn within<F: FnOnce() -> bool + Send + 'static>(limit: std::time::Duration, f: F) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    if std::thread::Builder::new().name("ow-desk-a11y".into()).spawn(move || { let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(false)); }).is_err() { return false; }
    rx.recv_timeout(limit).unwrap_or(false)
}

pub fn supported() -> bool { fake_on() || cfg!(any(target_os = "macos", windows)) }

pub fn fake_on() -> bool { cfg!(debug_assertions) && std::env::var("OPENWISES_DESK_FAKE").is_ok_and(|v| v == "1") }

pub fn get() -> Option<Box<dyn Backend>> {
    if fake_on() { return Some(Box::new(Fake)); }
    #[cfg(target_os = "macos")]
    { return Some(Box::new(mac::Mac)); }
    #[cfg(windows)]
    { return Some(Box::new(win::Win)); }
    #[allow(unreachable_code)]
    None
}

/// Downscales to `(w, h)` (box filter) and encodes PNG (RGB). Nothing is written to disk.
pub fn encode(c: &Capture, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let (sw, sh) = (c.w.max(1) as usize, c.h.max(1) as usize);
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let stride = c.bgra.len() / sh;
    if stride < sw * 4 { return Err("capture size".into()); }
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1).min(sh));
        for x in 0..w {
            let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1).min(sw));
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            // at most 3x3 samples per output pixel keeps 5K screens fast
            let sy = ((y1 - y0) / 3).max(1); let sx = ((x1 - x0) / 3).max(1);
            let mut yy = y0;
            while yy < y1 {
                let row = &c.bgra[yy * stride..];
                let mut xx = x0;
                while xx < x1 { let p = &row[xx * 4..xx * 4 + 4]; b += p[0] as u32; g += p[1] as u32; r += p[2] as u32; n += 1; xx += sx; }
                yy += sy;
            }
            let o = (y * w + x) * 3;
            rgb[o] = (r / n) as u8; rgb[o + 1] = (g / n) as u8; rgb[o + 2] = (b / n) as u8;
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

// ---------------------------------------------------------------- fake (e2e)
struct Fake;
impl Fake {
    fn log(&self, line: &str) {
        if let Ok(p) = std::env::var("OPENWISES_DESK_FAKE_LOG") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{line}"); }
        }
    }
    fn flag(name: &str) -> bool { std::env::var(name).ok().is_some_and(|p| std::path::Path::new(&p).exists()) }
    fn windows() -> Vec<AppWin> {
        let front = Fake.front().app;
        let mut v: Vec<AppWin> = [(front.as_str(), "Shopping list"), ("Google Chrome", "Amazon.com - Google Chrome - Work"), ("Google Chrome", "Inbox - Google Chrome - Personal"), ("Finder", "Downloads")]
            .iter().enumerate().map(|(z, (a, t))| AppWin { app: a.to_string(), title: t.to_string(), z, visible: true, pid: 100 + z as u32, id: z as u64 + 1, ..Default::default() }).collect();
        if !front.eq_ignore_ascii_case("notes") { v[0].title = String::new(); }
        v
    }
    fn profiles(b: Browser) -> Vec<(String, String)> {
        if b == Browser::Chrome { vec![("Default".into(), "Work".into()), ("Profile 1".into(), "Personal".into())] } else { vec![] }
    }
}

/// 0.3.38 (fake backend): our window was moved out of the way (front() then says Notes when the
/// e2e run puts OpenWises in front).
static FAKE_AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn fake_away(on: bool) {
    if FAKE_AWAY.swap(on, std::sync::atomic::Ordering::SeqCst) != on { Fake.log(if on { "away" } else { "back" }); }
}

pub fn fake_log(line: &str) { Fake.log(line); }
pub fn fake_profiles(b: Browser) -> Vec<(String, String)> { Fake::profiles(b) }
/// 去设置 on macOS: the permission request that also lists OpenWises in the pane.
#[cfg(target_os = "macos")]
pub fn mac_request(kind: &str) { mac::request(kind) }

/// e2e only (debug build, fake backend): sets or clears one of the fake backend's flag files.
pub fn fake_flag(name: &str, on: bool) -> Result<(), String> {
    if !fake_on() { return Err("fake backend off".into()); }
    let var = match name { "noax" => "OPENWISES_DESK_FAKE_NOAX", "noscreen" => "OPENWISES_DESK_FAKE_NOSCREEN", "esc" => "OPENWISES_DESK_FAKE_ESC", "lock" => "OPENWISES_DESK_FAKE_LOCK", "secure" => "OPENWISES_DESK_FAKE_SECURE", "take" => "OPENWISES_DESK_FAKE_TAKE", _ => return Err("flag".into()) };
    let p = std::env::var(var).map_err(|_| format!("{var} not set"))?;
    if on { std::fs::write(&p, b"1").map_err(|e| e.to_string()) } else { match std::fs::remove_file(&p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()), _ => Ok(()) } }
}
impl Backend for Fake {
    fn screen(&self) -> Result<(u32, u32), String> { Ok((1440, 900)) }
    fn capture(&self) -> Result<Capture, String> {
        let (w, h) = (2880u32, 1800u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h { for x in 0..w { let o = ((y * w + x) * 4) as usize; bgra[o] = (x * 255 / w) as u8; bgra[o + 1] = (y * 255 / h) as u8; bgra[o + 2] = 120; bgra[o + 3] = 255; } }
        self.log("screenshot");
        Ok(Capture { w, h, bgra, input_w: 1440, input_h: 900 })
    }
    fn click(&self, x: i32, y: i32, b: &str, d: bool) -> Result<(), String> { self.log(&format!("click {x} {y} {b} {d}")); Ok(()) }
    fn move_to(&self, x: i32, y: i32) -> Result<(), String> { self.log(&format!("move {x} {y}")); Ok(()) }
    fn type_text(&self, t: &str) -> Result<(), String> { self.log(&format!("type {}", t.chars().count())); Ok(()) }
    fn key(&self, k: &str) -> Result<(), String> { self.log(&format!("key {k}")); Ok(()) }
    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> { self.log(&format!("scroll {x} {y} {dx} {dy}")); Ok(()) }
    fn front_rect(&self) -> Option<(i32, i32, i32, i32)> { Some((200, 120, 1000, 640)) }
    fn cursor(&self) -> Option<(i32, i32)> {
        // e2e: the take flag file = the user moved the pointer inside the window.
        let took = std::env::var("OPENWISES_DESK_FAKE_TAKE").ok().is_some_and(|p| std::path::Path::new(&p).exists());
        Some(if took { (900, 500) } else { (210, 130) })
    }
    fn front(&self) -> Front {
        let app = std::env::var("OPENWISES_DESK_FAKE_APP").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| "Notes".into());
        let app = if app.to_lowercase().contains("openwises") && FAKE_AWAY.load(std::sync::atomic::Ordering::SeqCst) { "Notes".into() } else { app };
        Front { app, title: String::new() }
    }
    fn secure_input(&self) -> bool { Self::flag("OPENWISES_DESK_FAKE_SECURE") }
    fn locked(&self) -> bool { Self::flag("OPENWISES_DESK_FAKE_LOCK") }
    fn esc_down(&self) -> bool { Self::flag("OPENWISES_DESK_FAKE_ESC") }
    fn perms(&self) -> Perms { Perms { screen: Some(!Self::flag("OPENWISES_DESK_FAKE_NOSCREEN")), accessibility: Some(!Self::flag("OPENWISES_DESK_FAKE_NOAX")) } }
    fn screen_live(&self) -> Option<bool> {
        std::env::var("OPENWISES_DESK_FAKE_NOSCREEN").ok().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim() == "restart")
    }
    fn list_apps(&self) -> Result<Vec<AppWin>, String> { Ok(Self::windows()) }
    fn focus_app(&self, app: &str, title: &str) -> Result<String, String> {
        let wins = Self::windows();
        let w = apps::find(&wins, app, title).ok_or_else(|| format!("{app} has no open window; use open_app to start it"))?;
        self.log(&format!("focus_app {}", w.app));
        Ok(format!("focused {} - \"{}\"", w.app, w.title))
    }
    fn open_url(&self, url: &str, browser: &str, profile: &str) -> Result<String, String> {
        let plan = apps::plan_open(browser, profile, &Self::windows(), &Self::profiles)?;
        self.log(&format!("open_url {url} browser={} profile={}", plan.browser.map(|b| b.mac_app()).unwrap_or("default"), plan.profile_arg.as_deref().unwrap_or("-")));
        Ok(describe_open(&plan))
    }
    fn open_app(&self, app: &str) -> Result<String, String> { self.log(&format!("open_app {app}")); Ok(format!("opened {app}")) }
    fn window(&self, action: &str, app: &str, title: &str, _areas: &[Area]) -> Result<String, String> {
        let name = if app.is_empty() { self.front().app } else { apps::find(&Self::windows(), app, title).map(|w| w.app.clone()).ok_or_else(|| format!("{app} has no open window"))? };
        self.log(&format!("window {action} {name}"));
        Ok(format!("{action}: {name}"))
    }
    fn signature(&self) -> Option<Vec<u8>> { None }
}

/// The open_url result line for the agent: browser, profile and window used.
pub fn describe_open(p: &apps::Plan) -> String {
    let b = p.browser.map(|b| b.mac_app()).unwrap_or("the default browser");
    let mut s = format!("opened in {b}");
    if let Some(n) = &p.profile_name { s.push_str(&format!(", profile \"{n}\"")); }
    match &p.window { Some(w) if !w.is_empty() => s.push_str(&format!(", new tab in the window \"{w}\"")), _ => s.push_str(", new tab in its front window (or a new window)") }
    s
}

// ---------------------------------------------------------------- key names
/// Named keys: (macOS virtual key code, Windows virtual key).
pub fn named_key(k: &str) -> Option<(u16, u16)> {
    Some(match k {
        "enter" | "return" => (0x24, 0x0D), "tab" => (0x30, 0x09), "escape" | "esc" => (0x35, 0x1B), "backspace" => (0x33, 0x08),
        "delete" => (0x75, 0x2E), "space" => (0x31, 0x20), "up" => (0x7E, 0x26), "down" => (0x7D, 0x28), "left" => (0x7B, 0x25),
        "right" => (0x7C, 0x27), "home" => (0x73, 0x24), "end" => (0x77, 0x23), "pageup" => (0x74, 0x21), "pagedown" => (0x79, 0x22),
        "f1" => (0x7A, 0x70), "f2" => (0x78, 0x71), "f3" => (0x63, 0x72), "f4" => (0x76, 0x73), "f5" => (0x60, 0x74), "f6" => (0x61, 0x75),
        "f7" => (0x62, 0x76), "f8" => (0x64, 0x77), "f9" => (0x65, 0x78), "f10" => (0x6D, 0x79), "f11" => (0x67, 0x7A), "f12" => (0x6F, 0x7B),
        _ => return None,
    })
}

/// US-layout macOS key codes for letters, digits and punctuation.
pub fn mac_char_key(c: char) -> Option<u16> {
    const MAP: &[(char, u16)] = &[('a', 0x00), ('s', 0x01), ('d', 0x02), ('f', 0x03), ('h', 0x04), ('g', 0x05), ('z', 0x06), ('x', 0x07), ('c', 0x08), ('v', 0x09),
        ('b', 0x0B), ('q', 0x0C), ('w', 0x0D), ('e', 0x0E), ('r', 0x0F), ('y', 0x10), ('t', 0x11), ('1', 0x12), ('2', 0x13), ('3', 0x14), ('4', 0x15),
        ('6', 0x16), ('5', 0x17), ('=', 0x18), ('9', 0x19), ('7', 0x1A), ('-', 0x1B), ('8', 0x1C), ('0', 0x1D), (']', 0x1E), ('o', 0x1F), ('u', 0x20),
        ('[', 0x21), ('i', 0x22), ('p', 0x23), ('l', 0x25), ('j', 0x26), ('\'', 0x27), ('k', 0x28), (';', 0x29), ('\\', 0x2A), (',', 0x2B), ('/', 0x2C),
        ('n', 0x2D), ('m', 0x2E), ('.', 0x2F), ('`', 0x32)];
    MAP.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
}

/// Splits `cmd+shift+t` into (modifiers, key).
pub fn split_keys(k: &str) -> (Vec<&str>, &str) {
    let parts: Vec<&str> = k.split('+').map(|p| p.trim()).collect();
    let (last, mods) = parts.split_last().map(|(l, m)| (*l, m.to_vec())).unwrap_or(("", vec![]));
    (mods, last)
}

// ---------------------------------------------------------------- macOS
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::display::CGDisplay;
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" { fn IsSecureEventInputEnabled() -> bool; }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    }

    pub struct Mac;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> core_foundation::base::CFTypeRef;
        fn AXUIElementCopyAttributeValue(e: core_foundation::base::CFTypeRef, attr: core_foundation::string::CFStringRef, value: *mut core_foundation::base::CFTypeRef) -> i32;
        // 0.3.38: permissions and windows of other apps
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        fn AXUIElementCreateApplication(pid: i32) -> core_foundation::base::CFTypeRef;
        fn AXUIElementSetAttributeValue(e: core_foundation::base::CFTypeRef, attr: core_foundation::string::CFStringRef, value: core_foundation::base::CFTypeRef) -> i32;
        fn AXUIElementPerformAction(e: core_foundation::base::CFTypeRef, action: core_foundation::string::CFStringRef) -> i32;
        fn AXValueCreate(kind: u32, value: *const std::ffi::c_void) -> core_foundation::base::CFTypeRef;
        fn AXValueGetValue(v: core_foundation::base::CFTypeRef, kind: u32, out: *mut std::ffi::c_void) -> bool;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    const AX_POINT: u32 = 1;
    const AX_SIZE: u32 = 2;
    type CF = core_foundation::base::CFType;

    pub fn ax_trusted() -> bool { unsafe { AXIsProcessTrusted() } }
    pub fn screen_trusted() -> bool { unsafe { CGPreflightScreenCaptureAccess() } }
    /// 去设置: also puts OpenWises in the list of the pane (the system may show its own prompt once).
    pub fn request(kind: &str) {
        unsafe {
            if kind == "screen" { let _ = CGRequestScreenCaptureAccess(); return; }
            let k = CFString::new("AXTrustedCheckOptionPrompt");
            let d = CFDictionary::from_CFType_pairs(&[(k, CFBoolean::true_value())]);
            let _ = AXIsProcessTrustedWithOptions(d.as_concrete_TypeRef());
        }
    }
    fn ax_get(e: &CF, attr: &str) -> Option<CF> {
        let mut v: core_foundation::base::CFTypeRef = std::ptr::null();
        let r = unsafe { AXUIElementCopyAttributeValue(e.as_CFTypeRef(), CFString::new(attr).as_concrete_TypeRef(), &mut v) };
        if r != 0 || v.is_null() { return None; }
        Some(unsafe { CF::wrap_under_create_rule(v) })
    }
    fn ax_set(e: &CF, attr: &str, v: &CF) -> bool { unsafe { AXUIElementSetAttributeValue(e.as_CFTypeRef(), CFString::new(attr).as_concrete_TypeRef(), v.as_CFTypeRef()) == 0 } }
    fn ax_bool(e: &CF, attr: &str, on: bool) -> bool { ax_set(e, attr, &(if on { CFBoolean::true_value() } else { CFBoolean::false_value() }).as_CFType()) }
    fn ax_raise(e: &CF) -> bool { unsafe { AXUIElementPerformAction(e.as_CFTypeRef(), CFString::new("AXRaise").as_concrete_TypeRef()) == 0 } }
    fn ax_str(e: &CF, attr: &str) -> String { ax_get(e, attr).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default() }
    fn ax_app(pid: u32) -> Option<CF> { let a = unsafe { AXUIElementCreateApplication(pid as i32) }; if a.is_null() { None } else { Some(unsafe { CF::wrap_under_create_rule(a) }) } }
    fn ax_windows(app: &CF) -> Vec<CF> {
        let Some(v) = ax_get(app, "AXWindows") else { return vec![] };
        if v.type_of() != core_foundation::array::CFArray::<CF>::type_id() { return vec![]; }
        let arr: core_foundation::array::CFArray<CF> = unsafe { core_foundation::array::CFArray::wrap_under_get_rule(v.as_CFTypeRef() as core_foundation::array::CFArrayRef) };
        arr.iter().map(|w| (*w).clone()).collect()
    }
    fn ax_frame(w: &CF) -> Option<(f64, f64, f64, f64)> {
        let (mut p, mut s) = (CGPoint::new(0.0, 0.0), core_graphics::geometry::CGSize::new(0.0, 0.0));
        let pv = ax_get(w, "AXPosition")?; let sv = ax_get(w, "AXSize")?;
        unsafe {
            if !AXValueGetValue(pv.as_CFTypeRef(), AX_POINT, &mut p as *mut _ as *mut std::ffi::c_void) || !AXValueGetValue(sv.as_CFTypeRef(), AX_SIZE, &mut s as *mut _ as *mut std::ffi::c_void) { return None; }
        }
        Some((p.x, p.y, s.width, s.height))
    }
    fn ax_set_frame(w: &CF, a: super::Area) -> bool {
        let p = CGPoint::new(a.0 as f64, a.1 as f64);
        let s = core_graphics::geometry::CGSize::new(a.2 as f64, a.3 as f64);
        unsafe {
            let pv = AXValueCreate(AX_POINT, &p as *const _ as *const std::ffi::c_void);
            let sv = AXValueCreate(AX_SIZE, &s as *const _ as *const std::ffi::c_void);
            if pv.is_null() || sv.is_null() { return false; }
            let (pv, sv) = (CF::wrap_under_create_rule(pv), CF::wrap_under_create_rule(sv));
            // position, size, position again (a window clamped by the old screen edge moves first)
            let ok = ax_set(w, "AXPosition", &pv) & ax_set(w, "AXSize", &sv);
            ax_set(w, "AXPosition", &pv);
            ok
        }
    }
    /// The app's window to act on: the one whose title has `title`, else its focused / main window.
    fn ax_pick(app: &CF, title: &str) -> Option<CF> {
        let t = title.trim().to_lowercase();
        if !t.is_empty() { if let Some(w) = ax_windows(app).into_iter().find(|w| ax_str(w, "AXTitle").to_lowercase().contains(&t)) { return Some(w); } }
        ax_get(app, "AXFocusedWindow").or_else(|| ax_get(app, "AXMainWindow")).or_else(|| ax_windows(app).into_iter().next())
    }
    /// All windows (every Space, minimized too), front to back; not this app's own.
    fn windows_all() -> Vec<AppWin> {
        use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionAll};
        let Some(list) = copy_window_info(kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID) else { return vec![] };
        let me = std::process::id();
        let mut out: Vec<AppWin> = vec![];
        for i in 0..list.len() {
            let Some(item) = list.get(i) else { continue };
            let d: CFDictionary<CFString, CF> = unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
            let num = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
            let get_str = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
            if num("kCGWindowLayer").unwrap_or(1) != 0 { continue; }
            let pid = num("kCGWindowOwnerPID").unwrap_or(0) as u32;
            let app = get_str("kCGWindowOwnerName");
            if pid == me || app.is_empty() || app == "Window Server" || app == "Dock" { continue; }
            let size = d.find(CFString::new("kCGWindowBounds")).filter(|v| v.type_of() == CFDictionary::<CFString, CF>::type_id()).map(|b| {
                let b: CFDictionary<CFString, CF> = unsafe { CFDictionary::wrap_under_get_rule(b.as_CFTypeRef() as CFDictionaryRef) };
                let g = |k: &str| b.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(0.0);
                (g("Width"), g("Height"))
            }).unwrap_or((0.0, 0.0));
            if size.0 < 80.0 || size.1 < 60.0 { continue; }
            let on = d.find(CFString::new("kCGWindowIsOnscreen")).and_then(|v| v.downcast::<CFBoolean>()).is_some_and(|b| bool::from(b));
            let title = get_str("kCGWindowName");
            if !on && title.is_empty() { continue; } // off-screen helper windows
            let z = out.len();
            out.push(AppWin { app, title, z, visible: on, minimized: false, current_desktop: None, profile: None, pid, id: num("kCGWindowNumber").unwrap_or(0) as u64, exe: String::new() });
        }
        out
    }
    /// The app on top (first visible normal window) gets the focus.
    fn activate_pid(pid: u32) -> bool { ax_app(pid).is_some_and(|a| ax_bool(&a, "AXFrontmost", true)) }
    fn open(args: &[&str]) -> Result<(), String> {
        let st = std::process::Command::new("/usr/bin/open").args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map_err(|e| e.to_string())?;
        if st.success() { Ok(()) } else { Err(format!("open exited with {}", st.code().unwrap_or(-1))) }
    }
    fn focus_win(w: &AppWin, title: &str) -> Result<String, String> {
        let app = ax_app(w.pid).ok_or("accessibility")?;
        let win = ax_pick(&app, if title.is_empty() { &w.title } else { title });
        if let Some(win) = &win { ax_bool(win, "AXMinimized", false); }
        let front = ax_bool(&app, "AXFrontmost", true);
        if let Some(win) = &win { ax_raise(win); ax_bool(win, "AXMain", true); }
        if !front { return Err(format!("macOS did not bring {} to the front", w.app)); }
        Ok(format!("focused {} - \"{}\"", w.app, win.as_ref().map(|x| ax_str(x, "AXTitle")).unwrap_or_default()))
    }
    /// The focused element (any app with accessibility, Chromium/Electron included) is a secure text
    /// field: role/subrole AXSecureTextField. Needs the Accessibility permission (input needs it too).
    fn ax_secure_focus() -> bool {
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() { return false; }
            let sys = core_foundation::base::CFType::wrap_under_create_rule(sys);
            let mut focused: core_foundation::base::CFTypeRef = std::ptr::null();
            if AXUIElementCopyAttributeValue(sys.as_CFTypeRef(), CFString::new("AXFocusedUIElement").as_concrete_TypeRef(), &mut focused) != 0 || focused.is_null() { return false; }
            let focused = core_foundation::base::CFType::wrap_under_create_rule(focused);
            ["AXSubrole", "AXRole"].iter().any(|k| {
                let mut v: core_foundation::base::CFTypeRef = std::ptr::null();
                if AXUIElementCopyAttributeValue(focused.as_CFTypeRef(), CFString::new(k).as_concrete_TypeRef(), &mut v) != 0 || v.is_null() { return false; }
                core_foundation::base::CFType::wrap_under_create_rule(v).downcast::<CFString>().is_some_and(|s| s.to_string() == "AXSecureTextField")
            })
        }
    }
    fn src() -> Result<CGEventSource, String> { CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "event source".to_string()) }
    fn post(e: CGEvent) { e.post(CGEventTapLocation::HID); }
    fn mods(m: &[&str]) -> CGEventFlags {
        let mut f = CGEventFlags::empty();
        for x in m { f |= match *x { "cmd" | "command" | "meta" | "win" => CGEventFlags::CGEventFlagCommand, "ctrl" | "control" => CGEventFlags::CGEventFlagControl,
            "alt" | "option" => CGEventFlags::CGEventFlagAlternate, "shift" => CGEventFlags::CGEventFlagShift, _ => CGEventFlags::empty() }; }
        f
    }

    impl Backend for Mac {
        fn screen(&self) -> Result<(u32, u32), String> { let b = CGDisplay::main().bounds(); Ok((b.size.width as u32, b.size.height as u32)) }
        fn capture(&self) -> Result<Capture, String> {
            let (iw, ih) = self.screen()?;
            let img = CGDisplay::main().image().ok_or("screen recording permission")?;
            let (w, h, stride) = (img.width() as u32, img.height() as u32, img.bytes_per_row());
            let data = img.data();
            let bytes = data.bytes();
            if img.bits_per_pixel() != 32 || bytes.len() < stride * h as usize { return Err("pixel format".into()); }
            let mut bgra = Vec::with_capacity(w as usize * h as usize * 4);
            for y in 0..h as usize { bgra.extend_from_slice(&bytes[y * stride..y * stride + w as usize * 4]); }
            Ok(Capture { w, h, bgra, input_w: iw, input_h: ih })
        }
        fn click(&self, x: i32, y: i32, button: &str, double: bool) -> Result<(), String> {
            let p = CGPoint::new(x as f64, y as f64);
            let (down, up, b) = match button { "right" => (CGEventType::RightMouseDown, CGEventType::RightMouseUp, CGMouseButton::Right),
                "middle" => (CGEventType::OtherMouseDown, CGEventType::OtherMouseUp, CGMouseButton::Center), _ => (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, CGMouseButton::Left) };
            self.move_to(x, y)?;
            for n in 1..=(if double { 2 } else { 1 }) {
                for t in [down, up] {
                    let e = CGEvent::new_mouse_event(src()?, t, p, b).map_err(|_| "mouse event")?;
                    e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, n);
                    post(e);
                }
            }
            Ok(())
        }
        fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
            post(CGEvent::new_mouse_event(src()?, CGEventType::MouseMoved, CGPoint::new(x as f64, y as f64), CGMouseButton::Left).map_err(|_| "mouse event")?);
            Ok(())
        }
        fn type_text(&self, text: &str) -> Result<(), String> {
            let chars: Vec<char> = text.chars().collect();
            for chunk in chars.chunks(16) {
                let s: String = chunk.iter().collect();
                for down in [true, false] {
                    let e = CGEvent::new_keyboard_event(src()?, 0, down).map_err(|_| "key event")?;
                    e.set_string(&s);
                    post(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            Ok(())
        }
        fn key(&self, keys: &str) -> Result<(), String> {
            let (m, k) = split_keys(keys);
            let code = named_key(k).map(|(m, _)| m).or_else(|| k.chars().next().and_then(mac_char_key)).ok_or("key")?;
            for down in [true, false] {
                let e = CGEvent::new_keyboard_event(src()?, code, down).map_err(|_| "key event")?;
                e.set_flags(mods(&m));
                post(e);
            }
            Ok(())
        }
        fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> {
            self.move_to(x, y)?;
            post(CGEvent::new_scroll_event(src()?, ScrollEventUnit::LINE, 2, dy, dx, 0).map_err(|_| "scroll event")?);
            Ok(())
        }
        fn front(&self) -> Front {
            use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly};
            let Some(list) = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID) else { return Front::default() };
            for i in 0..list.len() {
                let Some(item) = list.get(i) else { continue };
                let d: CFDictionary<CFString, core_foundation::base::CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
                let get_str = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
                let layer = d.find(CFString::new("kCGWindowLayer")).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64()).unwrap_or(1);
                if layer != 0 { continue; }
                return Front { app: get_str("kCGWindowOwnerName"), title: get_str("kCGWindowName") };
            }
            Front::default()
        }
        fn front_rect(&self) -> Option<(i32, i32, i32, i32)> {
            use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly};
            let list = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID)?;
            for i in 0..list.len() {
                let Some(item) = list.get(i) else { continue };
                let d: CFDictionary<CFString, core_foundation::base::CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
                let layer = d.find(CFString::new("kCGWindowLayer")).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64()).unwrap_or(1);
                if layer != 0 { continue; }
                let b = d.find(CFString::new("kCGWindowBounds"))?;
                let bd: CFDictionary<CFString, core_foundation::base::CFType> = unsafe { CFDictionary::wrap_under_get_rule(b.as_CFTypeRef() as CFDictionaryRef) };
                let n = |k: &str| bd.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).map(|f| f as i32);
                return Some((n("X")?, n("Y")?, n("Width")?, n("Height")?));
            }
            None
        }
        fn cursor(&self) -> Option<(i32, i32)> { let e = CGEvent::new(src().ok()?).ok()?; let p = e.location(); Some((p.x as i32, p.y as i32)) }
        fn secure_input(&self) -> bool { (unsafe { IsSecureEventInputEnabled() }) || within(A11Y_TIMEOUT, ax_secure_focus) }
        fn locked(&self) -> bool {
            let r = unsafe { CGSessionCopyCurrentDictionary() };
            if r.is_null() { return true; }
            let d: CFDictionary<CFString, core_foundation::base::CFType> = unsafe { CFDictionary::wrap_under_create_rule(r) };
            d.find(CFString::new("CGSSessionScreenIsLocked")).and_then(|v| v.downcast::<CFBoolean>()).is_some_and(|b| bool::from(b))
        }
        fn esc_down(&self) -> bool { unsafe { CGEventSourceKeyState(0, 0x35) } }
        fn perms(&self) -> Perms { Perms { screen: Some(screen_trusted()), accessibility: Some(ax_trusted()) } }
        /// Other apps' window titles are readable only with Screen Recording, and this is asked
        /// of the window server every time (the preflight answer stays cached in this process).
        fn screen_live(&self) -> Option<bool> {
            use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly};
            let list = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID)?;
            let me = std::process::id() as i64;
            let mut others = false;
            for i in 0..list.len() {
                let Some(item) = list.get(i) else { continue };
                let d: CFDictionary<CFString, CF> = unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
                let num = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
                if num("kCGWindowLayer").unwrap_or(1) != 0 || num("kCGWindowOwnerPID").unwrap_or(me) == me { continue; }
                let owner = d.find(CFString::new("kCGWindowOwnerName")).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
                if owner == "Dock" || owner == "Window Server" { continue; }
                others = true;
                if d.find(CFString::new("kCGWindowName")).is_some() { return Some(true); }
            }
            if others { Some(false) } else { None }
        }
        fn activate_top(&self) { if let Some(w) = windows_all().into_iter().find(|w| w.visible) { activate_pid(w.pid); } }
        fn list_apps(&self) -> Result<Vec<AppWin>, String> {
            let mut w = windows_all();
            // Safari 17+: a profile's window title starts with its name ("Work — Page")
            for x in w.iter_mut() { if x.app == "Safari" { if let Some((p, _)) = x.title.split_once(" — ") { if !p.is_empty() && p.chars().count() <= 30 { x.profile = Some(p.to_string()); } } } }
            Ok(w)
        }
        fn focus_app(&self, app: &str, title: &str) -> Result<String, String> {
            let wins = windows_all();
            let w = apps::find(&wins, app, title).ok_or_else(|| format!("{app} has no open window; use open_app to start it"))?;
            focus_win(w, title)
        }
        fn open_url(&self, url: &str, browser: &str, profile: &str) -> Result<String, String> {
            let mut wins = self.list_apps()?;
            apps::annotate(&mut wins, &apps::profiles_on_disk);
            let plan = apps::plan_open(browser, profile, &wins, &apps::profiles_on_disk)?;
            match (plan.browser, plan.profile_arg.as_deref()) {
                (None, _) => open(&[url])?,
                (Some(Browser::Safari), Some(_)) => {
                    // that profile's window first, then the page opens in it as a new tab
                    let w = wins.iter().find(|w| w.app == "Safari" && Some(&w.title) == plan.window.as_ref()).ok_or("Safari window")?;
                    focus_win(w, &w.title)?;
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    open(&["-a", "Safari", url])?
                }
                (Some(b @ Browser::Firefox), Some(p)) => open(&["-n", "-a", b.mac_app(), "--args", "-P", p, "-new-tab", url])?,
                (Some(b), Some(dir)) => { let arg = format!("--profile-directory={dir}"); open(&["-n", "-a", b.mac_app(), "--args", &arg, url])? }
                (Some(b), None) => {
                    // the browser's front window gets the new tab
                    if let Some(w) = wins.iter().filter(|w| Browser::of_app(&w.app) == Some(b)).min_by_key(|w| w.z) { let _ = activate_pid(w.pid); }
                    open(&["-a", b.mac_app(), url])?
                }
            }
            Ok(describe_open(&plan))
        }
        fn open_app(&self, app: &str) -> Result<String, String> {
            let name = Browser::of_app(app).map(|b| b.mac_app().to_string()).unwrap_or_else(|| app.to_string());
            open(&["-a", &name]).map_err(|_| format!("no app named \"{app}\" was found"))?;
            Ok(format!("opened {name}"))
        }
        fn window(&self, action: &str, app: &str, title: &str, areas: &[super::Area]) -> Result<String, String> {
            let wins = windows_all();
            let w = if app.is_empty() { wins.iter().find(|w| w.visible).ok_or("no window in front")? } else { apps::find(&wins, app, title).ok_or_else(|| format!("{app} has no open window"))? };
            let axa = ax_app(w.pid).ok_or("accessibility")?;
            let win = ax_pick(&axa, if title.is_empty() { &w.title } else { title }).ok_or_else(|| format!("{}: its window cannot be controlled", w.app))?;
            let name = format!("{} - \"{}\"", w.app, ax_str(&win, "AXTitle"));
            match action {
                "minimize" => { if !ax_bool(&win, "AXMinimized", true) { return Err(format!("{name} cannot be minimized")); } Ok(format!("minimized {name}")) }
                "restore" => { ax_bool(&win, "AXMinimized", false); focus_win(w, title)?; Ok(format!("restored {name}")) }
                "maximize" => {
                    ax_bool(&win, "AXMinimized", false);
                    focus_win(w, title)?;
                    let (x, y, ww, wh) = ax_frame(&win).unwrap_or((0.0, 0.0, 0.0, 0.0));
                    let (cx, cy) = ((x + ww / 2.0) as i32, (y + wh / 2.0) as i32);
                    let a = areas.iter().find(|a| cx >= a.0 && cx < a.0 + a.2 && cy >= a.1 && cy < a.1 + a.3).or(areas.first()).copied().ok_or("no display")?;
                    if !ax_set_frame(&win, a) { return Err(format!("{name} cannot be resized")); }
                    let got = ax_frame(&win).map(|f| format!(" ({}x{})", f.2 as i32, f.3 as i32)).unwrap_or_default();
                    Ok(format!("maximized {name} to the screen's usable area{got}"))
                }
                "move-to-current-desktop" => { focus_win(w, title)?; Ok(format!("focused {name}; macOS switches to the window's Space (moving windows between Spaces is not possible)")) }
                _ => { focus_win(w, title)?; Ok(format!("focused {name}")) }
            }
        }
    }
}

// ---------------------------------------------------------------- Windows
#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME, DESKTOP_READOBJECTS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub struct Win;

    /// UI Automation: the focused element is a password field (Chromium/Electron, WPF, UWP...).
    fn uia_password() -> bool {
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
        use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let r = (|| -> windows::core::Result<bool> {
                let a: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                Ok(a.GetFocusedElement()?.CurrentIsPassword()?.as_bool())
            })().unwrap_or(false);
            if init { CoUninitialize(); }
            r
        }
    }

    fn session_locked() -> bool {
        use windows_sys::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION};
        unsafe {
            let mut buf: windows_sys::core::PWSTR = std::ptr::null_mut();
            let mut n = 0u32;
            if WTSQuerySessionInformationW(std::ptr::null_mut(), WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buf, &mut n) == 0 || buf.is_null() { return false; }
            let info = &*(buf as *const WTSINFOEXW);
            // WTS_SESSIONSTATE_LOCK = 0, WTS_SESSIONSTATE_UNLOCK = 1
            let locked = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags == 0;
            WTSFreeMemory(buf as _);
            locked
        }
    }
    const ES_PASSWORD: i32 = 0x20;

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if n as usize == inputs.len() { Ok(()) } else { Err("input blocked (another desktop or UAC prompt?)".into()) }
    }
    fn mouse(flags: u32, dx: i32, dy: i32, data: i32) -> INPUT {
        INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }
    fn key_in(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }
    fn abs(x: i32, y: i32) -> (i32, i32) {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1), GetSystemMetrics(SM_CYSCREEN).max(1)) };
        ((x * 65535 + w / 2) / (w - 1).max(1), (y * 65535 + h / 2) / (h - 1).max(1))
    }
    fn wide(buf: &[u16]) -> String { String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())]) }
    fn wz(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

    // ------------------------------------------------ 0.3.38: windows, browsers, privileges
    use windows_sys::Win32::Foundation::{HANDLE, LPARAM, BOOL};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenProcessToken};
    use windows::Win32::UI::Shell::IVirtualDesktopManager;

    /// The full path of a process's executable ("" when it cannot be read).
    fn proc_path(pid: u32) -> String {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() { return String::new(); }
            let mut buf = [0u16; 1024]; let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(h);
            if ok { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() }
        }
    }
    fn file_name(path: &str) -> String { path.rsplit('\\').next().unwrap_or("").to_string() }
    fn title_of(h: HWND) -> String { let mut t = [0u16; 512]; let n = unsafe { GetWindowTextW(h, t.as_mut_ptr(), t.len() as i32) }; String::from_utf16_lossy(&t[..n.max(0) as usize]) }
    fn pid_of(h: HWND) -> u32 { let mut pid = 0u32; unsafe { GetWindowThreadProcessId(h, &mut pid); } pid }
    /// Token elevation of a process: None when the token cannot be read (a higher-integrity process).
    fn elevated_handle(h: HANDLE) -> Option<bool> {
        unsafe {
            let mut tok: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(h, TOKEN_QUERY, &mut tok) == 0 { return None; }
            let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 }; let mut n = 0u32;
            let ok = GetTokenInformation(tok, TokenElevation, &mut e as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut n) != 0;
            CloseHandle(tok);
            ok.then_some(e.TokenIsElevated != 0)
        }
    }
    fn pid_elevated(pid: u32) -> Option<bool> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() { return None; }
            let r = elevated_handle(h);
            CloseHandle(h);
            r
        }
    }
    /// The shell's virtual desktop manager (None when COM / the shell is not there).
    fn with_vdm<R>(f: impl FnOnce(Option<&IVirtualDesktopManager>) -> R) -> R {
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
        use windows::Win32::UI::Shell::VirtualDesktopManager;
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let m: Option<IVirtualDesktopManager> = CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok();
            let r = f(m.as_ref());
            drop(m);
            if init { CoUninitialize(); }
            r
        }
    }
    fn wh(h: HWND) -> windows::Win32::Foundation::HWND { windows::Win32::Foundation::HWND(h as _) }
    fn on_current(m: Option<&IVirtualDesktopManager>, h: HWND) -> Option<bool> { m.and_then(|m| unsafe { m.IsWindowOnCurrentVirtualDesktop(wh(h)) }.ok()).map(|b| b.as_bool()) }
    unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL { (*(l as *mut Vec<usize>)).push(h as usize); 1 }
    /// Top-level app windows, front to back (other virtual desktops included; not our own).
    fn windows_all(m: Option<&IVirtualDesktopManager>) -> Vec<AppWin> {
        let mut hs: Vec<usize> = vec![];
        unsafe { EnumWindows(Some(collect), &mut hs as *mut Vec<usize> as LPARAM); }
        let me = unsafe { GetCurrentProcessId() };
        let mut out = vec![];
        for raw in hs {
            let h = raw as HWND;
            unsafe {
                if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() || (GetWindowLongW(h, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW != 0 { continue; }
            }
            let title = title_of(h);
            let pid = pid_of(h);
            if title.is_empty() || pid == me { continue; }
            let mut c = [0u16; 64]; unsafe { GetClassNameW(h, c.as_mut_ptr(), c.len() as i32); }
            if matches!(wide(&c).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") { continue; }
            let cur = on_current(m, h);
            let mut cloaked = 0u32;
            unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4); }
            // cloaked on this desktop = hidden (suspended store apps); cloaked elsewhere = another desktop
            if cloaked != 0 && cur != Some(false) { continue; }
            let exe = proc_path(pid);
            let z = out.len();
            out.push(AppWin { app: file_name(&exe), title, z, visible: cloaked == 0 && unsafe { IsIconic(h) } == 0, minimized: unsafe { IsIconic(h) } != 0, current_desktop: cur, profile: None, pid, id: raw as u64, exe });
        }
        out
    }
    /// A window on another virtual desktop comes to this one: the shell call first (allowed for
    /// some windows only), else hide and show it again (shown windows join the current desktop).
    fn move_here(m: Option<&IVirtualDesktopManager>, h: HWND, wins: &[AppWin]) -> &'static str {
        if on_current(m, h) != Some(false) { return "already on the current desktop"; }
        if let Some(m) = m {
            let here = wins.iter().find(|w| w.current_desktop == Some(true)).and_then(|w| unsafe { m.GetWindowDesktopId(wh(w.id as usize as HWND)) }.ok());
            if let Some(id) = here { if unsafe { m.MoveWindowToDesktop(wh(h), &id) }.is_ok() { return "moved to the current desktop"; } }
        }
        unsafe { ShowWindow(h, SW_HIDE); ShowWindow(h, SW_SHOW); }
        if on_current(m, h) == Some(false) { "it is still on another desktop" } else { "moved to the current desktop" }
    }
    fn focus_hwnd(h: HWND) -> Result<(), String> {
        unsafe {
            if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
            // Windows lets the foreground thread hand the focus over: borrow its input state briefly.
            let fg = GetForegroundWindow();
            let ft = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
            let me = GetCurrentThreadId();
            let attached = ft != 0 && ft != me && AttachThreadInput(me, ft, 1) != 0;
            SetForegroundWindow(h);
            BringWindowToTop(h);
            if attached { AttachThreadInput(me, ft, 0); }
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
        if unsafe { GetForegroundWindow() } == h { Ok(()) } else { Err("Windows did not bring the window to the front (it may need a click on its taskbar button)".into()) }
    }
    fn pick<'a>(wins: &'a [AppWin], app: &str, title: &str) -> Result<&'a AppWin, String> {
        if app.is_empty() {
            let fg = unsafe { GetForegroundWindow() } as usize as u64;
            return wins.iter().find(|w| w.id == fg).or_else(|| wins.first()).ok_or_else(|| "no window in front".to_string());
        }
        apps::find(wins, app, title).ok_or_else(|| format!("{app} has no open window; use open_app to start it"))
    }
    fn label(w: &AppWin) -> String { format!("{} - \"{}\"", w.app, w.title) }
    /// A browser's executable: a running window's, else App Paths, else the usual install folders.
    fn browser_exe(b: Browser, wins: &[AppWin]) -> Option<String> {
        if let Some(w) = wins.iter().filter(|w| Browser::of_app(&w.app) == Some(b) && !w.exe.is_empty()).min_by_key(|w| w.z) { return Some(w.exe.clone()); }
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let k = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}", b.exe());
            if let Ok(v) = winreg::RegKey::predef(root).open_subkey(&k).and_then(|k| k.get_value::<String, _>("")) {
                let v = v.trim().trim_matches('"').to_string();
                if std::path::Path::new(&v).is_file() { return Some(v); }
            }
        }
        let rel = match b { Browser::Chrome => "Google\\Chrome\\Application\\chrome.exe", Browser::Edge => "Microsoft\\Edge\\Application\\msedge.exe",
            Browser::Firefox => "Mozilla Firefox\\firefox.exe", Browser::Brave => "BraveSoftware\\Brave-Browser\\Application\\brave.exe", Browser::Safari => return None };
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Ok(d) = std::env::var(var) { let p = std::path::Path::new(&d).join(rel); if p.is_file() { return Some(p.to_string_lossy().into_owned()); } }
        }
        None
    }
    fn launch(exe: &str, args: &[&str]) -> Result<(), String> {
        std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ()).map_err(|e| format!("could not start {}: {e}", file_name(exe)))
    }

    impl Backend for Win {
        fn screen(&self) -> Result<(u32, u32), String> { unsafe { Ok((GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32)) } }
        fn capture(&self) -> Result<Capture, String> {
            let (w, h) = self.screen()?;
            unsafe {
                let screen = GetDC(std::ptr::null_mut());
                if screen.is_null() { return Err("screen".into()); }
                let mem = CreateCompatibleDC(screen);
                let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
                let old = SelectObject(mem, bmp as _);
                let ok = BitBlt(mem, 0, 0, w as i32, h as i32, screen, 0, 0, SRCCOPY | CAPTUREBLT) != 0;
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = w as i32; info.bmiHeader.biHeight = -(h as i32);
                info.bmiHeader.biPlanes = 1; info.bmiHeader.biBitCount = 32; info.bmiHeader.biCompression = BI_RGB as u32;
                let mut bgra = vec![0u8; (w * h * 4) as usize];
                let lines = GetDIBits(mem, bmp, 0, h, bgra.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
                SelectObject(mem, old); DeleteObject(bmp as _); DeleteDC(mem); ReleaseDC(std::ptr::null_mut(), screen);
                if !ok || lines == 0 { return Err("capture failed (locked or secure desktop)".into()); }
                Ok(Capture { w, h, bgra, input_w: w, input_h: h })
            }
        }
        fn click(&self, x: i32, y: i32, button: &str, double: bool) -> Result<(), String> {
            let (ax, ay) = abs(x, y);
            let (d, u) = match button { "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP), "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP), _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
            let mv = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
            let mut v = vec![mouse(mv, ax, ay, 0), mouse(d | MOUSEEVENTF_ABSOLUTE, ax, ay, 0), mouse(u | MOUSEEVENTF_ABSOLUTE, ax, ay, 0)];
            if double { v.push(mouse(d | MOUSEEVENTF_ABSOLUTE, ax, ay, 0)); v.push(mouse(u | MOUSEEVENTF_ABSOLUTE, ax, ay, 0)); }
            send(&v)
        }
        fn move_to(&self, x: i32, y: i32) -> Result<(), String> { let (ax, ay) = abs(x, y); send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, ax, ay, 0)]) }
        fn type_text(&self, text: &str) -> Result<(), String> {
            let mut v = Vec::new();
            for u in text.encode_utf16() { v.push(key_in(0, u, KEYEVENTF_UNICODE)); v.push(key_in(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)); }
            for c in v.chunks(64) { send(c)?; std::thread::sleep(std::time::Duration::from_millis(5)); }
            Ok(())
        }
        fn key(&self, keys: &str) -> Result<(), String> {
            let (m, k) = split_keys(keys);
            let vk = named_key(k).map(|(_, w)| w).or_else(|| {
                let c = k.chars().next()?;
                if c.is_ascii_alphanumeric() { Some(c.to_ascii_uppercase() as u16) } else { let r = unsafe { VkKeyScanW(c as u16) }; (r != -1).then_some((r & 0xff) as u16) }
            }).ok_or("key")?;
            let mvk: Vec<u16> = m.iter().filter_map(|x| match *x { "ctrl" | "control" | "cmd" | "command" => Some(VK_CONTROL), "alt" | "option" => Some(VK_MENU), "shift" => Some(VK_SHIFT), "win" | "meta" => Some(VK_LWIN), _ => None }).collect();
            let mut v: Vec<INPUT> = mvk.iter().map(|k| key_in(*k, 0, 0)).collect();
            v.push(key_in(vk, 0, 0)); v.push(key_in(vk, 0, KEYEVENTF_KEYUP));
            v.extend(mvk.iter().rev().map(|k| key_in(*k, 0, KEYEVENTF_KEYUP)));
            send(&v)
        }
        fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> {
            self.move_to(x, y)?;
            let mut v = Vec::new();
            if dy != 0 { v.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, -dy * 120)); }
            if dx != 0 { v.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx * 120)); }
            if v.is_empty() { Ok(()) } else { send(&v) }
        }
        fn front_rect(&self) -> Option<(i32, i32, i32, i32)> {
            unsafe {
                let hwnd: HWND = GetForegroundWindow();
                if hwnd.is_null() || IsIconic(hwnd) != 0 { return None; }
                let mut r: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut r) == 0 { return None; }
                Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
            }
        }
        fn cursor(&self) -> Option<(i32, i32)> {
            unsafe { let mut p: windows_sys::Win32::Foundation::POINT = std::mem::zeroed(); if GetCursorPos(&mut p) == 0 { return None; } Some((p.x, p.y)) }
        }
        fn front(&self) -> Front {
            unsafe {
                let hwnd: HWND = GetForegroundWindow();
                if hwnd.is_null() { return Front::default(); }
                let mut t = [0u16; 512];
                let n = GetWindowTextW(hwnd, t.as_mut_ptr(), t.len() as i32);
                let title = String::from_utf16_lossy(&t[..n.max(0) as usize]);
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                let mut app = String::new();
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !h.is_null() {
                    let mut buf = [0u16; 1024]; let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0 {
                        app = String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().unwrap_or("").to_string();
                    }
                    CloseHandle(h);
                }
                Front { app, title }
            }
        }
        fn secure_input(&self) -> bool {
            unsafe {
                let fg = GetForegroundWindow();
                if fg.is_null() { return false; }
                let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
                let mut gi: GUITHREADINFO = std::mem::zeroed();
                gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
                if GetGUIThreadInfo(tid, &mut gi) == 0 || gi.hwndFocus.is_null() { return false; }
                let mut c = [0u16; 64];
                GetClassNameW(gi.hwndFocus, c.as_mut_ptr(), c.len() as i32);
                let class = wide(&c).to_ascii_lowercase();
                let style = GetWindowLongW(gi.hwndFocus, GWL_STYLE);
                ((class == "edit" || class.contains(".edit.") || class.contains("passwordbox")) && style & ES_PASSWORD != 0) || within(A11Y_TIMEOUT, uia_password)
            }
        }
        fn locked(&self) -> bool {
            // Windows 10/11 lock screen: the session is flagged locked and LockApp.exe is in front
            // (the input desktop can stay "Default"); a secure desktop (Winlogon/UAC) counts too.
            if session_locked() || self.front().app.eq_ignore_ascii_case("LockApp.exe") { return true; }
            unsafe {
                let d = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
                if d.is_null() { return true; }
                let mut name = [0u16; 64]; let mut need = 0u32;
                let ok = GetUserObjectInformationW(d as _, UOI_NAME, name.as_mut_ptr() as _, (name.len() * 2) as u32, &mut need) != 0;
                CloseDesktop(d);
                !ok || !wide(&name).eq_ignore_ascii_case("default")
            }
        }
        // 0x8000 = down now; 0x0001 = pressed since the last poll (a short tap between two polls).
        fn esc_down(&self) -> bool { unsafe { (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8001) != 0 } }
        /// UIPI: input from a normal process never reaches an elevated window (SendInput still
        /// "succeeds"), so it is refused with a clear reason instead.
        fn front_elevated(&self) -> bool {
            if unsafe { elevated_handle(GetCurrentProcess()) } == Some(true) { return false; }
            let fg = unsafe { GetForegroundWindow() };
            if fg.is_null() { return false; }
            let pid = pid_of(fg);
            pid != 0 && pid_elevated(pid).unwrap_or(true)
        }
        fn list_apps(&self) -> Result<Vec<AppWin>, String> { Ok(with_vdm(windows_all)) }
        fn focus_app(&self, app: &str, title: &str) -> Result<String, String> {
            with_vdm(|m| {
                let wins = windows_all(m);
                let w = pick(&wins, app, title)?;
                let moved = move_here(m, w.id as usize as HWND, &wins);
                focus_hwnd(w.id as usize as HWND)?;
                Ok(format!("focused {} ({moved})", label(w)))
            })
        }
        fn open_url(&self, url: &str, browser: &str, profile: &str) -> Result<String, String> {
            let mut wins = self.list_apps()?;
            apps::annotate(&mut wins, &apps::profiles_on_disk);
            let plan = apps::plan_open(browser, profile, &wins, &apps::profiles_on_disk)?;
            match plan.browser {
                // the default browser: explorer hands the address to it (no cmd.exe parsing)
                None => launch("explorer.exe", &[url])?,
                Some(b) => {
                    let exe = plan.exe.clone().or_else(|| browser_exe(b, &wins)).ok_or_else(|| format!("{} is not installed", b.mac_app()))?;
                    match (b, plan.profile_arg.as_deref()) {
                        (Browser::Firefox, Some(p)) => launch(&exe, &["-P", p, "-new-tab", url])?,
                        (Browser::Firefox, None) => launch(&exe, &["-new-tab", url])?,
                        (_, Some(dir)) => { let a = format!("--profile-directory={dir}"); launch(&exe, &[&a, url])? }
                        (_, None) => launch(&exe, &[url])?,
                    }
                }
            }
            Ok(describe_open(&plan))
        }
        fn open_app(&self, app: &str) -> Result<String, String> {
            if let Some(b) = Browser::of_app(app) {
                let exe = browser_exe(b, &self.list_apps().unwrap_or_default()).ok_or_else(|| format!("{} is not installed", b.mac_app()))?;
                launch(&exe, &[])?;
                return Ok(format!("opened {}", b.mac_app()));
            }
            let l = app.to_ascii_lowercase();
            if l.contains('.') && !l.ends_with(".exe") { return Err("only an app name (or name.exe) can be opened".into()); }
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
            let (op, file) = (wz("open"), wz(app));
            let r = unsafe {
                let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
                let r = ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) as isize;
                if init { CoUninitialize(); }
                r
            };
            if r <= 32 { return Err(format!("no app named \"{app}\" was found")); }
            Ok(format!("opened {app}"))
        }
        fn window(&self, action: &str, app: &str, title: &str, _areas: &[Area]) -> Result<String, String> {
            with_vdm(|m| {
                let wins = windows_all(m);
                let w = pick(&wins, app, title)?;
                let h = w.id as usize as HWND;
                match action {
                    "minimize" => { unsafe { ShowWindow(h, SW_MINIMIZE); } Ok(format!("minimized {}", label(w))) }
                    "restore" => { unsafe { ShowWindow(h, SW_RESTORE); } focus_hwnd(h)?; Ok(format!("restored {}", label(w))) }
                    "maximize" => {
                        let moved = move_here(m, h, &wins);
                        unsafe { ShowWindow(h, SW_MAXIMIZE); }
                        focus_hwnd(h)?;
                        if unsafe { IsZoomed(h) } == 0 { return Err(format!("{} cannot be maximized", label(w))); }
                        Ok(format!("maximized {} ({moved})", label(w)))
                    }
                    "move-to-current-desktop" => { let moved = move_here(m, h, &wins); focus_hwnd(h)?; Ok(format!("{}: {moved}", label(w))) }
                    _ => { let moved = move_here(m, h, &wins); focus_hwnd(h)?; Ok(format!("focused {} ({moved})", label(w))) }
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encode_scales_and_never_touches_disk() {
        let c = Fake.capture().unwrap();
        let png = encode(&c, 1280, 800).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let dec = png::Decoder::new(std::io::Cursor::new(&png)).read_info().unwrap();
        assert_eq!((dec.info().width, dec.info().height), (1280, 800));
    }
    #[test]
    fn slow_or_failing_accessibility_queries_never_block() {
        let t0 = std::time::Instant::now();
        assert!(!within(A11Y_TIMEOUT, || { std::thread::sleep(std::time::Duration::from_secs(3)); true }), "a hung query counts as not secure");
        assert!(t0.elapsed() < std::time::Duration::from_millis(400), "gave up at the limit: {:?}", t0.elapsed());
        assert!(!within(A11Y_TIMEOUT, || panic!("query failed")), "a failing query counts as not secure");
        assert!(within(A11Y_TIMEOUT, || true), "a quick answer is used");
    }
    #[test]
    fn screen_signature_sees_real_changes_only() {
        let mut c = Fake.capture().unwrap();
        let a = signature(&c);
        assert_eq!(a.len(), 64 * 40);
        assert!(!changed(&a, &signature(&c)));
        // a 6x6 px dot (the indicator) on a 2880 px wide screen: no change
        for y in 10..16 { for x in 10..16 { let o = (y * c.w as usize + x) * 4; c.bgra[o] = 255; c.bgra[o + 1] = 255; c.bgra[o + 2] = 255; } }
        assert!(!changed(&a, &signature(&c)));
        // a dialog-sized white block: changed
        for y in 400..700 { for x in 1000..1600 { let o = (y * c.w as usize + x) * 4; c.bgra[o] = 255; c.bgra[o + 1] = 255; c.bgra[o + 2] = 255; } }
        assert!(changed(&a, &signature(&c)));
    }
    #[test]
    fn fake_backend_out_of_the_way_and_apps() {
        // without OPENWISES_DESK_FAKE_APP the fake front is Notes either way
        assert_eq!(Fake.front().app, "Notes");
        let w = Fake.list_apps().unwrap();
        assert_eq!(w.len(), 4);
        assert!(Fake.focus_app("chrome", "Personal").unwrap().contains("Inbox"));
        assert!(Fake.focus_app("Calculator", "").is_err());
        assert!(Fake.open_url("https://www.amazon.com", "", "Personal").unwrap().contains("\"Personal\""));
    }
    #[test]
    fn key_tables() {
        assert_eq!(split_keys("cmd+shift+t"), (vec!["cmd", "shift"], "t"));
        assert_eq!(named_key("enter"), Some((0x24, 0x0D)));
        assert_eq!(mac_char_key('c'), Some(0x08));
        for k in crate::desk::policy::KEYS { assert!(named_key(k).is_some(), "{k}"); }
    }
}
