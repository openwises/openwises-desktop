//! 本机操作 policy (0.3.31): what one tool call may do, decided before anything touches the PC.
//! Pure logic (no OS calls) so every rule has a unit test.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// 每步确认 (every action asks), 自动 (explicit opt-in per conversation) or, the default since 0.3.43,
/// 看可以，动要问 (screenshot / list_apps / open_url run by themselves; click, type, focus... ask each time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode { Ask, Auto, Look }

/// One action requested by the remote agent, in screenshot coordinates.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    Screenshot,
    Click { x: i32, y: i32, button: String, double: bool },
    Move { x: i32, y: i32 },
    Type { chars: usize, #[serde(skip)] text: String },
    Key { keys: String },
    Scroll { x: i32, y: i32, dx: i32, dy: i32 },
    Wait { ms: u64 },
    /// 0.3.38: apps and browsers in one step (preferred over pixel clicks).
    #[serde(rename = "list_apps")]
    ListApps,
    #[serde(rename = "focus_app")]
    FocusApp { app: String, title: String },
    #[serde(rename = "open_url")]
    OpenUrl { url: String, browser: String, profile: String },
    #[serde(rename = "open_app")]
    OpenApp { app: String },
    /// focus | maximize | restore | minimize | move-to-current-desktop; no app = the window in front.
    Window { action: String, app: String, title: String },
}

impl Action {
    /// Typing and key presses go to the focused field: refused while a secure field has focus.
    pub fn types(&self) -> bool { matches!(self, Action::Type { .. } | Action::Key { .. }) }
    /// 0.3.43 看可以，动要问: looking (and opening a web page) runs without a question.
    pub fn observe(&self) -> bool { matches!(self, Action::Screenshot | Action::ListApps | Action::OpenUrl { .. }) }
    /// Wait touches nothing and never asks.
    pub fn passive(&self) -> bool { matches!(self, Action::Wait { .. }) }
    /// 0.3.38: the app or address this action brings to the front (checked against the blocked list
    /// instead of the app in front now).
    pub fn target(&self) -> Option<&str> {
        match self {
            Action::FocusApp { app, .. } | Action::OpenApp { app } => Some(app),
            Action::Window { app, .. } if !app.is_empty() => Some(app),
            Action::OpenUrl { url, .. } => Some(url),
            _ => None,
        }
    }
    /// Pointer and keyboard input: needs the OS input permission (macOS Accessibility).
    pub fn input(&self) -> bool { matches!(self, Action::Click { .. } | Action::Move { .. } | Action::Type { .. } | Action::Key { .. } | Action::Scroll { .. }) }
    /// Needs macOS Accessibility: input, and raising / moving other apps' windows.
    pub fn ax(&self) -> bool { self.input() || matches!(self, Action::FocusApp { .. } | Action::Window { .. }) }
}

/// The app in front is OpenWises itself (its own consent UI is never driven).
pub fn ours(front: &Front) -> bool { front.app.to_lowercase().contains("openwises") }

/// 0.3.38: OpenWises is in front while the user talks to Claude: every action except wait / list_apps
/// first moves its main window out of the way (then the app in front is read again).
pub fn needs_away(a: &Action, front: &Front) -> bool { !a.passive() && !matches!(a, Action::ListApps) && ours(front) }

/// A web address the agent may open: http(s) only, no credentials, at most 2000 characters.
pub fn valid_url(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && u.len() <= 2000 && !u.chars().any(|c| c.is_control() || c == ' ' || c == '"' || c == '\'')
        && !l.split('/').nth(2).unwrap_or("").contains('@')
}
/// An app name: letters, digits, spaces and . - _ ( ) +, at most 80 characters, not starting with '-'.
pub fn valid_app(a: &str) -> bool { !a.trim().is_empty() && !a.starts_with('-') && a.chars().count() <= 80 && a.chars().all(|c| c.is_alphanumeric() || " .-_()+".contains(c)) }
/// A browser profile name or a window title part: at most 80 characters, no control characters,
/// quotes or backslashes, not starting with '-'.
pub fn valid_label(a: &str) -> bool { a.chars().count() <= 80 && !a.starts_with('-') && !a.chars().any(|c| c.is_control() || c == '"' || c == '\\') }
pub const WINDOW_ACTIONS: &[&str] = &["focus", "maximize", "restore", "minimize", "move-to-current-desktop"];

