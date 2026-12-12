//! The decrypted working set, held in memory only. It is filled from the
//! cloud workspace (and from the local encrypted copy when 「同步到本机」 is on),
//! merges records from other devices, tracks what must be written or removed,
//! and answers list / search / export. Nothing here touches the disk.
use crate::record::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub struct Vault {
    pub device: String,
    pub convs: BTreeMap<String, Conversation>,
    pub msgs: BTreeMap<String, BTreeMap<String, Message>>,
    pub atts: BTreeMap<String, BTreeMap<String, Attachment>>,
    pub mems: BTreeMap<String, MemoryItem>,
    pub settings: ChatSettings,
    pub caches: BTreeMap<String, CacheEntry>,
    dirty: BTreeSet<String>,
    removed: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// The incoming record replaced ours (or was new).
    Taken,
    /// Ours is newer or equal; it should be written back.
    KeptOurs,
    /// Equal: nothing to do.
    Same,
    /// The record belongs to a deleted conversation and should be removed.
    Dropped,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ConvSummary {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    pub model: String,
    pub active: i64,
    pub preview: String,
    pub messages: usize,
    /// Search hit text around the match (empty without a query).
    pub snippet: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub write: Vec<(String, Record)>,
    pub remove: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.write.is_empty() && self.remove.is_empty()
    }
}

fn clip(s: &str, n: usize) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n {
        t
    } else {
        format!("{}…", t.chars().take(n).collect::<String>())
    }
}

impl Vault {
    pub fn new(device: &str) -> Self {
        Vault { device: device.to_string(), ..Default::default() }
    }

    fn stamp(&self) -> (i64, String) {
        (now_ms(), self.device.clone())
    }

    fn touch(&mut self, p: Path) {
        let t = p.text();
        self.removed.remove(&t);
        self.dirty.insert(t);
    }

    fn drop_path(&mut self, t: String) {
        self.dirty.remove(&t);
        self.removed.insert(t);
    }

    pub fn current(&self, path: &Path) -> Option<Record> {
        Some(match path {
            Path::Conv(c) => Record::Conv(self.convs.get(c)?.clone()),
            Path::Msg(c, m) => Record::Msg(self.msgs.get(c)?.get(m)?.clone()),
            Path::Att(c, a) => Record::Att(self.atts.get(c)?.get(a)?.clone()),
            Path::Mem(m) => Record::Mem(self.mems.get(m)?.clone()),
            Path::Settings => {
                if self.settings.updated == 0 {
                    return None;
                }
                Record::Settings(self.settings.clone())
            }
            Path::Cache(n) => Record::Cache(self.caches.get(n)?.clone()),
            Path::KeyCheck => return None,
        })
    }

    fn conv_deleted(&self, c: &str) -> bool {
        self.convs.get(c).map(|x| x.deleted).unwrap_or(false)
    }

    /// Removes a conversation's messages and attachments everywhere.
    fn purge_children(&mut self, c: &str) {
        let msgs: Vec<String> = self.msgs.remove(c).map(|m| m.into_keys().collect()).unwrap_or_default();
        for m in msgs {
            self.drop_path(Path::Msg(c.into(), m).text());
        }
        let atts: Vec<String> = self.atts.remove(c).map(|m| m.into_keys().collect()).unwrap_or_default();
        for a in atts {
            self.drop_path(Path::Att(c.into(), a).text());
        }
    }

    /// Merges a record from storage (another device, the cloud or the local copy).
    pub fn merge(&mut self, path: &Path, rec: Record) -> Merge {
        if !rec.fits(path) {
            return Merge::Same;
        }
        let ours = self.current(path);
        // A deleted conversation is final, whatever the clocks say.
        if let (Path::Conv(c), Record::Conv(inc)) = (path, &rec) {
            let ours_deleted = self.conv_deleted(c);
            if inc.deleted && !ours_deleted {
                self.convs.insert(c.clone(), inc.clone());
                self.purge_children(c);
                return Merge::Taken;
            }
            if ours_deleted && !inc.deleted {
                self.dirty.insert(path.text());
                return Merge::KeptOurs;
            }
        }
        if let Path::Msg(c, _) | Path::Att(c, _) = path {
            if self.conv_deleted(c) {
                self.drop_path(path.text());
                return Merge::Dropped;
            }
        }
        match &ours {
            Some(o) if o == &rec => return Merge::Same,
            Some(o) if !newer(rec.stamp(), o.stamp()) => {
                self.dirty.insert(path.text());
                return Merge::KeptOurs;
            }
            _ => {}
        }
        self.put(path, rec);
        // Taken from storage: it is already stored there, not dirty for that copy.
        Merge::Taken
    }

