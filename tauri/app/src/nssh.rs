//! Built-in SSH client (russh). Desktop talks SSH itself: no ssh.exe, no ConPTY
//! on Windows. The server key must match the app's own known_hosts entry (the
//! same pinned entry the system ssh used); keys are the app's ed25519 key file.
//! Default on every platform since 0.3.18 (Windows since 0.3.11: ssh.exe as a child
//! proved unreliable; on macOS/Linux the system ssh cost ~8 s per new tab).
//! `OPENWISES_SSH=native|system` overrides. When the built-in client fails to
//! connect twice but the system ssh can, the app switches for the run.
//!
//! Two forms:
//!   - in process: `connect` + `exec` / `pty` (terminals, one-shot commands);
//!   - `openwises-desktop --native-ssh <ssh-style args>`: an `ssh -T` stand-in
//!     for code that drives a child process over stdio (folder sync, helpers).

use ow_core::ssh::{AppKnownHosts, Endpoint};
use russh::keys::{decode_secret_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{client, ChannelMsg, Disconnect};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where and as whom to connect; `known_name` is the known_hosts entry
/// (`host` or `[host]:port`, the real node name even through the local tunnel).
#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_file: PathBuf,
    pub known_hosts: PathBuf,
    pub known_name: String,
}

impl Target {
    pub fn from_endpoint(ep: &Endpoint, key_file: &Path, known_hosts: &Path) -> Self {
        let (host, port) = if ep.proxy_port != 0 { ("127.0.0.1".to_string(), ep.proxy_port) } else { (ep.host.clone(), ep.port) };
        Target { host, port, user: ep.user.clone(), key_file: key_file.to_path_buf(), known_hosts: known_hosts.to_path_buf(), known_name: ep.known_host_name() }
    }
}

pub fn enabled() -> bool {
    match std::env::var("OPENWISES_SSH").as_deref() {
        Ok("system") => false,
        Ok("native") => true,
        // 0.3.18: the built-in client on every platform (tested path; the system ssh path cost
        // ~8 s per new tab on Linux/Mac). OPENWISES_SSH=system opts out.
        // Unit tests keep the old per-platform default: the sshd end-to-end tests drive the
        // system ssh on purpose (the built-in client has its own tests).
        _ => !cfg!(test) || cfg!(windows),
    }
}

pub struct Pinned {
    allowed: Vec<String>,
    seen: Arc<Mutex<Option<String>>>,
    /// 0.3.25 first connection: no stored key yet, the centre's SHA256 pins decide.
    pins: Vec<ow_core::api::HostKey>,
    accepted: Arc<Mutex<Option<ow_core::ssh::PublicKey>>>,
}

/// Centre pins for a known_hosts name that has no stored key yet (0.3.25: the first connect skips
/// the separate host-key read). Keyed by known_hosts file + name; cleared once a key is stored.
static FIRST_PINS: Mutex<Vec<(String, Vec<ow_core::api::HostKey>)>> = Mutex::new(Vec::new());
fn pins_key(file: &Path, name: &str) -> String { format!("{}|{name}", file.display()) }
pub fn set_first_pins(file: &Path, name: &str, pins: Vec<ow_core::api::HostKey>) {
    let k = pins_key(file, name);
    let mut g = FIRST_PINS.lock().unwrap();
    g.retain(|(x, _)| *x != k);
    g.push((k, pins));
}
fn first_pins(file: &Path, name: &str) -> Vec<ow_core::api::HostKey> {
    let k = pins_key(file, name);
    FIRST_PINS.lock().unwrap().iter().find(|(x, _)| *x == k).map(|(_, p)| p.clone()).unwrap_or_default()
}

