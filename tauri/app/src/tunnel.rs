//! Node channel: workspace SSH through the node's own HTTPS origin, for nodes
//! with no public SSH address (owner 2026-11-14: never ask users to open
//! ports). One local listener per subscription on 127.0.0.1; every TCP
//! connection to it (ssh, sync, files, terminals) asks the centre for a fresh
//! one-time wss:// link and is joined to it. The SSH session inside is
//! unchanged: key-only login, server key pinned under the real host name.
use crate::auth::with_api;
use crate::state::{AppState, CmdError, CmdResult};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)]
pub struct Tunnels {
    ports: Mutex<HashMap<String, u16>>,
    /// Why the last channel attempt for a subscription failed (shown on the card).
    last_error: Mutex<HashMap<String, String>>,
    /// Last channel set-up per subscription: (centre link ms, WebSocket open ms, route).
    pub timing: Mutex<HashMap<String, (u64, u64, String)>>,
    /// Measured Cloudflare edge routes per node site (speed batch 2a).
    pub edges: Arc<crate::edge::Edges>,
    /// Node site host of each subscription's channel (route_info).
    hosts: Mutex<HashMap<String, String>>,
}

impl Tunnels {
    pub fn take_error(&self, sub_id: &str) -> Option<String> {
        self.last_error.lock().unwrap().remove(sub_id)
    }
    fn set_error(&self, sub_id: &str, e: String) {
        self.last_error.lock().unwrap().insert(sub_id.to_string(), e);
    }
    /// (centre link ms, WebSocket open ms, route label) of the latest channel for `sub_id`.
    pub fn last_timing(&self, sub_id: &str) -> Option<(u64, u64, String)> {
        self.timing.lock().unwrap().get(sub_id).cloned()
    }
    /// The subscription whose local tunnel listens on `port`.
    pub fn sub_for_port(&self, port: u16) -> Option<String> {
        if port == 0 { return None; }
        self.ports.lock().unwrap().iter().find(|(_, p)| **p == port).map(|(k, _)| k.clone())
    }
}

/// Opens the channel WebSocket for `url` on the fastest measured Cloudflare
/// edge route of its site (see edge.rs), falling back to the system route at
/// once (with a fresh one-time link, the first may be used up) when that
/// fails or the reply is not Cloudflare's. With a proxy: the proxy's route.
async fn open_on_best_route(st: &Arc<AppState>, sub_id: &str, url: String) -> (std::io::Result<Ws>, String) {
    let plain = |r: Result<Result<(Ws, &'static str), String>, tokio::time::error::Elapsed>| match r {
        Err(_) => Err(std::io::Error::other("handshake_timeout")),
        Ok(Err(e)) => Err(std::io::Error::other(e)),
        Ok(Ok((ws, _))) => Ok(ws),
    };
    let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    // The proxy this computer would use. Only an HTTP proxy can be measured
    // against the direct path; with a SOCKS-only one the proxy decides alone.
    let mut configured = LEARNED_PROXY.lock().unwrap().clone().or_else(live_system_proxy);
    if host.is_empty() || bypass_proxy(&host) {
        return (plain(tokio::time::timeout(Duration::from_secs(20), ws_open(&url)).await), "direct".into());
    }
    // 0.3.35: a proxy set on this computer whose app is not running (port refused or silent)
    // is never routed through in this run: direct at once, no failed first try.
    if let Some(p) = configured.clone().filter(|p| !p.starts_with("ip://")) {
        if !proxy_alive(&p).await { configured = None; }
    }
    if configured.is_none() {
        if let Some(a) = system_proxy_down() {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::SeqCst) { crate::workspace::applog(st, &format!("edge {host}: proxy {a} is not running; direct")); }
        }
    }
    let http_proxy = configured.clone().filter(|p| !p.starts_with("socks") && !p.starts_with("ip://"));
    // Relay routes offered by the centre for this node (fetched in the
    // background; none = exactly the routes below).
    if st.tunnels.edges.relays_stale(&host) {
        let (st2, sub, h) = (st.clone(), sub_id.to_string(), host.clone());
        tokio::spawn(async move {
            let api = st2.api.clone();
            let got = with_api(&st2, |t| { let api = api.clone(); let sub = sub.clone(); async move { api.relays(&sub, &t).await } }).await;
            match got {
                Ok((node, relays)) => {
                    let ids: Vec<String> = relays.iter().map(|(i, _)| i.clone()).collect();
                    crate::workspace::applog(&st2, &format!("edge {h}: relays offered: {}", if ids.is_empty() { "none".to_string() } else { ids.join(",") }));
                    st2.tunnels.edges.set_relays(&h, node, relays);
                }
                Err(e) => crate::workspace::applog(&st2, &format!("edge {h}: relay list not available ({})", e.code)),
            }
        });
    }
    st.tunnels.hosts.lock().unwrap().insert(sub_id.to_string(), host.clone());
    // With a SOCKS-only proxy the proxy decides (it cannot be measured here),
    // unless a relay route is forced for support/testing.
    let route = if configured.is_some() && http_proxy.is_none() {
        match st.tunnels.edges.forced(&host) {
            Some(r) => r,
            None => return (plain(tokio::time::timeout(Duration::from_secs(20), ws_open(&url)).await), "proxy".into()),
        }
    } else {
        st.tunnels.edges.choose(&host, http_proxy.clone())
    };
    if let Some(note) = st.tunnels.edges.take_note(&host) {
        crate::workspace::applog(st, &format!("edge {host}: {note}"));
    }
    if let crate::edge::Route::Relay(id, _) = &route {
        crate::workspace::applog(st, &format!("edge {host}: new channel via relay {id}"));
    }
    let label = match (&route, http_proxy.is_some()) {
        (crate::edge::Route::Proxy, _) => "proxy".to_string(),
        (r, true) => format!("{} (bypassing the proxy)", r.label()),
        (r, false) => r.label(),
    };
    if route == crate::edge::Route::Proxy || (route == crate::edge::Route::Direct && http_proxy.is_none()) {
        return (plain(tokio::time::timeout(Duration::from_secs(20), ws_open(&url)).await), label);
    }
    if let crate::edge::Route::Relay(_, base) = &route {
        // Same one-time link, handed to the node through the relay.
        let relay_url = st.tunnels.edges.node_of(&host).and_then(|node| {
            let q = url::Url::parse(&url).ok()?.query()?.to_string();
            Some(format!("{base}/c?node={node}&{q}"))
        });
        if let Some(ru) = relay_url {
            if let Ok(Ok((ws, _))) = tokio::time::timeout(Duration::from_secs(8), ws_open_via(&ru, None)).await {
                return (Ok(ws), route.label());
            }
        }
    } else {
        match tokio::time::timeout(Duration::from_secs(8), ws_open_marked(&url, route.via())).await {
            Ok(Ok((ws, _, marks))) if !intercepted(&marks, &host) => return (Ok(ws), label),
            Ok(Ok((mut ws, _, _))) => { let _ = ws.close(None).await; }
            _ => {}
        }
    }
    st.tunnels.edges.failed(&host, &route);
    if let Some(note) = st.tunnels.edges.take_note(&host) {
        crate::workspace::applog(st, &format!("edge {host}: {note}"));
    }
    // The original route (the proxy when one is set), with a fresh one-time link.
    let back = if http_proxy.is_some() { "proxy" } else { "direct" }.to_string();
    match link(st, sub_id).await {
        Ok(fresh) => (plain(tokio::time::timeout(Duration::from_secs(20), ws_open(&fresh)).await), back),
        Err(e) => (Err(std::io::Error::other(format!("centre: {} {}", e.code, e.message))), back),
    }
}

