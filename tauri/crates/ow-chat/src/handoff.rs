//! Giving the chat data key to a new device, approved on a device that
//! already has it. The centre only relays public keys and one sealed
//! envelope (10-minute lifetime); it never sees the data key.
//!
//! 1. New device B makes an X25519 key pair, sends the public half
//!    (`POST /api/desktop/v1/key-handoff`) and shows a 6-digit code derived
//!    from that public key.
//! 2. Device A (same account, signed in, has the key) lists pending requests,
//!    shows the code computed from the public key *it received*; the user
//!    checks both screens show the same code (this defeats a swapped key) and
//!    approves. A makes a one-time X25519 key pair, derives a wrapping key
//!    (HKDF-SHA256 over the shared secret, both public keys and the request
//!    id) and seals the data key with XChaCha20-Poly1305
//!    (`POST …/key-handoff/{id}/approve`).
//! 3. B fetches the envelope (`GET …/key-handoff/{id}`), opens it, checks the
//!    key against the workspace key check, stores it in its keychain and
//!    deletes the request (`DELETE …/key-handoff/{id}`).
use crate::crypto::DataKey;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

pub const TTL_SECS: i64 = 600;
const INFO: &[u8] = b"openwises chat key handoff v1";

/// The new device's side of one request.
pub struct Requester {
    secret: StaticSecret,
    pub public: [u8; 32],
}

impl Default for Requester {
    fn default() -> Self {
        Self::new()
    }
}