/// Parses MCP `tools/call` arguments into an action (limits: 2000 characters, 30 s wait,
/// coordinates inside 0..=20000, a short key combination of known names).
pub fn parse(name: &str, a: &serde_json::Value) -> Result<Action, &'static str> {
    let int = |k: &str| a.get(k).and_then(|v| v.as_f64()).map(|v| v.round() as i64);
    let label = |k: &'static str| -> Result<String, &'static str> {
        let v = a.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if valid_label(&v) { Ok(v) } else { Err(k) }
    };
    let xy = || -> Result<(i32, i32), &'static str> {
        let (x, y) = (int("x").ok_or("x")?, int("y").ok_or("y")?);
        if !(0..=20000).contains(&x) || !(0..=20000).contains(&y) { return Err("coordinates"); }
        Ok((x as i32, y as i32))
    };
    Ok(match name {
        "screenshot" => Action::Screenshot,
        "click" => {
            let (x, y) = xy()?;
            let button = a.get("button").and_then(|v| v.as_str()).unwrap_or("left").to_string();
            if !matches!(button.as_str(), "left" | "right" | "middle") { return Err("button"); }
            Action::Click { x, y, button, double: a.get("double").and_then(|v| v.as_bool()).unwrap_or(false) }
        }
        "move" => { let (x, y) = xy()?; Action::Move { x, y } }
        "type" => {
            let text = a.get("text").and_then(|v| v.as_str()).ok_or("text")?.to_string();
            let chars = text.chars().count();
            if chars == 0 || chars > 2000 { return Err("text"); }
            Action::Type { chars, text }
        }
        "key" => {
            let keys = a.get("keys").and_then(|v| v.as_str()).ok_or("keys")?.trim().to_ascii_lowercase();
            if !valid_keys(&keys) { return Err("keys"); }
            Action::Key { keys }
        }
        "scroll" => {
            let (x, y) = xy()?;
            let d = |k| int(k).unwrap_or(0).clamp(-50, 50) as i32;
            Action::Scroll { x, y, dx: d("dx"), dy: d("dy") }
        }
        "wait" => Action::Wait { ms: int("ms").unwrap_or(1000).clamp(0, 30000) as u64 },
        "list_apps" => Action::ListApps,
        "focus_app" | "open_app" => {
            let app = a.get("app").and_then(|v| v.as_str()).ok_or("app")?.trim().to_string();
            if !valid_app(&app) { return Err("app"); }
            if name == "focus_app" { Action::FocusApp { app, title: label("title")? } } else { Action::OpenApp { app } }
        }
        "open_url" => {
            let url = a.get("url").and_then(|v| v.as_str()).ok_or("url")?.trim().to_string();
            if !valid_url(&url) { return Err("url"); }
            let browser = a.get("browser").and_then(|v| v.as_str()).unwrap_or("").trim().to_ascii_lowercase();
            if !matches!(browser.as_str(), "" | "default" | "safari" | "chrome" | "edge" | "firefox" | "brave") { return Err("browser"); }
            let browser = if browser == "default" { String::new() } else { browser };
            Action::OpenUrl { url, browser, profile: label("profile")? }
        }
        "window" => {
            let action = a.get("action").and_then(|v| v.as_str()).ok_or("action")?.trim().to_ascii_lowercase().replace('_', "-");
            if !WINDOW_ACTIONS.contains(&action.as_str()) { return Err("action"); }
            let app = a.get("app").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if !app.is_empty() && !valid_app(&app) { return Err("app"); }
            Action::Window { action, app, title: label("title")? }
        }
        _ => return Err("tool"),
    })
}

