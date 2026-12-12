//! HTTP client for the node gateway, used through the user's workspace: the
//! app opens an SSH port forward from a loopback port to the gateway address
//! as the workspace sees it, so model calls leave from the workspace (owner
//! rule "API calls only from the workspace"), never from this computer
//! directly. The seat key is read from the workspace's own environment, held
//! in memory only, and sent only through that forward.
use crate::llm::{self, Prompt, SseParser, StreamEvent, Wire};
use crate::record::Usage;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::time::Duration;
use zeroize::Zeroizing;

/// Gateway settings as the workspace environment states them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayEnv {
    /// e.g. `https://api.node.example` (Messages API at `/v1/messages`)
    pub anthropic_base: String,
    /// e.g. `https://api.node.example/v1` (Responses API at `/responses`)
    pub openai_base: String,
}

/// The command that prints the workspace's gateway settings: base URLs, then
/// the seat key, from the managed block of the user's login profile.
/// The seat's gateway: ~/.profile first; 0.3.57: market seat users have it only in
/// ~/.claude/settings.json (its "env" block), read with python3 (values go to stdout only, for the app).
pub const ENV_COMMAND: &str = "[ -r \"$HOME/.profile\" ] && . \"$HOME/.profile\" >/dev/null 2>&1 </dev/null; if [ -n \"${ANTHROPIC_API_KEY:-${OPENAI_API_KEY:-}}\" ]; then printf 'openwises-gw\\n%s\\n%s\\n%s\\n' \"${ANTHROPIC_BASE_URL:-}\" \"${OPENAI_BASE_URL:-}\" \"${ANTHROPIC_API_KEY:-${OPENAI_API_KEY:-}}\"; else python3 -I -c 'import json,os\ntry:\n e=json.load(open(os.path.expanduser(\"~/.claude/settings.json\"))).get(\"env\") or {}\nexcept Exception:\n e={}\ng=lambda k:str(e.get(k) or \"\").strip()\nprint(\"openwises-gw\");print(g(\"ANTHROPIC_BASE_URL\"));print(g(\"OPENAI_BASE_URL\"));print(g(\"ANTHROPIC_API_KEY\") or g(\"ANTHROPIC_AUTH_TOKEN\") or g(\"OPENAI_API_KEY\"))' 2>/dev/null; fi";

pub fn parse_env(out: &str) -> Option<(GatewayEnv, Zeroizing<String>)> {
    let mut it = out.lines().skip_while(|l| l.trim() != "openwises-gw").skip(1);
    let a = it.next()?.trim().trim_end_matches('/').to_string();
    let o = it.next()?.trim().trim_end_matches('/').to_string();
    let k = Zeroizing::new(it.next()?.trim().to_string());
    if k.is_empty() || k.len() > 512 || k.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let a = if a.is_empty() { o.trim_end_matches("/v1").to_string() } else { a };
    let o = if o.is_empty() { format!("{a}/v1") } else { o };
    for u in [&a, &o] {
        let p = url::Url::parse(u).ok()?;
        if !matches!(p.scheme(), "http" | "https") || p.host_str().is_none() || !p.username().is_empty() || p.password().is_some() || p.query().is_some() {
            return None;
        }
    }
    Some((GatewayEnv { anthropic_base: a, openai_base: o }, k))
}

