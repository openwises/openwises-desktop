//! End-to-end folder encryption: files are sealed on this computer before they
//! are uploaded (XChaCha20-Poly1305, one random 256-bit key per folder kept in
//! the OS keychain by the app). The node, the centre and agents on the node only
//! ever see `OWENC1` + nonce + ciphertext. A lost key means the cloud copies
//! cannot be read again.

use crate::error::{Result, SyncError};
use crate::ignore::glob_match;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

pub const MAGIC: &[u8; 7] = b"OWENC1\n";
const AAD: &[u8] = b"openwises-folder-v1";
const NONCE: usize = 24;

/// Which files of a folder are sealed: all, or only those matching the globs
/// (base name or relative path, e.g. `.env*`, `*.pem`, `secrets/*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptPolicy {
    /// "all" | "globs"
    pub mode: String,
    #[serde(default)]
    pub globs: Vec<String>,
}

pub const SENSITIVE_DEFAULT: &[&str] = &[".env", ".env.*", "*.pem", "*.key", "*.p12", "*.pfx", "id_rsa*", "id_ed25519*", "*secret*", "*credential*", "*.kdbx"];

impl EncryptPolicy {
    pub fn all() -> Self { EncryptPolicy { mode: "all".into(), globs: Vec::new() } }
    pub fn sensitive() -> Self { EncryptPolicy { mode: "globs".into(), globs: SENSITIVE_DEFAULT.iter().map(|s| s.to_string()).collect() } }
    pub fn valid(&self) -> bool {
        (self.mode == "all" || self.mode == "globs") && self.globs.len() <= 100 && self.globs.iter().all(|g| !g.trim().is_empty() && g.len() <= 200 && !g.contains(['\0', '\n', '\r']))
    }
    pub fn applies(&self, rel: &str) -> bool {
        if self.mode == "all" { return true; }
        let base = rel.rsplit('/').next().unwrap_or(rel);
        self.globs.iter().map(|g| g.trim()).any(|g| if g.contains('/') { glob_match(g.trim_start_matches('/'), rel) } else { glob_match(g, base) })
    }
}

/// A folder's policy plus its key (None: the key is not on this computer; sealed
/// files are skipped and matching local files are never uploaded in clear).
#[derive(Clone)]
pub struct FolderCrypt {
    pub policy: EncryptPolicy,
    key: Option<[u8; 32]>,
}

impl std::fmt::Debug for FolderCrypt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FolderCrypt({:?}, key: {})", self.policy, if self.key.is_some() { "present" } else { "missing" })
    }
}

pub fn is_sealed(data: &[u8]) -> bool { data.len() >= MAGIC.len() + NONCE + 16 && &data[..MAGIC.len()] == MAGIC }

pub fn new_key() -> [u8; 32] {
    use rand::RngCore;
    let mut k = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut k);
    k
}

impl FolderCrypt {
    pub fn new(policy: EncryptPolicy, key: Option<[u8; 32]>) -> Self { FolderCrypt { policy, key } }
    pub fn has_key(&self) -> bool { self.key.is_some() }
    pub fn applies(&self, rel: &str) -> bool { self.policy.applies(rel) }
    pub fn seal(&self, plain: &[u8]) -> Result<Vec<u8>> {
        use rand::RngCore;
        let key = self.key.as_ref().ok_or_else(|| SyncError::new("NO_KEY", "encryption key not on this computer"))?;
        let mut nonce = [0u8; NONCE];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let c = XChaCha20Poly1305::new(key.into()).encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: AAD })
            .map_err(|_| SyncError::new("CRYPT", "encryption failed"))?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE + c.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&c);
        Ok(out)
    }
    pub fn open(&self, data: &[u8]) -> Result<Vec<u8>> {
        if !is_sealed(data) { return Ok(data.to_vec()); }
        let key = self.key.as_ref().ok_or_else(|| SyncError::new("NO_KEY", "encryption key not on this computer"))?;
        let nonce = &data[MAGIC.len()..MAGIC.len() + NONCE];
        XChaCha20Poly1305::new(key.into()).decrypt(XNonce::from_slice(nonce), Payload { msg: &data[MAGIC.len() + NONCE..], aad: AAD })
            .map_err(|_| SyncError::new("BAD_KEY", "the file was sealed with another key"))
    }
}

/// Recovery code for a key: 52 base32 characters in groups of 4 plus a check group
/// (OW1-XXXX-…-CCCC). Typing mistakes are caught by the check.
pub fn recovery_code(key: &[u8; 32]) -> String {
    let body = base32(key);
    let check = &base32(&sha2_8(key))[..4];
    let groups: Vec<String> = body.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect();
    format!("OW1-{}-{check}", groups.join("-"))
}