impl client::Handler for Pinned {
    type Error = russh::Error;
    async fn check_server_key(&mut self, k: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = k else { return Ok(false) };
        let line = key.to_openssh().unwrap_or_default();
        let blob = line.split_whitespace().nth(1).unwrap_or("").to_string();
        *self.seen.lock().unwrap() = Some(line.split_whitespace().next().unwrap_or("").to_string());
        if !blob.is_empty() && self.allowed.iter().any(|a| *a == blob) { return Ok(true); }
        // Trusted only on a centre pin match (the same rule as the host-key read).
        if let (false, Some(k)) = (self.pins.is_empty(), ow_core::ssh::parse_key_line(&line)) {
            if let ow_core::ssh::PinDecision::Trusted(ok) = ow_core::ssh::pin_decision(std::slice::from_ref(&k), &self.pins) {
                *self.accepted.lock().unwrap() = ok.into_iter().next();
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// 0.3.31 本机操作: a connection to a conversation's forwarded socket on the node.
    async fn server_channel_open_forwarded_streamlocal(&mut self, channel: russh::Channel<client::Msg>, socket_path: &str, reply: client::ChannelOpenHandle, _session: &mut client::Session) -> Result<(), Self::Error> {
        if crate::desk::is_ours(socket_path) { reply.accept().await; crate::desk::forwarded(channel, socket_path); } else { reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await; }
        Ok(())
    }
}

pub type Session = client::Handle<Pinned>;

#[derive(Debug)]
pub struct Error {
    /// connect | hostkey | auth | key | channel | timeout
    pub step: &'static str,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "native ssh {}: {}", self.step, self.message) }
}

fn err(step: &'static str, e: impl std::fmt::Display) -> Error { Error { step, message: e.to_string() } }

fn config() -> Arc<client::Config> {
    Arc::new(client::Config {
        inactivity_timeout: None,
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        ..Default::default()
    })
}

/// Connects, checks the pinned server key and logs in with the key file.
pub async fn connect(t: &Target, timeout: Duration) -> Result<Session, Error> {
    connect_timed(t, timeout).await.map(|(s, _)| s)
}

/// Set-up time of one SSH connection, for the `perf` diagnostics (milliseconds).
/// Through the node channel `tcp_ms` is the local listener only; the centre
/// link and WebSocket times are in the tunnel's own record and fall into kex.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timing {
    pub tcp_ms: u64,
    pub kex_ms: u64,
    pub auth_ms: u64,
    /// The session came from the pool (no TCP, key exchange or login).
    pub reused: bool,
}

/// `connect` with the time of each step.
pub async fn connect_timed(t: &Target, timeout: Duration) -> Result<(Session, Timing), Error> {
    let allowed: Vec<String> = AppKnownHosts { file: t.known_hosts.clone() }.keys_for(&t.known_name).unwrap_or_default().into_iter().map(|k| k.blob).collect();
    let pins = if allowed.is_empty() { first_pins(&t.known_hosts, &t.known_name) } else { Vec::new() };
    if allowed.is_empty() && pins.is_empty() { return Err(err("hostkey", format!("no pinned key for {}", t.known_name))); }
    let accepted = Arc::new(Mutex::new(None));
    let pem = std::fs::read_to_string(&t.key_file).map_err(|e| err("key", e))?;
    let key = decode_secret_key(&pem, None).map_err(|e| err("key", e))?;
    let seen = Arc::new(Mutex::new(None));
    let work = async {
        let ms = |i: std::time::Instant| i.elapsed().as_millis() as u64;
        let t0 = std::time::Instant::now();
        let stream = tokio::net::TcpStream::connect((t.host.as_str(), t.port)).await.map_err(|e| err("connect", e))?;
        let _ = stream.set_nodelay(true);
        let tcp_ms = ms(t0);
        let t1 = std::time::Instant::now();
        let mut s = client::connect_stream(config(), stream, Pinned { allowed, seen: seen.clone(), pins, accepted: accepted.clone() }).await
            .map_err(|e| if seen.lock().unwrap().is_some() { err("hostkey", format!("server key does not match the pinned key ({e})")) } else { err("connect", e) })?;
        let kex_ms = ms(t1);
        let t2 = std::time::Instant::now();
        let r = s.authenticate_publickey(t.user.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), None)).await.map_err(|e| err("auth", e))?;
        if !r.success() { return Err(err("auth", "Permission denied (publickey)")); }
        // A pin-matched first key is stored only after a successful login.
        if let Some(k) = accepted.lock().unwrap().take() {
            let _ = AppKnownHosts { file: t.known_hosts.clone() }.add(&t.known_name, &[k]);
            let key = pins_key(&t.known_hosts, &t.known_name);
            FIRST_PINS.lock().unwrap().retain(|(x, _)| *x != key);
        }
        Ok((s, Timing { tcp_ms, kex_ms, auth_ms: ms(t2), reused: false }))
    };
    tokio::time::timeout(timeout, work).await.map_err(|_| err("timeout", format!("no answer within {} s", timeout.as_secs())))?
}

pub struct Output {
    pub code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs one command (no PTY) with optional stdin; output is capped at `max` bytes.
pub async fn exec(s: &Session, command: &str, stdin: Option<&[u8]>, max: usize) -> Result<Output, Error> {
    let ch = s.channel_open_session().await.map_err(|e| err("channel", e))?;
    exec_on(ch, command, stdin, max).await
}

/// Opens a session channel, giving up after `wait` (a pooled connection that
/// went silent). Nothing has been sent to the remote shell at this point, so a
/// caller may retry on a new connection without running anything twice.
pub async fn open_channel(s: &Session, wait: Duration) -> Result<russh::Channel<client::Msg>, Error> {
    match tokio::time::timeout(wait, s.channel_open_session()).await {
        Ok(r) => r.map_err(|e| err("channel", e)),
        Err(_) => Err(err("timeout", "no channel")),
    }
}

/// Runs one command on an opened channel (see `exec`).
pub async fn exec_on(mut ch: russh::Channel<client::Msg>, command: &str, stdin: Option<&[u8]>, max: usize) -> Result<Output, Error> {
    ch.exec(true, command).await.map_err(|e| err("channel", e))?;
    if let Some(data) = stdin { ch.data(data).await.map_err(|e| err("channel", e))?; }
    ch.eof().await.map_err(|e| err("channel", e))?;
    let (mut out, mut errb, mut code) = (Vec::new(), Vec::new(), None);
    while let Some(m) = ch.wait().await {
        match m {
            ChannelMsg::Data { data } => if out.len() < max { out.extend_from_slice(&data[..data.len().min(max - out.len())]); },
            ChannelMsg::ExtendedData { data, .. } => if errb.len() < 65536 { errb.extend_from_slice(&data[..data.len().min(65536 - errb.len())]); },
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            _ => {}
        }
    }
    Ok(Output { code, stdout: out, stderr: errb })
}

pub async fn close(s: Session) { let _ = s.disconnect(Disconnect::ByApplication, "", "en").await; }

// ------------------------------------------------------------------ PTY
pub enum PtyIn { Data(Vec<u8>), Resize(u16, u16), Close }

/// Opens a PTY channel running `command` on a (possibly shared) session.
pub async fn pty_open(s: &Session, command: &str, cols: u16, rows: u16) -> Result<russh::Channel<client::Msg>, Error> {
    let ch = s.channel_open_session().await.map_err(|e| err("channel", e))?;
    pty_start(ch, command, cols, rows).await
}

/// Requests the PTY and starts `command` on an opened channel.
pub async fn pty_start(ch: russh::Channel<client::Msg>, command: &str, cols: u16, rows: u16) -> Result<russh::Channel<client::Msg>, Error> {
    ch.request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await.map_err(|e| err("channel", e))?;
    let _ = ch.set_env(false, "COLORTERM", "truecolor").await;
    ch.exec(true, command).await.map_err(|e| err("channel", e))?;
    Ok(ch)
}

/// Runs an opened PTY channel; returns a sender for input/resizes. `on_data`
/// gets output; `on_exit` gets the exit code once. The input queue belongs to
/// this one channel: nothing typed here is ever sent on another connection.
pub fn pty_run(s: Shared, mut ch: russh::Channel<client::Msg>,
    on_data: impl Fn(&[u8]) -> bool + Send + 'static, on_exit: impl FnOnce(Option<u32>) + Send + 'static) -> tokio::sync::mpsc::UnboundedSender<PtyIn> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PtyIn>();
    tokio::spawn(async move {
        let _keep = s; // the connection lives at least as long as the tab
        let mut code = None;
        loop {
            tokio::select! {
                m = ch.wait() => match m {
                    Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => { if !on_data(&data) { break; } }
                    Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status),
                    Some(ChannelMsg::Eof) => {}
                    Some(_) => {}
                    None => break,
                },
                i = rx.recv() => match i {
                    Some(PtyIn::Data(d)) => { if ch.data(&d[..]).await.is_err() { break; } }
                    Some(PtyIn::Resize(c, r)) => { let _ = ch.window_change(c as u32, r as u32, 0, 0).await; }
                    Some(PtyIn::Close) | None => { let _ = ch.close().await; break; }
                },
            }
        }
        on_exit(code);
    });
    tx
}

/// Opens a PTY channel running `command` on its own connection.
pub async fn pty(s: Session, command: &str, cols: u16, rows: u16,
    on_data: impl Fn(&[u8]) -> bool + Send + 'static, on_exit: impl FnOnce(Option<u32>) + Send + 'static) -> Result<tokio::sync::mpsc::UnboundedSender<PtyIn>, Error> {
    pty_shared(Arc::new(s), command, cols, rows, on_data, on_exit).await
}

/// Opens a PTY channel running `command`; returns a sender for input/resizes.
pub async fn pty_shared(s: Shared, command: &str, cols: u16, rows: u16,
    on_data: impl Fn(&[u8]) -> bool + Send + 'static, on_exit: impl FnOnce(Option<u32>) + Send + 'static) -> Result<tokio::sync::mpsc::UnboundedSender<PtyIn>, Error> {
    let ch = pty_open(&s, command, cols, rows).await?;
    Ok(pty_run(s, ch, on_data, on_exit))
}

// ------------------------------------------------------------------ session pool
/// One authenticated connection per subscription and connection epoch, shared
/// by that seat's tabs and one-shot commands (Windows / built-in client).
/// Never shared across seats, nodes or epochs; evicted on disconnect, sign-out,
/// a new connection, a dead connection and after `POOL_IDLE` without channels.
/// `OPENWISES_SSH_REUSE=0` turns it off (one connection per tab, as before).
pub type Shared = Arc<Session>;

pub const POOL_IDLE: Duration = Duration::from_secs(600);
/// A pooled connection that cannot open a channel in this time is replaced.
pub const POOL_CHANNEL_WAIT: Duration = Duration::from_secs(4);