    fn put(&mut self, path: &Path, rec: Record) {
        match (path, rec) {
            (Path::Conv(c), Record::Conv(r)) => {
                self.convs.insert(c.clone(), r);
            }
            (Path::Msg(c, m), Record::Msg(r)) => {
                self.msgs.entry(c.clone()).or_default().insert(m.clone(), r);
            }
            (Path::Att(c, a), Record::Att(r)) => {
                self.atts.entry(c.clone()).or_default().insert(a.clone(), r);
            }
            (Path::Mem(m), Record::Mem(r)) => {
                self.mems.insert(m.clone(), r);
            }
            (Path::Settings, Record::Settings(r)) => self.settings = r,
            (Path::Cache(n), Record::Cache(r)) => {
                self.caches.insert(n.clone(), r);
            }
            _ => {}
        }
    }

    /// Marks a record as needing a write (e.g. it exists only in one copy).
    /// Every record as changed (0.3.58: cloud sync turned on later uploads what was kept
    /// only on this computer meanwhile).
    pub fn mark_all_dirty(&mut self) {
        let mut paths = Vec::new();
        for c in self.convs.keys() { paths.push(Path::Conv(c.clone())); }
        for (c, ms) in &self.msgs { paths.extend(ms.keys().map(|m| Path::Msg(c.clone(), m.clone()))); }
        for (c, xs) in &self.atts { paths.extend(xs.keys().map(|a| Path::Att(c.clone(), a.clone()))); }
        paths.extend(self.mems.keys().map(|m| Path::Mem(m.clone())));
        paths.extend(self.caches.keys().map(|n| Path::Cache(n.clone())));
        paths.push(Path::Settings);
        for p in paths { self.mark_dirty(&p); }
    }

    pub fn mark_dirty(&mut self, path: &Path) {
        if self.current(path).is_some() {
            self.dirty.insert(path.text());
        }
    }

    pub fn has_changes(&self) -> bool {
        !self.dirty.is_empty() || !self.removed.is_empty()
    }

    /// What to write and remove in every copy; clears the pending lists.
    pub fn take_changes(&mut self) -> Changes {
        let mut out = Changes::default();
        for t in std::mem::take(&mut self.dirty) {
            if let Some(p) = Path::parse(&t) {
                if let Some(r) = self.current(&p) {
                    out.write.push((t, r));
                }
            }
        }
        out.remove = std::mem::take(&mut self.removed).into_iter().collect();
        out
    }

    /// Puts changes back after a failed write so the next attempt retries them.
    pub fn restore_changes(&mut self, c: Changes) {
        for (t, _) in c.write {
            self.dirty.insert(t);
        }
        for t in c.remove {
            self.removed.insert(t);
        }
    }

    // ------------------------------------------------------------ conversations

    pub fn create_conv(&mut self, model: &str, system: &str) -> Conversation {
        let (t, d) = self.stamp();
        let c = Conversation { id: new_id(), model: model.into(), system: system.into(), created: t, updated: t, active: t, device: d, ..Default::default() };
        self.convs.insert(c.id.clone(), c.clone());
        self.touch(Path::Conv(c.id.clone()));
        c
    }

    pub fn conv(&self, id: &str) -> Option<&Conversation> {
        self.convs.get(id).filter(|c| !c.deleted)
    }

    pub fn update_conv(&mut self, id: &str, f: impl FnOnce(&mut Conversation)) -> bool {
        let (t, d) = self.stamp();
        let Some(c) = self.convs.get_mut(id).filter(|c| !c.deleted) else { return false };
        f(c);
        c.updated = t.max(c.updated + 1);
        c.device = d;
        self.touch(Path::Conv(id.to_string()));
        true
    }

    /// Delete everywhere: a tombstone for the conversation, its files removed.
    pub fn delete_conv(&mut self, id: &str) -> bool {
        let (t, d) = self.stamp();
        let Some(c) = self.convs.get_mut(id).filter(|c| !c.deleted) else { return false };
        *c = Conversation { id: id.to_string(), created: c.created, updated: t.max(c.updated + 1), device: d, deleted: true, ..Default::default() };
        self.touch(Path::Conv(id.to_string()));
        self.purge_children(id);
        true
    }

