//! Connecting to a cloud workspace with the system OpenSSH client.
//!
//! - Only the system `ssh` / `ssh-keyscan` / `ssh-keygen` are used, never a shell.
//! - `BatchMode=yes` (never prompts), `StrictHostKeyChecking=yes`, and the server
//!   key must be in the app's own known_hosts file. A key enters that file only
//!   when it matches a fingerprint the centre reported for the node (pinned), or
//!   after the user confirmed the shown fingerprint when the centre reported none.
//!   A changed key is never accepted.
//! - The private key is found by matching the fingerprint the centre has on file
//!   against `~/.ssh/*.pub`; private key files are only `stat`ed, never read.
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use crate::api::{HostKey, Workspace};

pub const KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
];

/// Where and as whom to connect (from the centre's workspace document).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub workspace: String,
    /// Non-zero: connect through the app's local tunnel on 127.0.0.1:<proxy_port>
    /// (the node channel over its HTTPS origin). The server key is still looked
    /// up under the real host name (HostKeyAlias), so pinning is unchanged.
    #[serde(default)]
    pub proxy_port: u16,
}

fn valid_label(l: &str) -> bool {
    let b = l.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

pub fn valid_host(h: &str) -> bool {
    if h.is_empty() || h.len() > 253 || h.starts_with('-') {
        return false;
    }
    if h.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    if h.contains(':') {
        return h.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let labels: Vec<&str> = h.trim_end_matches('.').split('.').collect();
    if labels.len() == 4 && labels.iter().all(|l| !l.is_empty() && l.bytes().all(|c| c.is_ascii_digit())) {
        return false; // looks like IPv4 but did not parse as one
    }
    labels.into_iter().all(valid_label)
}

pub fn valid_user(u: &str) -> bool {
    let b = u.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_lowercase() || b[0] == b'_') && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

pub fn valid_workspace_path(p: &str) -> bool {
    p.len() <= 255 && p.starts_with('/') && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c)) && !p.split('/').any(|s| s == ".." || s == ".")
}

impl Endpoint {
    /// Builds the endpoint from a ready workspace document, refusing anything unsafe.
    pub fn from_workspace(w: &Workspace) -> Result<Endpoint, &'static str> {
        if !valid_host(&w.ssh.host) {
            return Err("host");
        }
        if w.ssh.port == 0 {
            return Err("port");
        }
        if !valid_user(&w.ssh.username) {
            return Err("user");
        }
        if !valid_workspace_path(&w.workspace_path) {
            return Err("workspace");
        }
        Ok(Endpoint { host: w.ssh.host.clone(), port: w.ssh.port, user: w.ssh.username.clone(), workspace: w.workspace_path.trim_end_matches('/').to_string(), proxy_port: 0 })
    }

    /// The known_hosts name (`host` on port 22, else `[host]:port`).
    pub fn known_host_name(&self) -> String {
        known_host_name(&self.host, self.port)
    }
}

pub fn known_host_name(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

/// POSIX single quoting for the remote shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// OpenSSH's `SHA256:` fingerprint of a base64 public key blob.
pub fn fingerprint_of(blob_b64: &str) -> Option<String> {
    let blob = STANDARD.decode(blob_b64).ok()?;
    Some(format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&blob))))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublicKey {
    pub key_type: String,
    pub blob: String,
    pub fingerprint: String,
}

/// Parses `type blob [comment]` (a .pub file) or `host type blob` (known_hosts / keyscan).
pub fn parse_key_line(line: &str) -> Option<PublicKey> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    for off in [0usize, 1] {
        let (Some(t), Some(k)) = (parts.get(off), parts.get(off + 1)) else { continue };
        if KEY_TYPES.contains(t) && k.len() <= 8192 && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'=') {
            if let Some(fp) = fingerprint_of(k) {
                return Some(PublicKey { key_type: t.to_string(), blob: k.to_string(), fingerprint: fp });
            }
        }
    }
    None
}

/// Connection problems in plain categories (shown to the user in their language).
pub fn classify(stderr: &str) -> &'static str {
    let s = stderr.to_ascii_lowercase();
    if s.contains("remote host identification has changed") || (s.contains("host key for") && s.contains("has changed")) || s.contains("possible dns spoofing") {
        "host_key_changed"
    } else if s.contains("host key is known") || s.contains("host key verification failed") || s.contains("no matching host key") {
        "host_key_unknown"
    } else if s.contains("unprotected private key file") || s.contains("bad permissions") {
        "key_permissions"
    } else if s.contains("permission denied") || s.contains("too many authentication failures") || s.contains("no such identity") || s.contains("incorrect passphrase") || s.contains("invalid format") {
        "auth_failed"
    } else if ["timed out", "connection refused", "could not resolve hostname", "network is unreachable", "no route to host", "connection closed", "connection reset", "broken pipe", "not responding", "kex_exchange_identification"]
        .iter()
        .any(|p| s.contains(p))
    {
        "disconnected"
    } else {
        "failed"
    }
}

/// Result of comparing the server's keys with the centre's pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinDecision {
    /// These scanned keys match a pinned fingerprint: trust them (no prompt).
    Trusted(Vec<PublicKey>),
    /// The centre pinned keys and none of the server's keys match: refuse.
    Mismatch,
    /// The centre reported no keys: show these fingerprints and ask the user.
    AskUser(Vec<PublicKey>),
}

pub fn pin_decision(scanned: &[PublicKey], pins: &[HostKey]) -> PinDecision {
    let pins: Vec<&HostKey> = pins.iter().filter(|p| p.sha256.starts_with("SHA256:")).collect();
    if pins.is_empty() {
        return PinDecision::AskUser(scanned.to_vec());
    }
    let ok: Vec<PublicKey> = scanned
        .iter()
        .filter(|k| pins.iter().any(|p| p.sha256.trim_end_matches('=') == k.fingerprint && (p.key_type.is_empty() || p.key_type == k.key_type)))
        .cloned()
        .collect();
    if ok.is_empty() {
        PinDecision::Mismatch
    } else {
        PinDecision::Trusted(ok)
    }
}

/// Reads the server's host key natively (no ssh-keyscan, which fails silently
/// with exit 255 on some Win32-OpenSSH builds): SSH banner, KEXINIT and a
/// curve25519 key exchange up to the server's reply, whose first field is the
/// host key. Nothing is authenticated; the caller trusts the key only when its
/// fingerprint matches the centre's pins (or the user confirms it).
pub fn native_host_key(addr: &str, timeout: std::time::Duration) -> Result<PublicKey, String> {
    use rand::RngCore;
    use std::io::{BufRead, BufReader, Read, Write};
    let sock: std::net::SocketAddr = addr.parse().map_err(|_| "bad address".to_string())?;
    let mut s = std::net::TcpStream::connect_timeout(&sock, timeout).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    s.set_nodelay(true).ok();
    s.write_all(b"SSH-2.0-OpenWisesDesktop\r\n").map_err(|e| format!("write banner: {e}"))?;
    let mut r = BufReader::new(s.try_clone().map_err(|e| format!("socket: {e}"))?);
    // Server identification (lines before "SSH-" are allowed).
    let mut line = String::new();
    loop {
        line.clear();
        let n = r.read_line(&mut line).map_err(|e| format!("read banner: {e}"))?;
        if n == 0 { return Err("closed before banner".into()); }
        if line.starts_with("SSH-") { break; }
        if line.len() > 1024 { return Err("bad banner".into()); }
    }
    fn put_str(out: &mut Vec<u8>, b: &[u8]) { out.extend_from_slice(&(b.len() as u32).to_be_bytes()); out.extend_from_slice(b); }
    fn packet(payload: &[u8]) -> Vec<u8> {
        let mut pad = 8 - ((payload.len() + 5) % 8);
        if pad < 4 { pad += 8; }
        let mut out = Vec::new();
        out.extend_from_slice(&((payload.len() + pad + 1) as u32).to_be_bytes());
        out.push(pad as u8);
        out.extend_from_slice(payload);
        out.extend(std::iter::repeat_n(0u8, pad));
        out
    }
    let mut kexinit = vec![20u8];
    let mut cookie = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut cookie);
    kexinit.extend_from_slice(&cookie);
    for list in ["curve25519-sha256,curve25519-sha256@libssh.org", "ssh-ed25519,ecdsa-sha2-nistp256,rsa-sha2-512,rsa-sha2-256,ssh-rsa",
                 "aes128-ctr,aes256-ctr,aes128-gcm@openssh.com,chacha20-poly1305@openssh.com", "aes128-ctr,aes256-ctr,aes128-gcm@openssh.com,chacha20-poly1305@openssh.com",
                 "hmac-sha2-256,hmac-sha2-512", "hmac-sha2-256,hmac-sha2-512", "none", "none", "", ""] {
        put_str(&mut kexinit, list.as_bytes());
    }
    kexinit.push(0);
    kexinit.extend_from_slice(&0u32.to_be_bytes());
    let mut q = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut q);
    let mut init = vec![30u8];
    put_str(&mut init, &q);
    let mut w = s;
    w.write_all(&packet(&kexinit)).map_err(|e| format!("write kexinit: {e}"))?;
    w.write_all(&packet(&init)).map_err(|e| format!("write kex init: {e}"))?;
    // Read packets until SSH_MSG_KEX_ECDH_REPLY (31).
    for _ in 0..8 {
        let mut len = [0u8; 4];
        r.read_exact(&mut len).map_err(|e| format!("read packet: {e}"))?;
        let len = u32::from_be_bytes(len) as usize;
        if !(5..=256 * 1024).contains(&len) { return Err("bad packet".into()); }
        let mut body = vec![0u8; len];
        r.read_exact(&mut body).map_err(|e| format!("read packet: {e}"))?;
        let pad = body[0] as usize;
        if pad + 1 > body.len() { return Err("bad packet".into()); }
        let payload = &body[1..body.len() - pad];
        match payload.first() {
            Some(31) => {
                if payload.len() < 5 { return Err("short reply".into()); }
                let n = u32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
                let blob = payload.get(5..5 + n).ok_or("short host key")?;
                if blob.len() < 4 { return Err("short host key".into()); }
                let tl = u32::from_be_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
                let kt = std::str::from_utf8(blob.get(4..4 + tl).ok_or("bad key type")?).map_err(|_| "bad key type")?;
                use base64::Engine;
                let line = format!("{kt} {}", base64::engine::general_purpose::STANDARD.encode(blob));
                return parse_key_line(&line).ok_or_else(|| "unreadable host key".into());
            }
            Some(1) => return Err("server disconnected during key exchange".into()),
            _ => continue,
        }
    }
    Err("no key exchange reply".into())
}

/// Parses `ssh-keyscan` output (deduplicated).
pub fn parse_keyscan(out: &str) -> Vec<PublicKey> {
    let mut keys: Vec<PublicKey> = Vec::new();
    for line in out.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(k) = parse_key_line(l) {
            if !keys.iter().any(|x| x.blob == k.blob) {
                keys.push(k);
            }
        }
    }
    keys
}

/// The app's own known_hosts file (the user's `~/.ssh/known_hosts` is never written).
pub struct AppKnownHosts {
    pub file: PathBuf,
}

impl AppKnownHosts {
    pub fn new(file: PathBuf) -> Self {
        AppKnownHosts { file }
    }

