//! Cloudflare edge selection for the node channel (speed batch 2a, no cost).
//!
//! The node site is served by Cloudflare's anycast network. From mainland
//! China the address the system DNS returns is often not the fastest one: other
//! Cloudflare addresses can land in another data centre with a better route,
//! and the path from that centre to the node's tunnel differs too. So the app
//! measures, per node site, the whole path (client -> edge -> tunnel -> node,
//! `GET /healthz` over HTTPS, the TLS name always the node's own) through a
//! few candidate edge addresses, and new channels use the best one. The SSH
//! session inside is unchanged (end-to-end, pinned host key), the TLS
//! certificate is checked as usual and the reply must come from Cloudflare
//! (cf-ray) with the node's `{"ok":true}`: a wrong or hijacked address can only
//! lose the race, never carry a session.
//!
//! - No user setting: the fastest measured route is used automatically; the
//!   system DNS route ("direct") is always a candidate and the fallback.
//! - Hysteresis: the route in use changes only for a clear gain (>= 20% and
//!   >= 30 ms on the p95 round trip, at least 3 samples), or when it fails.
//! - A failed channel open through an edge address falls back to direct at
//!   once (same connection attempt) and marks that address.
//! - With an HTTP system/local proxy (e.g. v2rayN's 127.0.0.1:10808) the proxy
//!   route is the baseline and is measured too; the edge is reached directly
//!   (bypassing the proxy) only when that measures clearly faster, and the
//!   proxy is used again at once if the direct path fails. Users never have to
//!   turn their proxy off. A SOCKS-only proxy cannot be measured here: it is
//!   kept as is.
//! - Off with `OPENWISES_EDGE_PROBE=0`.
//! - Existing sessions are not moved (that needs the batch 3 node holder).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Cloudflare proxy ranges that serve any proxied hostname (IPv4). The tunnel
/// edge (198.41.128.0/17) and egress-only ranges are deliberately absent.
const PREFIXES: &[(&str, [u8; 4], u8)] = &[
    ("104.16/13", [104, 16, 0, 0], 13),
    ("104.24/14", [104, 24, 0, 0], 14),
    ("172.64/13", [172, 64, 0, 0], 13),
    ("188.114.96/20", [188, 114, 96, 0], 20),
    ("141.101.64/18", [141, 101, 64, 0], 18),
    ("108.162.192/18", [108, 162, 192, 0], 18),
    ("190.93.240/20", [190, 93, 240, 0], 20),
    ("131.0.72/22", [131, 0, 72, 0], 22),
];

pub const ROUND_EVERY: Duration = Duration::from_secs(300);
/// How often the relay list of a site is asked from the centre.
pub const RELAYS_EVERY: Duration = Duration::from_secs(600);
/// A site nobody opened a channel to for this long is no longer probed.
pub const IDLE_STOP: Duration = Duration::from_secs(1800);
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const SAMPLES: usize = 10;
const MIN_SAMPLES: usize = 3;
const SAMPLED_PER_ROUND: usize = 5;
const PARALLEL: usize = 4;

/// Colo seen by the last probe per (site, route label) (route_info).
static LAST_COLO: Mutex<Option<HashMap<(String, String), String>>> = Mutex::new(None);

fn forced_relay(s: Option<&Site>) -> Option<Route> {
    let want = std::env::var("OPENWISES_ROUTE").ok()?;
    let id = want.strip_prefix("relay").map(|r| r.trim_start_matches(':').to_string())?;
    let s = s?;
    s.relays.iter().find(|(i, _)| id.is_empty() || *i == id).map(|(i, u)| Route::Relay(i.clone(), u.clone()))
}