/// True when host:port answers a TCP connect within `wait`.
pub async fn reachable(host: &str, port: u16, wait: Duration) -> bool {
    matches!(tokio::time::timeout(wait, TcpStream::connect((host, port))).await, Ok(Ok(_)))
}

/// A real SSH server answers on (host, port): the TCP connect works AND the
/// "SSH-" banner arrives. A VPN/proxy in TUN or fake-IP mode accepts every TCP
/// connect locally, so a plain connect test is not enough to choose direct SSH.
pub async fn ssh_answers(host: &str, port: u16, wait: Duration) -> bool {
    use tokio::io::AsyncReadExt;
    let fut = async {
        let mut s = TcpStream::connect((host, port)).await.ok()?;
        let mut buf = [0u8; 4];
        s.read_exact(&mut buf).await.ok()?;
        Some(&buf == b"SSH-")
    };
    matches!(tokio::time::timeout(wait, fut).await, Ok(Some(true)))
}

/// The local tunnel port for `sub_id`, started on first use.
pub async fn ensure(state: Arc<AppState>, sub_id: &str) -> CmdResult<u16> {
    if let Some(p) = state.tunnels.ports.lock().unwrap().get(sub_id) {
        return Ok(*p);
    }
    let ln = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| CmdError::new("failed", "tunnel"))?;
    let port = ln.local_addr().map_err(|_| CmdError::new("failed", "tunnel"))?.port();
    state.tunnels.ports.lock().unwrap().insert(sub_id.to_string(), port);
    let id = sub_id.to_string();
    tokio::spawn(async move {
        while let Ok((sock, peer)) = ln.accept().await {
            if !peer.ip().is_loopback() {
                continue;
            }
            let _ = sock.set_nodelay(true);
            let st = state.clone();
            let id = id.clone();
            let h = tokio::spawn(async move {
                let t0 = std::time::Instant::now();
                match link_fast(&st, &id).await {
                    Ok(url) => {
                        let link_ms = t0.elapsed().as_millis() as u64;
                        let t1 = std::time::Instant::now();
                        // 0.3.39 「兼容模式」: a network where the WebSocket failed before goes over
                        // HTTPS streaming at once; else WS first, HTTPS when WS fails or stalls.
                        let (net, proxy) = net_of(&url);
                        let mut url = Some(url);
                        // Support/test override (no UI), like OPENWISES_ROUTE: OPENWISES_TRANSPORT=https.
                        let force = std::env::var("OPENWISES_TRANSPORT").is_ok_and(|v| v == "https");
                        if force || crate::hstream::prefers_https(&st.data_dir, &net) {
                            if let Ok(h) = crate::hstream::open(url.as_deref().unwrap_or(""), proxy.as_deref()).await {
                                https_ok(&st, &id, &net, link_ms, t1, "https");
                                let res = crate::hstream::bridge(sock, h).await;
                                if let Err(e) = res { st.tunnels.set_error(&id, format!("channel: {e}")); }
                                return;
                            }
                            url = link(&st, &id).await.ok(); // the link was spent (or not): a fresh one for WS
                        }
                        let Some(url) = url else { st.tunnels.set_error(&id, "centre: link".into()); return; };
                        let (opened, route) = open_on_best_route(&st, &id, url).await;
                        let res = match opened {
                            Err(e) => {
                                crate::workspace::applog(&st, &format!("channel: websocket failed ({e}); trying https"));
                                match link(&st, &id).await {
                                    Ok(fresh) => match crate::hstream::open(&fresh, proxy.as_deref()).await {
                                        Ok(h) => { https_ok(&st, &id, &net, link_ms, t1, &format!("{route} · https")); crate::hstream::bridge(sock, h).await }
                                        Err(he) => Err(std::io::Error::other(format!("{e}; https: {he}"))),
                                    },
                                    Err(_) => Err(e),
                                }
                            }
                            Ok(ws) => {
                                let open_ms = t1.elapsed().as_millis() as u64;
                                st.tunnels.timing.lock().unwrap().insert(id.clone(), (link_ms, open_ms, route.clone()));
                                set_transport(&id, "ws");
                                crate::hstream::remember(&st.data_dir, &net, "ws");
                                let trace = trace_on().then(|| ChanTrace::start(st.clone(), format!("{route} link={link_ms}ms open={open_ms}ms")));
                                bridge_ws(sock, ws, trace).await
                            }
                        };
                        if let Err(e) = res {
                            st.tunnels.set_error(&id, format!("channel: {e}"));
                        }
                    }
                    Err(e) => st.tunnels.set_error(&id, format!("centre: {} {}", e.code, e.message)),
                }
            });
            let mut b = BRIDGES.lock().unwrap(); b.retain(|x| !x.is_finished()); b.push(h.abort_handle());
        }
    });
    Ok(port)
}

/// 0.3.39 e2e / live transport gate: every open node-channel link (WS or HTTPS streaming).
static BRIDGES: Mutex<Vec<tokio::task::AbortHandle>> = Mutex::new(Vec::new());

/// Debug builds only: cut every node-channel link at once, as a network drop does (the terminals
/// must reattach by themselves). Returns how many links were cut.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn e2e_drop_links() -> usize {
    let v: Vec<_> = std::mem::take(&mut *BRIDGES.lock().unwrap());
    let n = v.iter().filter(|h| !h.is_finished()).count();
    for h in v { h.abort(); }
    n
}

/// 0.3.43: the node site host of a seat's channel.
pub fn host_of(st: &AppState, sub_id: &str) -> Option<String> { st.tunnels.hosts.lock().unwrap().get(sub_id).cloned() }

/// e2e (debug builds): the route of this seat's site changes now (running tabs must follow).
#[cfg(debug_assertions)]
#[tauri::command]
pub fn e2e_route_bump(state: tauri::State<'_, Arc<AppState>>, sub_id: String) -> bool {
    // A direct-SSH fixture has no channel site: give the seat a stand-in one.
    let h = host_of(&state, &sub_id).unwrap_or_else(|| { state.tunnels.hosts.lock().unwrap().insert(sub_id.clone(), "e2e.invalid".into()); "e2e.invalid".into() });
    state.tunnels.edges.bump(&h);
    true
}

/// 0.3.39: the transport each seat's channel uses now ("ws" / "https"), for the hint and diag.
static TRANSPORT: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
fn set_transport(id: &str, v: &'static str) { TRANSPORT.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), v); }
pub fn transport_of(sub_id: &str) -> Option<&'static str> { TRANSPORT.lock().unwrap().as_ref().and_then(|m| m.get(sub_id).copied()) }
fn net_of(url: &str) -> (String, Option<String>) {
    let u = url::Url::parse(url).ok();
    let host = u.as_ref().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let port = u.as_ref().and_then(|u| u.port_or_known_default()).unwrap_or(443);
    let proxy = if bypass_proxy(&host) { None } else { LEARNED_PROXY.lock().unwrap().clone().or_else(live_system_proxy) };
    (crate::hstream::net_key(&host, port, proxy.as_deref()), proxy)
}
fn https_ok(st: &Arc<AppState>, id: &str, net: &str, link_ms: u64, t1: std::time::Instant, route: &str) {
    let open_ms = t1.elapsed().as_millis() as u64;
    st.tunnels.timing.lock().unwrap().insert(id.to_string(), (link_ms, open_ms, route.to_string()));
    set_transport(id, "https");
    crate::hstream::remember(&st.data_dir, net, "https");
    crate::workspace::applog(st, &format!("channel: https streaming (compat) open={open_ms}ms"));
}

// 0.3.21: one spare one-time channel link per seat, minted in the background after each use,
// so a new connection dials at once instead of waiting for the centre first.
static SPARE_LINKS: std::sync::Mutex<Option<std::collections::HashMap<String, (String, std::time::Instant)>>> = std::sync::Mutex::new(None);

/// A spare link is used only while it has at least 20 s left (its `exp`), else when minted < 45 s ago.
fn link_usable(url: &str, at: std::time::Instant) -> bool {
    let exp = url::Url::parse(url).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "exp").and_then(|(_, v)| v.parse::<i64>().ok()));
    match exp { Some(e) => e - ow_core::now_secs() >= 20, None => at.elapsed() < std::time::Duration::from_secs(45) }
}