pub fn parse_recovery_code(code: &str) -> Option<[u8; 32]> {
    let s: String = code.trim().to_ascii_uppercase().chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    let s = s.strip_prefix("OW1")?;
    if s.len() != 52 + 4 { return None; }
    let (body, check) = s.split_at(52);
    let bytes = unbase32(body)?;
    let key: [u8; 32] = bytes.get(..32)?.try_into().ok()?;
    (base32(&sha2_8(&key))[..4] == *check).then_some(key)
}

const ALPHA: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
fn base32(data: &[u8]) -> String {
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0u32);
    for &b in data {
        buf = (buf << 8) | b as u32; bits += 8;
        while bits >= 5 { bits -= 5; out.push(ALPHA[((buf >> bits) & 31) as usize] as char); }
    }
    if bits > 0 { out.push(ALPHA[((buf << (5 - bits)) & 31) as usize] as char); }
    out
}
fn unbase32(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut buf, mut bits) = (Vec::new(), 0u32, 0u32);
    for c in s.bytes() {
        let v = ALPHA.iter().position(|&a| a == c)? as u32;
        buf = (buf << 5) | v; bits += 5;
        if bits >= 8 { bits -= 8; out.push(((buf >> bits) & 0xff) as u8); }
    }
    Some(out)
}
fn sha2_8(data: &[u8]) -> [u8; 8] {
    use sha2::Digest;
    let d = sha2::Sha256::digest(data);
    d[..8].try_into().unwrap()
}

// ---- 0.3.65 recovery code (Kris 12-11) -------------------------------------------------
// The folder key lives only in the OS keychain. To survive a lost computer, enabling
// encryption makes a random recovery code (160 bits) shown once on this computer; the
// folder key is wrapped with Argon2id(code) + XChaCha20-Poly1305 and the wrapped blob is
// kept next to the folder's cloud copy (RECOVERY_FILE). Without the code nobody (node,
// centre, server operator) can unwrap it; the code itself never leaves this computer.

/// Name of the wrapped-key file in the folder's cloud root (never synced as a file).
pub const RECOVERY_FILE: &str = ".openwises-recovery.json";
const REC_PREFIX: &str = "OWR";
const REC_BYTES: usize = 20; // 160 bits
/// Groups of 4 characters in a code (body only; one check group follows).
pub const REC_GROUPS: usize = 8;
const REC_AAD: &str = "openwises-recovery-v1";

/// Production Argon2id cost: 64 MiB, 3 passes, 1 lane.
pub const KDF_M: u32 = 64 * 1024;
pub const KDF_T: u32 = 3;
pub const KDF_P: u32 = 1;

/// The wrapped folder key as stored in the cloud (JSON). Nothing in it unwraps the key without the code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKey {
    pub v: u32,
    pub kdf: String,
    pub m: u32,
    pub t: u32,
    pub p: u32,
    pub salt: String,
    pub nonce: String,
    pub ct: String,
    pub policy: EncryptPolicy,
}

/// A new random recovery code: OWR-XXXX-…(8 groups)-CCCC (Crockford-like alphabet, no 0/O/1/I).
pub fn new_recovery_code() -> String {
    use rand::RngCore;
    let mut b = [0u8; REC_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format_recovery(&b)
}

fn format_recovery(b: &[u8; REC_BYTES]) -> String {
    let body = base32(b);
    let check = &base32(&sha2_8(b))[..4];
    let groups: Vec<String> = body.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect();
    format!("{REC_PREFIX}-{}-{check}", groups.join("-"))
}

/// The secret bytes of a typed recovery code (spaces, dashes and case ignored; the check
/// group catches typing mistakes). None when it is not a well-formed code.
pub fn parse_new_recovery(code: &str) -> Option<[u8; REC_BYTES]> {
    let s: String = code.trim().to_ascii_uppercase().chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    let s = s.strip_prefix(REC_PREFIX)?;
    if s.len() != REC_GROUPS * 4 + 4 { return None; }
    let (body, check) = s.split_at(REC_GROUPS * 4);
    let bytes = unbase32(body)?;
    let b: [u8; REC_BYTES] = bytes.get(..REC_BYTES)?.try_into().ok()?;
    (base32(&sha2_8(&b))[..4] == *check).then_some(b)
}

/// Group `i` (0-based, body groups only) of a code, for the "type back one group" check.
pub fn recovery_group(code: &str, i: usize) -> Option<String> {
    let b = parse_new_recovery(code)?;
    let body = base32(&b);
    body.get(i * 4..i * 4 + 4).map(str::to_string)
}

fn rec_aad(w: &WrappedKey) -> Vec<u8> {
    let policy = serde_json::to_string(&w.policy).unwrap_or_default();
    format!("{REC_AAD}|{}|{}|{}|{}|{}|{}|{policy}", w.v, w.kdf, w.m, w.t, w.p, w.salt).into_bytes()
}

fn rec_kek(secret: &[u8], salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32]> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let params = Params::new(m, t, p, Some(32)).map_err(|_| SyncError::new("BAD_RECOVERY", "bad key derivation parameters"))?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(secret, salt, &mut out)
        .map_err(|_| SyncError::new("BAD_RECOVERY", "key derivation failed"))?;
    Ok(out)
}

