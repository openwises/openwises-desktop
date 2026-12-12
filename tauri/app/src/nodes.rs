//! My nodes (subscriptions), browse public nodes, links, language.
use crate::auth::with_api;
use crate::state::{AppState, CmdError, CmdResult};
use ow_core::api::{is_centre_link, Nodes, Subscription};
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

#[derive(Serialize)]
pub struct AppInfo {
    pub version: String,
    pub platform: String,
    pub arch: String,
    pub lang: String,
    pub centre: String,
    /// The embedded UI matches this build (start-up self-check, 0.3.20).
    pub integrity_ok: bool,
    /// Debug builds only: steps the window runs by itself (UI screenshots / e2e).
    pub script: String,
}

#[tauri::command]
pub fn app_info(state: State<'_, Arc<AppState>>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        platform: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        lang: state.lang(),
        centre: state.centre.to_string(),
        integrity_ok: crate::INTEGRITY_OK.load(std::sync::atomic::Ordering::SeqCst),
        script: if cfg!(debug_assertions) { std::env::var("OPENWISES_UI_SCRIPT").unwrap_or_default() } else { String::new() },
    }
}

#[tauri::command]
pub fn set_lang(state: State<'_, Arc<AppState>>, lang: String) -> String {
    // Native text exists in zh and en (every check is `lang == "zh"`), so other
    // languages get English there. The centre gets the language itself once it
    // accepts it (api::wire_lang), English before that.
    let l = ui_lang(&lang);
    *state.lang.lock().unwrap() = l.to_string();
    let _ = std::fs::write(state.data_dir.join("lang"), l);
    l.to_string()
}

/// The interface languages the window offers; anything else is English.
pub fn ui_lang(lang: &str) -> &'static str {
    match lang {
        "zh" => "zh",
        "vi" => "vi",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "id" => "id",
        "th" => "th",
        "lo" => "lo",
        _ => "en",
    }
}

pub async fn fetch_subscriptions(state: &AppState) -> CmdResult<Vec<Subscription>> {
    let lang = state.lang();
    let list = with_api(state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        async move { api.subscriptions(&t, &lang).await }
    })
    .await?;
    *PENDING.lock().unwrap() = list.pending_orders.clone().filter(|p| p.count > 0);
    let list = list.subscriptions;
    *state.subscriptions.lock().unwrap() = (ow_core::now_secs(), list.clone());
    Ok(list)
}

static PENDING: std::sync::Mutex<Option<ow_core::api::PendingOrders>> = std::sync::Mutex::new(None);

/// 「有 N 个未完成的订单 · 查看 ↗」 (from the last subscriptions read; none before centre -14).
#[tauri::command]
pub fn pending_orders() -> Option<ow_core::api::PendingOrders> {
    PENDING.lock().unwrap().clone()
}

#[tauri::command]
pub async fn subscriptions_list(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Subscription>> {
    fetch_subscriptions(&state).await
}

#[tauri::command]
pub async fn nodes_list(state: State<'_, Arc<AppState>>) -> CmdResult<Nodes> {
    let lang = state.lang();
    with_api(&state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        async move { api.nodes(&t, &lang).await }
    })
    .await
}

/// Opens a page of the main site (sign-in, checkout, subscriptions, key page) in
/// the system browser. Only https links on the main site are allowed.
#[tauri::command]
pub fn open_link(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, url: String) -> CmdResult<()> {
    let lang = state.lang();
    let allowed = is_centre_link(&state.centre, &url) || (state.centre.scheme() == "http" && url.starts_with(state.centre.as_str()));
    if !allowed {
        return Err(CmdError::text("link", &lang, "这个链接不是 OpenWises 主站链接，已拦截。", "That link is not on the OpenWises site and was blocked."));
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|_| CmdError::text("browser", &lang, "无法打开浏览器。", "Could not open your browser."))
}

/// Debug builds: e2e assertions from the window end up in the app log. No-op in release builds.
#[tauri::command]
pub fn ui_log(msg: String) {
    if cfg!(debug_assertions) {
        // stderr: unbuffered, so the e2e harness sees each line at once (drop hook).
        eprintln!("ui: {}", msg.chars().filter(|c| !c.is_control()).take(200).collect::<String>());
    }
}

/// The node host from an `openwises://connect` link that has not been handled yet.
#[tauri::command]
pub fn take_pending_node(state: State<'_, Arc<AppState>>) -> Option<String> {
    state.pending_node.lock().unwrap().take()
}

#[tauri::command]
pub fn take_pending_vscode(state: State<'_, Arc<AppState>>) -> bool {
    std::mem::take(&mut *state.pending_vscode.lock().unwrap())
}

#[derive(Serialize)]
pub struct NodeMatch {
    /// The user's subscription on that node, if any.
    pub sub_id: Option<String>,
    /// The centre lists the node (subscribed or public).
    pub known: bool,
}

