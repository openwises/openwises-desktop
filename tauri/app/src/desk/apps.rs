//! 0.3.38 本机操作 app tools: the open windows (with browser profiles), which browser / profile an
//! address opens in, and app-name matching. Pure logic shared by the macOS / Windows / fake backends
//! (every rule has a unit test on Linux); the OS calls stay in backend.rs.
use serde::Serialize;

/// One open top-level window, front to back (`z` 0 = in front).
#[derive(Debug, Clone, Default, Serialize)]
pub struct AppWin {
    pub app: String,
    pub title: String,
    pub z: usize,
    /// Shown on screen now (macOS: on the current Space and not minimized).
    pub visible: bool,
    pub minimized: bool,
    /// Windows: on the current virtual desktop (None where the OS does not say).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_desktop: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip)]
    pub pid: u32,
    /// The OS window handle (Windows HWND, macOS window number).
    #[serde(skip)]
    pub id: u64,
    /// The executable (Windows: the full path of the window's process).
    #[serde(skip)]
    pub exe: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser { Safari, Chrome, Edge, Firefox, Brave }

impl Browser {
    pub const ALL: [Browser; 5] = [Browser::Chrome, Browser::Edge, Browser::Brave, Browser::Firefox, Browser::Safari];
    /// The macOS app name (also the name shown to the agent).
    pub fn mac_app(self) -> &'static str {
        match self { Browser::Safari => "Safari", Browser::Chrome => "Google Chrome", Browser::Edge => "Microsoft Edge", Browser::Firefox => "Firefox", Browser::Brave => "Brave Browser" }
    }
    pub fn exe(self) -> &'static str {
        match self { Browser::Safari => "", Browser::Chrome => "chrome.exe", Browser::Edge => "msedge.exe", Browser::Firefox => "firefox.exe", Browser::Brave => "brave.exe" }
    }
    pub fn chromium(self) -> bool { matches!(self, Browser::Chrome | Browser::Edge | Browser::Brave) }
    /// The `browser` argument of open_url.
    pub fn from_arg(s: &str) -> Option<Browser> {
        Some(match s { "safari" => Browser::Safari, "chrome" => Browser::Chrome, "edge" => Browser::Edge, "firefox" => Browser::Firefox, "brave" => Browser::Brave, _ => return None })
    }
    /// The browser a window's app (macOS app name or Windows exe) belongs to.
    pub fn of_app(app: &str) -> Option<Browser> {
        let a = norm(app);
        Some(match a.as_str() {
            "safari" => Browser::Safari,
            "googlechrome" | "chrome" => Browser::Chrome,
            "microsoftedge" | "msedge" | "edge" => Browser::Edge,
            "firefox" | "mozillafirefox" => Browser::Firefox,
            "bravebrowser" | "brave" => Browser::Brave,
            _ => return None,
        })
    }
}

/// Lower case, no spaces / dots / dashes, without a trailing ".exe" / ".app".
pub fn norm(s: &str) -> String {
    let l = s.trim().to_lowercase();
    let l = l.strip_suffix(".exe").or_else(|| l.strip_suffix(".app")).unwrap_or(&l).to_string();
    l.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// `want` names this window's app: the same normalized name, the browser it is, or one name inside
/// the other ("chrome" ~ "Google Chrome", "Code" ~ "Code.exe"). An optional title part narrows it.
pub fn app_matches(want: &str, w: &AppWin, title: &str) -> bool {
    let (a, n) = (norm(want), norm(&w.app));
    if a.is_empty() || n.is_empty() { return false; }
    let same = a == n || (a.len() >= 4 && n.contains(&a)) || (n.len() >= 4 && a.contains(&n))
        || Browser::of_app(want).is_some_and(|b| Browser::of_app(&w.app) == Some(b));
    same && (title.trim().is_empty() || w.title.to_lowercase().contains(&title.trim().to_lowercase()))
}

/// The best window for `want` (+ title part): front-most match.
pub fn find<'a>(wins: &'a [AppWin], want: &str, title: &str) -> Option<&'a AppWin> {
    wins.iter().filter(|w| app_matches(want, w, title)).min_by_key(|w| w.z)
}

