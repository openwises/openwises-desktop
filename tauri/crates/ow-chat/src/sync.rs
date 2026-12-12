//! Keeping the copies in step: the in-memory vault, the local encrypted copy on
//! this computer (primary since 0.3.58, local-first) and, only while the user's
//! 「同步对话到云端」 is on, the cloud workspace.
//!
//! - Pull: list the workspace, fetch only files whose time/size changed since
//!   the last pass, decrypt, merge record by record (last writer per id,
//!   tombstones final for conversations).
//! - Push: seal and upload what changed here, remove files of deleted
//!   conversations; the same changes go to the local copy.
//! - Anything that fails to decrypt is skipped and reported, never trusted.
use crate::crypto::{self, CryptoError, DataKey};
use crate::record::{Path, Record};
use crate::store::{BlobStore, DirStore, StoreError};
use crate::vault::{Changes, Merge, Vault};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
pub struct Report {
    pub fetched: usize,
    pub taken: usize,
    pub written: usize,
    pub removed: usize,
    /// Objects that failed verification (changed or moved): skipped.
    pub tampered: Vec<String>,
    /// Objects sealed with another key.
    pub other_key: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SyncError {
    Store(StoreError),
    /// The workspace's key check does not open with this device's key.
    KeyMismatch,
}

impl From<StoreError> for SyncError {
    fn from(e: StoreError) -> Self {
        SyncError::Store(e)
    }
}

/// What this device last saw in a store (path -> (mtime, size)).
#[derive(Debug, Default, Clone)]
pub struct Seen(pub HashMap<String, (i64, u64)>);

fn decode(key: &DataKey, path: &str, blob: &[u8], rep: &mut Report) -> Option<(Path, Record)> {
    let p = Path::parse(path)?;
    if p == Path::KeyCheck {
        return None;
    }
    match crypto::open(key, path, blob) {
        Ok(plain) => match serde_json::from_slice::<Record>(&plain) {
            Ok(r) if r.fits(&p) => Some((p, r)),
            _ => {
                rep.tampered.push(path.to_string());
                None
            }
        },
        Err(CryptoError::WrongKey) => {
            rep.other_key += 1;
            None
        }
        Err(_) => {
            rep.tampered.push(path.to_string());
            None
        }
    }
}

pub fn seal_record(key: &DataKey, path: &str, r: &Record) -> Vec<u8> {
    crypto::seal(key, path, &serde_json::to_vec(r).expect("records serialize"))
}

/// Key state of a store: no key check yet (new), matches, or another key.
pub async fn key_state<S: BlobStore>(key: Option<&DataKey>, store: &S) -> Result<KeyState, StoreError> {
    let got = store.get(&[crypto::KEY_CHECK_PATH.to_string()]).await?;
    let Some((_, blob)) = got.into_iter().next() else { return Ok(KeyState::Fresh) };
    Ok(match key {
        Some(k) if crypto::key_matches(k, &blob) => KeyState::Matches,
        Some(_) => KeyState::Mismatch,
        None => KeyState::NeedKey,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyState {
    /// Nothing stored yet: this device may create the account key.
    Fresh,
    Matches,
    /// History exists but this device has no key: approve from a signed-in device.
    NeedKey,
    /// This device has a different key.
    Mismatch,
}

pub async fn write_key_check<S: BlobStore>(key: &DataKey, store: &S) -> Result<(), StoreError> {
    store.put(&[(crypto::KEY_CHECK_PATH.to_string(), crypto::key_check_blob(key))]).await
}

/// Reads every record from a store into the vault (start-up from the local copy).
pub async fn load<S: BlobStore>(vault: &mut Vault, key: &DataKey, store: &S, seen: &mut Seen) -> Result<Report, SyncError> {
    pull(vault, key, store, seen, None).await
}

/// 0.3.58 local-first migration: copies everything readable from `cloud` into the
/// vault and the local copy, once. Read only on the cloud side: nothing there is
/// written, moved or removed.
pub async fn copy_to_local<S: BlobStore>(vault: &mut Vault, key: &DataKey, cloud: &S, local: &DirStore) -> Result<Report, SyncError> {
    let rep = pull(vault, key, cloud, &mut Seen::default(), Some(local)).await?;
    push::<S>(vault, key, None, Some(local)).await?;
    Ok(rep)
}

/// Fetches what changed in `store`, merges it, and mirrors what was taken into `mirror`.
pub async fn pull<S: BlobStore>(vault: &mut Vault, key: &DataKey, store: &S, seen: &mut Seen, mirror: Option<&DirStore>) -> Result<Report, SyncError> {
    let mut rep = Report::default();
    let list = store.list().await?;
    let listed: HashSet<String> = list.iter().map(|e| e.path.clone()).collect();
    let want: Vec<String> = list.iter().filter(|e| e.path != crypto::KEY_CHECK_PATH && seen.0.get(&e.path) != Some(&(e.mtime, e.size))).map(|e| e.path.clone()).collect();
    let blobs = if want.is_empty() { Vec::new() } else { store.get(&want).await? };
    rep.fetched = blobs.len();
    // Conversations first, so tombstones apply before their messages arrive.
    let mut decoded: Vec<(String, Vec<u8>, Path, Record)> = Vec::new();
    for (path, blob) in blobs {
        if let Some((p, r)) = decode(key, &path, &blob, &mut rep) {
            decoded.push((path, blob, p, r));
        }
    }
    decoded.sort_by_key(|(_, _, p, _)| !matches!(p, Path::Conv(_)));
    let mut to_mirror = Vec::new();
    for (path, blob, p, r) in decoded {
        match vault.merge(&p, r) {
            Merge::Taken => {
                rep.taken += 1;
                to_mirror.push((path, blob));
            }
            Merge::Same => to_mirror.push((path, blob)),
            Merge::KeptOurs | Merge::Dropped => {}
        }
    }
    for e in &list {
        seen.0.insert(e.path.clone(), (e.mtime, e.size));
    }
    seen.0.retain(|p, _| listed.contains(p));
    if rep.other_key > 0 && rep.taken == 0 && rep.fetched == rep.other_key {
        return Err(SyncError::KeyMismatch);
    }
    // Records this side has that the store lacks get written back to it.
    let mut missing: Vec<Path> = Vec::new();
    for c in vault.convs.keys() {
        let p = Path::Conv(c.clone());
        if !listed.contains(&p.text()) {
            missing.push(p);
        }
    }
    for (c, ms) in &vault.msgs {
        for m in ms.keys() {
            let p = Path::Msg(c.clone(), m.clone());
            if !listed.contains(&p.text()) {
                missing.push(p);
            }
        }
    }
    for (c, xs) in &vault.atts {
        for a in xs.keys() {
            let p = Path::Att(c.clone(), a.clone());
            if !listed.contains(&p.text()) {
                missing.push(p);
            }
        }
    }
    for m in vault.mems.keys() {
        let p = Path::Mem(m.clone());
        if !listed.contains(&p.text()) {
            missing.push(p);
        }
    }
    for n in vault.caches.keys() {
        let p = Path::Cache(n.clone());
        if !listed.contains(&p.text()) {
            missing.push(p);
        }
    }
    if vault.settings.updated > 0 && !listed.contains(&Path::Settings.text()) {
        missing.push(Path::Settings);
    }
    for p in missing {
        vault.mark_dirty(&p);
    }
    if let Some(m) = mirror {
        if !to_mirror.is_empty() {
            let _ = m.put(&to_mirror).await;
        }
    }
    Ok(rep)
}

/// Seals and writes pending changes to the workspace, then to the local copy.
/// On a workspace failure the changes stay pending (and the local copy is not
/// touched), so nothing is lost.
pub async fn push<S: BlobStore>(vault: &mut Vault, key: &DataKey, remote: Option<&S>, local: Option<&DirStore>) -> Result<Report, SyncError> {
    let mut rep = Report::default();
    let ch: Changes = vault.take_changes();
    if ch.is_empty() {
        return Ok(rep);
    }
    let sealed: Vec<(String, Vec<u8>)> = ch.write.iter().map(|(p, r)| (p.clone(), seal_record(key, p, r))).collect();
    if let Some(r) = remote {
        let res = async {
            r.put(&sealed).await?;
            if !ch.remove.is_empty() {
                r.remove(&ch.remove).await?;
            }
            Ok::<(), StoreError>(())
        }
        .await;
        if let Err(e) = res {
            vault.restore_changes(ch);
            return Err(SyncError::Store(e));
        }
    }
    if let Some(l) = local {
        let res = async {
            l.put(&sealed).await?;
            l.remove(&ch.remove).await?;
            Ok::<(), StoreError>(())
        }
        .await;
        if res.is_err() && remote.is_none() {
            vault.restore_changes(ch.clone());
        }
    } else if remote.is_none() {
        // Nowhere to write right now: keep the changes pending.
        vault.restore_changes(ch.clone());
        return Ok(rep);
    }
    rep.written = sealed.len();
    rep.removed = ch.remove.len();
    Ok(rep)
}
