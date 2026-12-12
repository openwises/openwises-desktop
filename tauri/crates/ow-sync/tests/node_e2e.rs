//! Live end to end against a real node workspace over SSH (owner 2026-11-14,
//! plan A). Runs only when OW_E2E_SSH_HOST is set:
//!   OW_E2E_SSH_HOST, OW_E2E_SSH_PORT, OW_E2E_SSH_USER, OW_E2E_SSH_KEY,
//!   OW_E2E_KNOWN_HOSTS, OW_E2E_REMOTE_DIR (relative to the account's home,
//!   e.g. workspace/ow-e2e-<n>; created by the test, left for inspection).
//! Covers: connect, sync both directions, a conflict with 都保留, and that a
//! wrong host key is refused.

use ow_sync::*;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

async fn wait_for<F: FnMut() -> bool>(mut f: F, ms: u64, what: &str) {
    let end = Instant::now() + Duration::from_millis(ms);
    while !f() {
        if Instant::now() > end {
            panic!("timed out: {what}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn target(known: &str) -> SshTarget {
    SshTarget {
        host: env("OW_E2E_SSH_HOST").unwrap(),
        port: env("OW_E2E_SSH_PORT").map(|p| p.parse().unwrap()),
        user: env("OW_E2E_SSH_USER"),
        identity_file: env("OW_E2E_SSH_KEY"),
        extra_args: vec!["-F".into(), "/dev/null".into(), "-o".into(), format!("UserKnownHostsFile={known}"), "-o".into(), "StrictHostKeyChecking=yes".into()],
    }
}

/// Runs one shell command in the workspace account over the same SSH login.
fn remote(cmd: &str) -> String {
    let t = target(&env("OW_E2E_KNOWN_HOSTS").unwrap());
    let mut a = vec!["-T".to_string(), "-o".into(), "BatchMode=yes".into(), "-F".into(), "/dev/null".into(), "-o".into(),
        format!("UserKnownHostsFile={}", env("OW_E2E_KNOWN_HOSTS").unwrap()), "-o".into(), "StrictHostKeyChecking=yes".into(),
        "-i".into(), t.identity_file.clone().unwrap(), "-o".into(), "IdentitiesOnly=yes".into()];
    if let Some(p) = t.port {
        a.push("-p".into());
        a.push(p.to_string());
    }
    a.push(format!("{}@{}", t.user.clone().unwrap(), t.host));
    a.push(cmd.to_string());
    let out = Command::new("ssh").args(&a).output().unwrap();
    assert!(out.status.success(), "remote {cmd}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn w(dir: &Path, rel: &str, s: &str) {
    fs::write(dir.join(rel), s).unwrap();
}
fn r(dir: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(dir.join(rel)).ok()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_node_connect_sync_conflict() {
    let Some(_) = env("OW_E2E_SSH_HOST") else {
        eprintln!("NOTE: OW_E2E_SSH_HOST not set; skipping the live node test");
        return;
    };
    let rdir = env("OW_E2E_REMOTE_DIR").unwrap();
    assert!(!rdir.starts_with('/') && !rdir.contains(".."));
    remote(&format!("mkdir -p {rdir} && printf cloud > {rdir}/from-cloud.txt"));
    let tmp = tempfile::Builder::new().prefix("owe2e-").tempdir().unwrap();
    let local = tmp.path().join("local");
    fs::create_dir(&local).unwrap();
    w(&local, "from-local.txt", "local");
    w(&local, "both.md", "base");
    let mut o = SyncOptions::new(&local, rdir.clone(), &tmp.path().join("state").join("base.json"));
    o.debounce = Duration::from_millis(100);
    o.rescan = Duration::from_secs(600);
    o.remote_watch_sec = 0.5;
    o.backoff = vec![Duration::from_millis(500)];
    let known = env("OW_E2E_KNOWN_HOSTS").unwrap();
    let e = FolderSync::start(o, ssh_transport("ssh".into(), ssh_args(&target(&known)).unwrap())).await.unwrap();
    let e2 = e.clone();
    wait_for(move || e2.status().state != "connecting", 20000, "connect").await;
    e.sync_now().await;
    assert_eq!(e.status().state, "synced", "{:?}", e.status().error);
    eprintln!("connect + first sync: ok");
    assert_eq!(r(&local, "from-cloud.txt").as_deref(), Some("cloud"));
    assert_eq!(remote(&format!("cat {rdir}/from-local.txt")), "local");
    assert_eq!(remote(&format!("cat {rdir}/both.md")), "base");
    // both directions, near real time
    w(&local, "from-local.txt", "local2");
    remote(&format!("printf cloud2 > {rdir}/from-cloud.txt"));
    let l = local.clone();
    wait_for(move || r(&l, "from-cloud.txt").as_deref() == Some("cloud2"), 20000, "cloud -> local").await;
    let rd = rdir.clone();
    wait_for(move || remote(&format!("cat {rd}/from-local.txt")) == "local2", 20000, "local -> cloud").await;
    eprintln!("both directions: ok");
    // conflict: edited differently on both sides; nothing overwritten until resolved
    e.stop().await;
    w(&local, "both.md", "LOCAL");
    remote(&format!("printf CLOUD > {rdir}/both.md"));
    let mut o = SyncOptions::new(&local, rdir.clone(), &tmp.path().join("state").join("base.json"));
    o.rescan = Duration::from_secs(600);
    o.backoff = vec![Duration::from_millis(500)];
    let e = FolderSync::start(o, ssh_transport("ssh".into(), ssh_args(&target(&known)).unwrap())).await.unwrap();
    let e2 = e.clone();
    wait_for(move || e2.status().state != "connecting", 20000, "reconnect").await;
    e.sync_now().await;
    let st = e.status();
    assert_eq!(st.state, "conflict", "{:?}", st);
    assert_eq!(r(&local, "both.md").as_deref(), Some("LOCAL"));
    assert_eq!(remote(&format!("cat {rdir}/both.md")), "CLOUD");
    e.resolve("both.md", Choice::Both).await.unwrap();
    e.sync_now().await;
    assert_eq!(remote(&format!("cat {rdir}/both.md")), "LOCAL");
    let copies = remote(&format!("ls {rdir}"));
    assert!(copies.lines().any(|n| n.starts_with("both (cloud ")), "cloud copy missing: {copies}");
    assert_eq!(e.status().state, "synced");
    eprintln!("conflict + keep both: ok");
    e.stop().await;
    // a wrong host key is refused
    let bad_known = tmp.path().join("wrong_known_hosts");
    fs::write(&bad_known, format!("[{}]:{} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n",
        env("OW_E2E_SSH_HOST").unwrap(), env("OW_E2E_SSH_PORT").unwrap_or("22".into()))).unwrap();
    let mut o = SyncOptions::new(&local, rdir.clone(), &tmp.path().join("state2").join("base.json"));
    o.backoff = vec![Duration::from_secs(60)];
    let bad = FolderSync::start(o, ssh_transport("ssh".into(), ssh_args(&target(&bad_known.to_string_lossy())).unwrap())).await.unwrap();
    let b2 = bad.clone();
    wait_for(move || b2.status().state == "offline", 20000, "host key refusal").await;
    assert_eq!(bad.status().error.unwrap().code, "HOSTKEY");
    eprintln!("wrong host key refused: ok");
    bad.stop().await;
}