/// Chromium "Local State": profile.info_cache {dir: {name}} -> [(dir, display name)], sorted by dir.
pub fn chromium_profiles(local_state: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(local_state) else { return vec![] };
    let mut out: Vec<(String, String)> = v.pointer("/profile/info_cache").and_then(|c| c.as_object())
        .map(|m| m.iter().map(|(d, p)| (d.clone(), p.get("name").and_then(|n| n.as_str()).unwrap_or(d).to_string())).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// Firefox profiles.ini: the Name= of each [Profile*] section -> [(name, name)].
pub fn firefox_profiles(ini: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut in_profile = false;
    for l in ini.lines().map(str::trim) {
        if l.starts_with('[') { in_profile = l.to_ascii_lowercase().starts_with("[profile"); continue; }
        if in_profile { if let Some(n) = l.strip_prefix("Name=") { out.push((n.to_string(), n.to_string())); } }
    }
    out
}

/// The profile shown in a window title: a " - " / " — " part equal to a profile's display name
/// (Chrome "Page - Google Chrome - Work", Edge "Page - Work - Microsoft Edge"); longest name wins.
pub fn profile_from_title(title: &str, profiles: &[(String, String)]) -> Option<String> {
    let parts: Vec<String> = title.split(" - ").flat_map(|p| p.split(" — ")).map(|p| p.trim().to_lowercase()).collect();
    profiles.iter().filter(|(_, n)| !n.is_empty() && parts.iter().skip(1).any(|p| *p == n.to_lowercase()))
        .max_by_key(|(_, n)| n.chars().count()).map(|(_, n)| n.clone())
}

/// The user's words for a profile -> (dir, display name): display name first, then the folder.
pub fn resolve_profile(want: &str, profiles: &[(String, String)]) -> Option<(String, String)> {
    let w = want.trim().to_lowercase();
    profiles.iter().find(|(_, n)| n.to_lowercase() == w).or_else(|| profiles.iter().find(|(d, _)| d.to_lowercase() == w)).cloned()
}

/// Where each browser keeps its profile list on this system (None: not on this OS).
pub fn profile_file(b: Browser) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let d = dirs::data_dir()?;
        return Some(match b {
            Browser::Chrome => d.join("Google/Chrome/Local State"),
            Browser::Edge => d.join("Microsoft Edge/Local State"),
            Browser::Brave => d.join("BraveSoftware/Brave-Browser/Local State"),
            Browser::Firefox => d.join("Firefox/profiles.ini"),
            Browser::Safari => return None,
        });
    }
    #[cfg(windows)]
    {
        return Some(match b {
            Browser::Chrome => dirs::data_local_dir()?.join("Google\\Chrome\\User Data\\Local State"),
            Browser::Edge => dirs::data_local_dir()?.join("Microsoft\\Edge\\User Data\\Local State"),
            Browser::Brave => dirs::data_local_dir()?.join("BraveSoftware\\Brave-Browser\\User Data\\Local State"),
            Browser::Firefox => dirs::data_dir()?.join("Mozilla\\Firefox\\profiles.ini"),
            Browser::Safari => return None,
        });
    }
    #[allow(unreachable_code)]
    { let _ = b; None }
}

/// The profiles of a browser on this computer ([(dir, name)]; empty when unknown).
pub fn profiles_on_disk(b: Browser) -> Vec<(String, String)> {
    let Some(p) = profile_file(b) else { return vec![] };
    let Ok(s) = std::fs::read_to_string(p) else { return vec![] };
    if b == Browser::Firefox { firefox_profiles(&s) } else { chromium_profiles(&s) }
}

/// Fills in each browser window's profile (from its title).
pub fn annotate(wins: &mut [AppWin], profiles: &dyn Fn(Browser) -> Vec<(String, String)>) {
    for w in wins.iter_mut() {
        if w.profile.is_some() { continue; }
        if let Some(b) = Browser::of_app(&w.app) { if b.chromium() { w.profile = profile_from_title(&w.title, &profiles(b)); } }
    }
}

/// What open_url does: which browser (None = the system default), which profile, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub browser: Option<Browser>,
    /// Chromium: the profile folder (`--profile-directory`); Firefox / Safari: the profile name.
    pub profile_arg: Option<String>,
    pub profile_name: Option<String>,
    /// The window it lands in (a new tab there), when known.
    pub window: Option<String>,
    /// Windows: the running browser's executable.
    pub exe: Option<String>,
}

