//! Two devices sharing one cloud workspace: merge, last writer per message,
//! tombstones, retention, the local copy, tamper handling, and the real
//! workspace shell scripts run against a temporary HOME.
use ow_chat::crypto::{self, DataKey};
use ow_chat::record::{Message, Path, Record};
use ow_chat::store::*;
use ow_chat::sync::{self, KeyState, Seen, SyncError};
use ow_chat::vault::Vault;

fn user(t: &str) -> Message {
    Message { role: "user".into(), text: t.into(), ..Default::default() }
}

struct Dev {
    v: Vault,
    seen: Seen,
}

impl Dev {
    fn new(name: &str) -> Self {
        Dev { v: Vault::new(name), seen: Seen::default() }
    }
    async fn sync<S: BlobStore>(&mut self, key: &DataKey, remote: &S, local: Option<&DirStore>) {
        sync::pull(&mut self.v, key, remote, &mut self.seen, local).await.unwrap();
        sync::push(&mut self.v, key, Some(remote), local).await.unwrap();
    }
}

#[tokio::test]
async fn two_devices_merge_and_tombstones() {
    let key = DataKey::generate();
    let cloud = MemStore::new();
    assert_eq!(sync::key_state(Some(&key), &cloud).await.unwrap(), KeyState::Fresh);
    sync::write_key_check(&key, &cloud).await.unwrap();
    assert_eq!(sync::key_state(Some(&key), &cloud).await.unwrap(), KeyState::Matches);
    assert_eq!(sync::key_state(None, &cloud).await.unwrap(), KeyState::NeedKey);
    assert_eq!(sync::key_state(Some(&DataKey::generate()), &cloud).await.unwrap(), KeyState::Mismatch);

    let mut a = Dev::new("devA");
    let mut b = Dev::new("devB");
    let c = a.v.create_conv("claude-x", "");
    let m1 = a.v.add_message(&c.id, user("first")).unwrap();
    a.sync(&key, &cloud, None).await;
    // Nothing readable is stored: every file is sealed.
    for (p, (blob, _)) in cloud.files.lock().unwrap().iter() {
        assert!(!String::from_utf8_lossy(blob).contains("first"), "{p} leaks plaintext");
    }
    b.sync(&key, &cloud, None).await;
    assert_eq!(b.v.messages(&c.id).len(), 1);

    // Concurrent edits of the same message: the later write wins on both.
    a.v.update_message(&c.id, &m1.id, |m| m.text = "edit by A".into());
    std::thread::sleep(std::time::Duration::from_millis(3));
    b.v.update_message(&c.id, &m1.id, |m| m.text = "edit by B".into());
    // Different messages added on both sides are all kept.
    a.v.add_message(&c.id, user("from A")).unwrap();
    b.v.add_message(&c.id, user("from B")).unwrap();
    a.sync(&key, &cloud, None).await;
    b.sync(&key, &cloud, None).await;
    a.sync(&key, &cloud, None).await;
    for d in [&a, &b] {
        let texts: Vec<String> = d.v.messages(&c.id).iter().map(|m| m.text.clone()).collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
        assert!(texts.contains(&"edit by B".to_string()));
        assert!(texts.contains(&"from A".to_string()) && texts.contains(&"from B".to_string()));
    }

    // A message tombstone (regenerate) propagates.
    let gone = a.v.messages(&c.id)[1].id.clone();
    a.v.delete_message(&c.id, &gone);
    a.sync(&key, &cloud, None).await;
    b.sync(&key, &cloud, None).await;
    assert_eq!(b.v.messages(&c.id).len(), 2);

    // Delete = delete everywhere; a stale edit on B never brings it back.
    b.v.add_message(&c.id, user("written while A deletes")).unwrap();
    a.v.delete_conv(&c.id);
    a.sync(&key, &cloud, None).await;
    b.sync(&key, &cloud, None).await;
    a.sync(&key, &cloud, None).await;
    assert!(a.v.conv(&c.id).is_none() && b.v.conv(&c.id).is_none());
    let left: Vec<String> = cloud.files.lock().unwrap().keys().filter(|p| p.contains(&c.id)).cloned().collect();
    assert_eq!(left, vec![Path::Conv(c.id.clone()).text()], "only the tombstone remains");
    // The tombstone holds no content.
    let blob = cloud.raw(&Path::Conv(c.id.clone()).text()).unwrap();
    let rec: Record = serde_json::from_slice(&crypto::open(&key, &Path::Conv(c.id.clone()).text(), &blob).unwrap()).unwrap();
    assert!(matches!(rec, Record::Conv(ref x) if x.deleted && x.title.is_empty()));

    // A fresh device sees nothing of it.
    let mut c3 = Dev::new("devC");
    c3.sync(&key, &cloud, None).await;
    assert!(c3.v.list("").is_empty());
}