    fn read(&self) -> std::io::Result<Vec<String>> {
        match std::fs::symlink_metadata(&self.file) {
            Ok(m) if m.file_type().is_symlink() || !m.is_file() => Err(std::io::Error::other("unsafe known_hosts file")),
            Ok(_) => Ok(std::fs::read_to_string(&self.file)?.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn write(&self, lines: &[String]) -> std::io::Result<()> {
        let dir = self.file.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".known_hosts.{}.tmp", hex::encode(rand::random::<[u8; 6]>())));
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            use std::io::Write;
            let mut body = lines.join("\n");
            if !body.is_empty() {
                body.push('\n');
            }
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.file).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Keys stored for `name` (`host` or `[host]:port`).
    pub fn keys_for(&self, name: &str) -> std::io::Result<Vec<PublicKey>> {
        Ok(self.read()?.iter().filter(|l| l.split_whitespace().next() == Some(name)).filter_map(|l| parse_key_line(l)).collect())
    }

    pub fn add(&self, name: &str, keys: &[PublicKey]) -> std::io::Result<()> {
        let mut lines = self.read()?;
        for k in keys {
            let line = format!("{name} {} {}", k.key_type, k.blob);
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        self.write(&lines)
    }

    pub fn forget(&self, name: &str) -> std::io::Result<()> {
        let lines: Vec<String> = self.read()?.into_iter().filter(|l| l.split_whitespace().next() != Some(name)).collect();
        self.write(&lines)
    }
}

/// A private key on this computer whose public half matches the centre's fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalKey {
    pub file: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyLookup {
    Found(LocalKey),
    Missing,
    /// The private key can be read by other users; ssh would refuse it.
    Permissions(PathBuf),
}

/// Preferred key file names, tried first.
const PREFERRED: &[&str] = &["id_openwises.pub", "id_gateway.pub", "id_ed25519.pub"];

pub fn find_local_key(home: &Path, fingerprint: &str) -> KeyLookup {
    let dir = home.join(".ssh");
    let Ok(rd) = std::fs::read_dir(&dir) else { return KeyLookup::Missing };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".pub")).collect();
    names.sort_by_key(|n| (PREFERRED.iter().position(|p| p == n).unwrap_or(PREFERRED.len()), n.clone()));
    names.truncate(64);
    for name in names {
        let pubf = dir.join(&name);
        let Ok(meta) = std::fs::metadata(&pubf) else { continue };
        if !meta.is_file() || meta.len() > 16384 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&pubf) else { continue };
        let Some(k) = text.lines().next().and_then(parse_key_line) else { continue };
        if k.fingerprint != fingerprint {
            continue;
        }
        let private = dir.join(name.trim_end_matches(".pub"));
        let Ok(pm) = std::fs::metadata(&private) else { continue };
        if !pm.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if pm.permissions().mode() & 0o077 != 0 {
                return KeyLookup::Permissions(private);
            }
        }
        let n = private.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return KeyLookup::Found(LocalKey { file: private, name: n });
    }
    KeyLookup::Missing
}

/// The key file the app creates when the user has none registered yet.
pub fn new_key_path(home: &Path) -> PathBuf {
    home.join(".ssh").join("id_openwises")
}

/// A new ed25519 key in OpenSSH formats, made natively (no ssh-keygen child:
/// Windows OpenSSH loses the empty `-N ""` argument through CreateProcess).
/// Returns (private key file text, public key line).
pub fn new_ed25519_openssh(comment: &str) -> (String, String) {
    use base64::Engine;
    use rand::RngCore;
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
    let public = signing.verifying_key().to_bytes();
    fn put_str(out: &mut Vec<u8>, b: &[u8]) { out.extend_from_slice(&(b.len() as u32).to_be_bytes()); out.extend_from_slice(b); }
    let mut pub_blob = Vec::new();
    put_str(&mut pub_blob, b"ssh-ed25519");
    put_str(&mut pub_blob, &public);
    let check = rand::rngs::OsRng.next_u32().to_be_bytes();
    let mut private = Vec::new();
    private.extend_from_slice(&check);
    private.extend_from_slice(&check);
    put_str(&mut private, b"ssh-ed25519");
    put_str(&mut private, &public);
    let mut both = [0u8; 64];
    both[..32].copy_from_slice(&seed);
    both[32..].copy_from_slice(&public);
    put_str(&mut private, &both);
    put_str(&mut private, comment.as_bytes());
    let mut pad = 1u8;
    while private.len() % 8 != 0 { private.push(pad); pad += 1; }
    let mut body = Vec::new();
    body.extend_from_slice(b"openssh-key-v1\0");
    put_str(&mut body, b"none");
    put_str(&mut body, b"none");
    put_str(&mut body, b"");
    body.extend_from_slice(&1u32.to_be_bytes());
    put_str(&mut body, &pub_blob);
    put_str(&mut body, &private);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&body);
    let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for chunk in b64.as_bytes().chunks(70) { pem.push_str(std::str::from_utf8(chunk).unwrap()); pem.push('\n'); }
    pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
    let line = format!("ssh-ed25519 {} {comment}", base64::engine::general_purpose::STANDARD.encode(&pub_blob));
    (pem, line)
}

/// `ssh-keygen` arguments that create a new ed25519 key without a passphrase
/// (the user's own computer; the private half never leaves it).
pub fn keygen_args(file: &Path) -> Vec<String> {
    vec!["-q".into(), "-t".into(), "ed25519".into(), "-N".into(), String::new(), "-C".into(), "openwises-desktop".into(), "-f".into(), file.to_string_lossy().into_owned()]
}

pub struct SshFiles<'a> {
    pub key: &'a Path,
    pub known_hosts: &'a Path,
}

/// Hardened `ssh` arguments. `remote` is one string for the remote shell.
/// ControlPath for connection sharing; None on Windows (its OpenSSH has no
/// multiplexing) or when OPENWISES_SSH_MUX=0.
pub fn control_path() -> Option<String> {
    if cfg!(windows) || std::env::var("OPENWISES_SSH_MUX").is_ok_and(|v| v == "0") { return None; }
    // Unix socket paths are limited (104 bytes on macOS) and ssh adds a 17-byte
    // temporary suffix while creating one, so the per-user temp folder of macOS
    // (/var/folders/…/T/) is too long: use a private folder under /tmp.
    let dir = private_socket_dir()?;
    let p = format!("{dir}/%C");
    (p.len() + 38 + 17 < 104 && !p.contains(['"', '\0', ' '])).then_some(p)
}

#[cfg(unix)]
fn private_socket_dir() -> Option<String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let home = std::env::var_os("HOME")?;
    let uid = std::fs::metadata(&home).ok()?.uid();
    let dir = format!("/tmp/owcm-{uid}");
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    let m = std::fs::symlink_metadata(&dir).ok()?;
    (m.is_dir() && !m.file_type().is_symlink() && m.uid() == uid && m.permissions().mode() & 0o077 == 0).then_some(dir)
}

#[cfg(not(unix))]
fn private_socket_dir() -> Option<String> { None }

/// When set, connections through the node channel use the app itself as the
/// ssh ProxyCommand (`"<app>" --stdio-bridge`), instead of ssh's own TCP connect
/// to the local channel port (Windows fallback).
pub static STDIO_BRIDGE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// One `-v` for a retry after a silent failure, so the log says why.
pub static VERBOSE_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stdio_bridge_command(exe: &Path) -> Option<String> {
    let p = exe.to_string_lossy();
    (!p.contains('"') && !p.contains('%')).then(|| format!("\"{p}\" --stdio-bridge"))
}

pub fn ssh_args(ep: &Endpoint, files: &SshFiles, remote: &str, tty: bool) -> Result<Vec<String>, &'static str> {
    if !valid_host(&ep.host) || !valid_user(&ep.user) || ep.port == 0 {
        return Err("endpoint");
    }
    let kh = files.known_hosts.to_string_lossy();
    let key = files.key.to_string_lossy();
    if kh.contains('"') || kh.contains('\0') || key.contains('\0') {
        return Err("path");
    }
    let mut a: Vec<String> = vec![if tty { "-tt" } else { "-T" }.into()];
    if VERBOSE_ONCE.load(std::sync::atomic::Ordering::SeqCst) { a.push("-v".into()); }
    for o in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        &format!("UserKnownHostsFile=\"{kh}\""),
        "GlobalKnownHostsFile=none",
        "IdentitiesOnly=yes",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "UpdateHostKeys=no",
        "HashKnownHosts=no",
        "LogLevel=ERROR",
    ] {
        a.push("-o".into());
        a.push(o.to_string());
    }
    // Reuse one authenticated connection per node login (macOS/Linux OpenSSH):
    // a new tab, a model switch or a file action skips the TCP/channel and key
    // exchange. The socket lives in the per-user temp folder, owner-only.
    // Clients never become a master themselves (a backgrounded master would hold
    // their output pipes open); `master_args` starts one with no stdio.
    if let Some(path) = control_path() {
        a.extend(["-o".into(), "ControlMaster=no".into(), "-o".into(), format!("ControlPath=\"{path}\"")]);
    }
    let (host, port) = if ep.proxy_port != 0 {
        a.extend(["-o".into(), format!("HostKeyAlias={}", ep.known_host_name()), "-o".into(), "CheckHostIP=no".into()]);
        if let Some(cmd) = STDIO_BRIDGE.lock().unwrap().clone() {
            a.extend(["-o".into(), format!("ProxyCommand={cmd} %p")]);
        }
        ("127.0.0.1".to_string(), ep.proxy_port)
    } else {
        (ep.host.clone(), ep.port)
    };
    a.extend(["-i".into(), key.into_owned(), "-p".into(), port.to_string(), "-l".into(), ep.user.clone(), "--".into(), host, remote.to_string()]);
    Ok(a)
}

/// Arguments that start the shared connection for an endpoint in the background
/// (`-M -N -f`, ControlPersist 600 s). None where connection sharing is off.
pub fn master_args(ep: &Endpoint, files: &SshFiles) -> Option<Vec<String>> {
    control_path()?;
    let mut a = ssh_args(ep, files, "", false).ok()?;
    a.pop(); // no remote command
    let i = a.iter().position(|x| x == "ControlMaster=no")?;
    a[i] = "ControlMaster=yes".into();
    a.splice(0..1, ["-M".to_string(), "-N".into(), "-f".into(), "-o".into(), "ControlPersist=600".into()]);
    Some(a)
}

/// Arguments for a local port forward (`-N -L 127.0.0.1:<local>:<host>:<port>`)
/// over the same hardened connection, e.g. to reach the node gateway from the
/// workspace. Only loopback is bound locally; the target must be a plain host.
pub fn forward_args(ep: &Endpoint, files: &SshFiles, local_port: u16, target_host: &str, target_port: u16) -> Result<Vec<String>, &'static str> {
    if local_port == 0 || target_port == 0 || !valid_host(target_host) {
        return Err("forward");
    }
    let mut a = ssh_args(ep, files, "", false)?;
    a.pop(); // no remote command
    let host = a.pop().ok_or("endpoint")?;
    a.pop(); // "--"
    a[0] = "-N".into();
    a.retain(|x| x != "ClearAllForwardings=yes");
    // drop the dangling "-o" left by the removed option
    let mut out: Vec<String> = Vec::with_capacity(a.len() + 8);
    let mut i = 0;
    while i < a.len() {
        if a[i] == "-o" && (i + 1 >= a.len() || a[i + 1].starts_with('-')) {
            i += 1;
            continue;
        }
        out.push(a[i].clone());
        i += 1;
    }
    out.extend(["-T".into(), "-o".into(), "ExitOnForwardFailure=yes".into(), "-L".into(), format!("127.0.0.1:{local_port}:{target_host}:{target_port}"), "--".into(), host]);
    Ok(out)
}

/// Checks the workspace folder; prints one `openwises:<state>` marker.
pub fn check_command(workspace: &str) -> String {
    let ws = shell_quote(workspace);
    // 0.3.47: node 1.0.29 bind-mounts the account workspace (root, setgid 2770) on ~/workspace.
    // 0.3.58 local-first: a conversation never needs ~/workspace (no folder = its own scratch folder
    // under ~/.openwises), so a missing or read-only workspace no longer blocks the connection: it is made when
    // it can be, and otherwise only noted (openwises:ws_missing / ws_readonly) for the folder copies.
    format!("[ -d {ws} ] || mkdir -p {ws} 2>/dev/null; echo openwises:ready; if [ ! -d {ws} ]; then echo openwises:ws_missing; elif [ ! -w {ws} ]; then echo openwises:ws_readonly; else [ \"$(stat -c %u:%a {ws} 2>/dev/null)\" = 0:2770 ] && echo openwises:shared; fi; true")
}

/// 0.3.47: the seat's workspace is the account workspace shared by all seats of the account on the node.
pub fn check_shared(stdout: &str) -> bool {
    stdout.lines().any(|l| l.trim() == "openwises:shared")
}

pub fn parse_check(stdout: &str) -> Option<&'static str> {
    for m in ["ready", "workspace_missing", "workspace_readonly"] {
        if stdout.lines().any(|l| l.trim() == format!("openwises:{m}")) {
            return Some(match m {
                "ready" => "ready",
                "workspace_missing" => "workspace_missing",
                _ => "workspace_readonly",
            });
        }
    }
    None
}

/// What a terminal tab runs in the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TermKind {
    Claude,
    Codex,
    Shell,
}