pub const MODIFIERS: &[&str] = &["cmd", "ctrl", "alt", "shift", "win", "meta", "option", "command", "control"];
pub const KEYS: &[&str] = &["enter", "return", "tab", "escape", "esc", "backspace", "delete", "space", "up", "down", "left", "right",
    "home", "end", "pageup", "pagedown", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12"];

/// `cmd+shift+t`: up to 3 modifiers and one key (a letter, a digit or a named key).
pub fn valid_keys(k: &str) -> bool {
    let parts: Vec<&str> = k.split('+').map(|p| p.trim()).collect();
    if parts.is_empty() || parts.len() > 4 { return false; }
    let (last, mods) = parts.split_last().unwrap();
    mods.iter().all(|m| MODIFIERS.contains(m)) &&
        (KEYS.contains(last) || (last.len() == 1 && last.chars().all(|c| c.is_ascii_alphanumeric() || "-=[];',./`\\".contains(c))))
}

/// Banking, payment and password apps (and the app itself): no screenshot, no input while one
/// is in front. Matched on the app name and the window title, case-insensitive.
const BLOCKED: &[&str] = &[
    // password managers and system credential stores
    "1password", "bitwarden", "lastpass", "keepass", "dashlane", "enpass", "nordpass", "proton pass", "roboform",
    "keychain access", "钥匙串访问", "credential manager", "凭据管理器", "passwords", "密码",
    // payment and banking
    "bank", "银行", "alipay", "支付宝", "paypal", "wechat pay", "微信支付", "云闪付", "unionpay", "venmo", "revolut",
    "stripe", "payoneer", "wallet", "钱包", "payment", "支付", "checkout", "credit card", "信用卡", "brokerage", "证券",
    // this app: the agent never drives its own consent
    "openwises",
];

pub fn blocked(app: &str, title: &str) -> Option<&'static str> {
    let hay = format!("{} \u{1}{}", app.to_lowercase(), title.to_lowercase());
    BLOCKED.iter().copied().find(|w| hay.contains(w))
}

/// What the app in front is (from the OS backend).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Front { pub app: String, pub title: String }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal { Stopped, Declined, Blocked, SecureField, Locked }

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Allow,
    /// Ask the user first; `first` = the one-time 「Claude 请求操作你的电脑」 prompt.
    Ask { first: bool },
    Refuse(Refusal),
}

/// Per conversation.
#[derive(Debug, Clone)]
pub struct Policy {
    pub mode: Mode,
    pub stopped: bool,
    /// The first tool call has been allowed (until the switch is turned off).
    pub granted: bool,
    /// 「接下来 60 秒都允许」.
    pub allow_until: Option<Instant>,
}

pub const ALLOW_WINDOW: Duration = Duration::from_secs(60);

impl Policy {
    pub fn new(mode: Mode) -> Self { Policy { mode, stopped: false, granted: false, allow_until: None } }

    pub fn decide(&self, a: &Action, front: &Front, secure: bool, locked: bool, now: Instant) -> Decision {
        if self.stopped { return Decision::Refuse(Refusal::Stopped); }
        if locked { return Decision::Refuse(Refusal::Locked); }
        if a.passive() { return Decision::Allow; }
        let is_blocked = match a.target() {
            Some(t) => blocked(t, "").is_some(),
            None => !matches!(a, Action::ListApps) && blocked(&front.app, &front.title).is_some(),
        };
        if self.mode == Mode::Look && a.observe() { return if is_blocked { Decision::Refuse(Refusal::Blocked) } else { Decision::Allow }; }
        if !self.granted { return Decision::Ask { first: true }; }
        if is_blocked { return Decision::Refuse(Refusal::Blocked); }
        if a.types() && secure { return Decision::Refuse(Refusal::SecureField); }
        match self.mode {
            Mode::Auto => Decision::Allow,
            Mode::Ask | Mode::Look if self.allow_until.is_some_and(|t| now < t) => Decision::Allow,
            Mode::Ask | Mode::Look => Decision::Ask { first: false },
        }
    }