/// Without a browser: the front-most browser window's browser (a new tab there), else the default
/// browser. A profile: the browser that has it (the named one, else a running one, else any).
pub fn plan_open(browser: &str, profile: &str, wins: &[AppWin], profiles: &dyn Fn(Browser) -> Vec<(String, String)>) -> Result<Plan, String> {
    let named = Browser::from_arg(browser);
    let mut by_z: Vec<&AppWin> = wins.iter().filter(|w| Browser::of_app(&w.app).is_some()).collect();
    by_z.sort_by_key(|w| w.z);
    let front_of = |b: Browser| by_z.iter().find(|w| Browser::of_app(&w.app) == Some(b)).copied();
    let profile = profile.trim();
    if profile.is_empty() {
        let b = named.or_else(|| by_z.first().and_then(|w| Browser::of_app(&w.app)));
        let w = b.and_then(front_of);
        return Ok(Plan { browser: b, profile_arg: None, profile_name: None, window: w.map(|w| w.title.clone()), exe: w.map(|w| w.exe.clone()).filter(|e| !e.is_empty()) });
    }
    let mut order: Vec<Browser> = vec![];
    if let Some(b) = named { order.push(b); } else {
        for w in &by_z { if let Some(b) = Browser::of_app(&w.app) { if !order.contains(&b) { order.push(b); } } }
        for b in Browser::ALL { if !order.contains(&b) { order.push(b); } }
    }
    let mut known = vec![];
    for b in order {
        if b == Browser::Safari {
            // Safari keeps no readable profile list: a window of that profile shows its name.
            if let Some(w) = by_z.iter().find(|w| Browser::of_app(&w.app) == Some(Browser::Safari) && w.title.to_lowercase().contains(&profile.to_lowercase())) {
                return Ok(Plan { browser: Some(b), profile_arg: Some(profile.to_string()), profile_name: Some(profile.to_string()), window: Some(w.title.clone()), exe: None });
            }
            if named == Some(Browser::Safari) { return Err(format!("Safari: no open window of the profile \"{profile}\" was found, and Safari cannot be told which profile to use. Ask the user to open a window of that profile first.")); }
            continue;
        }
        let ps = profiles(b);
        if let Some((dir, name)) = resolve_profile(profile, &ps) {
            let w = by_z.iter().find(|w| Browser::of_app(&w.app) == Some(b) && profile_from_title(&w.title, &ps).as_deref() == Some(name.as_str())).copied().or_else(|| front_of(b));
            let arg = if b.chromium() { dir } else { name.clone() };
            return Ok(Plan { browser: Some(b), profile_arg: Some(arg), profile_name: Some(name), window: None, exe: w.map(|w| w.exe.clone()).filter(|e| !e.is_empty()) });
        }
        for (_, n) in ps { known.push(format!("{} \"{n}\"", b.mac_app())); }
    }
    Err(if known.is_empty() { format!("No browser profile named \"{profile}\" was found. Ask the user which browser and profile to use.") }
        else { format!("No browser profile named \"{profile}\". Profiles on this computer: {}. Ask the user which one.", known.join(", ")) })
}

