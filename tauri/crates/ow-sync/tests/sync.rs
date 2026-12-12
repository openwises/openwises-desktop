//! Real two-folder sync through the agent: over a loopback pipe (python3 as a
//! local child) and over a throwaway local sshd.

use ow_sync::strings::status_line;
use ow_sync::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Pair {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    local: PathBuf,
    cloud: PathBuf,
    state: PathBuf,
}

fn pair() -> Pair {
    let tmp = tempfile::Builder::new().prefix("owsync-").tempdir().unwrap();
    // The protocol refuses symlink ancestors. macOS's temporary-directory
    // alias /var resolves to /private/var; native picker grants are likewise
    // stored as physical paths by the service.
    let root = fs::canonicalize(tmp.path()).unwrap();
    let local = root.join("local");
    let cloud = root.join("cloud");
    fs::create_dir(&local).unwrap();
    fs::create_dir(&cloud).unwrap();
    Pair { state: root.join("state").join("base.json"), root, local, cloud, _tmp: tmp }
}

fn opts(p: &Pair) -> SyncOptions {
    let mut o = SyncOptions::new(&p.local, p.cloud.to_string_lossy().to_string(), &p.state);
    o.debounce = Duration::from_millis(50);
    o.rescan = Duration::from_secs(600);
    o.remote_watch_sec = 0.2;
    o.backoff = vec![Duration::from_millis(100)];
    o
}

