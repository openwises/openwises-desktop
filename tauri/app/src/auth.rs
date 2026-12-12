//! Sign in with OpenWises (system browser + PKCE + loopback redirect), token
//! storage in the OS keychain (file with owner-only access as a fallback when no
//! keychain service is running), refresh rotation and sign-out.
use crate::state::{AppState, CmdError, CmdResult};
use ow_core::api::{ApiError, Me};
use ow_core::oauth::{AuthError, Loopback, Tokens};
use ow_core::pkce::{authorize_url, parse_callback, Callback, Pkce};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

const KEYRING_SERVICE: &str = "com.openwises.desktop";
const KEYRING_USER: &str = "sign-in";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(600);

fn fallback_file(state: &AppState) -> PathBuf {
    state.data_dir.join("sign-in.json")
}

pub(crate) fn write_private(path: &PathBuf, body: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        use std::io::Write;
        o.open(&tmp)?.write_all(body)?;
    }
    std::fs::rename(&tmp, path)
}

pub fn store_tokens(state: &AppState, t: Option<&Tokens>) {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER);
    let file = fallback_file(state);
    match t {
        Some(t) => {
            let body = serde_json::to_string(t).expect("json");
            let in_keyring = entry.as_ref().map(|e| e.set_password(&body).is_ok()).unwrap_or(false);
            if in_keyring {
                let _ = std::fs::remove_file(&file);
            } else {
                let _ = write_private(&file, body.as_bytes());
            }
        }
        None => {
            if let Ok(e) = entry {
                let _ = e.delete_credential();
            }
            let _ = std::fs::remove_file(&file);
        }
    }
}

pub fn load_tokens(state: &AppState) -> Option<Tokens> {
    if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        if let Ok(s) = e.get_password() {
            if let Ok(t) = serde_json::from_str(&s) {
                return Some(t);
            }
        }
    }
    std::fs::read_to_string(fallback_file(state)).ok().and_then(|s| serde_json::from_str(&s).ok())
}

fn signed_out(lang: &str) -> CmdError {
    CmdError::text("signed_out", lang, "请先登录 OpenWises。", "Sign in with OpenWises first.")
}

/// A valid access token, refreshing (and storing the rotated refresh token) when needed.
pub async fn access_token(state: &AppState, force_refresh: bool) -> CmdResult<String> {
    let lang = state.lang();
    let mut guard = state.tokens.lock().await;
    let Some(t) = guard.clone() else { return Err(signed_out(&lang)) };
    let now = ow_core::now_secs();
    if !force_refresh && !t.access_expiring(now, 60) {
        return Ok(t.access_token);
    }
    // Another process of this app (the ssh ProxyCommand helper) may have
    // refreshed already: take its newer tokens instead of a stale refresh.
    let t = match load_tokens(state) {
        Some(s) if s.refresh_token != t.refresh_token && s.refresh_expires_at > now => {
            *guard = Some(s.clone());
            if !force_refresh && !s.access_expiring(now, 60) {
                return Ok(s.access_token);
            }
            s
        }
        _ => t,
    };
    if t.refresh_expires_at <= now {
        *guard = None;
        store_tokens(state, None);
        return Err(CmdError::text("signed_out", &lang, "登录已失效，请重新登录。", "Your sign-in has expired. Sign in again."));
    }
    match state.oauth.refresh(&t.refresh_token).await {
        Ok(n) => {
            store_tokens(state, Some(&n));
            let token = n.access_token.clone();
            *guard = Some(n);
            Ok(token)
        }
        Err(e) if e.code == "invalid_grant" || e.code == "invalid_client" => {
            *guard = None;
            store_tokens(state, None);
            Err(CmdError::auth(&e, &lang))
        }
        Err(e) => Err(CmdError::auth(&e, &lang)),
    }
}

/// Runs an API call with a token; on `invalid_token` refreshes once and retries.
pub async fn with_api<T, F, Fut>(state: &AppState, call: F) -> CmdResult<T>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    let lang = state.lang();
    let token = access_token(state, false).await?;
    match call(token).await {
        Ok(v) => Ok(v),
        // An expired token, or a grant made before a new scope: refresh once and retry.
        Err(e) if e.code == "invalid_token" || e.code == "insufficient_scope" => {
            let token = access_token(state, true).await?;
            call(token).await.map_err(|e| after_api_error(state, e, &lang))
        }
        Err(e) => Err(after_api_error(state, e, &lang)),
    }
}

