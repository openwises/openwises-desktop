//! 0.3.39 HTTPS fallback transport (「兼容模式」): the node channel over plain HTTPS requests when
//! a network blocks or stalls the WebSocket. Same one-time link (spent at open), node origin only.
//!
//! Wire (node 1.0.25): POST /market/stream/open?<link query> -> {"sid","keepalive","idle","up_max"};
//! GET /market/stream/<sid>/down?from=<bytes received> = frames [type u8][len u32 BE][payload]
//! (1 data, 0 keepalive, 2 end); a new down request replays from `from`. POST …/up?ack=<bytes>
//! releases down data on the node (at most 4 MiB unreleased). POST …/up?seq=N raw
//! body <= up_max, 204 (duplicates ignored). DELETE /market/stream/<sid>. The sid is a secret:
//! never logged.
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct Stream {
    client: reqwest::Client,
    base: String,
    up_max: usize,
}

/// wss://host/market/channel?q -> (https://host/market/stream/open?q, https://host/market/stream/).
pub fn urls(ws_url: &str) -> Option<(String, String)> {
    let u = url::Url::parse(ws_url).ok()?;
    let scheme = match u.scheme() { "wss" => "https", "ws" => "http", _ => return None };
    let host = u.host_str()?;
    let origin = match u.port() { Some(p) => format!("{scheme}://{host}:{p}"), None => format!("{scheme}://{host}") };
    let q = u.query().unwrap_or("");
    Some((format!("{origin}/market/stream/open?{q}"), format!("{origin}/market/stream/")))
}

/// 0.3.39: one HTTP client per proxy setting for the whole app: a reconnect after a drop reuses the
/// warm TLS session / connection pool instead of a full new handshake (each HTTPS round trip counts).
fn client(proxy: Option<&str>) -> Result<reqwest::Client, String> {
    static CLIENTS: Mutex<Option<std::collections::HashMap<String, reqwest::Client>>> = Mutex::new(None);
    let key = proxy.unwrap_or("").to_string();
    if let Some(c) = CLIENTS.lock().unwrap().as_ref().and_then(|m| m.get(&key)).cloned() { return Ok(c); }
    let c = new_client(proxy)?;
    CLIENTS.lock().unwrap().get_or_insert_with(Default::default).insert(key, c.clone());
    Ok(c)
}

fn new_client(proxy: Option<&str>) -> Result<reqwest::Client, String> {
    let b = reqwest::Client::builder().connect_timeout(Duration::from_secs(8)).http1_only().pool_max_idle_per_host(8).pool_idle_timeout(Duration::from_secs(90)).tcp_nodelay(true);
    let b = match proxy.filter(|p| !p.starts_with("socks") && !p.starts_with("ip://")) {
        Some(p) => b.proxy(reqwest::Proxy::all(format!("http://{}", p.trim_start_matches("http://"))).map_err(|_| "proxy_bad".to_string())?),
        None => b.no_proxy(),
    };
    b.build().map_err(|_| "client_failed".to_string())
}

pub async fn open(ws_url: &str, proxy: Option<&str>) -> Result<Stream, String> {
    let (open, base) = urls(ws_url).ok_or("bad_url")?;
    let client = client(proxy)?;
    let r = tokio::time::timeout(Duration::from_secs(12), client.post(open).header("Content-Length", "0").send()).await
        .map_err(|_| "https_open_timeout".to_string())?.map_err(|_| "https_open_failed".to_string())?;
    let st = r.status().as_u16();
    if st != 200 { return Err(format!("https_open_refused_http_{st}")); }
    let v: serde_json::Value = r.json().await.map_err(|_| "https_open_bad_reply".to_string())?;
    let sid = v.get("sid").and_then(|s| s.as_str()).filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric())).ok_or("https_open_bad_reply")?;
    let up_max = v.get("up_max").and_then(|n| n.as_u64()).unwrap_or(65536).clamp(1024, 1 << 20) as usize;
    Ok(Stream { client, base: format!("{base}{sid}"), up_max })
}

/// Frame parser for the down body: data bytes out, keepalives skipped, end reported.
#[derive(Default)]
pub struct Frames { buf: Vec<u8> }
pub enum Frame { Data(Vec<u8>), Keepalive, End }
impl Frames {
    pub fn push(&mut self, b: &[u8]) { self.buf.extend_from_slice(b); }
    pub fn next(&mut self) -> Result<Option<Frame>, String> {
        if self.buf.len() < 5 { return Ok(None); }
        let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
        if len > 4 << 20 { return Err("frame_too_big".into()); }
        if self.buf.len() < 5 + len { return Ok(None); }
        let t = self.buf[0];
        let payload: Vec<u8> = self.buf[5..5 + len].to_vec();
        self.buf.drain(..5 + len);
        Ok(Some(match t { 1 => Frame::Data(payload), 0 => Frame::Keepalive, 2 => Frame::End, _ => return Err("frame_type".into()) }))
    }
}