/// The list_apps result for the agent: windows front to back (titles of blocked apps hidden) plus
/// each browser's profiles.
pub fn summary(wins: &[AppWin], profiles: &dyn Fn(Browser) -> Vec<(String, String)>, note: &str) -> String {
    let mut ws: Vec<serde_json::Value> = vec![];
    for w in wins.iter().take(40) {
        let mut v = serde_json::to_value(w).unwrap_or_default();
        if super::policy::blocked(&w.app, &w.title).is_some() { v["title"] = "(hidden: blocked app)".into(); }
        if w.z == 0 { v["front"] = true.into(); }
        ws.push(v);
    }
    let mut browsers = vec![];
    for b in Browser::ALL {
        let ps = profiles(b);
        let running = wins.iter().any(|w| Browser::of_app(&w.app) == Some(b));
        if ps.is_empty() && !running { continue; }
        browsers.push(serde_json::json!({"browser": b.mac_app(), "running": running, "profiles": ps.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>()}));
    }
    let mut out = serde_json::json!({"windows": ws, "browsers": browsers});
    if !note.is_empty() { out["note"] = note.into(); }
    out.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn w(app: &str, title: &str, z: usize) -> AppWin { AppWin { app: app.into(), title: title.into(), z, visible: true, ..Default::default() } }
    fn profs(b: Browser) -> Vec<(String, String)> {
        match b {
            Browser::Chrome => vec![("Default".into(), "Work".into()), ("Profile 1".into(), "Personal".into())],
            Browser::Firefox => vec![("default-release".into(), "default-release".into())],
            _ => vec![],
        }
    }

    #[test]
    fn profile_files_parse() {
        let ls = r#"{"profile":{"info_cache":{"Default":{"name":"Work"},"Profile 1":{"name":"Personal"}}}}"#;
        assert_eq!(chromium_profiles(ls), vec![("Default".to_string(), "Work".to_string()), ("Profile 1".to_string(), "Personal".to_string())]);
        assert!(chromium_profiles("not json").is_empty());
        let ini = "[General]\nStartWithLastProfile=1\n\n[Profile1]\nName=Alice\nPath=x\n\n[Profile0]\nName=default-release\n[Install4F96]\nName=nope\n";
        assert_eq!(firefox_profiles(ini).iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["Alice", "default-release"]);
    }

    #[test]
    fn titles_names_and_matching() {
        let p = profs(Browser::Chrome);
        assert_eq!(profile_from_title("Amazon.com - Google Chrome - Work", &p).as_deref(), Some("Work"));
        assert_eq!(profile_from_title("Inbox - Personal - Microsoft Edge", &p).as_deref(), Some("Personal"));
        assert_eq!(profile_from_title("Work - Google Chrome", &p), None, "the page title itself is not a profile");
        assert_eq!(resolve_profile("personal", &p), Some(("Profile 1".into(), "Personal".into())));
        assert_eq!(resolve_profile("profile 1", &p), Some(("Profile 1".into(), "Personal".into())));
        assert_eq!(Browser::of_app("msedge.exe"), Some(Browser::Edge));
        assert_eq!(Browser::of_app("Google Chrome"), Some(Browser::Chrome));
        assert!(app_matches("chrome", &w("chrome.exe", "x", 0), ""));
        assert!(app_matches("Visual Studio Code", &w("Code.exe", "x", 0), ""));
        assert!(app_matches("notes", &w("Notes", "Shopping", 0), "shop"));
        assert!(!app_matches("notes", &w("Notes", "Shopping", 0), "taxes"));
        assert!(!app_matches("calc", &w("Notes", "", 0), ""));
    }

    #[test]
    fn open_url_picks_the_front_browser_or_the_named_profile() {
        let wins = vec![w("Notes", "list", 0), w("Firefox", "Docs", 1), w("Google Chrome", "Amazon.com - Google Chrome - Work", 2), w("Google Chrome", "Mail - Google Chrome - Personal", 3)];
        // no browser, no profile: a new tab in the front-most browser window
        let p = plan_open("", "", &wins, &profs).unwrap();
        assert_eq!((p.browser, p.window.as_deref()), (Some(Browser::Firefox), Some("Docs")));
        // no browser window at all: the system default
        assert_eq!(plan_open("", "", &wins[..1], &profs).unwrap().browser, None);
        // a profile name: the browser that has it, by folder for Chromium
        let p = plan_open("", "Personal", &wins, &profs).unwrap();
        assert_eq!((p.browser, p.profile_arg.as_deref(), p.profile_name.as_deref()), (Some(Browser::Chrome), Some("Profile 1"), Some("Personal")));
        let p = plan_open("firefox", "default-release", &wins, &profs).unwrap();
        assert_eq!(p.profile_arg.as_deref(), Some("default-release"));
        let e = plan_open("chrome", "Gaming", &wins, &profs).unwrap_err();
        assert!(e.contains("\"Work\"") && e.contains("\"Personal\""), "{e}");
        assert!(plan_open("safari", "Work", &wins, &profs).unwrap_err().contains("Safari"));
        let s = summary(&[w("1Password", "Vault - Bank", 0), w("Google Chrome", "x - Google Chrome - Work", 1)], &profs, "");
        assert!(s.contains("hidden: blocked app") && !s.contains("Vault") && s.contains("\"Personal\""), "{s}");
    }
}