async fn link_fast(st: &Arc<AppState>, sub_id: &str) -> CmdResult<String> {
    let spare = SPARE_LINKS.lock().unwrap().get_or_insert_with(Default::default).remove(sub_id);
    let url = match spare { Some((u, at)) if link_usable(&u, at) => u, _ => link(st, sub_id).await? };
    prefetch_link(st.clone(), sub_id.to_string());
    Ok(url)
}

/// A spare link for the seat unless a usable one is already waiting (0.3.25: minted while the
/// workspace document loads, so the first channel dials at once).
pub fn prefetch_spare(st: Arc<AppState>, sub_id: String) {
    let have = SPARE_LINKS.lock().unwrap().get_or_insert_with(Default::default).get(&sub_id).map(|(u, at)| link_usable(u, *at)).unwrap_or(false);
    if !have { prefetch_link(st, sub_id); }
}

pub fn prefetch_link(st: Arc<AppState>, sub_id: String) {
    tokio::spawn(async move {
        if let Ok(u) = link(&st, &sub_id).await {
            SPARE_LINKS.lock().unwrap().get_or_insert_with(Default::default).insert(sub_id, (u, std::time::Instant::now()));
        }
    });
}

async fn link(state: &AppState, sub_id: &str) -> CmdResult<String> {
    let lang = state.lang();
    let id = sub_id.to_string();
    with_api(state, |t| {
        let api = state.api.clone();
        let lang = lang.clone();
        let id = id.clone();
        async move { api.channel(&id, &t, &lang).await }
    })
    .await
}

/// The proxy this computer uses for HTTPS, if any: HTTPS_PROXY / ALL_PROXY, or
/// on Windows the system (WinINET) setting. Returns host:port.
pub fn system_proxy() -> Option<String> {
    for k in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(v) = std::env::var(k) {
            let v = v.trim().trim_start_matches("http://").trim_end_matches('/').to_string();
            if !v.is_empty() && !v.starts_with("socks") { return Some(v); }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let q = |name: &str| std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", name])
            .creation_flags(0x0800_0000).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        if q("ProxyEnable").contains("0x1") {
            let out = q("ProxyServer");
            let val = out.lines().find(|l| l.contains("ProxyServer")).and_then(|l| l.split_whitespace().last()).unwrap_or("").to_string();
            // "host:port" or "http=h:p;https=h:p;…"
            let pick = if val.contains('=') { val.split(';').find_map(|p| p.strip_prefix("https=")).or_else(|| val.split(';').find_map(|p| p.strip_prefix("http="))).unwrap_or("").to_string() } else { val };
            if !pick.is_empty() { return Some(pick); }
        }
    }
    None
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

/// Opens the WebSocket to `url` (through the system proxy when one is set) and
/// names the step that failed: tcp / proxy / tls+upgrade (with HTTP status).
pub async fn ws_open(url: &str) -> Result<(Ws, &'static str), String> {
    // A local proxy that worked earlier in this run (see probe) is reused.
    // Loopback and NO_PROXY hosts go direct (a proxy cannot reach this computer's own ports).
    if url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).is_some_and(|h| bypass_proxy(&h)) {
        return ws_open_via(url, None).await;
    }
    let chosen = LEARNED_PROXY.lock().unwrap().clone().or_else(live_system_proxy);
    open_or_direct(url, chosen).await
}

/// 0.3.35: through `proxy`; when nothing listens there (refused) or it does not answer
/// (timeout), the proxy is marked not running for this run and the same link is opened
/// direct at once (the proxy never reached the node, so the one-time link is unused).
pub async fn open_or_direct(url: &str, proxy: Option<String>) -> Result<(Ws, &'static str), String> {
    let Some(p) = proxy else { return ws_open_via(url, None).await };
    match ws_open_via(url, Some(p.clone())).await {
        Err(e) if proxy_down(&e) => {
            mark_proxy_dead(&p);
            ws_open_via(url, None).await
        }
        r => r,
    }
}

/// True for loopback hosts and hosts listed in NO_PROXY / no_proxy
/// ("*", exact names, ".domain" or "domain" suffixes).
pub fn bypass_proxy(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) { return true; }
    let list = std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy")).unwrap_or_default();
    list.split(',').map(|e| e.trim().to_ascii_lowercase()).filter(|e| !e.is_empty()).any(|e| {
        if e == "*" { return true; }
        let d = e.trim_start_matches('.');
        h == d || h.ends_with(&format!(".{d}"))
    })
}

static LEARNED_PROXY: Mutex<Option<String>> = Mutex::new(None);

/// 0.3.35: proxies (host:port) found not running in this run: refused or silent on TCP.
/// Never routed through again until the app restarts.
static DEAD_PROXY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// host:port of a proxy spec ("http://h:p", "socks5://h:p" or "h:p").
pub fn proxy_addr(p: &str) -> String {
    p.rsplit("://").next().unwrap_or(p).trim_end_matches('/').to_string()
}

pub fn proxy_is_dead(p: &str) -> bool {
    let a = proxy_addr(p);
    DEAD_PROXY.lock().unwrap().iter().any(|d| *d == a)
}

fn mark_proxy_dead(p: &str) {
    let a = proxy_addr(p);
    { let mut d = DEAD_PROXY.lock().unwrap(); if !d.contains(&a) { d.push(a.clone()); } }
    let mut l = LEARNED_PROXY.lock().unwrap();
    if l.as_deref().is_some_and(|x| proxy_addr(x) == a) { *l = None; }
}

/// Proxies found not running in this run (host:port).
pub fn dead_proxies() -> Vec<String> { DEAD_PROXY.lock().unwrap().clone() }

/// The system proxy that is set but whose app is not running (host:port), once tested.
pub fn system_proxy_down() -> Option<String> { system_proxy().filter(|p| proxy_is_dead(p)).map(|p| proxy_addr(&p)) }

/// The system proxy, unless it was found not running in this run.
pub fn live_system_proxy() -> Option<String> { system_proxy().filter(|p| !proxy_is_dead(p)) }