pub fn enabled() -> bool {
    std::env::var("OPENWISES_EDGE_PROBE").map(|v| v != "0").unwrap_or(true)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    /// The system resolver's address, no proxy.
    Direct,
    /// Through the computer's HTTP proxy (the default when one is set).
    Proxy,
    /// Through a route relay offered by the centre: (relay id, wss:// base).
    Relay(String, String),
    /// A Cloudflare edge address and the label of its range (for diagnostics).
    Ip(Ipv4Addr, &'static str),
}

impl Route {
    /// `route` value of the perf record: "direct" or "ip:<range>" (the range,
    /// not the address).
    pub fn label(&self) -> String {
        match self {
            Route::Direct => "direct".into(),
            Route::Proxy => "proxy".into(),
            Route::Relay(id, _) => format!("relay:{id}"),
            Route::Ip(_, p) => format!("ip:{p}"),
        }
    }
    /// The `proxy` argument of `tunnel::ws_open_via` for this route (Proxy:
    /// the caller passes its proxy).
    pub fn via(&self) -> Option<String> {
        match self {
            Route::Direct | Route::Proxy | Route::Relay(..) => None,
            Route::Ip(ip, _) => Some(format!("ip://{ip}")),
        }
    }
}

#[derive(Default, Clone, Debug)]
struct Stats {
    /// Steady round trips (second request on a warm connection), ms; None = failed.
    rtt: VecDeque<Option<u32>>,
    /// First request (TCP + TLS + round trip), ms.
    setup: VecDeque<u32>,
    fails_in_use: u32,
}

impl Stats {
    fn push(&mut self, r: Option<(u32, u32)>) {
        if self.rtt.len() == SAMPLES { self.rtt.pop_front(); }
        if let Some((setup, rtt)) = r {
            self.rtt.push_back(Some(rtt));
            if self.setup.len() == SAMPLES { self.setup.pop_front(); }
            self.setup.push_back(setup);
        } else {
            self.rtt.push_back(None);
        }
    }
    /// p95 of the steady round trip, failures counted as very slow; None until
    /// MIN_SAMPLES were taken or when most recent probes failed.
    fn p95(&self) -> Option<u32> {
        if self.rtt.len() < MIN_SAMPLES { return None; }
        let ok = self.rtt.iter().filter(|x| x.is_some()).count();
        if ok * 2 < self.rtt.len() || self.fails_in_use >= 2 { return None; }
        let mut v: Vec<u32> = self.rtt.iter().map(|x| x.unwrap_or(PROBE_TIMEOUT.as_millis() as u32)).collect();
        v.sort_unstable();
        Some(v[((v.len() as f64 * 0.95).ceil() as usize).saturating_sub(1).min(v.len() - 1)])
    }
}

#[derive(Default)]
struct Site {
    /// 0.3.43: bumped each time the route in use changes (running tabs follow it).
    gen: u64,
    stats: HashMap<Route, Stats>,
    /// None = the baseline (Proxy when a proxy is set, else Direct).
    current: Option<Route>,
    /// The HTTP proxy (host:port) in use on this computer, if any.
    proxy: Option<String>,
    /// A route change not yet written to the log.
    note: Option<String>,
    /// The node's instance id and its relay routes from the centre, and when
    /// they were fetched (refreshed every RELAYS_EVERY).
    node: String,
    relays: Vec<(String, String)>,
    relays_at: Option<Instant>,
    last_use: Option<Instant>,
    probing: bool,
}

/// Whether `cand` should replace `cur` (both p95 round trips, ms).
pub fn clearly_better(cand: u32, cur: u32) -> bool {
    cand + 30 <= cur && (cand as f64) <= cur as f64 * 0.8
}

#[derive(Default)]
pub struct Edges {
    sites: Mutex<HashMap<String, Site>>,
}

impl Edges {
    /// The route for a new channel to `host`; starts probing on first use.
    /// Never waits for a probe: until measurements exist this is Direct.
    pub fn choose(self: &Arc<Self>, host: &str, proxy: Option<String>) -> Route {
        let base = if proxy.is_some() { Route::Proxy } else { Route::Direct };
        if !enabled() { return base; }
        let start = {
            let mut m = self.sites.lock().unwrap();
            let s = m.entry(host.to_string()).or_default();
            if s.proxy != proxy {
                // The proxy setting changed: measure again from scratch.
                s.stats.clear();
                s.current = None;
                s.proxy = proxy.clone();
            }
            s.last_use = Some(Instant::now());
            let start = !s.probing;
            s.probing = true;
            start
        };
        if start { self.clone().spawn_rounds(host.to_string()); }
        let m = self.sites.lock().unwrap();
        // Support/test override (no UI): OPENWISES_ROUTE=relay or relay:<id>
        // uses an offered relay for new channels even when it measures slower.
        // Failures still fall back to the original route.
        if let Some(r) = forced_relay(m.get(host)) {
            return r;
        }
        m.get(host).and_then(|s| s.current.clone()).unwrap_or(base)
    }

    /// 0.3.43: the route generation of `host` (changes when the route in use changes).
    pub fn gen_of(&self, host: &str) -> u64 { self.sites.lock().unwrap().get(host).map_or(0, |s| s.gen) }
    /// e2e (debug builds): act as if the route of `host` changed.
    pub fn bump(&self, host: &str) { self.sites.lock().unwrap().entry(host.to_string()).or_default().gen += 1; }

    /// The forced relay route for `host` (OPENWISES_ROUTE), if any.
    pub fn forced(&self, host: &str) -> Option<Route> {
        forced_relay(self.sites.lock().unwrap().get(host))
    }

    /// Whether the relay list of `host` should be fetched (never or long ago).
    pub fn relays_stale(&self, host: &str) -> bool {
        let mut m = self.sites.lock().unwrap();
        let s = m.entry(host.to_string()).or_default();
        let stale = s.relays_at.map_or(true, |t| t.elapsed() >= RELAYS_EVERY);
        if stale {
            s.relays_at = Some(Instant::now()); // one fetch at a time
        }
        stale
    }

    /// The centre's relay routes for `host` (empty: none). Routes no longer
    /// offered are dropped at once.
    pub fn set_relays(&self, host: &str, node: String, relays: Vec<(String, String)>) {
        let mut m = self.sites.lock().unwrap();
        let s = m.entry(host.to_string()).or_default();
        s.node = node;
        s.relays = relays;
        let keep: Vec<Route> = s.relays.iter().map(|(i, u)| Route::Relay(i.clone(), u.clone())).collect();
        s.stats.retain(|r, _| !matches!(r, Route::Relay(..)) || keep.contains(r));
        if matches!(&s.current, Some(Route::Relay(..))) && !keep.contains(s.current.as_ref().unwrap()) {
            s.current = None;
        }
    }

    /// The route new channels to `host` use and its measured round trip:
    /// ("cf:SIN" / "cf" / "proxy" / "relay:<id>", median steady RTT in ms).
    pub fn route_info(&self, host: &str) -> Option<(String, Option<u32>)> {
        let m = self.sites.lock().unwrap();
        let s = m.get(host)?;
        let base = if s.proxy.is_some() { Route::Proxy } else { Route::Direct };
        let cur = s.current.clone().unwrap_or(base);
        let rtt = s.stats.get(&cur).and_then(|st| {
            let mut v: Vec<u32> = st.rtt.iter().flatten().copied().collect();
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        });
        let label = match &cur {
            Route::Proxy => "proxy".to_string(),
            Route::Relay(id, _) => format!("relay:{id}"),
            Route::Direct | Route::Ip(..) => {
                let colo = LAST_COLO.lock().unwrap().as_ref().and_then(|c| c.get(&(host.to_string(), cur.label())).cloned()).filter(|c| !c.is_empty());
                colo.map(|c| format!("cf:{c}")).unwrap_or_else(|| "cf".into())
            }
        };
        Some((label, rtt))
    }

    /// The node instance id of `host` (for relay URLs), if known.
    pub fn node_of(&self, host: &str) -> Option<String> {
        self.sites.lock().unwrap().get(host).map(|s| s.node.clone()).filter(|n| !n.is_empty())
    }

    /// The last route change for `host` (for the log), once.
    pub fn take_note(&self, host: &str) -> Option<String> {
        self.sites.lock().unwrap().get_mut(host).and_then(|s| s.note.take())
    }

    /// A channel through `route` could not be opened: stop using it until it
    /// measures well again.
    pub fn failed(&self, host: &str, route: &Route) {
        let mut m = self.sites.lock().unwrap();
        if let Some(s) = m.get_mut(host) {
            let st = s.stats.entry(route.clone()).or_default();
            st.fails_in_use += 1;
            st.push(None);
            let base = if s.proxy.is_some() { Route::Proxy } else { Route::Direct };
            let before = s.current.clone().unwrap_or(base.clone());
            if s.current.as_ref() == Some(route) { s.current = None; }
            Self::decide(s);
            let after = s.current.clone().unwrap_or(base);
            if after != before {
                s.gen += 1;
                s.note = Some(format!("route {} -> {} ({} failed in use)", before.label(), after.label(), route.label()));
            }
        }
    }

    /// Re-evaluates the route in use from the measurements (hysteresis).
    fn decide(s: &mut Site) {
        let base = if s.proxy.is_some() { Route::Proxy } else { Route::Direct };
        let before = s.current.clone().unwrap_or(base.clone());
        let best = s.stats.iter().filter_map(|(r, st)| st.p95().map(|p| (r.clone(), p))).min_by_key(|(_, p)| *p);
        match best {
            // Nothing measures healthy: the original route.
            None => s.current = None,
            Some((best, best_p)) => match s.stats.get(&before).and_then(Stats::p95) {
                // The route in use is healthy: change only for a clear gain.
                Some(cur_p) => if best != before && clearly_better(best_p, cur_p) { s.current = Some(best); },
                // No healthy measurement for it (new, failing): take the best.
                None => s.current = Some(best),
            },
        }
        if s.current.as_ref() == Some(&base) { s.current = None; }
        let after = s.current.clone().unwrap_or(base);
        if after != before {
            s.gen += 1;
            let p = |r: &Route| s.stats.get(r).and_then(Stats::p95).map(|v| format!("{v} ms")).unwrap_or_else(|| "n/a".into());
            s.note = Some(format!("route {} -> {} (p95 {} -> {})", before.label(), after.label(), p(&before), p(&after)));
        }
    }

    fn spawn_rounds(self: Arc<Self>, host: String) {
        tauri::async_runtime::spawn(async move {
            // 0.3.39 (field data: 20 sessions, all direct, no relay ever tried): wait up to 3 s for the
            // centre's relay list, then measure every route 3 times at once so the first pick is made
            // at connect time; later rounds add one sample each.
            for _ in 0..30 {
                if self.sites.lock().unwrap().get(&host).is_some_and(|s| !s.node.is_empty() || s.relays_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3))) { break; }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            for _ in 0..MIN_SAMPLES { self.round(&host).await; }
            self.log_probes(&host);
            loop {
                tokio::time::sleep(ROUND_EVERY).await;
                let idle = {
                    let m = self.sites.lock().unwrap();
                    m.get(&host).and_then(|s| s.last_use).map_or(true, |t| t.elapsed() >= IDLE_STOP)
                };
                if idle { break; }
                self.round(&host).await;
                self.log_probes(&host);
            }
            if let Some(s) = self.sites.lock().unwrap().get_mut(&host) { s.probing = false; }
        });
    }

    /// One measurement round: direct, the DNS-over-HTTPS addresses of the
    /// site, the best routes so far and a few fresh addresses from the ranges.
    async fn round(&self, host: &str) {
        let (proxy, node, relays) = {
            let m = self.sites.lock().unwrap();
            m.get(host).map(|s| (s.proxy.clone(), s.node.clone(), s.relays.clone())).unwrap_or_default()
        };
        let mut cands: Vec<Route> = vec![Route::Direct];
        if proxy.is_some() { cands.push(Route::Proxy); }
        if !node.is_empty() {
            cands.extend(relays.into_iter().map(|(i, u)| Route::Relay(i, u)));
        }
        for a in crate::tunnel::doh_a(host).await {
            if let Ok(ip) = a.parse::<Ipv4Addr>() {
                if let Some(p) = range_of(ip) { cands.push(Route::Ip(ip, p)); }
            }
        }
        {
            let m = self.sites.lock().unwrap();
            if let Some(s) = m.get(host) {
                let mut known: Vec<(Route, u32)> = s.stats.iter().filter_map(|(r, st)| st.p95().map(|p| (r.clone(), p))).collect();
                known.sort_by_key(|(_, p)| *p);
                cands.extend(known.into_iter().take(3).map(|(r, _)| r));
                if let Some(c) = s.current.clone() { cands.push(c); }
            }
        }
        cands.extend(sample_addresses(SAMPLED_PER_ROUND));
        let mut seen = std::collections::HashSet::new();
        cands.retain(|r| seen.insert(r.clone()));
        let results = Arc::new(Mutex::new(Vec::new()));
        for chunk in cands.chunks(PARALLEL) {
            let mut tasks = Vec::new();
            for r in chunk.iter().cloned() {
                let (h, out, px, nd) = (host.to_string(), results.clone(), proxy.clone(), node.clone());
                tasks.push(tokio::spawn(async move {
                    let m = match &r {
                        Route::Relay(id, base) => probe_relay(base, id, &nd).await,
                        _ => probe(&h, &r, px.as_deref()).await,
                    };
                    out.lock().unwrap().push((r, m));
                }));
            }
            for t in tasks { let _ = t.await; }
        }
        let results = std::mem::take(&mut *results.lock().unwrap());
        let mut m = self.sites.lock().unwrap();
        let s = m.entry(host.to_string()).or_default();
        for (r, meas) in results {
            let st = s.stats.entry(r).or_default();
            if meas.is_some() { st.fails_in_use = 0; }
            st.push(meas);
        }
        // Forget sampled addresses that never worked, keep the table small.
        s.stats.retain(|r, st| matches!(r, Route::Direct | Route::Proxy | Route::Relay(..)) || st.rtt.iter().any(|x| x.is_some()) || st.rtt.len() < MIN_SAMPLES);
        Self::decide(s);
    }

    /// 0.3.41: the per-route results go straight to the app log when a round ends (0.3.39 waited for
    /// the next channel open's note, so idle sessions never logged them).
    fn log_probes(&self, host: &str) {
        let v = self.snapshot(host);
        let line = v.iter().take(8).map(|(r, p, n)| format!("{r}={}/{n}", p.map(|x| format!("{x}ms")).unwrap_or_else(|| "-".into()))).collect::<Vec<_>>().join(" ");
        let cur = self.sites.lock().unwrap().get(host).map(|s| s.current.as_ref().map(|r| r.label()).unwrap_or_else(|| "direct".into()));
        if let Some(cur) = cur { crate::workspace::applog_any(&format!("edge probes: {line}; using {cur}")); }
    }

    /// Measurements for diagnostics: (route label, p95 ms, samples), best first.
    pub fn snapshot(&self, host: &str) -> Vec<(String, Option<u32>, usize)> {
        let m = self.sites.lock().unwrap();
        let Some(s) = m.get(host) else { return vec![] };
        let mut v: Vec<_> = s.stats.iter().map(|(r, st)| (r.label(), st.p95(), st.rtt.len())).collect();
        v.sort_by_key(|(_, p, _)| p.unwrap_or(u32::MAX));
        v
    }
}