    /// Live messages in order.
    pub fn messages(&self, conv: &str) -> Vec<&Message> {
        let mut v: Vec<&Message> = self.msgs.get(conv).map(|m| m.values().filter(|m| !m.deleted).collect()).unwrap_or_default();
        v.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        v
    }

    pub fn add_message(&mut self, conv: &str, mut m: Message) -> Option<Message> {
        if self.conv(conv).is_none() {
            return None;
        }
        let (t, d) = self.stamp();
        if m.id.is_empty() {
            m.id = new_id();
        }
        m.conv = conv.to_string();
        // Keep order strict even within one millisecond.
        let last = self.messages(conv).last().map(|x| x.created).unwrap_or(0);
        m.created = t.max(last + 1);
        m.updated = m.created;
        m.device = d;
        let p = Path::Msg(conv.into(), m.id.clone());
        self.msgs.entry(conv.to_string()).or_default().insert(m.id.clone(), m.clone());
        self.touch(p);
        let created = m.created;
        self.update_conv(conv, |c| {
            c.active = created;
            if c.title.is_empty() && m.role == "user" {
                c.title = clip(&m.text, 40);
            }
        });
        Some(m)
    }

    pub fn update_message(&mut self, conv: &str, id: &str, f: impl FnOnce(&mut Message)) -> Option<Message> {
        let (t, d) = self.stamp();
        let m = self.msgs.get_mut(conv)?.get_mut(id).filter(|m| !m.deleted)?;
        f(m);
        m.updated = t.max(m.updated + 1);
        m.device = d;
        let out = m.clone();
        self.touch(Path::Msg(conv.into(), id.into()));
        Some(out)
    }

    /// Message tombstone (regenerate / edit). Its attachments go with it.
    pub fn delete_message(&mut self, conv: &str, id: &str) -> bool {
        let (t, d) = self.stamp();
        let Some(m) = self.msgs.get_mut(conv).and_then(|x| x.get_mut(id)).filter(|m| !m.deleted) else { return false };
        let atts: Vec<String> = m.attachments.iter().map(|a| a.id.clone()).collect();
        *m = Message { id: id.into(), conv: conv.into(), role: m.role.clone(), created: m.created, updated: t.max(m.updated + 1), device: d, deleted: true, ..Default::default() };
        self.touch(Path::Msg(conv.into(), id.into()));
        for a in atts {
            self.delete_attachment(conv, &a);
        }
        true
    }

    pub fn add_attachment(&mut self, conv: &str, name: &str, mime: &str, data_b64: String, size: u64) -> Option<AttRef> {
        self.conv(conv)?;
        let (t, d) = self.stamp();
        let a = Attachment { id: new_id(), conv: conv.into(), name: name.into(), mime: mime.into(), size, data: data_b64, created: t, updated: t, device: d, deleted: false };
        let r = AttRef { id: a.id.clone(), name: a.name.clone(), mime: a.mime.clone(), size };
        self.atts.entry(conv.into()).or_default().insert(a.id.clone(), a.clone());
        self.touch(Path::Att(conv.into(), a.id));
        Some(r)
    }

    pub fn attachment(&self, conv: &str, id: &str) -> Option<&Attachment> {
        self.atts.get(conv)?.get(id).filter(|a| !a.deleted)
    }

    fn delete_attachment(&mut self, conv: &str, id: &str) {
        let (t, d) = self.stamp();
        if let Some(a) = self.atts.get_mut(conv).and_then(|x| x.get_mut(id)) {
            *a = Attachment { id: id.into(), conv: conv.into(), created: a.created, updated: t.max(a.updated + 1), device: d, deleted: true, ..Default::default() };
            self.touch(Path::Att(conv.into(), id.into()));
        }
    }

    // ------------------------------------------------------------ list, search, export

