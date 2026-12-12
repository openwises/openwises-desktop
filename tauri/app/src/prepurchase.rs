//! 购买前检测 (0.3.19): measures the path from this computer to a node before buying.
//! Per route (direct, the computer's HTTP proxy, two Cloudflare edge addresses): six
//! `GET https://<node>/healthz?ow=<nonce>` on one connection about 300 ms apart (no-cache):
//! the first gives the TLS handshake time, the other five the round trip. Same thresholds and
//! wording as the website (centre -14b): measurement only, never the IP address.
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct RouteResult { pub route: String, pub handshake_ms: Option<u32>, pub median_ms: Option<u32>, pub p95_ms: Option<u32>, pub failures: u32 }

#[derive(Clone, Debug, serde::Serialize)]
pub struct Check { pub verdict: &'static str, pub reason: &'static str, pub best: Option<RouteResult>, pub routes: Vec<RouteResult> }

const SAMPLES: usize = 6;

fn pct(v: &[u32], p: f64) -> Option<u32> {
    if v.is_empty() { return None; }
    let mut b = v.to_vec(); b.sort_unstable();
    Some(b[((p * (b.len() - 1) as f64) + 0.5).floor() as usize])
}

/// 适合 / 一般 / 不建议 (good / fair / poor) with the reason key.
/// good: median < 300, p95 < 600, 0 failures; poor: median ≥ 600 or p95 ≥ 1200 or ≥ 2 failures.
pub fn verdict(r: &RouteResult) -> (&'static str, &'static str) {
    let (Some(m), Some(p)) = (r.median_ms, r.p95_ms) else { return ("poor", "unstable") };
    if r.failures >= 2 { return ("poor", "unstable"); }
    if m >= 600 || p >= 1200 { return ("poor", "slow"); }
    if m < 300 && p < 600 && r.failures == 0 { return ("good", "good"); }
    ("fair", if r.failures == 1 { "unstable" } else { "slow" })
}

fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && h.contains('.') && h.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !l.starts_with('-'))
}

async fn measure(host: &str, route: &crate::edge::Route, proxy: Option<&str>) -> RouteResult {
    let mut out = RouteResult { route: route.label(), handshake_ms: None, median_ms: None, p95_ms: None, failures: 0 };
    let mut b = reqwest::Client::builder().no_proxy();
    if *route == crate::edge::Route::Proxy {
        match proxy.and_then(|p| reqwest::Proxy::all(format!("http://{p}")).ok()) { Some(px) => b = b.proxy(px), None => { out.failures = SAMPLES as u32; return out; } }
    }
    if let crate::edge::Route::Ip(ip, _) = route { b = b.resolve(host, std::net::SocketAddr::new(std::net::IpAddr::V4(*ip), 443)); }
    let Ok(client) = b.timeout(Duration::from_secs(5)).connect_timeout(Duration::from_secs(5)).pool_max_idle_per_host(1).http1_only().tcp_nodelay(true).build() else { out.failures = SAMPLES as u32; return out };
    let mut rtts = Vec::new();
    for i in 0..SAMPLES {
        if i > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
        let url = format!("https://{host}/healthz?ow={}", rand::random::<u64>());
        let t = Instant::now();
        let ok = match client.get(&url).header("cache-control", "no-cache").send().await {
            Ok(r) => r.status().is_success() && r.bytes().await.map(|b| String::from_utf8_lossy(&b).replace(' ', "").contains("\"ok\":true")).unwrap_or(false),
            Err(_) => false,
        };
        let ms = t.elapsed().as_millis() as u32;
        if !ok { out.failures += 1; continue; }
        if i == 0 { out.handshake_ms = Some(ms); } else { rtts.push(ms); }
    }
    out.median_ms = pct(&rtts, 0.5);
    out.p95_ms = pct(&rtts, 0.95);
    out
}

fn better(a: &RouteResult, b: &RouteResult) -> bool {
    let rank = |r: &RouteResult| match verdict(r).0 { "good" => 0, "fair" => 1, _ => 2 };
    (rank(a), a.median_ms.unwrap_or(u32::MAX)) < (rank(b), b.median_ms.unwrap_or(u32::MAX))
}

#[tauri::command]
pub async fn prepurchase_check(host: String) -> Result<Check, String> {
    let host = host.trim().to_ascii_lowercase();
    if !valid_host(&host) { return Err("bad host".into()); }
    let proxy = match crate::tunnel::system_proxy() { Some(p) if crate::tunnel::proxy_alive(&p).await => Some(p), _ => None };
    let mut routes = vec![crate::edge::Route::Direct];
    if proxy.is_some() { routes.push(crate::edge::Route::Proxy); }
    routes.extend(crate::edge::sample_addresses(2));
    let futs = routes.iter().map(|r| measure(&host, r, proxy.as_deref()));
    let results: Vec<RouteResult> = futures_util::future::join_all(futs).await;
    let best = results.iter().fold(None::<&RouteResult>, |acc, r| match acc { Some(a) if !better(r, a) => Some(a), _ => Some(r) }).cloned();
    let (v, reason) = best.as_ref().map(verdict).unwrap_or(("poor", "unstable"));
    Ok(Check { verdict: v, reason, best, routes: results })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(m: Option<u32>, p: Option<u32>, f: u32) -> RouteResult { RouteResult { route: "direct".into(), handshake_ms: Some(200), median_ms: m, p95_ms: p, failures: f } }
    #[test]
    fn thresholds_match_the_website() {
        assert_eq!(verdict(&r(Some(180), Some(260), 0)), ("good", "good"));
        assert_eq!(verdict(&r(Some(299), Some(599), 0)), ("good", "good"));
        assert_eq!(verdict(&r(Some(300), Some(400), 0)), ("fair", "slow"));
        assert_eq!(verdict(&r(Some(200), Some(700), 0)), ("fair", "slow"));
        assert_eq!(verdict(&r(Some(200), Some(300), 1)), ("fair", "unstable"));
        assert_eq!(verdict(&r(Some(600), Some(700), 0)), ("poor", "slow"));
        assert_eq!(verdict(&r(Some(200), Some(1200), 0)), ("poor", "slow"));
        assert_eq!(verdict(&r(Some(200), Some(300), 2)), ("poor", "unstable"));
        assert_eq!(verdict(&r(None, None, 6)), ("poor", "unstable"));
    }
    #[test]
    fn hosts_and_percentiles() {
        assert!(valid_host("hanoi.openwises.com"));
        assert!(!valid_host("a b.com") && !valid_host("x") && !valid_host("-a.com") && !valid_host("a..com"));
        assert_eq!(pct(&[100, 300, 200, 500, 400], 0.5), Some(300));
        assert_eq!(pct(&[100, 300, 200, 500, 400], 0.95), Some(500));
        assert!(better(&r(Some(100), Some(200), 0), &r(Some(250), Some(300), 1)));
    }
}