/// Where the forward must point (host and port as seen from the workspace).
pub fn forward_target(base: &str) -> Option<(String, u16)> {
    let u = url::Url::parse(base).ok()?;
    let host = u.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
    Some((host, u.port_or_known_default()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GwError {
    /// 401/403: the seat key was refused (ended, revoked, model not allowed).
    Refused(u16, String),
    /// 429: over the plan's limits.
    Limited(String),
    /// Model not offered by this seat.
    Model(String),
    Network(String),
    Server(u16, String),
}

impl GwError {
    pub fn code(&self) -> &'static str {
        match self {
            GwError::Refused(..) => "gateway_refused",
            GwError::Limited(_) => "gateway_limited",
            GwError::Model(_) => "gateway_model",
            GwError::Network(_) => "gateway_network",
            GwError::Server(..) => "gateway_error",
        }
    }
    pub fn detail(&self) -> &str {
        match self {
            GwError::Refused(_, s) | GwError::Limited(s) | GwError::Model(s) | GwError::Network(s) | GwError::Server(_, s) => s,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub text: String,
    pub usage: Usage,
    pub stop: String,
    pub stopped_by_user: bool,
}

/// How requests reach the gateway from this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// `ssh -L`: a loopback port that is the gateway's IP:port in the workspace.
    Port(SocketAddr),
    /// `ssh -D`: a loopback SOCKS5 port; names resolve in the workspace.
    Socks(SocketAddr),
}

/// The route kind a gateway address needs: true when it is an IP literal.
pub fn needs_port_forward(base: &str) -> bool {
    forward_target(base).map(|(h, _)| h.parse::<std::net::IpAddr>().is_ok() || h == "localhost").unwrap_or(false)
}

pub struct Gateway {
    http: reqwest::Client,
    env: GatewayEnv,
    key: Zeroizing<String>,
}

fn err_text(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let m = v["error"]["message"].as_str().or(v["message"].as_str()).or(v["error"].as_str()).unwrap_or("").to_string();
    m.chars().take(300).collect()
}

fn classify(status: u16, body: &str) -> GwError {
    let m = err_text(body);
    match status {
        401 | 403 => GwError::Refused(status, m),
        429 => GwError::Limited(m),
        400 | 404 if m.to_ascii_lowercase().contains("model") => GwError::Model(m),
        _ => GwError::Server(status, m),
    }
}

impl Gateway {
    /// `env` as the workspace states it, reached through `route` (the local
    /// end of an SSH forward from the workspace). Gateways named by an IP
    /// address (e.g. `http://127.0.0.1:3427` on the node) use a port forward
    /// to that address; gateways named by a host use a SOCKS forward that
    /// resolves and connects from the workspace, so TLS and certificate checks
    /// still apply end to end with the real host name.
    pub fn new(env: GatewayEnv, key: Zeroizing<String>, route: Route) -> Result<Gateway, GwError> {
        let mut b = reqwest::Client::builder()
            .user_agent(concat!("OpenWisesDesktop/", env!("CARGO_PKG_VERSION"), " chat"))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::none());
        let mut env = env;
        match route {
            Route::Port(forward) => {
                b = b.no_proxy();
                let rewrite = |base: &str| -> Result<String, GwError> {
                    let mut u = url::Url::parse(base).map_err(|_| GwError::Network("gateway address".into()))?;
                    u.set_ip_host(forward.ip()).map_err(|_| GwError::Network("gateway address".into()))?;
                    u.set_port(Some(forward.port())).map_err(|_| GwError::Network("gateway address".into()))?;
                    Ok(u.to_string().trim_end_matches('/').to_string())
                };
                env.anthropic_base = rewrite(&env.anthropic_base)?;
                env.openai_base = rewrite(&env.openai_base)?;
            }
            Route::Socks(addr) => {
                let p = reqwest::Proxy::all(format!("socks5h://{addr}")).map_err(|e| GwError::Network(e.to_string()))?;
                b = b.proxy(p);
            }
        }
        let http = b.build().map_err(|e| GwError::Network(e.to_string()))?;
        Ok(Gateway { http, env, key })
    }

    /// For tests: a plain base URL, no forward.
    pub fn direct(env: GatewayEnv, key: Zeroizing<String>) -> Gateway {
        Gateway { http: reqwest::Client::builder().no_proxy().build().expect("client"), env, key }
    }

    fn auth(&self, rb: reqwest::RequestBuilder, wire: Wire) -> reqwest::RequestBuilder {
        match wire {
            Wire::Messages => rb.header("x-api-key", self.key.as_str()).header("anthropic-version", "2023-06-01"),
            Wire::Responses | Wire::ChatCompletions => rb.bearer_auth(self.key.as_str()),
        }
    }

    /// Models this seat may use, as the gateway lists them.
    pub async fn models(&self) -> Result<Vec<ModelInfo>, GwError> {
        let url = format!("{}/v1/models", self.env.anthropic_base);
        let r = self.auth(self.http.get(&url), Wire::Messages).bearer_auth(self.key.as_str()).timeout(Duration::from_secs(30)).send().await.map_err(|e| GwError::Network(e.to_string()))?;
        let st = r.status().as_u16();
        let body = r.text().await.unwrap_or_default();
        if st != 200 {
            return Err(classify(st, &body));
        }
        Ok(parse_models(&body))
    }

    fn endpoint(&self, wire: Wire) -> String {
        match wire {
            Wire::Messages => format!("{}/v1/messages", self.env.anthropic_base),
            Wire::Responses => format!("{}/responses", self.env.openai_base),
            Wire::ChatCompletions => format!("{}/chat/completions", self.env.openai_base),
        }
    }

    /// Streams one reply. `on` gets text deltas as they arrive; `cancel`
    /// flipping to true stops the request and returns what arrived so far.
    pub async fn stream(&self, model: &str, prompt: &Prompt, cache: bool, mut on: impl FnMut(&StreamEvent), mut cancel: tokio::sync::watch::Receiver<bool>) -> Result<Outcome, GwError> {
        let wire = llm::wire_for(model);
        let body = match wire {
            Wire::Messages => llm::messages_body(model, prompt, cache),
            Wire::Responses => llm::responses_body(model, prompt),
            Wire::ChatCompletions => llm::chat_completions_body(model, prompt),
        };
        let req = self.auth(self.http.post(self.endpoint(wire)), wire).header("accept", "text/event-stream").json(&body);
        let send = req.send();
        let resp = tokio::select! {
            r = send => r.map_err(|e| GwError::Network(e.to_string()))?,
            _ = wait_true(&mut cancel) => return Ok(Outcome { stopped_by_user: true, ..Default::default() }),
        };
        let st = resp.status().as_u16();
        if st != 200 {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify(st, &body));
        }
        let mut out = Outcome::default();
        let mut parser = SseParser::default();
        let mut usage = Usage::default();
        let mut bytes = resp.bytes_stream();
        let mut handle = |evs: Vec<llm::SseEvent>, out: &mut Outcome, usage: &mut Usage| -> Option<GwError> {
            for e in evs {
                for se in llm::interpret(wire, &e, usage) {
                    match &se {
                        StreamEvent::Text(t) => out.text.push_str(t),
                        StreamEvent::Usage(u) => out.usage = u.clone(),
                        StreamEvent::Done(r) => out.stop = r.clone(),
                        StreamEvent::Error(m) => return Some(GwError::Server(200, m.clone())),
                    }
                    on(&se);
                }
            }
            None
        };
        loop {
            tokio::select! {
                chunk = bytes.next() => match chunk {
                    Some(Ok(b)) => { if let Some(e) = handle(parser.push(&b), &mut out, &mut usage) { return Err(e); } }
                    Some(Err(e)) => {
                        if out.text.is_empty() { return Err(GwError::Network(e.to_string())); }
                        out.stop = "interrupted".into();
                        break;
                    }
                    None => { if let Some(e) = handle(parser.finish(), &mut out, &mut usage) { return Err(e); } break; }
                },
                _ = wait_true(&mut cancel) => { out.stopped_by_user = true; break; }
            }
        }
        if out.usage == Usage::default() {
            out.usage = usage;
        }
        Ok(out)
    }

    /// One non-interactive reply (summaries for compaction).
    pub async fn complete(&self, model: &str, prompt: &Prompt) -> Result<String, GwError> {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let o = self.stream(model, prompt, false, |_| {}, rx).await?;
        Ok(o.text)
    }
}

async fn wait_true(rx: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            // Sender gone: never cancels.
            std::future::pending::<()>().await;
        }
    }
}