pub fn reuse_enabled() -> bool {
    std::env::var("OPENWISES_SSH_REUSE").map(|v| v != "0").unwrap_or(true)
}

#[derive(Default)]
struct Slot {
    epoch: String,
    target: String,
    session: Option<Shared>,
    idle_since: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct Pool {
    map: Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<Slot>>>>,
    reaper: std::sync::atomic::AtomicBool,
}

fn target_key(t: &Target) -> String {
    format!("{}@{}:{}|{}|{}|{}", t.user, t.host, t.port, t.known_name, t.key_file.display(), t.known_hosts.display())
}

fn close_later(s: Shared) {
    tauri::async_runtime::spawn(async move { let _ = s.disconnect(Disconnect::ByApplication, "", "en").await; });
}

impl Pool {
    /// 0.3.37: "ready" (an authenticated connection is open), "connecting" (being set up) or "none".
    pub fn state(&self, sub: &str) -> &'static str {
        let Some(slot) = self.map.lock().unwrap().get(sub).cloned() else { return "none" };
        let st = match slot.try_lock() {
            Err(_) => "connecting",
            Ok(g) => if g.session.as_ref().is_some_and(|s| !s.is_closed()) { "ready" } else { "none" },
        };
        st
    }
    /// The live connection for (`sub`, `epoch`, `t`), or a new one. A new one is
    /// stored only after the pinned host key and the key login succeeded, and
    /// only if the slot was not evicted meanwhile.
    pub async fn get(self: &Arc<Self>, sub: &str, epoch: &str, t: &Target, timeout: Duration) -> Result<(Shared, Timing), Error> {
        if epoch.is_empty() { return Err(err("channel", "not connected")); }
        let slot = self.map.lock().unwrap().entry(sub.to_string()).or_default().clone();
        let mut g = slot.lock().await;
        let key = target_key(t);
        // Evicted while waiting for the lock: never hand out its connection.
        if !self.map.lock().unwrap().get(sub).is_some_and(|c| Arc::ptr_eq(c, &slot)) {
            if let Some(old) = g.session.take() { close_later(old); }
            return Err(err("channel", "connection closed"));
        }
        if let Some(s) = g.session.clone() {
            if g.epoch == epoch && g.target == key && !s.is_closed() {
                g.idle_since = None;
                return Ok((s, Timing { reused: true, ..Default::default() }));
            }
        }
        if let Some(old) = g.session.take() { close_later(old); }
        let (s, timing) = connect_timed(t, timeout).await?;
        let s: Shared = Arc::new(s);
        let current = self.map.lock().unwrap().get(sub).is_some_and(|c| Arc::ptr_eq(c, &slot));
        if !current {
            close_later(s);
            return Err(err("channel", "connection closed while connecting"));
        }
        *g = Slot { epoch: epoch.to_string(), target: key, session: Some(s.clone()), idle_since: None };
        drop(g);
        self.start_reaper();
        Ok((s, timing))
    }

    /// Drops and closes the connection of `sub` (open tabs on it end too).
    pub fn evict(&self, sub: &str) {
        let slot = self.map.lock().unwrap().remove(sub);
        if let Some(slot) = slot { Self::close_slot(slot); }
    }

    pub fn evict_all(&self) {
        let all: Vec<_> = self.map.lock().unwrap().drain().map(|(_, v)| v).collect();
        for slot in all { Self::close_slot(slot); }
    }

    fn close_slot(slot: Arc<tokio::sync::Mutex<Slot>>) {
        // Closed now when free; otherwise right after the holder (a connect in
        // progress, which also sees the slot is gone and closes its own).
        if let Ok(mut g) = slot.try_lock() {
            if let Some(s) = g.session.take() { close_later(s); }
            return;
        }
        tauri::async_runtime::spawn(async move {
            if let Some(s) = slot.lock().await.session.take() { let _ = s.disconnect(Disconnect::ByApplication, "", "en").await; }
        });
    }

    /// Whether `sub` has a live pooled connection (tests, diagnostics).
    pub fn has(&self, sub: &str) -> bool {
        let slot = self.map.lock().unwrap().get(sub).cloned();
        slot.is_some_and(|s| s.try_lock().is_ok_and(|g| g.session.as_ref().is_some_and(|x| !x.is_closed())))
    }

    /// Closes connections that died or had no channel for `POOL_IDLE`.
    fn reap(&self, idle: Duration) {
        let slots: Vec<(String, Arc<tokio::sync::Mutex<Slot>>)> = self.map.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (sub, slot) in slots {
            let Ok(mut g) = slot.try_lock() else { continue };
            let Some(s) = g.session.as_ref() else { continue };
            let dead = s.is_closed();
            // Only the pool holds it: no tab or command is using it.
            let unused = Arc::strong_count(s) == 1;
            if !unused { g.idle_since = None; }
            let since = if unused { *g.idle_since.get_or_insert_with(std::time::Instant::now) } else { std::time::Instant::now() };
            if dead || (unused && since.elapsed() >= idle) {
                if let Some(s) = g.session.take() { close_later(s); }
                drop(g);
                let mut m = self.map.lock().unwrap();
                if m.get(&sub).is_some_and(|c| Arc::ptr_eq(c, &slot)) { m.remove(&sub); }
            }
        }
    }

    fn start_reaper(self: &Arc<Self>) {
        if self.reaper.swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
        let weak = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let Some(p) = weak.upgrade() else { break };
                p.reap(POOL_IDLE);
            }
        });
    }
}

// ------------------------------------------------------------------ `--native-ssh` (ssh -T stand-in)
/// The parts of an OpenSSH command line the app itself builds (ow-core ssh_args).
#[derive(Debug, Default, PartialEq)]
pub struct Cli {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key: PathBuf,
    pub known_hosts: PathBuf,
    pub alias: Option<String>,
    pub command: String,
    /// -L 127.0.0.1:<port>:<host>:<port>
    pub local: Vec<(u16, String, u16)>,
    /// -D 127.0.0.1:<port> (SOCKS5 CONNECT)
    pub socks: Vec<u16>,
    /// -N: no remote command (forwards only)
    pub no_command: bool,
}

fn bind_port(spec: &str) -> Option<u16> {
    let p = spec.strip_prefix("127.0.0.1:").or_else(|| spec.strip_prefix("localhost:")).unwrap_or(spec);
    p.parse().ok()
}