#[tokio::test]
async fn memory_settings_and_retention_sync() {
    let key = DataKey::generate();
    let cloud = MemStore::new();
    let mut a = Dev::new("a");
    let mut b = Dev::new("b");
    let m = a.v.add_memory("prefers short answers", "user");
    a.v.set_settings(|s| s.retention_days = 30);
    let old = a.v.create_conv("m", "");
    a.v.add_message(&old.id, user("old")).unwrap();
    a.sync(&key, &cloud, None).await;
    b.sync(&key, &cloud, None).await;
    assert_eq!(b.v.memories().len(), 1);
    assert_eq!(b.v.settings.retention_days, 30);
    b.v.forget_memory(&m.id);
    b.sync(&key, &cloud, None).await;
    a.sync(&key, &cloud, None).await;
    assert!(a.v.memories().is_empty());
    // Retention on B removes the old conversation everywhere.
    let future = ow_chat::record::now_ms() + 31 * 86_400_000;
    assert_eq!(b.v.purge_older_than(b.v.settings.retention_days, future), 1);
    b.sync(&key, &cloud, None).await;
    a.sync(&key, &cloud, None).await;
    assert!(a.v.conv(&old.id).is_none());
    assert!(!cloud.files.lock().unwrap().keys().any(|p| p.ends_with(".msg.owc")));
}

#[tokio::test]
async fn tampered_and_foreign_objects_are_skipped() {
    let key = DataKey::generate();
    let cloud = MemStore::new();
    let mut a = Dev::new("a");
    let c = a.v.create_conv("m", "");
    let m = a.v.add_message(&c.id, user("secret text")).unwrap();
    let m2 = a.v.add_message(&c.id, user("other")).unwrap();
    a.sync(&key, &cloud, None).await;
    // Someone with access to the workspace flips a byte, and copies one message over another.
    let p1 = Path::Msg(c.id.clone(), m.id.clone()).text();
    let p2 = Path::Msg(c.id.clone(), m2.id.clone()).text();
    let mut blob = cloud.raw(&p1).unwrap();
    let n = blob.len();
    blob[n - 5] ^= 0x20;
    cloud.set_raw(&p1, blob);
    cloud.set_raw(&p2, cloud.raw(&Path::Conv(c.id.clone()).text()).unwrap());
    let mut b = Dev::new("b");
    let rep = sync::pull(&mut b.v, &key, &cloud, &mut b.seen, None).await.unwrap();
    assert_eq!(rep.tampered.len(), 2, "{rep:?}");
    assert!(b.v.messages(&c.id).is_empty());
    // A device with another key is refused outright.
    let mut x = Dev::new("x");
    let err = sync::pull(&mut x.v, &DataKey::generate(), &cloud, &mut x.seen, None).await.unwrap_err();
    assert_eq!(err, SyncError::KeyMismatch);
}

