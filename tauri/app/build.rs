fn main() {
    // 0.3.20: the embedded UI (ui-dist, built by scripts/ui-dist.cjs) is hashed at build time;
    // the app checks the same files at start-up (lib.rs integrity_check).
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui-dist");
    println!("cargo:rerun-if-changed=../ui-dist/.ow-ui-hash");
    // 0.3.40: build identity (the e2e / live gates compare it with the worktree HEAD).
    println!("cargo:rerun-if-env-changed=OW_BUILD_COMMIT");
    let hash = std::fs::read_to_string(dist.join(".ow-ui-hash")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "none".into());
    let mut files = Vec::new();
    fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(base, &p, out); }
                else if matches!(p.extension().and_then(|x| x.to_str()), Some("js") | Some("css")) {
                    out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    walk(&dist, &dist, &mut files);
    files.sort();
    println!("cargo:rustc-env=OW_UI_HASH={hash}");
    println!("cargo:rustc-env=OW_UI_FILES={}", files.join(","));
    tauri_build::build()
}
