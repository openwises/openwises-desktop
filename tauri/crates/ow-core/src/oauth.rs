//! "Sign in with OpenWises": loopback redirect listener (RFC 8252), code
//! exchange, refresh rotation and revocation against the centre.
use crate::pkce::{parse_callback, Callback, CallbackError, Pkce, CLIENT_ID};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthError {
    /// `invalid_grant`, `access_denied`, `timeout`, `network`, `rate_limited`, ...
    pub code: String,
    pub message_zh: String,
    pub message_en: String,
}

impl AuthError {
    pub fn new(code: &str, zh: &str, en: &str) -> Self {
        AuthError { code: code.into(), message_zh: zh.into(), message_en: en.into() }
    }
    pub fn message(&self, lang: &str) -> &str {
        if lang == "zh" {
            &self.message_zh
        } else {
            &self.message_en
        }
    }
    fn network() -> Self {
        Self::new("network", "无法连接 OpenWises，请检查网络后重试。", "Can't reach OpenWises. Check your network and try again.")
    }
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message_en)
    }
}
impl std::error::Error for AuthError {}

/// Tokens as stored by the app (only the newest refresh token is kept).
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    /// Unix seconds when the access token stops working.
    pub access_expires_at: i64,
    pub refresh_token: String,
    pub refresh_expires_at: i64,
    pub scope: String,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("access_expires_at", &self.access_expires_at).field("scope", &self.scope).finish_non_exhaustive()
    }
}

impl Tokens {
    /// True when the access token expires within `margin` seconds.
    pub fn access_expiring(&self, now: i64, margin: i64) -> bool {
        self.access_expires_at - margin <= now
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: String,
    #[serde(default)]
    expires_in: i64,
    refresh_token: String,
    #[serde(default)]
    refresh_token_expires_in: i64,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize, Default)]
struct Bilingual {
    #[serde(default)]
    zh: String,
    #[serde(default)]
    en: String,
}

#[derive(Deserialize)]
struct TokenErrorBody {
    error: String,
    #[serde(default)]
    error_description: String,
    #[serde(default)]
    message: Option<Bilingual>,
}

/// Parses a token endpoint reply (status + body) into tokens or an error.
pub fn parse_token_reply(status: u16, body: &str, now: i64) -> Result<Tokens, AuthError> {
    if status == 200 {
        let r: TokenResponse = serde_json::from_str(body).map_err(|_| AuthError::new("invalid_reply", "登录服务返回了无法识别的内容。", "The sign-in service sent an unexpected reply."))?;
        if !r.token_type.is_empty() && !r.token_type.eq_ignore_ascii_case("bearer") {
            return Err(AuthError::new("invalid_reply", "登录服务返回了无法识别的内容。", "The sign-in service sent an unexpected reply."));
        }
        if r.access_token.is_empty() || r.refresh_token.is_empty() {
            return Err(AuthError::new("invalid_reply", "登录服务返回了无法识别的内容。", "The sign-in service sent an unexpected reply."));
        }
        let expires_in = if r.expires_in > 0 { r.expires_in } else { 3600 };
        let refresh_in = if r.refresh_token_expires_in > 0 { r.refresh_token_expires_in } else { 30 * 86400 };
        return Ok(Tokens {
            access_token: r.access_token,
            access_expires_at: now + expires_in,
            refresh_token: r.refresh_token,
            refresh_expires_at: now + refresh_in,
            scope: r.scope,
        });
    }
    match serde_json::from_str::<TokenErrorBody>(body) {
        Ok(e) => {
            let m = e.message.unwrap_or_default();
            let zh = if !m.zh.is_empty() { m.zh } else if !e.error_description.is_empty() { e.error_description.clone() } else { "登录已失效，请重新登录。".into() };
            let en = if !m.en.is_empty() { m.en } else { "Your sign-in has expired. Sign in again.".into() };
            Err(AuthError { code: e.error, message_zh: zh, message_en: en })
        }
        Err(_) if status == 429 => Err(AuthError::new("rate_limited", "请求太频繁，请稍后再试。", "Too many requests. Try again shortly.")),
        Err(_) => Err(AuthError::new("unavailable", "服务暂时不可用，请稍后重试。", "Temporarily unavailable. Try again later.")),
    }
}

