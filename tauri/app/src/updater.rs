//! Automatic updates from the signed feed (docs/update-feed.md).
//! - AppImage, Windows, macOS: the in-app updater reads latest-tauri.json; every
//!   file is checked against a minisign signature made by the release key.
//! - .deb installs: latest.json (ed25519 envelope, same key) is verified and the
//!   app only offers the download (it never replaces a system package).
//! Checks 15 s after start, then every 30 min; every 10 min while the last check
//! failed or the feed had no build for this platform yet (a partial promote).
//! Each request carries a cache-buster and Cache-Control: no-cache, so a promote is
//! seen at the next check. Nothing installs until the user
//! presses the restart button. Errors are quiet; the app keeps running.
use crate::state::{AppState, CmdError, CmdResult};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Serialize, Clone, Default)]
pub struct UpdateStatus {
    /// idle | checking | current | downloading | ready | available | error
    pub status: String,
    pub version: String,
    pub download_url: String,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<UpdateStatus>,
    ready: Mutex<Option<(Update, Vec<u8>)>>,
    busy: tokio::sync::Mutex<()>,
}

fn set(app: &tauri::AppHandle, s: UpdateStatus) {
    *app.state::<Updates>().status.lock().unwrap() = s.clone();
    let _ = app.emit("update-status", s);
}

fn test_feed() -> Option<url::Url> {
    std::env::var("OPENWISES_UPDATE_FEED").ok().and_then(|v| url::Url::parse(&v).ok()).filter(|u| u.host_str() == Some("127.0.0.1"))
}

/// The feed URL with a per-request cache-buster (?t=<unix seconds>).
fn fresh(mut u: url::Url) -> url::Url {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    u.query_pairs_mut().append_pair("t", &t.to_string());
    u
}

const FEED_TAURI: &str = "https://openwises.com/downloads/desktop/latest-tauri.json";

fn enabled() -> bool {
    !cfg!(debug_assertions) || test_feed().is_some()
}

/// 0.3.39: per-account beta channel. The centre serves GET /api/desktop/v1/feed[?kind=tauri]
/// (bearer auth): the beta feed when the account has desktop_beta, else the stable one.
/// The envelope stays signature-checked and asset URLs must stay on the feed origin, so the
/// centre picks a channel but can never serve an unsigned build. Any error = fixed stable feed.
async fn account_token(app: &tauri::AppHandle) -> Option<String> {
    let state = app.state::<Arc<AppState>>();
    crate::auth::with_api(&state, |t| async move { Ok(t) }).await.ok()
}

fn account_feed(app: &tauri::AppHandle, tauri_kind: bool) -> Option<url::Url> {
    let state = app.state::<Arc<AppState>>();
    let mut u = state.centre.join("/api/desktop/v1/feed").ok()?;
    if tauri_kind {
        u.query_pairs_mut().append_pair("kind", "tauri");
    }
    Some(u)
}

/// Stable feed origin: asset URLs from any feed must live there.
fn feed_origin() -> url::Origin {
    url::Url::parse(ow_core::update::FEED_URL).expect("static").origin()
}

fn is_deb_install() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none()
}

async fn check_deb(app: &tauri::AppHandle) -> Result<(), ()> {
    let state = app.state::<Arc<AppState>>();
    let stable = url::Url::parse(ow_core::update::FEED_URL).expect("static");
    let get = |u: url::Url, tok: Option<String>| {
        let mut rb = state.http.get(fresh(u)).header("Cache-Control", "no-cache").header("Pragma", "no-cache");
        if let Some(t) = tok { rb = rb.bearer_auth(t); }
        rb
    };
    let (feed, text) = match test_feed() {
        Some(u) => {
            let f = u.join("latest.json").unwrap_or(u);
            (f.clone(), get(f, None).send().await.map_err(|_| ())?.text().await.map_err(|_| ())?)
        }
        None => {
            let acct = match (account_feed(app, false), account_token(app).await) {
                (Some(u), Some(t)) => match get(u, Some(t)).send().await {
                    Ok(r) if r.status().as_u16() == 200 => r.text().await.ok(),
                    _ => None,
                },
                _ => None,
            };
            match acct {
                Some(t) => (stable.clone(), t),
                None => (stable.clone(), get(stable.clone(), None).send().await.map_err(|_| ())?.text().await.map_err(|_| ())?),
            }
        }
    };
    if text.len() > 64 * 1024 {
        return Err(());
    }
    let m = ow_core::update::verify_envelope(&text, &ow_core::update::public_key()).map_err(|_| ())?;
    if !ow_core::update::is_newer(&m.version, env!("CARGO_PKG_VERSION")) {
        set(app, UpdateStatus { status: "current".into(), ..Default::default() });
        return Ok(());
    }
    let Some(asset) = m.assets.get("linux-x64-deb") else {
        // Newer version without a build for us yet: retry soon.
        set(app, UpdateStatus { status: "current".into(), ..Default::default() });
        return Err(());
    };
    let url = feed.join(&asset.url).map_err(|_| ())?;
    if url.origin() != feed.origin() && url.origin() != feed_origin() {
        return Err(());
    }
    set(app, UpdateStatus { status: "available".into(), version: m.version, download_url: url.to_string() });
    Ok(())
}