#[tokio::test]
async fn local_copy_and_offline_changes() {
    let key = DataKey::generate();
    let cloud = MemStore::new();
    let dir = tempfile::tempdir().unwrap();
    let local = DirStore::new(dir.path().join("chat"));
    let mut a = Dev::new("a");
    let c = a.v.create_conv("m", "");
    a.v.add_message(&c.id, user("kept locally")).unwrap();
    a.sync(&key, &cloud, Some(&local)).await;
    // The local copy is sealed too, owner-only.
    let files = local.list().await.unwrap();
    assert_eq!(files.len(), 2);
    for e in &files {
        let raw = std::fs::read(dir.path().join("chat").join(&e.path)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("kept locally"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.path().join("chat").join(&e.path)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    // Subscription ended: no workspace. History still loads from the local copy.
    let mut later = Vault::new("a");
    sync::load(&mut later, &key, &local, &mut Seen::default()).await.unwrap();
    assert_eq!(later.messages(&c.id)[0].text, "kept locally");
    // A delete made while offline reaches the workspace on the next connection.
    later.delete_conv(&c.id);
    sync::push::<MemStore>(&mut later, &key, None, Some(&local)).await.unwrap();
    let mut back = Vault::new("a");
    let mut seen = Seen::default();
    sync::load(&mut back, &key, &local, &mut seen).await.unwrap();
    let mut rs = Seen::default();
    sync::pull(&mut back, &key, &cloud, &mut rs, Some(&local)).await.unwrap();
    sync::push(&mut back, &key, Some(&cloud), Some(&local)).await.unwrap();
    assert!(!cloud.files.lock().unwrap().keys().any(|p| p.ends_with(".msg.owc")));
    // Turning the local copy off wipes it.
    local.wipe().unwrap();
    assert!(!dir.path().join("chat").exists());
}

/// 0.3.58 local-first: on the first run the cloud history is copied into the local
/// store once; the cloud copy is left exactly as it was; later chats stay local
/// until cloud sync is turned on, which then uploads them too.
#[tokio::test]
async fn local_first_migration_keeps_the_cloud_untouched() {
    let key = DataKey::generate();
    let cloud = MemStore::new();
    sync::write_key_check(&key, &cloud).await.unwrap();
    let mut old = Dev::new("old");
    let c = old.v.create_conv("m", "");
    old.v.add_message(&c.id, user("from 0.3.57")).unwrap();
    old.v.add_memory("likes tea", "user");
    old.v.set_cache("agent-sessions", serde_json::json!({"v": 1, "sessions": []}));
    old.sync(&key, &cloud, None).await;
    let before: Vec<(String, Vec<u8>, i64)> = cloud.files.lock().unwrap().iter().map(|(p, (b, t))| (p.clone(), b.clone(), *t)).collect();

    let dir = tempfile::tempdir().unwrap();
    let local = DirStore::new(dir.path().join("chat"));
    let mut v = Vault::new("new");
    let rep = sync::copy_to_local(&mut v, &key, &cloud, &local).await.unwrap();
    assert!(rep.taken >= 3, "{rep:?}");
    let after: Vec<(String, Vec<u8>, i64)> = cloud.files.lock().unwrap().iter().map(|(p, (b, t))| (p.clone(), b.clone(), *t)).collect();
    assert_eq!(before, after, "the cloud copy is untouched");
    // History, memory and the conversation list now load from this computer alone.
    let mut again = Vault::new("new");
    sync::load(&mut again, &key, &local, &mut Seen::default()).await.unwrap();
    assert_eq!(again.messages(&c.id)[0].text, "from 0.3.57");
    assert_eq!(again.memories().len(), 1);
    assert!(again.caches.contains_key("agent-sessions"));
    // A new chat while cloud sync is off: local only.
    let n = again.create_conv("m", "");
    again.add_message(&n.id, user("local only")).unwrap();
    sync::push::<MemStore>(&mut again, &key, None, Some(&local)).await.unwrap();
    assert_eq!(cloud.files.lock().unwrap().len(), before.len());
    // Cloud sync turned on: everything kept here goes up.
    again.mark_all_dirty();
    sync::push(&mut again, &key, Some(&cloud), Some(&local)).await.unwrap();
    let mut other = Dev::new("other");
    other.sync(&key, &cloud, None).await;
    assert_eq!(other.v.messages(&n.id)[0].text, "local only");
    assert_eq!(other.v.messages(&c.id)[0].text, "from 0.3.57");
}

// ---- the workspace scripts, run with a local POSIX shell and a temporary HOME

struct LocalShell {
    home: std::path::PathBuf,
}

impl Shell for LocalShell {
    async fn run(&self, command: &str, stdin: Option<Vec<u8>>) -> StoreResult<ShellOutput> {
        use tokio::io::AsyncWriteExt;
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(command).env_clear().env("HOME", &self.home).env("PATH", "/usr/bin:/bin").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| StoreError::Unreachable(e.to_string()))?;
        let mut sin = child.stdin.take().unwrap();
        let data = stdin.unwrap_or_default();
        let w = tokio::spawn(async move {
            let _ = sin.write_all(&data).await;
        });
        let out = child.wait_with_output().await.map_err(|e| StoreError::Unreachable(e.to_string()))?;
        let _ = w.await;
        Ok(ShellOutput { code: out.status.code(), stdout: out.stdout, stderr: String::from_utf8_lossy(&out.stderr).into() })
    }
}

#[tokio::test]
async fn workspace_shell_store() {
    let home = tempfile::tempdir().unwrap();
    let store = ShellStore { shell: LocalShell { home: home.path().to_path_buf() } };
    assert!(store.list().await.unwrap().is_empty(), "no folder yet is fine");
    let key = DataKey::generate();
    sync::write_key_check(&key, &store).await.unwrap();
    let mut a = Dev::new("a");
    let c = a.v.create_conv("m", "sys");
    a.v.add_message(&c.id, user("over the shell")).unwrap();
    a.v.add_attachment(&c.id, "pic.png", "image/png", "iVBORw0KGgo=".into(), 8).unwrap();
    a.v.add_memory("likes tea", "user");
    a.sync(&key, &store, None).await;
    let list = store.list().await.unwrap();
    assert_eq!(list.len(), 5, "{list:?}"); // keycheck, conv, msg, att, memory
    let root = home.path().join(".openwises");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&root).unwrap().permissions().mode() & 0o777, 0o700);
        for e in &list {
            assert_eq!(std::fs::metadata(root.join(&e.path)).unwrap().permissions().mode() & 0o777, 0o600, "{}", e.path);
        }
    }
    assert!(!root.read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".incoming")));
    let mut b = Dev::new("b");
    b.sync(&key, &store, None).await;
    assert_eq!(b.v.messages(&c.id)[0].text, "over the shell");
    assert_eq!(b.v.memories()[0].text, "likes tea");
    assert_eq!(sync::key_state(Some(&key), &store).await.unwrap(), KeyState::Matches);
    // Second pass fetches nothing new.
    let rep = sync::pull(&mut b.v, &key, &store, &mut b.seen, None).await.unwrap();
    assert_eq!(rep.fetched, 0);
    b.v.delete_conv(&c.id);
    b.sync(&key, &store, None).await;
    let left: Vec<String> = store.list().await.unwrap().into_iter().map(|e| e.path).filter(|p| p.starts_with("chats/") && p.contains(&c.id)).collect();
    assert_eq!(left, vec![Path::Conv(c.id.clone()).text()]);
    // Paths outside the app's layout are never accepted.
    assert!(get_command(&["../../etc/passwd".into()]).is_none());
    assert!(remove_command(&["chats/x; rm -rf ~".into()]).is_none());
    assert!(tar_pack(&[("../x".into(), vec![1])]).is_err());
}