/// Wraps a folder key with a recovery code (production cost).
pub fn wrap_key(key: &[u8; 32], code: &str, policy: &EncryptPolicy) -> Result<WrappedKey> { wrap_key_with(key, code, policy, KDF_M, KDF_T, KDF_P) }

pub fn wrap_key_with(key: &[u8; 32], code: &str, policy: &EncryptPolicy, m: u32, t: u32, p: u32) -> Result<WrappedKey> {
    use base64::Engine as _;
    use rand::RngCore;
    let secret = parse_new_recovery(code).ok_or_else(|| SyncError::new("BAD_CODE", "not a recovery code"))?;
    let (mut salt, mut nonce) = ([0u8; 16], [0u8; NONCE]);
    rand::rngs::OsRng.fill_bytes(&mut salt);
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut w = WrappedKey { v: 1, kdf: "argon2id".into(), m, t, p, salt: b64.encode(salt), nonce: b64.encode(nonce), ct: String::new(), policy: policy.clone() };
    let kek = rec_kek(&secret, &salt, m, t, p)?;
    let aad = rec_aad(&w);
    let ct = XChaCha20Poly1305::new((&kek).into()).encrypt(XNonce::from_slice(&nonce), Payload { msg: key, aad: &aad })
        .map_err(|_| SyncError::new("CRYPT", "wrap failed"))?;
    w.ct = b64.encode(ct);
    Ok(w)
}

/// Unwraps the folder key. A wrong code and a changed blob both give BAD_CODE
/// (the AEAD cannot tell them apart); a malformed blob gives BAD_RECOVERY.
pub fn unwrap_key(w: &WrappedKey, code: &str) -> Result<[u8; 32]> {
    use base64::Engine as _;
    let bad = || SyncError::new("BAD_RECOVERY", "the saved recovery data is not valid");
    // Bounds keep a hostile blob from asking for huge memory or time.
    if w.v != 1 || w.kdf != "argon2id" || !(8 * 1024..=1024 * 1024).contains(&w.m) || !(1..=10).contains(&w.t) || !(1..=4).contains(&w.p) || !w.policy.valid() { return Err(bad()); }
    let secret = parse_new_recovery(code).ok_or_else(|| SyncError::new("BAD_CODE", "not a recovery code"))?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let salt = b64.decode(&w.salt).map_err(|_| bad())?;
    let nonce = b64.decode(&w.nonce).map_err(|_| bad())?;
    let ct = b64.decode(&w.ct).map_err(|_| bad())?;
    if salt.len() != 16 || nonce.len() != NONCE || ct.len() != 32 + 16 { return Err(bad()); }
    let kek = rec_kek(&secret, &salt, w.m, w.t, w.p)?;
    let aad = rec_aad(w);
    let plain = XChaCha20Poly1305::new((&kek).into()).decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad: &aad })
        .map_err(|_| SyncError::new("BAD_CODE", "wrong recovery code"))?;
    plain.as_slice().try_into().map_err(|_| bad())
}