/// The page the browser shows after the redirect.
fn landing_page(ok: bool) -> String {
    let (zh, en) = if ok {
        ("登录完成，可以回到 OpenWises Desktop。", "Signed in. You can go back to OpenWises Desktop.")
    } else {
        ("没有完成登录，请回到 OpenWises Desktop 重试。", "Sign-in was not completed. Go back to OpenWises Desktop and try again.")
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>OpenWises</title><style>body{{font:16px/1.7 system-ui,sans-serif;background:#fffdf4;color:#12384e;display:grid;place-items:center;height:100vh;margin:0}}div{{background:#fff;border:1px solid #e9dfc0;border-radius:20px;padding:28px 36px;box-shadow:0 4px 0 #f0e5c0}}</style></head><body><div><p><b>{zh}</b></p><p>{en}</p></div></body></html>"
    )
}

/// A one-shot loopback listener on 127.0.0.1 with a random port.
pub struct Loopback {
    listener: TcpListener,
    pub port: u16,
}

impl Loopback {
    pub async fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Loopback { listener, port })
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port)
    }

    /// Waits for the first `/callback` with our state, answers it and closes the
    /// listener (it is dropped on return). Other requests get a 404 and are ignored.
    pub async fn wait(self, pkce: &Pkce, timeout: Duration) -> Result<String, AuthError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let accepted = tokio::time::timeout_at(deadline, self.listener.accept()).await;
            let (mut sock, _) = match accepted {
                Err(_) => return Err(AuthError::new("timeout", "登录等待超时，请重试。", "Sign-in timed out. Try again.")),
                Ok(Err(_)) => continue,
                Ok(Ok(s)) => s,
            };
            let mut buf = vec![0u8; 8192];
            let mut n = 0;
            // Read the request line + headers (bounded, with a short timeout).
            let read = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let m = sock.read(&mut buf[n..]).await?;
                    if m == 0 {
                        break;
                    }
                    n += m;
                    if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
                        break;
                    }
                }
                Ok::<_, std::io::Error>(())
            })
            .await;
            if !matches!(read, Ok(Ok(()))) {
                continue;
            }
            let head = String::from_utf8_lossy(&buf[..n]);
            let line = head.lines().next().unwrap_or("");
            let mut parts = line.split(' ');
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            if method != "GET" || path != "/callback" {
                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                continue;
            }
            let outcome = parse_callback(query, &pkce.state);
            if outcome == Err(CallbackError::StateMismatch) {
                let _ = sock.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                continue;
            }
            let ok = matches!(outcome, Ok(Callback::Code(_)));
            let page = landing_page(ok);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                page.len(),
                page
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
            return match outcome {
                Ok(Callback::Code(c)) => Ok(c),
                Ok(Callback::Denied) => Err(AuthError::new("access_denied", "你在网页上选择了拒绝，未登录。", "You chose Deny, so the app is not signed in.")),
                Ok(Callback::Error { code, description }) => Err(AuthError { code, message_zh: format!("登录失败：{description}"), message_en: format!("Sign-in failed: {description}") }),
                Err(_) => Err(AuthError::new("invalid_request", "登录回调不完整，请重试。", "The sign-in reply was incomplete. Try again.")),
            };
        }
    }
}

/// Talks to the centre's token and revocation endpoints.
#[derive(Clone)]
pub struct OAuthClient {
    pub centre: url::Url,
    http: reqwest::Client,
}

impl OAuthClient {
    pub fn new(centre: url::Url, http: reqwest::Client) -> Self {
        OAuthClient { centre, http }
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> Result<Tokens, AuthError> {
        let url = self.centre.join("/oauth/token").expect("static path");
        let resp = self.http.post(url).form(form).send().await.map_err(|_| AuthError::network())?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|_| AuthError::network())?;
        parse_token_reply(status, &body, crate::now_secs())
    }