pub fn parse_cli(args: &[String]) -> Option<Cli> {
    let mut c = Cli { port: 22, ..Default::default() };
    let mut i = 0;
    let mut rest: Vec<String> = Vec::new();
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-T" | "-tt" | "-t" | "-n" | "-q" | "-v" => {}
            "-N" => c.no_command = true,
            "-L" => {
                let v = args.get(i + 1)?; i += 1;
                let parts: Vec<&str> = v.rsplitn(3, ':').collect(); // port, host, bind
                let (tport, thost, bind) = (parts.first()?.parse().ok()?, parts.get(1)?.to_string(), parts.get(2)?);
                c.local.push((bind_port(bind)?, thost, tport));
            }
            "-D" => { let v = args.get(i + 1)?; i += 1; c.socks.push(bind_port(v)?); }
            "-o" | "-i" | "-p" | "-l" | "-F" | "-E" => {
                let v = args.get(i + 1)?.clone();
                i += 1;
                match a {
                    "-i" => c.key = PathBuf::from(v),
                    "-p" => c.port = v.parse().ok()?,
                    "-l" => c.user = v,
                    "-o" => {
                        let (k, val) = v.split_once('=')?;
                        let val = val.trim().trim_matches('"').to_string();
                        match k.trim().to_ascii_lowercase().as_str() {
                            "userknownhostsfile" => c.known_hosts = PathBuf::from(val),
                            "port" => c.port = val.parse().ok()?,
                            "user" => c.user = val,
                            "identityfile" => c.key = PathBuf::from(val),
                            "hostkeyalias" => c.alias = Some(val),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            "--" => { rest.extend(args[i + 1..].iter().cloned()); break; }
            _ if a.starts_with('-') => return None,
            _ => { rest.extend(args[i..].iter().cloned()); break; }
        }
        i += 1;
    }
    let mut it = rest.into_iter();
    let host = it.next()?;
    let (user, host) = match host.split_once('@') { Some((u, h)) => (Some(u.to_string()), h.to_string()), None => (None, host) };
    if let Some(u) = user { c.user = u; }
    c.host = host;
    c.command = it.collect::<Vec<_>>().join(" ");
    (!c.host.is_empty() && !c.user.is_empty()).then_some(c)
}

/// `openwises-desktop --native-ssh …`: stdin -> remote, remote -> stdout/stderr,
/// exit code of the remote command (255 for a connection failure, like ssh).
pub fn cli_main(args: &[String]) -> i32 {
    let Some(c) = parse_cli(args) else { eprintln!("native ssh: unsupported arguments"); return 255 };
    let known_name = c.alias.clone().unwrap_or_else(|| ow_core::ssh::known_host_name(&c.host, c.port));
    let t = Target { host: c.host.clone(), port: c.port, user: c.user.clone(), key_file: c.key.clone(), known_hosts: c.known_hosts.clone(), known_name };
    let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() { Ok(r) => r, Err(_) => return 255 };
    rt.block_on(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let s = match connect(&t, Duration::from_secs(20)).await { Ok(s) => s, Err(e) => { eprintln!("{e}"); return 255 } };
        if c.no_command {
            return forward(Arc::new(s), &c.local, &c.socks).await;
        }
        let ch = match s.channel_open_session().await { Ok(c) => c, Err(e) => { eprintln!("native ssh channel: {e}"); return 255 } };
        if ch.exec(true, c.command.as_str()).await.is_err() { return 255; }
        let (mut rd, wr) = ch.split();
        let pump = tokio::spawn(async move {
            let mut stdin = tokio::io::stdin();
            let mut buf = vec![0u8; 32768];
            loop {
                match stdin.read(&mut buf).await {
                    Ok(0) | Err(_) => { let _ = wr.eof().await; break; }
                    Ok(n) => { if wr.data(&buf[..n]).await.is_err() { break; } }
                }
            }
        });
        let (mut out, mut errout) = (tokio::io::stdout(), tokio::io::stderr());
        let mut code = 255;
        while let Some(m) = rd.wait().await {
            match m {
                ChannelMsg::Data { data } => { if out.write_all(&data).await.is_err() { break; } let _ = out.flush().await; }
                ChannelMsg::ExtendedData { data, .. } => { let _ = errout.write_all(&data).await; let _ = errout.flush().await; }
                ChannelMsg::ExitStatus { exit_status } => code = exit_status as i32,
                _ => {}
            }
        }
        pump.abort();
        close(s).await;
        code
    })
}

/// -L / -D: serve the local ports until the connection ends (the parent kills us).
async fn forward(s: Arc<Session>, local: &[(u16, String, u16)], socks: &[u16]) -> i32 {
    use tokio::net::TcpListener;
    let mut tasks = Vec::new();
    for (lp, host, port) in local.iter().cloned() {
        let Ok(l) = TcpListener::bind(("127.0.0.1", lp)).await else { eprintln!("native ssh: cannot listen on {lp}"); return 255 };
        let s = s.clone();
        tasks.push(tokio::spawn(async move {
            while let Ok((mut tcp, _)) = l.accept().await {
                let (s, host) = (s.clone(), host.clone());
                tokio::spawn(async move {
                    if let Ok(ch) = s.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", lp as u32).await {
                        let mut st = ch.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut st).await;
                    }
                });
            }
        }));
    }
    for lp in socks.iter().copied() {
        let Ok(l) = TcpListener::bind(("127.0.0.1", lp)).await else { eprintln!("native ssh: cannot listen on {lp}"); return 255 };
        let s = s.clone();
        tasks.push(tokio::spawn(async move {
            while let Ok((tcp, _)) = l.accept().await {
                let s = s.clone();
                tokio::spawn(async move { let _ = socks5(s, tcp, lp).await; });
            }
        }));
    }
    while !s.is_closed() { tokio::time::sleep(Duration::from_millis(500)).await; }
    for t in tasks { t.abort(); }
    255
}

/// Minimal SOCKS5 (no auth, CONNECT only) onto direct-tcpip channels.
async fn socks5(s: Arc<Session>, mut tcp: tokio::net::TcpStream, lp: u16) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut h = [0u8; 2];
    tcp.read_exact(&mut h).await?;
    let mut m = vec![0u8; h[1] as usize];
    tcp.read_exact(&mut m).await?;
    tcp.write_all(&[5, 0]).await?;
    let mut r = [0u8; 4];
    tcp.read_exact(&mut r).await?;
    if r[0] != 5 || r[1] != 1 { tcp.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?; return Ok(()); }
    let host = match r[3] {
        1 => { let mut a = [0u8; 4]; tcp.read_exact(&mut a).await?; std::net::Ipv4Addr::from(a).to_string() }
        3 => { let mut n = [0u8; 1]; tcp.read_exact(&mut n).await?; let mut d = vec![0u8; n[0] as usize]; tcp.read_exact(&mut d).await?; String::from_utf8_lossy(&d).to_string() }
        4 => { let mut a = [0u8; 16]; tcp.read_exact(&mut a).await?; std::net::Ipv6Addr::from(a).to_string() }
        _ => return Ok(()),
    };
    let mut p = [0u8; 2];
    tcp.read_exact(&mut p).await?;
    let port = u16::from_be_bytes(p);
    match s.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", lp as u32).await {
        Ok(ch) => {
            tcp.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await?;
            let mut st = ch.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut st).await;
        }
        Err(_) => { tcp.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?; }
    }
    Ok(())
}

// ------------------------------------------------------------------ choosing the ssh program
static SYSTEM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After the built-in client could not connect but the system ssh could, use the
/// system ssh for the rest of this run (logged by the caller).
pub fn prefer_system(on: bool) { SYSTEM.store(on, std::sync::atomic::Ordering::SeqCst); }
pub fn using_native() -> bool { enabled() && !SYSTEM.load(std::sync::atomic::Ordering::SeqCst) }