pub fn parse_wrapped(text: &str) -> Option<WrappedKey> { serde_json::from_str(text).ok() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seal_open_and_policy() {
        let c = FolderCrypt::new(EncryptPolicy::all(), Some(new_key()));
        let s = c.seal(b"hello").unwrap();
        assert!(is_sealed(&s) && !s.windows(5).any(|w| w == b"hello"));
        assert_eq!(c.open(&s).unwrap(), b"hello");
        assert_eq!(c.open(b"plain").unwrap(), b"plain");
        let other = FolderCrypt::new(EncryptPolicy::all(), Some(new_key()));
        assert!(other.open(&s).unwrap_err().is("BAD_KEY"));
        let none = FolderCrypt::new(EncryptPolicy::all(), None);
        assert!(none.open(&s).unwrap_err().is("NO_KEY") && none.seal(b"x").is_err());
        let p = EncryptPolicy::sensitive();
        assert!(p.applies(".env") && p.applies("app/.env.local") && p.applies("certs/server.pem") && p.applies("config/db-secrets.yml"));
        assert!(!p.applies("src/main.rs") && !p.applies("README.md"));
        let q = EncryptPolicy { mode: "globs".into(), globs: vec!["private/*".into()] };
        assert!(q.applies("private/a.txt") && !q.applies("public/a.txt"));
    }
    #[test]
    fn recovery_code_round_trip_and_check() {
        let k = new_key();
        let code = recovery_code(&k);
        assert!(code.starts_with("OW1-"));
        assert_eq!(parse_recovery_code(&code), Some(k));
        assert_eq!(parse_recovery_code(&code.to_lowercase().replace('-', " ")), Some(k));
        let mut bad = code.clone().into_bytes();
        let i = 6; bad[i] = if bad[i] == b'A' { b'B' } else { b'A' };
        assert_eq!(parse_recovery_code(&String::from_utf8(bad).unwrap()), None);
    }
    #[test]
    fn recovery_wrap_round_trip_wrong_code_and_tamper() {
        let (m, t, p) = (8 * 1024, 1, 1); // cheap cost for tests; production is KDF_M/T/P
        let key = new_key();
        let code = new_recovery_code();
        assert!(code.starts_with("OWR-") && code.split('-').count() == 1 + REC_GROUPS + 1);
        assert_eq!(parse_new_recovery(&code).map(|b| b.len() * 8), Some(160));
        let pol = EncryptPolicy::sensitive();
        let w = wrap_key_with(&key, &code, &pol, m, t, p).unwrap();
        let text = serde_json::to_string(&w).unwrap();
        assert!(!text.contains(&hex::encode(key)));
        let back = parse_wrapped(&text).unwrap();
        assert_eq!(unwrap_key(&back, &code).unwrap(), key);
        // typed loosely: lower case, spaces instead of dashes
        assert_eq!(unwrap_key(&back, &code.to_lowercase().replace('-', " ")).unwrap(), key);
        // wrong (but well-formed) code refused
        let other = new_recovery_code();
        assert!(unwrap_key(&back, &other).unwrap_err().is("BAD_CODE"));
        // a typo is caught by the check group
        let mut typo = code.clone().into_bytes();
        typo[5] = if typo[5] == b'A' { b'B' } else { b'A' };
        assert!(parse_new_recovery(&String::from_utf8(typo).unwrap()).is_none());
        // tamper: ciphertext, policy, cost parameters, salt
        let mut c = back.clone();
        let mut raw = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &c.ct).unwrap();
        raw[0] ^= 1;
        c.ct = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, raw);
        assert!(unwrap_key(&c, &code).is_err());
        let mut c = back.clone();
        c.policy = EncryptPolicy::all();
        assert!(unwrap_key(&c, &code).unwrap_err().is("BAD_CODE"));
        let mut c = back.clone();
        c.t = 2;
        assert!(unwrap_key(&c, &code).unwrap_err().is("BAD_CODE"));
        let mut c = back.clone();
        c.salt = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7u8; 16]);
        assert!(unwrap_key(&c, &code).unwrap_err().is("BAD_CODE"));
        // hostile cost refused before any work
        let mut c = back.clone();
        c.m = 4 * 1024 * 1024;
        assert!(unwrap_key(&c, &code).unwrap_err().is("BAD_RECOVERY"));
        // two wraps of one key differ (fresh salt + nonce)
        assert_ne!(wrap_key_with(&key, &code, &pol, m, t, p).unwrap().ct, w.ct);
        // the confirm group
        let g = recovery_group(&code, 3).unwrap();
        assert_eq!(g, code.split('-').nth(4).unwrap());
        assert!(recovery_group(&code, REC_GROUPS).is_none());
    }
    #[test]
    fn recovery_production_cost_round_trip() {
        let key = new_key();
        let code = new_recovery_code();
        let w = wrap_key(&key, &code, &EncryptPolicy::all()).unwrap();
        assert_eq!((w.m, w.t, w.p), (KDF_M, KDF_T, KDF_P));
        assert_eq!(unwrap_key(&w, &code).unwrap(), key);
    }
}