impl Requester {
    pub fn new() -> Self {
        let secret = StaticSecret::random_from_rng(rand::rngs::OsRng);
        let public = PublicKey::from(&secret).to_bytes();
        Requester { secret, public }
    }
    pub fn public_b64(&self) -> String {
        B64.encode(self.public)
    }
    pub fn code(&self) -> String {
        verification_code(&self.public)
    }
    /// Opens the approving device's envelope.
    pub fn open(&self, request_id: &str, env: &Envelope) -> Result<DataKey, HandoffError> {
        let a_pub: [u8; 32] = decode32(&env.public_key)?;
        let nonce = B64.decode(&env.nonce).map_err(|_| HandoffError::bad("envelope"))?;
        if nonce.len() != 24 {
            return Err(HandoffError::bad("envelope"));
        }
        let ct = B64.decode(&env.ciphertext).map_err(|_| HandoffError::bad("envelope"))?;
        let shared = Zeroizing::new(self.secret.diffie_hellman(&PublicKey::from(a_pub)).to_bytes());
        let wrap = wrap_key(&shared, request_id, &a_pub, &self.public);
        let c = XChaCha20Poly1305::new(wrap.as_ref().into());
        let plain = Zeroizing::new(c.decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad: &aad(request_id, &a_pub, &self.public) }).map_err(|_| HandoffError::bad("envelope_open"))?);
        DataKey::from_bytes(&plain).ok_or_else(|| HandoffError::bad("envelope"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Envelope {
    /// Approver's one-time X25519 public key (base64url).
    pub public_key: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn decode32(s: &str) -> Result<[u8; 32], HandoffError> {
    let v = B64.decode(s.trim()).map_err(|_| HandoffError::bad("public_key"))?;
    v.try_into().map_err(|_| HandoffError::bad("public_key"))
}

fn aad(request_id: &str, a_pub: &[u8; 32], b_pub: &[u8; 32]) -> Vec<u8> {
    let mut v = INFO.to_vec();
    v.push(0);
    v.extend_from_slice(request_id.as_bytes());
    v.push(0);
    v.extend_from_slice(a_pub);
    v.extend_from_slice(b_pub);
    v
}

fn wrap_key(shared: &[u8; 32], request_id: &str, a_pub: &[u8; 32], b_pub: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(request_id.as_bytes()), shared);
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(&aad(request_id, a_pub, b_pub), out.as_mut()).expect("32 bytes is a valid HKDF length");
    out
}

/// Approving side: seals `key` for the requester's public key.
pub fn approve(key: &DataKey, request_id: &str, requester_public_b64: &str) -> Result<Envelope, HandoffError> {
    let b_pub = decode32(requester_public_b64)?;
    if b_pub.iter().all(|b| *b == 0) {
        return Err(HandoffError::bad("public_key"));
    }
    let eph = StaticSecret::random_from_rng(rand::rngs::OsRng);
    let a_pub = PublicKey::from(&eph).to_bytes();
    let shared = Zeroizing::new(eph.diffie_hellman(&PublicKey::from(b_pub)).to_bytes());
    if shared.iter().all(|b| *b == 0) {
        return Err(HandoffError::bad("public_key"));
    }
    let wrap = wrap_key(&shared, request_id, &a_pub, &b_pub);
    let mut nonce = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let c = XChaCha20Poly1305::new(wrap.as_ref().into());
    let ct = c.encrypt(XNonce::from_slice(&nonce), Payload { msg: key.as_bytes(), aad: &aad(request_id, &a_pub, &b_pub) }).map_err(|_| HandoffError::bad("seal"))?;
    Ok(Envelope { public_key: B64.encode(a_pub), nonce: B64.encode(nonce), ciphertext: B64.encode(ct) })
}

/// Six digits both screens show for one request public key ("123 456").
pub fn verification_code(public: &[u8; 32]) -> String {
    let d = Sha256::new().chain_update(b"openwises key handoff code v1").chain_update(public).finalize();
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

pub fn verification_code_b64(public_b64: &str) -> Option<String> {
    decode32(public_b64).ok().map(|p| verification_code(&p))
}

// ---------------------------------------------------------------- centre calls

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffError {
    pub status: u16,
    pub code: String,
}

impl HandoffError {
    fn bad(code: &str) -> Self {
        HandoffError { status: 0, code: code.into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Pending {
    pub id: String,
    pub device: String,
    pub public_key: String,
    pub created: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Status {
    pub id: String,
    /// pending | approved | denied
    pub status: String,
    pub expires_at: i64,
    pub envelope: Option<Envelope>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Created {
    id: String,
    expires_at: i64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PendingList {
    requests: Vec<Pending>,
}

pub struct Centre {
    pub http: reqwest::Client,
    pub base: url::Url,
}

pub fn valid_request_id(id: &str) -> bool {
    id.len() == 35 && id.starts_with("kh_") && id[3..].bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Centre {
    fn url(&self, rest: &str) -> Result<url::Url, HandoffError> {
        self.base.join(&format!("/api/desktop/v1/{rest}")).map_err(|_| HandoffError::bad("url"))
    }

    async fn call<T: for<'de> Deserialize<'de>>(&self, rb: reqwest::RequestBuilder, token: &str) -> Result<T, HandoffError> {
        let r = rb.bearer_auth(token).header("Accept", "application/json").send().await.map_err(|_| HandoffError { status: 0, code: "network".into() })?;
        let st = r.status().as_u16();
        let body = r.text().await.unwrap_or_default();
        if !(200..300).contains(&st) {
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let code = v["error"]["code"].as_str().unwrap_or(match st {
                401 => "invalid_token",
                403 => "insufficient_scope",
                404 => "not_found",
                429 => "rate_limited",
                _ => "unavailable",
            });
            return Err(HandoffError { status: st, code: code.into() });
        }
        if body.trim().is_empty() {
            return serde_json::from_str("{}").map_err(|_| HandoffError::bad("reply"));
        }
        serde_json::from_str(&body).map_err(|_| HandoffError { status: st, code: "invalid_reply".into() })
    }

    /// New device: open a request. Returns (id, expires_at).
    pub async fn create(&self, token: &str, req: &Requester, device: &str) -> Result<(String, i64), HandoffError> {
        let device: String = device.chars().filter(|c| !c.is_control()).take(60).collect();
        let c: Created = self.call(self.http.post(self.url("key-handoff")?).json(&serde_json::json!({"public_key": req.public_b64(), "device": device})), token).await?;
        if !valid_request_id(&c.id) {
            return Err(HandoffError::bad("reply"));
        }
        Ok((c.id, c.expires_at))
    }

    pub async fn status(&self, token: &str, id: &str) -> Result<Status, HandoffError> {
        if !valid_request_id(id) {
            return Err(HandoffError::bad("id"));
        }
        self.call(self.http.get(self.url(&format!("key-handoff/{id}"))?), token).await
    }

    pub async fn delete(&self, token: &str, id: &str) -> Result<(), HandoffError> {
        if !valid_request_id(id) {
            return Err(HandoffError::bad("id"));
        }
        let _: serde_json::Value = self.call(self.http.delete(self.url(&format!("key-handoff/{id}"))?), token).await?;
        Ok(())
    }

    /// Existing device: requests waiting for approval (other devices of this account).
    pub async fn pending(&self, token: &str) -> Result<Vec<Pending>, HandoffError> {
        let l: PendingList = self.call(self.http.get(self.url("key-handoff")?), token).await?;
        Ok(l.requests.into_iter().filter(|p| valid_request_id(&p.id) && decode32(&p.public_key).is_ok()).collect())
    }

    pub async fn approve(&self, token: &str, id: &str, env: &Envelope) -> Result<(), HandoffError> {
        if !valid_request_id(id) {
            return Err(HandoffError::bad("id"));
        }
        let _: serde_json::Value = self.call(self.http.post(self.url(&format!("key-handoff/{id}/approve"))?).json(env), token).await?;
        Ok(())
    }

    pub async fn deny(&self, token: &str, id: &str) -> Result<(), HandoffError> {
        if !valid_request_id(id) {
            return Err(HandoffError::bad("id"));
        }
        let _: serde_json::Value = self.call(self.http.post(self.url(&format!("key-handoff/{id}/deny"))?).json(&serde_json::json!({})), token).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_round_trip() {
        let key = DataKey::generate();
        let b = Requester::new();
        let id = "kh_0123456789abcdef0123456789abcdef";
        // A sees B's public key via the centre and checks the code.
        assert_eq!(verification_code_b64(&b.public_b64()).unwrap(), b.code());
        let env = approve(&key, id, &b.public_b64()).unwrap();
        assert_eq!(b.open(id, &env).unwrap(), key);
        // The envelope does not contain the key.
        assert!(!env.ciphertext.contains(&B64.encode(key.as_bytes())));
        // Bound to the request id.
        assert!(b.open("kh_ffffffffffffffffffffffffffffffff", &env).is_err());
        // A different requester (e.g. the relay swapped in its own key) cannot open it...
        let mallory = Requester::new();
        assert!(mallory.open(id, &env).is_err());
        // ...and an envelope made for mallory's key shows a different code than B's screen.
        assert_ne!(mallory.code(), b.code());
        // Any change to the envelope is refused.
        let mut t = env.clone();
        let mut ct = B64.decode(&t.ciphertext).unwrap();
        ct[0] ^= 1;
        t.ciphertext = B64.encode(ct);
        assert!(b.open(id, &t).is_err());
        let mut t = env.clone();
        t.public_key = Requester::new().public_b64();
        assert!(b.open(id, &t).is_err());
        // Garbage keys are refused.
        assert!(approve(&key, id, "short").is_err());
        assert!(approve(&key, id, &B64.encode([0u8; 32])).is_err());
    }

    #[test]
    fn codes_and_ids() {
        let c = Requester::new().code();
        assert_eq!(c.len(), 7);
        assert!(c.chars().filter(|x| x.is_ascii_digit()).count() == 6);
        assert!(valid_request_id("kh_0123456789abcdef0123456789abcdef"));
        assert!(!valid_request_id("kh_0123456789ABCDEF0123456789abcdef"));
        assert!(!valid_request_id("ar_0123456789abcdef0123456789abcdef"));
    }
}