/// The program (and leading arguments) that takes OpenSSH-style arguments:
/// this app with `--native-ssh`, or the system ssh.
pub fn ssh_cmd() -> Option<(PathBuf, Vec<String>)> {
    if using_native() {
        if let Ok(exe) = std::env::current_exe() { return Some((exe, vec!["--native-ssh".into()])); }
    }
    ow_core::ssh::find_tool("ssh").map(|p| (p, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_the_app_ssh_command_line() {
        let a: Vec<String> = ["-T", "-o", "BatchMode=yes", "-o", "UserKnownHostsFile=\"C:\\Users\\me\\kh\"", "-o", "HostKeyAlias=[n.example]:2222", "-o", "ControlPath=\"/tmp/x\"",
            "-i", "C:\\k\\id", "-p", "40123", "-l", "ow", "--", "127.0.0.1", "cd -- '/home/ow/workspace' && exec python3 -c x"].iter().map(|s| s.to_string()).collect();
        let c = parse_cli(&a).unwrap();
        assert_eq!((c.host.as_str(), c.port, c.user.as_str()), ("127.0.0.1", 40123, "ow"));
        assert_eq!(c.known_hosts, PathBuf::from("C:\\Users\\me\\kh"));
        assert_eq!(c.alias.as_deref(), Some("[n.example]:2222"));
        assert_eq!(c.command, "cd -- '/home/ow/workspace' && exec python3 -c x");
        assert!(parse_cli(&["-X".to_string(), "h".to_string()]).is_none(), "unknown options are refused, never ignored silently");
        let f: Vec<String> = ["-N", "-T", "-o", "ExitOnForwardFailure=yes", "-L", "127.0.0.1:41000:10.0.0.5:8080", "-p", "22", "-l", "ow", "--", "n.example"].iter().map(|s| s.to_string()).collect();
        let c = parse_cli(&f).unwrap();
        assert!(c.no_command && c.local == vec![(41000, "10.0.0.5".to_string(), 8080)] && c.host == "n.example");
        let d: Vec<String> = ["-N", "-D", "127.0.0.1:41001", "-l", "ow", "--", "h"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse_cli(&d).unwrap().socks, vec![41001]);
        let c = parse_cli(&["ow@h".to_string(), "echo".to_string(), "hi".to_string()]).unwrap();
        assert_eq!((c.user.as_str(), c.host.as_str(), c.command.as_str()), ("ow", "h", "echo hi"));
    }
}

/// Session pool against a throwaway sshd on 127.0.0.1 (skipped without
/// /usr/sbin/sshd or root, as the other sshd end-to-end tests).
#[cfg(all(test, unix))]
mod pool_e2e {
    use super::*;
    use std::process::Command;

    fn keygen(path: &Path) {
        assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(path).status().unwrap().success());
    }

    async fn collect(rx: Arc<Mutex<Vec<u8>>>, want: &str, wait: Duration) -> String {
        let t = std::time::Instant::now();
        loop {
            let s = String::from_utf8_lossy(&rx.lock().unwrap()).into_owned();
            if s.contains(want) || t.elapsed() > wait { return s; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pool_reuses_per_seat_and_epoch_and_never_replays() {
        let sshd = Path::new("/usr/sbin/sshd");
        let is_root = Command::new("id").arg("-u").output().map(|o| o.stdout.starts_with(b"0")).unwrap_or(false);
        if !sshd.exists() || !is_root {
            eprintln!("pool e2e skipped (needs /usr/sbin/sshd and root)");
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        for k in ["host", "client", "stranger"] { keygen(&dir.join(k)); }
        std::fs::copy(dir.join("client.pub"), dir.join("authorized_keys")).unwrap();
        let port: u16 = 31000 + (std::process::id() % 9000) as u16;
        std::fs::create_dir_all("/run/sshd").ok();
        std::fs::write(dir.join("sshd_config"), format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitRootLogin prohibit-password\nPidFile {}\nLogLevel ERROR\n",
            dir.join("host").display(), dir.join("authorized_keys").display(), dir.join("pid").display())).unwrap();
        let mut daemon = Command::new(sshd).args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let kh = dir.join("known_hosts");
        let hk = ow_core::ssh::parse_key_line(&std::fs::read_to_string(dir.join("host.pub")).unwrap()).unwrap();
        let name = ow_core::ssh::known_host_name("127.0.0.1", port);
        AppKnownHosts::new(kh.clone()).add(&name, &[hk]).unwrap();
        let target = |key: &str| Target { host: "127.0.0.1".into(), port, user: "root".into(), key_file: dir.join(key), known_hosts: kh.clone(), known_name: name.clone() };
        let pool = Arc::new(Pool::default());
        let w = Duration::from_secs(15);

        // 0.3.25 first connect, no stored key: a wrong centre pin is refused and stores nothing;
        // the right pin logs in and stores the server key for later connections.
        let kh2 = dir.join("known_hosts_first");
        let first = |key: &str| Target { known_hosts: kh2.clone(), ..target(key) };
        let hfp = ow_core::ssh::parse_key_line(&std::fs::read_to_string(dir.join("host.pub")).unwrap()).unwrap().fingerprint;
        assert_eq!(connect(&first("client"), w).await.err().expect("no pins").step, "hostkey");
        set_first_pins(&kh2, &name, vec![ow_core::api::HostKey { key_type: "ssh-ed25519".into(), sha256: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into() }]);
        let e = connect(&first("client"), w).await.err().expect("wrong pin refused");
        assert_eq!(e.step, "hostkey", "{e}");
        assert!(AppKnownHosts::new(kh2.clone()).keys_for(&name).unwrap_or_default().is_empty());
        set_first_pins(&kh2, &name, vec![ow_core::api::HostKey { key_type: "ssh-ed25519".into(), sha256: hfp.clone() }]);
        // A refused login stores nothing either.
        assert_eq!(connect(&first("stranger"), w).await.err().expect("auth").step, "auth");
        assert!(AppKnownHosts::new(kh2.clone()).keys_for(&name).unwrap_or_default().is_empty());
        let s0 = connect(&first("client"), w).await.expect("pinned first login");
        drop(s0);
        assert_eq!(AppKnownHosts::new(kh2.clone()).keys_for(&name).unwrap().len(), 1, "server key stored after the login");
        assert!(connect(&first("client"), w).await.is_ok(), "later logins use the stored key");

        // No login, no connection: a key the server does not accept never enters the pool.
        let e = pool.get("sco_a", "e1", &target("stranger"), w).await.err().expect("refused");
        assert_eq!(e.step, "auth");
        assert!(!pool.has("sco_a"));
        // Not connected (no epoch): refused before any network use.
        assert!(pool.get("sco_a", "", &target("client"), w).await.is_err());

        // Same seat and epoch: one connection, reused.
        let (s1, t1) = pool.get("sco_a", "e1", &target("client"), w).await.unwrap();
        assert!(!t1.reused);
        let (s1b, t1b) = pool.get("sco_a", "e1", &target("client"), w).await.unwrap();
        assert!(t1b.reused && Arc::ptr_eq(&s1, &s1b));
        // Two commands at once on the shared connection.
        let (a, b) = tokio::join!(exec(&s1, "echo one", None, 1024), exec(&s1b, "echo two", None, 1024));
        assert_eq!(String::from_utf8_lossy(&a.unwrap().stdout).trim(), "one");
        assert_eq!(String::from_utf8_lossy(&b.unwrap().stdout).trim(), "two");
        // Another seat never gets it, even for the same server and key.
        let (s2, t2) = pool.get("sco_b", "e1", &target("client"), w).await.unwrap();
        assert!(!t2.reused && !Arc::ptr_eq(&s1, &s2));
        // A new connection epoch (reconnect) gets a new connection; the old one closes.
        let (s3, t3) = pool.get("sco_a", "e2", &target("client"), w).await.unwrap();
        assert!(!t3.reused && !Arc::ptr_eq(&s1, &s3));
        let t = std::time::Instant::now();
        while !s1.is_closed() && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(50)).await; }
        assert!(s1.is_closed(), "the previous epoch's connection was closed");
        drop((s1, s1b));

        // A dead connection is never handed out.
        let _ = s3.disconnect(Disconnect::ByApplication, "", "en").await;
        let t = std::time::Instant::now();
        while !s3.is_closed() && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(50)).await; }
        let (s4, t4) = pool.get("sco_a", "e2", &target("client"), w).await.unwrap();
        assert!(!t4.reused && !Arc::ptr_eq(&s3, &s4));

        // Typed input belongs to one channel: after the connection is dropped
        // (disconnect / revoke), a new tab on a new connection never sees it.
        let out1 = Arc::new(Mutex::new(Vec::new()));
        let o1 = out1.clone();
        let tx = pty_shared(s4.clone(), "cat", 80, 24, move |d| { o1.lock().unwrap().extend_from_slice(d); true }, |_| {}).await.unwrap();
        tx.send(PtyIn::Data(b"typed-before-drop\n".to_vec())).unwrap();
        assert!(collect(out1, "typed-before-drop", Duration::from_secs(5)).await.contains("typed-before-drop"));
        pool.evict("sco_a");
        let t = std::time::Instant::now();
        while !s4.is_closed() && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(50)).await; }
        assert!(s4.is_closed(), "evict closes the connection and its tabs");
        assert!(!pool.has("sco_a"));
        let _ = tx.send(PtyIn::Data(b"typed-after-drop\n".to_vec()));
        let (s5, t5) = pool.get("sco_a", "e3", &target("client"), w).await.unwrap();
        assert!(!t5.reused);
        let out2 = Arc::new(Mutex::new(Vec::new()));
        let o2 = out2.clone();
        let _tx2 = pty_shared(s5.clone(), "stty -echo; echo ready; cat", 80, 24, move |d| { o2.lock().unwrap().extend_from_slice(d); true }, |_| {}).await.unwrap();
        let seen = collect(out2, "typed-", Duration::from_secs(2)).await;
        assert!(seen.contains("ready") && !seen.contains("typed-"), "nothing replayed: {seen}");

        // Idle reaping: kept while a tab holds it, closed once unused.
        pool.reap(Duration::ZERO);
        assert!(pool.has("sco_a"), "a tab holds the connection");
        drop((_tx2, s5));
        tokio::time::sleep(Duration::from_millis(300)).await; // the tab task ends with its channel
        pool.evict("sco_b");
        drop(s2);
        pool.reap(Duration::ZERO);
        pool.reap(Duration::ZERO);
        // sco_a's tab task still holds its Arc until the channel ends; close it.
        pool.evict_all();
        assert!(!pool.has("sco_a") && !pool.has("sco_b"));
        let _ = daemon.kill();
        let _ = daemon.wait();
    }

    #[test]
    fn off_switch() {
        // Default on; "0" turns reuse off (checked without touching the real env).
        assert!(std::env::var("OPENWISES_SSH_REUSE").map(|v| v != "0").unwrap_or(true) == reuse_enabled());
    }
}