/// After an agent CLI: a non-zero exit (e.g. it could not start) is shown in
/// both languages and ends the tab (the app offers Retry) instead of leaving a
/// bare shell in a tab labelled Claude/Codex. A normal exit keeps the shell.
pub const AGENT_FAILED: &str = "rc=$?; if [ \"$rc\" -ne 0 ]; then printf '\\r\\n[OpenWises] 启动失败（退出码 %s），可点“重试”。 / Failed to start (exit %s). Use Retry.\\r\\n' \"$rc\" \"$rc\" >&2; exit \"$rc\"; fi";

/// Remote command for a terminal tab: a login shell in the workspace folder that
/// runs the chosen CLI (which uses the node's gateway configured in the workspace).
pub fn terminal_command(workspace: &str, kind: TermKind) -> String {
    let cd = workspace_cd(workspace);
    match kind {
        TermKind::Shell => format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -l"),
        TermKind::Claude | TermKind::Codex => {
            let cli = if kind == TermKind::Claude { "claude" } else { "codex" };
            // The agent replaces the shell (exec): when it exits the session ends and
            // the app shows 「Claude 已退出」 with a restart button. Never a prompt.
            format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&format!("{cd}; command -v {cli} >/dev/null 2>&1 || {{ echo '{cli}: not installed in this workspace' >&2; exit 127; }}; exec {cli}")))
        }
    }
}

fn workspace_cd(workspace: &str) -> String {
    format!("cd -- {} 2>/dev/null || {{ printf '%s\\n' 'OpenWises: workspace unavailable' >&2; exit 1; }}", shell_quote(workspace))
}

/// A model id as offered by the node (safe inside single quotes and TOML strings).
pub fn valid_model(m: &str) -> bool {
    !m.is_empty() && m.len() <= 128 && m.bytes().all(|c| c.is_ascii_alphanumeric() || b"._:/@-".contains(&c))
}

fn valid_model_shape(model: &str) -> bool {
    valid_model(model) && !model.starts_with('/') && !model.ends_with('/') && !model.contains("//")
}

fn is_claude_model(m: &str) -> bool {
    m.strip_prefix("claude/").is_some_and(|id| !id.is_empty()) || (m.starts_with("claude-") && m.len() > 7)
}

fn is_codex_model(m: &str) -> bool {
    if m.strip_prefix("codex/").is_some_and(|id| !id.is_empty()) {
        return true;
    }
    let base = m.strip_prefix("openai/").unwrap_or(m);
    base.starts_with("gpt-")
        || ["o1", "o3", "o4"].iter().any(|family| base == *family || base.starts_with(&format!("{family}-")))
}

/// Agent-family selection is independent of the node gateway's final seat/model
/// authorization. Claude accepts Claude models plus any third-party gateway model
/// (DeepSeek, Gemini, Qwen, GLM, Kimi, xAI, Mistral, etc.) since the node gateway
/// translates /v1/messages to every configured provider; Codex accepts Codex/OpenAI
/// models and (when the node launcher advertises --model-any) third-party models too.
pub fn model_matches_agent(kind: TermKind, model: &str) -> bool {
    if !valid_model_shape(model) {
        return false;
    }
    let m = model.to_ascii_lowercase();
    match kind {
        TermKind::Claude => !is_codex_model(&m) && !m.starts_with("openai/claude"),
        TermKind::Codex => !is_claude_model(&m) && !m.starts_with("openai/claude"),
        TermKind::Shell => false,
    }
}