/// The Cloudflare range an address belongs to (only our candidate ranges).
pub fn range_of(ip: Ipv4Addr) -> Option<&'static str> {
    let a = u32::from(ip);
    PREFIXES.iter().find(|(_, base, bits)| {
        let mask = if *bits == 0 { 0 } else { u32::MAX << (32 - *bits as u32) };
        a & mask == u32::from(Ipv4Addr::from(*base)) & mask
    }).map(|(l, _, _)| *l)
}

/// `n` random addresses spread over the candidate ranges (never .0 or .255).
pub fn sample_addresses(n: usize) -> Vec<Route> {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (label, base, bits) = PREFIXES[(i + rng.gen_range(0..PREFIXES.len())) % PREFIXES.len()];
        let size = 1u32 << (32 - bits as u32);
        let mut a = u32::from(Ipv4Addr::from(base)) + rng.gen_range(1..size - 1);
        if a & 0xff == 0 || a & 0xff == 255 { a = (a & !0xff) | 7; }
        out.push(Route::Ip(Ipv4Addr::from(a), label));
    }
    out
}

/// Two `GET https://<host>/healthz` on one connection through `route`:
/// (first: TCP + TLS + round trip, second: steady round trip) in ms. The
/// certificate must be valid for `host`, the reply must carry cf-ray and be
/// the node's `{"ok":true}`.
pub async fn probe(host: &str, route: &Route, proxy: Option<&str>) -> Option<(u32, u32)> {
    let mut b = reqwest::Client::builder().no_proxy();
    if *route == Route::Proxy {
        b = b.proxy(reqwest::Proxy::all(format!("http://{}", proxy?)).ok()?);
    }
    let mut b = b
        .timeout(PROBE_TIMEOUT)
        .connect_timeout(PROBE_TIMEOUT)
        .pool_max_idle_per_host(1)
        .http1_only()
        .tcp_nodelay(true);
    if let Route::Ip(ip, _) = route {
        b = b.resolve(host, SocketAddr::new(IpAddr::V4(*ip), 443));
    }
    let client = b.build().ok()?;
    let url = format!("https://{host}/healthz");
    let setup = healthz_once(&client, &url).await?;
    let (rtt, colo) = healthz_colo(&client, &url).await?;
    LAST_COLO.lock().unwrap().get_or_insert_with(HashMap::new).insert((host.to_string(), route.label()), colo.unwrap_or_default());
    Some((setup, rtt))
}