// ------------------------------------------------------------------ terminal holder client (ow-term protocol 1)
// The node keeps the terminal in `ow-term` (docs/term-holder.md in the node
// repo). The channel carries frames; output is numbered by byte offset and
// input frames by sequence, so after a drop the tab re-attaches on a new
// connection, gets exactly the output it missed and nothing typed is applied
// twice. Nodes without `ow-term` keep plain PTY channels (pty_start/pty_run).

/// On by default again in 0.3.24 (cold, warm and close/app-exit runs on a live node pass; no orphans
/// with the close-and-wait exit). `OPENWISES_TERM_HOLDER=0` turns it off.
pub fn holder_enabled() -> bool {
    std::env::var("OPENWISES_TERM_HOLDER").map(|v| v != "0").unwrap_or(true)
}

/// Whether the workspace has `ow-term` protocol 1 (one short command).
pub async fn holder_available(s: &Session) -> bool {
    match tokio::time::timeout(Duration::from_secs(10), exec(s, "command -v ow-term >/dev/null 2>&1 && ow-term --help", None, 4096)).await {
        Ok(Ok(o)) => o.code == Some(0) && String::from_utf8_lossy(&o.stdout).contains("protocol 1"),
        _ => false,
    }
}

/// The remote command of a holder-backed tab (`remote` runs inside the holder).
pub fn holder_command(tab: &str, cols: u16, rows: u16, remote: &str) -> Option<String> {
    if tab.is_empty() || tab.len() > 64 || !tab.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return None;
    }
    Some(format!("exec ow-term attach {tab} --cols {cols} --rows {rows} -- /bin/sh -c {}", ow_core::ssh::shell_quote(remote)))
}

const F_HELLO: u8 = b'H';
const F_DATA: u8 = b'D';
const F_RESIZE: u8 = b'R';
const F_CLOSE: u8 = b'Q';
const F_WELCOME: u8 = b'W';
const F_OUT: u8 = b'O';
const F_EXIT: u8 = b'X';
const MAX_FRAME: usize = 1 << 20;
/// Input frames kept for re-sending after a drop (the holder says on welcome
/// which ones it applied).
const KEEP_INPUT: usize = 128;
/// How long a dropped tab keeps trying to re-attach.
pub const REATTACH_FOR: Duration = Duration::from_secs(120);

