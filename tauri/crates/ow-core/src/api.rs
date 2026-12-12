//! Client for the centre's desktop API v1 (`{centre}/api/desktop/v1`, GET only).
//! Unknown fields are ignored and missing ones default, as the contract asks.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub zh: String,
    pub en: String,
}

impl ApiError {
    pub fn new(status: u16, code: &str, zh: &str, en: &str) -> Self {
        ApiError { status, code: code.into(), zh: zh.into(), en: en.into() }
    }
    pub fn message(&self, lang: &str) -> &str {
        if lang == "zh" {
            &self.zh
        } else {
            &self.en
        }
    }
    pub fn needs_sign_in(&self) -> bool {
        matches!(self.code.as_str(), "invalid_token" | "insufficient_scope" | "account_disabled" | "signed_out")
    }
    pub fn network() -> Self {
        Self::new(0, "network", "无法连接 OpenWises，请检查网络后重试。", "Can't reach OpenWises. Check your network and try again.")
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.en)
    }
}
impl std::error::Error for ApiError {}

#[derive(Deserialize, Default)]
struct ErrMsg {
    #[serde(default)]
    zh: String,
    #[serde(default)]
    en: String,
}
#[derive(Deserialize)]
struct ErrInner {
    code: String,
    #[serde(default)]
    message: ErrMsg,
}
#[derive(Deserialize)]
struct ErrBody {
    error: ErrInner,
}

/// Maps a non-200 reply to an error with both languages.
pub fn parse_error(status: u16, body: &str) -> ApiError {
    if let Ok(b) = serde_json::from_str::<ErrBody>(body) {
        let (zh, en) = (b.error.message.zh, b.error.message.en);
        let fallback = fallback_message(&b.error.code);
        return ApiError {
            status,
            zh: if zh.is_empty() { fallback.0.into() } else { zh },
            en: if en.is_empty() { fallback.1.into() } else { en },
            code: b.error.code,
        };
    }
    let code = match status {
        401 => "invalid_token",
        403 => "insufficient_scope",
        404 => "not_found",
        429 => "rate_limited",
        _ => "unavailable",
    };
    let (zh, en) = fallback_message(code);
    ApiError::new(status, code, zh, en)
}