/// Lists the models this seat may use, asking the node gateway from inside the
/// workspace. The key comes from the workspace login environment and is only
/// read by the helper process (never in any command line or shell history).
pub const MODELS_COMMAND: &str = r#""${SHELL:-/bin/sh}" -lc 'codex --help 2>/dev/null | head -n 160 | sed "s/^/openwises:codex:/"; exec python3 -I -c "import os,sys,json,urllib.request as u
b=os.environ.get(\"OPENAI_BASE_URL\",\"\").rstrip(\"/\");k=os.environ.get(\"OPENAI_API_KEY\",\"\")
if not b or not k:
  b=os.environ.get(\"ANTHROPIC_BASE_URL\",\"\").rstrip(\"/\");k=os.environ.get(\"ANTHROPIC_API_KEY\",\"\") or os.environ.get(\"ANTHROPIC_AUTH_TOKEN\",\"\")
if not b or not k:
  try: e=json.load(open(os.path.expanduser(\"~/.claude/settings.json\"))).get(\"env\",{})
  except Exception: e={}
  b=str(e.get(\"ANTHROPIC_BASE_URL\",\"\")).rstrip(\"/\");k=str(e.get(\"ANTHROPIC_API_KEY\",\"\") or e.get(\"ANTHROPIC_AUTH_TOKEN\",\"\"))
b=b if b.endswith(\"/v1\") else (b+\"/v1\" if b else b)
if not b or not k: print(\"openwises:no_gateway\");sys.exit(0)
r=u.Request(b+\"/models\",headers={\"Authorization\":\"Bearer \"+k,\"x-api-key\":k})
d=json.load(u.urlopen(r,timeout=15))
print(\"openwises:models:\"+json.dumps([m.get(\"id\") for m in d.get(\"data\",[]) if isinstance(m,dict)]))"' 2>/dev/null"#;

/// The scoped outer launcher must explicitly advertise model selection.
/// Forwarded downstream CLI help is not proof that the wrapper permits it.
pub fn codex_takes_model(stdout: &str) -> bool {
    stdout.lines().filter_map(|l| l.trim().strip_prefix("openwises:codex:"))
        .map(str::trim).any(|l| l.starts_with("OpenWises launcher accepts:")
            && l.split_whitespace().any(|word| word == "--model"))
}

/// True when the node's scoped Codex launcher also accepts third-party gateway models.
pub fn codex_takes_any_model(stdout: &str) -> bool {
    stdout.lines().filter_map(|l| l.trim().strip_prefix("openwises:codex:"))
        .map(str::trim).any(|l| l.starts_with("OpenWises launcher accepts:")
            && l.split_whitespace().any(|word| word == "--model-any"))
}

/// Parses the output of `MODELS_COMMAND`. None = the workspace has no gateway settings.
pub fn parse_models(stdout: &str) -> Option<Vec<String>> {
    if stdout.lines().any(|l| l.trim() == "openwises:no_gateway") {
        return None;
    }
    let line = stdout.lines().find_map(|l| l.strip_prefix("openwises:models:"))?;
    let ids: Vec<Option<String>> = serde_json::from_str(line.trim()).ok()?;
    let mut out: Vec<String> = ids.into_iter().flatten().filter(|m| valid_model(m)).collect();
    out.sort();
    out.dedup();
    out.truncate(200);
    Some(out)
}

/// Recheck the selected model against this seat's freshly fetched directory.
/// The historical agent namespace rules are shared with the node launcher;
/// directory membership never grants or changes gateway authorization.
pub fn allowed_terminal_selection(kind: TermKind, model: &str, stdout: &str) -> bool {
    if !model_matches_agent(kind, model) {
        return false;
    }
    if kind == TermKind::Codex {
        if !codex_takes_model(stdout) {
            return false;
        }
        let m = model.to_ascii_lowercase();
        if !is_codex_model(&m) && !codex_takes_any_model(stdout) {
            return false;
        }
    }
    parse_models(stdout).is_some_and(|ids| ids.iter().any(|id| id == model))
}

/// Models known to call tools poorly: fine for conversation, weaker for coding
/// agents. Unknown models get no note.
const CHAT_ONLY: &[&str] = &["deepseek-r1", "deepseek-reasoner", "qwq", "gemma", "phi-", "llama-3.1-8b", "llama-3.2", "mistral-7b", "mixtral-8x7b", "yi-", "baichuan", "o1-mini", "o1-preview"];

/// `Some("chat_only")` for models in the built-in weak tool-calling list.
pub fn model_note(model: &str) -> Option<&'static str> {
    let m = model.to_ascii_lowercase();
    let base = m.rsplit('/').next().unwrap_or(&m);
    CHAT_ONLY.iter().any(|p| base.starts_with(p)).then_some("chat_only")
}

/// Remote command for a terminal tab running `claude` / `codex` on a chosen model
/// through the node's OpenWises gateway already configured in the workspace
/// login environment. The selected model is an argument to the node launcher;
/// the user's CLI home and search/sandbox settings remain unchanged.
/// Arguments that continue the agent's last conversation in this folder:
/// `codex resume --last`, `claude --continue`. Used when the model changes in a
/// running tab: the agent restarts on the new model with its conversation.
pub fn resume_args(kind: TermKind, resume: &str) -> Vec<String> {
    let id = (resume != "last").then_some(resume);
    match (kind, id) {
        (TermKind::Codex, None) => vec!["resume".into(), "--last".into()],
        (TermKind::Codex, Some(id)) => vec!["resume".into(), id.into()],
        (TermKind::Claude, None) => vec!["--continue".into()],
        (TermKind::Claude, Some(id)) => vec!["--resume".into(), id.into()],
        (TermKind::Shell, _) => vec![],
    }
}

/// `last`, or an agent conversation id (UUID-like).
/// 0.3.39 (P0 「This conversation is open in another app」): one agent process per session.
/// Before resuming session `id`, this seat user's older processes resuming the same id (a stale
/// holder after a reconnect, hedge or reopen) are ended; never our own shell or its parents, never
/// another user's (pgrep -u). "last" and invalid ids add nothing.
pub fn single_holder_prefix(id: &str) -> String {
    if id == "last" || !valid_resume(id) { return String::new(); }
    format!(concat!(
        "ow_anc=\" $$ \"; ow_p=$$; while [ \"${{ow_p:-1}}\" -gt 1 ]; do ow_p=$(ps -o ppid= -p \"$ow_p\" 2>/dev/null | tr -d ' '); [ -n \"$ow_p\" ] || break; ow_anc=\"$ow_anc$ow_p \"; done; ",
        "ow_k=; for ow_x in $(pgrep -u \"$(id -u)\" -f '[r]esume {id}' 2>/dev/null); do case \"$ow_anc\" in *\" $ow_x \"*) ;; *) kill \"$ow_x\" 2>/dev/null && ow_k=1;; esac; done; ",
        "[ -n \"$ow_k\" ] && sleep 0.6; "), id = id)
}

pub fn valid_resume(r: &str) -> bool {
    r == "last" || (r.len() >= 8 && r.len() <= 64 && r.as_bytes()[0].is_ascii_alphanumeric() && r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
}

/// Like `terminal_command_for`, optionally continuing the last conversation.
pub fn terminal_command_resume(workspace: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>) -> Result<String, &'static str> {
    let Some(resume) = resume.filter(|r| !r.is_empty() && kind != TermKind::Shell) else { return terminal_command_for(workspace, kind, model, tab) };
    if !valid_resume(resume) { return Err("resume"); }
    let model = checked_terminal_model(kind, model, tab)?.map(|m| launcher_model(kind, m));
    let cli = if kind == TermKind::Claude { "claude" } else { "codex" };
    let mut argv = vec![cli.to_string()];
    argv.extend(resume_args(kind, resume));
    if let Some(m) = model { argv.push("--model".into()); argv.push(m.to_string()); }
    let line = argv.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
    let script = format!("command -v {cli} >/dev/null 2>&1 || {{ echo '{cli}: not installed in this workspace' >&2; exit 127; }}; {line}");
    let cd = workspace_cd(workspace);
    Ok(format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&format!("{cd}; {script}"))))
}

/// Claude permission modes the app offers (never "auto"; "default" sends nothing).
pub const PERMISSION_MODES: [&str; 3] = ["acceptEdits", "plan", "bypassPermissions"];

/// A Claude permission mode to pass as `--permission-mode` (None for default/other agents).
pub fn permission_arg(kind: TermKind, perm: Option<&str>) -> Result<Option<&str>, &'static str> {
    match perm.filter(|p| !p.is_empty() && *p != "default") {
        None => Ok(None),
        Some(p) if !PERMISSION_MODES.contains(&p) => Err("permission"),
        Some(p) => Ok((kind == TermKind::Claude).then_some(p)),
    }
}

/// Workspace launch with an optional resume and Claude permission mode.
pub fn terminal_command_opts(workspace: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>, perm: Option<&str>) -> Result<String, &'static str> {
    let Some(perm) = permission_arg(kind, perm)? else { return terminal_command_resume(workspace, kind, model, tab, resume) };
    let resume = resume.filter(|r| !r.is_empty());
    if resume.is_some_and(|r| !valid_resume(r)) { return Err("resume"); }
    let model = checked_terminal_model(kind, model, tab)?.map(|m| launcher_model(kind, m));
    let mut argv = vec!["claude".to_string()];
    if let Some(r) = resume { argv.extend(resume_args(kind, r)); }
    if let Some(m) = model { argv.push("--model".into()); argv.push(m.to_string()); }
    argv.push("--permission-mode".into()); argv.push(perm.to_string());
    let line = argv.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
    let script = format!("command -v claude >/dev/null 2>&1 || {{ echo 'claude: not installed in this workspace' >&2; exit 127; }}; exec {line}");
    let cd = workspace_cd(workspace);
    Ok(format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&format!("{cd}; {script}"))))
}

/// Project launch with an optional resume and Claude permission mode.
pub fn terminal_project_command_opts(base: &str, target: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>, perm: Option<&str>) -> Result<String, &'static str> {
    let Some(perm) = permission_arg(kind, perm)? else { return terminal_project_command_resume(base, target, kind, model, tab, resume) };
    let resume = resume.filter(|r| !r.is_empty());
    if resume.is_some_and(|r| !valid_resume(r)) { return Err("resume"); }
    let model = launcher_model(kind, checked_terminal_model(kind, model, tab)?.unwrap_or(""));
    let mut args: Vec<String> = project_guard_args(base, target, "claude", model).to_vec();
    if let Some(r) = resume { args.push(if r == "last" { "resume".to_string() } else { format!("resume:{r}") }); }
    args.push(format!("perm:{perm}"));
    let script = format!("exec python3 -I -c {} {}", shell_quote(include_str!("project_guard.py")), args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "));
    Ok(format!("\"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&script)))
}

/// 0.3.31 本机操作: the conversation's MCP config on the node (`<private dir>/ow-desk/<random>.json`).
pub fn valid_mcp_config(p: &str) -> bool {
    p.starts_with('/') && p.len() < 200 && p.ends_with(".json") && p.contains("/ow-desk/") && !p.contains("..")
        && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
}

/// Claude arguments that add the 本机操作 tools (the user's own consent is asked in Desktop).
pub fn desk_args(cfg: &str) -> [String; 4] {
    ["--mcp-config".into(), cfg.into(), "--allowedTools".into(), "mcp__ow_desk".into()]
}

/// Workspace launch with resume, permission mode and, for Claude, the 本机操作 MCP config.
pub fn terminal_command_full(workspace: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>, perm: Option<&str>, mcp: Option<&str>) -> Result<String, &'static str> {
    let Some(cfg) = mcp.filter(|m| !m.is_empty() && kind == TermKind::Claude) else { return terminal_command_opts(workspace, kind, model, tab, resume, perm) };
    if !valid_mcp_config(cfg) { return Err("mcp"); }
    let perm = permission_arg(kind, perm)?;
    let resume = resume.filter(|r| !r.is_empty());
    if resume.is_some_and(|r| !valid_resume(r)) { return Err("resume"); }
    let model = checked_terminal_model(kind, model, tab)?.map(|m| launcher_model(kind, m));
    let mut argv = vec!["claude".to_string()];
    if let Some(r) = resume { argv.extend(resume_args(kind, r)); }
    if let Some(m) = model { argv.push("--model".into()); argv.push(m.to_string()); }
    if let Some(p) = perm { argv.push("--permission-mode".into()); argv.push(p.to_string()); }
    argv.extend(desk_args(cfg));
    let line = argv.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
    let script = format!("command -v claude >/dev/null 2>&1 || {{ echo 'claude: not installed in this workspace' >&2; exit 127; }}; exec {line}");
    let cd = workspace_cd(workspace);
    Ok(format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&format!("{cd}; {script}"))))
}

/// Project launch with resume, permission mode and the 本机操作 MCP config (project guard `mcp:`).
pub fn terminal_project_command_full(base: &str, target: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>, perm: Option<&str>, mcp: Option<&str>) -> Result<String, &'static str> {
    let Some(cfg) = mcp.filter(|m| !m.is_empty() && kind == TermKind::Claude) else { return terminal_project_command_opts(base, target, kind, model, tab, resume, perm) };
    if !valid_mcp_config(cfg) { return Err("mcp"); }
    let perm = permission_arg(kind, perm)?;
    let resume = resume.filter(|r| !r.is_empty());
    if resume.is_some_and(|r| !valid_resume(r)) { return Err("resume"); }
    let model = launcher_model(kind, checked_terminal_model(kind, model, tab)?.unwrap_or(""));
    let mut args: Vec<String> = project_guard_args(base, target, "claude", model).to_vec();
    if let Some(r) = resume { args.push(if r == "last" { "resume".to_string() } else { format!("resume:{r}") }); }
    if let Some(p) = perm { args.push(format!("perm:{p}")); }
    args.push(format!("mcp:{cfg}"));
    let script = format!("exec python3 -I -c {} {}", shell_quote(include_str!("project_guard.py")), args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "));
    Ok(format!("\"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&script)))
}

pub fn terminal_command_for(workspace: &str, kind: TermKind, model: Option<&str>, tab: &str) -> Result<String, &'static str> {
    let Some(model) = checked_terminal_model(kind, model, tab)? else { return Ok(terminal_command(workspace, kind)) };
    let model = launcher_model(kind, model);
    // The node's own `claude` command reads the OpenWises gateway from
    // ~/.claude/settings.json and keeps keys out of the login environment:
    // pass the model as an argument, never as environment or a private home.
    // The node's `codex` launcher accepts `--model` from node 1.0.7 on; the
    // app sends a Codex model only when that launcher says so.
    let script = match kind {
        TermKind::Shell => return Ok(terminal_command(workspace, kind)),
        TermKind::Claude => format!(
            "command -v claude >/dev/null 2>&1 || {{ echo 'claude: not installed in this workspace' >&2; exit 127; }}; claude --model '{model}'"
        ),
        // Only sent when the node's launcher accepts --model (codex_takes_model).
        TermKind::Codex => format!(
            "command -v codex >/dev/null 2>&1 || {{ echo 'codex: not installed in this workspace' >&2; exit 127; }}; codex --model '{model}'"
        ),
    };
    let cd = workspace_cd(workspace);
    // Login profiles may change directory. Re-enter the checked project after
    // loading them, before starting either agent.
    Ok(format!("{cd}; exec \"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&format!("{cd}; {script}"))))
}

/// The model as the node launcher takes it. The gateway lists Codex models as
/// `codex/<id>`; the node `codex --model` expects the bare `<id>`.
pub fn launcher_model(kind: TermKind, model: &str) -> &str {
    match kind {
        TermKind::Codex => model.strip_prefix("codex/").unwrap_or(model),
        _ => model,
    }
}

fn checked_terminal_model<'a>(kind: TermKind, model: Option<&'a str>, tab: &str) -> Result<Option<&'a str>, &'static str> {
    let model = model.filter(|m| !m.is_empty());
    if model.is_some_and(|m| !model_matches_agent(kind, m)) {
        return Err("model");
    }
    if tab.is_empty() || tab.len() > 64 || !tab.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return Err("tab");
    }
    Ok(model)
}

/// Enter a native-resolved project through an fd-relative, no-symlink guard.
/// The renderer supplies neither a command nor a path to this builder.
/// The project guard's fixed argv after its source: base, target, kind, model.
pub fn project_guard_args(base: &str, target: &str, kind: &str, model: &str) -> [String; 4] {
    [base.to_string(), target.to_string(), kind.to_string(), model.to_string()]
}

/// Project launch that continues the agent's last conversation (model change in a running tab).
pub fn terminal_project_command_resume(base: &str, target: &str, kind: TermKind, model: Option<&str>, tab: &str, resume: Option<&str>) -> Result<String, &'static str> {
    let Some(resume) = resume.filter(|r| !r.is_empty() && kind != TermKind::Shell) else { return terminal_project_command(base, target, kind, model, tab) };
    if !valid_resume(resume) { return Err("resume"); }
    let extra = if resume == "last" { "resume".to_string() } else { format!("resume:{resume}") };
    let model = launcher_model(kind, checked_terminal_model(kind, model, tab)?.unwrap_or(""));
    let cli = if kind == TermKind::Claude { "claude" } else { "codex" };
    let guard = |agent: &str, selected: &str, extra: Option<&str>| {
        let mut args: Vec<String> = project_guard_args(base, target, agent, selected).to_vec();
        if let Some(e) = extra { args.push(e.to_string()); }
        format!("python3 -I -c {} {}", shell_quote(include_str!("project_guard.py")), args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "))
    };
    let script = format!("exec {}", guard(cli, model, Some(&extra)));
    Ok(format!("\"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&script)))
}

pub fn terminal_project_command(base: &str, target: &str, kind: TermKind, model: Option<&str>, tab: &str) -> Result<String, &'static str> {
    let model = launcher_model(kind, checked_terminal_model(kind, model, tab)?.unwrap_or(""));
    let cli = match kind { TermKind::Claude => "claude", TermKind::Codex => "codex", TermKind::Shell => "shell" };
    let guard = |agent: &str, selected: &str| format!("python3 -I -c {} {}", shell_quote(include_str!("project_guard.py")),
        project_guard_args(base, target, agent, selected).iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "));
    // Profile loading comes before the guard. After the agent exits, the
    // readable terminal stays in the same checked project, or closes safely.
    // Agents replace the shell (exec): no prompt is ever left in a Claude/Codex tab.
    let script = if kind == TermKind::Shell { format!("exec {}", guard("shell", "")) } else { format!("exec {}", guard(cli, model)) };
    Ok(format!("\"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&script)))
}

/// Allowed image types for paste, with the file extension used in the workspace.
pub fn image_extension(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub const MAX_PASTE_BYTES: usize = 20 * 1024 * 1024;

/// Remote command that stores stdin as `~/.openwises/paste/<date>/<name>` (owner
/// only) and prints the absolute path.
pub fn paste_command(date: &str, name: &str) -> Result<String, &'static str> {
    let ok_date = date.len() == 10 && date.bytes().all(|c| c.is_ascii_digit() || c == b'-');
    let ok_name = !name.is_empty() && name.len() <= 80 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) && !name.starts_with('.');
    if !ok_date || !ok_name {
        return Err("name");
    }
    Ok(format!("umask 077; d=\"$HOME/.openwises/paste/{date}\"; mkdir -p \"$d\" && cat > \"$d/{name}\" && printf 'openwises:path:%s\\n' \"$d/{name}\""))
}

/// 0.3.58 local-first: a conversation without a folder runs in its own empty,
/// private scratch folder on the node (`~/.openwises/scratch/<conversation>`), never in
/// ~/workspace. The home is the parent of the seat's workspace path. None for an id that
/// is not a plain conversation id (letters and digits, at most 40).
pub fn scratch_root(workspace: &str, conv: &str) -> Option<String> {
    if conv.is_empty() || conv.len() > 40 || !conv.bytes().all(|c| c.is_ascii_alphanumeric()) { return None; }
    let ws = workspace.trim_end_matches('/');
    let (home, _) = ws.rsplit_once('/')?;
    if home.is_empty() || !home.starts_with('/') { return None; }
    Some(format!("{home}/.openwises/scratch/{conv}"))
}

/// Shell prefix that creates the scratch folder (owner only) before the terminal command cds into it.
pub fn scratch_prefix(dir: &str) -> String {
    // The new folder is marked trusted for Claude Code (else every new chat opens on its trust question).
    format!("(umask 077; mkdir -p -- {d}) 2>/dev/null; python3 -I -c {} {d} 2>/dev/null; ", shell_quote(include_str!("scratch_trust.py")), d = shell_quote(dir))
}

/// 0.3.58: a pasted image goes into the conversation's own temporary folder on the node
/// (`~/.openwises/scratch/<conversation>/.paste/<name>`), never into the user's folder or ~/workspace.
pub fn paste_command_for(conv: &str, name: &str) -> Result<String, &'static str> {
    let ok_conv = !conv.is_empty() && conv.len() <= 40 && conv.bytes().all(|c| c.is_ascii_alphanumeric());
    let ok_name = !name.is_empty() && name.len() <= 80 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) && !name.starts_with('.');
    if !ok_conv || !ok_name {
        return Err("name");
    }
    Ok(format!("umask 077; d=\"$HOME/.openwises/scratch/{conv}/.paste\"; mkdir -p \"$d\" && cat > \"$d/{name}\" && printf 'openwises:path:%s\\n' \"$d/{name}\""))
}

/// 0.3.58 local-first: a file dropped on a conversation without a folder goes into that
/// conversation's scratch folder on the node (its working directory), never ~/workspace.
/// An existing name is kept: the new file gets a time prefix. Prints the absolute path.
pub fn drop_command(conv: &str, name: &str) -> Result<String, &'static str> {
    let ok_conv = !conv.is_empty() && conv.len() <= 40 && conv.bytes().all(|c| c.is_ascii_alphanumeric());
    let ok_name = !name.is_empty() && name.len() <= 120 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-+@".contains(&c)) && !name.starts_with('.');
    if !ok_conv || !ok_name {
        return Err("name");
    }
    Ok(format!("umask 077; d=\"$HOME/.openwises/scratch/{conv}\"; mkdir -p \"$d\" && f=\"$d/{name}\" && {{ [ ! -e \"$f\" ] || f=\"$d/$(date +%H%M%S)-{name}\"; }} && cat > \"$f\" && printf 'openwises:path:%s\\n' \"$f\""))
}

/// A dropped file's name as stored on the node: letters, digits and . _ - + @ kept, anything
/// else (spaces, CJK, quotes) becomes '_'; never hidden, at most 120 bytes.
pub fn safe_drop_name(name: &str) -> String {
    let mut n: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-+@".contains(c) { c } else { '_' }).collect();
    while n.starts_with('.') { n.remove(0); }
    if n.is_empty() { n = "file".into(); }
    n.chars().rev().take(120).collect::<Vec<_>>().into_iter().rev().collect()
}

pub fn parse_paste_path(stdout: &str) -> Option<String> {
    stdout.lines().find_map(|l| l.strip_prefix("openwises:path:")).map(|s| s.trim().to_string()).filter(|s| s.starts_with('/') && !s.contains('\0'))
}

/// Reads the node's usage file for this account, if the node writes one.
pub const USAGE_COMMAND: &str = "cat \"$HOME/.openwises/usage.json\" 2>/dev/null | head -c 65536";

/// System OpenSSH tool locations (never a shell, never PATH search on Windows).
pub fn tool_candidates(name: &str) -> Vec<PathBuf> {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").ok().filter(|r| r.len() > 2 && r.as_bytes()[1] == b':').unwrap_or_else(|| "C:\\Windows".into());
        vec![PathBuf::from(format!("{root}\\System32\\OpenSSH\\{name}.exe"))]
    } else {
        ["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"].iter().map(|d| Path::new(d).join(name)).collect()
    }
}

pub fn find_tool(name: &str) -> Option<PathBuf> {
    tool_candidates(name).into_iter().find(|p| p.is_file())
}

/// The minimal environment handed to ssh (keeps the agent socket for agent-held keys).
pub fn child_env() -> Vec<(String, String)> {
    // Win32-OpenSSH needs the normal Windows session variables (it can exit 255
    // without a message otherwise); keep the user's whole environment there.
    #[cfg(windows)]
    {
        std::env::vars().filter(|(k, _)| !k.eq_ignore_ascii_case("SSH_ASKPASS") && !k.eq_ignore_ascii_case("DISPLAY")).collect()
    }
    #[cfg(not(windows))]
    {
        let mut out = Vec::new();
        for n in ["PATH", "HOME", "USER", "LOGNAME", "USERPROFILE", "SystemRoot", "SYSTEMROOT", "WINDIR", "TEMP", "TMP", "SSH_AUTH_SOCK", "LANG"] {
            if let Ok(v) = std::env::var(n) {
                out.push((n.to_string(), v));
            }
        }
        out
    }
}

#[cfg(test)]
mod single_holder_tests {
    #[test]
    fn prefix_only_for_real_ids() {
        assert!(super::single_holder_prefix("last").is_empty());
        assert!(super::single_holder_prefix("x; rm -rf ~").is_empty());
        let p = super::single_holder_prefix("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b");
        assert!(p.contains("pgrep -u \"$(id -u)\" -f '[r]esume 0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b'"));
    }
    /// Really ends an older process of the same session, keeps others and the caller itself.
    #[cfg(target_os = "linux")]
    #[test]
    fn ends_the_stale_process_only() {
        let id = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
        let mut stale = std::process::Command::new("bash").args(["-c", &format!("exec -a 'codex resume {id}' sleep 30")]).spawn().unwrap();
        let mut other = std::process::Command::new("bash").args(["-c", "exec -a 'codex resume 0199a1b2-0000-7e5f-8a9b-0c1d2e3f4a5b' sleep 30"]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let out = std::process::Command::new("sh").args(["-c", &format!("{}echo alive", super::single_holder_prefix(id))]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "alive");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(stale.try_wait().unwrap().is_some(), "the stale process was ended");
        assert!(other.try_wait().unwrap().is_none(), "another session is untouched");
        let _ = other.kill(); let _ = other.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{SshInfo, SshKeyInfo};

    const ED: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

    fn ws(host: &str, port: u16, user: &str, path: &str) -> Workspace {
        Workspace { ssh: SshInfo { host: host.into(), port, username: user.into() }, workspace_path: path.into(), ssh_key: SshKeyInfo::default(), ..Default::default() }
    }

    #[test]
    fn endpoint_validation() {
        assert!(Endpoint::from_workspace(&ws("ssh.node.example", 22, "u_mk_01", "/home/u_mk_01/workspace/")).is_ok());
        assert_eq!(Endpoint::from_workspace(&ws("-oProxyCommand=x", 22, "u", "/w")), Err("host"));
        assert_eq!(Endpoint::from_workspace(&ws("a b", 22, "u", "/w")), Err("host"));
        assert_eq!(Endpoint::from_workspace(&ws("h.example", 0, "u", "/w")), Err("port"));
        assert_eq!(Endpoint::from_workspace(&ws("h.example", 22, "Root", "/w")), Err("user"));
        assert_eq!(Endpoint::from_workspace(&ws("h.example", 22, "u", "/w/../etc")), Err("workspace"));
        assert_eq!(Endpoint::from_workspace(&ws("h.example", 22, "u", "relative")), Err("workspace"));
        assert!(valid_host("10.0.0.1") && valid_host("::1") && valid_host("node-1.example.com."));
        assert!(!valid_host("999.1.1.1") && !valid_host("a..b") && !valid_host("a_b.example"));
        let ep = Endpoint::from_workspace(&ws("h.example", 2222, "u", "/w/")).unwrap();
        assert_eq!(ep.workspace, "/w");
        assert_eq!(ep.known_host_name(), "[h.example]:2222");
        assert_eq!(known_host_name("h", 22), "h");
    }

    #[test]
    fn quoting_survives_a_real_shell() {
        for s in ["plain", "it's", "a b; rm -rf /", "$(id) `x` \"q\"", "\\n"] {
            let out = std::process::Command::new("/bin/sh").arg("-c").arg(format!("printf %s {}", shell_quote(s))).output();
            if let Ok(out) = out {
                assert_eq!(String::from_utf8_lossy(&out.stdout), s);
            }
        }
    }

    #[test]
    fn fingerprints_and_key_lines() {
        let k = parse_key_line(&format!("ssh-ed25519 {ED} me@laptop")).unwrap();
        assert!(k.fingerprint.starts_with("SHA256:") && k.fingerprint.len() == 50);
        assert_eq!(parse_key_line(&format!("[h]:2222 ssh-ed25519 {ED}")).unwrap().fingerprint, k.fingerprint);
        assert!(parse_key_line("ssh-dss AAAA").is_none());
        assert!(parse_key_line("garbage").is_none());
        let scanned = parse_keyscan(&format!("# h:22 SSH-2.0\nh ssh-ed25519 {ED}\nh ssh-ed25519 {ED}\n"));
        assert_eq!(scanned.len(), 1);
    }

    #[test]
    fn pinned_host_keys() {
        let k = parse_key_line(&format!("ssh-ed25519 {ED}")).unwrap();
        let pin = |fp: &str, t: &str| HostKey { key_type: t.into(), sha256: fp.into() };
        assert_eq!(pin_decision(&[k.clone()], &[pin(&k.fingerprint, "ssh-ed25519")]), PinDecision::Trusted(vec![k.clone()]));
        assert_eq!(pin_decision(&[k.clone()], &[pin(&k.fingerprint, "")]), PinDecision::Trusted(vec![k.clone()]));
        assert_eq!(pin_decision(&[k.clone()], &[pin("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU", "ssh-ed25519")]), PinDecision::Mismatch);
        assert_eq!(pin_decision(&[k.clone()], &[pin(&k.fingerprint, "ssh-rsa")]), PinDecision::Mismatch);
        assert_eq!(pin_decision(&[k.clone()], &[]), PinDecision::AskUser(vec![k.clone()]));
    }

    #[test]
    fn app_known_hosts_add_forget_and_symlink_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let kh = AppKnownHosts::new(dir.path().join("sub/known_hosts"));
        let k = parse_key_line(&format!("ssh-ed25519 {ED}")).unwrap();
        assert!(kh.keys_for("[h]:2222").unwrap().is_empty());
        kh.add("[h]:2222", &[k.clone()]).unwrap();
        kh.add("[h]:2222", &[k.clone()]).unwrap();
        kh.add("other", &[k.clone()]).unwrap();
        assert_eq!(kh.keys_for("[h]:2222").unwrap(), vec![k.clone()]);
        assert_eq!(std::fs::read_to_string(&kh.file).unwrap().lines().count(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&kh.file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        kh.forget("[h]:2222").unwrap();
        assert!(kh.keys_for("[h]:2222").unwrap().is_empty());
        assert_eq!(kh.keys_for("other").unwrap().len(), 1);
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&kh.file, &link).unwrap();
            assert!(AppKnownHosts::new(link).keys_for("other").is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn local_key_by_fingerprint_without_reading_private_keys() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir(&ssh).unwrap();
        std::fs::write(ssh.join("id_gateway.pub"), format!("ssh-ed25519 {ED} x\n")).unwrap();
        // Private half: content is irrelevant (never read); write-only mode proves it.
        std::fs::write(ssh.join("id_gateway"), "not read").unwrap();
        std::fs::set_permissions(ssh.join("id_gateway"), std::fs::Permissions::from_mode(0o200)).unwrap();
        let fp = parse_key_line(&format!("ssh-ed25519 {ED}")).unwrap().fingerprint;
        match find_local_key(home.path(), &fp) {
            KeyLookup::Found(k) => assert_eq!(k.name, "id_gateway"),
            other => panic!("{other:?}"),
        }
        assert_eq!(find_local_key(home.path(), "SHA256:none"), KeyLookup::Missing);
        std::fs::set_permissions(ssh.join("id_gateway"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(find_local_key(home.path(), &fp), KeyLookup::Permissions(_)));
    }

    #[test]
    fn hardened_arguments() {
        let ep = Endpoint { host: "h.example".into(), port: 2222, user: "u_1".into(), workspace: "/w".into(), proxy_port: 0 };
        let a = ssh_args(&ep, &SshFiles { key: Path::new("/home/me/.ssh/id_openwises"), known_hosts: Path::new("/data/known_hosts") }, "true", false).unwrap();
        let joined = a.join(" ");
        for must in ["BatchMode=yes", "StrictHostKeyChecking=yes", "UserKnownHostsFile=\"/data/known_hosts\"", "IdentitiesOnly=yes", "ForwardAgent=no", "ClearAllForwardings=yes", "PermitLocalCommand=no", "UpdateHostKeys=no"] {
            assert!(joined.contains(must), "{must}");
        }
        assert_eq!(a[0], "-T");
        let dd = a.iter().position(|x| x == "--").unwrap();
        assert_eq!(&a[dd + 1..], &["h.example".to_string(), "true".to_string()]);
        assert_eq!(ssh_args(&ep, &SshFiles { key: Path::new("/k"), known_hosts: Path::new("/a\"b") }, "x", true), Err("path"));
        let tty = ssh_args(&ep, &SshFiles { key: Path::new("/k"), known_hosts: Path::new("/kh") }, "x", true).unwrap();
        assert_eq!(tty[0], "-tt");
    }

    #[test]
    fn forward_arguments() {
        let ep = Endpoint { host: "h.example".into(), port: 22, user: "u".into(), workspace: "/w".into(), proxy_port: 0 };
        let f = SshFiles { key: Path::new("/k"), known_hosts: Path::new("/kh") };
        let a = forward_args(&ep, &f, 40001, "127.0.0.1", 8080).unwrap();
        assert_eq!(a[0], "-N");
        assert!(a.windows(2).any(|w| w[0] == "-L" && w[1] == "127.0.0.1:40001:127.0.0.1:8080"));
        assert!(a.contains(&"BatchMode=yes".to_string()) && a.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(!a.iter().any(|x| x == "ClearAllForwardings=yes"));
        assert_eq!(a.last().unwrap(), "h.example");
        assert_eq!(a[a.len() - 2], "--");
        for w in a.windows(2) {
            assert!(!(w[0] == "-o" && w[1].starts_with('-')), "dangling -o");
        }
        assert!(forward_args(&ep, &f, 1, "-oProxy", 1).is_err());
    }

    #[test]
    fn stderr_classification() {
        assert_eq!(classify("@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@"), "host_key_changed");
        assert_eq!(classify("No ED25519 host key is known for [h]:22 and you have requested strict checking.\nHost key verification failed."), "host_key_unknown");
        assert_eq!(classify("u@h: Permission denied (publickey)."), "auth_failed");
        assert_eq!(classify("ssh: connect to host h port 22: Connection refused"), "disconnected");
        assert_eq!(classify("WARNING: UNPROTECTED PRIVATE KEY FILE!"), "key_permissions");
        assert_eq!(classify("something odd"), "failed");
    }

    #[test]
    fn remote_commands() {
        assert!(check_command("/w/it's").contains("'/w/it'\\''s'"));
        assert_eq!(parse_check("motd\nopenwises:ready\n"), Some("ready"));
        assert_eq!(parse_check("openwises:workspace_missing"), Some("workspace_missing"));
        assert_eq!(parse_check("openwises:readyX"), None);
        // 0.3.58: no workspace on the node is not a connection problem.
        #[cfg(unix)]
        {
            let home = tempfile::tempdir().unwrap();
            let ro = home.path().join("ro"); std::fs::create_dir(&ro).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
            for ws in [home.path().join("workspace"), ro.join("workspace")] {
                let out = std::process::Command::new("/bin/sh").arg("-c").arg(check_command(ws.to_str().unwrap())).output().unwrap();
                assert_eq!(parse_check(&String::from_utf8_lossy(&out.stdout)), Some("ready"), "{}", ws.display());
            }
            assert!(home.path().join("workspace").is_dir(), "a missing workspace is made when it can be");
        }
        let c = terminal_command("/w", TermKind::Claude);
        assert!(c.starts_with("cd -- '/w'") && c.contains("exec claude"));
        assert!(terminal_command("/w", TermKind::Codex).contains("exec codex"));
        // An agent tab never falls back to a shell: the agent replaces the login
        // shell (exec) on every path, so its exit ends the session.
        for c in [terminal_command("/w", TermKind::Codex), terminal_command("/w", TermKind::Claude),
                  terminal_command_for("/w", TermKind::Codex, Some("codex/gpt-6.2"), "t1").unwrap(),
                  terminal_command_for("/w", TermKind::Claude, Some("claude-opus-5-5"), "t1").unwrap(),
                  terminal_command_resume("/w", TermKind::Codex, None, "t1", Some("last")).unwrap(),
                  terminal_project_command("/w", "/w/p", TermKind::Codex, None, "t1").unwrap(),
                  terminal_project_command_resume("/w", "/w/p", TermKind::Claude, None, "t1", Some("last")).unwrap()] {
            assert!(!c.contains("-l\"") && !c.ends_with("-l") && !c.contains("'shell'"), "a shell follows the agent: {c}");
            assert!(c.contains("exec \"${SHELL:-/bin/sh}\" -lc") || c.contains("exec python3"), "{c}");
        }
        assert!(terminal_command("/w", TermKind::Shell).ends_with("-l"));
        let p = paste_command("2026-11-11", "paste-153012-ab12.png").unwrap();
        assert!(p.contains(".openwises/paste/2026-11-11") && p.starts_with("umask 077"));
        assert!(paste_command("2026-11-11", "../x").is_err());
        assert!(paste_command("2026-11-11", ".hidden").is_err());
        assert!(paste_command("x; rm", "a.png").is_err());
        assert_eq!(parse_paste_path("openwises:path:/home/u/.openwises/paste/2026-11-11/a.png\n").as_deref(), Some("/home/u/.openwises/paste/2026-11-11/a.png"));
        assert_eq!(image_extension("image/png"), Some("png"));
        assert_eq!(image_extension("text/html"), None);
    }

    #[test]
    fn selected_model_requires_fresh_seat_membership_and_agent_capability() {
        let catalog = "openwises:codex:OpenWises launcher accepts: --model\nopenwises:models:[\"codex/gpt-6.1-sol\",\"claude/sonnet\"]";
        assert!(allowed_terminal_selection(TermKind::Codex, "codex/gpt-6.1-sol", catalog));
        assert!(!allowed_terminal_selection(TermKind::Claude, "codex/gpt-6.1-sol", catalog));
        assert!(!allowed_terminal_selection(TermKind::Codex, "claude/sonnet", catalog));
        assert!(!allowed_terminal_selection(TermKind::Codex, "codex/not-in-seat", catalog));
        assert!(!allowed_terminal_selection(TermKind::Codex, "codex/gpt-6.1-sol", "openwises:models:[]"));
        assert!(!allowed_terminal_selection(TermKind::Codex, "codex/gpt-6.1-sol", "failed"));
    }

    #[test]
    fn model_rules() {
        assert!(valid_model("claude-sonnet-4-5") && valid_model("qwen/qwen3-coder:free") && valid_model("gpt-5.1"));
        assert!(!valid_model("a'b") && !valid_model("a b") && !valid_model("$(id)") && !valid_model("a\"b") && !valid_model(""));
        assert_eq!(model_note("deepseek-r1"), Some("chat_only"));
        assert_eq!(model_note("vendor/QwQ-32B"), Some("chat_only"));
        assert_eq!(model_note("claude-sonnet-4-5"), None);
        assert_eq!(model_note("something-new"), None);
        assert_eq!(parse_models("motd\nopenwises:models:[\"b\",\"a\",null,\"bad id\",\"a\"]\n"), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(parse_models("openwises:no_gateway\n"), None);
        assert_eq!(parse_models("garbage"), None);
        assert!(terminal_command_for("/w", TermKind::Claude, Some("x'y"), "t1").is_err());
        assert!(terminal_command_for("/w", TermKind::Claude, Some("m"), "../x").is_err());
        assert_eq!(terminal_command_for("/w", TermKind::Codex, None, "t1").unwrap(), terminal_command("/w", TermKind::Codex));
        for model in ["claude/claude-fable-5-2", "claude-sonnet-4-5"] {
            assert!(model_matches_agent(TermKind::Claude, model));
            assert!(!model_matches_agent(TermKind::Codex, model));
        }
        for model in ["codex/gpt-6.1-sol", "gpt-6.1-sol", "openai/gpt-5.1", "o3", "o4-mini"] {
            assert!(model_matches_agent(TermKind::Codex, model));
            assert!(!model_matches_agent(TermKind::Claude, model));
        }
        for model in ["qwen/qwen3-coder:free", "glm-4.6", "deepseek/deepseek-chat", "gemini/gemini-2.5-pro", "kimi/kimi-k2"] {
            assert!(model_matches_agent(TermKind::Claude, model), "claude accepts third-party {model}");
            assert!(model_matches_agent(TermKind::Codex, model), "codex shape accepts third-party {model}");
        }
        for model in ["claude/", "codex/", "/bad", "a//b", "openai/claude-sonnet-4-5"] {
            assert!(!model_matches_agent(TermKind::Claude, model), "claude rejects malformed {model}");
            assert!(!model_matches_agent(TermKind::Codex, model), "codex rejects malformed {model}");
        }
        let cat_old = "openwises:codex:OpenWises launcher accepts: --model\nopenwises:models:[\"codex/gpt-6.1-sol\",\"deepseek/deepseek-chat\",\"gemini/gemini-2.5-pro\"]";
        assert!(allowed_terminal_selection(TermKind::Claude, "deepseek/deepseek-chat", cat_old));
        assert!(allowed_terminal_selection(TermKind::Claude, "gemini/gemini-2.5-pro", cat_old));
        assert!(!allowed_terminal_selection(TermKind::Codex, "deepseek/deepseek-chat", cat_old), "older node codex launcher rejects non-codex models");
        let cat_new = "openwises:codex:OpenWises launcher accepts: --model --model-any\nopenwises:models:[\"codex/gpt-6.1-sol\",\"deepseek/deepseek-chat\"]";
        assert!(allowed_terminal_selection(TermKind::Codex, "deepseek/deepseek-chat", cat_new), "node with --model-any accepts third-party models in codex");
        assert!(terminal_command_for("/w", TermKind::Codex, Some("claude/claude-sonnet-4-5"), "t1").is_err());
        assert!(terminal_command_for("/w", TermKind::Claude, Some("codex/gpt-6.1-sol"), "t1").is_err());
    }

    /// Runs the generated per-tab launchers in a real shell with stub CLIs that
    /// report what they received: model env/flags, the temp Codex config, that
    /// the user's own config dirs are untouched, that the key appears in no
    /// command line, and that the temp folder is removed afterwards.
    #[cfg(unix)]
    #[test]
    fn per_tab_model_launchers_in_a_real_shell() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let bin = h.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        std::fs::write(h.join(".codex/config.toml"), "# user's own\n").unwrap();
        let ws = h.join("项目 O'Clock");
        std::fs::create_dir_all(&ws).unwrap();
        let out = h.join("out");
        let stub = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub("claude", &format!("{{ echo \"cwd=$PWD\"; echo \"args=$*\"; echo \"model=$ANTHROPIC_MODEL\"; echo \"haiku=$ANTHROPIC_DEFAULT_HAIKU_MODEL\"; for a in \"$@\"; do [ -f \"$a\" ] && cat \"$a\"; done; tr '\\0' ' ' < /proc/$$/cmdline; echo; }} > {}", out.join("claude.txt").display()));
        stub("codex", &format!("{{ echo \"cwd=$PWD\"; echo \"home=$CODEX_HOME\"; echo \"args=$*\"; }} > {}", out.join("codex.txt").display()));
        std::fs::create_dir_all(&out).unwrap();
        // Login environment as the node writes it (~/.profile).
        let key = "owk_SECRET_TEST_KEY_123";
        std::fs::write(h.join(".profile"), format!("export PATH={}:$PATH\nexport ANTHROPIC_BASE_URL=https://gw.example\nexport ANTHROPIC_API_KEY={key}\nexport OPENAI_BASE_URL=https://gw.example/v1\nexport OPENAI_API_KEY={key}\ncd \"$HOME\"\n", bin.display())).unwrap();
        let run = |cmd: String| {
            // Strip the trailing interactive shell for the test.
            // Agent commands end with the agent itself (no shell after it).
            assert!(!cmd.contains(key));
            let st = std::process::Command::new("/bin/sh").arg("-c").arg(&cmd).env_clear().env("HOME", h).env("SHELL", "/bin/sh").env("PATH", "/usr/bin:/bin").status().unwrap();
            assert!(st.success(), "{cmd}");
        };
        run(terminal_command_for(ws.to_str().unwrap(), TermKind::Claude, Some("claude/claude-sonnet-4-5"), "tab1").unwrap());
        let c = std::fs::read_to_string(out.join("claude.txt")).unwrap();
        // The model goes as an argument; nothing else is set for the node's claude.
        assert!(c.contains("args=--model claude/claude-sonnet-4-5") && c.contains("model=\n") && c.contains(&format!("cwd={}", ws.display())) && !c.contains(key), "{c}");

        // Codex: --model as an argument, no CODEX_HOME.
        run(terminal_command_for(ws.to_str().unwrap(), TermKind::Codex, Some("codex/gpt-6.1-sol"), "tab2").unwrap());
        let x = std::fs::read_to_string(out.join("codex.txt")).unwrap();
        assert!(x.contains("home=\n") && x.contains("args=--model gpt-6.1-sol\n") && x.contains(&format!("cwd={}", ws.display())) && !x.contains(key), "{x}");
        assert!(codex_takes_model("openwises:codex:OpenWises launcher accepts: --model\nopenwises:models:[]"));
        assert!(!codex_takes_model("openwises:codex:Usage: codex [OPTIONS]\nopenwises:models:[]"));
        assert!(!codex_takes_model("openwises:codex:Codex CLI\nopenwises:codex:Usage: codex [OPTIONS] [PROMPT]\nopenwises:codex:  -m, --model <MODEL>\nopenwises:codex:          Model the agent should use"));
        assert!(!codex_takes_model("openwises:codex:Some other CLI\nopenwises:codex:  -m, --model <MODEL>"));
        assert!(!codex_takes_model("openwises:codex:Codex CLI\nopenwises:codex:example: --model <MODEL>"));
        assert!(!codex_takes_model("openwises:codex:OpenWises launcher accepts: --model-unavailable"));
        assert!(!h.join(".openwises/term/tab1").exists() && !h.join(".openwises/term/tab2").exists());
        assert_eq!(std::fs::read_to_string(h.join(".codex/config.toml")).unwrap(), "# user's own\n");
    }

    #[cfg(unix)]
    #[test]
    fn missing_project_never_runs_an_agent_in_home() {
        let home = tempfile::tempdir().unwrap();
        let command = terminal_command_for(home.path().join("missing").to_str().unwrap(), TermKind::Codex, Some("codex/gpt-6.1-sol"), "t1").unwrap();
        assert!(!command.contains("|| cd"));
        let output = std::process::Command::new("/bin/sh").arg("-c").arg(command)
            .env_clear().env("HOME", home.path()).env("SHELL", "/bin/sh").env("PATH", "/usr/bin:/bin").output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("workspace unavailable"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("codex: not installed"));
    }

    #[cfg(unix)]
    #[test]
    fn guarded_project_launch_uses_the_picked_root_and_rejects_symlinks() {
        use std::os::unix::{fs::PermissionsExt, fs::symlink};
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let base = root.join("workspace");
        let project = base.join("项目 O'Clock");
        let bin = root.join("bin");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let output = root.join("cwd.txt");
        let stub = bin.join("codex");
        std::fs::write(&stub, format!("#!/bin/sh\npwd -P > {}\nprintf '%s\\n' \"$*\" >> {}\n", shell_quote(output.to_str().unwrap()), shell_quote(output.to_str().unwrap()))).unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join(".profile"), format!("export PATH={}:$PATH\ncd \"$HOME\"\n", shell_quote(bin.to_str().unwrap()))).unwrap();
        let run = |target: &std::path::Path| {
            let command = terminal_project_command(base.to_str().unwrap(), target.to_str().unwrap(), TermKind::Codex, Some("codex/gpt-6.1-sol"), "tab1").unwrap();
            std::process::Command::new("/bin/sh").arg("-c").arg(command)
                .env_clear().env("HOME", &root).env("SHELL", "/bin/sh").env("PATH", "/usr/local/bin:/usr/bin:/bin").output().unwrap()
        };
        assert!(run(&project).status.success());
        let actual = std::fs::read_to_string(&output).unwrap();
        assert!(actual.starts_with(&format!("{}\n", project.canonicalize().unwrap().display())) && actual.contains("--model gpt-6.1-sol\n"));
        std::fs::remove_file(&output).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        let link = base.join("linked");
        symlink(&outside, &link).unwrap();
        let missing = base.join("missing");
        for refused in [&link, &missing, &outside] {
            assert!(!run(refused).status.success());
            assert!(!output.exists(), "a refused project launched an agent");
        }
    }

    #[test]
    fn every_launch_path_passes_the_selected_model_to_the_launcher() {
        // Plain workspace path (toolbar without a project).
        let c = terminal_command_for("/w", TermKind::Codex, Some("codex/gpt-6.1-terra"), "t1").unwrap();
        assert!(c.contains("--model") && c.contains("gpt-6.1-terra"), "{c}");
        assert!(!c.contains("codex/gpt-6.1-terra"), "{c}");
        let c = terminal_command_for("/w", TermKind::Claude, Some("claude-opus-5-5"), "t1").unwrap();
        assert!(c.contains("claude-opus-5-5"), "{c}");
        // Project path (fd-relative guard): the model is the last guard argument.
        let c = terminal_project_command("/w", "/w/p", TermKind::Codex, Some("codex/gpt-6.1-terra"), "t1").unwrap();
        assert!(c.contains("gpt-6.1-terra") && !c.contains("codex/gpt-6.1-terra"), "{c}");
        let c = terminal_project_command("/w", "/w/p", TermKind::Claude, Some("claude-opus-5-5"), "t1").unwrap();
        assert!(c.contains("claude-opus-5-5"), "{c}");
        // Exact wrapper argv for a project Codex launch with a model: the agent
        // guard gets kind=codex and the bare model, then the shell guard follows.
        let c = terminal_project_command("/home/u/workspace", "/home/u/workspace/Downloads", TermKind::Codex, Some("codex/gpt-6.1-terra"), "t1").unwrap();
        let q = |v: &[String; 4]| v.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
        let agent = q(&project_guard_args("/home/u/workspace", "/home/u/workspace/Downloads", "codex", "gpt-6.1-terra"));
        assert!(c.contains(&shell_quote(&agent)[1..shell_quote(&agent).len() - 1]) || c.contains(&agent.replace('\'', "'\\''")), "{c}");
        assert!(!c.contains("'shell'"), "no shell guard after the agent: {c}");
        // Model change in a running tab: continue the conversation on the new model.
        let c = terminal_command_resume("/w", TermKind::Codex, Some("codex/gpt-6.2-sol"), "t1", Some("last")).unwrap();
        assert!(c.contains("codex") && c.contains("resume") && c.contains("--last") && c.contains("gpt-6.2-sol") && !c.contains("codex/gpt"), "{c}");
        let c = terminal_command_resume("/w", TermKind::Claude, Some("claude-opus-5-5"), "t1", Some("last")).unwrap();
        assert!(c.contains("--continue") && c.contains("claude-opus-5-5"), "{c}");
        let c = terminal_project_command_resume("/w", "/w/p", TermKind::Codex, Some("codex/gpt-6.2-sol"), "t1", Some("last")).unwrap();
        assert!(c.contains("gpt-6.2-sol") && c.contains("resume") && c.contains("/w/p"), "{c}");
        assert_eq!(terminal_command_resume("/w", TermKind::Codex, None, "t1", None).unwrap(), terminal_command_for("/w", TermKind::Codex, None, "t1").unwrap());
        // Reopening a stored conversation by id.
        let c = terminal_command_resume("/w", TermKind::Codex, Some("codex/gpt-6.2-sol"), "t1", Some("0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a")).unwrap();
        assert!(c.contains("resume") && c.contains("0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a") && !c.contains("--last"), "{c}");
        let c = terminal_command_resume("/w", TermKind::Claude, None, "t1", Some("6c1f0a3e-1111-4222-8333-944455556666")).unwrap();
        assert!(c.contains("--resume") && c.contains("6c1f0a3e-1111-4222-8333-944455556666"), "{c}");
        let c = terminal_project_command_resume("/w", "/w/p", TermKind::Codex, None, "t1", Some("0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a")).unwrap();
        assert!(c.contains("resume:0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a"), "{c}");
        assert!(terminal_command_resume("/w", TermKind::Codex, None, "t1", Some("x; rm -rf /")).is_err());
        // Claude permission mode: only the offered modes, Claude only, default sends nothing.
        let c = terminal_command_opts("/w", TermKind::Claude, None, "t1", Some("6c1f0a3e-1111-4222-8333-944455556666"), Some("plan")).unwrap();
        assert!(c.contains("--permission-mode") && c.contains("plan") && c.contains("--resume"), "{c}");
        assert_eq!(terminal_command_opts("/w", TermKind::Claude, None, "t1", None, Some("default")).unwrap(), terminal_command_resume("/w", TermKind::Claude, None, "t1", None).unwrap());
        assert!(!terminal_command_opts("/w", TermKind::Codex, None, "t1", None, Some("bypassPermissions")).unwrap().contains("permission"));
        assert!(terminal_command_opts("/w", TermKind::Claude, None, "t1", None, Some("auto")).is_err());
        assert!(terminal_command_opts("/w", TermKind::Claude, None, "t1", None, Some("plan; rm")).is_err());
        let c = terminal_project_command_opts("/w", "/w/p", TermKind::Claude, Some("claude-opus-5-5"), "t1", None, Some("bypassPermissions")).unwrap();
        assert!(c.contains("perm:bypassPermissions") && c.contains("/w/p"), "{c}");
        let d = terminal_project_command_full("/w", "/w/p", TermKind::Claude, None, "t", Some("last"), None, Some("/run/user/1/ow-desk/ab12.json")).unwrap();
        assert!(d.contains("mcp:/run/user/1/ow-desk/ab12.json") && d.contains("resume"), "{d}");
        let p = terminal_command_full("/w", TermKind::Claude, None, "t", None, Some("acceptEdits"), Some("/home/u/.openwises/run/ow-desk/ab12.json")).unwrap();
        assert!(p.contains("--mcp-config") && p.contains("mcp__ow_desk") && p.contains("--permission-mode"), "{p}");
        assert_eq!(terminal_command_full("/w", TermKind::Claude, None, "t", None, None, Some("/tmp/x.json")), Err("mcp"));
        assert_eq!(terminal_command_full("/w", TermKind::Claude, None, "t", None, None, Some("/run/ow-desk/a;x.json")), Err("mcp"));
        let codex = terminal_command_full("/w", TermKind::Codex, None, "t", None, None, Some("/run/ow-desk/a.json")).unwrap();
        assert!(!codex.contains("mcp"), "only Claude gets the tools");
        // Connection sharing: clients never become masters; the master has no remote command.
        if control_path().is_some() {
            let ep = Endpoint { host: "h.example".into(), port: 22, user: "u".into(), workspace: "/w".into(), proxy_port: 0 };
            let files = SshFiles { key: Path::new("/k"), known_hosts: Path::new("/kh") };
            let a = ssh_args(&ep, &files, "true", false).unwrap();
            assert!(a.contains(&"ControlMaster=no".to_string()) && a.iter().any(|x| x.starts_with("ControlPath=")));
            let m = master_args(&ep, &files).unwrap();
            assert_eq!(&m[..3], &["-M".to_string(), "-N".into(), "-f".into()]);
            assert!(m.contains(&"ControlMaster=yes".to_string()) && m.contains(&"ControlPersist=600".to_string()) && m.last().unwrap() == "h.example");
        }
        // Native key: ssh-keygen reads it and derives the same public half.
        #[cfg(unix)]
        if find_tool("ssh-keygen").is_some() {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("k");
            let (pem, line) = new_ed25519_openssh("openwises-desktop");
            std::fs::write(&f, pem).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
            let out = std::process::Command::new("ssh-keygen").arg("-y").arg("-f").arg(&f).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let derived = String::from_utf8_lossy(&out.stdout);
            assert_eq!(derived.split_whitespace().take(2).collect::<Vec<_>>(), line.split_whitespace().take(2).collect::<Vec<_>>());
            assert!(parse_key_line(&line).is_some());
        }
        // No selection keeps the node default on both paths.
        assert!(!terminal_command_for("/w", TermKind::Codex, None, "t1").unwrap().contains("--model"));
        assert_eq!(launcher_model(TermKind::Claude, "claude/sonnet"), "claude/sonnet");
    }

    #[cfg(unix)]
    #[test]
    fn session_probe_reads_the_agent_conversation_id_for_a_folder() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path().canonicalize().unwrap();
        let cwd = "/home/u/workspace/Downloads";
        let day = h.join(".codex/sessions/2026/11/20");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("rollout-2026-11-20T10-00-00-0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a.jsonl"),
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a\",\"cwd\":\"{cwd}\"}}}}\n")).unwrap();
        std::fs::write(day.join("rollout-2026-11-20T10-01-00-0199a3f2-0000-7d30-9b2a-6f1d2e3c4b5a.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"0199a3f2-0000-7d30-9b2a-6f1d2e3c4b5a\",\"cwd\":\"/elsewhere\"}}\n").unwrap();
        let cl = h.join(".claude/projects/-home-u-workspace-Downloads");
        std::fs::create_dir_all(&cl).unwrap();
        std::fs::write(cl.join("6c1f0a3e-1111-4222-8333-944455556666.jsonl"), "{}\n").unwrap();
        let run = |kind| {
            let cmd = session_probe_command(kind, cwd, 0).unwrap();
            let out = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).env_clear().env("HOME", &h).env("SHELL", "/bin/sh").env("PATH", "/usr/bin:/bin").output().unwrap();
            parse_session_probe(&String::from_utf8_lossy(&out.stdout))
        };
        assert_eq!(run(TermKind::Codex).as_deref(), Some("0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a"));
        assert_eq!(run(TermKind::Claude).as_deref(), Some("6c1f0a3e-1111-4222-8333-944455556666"));
        assert!(session_probe_command(TermKind::Shell, cwd, 0).is_none());
    }

    /// The terminal and paste commands run in a real POSIX shell with HOME pointing
    /// at a temp folder.
    #[cfg(unix)]
    #[test]
    fn paste_command_in_a_real_shell() {
        let home = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(paste_command("2026-11-11", "a.png").unwrap())
            .env("HOME", home.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"\x89PNG data").unwrap();
        let out = child.wait_with_output().unwrap();
        let path = parse_paste_path(&String::from_utf8_lossy(&out.stdout)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG data");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    }

    #[test]
    fn scratch_root_is_private_per_conversation_and_never_the_workspace() {
        assert_eq!(scratch_root("/home/u_mk_a/workspace", "s1abc").as_deref(), Some("/home/u_mk_a/.openwises/scratch/s1abc"));
        assert_eq!(scratch_root("/home/u_mk_a/workspace/", "s1abc").as_deref(), Some("/home/u_mk_a/.openwises/scratch/s1abc"));
        for bad in ["", "../x", "a/b", "a b", "s'1", &"a".repeat(41)] { assert_eq!(scratch_root("/home/u/workspace", bad), None, "{bad}"); }
        assert_eq!(scratch_root("workspace", "s1"), None);
        assert!(scratch_prefix("/home/u/.openwises/scratch/s1").contains("mkdir -p -- '/home/u/.openwises/scratch/s1'"));
    }

    /// 0.3.64 ledger item 5 (Codex trust question in new no-folder chats): the scratch prefix marks the folder
    /// trusted for Codex too, once, keeps everything else in config.toml, drops entries of scratch folders that
    /// are gone, and creates nothing on a seat without Codex. Claude's part is unchanged.
    #[cfg(unix)]
    #[test]
    fn scratch_trust_marks_codex_and_claude() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path().canonicalize().unwrap();
        let root = h.join(".openwises/scratch");
        let (dir, live, gone) = (root.join("s64new"), root.join("s64live"), root.join("s64gone"));
        std::fs::create_dir_all(&live).unwrap();
        let run = |home: &std::path::Path| {
            let out = std::process::Command::new("sh").arg("-c").arg(scratch_prefix(dir.to_str().unwrap())).env("HOME", home).output().unwrap();
            assert!(out.status.success(), "{:?}", out);
        };
        // No Codex on this seat: nothing created for it.
        run(&h);
        assert!(!h.join(".codex").exists());
        let cj: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.join(".claude.json")).unwrap()).unwrap();
        assert_eq!(cj["projects"][dir.to_str().unwrap()]["hasTrustDialogAccepted"], true);
        // A Codex seat with its own settings and two older scratch entries (one folder still there, one gone).
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        let cfg = h.join(".codex/config.toml");
        let before = format!("model = \"keep-me\"\n\n[projects.\"{}\"]\ntrust_level = \"trusted\"\n\n[projects.\"{}\"]\ntrust_level = \"trusted\"\n\n[tui]\nnotifications = true\n", live.display(), gone.display());
        std::fs::write(&cfg, &before).unwrap();
        run(&h);
        run(&h);
        let after = std::fs::read_to_string(&cfg).unwrap();
        let head = format!("[projects.\"{}\"]\ntrust_level = \"trusted\"", dir.display());
        assert_eq!(after.matches(&head).count(), 1, "{after}");
        assert!(after.contains(&format!("[projects.\"{}\"]", live.display())), "{after}");
        assert!(!after.contains("s64gone"), "{after}");
        assert!(after.contains("model = \"keep-me\"") && after.contains("[tui]\nnotifications = true"), "{after}");
    }

    #[cfg(unix)]
    #[test]
    fn scratch_terminal_and_paste_in_a_real_shell() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path().canonicalize().unwrap();
        let ws = format!("{}/workspace", h.display());
        let dir = scratch_root(&ws, "s9z").unwrap();
        let cmd = format!("{}{}", scratch_prefix(&dir), terminal_command(&dir, TermKind::Shell).replace("exec \"${SHELL:-/bin/sh}\" -l", "pwd"));
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&cmd).env("HOME", &h).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), dir);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o077, 0);
        assert!(!std::path::Path::new(&ws).exists(), "the workspace is never created or used");
        // Claude Code trusts the scratch folder (no trust question); other settings in ~/.claude.json are kept.
        std::fs::write(h.join(".claude.json"), r#"{"numStartups": 3, "projects": {"/x": {"allowedTools": []}}}"#).unwrap();
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(format!("{}true", scratch_prefix(&dir))).env("HOME", &h).output().unwrap();
        assert!(out.status.success());
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.join(".claude.json")).unwrap()).unwrap();
        assert_eq!(j["projects"][dir.as_str()]["hasTrustDialogAccepted"], true);
        assert_eq!(j["numStartups"], 3);
        assert!(j["projects"]["/x"]["allowedTools"].is_array());
        let mut child = std::process::Command::new("/bin/sh").arg("-c").arg(paste_command_for("s9z", "a.png").unwrap()).env("HOME", &h)
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"img").unwrap();
        let out = child.wait_with_output().unwrap();
        let path = parse_paste_path(&String::from_utf8_lossy(&out.stdout)).unwrap();
        assert_eq!(path, format!("{dir}/.paste/a.png"));
        assert!(paste_command_for("../x", "a.png").is_err() && paste_command_for("s1", ".a").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn dropped_file_goes_into_the_scratch_folder_and_never_overwrites() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path().canonicalize().unwrap();
        let run = |body: &[u8]| {
            let mut child = std::process::Command::new("/bin/sh").arg("-c").arg(drop_command("s7", "report.pdf").unwrap()).env("HOME", &h)
                .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            use std::io::Write;
            child.stdin.take().unwrap().write_all(body).unwrap();
            parse_paste_path(&String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout)).unwrap()
        };
        let a = run(b"one");
        assert_eq!(a, format!("{}/.openwises/scratch/s7/report.pdf", h.display()));
        let b = run(b"two");
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        assert_eq!(safe_drop_name("年度 报告 v2.pdf"), "______v2.pdf");
        assert_eq!(safe_drop_name("..hidden"), "hidden");
        assert!(drop_command("s7", "../x").is_err() && drop_command("a/b", "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn transcript_moves_to_another_seat_and_is_never_replaced() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let conv = "6c1f0a3e-1111-4222-8333-944455556666";
        let cwd_a = "/home/u_a/.openwises/scratch/s1";
        let dir = a.path().join(".claude/projects").join(claude_project_dir(cwd_a));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{conv}.jsonl")), "{\"cwd\":\"/home/u_a/.openwises/scratch/s1\"}\n").unwrap();
        assert_eq!(claude_project_dir(cwd_a), "-home-u-a--openwises-scratch-s1");
        let run = |home: &std::path::Path, cmd: String, input: &[u8]| {
            let mut c = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).env("HOME", home)
                .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            use std::io::Write;
            c.stdin.take().unwrap().write_all(input).unwrap();
            c.wait_with_output().unwrap()
        };
        let out = run(a.path(), transcript_read_command(cwd_a, conv, 0).unwrap(), b"");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(text.starts_with("openwises:size:"), "{text}");
        assert!(text.contains("scratch/s1"));
        let n: u64 = text.lines().next().unwrap().trim_start_matches("openwises:size:").parse().unwrap();
        let again = run(a.path(), transcript_read_command(cwd_a, conv, n).unwrap(), b"");
        assert_eq!(String::from_utf8_lossy(&again.stdout).lines().count(), 1, "unchanged: size only");
        let cwd_b = "/home/u_b/.openwises/scratch/s1";
        let w = run(b.path(), transcript_write_command(cwd_b, conv).unwrap(), b"{\"cwd\":\"/home/u_b/.openwises/scratch/s1\"}\n");
        assert!(String::from_utf8_lossy(&w.stdout).contains("openwises:written"));
        let w2 = run(b.path(), transcript_write_command(cwd_b, conv).unwrap(), b"other");
        assert!(String::from_utf8_lossy(&w2.stdout).contains("openwises:exists"));
        let got = std::fs::read_to_string(b.path().join(".claude/projects").join(claude_project_dir(cwd_b)).join(format!("{conv}.jsonl"))).unwrap();
        assert!(got.contains("u_b") && !got.contains("other"));
        assert!(transcript_read_command(cwd_a, "last", 0).is_none() && transcript_write_command("rel", conv).is_none());
    }

    #[test]
    fn tunnel_endpoint_keeps_the_real_host_key_name() {
        let ep = Endpoint { host: "ows1.openwises.com".into(), port: 22222, user: "u_1".into(), workspace: "/w".into(), proxy_port: 40123 };
        let a = ssh_args(&ep, &SshFiles { key: std::path::Path::new("/k"), known_hosts: std::path::Path::new("/kh") }, "true", false).unwrap();
        let j = a.join(" ");
        assert!(j.contains("HostKeyAlias=[ows1.openwises.com]:22222"), "{j}");
        assert!(j.contains("-p 40123") && j.ends_with("-- 127.0.0.1 true"), "{j}");
        assert!(j.contains("StrictHostKeyChecking=yes"));
    }
}