fn after_api_error(state: &AppState, e: ApiError, lang: &str) -> CmdError {
    if e.needs_sign_in() {
        if let Ok(mut g) = state.tokens.try_lock() {
            *g = None;
        }
        store_tokens(state, None);
        return CmdError::new("signed_out", e.message(lang));
    }
    CmdError::api(&e, lang)
}

#[derive(Serialize)]
pub struct AuthStatus {
    pub signed_in: bool,
    pub me: Option<Me>,
}

#[tauri::command]
pub async fn auth_status(state: State<'_, Arc<AppState>>) -> CmdResult<AuthStatus> {
    if state.tokens.lock().await.is_none() {
        return Ok(AuthStatus { signed_in: false, me: None });
    }
    let lang = state.lang();
    match with_api(&state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        async move { api.me(&t, &lang).await }
    })
    .await
    {
        Ok(me) => Ok(AuthStatus { signed_in: true, me: Some(me) }),
        Err(e) if e.code == "signed_out" => Ok(AuthStatus { signed_in: false, me: None }),
        // Offline: still signed in, just no profile right now (the UI fetches it again quietly).
        Err(e) => { crate::workspace::applog(&state, &format!("auth_status: profile not loaded ({} {})", e.code, e.message.chars().take(120).collect::<String>())); Ok(AuthStatus { signed_in: true, me: None }) }
    }
}

/// Opens the centre's sign-in in the system browser and waits for the redirect.
#[tauri::command]
pub async fn auth_sign_in(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<AuthStatus> {
    let lang = state.lang();
    let pkce = Pkce::new();
    let lb = Loopback::bind().await.map_err(|_| CmdError::text("loopback", &lang, "无法在本机打开登录回调端口。", "Could not open the local sign-in port."))?;
    let redirect = lb.redirect_uri();
    let url = authorize_url(&state.centre, &redirect, &pkce, &lang);
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url(url.as_str(), None::<&str>).map_err(|_| CmdError::text("browser", &lang, "无法打开浏览器。", "Could not open your browser."))?;
    }
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    *state.sign_in_cancel.lock().unwrap() = Some(cancel_tx);
    let mut deep = state.deep_link_tx.subscribe();
    let expected = pkce.state.clone();
    let from_deep_link = async move {
        loop {
            match deep.recv().await {
                Ok(q) => match parse_callback(&q, &expected) {
                    Ok(Callback::Code(c)) => return Ok(c),
                    Ok(Callback::Denied) => return Err(AuthError::new("access_denied", "你在网页上选择了拒绝，未登录。", "You chose Deny, so the app is not signed in.")),
                    Ok(Callback::Error { code, description }) => return Err(AuthError { code, message_zh: format!("登录失败：{description}"), message_en: format!("Sign-in failed: {description}") }),
                    Err(_) => continue,
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => std::future::pending::<()>().await,
            }
        }
    };
    let code = tokio::select! {
        r = lb.wait(&pkce, SIGN_IN_TIMEOUT) => r,
        r = from_deep_link => r,
        _ = cancel_rx => Err(AuthError::new("cancelled", "已取消登录。", "Sign-in cancelled.")),
    };
    *state.sign_in_cancel.lock().unwrap() = None;
    let code = code.map_err(|e| CmdError::auth(&e, &lang))?;
    let tokens = state.oauth.exchange(&code, &redirect, &pkce).await.map_err(|e| CmdError::auth(&e, &lang))?;
    store_tokens(&state, Some(&tokens));
    *state.tokens.lock().await = Some(tokens);
    {
        use tauri::Manager;
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
    auth_status(state).await
}

#[tauri::command]
pub fn auth_cancel(state: State<'_, Arc<AppState>>) {
    if let Some(tx) = state.sign_in_cancel.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

/// Ends the sign-in on the centre (best effort) and deletes every local copy.
#[tauri::command]
pub async fn auth_sign_out(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let t = state.tokens.lock().await.take();
    store_tokens(&state, None);
    state.cancel_connections();
    *state.subscriptions.lock().unwrap() = (0, Vec::new());
    state.terms.close_all();
    crate::sync::stop_all(&state).await;
    if let Some(t) = t {
        let _ = tokio::time::timeout(Duration::from_secs(10), state.oauth.revoke(&t.refresh_token)).await;
    }
    Ok(())
}