async fn check_inner(app: &tauri::AppHandle) -> Result<(), ()> {
    let updates = app.state::<Updates>();
    let _guard = updates.busy.lock().await;
    if updates.ready.lock().unwrap().is_some() {
        return Ok(());
    }
    set(app, UpdateStatus { status: "checking".into(), ..Default::default() });
    if is_deb_install() {
        return check_deb(app).await;
    }
    let token = if test_feed().is_none() { account_token(app).await } else { None };
    let acct = token.as_ref().and(account_feed(app, true));
    let feed = match (test_feed(), acct.clone()) {
        (Some(u), _) => u.join("latest-tauri.json").map_err(|_| ())?,
        (None, Some(a)) => a,
        (None, None) => url::Url::parse(FEED_TAURI).expect("static"),
    };
    // 0.3.35: the same proxy rule as the app's own calls. A system proxy whose app is not running
    // (e.g. v2rayN quit, WinINET still set) is never used: direct, so a broken proxy cannot block updates.
    let builder = app.updater_builder().timeout(Duration::from_secs(60));
    let builder = match crate::tunnel::updater_proxy(&feed) { Some(p) => builder.proxy(p), None => builder.no_proxy() };
    let builder = match (&acct, &token) {
        (Some(_), Some(t)) => builder.header("Authorization", format!("Bearer {t}")).map_err(|_| ())?,
        _ => builder,
    };
    // Centre feed first; the plugin tries the next endpoint when one fails (404 before the centre ships it).
    let mut eps = vec![fresh(feed)];
    if acct.is_some() { eps.push(fresh(url::Url::parse(FEED_TAURI).expect("static"))); }
    let updater = builder
        .endpoints(eps)
        .and_then(|b| b.header("Cache-Control", "no-cache"))
        .and_then(|b| b.header("Pragma", "no-cache"))
        .and_then(|b| b.build())
        .map_err(|_| ())?;
    let Some(update) = updater.check().await.map_err(|_| ())? else {
        set(app, UpdateStatus { status: "current".into(), ..Default::default() });
        return Ok(());
    };
    let version = update.version.clone();
    set(app, UpdateStatus { status: "downloading".into(), version: version.clone(), ..Default::default() });
    // download() verifies the minisign signature with the built-in key.
    let bytes = update.download(|_, _| {}, || {}).await.map_err(|_| ())?;
    *updates.ready.lock().unwrap() = Some((update, bytes));
    set(app, UpdateStatus { status: "ready".into(), version, ..Default::default() });
    Ok(())
}

pub fn start(app: &tauri::AppHandle) {
    app.manage(Updates::default());
    if !enabled() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let failed = check_inner(&app).await.is_err();
            if failed {
                let ready = app.state::<Updates>().ready.lock().unwrap().as_ref().map(|(u, _)| u.version.clone());
                match ready {
                    Some(v) => set(&app, UpdateStatus { status: "ready".into(), version: v, ..Default::default() }),
                    None => set(&app, UpdateStatus { status: "error".into(), ..Default::default() }),
                }
            }
            tokio::time::sleep(next_check(failed)).await;
        }
    });
}

/// 30 min after a good check; 10 min after an error or a feed without our platform.
fn next_check(failed: bool) -> Duration {
    Duration::from_secs(if failed { 10 * 60 } else { 30 * 60 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feed_request_is_cache_busted() {
        let u = fresh(url::Url::parse(FEED_TAURI).unwrap());
        assert!(u.as_str().starts_with("https://openwises.com/downloads/desktop/latest-tauri.json?t="));
        assert!(u.query().unwrap()[2..].parse::<u64>().unwrap() > 1_700_000_000);
    }
    #[test]
    fn retries_sooner_after_a_failed_check() {
        assert_eq!(next_check(true), Duration::from_secs(600));
        assert_eq!(next_check(false), Duration::from_secs(1800));
    }
}

#[tauri::command]
pub fn update_status(updates: State<'_, Updates>) -> UpdateStatus {
    updates.status.lock().unwrap().clone()
}

#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> CmdResult<UpdateStatus> {
    if enabled() && check_inner(&app).await.is_err() {
        set(&app, UpdateStatus { status: "error".into(), ..Default::default() });
    }
    Ok(app.state::<Updates>().status.lock().unwrap().clone())
}

/// "Restart to update": installs the verified download and restarts.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let lang = state.lang();
    let ready = app.state::<Updates>().ready.lock().unwrap().take();
    let Some((update, bytes)) = ready else {
        return Err(CmdError::text("no_update", &lang, "还没有可安装的新版本。", "No update is ready yet."));
    };
    state.terms.close_all();
    let svc = state.sync.lock().unwrap().clone();
    if let Some(svc) = svc {
        svc.stop().await;
    }
    update.install(bytes).map_err(|_| CmdError::text("install", &lang, "安装更新失败，当前版本继续可用。", "Installing the update failed. This version keeps working."))?;
    app.restart();
}