    /// The user's answer to an ask: allow | allow60 | deny.
    pub fn answer(&mut self, first: bool, answer: &str, now: Instant) -> bool {
        match answer {
            "allow" | "allow60" => {
                if first { self.granted = true; }
                if answer == "allow60" { self.allow_until = Some(now + ALLOW_WINDOW); }
                true
            }
            _ => false,
        }
    }

    pub fn stop(&mut self) { self.stopped = true; self.allow_until = None; }
}

/// Screenshot pixels -> input units (macOS points, Windows physical pixels).
pub fn to_input(v: i32, shot: u32, screen: u32) -> i32 {
    if shot == 0 { return v; }
    ((v as i64 * screen as i64 + shot as i64 / 2) / shot as i64).clamp(0, screen.saturating_sub(1) as i64) as i32
}

/// The screenshot width: at most 1280, never wider than the screen.
pub fn shot_size(w: u32, h: u32) -> (u32, u32) {
    if w <= 1280 || w == 0 { return (w, h); }
    (1280, ((h as u64 * 1280 + w as u64 / 2) / w as u64) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn front(app: &str) -> Front { Front { app: app.into(), title: String::new() } }

    #[test]
    fn parses_tools_with_limits() {
        assert_eq!(parse("click", &json!({"x": 10.4, "y": 20})).unwrap(), Action::Click { x: 10, y: 20, button: "left".into(), double: false });
        assert!(parse("click", &json!({"x": -1, "y": 2})).is_err());
        assert!(parse("click", &json!({"x": 1, "y": 2, "button": "x"})).is_err());
        assert!(matches!(parse("type", &json!({"text": "hello"})).unwrap(), Action::Type { chars: 5, .. }));
        assert!(parse("type", &json!({"text": "x".repeat(2001)})).is_err());
        assert!(parse("key", &json!({"keys": "cmd+shift+t"})).is_ok());
        assert!(parse("key", &json!({"keys": "cmd+rm -rf"})).is_err());
        assert!(parse("key", &json!({"keys": "a+b"})).is_err());
        assert_eq!(parse("wait", &json!({"ms": 99999})).unwrap(), Action::Wait { ms: 30000 });
        assert_eq!(parse("scroll", &json!({"x": 1, "y": 1, "dy": -500})).unwrap(), Action::Scroll { x: 1, y: 1, dx: 0, dy: -50 });
        assert!(parse("shell", &json!({})).is_err());
    }

    #[test]
    fn look_mode_sees_freely_and_asks_to_act() {
        let now = Instant::now();
        let mut p = Policy::new(Mode::Look);
        let url = parse("open_url", &json!({"url": "https://www.example.com"})).unwrap();
        let click = parse("click", &json!({"x": 1, "y": 1})).unwrap();
        let ty = parse("type", &json!({"text": "hi"})).unwrap();
        let focus = parse("focus_app", &json!({"app": "Notes"})).unwrap();
        for a in [&Action::Screenshot, &Action::ListApps, &url] { assert_eq!(p.decide(a, &front("Notes"), false, false, now), Decision::Allow, "{a:?}"); }
        assert_eq!(p.decide(&click, &front("Notes"), false, false, now), Decision::Ask { first: true });
        assert!(p.answer(true, "allow", now));
        for a in [&click, &ty, &focus] { assert_eq!(p.decide(a, &front("Notes"), false, false, now), Decision::Ask { first: false }, "{a:?}"); }
        assert_eq!(p.decide(&Action::Screenshot, &front("1Password 8"), false, false, now), Decision::Refuse(Refusal::Blocked), "blocked apps stay blocked");
    }

    #[test]
    fn first_call_asks_then_every_step_in_ask_mode() {
        let now = Instant::now();
        let mut p = Policy::new(Mode::Ask);
        let click = parse("click", &json!({"x": 1, "y": 1})).unwrap();
        assert_eq!(p.decide(&Action::Screenshot, &front("Notes"), false, false, now), Decision::Ask { first: true }, "screenshots ask too");
        assert!(p.answer(true, "allow", now));
        assert_eq!(p.decide(&click, &front("Notes"), false, false, now), Decision::Ask { first: false });
        assert!(p.answer(false, "allow60", now));
        assert_eq!(p.decide(&click, &front("Notes"), false, false, now + Duration::from_secs(59)), Decision::Allow);
        assert_eq!(p.decide(&click, &front("Notes"), false, false, now + Duration::from_secs(61)), Decision::Ask { first: false }, "the 60 s window ends");
        assert!(!p.answer(false, "deny", now));
    }

    #[test]
    fn declined_first_call_keeps_asking_and_auto_needs_the_grant() {
        let now = Instant::now();
        let mut p = Policy::new(Mode::Auto);
        assert_eq!(p.decide(&Action::Screenshot, &front("Notes"), false, false, now), Decision::Ask { first: true });
        assert!(!p.answer(true, "deny", now));
        assert_eq!(p.decide(&Action::Screenshot, &front("Notes"), false, false, now), Decision::Ask { first: true });
        p.answer(true, "allow", now);
        assert_eq!(p.decide(&Action::Screenshot, &front("Notes"), false, false, now), Decision::Allow);
    }

    #[test]
    fn blocked_apps_secure_fields_lock_and_stop() {
        let now = Instant::now();
        let mut p = Policy::new(Mode::Auto);
        p.granted = true;
        let ty = parse("type", &json!({"text": "hunter2"})).unwrap();
        for app in ["1Password 8", "支付宝", "Chase Bank", "Keychain Access", "OpenWises Desktop"] {
            assert_eq!(p.decide(&Action::Screenshot, &front(app), false, false, now), Decision::Refuse(Refusal::Blocked), "{app}");
        }
        let browser = Front { app: "Google Chrome".into(), title: "PayPal: Log in".into() };
        assert_eq!(p.decide(&Action::Screenshot, &browser, false, false, now), Decision::Refuse(Refusal::Blocked), "sites by window title");
        assert_eq!(p.decide(&ty, &front("TextEdit"), true, false, now), Decision::Refuse(Refusal::SecureField));
        assert_eq!(p.decide(&Action::Screenshot, &front("TextEdit"), true, false, now), Decision::Allow, "a secure field blocks typing only");
        assert_eq!(p.decide(&ty, &front("TextEdit"), false, true, now), Decision::Refuse(Refusal::Locked));
        p.stop();
        assert_eq!(p.decide(&Action::Wait { ms: 1 }, &front("TextEdit"), false, false, now), Decision::Refuse(Refusal::Stopped));
    }

    #[test]
    fn coordinates_map_back_to_the_screen() {
        assert_eq!(shot_size(2880, 1800), (1280, 800));
        assert_eq!(shot_size(1024, 768), (1024, 768));
        assert_eq!(to_input(640, 1280, 1440), 720);
        assert_eq!(to_input(1279, 1280, 1440), 1439);
        assert_eq!(to_input(5000, 1280, 1440), 1439, "clamped to the screen");
    }

    #[test]
    fn app_and_url_tools() {
        let p = |n: &str, v: serde_json::Value| parse(n, &v);
        assert!(matches!(p("open_url", serde_json::json!({"url": "https://www.amazon.com"})), Ok(Action::OpenUrl { .. })));
        assert!(p("open_url", serde_json::json!({"url": "file:///etc/passwd"})).is_err());
        assert!(p("open_url", serde_json::json!({"url": "https://a@b.com"})).is_err());
        assert!(p("open_url", serde_json::json!({"url": "https://x.com", "browser": "netscape"})).is_err());
        assert!(matches!(p("open_app", serde_json::json!({"app": "Notes"})), Ok(Action::OpenApp { .. })));
        assert!(p("open_app", serde_json::json!({"app": "a;rm -rf"})).is_err());
        assert!(p("open_app", serde_json::json!({"app": "-n"})).is_err(), "never an option");
        assert!(p("open_app", serde_json::json!({"app": "A&B"})).is_err());
        assert!(matches!(p("open_url", serde_json::json!({"url": "https://x.com", "browser": "Chrome", "profile": "Work"})), Ok(Action::OpenUrl { ref browser, ref profile, .. }) if browser == "chrome" && profile == "Work"));
        assert!(p("open_url", serde_json::json!({"url": "https://x.com", "profile": "--incognito"})).is_err());
        assert!(matches!(p("window", serde_json::json!({"action": "maximize"})), Ok(Action::Window { ref app, .. }) if app.is_empty()));
        assert!(matches!(p("window", serde_json::json!({"action": "move_to_current_desktop", "app": "Notes"})), Ok(Action::Window { ref action, .. }) if action == "move-to-current-desktop"));
        assert!(p("window", serde_json::json!({"action": "close"})).is_err());
        let mut pol = Policy::new(Mode::Auto); pol.granted = true;
        let now = Instant::now();
        let ours = Front { app: "OpenWises".into(), title: String::new() };
        // opening a site with OpenWises in front is fine; a blocked target is refused
        assert_eq!(pol.decide(&Action::OpenUrl { url: "https://www.amazon.com".into(), browser: String::new(), profile: String::new() }, &ours, false, false, now), Decision::Allow);
        assert_eq!(pol.decide(&Action::OpenApp { app: "1Password".into() }, &ours, false, false, now), Decision::Refuse(Refusal::Blocked));
        assert_eq!(pol.decide(&Action::OpenUrl { url: "https://www.paypal.com".into(), browser: String::new(), profile: String::new() }, &ours, false, false, now), Decision::Refuse(Refusal::Blocked));
        assert_eq!(pol.decide(&Action::FocusApp { app: "1Password".into(), title: String::new() }, &front("Notes"), false, false, now), Decision::Refuse(Refusal::Blocked));
        assert_eq!(pol.decide(&Action::Window { action: "maximize".into(), app: String::new(), title: String::new() }, &front("Chase Bank"), false, false, now), Decision::Refuse(Refusal::Blocked), "no app = the window in front");
        assert_eq!(pol.decide(&Action::ListApps, &ours, false, false, now), Decision::Allow);
        assert_eq!(pol.decide(&Action::Click { x: 1, y: 1, button: "left".into(), double: false }, &ours, false, false, now), Decision::Refuse(Refusal::Blocked));
    }

    #[test]
    fn openwises_in_front_moves_out_of_the_way_before_the_decision() {
        let now = Instant::now();
        let mut pol = Policy::new(Mode::Auto); pol.granted = true;
        let click = parse("click", &json!({"x": 5, "y": 5})).unwrap();
        let ours_front = Front { app: "OpenWises".into(), title: "OpenWises".into() };
        // the order mod.rs follows: front -> out of the way -> front again -> decide
        assert!(needs_away(&click, &ours_front));
        assert_eq!(pol.decide(&click, &ours_front, false, false, now), Decision::Refuse(Refusal::Blocked), "never drives itself");
        let after = front("Notes");
        assert!(!needs_away(&click, &after));
        assert_eq!(pol.decide(&click, &after, false, false, now), Decision::Allow);
        assert!(!needs_away(&Action::Wait { ms: 1 }, &ours_front) && !needs_away(&Action::ListApps, &ours_front));
        assert!(needs_away(&Action::Screenshot, &Front { app: "openwises-desktop.exe".into(), title: String::new() }));
        assert!(!needs_away(&click, &Front { app: "Google Chrome".into(), title: "openwises.com".into() }), "a browser on our site is not our window");
        assert!(click.ax() && !Action::Screenshot.ax() && Action::FocusApp { app: "x".into(), title: String::new() }.ax());
    }
}