/// Matches a node host (already validated) against the signed-in user's
/// subscriptions, then the centre's public node list.
#[tauri::command]
pub async fn resolve_node(state: State<'_, Arc<AppState>>, host: String) -> CmdResult<NodeMatch> {
    let lang = state.lang();
    let Some(host) = ow_core::api::node_host_from_origin(&format!("https://{host}")) else {
        return Ok(NodeMatch { sub_id: None, known: false });
    };
    let subs = fetch_subscriptions(&state).await?;
    if let Some(s) = ow_core::api::subscription_for_host(&subs, &host) {
        return Ok(NodeMatch { sub_id: Some(s.id.clone()), known: true });
    }
    let nodes = with_api(&state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        async move { api.nodes(&t, &lang).await }
    })
    .await?;
    Ok(NodeMatch { sub_id: None, known: ow_core::api::node_is_public(&nodes, &host) })
}

/// 论坛 and other centre pages, already signed in: ask the centre for a one-time
/// link and open it in the system browser. The link is never logged or stored.
#[tauri::command]
pub async fn web_handoff(app: tauri::AppHandle, state: State<'_, Arc<AppState>>, target: String, return_to: Option<String>) -> CmdResult<()> {
    let lang = state.lang();
    // forum, or "site" + a main-site path (0.3.19: 打开节点管理 / 设置套餐与价格, signed in).
    let ok_path = |p: &str| p.starts_with('/') && !p.starts_with("//") && p.len() < 300 && !p.contains("..") && p.chars().all(|c| c.is_ascii_graphic());
    let rt = return_to.filter(|p| target == "site" && ok_path(p));
    if target != "forum" && !(target == "site" && rt.is_some()) { return Err(CmdError::text("invalid_target", &lang, "无法打开这个页面。", "This page can't be opened.")); }
    let url = with_api(&state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        let target = target.clone();
        let rt = rt.clone();
        async move { api.web_handoff_to(&target, rt.as_deref(), &t, &lang).await }
    }).await?;
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|_| CmdError::text("browser", &lang, "无法打开浏览器。", "Could not open your browser."))
}

/// The user picked a language in Settings: save it on the account too (centre
/// -14+), so it follows them to other computers. Returns false when this centre
/// cannot save it yet; the choice is kept on this computer either way.
#[tauri::command]
pub async fn account_lang_set(state: State<'_, Arc<AppState>>, lang: String) -> CmdResult<bool> {
    let l = ui_lang(&lang).to_string();
    let r = with_api(&state, |t| {
        let api = state.api.clone();
        let l = l.clone();
        async move { api.set_account_lang(&l, &t).await }
    }).await?;
    Ok(r.is_some())
}

#[cfg(test)]
mod lang_tests {
    #[test]
    fn interface_languages_map_and_fall_back_to_english() {
        for l in ["zh", "en", "vi", "fr", "de", "es", "id", "th", "lo"] { assert_eq!(super::ui_lang(l), l); }
        assert_eq!(super::ui_lang("pt"), "en");
        assert_eq!(super::ui_lang(""), "en");
    }
}

/// 0.3.37: the account's Desktop UI prefs on the centre (hidden nodes of 「我的节点」).
#[derive(Serialize)]
pub struct Prefs { available: bool, prefs: serde_json::Value, etag: String, conflict: bool }

#[tauri::command]
pub async fn prefs_get(state: State<'_, Arc<AppState>>) -> CmdResult<Prefs> {
    let r = with_api(&state, |t| { let api = state.api.clone(); async move { api.prefs_get(&t).await } }).await?;
    Ok(match r {
        None => Prefs { available: false, prefs: serde_json::json!({}), etag: String::new(), conflict: false },
        Some((prefs, etag)) => Prefs { available: true, prefs, etag, conflict: false },
    })
}

/// Only small UI prefs: an object of at most 4 KB (never secrets, paths or chat data).
#[tauri::command]
pub async fn prefs_put(state: State<'_, Arc<AppState>>, prefs: serde_json::Value, etag: String) -> CmdResult<Prefs> {
    let lang = state.lang();
    if !prefs.is_object() || prefs.to_string().len() > 3800 { return Err(CmdError::text("prefs", &lang, "设置太大，无法同步。", "These settings are too large to sync.")); }
    let if_match = if etag.is_empty() { "\"0\"".to_string() } else { etag };
    let r = with_api(&state, |t| { let api = state.api.clone(); let (p, m) = (prefs.clone(), if_match.clone()); async move { api.prefs_put(&t, &m, &p).await } }).await?;
    Ok(match r {
        None => Prefs { available: false, prefs: serde_json::json!({}), etag: String::new(), conflict: false },
        Some(ow_core::api::PrefsPut::Saved(prefs, etag)) => Prefs { available: true, prefs, etag, conflict: false },
        Some(ow_core::api::PrefsPut::Conflict(prefs, etag)) => Prefs { available: true, prefs, etag, conflict: true },
    })
}