/// 0.3.35: the proxy for the app's own HTTPS calls (centre API, clock): the system proxy unless its
/// app was found not running (then direct), never for loopback / NO_PROXY hosts. Replaces the HTTP
/// library's own system-proxy lookup (on Windows it read the WinINET setting and kept using a dead
/// proxy, so every centre call failed). The setting is read at most every 30 s (Windows: registry).
pub fn http_proxy_for(url: &reqwest::Url) -> Option<String> {
    if url.host_str().is_none_or(bypass_proxy) { return None; }
    static CACHE: Mutex<Option<(std::time::Instant, Option<String>)>> = Mutex::new(None);
    let p = {
        let mut c = CACHE.lock().unwrap();
        match &*c {
            Some((at, v)) if at.elapsed() < Duration::from_secs(30) => v.clone(),
            _ => {
                let v = system_proxy();
                // A quick local check (refused at once, 300 ms at most): a dead proxy is never used.
                if let Some(p) = v.as_deref().filter(|p| !proxy_is_dead(p)) {
                    use std::net::ToSocketAddrs;
                    let a = proxy_addr(p);
                    let alive = a.to_socket_addrs().ok().and_then(|mut it| it.next())
                        .map(|sa| std::net::TcpStream::connect_timeout(&sa, Duration::from_millis(300)));
                    match alive {
                        Some(Err(e)) if matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::TimedOut) => mark_proxy_dead(p),
                        _ => {}
                    }
                }
                *c = Some((std::time::Instant::now(), v.clone()));
                v
            }
        }
    };
    pick_proxy(p, url)
}

/// The rule itself: no proxy for loopback / NO_PROXY hosts or a proxy found not running.
fn pick_proxy(sys: Option<String>, url: &reqwest::Url) -> Option<String> {
    if url.host_str().is_none_or(bypass_proxy) { return None; }
    sys.filter(|p| !proxy_is_dead(p)).map(|p| if p.contains("://") { p } else { format!("http://{p}") })
}

/// 0.3.35: the proxy for the updater (its own HTTP client): the same rule, as a URL.
/// None = direct (the updater is then told no_proxy, so it never falls back to the dead system proxy).
pub fn updater_proxy(feed: &url::Url) -> Option<url::Url> {
    http_proxy_for(feed).and_then(|p| url::Url::parse(&p).ok())
}

/// A client builder whose proxy follows `http_proxy_for`.
pub fn http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().proxy(reqwest::Proxy::custom(|u| http_proxy_for(u)))
}

/// A proxy error meaning nothing listens there or it does not answer: the proxy app is
/// not running. A proxy that answered and refused the target is not "down".
pub fn proxy_down(e: &str) -> bool {
    (e.starts_with("proxy_tcp_failed_") || e.starts_with("socks_tcp_failed_")) && (e.contains("ConnectionRefused") || e.contains("TimedOut"))
}

/// Tests the proxy's port (1.5 s). Refused or silent: marked not running for this run.
/// Another local error (e.g. no socket buffers) is not proof: false, not marked.
pub async fn proxy_alive(p: &str) -> bool {
    if proxy_is_dead(p) { return false; }
    let a = proxy_addr(p);
    match tokio::time::timeout(Duration::from_millis(1500), TcpStream::connect(a.as_str())).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => { mark_proxy_dead(p); false }
        Ok(Err(_)) => false,
        Err(_) => { mark_proxy_dead(p); false }
    }
}

/// TCP connect to a local proxy, 3 s at most (a hung proxy app must not stall the channel).
async fn proxy_connect(addr: &str, tag: &str) -> Result<TcpStream, String> {
    match tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr)).await {
        Err(_) => Err(format!("{tag}_tcp_failed_TimedOut")),
        Ok(Err(e)) => Err(format!("{tag}_tcp_failed_{:?}", e.kind())),
        Ok(Ok(s)) => Ok(s),
    }
}

/// Local proxy software that may be installed but not set as the system proxy
/// (v2rayN 10808/10809, Clash 7890/7897, generic 1080), plus a configured but
/// disabled WinINET ProxyServer. Only ports that are listening on 127.0.0.1.
pub async fn local_proxies() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // 0.3.35: a configured WinINET server is listed only when its app is running.
    #[cfg(windows)]
    if let Some(p) = configured_proxy_server() { if proxy_alive(&p).await { out.push(p); } }
    for (port, scheme) in [(10808u16, "socks5"), (10809, "http"), (7890, "http"), (7897, "http"), (1080, "socks5")] {
        let addr = format!("127.0.0.1:{port}");
        if reachable("127.0.0.1", port, Duration::from_millis(300)).await {
            let spec = format!("{scheme}://{addr}");
            if !out.iter().any(|o| o.ends_with(&addr)) { out.push(spec); }
        }
    }
    out
}

#[cfg(windows)]
fn configured_proxy_server() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", "ProxyServer"])
        .creation_flags(0x0800_0000).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string())?;
    let val = out.lines().find(|l| l.contains("ProxyServer")).and_then(|l| l.split_whitespace().last())?.to_string();
    let pick = if val.contains('=') { val.split(';').find_map(|p| p.strip_prefix("https=")).or_else(|| val.split(';').find_map(|p| p.strip_prefix("http=")))?.to_string() } else { val };
    (!pick.is_empty()).then(|| if pick.contains("://") { pick } else { format!("http://{pick}") })
}

/// Server and cf-ray headers of a WebSocket upgrade reply ("-" when absent).
fn reply_marks(r: &tokio_tungstenite::tungstenite::handshake::client::Response) -> String {
    let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("-").chars().take(40).collect::<String>();
    format!("server={} cf-ray={}", h("server"), h("cf-ray"))
}

/// A 101 for a Cloudflare-fronted node always carries cf-ray; without it the
/// upgrade was answered by something on this computer or on the way.
pub fn intercepted(marks: &str, host: &str) -> bool {
    host.ends_with(".openwises.com") && marks.contains("cf-ray=-")
}

pub async fn ws_open_via(url: &str, proxy: Option<String>) -> Result<(Ws, &'static str), String> {
    ws_open_marked(url, proxy).await.map(|(ws, via, _)| (ws, via))
}

