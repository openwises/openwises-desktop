//! ow-release: writes the signed update feeds for one release folder.
//!
//!   ow-release pubkey
//!       prints the in-app updater `pubkey` value for the built-in release key
//!   ow-release sign --key <pem> --version X.Y.Z --dir <folder> [--released <rfc3339>] [--notes <text>]
//!       reads the installers in <folder> (names below), writes <file>.sig for the
//!       in-app updater, latest.json (signed envelope read by every desktop build,
//!       0.1.1 included), latest-tauri.json and SHA256SUMS. URLs are relative to
//!       the feed folder: "<version>/<file>". The key must be the release key.
//!
//! Installer names (X.Y.Z = version):
//!   OpenWises-Desktop-X.Y.Z-linux-x86_64.AppImage   linux-x64-appimage / linux-x86_64
//!   OpenWises-Desktop-X.Y.Z-linux-amd64.deb         linux-x64-deb
//!   OpenWises-Desktop-X.Y.Z-win-x64.exe             win-x64 (nsis, silent) / windows-x86_64
//!   OpenWises-Desktop-X.Y.Z-win-x64.msi             windows-x86_64-msi
//!   OpenWises-Desktop-X.Y.Z-mac-<arm64|x64>.zip     mac-<arch> (app-zip, fallback .dmg)
//!   OpenWises-Desktop-X.Y.Z-mac-<arm64|x64>.app.tar.gz   darwin-<aarch64|x86_64>
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ow_core::update::{self, Asset, Manifest, TauriFeed, TauriPlatform};
use sha2::{Digest, Sha256, Sha512};
use std::collections::BTreeMap;
use std::path::Path;

fn die(msg: &str) -> ! {
    eprintln!("ow-release: {msg}");
    std::process::exit(2)
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pubkey") => println!("{}", update::updater_pubkey(&update::public_key())),
        Some("sign") => sign(&args),
        _ => die("usage: ow-release pubkey | sign --key <pem> --version X.Y.Z --dir <folder>"),
    }
}

struct File {
    name: String,
    bytes: Vec<u8>,
}

impl File {
    fn sums(&self) -> (u64, String, String) {
        (self.bytes.len() as u64, hex::encode(Sha256::digest(&self.bytes)), STANDARD.encode(Sha512::digest(&self.bytes)))
    }
}

