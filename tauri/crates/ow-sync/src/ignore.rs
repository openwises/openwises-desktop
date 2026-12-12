//! Ignore rules shared by the local scanner and the remote agent (agent.py
//! implements the same three pattern forms):
//!   "name/"  -> a directory with that base name, at any depth
//!   "*.log"  -> a base-name glob (file or directory), at any depth
//!   "a/b/*"  -> a glob anchored at the sync root (contains a slash)
//! Globs support `*` (not crossing "/") and `?`.

pub const DEFAULT_IGNORES: &[&str] = &[
    ".git/", ".hg/", ".svn/",
    "node_modules/", ".venv/", "venv/", "__pycache__/", ".pytest_cache/", ".mypy_cache/",
    "dist/", "build/", "out/", "target/", ".next/", ".nuxt/", ".turbo/", ".parcel-cache/", ".gradle/",
    ".DS_Store", "Thumbs.db", "desktop.ini", "*.swp", "*.swx", "*~", ".~lock.*#",
    ".*.owsync-tmp",
    // 0.3.65: the wrapped folder key (crypt::RECOVERY_FILE) is read/written by the engine, never synced as a file.
    ".openwises-recovery.json",
    // 0.3.39 (the same tree is also live-synced by Syncthing): its folder marker, versions and
    // temp files are never synced (they churn on every Syncthing pass).
    ".stfolder", ".stfolder/", ".stversions/", ".syncthing.*.tmp", "~syncthing~*.tmp", ".stignore",
];

pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// `*` matches any run of characters except "/", `?` one character except "/".
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = text.chars().collect();
    matches(&p, &s)
}