/// Like ws_open_via, also returning the reply marks (server, cf-ray).
pub async fn ws_open_marked(url: &str, proxy: Option<String>) -> Result<(Ws, &'static str, String), String> {
    let u = url::Url::parse(url).map_err(|_| "bad_url".to_string())?;
    let host = u.host_str().ok_or("bad_url")?.to_string();
    let port = u.port_or_known_default().unwrap_or(443);
    let upgrade_err = |e: tokio_tungstenite::tungstenite::Error| match e {
        tokio_tungstenite::tungstenite::Error::Http(r) => {
            // Status and the first words of the node's reply (no URL, no headers).
            let body = r.body().as_ref().map(|b| String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(120).collect::<String>()).unwrap_or_default();
            format!("websocket_upgrade_refused_http_{} {}", r.status().as_u16(), body).trim().to_string()
        }
        tokio_tungstenite::tungstenite::Error::Tls(_) => "tls_failed".to_string(),
        tokio_tungstenite::tungstenite::Error::Io(e) => format!("io_{:?}", e.kind()),
        _ => "websocket_handshake_failed".to_string(),
    };
    if let Some(proxy) = proxy.as_deref().and_then(|p| p.strip_prefix("socks5://")) {
        let mut s = proxy_connect(proxy, "socks").await?;
        let _ = s.set_nodelay(true);
        // SOCKS5, no authentication, CONNECT by domain name.
        s.write_all(&[5, 1, 0]).await.map_err(|e| format!("socks_write_failed_{:?}", e.kind()))?;
        let mut r = [0u8; 2];
        s.read_exact(&mut r).await.map_err(|e| format!("socks_read_failed_{:?}", e.kind()))?;
        if r != [5, 0] { return Err("socks_auth_required".into()); }
        let mut req = vec![5, 1, 0, 3, host.len() as u8];
        req.extend_from_slice(host.as_bytes());
        req.extend_from_slice(&port.to_be_bytes());
        s.write_all(&req).await.map_err(|e| format!("socks_write_failed_{:?}", e.kind()))?;
        let mut head = [0u8; 4];
        s.read_exact(&mut head).await.map_err(|e| format!("socks_read_failed_{:?}", e.kind()))?;
        if head[1] != 0 { return Err(format!("socks_connect_refused_{}", head[1])); }
        let skip = match head[3] { 1 => 4 + 2, 4 => 16 + 2, 3 => { let mut l = [0u8; 1]; s.read_exact(&mut l).await.map_err(|_| "socks_read_failed".to_string())?; l[0] as usize + 2 } _ => return Err("socks_bad_reply".into()) };
        let mut rest = vec![0u8; skip];
        s.read_exact(&mut rest).await.map_err(|_| "socks_read_failed".to_string())?;
        let (ws, r) = tokio_tungstenite::client_async_tls(url, s).await.map_err(upgrade_err)?;
        return Ok((ws, "local socks5 proxy", reply_marks(&r)));
    }
    if let Some(proxy) = proxy.clone().filter(|p| !p.starts_with("ip://")) {
        let proxy = proxy.trim_start_matches("http://").to_string();
        let mut s = proxy_connect(proxy.as_str(), "proxy").await?;
        let _ = s.set_nodelay(true);
        let req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
        s.write_all(req.as_bytes()).await.map_err(|e| format!("proxy_write_failed_{:?}", e.kind()))?;
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
            let n = s.read(&mut b).await.map_err(|e| format!("proxy_read_failed_{:?}", e.kind()))?;
            if n == 0 { return Err("proxy_closed".into()); }
            head.push(b[0]);
        }
        let line = String::from_utf8_lossy(&head).lines().next().unwrap_or("").to_string();
        if !line.split_whitespace().nth(1).is_some_and(|c| c == "200") { return Err(format!("proxy_connect_refused ({})", line.chars().take(40).collect::<String>())); }
        let (ws, r) = tokio_tungstenite::client_async_tls(url, s).await.map_err(upgrade_err)?;
        return Ok((ws, "http proxy", reply_marks(&r)));
    }
    // ip://A.B.C.D: connect to that address (DoH-resolved), TLS name from the URL.
    if let Some(ip) = proxy.as_deref().and_then(|p| p.strip_prefix("ip://")) {
        let s = TcpStream::connect((ip, port)).await.map_err(|e| format!("tcp_failed_{:?}", e.kind()))?;
        let _ = s.set_nodelay(true);
        let (ws, r) = tokio_tungstenite::client_async_tls(url, s).await.map_err(upgrade_err)?;
        return Ok((ws, "direct to resolved address", reply_marks(&r)));
    }
    // Nagle off: single keystrokes must not wait for the previous ACK.
    let (ws, r) = tokio_tungstenite::connect_async_with_config(url, None, true).await.map_err(upgrade_err)?;
    Ok((ws, "direct", reply_marks(&r)))
}

/// Opens the node channel once, without bytes, to say which step works and how
/// long each takes (centre call, WebSocket). Used before the host-key scan.
pub async fn probe(state: &AppState, sub_id: &str) -> Result<String, String> {
    // The way this computer would use: learned path, system proxy, else direct.
    let first = match probe_via(state, sub_id, None).await {
        Ok(t) => return Ok(t),
        Err(e) => e,
    };
    // Failed or intercepted: try the other paths once, each with a fresh link:
    // local proxy software (v2rayN, Clash, …), then the node's real addresses
    // from DNS over HTTPS (a fake-IP DNS can point the name somewhere local).
    let mut others = local_proxies().await;
    if let Ok(url) = link(state, sub_id).await {
        if let Some(host) = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)) {
            for ip in doh_a(&host).await { others.push(format!("ip://{ip}")); }
        }
    }
    let mut tried = Vec::new();
    for p in others {
        match probe_via(state, sub_id, Some(p.clone())).await {
            Ok(t) => { *LEARNED_PROXY.lock().unwrap() = Some(p.clone()); return Ok(format!("{t}; default path failed: {first}")); }
            Err(e) => tried.push(format!("{p}: {e}")),
        }
    }
    Err(if tried.is_empty() { format!("channel: {first}") } else { format!("channel: {first}; also tried {}", tried.join("; ")) })
}

/// A records for `host` from Cloudflare's DNS over HTTPS (bypasses a local
/// fake-IP resolver). Empty on any failure.
pub async fn doh_a(host: &str) -> Vec<String> {
    let url = format!("https://1.1.1.1/dns-query?name={host}&type=A");
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(6)).no_proxy().build() else { return vec![] };
    let Ok(resp) = client.get(url).header("accept", "application/dns-json").send().await else { return vec![] };
    let Ok(v) = resp.json::<serde_json::Value>().await else { return vec![] };
    v.get("Answer").and_then(|a| a.as_array()).map(|a| a.iter().filter(|x| x.get("type").and_then(|t| t.as_u64()) == Some(1))
        .filter_map(|x| x.get("data").and_then(|d| d.as_str()).map(str::to_string)).filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()).take(2).collect()).unwrap_or_default()
}

/// One end-to-end check of the node channel: centre link, WebSocket (direct or
/// through `proxy`), then the node's SSH banner through it. The socket is
/// closed afterwards (each real connection gets its own one-time link).
pub async fn probe_via(state: &AppState, sub_id: &str, proxy: Option<String>) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let url = link(state, sub_id).await.map_err(|e| format!("centre: {} {} after {} ms", e.code, e.message, t0.elapsed().as_millis()))?;
    let t1 = t0.elapsed().as_millis();
    let mut chosen = match &proxy { Some(p) => Some(p.clone()), None => LEARNED_PROXY.lock().unwrap().clone().or_else(live_system_proxy) };
    let mut r = tokio::time::timeout(Duration::from_secs(20), ws_open_marked(&url, chosen.clone())).await;
    // 0.3.35: the default path through a proxy that is not running: direct at once (same link).
    let mut note = String::new();
    if proxy.is_none() && matches!(&r, Ok(Err(e)) if proxy_down(e)) {
        if let Some(p) = chosen.take() {
            mark_proxy_dead(&p);
            note = format!("; proxy {} not running, used direct", proxy_addr(&p));
            r = tokio::time::timeout(Duration::from_secs(20), ws_open_marked(&url, None)).await;
        }
    }
    let t2 = t0.elapsed().as_millis() - t1;
    let (mut ws, via, marks) = match r {
        Err(_) => return Err(format!("handshake_timeout after {t2} ms (centre {t1} ms)")),
        Ok(Err(e)) => return Err(format!("{e} after {t2} ms (centre {t1} ms)")),
        Ok(Ok(x)) => x,
    };
    let via = match &chosen { Some(p) => format!("{via} {p}"), None => via.to_string() };
    let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    if intercepted(&marks, &host) {
        let _ = ws.close(None).await;
        return Err(format!("INTERCEPTED: the WebSocket reply via {via} did not come from Cloudflare ({marks}) after {t2} ms"));
    }
    // The node must pass sshd's greeting through the channel.
    let t3 = std::time::Instant::now();
    let banner = tokio::time::timeout(Duration::from_secs(10), first_bytes(&mut ws)).await;
    let _ = ws.close(None).await;
    let t4 = t3.elapsed().as_millis();
    match banner {
        Err(_) => Err(format!("websocket open via {via} ({marks}) after {t2} ms but the node sent nothing within 10 s (centre {t1} ms)")),
        Ok(Err(e)) => Err(format!("websocket open via {via} after {t2} ms, then {e} after {t4} ms (centre {t1} ms)")),
        Ok(Ok(b)) if b.starts_with(b"SSH-") => Ok(format!("centre {t1} ms, websocket {t2} ms via {via} ({marks}), SSH greeting {t4} ms{note}")),
        Ok(Ok(b)) => Err(format!("websocket open via {via} but the first bytes were not SSH ({} bytes) after {t4} ms", b.len())),
    }
}