    /// Pinned first, then most recent activity. `query` searches titles,
    /// system prompts and message text (case-insensitive, every word must match).
    pub fn list(&self, query: &str) -> Vec<ConvSummary> {
        let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
        let mut out = Vec::new();
        for c in self.convs.values().filter(|c| !c.deleted) {
            let msgs = self.messages(&c.id);
            let mut snippet = String::new();
            if !words.is_empty() {
                let mut hay: Vec<&str> = vec![&c.title, &c.system];
                hay.extend(msgs.iter().map(|m| m.text.as_str()));
                let all = hay.iter().map(|h| h.to_lowercase()).collect::<Vec<_>>().join("\n");
                if !words.iter().all(|w| all.contains(w.as_str())) {
                    continue;
                }
                if let Some(m) = msgs.iter().find(|m| m.text.to_lowercase().contains(words[0].as_str())) {
                    snippet = around(&m.text, &words[0], 60);
                }
            }
            out.push(ConvSummary {
                id: c.id.clone(),
                title: c.title.clone(),
                pinned: c.pinned,
                model: c.model.clone(),
                active: c.active.max(c.created),
                preview: msgs.last().map(|m| clip(&strip_memory_markers(&m.text), 80)).unwrap_or_default(),
                messages: msgs.len(),
                snippet,
            });
        }
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.active.cmp(&a.active)).then(a.id.cmp(&b.id)));
        out
    }

    /// Markdown export of one conversation (attachments listed by name).
    pub fn export_markdown(&self, conv: &str, labels: &ExportLabels) -> Option<String> {
        let c = self.conv(conv)?;
        let mut s = format!("# {}\n\n", if c.title.is_empty() { &labels.untitled } else { &c.title });
        if !c.system.trim().is_empty() {
            s.push_str(&format!("> **{}**\n>\n", labels.system));
            for l in c.system.lines() {
                s.push_str(&format!("> {l}\n"));
            }
            s.push('\n');
        }
        for m in self.messages(conv) {
            let who = if m.role == "user" { &labels.user } else { &labels.assistant };
            let model = if m.role == "assistant" && !m.model.is_empty() { format!(" · {}", m.model) } else { String::new() };
            s.push_str(&format!("## {who}{model}\n\n"));
            for a in &m.attachments {
                s.push_str(&format!("- 📎 {}\n", a.name));
            }
            if !m.attachments.is_empty() {
                s.push('\n');
            }
            s.push_str(strip_memory_markers(&m.text).trim_end());
            s.push_str("\n\n");
        }
        Some(s)
    }

    // ------------------------------------------------------------ retention

    /// Deletes (everywhere) conversations with no activity in `days`; pinned
    /// ones are kept. Returns how many were removed.
    pub fn purge_older_than(&mut self, days: u32, now: i64) -> usize {
        if days == 0 {
            return 0;
        }
        let cutoff = now - days as i64 * 86_400_000;
        let old: Vec<String> = self.convs.values().filter(|c| !c.deleted && !c.pinned && c.active.max(c.created) < cutoff).map(|c| c.id.clone()).collect();
        for id in &old {
            self.delete_conv(id);
        }
        old.len()
    }

    pub fn set_settings(&mut self, f: impl FnOnce(&mut ChatSettings)) {
        let (t, d) = self.stamp();
        f(&mut self.settings);
        self.settings.updated = t.max(self.settings.updated + 1);
        self.settings.device = d;
        self.touch(Path::Settings);
    }

    // ------------------------------------------------------------ memory

    pub fn memories(&self) -> Vec<&MemoryItem> {
        let mut v: Vec<&MemoryItem> = self.mems.values().filter(|m| !m.deleted).collect();
        v.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        v
    }

    pub fn add_memory(&mut self, text: &str, source: &str) -> MemoryItem {
        let (t, d) = self.stamp();
        let m = MemoryItem { id: new_id(), text: text.trim().into(), source: source.into(), created: t, updated: t, device: d, deleted: false };
        self.mems.insert(m.id.clone(), m.clone());
        self.touch(Path::Mem(m.id.clone()));
        m
    }

    pub fn edit_memory(&mut self, id: &str, text: &str) -> bool {
        let (t, d) = self.stamp();
        let Some(m) = self.mems.get_mut(id).filter(|m| !m.deleted) else { return false };
        m.text = text.trim().into();
        m.updated = t.max(m.updated + 1);
        m.device = d;
        self.touch(Path::Mem(id.into()));
        true
    }

    pub fn forget_memory(&mut self, id: &str) -> bool {
        let (t, d) = self.stamp();
        let Some(m) = self.mems.get_mut(id).filter(|m| !m.deleted) else { return false };
        *m = MemoryItem { id: id.into(), created: m.created, updated: t.max(m.updated + 1), device: d, deleted: true, ..Default::default() };
        self.touch(Path::Mem(id.into()));
        true
    }

    // ------------------------------------------------------------ caches

    pub fn set_cache(&mut self, name: &str, value: serde_json::Value) {
        if !valid_cache_name(name) {
            return;
        }
        let (t, d) = self.stamp();
        let prev = self.caches.get(name).map(|c| c.updated).unwrap_or(0);
        self.caches.insert(name.into(), CacheEntry { name: name.into(), value, updated: t.max(prev + 1), device: d });
        self.touch(Path::Cache(name.into()));
    }
}