/// Two `GET <relay>/healthz?node=<node>` on one connection (no proxy): the
/// relay pings one of the node's parked legs, so this is the whole path. The
/// reply must name the relay and say ok.
pub async fn probe_relay(base: &str, relay_id: &str, node: &str) -> Option<(u32, u32)> {
    let https = format!("https://{}", base.strip_prefix("wss://")?);
    let client = reqwest::Client::builder().no_proxy().timeout(PROBE_TIMEOUT).connect_timeout(PROBE_TIMEOUT)
        .pool_max_idle_per_host(1).http1_only().tcp_nodelay(true).build().ok()?;
    let url = format!("{https}/healthz?node={node}");
    let setup = relay_health_once(&client, &url, relay_id).await?;
    let rtt = relay_health_once(&client, &url, relay_id).await?;
    Some((setup, rtt))
}

async fn relay_health_once(client: &reqwest::Client, url: &str, relay_id: &str) -> Option<u32> {
    let t = Instant::now();
    let r = client.get(url).header("cache-control", "no-store").send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: serde_json::Value = r.json().await.ok()?;
    (v.get("ok") == Some(&serde_json::Value::Bool(true)) && v.get("relay").and_then(|x| x.as_str()) == Some(relay_id)).then(|| t.elapsed().as_millis() as u32)
}