pub async fn bridge(mut sock: TcpStream, s: Stream) -> std::io::Result<()> {
    let s = Arc::new(s);
    let (mut rd, mut wr) = sock.split();
    let err = |m: &str| std::io::Error::other(m.to_string());
    let up = async {
        let mut buf = vec![0u8; s.up_max];
        let mut seq: u64 = 0;
        loop {
            let n = rd.read(&mut buf).await?;
            if n == 0 { return Ok::<_, std::io::Error>(()); }
            let body = buf[..n].to_vec();
            let mut tries = 0;
            loop {
                let r = s.client.post(format!("{}/up?seq={seq}", s.base)).body(body.clone()).timeout(Duration::from_secs(20)).send().await;
                match r {
                    Ok(r) if r.status().is_success() => break,
                    Ok(r) if matches!(r.status().as_u16(), 404 | 410) => return Err(err("https_closed")),
                    _ if tries < 4 => { tries += 1; tokio::time::sleep(Duration::from_millis(300 * tries)).await; }
                    _ => return Err(err("https_up_failed")),
                }
            }
            seq += 1;
        }
    };
    let down = async {
        let got: Mutex<u64> = Mutex::new(0);
        let mut fails = 0u32;
        let mut acked: u64 = 0;
        loop {
            let from = *got.lock().unwrap();
            let r = s.client.get(format!("{}/down?from={from}", s.base)).send().await;
            let mut r = match r {
                Ok(r) if r.status().as_u16() == 200 => { fails = 0; r }
                Ok(r) if matches!(r.status().as_u16(), 404 | 410 | 416) => return Err(err("https_closed")),
                _ => { fails += 1; if fails > 5 { return Err(err("https_down_failed")); } tokio::time::sleep(Duration::from_millis(500)).await; continue; }
            };
            let mut f = Frames::default();
            loop {
                // Keepalive every 15 s; 40 s of silence = a dead stream: ask again from `from`.
                match tokio::time::timeout(Duration::from_secs(40), r.chunk()).await {
                    Ok(Ok(Some(c))) => {
                        f.push(&c);
                        while let Some(fr) = f.next().map_err(|e| err(&e))? {
                            match fr {
                                Frame::Data(d) => {
                                    wr.write_all(&d).await?;
                                    let total = { let mut g = got.lock().unwrap(); *g += d.len() as u64; *g };
                                    // The node releases down data only on an ack (or a down reconnect):
                                    // ack at least every 256 KiB, else a long download stalls at 4 MiB.
                                    if total - acked >= 256 * 1024 {
                                        acked = total;
                                        let (c, u) = (s.client.clone(), format!("{}/up?ack={total}", s.base));
                                        tokio::spawn(async move { let _ = c.post(u).header("Content-Length", "0").timeout(Duration::from_secs(20)).send().await; });
                                    }
                                }
                                Frame::Keepalive => {}
                                Frame::End => { let _ = wr.shutdown().await; return Err::<(), _>(err("remote_stream_ended")); }
                            }
                        }
                    }
                    _ => break, // ended without an end frame (replaced / dropped): reconnect
                }
            }
        }
    };
    let res = tokio::select! { r = up => r, r = down => r };
    let _ = s.client.delete(s.base.clone()).timeout(Duration::from_secs(5)).send().await;
    res
}

// ---------------------------------------------------------------- per-network memory
/// Which transport worked on this network: key = the local address used to reach the node + the
/// proxy setting. Kept in <data>/transport.json (no hosts, no links).
fn mem_path(dir: &std::path::Path) -> std::path::PathBuf { dir.join("transport.json") }
pub fn net_key(host: &str, port: u16, proxy: Option<&str>) -> String {
    let local = std::net::UdpSocket::bind("0.0.0.0:0").ok().and_then(|u| {
        use std::net::ToSocketAddrs;
        let a = (host, port).to_socket_addrs().ok()?.find(|a| a.is_ipv4())?;
        u.connect(a).ok()?; u.local_addr().ok()
    }).map(|a| a.ip().to_string()).unwrap_or_default();
    use sha2::Digest;
    let h = sha2::Sha256::digest(format!("{local}|{}", proxy.unwrap_or("")).as_bytes());
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}
pub fn prefers_https(dir: &std::path::Path, key: &str) -> bool {
    std::fs::read_to_string(mem_path(dir)).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v.get(key).and_then(|x| x.as_str()).map(|x| x == "https")).unwrap_or(false)
}
pub fn remember(dir: &std::path::Path, key: &str, transport: &str) {
    let mut v = std::fs::read_to_string(mem_path(dir)).ok().and_then(|t| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&t).ok()).unwrap_or_default();
    if v.get(key).and_then(|x| x.as_str()) == Some(transport) { return; }
    if v.len() > 64 { v.clear(); }
    v.insert(key.to_string(), serde_json::Value::String(transport.into()));
    let _ = std::fs::write(mem_path(dir), serde_json::to_string(&v).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls_keep_the_link_query() {
        let (o, b) = urls("wss://n.example/market/channel?seat=s&exp=9&sig=x").unwrap();
        assert_eq!(o, "https://n.example/market/stream/open?seat=s&exp=9&sig=x");
        assert_eq!(b, "https://n.example/market/stream/");
        assert_eq!(urls("ws://127.0.0.1:9/market/channel?a=1").unwrap().0, "http://127.0.0.1:9/market/stream/open?a=1");
    }
    #[test]
    fn frames_split_across_chunks() {
        let mut f = Frames::default();
        f.push(&[0, 0, 0, 0, 0, 1, 0, 0]);
        assert!(matches!(f.next().unwrap(), Some(Frame::Keepalive)));
        assert!(f.next().unwrap().is_none());
        f.push(&[0, 3, b'a', b'b']);
        assert!(f.next().unwrap().is_none());
        f.push(&[b'c', 2, 0, 0, 0, 0]);
        assert!(matches!(f.next().unwrap(), Some(Frame::Data(d)) if d == b"abc"));
        assert!(matches!(f.next().unwrap(), Some(Frame::End)));
    }
    #[test]
    fn memory_per_network() {
        let d = std::env::temp_dir().join(format!("ow-tr-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!prefers_https(&d, "k1"));
        remember(&d, "k1", "https");
        assert!(prefers_https(&d, "k1") && !prefers_https(&d, "k2"));
        remember(&d, "k1", "ws");
        assert!(!prefers_https(&d, "k1"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