    pub async fn exchange(&self, code: &str, redirect_uri: &str, pkce: &Pkce) -> Result<Tokens, AuthError> {
        self.token_request(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", CLIENT_ID),
            ("code_verifier", &pkce.verifier),
        ])
        .await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<Tokens, AuthError> {
        self.token_request(&[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", CLIENT_ID)]).await
    }

    /// Ends the whole sign-in on the centre. Errors are ignored by callers: local
    /// copies are deleted anyway.
    pub async fn revoke(&self, refresh_token: &str) -> Result<(), AuthError> {
        let url = self.centre.join("/oauth/revoke").expect("static path");
        self.http
            .post(url)
            .form(&[("token", refresh_token), ("client_id", CLIENT_ID), ("token_type_hint", "refresh_token")])
            .send()
            .await
            .map_err(|_| AuthError::network())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_reply_success_and_errors() {
        let ok = r#"{"access_token":"owda_1","token_type":"Bearer","expires_in":3600,"refresh_token":"owdr_1","refresh_token_expires_in":2592000,"scope":"subscriptions:read"}"#;
        let t = parse_token_reply(200, ok, 1000).unwrap();
        assert_eq!(t.access_token, "owda_1");
        assert_eq!(t.access_expires_at, 4600);
        assert_eq!(t.refresh_expires_at, 1000 + 2592000);
        assert!(t.access_expiring(4560, 60));
        assert!(!t.access_expiring(1000, 60));
        assert!(!format!("{t:?}").contains("owda_1"), "debug output hides tokens");

        let bad = r#"{"error":"invalid_grant","error_description":"登录已失效，请重新登录。","message":{"zh":"登录已失效，请重新登录。","en":"Your sign-in has expired. Sign in again."}}"#;
        let e = parse_token_reply(400, bad, 0).unwrap_err();
        assert_eq!(e.code, "invalid_grant");
        assert_eq!(e.message("en"), "Your sign-in has expired. Sign in again.");
        assert_eq!(e.message("zh"), "登录已失效，请重新登录。");
        assert_eq!(parse_token_reply(429, "busy", 0).unwrap_err().code, "rate_limited");
        assert_eq!(parse_token_reply(502, "<html>", 0).unwrap_err().code, "unavailable");
        assert_eq!(parse_token_reply(200, r#"{"access_token":"a","token_type":"mac","refresh_token":"r"}"#, 0).unwrap_err().code, "invalid_reply");
    }

    async fn get(port: u16, path: &str) -> String {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn loopback_takes_the_first_matching_callback_then_closes() {
        let pkce = Pkce::new();
        let lb = Loopback::bind().await.unwrap();
        let port = lb.port;
        assert!(lb.redirect_uri().starts_with("http://127.0.0.1:"));
        let state = pkce.state.clone();
        let waiter = tokio::spawn(async move { lb.wait(&pkce, Duration::from_secs(10)).await });
        assert!(get(port, "/favicon.ico").await.starts_with("HTTP/1.1 404"));
        assert!(get(port, "/callback?code=abc&state=wrongwrongwrongwrong").await.starts_with("HTTP/1.1 400"));
        let page = get(port, &format!("/callback?code=the-code&state={state}")).await;
        assert!(page.contains("登录完成"));
        assert_eq!(waiter.await.unwrap().unwrap(), "the-code");
        // The listener is gone after the first callback.
        // The listener closes right after the reply; give it a moment (other tests run in parallel).
        let mut closed = false;
        for _ in 0..40 {
            if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err() { closed = true; break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(closed);
    }

    #[tokio::test]
    async fn loopback_reports_deny_and_timeout() {
        let pkce = Pkce::new();
        let lb = Loopback::bind().await.unwrap();
        let port = lb.port;
        let state = pkce.state.clone();
        let waiter = tokio::spawn(async move { lb.wait(&pkce, Duration::from_secs(10)).await });
        get(port, &format!("/callback?error=access_denied&state={state}")).await;
        assert_eq!(waiter.await.unwrap().unwrap_err().code, "access_denied");

        let lb = Loopback::bind().await.unwrap();
        let e = lb.wait(&Pkce::new(), Duration::from_millis(100)).await.unwrap_err();
        assert_eq!(e.code, "timeout");
    }

    /// Full round trip against a tiny fake centre: token exchange with the PKCE
    /// verifier, refresh rotation, revoke.
    #[tokio::test]
    async fn exchange_refresh_revoke_against_fake_centre() {
        use std::sync::{Arc, Mutex};
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 16384];
                let mut n = 0;
                loop {
                    let m = s.read(&mut buf[n..]).await.unwrap();
                    n += m;
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(i) = text.find("\r\n\r\n") {
                        let len: usize = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                        if n >= i + 4 + len || m == 0 {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = text.lines().next().unwrap().to_string();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(format!("{line} {body}"));
                let reply = if line.contains("/oauth/token") {
                    if body.contains("refresh_token=owdr_old") {
                        r#"{"error":"invalid_grant","message":{"zh":"登录已失效，请重新登录。","en":"Your sign-in has expired. Sign in again."}}"#.to_string()
                    } else {
                        let n = if body.contains("grant_type=refresh_token") { "2" } else { "1" };
                        format!(r#"{{"access_token":"owda_{n}","token_type":"Bearer","expires_in":3600,"refresh_token":"owdr_{n}","refresh_token_expires_in":2592000,"scope":"subscriptions:read workspaces:read nodes:read"}}"#)
                    }
                } else {
                    "{}".to_string()
                };
                let status = if reply.contains("invalid_grant") { "400 Bad Request" } else { "200 OK" };
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                s.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        let client = OAuthClient::new(url::Url::parse(&format!("http://127.0.0.1:{port}")).unwrap(), reqwest::Client::new());
        let pkce = Pkce::new();
        let t = client.exchange("the-code", "http://127.0.0.1:5555/callback", &pkce).await.unwrap();
        assert_eq!(t.refresh_token, "owdr_1");
        let t2 = client.refresh(&t.refresh_token).await.unwrap();
        assert_eq!(t2.refresh_token, "owdr_2");
        assert_eq!(client.refresh("owdr_old").await.unwrap_err().code, "invalid_grant");
        client.revoke(&t2.refresh_token).await.unwrap();
        let log = seen.lock().unwrap().clone();
        assert!(log[0].contains("grant_type=authorization_code"));
        let form0: std::collections::HashMap<String, String> = url::form_urlencoded::parse(log[0].split(' ').last().unwrap().as_bytes()).into_owned().collect();
        assert_eq!(form0["code_verifier"], pkce.verifier);
        assert!(log[0].contains("client_id=openwises-desktop-app"));
        assert!(log[1].contains("grant_type=refresh_token&refresh_token=owdr_1"));
        assert!(log[3].starts_with("POST /oauth/revoke"));
        assert!(log[3].contains("token=owdr_2"));
    }
}