pub fn parse_models(body: &str) -> Vec<ModelInfo> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let mut out: Vec<ModelInfo> = Vec::new();
    for m in v["data"].as_array().cloned().unwrap_or_default() {
        let Some(id) = m["id"].as_str() else { continue };
        if id.is_empty() || id.len() > 120 || out.iter().any(|x| x.id == id) {
            continue;
        }
        let name = m["display_name"].as_str().or(m["name"].as_str()).unwrap_or(id).to_string();
        let provider = m["owned_by"].as_str().map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| id.split_once('/').map(|(p, _)| p).filter(|s| !s.is_empty()))
            .unwrap_or("")
            .to_ascii_lowercase();
        out.push(ModelInfo { id: id.to_string(), name, provider });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn env_parsing() {
        let (e, k) = parse_env("motd noise\nopenwises-gw\nhttps://api.node.example/\nhttps://api.node.example/v1\nsk-abc123\n").unwrap();
        assert_eq!(e.anthropic_base, "https://api.node.example");
        assert_eq!(e.openai_base, "https://api.node.example/v1");
        assert_eq!(k.as_str(), "sk-abc123");
        let (e, _) = parse_env("openwises-gw\n\nhttp://127.0.0.1:3427/v1\nk\n").unwrap();
        assert_eq!(e.anthropic_base, "http://127.0.0.1:3427");
        assert!(parse_env("openwises-gw\nhttps://a\nhttps://a/v1\n\n").is_none(), "no key");
        assert!(parse_env("openwises-gw\nftp://a\n\nk\n").is_none());
        assert!(parse_env("openwises-gw\nhttps://u:p@a\n\nk\n").is_none());
        assert_eq!(forward_target("https://api.node.example"), Some(("api.node.example".into(), 443)));
        assert_eq!(forward_target("http://127.0.0.1:3427/v1"), Some(("127.0.0.1".into(), 3427)));
    }
    #[test]
    fn models() {
        let m = parse_models(r#"{"data":[{"id":"claude-sonnet-4-5","display_name":"Claude Sonnet 4.5","owned_by":"anthropic"},{"id":"gpt-5"},{"id":"gpt-5"},{"id":"deepseek/deepseek-chat","display_name":"DeepSeek Chat","owned_by":"deepseek"},{"id":"gemini/gemini-2.5-pro"}]}"#);
        assert_eq!(m.len(), 4);
        assert_eq!(m[0].name, "Claude Sonnet 4.5");
        assert_eq!(m[0].provider, "anthropic");
        assert_eq!(m[1].name, "gpt-5");
        assert_eq!(m[1].provider, "");
        assert_eq!(m[2].provider, "deepseek");
        assert_eq!(m[3].provider, "gemini");
    }
}