/// The first data the node sends through the channel (sshd's greeting).
pub async fn first_bytes(ws: &mut Ws) -> Result<Vec<u8>, String> {
    while let Some(m) = ws.next().await {
        match m {
            Ok(Message::Binary(b)) => return Ok(b),
            Ok(Message::Text(t)) => return Ok(t.into_bytes()),
            Ok(Message::Close(f)) => return Err(format!("node closed the channel (code {:?})", f.map(|f| u16::from(f.code)))),
            Ok(_) => continue,
            Err(e) => return Err(format!("websocket read: {e}")),
        }
    }
    Err("node ended the channel".to_string())
}

/// Joins one local TCP connection to the node channel at `url`.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn bridge(sock: TcpStream, url: &str) -> std::io::Result<()> {
    let (ws, _) = tokio::time::timeout(Duration::from_secs(20), ws_open(url))
        .await
        .map_err(|_| std::io::Error::other("handshake_timeout"))?
        .map_err(std::io::Error::other)?;
    bridge_ws(sock, ws, None).await
}

/// Channel byte trace (relay first-screen investigation): per channel, the first bytes each way
/// (time after open, size) and cumulative bytes at +1/+3/+8/+30 s. Counts and times only, never
/// content. On in debug builds (live gate) or with OPENWISES_CHANNEL_TRACE=1.
fn trace_on() -> bool {
    cfg!(debug_assertions) || std::env::var("OPENWISES_CHANNEL_TRACE").is_ok_and(|v| v == "1")
}

struct ChanTrace {
    t0: std::time::Instant,
    no: u64,
    up: std::sync::atomic::AtomicU64,
    down: std::sync::atomic::AtomicU64,
    first_up: Mutex<Option<(u128, usize)>>,
    first_down: Mutex<Option<(u128, usize)>>,
}

impl ChanTrace {
    fn start(st: Arc<AppState>, what: String) -> Arc<Self> {
        static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tr = Arc::new(ChanTrace { t0: std::time::Instant::now(), no: NO.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1,
            up: Default::default(), down: Default::default(), first_up: Mutex::new(None), first_down: Mutex::new(None) });
        crate::workspace::applog(&st, &format!("chan#{} open {what}", tr.no));
        let w = Arc::downgrade(&tr);
        tokio::spawn(async move {
            let mut last = 0u64;
            for at in [1u64, 3, 8, 30] {
                tokio::time::sleep(Duration::from_secs(at - last)).await;
                last = at;
                let Some(tr) = w.upgrade() else { return };
                crate::workspace::applog(&st, &format!("chan#{} +{at}s {}", tr.no, tr.line()));
            }
        });
        tr
    }
    fn line(&self) -> String {
        use std::sync::atomic::Ordering::SeqCst;
        let f = |x: &Mutex<Option<(u128, usize)>>| x.lock().unwrap().map(|(ms, n)| format!("{ms}ms/{n}B")).unwrap_or_else(|| "-".into());
        format!("s2c={}B c2s={}B first_s2c={} first_c2s={}", self.down.load(SeqCst), self.up.load(SeqCst), f(&self.first_down), f(&self.first_up))
    }
    fn add(&self, down: bool, n: usize) {
        let (c, first) = if down { (&self.down, &self.first_down) } else { (&self.up, &self.first_up) };
        if c.fetch_add(n as u64, std::sync::atomic::Ordering::SeqCst) == 0 {
            let mut f = first.lock().unwrap();
            if f.is_none() { *f = Some((self.t0.elapsed().as_millis(), n)); }
        }
    }
}

async fn bridge_ws(mut sock: TcpStream, ws: Ws, trace: Option<Arc<ChanTrace>>) -> std::io::Result<()> {
    let (mut tx, mut rx) = ws.split();
    let (mut rd, mut wr) = sock.split();
    let up = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            let n = rd.read(&mut buf).await?;
            if n == 0 {
                let _ = tx.send(Message::Close(None)).await;
                return Ok::<_, std::io::Error>(());
            }
            if let Some(t) = &trace { t.add(false, n); }
            tx.send(Message::Binary(buf[..n].to_vec())).await.map_err(|_| std::io::Error::other("websocket_write_failed"))?;
        }
    };
    let down = async {
        while let Some(m) = rx.next().await {
            match m.map_err(|_| std::io::Error::other("websocket_read_failed"))? {
                Message::Binary(b) => { if let Some(t) = &trace { t.add(true, b.len()); } wr.write_all(&b).await? }
                Message::Text(t) => wr.write_all(t.as_bytes()).await?,
                // Numeric protocol code only: never record the peer's reason
                // text, one-time URL, credentials or terminal payload.
                Message::Close(frame) => {
                    let code = frame.map(|f| u16::from(f.code));
                    return Err(std::io::Error::other(match code {
                        Some(code) => format!("remote_closed_code_{code}"),
                        None => "remote_closed_no_code".to_string(),
                    }));
                },
                _ => {}
            }
        }
        let _ = wr.shutdown().await;
        Err::<(), _>(std::io::Error::other("remote_stream_ended"))
    };
    tokio::select! { r = up => r, r = down => r }
}

#[cfg(test)]
mod spare_link_tests {
    #[test]
    fn spare_links_need_time_left() {
        let now = ow_core::now_secs();
        let at = std::time::Instant::now();
        assert!(super::link_usable(&format!("wss://n.example/c?seat=s&exp={}", now + 60), at));
        assert!(!super::link_usable(&format!("wss://n.example/c?seat=s&exp={}", now + 5), at));
        assert!(super::link_usable("wss://n.example/c?seat=s", at));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reachable_detects_closed_ports() {
        // Reserve the port without listening; releasing a listener allowed
        // another parallel test to claim it before this assertion.
        let closed = tokio::net::TcpSocket::new_v4().unwrap();
        closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let cport = closed.local_addr().unwrap().port();
        assert!(!reachable("127.0.0.1", cport, Duration::from_secs(2)).await);
        drop(closed);
        let ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = ln.local_addr().unwrap().port();
        assert!(reachable("127.0.0.1", port, Duration::from_secs(2)).await);
    }

    // A local WebSocket echo server stands in for the node channel.
    #[tokio::test]
    async fn bridge_carries_bytes_both_ways() {
        let ws_ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let ws_port = ws_ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (s, _) = ws_ln.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
            ws.send(Message::Binary(b"SSH-2.0-node\r\n".to_vec())).await.unwrap();
            while let Some(Ok(m)) = ws.next().await {
                if let Message::Binary(b) = m {
                    ws.send(Message::Binary(b)).await.unwrap();
                }
            }
        });
        let local = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let lport = local.local_addr().unwrap().port();
        let url = format!("ws://127.0.0.1:{ws_port}/market/channel");
        tokio::spawn(async move {
            let (s, _) = local.accept().await.unwrap();
            bridge(s, &url).await.unwrap();
        });
        let mut c = TcpStream::connect(("127.0.0.1", lport)).await.unwrap();
        let mut banner = [0u8; 14];
        c.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"SSH-2.0-node\r\n");
        let big = vec![7u8; 200_000];
        c.write_all(&big).await.unwrap();
        let mut back = vec![0u8; big.len()];
        c.read_exact(&mut back).await.unwrap();
        assert_eq!(back, big);
    }
}