/// Remote command that prints the agent's conversation id for a folder: the
/// newest session file written since `since` (unix seconds) whose cwd is `cwd`.
/// Output: `openwises:session:<id>` or nothing.
pub fn session_probe_command(kind: TermKind, cwd: &str, since: i64) -> Option<String> {
    let agent = match kind { TermKind::Codex => "codex", TermKind::Claude => "claude", TermKind::Shell => return None };
    let script = include_str!("session_probe.py");
    let inner = format!("exec python3 -I -c {} {} {} {}", shell_quote(script), shell_quote(agent), shell_quote(cwd), shell_quote(&since.to_string()));
    Some(format!("\"${{SHELL:-/bin/sh}}\" -lc {}", shell_quote(&inner)))
}

/// 0.3.61: a Claude conversation follows its user to another seat. Desktop keeps a local copy of
/// the conversation's transcript (~/.claude/projects/<cwd as Claude names it>/<id>.jsonl) and, when the
/// conversation moves to a new seat, writes it there under the new working folder, so it resumes.
pub fn claude_project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}
fn transcript_ok(cwd: &str, conv: &str) -> bool {
    valid_resume(conv) && conv != "last" && cwd.starts_with('/') && !cwd.contains('\0') && cwd.len() < 1024
}
/// Prints `openwises:size:<n>` then (when `since` differs from the size) the transcript bytes.
pub fn transcript_read_command(cwd: &str, conv: &str, known: u64) -> Option<String> {
    if !transcript_ok(cwd, conv) { return None; }
    let f = format!("\"$HOME/.claude/projects/{}/{conv}.jsonl\"", claude_project_dir(cwd));
    Some(format!("f={f}; [ -f \"$f\" ] || exit 3; n=$(wc -c < \"$f\"); printf 'openwises:size:%s\\n' \"$n\"; [ \"$n\" = {known} ] || [ \"$n\" -gt 67108864 ] || cat \"$f\""))
}
/// Writes stdin as the transcript (owner only); an existing transcript is never replaced.
pub fn transcript_write_command(cwd: &str, conv: &str) -> Option<String> {
    if !transcript_ok(cwd, conv) { return None; }
    let d = format!("\"$HOME/.claude/projects/{}\"", claude_project_dir(cwd));
    Some(format!("umask 077; d={d}; mkdir -p \"$d\" && f=\"$d/{conv}.jsonl\" && {{ [ ! -e \"$f\" ] || {{ cat > /dev/null; echo openwises:exists; exit 0; }}; }} && cat > \"$f.ow-tmp\" && mv \"$f.ow-tmp\" \"$f\" && echo openwises:written"))
}

pub fn parse_session_probe(out: &str) -> Option<String> {
    out.lines().find_map(|l| l.trim().strip_prefix("openwises:session:")).map(str::to_string).filter(|id| valid_resume(id) && id != "last")
}