pub fn frame(t: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(5 + payload.len());
    v.push(t);
    v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

/// Splits complete frames off the front of `buf`.
pub fn take_frames(buf: &mut Vec<u8>) -> Result<Vec<(u8, Vec<u8>)>, ()> {
    let mut out = Vec::new();
    loop {
        if buf.len() < 5 { return Ok(out); }
        let n = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
        if n > MAX_FRAME { return Err(()); }
        if buf.len() < 5 + n { return Ok(out); }
        let t = buf[0];
        let p = buf[5..5 + n].to_vec();
        buf.drain(..5 + n);
        out.push((t, p));
    }
}

fn u64_at(p: &[u8], i: usize) -> Option<u64> {
    p.get(i..i + 8).map(|b| u64::from_be_bytes(b.try_into().unwrap()))
}

/// Client-side state of one holder tab (pure: easy to test).
#[derive(Default)]
pub struct HolderState {
    pub next_out: u64,
    in_seq: u64,
    pending: std::collections::VecDeque<(u64, Vec<u8>)>,
    pub size: (u16, u16),
}

pub enum HolderEvent { Output(Vec<u8>), Exit(Option<u32>), Redraw }

impl HolderState {
    pub fn hello(&self) -> Vec<u8> { frame(F_HELLO, &self.next_out.to_be_bytes()) }
    /// A keystroke or paste: numbered, kept until a welcome confirms it.
    pub fn input(&mut self, data: &[u8]) -> Vec<u8> {
        self.in_seq += 1;
        let mut p = self.in_seq.to_be_bytes().to_vec();
        p.extend_from_slice(data);
        self.pending.push_back((self.in_seq, data.to_vec()));
        while self.pending.len() > KEEP_INPUT { self.pending.pop_front(); }
        frame(F_DATA, &p)
    }
    pub fn resize(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.size = (cols, rows);
        let mut p = cols.to_be_bytes().to_vec();
        p.extend_from_slice(&rows.to_be_bytes());
        frame(F_RESIZE, &p)
    }
    /// Handles one holder frame; returns what to show and frames to send back.
    pub fn on_frame(&mut self, t: u8, p: &[u8], ev: &mut Vec<HolderEvent>, send: &mut Vec<Vec<u8>>) {
        match t {
            F_WELCOME => {
                let (Some(start), Some(applied)) = (u64_at(p, 0), u64_at(p, 8)) else { return };
                let lost = p.get(16).is_some_and(|f| f & 1 == 1);
                self.pending.retain(|(s, _)| *s > applied);
                for (s, d) in &self.pending {
                    let mut q = s.to_be_bytes().to_vec();
                    q.extend_from_slice(d);
                    send.push(frame(F_DATA, &q));
                }
                if lost || start > self.next_out {
                    // Output was lost while away: let the program redraw.
                    self.next_out = start;
                    ev.push(HolderEvent::Redraw);
                }
            }
            F_OUT => {
                let Some(seq) = u64_at(p, 0) else { return };
                let data = &p[8..];
                let end = seq + data.len() as u64;
                if end <= self.next_out { return; } // already shown
                let skip = self.next_out.saturating_sub(seq) as usize;
                self.next_out = end;
                ev.push(HolderEvent::Output(data[skip.min(data.len())..].to_vec()));
            }
            F_EXIT => {
                let code = p.get(0..4).map(|b| i32::from_be_bytes(b.try_into().unwrap()));
                ev.push(HolderEvent::Exit(code.filter(|c| *c >= 0).map(|c| c as u32)));
            }
            _ => {}
        }
    }
}

/// A future that yields a fresh session for re-attaching (pool or new connection).
pub type Reconnect = Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Shared, Error>> + Send>> + Send + Sync>;

/// Starts the attach command on an opened channel (no remote PTY).
pub async fn holder_exec(ch: russh::Channel<client::Msg>, command: &str) -> Result<russh::Channel<client::Msg>, Error> {
    ch.exec(true, command).await.map_err(|e| err("channel", e))?;
    Ok(ch)
}

/// Ends a holder tab: the close frame, end of input, then up to 3 s for the
/// holder to confirm (exit frame or channel close), so the frame is not lost
/// when the connection is dropped right after.
async fn close_holder(ch: &mut russh::Channel<client::Msg>) {
    let _ = ch.data(&frame(F_CLOSE, &[])[..]).await;
    let _ = ch.eof().await;
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(m) = ch.wait().await {
            if matches!(m, ChannelMsg::Close | ChannelMsg::ExitStatus { .. }) { break; }
        }
    }).await;
}

/// Opens a holder channel (no remote PTY: the holder owns it).
pub async fn holder_open(s: &Session, command: &str, wait: Duration) -> Result<russh::Channel<client::Msg>, Error> {
    let ch = open_channel(s, wait).await?;
    ch.exec(true, command).await.map_err(|e| err("channel", e))?;
    Ok(ch)
}