async fn wait_for<F: FnMut() -> bool>(mut f: F, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if f() {
            return;
        }
        if Instant::now() > end {
            panic!("timed out waiting");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn engine_with(o: SyncOptions, transport: Transport) -> FolderSync {
    let e = FolderSync::start(o, transport).await.unwrap();
    let e2 = e.clone();
    wait_for(move || e2.status().state != "connecting", 8000).await;
    e.sync_now().await;
    e
}

async fn engine_for(p: &Pair) -> FolderSync {
    engine_with(opts(p), loopback_transport("python3")).await
}

fn w(dir: &Path, rel: &str, s: impl AsRef<[u8]>) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn r(dir: &Path, rel: &str) -> Option<String> {
    fs::read(dir.join(rel)).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn tree(dir: &Path) -> Vec<String> {
    fn walk(d: &Path, pre: &str, out: &mut Vec<String>) {
        let mut names: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names {
            let p = d.join(&n);
            let rel = format!("{pre}{n}");
            if p.is_dir() {
                out.push(format!("{rel}/"));
                walk(&p, &format!("{rel}/"), out);
            } else {
                out.push(format!("{rel}={}", String::from_utf8_lossy(&fs::read(&p).unwrap())));
            }
        }
    }
    let mut out = vec![];
    walk(dir, "", &mut out);
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_run_merges_both_sides_then_create_modify_delete_both_directions() {
    let p = pair();
    w(&p.local, "a.txt", "A");
    w(&p.local, "src/x.js", "x");
    w(&p.cloud, "b.txt", "B");
    w(&p.cloud, "docs/readme.md", "r");
    let e = engine_for(&p).await;
    assert_eq!(tree(&p.local), tree(&p.cloud));
    assert_eq!(e.status().state, "synced");
    w(&p.local, "a.txt", "A2");
    w(&p.local, "new/deep/n.txt", "n");
    fs::remove_file(p.local.join("b.txt")).unwrap();
    e.sync_now().await;
    assert_eq!(r(&p.cloud, "a.txt").as_deref(), Some("A2"));
    assert_eq!(r(&p.cloud, "new/deep/n.txt").as_deref(), Some("n"));
    assert_eq!(r(&p.cloud, "b.txt"), None);
    w(&p.cloud, "docs/readme.md", "r2");
    w(&p.cloud, "c.txt", "C");
    fs::remove_dir_all(p.cloud.join("src")).unwrap();
    e.sync_now().await;
    assert_eq!(r(&p.local, "docs/readme.md").as_deref(), Some("r2"));
    assert_eq!(r(&p.local, "c.txt").as_deref(), Some("C"));
    assert!(!p.local.join("src").exists());
    assert_eq!(tree(&p.local), tree(&p.cloud));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renames_on_either_side() {
    let p = pair();
    w(&p.local, "old.txt", "o");
    w(&p.local, "dir/f.txt", "f");
    let e = engine_for(&p).await;
    fs::rename(p.local.join("old.txt"), p.local.join("renamed.txt")).unwrap();
    e.sync_now().await;
    assert_eq!(r(&p.cloud, "renamed.txt").as_deref(), Some("o"));
    assert_eq!(r(&p.cloud, "old.txt"), None);
    fs::rename(p.cloud.join("dir"), p.cloud.join("dir2")).unwrap();
    e.sync_now().await;
    assert_eq!(r(&p.local, "dir2/f.txt").as_deref(), Some("f"));
    assert!(!p.local.join("dir").exists());
    assert_eq!(tree(&p.local), tree(&p.cloud));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conflicting_edits_are_never_overwritten_keep_both_local_cloud() {
    let p = pair();
    for f in ["n.md", "m.md", "k.md"] {
        w(&p.local, f, "base");
    }
    let e = engine_for(&p).await;
    for f in ["n.md", "m.md", "k.md"] {
        w(&p.local, f, "LOCAL");
        w(&p.cloud, f, "CLOUD");
    }
    e.sync_now().await;
    let st = e.status();
    assert_eq!(st.state, "conflict");
    assert_eq!(st.conflicts.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec!["k.md", "m.md", "n.md"]);
    assert_eq!(status_line("zh", Some(&st), "sync", None), "有 3 个冲突，点此处理");
    assert_eq!(r(&p.local, "n.md").as_deref(), Some("LOCAL"));
    assert_eq!(r(&p.cloud, "n.md").as_deref(), Some("CLOUD"));

    e.resolve("n.md", Choice::Both).await.unwrap();
    let copy = fs::read_dir(&p.local).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).find(|n| n.starts_with("n (cloud ")).expect("cloud copy created");
    assert_eq!(r(&p.local, "n.md").as_deref(), Some("LOCAL"));
    assert_eq!(r(&p.cloud, "n.md").as_deref(), Some("LOCAL"));
    assert_eq!(r(&p.local, &copy).as_deref(), Some("CLOUD"));
    assert_eq!(r(&p.cloud, &copy).as_deref(), Some("CLOUD"));

    e.resolve("m.md", Choice::Local).await.unwrap();
    assert_eq!(r(&p.cloud, "m.md").as_deref(), Some("LOCAL"));
    e.resolve("k.md", Choice::Cloud).await.unwrap();
    assert_eq!(r(&p.local, "k.md").as_deref(), Some("CLOUD"));
    e.sync_now().await;
    assert_eq!(e.status().state, "synced");
    assert_eq!(tree(&p.local), tree(&p.cloud));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resolve_refuses_if_the_file_changed_after_the_conflict_was_shown() {
    let p = pair();
    w(&p.local, "a", "0");
    let e = engine_for(&p).await;
    w(&p.local, "a", "L");
    w(&p.cloud, "a", "C");
    e.sync_now().await;
    w(&p.cloud, "a", "C2");
    let err = e.resolve("a", Choice::Local).await.unwrap_err();
    assert_eq!(err.code, "STALE");
    assert_eq!(r(&p.cloud, "a").as_deref(), Some("C2"));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delete_vs_edit_keeps_the_edit_and_folder_with_new_files_survives() {
    let p = pair();
    w(&p.local, "keep.txt", "1");
    w(&p.local, "d/old.txt", "o");
    let e = engine_for(&p).await;
    fs::remove_file(p.local.join("keep.txt")).unwrap();
    w(&p.cloud, "keep.txt", "2");
    fs::remove_dir_all(p.local.join("d")).unwrap();
    w(&p.cloud, "d/new.txt", "N");
    e.sync_now().await;
    e.sync_now().await;
    assert_eq!(r(&p.local, "keep.txt").as_deref(), Some("2"));
    assert_eq!(r(&p.local, "d/new.txt").as_deref(), Some("N"));
    assert_eq!(r(&p.cloud, "d/old.txt"), None);
    assert_eq!(tree(&p.local), tree(&p.cloud));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn default_ignores_and_the_large_file_cap() {
    let p = pair();
    w(&p.local, "node_modules/pkg/index.js", "x");
    w(&p.local, ".git/HEAD", "ref");
    w(&p.local, ".DS_Store", "x");
    w(&p.local, "big.bin", "x".repeat(2048));
    w(&p.local, "ok.txt", "ok");
    w(&p.cloud, "build/out.js", "b");
    let mut o = opts(&p);
    o.max_file_bytes = 1024;
    let e = engine_with(o, loopback_transport("python3")).await;
    assert_eq!(tree(&p.cloud), vec!["build/", "build/out.js=b", "ok.txt=ok"]);
    assert!(!p.local.join("build").exists());
    assert_eq!(e.status().large.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(), vec!["big.bin"]);
    w(&p.cloud, "big.bin", "y".repeat(3000));
    e.sync_now().await;
    assert_eq!(r(&p.local, "big.bin").unwrap().len(), 2048);
    e.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn executable_bit_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let p = pair();
    w(&p.local, "run.sh", "#!/bin/sh\n");
    fs::set_permissions(p.local.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    let e = engine_for(&p).await;
    assert!(fs::metadata(p.cloud.join("run.sh")).unwrap().permissions().mode() & 0o100 != 0);
    e.stop().await;
}

/// A loopback transport whose current child can be killed from the test.
fn killable_loopback() -> (Transport, Arc<Mutex<Option<u32>>>) {
    let inner = loopback_transport("python3");
    let pid = Arc::new(Mutex::new(None));
    let p2 = pid.clone();
    let t: Transport = Arc::new(move || {
        let c = inner()?;
        *p2.lock().unwrap() = c.id();
        Ok(c)
    });
    (t, pid)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_edits_on_both_sides_reconnect_catches_up() {
    let p = pair();
    w(&p.local, "a.txt", "1");
    w(&p.local, "b.txt", "1");
    let (transport, pid) = killable_loopback();
    let mut o = opts(&p);
    o.backoff = vec![Duration::from_millis(300)];
    let e = engine_with(o, transport).await;
    let id = pid.lock().unwrap().unwrap();
    StdCommand::new("kill").args(["-9", &id.to_string()]).status().unwrap();
    let e2 = e.clone();
    wait_for(move || e2.status().state == "offline", 8000).await;
    assert_eq!(status_line("en", Some(&e.status()), "sync", None), "Offline — reconnecting…");
    w(&p.local, "a.txt", "local-offline");
    w(&p.local, "l-new.txt", "L");
    w(&p.cloud, "b.txt", "cloud-offline");
    w(&p.cloud, "c-new.txt", "C");
    let (l, c) = (p.local.clone(), p.cloud.clone());
    wait_for(move || r(&c, "a.txt").as_deref() == Some("local-offline") && r(&l, "b.txt").as_deref() == Some("cloud-offline"), 8000).await;
    e.sync_now().await;
    assert_eq!(tree(&p.local), tree(&p.cloud));
    assert_eq!(e.status().state, "synced");
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_from_saved_base_only_propagates_what_changed_meanwhile() {
    let p = pair();
    w(&p.local, "a.txt", "1");
    w(&p.local, "b.txt", "1");
    let e = engine_for(&p).await;
    e.stop().await;
    fs::remove_file(p.local.join("a.txt")).unwrap();
    w(&p.cloud, "b.txt", "2");
    let e = engine_for(&p).await;
    assert_eq!(r(&p.cloud, "a.txt"), None);
    assert_eq!(r(&p.local, "b.txt").as_deref(), Some("2"));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_that_suddenly_becomes_empty_pauses_instead_of_mass_deleting() {
    let p = pair();
    for i in 0..25 {
        w(&p.local, &format!("f{i}.txt"), i.to_string());
    }
    let e = engine_for(&p).await;
    for n in fs::read_dir(&p.cloud).unwrap() {
        let n = n.unwrap().path();
        if n.is_dir() {
            fs::remove_dir_all(n).unwrap()
        } else {
            fs::remove_file(n).unwrap()
        }
    }
    e.sync_now().await;
    assert_eq!(e.status().state, "error");
    assert_eq!(e.status().error.unwrap().code, "CLOUD_EMPTIED");
    assert_eq!(fs::read_dir(&p.local).unwrap().count(), 25);
    fs::remove_dir_all(&p.local).unwrap();
    e.sync_now().await;
    assert_eq!(e.status().error.unwrap().code, "LOCAL_MISSING");
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn near_real_time_via_watchers_without_manual_sync() {
    let p = pair();
    let e = engine_for(&p).await;
    w(&p.local, "live/l.txt", "from-local");
    let c = p.cloud.clone();
    wait_for(move || r(&c, "live/l.txt").as_deref() == Some("from-local"), 8000).await;
    w(&p.cloud, "live/c.txt", "from-cloud");
    let l = p.local.clone();
    wait_for(move || r(&l, "live/c.txt").as_deref() == Some("from-cloud"), 8000).await;
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn base_file_uses_the_shared_format() {
    let p = pair();
    w(&p.local, "a.txt", "A");
    let e = engine_for(&p).await;
    e.stop().await;
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p.state).unwrap()).unwrap();
    assert_eq!(v["v"], 1);
    assert_eq!(v["localRoot"], p.local.to_string_lossy().as_ref());
    assert_eq!(v["remoteRoot"], p.cloud.to_string_lossy().as_ref());
    assert!(v["lastSyncedAt"].as_i64().unwrap() > 0);
    assert_eq!(v["base"]["a.txt"]["t"], "f");
    assert_eq!(v["base"]["a.txt"]["s"], 1);
    assert_eq!(v["base"]["a.txt"]["x"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn service_add_list_set_mode_remove_keeps_files_on_both_sides() {
    let p = pair();
    w(&p.local, "a.txt", "A");
    let tf: Arc<dyn Fn(&Target) -> Transport + Send + Sync> = Arc::new(|_t: &Target| loopback_transport("python3"));
    let svc = FolderSyncService::new(p.root.join("svc"), "zh-CN", tf).with_engine_tweak(Arc::new(|o: &mut SyncOptions| {
        o.debounce = Duration::from_millis(50);
        o.remote_watch_sec = 0.2;
    }));
    let mut events = svc.subscribe();
    svc.start().await.unwrap();
    let v = svc
        .add(&p.local, Target { host: "openwises".into(), ..Default::default() }, Some(p.cloud.to_string_lossy().into_owned()), "sync")
        .await
        .unwrap();
    let c = p.cloud.clone();
    wait_for(move || r(&c, "a.txt").as_deref() == Some("A"), 8000).await;
    let s2 = svc.clone();
    wait_for(move || s2.list()[0].line == "已同步 · 刚刚", 8000).await;
    assert!(events.try_recv().is_ok(), "status events are broadcast");
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(p.root.join("svc/folders.json")).unwrap()).unwrap();
    assert_eq!(saved["v"], 1);
    assert_eq!(saved["folders"][0]["target"]["host"], "openwises");
    assert_eq!(saved["folders"][0]["mode"], "sync");
    svc.set_mode(&v.id, "local").await.unwrap();
    assert_eq!(svc.list()[0].line, "仅本地 · 不同步");
    // A second service instance reads the saved list.
    let tf2: Arc<dyn Fn(&Target) -> Transport + Send + Sync> = Arc::new(|_t: &Target| loopback_transport("python3"));
    let again = FolderSyncService::new(p.root.join("svc"), "en", tf2);
    again.load().await.unwrap();
    assert_eq!(again.list()[0].mode, "local");
    svc.remove(&v.id).await.unwrap();
    assert!(svc.list().is_empty());
    assert_eq!(r(&p.local, "a.txt").as_deref(), Some("A"));
    assert_eq!(r(&p.cloud, "a.txt").as_deref(), Some("A"));
    assert!(svc.add(&p.local, Target { host: "-oProxyCommand=x".into(), ..Default::default() }, None, "sync").await.is_err());
    svc.stop().await;
}

// ---------------------------------------------------------------- over a real sshd
fn sshd_bin() -> Option<&'static str> {
    let bin = ["/usr/sbin/sshd", "/usr/bin/sshd"].into_iter().find(|b| Path::new(b).exists())?;
    let ssh_ok = StdCommand::new("ssh").arg("-V").output().map(|o| o.status.success()).unwrap_or(false);
    let keygen_ok = StdCommand::new("ssh-keygen").arg("-?").output().is_ok();
    (ssh_ok && keygen_ok).then_some(bin)
}

fn whoami() -> String {
    let o = StdCommand::new("id").arg("-un").output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn pub_line(path: &Path) -> String {
    fs::read_to_string(path).unwrap().split_whitespace().take(2).collect::<Vec<_>>().join(" ")
}

struct Sshd {
    proc: std::process::Child,
    dir: tempfile::TempDir,
    port: u16,
    user: String,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}

impl Sshd {
    fn target(&self, known: &str) -> SshTarget {
        let d = self.dir.path();
        SshTarget {
            host: "127.0.0.1".into(),
            port: Some(self.port),
            user: Some(self.user.clone()),
            identity_file: Some(d.join("client").to_string_lossy().into_owned()),
            extra_args: vec![
                "-F".into(),
                "/dev/null".into(),
                "-o".into(),
                format!("UserKnownHostsFile={}", d.join(known).display()),
                "-o".into(),
                "StrictHostKeyChecking=yes".into(),
            ],
        }
    }
}

async fn start_sshd(bin: &str) -> Sshd {
    let dir = tempfile::Builder::new().prefix("owsync-sshd-").tempdir().unwrap();
    let d = dir.path().to_path_buf();
    for k in ["host", "client", "other"] {
        let ok = StdCommand::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(d.join(k)).status().unwrap();
        assert!(ok.success());
    }
    fs::copy(d.join("client.pub"), d.join("authorized_keys")).unwrap();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let port = 20000 + ((nanos ^ std::process::id()) % 20000) as u16;
    let user = whoami();
    if user == "root" {
        let _ = fs::create_dir_all("/run/sshd");
    }
    let cfg = [
        format!("Port {port}"),
        "ListenAddress 127.0.0.1".into(),
        format!("HostKey {}", d.join("host").display()),
        format!("AuthorizedKeysFile {}", d.join("authorized_keys").display()),
        "PasswordAuthentication no".into(),
        "KbdInteractiveAuthentication no".into(),
        "StrictModes no".into(),
        "UsePAM no".into(),
        format!("PidFile {}", d.join("pid").display()),
        format!("AllowUsers {user}"),
        if user == "root" { "PermitRootLogin prohibit-password".into() } else { String::new() },
        "LogLevel ERROR".into(),
    ]
    .join("\n")
        + "\n";
    fs::write(d.join("sshd_config"), cfg).unwrap();
    let proc = StdCommand::new(bin).args(["-D", "-e", "-f"]).arg(d.join("sshd_config")).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn().unwrap();
    fs::write(d.join("known_hosts"), format!("[127.0.0.1]:{port} {}\n", pub_line(&d.join("host.pub")))).unwrap();
    fs::write(d.join("wrong_known_hosts"), format!("[127.0.0.1]:{port} {}\n", pub_line(&d.join("other.pub")))).unwrap();
    let sshd = Sshd { proc, dir, port, user };
    let (d2, u2) = (d.clone(), sshd.user.clone());
    wait_for(
        move || {
            StdCommand::new("ssh")
                .args(["-F", "/dev/null", "-o", "BatchMode=yes"])
                .arg("-o")
                .arg(format!("UserKnownHostsFile={}", d2.join("known_hosts").display()))
                .arg("-i")
                .arg(d2.join("client"))
                .args(["-p", &port.to_string(), &format!("{u2}@127.0.0.1"), "true"])
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        },
        10000,
    )
    .await;
    sshd
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sync_over_a_real_local_sshd_with_pinned_host_key() {
    let Some(bin) = sshd_bin() else {
        eprintln!("NOTE: sshd not installed; skipping the real sshd test");
        return;
    };
    let sshd = start_sshd(bin).await;
    let p = pair();
    w(&p.local, "over-ssh.txt", "hello");
    w(&p.cloud, "from-cloud.txt", "cloud");
    let e = engine_with(opts(&p), ssh_transport("ssh".into(), ssh_args(&sshd.target("known_hosts")).unwrap())).await;
    assert_eq!(e.status().state, "synced", "{:?}", e.status().error);
    assert_eq!(tree(&p.local), tree(&p.cloud));
    w(&p.local, "over-ssh.txt", "hello2");
    w(&p.cloud, "from-cloud.txt", "cloud2");
    let (l, c) = (p.local.clone(), p.cloud.clone());
    wait_for(move || r(&c, "over-ssh.txt").as_deref() == Some("hello2") && r(&l, "from-cloud.txt").as_deref() == Some("cloud2"), 8000).await;
    w(&p.local, "bin.dat", vec![7u8; 1300 * 1024]); // multi-chunk transfer
    let c = p.cloud.clone();
    wait_for(move || fs::metadata(c.join("bin.dat")).map(|m| m.len() == 1300 * 1024).unwrap_or(false), 8000).await;
    e.stop().await;

    // A changed host key must never be accepted.
    let p2 = pair();
    let mut o = opts(&p2);
    o.backoff = vec![Duration::from_secs(60)];
    let bad = FolderSync::start(o, ssh_transport("ssh".into(), ssh_args(&sshd.target("wrong_known_hosts")).unwrap())).await.unwrap();
    let b2 = bad.clone();
    // The ssh stderr can be classified a moment after the exit is seen as offline.
    wait_for(move || b2.status().state == "offline" && b2.status().error.is_some_and(|e| e.code == "HOSTKEY"), 8000).await;
    assert_eq!(bad.status().error.unwrap().code, "HOSTKEY");
    assert_eq!(status_line("zh", Some(&bad.status()), "sync", None), "云端主机密钥已变化，已暂停同步，请先核实");
    bad.stop().await;
}

// 加密: sealed in the cloud, plain on both computers; cloud edits by another
// computer with the key come back decrypted; without the key nothing leaks.
#[tokio::test]
async fn encrypted_folder_round_trip() {
    use ow_sync::crypt::{is_sealed, new_key, EncryptPolicy, FolderCrypt};
    let p = pair();
    w(&p.local, "src/main.rs", "fn main() {}");
    w(&p.local, ".env", "TOKEN=secret-value");
    let key = new_key();
    let mut o = opts(&p);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy::sensitive(), Some(key)));
    let e = engine_with(o, loopback_transport("python3")).await;
    let cloud_env = fs::read(p.cloud.join(".env")).unwrap();
    assert!(is_sealed(&cloud_env) && !String::from_utf8_lossy(&cloud_env).contains("secret-value"));
    assert_eq!(r(&p.cloud, "src/main.rs").as_deref(), Some("fn main() {}"), "files outside the globs stay plain");
    // A second computer (same key) writes a new sealed version in the cloud.
    let other = FolderCrypt::new(EncryptPolicy::sensitive(), Some(key));
    fs::write(p.cloud.join(".env"), other.seal(b"TOKEN=rotated").unwrap()).unwrap();
    e.sync_now().await;
    let lp = p.local.clone();
    wait_for(move || r(&lp, ".env").as_deref() == Some("TOKEN=rotated"), 8000).await;
    assert_eq!(e.status().state, "synced", "{:?}", e.status());
    // Policy switched to all files: the plain one is re-uploaded sealed.
    e.stop().await;
    let mut o = opts(&p);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy::all(), Some(key)));
    let e = engine_with(o, loopback_transport("python3")).await;
    let cp = p.cloud.clone();
    wait_for(move || fs::read(cp.join("src/main.rs")).map(|b| is_sealed(&b)).unwrap_or(false), 8000).await;
    assert_eq!(r(&p.local, "src/main.rs").as_deref(), Some("fn main() {}"));
    e.stop().await;
    // Without the key: sealed files are skipped, a new sensitive file is never uploaded.
    w(&p.local, "new.pem", "PRIVATE");
    let mut o = opts(&p);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy::all(), None));
    let e = engine_with(o, loopback_transport("python3")).await;
    assert!(!p.cloud.join("new.pem").exists());
    assert!(e.status().large.iter().any(|x| x.path == "new.pem" && x.reason.as_deref() == Some("no-key")), "{:?}", e.status());
    e.stop().await;
}

/// 0.3.46 (OneDrive P0): cloud-only placeholders are counted and never read; one
/// file whose read hangs is skipped after its own timeout and the pass goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cloud_only_files_are_skipped_and_one_hung_file_never_stalls_the_pass() {
    let p = pair();
    for i in 0..30 { w(&p.local, &format!("docs/f{i:02}.txt"), format!("{i}")); }
    w(&p.local, "docs/report.docx.owfake-cloud", "stub");
    w(&p.local, "sheet.xlsx.owfake-cloud", "stub");
    w(&p.local, "a.owfake-hang", "slow");
    let mut o = opts(&p);
    o.file_timeout = Duration::from_millis(800);
    let started = Instant::now();
    let e = engine_with(o, loopback_transport("python3")).await;
    let st = e.status();
    let up = tree(&p.cloud).iter().filter(|x| x.starts_with("docs/f")).count();
    assert_eq!(up, 30, "every normal file reached the cloud");
    assert!(!p.cloud.join("sheet.xlsx.owfake-cloud").exists() && !p.cloud.join("docs/report.docx.owfake-cloud").exists());
    let online = st.large.iter().filter(|x| x.reason.as_deref() == Some("online-only")).count();
    assert_eq!(online, 2, "cloud-only count: {:?}", st.large);
    let failed = st.error.as_ref().and_then(|x| x.failed.clone()).unwrap_or_default();
    assert_eq!(failed.iter().map(|x| x.code.as_str()).collect::<Vec<_>>(), vec!["FILE_TIMEOUT"]);
    assert!(started.elapsed() < Duration::from_secs(30));
    // Progress is on disk (not only at the end of a whole pass): the saved base names the files.
    let saved = fs::read_to_string(&p.state).unwrap();
    assert!(saved.contains("docs/f29.txt"));
    e.stop().await;
}

// 0.3.65 recovery code: computer A keeps the wrapped key next to the cloud copy; a fresh
// computer B (no key, knows nothing of the encryption) is LOCKED - nothing synced, no
// ciphertext downloaded - until the code unwraps the key; then the files arrive decrypted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recovery_code_restores_the_key_on_a_new_computer() {
    use ow_sync::crypt::{is_sealed, new_key, new_recovery_code, parse_wrapped, unwrap_key, wrap_key_with, EncryptPolicy, FolderCrypt, RECOVERY_FILE};
    let a = pair();
    w(&a.local, "notes.txt", "plain notes");
    w(&a.local, "secret.pem", "PRIVATE-KEY-BODY");
    let key = new_key();
    let code = new_recovery_code();
    let blob = serde_json::to_string(&wrap_key_with(&key, &code, &EncryptPolicy::all(), 8 * 1024, 1, 1).unwrap()).unwrap();
    let mut o = opts(&a);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy::all(), Some(key)));
    o.recovery = Some(blob.clone());
    let e = engine_with(o, loopback_transport("python3")).await;
    assert_eq!(r(&a.cloud, RECOVERY_FILE).as_deref(), Some(blob.as_str()), "wrapped key kept with the cloud copy");
    assert!(!a.local.join(RECOVERY_FILE).exists(), "never synced down as a file");
    assert!(is_sealed(&fs::read(a.cloud.join("secret.pem")).unwrap()));
    assert!(!blob.contains(&hex::encode(key)));
    e.stop().await;
    // Computer B: new local folder, same cloud folder, no key.
    let b_root = tempfile::Builder::new().prefix("owsync-b-").tempdir().unwrap();
    let b_local = fs::canonicalize(b_root.path()).unwrap().join("local");
    fs::create_dir(&b_local).unwrap();
    let mk = |crypt: Option<FolderCrypt>, rec: Option<String>| {
        let mut o = SyncOptions::new(&b_local, a.cloud.to_string_lossy().to_string(), b_root.path().join("base.json"));
        o.debounce = Duration::from_millis(50); o.rescan = Duration::from_secs(600); o.remote_watch_sec = 0.2; o.backoff = vec![Duration::from_millis(100)];
        o.crypt = crypt; o.recovery = rec; o
    };
    let e = engine_with(mk(None, None), loopback_transport("python3")).await;
    let st = e.status();
    assert_eq!((st.state.as_str(), st.error.as_ref().map(|x| x.code.as_str())), ("error", Some("LOCKED")), "{st:?}");
    assert!(tree(&b_local).is_empty(), "nothing downloaded while locked: {:?}", tree(&b_local));
    let cloud_blob = e.cloud_recovery().flatten().expect("engine read the wrapped key");
    e.stop().await;
    // A wrong code is refused; the right one restores the key.
    let w8 = parse_wrapped(&cloud_blob).unwrap();
    assert!(unwrap_key(&w8, &new_recovery_code()).is_err());
    let restored = unwrap_key(&w8, &code).unwrap();
    assert_eq!(restored, key);
    let e = engine_with(mk(Some(FolderCrypt::new(w8.policy.clone(), Some(restored))), Some(cloud_blob.clone())), loopback_transport("python3")).await;
    let bl = b_local.clone();
    wait_for(move || r(&bl, "secret.pem").as_deref() == Some("PRIVATE-KEY-BODY"), 8000).await;
    assert_eq!(r(&b_local, "notes.txt").as_deref(), Some("plain notes"));
    assert_eq!(e.status().state, "synced", "{:?}", e.status());
    e.stop().await;
    // A computer that still has the key is never locked, whatever wrapped key the cloud holds
    // (a lost or replaced code changes nothing here).
    let mut o = opts(&a);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy::all(), Some(key)));
    let e = engine_with(o, loopback_transport("python3")).await;
    assert_eq!(e.status().state, "synced", "keyed computer not locked: {:?}", e.status());
    e.stop().await;
    // Turning encryption off on A removes only its own wrapped key from the cloud.
    let mut o = opts(&a);
    o.crypt = Some(FolderCrypt::new(EncryptPolicy { mode: "globs".into(), globs: vec![] }, Some(key)));
    o.recovery_off = Some(blob.clone());
    let e = engine_with(o, loopback_transport("python3")).await;
    let cp = a.cloud.clone();
    wait_for(move || !cp.join(RECOVERY_FILE).exists(), 8000).await;
    e.stop().await;
}