#[cfg(test)]
mod live {
    // Run with OW_TLS_PROBE=wss://<node>/market/channel: the TLS client must
    // work (a refused link is fine; a panic or TLS setup failure is not).
    #[tokio::test]
    async fn wss_client_tls_works() {
        let Ok(url) = std::env::var("OW_TLS_PROBE") else { return };
        match tokio_tungstenite::connect_async(url.as_str()).await {
            Ok(_) => {}
            Err(tokio_tungstenite::tungstenite::Error::Http(r)) => eprintln!("http status {}", r.status()),
            Err(e) => panic!("tls/ws error: {e}"),
        }
    }
}

#[cfg(test)] mod proxy_bypass {
#[test] fn loopback_and_no_proxy_go_direct() {
 assert!(super::bypass_proxy("127.0.0.1") && super::bypass_proxy("localhost") && super::bypass_proxy("[::1]"));
 assert!(!super::bypass_proxy("nxtokyo.openwises.com") || std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy")).unwrap_or_default().contains("openwises"));
}
}

#[cfg(test)] mod close_regression {
use super::*;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame,frame::coding::CloseCode};
async fn close_result(frame:Option<CloseFrame<'static>>) -> String {
 let server=TcpListener::bind("127.0.0.1:0").await.unwrap(); let port=server.local_addr().unwrap().port();
 let peer=tokio::spawn(async move {let(s,_)=server.accept().await.unwrap();let mut ws=tokio_tungstenite::accept_async(s).await.unwrap();ws.send(Message::Close(frame)).await.unwrap();tokio::time::sleep(Duration::from_millis(50)).await;});
 let local=TcpListener::bind("127.0.0.1:0").await.unwrap();let lp=local.local_addr().unwrap().port();
 let task=tokio::spawn(async move {let(s,_)=local.accept().await.unwrap();bridge(s,&format!("ws://127.0.0.1:{port}/channel?ticket=PRIVATE_SENTINEL")).await});
 let _client=TcpStream::connect(("127.0.0.1",lp)).await.unwrap();
 let result=tokio::time::timeout(Duration::from_secs(3),task).await.unwrap().unwrap().unwrap_err().to_string();peer.await.unwrap(); result
}
#[tokio::test] async fn close_code_retained_reason_and_url_absent(){
 let got=close_result(Some(CloseFrame{code:CloseCode::Policy,reason:"PRIVATE_SENTINEL".into()})).await;
 assert_eq!(got,"remote_closed_code_1008");assert!(!got.contains("PRIVATE_SENTINEL"));
}
#[tokio::test] async fn normal_close_is_classified(){assert_eq!(close_result(Some(CloseFrame{code:CloseCode::Normal,reason:"".into()})).await,"remote_closed_code_1000");}
#[tokio::test] async fn local_eof_completes(){
 let server=TcpListener::bind("127.0.0.1:0").await.unwrap();let port=server.local_addr().unwrap().port();
 let peer=tokio::spawn(async move {let(s,_)=server.accept().await.unwrap();let mut ws=tokio_tungstenite::accept_async(s).await.unwrap();assert!(matches!(ws.next().await,Some(Ok(Message::Close(_)))));});
 let local=TcpListener::bind("127.0.0.1:0").await.unwrap();let lp=local.local_addr().unwrap().port();
 let task=tokio::spawn(async move {let(s,_)=local.accept().await.unwrap();bridge(s,&format!("ws://127.0.0.1:{port}/channel")).await});
 let client=TcpStream::connect(("127.0.0.1",lp)).await.unwrap();drop(client);
 tokio::time::timeout(Duration::from_secs(3),task).await.unwrap().unwrap().unwrap();tokio::time::timeout(Duration::from_secs(3),peer).await.unwrap().unwrap();
}
#[tokio::test] async fn close_without_code_is_distinguished(){assert_eq!(close_result(None).await,"remote_closed_no_code");}
#[tokio::test] async fn handshake_error_does_not_leak_url(){
 let local=TcpListener::bind("127.0.0.1:0").await.unwrap();let port=local.local_addr().unwrap().port();
 let client=tokio::spawn(async move {TcpStream::connect(("127.0.0.1",port)).await.unwrap()});
 let(sock,_)=local.accept().await.unwrap();let _client=client.await.unwrap();
 let got=bridge(sock,"invalid://PRIVATE_SENTINEL").await.unwrap_err().to_string();assert_eq!(got,"websocket_handshake_failed");
}
}

#[cfg(test)]
mod banner_tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    #[tokio::test]
    async fn direct_ssh_needs_the_banner_not_just_a_tcp_accept() {
        // A proxy that accepts but never speaks SSH.
        let mute = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mp = mute.local_addr().unwrap().port();
        tokio::spawn(async move { let _keep = mute.accept().await; tokio::time::sleep(Duration::from_secs(10)).await; });
        assert!(!ssh_answers("127.0.0.1", mp, Duration::from_millis(800)).await);
        let real = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let rp = real.local_addr().unwrap().port();
        tokio::spawn(async move { if let Ok((mut c, _)) = real.accept().await { let _ = c.write_all(b"SSH-2.0-OpenSSH_9.9\r\n").await; tokio::time::sleep(Duration::from_secs(2)).await; } });
        assert!(ssh_answers("127.0.0.1", rp, Duration::from_secs(2)).await);
    }
}