pub struct ExportLabels {
    pub untitled: String,
    pub system: String,
    pub user: String,
    pub assistant: String,
}

impl ExportLabels {
    pub fn for_lang(lang: &str) -> Self {
        if lang == "zh" {
            ExportLabels { untitled: "未命名对话".into(), system: "系统提示".into(), user: "我".into(), assistant: "助手".into() }
        } else {
            ExportLabels { untitled: "Untitled conversation".into(), system: "System prompt".into(), user: "You".into(), assistant: "Assistant".into() }
        }
    }
}

fn around(text: &str, word: &str, n: usize) -> String {
    let lower = text.to_lowercase();
    // Map the byte offset in the lowercased text back by char count.
    let Some(pos) = lower.find(word) else { return clip(text, n) };
    let idx = lower[..pos].chars().count();
    let chars: Vec<char> = text.chars().collect();
    let start = idx.saturating_sub(n / 3);
    let end = (start + n).min(chars.len());
    let s: String = chars[start..end].iter().collect();
    format!("{}{}{}", if start > 0 { "…" } else { "" }, clip(&s, n), if end < chars.len() { "…" } else { "" })
}

/// Removes the assistant's `[[remember: …]]` lines from shown / exported text.
pub fn strip_memory_markers(text: &str) -> String {
    let (clean, _) = crate::llm::split_memory_proposals(text);
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_search_export() {
        let mut v = Vault::new("devA");
        let c = v.create_conv("claude-x", "be brief");
        v.add_message(&c.id, Message { role: "user".into(), text: "Explain Rust lifetimes please".into(), ..Default::default() }).unwrap();
        v.add_message(&c.id, Message { role: "assistant".into(), text: "Lifetimes describe how long references live.\n[[remember: likes Rust]]".into(), model: "claude-x".into(), ..Default::default() }).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        let c2 = v.create_conv("claude-x", "");
        v.add_message(&c2.id, Message { role: "user".into(), text: "你好，世界".into(), ..Default::default() }).unwrap();
        let all = v.list("");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, c2.id, "most recent first");
        assert_eq!(v.list("lifetimes RUST")[0].id, c.id);
        assert!(v.list("lifetimes python").is_empty());
        assert_eq!(v.list("世界")[0].id, c2.id);
        v.update_conv(&c.id, |x| x.pinned = true);
        assert_eq!(v.list("")[0].id, c.id, "pinned first");
        assert_eq!(v.conv(&c.id).unwrap().title, "Explain Rust lifetimes please");
        let md = v.export_markdown(&c.id, &ExportLabels::for_lang("en")).unwrap();
        assert!(md.starts_with("# Explain Rust lifetimes please"));
        assert!(md.contains("> be brief"));
        assert!(md.contains("## Assistant · claude-x"));
        assert!(!md.contains("[[remember"));
    }

    #[test]
    fn retention_purge() {
        let mut v = Vault::new("d");
        let now = now_ms();
        let old = v.create_conv("m", "");
        let pinned = v.create_conv("m", "");
        let fresh = v.create_conv("m", "");
        v.add_message(&old.id, Message { role: "user".into(), text: "old".into(), ..Default::default() });
        for id in [&old.id, &pinned.id] {
            v.convs.get_mut(id.as_str()).unwrap().active = now - 40 * 86_400_000;
            v.convs.get_mut(id.as_str()).unwrap().created = now - 40 * 86_400_000;
        }
        v.update_conv(&pinned.id, |c| c.pinned = true);
        let _ = v.take_changes();
        assert_eq!(v.purge_older_than(0, now), 0, "forever keeps everything");
        assert_eq!(v.purge_older_than(90, now), 0);
        assert_eq!(v.purge_older_than(30, now), 1);
        assert!(v.conv(&old.id).is_none());
        assert!(v.conv(&pinned.id).is_some() && v.conv(&fresh.id).is_some());
        let ch = v.take_changes();
        assert!(ch.write.iter().any(|(p, r)| p == &Path::Conv(old.id.clone()).text() && matches!(r, Record::Conv(c) if c.deleted && c.title.is_empty())));
        assert_eq!(ch.remove.len(), 1, "the message file is removed everywhere");
    }
}
