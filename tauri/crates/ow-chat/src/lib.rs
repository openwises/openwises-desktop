//! OpenWises Desktop chat, independent of the window toolkit so it can be
//! tested on its own.
//!
//! - `crypto`: per-account data key, sealed objects bound to their path.
//! - `record` / `vault`: what is stored and the in-memory working set
//!   (list, search, export, retention, memory, tombstones).
//! - `store` / `sync`: the cloud workspace (primary, `~/.openwises/`), the
//!   optional local encrypted copy, and merging between them.
//! - `llm` / `gateway`: request bodies, streaming, prompt caching,
//!   compaction, memory suggestions; HTTP to the node gateway through the
//!   workspace forward.
//! - `handoff`: the data key for a new device, approved on a signed-in one.

pub mod crypto;
pub mod gateway;
pub mod handoff;
pub mod llm;
pub mod record;
pub mod store;
pub mod sync;
pub mod vault;
