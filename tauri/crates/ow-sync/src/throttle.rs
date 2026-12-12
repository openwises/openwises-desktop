//! Keeps folder sync from crowding out the terminal (speed plan, batch 4).
//!
//! File bytes go through one token bucket per app (all folders together), and
//! sync waits while the user is typing in a terminal, so key echo is not queued
//! behind file data on the same connection or uplink. Defaults: 1 MB/s,
//! `OPENWISES_SYNC_KBPS` overrides (0 = no limit); a pause of up to 3 s after
//! the last keystroke (500 ms of quiet resumes it).
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 0.3.46: the floor of the adaptive cap (was a fixed 1 MB/s, which made a first
/// upload of a few hundred documents take hours). Above it, the cap follows the
/// bandwidth measured to the node (`note_throughput`), so sync never waits on
/// its own limit while the link is free; typing still pauses it.
pub const DEFAULT_BYTES_PER_SEC: u64 = 10 * 1024 * 1024;
static MEASURED: AtomicU64 = AtomicU64::new(0);
static EXPLICIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One upload chunk of `bytes` took `took` (request to reply): updates the
/// measured bandwidth (moving average).
pub fn note_throughput(bytes: usize, took: Duration) {
    if bytes < 32 * 1024 || took.is_zero() { return; }
    let now = (bytes as f64 / took.as_secs_f64()) as u64;
    let old = MEASURED.load(Ordering::Relaxed);
    MEASURED.store(if old == 0 { now } else { (old * 3 + now) / 4 }, Ordering::Relaxed);
}
pub fn measured() -> u64 { MEASURED.load(Ordering::Relaxed) }
const BURST: f64 = 256.0 * 1024.0;
const QUIET: Duration = Duration::from_millis(500);
const MAX_TYPING_WAIT: Duration = Duration::from_secs(3);

static RATE: AtomicU64 = AtomicU64::new(u64::MAX); // u64::MAX = not read from the environment yet
static LAST_KEY_MS: AtomicI64 = AtomicI64::new(0);
static BUCKET: Mutex<Option<(f64, Instant)>> = Mutex::new(None);

/// Bytes per second for sync (0 = unlimited).
pub fn rate() -> u64 {
    let mut r = RATE.load(Ordering::Relaxed);
    if r == u64::MAX {
        let env = std::env::var("OPENWISES_SYNC_KBPS").ok().and_then(|v| v.trim().parse::<u64>().ok());
        EXPLICIT.store(env.is_some(), Ordering::Relaxed);
        r = env.map(|k| k * 1024).unwrap_or(DEFAULT_BYTES_PER_SEC);
        RATE.store(r, Ordering::Relaxed);
    }
    if r == 0 || EXPLICIT.load(Ordering::Relaxed) { return r; }
    r.max(measured() / 10 * 9)
}

/// A fixed rate (0 = none); `u64::MAX` goes back to the adaptive default.
pub fn set_rate(bytes_per_sec: u64) {
    EXPLICIT.store(bytes_per_sec != u64::MAX, Ordering::Relaxed);
    RATE.store(bytes_per_sec, Ordering::Relaxed);
}

/// A key was typed in a terminal (called by the terminal input path).
pub fn note_typing() {
    LAST_KEY_MS.store(crate::now_ms(), Ordering::Relaxed);
}

fn typing_recently() -> bool {
    let last = LAST_KEY_MS.load(Ordering::Relaxed);
    last != 0 && crate::now_ms() - last < QUIET.as_millis() as i64
}

/// How long `n` bytes must wait in the bucket now (and takes them).
fn take(n: usize, rate: u64, now: Instant) -> Duration {
    let mut g = BUCKET.lock().unwrap();
    let (mut tokens, last) = g.unwrap_or((BURST, now));
    tokens = (tokens + now.duration_since(last).as_secs_f64() * rate as f64).min(BURST);
    tokens -= n as f64;
    *g = Some((tokens, now));
    if tokens >= 0.0 { Duration::ZERO } else { Duration::from_secs_f64(-tokens / rate as f64) }
}

/// Waits before sync moves `n` file bytes.
pub async fn acquire(n: usize) {
    let start = Instant::now();
    while typing_recently() && start.elapsed() < MAX_TYPING_WAIT {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let r = rate();
    if r == 0 || n == 0 {
        return;
    }
    let wait = take(n, r, Instant::now());
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_paces_to_the_rate() {
        *BUCKET.lock().unwrap() = None;
        let t0 = Instant::now();
        assert_eq!(take(100 * 1024, 1024 * 1024, t0), Duration::ZERO, "burst allowance");
        // 1 MB at 1 MB/s after the burst: about (1 MB + 100 KB - 256 KB) / rate.
        let w = take(1024 * 1024, 1024 * 1024, t0);
        assert!(w > Duration::from_millis(800) && w < Duration::from_millis(900), "{w:?}");
        // Time passing refills.
        let w2 = take(1, 1024 * 1024, t0 + Duration::from_secs(5));
        assert_eq!(w2, Duration::ZERO);
    }

    #[test]
    fn default_cap_is_adaptive_and_never_below_10_mb() {
        set_rate(u64::MAX);
        MEASURED.store(0, Ordering::Relaxed);
        if std::env::var_os("OPENWISES_SYNC_KBPS").is_some() { return; }
        assert!(rate() >= 10 * 1024 * 1024, "{}", rate());
        // A fast link raises the cap to about the measured bandwidth.
        for _ in 0..8 { note_throughput(4 * 1024 * 1024, Duration::from_millis(100)); }
        assert!(rate() >= 30 * 1024 * 1024, "{}", rate());
        MEASURED.store(0, Ordering::Relaxed);
    }

    #[tokio::test]
    async fn typing_pauses_sync_briefly() {
        set_rate(0);
        note_typing();
        let t = Instant::now();
        acquire(10).await;
        let e = t.elapsed();
        assert!(e >= Duration::from_millis(350) && e < Duration::from_millis(1500), "{e:?}");
        set_rate(u64::MAX);
    }
}
