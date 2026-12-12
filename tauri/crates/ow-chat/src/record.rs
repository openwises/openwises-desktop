//! What is stored: conversations, messages, attachments, memory notes and the
//! shared chat settings, one encrypted file each under `~/.openwises/` in the
//! user's cloud workspace (and the same files in the local copy when
//! 「同步到本机」 is on).
//!
//! ```text
//! chats/keycheck.owc                 the key check (see crypto)
//! chats/settings.owc                 retention, memory on/off
//! chats/<conv>/conv.owc              title, pin, system prompt, model, summary, tombstone
//! chats/<conv>/<msg>.msg.owc         one message (last writer per message id wins)
//! chats/<conv>/<att>.att.owc         one attachment (image or text file)
//! memory/<id>.mem.owc                one memory note
//! cache/<name>.owc                   caches (model list), same rules
//! ```
//!
//! Every record carries `updated` (ms) and the writing `device`; on conflict the
//! larger `(updated, device)` wins. Deleting writes a tombstone (`deleted`) so
//! other devices remove their copies instead of bringing them back; a deleted
//! conversation is final.
use serde::{Deserialize, Serialize};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// 32 lowercase hex characters (128 random bits).
pub fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

pub fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub fn valid_cache_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Path {
    KeyCheck,
    Settings,
    Conv(String),
    Msg(String, String),
    Att(String, String),
    Mem(String),
    Cache(String),
}

impl Path {
    pub fn text(&self) -> String {
        match self {
            Path::KeyCheck => crate::crypto::KEY_CHECK_PATH.to_string(),
            Path::Settings => "chats/settings.owc".into(),
            Path::Conv(c) => format!("chats/{c}/conv.owc"),
            Path::Msg(c, m) => format!("chats/{c}/{m}.msg.owc"),
            Path::Att(c, a) => format!("chats/{c}/{a}.att.owc"),
            Path::Mem(id) => format!("memory/{id}.mem.owc"),
            Path::Cache(n) => format!("cache/{n}.owc"),
        }
    }

    /// Parses a stored path; anything else is ignored (never fetched or written).
    pub fn parse(p: &str) -> Option<Path> {
        let parts: Vec<&str> = p.split('/').collect();
        match parts.as_slice() {
            ["chats", "keycheck.owc"] => Some(Path::KeyCheck),
            ["chats", "settings.owc"] => Some(Path::Settings),
            ["chats", c, "conv.owc"] if valid_id(c) => Some(Path::Conv(c.to_string())),
            ["chats", c, f] if valid_id(c) => {
                if let Some(m) = f.strip_suffix(".msg.owc").filter(|m| valid_id(m)) {
                    Some(Path::Msg(c.to_string(), m.to_string()))
                } else {
                    f.strip_suffix(".att.owc").filter(|a| valid_id(a)).map(|a| Path::Att(c.to_string(), a.to_string()))
                }
            }
            ["memory", f] => f.strip_suffix(".mem.owc").filter(|m| valid_id(m)).map(|m| Path::Mem(m.to_string())),
            ["cache", f] => f.strip_suffix(".owc").filter(|n| valid_cache_name(n)).map(|n| Path::Cache(n.to_string())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Compaction {
    /// Messages up to and including this one are represented by `summary`.
    pub upto: String,
    pub summary: String,
    pub at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    /// Per-conversation system prompt (advanced).
    pub system: String,
    pub model: String,
    pub created: i64,
    pub updated: i64,
    /// Last activity (new message), for ordering; `updated` is the record stamp.
    pub active: i64,
    pub device: String,
    pub deleted: bool,
    pub compaction: Option<Compaction>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AttRef {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Proposal {
    pub text: String,
    /// pending | saved | dismissed
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub conv: String,
    /// user | assistant
    pub role: String,
    pub text: String,
    pub attachments: Vec<AttRef>,
    pub created: i64,
    pub updated: i64,
    pub device: String,
    pub deleted: bool,
    pub model: String,
    pub usage: Option<Usage>,
    /// The reply was stopped by the user before it finished.
    pub stopped: bool,
    pub error: String,
    /// Memory notes the assistant suggested in this reply.
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Attachment {
    pub id: String,
    pub conv: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Base64 of the file.
    pub data: String,
    pub created: i64,
    pub updated: i64,
    pub device: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MemoryItem {
    pub id: String,
    pub text: String,
    /// user | assistant (suggested by the assistant and confirmed by the user)
    pub source: String,
    pub created: i64,
    pub updated: i64,
    pub device: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChatSettings {
    /// 0 = keep forever (default); otherwise 30 or 90 days.
    pub retention_days: u32,
    pub memory_enabled: bool,
    pub updated: i64,
    pub device: String,
}

impl Default for ChatSettings {
    fn default() -> Self {
        ChatSettings { retention_days: 0, memory_enabled: true, updated: 0, device: String::new() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CacheEntry {
    pub name: String,
    pub value: serde_json::Value,
    pub updated: i64,
    pub device: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Record {
    Conv(Conversation),
    Msg(Message),
    Att(Attachment),
    Mem(MemoryItem),
    Settings(ChatSettings),
    Cache(CacheEntry),
}

impl Record {
    pub fn stamp(&self) -> (i64, &str) {
        match self {
            Record::Conv(r) => (r.updated, &r.device),
            Record::Msg(r) => (r.updated, &r.device),
            Record::Att(r) => (r.updated, &r.device),
            Record::Mem(r) => (r.updated, &r.device),
            Record::Settings(r) => (r.updated, &r.device),
            Record::Cache(r) => (r.updated, &r.device),
        }
    }

    /// The record really belongs at `path` (ids inside match the path).
    pub fn fits(&self, path: &Path) -> bool {
        match (self, path) {
            (Record::Conv(r), Path::Conv(c)) => &r.id == c,
            (Record::Msg(r), Path::Msg(c, m)) => &r.conv == c && &r.id == m,
            (Record::Att(r), Path::Att(c, a)) => &r.conv == c && &r.id == a,
            (Record::Mem(r), Path::Mem(m)) => &r.id == m,
            (Record::Settings(_), Path::Settings) => true,
            (Record::Cache(r), Path::Cache(n)) => &r.name == n,
            _ => false,
        }
    }
}

/// `a` wins over `b` (last writer; device id breaks exact ties).
pub fn newer(a: (i64, &str), b: (i64, &str)) -> bool {
    a.0 > b.0 || (a.0 == b.0 && a.1 > b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        let c = new_id();
        let m = new_id();
        for p in [Path::KeyCheck, Path::Settings, Path::Conv(c.clone()), Path::Msg(c.clone(), m.clone()), Path::Att(c.clone(), m.clone()), Path::Mem(m.clone()), Path::Cache("models".into())] {
            assert_eq!(Path::parse(&p.text()), Some(p));
        }
        for bad in ["chats/../x/conv.owc", "chats/ABC/conv.owc", "memory/x.mem.owc", "chats/settings", "/etc/passwd", "cache/../../x.owc", "chats/a/b/c"] {
            assert_eq!(Path::parse(bad), None, "{bad}");
        }
    }
}
