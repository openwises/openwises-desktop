#![cfg(unix)]
use ow_sync::ignore::Ignores;
use ow_sync::local::LocalReplica;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, LocalReplica) {
    let temp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(temp.path()).unwrap();
    let root = base.join("project 空格");
    let outside = base.join("outside");
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(root.join("sentinel"), b"inside").unwrap();
    fs::write(outside.join("sentinel"), b"PRIVATE").unwrap();
    let replica = LocalReplica::new(&root, Ignores::default(), 1024 * 1024);
    (temp, root, outside, replica)
}

#[test]
fn pinned_root_never_switches_to_a_replacement_symlink() {
    let (_temp, root, outside, replica) = fixture();
    let retained = root.with_file_name("retained");
    fs::rename(&root, &retained).unwrap();
    symlink(&outside, &root).unwrap();
    assert!(!replica.exists(), "the engine must stop when the selected root pathname disappears");
    assert_eq!(replica.read_file("sentinel").unwrap(), b"inside");
    replica.write_file("new.txt", b"chosen project", false, None).unwrap();
    assert_eq!(fs::read(retained.join("new.txt")).unwrap(), b"chosen project");
    assert!(!outside.join("new.txt").exists());
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"PRIVATE");
}

#[test]
fn ancestor_and_leaf_symlinks_cannot_redirect_any_replica_operation() {
    let (_temp, root, outside, replica) = fixture();
    fs::rename(root.join("nested"), root.join("retained")).unwrap();
    symlink(&outside, root.join("nested")).unwrap();
    symlink(outside.join("sentinel"), root.join("link")).unwrap();
    assert!(replica.read_file("nested/sentinel").is_err());
    assert!(replica.read_file("link").is_err());
    assert!(replica.write_file("nested/new.txt", b"never", false, None).is_err());
    assert!(replica.mkdir("nested/subfolder", None).is_err());
    assert!(replica.rename("sentinel", "nested/new.txt", replica.entry_at("sentinel").unwrap().as_ref()).is_err());
    assert!(!outside.join("new.txt").exists());
    assert!(!outside.join("subfolder").exists());
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"PRIVATE");
    let scan = replica.scan().unwrap();
    assert!(!scan.entries.contains_key("nested/sentinel"));
    assert!(!scan.entries.contains_key("link"));
}

#[test]
fn repeated_scans_retain_the_same_tree_and_detect_real_edits() {
    let (_temp, root, _outside, replica) = fixture();
    let initial = replica.scan().unwrap();
    assert_eq!(initial.entries, replica.scan().unwrap().entries);
    let expected = replica.entry_at("sentinel").unwrap().unwrap();
    fs::write(root.join("sentinel"), b"edited after scan").unwrap();
    assert!(replica.write_file("sentinel", b"would overwrite", false, Some(&expected)).is_err());
    assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"edited after scan");
    assert_eq!(replica.scan().unwrap().entries, replica.scan().unwrap().entries);
}

#[test]
fn symlink_roots_and_path_traversal_are_refused() {
    let (_temp, root, outside, replica) = fixture();
    let linked = root.with_file_name("link-root");
    symlink(&outside, &linked).unwrap();
    let unsafe_replica = LocalReplica::new(&linked, Ignores::default(), 1024);
    assert!(!unsafe_replica.exists());
    assert!(unsafe_replica.scan().is_err());
    for path in ["../outside/sentinel", "/etc/passwd", "nested/../../outside/sentinel", "nested\\sentinel"] {
        assert!(replica.read_file(path).is_err());
    }
}

#[test]
fn concurrent_absent_writes_and_free_name_renames_never_replace_existing_work() {
    let (_temp, root, _outside, replica) = fixture();
    let one = replica.clone(); let two = replica.clone();
    let a = std::thread::spawn(move || one.write_file("new.txt", b"first", false, None));
    let b = std::thread::spawn(move || two.write_file("new.txt", b"second", false, None));
    let accepted = [a.join().unwrap().is_ok(), b.join().unwrap().is_ok()];
    assert_eq!(accepted.iter().filter(|x| **x).count(), 1);
    let winner = fs::read(root.join("new.txt")).unwrap();
    assert!(winner == b"first" || winner == b"second");
    let before = replica.entry_at("sentinel").unwrap().unwrap();
    assert!(replica.rename("sentinel", "new.txt", Some(&before)).is_err());
    assert_eq!(fs::read(root.join("new.txt")).unwrap(), winner);
    assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"inside");
}
