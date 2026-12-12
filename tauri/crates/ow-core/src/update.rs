//! Update feed (docs/update-feed.md), one ed25519 release key for both:
//! - `latest.json`: the signed envelope every desktop build reads (0.1.1 and later);
//! - `latest-tauri.json`: the in-app updater's feed, whose file signatures are in
//!   minisign format made from the same ed25519 key.
//!
//! The private key lives only on the build host; this module holds the public
//! half and the signing helpers the release tool uses.
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use blake2::{Blake2b512, Digest as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Raw public key of the release key (same as `src/updater.cjs` in 0.1.1).
pub const RELEASE_PUBLIC_KEY_B64: &str = "Joqs0YMcXZq/j9cm6zHMCTetTtDcI5Er9ADIVL5PLHI=";
pub const FEED_URL: &str = "https://openwises.com/downloads/desktop/latest.json";
pub const TAURI_FEED_URL: &str = "https://openwises.com/downloads/desktop/latest-tauri.json";
pub const PRODUCT: &str = "openwises-desktop";

#[derive(Debug, PartialEq, Eq)]
pub struct UpdateError(pub &'static str);
impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for UpdateError {}

pub fn parse_version(v: &str) -> Option<[u64; 3]> {
    let p: Vec<&str> = v.split('.').collect();
    if p.len() != 3 {
        return None;
    }
    let mut out = [0u64; 3];
    for (i, s) in p.iter().enumerate() {
        if s.is_empty() || s.len() > 6 || !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        out[i] = s.parse().ok()?;
    }
    Some(out)
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

pub fn public_key() -> VerifyingKey {
    let raw: [u8; 32] = STANDARD.decode(RELEASE_PUBLIC_KEY_B64).expect("static key").try_into().expect("32 bytes");
    VerifyingKey::from_bytes(&raw).expect("valid key")
}

// ---------------------------------------------------------------- envelope (latest.json)

#[derive(Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub alg: String,
    pub signed: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Asset {
    pub kind: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha512: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub schema: u32,
    pub product: String,
    pub version: String,
    pub released: String,
    pub assets: BTreeMap<String, Asset>,
}

/// Verifies `latest.json` with `key` and checks the manifest's shape.
pub fn verify_envelope(text: &str, key: &VerifyingKey) -> Result<Manifest, UpdateError> {
    let env: Envelope = serde_json::from_str(text).map_err(|_| UpdateError("feed is not valid JSON"))?;
    if env.alg != "ed25519" {
        return Err(UpdateError("feed is not signed with ed25519"));
    }
    let sig = STANDARD.decode(&env.signature).map_err(|_| UpdateError("signature is malformed"))?;
    let sig = Signature::from_slice(&sig).map_err(|_| UpdateError("signature is malformed"))?;
    key.verify(env.signed.as_bytes(), &sig).map_err(|_| UpdateError("signature does not match"))?;
    let m: Manifest = serde_json::from_str(&env.signed).map_err(|_| UpdateError("signed manifest is not valid JSON"))?;
    if m.schema != 1 || m.product != PRODUCT || parse_version(&m.version).is_none() {
        return Err(UpdateError("signed manifest is not supported"));
    }
    for (k, a) in &m.assets {
        let kinds: &[&str] = if k.starts_with("mac-") {
            &["app-zip"]
        } else if k.starts_with("win-") {
            &["nsis", "msi"]
        } else if k.ends_with("-appimage") {
            &["appimage"]
        } else if k.ends_with("-deb") {
            &["deb"]
        } else {
            &[]
        };
        if !kinds.contains(&a.kind.as_str()) {
            return Err(UpdateError("asset kind does not fit its key"));
        }
        if a.kind != "deb" {
            let sha256_ok = a.sha256.as_deref().is_some_and(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            let sha512_ok = a.sha512.as_deref().is_some_and(|h| h.len() == 88 && h.ends_with("=="));
            if !sha256_ok || !sha512_ok || a.size.unwrap_or(0) == 0 {
                return Err(UpdateError("asset checksums are missing"));
            }
        }
    }
    Ok(m)
}

pub fn sign_envelope(manifest: &Manifest, key: &SigningKey) -> String {
    let signed = serde_json::to_string(manifest).expect("serializable");
    let signature = STANDARD.encode(key.sign(signed.as_bytes()).to_bytes());
    serde_json::to_string_pretty(&Envelope { alg: "ed25519".into(), signed, signature }).expect("serializable")
}

// ---------------------------------------------------------------- minisign (in-app updater)

/// Minisign key id derived from the public key (first 8 bytes of SHA-256), so
/// the same release key always yields the same id.
pub fn key_id(pk: &VerifyingKey) -> [u8; 8] {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(pk.as_bytes());
    d[..8].try_into().expect("8 bytes")
}

/// The public key as a minisign public key file.
pub fn minisign_public_key(pk: &VerifyingKey) -> String {
    let mut raw = Vec::with_capacity(42);
    raw.extend_from_slice(b"Ed");
    raw.extend_from_slice(&key_id(pk));
    raw.extend_from_slice(pk.as_bytes());
    format!("untrusted comment: openwises desktop release key\n{}\n", STANDARD.encode(raw))
}

/// The `pubkey` value of the updater configuration: base64 of the key file text.
pub fn updater_pubkey(pk: &VerifyingKey) -> String {
    STANDARD.encode(minisign_public_key(pk))
}

/// Minisign signature (prehashed, BLAKE2b-512) of `data`, as the file text.
pub fn minisign_sign(data: &[u8], key: &SigningKey, file_name: &str, timestamp: i64) -> String {
    let pk = key.verifying_key();
    let hash = Blake2b512::digest(data);
    let sig = key.sign(&hash);
    let mut sig_raw = Vec::with_capacity(74);
    sig_raw.extend_from_slice(b"ED");
    sig_raw.extend_from_slice(&key_id(&pk));
    sig_raw.extend_from_slice(&sig.to_bytes());
    let safe_name: String = file_name.chars().filter(|c| !c.is_control()).collect();
    let trusted = format!("timestamp:{timestamp}\tfile:{safe_name}\thashed");
    let mut global = sig.to_bytes().to_vec();
    global.extend_from_slice(trusted.as_bytes());
    let global_sig = key.sign(&global);
    format!("untrusted comment: signature from openwises desktop release key\n{}\ntrusted comment: {trusted}\n{}\n", STANDARD.encode(sig_raw), STANDARD.encode(global_sig.to_bytes()))
}

/// The in-app updater's feed document.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TauriPlatform {
    pub signature: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TauriFeed {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    pub pub_date: String,
    pub platforms: BTreeMap<String, TauriPlatform>,
}

/// Reads a PKCS#8 PEM ed25519 private key (`openssl genpkey -algorithm ed25519`).
pub fn signing_key_from_pem(pem: &str) -> Result<SigningKey, UpdateError> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = STANDARD.decode(body.trim()).map_err(|_| UpdateError("key file is not PEM"))?;
    const PREFIX: [u8; 16] = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];
    if der.len() != 48 || der[..16] != PREFIX {
        return Err(UpdateError("key file is not an ed25519 private key"));
    }
    let seed: [u8; 32] = der[16..].try_into().expect("32 bytes");
    Ok(SigningKey::from_bytes(&seed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn asset(kind: &str) -> Asset {
        Asset { kind: kind.into(), url: "0.2.0/x".into(), fallback: None, size: Some(10), sha256: Some("a".repeat(64)), sha512: Some(format!("{}==", "A".repeat(86))), args: None }
    }

    fn manifest() -> Manifest {
        let mut assets = BTreeMap::new();
        assets.insert("linux-x64-appimage".into(), asset("appimage"));
        assets.insert("win-x64".into(), Asset { args: Some(vec!["/S".into()]), ..asset("nsis") });
        assets.insert("linux-x64-deb".into(), Asset { size: None, sha256: None, sha512: None, ..asset("deb") });
        Manifest { schema: 1, product: PRODUCT.into(), version: "0.2.0".into(), released: "2026-11-11T00:00:00Z".into(), assets }
    }

    #[test]
    fn versions() {
        assert!(is_newer("0.2.0", "0.1.1"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.1.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2", "0.1.0"));
        assert!(!is_newer("1.0.0-beta", "0.1.0"));
    }

    #[test]
    fn envelope_round_trip_and_tampering() {
        let k = test_key();
        let text = sign_envelope(&manifest(), &k);
        assert_eq!(verify_envelope(&text, &k.verifying_key()).unwrap(), manifest());
        // Wrong key.
        assert_eq!(verify_envelope(&text, &public_key()).unwrap_err().0, "signature does not match");
        // Tampered manifest.
        let mut env: Envelope = serde_json::from_str(&text).unwrap();
        env.signed = env.signed.replace("0.2.0", "9.9.9");
        assert!(verify_envelope(&serde_json::to_string(&env).unwrap(), &k.verifying_key()).is_err());
        // Other algorithm / unsigned.
        let mut env: Envelope = serde_json::from_str(&text).unwrap();
        env.alg = "none".into();
        assert!(verify_envelope(&serde_json::to_string(&env).unwrap(), &k.verifying_key()).is_err());
        assert!(verify_envelope("{}", &k.verifying_key()).is_err());
        // A kind that does not fit its key is refused even when signed.
        let mut m = manifest();
        m.assets.insert("mac-arm64".into(), asset("nsis"));
        assert!(verify_envelope(&sign_envelope(&m, &k), &k.verifying_key()).is_err());
        let mut m = manifest();
        m.assets.get_mut("win-x64").unwrap().sha512 = None;
        assert!(verify_envelope(&sign_envelope(&m, &k), &k.verifying_key()).is_err());
    }

    /// Interop with the 0.1.1 updater: its verifier reads exactly this envelope
    /// shape (alg/signed/signature) with the release public key.
    #[test]
    fn release_public_key_is_the_0_1_1_key() {
        assert_eq!(public_key().as_bytes().len(), 32);
        let der_b64 = "MCowBQYDK2VwAyEAkgB60pPACI4HiCU5/Y14cTE489+dMLAucZH6VyqKZUk=";
        let der = STANDARD.decode(der_b64).unwrap();
        assert_eq!(&der[12..], public_key().as_bytes());
    }

    #[test]
    fn minisign_signatures_verify_with_the_updater_verifier() {
        let k = test_key();
        let pk_text = minisign_public_key(&k.verifying_key());
        let data = b"installer bytes".repeat(1000);
        let sig_text = minisign_sign(&data, &k, "OpenWises-Desktop_0.2.0_amd64.AppImage", 1_794_355_200);
        let pk = minisign_verify::PublicKey::decode(&pk_text).unwrap();
        let sig = minisign_verify::Signature::decode(&sig_text).unwrap();
        pk.verify(&data, &sig, false).unwrap();
        assert!(pk.verify(b"other bytes", &sig, false).is_err());
        // Another key's signature is refused.
        let other = SigningKey::from_bytes(&[9u8; 32]);
        let bad = minisign_verify::Signature::decode(&minisign_sign(&data, &other, "x", 0)).unwrap();
        assert!(pk.verify(&data, &bad, false).is_err());
        // The config value is base64 of the key file (what the updater decodes).
        let decoded = String::from_utf8(STANDARD.decode(updater_pubkey(&k.verifying_key())).unwrap()).unwrap();
        assert_eq!(decoded, pk_text);
    }

    #[test]
    fn pem_private_key() {
        let k = test_key();
        let mut der = vec![0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];
        der.extend_from_slice(&k.to_bytes());
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", STANDARD.encode(&der));
        assert_eq!(signing_key_from_pem(&pem).unwrap().verifying_key(), k.verifying_key());
        assert!(signing_key_from_pem("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----").is_err());
    }
}