fn matches(p: &[char], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => {
            let mut i = 0;
            loop {
                if matches(&p[1..], &s[i..]) {
                    return true;
                }
                if i >= s.len() || s[i] == '/' {
                    return false;
                }
                i += 1;
            }
        }
        Some('?') => !s.is_empty() && s[0] != '/' && matches(&p[1..], &s[1..]),
        Some(c) => !s.is_empty() && s[0] == *c && matches(&p[1..], &s[1..]),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Ignores {
    dir_names: Vec<String>,
    base_globs: Vec<String>,
    anchored: Vec<String>,
}

impl Ignores {
    pub fn compile<S: AsRef<str>>(patterns: &[S]) -> Self {
        let mut out = Ignores::default();
        for raw in patterns {
            let p = raw.as_ref().trim();
            if p.is_empty() || p.starts_with('#') {
                continue;
            }
            if p.ends_with('/') && !p[..p.len() - 1].contains('/') {
                out.dir_names.push(p[..p.len() - 1].to_string());
            } else if !p.contains('/') {
                out.base_globs.push(p.to_string());
            } else {
                out.anchored.push(p.trim_start_matches('/').trim_end_matches('/').to_string());
            }
        }
        out
    }

    /// 0.3.39: a path (relative, "/"-separated) lies in or is an ignored entry: any ancestor directory
    /// ignored, or the entry itself. Used to drop watcher events (.git/objects churn) at once.
    pub fn covers(&self, rel: &str) -> bool {
        let parts: Vec<&str> = rel.split('/').filter(|x| !x.is_empty()).collect();
        for i in 0..parts.len() {
            let pre = parts[..=i].join("/");
            if i + 1 < parts.len() && self.ignored(&pre, true) { return true; }
            if i + 1 == parts.len() && (self.ignored(&pre, false) || self.ignored(&pre, true)) { return true; }
        }
        false
    }

    pub fn defaults() -> Self {
        Self::compile(DEFAULT_IGNORES)
    }

    pub fn ignored(&self, rel: &str, is_dir: bool) -> bool {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        if is_dir && self.dir_names.iter().any(|g| glob_match(g, base)) {
            return true;
        }
        if self.base_globs.iter().any(|g| glob_match(g, base)) {
            return true;
        }
        self.anchored.iter().any(|g| glob_match(g, rel))
    }
}


/// Patterns from the project's own root `.gitignore`, translated to the three
/// forms above. Unsupported lines (negations `!x`, character classes, `**` in
/// the middle) are skipped. A leading `/` is read as the base-name form, which
/// is slightly broader than git.
pub fn gitignore_patterns(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines().take(2000) {
        let mut p = line.trim_end().trim_start_matches('\u{feff}').to_string();
        if p.is_empty() || p.starts_with('#') || p.starts_with('!') || p.contains(['[', '\\', '\0']) { continue; }
        if let Some(rest) = p.strip_prefix("**/") { p = rest.to_string(); }
        if let Some(rest) = p.strip_suffix("/**") { p = format!("{rest}/"); }
        if p.contains("**") { continue; }
        let dir = p.ends_with('/');
        let core = p.trim_matches('/');
        if core.is_empty() || core == "." || core == ".." { continue; }
        let q = if core.contains('/') || !dir { core.to_string() } else { format!("{core}/") };
        if !out.contains(&q) { out.push(q); }
    }
    out
}

/// The given ignores plus the project's root `.gitignore` (at most 256 KB).
pub fn project_ignores(root: &std::path::Path, base: &[String]) -> Vec<String> {
    let mut out: Vec<String> = base.to_vec();
    let path = root.join(".gitignore");
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            for p in gitignore_patterns(&text) { if !out.contains(&p) { out.push(p); } }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_rules() {
        let mut pats: Vec<String> = DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
        pats.push("docs/*.pdf".into());
        let ig = Ignores::compile(&pats);
        assert!(ig.ignored("node_modules", true));
        assert!(ig.ignored("a/b/node_modules", true));
        assert!(!ig.ignored("node_modules", false));
        assert!(ig.ignored(".git", true));
        assert!(ig.covers(".git/objects/ab/cdef"));
        assert!(ig.covers("repo/.git/index.lock"));
        assert!(ig.covers(".stfolder") && ig.covers("a/.syncthing.x.txt.tmp") && ig.covers(".stversions/a~1"));
        assert!(!ig.covers("src/main.rs") && !ig.covers(".gitignore"));
        assert!(ig.ignored("x/.DS_Store", false));
        assert!(ig.ignored("notes.md~", false));
        assert!(ig.ignored("docs/a.pdf", false));
        assert!(!ig.ignored("other/docs/a.pdf", false));
        assert!(ig.ignored(".report.txt.abcd.owsync-tmp", false));
        assert!(!ig.ignored("src/main.js", false));
        assert!(!ig.ignored(".gitignore", false));
    }

    #[test]
    fn glob_basics() {
        assert!(glob_match("*.log", "a.log"));
        assert!(!glob_match("*.log", "a/b.log"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "a/c"));
        assert!(glob_match(".~lock.*#", ".~lock.x.odt#"));
    }

    #[test]
    fn gitignore_translation() {
        let p = gitignore_patterns("# c\n\nnode_modules\n/dist/\n*.log\n!keep.log\nsecret/[ab]\n**/cache\nlogs/**\ndocs/out/\na/**/b\n.env\n");
        assert_eq!(p, vec!["node_modules", "dist/", "*.log", "cache", "logs/", "docs/out", ".env"]);
        let ig = Ignores::compile(&p);
        assert!(ig.ignored("x/app.log", false));
        assert!(ig.ignored("dist", true));
        assert!(ig.ignored("docs/out", true));
        assert!(!ig.ignored("keep.txt", false));
        assert!(ig.ignored(".env", false));
    }

    #[test]
    fn project_ignores_reads_root_gitignore() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".gitignore"), "coverage/\n").unwrap();
        let base: Vec<String> = DEFAULT_IGNORES.iter().map(|s| s.to_string()).collect();
        let all = project_ignores(d.path(), &base);
        assert!(all.contains(&"coverage/".to_string()));
        assert!(all.contains(&"node_modules/".to_string()));
        assert_eq!(project_ignores(&d.path().join("none"), &base).len(), base.len());
    }
}