#[cfg(test)]
mod env_command_tests {
    use super::*;
    fn run(home: &std::path::Path) -> String {
        let out = std::process::Command::new("sh").arg("-c").arg(ENV_COMMAND).env_clear()
            .env("HOME", home).env("PATH", "/usr/bin:/bin:/usr/local/bin").output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
    // 0.3.57 (「工作区里没有找到节点网关的设置」): market seat users have the gateway only in
    // ~/.claude/settings.json (env block), not in ~/.profile.
    #[test]
    fn gateway_from_claude_settings_when_profile_has_none() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::write(d.path().join(".claude/settings.json"), r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:3427/","ANTHROPIC_API_KEY":"owk_test_only"}}"#).unwrap();
        let (e, k) = parse_env(&run(d.path())).expect("settings.json env");
        assert_eq!(e.anthropic_base, "http://127.0.0.1:3427");
        assert_eq!(e.openai_base, "http://127.0.0.1:3427/v1");
        assert_eq!(k.as_str(), "owk_test_only");
        // An auth token instead of an API key also works.
        std::fs::write(d.path().join(".claude/settings.json"), r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:3427","ANTHROPIC_AUTH_TOKEN":"owk_tok"}}"#).unwrap();
        assert_eq!(parse_env(&run(d.path())).expect("auth token").1.as_str(), "owk_tok");
        // ~/.profile still wins when it has the gateway.
        std::fs::write(d.path().join(".profile"), "export ANTHROPIC_BASE_URL=http://10.0.0.1:9\nexport ANTHROPIC_API_KEY=owk_profile\n").unwrap();
        let (e, k) = parse_env(&run(d.path())).unwrap();
        assert_eq!((e.anthropic_base.as_str(), k.as_str()), ("http://10.0.0.1:9", "owk_profile"));
        // Neither: no gateway (the existing notice), never a crash.
        let e2 = tempfile::tempdir().unwrap();
        assert!(parse_env(&run(e2.path())).is_none());
        std::fs::create_dir_all(e2.path().join(".claude")).unwrap();
        std::fs::write(e2.path().join(".claude/settings.json"), "not json").unwrap();
        assert!(parse_env(&run(e2.path())).is_none());
    }
}