#[cfg(test)]
mod proxy_tests {
    use super::*;
    #[tokio::test]
    async fn websocket_goes_through_an_http_connect_proxy() {
        // A WebSocket echo server.
        let ws_ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let ws_port = ws_ln.local_addr().unwrap().port();
        tokio::spawn(async move { if let Ok((s, _)) = ws_ln.accept().await { if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await { while let Some(Ok(m)) = ws.next().await { if m.is_binary() { let _ = ws.send(m).await; } } } } });
        // A minimal CONNECT proxy that records the request line.
        let px = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let px_port = px.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(String::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            let (mut c, _) = px.accept().await.unwrap();
            let mut head = Vec::new(); let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") { c.read_exact(&mut b).await.unwrap(); head.push(b[0]); }
            let line = String::from_utf8_lossy(&head).lines().next().unwrap().to_string();
            *seen2.lock().unwrap() = line.clone();
            let target = line.split_whitespace().nth(1).unwrap().to_string();
            let mut up = TcpStream::connect(target).await.unwrap();
            c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
        });
        let url = format!("ws://127.0.0.1:{ws_port}/market/channel");
        let (mut ws, via) = ws_open_via(&url, Some(format!("127.0.0.1:{px_port}"))).await.unwrap();
        assert_eq!(via, "http proxy");
        assert!(seen.lock().unwrap().starts_with(&format!("CONNECT 127.0.0.1:{ws_port} ")));
        ws.send(Message::Binary(b"ping".to_vec())).await.unwrap();
        let back = ws.next().await.unwrap().unwrap();
        assert_eq!(back.into_data(), b"ping".to_vec());
        // A proxy that refuses CONNECT is named as such.
        let bad = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let bad_port = bad.local_addr().unwrap().port();
        tokio::spawn(async move { let (mut c, _) = bad.accept().await.unwrap(); let mut b = [0u8; 256]; let _ = c.read(&mut b).await; let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await; });
        let err = ws_open_via(&url, Some(format!("127.0.0.1:{bad_port}"))).await.err().unwrap();
        assert!(err.starts_with("proxy_connect_refused"), "{err}");
    }

    #[tokio::test]
    async fn a_proxy_that_is_not_running_falls_back_to_direct_in_the_same_attempt() {
        let ws_ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let ws_port = ws_ln.local_addr().unwrap().port();
        tokio::spawn(async move { if let Ok((s, _)) = ws_ln.accept().await { if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await { while let Some(Ok(m)) = ws.next().await { if m.is_binary() { let _ = ws.send(m).await; } } } } });
        // A port that is bound but never listens (connects are refused, and no other test can take
        // it meanwhile): the proxy app is not running.
        let hold = tokio::net::TcpSocket::new_v4().unwrap();
        hold.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let closed = hold.local_addr().unwrap().port();
        let dead = format!("127.0.0.1:{closed}");
        let url = format!("ws://127.0.0.1:{ws_port}/market/channel");
        let err = ws_open_via(&url, Some(dead.clone())).await.err().unwrap();
        assert!(proxy_down(&err), "{err}");
        let (mut ws, via) = open_or_direct(&url, Some(dead.clone())).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(via, "direct");
        assert!(proxy_is_dead(&format!("http://{dead}")) && dead_proxies().contains(&dead));
        assert!(!proxy_alive(&dead).await);
        ws.send(Message::Binary(b"ping".to_vec())).await.unwrap();
        assert_eq!(ws.next().await.unwrap().unwrap().into_data(), b"ping".to_vec());
        // A proxy that answers but refuses the target is not "not running": no silent bypass.
        assert!(!proxy_down("proxy_connect_refused (HTTP/1.1 403)"));
        assert!(proxy_down("socks_tcp_failed_TimedOut") && !proxy_down("proxy_tcp_failed_Uncategorized"));
    }

    #[test]
    fn app_calls_skip_loopback_and_dead_proxies() {
        let u = reqwest::Url::parse("http://127.0.0.1:19075/api").unwrap();
        assert_eq!(http_proxy_for(&u), None);
        assert_eq!(updater_proxy(&u), None, "the updater never proxies loopback");
        let site = reqwest::Url::parse("https://openwises.com/desktop/latest-tauri.json").unwrap();
        // A proxy that runs is used (updater and API alike); once found not running: direct.
        assert_eq!(pick_proxy(Some("127.0.0.1:2".into()), &site).as_deref(), Some("http://127.0.0.1:2"));
        mark_proxy_dead("127.0.0.1:2");
        assert!(proxy_is_dead("http://127.0.0.1:2"));
        assert_eq!(pick_proxy(Some("127.0.0.1:2".into()), &site), None);
        assert_eq!(pick_proxy(Some("http://127.0.0.1:2".into()), &site), None);
        assert_eq!(pick_proxy(Some("127.0.0.1:3".into()), &u), None, "loopback is always direct");
    }

    #[tokio::test]
    async fn websocket_goes_through_a_local_socks5_proxy() {
        let ws_ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let ws_port = ws_ln.local_addr().unwrap().port();
        tokio::spawn(async move { if let Ok((s, _)) = ws_ln.accept().await { if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await { while let Some(Ok(m)) = ws.next().await { if m.is_binary() { let _ = ws.send(m).await; } } } } });
        let px = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let px_port = px.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut c, _) = px.accept().await.unwrap();
            let mut g = [0u8; 3]; c.read_exact(&mut g).await.unwrap(); c.write_all(&[5, 0]).await.unwrap();
            let mut h = [0u8; 5]; c.read_exact(&mut h).await.unwrap();
            let mut name = vec![0u8; h[4] as usize]; c.read_exact(&mut name).await.unwrap();
            let mut p = [0u8; 2]; c.read_exact(&mut p).await.unwrap();
            let target = format!("{}:{}", String::from_utf8(name).unwrap(), u16::from_be_bytes(p));
            let mut up = TcpStream::connect(target).await.unwrap();
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
        });
        let url = format!("ws://127.0.0.1:{ws_port}/market/channel");
        let (mut ws, via) = ws_open_via(&url, Some(format!("socks5://127.0.0.1:{px_port}"))).await.unwrap();
        assert_eq!(via, "local socks5 proxy");
        ws.send(Message::Binary(b"hi".to_vec())).await.unwrap();
        assert_eq!(ws.next().await.unwrap().unwrap().into_data(), b"hi".to_vec());
    }

    #[tokio::test]
    async fn channel_probe_tells_a_silent_node_from_a_working_one() {
        for (greet, expect) in [(true, "ok"), (false, "silent")] {
            let ln = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = ln.local_addr().unwrap().port();
            tokio::spawn(async move { if let Ok((s, _)) = ln.accept().await { if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await {
                if greet { let _ = ws.send(Message::Binary(b"SSH-2.0-OpenSSH_9.9\r\n".to_vec())).await; }
                tokio::time::sleep(Duration::from_secs(3)).await; } } });
            let (mut ws, _) = ws_open_via(&format!("ws://127.0.0.1:{port}/market/channel"), None).await.unwrap();
            let r = tokio::time::timeout(Duration::from_secs(1), first_bytes(&mut ws)).await;
            match expect {
                "ok" => assert!(r.unwrap().unwrap().starts_with(b"SSH-")),
                _ => assert!(r.is_err(), "no greeting: the probe must report a silent node"),
            }
        }
    }

    #[test]
    fn a_101_without_cf_ray_for_our_hosts_is_interception() {
        assert!(intercepted("server=- cf-ray=-", "ows1.openwises.com"));
        assert!(!intercepted("server=cloudflare cf-ray=8f1a2b3c4d5e6f70-HKG", "ows1.openwises.com"));
        assert!(!intercepted("server=- cf-ray=-", "127.0.0.1"));
    }
}

#[derive(serde::Serialize)]
pub struct RouteInfo {
    /// "cf:SIN" (Cloudflare, colo), "cf", "proxy" or "relay:<id>".
    pub route: String,
    /// Median measured round trip of that route (ms); null until measured.
    pub rtt_ms: Option<u32>,
    /// 0.3.39: "ws" or "https" (「兼容模式」).
    pub transport: &'static str,
}

/// The route a seat's new connections use and its measured round trip (UI hint).
/// Null until the seat has connected through the node channel once.
#[tauri::command]
pub fn route_info(state: tauri::State<'_, Arc<AppState>>, sub_id: String) -> Option<RouteInfo> {
    let transport = transport_of(&sub_id).unwrap_or("ws");
    let Some(host) = state.tunnels.hosts.lock().unwrap().get(&sub_id).cloned() else {
        return (transport == "https").then(|| RouteInfo { route: "cf".into(), rtt_ms: None, transport });
    };
    match state.tunnels.edges.route_info(&host) {
        Some((route, rtt_ms)) => Some(RouteInfo { route, rtt_ms, transport }),
        None if transport == "https" => Some(RouteInfo { route: "cf".into(), rtt_ms: None, transport }),
        None => None,
    }
}
