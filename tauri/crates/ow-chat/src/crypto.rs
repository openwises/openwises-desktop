//! Client-side encryption for chat history, memory and caches.
//!
//! - One random 256-bit data key per OpenWises account, kept in the OS keychain
//!   on each signed-in device. It never leaves a device in the clear: a new
//!   device receives it only as an X25519 + HKDF + XChaCha20-Poly1305 envelope
//!   (see `handoff`).
//! - Every stored object (conversation, message, attachment, memory note,
//!   settings, cache) is one sealed blob: `OWE1 | key id (8) | nonce (24) |
//!   ciphertext+tag`. The associated data binds the blob to its storage path,
//!   so a file moved, renamed or swapped by someone with access to the
//!   workspace (the node owner, the platform) fails to open, as does any
//!   flipped bit.
//! - XChaCha20-Poly1305 (RustCrypto `chacha20poly1305`) with random 192-bit
//!   nonces, which are safe to pick at random for any number of messages.
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const MAGIC: &[u8; 4] = b"OWE1";
const HEADER: usize = 4 + 8 + 24;
/// The constant sealed into `chats/keycheck.owc` so a device can tell whether
/// its key is the account's key before it reads or writes anything else.
pub const KEY_CHECK_TEXT: &[u8] = b"openwises chat key check v1";
pub const KEY_CHECK_PATH: &str = "chats/keycheck.owc";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// Not one of our blobs (wrong magic or too short).
    Format,
    /// Sealed with a different data key.
    WrongKey,
    /// The key id matches but the content, path or tag does not: tampered.
    Tampered,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CryptoError::Format => "not an encrypted chat object",
            CryptoError::WrongKey => "encrypted with a different key",
            CryptoError::Tampered => "the encrypted object was changed or moved",
        })
    }
}
impl std::error::Error for CryptoError {}

/// The account's data key. Zeroed when dropped; never printed.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct DataKey([u8; 32]);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DataKey({})", self.id_hex())
    }
}

impl DataKey {
    pub fn generate() -> Self {
        let mut k = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut k);
        DataKey(k)
    }
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let a: [u8; 32] = b.try_into().ok()?;
        Some(DataKey(a))
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
    /// Keychain text form (hex). Only for the OS keychain.
    pub fn to_secret_text(&self) -> String {
        hex::encode(self.0)
    }
    pub fn from_secret_text(s: &str) -> Option<Self> {
        let mut v = hex::decode(s.trim()).ok()?;
        let k = Self::from_bytes(&v);
        v.zeroize();
        k
    }
    /// Public, non-secret identifier: first 8 bytes of SHA-256(label || key).
    pub fn id(&self) -> [u8; 8] {
        let mut h = Sha256::new();
        h.update(b"openwises chat key id v1");
        h.update(self.0);
        let d = h.finalize();
        let mut out = [0u8; 8];
        out.copy_from_slice(&d[..8]);
        out
    }
    pub fn id_hex(&self) -> String {
        hex::encode(self.id())
    }
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.0.as_ref().into())
    }
}

fn aad(key_id: &[u8; 8], path: &str) -> Vec<u8> {
    let mut a = Vec::with_capacity(4 + 8 + 24 + path.len());
    a.extend_from_slice(MAGIC);
    a.extend_from_slice(key_id);
    a.extend_from_slice(b"openwises-chat/v1|");
    a.extend_from_slice(path.as_bytes());
    a
}

/// Encrypts `plain` for storage at `path` (relative to `~/.openwises/`).
pub fn seal(key: &DataKey, path: &str, plain: &[u8]) -> Vec<u8> {
    let id = key.id();
    let mut nonce = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let ct = key
        .cipher()
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &aad(&id, path) })
        .expect("xchacha20poly1305 encryption cannot fail for in-memory buffers");
    let mut out = Vec::with_capacity(HEADER + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&id);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// Decrypts a blob read from `path`; refuses other keys, other paths and any change.
pub fn open(key: &DataKey, path: &str, blob: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if blob.len() < HEADER + 16 || &blob[..4] != MAGIC {
        return Err(CryptoError::Format);
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&blob[4..12]);
    if id != key.id() {
        return Err(CryptoError::WrongKey);
    }
    let nonce = XNonce::from_slice(&blob[12..HEADER]);
    key.cipher().decrypt(nonce, Payload { msg: &blob[HEADER..], aad: &aad(&id, path) }).map_err(|_| CryptoError::Tampered)
}

/// The key id a blob claims (to tell "another key" from "damaged").
pub fn blob_key_id(blob: &[u8]) -> Option<[u8; 8]> {
    if blob.len() < HEADER || &blob[..4] != MAGIC {
        return None;
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&blob[4..12]);
    Some(id)
}

pub fn key_check_blob(key: &DataKey) -> Vec<u8> {
    seal(key, KEY_CHECK_PATH, KEY_CHECK_TEXT)
}

pub fn key_matches(key: &DataKey, check_blob: &[u8]) -> bool {
    matches!(open(key, KEY_CHECK_PATH, check_blob), Ok(v) if v == KEY_CHECK_TEXT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_binding() {
        let k = DataKey::generate();
        let b = seal(&k, "chats/c1/conv.owc", b"hello");
        assert_eq!(open(&k, "chats/c1/conv.owc", &b).unwrap(), b"hello");
        // Same content sealed twice differs (random nonce).
        assert_ne!(b, seal(&k, "chats/c1/conv.owc", b"hello"));
        // Moved to another path: refused.
        assert_eq!(open(&k, "chats/c2/conv.owc", &b), Err(CryptoError::Tampered));
        // Another key: refused as such.
        assert_eq!(open(&DataKey::generate(), "chats/c1/conv.owc", &b), Err(CryptoError::WrongKey));
        // Every single-bit flip after the header is detected.
        for i in HEADER..b.len() {
            let mut t = b.clone();
            t[i] ^= 0x01;
            assert_eq!(open(&k, "chats/c1/conv.owc", &t), Err(CryptoError::Tampered), "byte {i}");
        }
        // Nonce changes are detected too.
        let mut t = b.clone();
        t[20] ^= 0x80;
        assert_eq!(open(&k, "chats/c1/conv.owc", &t), Err(CryptoError::Tampered));
        // Truncation / garbage.
        assert_eq!(open(&k, "x", &b[..10]), Err(CryptoError::Format));
        assert_eq!(open(&k, "x", b"not ours at all, definitely not ours, nope"), Err(CryptoError::Format));
    }

    #[test]
    fn key_text_and_check() {
        let k = DataKey::generate();
        let k2 = DataKey::from_secret_text(&k.to_secret_text()).unwrap();
        assert_eq!(k, k2);
        assert!(key_matches(&k, &key_check_blob(&k)));
        assert!(!key_matches(&DataKey::generate(), &key_check_blob(&k)));
        assert!(!format!("{k:?}").contains(&k.to_secret_text()));
    }
}
