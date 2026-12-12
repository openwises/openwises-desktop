//! PKCE (RFC 7636, S256 only) and the authorization request URL.
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::Rng;
use sha2::{Digest, Sha256};

pub const CLIENT_ID: &str = "openwises-desktop-app";
pub const SCOPES: &str = "subscriptions:read workspaces:read nodes:read";
const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

fn random_unreserved(len: usize) -> String {
    let mut rng = rand::rngs::OsRng;
    (0..len).map(|_| UNRESERVED[rng.gen_range(0..UNRESERVED.len())] as char).collect()
}

/// One sign-in attempt: verifier (secret, stays in the app), challenge and state.
#[derive(Clone, Debug)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    pub fn new() -> Self {
        let verifier = random_unreserved(64);
        let challenge = challenge_for(&verifier);
        Pkce { verifier, challenge, state: random_unreserved(32) }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// BASE64URL(SHA256(verifier)) without padding (43 characters).
pub fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// RFC 7636 4.1: 43-128 characters of [A-Za-z0-9-._~].
pub fn valid_verifier(v: &str) -> bool {
    (43..=128).contains(&v.len()) && v.bytes().all(|b| UNRESERVED.contains(&b))
}

/// State as the centre accepts it: 16-256 characters of [A-Za-z0-9._~-].
pub fn valid_state(s: &str) -> bool {
    (16..=256).contains(&s.len()) && s.bytes().all(|b| UNRESERVED.contains(&b))
}

/// `{centre}/oauth/authorize?...` for the system browser.
pub fn authorize_url(centre: &url::Url, redirect_uri: &str, pkce: &Pkce, lang: &str) -> url::Url {
    let mut u = centre.join("/oauth/authorize").expect("static path");
    {
        let mut q = u.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", CLIENT_ID)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", SCOPES)
            .append_pair("state", &pkce.state)
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256");
        if !lang.is_empty() {
            q.append_pair("lang", crate::api::wire_lang(lang));
        }
    }
    u
}

/// Outcome of the redirect back to the app.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    Code(String),
    Denied,
    Error { code: String, description: String },
}

#[derive(Debug, PartialEq, Eq)]
pub enum CallbackError {
    /// Missing or different state: not our sign-in (ignored, keep waiting).
    StateMismatch,
    Malformed,
}

/// Parses the query of `/callback?code=..&state=..` (or `?error=..`), checking `state`.
pub fn parse_callback(query: &str, expected_state: &str) -> Result<Callback, CallbackError> {
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = String::new();
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => description = v.chars().take(300).collect(),
            _ => {}
        }
    }
    // Constant-time compare is not needed for a one-shot random state, but the
    // value must match exactly.
    if state.as_deref() != Some(expected_state) {
        return Err(CallbackError::StateMismatch);
    }
    if let Some(e) = error {
        if e == "access_denied" {
            return Ok(Callback::Denied);
        }
        return Ok(Callback::Error { code: e, description });
    }
    match code {
        Some(c) if !c.is_empty() && c.len() <= 512 => Ok(Callback::Code(c)),
        _ => Err(CallbackError::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_appendix_b_vector() {
        assert_eq!(challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn fresh_values_are_valid_and_unique() {
        let a = Pkce::new();
        let b = Pkce::new();
        assert!(valid_verifier(&a.verifier));
        assert!(valid_state(&a.state));
        assert_eq!(a.challenge.len(), 43);
        assert_eq!(a.challenge, challenge_for(&a.verifier));
        assert_ne!(a.verifier, b.verifier);
        assert_ne!(a.state, b.state);
        assert!(!valid_verifier("short"));
        assert!(!valid_verifier(&"a".repeat(129)));
        assert!(!valid_verifier(&format!("{}!", "a".repeat(50))));
    }

    #[test]
    fn authorize_url_has_every_parameter() {
        let p = Pkce { verifier: "v".repeat(43), challenge: "c".repeat(43), state: "s".repeat(32) };
        let u = authorize_url(&url::Url::parse("https://openwises.com").unwrap(), "http://127.0.0.1:53682/callback", &p, "zh");
        assert_eq!(u.path(), "/oauth/authorize");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], CLIENT_ID);
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:53682/callback");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["state"], p.state);
        assert_eq!(q["code_challenge"], p.challenge);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["lang"], "zh");
        assert!(!u.as_str().contains(&p.verifier), "the verifier never leaves the app");
    }

    #[test]
    fn callback_parsing_checks_state() {
        let st = "abcdefghijklmnop";
        assert_eq!(parse_callback("code=xyz&state=abcdefghijklmnop", st), Ok(Callback::Code("xyz".into())));
        assert_eq!(parse_callback("code=xyz&state=other", st), Err(CallbackError::StateMismatch));
        assert_eq!(parse_callback("code=xyz", st), Err(CallbackError::StateMismatch));
        assert_eq!(parse_callback("error=access_denied&state=abcdefghijklmnop", st), Ok(Callback::Denied));
        assert_eq!(
            parse_callback("error=invalid_scope&error_description=bad%20scope&state=abcdefghijklmnop", st),
            Ok(Callback::Error { code: "invalid_scope".into(), description: "bad scope".into() })
        );
        assert_eq!(parse_callback("state=abcdefghijklmnop", st), Err(CallbackError::Malformed));
    }
}
