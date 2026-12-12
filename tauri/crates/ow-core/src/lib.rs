//! OpenWises Desktop core logic, free of any window toolkit so it can be tested
//! on its own:
//! - `pkce` / `oauth`: "Sign in with OpenWises" (authorization code + PKCE,
//!   system browser, loopback redirect, refresh rotation, revoke).
//! - `api`: the centre's desktop API v1 (me, subscriptions, workspace, nodes).
//! - `ssh`: rules for connecting to a cloud workspace with the system OpenSSH
//!   client (hardened options, app-owned known_hosts, pinned host keys, local
//!   key lookup by fingerprint without reading private keys).
//! - `update`: the signed update feed (ed25519 envelope) and the minisign
//!   signatures used by the in-app updater, both from one release key.
//! - `usage`: the bottom usage bar (5-hour / weekly use per AI family, expiry).

pub mod api;
pub mod oauth;
pub mod pkce;
pub mod ssh;
pub mod update;
pub mod usage;

/// Seconds since the Unix epoch.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