fn sign(args: &[String]) {
    let key_path = arg(args, "--key").unwrap_or_else(|| die("--key is required"));
    let version = arg(args, "--version").unwrap_or_else(|| die("--version is required"));
    let dir = arg(args, "--dir").unwrap_or_else(|| die("--dir is required"));
    if update::parse_version(&version).is_none() {
        die("version must be X.Y.Z");
    }
    let pem = std::fs::read_to_string(&key_path).unwrap_or_else(|_| die("cannot read the key file"));
    let key = update::signing_key_from_pem(&pem).unwrap_or_else(|e| die(&e.to_string()));
    if key.verifying_key() != update::public_key() {
        die("this key is not the release key built into the app");
    }
    let released = arg(args, "--released").unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let notes = arg(args, "--notes").unwrap_or_default();
    let now = chrono::Utc::now().timestamp();
    let dir = Path::new(&dir);
    let read = |name: String| -> Option<File> { std::fs::read(dir.join(&name)).ok().map(|bytes| File { name, bytes }) };
    let base = format!("OpenWises-Desktop-{version}");
    let rel = |name: &str| format!("{version}/{name}");
    // Beta feed is served through the centre, so its signed asset URLs must be absolute.
    let beta = std::env::var("OW_FEED_BASE").ok().filter(|b| b.starts_with("https://openwises.com/") && b.ends_with('/'));
    let arel = |name: &str| match &beta { Some(b) => format!("{b}{version}/{name}"), None => rel(name) };

    let mut assets: BTreeMap<String, Asset> = BTreeMap::new();
    let mut platforms: BTreeMap<String, TauriPlatform> = BTreeMap::new();
    let mut sums: Vec<(String, String)> = Vec::new();
    let sig_for = |f: &File| -> String {
        let text = update::minisign_sign(&f.bytes, &key, &f.name, now);
        std::fs::write(dir.join(format!("{}.sig", f.name)), &text).unwrap_or_else(|_| die("cannot write a signature"));
        STANDARD.encode(text)
    };
    let full = |sums: &mut Vec<(String, String)>, kind: &str, f: &File, fallback: Option<String>, args: Option<Vec<String>>| {
        let (size, sha256, sha512) = f.sums();
        sums.push((sha256.clone(), f.name.clone()));
        Asset { kind: kind.into(), url: arel(&f.name), fallback, size: Some(size), sha256: Some(sha256), sha512: Some(sha512), args }
    };

    if let Some(f) = read(format!("{base}-linux-x86_64.AppImage")) {
        assets.insert("linux-x64-appimage".into(), full(&mut sums, "appimage", &f, None, None));
        let p = TauriPlatform { signature: sig_for(&f), url: rel(&f.name) };
        platforms.insert("linux-x86_64".into(), p.clone());
        platforms.insert("linux-x86_64-appimage".into(), p);
    }
    if let Some(f) = read(format!("{base}-linux-amd64.deb")) {
        let a = full(&mut sums, "deb", &f, None, None);
        assets.insert("linux-x64-deb".into(), a);
    }
    if let Some(f) = read(format!("{base}-win-x64.exe")) {
        assets.insert("win-x64".into(), full(&mut sums, "nsis", &f, None, Some(vec!["/S".into()])));
        let p = TauriPlatform { signature: sig_for(&f), url: rel(&f.name) };
        platforms.insert("windows-x86_64".into(), p.clone());
        platforms.insert("windows-x86_64-nsis".into(), p);
    }
    if let Some(f) = read(format!("{base}-win-x64.msi")) {
        let a = full(&mut sums, "msi", &f, None, None);
        if !assets.contains_key("win-x64") {
            assets.insert("win-x64".into(), a);
        }
        platforms.insert("windows-x86_64-msi".into(), TauriPlatform { signature: sig_for(&f), url: rel(&f.name) });
    }
    for (arch, tauri_arch) in [("arm64", "aarch64"), ("x64", "x86_64")] {
        if let Some(f) = read(format!("{base}-mac-{arch}.zip")) {
            let dmg = format!("{base}-mac-{arch}.dmg");
            let fallback = dir.join(&dmg).is_file().then(|| rel(&dmg));
            assets.insert(format!("mac-{arch}"), full(&mut sums, "app-zip", &f, fallback, None));
        }
        if let Some(f) = read(format!("{base}-mac-{arch}.dmg")) {
            let (_, sha256, _) = f.sums();
            sums.push((sha256, f.name.clone()));
        }
        if let Some(f) = read(format!("{base}-mac-{arch}.app.tar.gz")) {
            let (_, sha256, _) = f.sums();
            sums.push((sha256, f.name.clone()));
            let p = TauriPlatform { signature: sig_for(&f), url: rel(&f.name) };
            platforms.insert(format!("darwin-{tauri_arch}"), p.clone());
            platforms.insert(format!("darwin-{tauri_arch}-app"), p);
        }
    }
    if assets.is_empty() && platforms.is_empty() {
        die("no installers with the expected names in this folder");
    }
    let manifest = Manifest { schema: 1, product: update::PRODUCT.into(), version: version.clone(), released: released.clone(), assets };
    let envelope = update::sign_envelope(&manifest, &key);
    update::verify_envelope(&envelope, &update::public_key()).unwrap_or_else(|e| die(&format!("self-check failed: {e}")));
    std::fs::write(dir.join("latest.json"), envelope).unwrap_or_else(|_| die("cannot write latest.json"));
    // The in-app updater resolves relative URLs poorly; use absolute ones on the feed site.
    // 0.3.39: OW_FEED_BASE=https://openwises.com/downloads/desktop/beta/ for the beta channel.
    let feed_base_env = std::env::var("OW_FEED_BASE").ok().filter(|b| b.starts_with("https://openwises.com/") && b.ends_with('/'));
    let feed_base = feed_base_env.as_deref().unwrap_or(update::FEED_URL.trim_end_matches("latest.json"));
    let platforms: BTreeMap<String, TauriPlatform> = platforms.into_iter().map(|(k, p)| (k, TauriPlatform { url: format!("{feed_base}{}", p.url), ..p })).collect();
    let feed = TauriFeed { version, notes, pub_date: released, platforms };
    std::fs::write(dir.join("latest-tauri.json"), serde_json::to_string_pretty(&feed).expect("json")).unwrap_or_else(|_| die("cannot write latest-tauri.json"));
    sums.sort_by(|a, b| a.1.cmp(&b.1));
    sums.dedup();
    let body: String = sums.iter().map(|(h, n)| format!("{h}  {n}\n")).collect();
    std::fs::write(dir.join("SHA256SUMS"), body).unwrap_or_else(|_| die("cannot write SHA256SUMS"));
    println!("wrote latest.json, latest-tauri.json, SHA256SUMS and signatures in {}", dir.display());
}