/// Runs a holder tab: input/resizes from the returned sender, output and the
/// exit to the callbacks, `on_state("reconnecting"|"live")` around a drop.
/// After a drop it re-attaches with `reconnect` for up to REATTACH_FOR.
pub fn holder_run(first: (Shared, russh::Channel<client::Msg>), command: String, size: (u16, u16), reconnect: Reconnect,
    on_data: impl Fn(&[u8]) -> bool + Send + 'static, on_state: impl Fn(&'static str) + Send + 'static,
    on_exit: impl FnOnce(Option<u32>) + Send + 'static) -> tokio::sync::mpsc::UnboundedSender<PtyIn> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PtyIn>();
    tokio::spawn(async move {
        let mut st = HolderState { size, ..Default::default() };
        let (mut sess, mut ch) = first;
        let mut code: Option<u32> = None;
        'conn: loop {
            let mut buf: Vec<u8> = Vec::new();
            let mut out = vec![st.hello()];
            let (c, r) = st.size;
            out.push(st.resize(c, r));
            for f in out { if ch.data(&f[..]).await.is_err() { break; } }
            loop {
                tokio::select! {
                    m = ch.wait() => match m {
                        Some(ChannelMsg::Data { data }) => {
                            buf.extend_from_slice(&data);
                            let Ok(frames) = take_frames(&mut buf) else { break 'conn };
                            let (mut ev, mut send) = (Vec::new(), Vec::new());
                            for (t, p) in frames { st.on_frame(t, &p, &mut ev, &mut send); }
                            for f in send { let _ = ch.data(&f[..]).await; }
                            for e in ev {
                                match e {
                                    HolderEvent::Output(d) => { if !on_data(&d) { close_holder(&mut ch).await; break 'conn; } }
                                    HolderEvent::Redraw => { let (c, r) = st.size; let f = st.resize(c, r.saturating_sub(1).max(5)); let _ = ch.data(&f[..]).await; let f = st.resize(c, r); let _ = ch.data(&f[..]).await; }
                                    HolderEvent::Exit(c) => { code = c; break 'conn; }
                                }
                            }
                        }
                        Some(_) => {}
                        None => break, // dropped: re-attach below
                    },
                    i = rx.recv() => match i {
                        Some(PtyIn::Data(d)) => { let f = st.input(&d); let _ = ch.data(&f[..]).await; }
                        Some(PtyIn::Resize(c, r)) => { let f = st.resize(c, r); let _ = ch.data(&f[..]).await; }
                        Some(PtyIn::Close) | None => { close_holder(&mut ch).await; break 'conn; }
                    },
                }
            }
            // The connection dropped without an exit: re-attach.
            on_state("reconnecting");
            let started = std::time::Instant::now();
            let mut backoff = Duration::from_millis(500);
            loop {
                if started.elapsed() >= REATTACH_FOR { break 'conn; }
                match reconnect().await {
                    Ok(s2) => match holder_open(&s2, &command, Duration::from_secs(15)).await {
                        Ok(c2) => { sess = s2; ch = c2; on_state("live"); continue 'conn; }
                        Err(_) => {}
                    },
                    Err(e) if e.step == "auth" || e.step == "hostkey" => break 'conn, // seat ended or key changed
                    Err(_) => {}
                }
                // Typed input while away is queued in rx and sent after re-attach.
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(8));
            }
        }
        drop(sess);
        on_exit(code);
    });
    tx
}

#[cfg(test)]
mod holder_tests {
    use super::*;

    fn out(seq: u64, d: &[u8]) -> (u8, Vec<u8>) { let mut p = seq.to_be_bytes().to_vec(); p.extend_from_slice(d); (F_OUT, p) }
    fn welcome(start: u64, applied: u64, lost: bool) -> (u8, Vec<u8>) { let mut p = start.to_be_bytes().to_vec(); p.extend_from_slice(&applied.to_be_bytes()); p.push(lost as u8); (F_WELCOME, p) }

    #[test]
    fn frames_split_and_join() {
        let mut b = frame(F_OUT, b"abc");
        b.extend_from_slice(&frame(F_EXIT, &0i32.to_be_bytes()));
        b.extend_from_slice(&frame(F_OUT, b"partial")[..6]);
        let f = take_frames(&mut b).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(b.len(), 6, "partial frame kept");
        let mut huge = vec![F_OUT, 0xff, 0xff, 0xff, 0xff];
        assert!(take_frames(&mut huge).is_err());
    }

    #[test]
    fn output_is_shown_once_and_input_never_applied_twice() {
        let mut st = HolderState::default();
        let (mut ev, mut send) = (Vec::new(), Vec::new());
        let (t, p) = out(0, b"hello ");
        st.on_frame(t, &p, &mut ev, &mut send);
        let (t, p) = out(6, b"world");
        st.on_frame(t, &p, &mut ev, &mut send);
        assert_eq!(st.next_out, 11);
        // Typed: 3 frames; the holder applied 2 before the drop.
        st.input(b"a"); st.input(b"b"); st.input(b"c");
        // Re-attach: backlog overlaps what we have; only new bytes come through.
        ev.clear();
        let (t, p) = welcome(11, 2, false);
        st.on_frame(t, &p, &mut ev, &mut send);
        assert_eq!(send.len(), 1, "only the unapplied input is re-sent");
        assert_eq!(&send[0][5..13], &3u64.to_be_bytes());
        let (t, p) = out(6, b"world!!");
        st.on_frame(t, &p, &mut ev, &mut send);
        match &ev[..] { [HolderEvent::Output(d)] => assert_eq!(d, b"!!"), _ => panic!("expected the new bytes only") }
        // Next input continues the numbering.
        let f = st.input(b"d");
        assert_eq!(&f[5..13], &4u64.to_be_bytes());
    }

    #[test]
    fn lost_output_asks_for_a_redraw_and_exit_code_passes() {
        let mut st = HolderState::default();
        let (mut ev, mut send) = (Vec::new(), Vec::new());
        let (t, p) = welcome(5000, 0, true);
        st.on_frame(t, &p, &mut ev, &mut send);
        assert!(matches!(ev[..], [HolderEvent::Redraw]));
        assert_eq!(st.next_out, 5000);
        ev.clear();
        st.on_frame(F_EXIT, &7i32.to_be_bytes(), &mut ev, &mut send);
        assert!(matches!(ev[..], [HolderEvent::Exit(Some(7))]));
        ev.clear();
        st.on_frame(F_EXIT, &(-1i32).to_be_bytes(), &mut ev, &mut send);
        assert!(matches!(ev[..], [HolderEvent::Exit(None)]));
    }

    #[test]
    fn holder_command_quotes_and_validates() {
        let c = holder_command("0f8c-ab", 120, 40, "cd -- '/w' && claude").unwrap();
        assert!(c.starts_with("exec ow-term attach 0f8c-ab --cols 120 --rows 40 -- /bin/sh -c "));
        assert!(holder_command("../x", 80, 24, "true").is_none());
        assert!(holder_command("a;b", 80, 24, "true").is_none());
    }
}

/// Holder client against a real sshd and a real `ow-term` (OW_TERM_BIN; the
/// test installs it as /usr/local/bin/ow-term inside the build container).
/// Skipped without sshd, root or the binary.
#[cfg(all(test, unix))]
mod holder_e2e {
    use super::*;
    use std::process::Command;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tab_survives_a_dropped_connection_without_replay() {
        let sshd = Path::new("/usr/sbin/sshd");
        let is_root = Command::new("id").arg("-u").output().map(|o| o.stdout.starts_with(b"0")).unwrap_or(false);
        let Ok(bin) = std::env::var("OW_TERM_BIN") else { eprintln!("holder e2e skipped (OW_TERM_BIN not set)"); return };
        if !sshd.exists() || !is_root { eprintln!("holder e2e skipped (needs sshd and root)"); return; }
        std::fs::copy(&bin, "/usr/local/bin/ow-term").unwrap();
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        for k in ["host", "client"] { assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(dir.join(k)).status().unwrap().success()); }
        std::fs::copy(dir.join("client.pub"), dir.join("authorized_keys")).unwrap();
        let port: u16 = 41000 + (std::process::id() % 9000) as u16;
        std::fs::create_dir_all("/run/sshd").ok();
        std::fs::write(dir.join("sshd_config"), format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitRootLogin prohibit-password\nPidFile {}\nLogLevel ERROR\n",
            dir.join("host").display(), dir.join("authorized_keys").display(), dir.join("pid").display())).unwrap();
        let mut daemon = Command::new(sshd).args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let kh = dir.join("known_hosts");
        let name = ow_core::ssh::known_host_name("127.0.0.1", port);
        AppKnownHosts::new(kh.clone()).add(&name, &[ow_core::ssh::parse_key_line(&std::fs::read_to_string(dir.join("host.pub")).unwrap()).unwrap()]).unwrap();
        let target = Target { host: "127.0.0.1".into(), port, user: "root".into(), key_file: dir.join("client"), known_hosts: kh, known_name: name };

        let s1: Shared = Arc::new(connect(&target, Duration::from_secs(15)).await.unwrap());
        assert!(holder_available(&s1).await, "ow-term protocol 1 found");
        let tab = format!("e2e-{}", std::process::id());
        let cmd = holder_command(&tab, 80, 24, "stty -echo; while IFS= read -r l; do echo got:$l; done").unwrap();
        let ch = holder_open(&s1, &cmd, Duration::from_secs(10)).await.unwrap();
        let out = Arc::new(Mutex::new(Vec::<u8>::new()));
        let states = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let (o, stt) = (out.clone(), states.clone());
        let t2 = target.clone();
        let reconnect: Reconnect = Arc::new(move || { let t = t2.clone(); Box::pin(async move { connect(&t, Duration::from_secs(15)).await.map(Arc::new) }) });
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let tx = holder_run((s1.clone(), ch), cmd, (80, 24), reconnect,
            move |d| { o.lock().unwrap().extend_from_slice(d); true },
            move |s| stt.lock().unwrap().push(s),
            move |c| { let _ = done_tx.send(c); });
        let wait_for = |want: &'static str| { let o = out.clone(); async move {
            for _ in 0..100 { if String::from_utf8_lossy(&o.lock().unwrap()).contains(want) { return true; } tokio::time::sleep(Duration::from_millis(50)).await; }
            false } };
        tx.send(PtyIn::Data(b"one\n".to_vec())).unwrap();
        assert!(wait_for("got:one").await, "first line: {:?}", String::from_utf8_lossy(&out.lock().unwrap()));
        // Drop the connection under the tab (network change, sleep, route switch).
        let _ = s1.disconnect(Disconnect::ByApplication, "", "en").await;
        drop(s1);
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(PtyIn::Data(b"two\n".to_vec())).unwrap(); // typed while away
        assert!(wait_for("got:two").await, "after re-attach: {:?}", String::from_utf8_lossy(&out.lock().unwrap()));
        let text = String::from_utf8_lossy(&out.lock().unwrap()).to_string();
        assert_eq!(text.matches("got:one").count(), 1, "output shown once, input applied once: {text:?}");
        assert!(states.lock().unwrap().contains(&"reconnecting") && states.lock().unwrap().contains(&"live"));
        tx.send(PtyIn::Close).unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(10), done_rx).await;
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
}