/// One `GET /healthz`: ms until the full reply, if it is Cloudflare's and the node's.
async fn healthz_once(client: &reqwest::Client, url: &str) -> Option<u32> {
    healthz_colo(client, url).await.map(|(ms, _)| ms)
}

/// Like healthz_once, plus the Cloudflare colo from cf-ray ("…-SIN" -> "SIN").
async fn healthz_colo(client: &reqwest::Client, url: &str) -> Option<(u32, Option<String>)> {
    let t = Instant::now();
    let r = client.get(url).header("cache-control", "no-store").send().await.ok()?;
    let colo = r.headers().get("cf-ray").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit('-').next())
        .filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_alphabetic())).map(|c| c.to_ascii_uppercase());
    let cf = r.headers().contains_key("cf-ray");
    let ok = r.status().is_success();
    let body = r.bytes().await.ok()?;
    let good = cf && ok && body.len() < 256 && String::from_utf8_lossy(&body).replace(' ', "").contains("\"ok\":true");
    good.then(|| (t.elapsed().as_millis() as u32, colo))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(v: &[Option<u32>]) -> Stats {
        let mut s = Stats::default();
        for x in v { s.push(x.map(|r| (r + 100, r))); }
        s
    }

    #[test]
    fn ranges_and_samples() {
        assert_eq!(range_of("104.18.3.4".parse().unwrap()), Some("104.16/13"));
        assert_eq!(range_of("172.67.1.1".parse().unwrap()), Some("172.64/13"));
        assert_eq!(range_of("198.41.200.1".parse().unwrap()), None, "tunnel edge range is never a candidate");
        assert_eq!(range_of("8.8.8.8".parse().unwrap()), None);
        for r in sample_addresses(200) {
            let Route::Ip(ip, label) = r else { panic!("sample is an address") };
            assert_eq!(range_of(ip), Some(label));
            assert!(ip.octets()[3] != 0 && ip.octets()[3] != 255);
        }
    }

    #[test]
    fn p95_needs_samples_and_health() {
        assert_eq!(st(&[Some(50), Some(60)]).p95(), None, "too few samples");
        assert_eq!(st(&[Some(50), Some(60), Some(70)]).p95(), Some(70));
        assert_eq!(st(&[Some(50), None, None, None]).p95(), None, "mostly failing");
        let mut s = st(&[Some(50), Some(50), Some(50)]);
        s.fails_in_use = 2;
        assert_eq!(s.p95(), None, "failed in real use");
    }

    #[test]
    fn hysteresis() {
        assert!(clearly_better(100, 200));
        assert!(!clearly_better(180, 200), "10% is not enough");
        assert!(!clearly_better(80, 100), "20 ms is not enough");
        assert!(clearly_better(60, 100));
    }

    #[test]
    fn proxy_is_kept_unless_direct_is_clearly_faster() {
        let px = Some("127.0.0.1:10808".to_string());
        // Proxy 300 ms, direct 280 ms: stay on the proxy (no note).
        let mut s = site(&[(Route::Proxy, &[Some(300); 3]), (Route::Direct, &[Some(280); 3])], None);
        s.proxy = px.clone();
        Edges::decide(&mut s);
        assert_eq!(s.current, None);
        assert!(s.note.is_none());
        // Direct 120 ms: bypass the proxy, with a note for the log.
        let mut s = site(&[(Route::Proxy, &[Some(300); 3]), (Route::Direct, &[Some(120); 3])], None);
        s.proxy = px.clone();
        Edges::decide(&mut s);
        assert_eq!(s.current, Some(Route::Direct));
        assert!(s.note.take().unwrap().starts_with("route proxy -> direct"));
        // Direct fails in use: back to the proxy.
        let e = Edges::default();
        e.sites.lock().unwrap().insert("n.example".into(), s);
        e.failed("n.example", &Route::Direct);
        e.failed("n.example", &Route::Direct);
        assert_eq!(e.sites.lock().unwrap()["n.example"].current, None, "baseline = proxy");
        assert!(e.take_note("n.example").unwrap().contains("-> proxy"));
    }

    #[test]
    fn relays_are_candidates_only_while_offered() {
        let e = Edges::default();
        assert!(e.relays_stale("n.example"));
        assert!(!e.relays_stale("n.example"), "one fetch at a time");
        let r1 = Route::Relay("r-hkg".into(), "wss://r1.example".into());
        e.set_relays("n.example", "inst-1".into(), vec![("r-hkg".into(), "wss://r1.example".into())]);
        assert_eq!(e.node_of("n.example").as_deref(), Some("inst-1"));
        assert_eq!(r1.label(), "relay:r-hkg");
        {
            let mut m = e.sites.lock().unwrap();
            let s = m.get_mut("n.example").unwrap();
            for (r, v) in [(Route::Direct, Some(250)), (r1.clone(), Some(90))] {
                let st = s.stats.entry(r).or_default();
                for _ in 0..3 { st.push(v.map(|x| (x + 50, x))); }
            }
            Edges::decide(s);
            assert_eq!(s.current, Some(r1.clone()));
        }
        // The centre withdraws the relay: never used again, back to the original route.
        e.set_relays("n.example", "inst-1".into(), vec![]);
        let m = e.sites.lock().unwrap();
        assert_eq!(m["n.example"].current, None);
        assert!(!m["n.example"].stats.contains_key(&r1));
    }

    #[test]
    fn no_relays_behave_exactly_as_before() {
        let e = Edges::default();
        e.set_relays("n.example", String::new(), vec![]);
        let m = e.sites.lock().unwrap();
        assert!(m["n.example"].relays.is_empty() && m["n.example"].current.is_none());
    }

    #[test]
    fn route_info_names_the_route_and_its_rtt() {
        let e = Edges::default();
        assert!(e.route_info("n.example").is_none(), "nothing measured yet");
        e.sites.lock().unwrap().insert("n.example".into(), site(&[(Route::Direct, &[Some(120), Some(140), Some(100)])], None));
        LAST_COLO.lock().unwrap().get_or_insert_with(HashMap::new).insert(("n.example".into(), "direct".into()), "SIN".into());
        assert_eq!(e.route_info("n.example"), Some(("cf:SIN".into(), Some(120))));
        let r = Route::Relay("r-de-1".into(), "wss://r".into());
        e.sites.lock().unwrap().insert("m.example".into(), site(&[(r.clone(), &[Some(80); 3])], Some(r)));
        assert_eq!(e.route_info("m.example"), Some(("relay:r-de-1".into(), Some(80))));
    }

    #[test]
    fn forced_relay_only_when_offered() {
        let mut s = Site::default();
        assert!(forced_relay(Some(&s)).is_none() || std::env::var("OPENWISES_ROUTE").is_ok());
        s.relays = vec![("r-de-1".into(), "wss://r".into())];
        // Without the variable nothing is forced.
        if std::env::var("OPENWISES_ROUTE").is_err() {
            assert!(forced_relay(Some(&s)).is_none());
        }
    }

    fn site(entries: &[(Route, &[Option<u32>])], current: Option<Route>) -> Site {
        let mut s = Site { current, ..Default::default() };
        for (r, v) in entries { s.stats.insert(r.clone(), st(v)); }
        s
    }

    #[test]
    fn decide_keeps_direct_unless_clearly_better_and_falls_back() {
        let a = Route::Ip("104.16.1.1".parse().unwrap(), "104.16/13");
        let b = Route::Ip("172.64.1.1".parse().unwrap(), "172.64/13");
        // Slightly better: stay on direct.
        let mut s = site(&[(Route::Direct, &[Some(200); 3]), (a.clone(), &[Some(180); 3])], None);
        Edges::decide(&mut s);
        assert_eq!(s.current, None);
        // Clearly better: switch.
        let mut s = site(&[(Route::Direct, &[Some(200); 3]), (a.clone(), &[Some(90); 3])], None);
        Edges::decide(&mut s);
        assert_eq!(s.current, Some(a.clone()));
        // On a, b only a little better: no flapping.
        s.stats.insert(b.clone(), st(&[Some(80); 3]));
        Edges::decide(&mut s);
        assert_eq!(s.current, Some(a.clone()));
        // a fails in use: best healthy route (b), not a.
        let e = Edges::default();
        e.sites.lock().unwrap().insert("n.example".into(), s);
        e.failed("n.example", &a);
        e.failed("n.example", &a);
        assert_eq!(e.sites.lock().unwrap()["n.example"].current, Some(b.clone()));
        // Everything failing: back to direct.
        let mut s = site(&[(Route::Direct, &[None, None, None]), (a.clone(), &[None; 3])], Some(a));
        Edges::decide(&mut s);
        assert!(s.current.is_none() || s.current == Some(Route::Direct));
    }

    #[test]
    fn labels_never_contain_the_address() {
        let r = Route::Ip("104.16.9.9".parse().unwrap(), "104.16/13");
        assert_eq!(r.label(), "ip:104.16/13");
        assert_eq!(r.via().as_deref(), Some("ip://104.16.9.9"));
        assert_eq!(Route::Direct.label(), "direct");
        assert!(Route::Direct.via().is_none());
    }
}