fn fallback_message(code: &str) -> (&'static str, &'static str) {
    match code {
        "invalid_token" => ("登录已失效，请重新登录。", "Your sign-in has expired. Sign in again."),
        "insufficient_scope" => ("这项内容需要重新授权，请重新登录。", "This needs a new authorization. Sign in again."),
        "account_disabled" => ("账号已停用，请联系平台。", "This account is disabled. Contact OpenWises."),
        "not_found" => ("找不到这项订阅。", "Subscription not found."),
        "rate_limited" => ("请求太频繁，请稍后再试。", "Too many requests. Try again shortly."),
        _ => ("服务暂时不可用，请稍后重试。", "Temporarily unavailable. Try again later."),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Links {
    pub account: String,
    pub subscriptions: String,
    pub network: String,
    pub node: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Me {
    pub id: String,
    pub email: String,
    pub name: String,
    pub email_verified: bool,
    pub lang: String,
    /// The language saved on the account ("" = none). Absent on centres before -14.
    pub lang_saved: Option<String>,
    pub scopes: Vec<String>,
    pub links: Links,
    /// Server switches for features that depend on the centre (absent = off).
    pub features: Features,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Features {
    /// Buyer-pays pricing is live: the sharer card may say 零成本分享.
    pub sharer_zero_cost: bool,
    /// Host scripts + install-code endpoint are live: 在这台电脑上部署节点 may show.
    pub node_host: bool,
    /// Centre -16: the install-code POST takes host_machine and may answer reattach_offer.
    pub node_reattach: bool,
    /// 简单对话 (chat without a terminal): hidden since 0.3.29 unless the centre switches it on.
    pub simple_chat: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NodeRef {
    pub instance_id: String,
    pub name: String,
    pub host: String,
    /// #N and the location the centre sends (-14a); dropped before 0.3.21.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_no: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub country: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continent: Option<String>,
    /// Centre -15x: "7-tokyo" and "/n/7-tokyo" (node pages by number; the host is only for connecting).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node_slug: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Plan {
    pub name: String,
    /// Localized plan names from the centre when the node operator gave them
    /// (the window prefers name_<lang>, then `name`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name_en: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name_zh: String,
    pub seats: i64,
    pub price_minor: i64,
    pub currency: String,
    pub period: String,
    pub price_label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Renewal {
    pub auto_renew: bool,
    pub reason: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Lifecycle {
    pub state: String,
    pub notice: String,
    pub renew_url: String,
    pub update_payment_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiUsage {
    pub h5_pct: Option<f64>,
    pub week_pct: Option<f64>,
    /// Optional reset times (Unix seconds); 0/absent = unknown.
    pub h5_reset: Option<i64>,
    pub week_reset: Option<i64>,
    /// Centre: ≥ 80% of the 5-hour allowance used (fresh report).
    pub h5_warn: Option<bool>,
    /// Centre: when the 5-hour window resets (Unix seconds), when the node reported it.
    pub h5_reset_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiFamily {
    pub family: String,
    pub name: String,
    pub usage: Option<AiUsage>,
    /// Usage contract with the centre: "ok" | "upstream_signed_out" | "no_data"
    /// (unknown values are treated as no data).
    pub usage_state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkspaceFlag {
    pub available: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscription {
    pub id: String,
    pub node: NodeRef,
    pub plan: Plan,
    pub status: String,
    pub status_label: String,
    pub state: String,
    pub delivered: bool,
    pub usable: bool,
    pub period_end: i64,
    pub manual: bool,
    /// 0.3.43: the centre refunded this seat (revoked + refunded = 已退款; revoked alone = 已结束).
    pub refunded: bool,
    pub renewal: Renewal,
    pub lifecycle: Lifecycle,
    pub endpoint: String,
    pub ai: Vec<AiFamily>,
    pub usage_updated: i64,
    pub workspace: WorkspaceFlag,
    pub links: Links,
    /// Centre -15v: the seat's human name (localized; the user's rename wins). "" before -15v.
    pub display_name: String,
    /// Centre: the grey seat id, the last 6 characters of the seat id. "" from an older centre.
    pub short_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscriptions {
    pub subscriptions: Vec<Subscription>,
    /// Open checkouts not paid yet (centre -14): one line in Desktop, never seat cards.
    #[serde(default)]
    pub pending_orders: Option<PendingOrders>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PendingOrders {
    pub count: u32,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SshInfo {
    pub host: String,
    pub port: u16,
    pub username: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HostKey {
    #[serde(rename = "type")]
    pub key_type: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SshKeyInfo {
    pub registered: bool,
    pub fingerprint: String,
    pub register_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Workspace {
    pub subscription_id: String,
    pub node: NodeRef,
    pub status: String,
    pub status_label: String,
    pub missing: Vec<String>,
    pub ssh: SshInfo,
    pub host_keys: Vec<HostKey>,
    pub ssh_key: SshKeyInfo,
    pub workspace_path: String,
    pub updated: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NodePlan {
    pub offer_id: i64,
    pub name: String,
    pub ai_category: String,
    pub seats: i64,
    pub price_minor: i64,
    pub currency: String,
    pub period: String,
    pub price_label: String,
    pub buy_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Seats {
    pub total: i64,
    pub used: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PublicNode {
    pub host: String,
    /// The node number (#N) everyone refers to (0.3.21: it was dropped here, so cards had no #N).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_no: Option<i64>,
    /// Directory continent key (AS, EU, ...) and the site chip state, when the centre sends them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub name: String,
    pub country: String,
    pub country_name: String,
    pub city: String,
    pub description: String,
    pub online: bool,
    pub last_seen: i64,
    pub seats: Seats,
    pub buyable: bool,
    pub plans: Vec<NodePlan>,
    pub visit_url: String,
    /// Centre -15x node page path ("/n/7-tokyo").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node_path: String,
    /// 0.3.38: card fields passed through as sent (likes, views, joined_at, featured, never_online, mine).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Nodes {
    pub nodes: Vec<PublicNode>,
    pub network_url: String,
    /// Coming-soon places, the continent tabs, the notify link and the account default tab
    /// (centre; passed through as sent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placeholders: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continents: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,
}

/// A subscription id as the centre issues it (`sco_` + hex); anything else is refused
/// before it reaches a URL path.
pub fn valid_subscription_id(id: &str) -> bool {
    (5..=80).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Hygiene actions the app may ask for (the node refuses anything else too).
pub const HYGIENE_ACTIONS: [&str; 8] = ["ws-scan", "ws-clean", "ws-delete", "ws-trash", "ws-restore", "ws-usage", "ws-holders", "ws-end"];

/// The request body `{"action", "args"}`; None for an unknown action or non-object args.
pub fn hygiene_body(action: &str, args: serde_json::Value) -> Option<serde_json::Value> {
    if !HYGIENE_ACTIONS.contains(&action) {
        return None;
    }
    let args = match args {
        serde_json::Value::Null => serde_json::json!({}),
        v @ serde_json::Value::Object(_) => v,
        _ => return None,
    };
    Some(serde_json::json!({ "action": action, "args": args }))
}

/// Reads the relay reply: 200 `{"ok":true,"result":{..}}` gives the result; a node older than
/// 1.0.29 is `node_too_old`; anything else is the centre/node error.
pub fn hygiene_reply(status: u16, body: &str) -> Result<serde_json::Value, ApiError> {
    if status == 200 {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
            if v.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                return Ok(v.get("result").cloned().unwrap_or(serde_json::json!({})));
            }
        }
    }
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    if v.get("error").and_then(|x| x.as_str()) == Some("node_too_old") {
        return Err(ApiError::new(status, "node_too_old", "这个节点需要更新后才能清理。", "This node needs an update before it can clean up."));
    }
    Err(parse_error(status, body))
}

/// True when `link` is an https URL on the centre's own origin (links the app may open).
pub fn is_centre_link(centre: &url::Url, link: &str) -> bool {
    match url::Url::parse(link) {
        Ok(u) => u.scheme() == "https" && u.origin() == centre.origin() && u.username().is_empty() && u.password().is_none(),
        Err(_) => false,
    }
}

/// `openwises://connect?site=<node origin>` from a node portal's
/// 「在 OpenWises Desktop 中打开」 button. Returns the node host only for an
/// https origin under openwises.com (no port, user, path, query or fragment);
/// anything else is ignored.
pub fn parse_connect_link(link: &str) -> Option<String> {
    let u = url::Url::parse(link).ok()?;
    if u.scheme() != "openwises" || u.host_str() != Some("connect") {
        return None;
    }
    let site = u.query_pairs().find(|(k, _)| k == "site").map(|(_, v)| v.into_owned())?;
    node_host_from_origin(&site)
}

/// The host of an https node origin under openwises.com, else None.
pub fn node_host_from_origin(origin: &str) -> Option<String> {
    let s = url::Url::parse(origin.trim()).ok()?;
    if s.scheme() != "https" || !s.username().is_empty() || s.password().is_some() || s.port().is_some() || s.query().is_some() || s.fragment().is_some() || !(s.path().is_empty() || s.path() == "/") {
        return None;
    }
    let host = s.host_str()?.to_ascii_lowercase();
    let label = host.strip_suffix(".openwises.com")?;
    if label.is_empty() || label.contains('.') || !label.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') || label.starts_with('-') {
        return None; // one label only: <node>.openwises.com
    }
    Some(host)
}

fn host_of(s: &str) -> Option<String> {
    url::Url::parse(s).ok().and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase())).or_else(|| (!s.is_empty()).then(|| s.to_ascii_lowercase()))
}

/// The user's subscription on that node (usable ones first), matched by the node
/// host the centre reports or the node endpoint.
pub fn subscription_for_host<'a>(subs: &'a [Subscription], host: &str) -> Option<&'a Subscription> {
    let on_node = |s: &&Subscription| host_of(&s.node.host).as_deref() == Some(host) || host_of(&s.endpoint).as_deref() == Some(host);
    subs.iter().filter(on_node).find(|s| s.usable).or_else(|| subs.iter().find(on_node))
}

/// True when the centre lists this host as a public node.
pub fn node_is_public(nodes: &Nodes, host: &str) -> bool {
    nodes.nodes.iter().any(|n| host_of(&n.host).as_deref() == Some(host))
}

/// Set once /me shows `lang_saved` (centre -14+): the centre then accepts
/// vi / id / th / lo and falls back to English itself. Older centres fall back to
/// Chinese for unknown codes, so until then those languages are sent as "en".
pub static CENTRE_ALL_LANGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The web hand-off request body. `lang` is the app's language unchanged (0.3.32): the centre hands
/// it to the forum as app_lang; only codes the app itself offers are sent.
pub fn handoff_body(target: &str, return_to: Option<&str>, lang: &str) -> serde_json::Value {
    let mut b = match return_to { Some(r) => serde_json::json!({ "target": target, "return_to": r, "desktop": true }), None => serde_json::json!({ "target": target }) };
    if matches!(lang, "zh" | "en" | "vi" | "fr" | "de" | "es" | "id" | "th" | "lo") { b["lang"] = serde_json::Value::String(lang.to_string()); }
    b
}

/// The `lang` query value for the centre.
pub fn wire_lang(lang: &str) -> &'static str {
    let all = CENTRE_ALL_LANGS.load(std::sync::atomic::Ordering::SeqCst);
    match lang {
        "zh" => "zh",
        "vi" if all => "vi",
        "fr" if all => "fr",
        "de" if all => "de",
        "es" if all => "es",
        "id" if all => "id",
        "th" if all => "th",
        "lo" if all => "lo",
        _ => "en",
    }
}

#[derive(Clone)]
pub struct ApiClient {
    pub centre: url::Url,
    http: reqwest::Client,
}

impl ApiClient {
    pub fn new(centre: url::Url, http: reqwest::Client) -> Self {
        ApiClient { centre, http }
    }

    pub async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str, token: &str, lang: &str) -> Result<T, ApiError> {
        let mut url = self.centre.join(&format!("/api/desktop/v1/{path}")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.get(url).bearer_auth(token).header("Accept", "application/json").send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 {
            return Err(parse_error(status, &body));
        }
        serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))
    }

    pub async fn me(&self, token: &str, lang: &str) -> Result<Me, ApiError> {
        // 测试模式 (hidden, per device): the centre may unlock gated endpoints.
        let me: Me = self.get("me", token, lang).await?;
        if me.lang_saved.is_some() {
            CENTRE_ALL_LANGS.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(me)
    }
    /// Desktop UI prefs of the account (centre -64, docs/desktop-api.md 3.9): (prefs, ETag).
    /// Ok(None): this centre has no prefs endpoint (404); the Desktop keeps them locally.
    pub async fn prefs_get(&self, token: &str) -> Result<Option<(serde_json::Value, String)>, ApiError> {
        let url = self.centre.join("/api/desktop/v1/me/prefs").map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        let resp = self.http.get(url).bearer_auth(token).header("Accept", "application/json").send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status == 404 { return Ok(None); }
        if status != 200 { return Err(parse_error(status, &body)); }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))?;
        Ok(Some((v.get("prefs").cloned().unwrap_or_else(|| serde_json::json!({})), etag)))
    }
    /// Replaces the prefs document when `if_match` is still current. Ok(None): no endpoint (404).
    /// Conflict (412): the stored document and its ETag, for a merge and one retry.
    pub async fn prefs_put(&self, token: &str, if_match: &str, prefs: &serde_json::Value) -> Result<Option<PrefsPut>, ApiError> {
        let url = self.centre.join("/api/desktop/v1/me/prefs").map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        let resp = self.http.put(url).bearer_auth(token).header("Accept", "application/json").header("If-Match", if_match)
            .json(&serde_json::json!({ "version": 1, "prefs": prefs })).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status == 404 { return Ok(None); }
        let v: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        match status {
            200 => Ok(Some(PrefsPut::Saved(v.get("prefs").cloned().unwrap_or_else(|| serde_json::json!({})), etag))),
            412 => {
                let cur = v.get("current").or_else(|| v.pointer("/error/current")).and_then(|c| c.get("prefs")).cloned().unwrap_or_else(|| serde_json::json!({}));
                Ok(Some(PrefsPut::Conflict(cur, etag)))
            }
            _ => Err(parse_error(status, &body)),
        }
    }
    /// Saves the interface language on the account (PATCH /me, centre -14+), so it
    /// follows the user to other computers and the website. Ok(None): this centre
    /// cannot save it yet (404); the choice stays on this computer.
    pub async fn set_account_lang(&self, lang: &str, token: &str) -> Result<Option<Me>, ApiError> {
        let mut url = self.centre.join("/api/desktop/v1/me").map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.patch(url).bearer_auth(token).header("Accept", "application/json")
            .json(&serde_json::json!({ "lang": lang })).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status == 404 {
            return Ok(None);
        }
        if status != 200 {
            return Err(parse_error(status, &body));
        }
        let me: Me = serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))?;
        Ok(Some(me))
    }
    pub async fn subscriptions(&self, token: &str, lang: &str) -> Result<Subscriptions, ApiError> {
        self.get("subscriptions", token, lang).await
    }
    pub async fn workspace(&self, id: &str, token: &str, lang: &str) -> Result<Workspace, ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        self.get(&format!("subscriptions/{id}/workspace"), token, lang).await
    }
    /// A one-time wss:// link that carries the workspace SSH connection through
    /// the node's HTTPS origin (no open port on the node).
    pub async fn channel(&self, id: &str, token: &str, lang: &str) -> Result<String, ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        let mut url = self.centre.join(&format!("/api/desktop/v1/subscriptions/{id}/channel")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.post(url).bearer_auth(token).header("Accept", "application/json").json(&serde_json::json!({})).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 {
            return Err(parse_error(status, &body));
        }
        #[derive(Deserialize)]
        struct L {
            url: String,
        }
        let l: L = serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))?;
        let e2e_ws = cfg!(debug_assertions) && std::env::var("OPENWISES_E2E_WS").is_ok_and(|v| v == "1") && l.url.starts_with("ws://");
        if !l.url.starts_with("wss://") && !e2e_ws {
            return Err(ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."));
        }
        Ok(l.url)
    }

    /// Route relays the centre offers for this seat's node (speed plan 2b):
    /// the node's instance id and [(relay id, wss:// base)]. An empty list
    /// (or an older centre without the endpoint) means no relay routes.
    pub async fn relays(&self, id: &str, token: &str) -> Result<(String, Vec<(String, String)>), ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        let url = self.centre.join(&format!("/api/desktop/v1/subscriptions/{id}/relays")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        let resp = self.http.get(url).bearer_auth(token).header("Accept", "application/json").send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok((String::new(), Vec::new()));
        }
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 {
            return Err(parse_error(status, &body));
        }
        #[derive(Deserialize)]
        struct R {
            id: String,
            url: String,
        }
        #[derive(Deserialize)]
        struct L {
            #[serde(default)]
            node: String,
            #[serde(default)]
            relays: Vec<R>,
        }
        let l: L = serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))?;
        let ok_id = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        if !ok_id(&l.node) {
            return Ok((String::new(), Vec::new()));
        }
        let relays = l.relays.into_iter().filter(|r| ok_id(&r.id) && r.url.starts_with("wss://") && !r.url.contains(['?', '#', ' '])).take(8)
            .map(|r| (r.id, r.url.trim_end_matches('/').to_string())).collect();
        Ok((l.node, relays))
    }

    /// Registers this computer's public key for a seat's workspace (the
    /// centre hands it to the node, which installs it for the account).
    /// See [`key_registration`] for how the reply is read (centre -15q).
    pub async fn register_ssh_key(&self, id: &str, public_key: &str, token: &str, lang: &str) -> Result<KeyRegistration, ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        let mut url = self.centre.join(&format!("/api/desktop/v1/subscriptions/{id}/ssh-key")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&serde_json::json!({ "public_key": public_key }))
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        key_registration(status, &body)
    }
    /// Renames a seat (centre -15v): 1-40 characters, "" resets to the default name.
    pub async fn rename_seat(&self, id: &str, name: &str, token: &str, lang: &str) -> Result<(), ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        let mut url = self.centre.join(&format!("/api/desktop/v1/subscriptions/{id}/name")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.post(url).bearer_auth(token).header("Accept", "application/json")
            .json(&serde_json::json!({ "name": name })).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 && status != 204 { return Err(parse_error(status, &body)); }
        Ok(())
    }
    /// 0.3.48 「清理重复文件」: one hygiene action on a seat's shared workspace, relayed by the
    /// centre to the node (centre 94, node 1.0.29). Returns the node's `result` object.
    pub async fn workspace_hygiene(&self, id: &str, action: &str, args: serde_json::Value, token: &str, lang: &str) -> Result<serde_json::Value, ApiError> {
        if !valid_subscription_id(id) {
            return Err(ApiError::new(404, "not_found", "找不到这项订阅。", "Subscription not found."));
        }
        let body = hygiene_body(action, args).ok_or_else(|| ApiError::new(0, "bad_action", "无效请求", "Invalid request"))?;
        let mut url = self.centre.join(&format!("/api/desktop/v1/subscriptions/{id}/workspace")).map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.post(url).bearer_auth(token).header("Accept", "application/json")
            .json(&body).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(|_| ApiError::network())?;
        hygiene_reply(status, &text)
    }
    /// One-time link that signs the system browser in to a centre web page
    /// (docs/desktop-api.md §3.6, target "forum"). The URL works once, within
    /// 60 s: open it at once, never log or store it.
    pub async fn web_handoff(&self, target: &str, token: &str, lang: &str) -> Result<String, ApiError> {
        self.web_handoff_to(target, None, token, lang).await
    }
    /// Signed-in browser hand-off; `return_to` is a path on the main site (centre -14a).
    pub async fn web_handoff_to(&self, target: &str, return_to: Option<&str>, token: &str, lang: &str) -> Result<String, ApiError> {
        let mut url = self.centre.join("/api/desktop/v1/web-handoff").map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        url.query_pairs_mut().append_pair("lang", wire_lang(lang));
        let resp = self.http.post(url).bearer_auth(token).header("Accept", "application/json")
            .json(&handoff_body(target, return_to, lang)).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 {
            return Err(parse_error(status, &body));
        }
        #[derive(Deserialize)]
        struct H { url: String }
        let h: H = serde_json::from_str(&body).map_err(|_| ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."))?;
        let ok = url::Url::parse(&h.url).ok().is_some_and(|u| u.scheme() == "https" && u.host_str() == self.centre.host_str() && u.path() == "/account/desktop/web")
            || (self.centre.scheme() == "http" && h.url.starts_with(self.centre.as_str()));
        if !ok {
            return Err(ApiError::new(status, "invalid_reply", "服务返回了无法识别的内容。", "The service sent an unexpected reply."));
        }
        Ok(h.url)
    }
    /// Connection-health report (docs/desktop-api.md "Diagnostics report"): reason
    /// codes and non-secret context only, never keys, tokens or channel URLs.
    pub async fn diagnostics(&self, report: &serde_json::Value, token: &str) -> Result<(), ApiError> {
        let url = self.centre.join("/api/desktop/v1/diagnostics").map_err(|_| ApiError::new(0, "bad_path", "无效请求", "Invalid request"))?;
        let resp = self.http.post(url).bearer_auth(token).header("Accept", "application/json").json(report).send().await.map_err(|_| ApiError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| ApiError::network())?;
        if status != 200 && status != 201 {
            return Err(parse_error(status, &body));
        }
        Ok(())
    }
    pub async fn nodes(&self, token: &str, lang: &str) -> Result<Nodes, ApiError> {
        self.get("nodes", token, lang).await
    }
}

/// The centre's answer to a key registration (POST .../ssh-key, centre -15q).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct KeyRegistration {
    /// The node has written the key (SSH may start now). An older centre's plain 200 counts as ready.
    pub ready: bool,
    /// SHA256:... of the key the centre registered ("" from an older centre).
    pub fingerprint: String,
    /// key_state "pending": the node installs it later; try again after this many seconds.
    pub pending: Option<u64>,
}

/// Reads a key registration reply. 200 installed = ready; key_state "pending" (200, 202, or a
/// 502 node_refused whose node timed out) = pending; 502 node_refused / 409 = not installed (error).
pub fn key_registration(status: u16, body: &str) -> Result<KeyRegistration, ApiError> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
    let state = v.get("key_state").and_then(|x| x.as_str()).unwrap_or("");
    let fingerprint = v.get("fingerprint").and_then(|x| x.as_str()).filter(|f| f.starts_with("SHA256:") && f.len() < 80).unwrap_or("").to_string();
    let retry = || v.get("retry_after_s").and_then(|x| x.as_u64()).unwrap_or(15).clamp(2, 120);
    if state == "pending" || status == 202 {
        return Ok(KeyRegistration { ready: false, fingerprint, pending: Some(retry()) });
    }
    if status == 409 {
        // The seat is not active (centre code "unavailable", which is also the generic 5xx code).
        return Err(ApiError { code: "conflict".into(), ..parse_error(status, body) });
    }
    if status != 200 {
        return Err(parse_error(status, body));
    }
    if state == "failed" || v.get("ssh_ready").and_then(|x| x.as_bool()) == Some(false) {
        return Err(ApiError::new(502, "node_refused", "节点没有接受这台电脑的密钥。", "The node did not accept this computer's key."));
    }
    Ok(KeyRegistration { ready: true, fingerprint, pending: None })
}

#[cfg(test)]
mod tests {
    #[test]
    fn hygiene_body_and_reply() {
        let b = super::hygiene_body("ws-clean", serde_json::json!({"confirm": true})).unwrap();
        assert_eq!(b["action"], "ws-clean"); assert_eq!(b["args"]["confirm"], true);
        assert_eq!(super::hygiene_body("ws-scan", serde_json::Value::Null).unwrap()["args"], serde_json::json!({}));
        for bad in ["ws-purge", "ws-attach", "", "ws-scan "] { assert!(super::hygiene_body(bad, serde_json::Value::Null).is_none(), "{bad}"); }
        assert!(super::hygiene_body("ws-clean", serde_json::json!([1])).is_none());
        let r = super::hygiene_reply(200, r#"{"ok":true,"result":{"state":"busy","holders":[{"pid":5,"start":9,"seat":"abc123","kind":"session"}]}}"#).unwrap();
        assert_eq!(r["state"], "busy"); assert_eq!(r["holders"][0]["pid"], 5);
        assert_eq!(super::hygiene_reply(404, r#"{"ok":false,"error":"node_too_old"}"#).unwrap_err().code, "node_too_old");
        assert!(super::hygiene_reply(200, r#"{"ok":false,"error":"worker"}"#).is_err());
        assert!(super::hygiene_reply(502, "nope").is_err());
    }
    #[test]
    fn handoff_body_passes_the_app_language_unchanged() {
        for l in ["zh", "en", "vi", "fr", "de", "es", "id", "th", "lo"] {
            assert_eq!(super::handoff_body("forum", None, l)["lang"], l, "{l}");
        }
        assert!(super::handoff_body("forum", None, "pt").get("lang").is_none(), "unknown codes are not sent");
        let site = super::handoff_body("site", Some("/n/3/manage"), "vi");
        assert_eq!(site["return_to"], "/n/3/manage"); assert_eq!(site["desktop"], true); assert_eq!(site["lang"], "vi");
    }
    use super::*;

    #[test]
    fn key_registration_replies() {
        let ok = key_registration(200, r#"{"ok":true,"ssh_ready":true,"fingerprint":"SHA256:abc","key_state":"installed"}"#).unwrap();
        assert_eq!(ok, KeyRegistration { ready: true, fingerprint: "SHA256:abc".into(), pending: None });
        let old = key_registration(200, r#"{"ok":true}"#).unwrap();
        assert!(old.ready && old.fingerprint.is_empty() && old.pending.is_none(), "an older centre's 200 means installed");
        let p = key_registration(200, r#"{"ok":true,"ssh_ready":false,"key_state":"pending","retry_after_s":9}"#).unwrap();
        assert_eq!((p.ready, p.pending), (false, Some(9)));
        assert_eq!(key_registration(202, "{}").unwrap().pending, Some(15));
        let timed = key_registration(502, r#"{"error":{"code":"node_refused","message":{"zh":"x","en":"y"}},"ssh_ready":false,"fingerprint":"SHA256:q","key_state":"pending"}"#).unwrap();
        assert_eq!((timed.ready, timed.pending, timed.fingerprint.as_str()), (false, Some(15), "SHA256:q"));
        let refused = key_registration(502, r#"{"error":{"code":"node_refused","message":{"zh":"x","en":"y"}},"ssh_ready":false,"key_state":"failed"}"#).unwrap_err();
        assert_eq!(refused.code, "node_refused");
        assert_eq!(key_registration(409, r#"{"error":{"code":"unavailable","message":{"zh":"","en":""}}}"#).unwrap_err().code, "conflict");
        assert_eq!(key_registration(200, r#"{"ok":true,"ssh_ready":false,"key_state":"failed"}"#).unwrap_err().code, "node_refused");
    }

    #[test]
    fn contract_examples_parse_and_unknown_fields_are_ignored() {
        let s: Subscriptions = serde_json::from_str(
            r#"{"subscriptions":[{"id":"sco_0123456789abcdef0123456789abcdef","node":{"instance_id":"i","name":"东京","host":"api.node.example"},
            "plan":{"name":"Claude Max","seats":1,"price_minor":2000,"currency":"USD","period":"month","price_label":"$20.00 / month"},
            "status":"active","status_label":"有效","state":"ok","delivered":true,"usable":true,"period_end":1794355200,
            "renewal":{"auto_renew":true,"reason":"","label":"下次续费 2026-12-11"},"endpoint":"https://api.node.example",
            "lifecycle":{"state":"active","renew_url":"https://openwises.com/network/visit/api.node.example","update_payment_url":""},
            "ai":[{"family":"claude","name":"Claude","usage":{"h5_pct":40,"week_pct":12}},{"family":"codex","name":"Codex","usage":null}],
            "usage_updated":1794350000,"workspace":{"available":true},"brand_new_field":{"x":1},
            "links":{"subscriptions":"https://openwises.com/account/subscriptions","node":"https://openwises.com/network/visit/api.node.example"}}]}"#,
        )
        .unwrap();
        let sub = &s.subscriptions[0];
        assert_eq!(sub.plan.price_label, "$20.00 / month");
        assert_eq!(sub.ai[0].usage.as_ref().unwrap().h5_pct, Some(40.0));
        assert!(sub.ai[1].usage.is_none());
        assert!(sub.workspace.available);
        assert_eq!(sub.lifecycle.renew_url, "https://openwises.com/network/visit/api.node.example");
        assert_eq!(serde_json::to_value(sub).unwrap()["lifecycle"]["state"], "active");

        let w: Workspace = serde_json::from_str(
            r#"{"subscription_id":"sco_x","status":"ready","missing":[],"ssh":{"host":"ssh.node.example","port":22,"username":"u_mk_0123456789ab"},
            "host_keys":[{"type":"ssh-ed25519","sha256":"SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"}],
            "ssh_key":{"registered":true,"fingerprint":"SHA256:abc","register_url":"https://openwises.com/account/subscriptions/ssh-key?seat=sco_x"},
            "workspace_path":"/home/u_mk_0123456789ab/workspace","updated":1794350000}"#,
        )
        .unwrap();
        assert_eq!(w.ssh.port, 22);
        assert_eq!(w.host_keys[0].key_type, "ssh-ed25519");
        let pending: Workspace = serde_json::from_str(r#"{"status":"pending","ssh":{},"host_keys":[]}"#).unwrap();
        assert_eq!(pending.ssh.port, 0);

        let n: Nodes = serde_json::from_str(r#"{"nodes":[{"host":"api.node.example","name":"东京","online":true,"seats":{"total":10,"used":4},"buyable":true,"plans":[{"offer_id":12,"name":"Claude Max","price_label":"$20.00 / month","buy_url":"https://openwises.com/seat-checkout?instance=i&offer=12"}]}],"network_url":"https://openwises.com/network/"}"#).unwrap();
        assert_eq!(n.nodes[0].plans[0].offer_id, 12);
    }

    #[test]
    fn errors_map_to_actions() {
        let e = parse_error(401, r#"{"error":{"code":"invalid_token","message":{"zh":"登录已失效，请重新登录。","en":"Your sign-in has expired. Sign in again."}}}"#);
        assert!(e.needs_sign_in());
        assert_eq!(e.message("zh"), "登录已失效，请重新登录。");
        let e = parse_error(404, "not json");
        assert_eq!(e.code, "not_found");
        assert!(!e.needs_sign_in());
        assert_eq!(parse_error(503, "").code, "unavailable");
        assert_eq!(parse_error(429, "").message("en"), "Too many requests. Try again shortly.");
    }

    #[test]
    fn connect_links_from_node_portals() {
        let h = "nxx127ff8b939398947ea43459e32ea6690.openwises.com";
        assert_eq!(parse_connect_link(&format!("openwises://connect?site=https%3A%2F%2F{h}")).as_deref(), Some(h));
        assert_eq!(parse_connect_link(&format!("openwises://connect?site=https://{h}/")).as_deref(), Some(h));
        for bad in [
            format!("openwises://connect?site=http://{h}"),
            format!("openwises://connect?site=https://{h}:8443"),
            format!("openwises://connect?site=https://{h}/portal"),
            format!("openwises://connect?site=https://u@{h}"),
            "openwises://connect?site=https://openwises.com".to_string(),
            "openwises://connect?site=https://a.b.openwises.com".to_string(),
            "openwises://connect?site=https://evil.com".to_string(),
            "openwises://connect?site=https://openwises.com.evil.com".to_string(),
            "openwises://connect?site=https://evilopenwises.com".to_string(),
            "openwises://connect".to_string(),
            format!("openwises://oauth?site=https://{h}"),
            format!("https://connect?site=https://{h}"),
        ] {
            assert_eq!(parse_connect_link(&bad), None, "{bad}");
        }
        let mk = |id: &str, host: &str, endpoint: &str, usable: bool| Subscription { id: id.into(), node: NodeRef { host: host.into(), ..Default::default() }, endpoint: endpoint.into(), usable, ..Default::default() };
        let subs = vec![mk("sco_a", "other.openwises.com", "", true), mk("sco_old", h, "", false), mk("sco_new", "", &format!("https://{h}"), true)];
        assert_eq!(subscription_for_host(&subs, h).unwrap().id, "sco_new", "usable one first");
        assert!(subscription_for_host(&subs, "zzz.openwises.com").is_none());
        let nodes: Nodes = serde_json::from_str(&format!(r#"{{"nodes":[{{"host":"{h}"}}]}}"#)).unwrap();
        assert!(node_is_public(&nodes, h) && !node_is_public(&nodes, "x.openwises.com"));
    }

    #[test]
    fn ids_and_links() {
        assert!(valid_subscription_id("sco_0123456789abcdef"));
        assert!(!valid_subscription_id("../me"));
        assert!(!valid_subscription_id("sco_x?y"));
        let c = url::Url::parse("https://openwises.com").unwrap();
        assert!(is_centre_link(&c, "https://openwises.com/seat-checkout?instance=1&offer=2"));
        assert!(!is_centre_link(&c, "http://openwises.com/x"));
        assert!(!is_centre_link(&c, "https://evil.example/x"));
        assert!(!is_centre_link(&c, "https://user@openwises.com/x"));
        assert!(!is_centre_link(&c, "javascript:alert(1)"));
    }

    #[test]
    fn manual_subscription_marker_reaches_the_ui_without_breaking_older_responses() {
        let manual: Subscription = serde_json::from_str(
            r#"{"id":"sco_manual","manual":true,"usable":true,"links":{"subscriptions":"https://openwises.com/account/subscriptions"}}"#,
        ).unwrap();
        assert!(manual.manual);
        assert_eq!(serde_json::to_value(&manual).unwrap()["manual"], true);
        let r: Subscription = serde_json::from_str(r#"{"id":"sco_r","status":"revoked","refunded":true}"#).unwrap();
        assert_eq!(serde_json::to_value(&r).unwrap()["refunded"], true, "refunded reaches the window");
        let legacy: Subscription = serde_json::from_str(r#"{"id":"sco_paid"}"#).unwrap();
        assert!(!legacy.manual);
    }
}

#[cfg(test)]
mod wire_lang_tests {
    use super::*;
    #[test]
    fn new_languages_go_to_the_centre_only_once_it_accepts_them() {
        CENTRE_ALL_LANGS.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(wire_lang("zh"), "zh");
        assert_eq!(wire_lang("vi"), "en", "older centres fall back to Chinese for unknown codes");
        assert_eq!(wire_lang("fr"), "en");
        let me: Me = serde_json::from_str(r#"{"id":"u","lang":"vi","lang_saved":""}"#).unwrap();
        assert_eq!(me.lang_saved.as_deref(), Some(""));
        let old: Me = serde_json::from_str(r#"{"id":"u","lang":"en"}"#).unwrap();
        assert!(old.lang_saved.is_none());
        CENTRE_ALL_LANGS.store(true, std::sync::atomic::Ordering::SeqCst);
        for l in ["vi", "fr", "de", "es", "id", "th", "lo"] { assert_eq!(wire_lang(l), l); }
        assert_eq!(wire_lang("xx"), "en");
        CENTRE_ALL_LANGS.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Result of a prefs PUT: stored (prefs, ETag) or a conflict with the current (prefs, ETag).
#[derive(Debug, Clone)]
pub enum PrefsPut { Saved(serde_json::Value, String), Conflict(serde_json::Value, String) }
